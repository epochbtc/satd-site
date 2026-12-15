//! The public JSON-RPC endpoint: a fixed list of the node's read-only
//! methods, for a minted token.
//!
//! | Path | Network |
//! |---|---|
//! | `POST /rpc` | mainnet |
//! | `POST /signet/rpc`, `/testnet4/rpc`, ... | that network |
//! | `GET /api/v1/{network}/rpc` | whether the network's endpoint is served, and what it takes |
//!
//! Each request carries a token as `Authorization: Bearer`: the same token
//! the mint issues for the MCP endpoint ([`crate::mcp`]). The endpoint
//! checks it, charges it, and sends each call to the node under the
//! gateway's own credential: the network's read-only token, or, for a
//! broadcast, a token of its own that can do nothing else. Nothing of the
//! visitor's request reaches the node but the method's name and its
//! parameters.
//!
//! **The allowlist** is [`METHODS`], and nothing else is ever sent: chain,
//! block, transaction, mempool and fee queries, and helpers that decode or
//! validate. A method that describes the node's machine or its peers, that
//! scans, or that changes anything is not on it, whatever the node's own
//! token would allow. The heavy forms of the methods that are on it
//! (`getblock` with every transaction decoded, the verbose mempool) are
//! refused rather than priced: every call costs the same. Parameters are
//! positional only, and no more of them than the list says, so an option a
//! method grows later is not reachable until it is judged here.
//!
//! **Results** pass through as the node wrote them, except the fields
//! [`stripped`] names, which describe the node's machine or what was
//! submitted to it locally. **Errors** keep the node's code; its message
//! is passed on only for the codes that judge the caller's own input, and
//! never when it looks like it names a file ([`safe_message`]).
//!
//! **Limits.** Each call is charged to the token (`[limits] rpc_calls`), a
//! batch one per call, apart from the token's MCP buckets; the calls sent
//! to a network's node are charged to one bucket for all tokens
//! (`rpc_global`). A broadcast is charged to buckets of its own as well
//! (`rpc_broadcast`, `rpc_broadcast_global`). A request over a limit is
//! answered 429 with `Retry-After` and is a strike in the MCP endpoint's
//! table: a token that keeps going over is dropped there, for both
//! endpoints.
//!
//! Nothing here logs a token, a method, a parameter, a result or a client
//! address.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::header::{ALLOW, CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::config::{Config, Limits, RpcConfig};
use crate::http::AppState;
use crate::mcp::endpoint::{Rate, RpcDenied, Tb};
use crate::mcp::{TokenInfo, TokenRefusal};

/// What is checked of a call's parameters before it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Nothing but their number.
    Count,
    /// The parameter at `index` picks how much is decoded: absent, `null`,
    /// a boolean, or a number up to `max`.
    Verbosity { index: usize, max: u64 },
    /// The parameter at `index` asks for the verbose form: absent, `null`
    /// or `false` only.
    Terse { index: usize },
    /// The parameter at `index` is a list: at most `max` long.
    List { index: usize, max: usize },
    /// The parameter at `index` is a whole number: absent, `null`, or up
    /// to `max`.
    UpTo { index: usize, max: u64 },
    /// The first parameter is a string: one txid, never a list of them.
    One,
    /// The first parameter is a list of at most [`MAX_LIST`] txids, and the
    /// second names their block: without it a node with no transaction
    /// index searches its coins for each.
    Proof,
    /// The first parameter is a transaction as hex, no larger than the
    /// largest standard one.
    Tx,
    /// The first parameter is a list of one transaction as hex.
    OneTx,
    /// A broadcast: [`Check::Tx`], sent under the broadcast token and
    /// charged to the broadcast buckets.
    Broadcast,
}

/// One method the endpoint passes on.
#[derive(Debug, Clone, Copy)]
pub struct Allowed {
    pub name: &'static str,
    /// The most positional parameters passed on.
    pub max_params: usize,
    pub check: Check,
}

const fn m(name: &'static str, max_params: usize, check: Check) -> Allowed {
    Allowed {
        name,
        max_params,
        check,
    }
}

/// The largest standard transaction, as hex: 400,000 weight units are at
/// most 400,000 bytes.
pub const MAX_TX_HEX: usize = 800_000;

/// The most transactions one `gettxoutproof` or outpoints one
/// `gettxspendingprevout` may name.
pub const MAX_LIST: usize = 25;

/// The widest `getchaintxstats` window, in blocks: the node's default,
/// about 30 days.
pub const MAX_WINDOW: u64 = 4320;

/// How a transaction the node's own policy holds back is named. The node's
/// text goes on to name the rule, which is its operator's setup.
const QUARANTINED: &str = "txn-policy-quarantined";

/// Every method the endpoint passes on: the allowlist. Default-deny: a
/// method that is not here is refused before the node is asked.
pub const METHODS: [Allowed; 28] = [
    // The chain and its blocks.
    m("getbestblockhash", 0, Check::Count),
    m("getblockchaininfo", 0, Check::Count),
    m("getblockcount", 0, Check::Count),
    m("getblockhash", 1, Check::Count),
    m("getblockheader", 2, Check::Count),
    // Raw (0) or with its txids (1); never with every transaction decoded.
    m("getblock", 2, Check::Verbosity { index: 1, max: 1 }),
    m("getblockfilter", 2, Check::Count),
    m("getblockstats", 2, Check::Count),
    // The window is at most the default: the node walks every block of it.
    m(
        "getchaintxstats",
        2,
        Check::UpTo {
            index: 0,
            max: MAX_WINDOW,
        },
    ),
    m("getdifficulty", 0, Check::Count),
    // Transactions and coins.
    m(
        "getrawtransaction",
        3,
        Check::Verbosity { index: 1, max: 1 },
    ),
    m("gettxout", 3, Check::Count),
    m("gettxoutproof", 2, Check::Proof),
    m("verifytxoutproof", 1, Check::Count),
    m(
        "gettxspendingprevout",
        1,
        Check::List {
            index: 0,
            max: MAX_LIST,
        },
    ),
    // The mempool and fees.
    m("getmempoolinfo", 0, Check::Count),
    m("getrawmempool", 2, Check::Terse { index: 0 }),
    m("getmempoolentry", 1, Check::One),
    m("getmempoolancestors", 2, Check::Terse { index: 1 }),
    m("getmempooldescendants", 2, Check::Terse { index: 1 }),
    m("estimatesmartfee", 2, Check::Count),
    // Helpers that decode or validate.
    m("decoderawtransaction", 2, Check::Tx),
    m("decodescript", 1, Check::Count),
    m("decodepsbt", 1, Check::Count),
    m("validateaddress", 1, Check::Count),
    m("verifymessage", 3, Check::Count),
    // The transaction alone: the node's own fee ceiling applies, and no
    // option beside it is reachable.
    m("testmempoolaccept", 1, Check::OneTx),
    // Broadcast: only with a token configured for it.
    m("sendrawtransaction", 1, Check::Broadcast),
];

/// The method's entry, if it is allowed.
pub fn allowed(method: &str) -> Option<&'static Allowed> {
    METHODS.iter().find(|a| a.name == method)
}

/// The top-level fields taken out of a method's result before it is passed
/// on.
///
/// - `getblockchaininfo`: `warnings` is the node's own free text;
///   `size_on_disk` and the prune settings describe its machine and setup.
///   `pruned` and `pruneheight` stay: a caller needs them to know which
///   blocks it can ask for.
/// - `getmempoolinfo`: `unbroadcastcount` counts transactions submitted to
///   this node that no peer has asked for yet.
/// - `getmempoolentry`: `unbroadcast` says the transaction was submitted
///   to this node: by another visitor, whose business it is.
///
/// `testmempoolaccept`'s verdicts are read as well ([`project`]): a reason
/// that names a policy rule or a file is cut to its first word.
pub fn stripped(method: &str) -> &'static [&'static str] {
    match method {
        "getblockchaininfo" => &[
            "warnings",
            "size_on_disk",
            "automatic_pruning",
            "prune_target_size",
        ],
        "getmempoolinfo" => &["unbroadcastcount"],
        "getmempoolentry" => &["unbroadcast"],
        _ => &[],
    }
}

