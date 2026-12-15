//! The public MCP endpoint: the node's MCP server, read-only, for a minted
//! token.
//!
//! | Path | Network |
//! |---|---|
//! | `/mcp/` (and `/mcp` for anything but a page view) | mainnet |
//! | `/signet/mcp/`, `/testnet4/mcp/`, ... | that network |
//!
//! The node's transport is MCP's streamable HTTP, and the endpoint passes
//! it on as it is: `POST` a message and read its answer (JSON, or a stream
//! of server-sent events), `GET` a stream for the session, `DELETE` to end
//! the session. Answers stream through as the node writes them.
//!
//! Each request carries a token as `Authorization: Bearer`. The endpoint
//! checks it ([`super::McpState::verify_token`]: the MAC, the network, the
//! expiry height), charges it, and forwards the request under the
//! gateway's own token for the node, which holds `mcp:read` alone. The
//! visitor's `Authorization` never reaches the node, nor any header but
//! the transport's own (`Content-Type`, `Accept`, `Last-Event-ID` and the
//! `Mcp-*` headers).
//!
//! **Limits, per token.** A tool call (`tools/call`) is charged to a
//! bucket of its own (`[limits] mcp_calls`, 30 a minute); every other
//! request to a bucket for the rest (`mcp_requests`). Every request is also
//! charged to one bucket for all tokens (`mcp_global`). A token may have
//! `[mcp] in_flight` requests at the node at once.
//!
//! **One session per token.** A session starts with an `initialize`
//! request and is named by the node's `Mcp-Session-Id`, which the endpoint
//! ties to the token: another token cannot use it, and the token cannot
//! open a second one while it is live. A session is live while a request
//! of it is at the node (a stream open among them) and for
//! `[mcp] session_idle_secs` after the last one;
//! after that, or once the client ends it with `DELETE`, the token may
//! open another (the endpoint ends the old one at the node). A request
//! with no session (the transport's stateless form) is limited by the
//! buckets alone.
//!
//! **Dropping.** A token refused for its limits `[mcp] drop_after` times
//! within an hour is dropped from the table: every later request is
//! refused, and it must be minted again. The table is in memory: a restart
//! forgets it.
//!
//! **The token table is the RPC endpoint's too** ([`crate::rpc`]). One
//! token opens both endpoints, so both charge the one entry here: the RPC
//! endpoint its own buckets (`[limits] rpc_calls`, `rpc_broadcast`) and its
//! own count of requests at the node, never the MCP ones. The strikes and
//! the drop are shared: a token dropped for either endpoint is refused by
//! both.
//!
//! Nothing here logs a token, a session ID, a message or a client address.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::header::{
    ACCEPT, ALLOW, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, LOCATION, RETRY_AFTER,
    WWW_AUTHENTICATE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_core::Stream;
use serde_json::{Value, json};

use crate::config::{Bucket, EventsConfig, Limits, McpConfig, McpEndpointConfig, RpcConfig};
use crate::http::AppState;

use super::mint::{TokenInfo, TokenRefusal};

/// The header a session is named by.
pub const SESSION_HEADER: &str = "mcp-session-id";

/// How long a token's entry is kept once nothing uses it: the strike
/// window, so going quiet does not wipe a token's strikes early.
const ENTRY_IDLE: Duration = Duration::from_secs(3600);

/// Ending a session at the node may take this long.
const END_TIMEOUT: Duration = Duration::from_secs(10);

/// A request's own answer, once it has started, may take this long in all.
const POST_TIMEOUT: Duration = Duration::from_secs(120);

/// A stream with nothing from the node for this long is closed. The node
/// sends a keep-alive every 15 seconds.
const STREAM_READ_TIMEOUT: Duration = Duration::from_secs(90);

/// The tool list is asked for this often, and again a minute after a
/// failure.
const TOOLS_EVERY: Duration = Duration::from_secs(3600);
const TOOLS_RETRY: Duration = Duration::from_secs(60);

/// The largest tool list read from the node.
const TOOLS_MAX_BYTES: usize = 1024 * 1024;

/// A token bucket's state: `burst` at most, refilled at `rate` a second.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tb {
    tokens: f64,
    updated: Instant,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Rate {
    burst: f64,
    per_sec: f64,
}

impl From<Bucket> for Rate {
    fn from(b: Bucket) -> Self {
        Rate {
            burst: f64::from(b.burst),
            per_sec: b.per_sec(),
        }
    }
}

impl Tb {
    pub(crate) fn full(rate: Rate, now: Instant) -> Self {
        Tb {
            tokens: rate.burst,
            updated: now,
        }
    }

    /// Take `n`, or say how long until there are `n`.
    pub(crate) fn take(&mut self, rate: Rate, n: f64, now: Instant) -> Result<(), Duration> {
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f64();
        self.tokens = (self.tokens + elapsed * rate.per_sec).min(rate.burst);
        self.updated = now;
        if self.tokens >= n {
            self.tokens -= n;
            Ok(())
        } else if n > rate.burst {
            Err(Duration::from_secs(3600))
        } else {
            Err(Duration::from_secs_f64(
                (n - self.tokens) / rate.per_sec.max(f64::MIN_POSITIVE),
            ))
        }
    }

    pub(crate) fn give(&mut self, rate: Rate, n: f64) {
        self.tokens = (self.tokens + n).min(rate.burst);
    }
}

/// The endpoint's limits, from `[mcp]` and `[limits]`.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    calls: Rate,
    requests: Rate,
    global: Rate,
    strikes: Rate,
    pub calls_bucket: Bucket,
    pub session_idle: Duration,
    pub max_request_bytes: usize,
    pub max_answer_bytes: usize,
    pub in_flight: u32,
    pub max_streams: usize,
    pub max_tokens: usize,
    /// The RPC endpoint's buckets per token, and its requests one token
    /// may have at the node at once.
    rpc_calls: Rate,
    rpc_broadcast: Rate,
    pub rpc_in_flight: u32,
    /// The event stream's buckets per token, and its streams one token may
    /// have open at once.
    events_opens: Rate,
    events_controls: Rate,
    pub events_token_streams: u32,
}

impl Settings {
    pub fn new(
        mcp: &McpConfig,
        rpc: Option<&RpcConfig>,
        events: Option<&EventsConfig>,
        limits: &Limits,
    ) -> Self {
        Settings {
            events_opens: limits.events_opens.into(),
            events_controls: limits.events_controls.into(),
            events_token_streams: events.map_or(1, |e| e.token_streams),
            rpc_calls: limits.rpc_calls.into(),
            rpc_broadcast: limits.rpc_broadcast.into(),
            rpc_in_flight: rpc.map_or(1, |r| r.in_flight),
            calls: limits.mcp_calls.into(),
            requests: limits.mcp_requests.into(),
            global: limits.mcp_global.into(),
            strikes: Rate {
                burst: f64::from(mcp.drop_after),
                per_sec: f64::from(mcp.drop_after) / 3600.0,
            },
            calls_bucket: limits.mcp_calls,
            session_idle: Duration::from_secs(mcp.session_idle_secs),
            max_request_bytes: mcp.max_request_bytes,
            max_answer_bytes: mcp.max_answer_bytes,
            in_flight: mcp.in_flight,
            max_streams: mcp.max_streams,
            max_tokens: limits.max_clients,
        }
    }
}

