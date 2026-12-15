//! The public event stream: satd's `satd.events.v1` gRPC service, which the
//! Rust SDK (`satd-events-client`) and the Go SDK (`satdevents`) speak, for
//! a minted token.
//!
//! | Path | |
//! |---|---|
//! | `POST /satd.events.v1.NodeEventStream/Subscribe` | the firehose: blocks, the mempool, heartbeats |
//! | `POST /satd.events.v1.NodeEventStream/Watch` | the same, and watches on scripts |
//! | `GET /api/v1/{network}/events` | whether the network's stream is served, where (`url` from this listener, `onion_url` over the onion), and its caps |
//!
//! gRPC lives at the service's fixed paths, so the stream is served at the
//! root of a name of its own over clearnet (`[events] address`), and of the
//! onion service's address, over HTTP/2. The token names its network, and
//! its streams go to that network's node.
//!
//! Each stream carries a token as `authorization: Bearer`: the same token
//! the mint issues for MCP and JSON-RPC ([`crate::mcp`]). The gateway
//! checks it, charges it, and opens the stream at the node under its own
//! token for that node, which holds `stream:subscribe` and `stream:watch`
//! only. The node never sees a visitor's token or address.
//!
//! **What is passed on.** The categories [`CATEGORIES`] (the mempool's
//! entries and exits, blocks connected and disconnected, heartbeats), a
//! resume cursor at most `max_replay_blocks` below the tip, and watches on
//! scripts (by scripthash), at most `max_watches` a stream. Nothing else
//! of the request reaches the node: no silent-payment tweaks or scan keys,
//! no node health events (they describe the host), no outpoint,
//! transaction, descriptor or prefix watches, and no historical rescans.
//! A watch message the site does not pass on is answered in the stream the
//! way the node answers one it refuses ([`judge`]), so the SDKs see a
//! rejection rather than silence. A kind of message or event this code
//! does not know (a newer node's or client's) is dropped, never passed
//! on, until it is judged here.
//!
//! **What comes back.** Events of the kinds above, with what describes the
//! node's process taken out ([`sanitize`]): the node's ID and region, its
//! uptime (in the stamp and in heartbeats), and the wall clock below the
//! second. The node's version, schema and head cursor headers, which the
//! SDKs check, are passed on; no other header is.
//!
//! **Limits.** A stream's open is charged to the token (`[limits]
//! events_opens`) and to one bucket per network for every token
//! (`events_opens_global`); a token may have `token_streams` open, and
//! every token together `max_streams`, on each listener. Each message on a
//! watch stream is charged to the token (`events_controls`). Over a bucket
//! is a strike in the token table, shared with MCP and JSON-RPC: a token
//! that keeps going over is dropped, and its open streams end.
//!
//! Nothing here logs a token, a script, a cursor or a client address.

// tonic's `Status` is the error the service's methods return; boxing it
// here would only unbox it again at each of them.
#![allow(clippy::result_large_err)]

use std::collections::{HashSet, VecDeque};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use satd_events_proto::v1 as pb;
use satd_events_proto::v1::node_event_stream_client::NodeEventStreamClient;
use satd_events_proto::v1::node_event_stream_server::{NodeEventStream, NodeEventStreamServer};
use serde_json::json;
use tokio::sync::mpsc;
use tonic::metadata::{Ascii, MetadataMap, MetadataValue};
use tonic::transport::Channel;
use tonic::{Code, Status, Streaming};

use crate::config::{Config, EventsConfig, Limits};
use crate::http::{AppState, Side};
use crate::limit::Decision;
use crate::mcp::endpoint::{EventsDenied, EventsHold, Rate, Tb};
use crate::mcp::{TokenInfo, TokenRefusal};

/// The service's gRPC name, and the paths of its two methods.
pub const SERVICE: &str = "satd.events.v1.NodeEventStream";
pub const SUBSCRIBE_PATH: &str = "/satd.events.v1.NodeEventStream/Subscribe";
pub const WATCH_PATH: &str = "/satd.events.v1.NodeEventStream/Watch";

/// The categories passed on: the mempool (1), the chain (2) and heartbeats
/// (4). Not BIP 352 tweaks (8) nor the node's health (16).
pub const CATEGORIES: u32 = 1 | 2 | 4;

/// The categories by name, for the pages.
pub const CATEGORY_NAMES: [&str; 3] = ["mempool", "chain", "heartbeat"];

/// The node's response headers passed on: its version and schema, which
/// the SDKs check before they read a stream, and the head cursor they
/// resume from.
pub const PASSED_HEADERS: [&str; 3] = ["satd-version", "satd-events-schema", "satd-head-cursor"];

/// The node's events gRPC server, and the gateway's token for it: shared by
/// both listeners.
#[derive(Debug, Clone)]
pub struct NodeEvents {
    pub network: String,
    client: NodeEventStreamClient<Channel>,
    auth: MetadataValue<Ascii>,
}

impl NodeEvents {
    /// The node's client, connected on first use, so a node that is down
    /// at startup does not stop the gateway.
    pub fn new(config: &crate::config::EventsEndpointConfig) -> Result<Self, String> {
        let token = std::fs::read_to_string(&config.token_file)
            .map_err(|e| format!("{}: {e}", config.token_file.display()))?;
        let token = token.trim();
        if token.is_empty() {
            return Err(format!("{}: empty", config.token_file.display()));
        }
        let auth = format!("Bearer {token}")
            .parse()
            .map_err(|_| format!("{}: not a token", config.token_file.display()))?;
        let channel = tonic::transport::Endpoint::from_shared(config.url.clone())
            .map_err(|e| format!("{}: {e}", config.url))?
            .connect_timeout(Duration::from_secs(3))
            .http2_keep_alive_interval(Duration::from_secs(30))
            .keep_alive_timeout(Duration::from_secs(20))
            .keep_alive_while_idle(true)
            .connect_lazy();
        Ok(Self {
            network: config.network.clone(),
            client: NodeEventStreamClient::new(channel),
            auth,
        })
    }