/// The node's error codes whose message judges the caller's own input, and
/// is passed on: a type error (-3), an address or a lookup that found
/// nothing (-5), a parameter (-8, -32602), hex that does not decode (-22),
/// and a transaction the node will not take (-25, -26, -27).
const MESSAGE_CODES: [i64; 8] = [-3, -5, -8, -22, -25, -26, -27, -32602];

/// The longest node message passed on.
const MESSAGE_MAX: usize = 300;

/// The words with a `/` that are units, not paths.
const UNITS: [&str; 6] = [
    "sat/vB",
    "sat/kvB",
    "sat/vbyte",
    "BTC/kvB",
    "BTC/kB",
    "BTC/vB",
];

/// The endings of a file's name, as a node's errors could quote one.
const FILE_ENDINGS: [&str; 20] = [
    ".dat", ".json", ".conf", ".toml", ".log", ".lock", ".cookie", ".sst", ".ldb", ".db", ".pid",
    ".tmp", ".key", ".pem", ".crt", ".bak", ".old", ".sqlite", ".sqlite3", ".wal",
];

/// A database's own files, named whole or by their start.
const FILE_NAMES: [&str; 6] = [
    "manifest-",
    "options-",
    "lock",
    "current",
    "identity",
    "log",
];

/// The endings of a host's name that is nobody's business.
const HOST_ENDINGS: [&str; 6] = [
    ".onion",
    ".i2p",
    ".local",
    ".internal",
    ".lan",
    ".localdomain",
];

/// Whether text looks like it names a file, a URL or a host: a backslash,
/// any `/` outside a fee rate's unit (`sat/vB`, `BTC/kvB`), a word that
/// ends as a file's name or a private host's does, `localhost`, or an IP
/// address (four numbers with dots, or a word with two colons or more).
fn names_a_file(text: &str) -> bool {
    if text.contains('\\')
        || text
            .split_whitespace()
            .any(|word| word.matches(':').count() >= 2)
    {
        return true;
    }
    let host = |word: &str| {
        let lower = word.to_ascii_lowercase();
        lower == "localhost"
            || HOST_ENDINGS.iter().any(|end| lower.ends_with(end))
            || word.parse::<std::net::Ipv4Addr>().is_ok()
    };
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~')))
        .map(|word| word.trim_end_matches('.'))
        .any(|word| {
            host(word) || (word.contains('/') && !UNITS.contains(&word)) || {
                let lower = word.to_ascii_lowercase();
                FILE_ENDINGS.iter().any(|end| lower.ends_with(end))
                    // Written in capitals, as the database writes them.
                    || (word.len() > 2
                        && !word.chars().any(|c| c.is_ascii_lowercase())
                        && FILE_NAMES.iter().any(|name| {
                            if name.ends_with('-') {
                                lower.starts_with(name)
                            } else {
                                lower == *name
                            }
                        }))
            }
        })
}

/// Give `n` back to one of everyone's buckets.
fn give(bucket: &Mutex<Tb>, rate: Rate, n: u32) {
    bucket
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .give(rate, f64::from(n));
}

/// The message sent with a node's error: the node's own for the codes in
/// [`MESSAGE_CODES`], when it is short, one line and names no file;
/// otherwise a fixed one. An internal error's text can quote whatever
/// failed, a file's path among it, and is never passed on.
pub fn safe_message(code: i64, message: &str) -> String {
    if MESSAGE_CODES.contains(&code) && message.contains(QUARANTINED) {
        return QUARANTINED.to_owned();
    }
    if MESSAGE_CODES.contains(&code)
        && !message.is_empty()
        && message.len() <= MESSAGE_MAX
        && !message.chars().any(char::is_control)
        && !names_a_file(message)
    {
        return message.to_owned();
    }
    match code {
        -28 => "The node is starting up: try again shortly.",
        -32601 => "Method not found.",
        c if MESSAGE_CODES.contains(&c) => "The node refused this call's parameters.",
        _ => "The node could not answer this call.",
    }
    .to_owned()
}

/// One network's endpoint: its node, the gateway's tokens for it, and the
/// buckets every token shares there.
#[derive(Debug)]
pub struct RpcNetwork {
    pub network: String,
    url: String,
    read_token: String,
    broadcast_token: Option<String>,
    http: reqwest::Client,
    global: Mutex<Tb>,
    broadcast_global: Mutex<Tb>,
    in_flight: Arc<tokio::sync::Semaphore>,
}

impl RpcNetwork {
    /// Whether the endpoint broadcasts on this network.
    pub fn broadcasts(&self) -> bool {
        self.broadcast_token.is_some()
    }
}

/// The endpoint, when any network serves one.
#[derive(Debug)]
pub struct RpcState {
    pub networks: Vec<RpcNetwork>,
    pub max_batch: usize,
    pub max_request_bytes: usize,
    pub max_answer_bytes: usize,
    global: Rate,
    broadcast_global: Rate,
}

/// A call's answer from the node may take this long.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

fn read_token(path: &std::path::Path) -> Result<String, String> {
    let token = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .trim()
        .to_owned();
    if token.is_empty() {
        return Err(format!("{}: empty", path.display()));
    }
    Ok(token)
}

impl RpcState {
    /// `None` when no network serves the endpoint.
    pub fn new(config: &Config) -> Result<Option<Self>, String> {
        let Some(rpc) = config.rpc.as_ref().filter(|r| !r.endpoints.is_empty()) else {
            return Ok(None);
        };
        let limits: &Limits = &config.limits;
        let now = Instant::now();
        let mut networks = Vec::new();
        for e in &rpc.endpoints {
            let net = config
                .networks
                .iter()
                .find(|n| n.name == e.network)
                .ok_or_else(|| format!("network {:?} is not served", e.network))?;
            let read = net
                .rpc_token_file
                .as_deref()
                .ok_or_else(|| format!("network {:?} has no rpc_token_file", e.network))?;
            let http = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(3))
                .timeout(CALL_TIMEOUT)
                // A node that answered a redirect would send the gateway's
                // token elsewhere.
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?;
            networks.push(RpcNetwork {
                network: e.network.clone(),
                url: net.rpc_url.clone(),
                read_token: read_token(read)?,
                broadcast_token: e
                    .broadcast_token_file
                    .as_deref()
                    .map(read_token)
                    .transpose()?,
                http,
                global: Mutex::new(Tb::full(limits.rpc_global.into(), now)),
                broadcast_global: Mutex::new(Tb::full(limits.rpc_broadcast_global.into(), now)),
                in_flight: Arc::new(tokio::sync::Semaphore::new(rpc.max_in_flight as usize)),
            });
        }
        Ok(Some(Self::with(networks, rpc, limits)))
    }

    fn with(networks: Vec<RpcNetwork>, rpc: &RpcConfig, limits: &Limits) -> Self {
        RpcState {
            networks,
            max_batch: rpc.max_batch,
            max_request_bytes: rpc.max_request_bytes,
            max_answer_bytes: rpc.max_answer_bytes,
            global: limits.rpc_global.into(),
            broadcast_global: limits.rpc_broadcast_global.into(),
        }
    }

    pub fn network(&self, network: &str) -> Option<&RpcNetwork> {
        self.networks.iter().find(|n| n.network == network)
    }
}

/// The network an endpoint path is for: `rpc` for mainnet, `<network>/rpc`
/// for a prefixed one, with or without a trailing `/`. The path comes
/// without its leading `/`.
pub fn network_of(path: &str) -> Option<&str> {
    let path = path.strip_suffix('/').unwrap_or(path);
    if path == "rpc" {
        return Some("main");
    }
    let network = path.strip_suffix("/rpc")?;
    crate::page::PREFIXED.contains(&network).then_some(network)
}

