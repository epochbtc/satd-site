//! The public HTTP surface.
//!
//! | Route | Answers |
//! |---|---|
//! | `GET /healthz` | 200 while the process runs |
//! | `GET /readyz` | 200 when every network has a fresh snapshot, else 503 |
//! | `GET /api/v1/networks` | the networks served, and the site's onion address (`onion`, null without one) |
//! | `GET /api/v1/{network}/status` | that network's node status snapshot |
//! | `GET /api/v1/{network}/network` | that network's crawl counts ([`crate::crawl`]) |
//! | `GET /api/v1/{network}/network/history` | the counts of each kept keyed export ([`crate::history`]) |
//! | `GET /api/v1/{network}/network/breakdown` | the latest kept export's breakdown ([`crate::breakdown`]) |
//! | `GET /api/v1/{network}/network/snapshots` | the kept exports, newest first, in Bitnodes' list shape |
//! | `GET /api/v1/{network}/network/snapshots/{timestamp}` | one kept export, checked again as it is read ([`crate::history`]) |
//! | `GET /api/v1/{network}/network/nodes` | one page of the latest kept export's nodes, filtered ([`crate::nodes`]) |
//! | `GET /api/v1/{network}/network/nodes/{id}` | one node by its ID or onion, and its history across the kept exports |
//! | `GET /api/v1/{network}/mcp/challenge` | a proof-of-work challenge for an MCP token ([`crate::mcp`]) |
//! | `POST /api/v1/{network}/mcp/token` | an MCP token, for a solved challenge ([`crate::mcp`]) |
//! | `GET /api/v1/{network}/mcp/tools` | whether the network's MCP endpoint is served, and its tools ([`crate::mcp::endpoint`]) |
//! | `/mcp/`, `/signet/mcp/`, ... (any method) | the public MCP endpoint, for a token ([`crate::mcp::endpoint`]) |
//! | `GET /api/v1/{network}/events` | whether the network's event stream is served from this listener (`offered`, `url`), its address over the onion (`onion_url`, empty without one), and its caps ([`crate::events`]) |
//! | `GET /api/v1/{network}/rpc` | whether the network's JSON-RPC endpoint is served, and its methods ([`crate::rpc`]) |
//! | `POST /rpc`, `/signet/rpc`, ... | the public JSON-RPC endpoint, for a token ([`crate::rpc`]) |
//! | `GET /api/v1/{network}/wallet` | whether the wallet onion serves the network, and its Electrum and Esplora addresses ([`crate::wallet`]) |
//! | `GET /api/v1/{network}/nap` | NAP's report as the overview draws it: the heaviest keys and values, the rest counted, and the peers serving NAP ([`crate::nap`]) |
//! | `GET /api/v1/{network}/nap/keys` | every key kept of the report, with its weights and how many values it has |
//! | `GET /api/v1/{network}/nap/keys/{key}` | one key of the report, with each value's breakdowns |
//! | `POST /api/v1/{network}/nap/submit` | hand the network's node a NAP attestation, as JSON ([`crate::nap_submit`]) |
//! | `GET /api/v1/{network}/nap/stamp` | a proof-of-work challenge for a submission's stamp, where one is needed (the onion's) ([`crate::mcp::stamp`]) |
//! | `GET /`, `/about`, `/signet`, `/signet/about`, ... | a page of the built frontend, filled in from the cache ([`crate::page`]) |
//! | `GET /network/nodes/{id}`, `/signet/network/nodes/{id}`, ... | one node's page: the built page for nodes, filled in for that node |
//! | `GET /nap/{key}`, `/signet/nap/{key}`, ... | one NAP key's page: the built page for keys, filled in for that key |
//! | `POST /network/check`, `/signet/network/check`, ... | the node check's form: the page, with the node's answer ([`crate::check`]) |
//! | `POST /nap/attest`, `/signet/nap/attest`, ... | the NAP submission form: the page, with the node's answer ([`crate::nap_submit`]) |
//! | `GET /_app/...` and other files | the built frontend's scripts, styles and images |
//!
//! Every `/api/` request and every page is charged to its client's bucket;
//! scripts and styles are not, since each page view needs them. A snapshot
//! download is charged to a stricter bucket as well, and to one bucket all
//! clients share. No request reaches the node but a check, a NAP
//! submission and a call to the MCP or JSON-RPC endpoint: the other
//! handlers read the snapshot cache and the kept exports only.
//! A check or a submission is charged to buckets of its own as well, and
//! neither it nor its answer is ever cached or logged.
//!
//! The same router serves the onion listener ([`crate::onion`]) with a
//! state of its own ([`Side::Onion`]): its clients are tor circuits, and
//! its buckets and ceilings are apart from the clearnet side's.
//!
//! With `[metrics]`, an outermost layer counts each answer by its listener,
//! its route (never its path) and its status class ([`crate::metrics`]).
//! The counters are served on a loopback listener of their own: `/metrics`
//! is not a route here.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::header::{
    ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_ENCODING, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
    LOCATION, REFERRER_POLICY, RETRY_AFTER, VARY, X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::json;
use tower::ServiceExt as _;
use tower_http::services::ServeDir;

use crate::check::{CheckView, Refusal};
use crate::config::SiteConfig;
use crate::explorer;
use crate::history::{History, HistoryError};
use crate::limit::{ClientKey, Decision, RateLimiter};
use crate::metrics::Surface;
use crate::nap::{KeyView, NapCache};
use crate::nap_submit::{Refusal as SubmitRefusal, SubmitView};
use crate::nodes::{Filters, valid_id};
use crate::page::{self, Embedded, Pages, Values};
use crate::status::StatusCache;

/// Which listener a state serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The site's own listener, behind the TLS proxy.
    Clearnet,
    /// The onion service's listener ([`crate::onion`]): clients are keyed
    /// by circuit, and no peer is a trusted proxy.
    Onion,
}

impl Side {
    /// The `side` label of the traffic counters ([`crate::metrics`]).
    pub fn label(self) -> &'static str {
        match self {
            Self::Clearnet => "clearnet",
            Self::Onion => "onion",
        }
    }
}

#[derive(Debug)]
pub struct AppState {
    /// The listener this state serves. Each has its own buckets and
    /// ceilings.
    pub side: Side,
    pub networks: Vec<Arc<StatusCache>>,
    /// The networks whose crawl history is kept.
    pub histories: Vec<Arc<History>>,
    /// Each network's NAP report.
    pub naps: Vec<Arc<NapCache>>,
    pub limiter: RateLimiter,
    /// The limits in force, as the API page states them.
    pub limits: crate::config::Limits,
    /// Snapshot downloads, per client: charged as well as `limiter`.
    pub downloads: RateLimiter,
    /// Snapshot downloads by every client together, under one key.
    pub downloads_global: RateLimiter,
    pub trusted_proxies: Vec<IpAddr>,
    /// The onion address, for `Onion-Location` on this side's pages: the
    /// clearnet side's, when one is configured.
    pub onion_location: Option<String>,
    /// The networks this site offers the node check for.
    pub checks: Vec<(String, crate::node::CheckClient)>,
    /// Node checks, per client: charged as well as `limiter`.
    pub check_limiter: RateLimiter,
    /// The networks this site takes NAP attestations on.
    pub submits: Vec<NapSubmit>,
    /// NAP submissions, per client on every network together: charged as
    /// well as `limiter`.
    pub submit_limiter: RateLimiter,
    pub site: SiteConfig,
    /// The built frontend, when one is configured.
    pub frontend: Option<Arc<Frontend>>,
    /// The MCP token mint, when one is configured.
    pub mcp: Option<crate::mcp::McpState>,
    /// The public JSON-RPC endpoint, when any network serves one.
    pub rpc: Option<crate::rpc::RpcState>,
    /// The public event stream, when any network serves one.
    pub events: Option<crate::events::EventsState>,
    /// The wallet onion, when one is configured: the pages say where it is.
    pub wallet: Option<crate::config::WalletOnionConfig>,
    /// The site's own onion address (`[onion] address`), when one is
    /// configured: the pages show it on both sides, and
    /// `GET /api/v1/networks` names it.
    pub site_onion: Option<String>,
    /// The traffic counters, when `[metrics]` is configured: one registry
    /// for both listeners ([`crate::metrics`]).
    pub metrics: Option<Arc<crate::metrics::Metrics>>,
}