    fn request<T>(&self, message: T) -> tonic::Request<T> {
        let mut request = tonic::Request::new(message);
        request
            .metadata_mut()
            .insert("authorization", self.auth.clone());
        request
    }
}

/// One network's stream on one listener: its node, and the bucket every
/// token's opens there share.
#[derive(Debug)]
pub struct EventsNetwork {
    node: NodeEvents,
    opens_global: Mutex<Tb>,
    controls_global: Mutex<Tb>,
}

impl EventsNetwork {
    pub fn network(&self) -> &str {
        &self.node.network
    }
}

/// One listener's event stream, when any network serves one.
#[derive(Debug)]
pub struct EventsState {
    pub networks: Vec<EventsNetwork>,
    /// Where clients reach the stream from this listener, for the pages:
    /// `https://<address>` on clearnet, the onion's own on the onion.
    pub url: Option<String>,
    pub max_streams: usize,
    pub token_streams: u32,
    pub max_watches: usize,
    pub max_replay_blocks: u32,
    pub max_message_bytes: usize,
    /// How often an open stream checks its token.
    pub check_every: Duration,
    opens_global: Rate,
    controls_global: Rate,
    /// Streams open on this listener, every token's together.
    streams: Arc<AtomicUsize>,
}

impl EventsState {
    /// `None` when no network serves the stream.
    pub fn new(config: &Config, nodes: &[NodeEvents], side: Side) -> Option<Self> {
        let events: &EventsConfig = config.events.as_ref().filter(|e| !e.endpoints.is_empty())?;
        let limits: &Limits = &config.limits;
        let now = Instant::now();
        let url = match side {
            Side::Clearnet => events.address.as_ref().map(|a| format!("https://{a}")),
            Side::Onion => config
                .onion
                .as_ref()
                .and_then(|o| o.address.as_ref())
                .map(|a| format!("http://{a}")),
        };
        Some(Self {
            networks: nodes
                .iter()
                .map(|node| EventsNetwork {
                    node: node.clone(),
                    opens_global: Mutex::new(Tb::full(limits.events_opens_global.into(), now)),
                    controls_global: Mutex::new(Tb::full(
                        limits.events_controls_global.into(),
                        now,
                    )),
                })
                .collect(),
            url,
            max_streams: events.max_streams,
            token_streams: events.token_streams,
            max_watches: events.max_watches,
            max_replay_blocks: events.max_replay_blocks,
            max_message_bytes: events.max_message_bytes,
            check_every: Duration::from_secs(events.check_secs),
            opens_global: limits.events_opens_global.into(),
            controls_global: limits.events_controls_global.into(),
            streams: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn network(&self, network: &str) -> Option<&EventsNetwork> {
        self.networks.iter().find(|n| n.network() == network)
    }

    /// Charge one message the node prices (a watch added, a watch-set, a
    /// cursor) to the bucket every token's share on `network`: the node
    /// charges each to the gateway's one token there.
    fn take_control(&self, network: &str, now: Instant) -> Result<(), Duration> {
        let Some(net) = self.network(network) else {
            return Ok(());
        };
        net.controls_global
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(self.controls_global, 1.0, now)
    }

    /// Give back a message [`take_control`](Self::take_control) charged that
    /// was answered here, not sent.
    fn give_control(&self, network: &str) {
        if let Some(net) = self.network(network) {
            net.controls_global
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .give(self.controls_global, 1.0);
        }
    }

    /// Streams open on this listener now.
    pub fn streams_open(&self) -> usize {
        self.streams.load(Ordering::SeqCst)
    }
}

/// The gRPC service the router mounts at [`SUBSCRIBE_PATH`] and
/// [`WATCH_PATH`].
pub fn service(state: Arc<AppState>) -> Option<NodeEventStreamServer<Proxy>> {
    let max = state.events.as_ref()?.max_message_bytes;
    Some(NodeEventStreamServer::new(Proxy { state }).max_decoding_message_size(max))
}

/// What a page or `GET /api/v1/{network}/events` says of a network's
/// stream.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EventsInfo {
    /// Served for the network, at an address this listener can name.
    pub offered: bool,
    pub url: String,
    /// The onion service's address for the network's stream,
    /// `http://<onion>`, on both listeners: where `[onion] address` is set
    /// and the network's stream is served. Empty otherwise. On the onion
    /// listener it is `url` again.
    pub onion_url: String,
    pub categories: Vec<&'static str>,
    pub max_watches: usize,
    pub token_streams: u32,
    pub max_streams: usize,
    pub max_replay_blocks: u32,
}

impl EventsInfo {
    pub fn of(state: &AppState, network: &str) -> Self {
        let events = state.events.as_ref();
        let url = events.and_then(|e| e.url.clone());
        let served = events.is_some_and(|e| e.network(network).is_some());
        let onion_url = match &state.site_onion {
            Some(onion) if served => format!("http://{onion}"),
            _ => String::new(),
        };
        EventsInfo {
            offered: url.is_some() && served,
            url: url.unwrap_or_default(),
            onion_url,
            categories: CATEGORY_NAMES.to_vec(),
            max_watches: events.map_or(0, |e| e.max_watches),
            token_streams: events.map_or(0, |e| e.token_streams),
            max_streams: events.map_or(0, |e| e.max_streams),
            max_replay_blocks: events.map_or(0, |e| e.max_replay_blocks),
        }
    }

    /// How a page offers the stream, for its `events_reach`: `direct` where
    /// this listener serves it at a name of its own (clearnet's, over TLS),
    /// `onion` where this listener is the onion and serves it, `tor` where
    /// only the onion serves it (clearnet without `[events] address`), and
    /// `no` where neither does.
    pub fn reach(&self) -> &'static str {
        if self.offered {
            if self.url == self.onion_url {
                "onion"
            } else {
                "direct"
            }
        } else if !self.onion_url.is_empty() {
            "tor"
        } else {
            "no"
        }
    }
}

/// `GET /api/v1/{network}/events`.
pub async fn info(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "no such network"})),
        )
            .into_response();
    }
    let info = EventsInfo::of(&state, &network);
    let mut response = Json(json!({
        "network": network,
        "offered": info.offered,
        "url": info.url,
        "onion_url": info.onion_url,
        "categories": info.categories,
        "max_watches": info.max_watches,
        "token_streams": info.token_streams,
        "max_streams": info.max_streams,
        "max_replay_blocks": info.max_replay_blocks,
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// A refusal with how long to wait, in the message and as `retry-after`
/// (seconds) in the trailers.
fn wait_status(code: Code, message: String, wait: Duration) -> Status {
    let secs = wait.as_secs_f64().ceil().max(1.0) as u64;
    let mut metadata = MetadataMap::new();
    if let Ok(v) = secs.to_string().parse() {
        metadata.insert("retry-after", v);
    }
    Status::with_metadata(code, message, metadata)
}

/// The node's refusal or failure, as the client is told it: the code, and
/// the node's text only where it is about the client's own request.
pub fn node_status(status: &Status) -> Status {
    match status.code() {
        // The gateway's own token: the site's doing, not the client's.
        Code::Unauthenticated | Code::PermissionDenied => {
            tracing::warn!(
                code = ?status.code(),
                "the node refused the gateway's events token: check [[events.endpoint]] token_file \
                 (stream:subscribe and stream:watch)"
            );
            Status::unavailable("the site's event stream is not available: try again later")
        }
        Code::ResourceExhausted => {
            Status::resource_exhausted("the node is at its limit for streams: try again later")
        }
        Code::InvalidArgument | Code::OutOfRange | Code::FailedPrecondition => {
            let text: String = status.message().chars().take(200).collect();
            let text = if text.contains('/') || text.contains('\\') {
                "the node refused the request".to_owned()
            } else {
                text
            };
            Status::new(status.code(), text)
        }
        Code::Cancelled => Status::cancelled("the stream was cancelled"),
        Code::Unimplemented => Status::unimplemented("the node does not serve this"),
        _ => Status::unavailable("the node's event stream is unavailable: try again shortly"),
    }
}

/// Take out of an event what describes the node's process, and drop the
/// kinds this site does not pass on. `watch` is the stream's watch-set,
/// for the node's answers about it.
pub fn sanitize(
    mut event: pb::NodeEvent,
    watch: Option<&Mutex<WatchSet>>,
) -> Option<pb::NodeEvent> {
    use pb::node_event::Body;
    let body = event.body.as_mut()?;
    match body {
        Body::Mempool(_) | Body::Chain(_) | Body::ScriptMatched(_) | Body::Lagged(_) => {}
        Body::SetCursorResult(_) => {}
        Body::Heartbeat(h) => h.uptime_ns = 0,
        Body::SetWatchSetResult(result) => {
            let watch = watch?;
            let rejected = matches!(
                result.outcome,
                Some(pb::watch_set_result::Outcome::Rejected(_))
            );
            watch
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .settle(rejected);
            // The node's quota is every visitor's together: its numbers are
            // not this stream's to see.
            if let Some(pb::watch_set_result::Outcome::Rejected(r)) = &mut result.outcome
                && r.reason == pb::watch_set_rejected::Reason::QuotaExceeded as i32
            {
                r.required = 0;
                r.quota = 0;
            }
        }
        Body::WatchAddRejected(r) => {
            watch?;
            if r.reason == pb::watch_add_rejected::Reason::QuotaExceeded as i32 {
                r.required = 0;
                r.held = 0;
                r.quota = 0;
            }
        }
        // The node's health (it is never asked for), tweaks, and watches
        // this site never registers.
        Body::Status(_)
        | Body::BlockTweaks(_)
        | Body::MempoolTweak(_)
        | Body::OutpointSpent(_)
        | Body::TxidMatched(_)
        | Body::TxidReplaced(_)
        | Body::TxidEvicted(_)
        | Body::TxidUnconfirmed(_)
        | Body::TxidDepthReached(_)
        | Body::TxidFinalized(_)
        | Body::PrefixMatched(_)
        | Body::SilentPaymentMatched(_)
        | Body::RescanResult(_)
        | Body::RescanComplete(_) => return None,
    }
    if let Some(stamp) = &mut event.stamp {
        stamp.node_id.clear();
        stamp.region.clear();
        stamp.edge_seen_at_ns = 0;
        stamp.edge_wall_ns -= stamp.edge_wall_ns % 1_000_000_000;
    }
    Some(event)
}

/// What a watch stream watches, as the gateway counts it. It counts what
/// the client asked for, so it is never less than what the node holds: a
/// set the node refuses is counted with the one it kept until its answer
/// comes.
#[derive(Debug, Default)]
pub struct WatchSet {
    scripts: HashSet<[u8; 32]>,
    /// The scripts each `SetWatchSet` the node has not answered yet
    /// replaced, oldest first.
    before: VecDeque<HashSet<[u8; 32]>>,
    /// The node's categories as of the oldest change not yet answered (0:
    /// its default, all).
    applied: u32,
    /// The category changes since, in the order sent: each with whether
    /// the node took it (a `SetCategories` always; a `SetWatchSet` when its
    /// answer says so), refused it, or has not answered yet.
    changes: VecDeque<(u32, Taken)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    Yes,
    No,
    Pending,
}

impl WatchSet {
    pub fn len(&self) -> usize {
        self.scripts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    /// The node answered the oldest `SetWatchSet`: a refused one leaves the
    /// set it kept watched, so those count again.
    fn settle(&mut self, rejected: bool) {
        if let Some(scripts) = self.before.pop_front()
            && rejected
        {
            self.scripts.extend(scripts);
        }
        // Sets are answered in the order sent: this answers the oldest one
        // pending.
        if let Some(change) = self.changes.iter_mut().find(|c| c.1 == Taken::Pending) {
            change.1 = if rejected { Taken::No } else { Taken::Yes };
        }
        while let Some(&(mask, taken)) = self.changes.front() {
            match taken {
                Taken::Pending => break,
                Taken::Yes => self.applied = mask,
                Taken::No => {}
            }
            self.changes.pop_front();
        }
    }

    /// The categories the node streams if every set not yet answered is
    /// taken: the last change not refused.
    fn categories(&self) -> u32 {
        self.changes
            .iter()
            .rev()
            .find(|c| c.1 != Taken::No)
            .map_or(self.applied, |c| c.0)
    }

    /// A change of categories sent to the node.
    fn change(&mut self, mask: u32, taken: Taken) {
        if self.changes.is_empty() && taken == Taken::Yes {
            self.applied = mask;
        } else {
            self.changes.push_back((mask, taken));
        }
    }
}

/// What to do with a message a client sent on a watch stream.
#[derive(Debug, PartialEq)]
pub enum Judged {
    /// Send it to the node, as given.
    Forward(pb::SubscribeControl),
    /// Answer the client in the stream; nothing reaches the node.
    Answer(pb::NodeEvent),
    /// Nothing to do: removing what was never added, or a kind this code
    /// does not know.
    Ignore,
}

/// The limits [`judge`] applies.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    pub max_watches: usize,
    pub max_replay_blocks: u32,
    /// The network's tip.
    pub tip: u64,
}

/// The scripthashes of a message that are scripthashes: 32 bytes each.
fn scripthashes(list: &[Vec<u8>]) -> impl Iterator<Item = [u8; 32]> + '_ {
    list.iter()
        .filter_map(|h| <[u8; 32]>::try_from(h.as_slice()).ok())
}

fn answer(body: pb::node_event::Body) -> pb::NodeEvent {
    pb::NodeEvent {
        schema_version: satd_events_proto::SCHEMA_VERSION,
        body: Some(body),
        ..Default::default()
    }
}

/// A watch the site does not offer, refused as the node refuses a watch
/// the token may not add.
fn not_offered(kind: pb::watch_add_rejected::Kind) -> pb::WatchAddRejected {
    pb::WatchAddRejected {
        kind: kind as i32,
        reason: pb::watch_add_rejected::Reason::PermissionDenied as i32,
        ..Default::default()
    }
}

/// The categories a client asked for, as passed on: those this site
/// offers, or `None` when it asked for none of them (zero asks for all).
pub fn categories(asked: u32) -> Option<u32> {
    match asked {
        0 => Some(CATEGORIES),
        _ => Some(asked & CATEGORIES).filter(|c| *c != 0),
    }
}

/// Whether a cursor at `height` is within the replay this site allows.
fn replayable(height: u32, caps: &Caps) -> bool {
    caps.tip.saturating_sub(u64::from(height)) <= u64::from(caps.max_replay_blocks)
}

/// Judge one message from a client's watch stream, and count its scripts.
pub fn judge(control: pb::SubscribeControl, watch: &mut WatchSet, caps: &Caps) -> Judged {
    use pb::subscribe_control::Msg;
    use pb::watch_add_rejected::{Kind, Reason};
    let Some(msg) = control.msg else {
        return Judged::Ignore;
    };
    match msg {
        Msg::SetCursor(ref set) => match &set.cursor {
            Some(c) if !replayable(c.height, caps) => Judged::Answer(answer(
                pb::node_event::Body::SetCursorResult(pb::SetCursorResult {
                    outcome: Some(pb::set_cursor_result::Outcome::Rejected(
                        pb::CursorRejected {
                            reason: pb::cursor_rejected::Reason::NoSource as i32,
                            current_head: None,
                        },
                    )),
                }),
            )),
            // An empty cursor is the node's to refuse.
            _ => Judged::Forward(pb::SubscribeControl { msg: Some(msg) }),
        },
        Msg::SetCategories(set) => match categories(set.categories) {
            Some(c) => {
                watch.change(c, Taken::Yes);
                Judged::Forward(pb::SubscribeControl {
                    msg: Some(Msg::SetCategories(pb::SetCategories { categories: c })),
                })
            }
            None => Judged::Ignore,
        },
        Msg::SetWatchOptions(_) => Judged::Forward(pb::SubscribeControl { msg: Some(msg) }),
        Msg::AddScripts(ref add) => {
            let new: HashSet<[u8; 32]> = scripthashes(&add.scripthashes)
                .filter(|h| !watch.scripts.contains(h))
                .collect();
            let reach = watch.scripts.len() + new.len();
            if reach > caps.max_watches {
                return Judged::Answer(answer(pb::node_event::Body::WatchAddRejected(
                    pb::WatchAddRejected {
                        kind: Kind::Scripts as i32,
                        reason: Reason::CapExceeded as i32,
                        required: reach as u64,
                        held: watch.scripts.len() as u64,
                        quota: caps.max_watches as u64,
                        scripthashes: new.into_iter().map(|h| h.to_vec()).collect(),
                        ..Default::default()
                    },
                )));
            }
            watch.scripts.extend(new);
            Judged::Forward(pb::SubscribeControl { msg: Some(msg) })
        }
        Msg::RemoveScripts(ref remove) => {
            for h in scripthashes(&remove.scripthashes) {
                watch.scripts.remove(&h);
            }
            Judged::Forward(pb::SubscribeControl { msg: Some(msg) })
        }
        Msg::SetWatchSet(mut set) => {
            let reject = |reason: pb::watch_set_rejected::Reason, required: u64, quota: u64| {
                Judged::Answer(answer(pb::node_event::Body::SetWatchSetResult(
                    pb::WatchSetResult {
                        outcome: Some(pb::watch_set_result::Outcome::Rejected(
                            pb::WatchSetRejected {
                                reason: reason as i32,
                                required,
                                quota,
                            },
                        )),
                    },
                )))
            };
            // Only scripts: a set with anything else is refused whole, as
            // the node refuses one it cannot read.
            if !set.outpoints.is_empty()
                || !set.descriptors.is_empty()
                || !set.prefixes.is_empty()
                || !set.lifecycles.is_empty()
                || !set.depth_alarms.is_empty()
                || !set.silent_payments.is_empty()
            {
                return reject(pb::watch_set_rejected::Reason::Malformed, 0, 0);
            }
            let scripts: HashSet<[u8; 32]> = scripthashes(&set.scripthashes).collect();
            if scripts.len() > caps.max_watches {
                return reject(
                    pb::watch_set_rejected::Reason::CapExceeded,
                    scripts.len() as u64,
                    caps.max_watches as u64,
                );
            }
            set.categories = categories(set.categories).unwrap_or(match watch.categories() {
                0 => CATEGORIES,
                c => c,
            });
            watch.change(set.categories, Taken::Pending);
            let replaced = std::mem::replace(&mut watch.scripts, scripts);
            watch.before.push_back(replaced);
            Judged::Forward(pb::SubscribeControl {
                msg: Some(Msg::SetWatchSet(set)),
            })
        }
        Msg::RescanBlocks(_) => Judged::Answer(answer(pb::node_event::Body::RescanResult(
            pb::RescanResult {
                outcome: Some(pb::rescan_result::Outcome::Rejected(pb::RescanRejected {
                    reason: pb::rescan_rejected::Reason::NoSource as i32,
                    tip_height: u32::try_from(caps.tip).unwrap_or(u32::MAX),
                })),
            },
        ))),
        Msg::AddOutpoints(add) => {
            let mut r = not_offered(Kind::Outpoints);
            r.outpoints = add.outpoints;
            Judged::Answer(answer(pb::node_event::Body::WatchAddRejected(r)))
        }
        Msg::AddTransactions(add) => {
            // Depth alarms are echoed as the node echoes an over-cap set of
            // them: not at all.
            let r = if add.min_depths.is_empty() {
                let mut r = not_offered(Kind::Transactions);
                r.txids = add.txids;
                r
            } else {
                not_offered(Kind::DepthAlarms)
            };
            Judged::Answer(answer(pb::node_event::Body::WatchAddRejected(r)))
        }
        Msg::AddDescriptor(add) => {
            let mut r = not_offered(Kind::Descriptor);
            r.descriptor = add.descriptor;
            r.gap_limit = add.gap_limit;
            r.start = add.start;
            Judged::Answer(answer(pb::node_event::Body::WatchAddRejected(r)))
        }
        Msg::AddScriptPrefixes(add) => {
            let mut r = not_offered(Kind::ScriptPrefixes);
            r.prefixes = add.prefixes;
            Judged::Answer(answer(pb::node_event::Body::WatchAddRejected(r)))
        }
        // Never passed on, and never echoed: a target carries its scan
        // secret.
        Msg::AddSilentPayments(_) => Judged::Answer(answer(
            pb::node_event::Body::WatchAddRejected(not_offered(Kind::SilentPayments)),
        )),
        Msg::RemoveOutpoints(_)
        | Msg::RemoveTransactions(_)
        | Msg::RemoveDescriptor(_)
        | Msg::RemoveScriptPrefixes(_)
        | Msg::RemoveSilentPayments(_) => Judged::Ignore,
    }
}

/// Whether the node charges a message to the gateway's token: a watch
/// added, a watch-set, a cursor.
pub fn priced(control: &pb::SubscribeControl) -> bool {
    use pb::subscribe_control::Msg;
    matches!(
        control.msg,
        Some(Msg::AddScripts(_) | Msg::SetWatchSet(_) | Msg::SetCursor(_))
    )
}

/// The answer to a priced message when everyone's bucket is empty: in the
/// stream where the protocol has a word for it, else the stream ends.
pub fn busy_answer(
    control: &pb::SubscribeControl,
    wait: Duration,
) -> Result<pb::NodeEvent, Status> {
    use pb::subscribe_control::Msg;
    let secs = u32::try_from(wait.as_secs_f64().ceil().max(1.0) as u64).unwrap_or(u32::MAX);
    match &control.msg {
        Some(Msg::AddScripts(add)) => Ok(answer(pb::node_event::Body::WatchAddRejected(
            pb::WatchAddRejected {
                kind: pb::watch_add_rejected::Kind::Scripts as i32,
                reason: pb::watch_add_rejected::Reason::RateLimited as i32,
                retry_after_secs: secs,
                scripthashes: add.scripthashes.clone(),
                ..Default::default()
            },
        ))),
        Some(Msg::SetCursor(_)) => Ok(answer(pb::node_event::Body::SetCursorResult(
            pb::SetCursorResult {
                outcome: Some(pb::set_cursor_result::Outcome::Rejected(
                    pb::CursorRejected {
                        reason: pb::cursor_rejected::Reason::RateLimited as i32,
                        current_head: None,
                    },
                )),
            },
        ))),
        _ => Err(wait_status(
            Code::ResourceExhausted,
            "the site's event stream is at its limit for everyone: try again later".into(),
            wait,
        )),
    }
}

/// Judge a `Subscribe` request: the one passed on, or why it is refused.
pub fn judge_subscribe(
    asked: &pb::SubscribeRequest,
    caps: &Caps,
) -> Result<pb::SubscribeRequest, Status> {
    // A category this site does not offer is said, not dropped: the stream
    // would otherwise lack what was asked for without a word.
    if asked.categories & !CATEGORIES != 0 {
        return Err(Status::invalid_argument(
            "this site streams the mempool (1), chain (2) and heartbeat (4) categories only",
        ));
    }
    let categories = categories(asked.categories).unwrap_or(CATEGORIES);
    let tweaks = asked.tweak_dust_limit.unwrap_or(0) != 0
        || asked.tweaks_only.unwrap_or(false)
        || asked.mempool_tweaks.unwrap_or(false)
        || asked.tweak_outputs.unwrap_or(false)
        || asked.tweak_unspent_only.unwrap_or(false);
    if tweaks {
        return Err(Status::invalid_argument(
            "this site does not stream silent-payment tweaks",
        ));
    }
    if let Some(c) = &asked.from_cursor
        && !replayable(c.height, caps)
    {
        return Err(Status::out_of_range(format!(
            "this site replays at most {} blocks below the tip ({}): resume from a later cursor, \
             or rebuild what came before from your own node",
            caps.max_replay_blocks, caps.tip
        )));
    }
    Ok(pb::SubscribeRequest {
        categories,
        since_seq: asked.since_seq,
        from_cursor: asked.from_cursor,
        ..Default::default()
    })
}

/// What an open stream holds, given back when it goes: the token's place
/// and the listener's.
struct Held {
    _hold: EventsHold,
    streams: Arc<AtomicUsize>,
    /// The stream as the traffic counters count it open, once the node
    /// has opened it.
    _counted: Option<crate::metrics::OpenStream>,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.streams.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A stream opened for a token: its network's node, and what it holds.
struct Opened<'a> {
    net: &'a EventsNetwork,
    info: TokenInfo,
    held: Held,
    caps: Caps,
}

/// What a stream checks of its token as events pass: dropped, or expired
/// on its network's chain, ends it.
#[derive(Clone)]
struct Still {
    state: Arc<AppState>,
    info: TokenInfo,
}

impl Still {
    fn check(&self) -> Result<(), Status> {
        let Some(mcp) = self.state.mcp.as_ref() else {
            return Ok(());
        };
        if mcp
            .endpoint
            .as_ref()
            .is_some_and(|t| t.is_dropped(&self.info.id))
        {
            return Err(dropped());
        }
        let tip = mcp.tip_height(&self.info.network).unwrap_or(0);
        let highest = mcp.highest_tip(&self.info.network).unwrap_or(0);
        if tip.max(highest) > self.info.expiry_height {
            return Err(Status::unauthenticated(format!(
                "this token expired at block {}: mint a new one",
                self.info.expiry_height
            )));
        }
        Ok(())
    }
}

fn dropped() -> Status {
    Status::permission_denied(
        "this token kept going over its limits and has been dropped: mint a new one",
    )
}

/// The service behind both paths.
#[derive(Clone)]
pub struct Proxy {
    state: Arc<AppState>,
}

impl Proxy {
    /// Check a stream's token, and charge its open: the network it is for,
    /// or the refusal.
    fn open<'a>(
        &'a self,
        metadata: &MetadataMap,
        extensions: &tonic::Extensions,
    ) -> Result<Opened<'a>, Status> {
        let state = &self.state;
        let Some(events) = state.events.as_ref() else {
            return Err(Status::unimplemented("this site serves no event stream"));
        };
        let (Some(mcp), Some(table)) = (
            state.mcp.as_ref(),
            state.mcp.as_ref().and_then(|m| m.endpoint.clone()),
        ) else {
            return Err(Status::unimplemented("this site serves no event stream"));
        };
        let peer = extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map_or(SocketAddr::from(([0, 0, 0, 0], 0)), |c| c.0);
        let headers = metadata.clone().into_headers();
        // A stream with no usable token, or one no token's buckets pay for,
        // costs its client's page bucket, so refusals cannot be had for
        // free.
        let cheap = |refusal: Status| -> Status {
            let key = state.client_key(peer, &headers);
            match state.limiter.check(key) {
                Decision::Allowed => refusal,
                Decision::Limited { retry_after } => wait_status(
                    Code::ResourceExhausted,
                    "this client is over its request limit".into(),
                    retry_after,
                ),
            }
        };
        let Some(token) = crate::mcp::endpoint::bearer(&headers) else {
            return Err(cheap(Status::unauthenticated(
                "this stream needs a token, sent as authorization: Bearer <token>: mint one on \
                 this site's MCP page",
            )));
        };
        // The token names its network: try the first served, and follow
        // what the refusal says the token is for.
        let first = events.networks.first().map_or("", |n| n.network());
        let check = |network: &str| {
            let tip = mcp.tip_height(network).unwrap_or(0);
            mcp.verify_token(network, token, tip)
        };
        let verified = match check(first) {
            Err(TokenRefusal::OtherNetwork { token: theirs, .. }) => {
                if events.network(&theirs).is_none() {
                    return Err(cheap(Status::permission_denied(format!(
                        "this site serves no event stream for {theirs}"
                    ))));
                }
                check(&theirs)
            }
            other => other,
        };
        let info = verified.map_err(|refusal| {
            cheap(Status::unauthenticated(format!(
                "{} ({})",
                refusal,
                refusal.reason()
            )))
        })?;
        let Some(net) = events.network(&info.network) else {
            return Err(cheap(Status::permission_denied(format!(
                "this site serves no event stream for {}",
                info.network
            ))));
        };
        let Some(tip) = mcp.tip_height(&info.network) else {
            return Err(Status::unavailable(
                "the site does not know the chain's tip yet: try again shortly",
            ));
        };

        let now = Instant::now();
        let hold = match table.admit_events(&info, now) {
            Ok(hold) => hold,
            Err(EventsDenied::Dropped { before: true }) => return Err(cheap(dropped())),
            Err(EventsDenied::Dropped { before: false }) => return Err(dropped()),
            Err(EventsDenied::TableFull) => {
                return Err(cheap(wait_status(
                    Code::Unavailable,
                    "the site is tracking as many tokens as it can: try again later".into(),
                    Duration::from_secs(60),
                )));
            }
            Err(EventsDenied::Limited { wait }) => {
                return Err(wait_status(
                    Code::ResourceExhausted,
                    format!(
                        "this token is opening streams faster than its limit: wait {} s",
                        wait.as_secs_f64().ceil()
                    ),
                    wait,
                ));
            }
            Err(EventsDenied::Streams) => {
                return Err(Status::resource_exhausted(format!(
                    "this token has {} streams open already: close one first",
                    events.token_streams
                )));
            }
        };
        // Everyone's limits last, so a token over its own spends nothing of
        // them. A refusal here is the site's doing: the token gets its open
        // back.
        let site_busy = |wait: Duration| {
            table.refund_events_open(&info.id);
            wait_status(
                Code::ResourceExhausted,
                "the site's event stream is at its limit for everyone: try again later".into(),
                wait,
            )
        };
        if events.streams.fetch_add(1, Ordering::SeqCst) >= events.max_streams {
            events.streams.fetch_sub(1, Ordering::SeqCst);
            drop(hold);
            return Err(site_busy(Duration::from_secs(30)));
        }
        let held = Held {
            _hold: hold,
            streams: events.streams.clone(),
            _counted: None,
        };
        let refused = net
            .opens_global
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(events.opens_global, 1.0, now)
            .err();
        if let Some(wait) = refused {
            drop(held);
            return Err(site_busy(wait));
        }
        Ok(Opened {
            net,
            info,
            held,
            caps: Caps {
                max_watches: events.max_watches,
                max_replay_blocks: events.max_replay_blocks,
                tip,
            },
        })
    }

    /// Count a stream the node opened, and hold it as open until it goes.
    fn count(&self, opened: &mut Opened<'_>, kind: crate::metrics::StreamKind) {
        if let Some(metrics) = &self.state.metrics {
            opened.held._counted =
                Some(metrics.stream_opened(self.state.side, &opened.info.network, kind));
        }
    }

    /// The node's answer to an open: its headers passed on, or its refusal
    /// as the client is told it. A stream the node did not open gives the
    /// token its open back.
    fn answered<T>(
        &self,
        opened: &Opened<'_>,
        answer: Result<tonic::Response<T>, Status>,
    ) -> Result<(MetadataMap, T), Status> {
        match answer {
            Ok(response) => {
                let mut passed = MetadataMap::new();
                for name in PASSED_HEADERS {
                    if let Some(v) = response.metadata().get(name) {
                        passed.insert(name, v.clone());
                    }
                }
                Ok((passed, response.into_inner()))
            }
            Err(status) => {
                if let Some(table) = self.state.mcp.as_ref().and_then(|m| m.endpoint.as_ref()) {
                    table.refund_events_open(&opened.info.id);
                }
                Err(node_status(&status))
            }
        }
    }
}

