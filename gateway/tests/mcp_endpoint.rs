//! The public MCP endpoint, against a stand-in node: a JSON-RPC server for
//! the chain and an MCP server speaking the streamable HTTP transport as
//! satd's does (a session per `initialize`, named by `Mcp-Session-Id`;
//! answers as server-sent events; `GET` for a session's stream; `DELETE`
//! to end it). The stand-in records what reaches it, so a test can say
//! what the node saw.
//!
//! With `SATD_SITE_SATD` naming a satd binary (0.8.0 or later), the last
//! test runs the same through a real regtest node.

use std::collections::HashSet;
use std::future::Future as _;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use satd_site::config::{Bucket, Config, Limits, McpConfig, McpEndpointConfig, NetworkConfig};
use satd_site_pow::{Signed, Solver};
use serde_json::{Value, json};

// --- The stand-in node's chain ------------------------------------------

struct Chain {
    height: AtomicU64,
}

async fn rpc(State(chain): State<Arc<Chain>>, Json(body): Json<Value>) -> Response {
    let height = chain.height.load(Ordering::SeqCst);
    let hash = |h: u64| format!("{}{h:016x}", "00".repeat(24));
    let result = match body["method"].as_str().unwrap_or("") {
        "getblockchaininfo" => json!({
            "chain": "regtest", "blocks": height, "headers": height,
            "bestblockhash": hash(height), "initialblockdownload": false}),
        "getnetworkinfo" => json!({
            "subversion": "/satd:0.8.0/", "protocolversion": 70016,
            "connections": 1, "connections_in": 0, "connections_out": 1}),
        "uptime" => json!(1),
        "getblockhash" => {
            let h = body["params"][0].as_u64().unwrap();
            if h > height {
                return Json(json!({"result": null, "id": 0,
                    "error": {"code": -8, "message": "Block height out of range"}}))
                .into_response();
            }
            json!(hash(h))
        }
        _ => {
            return Json(json!({"result": null, "id": 0,
                "error": {"code": -32601, "message": "Method not found"}}))
            .into_response();
        }
    };
    Json(json!({"result": result, "error": null, "id": 0})).into_response()
}

// --- The stand-in node's MCP server -------------------------------------

const NODE_TOKEN: &str = "the-gateways-own-node-token";

#[derive(Default)]
struct McpNode {
    sessions: Mutex<HashSet<String>>,
    /// The sessions the gateway opened for itself, to read the tool list.
    own: Mutex<HashSet<String>>,
    next: AtomicU64,
    /// Every visitor's request's `Authorization` and header names (not the
    /// gateway's own tool list).
    seen: Mutex<Vec<(Option<String>, Vec<String>)>>,
    calls: AtomicU64,
    /// Every request that reached the node, the gateway's own included.
    requests: AtomicU64,
    /// Ending a session takes the node two seconds.
    slow_delete: std::sync::atomic::AtomicBool,
    /// The gateway's own initialize is answered with an error, in a
    /// session the node made all the same.
    own_init_error: std::sync::atomic::AtomicBool,
    /// The gateway's own initialize is answered in a session, but the
    /// connection breaks partway through the answer's body.
    own_init_cut: std::sync::atomic::AtomicBool,
}

/// A body that sends a part, waits for it to reach the client, and then
/// fails, breaking the connection.
struct CutStream {
    first: Option<Bytes>,
    wait: Pin<Box<tokio::time::Sleep>>,
}

impl futures_core::Stream for CutStream {
    type Item = Result<Bytes, std::io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(b) = self.first.take() {
            return Poll::Ready(Some(Ok(b)));
        }
        match self.wait.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Some(Err(std::io::Error::other("cut")))),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// A body that sends one event and then stays open until dropped.
struct OpenStream {
    first: Option<Bytes>,
}

impl futures_core::Stream for OpenStream {
    type Item = Result<Bytes, std::io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.first.take() {
            Some(b) => Poll::Ready(Some(Ok(b))),
            None => Poll::Pending,
        }
    }
}

fn event(message: Value) -> String {
    format!("data: \nid: 0\nretry: 3000\n\nevent: message\ndata: {message}\n\n")
}

fn sse(message: Value) -> Response {
    ([("content-type", "text/event-stream")], event(message)).into_response()
}

