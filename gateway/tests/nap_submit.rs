//! NAP submission from the attest page and the JSON API, against a
//! stand-in node that records each submission and the credential it came
//! with; and, when `SATD_BIN` names a satd binary, end to end against a
//! regtest satd this test starts.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use satd_site::config::{Bucket, Config, Limits, NetworkConfig};
use serde_json::{Value, json};

const TXID: &str = "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b";
const SIGNATURE: &str = "AkcwRAIgSecretLookingSignature+/=";
const TOKEN: &str = "submit-secret";

#[derive(Default)]
struct FakeNode {
    /// Every call's method and credential.
    calls: Mutex<Vec<(String, String)>>,
    /// Each `submitnapattestation` call's parameters.
    submits: Mutex<Vec<Value>>,
}

/// The message `createnapattestation` would write for `key`.
fn message(key: &str) -> String {
    format!("NAP attestation v1\noutpoint: {TXID}:0\nkey: {key}\nvalue: yes\nanchor: 144 {TXID}")
}

/// The stand-in's answer to a submission, by the message's key: `bad.sig`
/// fails its signature, `spent` names a spent coin, `again` replaces one
/// held, anything else is taken.
fn submit_answer(params: &Value) -> Result<Value, Value> {
    let text = params[0].as_str().unwrap_or("");
    let field = |p: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(p))
            .unwrap_or("")
            .to_owned()
    };
    let key = field("key: ");
    let rejected = |rule: &str| json!({"code": -26, "message": format!("rejected ({rule}): no")});
    match key.as_str() {
        "bad.sig" => return Err(rejected("signature-invalid")),
        "spent" => return Err(rejected("coin-not-found")),
        _ => {}
    }
    let replaced = if key == "again" {
        json!("cd".repeat(32))
    } else {
        Value::Null
    };
    Ok(json!({
        "id": "ab".repeat(32), "outpoint": field("outpoint: "), "key": key,
        "value": field("value: "), "anchor_height": 144, "anchor_hash": TXID,
        "format": "simple", "signature": params[1], "message": text,
        "status": "valid", "amount": 50, "replaced": replaced,
    }))
}

async fn rpc(
    State(node): State<Arc<FakeNode>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"].as_str().unwrap_or("").to_owned();
    let auth = headers
        .get("authorization")
        .map(|a| a.to_str().unwrap().to_owned())
        .unwrap_or_default();
    node.calls.lock().unwrap().push((method.clone(), auth));
    let result = match method.as_str() {
        "getblockchaininfo" => json!({
            "chain": "regtest", "blocks": 150, "headers": 150,
            "bestblockhash": format!("{:064x}", 150), "initialblockdownload": false}),
        "getnetworkinfo" => json!({
            "subversion": "/satd:0.8.0/", "protocolversion": 70016,
            "connections": 1, "connections_in": 0, "connections_out": 1}),
        "uptime" => json!(10),
        "submitnapattestation" => {
            node.submits.lock().unwrap().push(body["params"].clone());
            match submit_answer(&body["params"]) {
                Ok(answer) => answer,
                Err(error) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({"result": null, "error": error, "id": 0})),
                    )
                        .into_response();
                }
            }
        }
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"result": null, "error": {"code": -32601, "message": "Method not found"}, "id": 0})),
            )
                .into_response();
        }
    };
    Json(json!({"result": result, "error": null, "id": 0})).into_response()
}

async fn fake_node() -> (Arc<FakeNode>, SocketAddr) {
    let node = Arc::new(FakeNode::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/", post(rpc)).with_state(node.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (node, addr)
}

/// A built frontend with the attest page's markers, so these tests run
/// without a build.
fn frontend() -> tempfile::TempDir {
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
            r#"<div data-offered="__SATD_ns_offered__" data-ns="__SATD_ns_state__" data-reason="__SATD_ns_reason__" data-replaced="__SATD_ns_replaced__">
<form method="post"><textarea name="message">__SATD_ns_message__</textarea><textarea name="signature">__SATD_ns_signature__</textarea></form>
<td>__SATD_ns_id__</td><td>__SATD_ns_outpoint__</td><td>__SATD_ns_key__</td><td>__SATD_ns_value__</td><td>__SATD_ns_anchor__</td><td>__SATD_ns_retry__</td>
<td>__SATD_lim_nap_submit__</td><td>__SATD_lim_nap_submit_global__</td><td>__SATD_lim_nap_submit_hourly__</td></div>"#,
        ),
    )
    .unwrap();
    dir
}

