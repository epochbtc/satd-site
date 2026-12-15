//! The public JSON-RPC endpoint, against a stand-in node: a JSON-RPC
//! server that takes two bearer tokens (one to read, one to broadcast) and
//! records every call that reaches it, so a test can say what the node saw
//! and under which token.
//!
//! With `SATD_SITE_SATD` naming a satd binary (0.8.0 or later), the last
//! test runs the same through a real regtest node.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use satd_site::config::{
    Bucket, Config, Limits, McpConfig, McpEndpointConfig, NetworkConfig, RpcConfig,
    RpcEndpointConfig,
};
use satd_site_pow::{Signed, Solver};
use serde_json::{Value, json};

const READ_TOKEN: &str = "the-gateways-read-token";
const BROADCAST_TOKEN: &str = "the-gateways-broadcast-token";
const TXID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// What only the node's machine knows, and no answer may carry.
const NODE_PATH: &str = "/srv/node-data/blocks/blk00012.dat";

/// One call the node was sent.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    params: Value,
    authorization: Option<String>,
    headers: Vec<String>,
}

struct Node {
    height: AtomicU64,
    seen: Mutex<Vec<Seen>>,
    /// The node answers every call 429.
    limited: AtomicBool,
}

impl Node {
    /// The calls that came from a visitor. The gateway's own polls ask
    /// for the node's status and for block hashes by height, which no test
    /// here asks for through the endpoint but with a height past the tip.
    fn visitor_calls(&self) -> Vec<Seen> {
        let height = self.height.load(Ordering::SeqCst);
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| match s.method.as_str() {
                "getblockchaininfo" | "getnetworkinfo" | "uptime" | "getcrawlinfo"
                | "getnapreport" => false,
                "getblockhash" => s.params[0].as_u64().is_some_and(|h| h > height),
                _ => true,
            })
            .cloned()
            .collect()
    }
}