/// One network's NAP submissions: the node client that sends them, and the
/// buckets every client's submissions there share.
#[derive(Debug)]
pub struct NapSubmit {
    network: String,
    client: crate::node::NapSubmitClient,
    /// What reaches the node, for everyone: `limits.nap_submit_global`.
    global: RateLimiter,
    /// New attestations the node takes, for everyone:
    /// `limits.nap_submit_hourly`.
    hourly: RateLimiter,
}

impl NapSubmit {
    pub fn new(
        network: String,
        client: crate::node::NapSubmitClient,
        limits: &crate::config::Limits,
    ) -> Self {
        // One bucket each, never swept, so never dropped as idle.
        let idle = std::time::Duration::from_secs(limits.idle_secs);
        Self {
            network,
            client,
            global: RateLimiter::new(limits.nap_submit_global, idle, 1),
            hourly: RateLimiter::new(limits.nap_submit_hourly, idle, 1),
        }
    }
}

#[derive(Debug)]
pub struct Frontend {
    pub dir: std::path::PathBuf,
    pub pages: Pages,
}

impl AppState {
    pub(crate) fn network(&self, name: &str) -> Option<&Arc<StatusCache>> {
        self.networks.iter().find(|n| n.network() == name)
    }

    fn history(&self, name: &str) -> Option<&Arc<History>> {
        self.histories.iter().find(|h| h.network() == name)
    }

    fn nap(&self, name: &str) -> Option<Arc<crate::nap::Served>> {
        self.naps
            .iter()
            .find(|n| n.network() == name)
            .and_then(|n| n.get())
    }

    /// The reachable nodes serving NAP in the crawl's latest kept export.
    fn nap_peers(&self, name: &str) -> Option<crate::nap::NapPeers> {
        let index = self.history(name).and_then(|h| h.nodes())?;
        crate::nap::NapPeers::of(&index)
    }

    fn check_client(&self, name: &str) -> Option<&crate::node::CheckClient> {
        self.checks.iter().find(|(n, _)| n == name).map(|(_, c)| c)
    }

    fn submit(&self, name: &str) -> Option<&NapSubmit> {
        self.submits.iter().find(|s| s.network == name)
    }

    /// The bucket key of a request from `peer`. On the clearnet side, the
    /// address [`client_addr`] finds; on the onion side, the circuit the
    /// PROXY line named, which the onion listener gives as `peer`.
    pub fn client_key(&self, peer: SocketAddr, headers: &HeaderMap) -> ClientKey {
        match self.side {
            Side::Clearnet => {
                ClientKey::from(client_addr(peer.ip(), headers, &self.trusted_proxies))
            }
            Side::Onion => ClientKey::circuit(peer.ip()),
        }
    }

    /// The visitor's own address, for the node check to name: none on the
    /// onion side, where a visitor has no address and every check is a
    /// live dial (plan D19).
    pub fn visitor_addr(&self, peer: SocketAddr, headers: &HeaderMap) -> Option<IpAddr> {
        match self.side {
            Side::Clearnet => Some(client_addr(peer.ip(), headers, &self.trusted_proxies)),
            Side::Onion => None,
        }
    }

    /// Drop the buckets idle past their limit. Called on a timer.
    pub fn sweep_at(&self, now: std::time::Instant) {
        self.limiter.sweep_at(now);
        self.downloads.sweep_at(now);
        self.check_limiter.sweep_at(now);
        self.submit_limiter.sweep_at(now);
        if let Some(mcp) = &self.mcp {
            mcp.sweep_at(now);
        }
    }
}

/// The address a request is limited by.
///
/// The socket's peer, unless that peer is a trusted proxy: then the
/// rightmost `X-Forwarded-For` entry that is not itself a trusted proxy,
/// which is the address the outermost trusted proxy saw. Entries further
/// left are whatever the client chose to send and are never believed.
pub fn client_addr(peer: IpAddr, headers: &HeaderMap, trusted: &[IpAddr]) -> IpAddr {
    let canonical = |a: IpAddr| match a {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(a, IpAddr::V4),
        v4 => v4,
    };
    let is_trusted = |a: IpAddr| trusted.iter().any(|t| canonical(*t) == canonical(a));
    if !is_trusted(peer) {
        return peer;
    }
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .collect::<Vec<_>>();
    for entry in forwarded.iter().rev() {
        match entry.parse::<IpAddr>() {
            Ok(addr) if is_trusted(addr) => continue,
            Ok(addr) => return addr,
            // An entry that is not an address ends the chain we can trust.
            Err(_) => break,
        }
    }
    peer
}

/// Charge one request to its client: `Some` is the 429 to send instead.
fn over_limit(state: &AppState, peer: SocketAddr, headers: &HeaderMap) -> Option<Response> {
    limited(state.limiter.check(state.client_key(peer, headers)))
}

/// The key every client's snapshot downloads share.
const EVERYONE: ClientKey = ClientKey::V4([0; 4]);

/// Charge one snapshot download to its client and to everyone's bucket:
/// `Some` is the 429 to send instead. The client's own bucket is asked
/// first, so a client over its own limit spends nothing of everyone's; a
/// download everyone's bucket refuses gives the client's token back.
fn over_download_limit(
    state: &AppState,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> Option<Response> {
    let client = state.client_key(peer, headers);
    if let Some(refused) = limited(state.downloads.check(client)) {
        return Some(refused);
    }
    let refused = limited(state.downloads_global.check(EVERYONE));
    if refused.is_some() {
        state.downloads.refund(client);
    }
    refused
}

pub(crate) fn limited(decision: Decision) -> Option<Response> {
    match decision {
        Decision::Allowed => None,
        Decision::Limited { retry_after } => {
            let secs = retry_after.as_secs_f64().ceil().max(1.0) as u64;
            let mut response = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"error": "rate limited", "retry_after_secs": secs})),
            )
                .into_response();
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(secs));
            Some(response)
        }
    }
}

async fn rate_limit(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    match over_limit(&state, peer, request.headers()) {
        None => next.run(request).await,
        Some(limited) => limited,
    }
}

async fn common_headers(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    // Where the same page is on the onion: the path and query, never the
    // host the request named.
    let onion_location = state.onion_location.as_deref().and_then(|onion| {
        let path = request.uri().path_and_query().map_or("/", |p| p.as_str());
        HeaderValue::from_str(&format!("http://{onion}{path}")).ok()
    });
    let mut response = next.run(request).await;
    let html = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    let h = response.headers_mut();
    h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    // What the TLS proxy adds on clearnet, set here too so the onion
    // listener, which tor reaches with no proxy between, sends them as
    // well.
    h.insert(
        "permissions-policy",
        HeaderValue::from_static(PERMISSIONS_POLICY),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    // Tor Browser offers the onion for a page, so only pages carry it.
    if let (Some(location), true) = (onion_location, html) {
        h.insert("onion-location", location);
    }
    response
}

/// The browser features no page of the site uses.
pub const PERMISSIONS_POLICY: &str = "camera=(), microphone=(), geolocation=(), payment=(), usb=()";

fn api_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

async fn healthz() -> &'static str {
    "ok\n"
}

async fn readyz(State(state): State<Arc<AppState>>) -> Response {
    let ready = state
        .networks
        .iter()
        .all(|n| n.get().is_some_and(|s| !s.stale));
    if ready {
        "ready\n".into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not ready\n").into_response()
    }
}

