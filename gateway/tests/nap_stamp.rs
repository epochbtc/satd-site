//! NAP submission over the onion: each needs a proof-of-work stamp, from the
//! JSON API, from the page's script, or pasted into the form with script
//! off. Clearnet submissions need none. Against a stand-in node whose tip
//! can move; the pages are the built frontend's when `SATD_SITE_WEB_BUILD`
//! names it, and a small stand-in with the same markers otherwise.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use satd_site::config::{Bucket, Config, Limits, McpConfig, NetworkConfig, OnionConfig};
use satd_site_pow::{Signed, Solver};
use serde_json::{Value, json};

const TXID: &str = "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b";
const SIGNATURE: &str = "AkcwRAIgSignature+/=";
const KEY: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";
/// A stamp's expected hashes here: tiny, so a test solves at once.
const STAMP_DIFFICULTY: u64 = 3;

struct FakeNode {
    height: AtomicU64,
    submits: Mutex<Vec<Value>>,
}

fn hash(h: u64) -> String {
    format!("{h:064x}")
}

async fn rpc(State(node): State<Arc<FakeNode>>, Json(body): Json<Value>) -> Response {
    let height = node.height.load(Ordering::SeqCst);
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
        "submitnapattestation" => {
            node.submits.lock().unwrap().push(body["params"].clone());
            json!({
                "id": "ab".repeat(32), "outpoint": format!("{TXID}:0"), "key": "bip_xyz.support",
                "value": "yes", "anchor_height": 144, "replaced": null,
            })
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
        height: AtomicU64::new(150),
        submits: Mutex::new(Vec::new()),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/", post(rpc)).with_state(node.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (node, addr)
}

/// A built frontend with the attest page's markers, as `web/` builds it.
fn stand_in_frontend() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let page = |body: &str| {
        format!(
            r#"<!doctype html><html data-served="__SATD_served__"><title>t</title>{body}
<script type="application/json" id="satd-data">__SATD_data__</script></html>"#
        )
    };
    std::fs::write(dir.path().join("index.html"), page("<p>home</p>")).unwrap();
    std::fs::write(dir.path().join("404.html"), page("<p>not found</p>")).unwrap();
    std::fs::create_dir_all(dir.path().join("regtest/nap")).unwrap();
    std::fs::write(
        dir.path().join("regtest/nap/attest.html"),
        page(
            r#"<article data-offered="__SATD_ns_offered__" data-ns="__SATD_ns_state__" data-reason="__SATD_ns_reason__" data-stamp="__SATD_ns_stamp__">
<form method="post"><textarea name="message">__SATD_ns_message__</textarea><textarea name="signature">__SATD_ns_signature__</textarea>
<p>about __SATD_ns_stamp_difficulty__ hashes, good through block __SATD_ns_stamp_through__</p>
<pre><code>satd-mcp-solve -j 2 __SATD_ns_stamp_challenge__</code></pre>
<textarea name="stamp">__SATD_ns_stamp_value__</textarea></form>
<td>__SATD_ns_id__</td><td>__SATD_ns_retry__</td></article>"#,
        ),
    )
    .unwrap();
    dir
}

fn config(node: SocketAddr, dir: &std::path::Path, frontend: &std::path::Path) -> Config {
    let key_file = dir.join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let token = dir.join("submit.token");
    std::fs::write(&token, "submit-secret\n").unwrap();
    let wide = Bucket::per_minute(6000, 1000);
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: Some(frontend.to_owned()),
        data_dir: Some(dir.join("data")),
        trusted_proxies: vec![],
        wallet_onion: None,
        metrics: None,
        onion: Some(OnionConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
            address: None,
            nap_stamp_difficulty: STAMP_DIFFICULTY,
        }),
        events: None,
        site: Default::default(),
        mcp: Some(McpConfig {
            key_file,
            memory_kib: 64,
            iterations: 1,
            difficulty: 4,
            verifiers: 2,
            ..McpConfig::new(Default::default())
        }),
        rpc: None,
        limits: Limits {
            page: wide,
            nap_submit: wide,
            nap_submit_global: wide,
            nap_submit_hourly: wide,
            mcp_challenge: wide,
            mcp_token: wide,
            mcp_mint: wide,
            ..Limits::default()
        },
        networks: vec![NetworkConfig {
            name: "regtest".into(),
            rpc_url: format!("http://{node}/"),
            rpc_cookie_file: None,
            rpc_token_file: None,
            poll_secs: 1,
            crawl_poll_secs: 3600,
            crawl_export_token_file: None,
            crawl_export_secs: 3600,
            crawl_check_token_file: None,
            nap_submit_token_file: Some(token),
        }],
    }
}