/// A token's session.
#[derive(Debug)]
enum Slot {
    /// An `initialize` is at the node: the request with this ticket holds
    /// the slot until its answer settles it, or the request goes.
    Opening { ticket: u64 },
    Open {
        id: String,
        last_used: Instant,
        /// Its requests at the node, streams among them: the session is
        /// live while any is.
        busy: u32,
    },
}

#[derive(Debug)]
struct Entry {
    network: String,
    calls: Tb,
    requests: Tb,
    strikes: Tb,
    /// The RPC endpoint's calls, its broadcasts, and its requests at the
    /// node now.
    rpc: Tb,
    rpc_broadcast: Tb,
    rpc_in_flight: u32,
    /// The event stream's opens, its control messages, and its streams
    /// open now.
    events_opens: Tb,
    events_controls: Tb,
    events_streams: u32,
    session: Option<Slot>,
    in_flight: u32,
    last_seen: Instant,
    /// The last `initialize`'s ticket.
    tickets: u64,
}

impl Entry {
    /// Whether the table keeps the entry at `now`: something of it is at
    /// the node, or it was used within the hour.
    fn kept_at(&self, now: Instant) -> bool {
        self.in_flight > 0
            || self.rpc_in_flight > 0
            || self.events_streams > 0
            || self.session.is_some()
            || now.duration_since(self.last_seen) < ENTRY_IDLE
    }

    fn new(s: &Settings, network: &str, now: Instant) -> Self {
        Entry {
            network: network.to_owned(),
            calls: Tb::full(s.calls, now),
            requests: Tb::full(s.requests, now),
            strikes: Tb::full(s.strikes, now),
            rpc: Tb::full(s.rpc_calls, now),
            rpc_broadcast: Tb::full(s.rpc_broadcast, now),
            rpc_in_flight: 0,
            events_opens: Tb::full(s.events_opens, now),
            events_controls: Tb::full(s.events_controls, now),
            events_streams: 0,
            session: None,
            in_flight: 0,
            last_seen: now,
            tickets: 0,
        }
    }
}

#[derive(Debug, Default)]
struct Table {
    tokens: HashMap<[u8; 16], Entry>,
    /// Dropped tokens, until their expiry height on their network.
    dropped: HashMap<[u8; 16], (String, u64)>,
}

/// One network's node MCP server, and the gateway's token for it.
#[derive(Debug)]
pub struct NodeMcp {
    pub network: String,
    url: String,
    token: String,
    post: reqwest::Client,
    stream: reqwest::Client,
    tools: RwLock<Option<Arc<ToolList>>>,
}

/// The tools the node offers the gateway's token: the read-only profile.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ToolList {
    pub fetched_at: u64,
    pub tools: Vec<Tool>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Tool {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub description: String,
}

impl NodeMcp {
    pub fn new(config: &McpEndpointConfig) -> Result<Self, String> {
        let token = std::fs::read_to_string(&config.token_file)
            .map_err(|e| format!("{}: {e}", config.token_file.display()))?
            .trim()
            .to_owned();
        if token.is_empty() {
            return Err(format!("{}: empty", config.token_file.display()));
        }
        let build = |b: reqwest::ClientBuilder| {
            b.connect_timeout(Duration::from_secs(3))
                // The transport's own redirects are none; a node that
                // answered one would send the gateway's token elsewhere.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())
        };
        Ok(Self {
            network: config.network.clone(),
            url: config.url.clone(),
            token,
            post: build(reqwest::Client::builder().timeout(POST_TIMEOUT))?,
            stream: build(reqwest::Client::builder().read_timeout(STREAM_READ_TIMEOUT))?,
            tools: RwLock::new(None),
        })
    }

    pub fn tools(&self) -> Option<Arc<ToolList>> {
        self.tools
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn request(&self, client: &reqwest::Client, method: Method) -> reqwest::RequestBuilder {
        client
            .request(method, &self.url)
            .header(AUTHORIZATION, format!("Bearer {}", self.token))
    }

    /// End a session at the node. Its answer does not matter.
    async fn end_session(&self, id: &str) {
        let _ = self
            .request(&self.post, Method::DELETE)
            .header(SESSION_HEADER, id)
            .timeout(END_TIMEOUT)
            .send()
            .await;
    }

    /// One message to the node, in a session or not: the session ID its
    /// answer names, if it got that far, and the JSON-RPC message in the
    /// answer with `id`, if any. The session ID comes back even when the
    /// rest fails, so a session the node made can be ended.
    async fn send(
        &self,
        session: Option<&str>,
        body: &Value,
        id: Option<u64>,
    ) -> (Option<String>, Result<Option<Value>, String>) {
        let mut request = self
            .request(&self.post, Method::POST)
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream")
            .header("mcp-protocol-version", TOOLS_PROTOCOL)
            .body(body.to_string());
        if let Some(s) = session {
            request = request.header(SESSION_HEADER, s);
        }
        let mut response = match request.send().await {
            Ok(r) => r,
            Err(e) => return (None, Err(e.without_url().to_string())),
        };
        let session = response
            .headers()
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if !response.status().is_success() {
            return (session, Err(format!("HTTP {}", response.status().as_u16())));
        }
        let Some(id) = id else {
            return (session, Ok(None));
        };
        let mut bytes = Vec::new();
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(e) => return (session, Err(e.without_url().to_string())),
            };
            if bytes.len() + chunk.len() > TOOLS_MAX_BYTES {
                return (session, Err(format!("answer over {TOOLS_MAX_BYTES} bytes")));
            }
            bytes.extend_from_slice(&chunk);
            // A stream of events stays open until its answer has been sent:
            // stop at the answer.
            if let Some(found) = find_answer(&bytes, id) {
                return (session, Ok(Some(found)));
            }
        }
        let found = find_answer(&bytes, id);
        (session, Ok(found))
    }

    /// Ask the node for its tool list, as a client would: a session of its
    /// own, `tools/list`, and the session's end.
    pub async fn fetch_tools(&self) -> Result<ToolList, String> {
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": TOOLS_PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "satd-site", "version": env!("CARGO_PKG_VERSION")}}});
        let (session, answer) = self.send(None, &init, Some(1)).await;
        // From here the session the node made, if any, is ended whatever
        // happens, a failure reading the initialize's answer included.
        let result = async {
            let answer = answer?.ok_or("no answer to initialize")?;
            if let Some(e) = answer.get("error") {
                return Err(format!("initialize: {e}"));
            }
            let s = session.as_deref();
            self.send(
                s,
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                None,
            )
            .await
            .1?;
            let mut tools = Vec::new();
            let mut cursor: Option<String> = None;
            for page in 0..20u64 {
                let mut params = json!({});
                if let Some(c) = &cursor {
                    params["cursor"] = json!(c);
                }
                let id = 2 + page;
                let answer = self
                    .send(
                        s,
                        &json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": params}),
                        Some(id),
                    )
                    .await
                    .1?;
                let result = answer
                    .as_ref()
                    .and_then(|a| a.get("result"))
                    .ok_or("no tools/list result")?;
                for t in result
                    .get("tools")
                    .and_then(Value::as_array)
                    .ok_or("no tools")?
                {
                    let Some(name) = t.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    tools.push(Tool {
                        name: name.to_owned(),
                        title: t.get("title").and_then(Value::as_str).map(str::to_owned),
                        description: t
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    });
                }
                cursor = result
                    .get("nextCursor")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if cursor.is_none() {
                    break;
                }
            }
            tools.sort_by(|a, b| a.name.cmp(&b.name));
            Ok::<_, String>(tools)
        }
        .await;
        if let Some(s) = &session {
            self.end_session(s).await;
        }
        Ok(ToolList {
            fetched_at: unix_now(),
            tools: result?,
        })
    }

    /// Keep the tool list current: at once, then hourly; a minute after a
    /// failure.
    pub async fn run(self: Arc<Self>) {
        loop {
            let wait = match self.fetch_tools().await {
                Ok(list) => {
                    *self
                        .tools
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(list));
                    TOOLS_EVERY
                }
                Err(e) => {
                    tracing::warn!(network = %self.network, error = %e, "MCP tool list not read");
                    TOOLS_RETRY
                }
            };
            tokio::time::sleep(wait).await;
        }
    }
}

