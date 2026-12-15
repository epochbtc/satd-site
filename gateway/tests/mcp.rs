//! The MCP token mint against a stand-in node whose chain can grow and
//! reorganise.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use satd_site::config::{Bucket, Config, Limits, McpConfig, NetworkConfig};
use satd_site::mcp::{Key, Mint, TOKEN_BLOCKS, TokenRefusal};
use satd_site_pow::{Signed, Solver, Work};
use serde_json::{Value, json};

/// A chain of `height` blocks. Block `h` is `fork` for heights at or above
/// `fork_from` and 0 below, then the height: a reorg is a new `fork` from
/// some height.
struct FakeNode {
    /// Answers 503 to everything while set.
    down: AtomicBool,
    height: AtomicU64,
    fork_from: AtomicU64,
    fork: AtomicU8,
    /// When non-zero, every this many `getblockhash` calls one is refused
    /// with 429, as a node's rate limit or full work queue does.
    limit_every: AtomicU64,
    hash_calls: AtomicU64,
}

impl FakeNode {
    fn hash(&self, h: u64) -> String {
        let fork = if h >= self.fork_from.load(Ordering::SeqCst) {
            self.fork.load(Ordering::SeqCst)
        } else {
            0
        };
        format!("{fork:02x}{}{h:016x}", "00".repeat(23))
    }
}

async fn rpc(State(node): State<Arc<FakeNode>>, Json(body): Json<Value>) -> Response {
    if node.down.load(Ordering::SeqCst) {
        return (axum::http::StatusCode::SERVICE_UNAVAILABLE, "down").into_response();
    }
    let height = node.height.load(Ordering::SeqCst);
    let result = match body["method"].as_str().unwrap_or("") {
        "getblockchaininfo" => json!({
            "chain": "regtest", "blocks": height, "headers": height,
            "bestblockhash": node.hash(height), "initialblockdownload": false}),
        "getnetworkinfo" => json!({
            "subversion": "/satd:0.8.0/", "protocolversion": 70016,
            "connections": 1, "connections_in": 0, "connections_out": 1}),
        "uptime" => json!(1),
        "getblockhash" => {
            let every = node.limit_every.load(Ordering::SeqCst);
            let n = node.hash_calls.fetch_add(1, Ordering::SeqCst) + 1;
            if every != 0 && n % every == 0 {
                // As satd's work-queue shed answers: a JSON-RPC error body.
                return (
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({"result": null, "id": null, "error":
                        {"code": -32603, "message": "Server busy: RPC work queue full"}})),
                )
                    .into_response();
            }
            let h = body["params"][0].as_u64().unwrap();
            if h > height {
                return Json(json!({"result": null, "id": 0,
                    "error": {"code": -8, "message": "Block height out of range"}}))
                .into_response();
            }
            json!(node.hash(h))
        }
        _ => {
            return Json(json!({"result": null, "id": 0,
                "error": {"code": -32601, "message": "Method not found"}}))
            .into_response();
        }
    };
    Json(json!({"result": result, "error": null, "id": 0})).into_response()
}