/// The endpoint's path for `network`.
pub fn path_of(network: &str) -> String {
    format!("/{}", crate::page::page_path(network, "rpc"))
}

/// What a page or `GET /api/v1/{network}/rpc` says of a network's endpoint.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RpcInfo {
    pub offered: bool,
    pub path: String,
    /// Whether `sendrawtransaction` is taken.
    pub broadcast: bool,
    pub methods: Vec<&'static str>,
    pub max_batch: usize,
    pub max_request_bytes: usize,
    pub max_answer_bytes: usize,
}

impl RpcInfo {
    pub fn of(state: &AppState, network: &str) -> Self {
        let rpc = state.rpc.as_ref();
        let net = rpc.and_then(|r| r.network(network));
        let broadcast = net.is_some_and(RpcNetwork::broadcasts);
        RpcInfo {
            offered: net.is_some(),
            path: path_of(network),
            broadcast,
            methods: METHODS
                .iter()
                .filter(|a| broadcast || a.check != Check::Broadcast)
                .map(|a| a.name)
                .collect(),
            max_batch: rpc.map_or(0, |r| r.max_batch),
            max_request_bytes: rpc.map_or(0, |r| r.max_request_bytes),
            max_answer_bytes: rpc.map_or(0, |r| r.max_answer_bytes),
        }
    }
}

/// `GET /api/v1/{network}/rpc`.
pub async fn info(State(state): State<Arc<AppState>>, Path(network): Path<String>) -> Response {
    if state.network(&network).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "no such network"})),
        )
            .into_response();
    }
    let info = RpcInfo::of(&state, &network);
    let mut response = Json(json!({
        "network": network,
        "offered": info.offered,
        "path": info.path,
        "broadcast": info.broadcast,
        "methods": info.methods,
        "max_batch": info.max_batch,
        "max_request_bytes": info.max_request_bytes,
        "max_answer_bytes": info.max_answer_bytes,
    }))
    .into_response();
    response.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

/// A JSON-RPC error object the gateway makes: a code, a message, and one
/// word a program can act on.
#[derive(Debug, Clone, PartialEq)]
struct Failure {
    code: i64,
    reason: &'static str,
    message: String,
}

impl Failure {
    fn new(code: i64, reason: &'static str, message: impl Into<String>) -> Self {
        Failure {
            code,
            reason,
            message: message.into(),
        }
    }

    fn object(&self) -> Value {
        json!({"code": self.code, "message": self.message, "data": {"reason": self.reason}})
    }
}

/// The gateway's own error code, as the MCP endpoint's.
const SITE: i64 = -32001;

/// A refusal of the whole request, with an HTTP status.
struct Refusal {
    status: StatusCode,
    failure: Failure,
    retry_after: Option<u64>,
    token: Option<(u64, u64)>,
}

impl Refusal {
    fn new(status: StatusCode, reason: &'static str, message: impl Into<String>) -> Self {
        Refusal {
            status,
            failure: Failure::new(SITE, reason, message),
            retry_after: None,
            token: None,
        }
    }

    fn code(mut self, code: i64) -> Self {
        self.failure.code = code;
        self
    }

    fn retry(mut self, wait: Duration) -> Self {
        self.retry_after = Some(wait.as_secs_f64().ceil().max(1.0) as u64);
        self
    }

    fn token(mut self, info: &TokenInfo) -> Self {
        self.failure.message.push_str(&format!(
            " This token is valid through block {} of {}, {} blocks from now.",
            info.expiry_height, info.network, info.blocks_left
        ));
        self.token = Some((info.expiry_height, info.blocks_left));
        self
    }

    fn respond(self) -> Response {
        let mut error = self.failure.object();
        if let Some(secs) = self.retry_after {
            error["data"]["retry_after_secs"] = json!(secs);
        }
        if let Some((expiry, left)) = self.token {
            error["data"]["expiry_height"] = json!(expiry);
            error["data"]["blocks_left"] = json!(left);
        }
        let body = json!({"jsonrpc": "2.0", "id": null, "error": error});
        let mut response = (self.status, Json(body)).into_response();
        let h = response.headers_mut();
        h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(secs) = self.retry_after {
            h.insert(RETRY_AFTER, HeaderValue::from(secs));
        }
        if self.status == StatusCode::UNAUTHORIZED {
            h.insert(
                WWW_AUTHENTICATE,
                HeaderValue::from_static(r#"Bearer realm="satd-site RPC", error="invalid_token""#),
            );
        }
        response
    }
}

/// A call's `id`, as it will be written back: a string, a number or
/// `null`, kept as the client wrote it.
type Id = Box<RawValue>;

fn null_id() -> Id {
    RawValue::from_string("null".to_owned()).expect("null is JSON")
}

/// The longest `id` passed back.
const ID_MAX: usize = 128;

/// One call read from the request.
#[derive(Debug)]
struct Call {
    id: Id,
    /// Asked as JSON-RPC 2.0: answered as 2.0. Otherwise answered in the
    /// older shape, with both `result` and `error`, as Bitcoin Core does.
    v2: bool,
    /// What to send the node, or why not.
    ask: Result<Ask, Failure>,
}

#[derive(Debug)]
struct Ask {
    method: &'static Allowed,
    params: Vec<Value>,
}

fn invalid_params(message: impl Into<String>) -> Failure {
    Failure::new(-32602, "params", message)
}

/// Check a call's parameters against its entry.
fn check_params(method: &Allowed, params: &[Value]) -> Result<(), Failure> {
    if params.len() > method.max_params {
        return Err(invalid_params(format!(
            "{} takes at most {} parameters here.",
            method.name, method.max_params
        )));
    }
    let tx = |v: Option<&Value>| match v.and_then(Value::as_str) {
        Some(hex) if hex.len() <= MAX_TX_HEX => Ok(()),
        Some(_) => Err(invalid_params(format!(
            "A transaction may be at most {MAX_TX_HEX} characters of hex here: the largest \
             standard transaction."
        ))),
        None => Err(invalid_params("Give the transaction as a string of hex.")),
    };
    match method.check {
        Check::Count => Ok(()),
        Check::Verbosity { index, max } => match params.get(index) {
            None | Some(Value::Null | Value::Bool(_)) => Ok(()),
            Some(Value::Number(n)) if n.as_u64().is_some_and(|n| n <= max) => Ok(()),
            _ => Err(invalid_params(format!(
                "{} is served here with verbosity up to {max}: the fuller forms are not offered.",
                method.name
            ))),
        },
        Check::Terse { index } => match params.get(index) {
            None | Some(Value::Null | Value::Bool(false)) => Ok(()),
            _ => Err(invalid_params(format!(
                "{} is served here without verbose: the verbose form is not offered.",
                method.name
            ))),
        },
        Check::List { index, max } => match params.get(index) {
            Some(Value::Array(list)) if list.len() <= max => Ok(()),
            Some(Value::Array(_)) => Err(invalid_params(format!(
                "{} takes at most {max} at a time here.",
                method.name
            ))),
            _ => Err(invalid_params(format!("{} takes a list.", method.name))),
        },
        Check::UpTo { index, max } => match params.get(index) {
            None | Some(Value::Null) => Ok(()),
            Some(Value::Number(n)) if n.as_u64().is_some_and(|n| n <= max) => Ok(()),
            _ => Err(invalid_params(format!(
                "{} takes a whole number up to {max} here.",
                method.name
            ))),
        },
        Check::One => match params.first() {
            Some(Value::String(_)) => Ok(()),
            _ => Err(invalid_params(format!(
                "{} takes one txid here, as a string.",
                method.name
            ))),
        },
        Check::Proof => match (params.first(), params.get(1)) {
            (Some(Value::Array(list)), Some(Value::String(_))) if list.len() <= MAX_LIST => Ok(()),
            (Some(Value::Array(_)), Some(Value::String(_))) => Err(invalid_params(format!(
                "{} takes at most {MAX_LIST} txids at a time here.",
                method.name
            ))),
            _ => Err(invalid_params(format!(
                "{} takes a list of txids and their block's hash here.",
                method.name
            ))),
        },
        Check::Tx | Check::Broadcast => tx(params.first()),
        Check::OneTx => match params.first() {
            Some(Value::Array(list)) if list.len() == 1 => tx(list.first()),
            _ => Err(invalid_params(format!(
                "{} takes a list of one transaction here.",
                method.name
            ))),
        },
    }
}

/// Read one call. `Err` is a message that is not a call at all.
fn read_call(message: &RawValue) -> Call {
    #[derive(Deserialize)]
    struct Message<'a> {
        #[serde(borrow, default)]
        jsonrpc: Option<&'a RawValue>,
        #[serde(borrow, default)]
        id: Option<&'a RawValue>,
        #[serde(borrow, default)]
        method: Option<&'a RawValue>,
        #[serde(default)]
        params: Option<Value>,
    }
    let not_a_call = || {
        Failure::new(
            -32600,
            "malformed",
            "Not a JSON-RPC call: an object with a method.",
        )
    };
    let Ok(message) = serde_json::from_str::<Message<'_>>(message.get()) else {
        return Call {
            id: null_id(),
            v2: true,
            ask: Err(not_a_call()),
        };
    };
    let v2 = message.jsonrpc.is_some_and(|v| v.get() == "\"2.0\"");
    // An id is a string or a number, short; anything else is not echoed.
    let id = message.id.filter(|raw| {
        let text = raw.get();
        text.len() <= ID_MAX
            && matches!(
                serde_json::from_str::<Value>(text),
                Ok(Value::String(_) | Value::Number(_) | Value::Null)
            )
    });
    let bad_id = message.id.is_some() && id.is_none();
    let id = id.map_or_else(null_id, |raw| raw.to_owned());
    let call = |ask| Call { id, v2, ask };
    if bad_id {
        return Call {
            id: null_id(),
            v2,
            ask: Err(Failure::new(
                -32600,
                "malformed",
                format!("An id is a string or a number of at most {ID_MAX} bytes."),
            )),
        };
    }
    let Some(name) = message
        .method
        .and_then(|raw| serde_json::from_str::<String>(raw.get()).ok())
    else {
        return call(Err(not_a_call()));
    };
    let Some(method) = allowed(&name) else {
        return call(Err(Failure::new(
            -32601,
            "not_allowed",
            "Method not found: this endpoint serves a fixed list of read-only methods.",
        )));
    };
    let params = match message.params {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list,
        Some(_) => {
            return call(Err(invalid_params(
                "Parameters are positional here: a JSON array.",
            )));
        }
    };
    call(check_params(method, &params).map(|()| Ask { method, params }))
}