async fn networks(State(state): State<Arc<AppState>>) -> Response {
    let names: Vec<&str> = state.networks.iter().map(|n| n.network()).collect();
    Json(json!({"networks": names, "onion": state.site_onion})).into_response()
}

async fn status(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    let Some(cache) = state.network(&network) else {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    };
    match cache.get() {
        Some(snapshot) => {
            let mut response = Json(&*snapshot).into_response();
            // A snapshot is at most one poll old; let a proxy hold it briefly.
            response
                .headers_mut()
                .insert(CACHE_CONTROL, HeaderValue::from_static("public, max-age=5"));
            response
        }
        None => api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "the node has not been reached yet",
        ),
    }
}

/// The crawl's counts. `crawl` is null until `getcrawlinfo` has answered
/// once; `crawl.stale` says its counts are from `crawl.fetched_at`.
async fn crawl(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    let Some(cache) = state.network(&network) else {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    };
    match cache.get() {
        Some(snapshot) => {
            let mut response = Json(json!({
                "network": snapshot.network,
                "crawl": snapshot.crawl_served(),
            }))
            .into_response();
            response.headers_mut().insert(
                CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=30"),
            );
            response
        }
        None => api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "the node has not been reached yet",
        ),
    }
}

/// The counts of each kept export, oldest first. `kept` is false when this
/// gateway keeps no history for the network (no export token).
async fn history(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let (kept, points) = match state.history(&network) {
        Some(h) if h.is_kept() => (true, h.points()),
        Some(_) => (false, Vec::new()),
        None => (false, Vec::new()),
    };
    let mut response = Json(json!({
        "network": network,
        "kept": kept,
        "points": points,
    }))
    .into_response();
    // A new point comes once an hour.
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// The latest kept export's breakdown (`crate::breakdown`); null until one
/// is kept, and always when no history is kept for the network.
async fn breakdown(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let history = state.history(&network);
    let mut response = Json(json!({
        "network": network,
        "kept": history.is_some_and(|h| h.is_kept()),
        "breakdown": history.and_then(|h| h.breakdown()),
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// The path a kept export is downloaded at.
pub fn snapshot_path(network: &str, timestamp: u64) -> String {
    format!("/api/v1/{network}/network/snapshots/{timestamp}")
}

/// The kept exports, newest first, in the shape Bitnodes lists its
/// snapshots in (`count`, `next`, `previous`, `results`); there is one
/// page, so `next` and `previous` are null. `url` is a path on this site.
async fn snapshots(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let history = state.history(&network);
    let entries = history.map(|h| h.archive()).unwrap_or_default();
    let results: Vec<_> = entries
        .iter()
        .map(|e| {
            json!({
                "url": snapshot_path(&network, e.timestamp),
                "timestamp": e.timestamp,
                "total_nodes": e.total_nodes,
                "latest_height": e.latest_height,
                "size_bytes": e.size_bytes,
            })
        })
        .collect();
    let mut response = Json(json!({
        "network": network,
        "kept": history.is_some_and(|h| h.is_kept()),
        "count": results.len(),
        "next": null,
        "previous": null,
        "results": results,
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// Whether the client takes a gzip-encoded body.
fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            let name = parts.next().unwrap_or("");
            let refused = parts.any(|p| {
                p.strip_prefix("q=")
                    .and_then(|q| q.parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            });
            (name.eq_ignore_ascii_case("gzip") || name == "*") && !refused
        })
}

/// One kept export, in Bitnodes' snapshot shape. It is read back and
/// checked again before it is sent, so nothing the check refuses is ever
/// served, whatever is on disk.
async fn snapshot(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((network, timestamp)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    // A name is the export's timestamp in decimal digits, nothing else.
    let timestamp = match timestamp.parse::<u64>() {
        Ok(t) if !timestamp.is_empty() && timestamp.bytes().all(|b| b.is_ascii_digit()) => t,
        _ => return api_error(StatusCode::NOT_FOUND, "no such snapshot"),
    };
    let Some(history) = state.history(&network).cloned() else {
        return api_error(StatusCode::NOT_FOUND, "no such snapshot");
    };
    if !history.archive().iter().any(|e| e.timestamp == timestamp) {
        return api_error(StatusCode::NOT_FOUND, "no such snapshot");
    }
    // Only a request for a kept export is charged here: a miss costs the
    // page bucket alone.
    if let Some(limited) = over_download_limit(&state, peer, &headers) {
        return limited;
    }
    let gzip = accepts_gzip(&headers);
    let body = tokio::task::spawn_blocking(move || -> Result<Option<Vec<u8>>, HistoryError> {
        let Some(export) = history.snapshot(timestamp)? else {
            return Ok(None);
        };
        let json = serde_json::to_vec(&export).unwrap_or_default();
        if !gzip {
            return Ok(Some(json));
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &json)
            .and_then(|()| gz.finish())
            .map(Some)
            .map_err(|source| HistoryError::Io {
                path: std::path::PathBuf::from("gzip"),
                source,
            })
    })
    .await;
    let body = match body {
        Ok(Ok(Some(body))) => body,
        Ok(Ok(None)) => return api_error(StatusCode::NOT_FOUND, "no such snapshot"),
        Ok(Err(e)) => {
            tracing::warn!(network = %network, error = %e, "kept export not served");
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, "snapshot unreadable");
        }
        Err(e) => {
            tracing::warn!(network = %network, error = %e, "kept export task failed");
            return api_error(StatusCode::INTERNAL_SERVER_ERROR, "snapshot unreadable");
        }
    };
    let mut response = body.into_response();
    let h = response.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if gzip {
        h.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    h.insert(VARY, HeaderValue::from_static("accept-encoding"));
    // A kept export never changes; it is only ever removed.
    h.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400, immutable"),
    );
    response
}

/// One page of the latest kept export's nodes, filtered as the query
/// asks. `kept` is false, and the list empty, when this gateway keeps no
/// history for the network.
async fn nodes(
    State(state): State<Arc<AppState>>,
    Path(network): Path<String>,
    uri: Uri,
) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let filters = Filters::parse(uri.query().unwrap_or(""));
    let index = state.history(&network).and_then(|h| h.nodes());
    let list = index.as_ref().map(|i| i.list(&filters));
    let mut response = Json(json!({
        "network": network,
        "kept": index.is_some(),
        "list": list,
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// One node, by the ID or onion a keyed export lists it under, and its
/// history. Anything that is not such a name is a 404 and is not echoed.
/// `kept` says whether this gateway keeps the network's history, on the
/// answer and on the 404 for a name no kept export lists, so a page can
/// tell a node it does not know from a network it keeps nothing for.
async fn node(
    State(state): State<Arc<AppState>>,
    Path((network, id)): Path<(String, String)>,
) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    if !valid_id(&id) {
        return api_error(StatusCode::NOT_FOUND, "no such node");
    }
    let index = state.history(&network).and_then(|h| h.nodes());
    let kept = index.is_some();
    let Some(view) = index.and_then(|i| i.node(&id)) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "no such node", "network": network, "kept": kept})),
        )
            .into_response();
    };
    let mut response =
        Json(json!({"network": network, "kept": kept, "node": view})).into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// A JSON answer assembled from parts already serialized: each request
/// copies bytes, and the report is serialized once per refresh.
fn json_parts(parts: &[&str], max_age: &'static str) -> Response {
    let mut response = parts.concat().into_response();
    let h = response.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static(max_age));
    response
}

fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// NAP's report as the overview draws it: the heaviest [`TOP_KEYS`] keys
/// with their heaviest [`TOP_VALUES`] values, without the breakdowns, the
/// rest counted (`keys_left_out`, `values_left_out`), and the reachable
/// nodes serving NAP. `nap` is null until the node has answered once.
/// Every key is listed by `/nap/keys`, and each key's values by its own.
///
/// [`TOP_KEYS`]: crate::nap::TOP_KEYS
/// [`TOP_VALUES`]: crate::nap::TOP_VALUES
async fn nap(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let served = state.nap(&network);
    let peers = serde_json::to_string(&state.nap_peers(&network)).unwrap_or_else(|_| "null".into());
    json_parts(
        &[
            "{\"network\":",
            &json_string(&network),
            ",\"nap\":",
            served.as_ref().map_or("null", |s| s.overview_json.as_str()),
            ",\"peers\":",
            &peers,
            "}",
        ],
        "public, max-age=30",
    )
}

/// Every key the gateway keeps of the report, heaviest first, each with
/// its weights and how many values it has ([`crate::nap::KeyList`]).
/// `keys` is null until the node has answered once.
async fn nap_keys(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let served = state.nap(&network);
    json_parts(
        &[
            "{\"network\":",
            &json_string(&network),
            ",\"keys\":",
            served.as_ref().map_or("null", |s| s.keys_json.as_str()),
            "}",
        ],
        "public, max-age=30",
    )
}

/// One key of NAP's report with each value's breakdowns, and the report's
/// state. A key the report does not have is a 404 with the same shape
/// (`key` null), so a page can tell it from a report not yet had; a name
/// that cannot be a key is a 404 and is not echoed.
async fn nap_key(
    State(state): State<Arc<AppState>>,
    Path((network, key)): Path<(String, String)>,
) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    if !crate::nap::valid_key(&key) {
        return api_error(StatusCode::NOT_FOUND, "no such key");
    }
    let served = state.nap(&network);
    let view = KeyView::of(&key, served.as_ref().map(|s| &s.nap));
    let found = view.key.is_some();
    let mut body = json!({"network": network, "view": view});
    if !found {
        body["error"] = json!("no such key");
    }
    let status = if found {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    };
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=30"),
    );
    response
}

/// A NAP key's page: `nap/<key>` with the key as one escaped path segment,
/// read from the path as sent. `nap/attest` as sent is the guide; a key
/// named `attest` is linked with its letters escaped.
fn nap_key_page(raw: &str) -> Option<String> {
    let seg = raw.strip_prefix("nap/")?;
    if seg.is_empty() || seg.contains('/') || seg == "attest" {
        return None;
    }
    percent_decode(seg)
}

/// The built page every NAP key's page is filled from.
pub const NAP_KEY_PAGE: &str = "nap/key";

/// The page name of one node's page, and the node: `network/nodes/<id>`
/// with a valid ID. The built page for it is [`NODE_PAGE`].
fn node_page(page: &str) -> Option<&str> {
    page.strip_prefix("network/nodes/")
        .filter(|id| !id.contains('/'))
}

/// The built page every node's page is filled from.
pub const NODE_PAGE: &str = "network/nodes/node";

async fn api_not_found() -> Response {
    api_error(StatusCode::NOT_FOUND, "no such endpoint")
}

fn html_response(status: StatusCode, html: String) -> Response {
    let mut response = (status, html).into_response();
    let h = response.headers_mut();
    h.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    // Each view is filled from the cache at that moment.
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    // The pages carry their own policy for scripts and styles (a <meta>
    // the frontend build writes); these are the parts a <meta> cannot set.
    h.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'; base-uri 'self'; object-src 'none'"),
    );
    h.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

/// What a page view asks of the explorer, the list's query or a node, or
/// the check a visitor just asked for.
#[derive(Debug, Clone, Default)]
struct Ask<'a> {
    query: Option<&'a str>,
    node: Option<&'a str>,
    nap_key: Option<&'a str>,
    check: Option<CheckView>,
    nap_submit: Option<SubmitView>,
}

fn render(
    state: &AppState,
    template: &page::Template,
    network: &str,
    status: StatusCode,
) -> Response {
    render_asked(state, template, network, status, Ask::default())
}

fn render_asked(
    state: &AppState,
    template: &page::Template,
    network: &str,
    status: StatusCode,
    ask: Ask<'_>,
) -> Response {
    let snapshot = state.network(network).and_then(|c| c.get());
    let mut embedded = Embedded::new(
        network,
        state.networks.iter().map(|n| n.network()).collect(),
        &state.site,
        snapshot.as_deref(),
    );
    embedded.history = state.history(network).is_some_and(|h| h.is_kept());
    embedded.breakdown = state.history(network).and_then(|h| h.breakdown());
    embedded.limits = Some(state.limits);
    embedded.check_offered = state.check_client(network).is_some();
    embedded.check = ask.check;
    embedded.nap_submit_offered = state.submit(network).is_some();
    embedded.rpc = Some(crate::rpc::RpcInfo::of(state, network));
    embedded.events = Some(crate::events::EventsInfo::of(state, network));
    embedded.wallet = Some(crate::wallet::WalletInfo::of(
        state.wallet.as_ref(),
        network,
    ));
    embedded.onion = state.site_onion.as_deref();
    embedded.nap_submit = ask.nap_submit;
    // Over the onion, the attest page carries a fresh stamp challenge, for
    // a visitor with script off to solve on the command line.
    embedded.nap_stamp_asked = state.mcp.as_ref().is_some_and(|m| m.stamps_asked());
    if template.uses("ns_stamp") {
        embedded.nap_stamp = Some(stamp_offer(state, network));
    }
    // Only the archive lists the kept exports.
    if template.uses(page::ARCHIVE_ROWS) {
        embedded.archive = Some(
            state
                .history(network)
                .map(|h| h.archive())
                .unwrap_or_default(),
        );
    }
    // Only the node explorer's pages carry a list or a node.
    if template.uses(explorer::NODE_ROWS) {
        let filters = Filters::parse(ask.query.unwrap_or(""));
        embedded.nodes = state
            .history(network)
            .and_then(|h| h.nodes())
            .map(|i| i.list(&filters));
        embedded.filters = filters;
    }
    // Only NAP's overview carries the report, and only a key's page its key.
    if template.uses(crate::nap::NAP_KEY_ROWS) {
        embedded.nap = state.nap(network).map(|s| s.overview.clone());
        embedded.nap_peers = state.nap_peers(network);
    }
    if template.uses(crate::nap::NAP_VALUE_ROWS)
        && let Some(key) = ask.nap_key
    {
        let served = state.nap(network);
        embedded.nap_key = Some(KeyView::of(key, served.as_ref().map(|s| &s.nap)));
    }
    if template.uses(explorer::NODE_HISTORY) {
        embedded.node = ask.node.and_then(|id| {
            state
                .history(network)
                .and_then(|h| h.nodes())
                .and_then(|i| i.node(id))
        });
    }
    html_response(status, template.render(&Values::new(&embedded)))
}

/// Whether NAP submissions on this listener need a stamp, and a fresh
/// challenge for one on `network` when they do and it is offered there.
fn stamp_offer(state: &AppState, network: &str) -> crate::nap_submit::StampOffer {
    let mcp = state.mcp.as_ref().filter(|m| m.stamps_asked());
    crate::nap_submit::StampOffer {
        asked: mcp.is_some(),
        challenge: mcp
            .filter(|_| state.submit(network).is_some())
            .and_then(|m| m.stamp_challenge(network)),
    }
}

fn not_found_page(state: &AppState, frontend: &Frontend, path: &str) -> Response {
    let Some(template) = frontend.pages.not_found() else {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    };
    let (network, _) = page::split_network(path);
    let network = if state.network(network).is_some() {
        network
    } else {
        state.networks.first().map_or("main", |n| n.network())
    };
    render(state, template, network, StatusCode::NOT_FOUND)
}

fn redirect(to: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        response.headers_mut().insert(LOCATION, v);
    }
    response
}