type EventStream = Pin<Box<dyn Stream<Item = Result<pb::NodeEvent, Status>> + Send>>;

fn respond(passed: MetadataMap, stream: Relay) -> tonic::Response<EventStream> {
    let mut response = tonic::Response::new(Box::pin(stream) as EventStream);
    *response.metadata_mut() = passed;
    response
}

#[tonic::async_trait]
impl NodeEventStream for Proxy {
    type SubscribeStream = EventStream;
    type WatchStream = EventStream;

    async fn subscribe(
        &self,
        request: tonic::Request<pb::SubscribeRequest>,
    ) -> Result<tonic::Response<EventStream>, Status> {
        let mut opened = self.open(request.metadata(), request.extensions())?;
        let asked = judge_subscribe(request.get_ref(), &opened.caps);
        let asked = match asked {
            Ok(asked) => asked,
            Err(status) => return Err(status),
        };
        let mut client = opened.net.node.client.clone();
        let answer = client.subscribe(opened.net.node.request(asked)).await;
        let (passed, upstream) = self.answered(&opened, answer)?;
        self.count(&mut opened, crate::metrics::StreamKind::Subscribe);
        let still = Still {
            state: self.state.clone(),
            info: opened.info.clone(),
        };
        Ok(respond(
            passed,
            Relay::new(upstream, None, None, None, still, opened.held),
        ))
    }