/// What a request's body holds.
enum Asked {
    One(Call),
    Batch(Vec<Call>),
}

fn read_body(body: &[u8], max_batch: usize) -> Result<Asked, Refusal> {
    let malformed = || {
        Refusal::new(
            StatusCode::BAD_REQUEST,
            "malformed",
            "Send a JSON-RPC call, or a batch of them, as JSON.",
        )
        .code(-32700)
    };
    let text = std::str::from_utf8(body).map_err(|_| malformed())?;
    let text = text.trim();
    if text.starts_with('[') {
        let batch: Vec<&RawValue> = serde_json::from_str(text).map_err(|_| malformed())?;
        if batch.is_empty() {
            return Err(Refusal::new(
                StatusCode::BAD_REQUEST,
                "malformed",
                "A batch holds at least one call.",
            )
            .code(-32600));
        }
        if batch.len() > max_batch {
            return Err(Refusal::new(
                StatusCode::BAD_REQUEST,
                "batch",
                format!("A batch may hold at most {max_batch} calls."),
            )
            .code(-32600));
        }
        return Ok(Asked::Batch(batch.into_iter().map(read_call).collect()));
    }
    let one: &RawValue = serde_json::from_str(text).map_err(|_| malformed())?;
    if !one.get().starts_with('{') {
        return Err(malformed());
    }
    Ok(Asked::One(read_call(one)))
}

/// A result's top-level fields, in the node's order, each as it was
/// written.
struct Fields(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Fields;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Fields, A::Error> {
                let mut fields = Vec::new();
                while let Some(entry) = map.next_entry::<String, Box<RawValue>>()? {
                    fields.push(entry);
                }
                Ok(Fields(fields))
            }
        }
        d.deserialize_map(V)
    }
}

/// A method's result as it is passed on: the node's text, without the
/// fields [`stripped`] names. Numbers are not re-written, so an amount
/// reads as the node wrote it. `None`: a result that should be an object
/// and is not, which is not passed on unread.
fn project(method: &str, result: &RawValue) -> Option<String> {
    if method == "testmempoolaccept" {
        return project_verdicts(result);
    }
    let strip = stripped(method);
    if strip.is_empty() {
        return Some(result.get().to_owned());
    }
    let Fields(fields) = serde_json::from_str(result.get()).ok()?;
    let mut out = String::with_capacity(result.get().len());
    let kept = fields
        .iter()
        .filter(|(name, _)| !strip.contains(&name.as_str()))
        .map(|(name, value)| (name.as_str(), std::borrow::Cow::Borrowed(value.get())));
    write_fields(kept, &mut out)?;
    Some(out)
}

fn write_fields<'a>(
    fields: impl Iterator<Item = (&'a str, std::borrow::Cow<'a, str>)>,
    out: &mut String,
) -> Option<()> {
    out.push('{');
    for (i, (name, value)) in fields.enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(name).ok()?);
        out.push(':');
        out.push_str(&value);
    }
    out.push('}');
    Some(())
}

/// `testmempoolaccept`'s result: each verdict as the node wrote it, except
/// that a reason which names a policy rule is cut to [`QUARANTINED`], and
/// one that is long or names a file to `rejected`.
fn project_verdicts(result: &RawValue) -> Option<String> {
    const REASONS: [&str; 3] = ["reject-reason", "reject-details", "package-error"];
    let verdicts: Vec<Fields> = serde_json::from_str(result.get()).ok()?;
    let mut out = String::with_capacity(result.get().len());
    out.push('[');
    for (i, Fields(fields)) in verdicts.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let fields = fields.iter().map(|(name, value)| {
            let raw = value.get();
            let cut = |word: &str| std::borrow::Cow::Owned(format!("\"{word}\""));
            let value = if !REASONS.contains(&name.as_str()) {
                std::borrow::Cow::Borrowed(raw)
            } else {
                match serde_json::from_str::<String>(raw) {
                    Ok(text) if text.contains(QUARANTINED) => cut(QUARANTINED),
                    Ok(text)
                        if text.len() <= MESSAGE_MAX
                            && !text.chars().any(char::is_control)
                            && !names_a_file(&text) =>
                    {
                        std::borrow::Cow::Borrowed(raw)
                    }
                    _ => cut("rejected"),
                }
            };
            (name.as_str(), value)
        });
        write_fields(fields, &mut out)?;
    }
    out.push(']');
    Some(out)
}

/// What became of one call.
enum Outcome {
    /// The result's JSON text.
    Result(String),
    /// An error for the caller: the node's, or the gateway's own.
    Error(Value),
}

/// Why the node did not answer a call: the site's doing, so the call is
/// given back to the token.
fn site_failure(reason: &'static str, message: &str) -> Outcome {
    Outcome::Error(Failure::new(SITE, reason, message).object())
}