/// A URL path with its `%XX` escapes decoded, or `None` if an escape is
/// malformed or the result is not UTF-8.
fn percent_decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Everything outside `/api/` and the health routes: the built frontend.
async fn frontend(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    // The MCP endpoint lives beside its page: `/mcp/`, `/signet/mcp/`.
    let path = request.uri().path().trim_start_matches('/');
    if let Some(network) = crate::mcp::endpoint::network_of(path)
        && crate::mcp::endpoint::is_for_endpoint(&request)
    {
        let network = network.to_owned();
        return crate::mcp::endpoint::serve(state, peer, network, request).await;
    }
    // The JSON-RPC endpoint: `/rpc`, `/signet/rpc`.
    if let Some(network) = crate::rpc::network_of(path) {
        let network = network.to_owned();
        return crate::rpc::serve(state, peer, network, request).await;
    }
    let Some(frontend) = &state.frontend else {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    };
    if request.method() == Method::POST {
        let (_, page_name) = page::split_network(path);
        if page_name == NAP_ATTEST_PAGE {
            return nap_submit_post(state.clone(), peer, request).await;
        }
        return check_post(state.clone(), peer, request).await;
    }
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let uri: Uri = request.uri().clone();
    let raw = uri.path().trim_start_matches('/');

    // One address per page: `/about/` is `/about`.
    if let Some(bare) = raw.strip_suffix('/') {
        return redirect(&format!("/{}", bare.trim_end_matches('/')));
    }
    // One NAP key's page: the built page for keys, filled in for that key.
    // Read before the path is decoded: the key is one segment, escaped.
    {
        let (network, page_name) = page::split_network(raw);
        if let Some(key) = nap_key_page(page_name) {
            if let Some(limited) = over_limit(&state, peer, request.headers()) {
                return limited;
            }
            if state.network(network).is_none() {
                return match (network, state.networks.first()) {
                    ("main", Some(first)) => {
                        redirect(&format!("/{}", page::page_path(first.network(), page_name)))
                    }
                    _ => not_found_page(&state, frontend, raw),
                };
            }
            let built = frontend.pages.get(&page::page_path(network, NAP_KEY_PAGE));
            let (Some(template), true) = (built, crate::nap::valid_key(&key)) else {
                return not_found_page(&state, frontend, raw);
            };
            // A key the report does not have is a miss, said on its own page.
            let missing = state
                .nap(network)
                .and_then(|s| s.nap.report.as_ref().map(|r| r.key(&key).is_none()))
                .unwrap_or(false);
            let status = if missing {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::OK
            };
            return render_asked(
                &state,
                template,
                network,
                status,
                Ask {
                    nap_key: Some(&key),
                    ..Ask::default()
                },
            );
        }
    }

    // Every check below reads the path as the file server will, decoded:
    // `/index%2ehtml` is `index.html` and must not reach it as a file.
    let Some(decoded) = percent_decode(raw) else {
        // A rendered page like any other miss, and charged like one.
        if let Some(limited) = over_limit(&state, peer, request.headers()) {
            return limited;
        }
        return not_found_page(&state, frontend, raw);
    };
    let path = decoded.as_str();

    // Under /api/ but not a version this gateway serves: JSON, as the
    // API's own misses are. `/api` itself is a page, the API's own.
    if path.starts_with("api/") {
        if let Some(limited) = over_limit(&state, peer, request.headers()) {
            return limited;
        }
        return api_not_found().await;
    }

    // One node's page: the built page for nodes, filled in for that node.
    // The built page itself is not served at its own name, and a name that
    // is not a node's is a miss like any other.
    {
        let (network, page_name) = page::split_network(path);
        if let Some(id) = node_page(page_name) {
            if let Some(limited) = over_limit(&state, peer, request.headers()) {
                return limited;
            }
            if state.network(network).is_none() {
                // As any other page: mainnet's goes to the first network
                // served when mainnet is not.
                return match (network, state.networks.first()) {
                    ("main", Some(first)) if valid_id(id) => {
                        redirect(&format!("/{}", page::page_path(first.network(), page_name)))
                    }
                    _ => not_found_page(&state, frontend, path),
                };
            }
            let built = frontend.pages.get(&page::page_path(network, NODE_PAGE));
            let (Some(template), true) = (built, valid_id(id)) else {
                return not_found_page(&state, frontend, path);
            };
            let kept = state.history(network).is_some_and(|h| h.is_kept());
            let known = state
                .history(network)
                .and_then(|h| h.nodes())
                .is_some_and(|i| i.runs.contains_key(id));
            // A node no kept export lists is a miss, said on its own page.
            let status = if kept && !known {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::OK
            };
            return render_asked(
                &state,
                template,
                network,
                status,
                Ask {
                    node: Some(id),
                    ..Ask::default()
                },
            );
        }
    }

    if frontend.pages.get(path).is_some() || path.to_ascii_lowercase().ends_with(".html") {
        if let Some(limited) = over_limit(&state, peer, request.headers()) {
            return limited;
        }
        // A built page is a template: it is only ever sent filled in.
        let Some(template) = frontend.pages.get(path) else {
            return not_found_page(&state, frontend, path);
        };
        let (network, page_name) = page::split_network(path);
        if state.network(network).is_none() {
            // Mainnet is the root; a gateway without it sends the root's
            // pages to the first network it serves.
            return match (network, state.networks.first()) {
                ("main", Some(first)) => {
                    redirect(&format!("/{}", page::page_path(first.network(), page_name)))
                }
                _ => not_found_page(&state, frontend, path),
            };
        }
        return render_asked(
            &state,
            template,
            network,
            StatusCode::OK,
            Ask {
                query: uri.query(),
                ..Ask::default()
            },
        );
    }

    // Any other file of the build: a script, stylesheet or image. A
    // directory is not listed or redirected, so `/_app` is a plain miss.
    let immutable = path.starts_with("_app/immutable/");
    let headers = request.headers().clone();
    let mut response = match ServeDir::new(&frontend.dir)
        .append_index_html_on_directories(false)
        .oneshot(request)
        .await
    {
        Ok(r) => r.into_response(),
        Err(never) => match never {},
    };
    if response.status() == StatusCode::NOT_FOUND {
        if let Some(limited) = over_limit(&state, peer, &headers) {
            return limited;
        }
        return not_found_page(&state, frontend, path);
    }
    if response.status().is_success() {
        let cache = if immutable {
            "public, max-age=31536000, immutable"
        } else {
            "public, max-age=300"
        };
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static(cache));
    }
    response
}