/// A gateway for regtest at `node`, with the frontend and, when `token` is
/// given, the submission token under `dir`.
fn config(node: SocketAddr, dir: &std::path::Path, frontend: &std::path::Path) -> Config {
    let token = dir.join("submit.token");
    std::fs::write(&token, format!("{TOKEN}\n")).unwrap();
    let status = dir.join("status.token");
    std::fs::write(&status, "status-secret\n").unwrap();
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: Some(frontend.to_owned()),
        data_dir: None,
        trusted_proxies: vec![],
        onion: None,
        wallet_onion: None,
        metrics: None,
        events: None,
        site: Default::default(),
        mcp: None,
        rpc: None,
        limits: Limits {
            page: Bucket::per_minute(6000, 1000),
            ..Limits::default()
        },
        networks: vec![NetworkConfig {
            name: "regtest".into(),
            rpc_url: format!("http://{node}/"),
            rpc_cookie_file: None,
            rpc_token_file: Some(status),
            poll_secs: 1,
            crawl_poll_secs: 60,
            crawl_export_token_file: None,
            crawl_export_secs: 3600,
            crawl_check_token_file: None,
            nap_submit_token_file: Some(token),
        }],
    }
}

async fn post_form(
    addr: SocketAddr,
    fields: &[(&str, &str)],
    headers: &[(&str, &str)],
) -> (u16, HeaderMap, String) {
    let mut request = reqwest::Client::new()
        .post(format!("http://{addr}/regtest/nap/attest"))
        .form(fields);
    for (k, v) in headers {
        request = request.header(*k, *v);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.text().await.unwrap())
}

