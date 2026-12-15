//! Traffic counters, for the operator: how much each listener serves, and
//! of what.
//!
//! Counters only. Nothing here names a visitor: no address, circuit,
//! token, User-Agent, referrer, query or path is ever a label, and no
//! request is logged. Every label value comes from a set fixed in this
//! code, or, for an MCP tool, from the site's own node's tool list; any
//! other value is counted as `other`. However many distinct requests
//! clients send, the number of series stays bounded.
//!
//! Both listeners count into one registry, with the listener as the
//! `side` label (`clearnet` or `onion`). The registry is served in
//! Prometheus' text format on a listener of its own (`[metrics] listen`,
//! loopback only), never on the public ones ([`router`]).
//!
//! | Series | Labels |
//! |---|---|
//! | `satd_site_requests_total` | `side`, `surface`, `class` |
//! | `satd_site_page_views_total` | `side`, `network` |
//! | `satd_site_rate_limited_total` | `side`, `surface` |
//! | `satd_site_rpc_calls_total` | `side`, `network`, `method` |
//! | `satd_site_mcp_tool_calls_total` | `side`, `network`, `tool` |
//! | `satd_site_tokens_minted_total` | `side`, `network` |
//! | `satd_site_event_streams_opened_total` | `side`, `network`, `kind` |
//! | `satd_site_event_streams_open` | `side`, `network` |
//! | `satd_site_nap_submissions_total` | `side`, `network`, `outcome` |
//! | `satd_site_build_info` | `version` |

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::http::Side;

/// What a value outside a label's fixed set is counted as.
pub const OTHER: &str = "other";

/// The networks a `network` label names.
pub const NETWORKS: [&str; 5] = ["main", "signet", "testnet4", "testnet5", "regtest"];

/// The most distinct MCP tool names counted apart; past them, `other`.
pub const MAX_TOOLS: usize = 128;

/// The longest MCP tool name counted apart.
const MAX_TOOL_NAME: usize = 64;

/// The `network` label for a network's name.
pub fn network_label(name: &str) -> &'static str {
    NETWORKS
        .iter()
        .find(|n| **n == name)
        .copied()
        .unwrap_or(OTHER)
}

/// The `tool` label for a tool call's name: the name when the site's node
/// lists it (among the first [`MAX_TOOLS`]) and it is short and plain,
/// else `other`. Whatever a client sends, the label is one of the node's
/// own names.
pub fn tool_label<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Cow<'static, str> {
    let plain = !name.is_empty()
        && name.len() <= MAX_TOOL_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.');
    if plain && known.into_iter().take(MAX_TOOLS).any(|k| k == name) {
        Cow::Owned(name.to_owned())
    } else {
        Cow::Borrowed(OTHER)
    }
}

/// What a request was for, by the route that served it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// A page of the built frontend (HTML), its redirects and its misses.
    Page,
    /// The JSON API under `/api/`.
    Api,
    /// The public MCP endpoint.
    Mcp,
    /// The public JSON-RPC endpoint.
    Rpc,
    /// The event stream (gRPC).
    Events,
    /// A NAP submission: the attest form or the API's.
    Nap,
    /// `GET /api/v1/{network}/wallet`: where the wallet onion is.
    WalletInfo,
    /// The frontend's files: scripts, styles, fonts, icons.
    Static,
    /// `/healthz` and `/readyz`.
    Health,
    /// Anything else: a miss outside the pages, a method not served.
    Other,
}

impl Surface {
    pub fn label(self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Api => "api",
            Self::Mcp => "mcp",
            Self::Rpc => "rpc",
            Self::Events => "events",
            Self::Nap => "nap",
            Self::WalletInfo => "wallet_info",
            Self::Static => "static",
            Self::Health => "health",
            Self::Other => OTHER,
        }
    }
}

/// The `class` label for a status.
pub fn class(status: StatusCode) -> &'static str {
    match status.as_u16() {
        200..=299 => "2xx",
        300..=399 => "3xx",
        400..=499 => "4xx",
        500..=599 => "5xx",
        _ => OTHER,
    }
}

/// One family of series: its values by their labels.
#[derive(Debug)]
struct Family {
    name: &'static str,
    help: &'static str,
    kind: &'static str,
    labels: &'static [&'static str],
    values: Mutex<BTreeMap<Vec<Cow<'static, str>>, i64>>,
}