async fn fake_node() -> (Arc<FakeNode>, SocketAddr) {
    let node = Arc::new(FakeNode {
        down: AtomicBool::new(false),
        height: AtomicU64::new(150),
        fork_from: AtomicU64::new(u64::MAX),
        fork: AtomicU8::new(0),
        limit_every: AtomicU64::new(0),
        hash_calls: AtomicU64::new(0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/", post(rpc)).with_state(node.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (node, addr)
}

const KEY: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";

/// Tiny work, so a test solves in milliseconds.
const WORK: Work = Work {
    memory_kib: 64,
    iterations: 1,
    difficulty: 4,
};

fn network(name: &str, node: SocketAddr) -> NetworkConfig {
    NetworkConfig {
        name: name.into(),
        rpc_url: format!("http://{node}/"),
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

fn config(node: SocketAddr, dir: &std::path::Path) -> Config {
    let key_file = dir.join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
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
        mcp: Some(McpConfig {
            key_file,
            memory_kib: WORK.memory_kib,
            iterations: WORK.iterations,
            difficulty: WORK.difficulty,
            verifiers: 2,
            ..McpConfig::new(Default::default())
        }),
        rpc: None,
        limits: Limits {
            page: Bucket::per_minute(6000, 1000),
            mcp_challenge: Bucket::per_minute(6000, 1000),
            mcp_token: Bucket::per_minute(6000, 1000),
            mcp_mint: Bucket::per_minute(6000, 1000),
            ..Limits::default()
        },
        networks: vec![network("regtest", node), network("signet", node)],
    }
}

async fn get(addr: SocketAddr, path: &str) -> (u16, Value) {
    let response = reqwest::get(format!("http://{addr}{path}")).await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn post_json(addr: SocketAddr, path: &str, body: &Value) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("http://{addr}{path}"))
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// A challenge once the mint knows the chain at `height`.
async fn challenge_at(addr: SocketAddr, network: &str, height: u64) -> Value {
    for _ in 0..400 {
        let (status, v) = get(addr, &format!("/api/v1/{network}/mcp/challenge")).await;
        if status == 200 && v["height"] == height {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no challenge at {height} on {network}");
}

fn solve(challenge: &str) -> u64 {
    let signed = Signed::decode(challenge).unwrap();
    Solver::new(&signed).unwrap().search(0, 100_000, 1).unwrap()
}

/// A counter that does not solve.
fn miss(challenge: &str) -> u64 {
    let signed = Signed::decode(challenge).unwrap();
    let mut solver = Solver::new(&signed).unwrap();
    (0..).find(|&c| !solver.solves(c)).unwrap()
}

async fn mint(addr: SocketAddr, network: &str, challenge: &str, counter: u64) -> (u16, Value) {
    post_json(
        addr,
        &format!("/api/v1/{network}/mcp/token"),
        &json!({"challenge": challenge, "counter": counter}),
    )
    .await
}

#[tokio::test]
async fn a_solved_challenge_mints_a_token_once() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();

    let c = challenge_at(gw.addr, "regtest", 150).await;
    assert_eq!(c["network"], "regtest");
    assert_eq!(c["algorithm"], "argon2id");
    assert_eq!(c["memory_kib"], 64);
    assert_eq!(c["difficulty"], 4);
    assert_eq!(c["valid_through_height"], 150 + 144);
    assert_eq!(c["token_blocks"], 4320);
    let text = c["challenge"].as_str().unwrap();
    let signed = Signed::decode(text).unwrap();
    assert_eq!(signed.challenge.height, 150);
    assert_eq!(signed.challenge.work, WORK);

    // A counter that does not do the work is refused, and spends nothing.
    let (status, v) = mint(gw.addr, "regtest", text, miss(text)).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (422, Some("no_work")),
        "{v}"
    );

    let (status, v) = mint(gw.addr, "regtest", text, solve(text)).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["network"], "regtest");
    assert_eq!(v["issued_height"], 150);
    assert_eq!(v["expiry_height"], 150 + TOKEN_BLOCKS);
    assert_eq!(v["blocks_left"], TOKEN_BLOCKS);
    assert_eq!(v["difficulty"], 4);
    let token = v["token"].as_str().unwrap();

    // The verification phase 4b's endpoint calls.
    let mcp = gw.state.mcp.as_ref().unwrap();
    assert_eq!(mcp.tip_height("regtest"), Some(150));
    let info = mcp.verify_token("regtest", token, 160).unwrap();
    assert_eq!(info.expiry_height, 150 + TOKEN_BLOCKS);
    assert_eq!(info.blocks_left, TOKEN_BLOCKS - 10);

    // The same solution again: the nonce is spent.
    let (status, v) = mint(gw.addr, "regtest", text, solve(text)).await;
    assert_eq!((status, v["reason"].as_str()), (409, Some("spent")), "{v}");
}

#[tokio::test]
async fn a_spent_nonce_stays_spent_across_a_restart() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let config = config(node_addr, dir.path());
    let gw = satd_site::start(&config).await.unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let text = c["challenge"].as_str().unwrap().to_owned();
    assert_eq!(mint(gw.addr, "regtest", &text, solve(&text)).await.0, 200);
    gw.server.abort();

    let gw = satd_site::start(&config).await.unwrap();
    challenge_at(gw.addr, "regtest", 150).await;
    let (status, v) = mint(gw.addr, "regtest", &text, solve(&text)).await;
    assert_eq!((status, v["reason"].as_str()), (409, Some("spent")), "{v}");
}

#[tokio::test]
async fn a_challenge_under_another_key_is_refused() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let signed = Signed::decode(c["challenge"].as_str().unwrap()).unwrap();

    // The same tip and work, made under another key.
    let other = Mint::new(Key::from_hex(&"77".repeat(32)).unwrap(), WORK);
    let forged = other.challenge("regtest", 150, signed.challenge.block_hash);
    let (status, v) = mint(gw.addr, "regtest", &forged, solve(&forged)).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (403, Some("unknown_challenge")),
        "{v}"
    );

    // Not a challenge at all, and not JSON.
    let (status, v) = mint(gw.addr, "regtest", "xyz", 0).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (400, Some("malformed")),
        "{v}"
    );
    let (status, v) = post_json(gw.addr, "/api/v1/regtest/mcp/token", &json!({"c": 1})).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (400, Some("malformed")),
        "{v}"
    );
}