    async fn watch(
        &self,
        request: tonic::Request<Streaming<pb::SubscribeControl>>,
    ) -> Result<tonic::Response<EventStream>, Status> {
        let mut opened = self.open(request.metadata(), request.extensions())?;
        let mut inbound = request.into_inner();
        let (to_node, from_client) = mpsc::channel::<pb::SubscribeControl>(16);
        let mut client = opened.net.node.client.clone();
        let answer = client
            .watch(
                opened
                    .net
                    .node
                    .request(tokio_stream::wrappers::ReceiverStream::new(from_client)),
            )
            .await;
        let (passed, upstream) = self.answered(&opened, answer)?;
        self.count(&mut opened, crate::metrics::StreamKind::Watch);
        let watch = Arc::new(Mutex::new(WatchSet::default()));
        let (to_client, answers) = mpsc::channel::<Result<pb::NodeEvent, Status>>(16);
        let still = Still {
            state: self.state.clone(),
            info: opened.info.clone(),
        };
        let table = self.state.mcp.as_ref().and_then(|m| m.endpoint.clone());
        let mcp_state = self.state.clone();
        let info = opened.info.clone();
        let mut caps = opened.caps;
        let set = watch.clone();
        // The client's messages, judged one at a time, in order. Ends when
        // the client stops sending, or the stream is gone.
        let task = tokio::spawn(async move {
            loop {
                let control = match inbound.message().await {
                    Ok(Some(control)) => control,
                    // The client is done sending: the node is told the same
                    // when `to_node` goes.
                    Ok(None) => return,
                    Err(status) => {
                        let _ = to_client.send(Err(status)).await;
                        return;
                    }
                };
                if let Some(table) = &table
                    && let Err(denied) = table.charge_events_control(&info, Instant::now())
                {
                    let status = match denied {
                        EventsDenied::Limited { wait } => wait_status(
                            Code::ResourceExhausted,
                            "this token is sending stream messages faster than its limit".into(),
                            wait,
                        ),
                        _ => dropped(),
                    };
                    let _ = to_client.send(Err(status)).await;
                    return;
                }
                if let Some(tip) = mcp_state
                    .mcp
                    .as_ref()
                    .and_then(|m| m.tip_height(&info.network))
                {
                    caps.tip = tip;
                }
                // What the node prices is charged to everyone's bucket
                // first: over it, the message is refused here, the site's
                // doing and no strike.
                let priced = priced(&control);
                if priced
                    && let Some(events) = mcp_state.events.as_ref()
                    && let Err(wait) = events.take_control(&info.network, Instant::now())
                {
                    let busy = busy_answer(&control, wait);
                    let sent = match busy {
                        Ok(event) => to_client.send(Ok(event)).await.is_ok(),
                        Err(status) => {
                            let _ = to_client.send(Err(status)).await;
                            false
                        }
                    };
                    if !sent {
                        return;
                    }
                    continue;
                }
                let judged = {
                    let mut set = set
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    judge(control, &mut set, &caps)
                };
                if priced
                    && !matches!(judged, Judged::Forward(_))
                    && let Some(events) = mcp_state.events.as_ref()
                {
                    events.give_control(&info.network);
                }
                let sent = match judged {
                    Judged::Forward(control) => to_node.send(control).await.is_ok(),
                    Judged::Answer(event) => to_client.send(Ok(event)).await.is_ok(),
                    Judged::Ignore => true,
                };
                if !sent {
                    return;
                }
            }
        });
        Ok(respond(
            passed,
            Relay::new(
                upstream,
                Some(answers),
                Some(watch),
                Some(task),
                still,
                opened.held,
            ),
        ))
    }
}