async fn rpc(
    State(node): State<Arc<Node>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"].as_str().unwrap_or("").to_owned();
    let params = body["params"].clone();
    let authorization = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    node.seen.lock().unwrap().push(Seen {
        method: method.clone(),
        params: params.clone(),
        authorization: authorization.clone(),
        headers: headers.keys().map(|k| k.as_str().to_owned()).collect(),
    });
    let read = authorization.as_deref() == Some(&format!("Bearer {READ_TOKEN}"));
    let broadcast = authorization.as_deref() == Some(&format!("Bearer {BROADCAST_TOKEN}"));
    if !read && !broadcast {
        return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    }
    let error = |code: i64, message: &str| {
        Json(json!({"jsonrpc": "2.0", "id": body["id"],
            "error": {"code": code, "message": message}}))
        .into_response()
    };
    // As satd: a read token cannot broadcast, and a broadcast token reads
    // nothing.
    if (method == "sendrawtransaction") != broadcast {
        return error(-32004, "method requires a capability this token lacks");
    }
    if node.limited.load(Ordering::SeqCst) && method == "getblockcount" {
        return (StatusCode::TOO_MANY_REQUESTS, "Too Many Requests").into_response();
    }
    let height = node.height.load(Ordering::SeqCst);
    let hash = |h: u64| format!("{}{h:016x}", "00".repeat(24));
    // Written by hand where a number's text matters: the gateway must not
    // re-write it.
    let text = match method.as_str() {
        "getblockchaininfo" => format!(
            r#"{{"chain":"regtest","blocks":{height},"headers":{height},"bestblockhash":"{}","difficulty":4.656542373906925e-10,"initialblockdownload":false,"size_on_disk":123456789,"pruned":false,"automatic_pruning":true,"prune_target_size":550,"warnings":["[warn] blockdata.corrupt: read failed at {NODE_PATH}"]}}"#,
            hash(height)
        ),
        "getnetworkinfo" => json!({
            "subversion": "/satd:0.8.0/", "protocolversion": 70016,
            "connections": 1, "connections_in": 0, "connections_out": 1})
        .to_string(),
        "uptime" => "1".into(),
        "getblockcount" => height.to_string(),
        // A spent coin: the node's answer is `null`.
        "gettxout" => "null".to_owned(),
        "getblockhash" => {
            let Some(h) = params[0].as_u64().filter(|h| *h <= height) else {
                return error(-8, "Block height out of range");
            };
            json!(hash(h)).to_string()
        }
        "getmempoolinfo" => {
            r#"{"loaded":true,"size":2,"mempoolminfee":0.00001000,"unbroadcastcount":1}"#.into()
        }
        "getmempoolentry" => {
            r#"{"vsize":141,"fees":{"base":0.00000141},"unbroadcast":true}"#.into()
        }
        // A block as hex: as long as the test asks.
        "getblock" => {
            if params[0] == "unreadable" {
                return error(
                    -32603,
                    &format!("Internal error: IO error: {NODE_PATH}: No such file"),
                );
            }
            let n = params[0].as_str().and_then(|s| s.parse().ok()).unwrap_or(8);
            json!("0".repeat(n)).to_string()
        }
        "getrawtransaction" => {
            return error(-5, "No such mempool or blockchain transaction.");
        }
        "testmempoolaccept" => json!([{"txid": TXID, "allowed": false,
            "reject-reason": "txn-policy-quarantined: held by policy rule 'operators-rule'"}])
        .to_string(),
        "sendrawtransaction" => json!(TXID).to_string(),
        _ => return error(-32601, "Method not found"),
    };
    (
        [("content-type", "application/json")],
        format!(r#"{{"jsonrpc":"2.0","result":{text},"id":0}}"#),
    )
        .into_response()
}

async fn stand_in() -> (Arc<Node>, SocketAddr) {
    let node = Arc::new(Node {
        height: AtomicU64::new(150),
        seen: Mutex::new(Vec::new()),
        limited: AtomicBool::new(false),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/", post(rpc)).with_state(node.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (node, addr)
}

const KEY: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";

fn wide() -> Bucket {
    Bucket::per_minute(6000, 1000)
}

fn network(name: &str, rpc: SocketAddr, token_file: &std::path::Path) -> NetworkConfig {
    NetworkConfig {
        name: name.into(),
        rpc_url: format!("http://{rpc}/"),
        rpc_cookie_file: None,
        rpc_token_file: Some(token_file.to_owned()),
        poll_secs: 1,
        crawl_poll_secs: 3600,
        crawl_export_token_file: None,
        crawl_export_secs: 3600,
        crawl_check_token_file: None,
        nap_submit_token_file: None,
    }
}

fn rpc_config(endpoints: Vec<RpcEndpointConfig>) -> RpcConfig {
    let mut rpc: RpcConfig = toml::from_str("").unwrap();
    rpc.endpoints = endpoints;
    rpc
}

/// The endpoint on regtest (which broadcasts) and signet (which does not);
/// testnet4 is served without one.
fn config(node: SocketAddr, dir: &std::path::Path) -> Config {
    let key_file = dir.join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let read = dir.join("read.token");
    std::fs::write(&read, format!("{READ_TOKEN}\n")).unwrap();
    let broadcast = dir.join("broadcast.token");
    std::fs::write(&broadcast, format!("{BROADCAST_TOKEN}\n")).unwrap();
    let mut mcp = McpConfig::new(key_file);
    mcp.memory_kib = 64;
    mcp.difficulty = 4;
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
        rpc: Some(rpc_config(vec![
            RpcEndpointConfig {
                network: "regtest".into(),
                broadcast_token_file: Some(broadcast),
            },
            RpcEndpointConfig {
                network: "signet".into(),
                broadcast_token_file: None,
            },
        ])),
        limits: Limits {
            page: wide(),
            mcp_challenge: wide(),
            mcp_token: wide(),
            mcp_mint: wide(),
            ..Limits::default()
        },
        networks: vec![
            network("regtest", node, &read),
            network("signet", node, &read),
            network("testnet4", node, &read),
        ],
    }
}

async fn start(
    node: SocketAddr,
    dir: &std::path::Path,
    edit: impl FnOnce(&mut Config),
) -> satd_site::Running {
    let mut c = config(node, dir);
    edit(&mut c);
    // A test with a small budget: a batch no larger than it.
    let rpc = c.rpc.as_mut().unwrap();
    rpc.max_batch = rpc
        .max_batch
        .min(c.limits.rpc_calls.burst as usize)
        .min(c.limits.rpc_global.burst as usize);
    c.validate().unwrap();
    satd_site::start(&c).await.unwrap()
}

/// A token for `network`, minted once the mint knows the chain.
async fn token(gw: SocketAddr, network: &str) -> String {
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
            return v["token"]
                .as_str()
                .unwrap_or_else(|| panic!("{v}"))
                .to_owned();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no challenge on {network}");
}

struct Answer {
    status: u16,
    headers: reqwest::header::HeaderMap,
    text: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_else(|e| panic!("{e}: {}", self.text))
    }
    fn reason(&self) -> String {
        self.json()["error"]["data"]["reason"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    }
    fn retry_after(&self) -> Option<u64> {
        self.headers.get("retry-after")?.to_str().ok()?.parse().ok()
    }
}

async fn post_raw(gw: SocketAddr, network: &str, token: Option<&str>, body: String) -> Answer {
    let mut r = reqwest::Client::new()
        .post(format!("http://{gw}/{network}/rpc"))
        .header("content-type", "application/json")
        // Headers no node should see.
        .header("cookie", "visitor=1")
        .header("x-forwarded-for", "203.0.113.9")
        .body(body);
    if let Some(t) = token {
        r = r.header("authorization", format!("Bearer {t}"));
    }
    let r = r.send().await.unwrap();
    Answer {
        status: r.status().as_u16(),
        headers: r.headers().clone(),
        text: r.text().await.unwrap_or_default(),
    }
}

async fn call(gw: SocketAddr, network: &str, token: &str, method: &str, params: Value) -> Answer {
    post_raw(
        gw,
        network,
        Some(token),
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string(),
    )
    .await
}

#[tokio::test]
async fn a_call_needs_a_token() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |_| {}).await;
    let good = token(gw.addr, "regtest").await;
    let one = json!({"jsonrpc": "2.0", "id": 1, "method": "getblockcount"}).to_string();

    // None.
    let a = post_raw(gw.addr, "regtest", None, one.clone()).await;
    assert_eq!(a.status, 401, "{}", a.text);
    assert_eq!(a.reason(), "no_token");
    assert!(
        a.headers["www-authenticate"]
            .to_str()
            .unwrap()
            .starts_with("Bearer")
    );
    assert!(
        a.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("/regtest/mcp")
    );
    // Not one of this site's, and one that was altered.
    for bad in [
        "nonsense".to_owned(),
        format!("{good}x"),
        READ_TOKEN.to_owned(),
    ] {
        let a = post_raw(gw.addr, "regtest", Some(&bad), one.clone()).await;
        assert_eq!(a.status, 401, "{bad}: {}", a.text);
    }
    // Basic credentials are not a token.
    let a = reqwest::Client::new()
        .post(format!("http://{}/regtest/rpc", gw.addr))
        .basic_auth("user", Some(&good))
        .body(one.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(a.status(), 401);
    // Another network's.
    let a = post_raw(gw.addr, "signet", Some(&good), one.clone()).await;
    assert_eq!(a.status, 403, "{}", a.text);
    assert_eq!(a.reason(), "other_network");
    // Expired: the chain has passed its last block.
    node.height.store(150 + 4320 + 1, Ordering::SeqCst);
    let mut expired = None;
    for _ in 0..200 {
        // A call the list refuses, so that nothing reaches the node while
        // the token is still good.
        let off = json!({"jsonrpc": "2.0", "id": 1, "method": "getpeerinfo"}).to_string();
        let a = post_raw(gw.addr, "regtest", Some(&good), off).await;
        if a.status == 401 {
            expired = Some(a);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let a = expired.expect("the token never expired");
    assert_eq!(a.reason(), "expired");
    assert!(a.json()["error"]["data"]["expiry_height"].is_u64());

    // Nothing of it reached the node.
    assert!(
        node.visitor_calls().is_empty(),
        "{:?}",
        node.visitor_calls()
    );
}

#[tokio::test]
async fn one_token_opens_both_endpoints_and_each_has_its_own_budget() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    // An MCP endpoint beside it: the stand-in answers it nothing useful,
    // which is enough to see the token taken and charged.
    let mcp_token = dir.path().join("mcp-node.token");
    std::fs::write(&mcp_token, "x").unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.mcp.as_mut().unwrap().endpoints = vec![McpEndpointConfig {
            network: "regtest".into(),
            url: format!("http://{addr}/"),
            token_file: mcp_token.clone(),
        }];
        c.limits.rpc_calls = Bucket::per_minute(1, 3);
        c.limits.mcp_requests = Bucket::per_minute(1, 2);
    })
    .await;
    let t = token(gw.addr, "regtest").await;

    // The RPC endpoint takes it, and answers from the node under the
    // gateway's read token.
    let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
    assert_eq!(a.status, 200, "{}", a.text);
    assert_eq!(a.text, r#"{"jsonrpc":"2.0","result":150,"id":1}"#);
    assert_eq!(a.headers["cache-control"], "no-store");
    // (The MCP endpoint's own tool-list request reaches the stand-in too.)
    let seen: Vec<_> = node
        .visitor_calls()
        .into_iter()
        .filter(|s| s.method == "getblockcount")
        .collect();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].authorization.as_deref(),
        Some(&*format!("Bearer {READ_TOKEN}"))
    );
    for absent in ["cookie", "x-forwarded-for"] {
        assert!(
            !seen[0].headers.contains(&absent.to_owned()),
            "{absent} reached the node"
        );
    }

    // The MCP endpoint takes the same token: it gets past the token check
    // (the stand-in is no MCP server, so the node's answer is its 401,
    // which the gateway reports as its own failure, not the token's).
    let mcp = |t: String| async move {
        reqwest::Client::new()
            .post(format!("http://{}/regtest/mcp/", gw.addr))
            .header("authorization", format!("Bearer {t}"))
            .header("content-type", "application/json")
            .body(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string())
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    assert_eq!(mcp(t.clone()).await, 502);

    // Spend the RPC budget: the MCP budget is untouched by it.
    for _ in 0..2 {
        assert_eq!(
            call(gw.addr, "regtest", &t, "getblockcount", json!([]))
                .await
                .status,
            200
        );
    }
    let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
    assert_eq!(a.status, 429, "{}", a.text);
    assert_eq!(a.reason(), "rate_limited");
    let wait = a.retry_after().expect("Retry-After");
    assert!((1..=60).contains(&wait), "{wait}");
    assert_eq!(a.json()["error"]["data"]["retry_after_secs"], wait);
    assert!(a.json()["error"]["data"]["blocks_left"].is_u64());
    // The node's 401 was the site's failure: the MCP request was given
    // back, so the token still has its two.
    assert_eq!(mcp(t.clone()).await, 502);
    // And the other way: a token over its MCP budget still has its RPC
    // calls. (A fresh token: this one is out of RPC calls.)
    let other = token(gw.addr, "regtest").await;
    let mut limited = false;
    for _ in 0..4 {
        // A body the endpoint refuses is charged and not given back.
        let status = reqwest::Client::new()
            .post(format!("http://{}/regtest/mcp/", gw.addr))
            .header("authorization", format!("Bearer {other}"))
            .body("[]")
            .send()
            .await
            .unwrap()
            .status()
            .as_u16();
        limited |= status == 429;
    }
    assert!(limited, "the MCP budget never ran out");
    assert_eq!(
        call(gw.addr, "regtest", &other, "getblockcount", json!([]))
            .await
            .status,
        200
    );
}