impl Family {
    const fn new(
        name: &'static str,
        kind: &'static str,
        help: &'static str,
        labels: &'static [&'static str],
    ) -> Self {
        Self {
            name,
            help,
            kind,
            labels,
            values: Mutex::new(BTreeMap::new()),
        }
    }

    fn add(&self, values: Vec<Cow<'static, str>>, delta: i64) {
        debug_assert_eq!(values.len(), self.labels.len(), "{}", self.name);
        let mut map = self
            .values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *map.entry(values).or_insert(0) += delta;
    }

    fn inc(&self, values: &[&'static str]) {
        self.add(values.iter().map(|v| Cow::Borrowed(*v)).collect(), 1);
    }

    fn render(&self, out: &mut String) {
        let _ = writeln!(out, "# HELP {} {}", self.name, self.help);
        let _ = writeln!(out, "# TYPE {} {}", self.name, self.kind);
        let map = self
            .values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (values, n) in map.iter() {
            out.push_str(self.name);
            if !values.is_empty() {
                out.push('{');
                for (i, (label, value)) in self.labels.iter().zip(values).enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{label}=\"{}\"", escape(value));
                }
                out.push('}');
            }
            let _ = writeln!(out, " {n}");
        }
    }
}

/// A label value as the text format writes it. Every value is from a
/// fixed set, but none is written unescaped.
fn escape(value: &str) -> Cow<'_, str> {
    if !value.contains(['\\', '"', '\n']) {
        return Cow::Borrowed(value);
    }
    Cow::Owned(
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n"),
    )
}

/// The registry both listeners count into.
#[derive(Debug)]
pub struct Metrics {
    requests: Family,
    page_views: Family,
    rate_limited: Family,
    rpc_calls: Family,
    mcp_tool_calls: Family,
    tokens_minted: Family,
    streams_opened: Family,
    streams_open: Family,
    nap_submissions: Family,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

impl Metrics {
    pub fn new() -> Self {
        Self {
            requests: Family::new(
                "satd_site_requests_total",
                "counter",
                "HTTP requests answered, by listener, route and status class.",
                &["side", "surface", "class"],
            ),
            page_views: Family::new(
                "satd_site_page_views_total",
                "counter",
                "Pages (HTML) served with a 2xx status, by listener and network.",
                &["side", "network"],
            ),
            rate_limited: Family::new(
                "satd_site_rate_limited_total",
                "counter",
                "Requests answered 429, by listener and route.",
                &["side", "surface"],
            ),
            rpc_calls: Family::new(
                "satd_site_rpc_calls_total",
                "counter",
                "JSON-RPC calls answered, each call of a batch apart, by method (other: off the allowlist or malformed).",
                &["side", "network", "method"],
            ),
            mcp_tool_calls: Family::new(
                "satd_site_mcp_tool_calls_total",
                "counter",
                "MCP tool calls passed to the node, by tool (other: not on the node's tool list).",
                &["side", "network", "tool"],
            ),
            tokens_minted: Family::new(
                "satd_site_tokens_minted_total",
                "counter",
                "MCP tokens minted.",
                &["side", "network"],
            ),
            streams_opened: Family::new(
                "satd_site_event_streams_opened_total",
                "counter",
                "Event streams the node opened, by kind.",
                &["side", "network", "kind"],
            ),
            streams_open: Family::new(
                "satd_site_event_streams_open",
                "gauge",
                "Event streams open now.",
                &["side", "network"],
            ),
            nap_submissions: Family::new(
                "satd_site_nap_submissions_total",
                "counter",
                "NAP submissions answered, by outcome.",
                &["side", "network", "outcome"],
            ),
        }
    }

    /// One HTTP request answered with `status`.
    pub fn request(&self, side: Side, surface: Surface, status: StatusCode) {
        self.requests
            .inc(&[side.label(), surface.label(), class(status)]);
        if status == StatusCode::TOO_MANY_REQUESTS {
            self.rate_limited.inc(&[side.label(), surface.label()]);
        }
    }

    /// One page served with a 2xx status.
    pub fn page_view(&self, side: Side, network: &str) {
        self.page_views.inc(&[side.label(), network_label(network)]);
    }

    /// One JSON-RPC call answered: `method` is the allowlist's entry, or
    /// `None` for a call off it.
    pub fn rpc_call(&self, side: Side, network: &str, method: Option<&'static str>) {
        self.rpc_calls.inc(&[
            side.label(),
            network_label(network),
            method.unwrap_or(OTHER),
        ]);
    }

    /// One MCP tool call passed on; `tool` from [`tool_label`].
    pub fn mcp_tool_call(&self, side: Side, network: &str, tool: Cow<'static, str>) {
        self.mcp_tool_calls.add(
            vec![
                Cow::Borrowed(side.label()),
                Cow::Borrowed(network_label(network)),
                tool,
            ],
            1,
        );
    }

    pub fn token_minted(&self, side: Side, network: &str) {
        self.tokens_minted
            .inc(&[side.label(), network_label(network)]);
    }

    /// One event stream opened: counted, and held open until the guard
    /// goes.
    pub fn stream_opened(
        self: &Arc<Self>,
        side: Side,
        network: &str,
        kind: StreamKind,
    ) -> OpenStream {
        let network = network_label(network);
        self.streams_opened
            .inc(&[side.label(), network, kind.label()]);
        self.streams_open
            .add(vec![Cow::Borrowed(side.label()), Cow::Borrowed(network)], 1);
        OpenStream {
            metrics: self.clone(),
            side,
            network,
        }
    }