async fn post_api(addr: SocketAddr, network: &str, body: &Value) -> (u16, HeaderMap, Value) {
    let response = reqwest::Client::new()
        .post(format!("http://{addr}/api/v1/{network}/nap/submit"))
        .json(body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (
        status,
        headers,
        response.json().await.unwrap_or(Value::Null),
    )
}

fn api_body(key: &str) -> Value {
    json!({"message": message(key), "signature": SIGNATURE})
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

/// A submission from the form and from the API reaches the node with the
/// submission token, which no other call carries; the form's CRLF line
/// breaks reach it as the LF the message was signed with; and nothing of
/// it is logged at any level.
#[tokio::test(flavor = "current_thread")]
async fn a_submission_is_published_with_its_own_token_and_logs_nothing() {
    let log = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(log.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let gw = satd_site::start(&config(node_addr, dir.path(), frontend.path()))
        .await
        .unwrap();

    let page = reqwest::get(format!("http://{}/regtest/nap/attest", gw.addr))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"data-offered="yes""#), "{page}");
    assert!(page.contains(r#"data-ns="none""#), "{page}");
    assert!(page.contains("<td>2 an hour, 2 at once</td>"), "{page}");

    // A browser sends a text area's line breaks as CRLF.
    let crlf = message("bip_xyz.support").replace('\n', "\r\n");
    let (status, headers, page) = post_form(
        gw.addr,
        &[("message", &crlf), ("signature", SIGNATURE)],
        &[("origin", "null"), ("sec-fetch-site", "same-origin")],
    )
    .await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(r#"data-ns="accepted""#), "{page}");
    assert!(page.contains(r#"data-replaced="no""#), "{page}");
    assert!(
        page.contains(&format!("<td>{}</td>", "ab".repeat(32))),
        "{page}"
    );
    assert!(page.contains(&format!("<td>{TXID}:0</td>")), "{page}");
    // Taken, so the form is not filled again.
    assert!(
        page.contains(r#"<textarea name="signature"></textarea>"#),
        "{page}"
    );
    assert_eq!(headers["cache-control"], "private, no-store");
    assert_eq!(
        node.submits.lock().unwrap()[0],
        json!([message("bip_xyz.support"), SIGNATURE])
    );

    let (status, headers, answer) = post_api(gw.addr, "regtest", &api_body("again")).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["accepted"]["key"], "again");
    assert_eq!(answer["accepted"]["replaced"], true);
    assert_eq!(answer["refusal"], Value::Null);
    assert_eq!(headers["cache-control"], "private, no-store");
    // The visitor's signature is not sent back.
    assert!(!answer.to_string().contains(SIGNATURE), "{answer}");

    // The token goes with the submissions and nothing else; the status
    // poll keeps its own credential.
    let calls = node.calls.lock().unwrap().clone();
    let bearer = format!("Bearer {TOKEN}");
    assert!(calls.iter().any(|(m, _)| m == "getblockchaininfo"));
    for (method, auth) in &calls {
        assert_eq!(
            method == "submitnapattestation",
            auth == &bearer,
            "{method} {auth}"
        );
    }
    assert_eq!(
        calls
            .iter()
            .filter(|(m, _)| m == "submitnapattestation")
            .count(),
        2
    );

    drop(_guard);
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for absent in [SIGNATURE, TXID, "bip_xyz"] {
        assert!(!log.contains(absent), "{absent} logged:\n{log}");
    }
}

/// A rule the node refuses by is named, with the HTTP status to match, and
/// the form comes back filled so the visitor can mend it.
#[tokio::test]
async fn a_refused_submission_says_why_and_shows_the_form_again() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let mut config = config(node_addr, dir.path(), frontend.path());
    config.limits.nap_submit = Bucket::per_hour(100, 100);
    let gw = satd_site::start(&config).await.unwrap();

    let sent = message("bad.sig");
    let (status, _, page) = post_form(
        gw.addr,
        &[("message", &sent), ("signature", "<b>&amp;")],
        &[],
    )
    .await;
    // The signature is not base64: refused unasked, and shown back escaped.
    assert_eq!(status, 400, "{page}");
    assert!(page.contains(r#"data-reason="invalid""#), "{page}");
    assert!(page.contains("&lt;b&gt;&amp;amp;"), "{page}");

    let (status, _, page) = post_form(
        gw.addr,
        &[("message", &sent), ("signature", SIGNATURE)],
        &[],
    )
    .await;
    assert_eq!(status, 422, "{page}");
    assert!(page.contains(r#"data-ns="refused""#), "{page}");
    assert!(page.contains(r#"data-reason="signature""#), "{page}");
    assert!(page.contains(&format!(">{SIGNATURE}</textarea>")), "{page}");
    assert!(page.contains("key: bad.sig"), "{page}");

    let (status, _, answer) = post_api(gw.addr, "regtest", &api_body("spent")).await;
    assert_eq!(status, 422, "{answer}");
    assert_eq!(answer["refusal"], "coin_missing");
    assert_eq!(answer["accepted"], Value::Null);
    assert!(
        answer["error"].as_str().unwrap().contains("spent"),
        "{answer}"
    );
}

/// What the node is never asked: a form from another site, input that
/// cannot be an attestation, a body over the cap, a request that is not
/// JSON, and a network the site takes no attestations on.
#[tokio::test]
async fn a_submission_the_gateway_refuses_never_reaches_the_node() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let gw = satd_site::start(&config(node_addr, dir.path(), frontend.path()))
        .await
        .unwrap();
    let good = message("bip_xyz.support");

    for headers in [
        vec![("origin", "https://elsewhere.example")],
        vec![("sec-fetch-site", "cross-site")],
    ] {
        let (status, _, page) = post_form(
            gw.addr,
            &[("message", &good), ("signature", SIGNATURE)],
            &headers,
        )
        .await;
        assert_eq!(status, 403, "{headers:?}");
        assert!(page.contains(r#"data-reason="cross_site""#), "{page}");
    }
    let garbage = [
        ("", SIGNATURE.to_owned()),
        ("hello", SIGNATURE.to_owned()),
        (&*good, String::new()),
        (&*good, "x".repeat(40_000)),
    ];
    for (m, s) in &garbage {
        let (status, _, page) = post_form(gw.addr, &[("message", m), ("signature", s)], &[]).await;
        assert_eq!(status, 400, "{m:?}");
        assert!(page.contains(r#"data-reason="invalid""#), "{page}");
        let (status, _, answer) =
            post_api(gw.addr, "regtest", &json!({"message": m, "signature": s})).await;
        assert_eq!(status, 400, "{answer}");
        assert_eq!(answer["refusal"], "invalid");
    }
    let (status, _, answer) = post_api(gw.addr, "regtest", &json!({"message": good})).await;
    assert_eq!(status, 400, "{answer}");
    // Over the body's cap: refused before it is read whole.
    let huge = "A".repeat(satd_site::nap_submit::BODY_MAX + 1);
    let (status, _, _) = post_form(gw.addr, &[("message", &good), ("signature", &huge)], &[]).await;
    assert_eq!(status, 413);
    let (status, _, _) = post_api(
        gw.addr,
        "regtest",
        &json!({"message": good, "signature": huge}),
    )
    .await;
    assert_eq!(status, 413);
    // A form's encoding to the API: another site's page can send that
    // without asking.
    let response = reqwest::Client::new()
        .post(format!("http://{}/api/v1/regtest/nap/submit", gw.addr))
        .header("content-type", "text/plain")
        .body(api_body("x").to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 415);
    let (status, _, _) = post_api(gw.addr, "signet", &api_body("x")).await;
    assert_eq!(status, 404);
    assert!(node.submits.lock().unwrap().is_empty());

    // No token: no submissions taken, and nothing asked.
    let mut plain = config(node_addr, dir.path(), frontend.path());
    plain.networks[0].nap_submit_token_file = None;
    let plain = satd_site::start(&plain).await.unwrap();
    let page = reqwest::get(format!("http://{}/regtest/nap/attest", plain.addr))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains(r#"data-offered="no""#), "{page}");
    let (status, _, page) = post_form(
        plain.addr,
        &[("message", &good), ("signature", SIGNATURE)],
        &[],
    )
    .await;
    assert_eq!(status, 404);
    assert!(page.contains(r#"data-reason="not_offered""#), "{page}");
    let (status, _, answer) = post_api(plain.addr, "regtest", &api_body("x")).await;
    assert_eq!(status, 404);
    assert_eq!(answer["refusal"], "not_offered");
    assert!(node.submits.lock().unwrap().is_empty());
    assert!(
        !node
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, _)| m == "submitnapattestation")
    );
}

/// Two submissions an hour per client by default: the third is 429 with
/// `Retry-After`, from the form and the API alike, and never reaches the
/// node. Input refused unasked costs nothing.
#[tokio::test]
async fn the_per_client_limit_is_429_with_retry_after() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let gw = satd_site::start(&config(node_addr, dir.path(), frontend.path()))
        .await
        .unwrap();
    let good = message("bip_xyz.support");

    let (status, _, _) = post_form(gw.addr, &[("message", "nonsense")], &[]).await;
    assert_eq!(status, 400);
    for _ in 0..2 {
        let (status, _, answer) = post_api(gw.addr, "regtest", &api_body("k")).await;
        assert_eq!(status, 200, "{answer}");
    }
    let (status, headers, page) = post_form(
        gw.addr,
        &[("message", &good), ("signature", SIGNATURE)],
        &[],
    )
    .await;
    assert_eq!(status, 429, "{page}");
    let retry: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1700..=1800).contains(&retry), "{retry}");
    assert!(page.contains(r#"data-reason="limited""#), "{page}");
    assert!(page.contains("<td>30 minutes</td>"), "{page}");
    let (status, headers, answer) = post_api(gw.addr, "regtest", &api_body("k")).await;
    assert_eq!(status, 429);
    assert!(headers.contains_key("retry-after"));
    assert_eq!(answer["refusal"], "limited");
    assert_eq!(answer["error"], "rate limited");
    assert_eq!(node.submits.lock().unwrap().len(), 2);
}

/// The hourly ceiling counts attestations the node took that it did not
/// hold: one the node refuses, or one that replaces one held, gives its
/// place back. Over it, 429 and nothing asked.
#[tokio::test]
async fn the_hourly_ceiling_counts_new_attestations_only() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let mut config = config(node_addr, dir.path(), frontend.path());
    config.limits.nap_submit = Bucket::per_hour(100, 100);
    config.limits.nap_submit_hourly = Bucket::per_hour(1, 1);
    let gw = satd_site::start(&config).await.unwrap();

    for (key, want) in [("bad.sig", 422), ("again", 200), ("new", 200)] {
        let (status, _, answer) = post_api(gw.addr, "regtest", &api_body(key)).await;
        assert_eq!(status, want, "{key} {answer}");
    }
    let (status, headers, answer) = post_api(gw.addr, "regtest", &api_body("more")).await;
    assert_eq!(status, 429, "{answer}");
    assert_eq!(answer["refusal"], "ceiling");
    assert!(headers.contains_key("retry-after"));
    assert_eq!(node.submits.lock().unwrap().len(), 3);
}

/// Everyone's submissions to the node share one bucket: over it, 429 and
/// nothing asked, and the visitor's own allowance is given back.
#[tokio::test]
async fn everyones_submissions_share_a_bucket() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let mut config = config(node_addr, dir.path(), frontend.path());
    config.limits.nap_submit = Bucket::per_hour(2, 2);
    config.limits.nap_submit_global = Bucket::per_hour(1, 1);
    let gw = satd_site::start(&config).await.unwrap();

    let (status, _, _) = post_api(gw.addr, "regtest", &api_body("k")).await;
    assert_eq!(status, 200);
    for _ in 0..3 {
        let (status, _, answer) = post_api(gw.addr, "regtest", &api_body("k")).await;
        assert_eq!(status, 429);
        // Not "limited": the visitor's own second try is still there.
        assert_eq!(answer["refusal"], "busy");
    }
    assert_eq!(node.submits.lock().unwrap().len(), 1);
}

// ---------------------------------------------------------------------
// End to end against a regtest satd, when `SATD_BIN` names one.
// ---------------------------------------------------------------------

/// A regtest satd in a directory of its own, stopped when dropped.
struct Satd {
    child: std::process::Child,
    rpc: String,
    cookie: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for Satd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Satd {
    /// Start one with NAP on, and an auth file holding `token` with
    /// `capability`.
    async fn start(bin: &str, token: &str, capability: &str) -> Self {
        use sha2::Digest as _;
        let dir = tempfile::tempdir().unwrap();
        let auth = dir.path().join("auth.toml");
        std::fs::write(
            &auth,
            format!(
                "version = 1\n[[token]]\nid = \"site\"\nhash = \"sha256:{}\"\ncapabilities = [\"{capability}\"]\n",
                hex(&sha2::Sha256::digest(token.as_bytes()))
            ),
        )
        .unwrap();
        // satd refuses an auth file anyone else can read.
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&auth, std::fs::Permissions::from_mode(0o600)).unwrap();
        let port = free_port();
        let child = std::process::Command::new(bin)
            .arg("-regtest")
            .arg(format!("-datadir={}", dir.path().display()))
            .arg(format!("-rpcport={port}"))
            .arg(format!("-port={}", free_port()))
            .arg(format!("-authfile={}", auth.display()))
            .args([
                "-rpcauthbearer=1",
                "-nap=1",
                "-listen=0",
                "-dnsseed=0",
                "-esplora=0",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let satd = Satd {
            child,
            rpc: format!("http://127.0.0.1:{port}/"),
            cookie: dir.path().join("regtest/.cookie"),
            _dir: dir,
        };
        for _ in 0..300 {
            if satd.cookie.exists() && satd.call("getblockcount", json!([])).await.is_ok() {
                return satd;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("satd did not start");
    }

    /// A call as the operator, with the cookie.
    async fn call(&self, method: &str, params: Value) -> Result<Value, Value> {
        use base64::Engine as _;
        let cookie = std::fs::read_to_string(&self.cookie).map_err(|e| json!(e.to_string()))?;
        let answer: Value = reqwest::Client::new()
            .post(&self.rpc)
            .header(
                "authorization",
                format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(cookie.trim())
                ),
            )
            .json(&json!({"jsonrpc": "2.0", "id": 0, "method": method, "params": params}))
            .send()
            .await
            .map_err(|e| json!(e.to_string()))?
            .json()
            .await
            .map_err(|e| json!(e.to_string()))?;
        match answer.get("error").filter(|e| !e.is_null()) {
            Some(e) => Err(e.clone()),
            None => Ok(answer["result"].clone()),
        }
    }
}

/// A valid regtest attestation, made and signed by the node's own RPCs
/// (a P2PKH coinbase coin, signed the legacy way with
/// `signmessagewithprivkey`), sent through the attest form and the API,
/// and then stored by the node: `listnapattestations` lists it. The
/// gateway's token holds `rpc:write`, as satd 0.8.0 needs; one that holds
/// only `rpc:read` is refused, and the page says the site takes none.
///
/// Whether the node's own report counts it is not asserted: that takes
/// satd 0.8.1 or later, where an aggregator counts its own store.
#[tokio::test]
async fn a_valid_attestation_is_published_end_to_end_on_regtest() {
    let Ok(bin) = std::env::var("SATD_BIN") else {
        eprintln!("SATD_BIN is not set: the end-to-end submission is not run");
        return;
    };
    let satd = Satd::start(&bin, TOKEN, "rpc:write").await;
    // Private key 1, compressed: its P2PKH address, derived by the node.
    let wif = "cMahea7zqjxrtgAbB7LSGbcQUr1uX1ojuat9jZodMN87JcbXMTcA";
    let info = satd
        .call("getdescriptorinfo", json!([format!("pkh({wif})")]))
        .await
        .unwrap();
    let desc = info["descriptor"].as_str().unwrap().to_owned();
    let address = satd.call("deriveaddresses", json!([desc])).await.unwrap()[0]
        .as_str()
        .unwrap()
        .to_owned();
    satd.call("generatetoaddress", json!([1, address]))
        .await
        .unwrap();
    // Mature, old enough, and an anchor 6 below the tip.
    satd.call("generatetoaddress", json!([115, address]))
        .await
        .unwrap();
    let block = satd.call("getblockhash", json!([1])).await.unwrap();
    let block = satd.call("getblock", json!([block])).await.unwrap();
    let coin = format!("{}:0", block["tx"][0].as_str().unwrap());

    let dir = tempfile::tempdir().unwrap();
    let frontend = frontend();
    let token = dir.path().join("submit.token");
    std::fs::write(&token, TOKEN).unwrap();
    let mut config = config("127.0.0.1:1".parse().unwrap(), dir.path(), frontend.path());
    config.networks[0].rpc_url = satd.rpc.clone();
    config.networks[0].rpc_token_file = None;
    config.networks[0].rpc_cookie_file = Some(satd.cookie.clone());
    config.networks[0].nap_submit_token_file = Some(token);
    config.limits.nap_submit = Bucket::per_hour(100, 100);
    let gw = satd_site::start(&config).await.unwrap();

    for (key, via_form) in [("site.form", true), ("site.api", false)] {
        let draft = satd
            .call("createnapattestation", json!([coin, key, "yes"]))
            .await
            .unwrap();
        let message = draft["message"].as_str().unwrap().to_owned();
        let signature = satd
            .call("signmessagewithprivkey", json!([wif, message]))
            .await
            .unwrap();
        let signature = signature.as_str().unwrap();
        let accepted = if via_form {
            let crlf = message.replace('\n', "\r\n");
            let (status, _, page) = post_form(
                gw.addr,
                &[("message", &crlf), ("signature", signature)],
                &[],
            )
            .await;
            assert_eq!(status, 200, "{page}");
            assert!(page.contains(r#"data-ns="accepted""#), "{page}");
            assert!(page.contains(&format!("<td>{coin}</td>")), "{page}");
            None
        } else {
            let (status, _, answer) = post_api(
                gw.addr,
                "regtest",
                &json!({"message": message, "signature": signature}),
            )
            .await;
            assert_eq!(status, 200, "{answer}");
            Some(answer["accepted"].clone())
        };
        if let Some(a) = accepted {
            assert_eq!(a["outpoint"], coin);
            assert_eq!(a["key"], key);
        }
    }
    let held = satd.call("listnapattestations", json!([])).await.unwrap();
    let held: Vec<_> = held
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["key"].as_str().unwrap(), a["status"].as_str().unwrap()))
        .collect();
    assert!(held.contains(&("site.form", "valid")), "{held:?}");
    assert!(held.contains(&("site.api", "valid")), "{held:?}");

    // The same message with a signature of the wrong text: refused by the
    // node, named as such.
    let draft = satd
        .call("createnapattestation", json!([coin, "site.bad", "yes"]))
        .await
        .unwrap();
    let wrong = satd
        .call("signmessagewithprivkey", json!([wif, "something else"]))
        .await
        .unwrap();
    let (status, _, answer) = post_api(
        gw.addr,
        "regtest",
        &json!({"message": draft["message"], "signature": wrong}),
    )
    .await;
    assert_eq!(status, 422, "{answer}");
    assert_eq!(answer["refusal"], "signature");
    // A coin that does not exist.
    let missing = draft["message"]
        .as_str()
        .unwrap()
        .replace(&coin, &format!("{}:0", "11".repeat(32)));
    let (status, _, answer) = post_api(
        gw.addr,
        "regtest",
        &json!({"message": missing, "signature": wrong}),
    )
    .await;
    assert_eq!(status, 422, "{answer}");
    assert_eq!(answer["refusal"], "coin_missing");
    drop(gw);

    // A token that holds only rpc:read cannot submit: the site says it takes
    // none there.
    let reader = Satd::start(&bin, TOKEN, "rpc:read").await;
    let mut config = config.clone();
    config.networks[0].rpc_url = reader.rpc.clone();
    config.networks[0].rpc_cookie_file = Some(reader.cookie.clone());
    let gw = satd_site::start(&config).await.unwrap();
    let (status, _, answer) = post_api(
        gw.addr,
        "regtest",
        &json!({"message": draft["message"], "signature": wrong}),
    )
    .await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["refusal"], "not_offered");
}