#[tokio::test]
async fn a_challenge_more_than_144_blocks_below_the_tip_is_stale() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let text = c["challenge"].as_str().unwrap().to_owned();

    // 144 below: still good (checked by its twin, which it then spends).
    let twin = challenge_at(gw.addr, "regtest", 150).await;
    let twin = twin["challenge"].as_str().unwrap().to_owned();
    node.height.store(150 + 144, Ordering::SeqCst);
    challenge_at(gw.addr, "regtest", 294).await;
    assert_eq!(mint(gw.addr, "regtest", &twin, solve(&twin)).await.0, 200);

    node.height.store(150 + 145, Ordering::SeqCst);
    challenge_at(gw.addr, "regtest", 295).await;
    let (status, v) = mint(gw.addr, "regtest", &text, solve(&text)).await;
    assert_eq!((status, v["reason"].as_str()), (410, Some("stale")), "{v}");
    let message = v["error"].as_str().unwrap();
    assert!(
        message.contains("145 blocks below the tip 295"),
        "{message}"
    );

    // A token's expiry counts from its challenge's height, not the mint's.
    let fresh = challenge_at(gw.addr, "regtest", 295).await;
    let fresh = fresh["challenge"].as_str().unwrap();
    let (status, v) = mint(gw.addr, "regtest", fresh, solve(fresh)).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["expiry_height"], 295 + TOKEN_BLOCKS);
}

#[tokio::test]
async fn a_challenge_whose_block_was_reorganised_away_is_refused() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let kept = challenge_at(gw.addr, "regtest", 150).await;
    let kept = kept["challenge"].as_str().unwrap().to_owned();
    node.height.store(151, Ordering::SeqCst);
    let replaced = challenge_at(gw.addr, "regtest", 151).await;
    let replaced = replaced["challenge"].as_str().unwrap().to_owned();

    // Blocks 151 and up are replaced, and the chain grows past them.
    node.fork.store(9, Ordering::SeqCst);
    node.fork_from.store(151, Ordering::SeqCst);
    node.height.store(152, Ordering::SeqCst);
    challenge_at(gw.addr, "regtest", 152).await;

    let (status, v) = mint(gw.addr, "regtest", &replaced, solve(&replaced)).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (409, Some("not_best_chain")),
        "{v}"
    );
    // A challenge from below the fork is still good.
    let (status, v) = mint(gw.addr, "regtest", &kept, solve(&kept)).await;
    assert_eq!(status, 200, "{v}");

    // A reorg to a shorter chain: a challenge above the new tip is refused.
    let top = challenge_at(gw.addr, "regtest", 152).await;
    let top = top["challenge"].as_str().unwrap().to_owned();
    node.fork.store(10, Ordering::SeqCst);
    node.fork_from.store(151, Ordering::SeqCst);
    node.height.store(151, Ordering::SeqCst);
    let c = challenge_at(gw.addr, "regtest", 151).await;
    let (status, v) = mint(gw.addr, "regtest", &top, solve(&top)).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (409, Some("not_best_chain")),
        "{v}"
    );
    // The new chain's own challenge is fine.
    let text = c["challenge"].as_str().unwrap();
    assert_eq!(mint(gw.addr, "regtest", text, solve(text)).await.0, 200);
}