async fn mcp(
    State(node): State<Arc<McpNode>>,
    headers: HeaderMap,
    method: Method,
    body: Bytes,
) -> Response {
    node.requests.fetch_add(1, Ordering::SeqCst);
    let session = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let own = String::from_utf8_lossy(&body).contains("\"satd-site\"")
        || session
            .as_ref()
            .is_some_and(|s| node.own.lock().unwrap().contains(s));
    if !own {
        node.seen.lock().unwrap().push((
            headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned),
            headers.keys().map(|k| k.as_str().to_owned()).collect(),
        ));
    }
    if headers.get("authorization").and_then(|v| v.to_str().ok())
        != Some(&format!("Bearer {NODE_TOKEN}"))
    {
        return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    }
    if let Some(s) = &session
        && !node.sessions.lock().unwrap().contains(s)
    {
        return (StatusCode::NOT_FOUND, "session not found").into_response();
    }
    match method {
        Method::DELETE => {
            if node.slow_delete.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            let Some(s) = session else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            node.sessions.lock().unwrap().remove(&s);
            StatusCode::OK.into_response()
        }
        Method::GET => {
            if session.is_none() {
                return StatusCode::BAD_REQUEST.into_response();
            }
            let body = Body::from_stream(OpenStream {
                first: Some(Bytes::from(event(
                    json!({"jsonrpc": "2.0", "method": "notifications/message", "params": {"level": "info", "data": "hello"}}),
                ))),
            });
            ([("content-type", "text/event-stream")], body).into_response()
        }
        Method::POST => {
            let message: Value = serde_json::from_slice(&body).unwrap();
            let id = message["id"].clone();
            match message["method"].as_str().unwrap_or("") {
                "initialize" => {
                    // A client named "slow" gets its answer late, so a test
                    // can act while an initialize is at the node.
                    if message["params"]["clientInfo"]["name"] == "slow" {
                        tokio::time::sleep(Duration::from_millis(1500)).await;
                    }
                    let s = format!("session-{}", node.next.fetch_add(1, Ordering::SeqCst));
                    node.sessions.lock().unwrap().insert(s.clone());
                    if own {
                        node.own.lock().unwrap().insert(s.clone());
                    }
                    if own && node.own_init_cut.load(Ordering::SeqCst) {
                        let body = Body::from_stream(CutStream {
                            first: Some(Bytes::from_static(b"event: message\ndata: {\"jsonrpc\"")),
                            wait: Box::pin(tokio::time::sleep(Duration::from_millis(200))),
                        });
                        let mut r = ([("content-type", "text/event-stream")], body).into_response();
                        r.headers_mut().insert("mcp-session-id", s.parse().unwrap());
                        return r;
                    }
                    if own && node.own_init_error.load(Ordering::SeqCst) {
                        let mut r = sse(json!({"jsonrpc": "2.0", "id": id,
                            "error": {"code": -32603, "message": "not now"}}));
                        r.headers_mut().insert("mcp-session-id", s.parse().unwrap());
                        return r;
                    }
                    let mut r = sse(json!({"jsonrpc": "2.0", "id": id, "result": {
                        "protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                        "serverInfo": {"name": "satd-mcp", "version": "0"}}}));
                    r.headers_mut().insert("mcp-session-id", s.parse().unwrap());
                    r
                }
                m if m.starts_with("notifications/") => StatusCode::ACCEPTED.into_response(),
                "tools/list" => sse(json!({"jsonrpc": "2.0", "id": id, "result": {"tools": [
                    {"name": "get_crawl_info", "description": "The crawl's counts."},
                    {"name": "get_nap_report", "description": "NAP's report."}]}})),
                "tools/call" => {
                    node.calls.fetch_add(1, Ordering::SeqCst);
                    let name = message["params"]["name"].as_str().unwrap_or("");
                    // A tool that takes its time, so a test can act while a
                    // call is at the node.
                    if name == "slow" {
                        tokio::time::sleep(Duration::from_millis(2500)).await;
                    }
                    sse(json!({"jsonrpc": "2.0", "id": id, "result": {
                        "content": [{"type": "text", "text": format!("called {name}")}],
                        "isError": false}}))
                }
                _ => sse(json!({"jsonrpc": "2.0", "id": id, "result": {}})),
            }
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

struct Stand {
    chain: Arc<Chain>,
    node: Arc<McpNode>,
    rpc: SocketAddr,
    mcp: SocketAddr,
}

async fn stand_in() -> Stand {
    let chain = Arc::new(Chain {
        height: AtomicU64::new(150),
    });
    let node = Arc::new(McpNode::default());
    let rpc = serve(
        Router::new()
            .route("/", post(rpc))
            .with_state(chain.clone()),
    )
    .await;
    let mcp = serve(Router::new().route("/", any(mcp)).with_state(node.clone())).await;
    Stand {
        chain,
        node,
        rpc,
        mcp,
    }
}

// --- The gateway ----------------------------------------------------------

const KEY: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";

fn network(name: &str, rpc: SocketAddr) -> NetworkConfig {
    NetworkConfig {
        name: name.into(),
        rpc_url: format!("http://{rpc}/"),
        rpc_cookie_file: None,
        rpc_token_file: None,
        poll_secs: 1,
        crawl_poll_secs: 3600,
        crawl_export_token_file: None,
        crawl_export_secs: 3600,
        crawl_check_token_file: None,
        nap_submit_token_file: None,
    }
}

fn wide() -> Bucket {
    Bucket::per_minute(6000, 1000)
}

/// Endpoints on regtest and signet, both against the same stand-in.
fn config(s: &Stand, dir: &std::path::Path) -> Config {
    let key_file = dir.join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let token_file = dir.join("node-mcp.token");
    std::fs::write(&token_file, format!("{NODE_TOKEN}\n")).unwrap();
    let endpoint = |network: &str| McpEndpointConfig {
        network: network.into(),
        url: format!("http://{}/", s.mcp),
        token_file: token_file.clone(),
    };
    let mut mcp = McpConfig::new(key_file);
    mcp.memory_kib = 64;
    mcp.difficulty = 4;
    mcp.endpoints = vec![endpoint("regtest"), endpoint("signet")];
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: None,
        data_dir: Some(dir.join("data")),
        trusted_proxies: vec![],
        onion: None,
        wallet_onion: None,
        metrics: None,
        events: None,
        site: Default::default(),
        mcp: Some(mcp),
        rpc: None,
        limits: Limits {
            page: wide(),
            mcp_challenge: wide(),
            mcp_token: wide(),
            mcp_mint: wide(),
            ..Limits::default()
        },
        networks: vec![network("regtest", s.rpc), network("signet", s.rpc)],
    }
}

/// A token for `network`, minted once the mint knows the chain.
async fn token(gw: SocketAddr, network: &str) -> Value {
    let http = reqwest::Client::new();
    for _ in 0..400 {
        let r = http
            .get(format!("http://{gw}/api/v1/{network}/mcp/challenge"))
            .send()
            .await
            .unwrap();
        if r.status() == 200 {
            let c: Value = r.json().await.unwrap();
            let text = c["challenge"].as_str().unwrap();
            let signed = Signed::decode(text).unwrap();
            let counter = Solver::new(&signed).unwrap().search(0, 100_000, 1).unwrap();
            let v: Value = http
                .post(format!("http://{gw}/api/v1/{network}/mcp/token"))
                .json(&json!({"challenge": text, "counter": counter}))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert!(v["token"].is_string(), "{v}");
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no challenge on {network}");
}

/// An MCP client of one token.
struct Client {
    http: reqwest::Client,
    url: String,
    token: Option<String>,
    session: Option<String>,
}

struct Answer {
    status: u16,
    headers: reqwest::header::HeaderMap,
    body: String,
}

impl Answer {
    /// The JSON-RPC message: the body, or its last event's data.
    fn message(&self) -> Value {
        if let Ok(v) = serde_json::from_str(&self.body) {
            return v;
        }
        self.body
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter_map(|d| serde_json::from_str(d).ok())
            .next_back()
            .unwrap_or(Value::Null)
    }
    fn reason(&self) -> String {
        self.message()["error"]["data"]["reason"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    }
}

impl Client {
    fn new(gw: SocketAddr, network: &str, token: Option<&str>) -> Self {
        let path = if network == "main" {
            "/mcp/".to_owned()
        } else {
            format!("/{network}/mcp/")
        };
        Client {
            http: reqwest::Client::new(),
            url: format!("http://{gw}{path}"),
            token: token.map(str::to_owned),
            session: None,
        }
    }

    fn request(&self, method: reqwest::Method) -> reqwest::RequestBuilder {
        let mut r = self
            .http
            .request(method, &self.url)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            // Headers no node should see.
            .header("cookie", "visitor=1")
            .header("x-forwarded-for", "203.0.113.9");
        if let Some(t) = &self.token {
            r = r.header("authorization", format!("Bearer {t}"));
        }
        if let Some(s) = &self.session {
            r = r.header("mcp-session-id", s);
        }
        r
    }

    async fn post(&mut self, message: Value) -> Answer {
        let r = self
            .request(reqwest::Method::POST)
            .body(message.to_string())
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        let headers = r.headers().clone();
        let body = r.text().await.unwrap_or_default();
        if let Some(s) = headers.get("mcp-session-id") {
            self.session = Some(s.to_str().unwrap().to_owned());
        }
        Answer {
            status,
            headers,
            body,
        }
    }

    async fn initialize(&mut self) -> Answer {
        self.initialize_as("test").await
    }

    async fn initialize_as(&mut self, name: &str) -> Answer {
        self.post(
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": name, "version": "0"}}}),
        )
        .await
    }

    async fn call(&mut self, tool: &str) -> Answer {
        self.post(json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {"name": tool, "arguments": {}}}))
            .await
    }

    async fn delete(&mut self) -> u16 {
        let status = self
            .request(reqwest::Method::DELETE)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16();
        self.session = None;
        status
    }
}

async fn start(
    s: &Stand,
    dir: &std::path::Path,
    edit: impl FnOnce(&mut Config),
) -> satd_site::Running {
    let mut c = config(s, dir);
    edit(&mut c);
    satd_site::start(&c).await.unwrap()
}

#[tokio::test]
async fn a_call_without_a_token_is_refused() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let mut c = Client::new(gw.addr, "regtest", None);
    let a = c.initialize().await;
    assert_eq!(a.status, 401, "{}", a.body);
    assert_eq!(a.reason(), "no_token");
    assert!(
        a.headers["www-authenticate"]
            .to_str()
            .unwrap()
            .starts_with("Bearer")
    );
    assert!(
        a.message()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("/regtest/mcp")
    );
    // A token that is not one of the site's.
    let mut c = Client::new(gw.addr, "regtest", Some("satdmcp1_AAAA"));
    assert_eq!(c.initialize().await.status, 401);
    // Nothing reached the node.
    assert!(s.node.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_expired_token_is_refused_with_its_expiry_height() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;
    let expiry = t["expiry_height"].as_u64().unwrap();
    assert_eq!(expiry, 150 + satd_site::mcp::TOKEN_BLOCKS);
    // The chain passes the expiry height.
    s.chain.height.store(expiry + 1, Ordering::SeqCst);
    let mcp = gw.state.mcp.as_ref().unwrap();
    for _ in 0..400 {
        if mcp.tip_height("regtest") == Some(expiry + 1) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = c.initialize().await;
    assert_eq!(a.status, 401, "{}", a.body);
    assert_eq!(a.reason(), "expired");
    let message = a.message()["error"]["message"].as_str().unwrap().to_owned();
    assert!(
        message.contains(&format!("expired at block {expiry}")),
        "{message}"
    );
    assert_eq!(a.message()["error"]["data"]["expiry_height"], expiry);
    assert!(s.node.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_token_for_the_other_network_is_refused() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let t = token(gw.addr, "signet").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = c.initialize().await;
    assert_eq!(a.status, 403, "{}", a.body);
    assert_eq!(a.reason(), "other_network");
    assert!(
        a.message()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("signet")
    );
    // On its own network it works.
    let mut c = Client::new(gw.addr, "signet", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
}

#[tokio::test]
async fn a_valid_token_reaches_the_node_only_under_the_gateways_token() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;
    let visitor = t["token"].as_str().unwrap();
    let mut c = Client::new(gw.addr, "regtest", Some(visitor));
    let a = c.initialize().await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(a.headers["content-type"], "text/event-stream");
    assert!(c.session.is_some());
    let a = c
        .post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    assert_eq!(a.status, 202);
    let a = c
        .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    assert_eq!(a.message()["result"]["tools"][0]["name"], "get_crawl_info");
    let a = c.call("get_crawl_info").await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(
        a.message()["result"]["content"][0]["text"],
        "called get_crawl_info"
    );
    assert_eq!(c.delete().await, 200);

    // The node saw the gateway's token on every request, never the
    // visitor's, and none of the visitor's other headers.
    let seen = s.node.seen.lock().unwrap();
    let visits: Vec<_> = seen
        .iter()
        .filter(|(_, h)| h.iter().any(|n| n == "accept"))
        .collect();
    assert!(visits.len() >= 5, "{}", visits.len());
    for (auth, names) in seen.iter() {
        assert_eq!(auth.as_deref(), Some(&*format!("Bearer {NODE_TOKEN}")));
        for n in names {
            assert!(
                !["cookie", "x-forwarded-for", "user-agent", "origin"].contains(&n.as_str()),
                "{n} reached the node"
            );
        }
    }
    drop(seen);
    let all = format!("{:?}", s.node.seen.lock().unwrap());
    assert!(!all.contains(visitor));
}

#[tokio::test]
async fn the_tool_list_is_served_from_the_node() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let url = format!("http://{}/api/v1/regtest/mcp/tools", gw.addr);
    for _ in 0..400 {
        let v: Value = reqwest::get(&url).await.unwrap().json().await.unwrap();
        if v["tools"].is_array() {
            assert_eq!(v["offered"], true);
            assert_eq!(v["path"], "/regtest/mcp/");
            assert_eq!(v["tools"][1]["name"], "get_nap_report");
            // The gateway's own session was ended.
            let own = s.node.own.lock().unwrap().clone();
            assert!(!own.is_empty());
            assert!(
                own.iter()
                    .all(|o| !s.node.sessions.lock().unwrap().contains(o))
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no tool list");
}

/// Tool calls are counted by tool, under the node's own names only: a
/// name the node does not list is `other`, and never appears.
#[tokio::test]
async fn tool_calls_are_counted_under_the_nodes_names_only() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.metrics = Some(satd_site::config::MetricsConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
        });
    })
    .await;
    let url = format!("http://{}/api/v1/regtest/mcp/tools", gw.addr);
    for _ in 0..400 {
        let v: Value = reqwest::get(&url).await.unwrap().json().await.unwrap();
        if v["tools"].is_array() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    assert_eq!(c.call("get_crawl_info").await.status, 200);
    assert_eq!(c.call("get_crawl_info").await.status, 200);
    assert_eq!(c.call("made_up_tool_x9").await.status, 200);
    let text = reqwest::get(format!("http://{}/metrics", gw.metrics_addr.unwrap()))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        text.contains(
            "satd_site_mcp_tool_calls_total{side=\"clearnet\",network=\"regtest\",tool=\"get_crawl_info\"} 2\n"
        ),
        "{text}"
    );
    assert!(text.contains(
        "satd_site_mcp_tool_calls_total{side=\"clearnet\",network=\"regtest\",tool=\"other\"} 1\n"
    ));
    assert!(
        text.contains("satd_site_tokens_minted_total{side=\"clearnet\",network=\"regtest\"} 1\n")
    );
    assert!(
        text.contains(
            "satd_site_requests_total{side=\"clearnet\",surface=\"mcp\",class=\"2xx\"} 4\n"
        )
    );
    assert!(!text.contains("made_up_tool"), "{text}");
}

#[tokio::test]
async fn tool_calls_are_limited_per_token() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_calls = Bucket::per_minute(1, 3);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    for _ in 0..3 {
        assert_eq!(c.call("get_crawl_info").await.status, 200);
    }
    let a = c.call("get_crawl_info").await;
    assert_eq!(a.status, 429, "{}", a.body);
    assert_eq!(a.reason(), "rate_limited");
    assert!(a.headers.contains_key("retry-after"));
    let m = a.message();
    assert_eq!(m["id"], 9);
    let text = m["error"]["message"].as_str().unwrap();
    assert!(text.contains("1 tool calls a minute"), "{text}");
    assert!(
        text.contains(&format!("valid through block {}", t["expiry_height"])),
        "{text}"
    );
    assert_eq!(m["error"]["data"]["blocks_left"], t["blocks_left"]);
    // Requests that are not tool calls have their own bucket.
    let a = c
        .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    assert_eq!(a.status, 200);
    // Another token is not charged for the first one's calls.
    let t2 = token(gw.addr, "regtest").await;
    let mut c2 = Client::new(gw.addr, "regtest", t2["token"].as_str());
    assert_eq!(c2.initialize().await.status, 200);
    assert_eq!(c2.call("get_crawl_info").await.status, 200);
    assert_eq!(s.node.calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_second_concurrent_session_is_refused() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;
    let mut first = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(first.initialize().await.status, 200);
    let mut second = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = second.initialize().await;
    assert_eq!(a.status, 409, "{}", a.body);
    assert_eq!(a.reason(), "session_open");
    assert!(a.headers.contains_key("retry-after"));
    assert!(
        a.message()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("valid through block")
    );
    // The first session goes on.
    assert_eq!(first.call("get_crawl_info").await.status, 200);

    // Another token cannot use the first token's session.
    let t2 = token(gw.addr, "regtest").await;
    let mut thief = Client::new(gw.addr, "regtest", t2["token"].as_str());
    thief.session = first.session.clone();
    let a = thief.call("get_crawl_info").await;
    assert_eq!((a.status, a.reason().as_str()), (404, "no_session"));

    // Ended, the token may open another.
    assert_eq!(first.delete().await, 200);
    assert_eq!(second.initialize().await.status, 200);
    assert_eq!(second.call("get_crawl_info").await.status, 200);
}

#[tokio::test]
async fn an_idle_session_is_closed_and_the_token_may_open_another() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().session_idle_secs = 1;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut first = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(first.initialize().await.status, 200);
    let old = first.session.clone().unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let mut second = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(second.initialize().await.status, 200);
    // The old session is ended at the node, and refused at the gateway.
    for _ in 0..100 {
        if !s.node.sessions.lock().unwrap().contains(&old) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!s.node.sessions.lock().unwrap().contains(&old));
    assert_eq!(first.call("get_crawl_info").await.status, 404);
}

#[tokio::test]
async fn an_open_stream_keeps_the_session_live_and_streams_through() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().session_idle_secs = 1;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    let mut stream = c.request(reqwest::Method::GET).send().await.unwrap();
    assert_eq!(stream.status(), 200);
    // The node's first event arrives while its stream is still open.
    let first = tokio::time::timeout(Duration::from_secs(5), stream.chunk())
        .await
        .expect("the event was held back")
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&first).contains("hello"));
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut other = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(other.initialize().await.status, 409);
    // The client goes: the session is idle from then on.
    drop(stream);
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(other.initialize().await.status, 200);
    let endpoint = gw.state.mcp.as_ref().unwrap().endpoint.as_ref().unwrap();
    assert_eq!(endpoint.streams_open(), 0);
}

/// A stream is counted on the session it was opened in, and only there:
/// one left over from an ended session does not discharge the next.
#[tokio::test]
async fn a_stream_is_counted_on_its_own_session_only() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().session_idle_secs = 1;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let token = t["token"].as_str();
    // Session A, with a stream.
    let mut a = Client::new(gw.addr, "regtest", token);
    assert_eq!(a.initialize().await.status, 200);
    let stream_a = a.request(reqwest::Method::GET).send().await.unwrap();
    assert_eq!(stream_a.status(), 200);
    // A ends; B opens, with a stream of its own.
    assert_eq!(a.delete().await, 200);
    let mut b = Client::new(gw.addr, "regtest", token);
    assert_eq!(b.initialize().await.status, 200);
    let stream_b = b.request(reqwest::Method::GET).send().await.unwrap();
    assert_eq!(stream_b.status(), 200);
    // A's stream goes. B's is still open, so B stays live past its idle
    // time and the token may not open a third session.
    drop(stream_a);
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let endpoint = gw.state.mcp.as_ref().unwrap().endpoint.as_ref().unwrap();
    assert!(
        endpoint
            .sweep_at(std::time::Instant::now(), |_| None)
            .is_empty()
    );
    let mut c = Client::new(gw.addr, "regtest", token);
    assert_eq!(c.initialize().await.status, 409);
    assert_eq!(b.call("get_crawl_info").await.status, 200);
    drop(stream_b);
}

/// An initialize still at the node holds the token's session slot however
/// long it takes, and the sweep does not free it.
#[tokio::test]
async fn an_initialize_at_the_node_holds_the_slot_until_it_settles() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;
    let token = t["token"].as_str().map(str::to_owned);
    let addr = gw.addr;
    let slow = tokio::spawn(async move {
        let mut c = Client::new(addr, "regtest", token.as_deref());
        let a = c.initialize_as("slow").await;
        (a.status, c)
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    // A sweep far in the future: the initialize is still at the node.
    let endpoint = gw.state.mcp.as_ref().unwrap().endpoint.as_ref().unwrap();
    endpoint.sweep_at(
        std::time::Instant::now() + Duration::from_secs(3600),
        |_| None,
    );
    let mut other = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = other.initialize().await;
    assert_eq!(
        (a.status, a.reason().as_str()),
        (409, "session_open"),
        "{}",
        a.body
    );
    let (status, mut first) = slow.await.unwrap();
    assert_eq!(status, 200);
    // The slow client's session is the token's, and the only one at the node.
    assert_eq!(first.call("get_crawl_info").await.status, 200);
    let visitors: Vec<_> = {
        let own = s.node.own.lock().unwrap().clone();
        s.node
            .sessions
            .lock()
            .unwrap()
            .iter()
            .filter(|x| !own.contains(*x))
            .cloned()
            .collect()
    };
    assert_eq!(visitors, vec![first.session.clone().unwrap()]);
}

/// An idle session given up for a new initialize is ended at the node even
/// when the new initialize is then refused.
#[tokio::test]
async fn an_idle_session_is_ended_even_when_its_replacement_is_refused() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().session_idle_secs = 1;
        c.limits.mcp_global = Bucket::per_minute(1, 2);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut a = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(a.initialize().await.status, 200);
    let old = a.session.clone().unwrap();
    assert_eq!(a.call("get_crawl_info").await.status, 200);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut b = Client::new(gw.addr, "regtest", t["token"].as_str());
    let r = b.initialize().await;
    assert_eq!((r.status, r.reason().as_str()), (429, "busy"), "{}", r.body);
    for _ in 0..100 {
        if !s.node.sessions.lock().unwrap().contains(&old) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the idle session was left open at the node");
}

/// Requests outside the session (the stateless form) do not keep it live.
#[tokio::test]
async fn requests_outside_the_session_do_not_keep_it_live() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().session_idle_secs = 1;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut a = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(a.initialize().await.status, 200);
    let mut stateless = Client::new(gw.addr, "regtest", t["token"].as_str());
    for _ in 0..4 {
        tokio::time::sleep(Duration::from_millis(350)).await;
        let r = stateless
            .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
            .await;
        assert_eq!(r.status, 200);
        assert!(stateless.session.is_none());
    }
    // The session itself was not used for over a second: it is idle.
    let mut b = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(b.initialize().await.status, 200);
}

#[tokio::test]
async fn the_global_ceiling_refuses_every_token() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_global = Bucket::per_minute(1, 3);
    })
    .await;
    let t1 = token(gw.addr, "regtest").await;
    let t2 = token(gw.addr, "regtest").await;
    let mut a = Client::new(gw.addr, "regtest", t1["token"].as_str());
    let mut b = Client::new(gw.addr, "regtest", t2["token"].as_str());
    assert_eq!(a.initialize().await.status, 200);
    assert_eq!(a.call("get_crawl_info").await.status, 200);
    assert_eq!(b.initialize().await.status, 200);
    let r = b.call("get_crawl_info").await;
    assert_eq!((r.status, r.reason().as_str()), (429, "busy"), "{}", r.body);
    assert!(r.headers.contains_key("retry-after"));
    assert_eq!(a.call("get_crawl_info").await.status, 429);
    assert_eq!(s.node.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_token_that_keeps_hitting_its_limit_is_dropped() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_calls = Bucket::per_minute(1, 1);
        c.mcp.as_mut().unwrap().drop_after = 3;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    assert_eq!(c.call("get_crawl_info").await.status, 200);
    for _ in 0..3 {
        assert_eq!(c.call("get_crawl_info").await.status, 429);
    }
    let a = c.call("get_crawl_info").await;
    assert_eq!(
        (a.status, a.reason().as_str()),
        (403, "dropped"),
        "{}",
        a.body
    );
    // Every request now, not only tool calls.
    let a = c
        .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    assert_eq!((a.status, a.reason().as_str()), (403, "dropped"));
    assert!(
        a.message()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("mint a new one")
    );
}