/// The protocol revision the gateway's own sessions (the tool list) use.
const TOOLS_PROTOCOL: &str = "2025-06-18";

/// The JSON-RPC message with `id` in an answer: a JSON body, or a stream of
/// server-sent events whose `data` lines carry messages.
fn find_answer(bytes: &[u8], id: u64) -> Option<Value> {
    let matches = |v: &Value| v.get("id").and_then(Value::as_u64) == Some(id);
    if let Ok(v) = serde_json::from_slice::<Value>(bytes) {
        return matches(&v).then_some(v);
    }
    let text = std::str::from_utf8(bytes).ok()?;
    // An event's data may span several `data:` lines, joined by newlines;
    // an empty line ends the event.
    let mut data = String::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(d) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(d.strip_prefix(' ').unwrap_or(d));
        } else if line.is_empty() {
            if let Ok(v) = serde_json::from_str::<Value>(&data)
                && matches(&v)
            {
                return Some(v);
            }
            data.clear();
        }
    }
    None
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The endpoint: one node per network that serves it, and the token table.
#[derive(Debug)]
pub struct Endpoint {
    pub nodes: Vec<Arc<NodeMcp>>,
    pub settings: Settings,
    table: Mutex<Table>,
    global: Mutex<Tb>,
    streams: AtomicUsize,
}

/// What a request asks, read from its body.
#[derive(Debug, Default)]
struct Asked {
    calls: u32,
    /// A tool call's tool, as the client named it: only ever counted under
    /// a name the node lists ([`crate::metrics::tool_label`]).
    tool: Option<String>,
    initialize: bool,
    /// The request's JSON-RPC ID, for a refusal to answer with.
    id: Option<Value>,
}

/// Why a request's body is refused before it reaches the node.
#[derive(Debug, PartialEq, Eq)]
enum BodyError {
    /// Not one JSON-RPC message as JSON.
    Malformed,
    /// A JSON-RPC batch. satd's MCP server (rmcp) takes one message per
    /// request and answers a batch 415, as MCP has since 2025-06-18.
    Batch,
}

fn read_messages(body: &[u8]) -> Result<Asked, BodyError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| BodyError::Malformed)?;
    let Value::Object(message) = &value else {
        return Err(if value.is_array() {
            BodyError::Batch
        } else {
            BodyError::Malformed
        });
    };
    let mut asked = Asked::default();
    match message.get("method").and_then(Value::as_str) {
        Some("tools/call") => {
            asked.calls = 1;
            asked.tool = message
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        Some("initialize") => asked.initialize = true,
        _ => {}
    }
    asked.id = message.get("id").cloned();
    Ok(asked)
}

/// What a request holds while it is at the node: given back when its
/// answer is done, or the client goes.
struct Hold {
    endpoint: Arc<Endpoint>,
    token: [u8; 16],
    /// A `GET`: one of the streams open at the node.
    stream: bool,
    /// The session the request was admitted to, by its ID: only that
    /// session is touched when the hold goes, never one opened since.
    session: Option<String>,
    /// The `initialize` this request is, by its ticket.
    opening: Option<u64>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let now = Instant::now();
        if self.stream {
            self.endpoint.streams.fetch_sub(1, Ordering::SeqCst);
        }
        let mut table = self.endpoint.lock();
        let Some(entry) = table.tokens.get_mut(&self.token) else {
            return;
        };
        entry.in_flight = entry.in_flight.saturating_sub(1);
        entry.last_seen = now;
        match &mut entry.session {
            Some(Slot::Open {
                id,
                last_used,
                busy,
            }) if Some(&*id) == self.session.as_ref() => {
                *last_used = now;
                *busy = busy.saturating_sub(1);
            }
            // An `initialize` that went without its answer settling it
            // (the client left): the slot is free again.
            Some(Slot::Opening { ticket }) if Some(*ticket) == self.opening => {
                entry.session = None;
            }
            _ => {}
        }
    }
}

/// Why the token table refuses a request to the RPC endpoint.
#[derive(Debug)]
pub(crate) enum RpcDenied {
    /// The token is dropped: `before` this request, or by it.
    Dropped { before: bool },
    /// The table tracks as many tokens as it may.
    TableFull,
    /// Over the token's RPC calls, or (`broadcast`) its broadcasts.
    Limited { wait: Duration, broadcast: bool },
    /// The token has as many RPC requests at the node as it may.
    InFlight,
}

/// One of a token's RPC requests at the node: given back when dropped.
pub(crate) struct RpcHold {
    endpoint: Arc<Endpoint>,
    token: [u8; 16],
}

impl Drop for RpcHold {
    fn drop(&mut self) {
        let now = Instant::now();
        if let Some(entry) = self.endpoint.lock().tokens.get_mut(&self.token) {
            entry.rpc_in_flight = entry.rpc_in_flight.saturating_sub(1);
            entry.last_seen = now;
        }
    }
}

/// Why the token table refuses an event stream, or a message on one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EventsDenied {
    /// The token is dropped: `before` this request, or by it.
    Dropped { before: bool },
    /// The table tracks as many tokens as it may.
    TableFull,
    /// Over the token's opens, or its control messages.
    Limited { wait: Duration },
    /// The token has as many streams open as it may.
    Streams,
}

/// One of a token's open event streams: given back when dropped.
#[derive(Debug)]
pub(crate) struct EventsHold {
    endpoint: Arc<Endpoint>,
    token: [u8; 16],
}

impl Drop for EventsHold {
    fn drop(&mut self) {
        let now = Instant::now();
        if let Some(entry) = self.endpoint.lock().tokens.get_mut(&self.token) {
            entry.events_streams = entry.events_streams.saturating_sub(1);
            entry.last_seen = now;
        }
    }
}

/// The node's answer, passed on as it comes, up to `left` bytes (`None`:
/// no cap). The hold goes with it.
struct Metered {
    inner: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>,
    left: Option<usize>,
    _hold: Hold,
}