/// Send one call to the node. The second value is whether the call is to
/// be given back to the token: the node did not answer it, and that was
/// not the caller's doing.
async fn forward(net: &RpcNetwork, ask: &Ask, cap: usize) -> (Outcome, bool) {
    #[derive(Deserialize)]
    struct NodeError {
        #[serde(default)]
        code: i64,
        #[serde(default)]
        message: String,
    }
    fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<&'de RawValue>, D::Error> {
        <&RawValue>::deserialize(d).map(Some)
    }
    #[derive(Deserialize)]
    struct Answer<'a> {
        // `null` is a result (`gettxout` of a spent coin), not a missing
        // one: kept as the text `null` where the key is there at all.
        #[serde(borrow, default, deserialize_with = "present")]
        result: Option<&'a RawValue>,
        #[serde(default)]
        error: Option<NodeError>,
    }
    let token = match (ask.method.check, &net.broadcast_token) {
        (Check::Broadcast, Some(token)) => token,
        (Check::Broadcast, None) => {
            return (
                Outcome::Error(
                    Failure::new(
                        SITE,
                        "no_broadcast",
                        "This site does not broadcast transactions on this network.",
                    )
                    .object(),
                ),
                false,
            );
        }
        _ => &net.read_token,
    };
    let body = json!({"jsonrpc": "2.0", "id": 0, "method": ask.method.name, "params": ask.params});
    let unavailable = || {
        (
            site_failure(
                "unavailable",
                "The site's node is not answering: try again shortly.",
            ),
            true,
        )
    };
    let mut response = match net
        .http
        .post(&net.url)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(network = %net.network, error = %e.without_url(), "RPC node not reached");
            return unavailable();
        }
    };
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        // The node refused the gateway's own token: a misconfiguration.
        tracing::warn!(network = %net.network, status = status.as_u16(),
            "the node refused the gateway's RPC token");
        return (
            site_failure(
                "unavailable",
                "The site's node refused the site: try again later.",
            ),
            true,
        );
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return (
            site_failure(
                "busy",
                "The site's node is at its limit for the site: try again shortly.",
            ),
            true,
        );
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                // The node's envelope is a few bytes more than the result.
                if bytes.len() + chunk.len() > cap.saturating_add(1024) {
                    return (
                        site_failure(
                            "too_large",
                            "The answer is over this endpoint's size limit.",
                        ),
                        false,
                    );
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(network = %net.network, error = %e.without_url(), "RPC answer cut");
                return unavailable();
            }
        }
    }
    let Ok(answer) = serde_json::from_slice::<Answer<'_>>(&bytes) else {
        return unavailable();
    };
    if let Some(error) = answer.error {
        let code = error.code;
        // The node's own refusals of the gateway's token: its capability,
        // its rate limit, its revocation. Not the caller's doing.
        if matches!(code, -32006..=-32004) {
            tracing::warn!(network = %net.network, code, "the node refused the gateway's RPC token");
            return if code == -32005 {
                (
                    site_failure(
                        "busy",
                        "The site's node is at its limit for the site: try again shortly.",
                    ),
                    true,
                )
            } else {
                unavailable()
            };
        }
        return (
            Outcome::Error(json!({"code": code, "message": safe_message(code, &error.message)})),
            false,
        );
    }
    let Some(result) = answer.result else {
        return unavailable();
    };
    match project(ask.method.name, result) {
        Some(text) if text.len() <= cap => (Outcome::Result(text), false),
        Some(_) => (
            site_failure(
                "too_large",
                "The answer is over this endpoint's size limit.",
            ),
            false,
        ),
        None => unavailable(),
    }
}