#[tokio::test]
async fn tokens_and_challenges_are_for_their_own_network_only() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let text = c["challenge"].as_str().unwrap();
    challenge_at(gw.addr, "signet", 150).await;

    // A regtest challenge sent to signet's mint.
    let (status, v) = mint(gw.addr, "signet", text, solve(text)).await;
    assert_eq!(
        (status, v["reason"].as_str()),
        (400, Some("other_network")),
        "{v}"
    );
    // ... did not spend it on regtest.
    let (status, v) = mint(gw.addr, "regtest", text, solve(text)).await;
    assert_eq!(status, 200, "{v}");
    let token = v["token"].as_str().unwrap();

    let mcp = gw.state.mcp.as_ref().unwrap();
    let refused = mcp.verify_token("signet", token, 150).unwrap_err();
    assert_eq!(refused.reason(), "other_network");
    assert!(refused.to_string().contains("for regtest, not signet"));
    assert!(mcp.verify_token("regtest", token, 150).is_ok());
}

#[tokio::test]
async fn an_expired_token_is_refused_with_its_expiry_height() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let text = c["challenge"].as_str().unwrap();
    let (_, v) = mint(gw.addr, "regtest", text, solve(text)).await;
    let token = v["token"].as_str().unwrap();
    let mcp = gw.state.mcp.as_ref().unwrap();
    let expiry = 150 + TOKEN_BLOCKS;
    assert_eq!(
        mcp.verify_token("regtest", token, expiry)
            .unwrap()
            .blocks_left,
        0
    );
    let refused = mcp.verify_token("regtest", token, expiry + 1).unwrap_err();
    assert_eq!(
        refused,
        TokenRefusal::Expired {
            network: "regtest".into(),
            expiry_height: expiry,
            tip_height: expiry + 1
        }
    );
    assert!(
        refused
            .to_string()
            .contains(&format!("expired at block {expiry}"))
    );
    // A token from a gateway whose key has since been rotated.
    let rotated = Mint::new(Key::from_hex(&"99".repeat(32)).unwrap(), WORK);
    assert_eq!(
        rotated.verify_token("regtest", token, 150),
        Err(TokenRefusal::Unknown)
    );
}

#[tokio::test]
async fn both_endpoints_are_limited_per_client_and_for_everyone() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(node_addr, dir.path());
    config.limits.mcp_challenge = Bucket::per_minute(1, 2);
    config.limits.mcp_token = Bucket::per_minute(1, 1);
    let gw = satd_site::start(&config).await.unwrap();
    let mcp = gw.state.mcp.as_ref().unwrap();
    while mcp.tip_height("regtest").is_none() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (status, c) = get(gw.addr, "/api/v1/regtest/mcp/challenge").await;
    assert_eq!(status, 200);
    let (status, _) = get(gw.addr, "/api/v1/regtest/mcp/challenge").await;
    assert_eq!(status, 200);
    let response = reqwest::get(format!("http://{}/api/v1/regtest/mcp/challenge", gw.addr))
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 429);
    assert!(response.headers().contains_key("retry-after"));

    let text = c["challenge"].as_str().unwrap();
    assert_eq!(mint(gw.addr, "regtest", text, miss(text)).await.0, 422);
    let (status, _) = mint(gw.addr, "regtest", text, solve(text)).await;
    assert_eq!(status, 429);

    // Everyone's bucket, with each client's far from empty.
    let dir = tempfile::tempdir().unwrap();
    let mut config = self::config(node_addr, dir.path());
    config.limits.mcp_token_global = Bucket::per_minute(1, 1);
    let gw = satd_site::start(&config).await.unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let text = c["challenge"].as_str().unwrap();
    assert_eq!(mint(gw.addr, "regtest", text, miss(text)).await.0, 422);
    assert_eq!(mint(gw.addr, "regtest", text, solve(text)).await.0, 429);
}