#[tokio::test]
async fn a_request_over_the_size_limit_is_refused() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().max_request_bytes = 1024;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = c
        .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "decode_raw_transaction", "arguments": {"hex_tx": "00".repeat(1024)}}}))
        .await;
    assert_eq!((a.status, a.reason().as_str()), (413, "too_large"));
    let a = c.post(json!("not a message")).await;
    assert_eq!(a.status, 400);
    assert_eq!(a.message()["error"]["code"], -32700);
}

/// satd's MCP server takes one message per request (a batch gets 415):
/// the gateway refuses a batch itself, and charges it like any request.
#[tokio::test]
async fn a_batch_is_refused_before_the_node_and_charged() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_requests = Bucket::per_minute(1, 2);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    let before = s.node.requests.load(Ordering::SeqCst);
    let batch = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "tools/list"},
        {"jsonrpc": "2.0", "id": 2, "method": "ping"},
        {"jsonrpc": "2.0", "id": 3, "method": "ping"}
    ]);
    for _ in 0..2 {
        let a = c.post(batch.clone()).await;
        assert_eq!(
            (a.status, a.reason().as_str()),
            (400, "batch"),
            "{}",
            a.body
        );
        assert_eq!(a.message()["error"]["code"], -32600);
    }
    let a = c.post(batch).await;
    assert_eq!((a.status, a.reason().as_str()), (429, "rate_limited"));
    assert_eq!(s.node.requests.load(Ordering::SeqCst), before);
}