/// Every call is counted, each of a batch apart, under the allowlist's
/// names only: a method off it is `other`, and never appears.
#[tokio::test]
async fn calls_are_counted_by_allowlisted_method_only() {
    let (_node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.metrics = Some(satd_site::config::MetricsConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
        });
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    assert_eq!(
        call(gw.addr, "regtest", &t, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    let batch = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "getblockcount"},
        {"jsonrpc": "2.0", "id": 2, "method": "no-such-method-zq"},
        {"jsonrpc": "2.0", "id": 3, "method": "getbestblockhash"},
    ]);
    let a = post_raw(gw.addr, "regtest", Some(&t), batch.to_string()).await;
    assert_eq!(a.status, 200, "{}", a.text);
    let text = reqwest::get(format!("http://{}/metrics", gw.metrics_addr.unwrap()))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let series = |method: &str, n: u32| {
        format!(
            "satd_site_rpc_calls_total{{side=\"clearnet\",network=\"regtest\",method=\"{method}\"}} {n}\n"
        )
    };
    for (method, n) in [("getblockcount", 2), ("getbestblockhash", 1), ("other", 1)] {
        assert!(text.contains(&series(method, n)), "{method}: {text}");
    }
    assert!(
        text.contains(
            "satd_site_requests_total{side=\"clearnet\",surface=\"rpc\",class=\"2xx\"} 2\n"
        )
    );
    assert!(!text.contains("no-such-method"), "{text}");
}