impl Stream for Metered {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.left == Some(0) {
            return Poll::Ready(None);
        }
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(bytes))) => {
                if let Some(left) = self.left {
                    if bytes.len() > left {
                        // Over the cap: the answer ends here, cut.
                        self.left = Some(0);
                        return Poll::Ready(Some(Err(std::io::Error::other(
                            "answer over the size limit",
                        ))));
                    }
                    self.left = Some(left - bytes.len());
                }
                Poll::Ready(Some(Ok(bytes)))
            }
            Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(std::io::Error::other(
                e.without_url().to_string(),
            )))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// A refusal, as a JSON-RPC error a client shows, with an HTTP status.
struct Refusal {
    status: StatusCode,
    /// The JSON-RPC error code.
    code: i64,
    reason: &'static str,
    message: String,
    retry_after: Option<u64>,
    token: Option<(u64, u64)>,
    /// Charged to the client's page bucket: a refusal of a token that has
    /// no buckets left to pay for it (a dropped token).
    per_client: bool,
}

impl Refusal {
    fn new(status: StatusCode, reason: &'static str, message: impl Into<String>) -> Self {
        Refusal {
            status,
            code: -32001,
            reason,
            message: message.into(),
            retry_after: None,
            token: None,
            per_client: false,
        }
    }

    fn per_client(mut self) -> Self {
        self.per_client = true;
        self
    }

    fn code(mut self, code: i64) -> Self {
        self.code = code;
        self
    }

    fn retry(mut self, wait: Duration) -> Self {
        self.retry_after = Some(wait.as_secs_f64().ceil().max(1.0) as u64);
        self
    }

    /// Say when the token expires, in the message and the data.
    fn token(mut self, info: &TokenInfo) -> Self {
        self.message.push_str(&format!(
            " This token is valid through block {} of {}, {} blocks from now.",
            info.expiry_height, info.network, info.blocks_left
        ));
        self.token = Some((info.expiry_height, info.blocks_left));
        self
    }

    fn respond(self, id: Option<Value>) -> Response {
        let mut data = json!({"reason": self.reason});
        if let Some(secs) = self.retry_after {
            data["retry_after_secs"] = json!(secs);
        }
        if let Some((expiry, left)) = self.token {
            data["expiry_height"] = json!(expiry);
            data["blocks_left"] = json!(left);
        }
        let body = json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": {"code": self.code, "message": self.message, "data": data},
        });
        let mut response = (self.status, Json(body)).into_response();
        let h = response.headers_mut();
        h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(secs) = self.retry_after {
            h.insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        if self.status == StatusCode::UNAUTHORIZED {
            h.insert(
                WWW_AUTHENTICATE,
                HeaderValue::from_static(r#"Bearer realm="satd-site MCP", error="invalid_token""#),
            );
        }
        response
    }
}

/// How a request fits its token's session.
enum Session {
    /// None: the stateless form, or a request the node will refuse.
    None,
    /// It opens the token's session; its ticket.
    Opening(u64),
    /// It belongs to the token's open session, `id`.
    In(String),
}

impl Endpoint {
    pub fn new(nodes: Vec<Arc<NodeMcp>>, settings: Settings) -> Self {
        let now = Instant::now();
        Self {
            nodes,
            settings,
            table: Mutex::new(Table::default()),
            global: Mutex::new(Tb::full(settings.global, now)),
            streams: AtomicUsize::new(0),
        }
    }

    pub fn node(&self, network: &str) -> Option<&Arc<NodeMcp>> {
        self.nodes.iter().find(|n| n.network == network)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Tokens tracked now, and tokens dropped.
    pub fn tracked(&self) -> (usize, usize) {
        let t = self.lock();
        (t.tokens.len(), t.dropped.len())
    }

    /// Streams open at the node now.
    pub fn streams_open(&self) -> usize {
        self.streams.load(Ordering::SeqCst)
    }

    /// Charge one request and admit it to its token's session, or refuse
    /// it. On success the request holds one of its token's `in_flight`
    /// (and, for a stream, one of the streams) until the hold is dropped.
    fn admit(
        self: &Arc<Self>,
        info: &TokenInfo,
        method: &Method,
        session_id: Option<&str>,
        asked: &Asked,
        reject: Option<Refusal>,
        now: Instant,
    ) -> Result<(Hold, Session), Refusal> {
        let s = &self.settings;
        let mut table = self.lock();
        if table.dropped.contains_key(&info.id) {
            return Err(Refusal::new(
                StatusCode::FORBIDDEN,
                "dropped",
                "This token kept going over its limits and has been dropped: mint a new one.",
            )
            .per_client());
        }
        if !table.tokens.contains_key(&info.id) && table.tokens.len() >= s.max_tokens {
            // An entry with a session is kept: the sweep ends the session
            // at the node, and forgets the entry after.
            table.tokens.retain(|_, e| e.kept_at(now));
            if table.tokens.len() >= s.max_tokens {
                return Err(Refusal::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "busy",
                    "The site's MCP endpoint is tracking as many tokens as it can: try again later.",
                )
                .retry(Duration::from_secs(60)));
            }
        }
        let entry = table
            .tokens
            .entry(info.id)
            .or_insert_with(|| Entry::new(s, &info.network, now));
        entry.last_seen = now;

        // The token's own buckets: a tool call costs one of its calls, any
        // other request one of the rest.
        let calls = f64::from(asked.calls);
        let limited = if calls > 0.0 {
            entry
                .calls
                .take(s.calls, calls, now)
                .err()
                .map(|wait| (wait, true))
        } else {
            entry
                .requests
                .take(s.requests, 1.0, now)
                .err()
                .map(|wait| (wait, false))
        };
        if let Some((wait, is_call)) = limited {
            if entry.strikes.take(s.strikes, 1.0, now).is_err() {
                // Its session goes with it, at the node too.
                if let Some(Slot::Open { id, .. }) = entry.session.take() {
                    self.end_later(&info.network, id);
                }
                table.tokens.remove(&info.id);
                table
                    .dropped
                    .insert(info.id, (info.network.clone(), info.expiry_height));
                return Err(Refusal::new(
                    StatusCode::FORBIDDEN,
                    "dropped",
                    "This token kept going over its limits and has been dropped: mint a new one.",
                ));
            }
            let calls = self.settings.calls_bucket;
            let message = if is_call {
                format!(
                    "This token's limit is {} tool calls {}: wait {} s.",
                    crate::page::count(u64::from(calls.per_hour.max(calls.per_minute))),
                    if calls.per_hour > 0 {
                        "an hour"
                    } else {
                        "a minute"
                    },
                    wait.as_secs_f64().ceil().max(1.0)
                )
            } else {
                format!(
                    "This token is sending requests faster than its limit: wait {} s.",
                    wait.as_secs_f64().ceil().max(1.0)
                )
            };
            return Err(
                Refusal::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", message)
                    .retry(wait)
                    .token(info),
            );
        }
        // From here a refusal keeps what the request was charged, unless it
        // is the site's doing (everyone's bucket, the stream cap): a token
        // cannot have refusals for nothing, and one that keeps asking for
        // them runs into its limits, and its strikes.
        if let Some(refusal) = reject {
            return Err(refusal);
        }
        let refund = |entry: &mut Entry| {
            if calls > 0.0 {
                entry.calls.give(s.calls, calls);
            } else {
                entry.requests.give(s.requests, 1.0);
            }
        };
        if entry.in_flight >= s.in_flight {
            return Err(Refusal::new(
                StatusCode::TOO_MANY_REQUESTS,
                "in_flight",
                format!(
                    "This token has {} requests at the node already: wait for one to finish.",
                    s.in_flight
                ),
            )
            .retry(Duration::from_secs(1))
            .token(info));
        }

        // The session.
        let stream = *method == Method::GET;
        let session = match (session_id, asked.initialize && *method == Method::POST) {
            (Some(sid), _) => match &entry.session {
                Some(Slot::Open { id, .. }) if id == sid => Session::In(sid.to_owned()),
                _ => {
                    return Err(Refusal::new(
                        StatusCode::NOT_FOUND,
                        "no_session",
                        "No such session for this token: it has ended. Start a new one \
                         (initialize).",
                    ));
                }
            },
            (None, true) => {
                let live = match &entry.session {
                    None => None,
                    // Its `initialize` is still at the node.
                    Some(Slot::Opening { .. }) => Some(POST_TIMEOUT),
                    Some(Slot::Open {
                        last_used, busy, ..
                    }) => {
                        let idle = now.duration_since(*last_used);
                        if *busy > 0 {
                            Some(s.session_idle)
                        } else {
                            (idle < s.session_idle).then(|| s.session_idle - idle)
                        }
                    }
                };
                if let Some(wait) = live {
                    return Err(Refusal::new(
                        StatusCode::CONFLICT,
                        "session_open",
                        format!(
                            "This token already has a session open, and a token may have one \
                             at a time: end it (an HTTP DELETE with its Mcp-Session-Id), or \
                             wait up to {} s for it to close.",
                            wait.as_secs_f64().ceil().max(1.0)
                        ),
                    )
                    .retry(wait)
                    .token(info));
                }
                // The old session is idle: it ends at the node now, whatever
                // becomes of this request.
                if let Some(Slot::Open { id, .. }) = entry.session.take() {
                    self.end_later(&entry.network, id);
                }
                entry.tickets += 1;
                entry.session = Some(Slot::Opening {
                    ticket: entry.tickets,
                });
                Session::Opening(entry.tickets)
            }
            (None, false) => Session::None,
        };

        // Everyone's bucket last, so a token over its own limit spends
        // nothing of it.
        let cost = calls.max(1.0);
        let global = self
            .global
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(s.global, cost, now);
        let streams_full = stream && self.streams.load(Ordering::SeqCst) >= s.max_streams;
        if global.is_err() || streams_full {
            refund(entry);
            if matches!(session, Session::Opening(_)) {
                entry.session = None;
            }
            if streams_full && global.is_ok() {
                self.global
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .give(s.global, cost);
                return Err(Refusal::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "busy",
                    "As many streams are open on this site as it allows: use the session \
                     without one, or try again later.",
                )
                .retry(Duration::from_secs(30)));
            }
            let wait = global.err().unwrap_or(Duration::from_secs(1));
            return Err(Refusal::new(
                StatusCode::TOO_MANY_REQUESTS,
                "busy",
                format!(
                    "The site's MCP endpoint is at its limit for everyone: try again in {} s.",
                    wait.as_secs_f64().ceil().max(1.0)
                ),
            )
            .retry(wait));
        }