/// The sweep ends idle sessions at the node side by side: a slow node
/// holds up neither the sweep nor the other sessions' ends.
#[tokio::test]
async fn idle_sessions_are_ended_at_the_node_side_by_side() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        let t = token(gw.addr, "regtest").await;
        let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
        assert_eq!(c.initialize().await.status, 200);
        ids.push(c.session.clone().unwrap());
    }
    s.node.slow_delete.store(true, Ordering::SeqCst);
    let endpoint = gw.state.mcp.as_ref().unwrap().endpoint.as_ref().unwrap();
    let t0 = std::time::Instant::now();
    endpoint.close_idle(
        std::time::Instant::now() + Duration::from_secs(3600),
        |_| None,
    );
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "{:?}",
        t0.elapsed()
    );
    // Three ends of two seconds each: about two seconds side by side, six
    // one after another.
    loop {
        let open = ids
            .iter()
            .filter(|id| s.node.sessions.lock().unwrap().contains(*id))
            .count();
        if open == 0 {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_millis(3500),
            "{open} still open"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A refusal of the token's own making (a session it does not hold, a
/// second session) is charged like the request it is, so refusals cannot
/// be had for nothing.
#[tokio::test]
async fn refusals_of_the_tokens_own_making_are_charged() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_requests = Bucket::per_minute(1, 4);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut a = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(a.initialize().await.status, 200);
    let mut b = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(b.initialize().await.status, 409);
    let mut lost = Client::new(gw.addr, "regtest", t["token"].as_str());
    lost.session = Some("not-a-session".into());
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    for _ in 0..2 {
        assert_eq!(lost.post(list.clone()).await.status, 404);
    }
    let r = lost.post(list).await;
    assert_eq!(
        (r.status, r.reason().as_str()),
        (429, "rate_limited"),
        "{}",
        r.body
    );
}

/// A request the node fails (here, a node not answering) is the site's
/// doing: its charge is given back.
#[tokio::test]
async fn a_request_the_node_fails_is_not_charged() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_requests = Bucket::per_minute(1, 2);
        // The listener above is closed again by now: nothing answers there.
        for e in &mut c.mcp.as_mut().unwrap().endpoints {
            e.url = format!("http://{dead}/");
        }
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    for _ in 0..4 {
        let a = c.initialize().await;
        assert_eq!(
            (a.status, a.reason().as_str()),
            (502, "unavailable"),
            "{}",
            a.body
        );
    }
}