/// One HTTP/1.1 request to the onion listener as tor sends it, the PROXY
/// line for `circuit` first: the status and the body.
async fn onion(addr: SocketAddr, circuit: u16, request: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let line = format!("PROXY TCP6 fc00:dead:beef:4dad::{circuit:x} ::1 {circuit} 80\r\n");
    stream.write_all(line.as_bytes()).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    let split = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("an HTTP answer");
    let head = String::from_utf8(answer[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = answer[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let (mut raw, mut rest) = (Vec::new(), &body[..]);
        while let Some(end) = rest.windows(2).position(|w| w == b"\r\n") {
            let len =
                usize::from_str_radix(std::str::from_utf8(&rest[..end]).unwrap(), 16).unwrap();
            if len == 0 {
                break;
            }
            raw.extend_from_slice(&rest[end + 2..end + 2 + len]);
            rest = &rest[end + 4 + len..];
        }
        body = raw;
    }
    (status, String::from_utf8(body).unwrap())
}

async fn onion_get(addr: SocketAddr, circuit: u16, path: &str) -> (u16, String) {
    onion(
        addr,
        circuit,
        &format!("GET {path} HTTP/1.1\r\nHost: x.onion\r\nConnection: close\r\n\r\n"),
    )
    .await
}

async fn onion_post(
    addr: SocketAddr,
    circuit: u16,
    path: &str,
    content_type: &str,
    body: &str,
) -> (u16, String) {
    onion(
        addr,
        circuit,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: x.onion\r\nContent-Type: {content_type}\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

async fn onion_submit(addr: SocketAddr, circuit: u16, body: &Value) -> (u16, Value) {
    let (status, text) = onion_post(
        addr,
        circuit,
        "/api/v1/regtest/nap/submit",
        "application/json",
        &body.to_string(),
    )
    .await;
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn message() -> String {
    format!(
        "NAP attestation v1\noutpoint: {TXID}:0\nkey: bip_xyz.support\nvalue: yes\nanchor: 144 {TXID}"
    )
}

fn solve(challenge: &str) -> u64 {
    let signed = Signed::decode(challenge).unwrap();
    Solver::new(&signed).unwrap().search(0, 100_000, 1).unwrap()
}

fn miss(challenge: &str) -> u64 {
    let signed = Signed::decode(challenge).unwrap();
    let mut solver = Solver::new(&signed).unwrap();
    (0..).find(|&c| !solver.solves(c)).unwrap()
}

/// A stamp challenge from the onion side once the gateway knows the chain
/// at `height`.
async fn stamp_challenge_at(addr: SocketAddr, height: u64) -> Value {
    for _ in 0..400 {
        let (status, text) = onion_get(addr, 1, "/api/v1/regtest/nap/stamp").await;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status == 200 && v["height"] == height {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no stamp challenge at {height}");
}

#[tokio::test]
async fn onion_submissions_need_a_stamp_and_clearnet_ones_do_not() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = stand_in_frontend();
    let gw = satd_site::start(&config(node_addr, dir.path(), frontend.path()))
        .await
        .unwrap();
    let onion_addr = gw.onion_addr.unwrap();
    let challenge = stamp_challenge_at(onion_addr, 150).await;
    assert_eq!(challenge["difficulty"], STAMP_DIFFICULTY);
    assert_eq!(challenge["memory_kib"], 64);
    assert_eq!(challenge["valid_through_height"], 150 + 144);
    let text = challenge["challenge"].as_str().unwrap().to_owned();
    let submitted = || node.submits.lock().unwrap().len();

    // Clearnet: no stamp asked, none offered.
    let r = reqwest::Client::new()
        .post(format!("http://{}/api/v1/regtest/nap/submit", gw.addr))
        .json(&json!({"message": message(), "signature": SIGNATURE}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(submitted(), 1);
    let r = reqwest::get(format!("http://{}/api/v1/regtest/nap/stamp", gw.addr))
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(r.json::<Value>().await.unwrap()["reason"], "not_needed");

    // Onion: refused without a stamp, with a wrong counter, with another
    // network's or a forged challenge, and with a token's challenge; none
    // of it reaches the node.
    let base = json!({"message": message(), "signature": SIGNATURE});
    let with = |stamp: Value| {
        let mut b = base.clone();
        b["stamp"] = stamp;
        b
    };
    let (status, v) = onion_submit(onion_addr, 2, &base).await;
    assert_eq!((status, v["refusal"].as_str()), (422, Some("stamp")), "{v}");
    assert!(v["error"].as_str().unwrap().contains("stamp"), "{v}");
    let (_, v) = onion_submit(
        onion_addr,
        2,
        &with(json!({"challenge": text, "counter": miss(&text)})),
    )
    .await;
    assert_eq!(v["refusal"], "stamp", "{v}");
    let (_, v) = onion_submit(
        onion_addr,
        2,
        &with(json!({"challenge": "AQ", "counter": 1})),
    )
    .await;
    assert_eq!(v["refusal"], "stamp", "{v}");
    let (status, mcp) = onion_get(onion_addr, 2, "/api/v1/regtest/mcp/challenge").await;
    assert_eq!(status, 200, "{mcp}");
    let mcp: Value = serde_json::from_str(&mcp).unwrap();
    let mcp = mcp["challenge"].as_str().unwrap().to_owned();
    let (_, v) = onion_submit(
        onion_addr,
        2,
        &with(json!({"challenge": mcp, "counter": solve(&mcp)})),
    )
    .await;
    assert_eq!(
        v["refusal"], "stamp",
        "a token's challenge is no stamp: {v}"
    );
    assert_eq!(submitted(), 1);

    // A stamp's cheap challenge never mints a token.
    let (status, v) = onion_post(
        onion_addr,
        2,
        "/api/v1/regtest/mcp/token",
        "application/json",
        &json!({"challenge": text, "counter": solve(&text)}).to_string(),
    )
    .await;
    assert_eq!(status, 403, "{v}");
    assert!(v.contains("unknown_challenge"), "{v}");

    // Solved: published, once.
    let stamp = json!({"challenge": text, "counter": solve(&text)});
    let (status, v) = onion_submit(onion_addr, 3, &with(stamp.clone())).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(v["accepted"]["outpoint"], format!("{TXID}:0"));
    assert_eq!(submitted(), 2);
    let (_, v) = onion_submit(onion_addr, 4, &with(stamp)).await;
    assert_eq!(v["refusal"], "stamp_spent", "{v}");
    assert_eq!(submitted(), 2);

    // The solver's printed line, as a string, is a stamp too.
    let fresh = stamp_challenge_at(onion_addr, 150).await["challenge"]
        .as_str()
        .unwrap()
        .to_owned();
    let line = json!({"challenge": fresh, "counter": solve(&fresh)}).to_string();
    let (status, v) = onion_submit(onion_addr, 5, &with(json!(line))).await;
    assert_eq!(status, 200, "{v}");
    assert_eq!(submitted(), 3);

    // A challenge more than 144 blocks below the tip is stale.
    let old = stamp_challenge_at(onion_addr, 150).await["challenge"]
        .as_str()
        .unwrap()
        .to_owned();
    node.height.store(150 + 145, Ordering::SeqCst);
    stamp_challenge_at(onion_addr, 150 + 145).await;
    let (_, v) = onion_submit(
        onion_addr,
        6,
        &with(json!({"challenge": old, "counter": solve(&old)})),
    )
    .await;
    assert_eq!(v["refusal"], "stamp_stale", "{v}");
    assert_eq!(submitted(), 3);
}

/// The challenge the onion attest page carries, after the solver command.
fn challenge_on(page: &str) -> String {
    let at = page
        .find("satd-mcp-solve -j 2 ")
        .unwrap_or_else(|| panic!("no command on the page: {page}"))
        + "satd-mcp-solve -j 2 ".len();
    page[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

fn form(fields: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
}

/// With script off (Tor Browser at Safest): the onion attest page carries a
/// challenge and the command that solves it; the visitor pastes the line it
/// prints into the form, and the gateway's own page answers. Clearnet's page
/// asks for no stamp.
#[tokio::test]
async fn with_script_off_the_onion_form_takes_a_pasted_stamp() {
    let built = std::env::var_os("SATD_SITE_WEB_BUILD");
    if built.is_none() {
        eprintln!("SATD_SITE_WEB_BUILD is not set; the stand-in page is used, not the build");
    }
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let stand_in = stand_in_frontend();
    let frontend = built
        .clone()
        .map_or_else(|| stand_in.path().to_owned(), Into::into);
    let gw = satd_site::start(&config(node_addr, dir.path(), &frontend))
        .await
        .unwrap();
    let onion_addr = gw.onion_addr.unwrap();
    stamp_challenge_at(onion_addr, 150).await;

    let (status, page) = onion_get(onion_addr, 7, "/regtest/nap/attest").await;
    assert_eq!(status, 200);
    assert!(!page.contains("__SATD_"), "a marker is unfilled");
    assert!(page.contains(r#"data-stamp="yes""#), "{page}");
    let words = page.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains("good through block 294"), "{page}");
    assert!(words.contains("about 3 hashes"), "{page}");
    let challenge = challenge_on(&page);
    assert!(Signed::decode(&challenge).is_ok(), "{challenge}");
    if built.is_some() {
        assert!(
            page.contains("satd-site-pow"),
            "the install line is on the page"
        );
    }
    // Each view carries a challenge of its own.
    let (_, again) = onion_get(onion_addr, 7, "/regtest/nap/attest").await;
    assert_ne!(challenge_on(&again), challenge);

    // Without a stamp: refused, the page says why, and the form comes back.
    let message = message();
    let (status, page) = onion_post(
        onion_addr,
        8,
        "/regtest/nap/attest",
        "application/x-www-form-urlencoded",
        &form(&[
            ("message", &message),
            ("signature", SIGNATURE),
            ("stamp", ""),
        ]),
    )
    .await;
    assert_eq!(status, 422);
    assert!(page.contains(r#"data-reason="stamp""#), "{page}");
    assert!(page.contains(SIGNATURE), "the form is shown back");
    assert!(node.submits.lock().unwrap().is_empty());

    // Pasted as the solver prints it, line break and all.
    let line = format!(
        "{}\n",
        json!({"challenge": challenge, "counter": solve(&challenge)})
    );
    let (status, page) = onion_post(
        onion_addr,
        9,
        "/regtest/nap/attest",
        "application/x-www-form-urlencoded",
        &form(&[
            ("message", &message),
            ("signature", SIGNATURE),
            ("stamp", &line),
        ]),
    )
    .await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(r#"data-ns="accepted""#), "{page}");
    assert_eq!(node.submits.lock().unwrap().len(), 1);
    // The answer carries a fresh challenge for the next one.
    assert_ne!(challenge_on(&page), challenge);

    // The same stamp again: spent, and not shown back.
    let (_, page) = onion_post(
        onion_addr,
        10,
        "/regtest/nap/attest",
        "application/x-www-form-urlencoded",
        &form(&[
            ("message", &message),
            ("signature", SIGNATURE),
            ("stamp", &line),
        ]),
    )
    .await;
    assert!(page.contains(r#"data-reason="stamp_spent""#), "{page}");
    assert!(
        !page.contains(&challenge),
        "a spent stamp is not shown back"
    );

    // Clearnet's page asks for none, and its form needs none.
    let page = reqwest::get(format!("http://{}/regtest/nap/attest", gw.addr))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"data-stamp="no""#), "{page}");
    let r = reqwest::Client::new()
        .post(format!("http://{}/regtest/nap/attest", gw.addr))
        .form(&[("message", message.as_str()), ("signature", SIGNATURE)])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.text().await.unwrap().contains(r#"data-ns="accepted""#));
}