/// The page every check is answered on.
pub const CHECK_PAGE: &str = "network/check";

/// Whether a form came from this site. A browser says where a request
/// comes from: `Sec-Fetch-Site`, and `Origin` on a POST. Another site's page
/// could otherwise post the form from a visitor's browser and spend that
/// visitor's checks (it could not read the answer). `Sec-Fetch-Site`, which
/// every current browser sends, decides when present. Without it, an
/// `Origin` must be this host; `Origin: null` says nothing, since a browser
/// sends it for this site's own form under the site's `no-referrer` policy.
/// A client that sends neither (a script, an old browser) is let through.
/// `authority` is the request's own (its URI's, as HTTP/2 carries it), used
/// when there is no `Host` header.
pub(crate) fn same_origin(headers: &HeaderMap, authority: Option<&str>) -> bool {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if let Some(site) = header("sec-fetch-site") {
        return matches!(site, "same-origin" | "none");
    }
    match header("origin") {
        None | Some("null") => true,
        Some(origin) => {
            let origin_authority = authority_of(origin);
            match (origin_authority, header("host").or(authority)) {
                (Some(a), Some(host)) => a.eq_ignore_ascii_case(host),
                _ => false,
            }
        }
    }
}

/// An origin's authority: `https://example.org:8080` is `example.org:8080`.
fn authority_of(origin: &str) -> Option<&str> {
    origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
}