#[tokio::test]
async fn a_method_off_the_list_never_reaches_the_node() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;
    for method in [
        "getpeerinfo",
        "getnetworkinfo",
        "getnodeaddresses",
        "getmemoryinfo",
        "getrpcinfo",
        "logging",
        "scantxoutset",
        "gettxoutsetinfo",
        "getblocktemplate",
        "stop",
        "setban",
        "addnode",
        "invalidateblock",
        "submitnapattestation",
        "dumpcrawlsnapshot",
        "getchaintips",
        "uptime",
        "no-such-method",
    ] {
        let a = call(gw.addr, "regtest", &t, method, json!([])).await;
        assert_eq!(a.status, 200, "{method}: {}", a.text);
        let v = a.json();
        assert_eq!(v["error"]["code"], -32601, "{method}: {v}");
        assert_eq!(v["error"]["data"]["reason"], "not_allowed");
        assert!(v.get("result").is_none());
    }
    // The heavy forms of allowed methods, named parameters, and options
    // past the ones the list takes.
    for (method, params) in [
        ("getblock", json!(["8", 2])),
        ("getrawmempool", json!([true])),
        ("getblock", json!({"blockhash": "8", "verbosity": 2})),
        ("getblockcount", json!(["extra"])),
        ("getmempoolentry", json!([["a", "b"]])),
    ] {
        let a = call(gw.addr, "regtest", &t, method, params.clone()).await;
        assert_eq!(
            a.json()["error"]["code"],
            -32602,
            "{method} {params}: {}",
            a.text
        );
    }
    assert!(
        node.visitor_calls().is_empty(),
        "{:?}",
        node.visitor_calls()
    );
}