/// One call's answer, as JSON text.
fn write_answer(call: &Call, outcome: &Outcome) -> String {
    let id = call.id.get();
    match (call.v2, outcome) {
        (true, Outcome::Result(r)) => format!(r#"{{"jsonrpc":"2.0","result":{r},"id":{id}}}"#),
        (true, Outcome::Error(e)) => format!(r#"{{"jsonrpc":"2.0","error":{e},"id":{id}}}"#),
        (false, Outcome::Result(r)) => format!(r#"{{"result":{r},"error":null,"id":{id}}}"#),
        (false, Outcome::Error(e)) => format!(r#"{{"result":null,"error":{e},"id":{id}}}"#),
    }
}

fn json_response(body: String) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let h = response.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn secs(wait: Duration) -> f64 {
    wait.as_secs_f64().ceil().max(1.0)
}

/// Serve one request to `network`'s endpoint.
pub async fn serve(
    state: Arc<AppState>,
    peer: SocketAddr,
    network: String,
    request: Request,
) -> Response {
    let served = state.rpc.as_ref().and_then(|rpc| {
        let net = rpc.network(&network)?;
        let mcp = state.mcp.as_ref()?;
        let table = mcp.endpoint.clone()?;
        Some((rpc, net, mcp, table))
    });
    let Some((rpc, net, mcp, table)) = served else {
        return Refusal::new(
            StatusCode::NOT_FOUND,
            "not_offered",
            "This site serves no JSON-RPC endpoint for this network.",
        )
        .respond();
    };
    if request.method() != Method::POST {
        let mut response = StatusCode::METHOD_NOT_ALLOWED.into_response();
        response
            .headers_mut()
            .insert(ALLOW, HeaderValue::from_static("POST"));
        return response;
    }
    let headers = request.headers().clone();
    let page = format!("/{}", crate::page::page_path(&network, "mcp"));

    // A request with no usable token, or one no token's buckets pay for,
    // costs its client's page bucket, so refusals cannot be had for free.
    let cheap_refusal = |refusal: Refusal| {
        let key = state.client_key(peer, &headers);
        if let Some(limited) = crate::http::limited(state.limiter.check(key)) {
            return limited;
        }
        refusal.respond()
    };
    let Some(token) = crate::mcp::endpoint::bearer(&headers) else {
        return cheap_refusal(Refusal::new(
            StatusCode::UNAUTHORIZED,
            "no_token",
            format!(
                "This endpoint needs a token, sent as Authorization: Bearer <token>. Mint one at \
                 {page} on this site."
            ),
        ));
    };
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
            return cheap_refusal(r);
        }
    };
    if tip.is_none() {
        return Refusal::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "The site does not know the chain's tip yet: try again shortly.",
        )
        .retry(Duration::from_secs(10))
        .respond();
    }

    // The body: read whole, capped, and read for what it asks. A body
    // refused here is still charged to the token, as one call.
    let asked = match axum::body::to_bytes(request.into_body(), rpc.max_request_bytes).await {
        Ok(body) => read_body(&body, rpc.max_batch),
        Err(_) => Err(Refusal::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            format!("A request may be at most {} bytes.", rpc.max_request_bytes),
        )),
    };
    let calls: &[Call] = match &asked {
        Ok(Asked::One(call)) => std::slice::from_ref(call),
        Ok(Asked::Batch(calls)) => calls,
        Err(_) => &[],
    };
    // Every call is charged, the refused ones too; only those the node
    // will be asked count against everyone's buckets.
    let charged = calls.len().max(1) as u32;
    // A broadcast where the site does not broadcast is answered here.
    let asked_broadcasts = calls
        .iter()
        .filter(|c| matches!(&c.ask, Ok(a) if a.method.check == Check::Broadcast))
        .count() as u32;
    let broadcasts = if net.broadcasts() {
        asked_broadcasts
    } else {
        0
    };
    let sent =
        calls.iter().filter(|c| c.ask.is_ok()).count() as u32 - asked_broadcasts + broadcasts;

    let now = Instant::now();
    let dropped = || {
        Refusal::new(
            StatusCode::FORBIDDEN,
            "dropped",
            "This token kept going over its limits and has been dropped: mint a new one.",
        )
    };
    let hold = match table.admit_rpc(&info, charged, broadcasts, now) {
        Ok(hold) => hold,
        Err(RpcDenied::Dropped { before: true }) => return cheap_refusal(dropped()),
        Err(RpcDenied::Dropped { before: false }) => return dropped().respond(),
        // No bucket of the token's pays for this one either.
        Err(RpcDenied::TableFull) => {
            return cheap_refusal(
                Refusal::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "busy",
                    "The site is tracking as many tokens as it can: try again later.",
                )
                .retry(Duration::from_secs(60)),
            );
        }
        Err(RpcDenied::Limited { wait, broadcast }) => {
            let message = if broadcast {
                format!(
                    "This token has broadcast as many transactions as its limit allows: wait {} s.",
                    secs(wait)
                )
            } else {
                format!(
                    "This token is sending calls faster than its limit: wait {} s.",
                    secs(wait)
                )
            };
            return Refusal::new(StatusCode::TOO_MANY_REQUESTS, "rate_limited", message)
                .retry(wait)
                .token(&info)
                .respond();
        }
        Err(RpcDenied::InFlight) => {
            return Refusal::new(
                StatusCode::TOO_MANY_REQUESTS,
                "in_flight",
                format!(
                    "This token has {} requests at the node already: wait for one to finish.",
                    table.settings.rpc_in_flight
                ),
            )
            .retry(Duration::from_secs(1))
            .token(&info)
            .respond();
        }
    };
    let asked = match asked {
        Ok(asked) => asked,
        Err(refusal) => return refusal.respond(),
    };

    // Everyone's buckets last, so a token over its own limit spends
    // nothing of them. A refusal here is the site's doing: the token gets
    // its calls back.
    let _permit = if sent > 0 {
        let take = |bucket: &Mutex<Tb>, rate: Rate, n: u32| {
            bucket
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(rate, f64::from(n), now)
        };
        let mut refused = take(&net.global, rpc.global, sent).err();
        if refused.is_none() && broadcasts > 0 {
            refused = take(&net.broadcast_global, rpc.broadcast_global, broadcasts).err();
            if refused.is_some() {
                give(&net.global, rpc.global, sent);
            }
        }
        let permit = match refused {
            Some(_) => None,
            None => match net.in_flight.clone().try_acquire_owned() {
                Ok(permit) => Some(permit),
                Err(_) => {
                    give(&net.global, rpc.global, sent);
                    if broadcasts > 0 {
                        give(&net.broadcast_global, rpc.broadcast_global, broadcasts);
                    }
                    refused = Some(Duration::from_secs(1));
                    None
                }
            },
        };
        if let Some(wait) = refused {
            drop(hold);
            table.refund_rpc(&info.id, charged, broadcasts);
            return Refusal::new(
                StatusCode::TOO_MANY_REQUESTS,
                "busy",
                format!(
                    "The site's JSON-RPC endpoint is at its limit for everyone: try again in {} s.",
                    secs(wait)
                ),
            )
            .retry(wait)
            .respond();
        }
        permit
    } else {
        None
    };

    // One call at a time, in order. The answers together stay under the
    // size limit: what one used is not there for the next.
    let (calls, batch) = match asked {
        Asked::One(call) => (vec![call], false),
        Asked::Batch(calls) => (calls, true),
    };
    let mut left = rpc.max_answer_bytes;
    let mut answers = Vec::with_capacity(calls.len());
    let (mut back, mut back_broadcasts) = (0u32, 0u32);
    for call in &calls {
        if let Some(metrics) = &state.metrics {
            let method = call.ask.as_ref().ok().map(|a| a.method.name);
            metrics.rpc_call(state.side, &network, method);
        }
        let outcome = match &call.ask {
            Err(failure) => Outcome::Error(failure.object()),
            Ok(ask) => {
                let (outcome, give_back) = forward(net, ask, left).await;
                if give_back {
                    back += 1;
                    if ask.method.check == Check::Broadcast {
                        back_broadcasts += 1;
                    }
                }
                outcome
            }
        };
        if let Outcome::Result(text) = &outcome {
            left = left.saturating_sub(text.len());
        }
        answers.push(write_answer(call, &outcome));
    }
    drop(hold);
    // A call the node did not serve is given back to the token and to
    // everyone's buckets, so a node that is down does not turn into
    // `busy` for every token.
    if back > 0 {
        table.refund_rpc(&info.id, back, back_broadcasts);
        give(&net.global, rpc.global, back);
        if back_broadcasts > 0 {
            give(&net.broadcast_global, rpc.broadcast_global, back_broadcasts);
        }
    }
    json_response(if batch {
        format!("[{}]", answers.join(","))
    } else {
        answers.pop().unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The allowlist, pinned. Every name here is a read of the chain, a
    /// block, a transaction, the mempool or fees, or a helper that decodes
    /// or validates, plus `sendrawtransaction`, which is sent only under a
    /// broadcast token. A method that describes the node's machine or its
    /// peers, scans the coin set, builds a template, touches a wallet, or
    /// changes anything must never be added; and no method may be added
    /// without reading what its result holds ([`stripped`]) and changing
    /// this test deliberately.
    #[test]
    fn the_allowlist_is_exactly_these_methods() {
        let names: Vec<_> = METHODS.iter().map(|a| a.name).collect();
        assert_eq!(
            names,
            [
                "getbestblockhash",
                "getblockchaininfo",
                "getblockcount",
                "getblockhash",
                "getblockheader",
                "getblock",
                "getblockfilter",
                "getblockstats",
                "getchaintxstats",
                "getdifficulty",
                "getrawtransaction",
                "gettxout",
                "gettxoutproof",
                "verifytxoutproof",
                "gettxspendingprevout",
                "getmempoolinfo",
                "getrawmempool",
                "getmempoolentry",
                "getmempoolancestors",
                "getmempooldescendants",
                "estimatesmartfee",
                "decoderawtransaction",
                "decodescript",
                "decodepsbt",
                "validateaddress",
                "verifymessage",
                "testmempoolaccept",
                "sendrawtransaction",
            ]
        );
        // One method broadcasts, and only it.
        let broadcast: Vec<_> = METHODS
            .iter()
            .filter(|a| a.check == Check::Broadcast)
            .map(|a| a.name)
            .collect();
        assert_eq!(broadcast, ["sendrawtransaction"]);
        for never in [
            // The node's machine, its setup and its peers.
            "getnetworkinfo",
            "getpeerinfo",
            "getnodeaddresses",
            "getaddednodeinfo",
            "getnettotals",
            "getconnectioncount",
            "listbanned",
            "getaddrmaninfo",
            "getrawaddrman",
            "getmemoryinfo",
            "getrpcinfo",
            "logging",
            "getconfig",
            "getsysteminfo",
            "getstoragefootprint",
            "getindexinfo",
            "getzmqnotifications",
            "uptime",
            "help",
            // Which stale blocks a node holds tells it apart from others.
            "getchaintips",
            "getdeploymentinfo",
            "getopreturnpruneinfo",
            // Scans and other dear calls.
            "scantxoutset",
            "gettxoutsetinfo",
            "dumptxoutset",
            "verifychain",
            "getblocktemplate",
            "getmininginfo",
            "waitfornewblock",
            // Control.
            "stop",
            "setban",
            "addnode",
            "disconnectnode",
            "invalidateblock",
            "reconsiderblock",
            "submitblock",
            "submitpackage",
            "prioritisetransaction",
            "pruneblockchain",
            "savemempool",
            // Keys do not go to someone else's node.
            "signrawtransactionwithkey",
            "signmessagewithprivkey",
            // NAP and the crawl.
            "submitnapattestation",
            "removenapattestation",
            "getcrawlinfo",
            "getcrawlnodes",
            "dumpcrawlsnapshot",
            "checkcrawlnode",
            "getpeersurvey",
            "getprivatebroadcastinfo",
        ] {
            assert!(allowed(never).is_none(), "{never} is allowlisted");
        }
    }

    fn call(text: &str) -> Call {
        read_call(&RawValue::from_string(text.to_owned()).unwrap())
    }

    fn refused(text: &str) -> (i64, &'static str) {
        let f = call(text).ask.unwrap_err();
        (f.code, f.reason)
    }

    #[test]
    fn a_call_is_read_and_a_method_off_the_list_is_refused() {
        let c = call(r#"{"jsonrpc":"2.0","id":"a","method":"getblockhash","params":[5]}"#);
        assert!(c.v2);
        assert_eq!(c.id.get(), "\"a\"");
        let ask = c.ask.unwrap();
        assert_eq!(ask.method.name, "getblockhash");
        assert_eq!(ask.params, [json!(5)]);
        // No version: the older shape. No params: none.
        let c = call(r#"{"id":7,"method":"getblockcount"}"#);
        assert!(!c.v2);
        assert_eq!(c.id.get(), "7");
        assert!(c.ask.unwrap().params.is_empty());

        for method in ["getpeerinfo", "stop", "GETBLOCKCOUNT", "getblockcount ", ""] {
            let text = json!({"id": 1, "method": method}).to_string();
            assert_eq!(refused(&text), (-32601, "not_allowed"), "{method}");
        }
        assert_eq!(refused(r#"{"id":1}"#), (-32600, "malformed"));
        assert_eq!(refused(r#"{"id":1,"method":5}"#), (-32600, "malformed"));
        assert_eq!(refused("5"), (-32600, "malformed"));
        // An id that is not a string or a number is not echoed.
        let c = call(r#"{"id":{"a":1},"method":"getblockcount"}"#);
        assert_eq!(c.id.get(), "null");
        assert_eq!(c.ask.unwrap_err().code, -32600);
        let long = json!({"id": "x".repeat(200), "method": "getblockcount"}).to_string();
        assert_eq!(call(&long).id.get(), "null");
    }

    #[test]
    fn parameters_are_positional_counted_and_never_the_heavy_form() {
        let ask = |method: &str, params: Value| {
            call(&json!({"id": 1, "method": method, "params": params}).to_string())
                .ask
                .map(|_| ())
                .map_err(|f| f.code)
        };
        // Named parameters are not read.
        assert_eq!(
            ask("getblock", json!({"blockhash": "00", "verbosity": 2})),
            Err(-32602)
        );
        // No more than the list says.
        assert_eq!(ask("getblockcount", json!([1])), Err(-32602));
        // Not the option beside the transaction: on the node a boolean there
        // asks it to hold a transaction its policy would not relay.
        assert_eq!(ask("sendrawtransaction", json!(["00", true])), Err(-32602));
        assert_eq!(ask("sendrawtransaction", json!(["00", 0])), Err(-32602));
        assert_eq!(ask("testmempoolaccept", json!([["00"], 0])), Err(-32602));
        assert_eq!(ask("estimatesmartfee", json!([6, "economical"])), Ok(()));
        assert_eq!(
            ask("estimatesmartfee", json!([6, null, {"verbosity": 2}])),
            Err(-32602)
        );
        assert_eq!(
            ask(
                "gettxspendingprevout",
                json!([[], {"return_spending_tx": true}])
            ),
            Err(-32602)
        );
        // One mempool entry, never a list of them.
        assert_eq!(ask("getmempoolentry", json!(["00"])), Ok(()));
        assert_eq!(ask("getmempoolentry", json!([["00", "11"]])), Err(-32602));
        assert_eq!(ask("getmempoolentry", json!([])), Err(-32602));
        // A window no wider than the default.
        assert_eq!(ask("getchaintxstats", json!([])), Ok(()));
        assert_eq!(ask("getchaintxstats", json!([null, "00"])), Ok(()));
        assert_eq!(ask("getchaintxstats", json!([MAX_WINDOW])), Ok(()));
        assert_eq!(ask("getchaintxstats", json!([MAX_WINDOW + 1])), Err(-32602));
        assert_eq!(ask("getchaintxstats", json!(["4320"])), Err(-32602));
        // getblock: raw or with txids.
        for ok in [
            json!(["00"]),
            json!(["00", 0]),
            json!(["00", 1]),
            json!(["00", true]),
            json!(["00", null]),
        ] {
            assert_eq!(ask("getblock", ok.clone()), Ok(()), "{ok}");
        }
        for heavy in [
            json!(["00", 2]),
            json!(["00", 3]),
            json!(["00", "2"]),
            json!(["00", 1.5]),
            json!(["00", -1]),
        ] {
            assert_eq!(ask("getblock", heavy.clone()), Err(-32602), "{heavy}");
        }
        assert_eq!(ask("getrawtransaction", json!(["00", 1])), Ok(()));
        assert_eq!(ask("getrawtransaction", json!(["00", 2])), Err(-32602));
        // The mempool: never verbose.
        assert_eq!(ask("getrawmempool", json!([])), Ok(()));
        assert_eq!(ask("getrawmempool", json!([false, true])), Ok(()));
        assert_eq!(ask("getrawmempool", json!([true])), Err(-32602));
        assert_eq!(ask("getrawmempool", json!([1])), Err(-32602));
        assert_eq!(ask("getmempoolancestors", json!(["00"])), Ok(()));
        assert_eq!(ask("getmempoolancestors", json!(["00", true])), Err(-32602));
        assert_eq!(
            ask("getmempooldescendants", json!(["00", true])),
            Err(-32602)
        );
        // Lists are short.
        let txids = |n: usize| json!([vec!["00"; n], "aa"]);
        assert_eq!(ask("gettxoutproof", txids(MAX_LIST)), Ok(()));
        assert_eq!(ask("gettxoutproof", txids(MAX_LIST + 1)), Err(-32602));
        assert_eq!(ask("gettxoutproof", json!(["00", "aa"])), Err(-32602));
        // Without the block a node with no index searches its coins.
        assert_eq!(ask("gettxoutproof", json!([["00"]])), Err(-32602));
        assert_eq!(ask("gettxoutproof", json!([["00"], null])), Err(-32602));
        let outpoints = |n: usize| json!([vec![json!({"txid": "00", "vout": 0}); n]]);
        assert_eq!(ask("gettxspendingprevout", outpoints(MAX_LIST)), Ok(()));
        assert_eq!(
            ask("gettxspendingprevout", outpoints(MAX_LIST + 1)),
            Err(-32602)
        );
        // A transaction is no larger than the largest standard one.
        let hex = |n: usize| "0".repeat(n);
        for method in ["sendrawtransaction", "decoderawtransaction"] {
            assert_eq!(ask(method, json!([hex(MAX_TX_HEX)])), Ok(()));
            assert_eq!(ask(method, json!([hex(MAX_TX_HEX + 2)])), Err(-32602));
            assert_eq!(ask(method, json!([])), Err(-32602));
            assert_eq!(ask(method, json!([5])), Err(-32602));
        }
        assert_eq!(ask("testmempoolaccept", json!([[hex(10)]])), Ok(()));
        assert_eq!(
            ask("testmempoolaccept", json!([[hex(10), hex(10)]])),
            Err(-32602)
        );
        assert_eq!(
            ask("testmempoolaccept", json!([[hex(MAX_TX_HEX + 2)]])),
            Err(-32602)
        );
        assert_eq!(ask("testmempoolaccept", json!([hex(10)])), Err(-32602));
    }

    #[test]
    fn a_body_is_one_call_or_a_short_batch() {
        let status = |body: &str| match read_body(body.as_bytes(), 3) {
            Ok(Asked::One(_)) => Ok(1),
            Ok(Asked::Batch(calls)) => Ok(calls.len()),
            Err(r) => Err((r.status.as_u16(), r.failure.code, r.failure.reason)),
        };
        let one = r#"{"id":1,"method":"getblockcount"}"#;
        assert_eq!(status(one), Ok(1));
        assert_eq!(status(&format!(" [{one},{one},{one}] ")), Ok(3));
        // A call in a batch that is not a call is answered in its place.
        assert_eq!(status(&format!("[{one},5]")), Ok(2));
        assert_eq!(
            status(&format!("[{one},{one},{one},{one}]")),
            Err((400, -32600, "batch"))
        );
        assert_eq!(status("[]"), Err((400, -32600, "malformed")));
        for bad in ["", "5", "\"a\"", "{", "[1", "null"] {
            assert_eq!(status(bad), Err((400, -32700, "malformed")), "{bad:?}");
        }
        assert!(read_body(&[0xff, 0xfe], 3).is_err());
    }

    #[test]
    fn results_lose_the_fields_that_describe_the_node_and_nothing_else() {
        let raw = |text: &str| RawValue::from_string(text.to_owned()).unwrap();
        // As the node wrote it: order, spacing inside values, and numbers.
        let info = raw(
            r#"{"chain":"main","blocks":900000,"difficulty":1.2345678901234567e14,"size_on_disk":700000000000,"pruned":false,"automatic_pruning":true,"prune_target_size":1000,"warnings":["disk at /var/lib/node is nearly full"],"verificationprogress":0.99999900}"#,
        );
        assert_eq!(
            project("getblockchaininfo", &info).unwrap(),
            r#"{"chain":"main","blocks":900000,"difficulty":1.2345678901234567e14,"pruned":false,"verificationprogress":0.99999900}"#
        );
        let mempool =
            raw(r#"{"loaded":true,"size":5,"unbroadcastcount":2,"mempoolminfee":0.00001000}"#);
        assert_eq!(
            project("getmempoolinfo", &mempool).unwrap(),
            r#"{"loaded":true,"size":5,"mempoolminfee":0.00001000}"#
        );
        let entry = raw(r#"{"vsize":141,"fees":{"base":0.00000141},"unbroadcast":true}"#);
        assert_eq!(
            project("getmempoolentry", &entry).unwrap(),
            r#"{"vsize":141,"fees":{"base":0.00000141}}"#
        );
        // A method with nothing to strip passes through to the byte.
        let block = raw(r#"{"hash":"00","tx":["aa"],"difficulty":1.0}"#);
        assert_eq!(project("getblock", &block).unwrap(), block.get());
        // A stripped method's result that is not an object is not passed on.
        assert!(project("getblockchaininfo", &raw("\"text\"")).is_none());
        // A verdict keeps its numbers and loses a policy rule's name.
        let verdicts = raw(
            r#"[{"txid":"aa","allowed":true,"vsize":141,"fees":{"base":0.00000141}},{"txid":"bb","allowed":false,"reject-reason":"txn-policy-quarantined: held by policy rule 'my-rule'","reject-details":"txn-policy-quarantined: held by policy rule 'my-rule' (would not be relayed)"},{"txid":"cc","allowed":false,"reject-reason":"min relay fee not met","reject-details":"min relay fee not met, 110 < 141"},{"txid":"dd","allowed":false,"reject-reason":"failed reading /var/lib/node/x"}]"#,
        );
        assert_eq!(
            project("testmempoolaccept", &verdicts).unwrap(),
            r#"[{"txid":"aa","allowed":true,"vsize":141,"fees":{"base":0.00000141}},{"txid":"bb","allowed":false,"reject-reason":"txn-policy-quarantined","reject-details":"txn-policy-quarantined"},{"txid":"cc","allowed":false,"reject-reason":"min relay fee not met","reject-details":"min relay fee not met, 110 < 141"},{"txid":"dd","allowed":false,"reject-reason":"rejected"}]"#
        );
        assert!(project("testmempoolaccept", &raw("{}")).is_none());
        for method in ["getblockchaininfo", "getmempoolinfo", "getmempoolentry"] {
            assert!(allowed(method).is_some());
            assert!(!stripped(method).is_empty());
        }
    }

    #[test]
    fn a_nodes_error_keeps_its_code_and_only_a_message_about_the_call() {
        // The caller's own input: passed on.
        for (code, message) in [
            (-8, "Block height out of range"),
            (
                -5,
                "No such mempool or blockchain transaction. Use gettransaction for wallet transactions.",
            ),
            (
                -22,
                "TX decode failed. Make sure the tx has at least one input.",
            ),
            (-26, "min relay fee not met, 110 < 141"),
            (
                -26,
                "insufficient fee, rejecting replacement; new feerate 0.00001000 BTC/kvB <= old feerate",
            ),
            (-25, "bad-txns-inputs-missingorspent"),
            (-8, "feerate 1 sat/vB is too low"),
        ] {
            assert_eq!(safe_message(code, message), message);
        }
        // Anything internal, and anything that names a file: a fixed text.
        for (code, message) in [
            (
                -32603,
                "Internal error: IO error: /var/lib/node/blocks/blk00012.dat: No such file",
            ),
            (-1, "Block not found on disk"),
            (-20, "database error"),
            (-8, "cannot open /home/op/.bitcoin/settings.json"),
            (-5, "see ~/notes"),
            (-5, "C:\\Users\\op\\node"),
            (-8, "fetch http://10.0.0.1:8332/ failed"),
            (-8, "relative ./blocks/index"),
            (-8, "cannot open home/op/.bitcoin/settings"),
            (-8, "failed reading blk00012.dat"),
            (-8, "bad value in node.conf: retry"),
            (-8, "see (blocks/index)"),
            (-8, "bad entry [settings.json]"),
            (-8, "bad entry {blk00012.dat}|<peers.dat>"),
            (-8, "wrote=debug.log: retry"),
            (-8, "cannot connect to 10.0.0.1:8333"),
            (-8, "corruption in MANIFEST-000012"),
            (-8, "cannot take LOCK"),
            (-8, "bad tls.key or cert.pem"),
            (-8, "store chain.sqlite3 busy"),
            (-8, "cannot connect to [fd00::1]:8333"),
            (-8, "peer abcdefghij.onion refused"),
            (-8, "resolve node.internal failed"),
            (-8, "no answer from localhost"),
            (-8, "two\nlines"),
        ] {
            let out = safe_message(code, message);
            assert_ne!(out, message);
            assert!(!out.contains('/') && !out.contains('\\'), "{out}");
        }
        // A policy rule's name is the operator's setup.
        assert_eq!(
            safe_message(
                -26,
                "txn-policy-quarantined: held by policy rule 'my-rule' (would not be relayed); resubmit with allowquarantined=true to hold it locally"
            ),
            "txn-policy-quarantined"
        );
        assert_eq!(
            safe_message(-8, &"x".repeat(MESSAGE_MAX + 1)),
            "The node refused this call's parameters."
        );
        assert_eq!(
            safe_message(-28, "Loading block index /x"),
            "The node is starting up: try again shortly."
        );
        assert_eq!(
            safe_message(-32601, "Method not found"),
            "Method not found."
        );
    }

    #[test]
    fn an_answer_is_written_in_the_shape_it_was_asked_in() {
        let v2 = call(r#"{"jsonrpc":"2.0","id":"a","method":"getblockcount"}"#);
        let old = call(r#"{"id":3,"method":"getblockcount"}"#);
        let result = Outcome::Result("5".into());
        let error = Outcome::Error(json!({"code": -8, "message": "no"}));
        assert_eq!(
            write_answer(&v2, &result),
            r#"{"jsonrpc":"2.0","result":5,"id":"a"}"#
        );
        assert_eq!(
            write_answer(&v2, &error),
            r#"{"jsonrpc":"2.0","error":{"code":-8,"message":"no"},"id":"a"}"#
        );
        assert_eq!(
            write_answer(&old, &result),
            r#"{"result":5,"error":null,"id":3}"#
        );
        assert_eq!(
            write_answer(&old, &error),
            r#"{"result":null,"error":{"code":-8,"message":"no"},"id":3}"#
        );
    }

    #[test]
    fn endpoint_paths_are_rpc_under_each_network() {
        assert_eq!(network_of("rpc"), Some("main"));
        assert_eq!(network_of("rpc/"), Some("main"));
        assert_eq!(network_of("signet/rpc"), Some("signet"));
        assert_eq!(network_of("testnet4/rpc/"), Some("testnet4"));
        assert_eq!(network_of("main/rpc"), None);
        assert_eq!(network_of("nope/rpc"), None);
        assert_eq!(network_of("rpc/x"), None);
        assert_eq!(network_of("api/v1/signet/rpc"), None);
        assert_eq!(path_of("main"), "/rpc");
        assert_eq!(path_of("signet"), "/signet/rpc");
    }
}