        entry.in_flight += 1;
        if stream {
            self.streams.fetch_add(1, Ordering::SeqCst);
        }
        // Only a request in the session keeps it live: from now until its
        // answer is done (or its stream closes), and then for the idle time.
        if let (
            Session::In(sid),
            Some(Slot::Open {
                id,
                last_used,
                busy,
            }),
        ) = (&session, &mut entry.session)
            && id == sid
        {
            *last_used = now;
            *busy += 1;
        }
        let hold = Hold {
            endpoint: self.clone(),
            token: info.id,
            stream,
            session: match &session {
                Session::In(sid) => Some(sid.clone()),
                _ => None,
            },
            opening: match session {
                Session::Opening(ticket) => Some(ticket),
                _ => None,
            },
        };
        Ok((hold, session))
    }

    /// Give back what a request was charged, when the node failed it: the
    /// site's doing, not the token's.
    fn refund(&self, token: &[u8; 16], calls: u32) {
        let s = &self.settings;
        if let Some(entry) = self.lock().tokens.get_mut(token) {
            if calls > 0 {
                entry.calls.give(s.calls, f64::from(calls));
            } else {
                entry.requests.give(s.requests, 1.0);
            }
        }
    }

    /// Charge a request to the RPC endpoint to its token's entry, or refuse
    /// it: `calls` of the token's RPC calls (a request is at least one) and
    /// `broadcasts` of its broadcasts. On success the request holds one of
    /// the token's RPC requests at the node until the hold is dropped. A
    /// request over a bucket spends nothing and is a strike, as on the MCP
    /// endpoint, and the strikes are the same ones.
    pub(crate) fn admit_rpc(
        self: &Arc<Self>,
        info: &TokenInfo,
        calls: u32,
        broadcasts: u32,
        now: Instant,
    ) -> Result<RpcHold, RpcDenied> {
        let s = &self.settings;
        let mut table = self.lock();
        if table.dropped.contains_key(&info.id) {
            return Err(RpcDenied::Dropped { before: true });
        }
        if !table.tokens.contains_key(&info.id) && table.tokens.len() >= s.max_tokens {
            table.tokens.retain(|_, e| e.kept_at(now));
            if table.tokens.len() >= s.max_tokens {
                return Err(RpcDenied::TableFull);
            }
        }
        let entry = table
            .tokens
            .entry(info.id)
            .or_insert_with(|| Entry::new(s, &info.network, now));
        entry.last_seen = now;

        let calls = f64::from(calls.max(1));
        let broadcasts = f64::from(broadcasts);
        let mut limited = entry
            .rpc
            .take(s.rpc_calls, calls, now)
            .err()
            .map(|wait| (wait, false));
        if limited.is_none()
            && broadcasts > 0.0
            && let Err(wait) = entry.rpc_broadcast.take(s.rpc_broadcast, broadcasts, now)
        {
            entry.rpc.give(s.rpc_calls, calls);
            limited = Some((wait, true));
        }
        if let Some((wait, broadcast)) = limited {
            if entry.strikes.take(s.strikes, 1.0, now).is_err() {
                // Its MCP session goes with it, at the node too.
                if let Some(Slot::Open { id, .. }) = entry.session.take() {
                    self.end_later(&info.network, id);
                }
                table.tokens.remove(&info.id);
                table
                    .dropped
                    .insert(info.id, (info.network.clone(), info.expiry_height));
                return Err(RpcDenied::Dropped { before: false });
            }
            return Err(RpcDenied::Limited { wait, broadcast });
        }
        // Charged all the same, as on the MCP endpoint: the token's doing.
        if entry.rpc_in_flight >= s.rpc_in_flight {
            return Err(RpcDenied::InFlight);
        }
        entry.rpc_in_flight += 1;
        Ok(RpcHold {
            endpoint: self.clone(),
            token: info.id,
        })
    }

    /// Give back what the RPC endpoint charged a token for calls the site
    /// did not answer: its doing, not the token's.
    pub(crate) fn refund_rpc(&self, token: &[u8; 16], calls: u32, broadcasts: u32) {
        let s = &self.settings;
        if let Some(entry) = self.lock().tokens.get_mut(token) {
            entry.rpc.give(s.rpc_calls, f64::from(calls));
            entry
                .rpc_broadcast
                .give(s.rpc_broadcast, f64::from(broadcasts));
        }
    }

    /// Charge a new event stream to its token's entry, or refuse it: one of
    /// the token's opens, and one of the streams it may have open. On
    /// success the stream holds its place until the hold is dropped. A
    /// stream over the opens bucket spends nothing and is a strike, the same
    /// strikes as the MCP and RPC endpoints'.
    pub(crate) fn admit_events(
        self: &Arc<Self>,
        info: &TokenInfo,
        now: Instant,
    ) -> Result<EventsHold, EventsDenied> {
        let s = &self.settings;
        let mut table = self.lock();
        if table.dropped.contains_key(&info.id) {
            return Err(EventsDenied::Dropped { before: true });
        }
        if !table.tokens.contains_key(&info.id) && table.tokens.len() >= s.max_tokens {
            table.tokens.retain(|_, e| e.kept_at(now));
            if table.tokens.len() >= s.max_tokens {
                return Err(EventsDenied::TableFull);
            }
        }
        let entry = table
            .tokens
            .entry(info.id)
            .or_insert_with(|| Entry::new(s, &info.network, now));
        entry.last_seen = now;
        if let Err(wait) = entry.events_opens.take(s.events_opens, 1.0, now) {
            return Err(self.strike(&mut table, info, now, wait));
        }
        // Charged all the same, as for RPC requests at the node.
        if entry.events_streams >= s.events_token_streams {
            return Err(EventsDenied::Streams);
        }
        entry.events_streams += 1;
        Ok(EventsHold {
            endpoint: self.clone(),
            token: info.id,
        })
    }

    /// Give back the open a stream was charged when the site, not the
    /// token, is why it did not open.
    pub(crate) fn refund_events_open(&self, token: &[u8; 16]) {
        let s = &self.settings;
        if let Some(entry) = self.lock().tokens.get_mut(token) {
            entry.events_opens.give(s.events_opens, 1.0);
        }
    }

    /// Charge one message a token sent on a watch stream. Over the bucket
    /// it is a strike.
    pub(crate) fn charge_events_control(
        &self,
        info: &TokenInfo,
        now: Instant,
    ) -> Result<(), EventsDenied> {
        let s = &self.settings;
        let mut table = self.lock();
        if table.dropped.contains_key(&info.id) {
            return Err(EventsDenied::Dropped { before: true });
        }
        // An entry with a stream open is never forgotten; one that is gone
        // was dropped, and is in `dropped`.
        let Some(entry) = table.tokens.get_mut(&info.id) else {
            return Ok(());
        };
        entry.last_seen = now;
        match entry.events_controls.take(s.events_controls, 1.0, now) {
            Ok(()) => Ok(()),
            Err(wait) => Err(self.strike(&mut table, info, now, wait)),
        }
    }

    /// Whether the token has been dropped, so its open streams end too.
    pub(crate) fn is_dropped(&self, token: &[u8; 16]) -> bool {
        self.lock().dropped.contains_key(token)
    }

    /// A token over one of its event stream buckets: a strike, and the
    /// token dropped when it has no strikes left.
    fn strike(
        &self,
        table: &mut Table,
        info: &TokenInfo,
        now: Instant,
        wait: Duration,
    ) -> EventsDenied {
        let s = &self.settings;
        let Some(entry) = table.tokens.get_mut(&info.id) else {
            return EventsDenied::Limited { wait };
        };
        if entry.strikes.take(s.strikes, 1.0, now).is_ok() {
            return EventsDenied::Limited { wait };
        }
        // Its MCP session goes with it, at the node too.
        if let Some(Slot::Open { id, .. }) = entry.session.take() {
            self.end_later(&info.network, id);
        }
        table.tokens.remove(&info.id);
        table
            .dropped
            .insert(info.id, (info.network.clone(), info.expiry_height));
        EventsDenied::Dropped { before: false }
    }

    /// End a session at the node, in the background.
    fn end_later(&self, network: &str, id: String) {
        if let Some(node) = self.node(network).cloned() {
            tokio::spawn(async move { node.end_session(&id).await });
        }
    }

    /// Record what the node's answer says about the token's session. An
    /// `initialize` settles only the slot it opened; a session the node
    /// made for one that no longer holds it is ended at the node.
    fn settle(
        &self,
        network: &str,
        token: &[u8; 16],
        session: &Session,
        method: &Method,
        answer: &reqwest::Response,
    ) {
        let now = Instant::now();
        let status = answer.status();
        let made = answer
            .headers()
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty() && v.len() <= 256 && status.is_success())
            .map(str::to_owned);
        let mut table = self.lock();
        let Some(entry) = table.tokens.get_mut(token) else {
            if let (Session::Opening(_), Some(id)) = (session, made) {
                drop(table);
                self.end_later(network, id);
            }
            return;
        };
        match session {
            Session::Opening(ticket) => {
                if matches!(entry.session, Some(Slot::Opening { ticket: t }) if t == *ticket) {
                    entry.session = made.map(|id| Slot::Open {
                        id,
                        last_used: now,
                        busy: 0,
                    });
                } else if let Some(id) = made {
                    // This request lost the slot: its session is nobody's.
                    let network = entry.network.clone();
                    drop(table);
                    self.end_later(&network, id);
                }
            }
            Session::In(sid) => {
                let ended = status == StatusCode::NOT_FOUND
                    || (*method == Method::DELETE && status.is_success());
                if ended && matches!(&entry.session, Some(Slot::Open { id, .. }) if id == sid) {
                    entry.session = None;
                }
            }
            Session::None => {}
        }
    }

    /// Forget tokens nothing has used for an hour, dropped tokens past
    /// their expiry (`tip` gives a network's tip), and sessions idle past
    /// the limit. Returns the sessions to end at the node.
    pub fn sweep_at(
        &self,
        now: Instant,
        tip: impl Fn(&str) -> Option<u64>,
    ) -> Vec<(String, String)> {
        let idle = self.settings.session_idle;
        let mut close = Vec::new();
        let mut table = self.lock();
        for entry in table.tokens.values_mut() {
            let expired = match &entry.session {
                Some(Slot::Open {
                    last_used, busy, ..
                }) => *busy == 0 && now.duration_since(*last_used) >= idle,
                // Held by its request until that settles or goes.
                Some(Slot::Opening { .. }) | None => false,
            };
            if expired && let Some(Slot::Open { id, .. }) = entry.session.take() {
                close.push((entry.network.clone(), id));
            }
        }
        table.tokens.retain(|_, e| e.kept_at(now));
        table
            .dropped
            .retain(|_, (network, expiry)| tip(network).is_none_or(|t| t <= *expiry));
        close
    }

    /// Sweep once a minute, ending idle sessions at the node.
    pub async fn run_sweeper(self: Arc<Self>, windows: Vec<Arc<super::ChainWindow>>) {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        loop {
            ticker.tick().await;
            self.close_idle(Instant::now(), |network| {
                windows
                    .iter()
                    .find(|w| w.network() == network)
                    .and_then(|w| w.tip())
                    .map(|(h, _)| h)
            });
        }
    }

    /// Sweep at `now`, and end the idle sessions at the node, each in a
    /// task of its own: a node slow to answer delays none of the others,
    /// and not the next sweep.
    pub fn close_idle(&self, now: Instant, tip: impl Fn(&str) -> Option<u64>) {
        for (network, id) in self.sweep_at(now, tip) {
            self.end_later(&network, id);
        }
    }
}