/// `POST {network}/network/check`: check the address the form gives, and
/// answer with the check's page. Nothing of the check is logged at any
/// level, kept, or cached: the address is shown back in this one answer.
async fn check_post(state: Arc<AppState>, peer: SocketAddr, request: Request) -> Response {
    let Some(frontend) = &state.frontend else {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    };
    let path = request.uri().path().trim_start_matches('/').to_owned();
    let (network, page_name) = page::split_network(&path);
    let network = network.to_owned();
    let template = frontend.pages.get(&page::page_path(&network, CHECK_PAGE));
    let (Some(template), true, true) = (
        template,
        page_name == CHECK_PAGE,
        state.network(&network).is_some(),
    ) else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    let headers = request.headers().clone();
    let authority = request.uri().authority().map(|a| a.as_str().to_owned());
    if let Some(limited) = over_limit(&state, peer, &headers) {
        return limited;
    }
    let answer = |status: StatusCode, view: CheckView| {
        let mut response = render_asked(
            &state,
            template,
            &network,
            status,
            Ask {
                check: Some(view),
                ..Ask::default()
            },
        );
        // The answer is this visitor's alone.
        response
            .headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
        response
    };
    let body = axum::body::to_bytes(request.into_body(), crate::check::BODY_MAX).await;
    let Ok(body) = body else {
        return answer(
            StatusCode::PAYLOAD_TOO_LARGE,
            CheckView::refused("", Refusal::Invalid, None),
        );
    };
    let address = crate::check::form_address(&body).unwrap_or_default();
    if !same_origin(&headers, authority.as_deref()) {
        return answer(
            StatusCode::FORBIDDEN,
            CheckView::refused(&address, Refusal::CrossSite, None),
        );
    }
    if !crate::check::plausible(&address) {
        return answer(
            StatusCode::BAD_REQUEST,
            CheckView::refused(&address, Refusal::Invalid, None),
        );
    }
    let Some(client) = state.check_client(&network) else {
        return answer(
            StatusCode::NOT_FOUND,
            CheckView::refused(&address, Refusal::NotOffered, None),
        );
    };
    let visitor = state.visitor_addr(peer, &headers);
    if let Decision::Limited { retry_after } =
        state.check_limiter.check(state.client_key(peer, &headers))
    {
        let secs = retry_after.as_secs_f64().ceil().max(1.0) as u64;
        let mut response = answer(
            StatusCode::TOO_MANY_REQUESTS,
            CheckView::refused(&address, Refusal::Limited, Some(secs)),
        );
        response
            .headers_mut()
            .insert(RETRY_AFTER, HeaderValue::from(secs));
        return response;
    }
    let view = match client.check(&address, visitor).await {
        Ok(value) => match crate::check::Answer::project(&value) {
            Ok(a) => CheckView {
                address: address.clone(),
                answer: Some(a),
                refusal: None,
                retry_after_secs: None,
            },
            Err(_) => CheckView::refused(&address, Refusal::Unavailable, None),
        },
        Err(e) => {
            let (refusal, retry) = crate::check::refusal(&e);
            CheckView::refused(&address, refusal, retry)
        }
    };
    answer(StatusCode::OK, view)
}

/// The page NAP submissions are answered on.
pub const NAP_ATTEST_PAGE: &str = "nap/attest";

fn retry_secs(retry_after: std::time::Duration) -> u64 {
    retry_after.as_secs_f64().ceil().max(1.0) as u64
}

/// Hand one attestation to `network`'s node, charging the visitor's bucket,
/// everyone's, and the network's hourly ceiling first. A submission the
/// gateway refuses unasked costs nothing; one a later limit refuses gives
/// back what the earlier ones charged. The ceiling counts new attestations
/// only: it is given back when the node refuses one or replaces one it
/// held, but not when the answer is lost, since the node may have taken it.
/// Nothing here logs the submission, its visitor or the answer.
///
/// Where this listener asks a stamp (the onion's), `stamp` must be one: its
/// free checks come before any bucket is charged, its work is checked once
/// the visitor's bucket and everyone's are charged (a hash costs the
/// gateway what a submission does), and it is spent just before the node is
/// asked. The answer's second part says whether the stamp is still unspent,
/// so a refused form can show it back.
async fn submit_attestation(
    state: &AppState,
    network: &str,
    client: ClientKey,
    message: &str,
    signature: &str,
    stamp: Option<&crate::mcp::Stamp>,
) -> (SubmitView, bool) {
    let refused = |r: SubmitRefusal, retry: Option<u64>| (SubmitView::refused(r, retry), true);
    let (Some(message), Some(signature)) = (
        crate::nap_submit::message(message),
        crate::nap_submit::signature(signature),
    ) else {
        return refused(SubmitRefusal::Invalid, None);
    };
    let Some(submit) = state.submit(network) else {
        return refused(SubmitRefusal::NotOffered, None);
    };
    let stamps = state.mcp.as_ref().filter(|m| m.stamps_asked());
    let opened = match stamps {
        None => None,
        Some(mcp) => {
            let Some(stamp) = stamp else {
                return refused(SubmitRefusal::Stamp, None);
            };
            match mcp.open_stamp(network, stamp) {
                Ok(opened) => Some((mcp, opened, stamp.counter)),
                Err((r, retry)) => return refused(r, retry),
            }
        }
    };
    if let Decision::Limited { retry_after } = state.submit_limiter.check(client) {
        return refused(SubmitRefusal::Limited, Some(retry_secs(retry_after)));
    }
    if let Decision::Limited { retry_after } = submit.global.check(EVERYONE) {
        state.submit_limiter.refund(client);
        return refused(SubmitRefusal::Busy, Some(retry_secs(retry_after)));
    }
    let checked = match opened {
        None => None,
        Some((mcp, opened, counter)) => match mcp.verify_stamp(opened, counter).await {
            Ok(checked) => Some((mcp, checked)),
            Err((r, retry)) => {
                // Nothing was checked when the checker was busy or failed:
                // the visitor may send it again at no cost.
                if matches!(r, SubmitRefusal::Busy | SubmitRefusal::Unavailable) {
                    state.submit_limiter.refund(client);
                    submit.global.refund(EVERYONE);
                }
                return refused(r, retry);
            }
        },
    };
    if let Decision::Limited { retry_after } = submit.hourly.check(EVERYONE) {
        state.submit_limiter.refund(client);
        submit.global.refund(EVERYONE);
        return refused(SubmitRefusal::Ceiling, Some(retry_secs(retry_after)));
    }
    if let Some((mcp, checked)) = checked
        && let Err((r, retry)) = mcp.spend_stamp(checked).await
    {
        submit.hourly.refund(EVERYONE);
        // Spent by another request: that one paid. Otherwise the site could
        // not record the spend, the stamp is still good, and the visitor
        // pays nothing for trying again.
        let spent = r == SubmitRefusal::StampSpent;
        if !spent {
            state.submit_limiter.refund(client);
            submit.global.refund(EVERYONE);
        }
        return (SubmitView::refused(r, retry), !spent);
    }
    // From here every bucket stays charged, even if the visitor goes away
    // before the node answers: the node may have taken the attestation.
    let view = match submit.client.submit(&message, &signature).await {
        Ok(answer) => match crate::nap_submit::Accepted::project(&answer) {
            Ok(accepted) => {
                if accepted.replaced {
                    submit.hourly.refund(EVERYONE);
                }
                SubmitView::accepted(accepted)
            }
            Err(_) => SubmitView::refused(SubmitRefusal::Unavailable, None),
        },
        Err(e) => {
            // A lost answer may follow a stored attestation: its place stays
            // spent.
            if crate::nap_submit::took_nothing(&e) {
                submit.hourly.refund(EVERYONE);
            }
            let (refusal, retry) = crate::nap_submit::refusal(&e);
            SubmitView::refused(refusal, retry)
        }
    };
    (view, stamps.is_none())
}