#[tokio::test]
async fn results_and_errors_say_nothing_of_the_nodes_machine() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;

    let a = call(gw.addr, "regtest", &t, "getblockchaininfo", json!([])).await;
    let v = a.json();
    assert_eq!(v["result"]["chain"], "regtest");
    assert_eq!(v["result"]["pruned"], false);
    for gone in [
        "warnings",
        "size_on_disk",
        "automatic_pruning",
        "prune_target_size",
    ] {
        assert!(v["result"].get(gone).is_none(), "{gone}: {}", a.text);
    }
    // A number reads as the node wrote it.
    assert!(
        a.text.contains(r#""difficulty":4.656542373906925e-10"#),
        "{}",
        a.text
    );
    assert!(!a.text.contains("node-data"));

    let a = call(gw.addr, "regtest", &t, "getmempoolinfo", json!([])).await;
    assert_eq!(
        a.text,
        r#"{"jsonrpc":"2.0","result":{"loaded":true,"size":2,"mempoolminfee":0.00001000},"id":1}"#
    );
    let a = call(gw.addr, "regtest", &t, "getmempoolentry", json!(["aa"])).await;
    assert_eq!(
        a.text,
        r#"{"jsonrpc":"2.0","result":{"vsize":141,"fees":{"base":0.00000141}},"id":1}"#
    );
    // A policy rule's name is the operator's.
    let a = call(gw.addr, "regtest", &t, "testmempoolaccept", json!([["00"]])).await;
    assert_eq!(
        a.json()["result"][0]["reject-reason"],
        "txn-policy-quarantined"
    );
    assert!(!a.text.contains("operators-rule"));

    // An error about the call keeps the node's words; an internal one
    // keeps its code only.
    let a = call(gw.addr, "regtest", &t, "getblockhash", json!([7_000_000])).await;
    assert_eq!(a.status, 200);
    assert_eq!(
        a.json()["error"],
        json!({"code": -8, "message": "Block height out of range"})
    );
    let a = call(gw.addr, "regtest", &t, "getrawtransaction", json!(["aa"])).await;
    assert_eq!(a.json()["error"]["code"], -5);
    let a = call(gw.addr, "regtest", &t, "getblock", json!(["unreadable"])).await;
    let v = a.json();
    assert_eq!(v["error"]["code"], -32603);
    assert_eq!(
        v["error"]["message"],
        "The node could not answer this call."
    );
    assert!(
        !a.text.contains("node-data") && !a.text.contains("blk"),
        "{}",
        a.text
    );

    // The older shape, for a client that did not ask for 2.0.
    let a = post_raw(
        gw.addr,
        "regtest",
        Some(&t),
        json!({"id": "x", "method": "getblockcount", "params": []}).to_string(),
    )
    .await;
    assert_eq!(a.text, r#"{"result":150,"error":null,"id":"x"}"#);
    // What the node was sent is the method and its parameters, as 2.0.
    let seen = node.visitor_calls();
    assert_eq!(seen.last().unwrap().method, "getblockcount");
    assert_eq!(seen.last().unwrap().params, json!([]));
}

#[tokio::test]
async fn a_batch_is_capped_and_each_call_is_charged() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.rpc.as_mut().unwrap().max_batch = 3;
        c.limits.rpc_calls = Bucket::per_minute(1, 5);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let one = |id: u64, method: &str| json!({"jsonrpc": "2.0", "id": id, "method": method});
    let batch = |calls: Vec<Value>| Value::Array(calls).to_string();

    // Over the cap: refused whole, charged as one call.
    let four = batch((0..4).map(|i| one(i, "getblockcount")).collect());
    let a = post_raw(gw.addr, "regtest", Some(&t), four).await;
    assert_eq!(a.status, 400, "{}", a.text);
    assert_eq!(a.reason(), "batch");
    assert!(node.visitor_calls().is_empty());

    // Three: answered in order, a refused one in its place. All three are
    // charged, the refused one too; only two reach the node.
    let three = batch(vec![
        one(1, "getblockcount"),
        one(2, "getpeerinfo"),
        one(3, "getblockcount"),
    ]);
    let a = post_raw(gw.addr, "regtest", Some(&t), three.clone()).await;
    assert_eq!(a.status, 200, "{}", a.text);
    let v = a.json();
    assert_eq!(v[0], json!({"jsonrpc": "2.0", "result": 150, "id": 1}));
    assert_eq!(v[1]["error"]["code"], -32601);
    assert_eq!(v[1]["id"], 2);
    assert_eq!(v[2]["result"], 150);
    assert_eq!(node.visitor_calls().len(), 2);

    // Five calls were the budget: one for the refused batch, three for
    // this one. One is left, so a batch of two is refused whole and
    // spends nothing, and a single call still goes.
    let two = batch(vec![one(1, "getblockcount"), one(2, "getblockcount")]);
    let a = post_raw(gw.addr, "regtest", Some(&t), two).await;
    assert_eq!(a.status, 429, "{}", a.text);
    assert_eq!(a.reason(), "rate_limited");
    assert!(a.retry_after().is_some());
    assert_eq!(node.visitor_calls().len(), 2);
    assert_eq!(
        call(gw.addr, "regtest", &t, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    assert_eq!(
        call(gw.addr, "regtest", &t, "getblockcount", json!([]))
            .await
            .status,
        429
    );

    // Not JSON, and not a call: refused, and charged like any request.
    let fresh = token(gw.addr, "regtest").await;
    for body in ["", "{", "5", "[]"] {
        let a = post_raw(gw.addr, "regtest", Some(&fresh), body.into()).await;
        assert_eq!(a.status, 400, "{body:?}: {}", a.text);
        assert_eq!(a.reason(), "malformed");
    }
    assert_eq!(
        call(gw.addr, "regtest", &fresh, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    assert_eq!(
        call(gw.addr, "regtest", &fresh, "getblockcount", json!([]))
            .await
            .status,
        429
    );
}

#[tokio::test]
async fn requests_and_answers_are_capped_in_size() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        let rpc = c.rpc.as_mut().unwrap();
        rpc.max_request_bytes = 2048;
        rpc.max_answer_bytes = 4096;
    })
    .await;
    let t = token(gw.addr, "regtest").await;

    let a = call(
        gw.addr,
        "regtest",
        &t,
        "decodescript",
        json!(["0".repeat(4000)]),
    )
    .await;
    assert_eq!(a.status, 413, "{}", a.text);
    assert_eq!(a.reason(), "too_large");
    assert!(node.visitor_calls().is_empty());

    // An answer under the cap passes; one over it is an error in its
    // place, and nothing of it is sent.
    let a = call(gw.addr, "regtest", &t, "getblock", json!(["4000", 0])).await;
    assert_eq!(a.json()["result"].as_str().unwrap().len(), 4000);
    let a = call(gw.addr, "regtest", &t, "getblock", json!(["5000", 0])).await;
    assert_eq!(a.status, 200);
    assert_eq!(a.reason(), "too_large");
    assert!(a.text.len() < 1000);
    let a = call(gw.addr, "regtest", &t, "getblock", json!(["200000", 0])).await;
    assert_eq!(a.reason(), "too_large");
    // A batch's answers share the cap: the second does not fit beside the
    // first.
    let two = json!([
        {"jsonrpc": "2.0", "id": 1, "method": "getblock", "params": ["3000", 0]},
        {"jsonrpc": "2.0", "id": 2, "method": "getblock", "params": ["3000", 0]},
    ])
    .to_string();
    let a = post_raw(gw.addr, "regtest", Some(&t), two).await;
    let v = a.json();
    assert_eq!(v[0]["result"].as_str().unwrap().len(), 3000);
    assert_eq!(v[1]["error"]["data"]["reason"], "too_large");
}

#[tokio::test]
async fn everyones_bucket_refuses_every_token_and_costs_the_token_nothing() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.limits.rpc_global = Bucket::per_minute(1, 2);
        c.limits.rpc_calls = Bucket::per_minute(1, 3);
    })
    .await;
    let a = token(gw.addr, "regtest").await;
    let b = token(gw.addr, "regtest").await;
    assert_eq!(
        call(gw.addr, "regtest", &a, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    assert_eq!(
        call(gw.addr, "regtest", &b, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    for t in [&a, &b] {
        let r = call(gw.addr, "regtest", t, "getblockcount", json!([])).await;
        assert_eq!(r.status, 429, "{}", r.text);
        assert_eq!(r.reason(), "busy");
        assert!(r.retry_after().is_some());
    }
    assert_eq!(node.visitor_calls().len(), 2);
    // A call the list refuses asks nothing of the node, so everyone's
    // bucket does not refuse it; it is charged to the token all the same.
    // Token `a` has spent one call (the refused ones were given back).
    for _ in 0..2 {
        let r = call(gw.addr, "regtest", &a, "getpeerinfo", json!([])).await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    assert_eq!(
        call(gw.addr, "regtest", &a, "getpeerinfo", json!([]))
            .await
            .status,
        429
    );
    // The bucket is the network's own: signet's is full. A broadcast where
    // the site does not broadcast is answered here and takes nothing of it.
    let s = token(gw.addr, "signet").await;
    for _ in 0..2 {
        let r = call(gw.addr, "signet", &s, "sendrawtransaction", json!(["0200"])).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.reason(), "no_broadcast");
    }
    assert_eq!(
        call(gw.addr, "signet", &s, "getblockcount", json!([]))
            .await
            .status,
        200
    );
}

/// A token the full table has no room for is refused at the cost of its
/// client's page bucket, like the other refusals no token pays for.
#[tokio::test]
async fn a_full_table_refuses_a_new_token_at_its_clients_cost() {
    let (_node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.limits.max_clients = 1;
        c.limits.page = Bucket::per_minute(300, 300);
    })
    .await;
    let a = token(gw.addr, "regtest").await;
    let b = token(gw.addr, "regtest").await;
    let r = call(gw.addr, "regtest", &a, "getblockcount", json!([])).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let r = call(gw.addr, "regtest", &b, "getblockcount", json!([])).await;
    assert_eq!((r.status, r.reason().as_str()), (503, "busy"), "{}", r.text);
    // Each refusal is taken from the client's page bucket, until it is empty.
    let mut refused = 1;
    let limited = loop {
        let r = call(gw.addr, "regtest", &b, "getblockcount", json!([])).await;
        if r.status != 503 {
            break r;
        }
        refused += 1;
        assert!(refused <= 300, "refusals of a full table cost nothing");
    };
    assert_eq!(limited.status, 429, "{}", limited.text);
    // The token with a place is served all the same.
    let r = call(gw.addr, "regtest", &a, "getblockcount", json!([])).await;
    assert_eq!(r.status, 200, "{}", r.text);
}

/// `null` is an answer (`gettxout` of a spent coin): passed on as one and
/// charged like any other, not taken for a node that did not answer.
#[tokio::test]
async fn a_null_result_is_a_result_and_is_charged() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.limits.rpc_calls = Bucket::per_hour(1, 2);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    let txid = "00".repeat(32);
    for _ in 0..2 {
        let a = call(gw.addr, "regtest", &t, "gettxout", json!([txid, 0])).await;
        assert_eq!(a.status, 200, "{}", a.text);
        let v = a.json();
        assert!(v.get("error").is_none(), "{}", a.text);
        assert!(v.as_object().unwrap().contains_key("result") && v["result"].is_null());
    }
    let a = call(gw.addr, "regtest", &t, "gettxout", json!([txid, 0])).await;
    assert_eq!((a.status, a.reason().as_str()), (429, "rate_limited"));
    assert_eq!(node.visitor_calls().len(), 2);
}

/// The node's own limit, and a node that is not there, are the site's
/// failure: the call is answered with an error and given back.
#[tokio::test]
async fn a_call_the_node_fails_is_not_charged() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    // Everyone's bucket gets the call back too: a node that is failing
    // does not become `busy` for every token.
    let gw = start(addr, dir.path(), |c| {
        c.limits.rpc_calls = Bucket::per_hour(1, 2);
        c.limits.rpc_global = Bucket::per_hour(1, 2);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    node.limited.store(true, Ordering::SeqCst);
    for _ in 0..5 {
        let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
        assert_eq!(a.status, 200, "{}", a.text);
        assert_eq!(a.reason(), "busy");
        assert_eq!(a.json()["error"]["code"], -32001);
    }
    node.limited.store(false, Ordering::SeqCst);
    for _ in 0..2 {
        let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
        assert_eq!(a.json()["result"], 150, "{}", a.text);
    }
    assert_eq!(
        call(gw.addr, "regtest", &t, "getblockcount", json!([]))
            .await
            .status,
        429
    );
}

#[tokio::test]
async fn a_token_that_keeps_going_over_is_dropped_for_both_endpoints() {
    let (_node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let mcp_token = dir.path().join("mcp-node.token");
    std::fs::write(&mcp_token, "x").unwrap();
    let gw = start(addr, dir.path(), |c| {
        let mcp = c.mcp.as_mut().unwrap();
        mcp.drop_after = 3;
        mcp.endpoints = vec![McpEndpointConfig {
            network: "regtest".into(),
            url: format!("http://{addr}/"),
            token_file: mcp_token.clone(),
        }];
        c.limits.rpc_calls = Bucket::per_hour(1, 1);
    })
    .await;
    let t = token(gw.addr, "regtest").await;
    assert_eq!(
        call(gw.addr, "regtest", &t, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    // Three strikes are allowed; the fourth drops it.
    for _ in 0..3 {
        let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
        assert_eq!((a.status, a.reason().as_str()), (429, "rate_limited"));
    }
    let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
    assert_eq!(
        (a.status, a.reason().as_str()),
        (403, "dropped"),
        "{}",
        a.text
    );
    let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
    assert_eq!(a.status, 403);
    // The MCP endpoint refuses it too.
    let r = reqwest::Client::new()
        .post(format!("http://{}/regtest/mcp/", gw.addr))
        .header("authorization", format!("Bearer {t}"))
        .body(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"]["data"]["reason"], "dropped");
    // Another token is not touched.
    let other = token(gw.addr, "regtest").await;
    assert_eq!(
        call(gw.addr, "regtest", &other, "getblockcount", json!([]))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn a_broadcast_needs_its_own_token_and_has_its_own_limits() {
    let (node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| {
        c.limits.rpc_broadcast = Bucket::per_hour(1, 2);
        c.limits.rpc_broadcast_global = Bucket::per_hour(1, 3);
    })
    .await;

    // Signet has no broadcast token: refused, clearly, before the node.
    let s = token(gw.addr, "signet").await;
    let a = call(gw.addr, "signet", &s, "sendrawtransaction", json!(["00"])).await;
    assert_eq!(a.status, 200, "{}", a.text);
    assert_eq!(a.reason(), "no_broadcast");
    assert!(
        a.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("does not broadcast")
    );
    assert!(node.visitor_calls().is_empty());
    // And the site says so.
    let info: Value = reqwest::get(format!("http://{}/api/v1/signet/rpc", gw.addr))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["offered"], true);
    assert_eq!(info["broadcast"], false);
    assert_eq!(info["path"], "/signet/rpc");
    let methods = info["methods"].as_array().unwrap();
    assert!(methods.contains(&json!("getblock")));
    assert!(!methods.contains(&json!("sendrawtransaction")));
    let info: Value = reqwest::get(format!("http://{}/api/v1/regtest/rpc", gw.addr))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["broadcast"], true);
    assert!(
        info["methods"]
            .as_array()
            .unwrap()
            .contains(&json!("sendrawtransaction"))
    );
    assert_eq!(info["max_batch"], 10);
    // A network served without the endpoint: not offered, and a call is a 404.
    let info: Value = reqwest::get(format!("http://{}/api/v1/testnet4/rpc", gw.addr))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["offered"], false);
    let t4 = token(gw.addr, "testnet4").await;
    let a = call(gw.addr, "testnet4", &t4, "getblockcount", json!([])).await;
    assert_eq!((a.status, a.reason().as_str()), (404, "not_offered"));

    // Regtest broadcasts, under the broadcast token and no other.
    let t = token(gw.addr, "regtest").await;
    let a = call(gw.addr, "regtest", &t, "sendrawtransaction", json!(["00"])).await;
    assert_eq!(a.json()["result"], TXID, "{}", a.text);
    let seen = node.visitor_calls();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].authorization.as_deref(),
        Some(&*format!("Bearer {BROADCAST_TOKEN}"))
    );
    assert_eq!(seen[0].params, json!(["00"]));
    // A transaction over the largest standard one, and an option beside
    // it: refused before the node.
    let a = call(
        gw.addr,
        "regtest",
        &t,
        "sendrawtransaction",
        json!(["0".repeat(800_002)]),
    )
    .await;
    assert_eq!(
        a.json()["error"]["code"],
        -32602,
        "{}",
        &a.text[..200.min(a.text.len())]
    );
    let a = call(
        gw.addr,
        "regtest",
        &t,
        "sendrawtransaction",
        json!(["00", true]),
    )
    .await;
    assert_eq!(a.json()["error"]["code"], -32602);
    assert_eq!(node.visitor_calls().len(), 1);

    // The token's own two, then 429; reads still go.
    assert_eq!(
        call(gw.addr, "regtest", &t, "sendrawtransaction", json!(["00"]))
            .await
            .status,
        200
    );
    let a = call(gw.addr, "regtest", &t, "sendrawtransaction", json!(["00"])).await;
    assert_eq!(
        (a.status, a.reason().as_str()),
        (429, "rate_limited"),
        "{}",
        a.text
    );
    assert!(a.retry_after().is_some());
    assert!(
        a.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("broadcast")
    );
    assert_eq!(
        call(gw.addr, "regtest", &t, "getblockcount", json!([]))
            .await
            .status,
        200
    );
    // Everyone's three: another token gets one more, then is refused.
    let u = token(gw.addr, "regtest").await;
    assert_eq!(
        call(gw.addr, "regtest", &u, "sendrawtransaction", json!(["00"]))
            .await
            .status,
        200
    );
    let a = call(gw.addr, "regtest", &u, "sendrawtransaction", json!(["00"])).await;
    assert_eq!((a.status, a.reason().as_str()), (429, "busy"), "{}", a.text);
    assert_eq!(
        node.visitor_calls()
            .iter()
            .filter(|s| s.method == "sendrawtransaction")
            .count(),
        3
    );
}

#[tokio::test]
async fn only_a_post_is_served() {
    let (_node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |_| {}).await;
    let r = reqwest::get(format!("http://{}/regtest/rpc", gw.addr))
        .await
        .unwrap();
    assert_eq!(r.status(), 405);
    assert_eq!(r.headers()["allow"], "POST");
    // With a trailing slash too; and a path beside it is not the endpoint.
    let t = token(gw.addr, "regtest").await;
    let r = reqwest::Client::new()
        .post(format!("http://{}/regtest/rpc/", gw.addr))
        .header("authorization", format!("Bearer {t}"))
        .body(json!({"jsonrpc": "2.0", "id": 1, "method": "getblockcount"}).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = reqwest::Client::new()
        .post(format!("http://{}/regtest/rpc/x", gw.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

/// The built pages say where the endpoint is served and where it is not,
/// with script off: the gateway fills the markers. Needs the built
/// frontend (`SATD_SITE_WEB_BUILD`).
#[tokio::test]
async fn the_pages_show_the_endpoint_only_where_it_is_served() {
    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run this test");
        return;
    };
    let (_node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |c| c.static_dir = Some(build.into())).await;
    let page = |path: &'static str| async move {
        let mut text = String::new();
        // The page is filled once the node has answered.
        for _ in 0..200 {
            text = reqwest::get(format!("http://{}{path}", gw.addr))
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            if text.contains(r#"data-fresh="live""#) || !path.ends_with("regtest") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!text.contains("__SATD_"), "{path}: a marker is unfilled");
        text
    };
    // Regtest serves it and broadcasts; signet serves it; testnet4 does not.
    let home = page("/regtest").await;
    assert!(home.contains(r#"data-rpc="yes""#), "{home}");
    assert!(home.contains("/regtest/rpc"));
    assert!(home.contains("Your code"));
    let home = page("/testnet4").await;
    assert!(home.contains(r#"data-rpc="no""#));
    let api = page("/regtest/api").await;
    assert!(api.contains(r#"data-rpc="yes""#) && api.contains(r#"data-broadcast="yes""#));
    assert!(
        api.contains("getblockheader, getblock, "),
        "the method list is not on the page"
    );
    assert!(api.contains("sendrawtransaction</code>"));
    assert!(api.contains("60 a minute, 60 at once"));
    let api = page("/signet/api").await;
    assert!(api.contains(r#"data-rpc="yes""#) && api.contains(r#"data-broadcast="no""#));
    assert!(!api.contains("testmempoolaccept, sendrawtransaction"));
    let api = page("/testnet4/api").await;
    assert!(api.contains(r#"data-rpc="no""#));
    let mcp = page("/regtest/mcp").await;
    assert!(mcp.contains(r#"data-rpc="yes""#) && mcp.contains("The same token opens JSON-RPC"));
    assert!(page("/testnet4/mcp").await.contains(r#"data-rpc="no""#));
}

/// What a tracing subscriber writes, for a test to read.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Calls that are answered, refused and failed leave nothing in the log
/// at any level: no token, method, parameter, result or client address.
#[tokio::test(flavor = "current_thread")]
async fn nothing_of_a_call_is_logged() {
    let log = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(log.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (_node, addr) = stand_in().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = start(addr, dir.path(), |_| {}).await;
    let t = token(gw.addr, "regtest").await;
    const MARK: &str = "c0ffee5ecret";
    call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
    call(gw.addr, "regtest", &t, "getmempoolentry", json!([MARK])).await;
    call(gw.addr, "regtest", &t, "sendrawtransaction", json!([MARK])).await;
    call(gw.addr, "regtest", &t, "getblock", json!(["unreadable"])).await;
    call(gw.addr, "regtest", &t, "getpeerinfo", json!([MARK])).await;
    post_raw(gw.addr, "regtest", Some("not-a-token-5ecret"), MARK.into()).await;
    post_raw(gw.addr, "regtest", None, MARK.into()).await;

    drop(_guard);
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for absent in [
        t.as_str(),
        MARK,
        "5ecret",
        TXID,
        "getmempoolentry",
        "sendrawtransaction",
        "getpeerinfo",
        "unreadable",
        "node-data",
        "203.0.113.9",
        READ_TOKEN,
        BROADCAST_TOKEN,
    ] {
        assert!(!log.contains(absent), "{absent} logged:\n{log}");
    }
}

/// Through a real regtest satd: the endpoint answers the list's methods
/// under a token that reads and nothing more, refuses what is off the
/// list, strips what describes the node, and broadcasts only under the
/// broadcast token.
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
    let (rpc_port, p2p_port) = (free(), free());
    let sha = |token: &str| {
        use sha2::Digest as _;
        sha2::Sha256::digest(token.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let read_token = "0123456789abcdef0123456789abcdef";
    let submit_token = "fedcba9876543210fedcba9876543210";
    let authfile = dir.path().join("auth.toml");
    std::fs::write(
        &authfile,
        format!(
            "version = 1\n[[token]]\nid = \"site-read\"\nhash = \"sha256:{}\"\n\
             capabilities = [\"rpc:read\"]\nrate_limit = \"50/s\"\n\
             [[token]]\nid = \"site-submit\"\nhash = \"sha256:{}\"\n\
             capabilities = [\"rpc:submit\"]\nrate_limit = \"5/s\"\n",
            sha(read_token),
            sha(submit_token)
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
        .arg("--esplora=0")
        .arg("--rpcauthbearer")
        .arg(format!("--authfile={}", authfile.display()))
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
    let mut r = Value::Null;
    for _ in 0..600 {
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
    let tip = r["result"][9].as_str().unwrap().to_owned();

    let key_file = dir.path().join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let read = dir.path().join("read.token");
    std::fs::write(&read, read_token).unwrap();
    let submit = dir.path().join("submit.token");
    std::fs::write(&submit, submit_token).unwrap();
    let mut mcp = McpConfig::new(key_file);
    mcp.memory_kib = 64;
    mcp.difficulty = 4;
    let mut net = network("regtest", "127.0.0.1:1".parse().unwrap(), &read);
    net.rpc_url = rpc;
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
        rpc: Some(rpc_config(vec![RpcEndpointConfig {
            network: "regtest".into(),
            broadcast_token_file: Some(submit),
        }])),
        limits: Limits {
            page: wide(),
            mcp_challenge: wide(),
            mcp_token: wide(),
            ..Limits::default()
        },
        networks: vec![net],
    };
    config.validate().unwrap();
    let gw = satd_site::start(&config).await.unwrap();
    let t = token(gw.addr, "regtest").await;

    let a = call(gw.addr, "regtest", &t, "getblockcount", json!([])).await;
    assert_eq!(a.json()["result"], 10, "{}", a.text);
    let a = call(gw.addr, "regtest", &t, "getbestblockhash", json!([])).await;
    assert_eq!(a.json()["result"], tip.as_str());
    let a = call(gw.addr, "regtest", &t, "getblockchaininfo", json!([])).await;
    let info = a.json();
    assert_eq!(info["result"]["chain"], "regtest", "{}", a.text);
    assert_eq!(info["result"]["blocks"], 10);
    for gone in ["warnings", "size_on_disk"] {
        assert!(info["result"].get(gone).is_none(), "{gone}: {}", a.text);
    }
    assert!(!a.text.contains(&*datadir.to_string_lossy()));
    let a = call(gw.addr, "regtest", &t, "getblock", json!([tip, 1])).await;
    assert_eq!(a.json()["result"]["height"], 10, "{}", a.text);
    assert!(a.json()["result"]["tx"][0].is_string());
    let a = call(gw.addr, "regtest", &t, "getmempoolinfo", json!([])).await;
    assert_eq!(a.json()["result"]["size"], 0, "{}", a.text);
    assert!(a.json()["result"].get("unbroadcastcount").is_none());
    let a = call(gw.addr, "regtest", &t, "getrawmempool", json!([])).await;
    assert_eq!(a.json()["result"], json!([]));
    let a = call(
        gw.addr,
        "regtest",
        &t,
        "validateaddress",
        json!(["bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080"]),
    )
    .await;
    assert_eq!(a.json()["result"]["isvalid"], true, "{}", a.text);
    // The node's own words for the caller's mistake.
    let a = call(gw.addr, "regtest", &t, "getblockhash", json!([99])).await;
    assert_eq!(a.json()["error"]["code"], -8, "{}", a.text);
    assert_eq!(a.json()["error"]["message"], "Block height out of range");
    // Off the list: the node would answer its read token, the endpoint
    // does not ask.
    for method in ["getpeerinfo", "getnetworkinfo", "getconfig", "stop"] {
        let a = call(gw.addr, "regtest", &t, method, json!([])).await;
        assert_eq!(a.json()["error"]["code"], -32601, "{method}: {}", a.text);
    }
    // A broadcast reaches the node under the submit token: hex that is no
    // transaction is the node's own refusal, not a capability error.
    let a = call(gw.addr, "regtest", &t, "sendrawtransaction", json!(["00"])).await;
    assert_eq!(a.json()["error"]["code"], -22, "{}", a.text);
    // A batch.
    let a = post_raw(
        gw.addr,
        "regtest",
        Some(&t),
        json!([
            {"jsonrpc": "2.0", "id": "a", "method": "getblockcount"},
            {"jsonrpc": "2.0", "id": "b", "method": "getdifficulty"},
        ])
        .to_string(),
    )
    .await;
    let v = a.json();
    assert_eq!(v[0], json!({"jsonrpc": "2.0", "result": 10, "id": "a"}));
    assert!(v[1]["result"].is_number(), "{}", a.text);
}