/// The stream a client reads: the node's events, sanitized, with the
/// site's own answers to its watch messages between them. Dropped when
/// the client goes, which ends the stream at the node and gives back what
/// it held.
struct Relay {
    upstream: Streaming<pb::NodeEvent>,
    /// The token is checked on this tick as well as on each event, so a
    /// quiet stream ends too.
    tick: tokio::time::Interval,
    answers: Option<mpsc::Receiver<Result<pb::NodeEvent, Status>>>,
    watch: Option<Arc<Mutex<WatchSet>>>,
    task: Option<tokio::task::JoinHandle<()>>,
    still: Still,
    done: bool,
    _held: Held,
}

impl Relay {
    fn new(
        upstream: Streaming<pb::NodeEvent>,
        answers: Option<mpsc::Receiver<Result<pb::NodeEvent, Status>>>,
        watch: Option<Arc<Mutex<WatchSet>>>,
        task: Option<tokio::task::JoinHandle<()>>,
        still: Still,
        held: Held,
    ) -> Self {
        let every = still
            .state
            .events
            .as_ref()
            .map_or(Duration::from_secs(30), |e| e.check_every);
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Self {
            upstream,
            tick,
            answers,
            watch,
            task,
            still,
            done: false,
            _held: held,
        }
    }

    fn end(&mut self, status: Status) -> Poll<Option<Result<pb::NodeEvent, Status>>> {
        self.done = true;
        Poll::Ready(Some(Err(status)))
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl Stream for Relay {
    type Item = Result<pb::NodeEvent, Status>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        while self.tick.poll_tick(cx).is_ready() {
            if let Err(status) = self.still.check() {
                return self.end(status);
            }
        }
        // The site's own answers first: each follows the message it
        // answers.
        if let Some(answers) = self.answers.as_mut() {
            match answers.poll_recv(cx) {
                Poll::Ready(Some(Ok(event))) => return Poll::Ready(Some(Ok(event))),
                Poll::Ready(Some(Err(status))) => return self.end(status),
                // The client stopped sending; the node's stream goes on.
                Poll::Ready(None) => self.answers = None,
                Poll::Pending => {}
            }
        }
        loop {
            match Pin::new(&mut self.upstream).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    self.done = true;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(Err(status))) => {
                    let status = node_status(&status);
                    return self.end(status);
                }
                Poll::Ready(Some(Ok(event))) => {
                    if let Err(status) = self.still.check() {
                        return self.end(status);
                    }
                    if let Some(event) = sanitize(event, self.watch.as_deref()) {
                        return Poll::Ready(Some(Ok(event)));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