/// `GET /api/v1/{network}/nap/stamp`: a new stamp challenge at the tip,
/// where this listener's NAP submissions need one (the onion's).
async fn nap_stamp(
    State(state): State<Arc<AppState>>,
    Path(network): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let refuse = |status: StatusCode, reason: &str, error: &str| {
        private_answer(
            (status, Json(json!({"error": error, "reason": reason}))).into_response(),
            None,
        )
    };
    let Some(mcp) = state.mcp.as_ref().filter(|m| m.stamps_asked()) else {
        return refuse(
            StatusCode::NOT_FOUND,
            "not_needed",
            "a NAP submission at this address needs no stamp",
        );
    };
    if state.submit(&network).is_none() {
        return refuse(
            StatusCode::NOT_FOUND,
            "not_offered",
            "this site takes no attestations on this network",
        );
    }
    if !same_origin(&headers, uri.authority().map(|a| a.as_str())) {
        return refuse(
            StatusCode::FORBIDDEN,
            "cross_site",
            "a stamp is asked for from this site's own pages or a client of its own",
        );
    }
    match mcp.stamp_challenge(&network) {
        Some(c) => private_answer(Json(c).into_response(), None),
        None => refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "the site does not know the chain yet: try again shortly",
        ),
    }
}

/// The status a submission's answer is sent with, and its `Retry-After`.
fn submit_status(view: &SubmitView) -> (StatusCode, Option<u64>) {
    match view.refusal {
        None => (StatusCode::OK, None),
        Some(r) => (
            StatusCode::from_u16(r.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            if r.status() == 429 {
                view.retry_after_secs
            } else {
                None
            },
        ),
    }
}

fn private_answer(mut response: Response, retry: Option<u64>) -> Response {
    let h = response.headers_mut();
    // The answer is this visitor's alone.
    h.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    if let Some(secs) = retry {
        h.insert(RETRY_AFTER, HeaderValue::from(secs));
    }
    response
}

/// `POST {network}/nap/attest`: hand the node the attestation the form
/// gives, and answer with the attest page. Nothing of it is logged at any
/// level, kept, or cached: what the visitor sent is shown back in this one
/// answer when it was refused, so they can mend it.
async fn nap_submit_post(state: Arc<AppState>, peer: SocketAddr, request: Request) -> Response {
    let Some(frontend) = &state.frontend else {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    };
    let path = request.uri().path().trim_start_matches('/').to_owned();
    let (network, _) = page::split_network(&path);
    let network = network.to_owned();
    let template = frontend
        .pages
        .get(&page::page_path(&network, NAP_ATTEST_PAGE));
    let (Some(template), true) = (template, state.network(&network).is_some()) else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    let headers = request.headers().clone();
    let authority = request.uri().authority().map(|a| a.as_str().to_owned());
    if let Some(limited) = over_limit(&state, peer, &headers) {
        return limited;
    }
    let answer = |view: SubmitView, status: Option<StatusCode>| {
        let (code, retry) = submit_status(&view);
        let response = render_asked(
            &state,
            template,
            &network,
            status.unwrap_or(code),
            Ask {
                nap_submit: Some(view),
                ..Ask::default()
            },
        );
        private_answer(response, retry)
    };
    let Ok(body) = axum::body::to_bytes(request.into_body(), crate::nap_submit::BODY_MAX).await
    else {
        return answer(
            SubmitView::refused(SubmitRefusal::Invalid, None),
            Some(StatusCode::PAYLOAD_TOO_LARGE),
        );
    };
    let fields = crate::nap_submit::form_fields(&body);
    let (mut view, stamp_unspent) = if !same_origin(&headers, authority.as_deref()) {
        (SubmitView::refused(SubmitRefusal::CrossSite, None), true)
    } else {
        let client = state.client_key(peer, &headers);
        let stamp = crate::mcp::Stamp::parse(&fields.stamp);
        submit_attestation(
            &state,
            &network,
            client,
            &fields.message,
            &fields.signature,
            stamp.as_ref(),
        )
        .await
    };
    if let Some(metrics) = &state.metrics {
        metrics.nap_submission(state.side, &network, view.accepted.is_some());
    }
    if view.refusal.is_some() {
        view.message = fields.message;
        view.signature = fields.signature;
        // A stamp refused for itself, or spent, is no use sent again.
        let stamp_refused = matches!(
            view.refusal,
            Some(SubmitRefusal::Stamp | SubmitRefusal::StampStale | SubmitRefusal::StampSpent)
        );
        if stamp_unspent && !stamp_refused && state.mcp.as_ref().is_some_and(|m| m.stamps_asked()) {
            view.stamp = fields.stamp;
        }
    }
    answer(view, None)
}

/// `POST /api/v1/{network}/nap/submit`: the same as the form, as JSON:
/// `{"message": "...", "signature": "..."}` in, and out the attestation the
/// node took, or a `refusal` (one word a program can act on) and an
/// `error` (a sentence).
async fn nap_submit_api(
    State(state): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(network): Path<String>,
    request: Request,
) -> Response {
    if state.network(&network).is_none() {
        return api_error(StatusCode::NOT_FOUND, "no such network");
    }
    let headers = request.headers().clone();
    let authority = request.uri().authority().map(|a| a.as_str().to_owned());
    // JSON only: another site's page cannot send it without asking first,
    // and this site never says yes.
    let json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return api_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "send the attestation as application/json",
        );
    }
    let view = if !same_origin(&headers, authority.as_deref()) {
        SubmitView::refused(SubmitRefusal::CrossSite, None)
    } else {
        let Ok(body) = axum::body::to_bytes(request.into_body(), crate::nap_submit::BODY_MAX).await
        else {
            return api_error(StatusCode::PAYLOAD_TOO_LARGE, "the request is too large");
        };
        let value = serde_json::from_slice::<serde_json::Value>(&body).ok();
        let fields: Option<(String, String)> = value.as_ref().and_then(|v| {
            Some((
                v.get("message")?.as_str()?.to_owned(),
                v.get("signature")?.as_str()?.to_owned(),
            ))
        });
        // The stamp as an object, or as the solver's line in a string.
        let stamp = value
            .as_ref()
            .and_then(|v| v.get("stamp"))
            .and_then(|s| match s {
                serde_json::Value::String(text) => crate::mcp::Stamp::parse(text),
                other => serde_json::from_value(other.clone()).ok(),
            });
        match fields {
            Some((message, signature)) => {
                let client = state.client_key(peer, &headers);
                submit_attestation(
                    &state,
                    &network,
                    client,
                    &message,
                    &signature,
                    stamp.as_ref(),
                )
                .await
                .0
            }
            None => SubmitView::refused(SubmitRefusal::Invalid, None),
        }
    };
    if let Some(metrics) = &state.metrics {
        metrics.nap_submission(state.side, &network, view.accepted.is_some());
    }
    let (status, retry) = submit_status(&view);
    let mut body = json!({
        "network": network,
        "accepted": view.accepted,
        "refusal": view.refusal.map(SubmitRefusal::name),
        "retry_after_secs": view.retry_after_secs,
    });
    if let Some(r) = view.refusal {
        body["error"] = json!(r.sentence());
    }
    private_answer((status, Json(body)).into_response(), retry)
}