    pub fn nap_submission(&self, side: Side, network: &str, accepted: bool) {
        self.nap_submissions.inc(&[
            side.label(),
            network_label(network),
            if accepted { "accepted" } else { "refused" },
        ]);
    }

    /// Every series, in Prometheus' text format (0.0.4).
    pub fn render(&self) -> String {
        let mut out = String::new();
        for family in [
            &self.requests,
            &self.page_views,
            &self.rate_limited,
            &self.rpc_calls,
            &self.mcp_tool_calls,
            &self.tokens_minted,
            &self.streams_opened,
            &self.streams_open,
            &self.nap_submissions,
        ] {
            family.render(&mut out);
        }
        out.push_str("# HELP satd_site_build_info The gateway's version.\n");
        out.push_str("# TYPE satd_site_build_info gauge\n");
        let _ = writeln!(
            out,
            "satd_site_build_info{{version=\"{}\"}} 1",
            escape(env!("CARGO_PKG_VERSION"))
        );
        out
    }
}

/// Which event stream was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Subscribe,
    Watch,
}

impl StreamKind {
    fn label(self) -> &'static str {
        match self {
            Self::Subscribe => "subscribe",
            Self::Watch => "watch",
        }
    }
}

/// An event stream counted as open; the gauge goes down when it is
/// dropped.
#[derive(Debug)]
pub struct OpenStream {
    metrics: Arc<Metrics>,
    side: Side,
    network: &'static str,
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        self.metrics.streams_open.add(
            vec![
                Cow::Borrowed(self.side.label()),
                Cow::Borrowed(self.network),
            ],
            -1,
        );
    }
}

/// The metrics listener's router: `GET /metrics` and nothing else.
pub fn router(metrics: Arc<Metrics>) -> Router {
    Router::new()
        .route("/metrics", get(serve))
        .fallback(|| async { (StatusCode::NOT_FOUND, "not found\n") })
        .with_state(metrics)
}

async fn serve(State(metrics): State<Arc<Metrics>>) -> Response {
    let mut response = metrics.render().into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_outside_their_sets_are_other() {
        assert_eq!(network_label("signet"), "signet");
        assert_eq!(network_label("../etc"), OTHER);
        let known = ["get_chain_info", "get_block"];
        assert_eq!(tool_label("get_block", known), "get_block");
        assert_eq!(tool_label("get_blocks", known), OTHER);
        assert_eq!(tool_label("", known), OTHER);
        assert_eq!(tool_label("get\"block", ["get\"block"]), OTHER);
        let long = "a".repeat(MAX_TOOL_NAME + 1);
        assert_eq!(tool_label(&long, [long.as_str()]), OTHER);
        assert_eq!(class(StatusCode::OK), "2xx");
        assert_eq!(class(StatusCode::TOO_MANY_REQUESTS), "4xx");
        assert_eq!(class(StatusCode::SWITCHING_PROTOCOLS), OTHER);
    }

    #[test]
    fn the_registry_renders_each_series_once_with_its_labels() {
        let m = Arc::new(Metrics::new());
        m.request(Side::Clearnet, Surface::Page, StatusCode::OK);
        m.request(Side::Clearnet, Surface::Page, StatusCode::OK);
        m.request(Side::Onion, Surface::Api, StatusCode::TOO_MANY_REQUESTS);
        m.page_view(Side::Onion, "nowhere");
        m.rpc_call(Side::Clearnet, "main", None);
        let open = m.stream_opened(Side::Onion, "signet", StreamKind::Watch);
        let text = m.render();
        assert!(
            text.contains(
                "satd_site_requests_total{side=\"clearnet\",surface=\"page\",class=\"2xx\"} 2\n"
            ),
            "{text}"
        );
        assert!(text.contains("satd_site_rate_limited_total{side=\"onion\",surface=\"api\"} 1\n"));
        assert!(text.contains("satd_site_page_views_total{side=\"onion\",network=\"other\"} 1\n"));
        assert!(text.contains(
            "satd_site_rpc_calls_total{side=\"clearnet\",network=\"main\",method=\"other\"} 1\n"
        ));
        assert!(text.contains(
            "satd_site_event_streams_opened_total{side=\"onion\",network=\"signet\",kind=\"watch\"} 1\n"
        ));
        assert!(
            text.contains("satd_site_event_streams_open{side=\"onion\",network=\"signet\"} 1\n")
        );
        assert!(text.contains("# TYPE satd_site_event_streams_open gauge\n"));
        assert!(text.contains("satd_site_build_info{version=\""));
        drop(open);
        assert!(
            m.render()
                .contains("satd_site_event_streams_open{side=\"onion\",network=\"signet\"} 0\n")
        );
    }
}