/// A node whose rate limit refuses some of the window's calls (one in
/// three here) slows the mint's start but does not stop it: each refused
/// call is tried again, not the whole build.
#[tokio::test]
async fn the_mint_starts_through_a_node_rate_limit() {
    let (node, node_addr) = fake_node().await;
    node.limit_every.store(3, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let mcp = gw.state.mcp.as_ref().unwrap();
    let started = std::time::Instant::now();
    while mcp.tip_height("regtest").is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the window was never built"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(node.hash_calls.load(Ordering::SeqCst) > 144);
    let (status, _) = get(gw.addr, "/api/v1/regtest/mcp/challenge").await;
    assert_eq!(status, 200);
}

/// One token an hour per client (`[limits] mcp_mint`): a try that mints
/// nothing costs none of it, a second solution in the hour is refused, and
/// so is a new challenge, before its work rather than after.
#[tokio::test]
async fn a_client_mints_one_token_an_hour() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(node_addr, dir.path());
    config.limits.mcp_mint = Bucket::per_hour(1, 1);
    // So the last request can come from another client.
    config.trusted_proxies = vec!["127.0.0.1".parse().unwrap()];
    let gw = satd_site::start(&config).await.unwrap();
    let first = challenge_at(gw.addr, "regtest", 150).await;
    let second = challenge_at(gw.addr, "regtest", 150).await;
    let (first, second) = (
        first["challenge"].as_str().unwrap(),
        second["challenge"].as_str().unwrap(),
    );

    // A wrong counter mints nothing, and the hour's token is still there.
    assert_eq!(mint(gw.addr, "regtest", first, miss(first)).await.0, 422);
    assert_eq!(mint(gw.addr, "regtest", first, solve(first)).await.0, 200);

    // The second challenge was handed out before the first token: its
    // solution is refused all the same, and stays unspent.
    let response = reqwest::Client::new()
        .post(format!("http://{}/api/v1/regtest/mcp/token", gw.addr))
        .json(&json!({"challenge": second, "counter": solve(second)}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 429);
    let wait: u64 = response.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((3500..=3600).contains(&wait), "retry after {wait} s");
    let v: Value = response.json().await.unwrap();
    assert_eq!(v["reason"], "minted");
    let error = v["error"].as_str().unwrap();
    assert!(error.contains("mint again in 1 hour"), "{error}");

    // A new challenge is refused too, so no work is done for nothing; on
    // signet as well, since the hour is the client's, not the network's.
    for network in ["regtest", "signet"] {
        let (status, v) = get(gw.addr, &format!("/api/v1/{network}/mcp/challenge")).await;
        assert_eq!(
            (status, v["reason"].as_str()),
            (429, Some("minted")),
            "{network}"
        );
    }

    // The table forgets a client once its hour has refilled.
    let mcp = gw.state.mcp.as_ref().unwrap();
    assert_eq!(mcp.mint_clients(), 1);
    mcp.sweep_at(std::time::Instant::now() + Duration::from_secs(3601));
    assert_eq!(mcp.mint_clients(), 0);

    // Another client is not held up by this one.
    let response = reqwest::Client::new()
        .post(format!("http://{}/api/v1/regtest/mcp/token", gw.addr))
        .header("x-forwarded-for", "192.0.2.7")
        .json(&json!({"challenge": second, "counter": solve(second)}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
}

#[tokio::test]
async fn a_cross_site_post_is_refused_and_a_site_without_a_mint_says_so() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let c = challenge_at(gw.addr, "regtest", 150).await;
    let text = c["challenge"].as_str().unwrap();
    let response = reqwest::Client::new()
        .post(format!("http://{}/api/v1/regtest/mcp/token", gw.addr))
        .header("sec-fetch-site", "cross-site")
        .json(&json!({"challenge": text, "counter": solve(text)}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
    // ... and spent nothing.
    assert_eq!(mint(gw.addr, "regtest", text, solve(text)).await.0, 200);
    assert_eq!(get(gw.addr, "/api/v1/nonet/mcp/challenge").await.0, 404);

    let mut plain = self::config(node_addr, dir.path());
    plain.mcp = None;
    let gw = satd_site::start(&plain).await.unwrap();
    let (status, v) = get(gw.addr, "/api/v1/regtest/mcp/challenge").await;
    assert_eq!((status, v["reason"].as_str()), (404, Some("not_offered")));
    let (status, v) = mint(gw.addr, "regtest", text, 0).await;
    assert_eq!((status, v["reason"].as_str()), (404, Some("not_offered")));
}

/// The browser solver's files are served as a module worker and its
/// WebAssembly need them, with no page policy of their own.
#[tokio::test]
async fn the_browser_solver_is_served_from_the_build() {
    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run this test");
        return;
    };
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(node_addr, dir.path());
    config.static_dir = Some(build.into());
    let gw = satd_site::start(&config).await.unwrap();
    for (path, kind) in [
        ("/mcp-solver/worker.js", "text/javascript"),
        ("/mcp-solver/solver.js", "text/javascript"),
        ("/mcp-solver/solver.wasm", "application/wasm"),
    ] {
        let response = reqwest::get(format!("http://{}{path}", gw.addr))
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 200, "{path}");
        let headers = response.headers().clone();
        assert!(
            headers["content-type"].to_str().unwrap().starts_with(kind),
            "{path}: {:?}",
            headers["content-type"]
        );
        // A page's policy forbids WebAssembly; the worker has none of its own.
        assert!(!headers.contains_key("content-security-policy"), "{path}");
        let body = response.bytes().await.unwrap();
        if path.ends_with(".wasm") {
            assert_eq!(&body[..4], b"\0asm");
        }
    }
}

/// A reorg to a chain shorter by more than the spent table's margin: the
/// challenges and tokens measured against the higher tip stay as they were.
#[tokio::test]
async fn a_reorg_that_lowers_the_tip_reopens_nothing() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&config(node_addr, dir.path()))
        .await
        .unwrap();
    let used = challenge_at(gw.addr, "regtest", 150).await;
    let used = used["challenge"].as_str().unwrap().to_owned();
    let unused = challenge_at(gw.addr, "regtest", 150).await;
    let unused = unused["challenge"].as_str().unwrap().to_owned();
    let (status, v) = mint(gw.addr, "regtest", &used, solve(&used)).await;
    assert_eq!(status, 200, "{v}");
    let token = v["token"].as_str().unwrap().to_owned();
    let mcp = gw.state.mcp.as_ref().unwrap();

    // The tip rises far enough for the spent nonce to be pruned...
    node.height.store(150 + 157, Ordering::SeqCst);
    challenge_at(gw.addr, "regtest", 307).await;
    for _ in 0..400 {
        if mcp.spent.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(mcp.spent.is_empty(), "pruned at the higher tip");

    // ... then a reorg replaces blocks 200 and up with a shorter chain, so
    // block 150 is on the best chain and 140 below the new tip.
    node.fork.store(5, Ordering::SeqCst);
    node.fork_from.store(200, Ordering::SeqCst);
    node.height.store(290, Ordering::SeqCst);
    challenge_at(gw.addr, "regtest", 290).await;
    assert_eq!(mcp.tip_height("regtest"), Some(290));
    assert_eq!(mcp.highest_tip("regtest"), Some(307));

    for text in [&used, &unused] {
        let (status, v) = mint(gw.addr, "regtest", text, solve(text)).await;
        assert_eq!((status, v["reason"].as_str()), (410, Some("stale")), "{v}");
    }
    // A token's blocks left count from the highest tip, whatever tip the
    // caller passes.
    let info = mcp.verify_token("regtest", &token, 290).unwrap();
    assert_eq!(info.blocks_left, 150 + TOKEN_BLOCKS - 307);
}

/// A client retrying through a node outage spends none of its budget: the
/// mint refuses before it charges.
#[tokio::test]
async fn retries_through_an_outage_spend_no_budget() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(node_addr, dir.path());
    let one = Bucket::per_minute(1, 1);
    config.limits.mcp_challenge = one;
    config.limits.mcp_token = one;
    let gw = satd_site::start(&config).await.unwrap();
    let mcp = gw.state.mcp.as_ref().unwrap();
    while mcp.tip_height("regtest").is_none() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // A challenge as the gateway would make it, made here so the client's
    // one challenge is left for after the outage.
    let tip = satd_site::mcp::chain::parse_hash(&node.hash(150)).unwrap();
    let kept = Mint::new(Key::from_hex(KEY).unwrap(), WORK).challenge("regtest", 150, tip);

    // Watched through the status endpoint, which spends nothing of the
    // mint's budget.
    let stale = async |want: bool| {
        for _ in 0..400 {
            let (_, v) = get(gw.addr, "/api/v1/regtest/status").await;
            if v["stale"] == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the snapshot never became stale = {want}");
    };
    node.down.store(true, Ordering::SeqCst);
    stale(true).await;
    for _ in 0..3 {
        let (status, v) = get(gw.addr, "/api/v1/regtest/mcp/challenge").await;
        assert_eq!(
            (status, v["reason"].as_str()),
            (503, Some("unavailable")),
            "{v}"
        );
        let (status, v) = mint(gw.addr, "regtest", &kept, solve(&kept)).await;
        assert_eq!(
            (status, v["reason"].as_str()),
            (503, Some("unavailable")),
            "{v}"
        );
    }

    node.down.store(false, Ordering::SeqCst);
    stale(false).await;
    let (status, c) = get(gw.addr, "/api/v1/regtest/mcp/challenge").await;
    assert_eq!(status, 200, "the challenge budget is whole: {c}");
    let (status, v) = mint(gw.addr, "regtest", &kept, solve(&kept)).await;
    assert_eq!(status, 200, "the token budget is whole: {v}");
}

/// Another site's page cannot spend its visitors' challenges: a cross-site
/// request is refused before anything is charged.
#[tokio::test]
async fn a_cross_site_challenge_request_is_refused_and_costs_nothing() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = config(node_addr, dir.path());
    config.limits.mcp_challenge = Bucket::per_minute(1, 1);
    let gw = satd_site::start(&config).await.unwrap();
    let mcp = gw.state.mcp.as_ref().unwrap();
    while mcp.tip_height("regtest").is_none() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let url = format!("http://{}/api/v1/regtest/mcp/challenge", gw.addr);
    for _ in 0..3 {
        let response = reqwest::Client::new()
            .get(&url)
            .header("sec-fetch-site", "cross-site")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 403);
        let v: Value = response.json().await.unwrap();
        assert_eq!(v["reason"], "cross_site");
    }
    // This site's own page, and a client that sends no such header.
    let response = reqwest::Client::new()
        .get(&url)
        .header("sec-fetch-site", "same-origin")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200, "the budget is whole");
    assert_eq!(get(gw.addr, "/api/v1/regtest/mcp/challenge").await.0, 429);
}