/// A token dropped for its strikes loses its session at the node too.
#[tokio::test]
async fn a_dropped_tokens_session_is_ended_at_the_node() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_calls = Bucket::per_minute(1, 1);
        c.mcp.as_mut().unwrap().drop_after = 2;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    let id = c.session.clone().unwrap();
    assert_eq!(c.call("get_crawl_info").await.status, 200);
    for _ in 0..2 {
        assert_eq!(c.call("get_crawl_info").await.status, 429);
    }
    assert_eq!(c.call("get_crawl_info").await.reason(), "dropped");
    for _ in 0..100 {
        if !s.node.sessions.lock().unwrap().contains(&id) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the dropped token's session was left open at the node");
}

/// The gateway's own session for the tool list is ended even when the
/// node answers its initialize with an error.
#[tokio::test]
async fn the_tool_lists_session_is_ended_when_initialize_fails() {
    let s = stand_in().await;
    s.node.own_init_error.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let _gw = start(&s, dir.path(), |_| {}).await;
    // One initialize per endpoint (regtest and signet), each refused.
    for _ in 0..200 {
        let own = s.node.own.lock().unwrap().clone();
        let open = own
            .iter()
            .filter(|o| s.node.sessions.lock().unwrap().contains(*o))
            .count();
        if own.len() >= 2 && open == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the gateway's own session was left open at the node");
}

/// The gateway's own session for the tool list is ended even when the
/// connection breaks partway through the initialize's answer.
#[tokio::test]
async fn the_tool_lists_session_is_ended_when_the_answer_is_cut() {
    let s = stand_in().await;
    s.node.own_init_cut.store(true, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let _gw = start(&s, dir.path(), |_| {}).await;
    for _ in 0..200 {
        let own = s.node.own.lock().unwrap().clone();
        let open = own
            .iter()
            .filter(|o| s.node.sessions.lock().unwrap().contains(*o))
            .count();
        if own.len() >= 2 && open == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the gateway's own session was left open at the node");
}

/// A request of the session still at the node keeps the session live past
/// the idle time: another initialize is refused, not given the slot.
#[tokio::test]
async fn a_call_at_the_node_keeps_its_session_live() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp.as_mut().unwrap().session_idle_secs = 1;
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let mut first = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(first.initialize().await.status, 200);
    let session = first.session.clone().unwrap();
    let slow = tokio::spawn(async move { first.call("slow").await.status });
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut second = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = second.initialize().await;
    assert_eq!(
        (a.status, a.reason().as_str()),
        (409, "session_open"),
        "{}",
        a.body
    );
    assert!(s.node.sessions.lock().unwrap().contains(&session));
    assert_eq!(slow.await.unwrap(), 200);
    // Live for the idle time after the call, too.
    assert_eq!(second.initialize().await.status, 409);
}

/// A dropped token's refusals cost its client's page bucket, as a request
/// with no usable token does: they cannot be had for free.
#[tokio::test]
async fn a_dropped_tokens_refusals_are_charged_to_its_client() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.mcp_calls = Bucket::per_minute(1, 1);
        c.limits.page = Bucket::per_minute(1, 2);
        c.mcp.as_mut().unwrap().drop_after = 1;
    })
    .await;
    // Minted at a gateway of the same key with room in its page bucket (the
    // challenge is a page request).
    let mint = tempfile::tempdir().unwrap();
    let minter = start(&s, mint.path(), |_| {}).await;
    let t = token(minter.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    assert_eq!(c.call("get_crawl_info").await.status, 200);
    assert_eq!(c.call("get_crawl_info").await.status, 429);
    assert_eq!(c.call("get_crawl_info").await.reason(), "dropped");
    // The page bucket's two, then the client's limit.
    assert_eq!(c.call("get_crawl_info").await.status, 403);
    assert_eq!(c.call("get_crawl_info").await.status, 403);
    assert_eq!(c.call("get_crawl_info").await.status, 429);
}