pub fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/networks", get(networks))
        .route("/{network}/status", get(status))
        .route("/{network}/network", get(crawl))
        .route("/{network}/network/history", get(history))
        .route("/{network}/network/breakdown", get(breakdown))
        .route("/{network}/network/snapshots", get(snapshots))
        .route("/{network}/network/snapshots/{timestamp}", get(snapshot))
        .route("/{network}/network/nodes", get(nodes))
        .route("/{network}/network/nodes/{id}", get(node))
        .route("/{network}/mcp/challenge", get(crate::mcp::challenge))
        .route("/{network}/mcp/token", post(crate::mcp::token))
        .route("/{network}/mcp/tools", get(crate::mcp::endpoint::tools))
        .route("/{network}/rpc", get(crate::rpc::info))
        .route("/{network}/events", get(crate::events::info))
        .route("/{network}/wallet", get(crate::wallet::info))
        .route("/{network}/nap", get(nap))
        .route("/{network}/nap/keys", get(nap_keys))
        .route("/{network}/nap/keys/{key}", get(nap_key))
        .route("/{network}/nap/submit", post(nap_submit_api))
        .route("/{network}/nap/stamp", get(nap_stamp))
        .fallback(api_not_found)
        .layer(middleware::from_fn_with_state(state.clone(), rate_limit));

    let router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .nest("/api/v1", api)
        .fallback(frontend)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            common_headers,
        ));
    let router = match state.side {
        Side::Clearnet => router,
        // The clearnet proxy compresses; tor does not, and onion circuits
        // are slow. Streams of server-sent events, and what is already
        // encoded, are left as they are.
        Side::Onion => router.layer(tower_http::compression::CompressionLayer::new()),
    };
    // The event stream's gRPC paths, outside the page layers: gRPC has its
    // own headers, limits and framing, and is never compressed here.
    let router = match crate::events::service(state.clone()) {
        Some(service) => router
            .route_service(crate::events::SUBSCRIBE_PATH, service.clone())
            .route_service(crate::events::WATCH_PATH, service),
        None => router,
    };
    // The traffic counters, outermost, so every answer is counted: the
    // events' too, and each layer's refusals.
    let router = match state.metrics {
        Some(_) => router.layer(middleware::from_fn_with_state(state.clone(), count_traffic)),
        None => router,
    };
    router.with_state(state)
}

/// What a request is for, read from its route before it is served; `None`
/// for the frontend's, which its answer decides ([`frontend_surface`]).
/// The path is only matched against the routes: it is never kept.
fn surface_of(request: &Request) -> Option<Surface> {
    let path = request.uri().path();
    if path == "/healthz" || path == "/readyz" {
        return Some(Surface::Health);
    }
    if path == crate::events::SUBSCRIBE_PATH || path == crate::events::WATCH_PATH {
        return Some(Surface::Events);
    }
    if let Some(api) = path.strip_prefix("/api/") {
        let parts: Vec<&str> = api.split('/').collect();
        return Some(match parts.as_slice() {
            ["v1", _, "wallet"] => Surface::WalletInfo,
            ["v1", _, "nap", "submit"] => Surface::Nap,
            _ => Surface::Api,
        });
    }
    let trimmed = path.trim_start_matches('/');
    if crate::mcp::endpoint::network_of(trimmed).is_some()
        && crate::mcp::endpoint::is_for_endpoint(request)
    {
        return Some(Surface::Mcp);
    }
    if crate::rpc::network_of(trimmed).is_some() {
        return Some(Surface::Rpc);
    }
    if request.method() == Method::POST && page::split_network(trimmed).1 == NAP_ATTEST_PAGE {
        return Some(Surface::Nap);
    }
    None
}

/// What the frontend served, by its answer: a page (HTML, or a page's
/// redirect or its client's limit), a file, or something else.
fn frontend_surface(response: &Response) -> Surface {
    let status = response.status();
    if is_html(response) || status.is_redirection() || status == StatusCode::TOO_MANY_REQUESTS {
        Surface::Page
    } else if status.is_success() {
        Surface::Static
    } else {
        Surface::Other
    }
}

fn is_html(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"))
}

/// Count each answer by its listener, route and status class, and each
/// page served by its network. Nothing of the request but its route is
/// read: no address, header, query or path is kept.
async fn count_traffic(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(metrics) = state.metrics.clone() else {
        return next.run(request).await;
    };
    let surface = surface_of(&request);
    let page_view = matches!(*request.method(), Method::GET | Method::POST);
    let network = crate::metrics::network_label(
        page::split_network(request.uri().path().trim_start_matches('/')).0,
    );
    let response = next.run(request).await;
    let surface = surface.unwrap_or_else(|| frontend_surface(&response));
    metrics.request(state.side, surface, response.status());
    if surface == Surface::Page && page_view && response.status().is_success() && is_html(&response)
    {
        metrics.page_view(state.side, network);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(xff: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in xff {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn paths_are_decoded_as_the_file_server_decodes_them() {
        assert_eq!(
            percent_decode("index%2ehtml").as_deref(),
            Some("index.html")
        );
        assert_eq!(percent_decode("a%2Fb%20c").as_deref(), Some("a/b c"));
        assert_eq!(percent_decode("plain").as_deref(), Some("plain"));
        assert_eq!(percent_decode("bad%2"), None);
        assert_eq!(percent_decode("bad%zz"), None);
        assert_eq!(percent_decode("bad%ff"), None);
    }

    #[test]
    fn a_forms_origin_is_its_host_or_the_requests_own_authority() {
        let h = |pairs: &[(&str, &str)]| {
            let mut m = HeaderMap::new();
            for (k, v) in pairs {
                m.insert(
                    axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    HeaderValue::from_str(v).unwrap(),
                );
            }
            m
        };
        let site = "site.example:8443";
        let origin = "https://site.example:8443";
        // HTTP/1.1: the Host header.
        assert!(same_origin(&h(&[("origin", origin), ("host", site)]), None));
        // HTTP/2: no Host header, the request's own authority.
        assert!(same_origin(&h(&[("origin", origin)]), Some(site)));
        assert!(!same_origin(
            &h(&[("origin", "https://elsewhere.example")]),
            Some(site)
        ));
        assert!(!same_origin(&h(&[("origin", origin)]), None));
        // Sec-Fetch-Site decides when present; Origin: null says nothing.
        assert!(same_origin(&h(&[("origin", "null")]), None));
        assert!(!same_origin(
            &h(&[("origin", origin), ("sec-fetch-site", "cross-site")]),
            Some(site)
        ));
    }

    #[test]
    fn an_untrusted_peer_cannot_name_its_own_address() {
        let got = client_addr(
            ip("198.51.100.4"),
            &headers(&["203.0.113.9"]),
            &[ip("127.0.0.1")],
        );
        assert_eq!(got, ip("198.51.100.4"));
    }

    #[test]
    fn a_trusted_proxy_is_believed_for_its_own_entry_only() {
        let trusted = [ip("127.0.0.1")];
        // The client sent a forged entry; the proxy appended the real one.
        let got = client_addr(
            ip("127.0.0.1"),
            &headers(&["10.9.9.9, 203.0.113.9"]),
            &trusted,
        );
        assert_eq!(got, ip("203.0.113.9"));
        // The same across two header lines.
        let got = client_addr(
            ip("127.0.0.1"),
            &headers(&["10.9.9.9", "203.0.113.9"]),
            &trusted,
        );
        assert_eq!(got, ip("203.0.113.9"));
    }

    #[test]
    fn a_chain_of_trusted_proxies_is_walked_from_the_right() {
        let trusted = [ip("127.0.0.1"), ip("192.0.2.1")];
        let got = client_addr(
            ip("127.0.0.1"),
            &headers(&["203.0.113.9, 192.0.2.1"]),
            &trusted,
        );
        assert_eq!(got, ip("203.0.113.9"));
    }

    #[test]
    fn a_trusted_proxy_with_no_usable_header_is_limited_as_itself() {
        let trusted = [ip("127.0.0.1")];
        assert_eq!(
            client_addr(ip("127.0.0.1"), &headers(&[]), &trusted),
            ip("127.0.0.1")
        );
        assert_eq!(
            client_addr(
                ip("127.0.0.1"),
                &headers(&["203.0.113.9, unknown"]),
                &trusted
            ),
            ip("127.0.0.1")
        );
    }

    #[test]
    fn an_ipv4_mapped_peer_matches_its_ipv4_proxy_entry() {
        let got = client_addr(
            ip("::ffff:127.0.0.1"),
            &headers(&["203.0.113.9"]),
            &[ip("127.0.0.1")],
        );
        assert_eq!(got, ip("203.0.113.9"));
    }
}