/// A restart while a reorg holds the tip lower: the highest tip the nonces
/// were pruned against is read back, so a pruned challenge stays stale.
#[tokio::test]
async fn a_restart_below_the_highest_tip_reopens_nothing() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let config = config(node_addr, dir.path());
    let gw = satd_site::start(&config).await.unwrap();
    let used = challenge_at(gw.addr, "regtest", 150).await;
    let used = used["challenge"].as_str().unwrap().to_owned();
    assert_eq!(mint(gw.addr, "regtest", &used, solve(&used)).await.0, 200);
    let mcp = gw.state.mcp.as_ref().unwrap();
    node.height.store(150 + 157, Ordering::SeqCst);
    challenge_at(gw.addr, "regtest", 307).await;
    for _ in 0..400 {
        if mcp.spent.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(mcp.spent.is_empty(), "pruned at the higher tip");
    gw.server.abort();

    // The chain reorgs to a shorter one, and the gateway restarts.
    node.fork.store(5, Ordering::SeqCst);
    node.fork_from.store(200, Ordering::SeqCst);
    node.height.store(290, Ordering::SeqCst);
    let gw = satd_site::start(&config).await.unwrap();
    challenge_at(gw.addr, "regtest", 290).await;
    let mcp = gw.state.mcp.as_ref().unwrap();
    assert_eq!(mcp.highest_tip("regtest"), Some(307));
    let (status, v) = mint(gw.addr, "regtest", &used, solve(&used)).await;
    assert_eq!((status, v["reason"].as_str()), (410, Some("stale")), "{v}");
}