/// A token refused because the table is full is the site's doing: it
/// costs the client nothing, not even its page bucket.
#[tokio::test]
async fn a_full_tables_refusals_cost_the_client_nothing() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.limits.max_clients = 1;
        c.limits.page = Bucket::per_minute(1, 1);
    })
    .await;
    let mint = tempfile::tempdir().unwrap();
    let minter = start(&s, mint.path(), |_| {}).await;
    let one = token(minter.addr, "regtest").await;
    let two = token(minter.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", one["token"].as_str());
    assert_eq!(c.initialize().await.status, 200);
    let mut c = Client::new(gw.addr, "regtest", two["token"].as_str());
    let a = c.initialize().await;
    assert_eq!((a.status, a.reason().as_str()), (503, "busy"), "{}", a.body);
    for _ in 0..3 {
        assert_eq!(c.initialize().await.status, 503);
    }
}

/// A browser following a link to a network's endpoint goes to its page,
/// which says whether the network has one, even when it has none.
#[tokio::test]
async fn a_browser_goes_to_the_page_where_there_is_no_endpoint() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |c| {
        c.mcp
            .as_mut()
            .unwrap()
            .endpoints
            .retain(|e| e.network != "signet");
    })
    .await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let r = http
        .get(format!("http://{}/signet/mcp/", gw.addr))
        .header("accept", "text/html")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 302);
    assert_eq!(r.headers()["location"], "/signet/mcp");
    // A client is still told there is none.
    let r = http
        .post(format!("http://{}/signet/mcp/", gw.addr))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn the_endpoint_sits_beside_its_page() {
    let s = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(&s, dir.path(), |_| {}).await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    // A browser following a link to the endpoint is sent to the page.
    let r = http
        .get(format!("http://{}/regtest/mcp/", gw.addr))
        .header("accept", "text/html")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 302);
    assert_eq!(r.headers()["location"], "/regtest/mcp");
    // A client that left off the slash reaches the endpoint all the same.
    let r = http
        .post(format!("http://{}/regtest/mcp", gw.addr))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // A network without an endpoint, or not served.
    let r = http
        .post(format!("http://{}/mcp/", gw.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let r = http
        .request(
            reqwest::Method::PUT,
            format!("http://{}/regtest/mcp/", gw.addr),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 405);
}

/// The same against a real regtest satd, when `SATD_SITE_SATD` names one:
/// the read-only profile through the gateway, a withheld tool invisible.
#[tokio::test]
async fn a_real_node_answers_through_the_endpoint() {
    let Some(satd) = std::env::var_os("SATD_SITE_SATD") else {
        eprintln!("SATD_SITE_SATD is not set: skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let free = || {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let (rpc_port, mcp_port, p2p_port) = (free(), free(), free());
    let node_token = "0123456789abcdef0123456789abcdef";
    let hash = {
        use sha2::Digest as _;
        let d = sha2::Sha256::digest(node_token.as_bytes());
        d.iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let authfile = dir.path().join("auth.toml");
    std::fs::write(
        &authfile,
        format!(
            "version = 1\n[[token]]\nid = \"site-mcp\"\nhash = \"sha256:{hash}\"\n\
             capabilities = [\"mcp:read\"]\nrate_limit = \"50/s\"\n"
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&authfile, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let datadir = dir.path().join("node");
    std::fs::create_dir(&datadir).unwrap();
    let child = std::process::Command::new(satd)
        .arg("--regtest")
        .arg(format!("--datadir={}", datadir.display()))
        .arg(format!("--rpcport={rpc_port}"))
        .arg(format!("--port={p2p_port}"))
        .arg("--listen=0")
        // No listener the test does not use: another node's would collide.
        .arg("--esplora=0")
        .arg("--mcp")
        .arg(format!("--mcpport={mcp_port}"))
        .arg("--mcpauth")
        .arg(format!("--authfile={}", authfile.display()))
        .arg("--crawl=1")
        .arg("--nap")
        .arg("--napaggregator")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    struct Kill(std::process::Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _child = Kill(child);
    let cookie = datadir.join("regtest/.cookie");
    for _ in 0..200 {
        if cookie.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let rpc = format!("http://127.0.0.1:{rpc_port}/");
    let auth = std::fs::read_to_string(&cookie).unwrap();
    let (user, pass) = auth.trim().split_once(':').unwrap();
    // A few blocks, once the node is warmed up, so the mint has a chain.
    let mut r = Value::Null;
    for _ in 0..600 {
        // The node restarts its RPC listener once it has opened its
        // database: a refused connection is a wait like any other.
        let sent = reqwest::Client::new()
            .post(&rpc)
            .basic_auth(user, Some(pass))
            .json(
                &json!({"jsonrpc": "2.0", "id": 1, "method": "generatetoaddress",
                "params": [10, "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080"]}),
            )
            .send()
            .await;
        if let Ok(answer) = sent {
            r = answer.json().await.unwrap_or(Value::Null);
        }
        if r["result"].is_array() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(r["result"].is_array(), "{r}");

    let key_file = dir.path().join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let token_file = dir.path().join("node-mcp.token");
    std::fs::write(&token_file, node_token).unwrap();
    let mut mcp = McpConfig::new(key_file);
    mcp.memory_kib = 64;
    mcp.difficulty = 4;
    mcp.endpoints = vec![McpEndpointConfig {
        network: "regtest".into(),
        url: format!("http://127.0.0.1:{mcp_port}/"),
        token_file,
    }];
    let mut net = network("regtest", "127.0.0.1:1".parse().unwrap());
    net.rpc_url = rpc;
    net.rpc_cookie_file = Some(cookie);
    let config = Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: None,
        data_dir: Some(dir.path().join("data")),
        trusted_proxies: vec![],
        onion: None,
        wallet_onion: None,
        metrics: None,
        events: None,
        site: Default::default(),
        mcp: Some(mcp),
        rpc: None,
        limits: Limits {
            page: wide(),
            mcp_challenge: wide(),
            mcp_token: wide(),
            ..Limits::default()
        },
        networks: vec![net],
    };
    let gw = satd_site::start(&config).await.unwrap();
    let t = token(gw.addr, "regtest").await;
    let mut c = Client::new(gw.addr, "regtest", t["token"].as_str());
    let a = c.initialize().await;
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(a.message()["result"]["serverInfo"]["name"], "satd-mcp");
    c.post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    let a = c
        .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await;
    let names: Vec<String> = a.message()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    for read in ["get_crawl_info", "get_nap_report", "get_chain_info"] {
        assert!(names.iter().any(|n| n == read), "{read} missing: {names:?}");
    }
    for withheld in [
        "get_peer_info",
        "send_transaction",
        "get_config",
        "get_peer_behavior",
    ] {
        assert!(!names.iter().any(|n| n == withheld), "{withheld} listed");
    }
    let a = c.call("get_crawl_info").await;
    let m = a.message();
    assert_eq!(m["result"]["isError"], false, "{m}");
    assert!(
        m["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("reachable")
    );
    let a = c.call("get_nap_report").await;
    assert!(
        a.message()["result"]["content"][0]["text"].is_string(),
        "{}",
        a.body
    );
    let a = c.call("get_peer_info").await;
    let m = a.message();
    assert!(
        m["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("tool not found"),
        "{m}"
    );
    // rmcp accepts a session's end with 202.
    assert!((200..300).contains(&c.delete().await));
}