/// The network an MCP endpoint path is for: `mcp` or `mcp/` for mainnet,
/// `<network>/mcp` or `<network>/mcp/` for a prefixed one. The path comes
/// without its leading `/`.
pub fn network_of(path: &str) -> Option<&str> {
    let path = path.strip_suffix('/').unwrap_or(path);
    if path == "mcp" {
        return Some("main");
    }
    let network = path.strip_suffix("/mcp")?;
    crate::page::PREFIXED.contains(&network).then_some(network)
}

/// Whether a request to an endpoint path is for the endpoint rather than
/// the page: anything at `/mcp/`, and at `/mcp` anything but a page view.
pub fn is_for_endpoint(request: &Request) -> bool {
    if request.uri().path().ends_with('/') {
        return true;
    }
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return true;
    }
    let h = request.headers();
    h.contains_key(AUTHORIZATION) || accepts_only_events(h)
}

fn accepts_only_events(headers: &HeaderMap) -> bool {
    let accept = headers
        .get(ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    accept.contains("text/event-stream") && !accept.contains("text/html")
}

/// The headers of a client's request the node is sent: the transport's
/// own, nothing that could say who the client is.
fn forwarded_request_header(name: &HeaderName) -> bool {
    let n = name.as_str();
    n == "content-type" || n == "accept" || n == "last-event-id" || n.starts_with("mcp-")
}

/// The headers of the node's answer the client is sent.
fn forwarded_answer_header(name: &HeaderName) -> bool {
    let n = name.as_str();
    n == "content-type" || n == "cache-control" || n == "allow" || n.starts_with("mcp-")
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

/// Serve one request to `network`'s endpoint.
pub async fn serve(
    state: Arc<AppState>,
    peer: SocketAddr,
    network: String,
    request: Request,
) -> Response {
    let page = format!("/{}", crate::page::page_path(&network, "mcp"));
    let method = request.method().clone();
    let headers = request.headers().clone();

    // A browser that followed a link to the endpoint goes to the page, which says
    // whether the network has an endpoint.
    if method == Method::GET
        && !headers.contains_key(AUTHORIZATION)
        && headers
            .get(ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|a| a.contains("text/html"))
    {
        let mut response = StatusCode::FOUND.into_response();
        if let Ok(v) = HeaderValue::from_str(&page) {
            response.headers_mut().insert(LOCATION, v);
        }
        return response;
    }

    let endpoint = state
        .mcp
        .as_ref()
        .and_then(|m| m.endpoint.clone().map(|e| (m, e)));
    let Some((mcp, endpoint)) = endpoint.filter(|(_, e)| e.node(&network).is_some()) else {
        return Refusal::new(
            StatusCode::NOT_FOUND,
            "not_offered",
            "This site serves no MCP endpoint for this network.",
        )
        .respond(None);
    };
    let node = endpoint.node(&network).cloned().expect("checked above");

    if !matches!(method, Method::POST | Method::GET | Method::DELETE) {
        let mut response = StatusCode::METHOD_NOT_ALLOWED.into_response();
        response
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET, POST, DELETE"));
        return response;
    }

    // A request with no usable token, or one no token's buckets pay for,
    // costs its client's page bucket, so refusals cannot be had for free.
    let cheap_refusal = |refusal: Refusal, id: Option<Value>| {
        let key = state.client_key(peer, &headers);
        if let Some(limited) = crate::http::limited(state.limiter.check(key)) {
            return limited;
        }
        refusal.respond(id)
    };
    let Some(token) = bearer(&headers) else {
        return cheap_refusal(
            Refusal::new(
                StatusCode::UNAUTHORIZED,
                "no_token",
                format!(
                    "This MCP endpoint needs a token, sent as Authorization: Bearer <token>. Mint \
                 one at {page} on this site."
                ),
            ),
            None,
        );
    };
    // The MAC and the network are checked before the tip is needed, so a
    // token that is not this site's is refused the same way at any time.
    let tip = mcp.tip_height(&network);
    let info = match mcp.verify_token(&network, token, tip.unwrap_or(0)) {
        Ok(info) => info,
        Err(refusal) => {
            let status = match refusal {
                TokenRefusal::OtherNetwork { .. } => StatusCode::FORBIDDEN,
                _ => StatusCode::UNAUTHORIZED,
            };
            let mut r = Refusal::new(status, refusal.reason(), refusal.to_string());
            if let TokenRefusal::Expired { expiry_height, .. } = refusal {
                r.token = Some((expiry_height, 0));
            }
            return cheap_refusal(r, None);
        }
    };
    if tip.is_none() {
        return Refusal::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "The site does not know the chain's tip yet: try again shortly.",
        )
        .retry(Duration::from_secs(10))
        .respond(None);
    }

    // The body: read whole (it is one message, or a few), capped, and read
    // for what it asks.
    // A body refused here is still charged to the token, as any request
    // is (`Endpoint::admit`).
    let mut reject = None;
    let body = match axum::body::to_bytes(request.into_body(), endpoint.settings.max_request_bytes)
        .await
    {
        Ok(b) => b,
        Err(_) => {
            reject = Some(Refusal::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                format!(
                    "A request may be at most {} bytes.",
                    endpoint.settings.max_request_bytes
                ),
            ));
            Bytes::new()
        }
    };
    let asked = if method == Method::POST && reject.is_none() {
        match read_messages(&body) {
            Ok(a) => a,
            Err(BodyError::Malformed) => {
                // JSON-RPC's own code for a parse error.
                reject = Some(
                    Refusal::new(
                        StatusCode::BAD_REQUEST,
                        "malformed",
                        "Send one JSON-RPC message as JSON.",
                    )
                    .code(-32700),
                );
                Asked::default()
            }
            Err(BodyError::Batch) => {
                reject = Some(
                    Refusal::new(
                        StatusCode::BAD_REQUEST,
                        "batch",
                        "Send one JSON-RPC message per request: the node takes no batches.",
                    )
                    .code(-32600),
                );
                Asked::default()
            }
        }
    } else {
        Asked::default()
    };
    let session_id = headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    let (hold, session) = match endpoint.admit(
        &info,
        &method,
        session_id.as_deref(),
        &asked,
        reject,
        Instant::now(),
    ) {
        Ok(admitted) => admitted,
        Err(refusal) if refusal.per_client => return cheap_refusal(refusal, asked.id),
        Err(refusal) => return refusal.respond(asked.id),
    };
    if let Some(metrics) = &state.metrics
        && asked.calls > 0
    {
        let tools = node.tools();
        let known = tools
            .iter()
            .flat_map(|t| t.tools.iter().map(|t| t.name.as_str()));
        let tool = crate::metrics::tool_label(asked.tool.as_deref().unwrap_or(""), known);
        metrics.mcp_tool_call(state.side, &network, tool);
    }

    // Forward: the transport's headers, the gateway's token.
    let client = if method == Method::GET {
        &node.stream
    } else {
        &node.post
    };
    let mut forward = node.request(client, method.clone());
    for (name, value) in &headers {
        if forwarded_request_header(name) {
            forward = forward.header(name, value);
        }
    }
    if method == Method::POST {
        forward = forward.body(body);
    }
    let answer = match forward.send().await {
        Ok(a) => a,
        Err(e) => {
            // The hold, dropped here, gives an `initialize`'s slot back.
            drop(hold);
            endpoint.refund(&info.id, asked.calls);
            tracing::warn!(network = %network, error = %e.without_url(), "MCP node not reached");
            return Refusal::new(
                StatusCode::BAD_GATEWAY,
                "unavailable",
                "The site's node is not answering: try again shortly.",
            )
            .retry(Duration::from_secs(10))
            .respond(asked.id);
        }
    };
    endpoint.settle(&network, &info.id, &session, &method, &answer);
    let status = answer.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        // The node refused the gateway's own token: a misconfiguration, not
        // the visitor's doing.
        tracing::warn!(network = %network, status = status.as_u16(),
            "the node refused the gateway's MCP token");
        endpoint.refund(&info.id, asked.calls);
        return Refusal::new(
            StatusCode::BAD_GATEWAY,
            "unavailable",
            "The site's node refused the site: try again later.",
        )
        .respond(asked.id);
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        endpoint.refund(&info.id, asked.calls);
        return Refusal::new(
            StatusCode::TOO_MANY_REQUESTS,
            "busy",
            "The site's node is at its limit for the site: try again shortly.",
        )
        .retry(Duration::from_secs(5))
        .respond(asked.id);
    }

    let mut response = Response::builder().status(status);
    if let Some(h) = response.headers_mut() {
        for (name, value) in answer.headers() {
            if forwarded_answer_header(name) {
                h.append(name, value.clone());
            }
        }
        if !h.contains_key(CACHE_CONTROL) {
            h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        // A stream must not wait in a proxy's buffer.
        h.insert("x-accel-buffering", HeaderValue::from_static("no"));
    }
    let body = Metered {
        inner: Box::pin(answer.bytes_stream()),
        left: (method != Method::GET).then_some(endpoint.settings.max_answer_bytes),
        _hold: hold,
    };
    response
        .body(Body::from_stream(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// `GET /api/v1/{network}/mcp/tools`: whether the network's endpoint is
/// served, where, and the tools the node offers it.
pub async fn tools(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "no such network"})),
        )
            .into_response();
    }
    let node = state
        .mcp
        .as_ref()
        .and_then(|m| m.endpoint.as_ref())
        .and_then(|e| e.node(&network));
    let list = node.and_then(|n| n.tools());
    let mut response = Json(json!({
        "network": network,
        "offered": node.is_some(),
        "path": format!("/{}/", crate::page::page_path(&network, "mcp")),
        "fetched_at": list.as_ref().map(|l| l.fetched_at),
        "tools": list.as_ref().map(|l| &l.tools),
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_paths_are_mcp_under_each_network() {
        assert_eq!(network_of("mcp"), Some("main"));
        assert_eq!(network_of("mcp/"), Some("main"));
        assert_eq!(network_of("signet/mcp/"), Some("signet"));
        assert_eq!(network_of("testnet4/mcp"), Some("testnet4"));
        assert_eq!(network_of("main/mcp/"), None);
        assert_eq!(network_of("network/mcp/"), None);
        assert_eq!(network_of("mcp/x"), None);
        assert_eq!(network_of("mcpx"), None);
    }

    #[test]
    fn a_tool_call_is_read_from_one_message_and_a_batch_is_refused() {
        let one = read_messages(br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{}}"#)
            .unwrap();
        assert_eq!((one.calls, one.initialize), (1, false));
        assert_eq!(one.id, Some(json!(7)));
        let batch = read_messages(
            br#"[{"jsonrpc":"2.0","id":1,"method":"tools/call"},{"jsonrpc":"2.0","method":"notifications/initialized"}]"#,
        );
        assert_eq!(batch.unwrap_err(), BodyError::Batch);
        assert_eq!(read_messages(b"[]").unwrap_err(), BodyError::Batch);
        let init = read_messages(br#"{"jsonrpc":"2.0","id":0,"method":"initialize"}"#).unwrap();
        assert!(init.initialize);
        assert_eq!(
            read_messages(b"not json").unwrap_err(),
            BodyError::Malformed
        );
        assert_eq!(read_messages(b"3").unwrap_err(), BodyError::Malformed);
    }

    #[test]
    fn only_the_transports_headers_reach_the_node() {
        for ok in [
            "content-type",
            "accept",
            "last-event-id",
            "mcp-session-id",
            "mcp-protocol-version",
            "mcp-method",
        ] {
            assert!(
                forwarded_request_header(&HeaderName::from_static(ok)),
                "{ok}"
            );
        }
        for no in [
            "authorization",
            "cookie",
            "x-forwarded-for",
            "user-agent",
            "origin",
            "host",
            "forwarded",
        ] {
            assert!(
                !forwarded_request_header(&HeaderName::from_static(no)),
                "{no}"
            );
        }
    }

    #[test]
    fn an_answer_is_found_in_json_or_in_events() {
        let json = br#"{"jsonrpc":"2.0","id":3,"result":{}}"#;
        assert!(find_answer(json, 3).is_some());
        assert!(find_answer(json, 4).is_none());
        let sse = b"id: 0\nretry: 3000\ndata:\n\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n\n";
        assert_eq!(find_answer(sse, 2).unwrap()["result"]["tools"], json!([]));
        let crlf = b"data: {\"jsonrpc\":\"2.0\",\"id\":5,\"result\":1}\r\n\r\n";
        assert_eq!(find_answer(crlf, 5).unwrap()["result"], 1);
    }

    #[test]
    fn a_bearer_token_is_read_from_its_header_only() {
        let mut h = HeaderMap::new();
        assert_eq!(bearer(&h), None);
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer abc"));
        assert_eq!(bearer(&h), Some("abc"));
        h.insert(AUTHORIZATION, HeaderValue::from_static("bearer  abc "));
        assert_eq!(bearer(&h), Some("abc"));
        h.insert(AUTHORIZATION, HeaderValue::from_static("Basic abc"));
        assert_eq!(bearer(&h), None);
        h.insert(AUTHORIZATION, HeaderValue::from_static("Bearer "));
        assert_eq!(bearer(&h), None);
    }
}
