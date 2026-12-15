//! The gateway against a stand-in node: a small JSON-RPC server that can be
//! switched off, and that records every method it is asked and the
//! credentials it is shown.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use satd_site::config::{
    Bucket, Config, Limits, NetworkConfig, WalletNetworkConfig, WalletOnionConfig,
};
use serde_json::{Value, json};

#[derive(Default)]
struct FakeNode {
    down: AtomicBool,
    /// 0: a satd with a running crawl; 1: a node without `getcrawlinfo`;
    /// 2: `getcrawlinfo` fails while the rest answers; 3: it answers after
    /// three seconds.
    crawl: AtomicU8,
    /// 0: `dumpcrawlsnapshot` answers keyed; 1: it answers with a node
    /// listed by its clearnet address, as a raw export does.
    export: AtomicU8,
    /// The address `PLANTED` in every answer that could carry one: the
    /// node's own addresses, the crawl's proxy and bind.
    plant: AtomicBool,
    height: AtomicU64,
    /// 0: `getnapreport` answers [`nap_report`]; 1: the node has no such
    /// method; 2: the aggregator is off; 3: an empty report; 4: the node
    /// is busy (the tip kept changing); 5: a report of [`MANY_KEYS`] keys
    /// of [`MANY_VALUES`] values each.
    nap: AtomicU8,
    calls: Mutex<Vec<String>>,
    /// Each `dumpcrawlsnapshot` call's parameters and credential.
    exports: Mutex<Vec<(Value, String)>>,
    /// Each `checkcrawlnode` call's parameters and credential.
    checks: Mutex<Vec<(Value, String)>>,
    authorizations: Mutex<Vec<String>>,
}

async fn rpc(
    State(node): State<Arc<FakeNode>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"].as_str().unwrap_or("").to_owned();
    node.calls.lock().unwrap().push(method.clone());
    if let Some(a) = headers.get("authorization") {
        node.authorizations
            .lock()
            .unwrap()
            .push(a.to_str().unwrap().to_owned());
    }
    if node.down.load(Ordering::SeqCst) {
        return (StatusCode::SERVICE_UNAVAILABLE, "down").into_response();
    }
    let result = match method.as_str() {
        "getblockchaininfo" => json!({
            "chain": "regtest", "blocks": node.height.load(Ordering::SeqCst), "headers": 150,
            "bestblockhash": format!("{:064x}", node.height.load(Ordering::SeqCst)),
            "initialblockdownload": false,
            "warnings": ["internal warning text"]}),
        "getnetworkinfo" => {
            let local = if node.plant.load(Ordering::SeqCst) {
                PLANTED.split(':').next().unwrap()
            } else {
                "203.0.113.7"
            };
            json!({
            "subversion": "/satd:0.8.0/", "protocolversion": 70016,
            "connections": 10, "connections_in": 2, "connections_out": 8,
            "localaddresses": [{"address": local, "port": 8333, "score": 1}]})
        }
        "uptime" => json!(1234),
        "getnapreport" => match node.nap.load(Ordering::SeqCst) {
            0 => nap_report(),
            5 => {
                let mut r = nap_report();
                let key = r["keys"][1].clone();
                let keys: Vec<Value> = (0..MANY_KEYS)
                    .map(|i| {
                        let mut k = key.clone();
                        k["key"] = json!(format!("k{i:04}"));
                        k["weight_sat"] = json!(1_000_000 - i);
                        let v = k["values"][0].clone();
                        k["values"] = json!(
                            (0..MANY_VALUES)
                                .map(|j| {
                                    let mut v = v.clone();
                                    v["value"] = json!(format!("v{j}"));
                                    v
                                })
                                .collect::<Vec<_>>()
                        );
                        k
                    })
                    .collect();
                r["keys"] = json!(keys);
                r
            }
            3 => {
                let mut r = nap_report();
                r["keys"] = json!([]);
                r["counting"] = json!(0);
                r["attestations"] = json!(2);
                r
            }
            mode => {
                let (code, message) = match mode {
                    1 => (-32601, "Method not found"),
                    2 => (-1, "the NAP aggregator is disabled"),
                    _ => (
                        -1,
                        "the chain tip kept changing while the NAP set was judged",
                    ),
                };
                let status = if code == -32601 {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::INTERNAL_SERVER_ERROR
                };
                return (
                    status,
                    Json(json!({"result": null, "error": {"code": code, "message": message}, "id": 0})),
                )
                    .into_response();
            }
        },
        "dumpcrawlsnapshot" => {
            let auth = headers
                .get("authorization")
                .map(|a| a.to_str().unwrap().to_owned())
                .unwrap_or_default();
            node.exports
                .lock()
                .unwrap()
                .push((body["params"].clone(), auth));
            keyed_export(node.export.load(Ordering::SeqCst) == 1)
        }
        "checkcrawlnode" => {
            let auth = headers
                .get("authorization")
                .map(|a| a.to_str().unwrap().to_owned())
                .unwrap_or_default();
            node.checks
                .lock()
                .unwrap()
                .push((body["params"].clone(), auth));
            match check_answer(&body["params"]) {
                Ok(answer) => answer,
                Err(error) => {
                    return Json(json!({"result": null, "error": error, "id": 0})).into_response();
                }
            }
        }
        "getcrawlinfo" if node.plant.load(Ordering::SeqCst) => {
            let mut info = crawl_info();
            info["proxy"]["address"] = json!(PLANTED);
            info["limits"]["bind"] = json!(PLANTED.split(':').next().unwrap());
            info
        }
        "getcrawlinfo" if node.crawl.load(Ordering::SeqCst) == 0 => crawl_info(),
        "getcrawlinfo" if node.crawl.load(Ordering::SeqCst) == 3 => {
            tokio::time::sleep(Duration::from_secs(3)).await;
            crawl_info()
        }
        "getcrawlinfo" if node.crawl.load(Ordering::SeqCst) == 2 => {
            return Json(
                json!({"result": null, "error": {"code": -1, "message": "crawl busy"}, "id": 0}),
            )
            .into_response();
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

/// `getcrawlinfo` as the manual shows it, with what the gateway must not
/// pass on: a family it does not name, the proxy, the book, countries.
fn crawl_info() -> Value {
    json!({
        "enabled": true, "state": "running", "held_by": [], "stopped_by": null,
        "started": true, "peersurvey_superseded": false,
        "limits": {"concurrency": 32, "tor_concurrency": 8, "rate": 10,
                   "liveness": 7200, "max_age": 432000, "probes": true,
                   "networks": ["ipv4", "ipv6", "onion"], "bind": true},
        "proxy": {"set": true, "failures": 77},
        "book": {"entries": 61234, "max_entries": 250000,
                 "learned": {"ipv4": 41000}, "ever_reached": {"ipv4": 14000}},
        "reachable": {"total": 21000, "ipv4": 12500, "ipv6": 2600, "onion": 5900},
        "transport": {"v2_and_v1": {"count": 9000, "share": 0.4286},
                      "v1_only": {"count": 1500, "share": 0.0714},
                      "v1_v2_untried": {"count": 10000, "share": 0.4762},
                      "v2_only": {"count": 40, "share": 0.0019},
                      "v2_unconfirmed": {"count": 460, "share": 0.0219},
                      "v2_advertised": {"count": 9400, "share": 0.4476}},
        "families": {"core": {"count": 19810, "share": 0.9433},
                     "satd": {"count": 300, "share": 0.0143},
                     "knotsnext": {"count": 50, "share": 0.0024},
                     "unknown": {"count": 100, "share": 0.0048}},
        "claimed": {"core": {"count": 350, "share": 0.0167},
                    "btcd": {"count": 10, "share": 0.0005}},
        "fake": {"core": {"count": 140, "share": 0.0067}},
        "closed_early": {"count": 240, "share": 0.0114},
        "mismatches": 12,
        "retries": {"pending": 60, "exhausted": 14},
        "countries": {"ZZ": {"count": 4100, "share": 0.1952}},
        "sessions": {"reached": 50213, "unreached": 140022,
                     "in_flight": {"clearnet": 31, "tor": 8}},
        "totals": {"totalbytessent": 81234567, "totalbytesrecv": 912345678}
    })
}

/// `getnapreport` as satd answers it (`node/src/nap/report.rs`): keys in
/// byte order, values heaviest first, every bucket listed, and what the
/// gateway must not pass on.
fn nap_report() -> Value {
    let value = |value: &str, w: u64, n: u64, share: u64, cov: u64, tiers: [u64; 4]| {
        let b = |label: &str, name: &str, w: u64, n: u64| json!({name: label, "weight_sat": w, "outpoints": n});
        json!({
            "value": value, "weight_sat": w, "outpoints": n, "share_ppm": share, "coverage_ppm": cov,
            "value_tiers": [b("<0.01", "tier", tiers[0], u64::from(tiers[0] > 0)),
                            b("0.01-1", "tier", tiers[1], u64::from(tiers[1] > 0)),
                            b("1-100", "tier", tiers[2], u64::from(tiers[2] > 0)),
                            b(">=100", "tier", tiers[3], u64::from(tiers[3] > 0))],
            "anchor_age": [b("<2016", "blocks", w, n), b("<13104", "blocks", 0, 0),
                           b("<26208", "blocks", 0, 0)],
            "coin_age": [b("<13104", "blocks", 0, 0), b("<52416", "blocks", w, n),
                         b("<104832", "blocks", 0, 0), b("<262080", "blocks", 0, 0),
                         b(">=262080", "blocks", 0, 0)],
            "script_types": [b("p2pkh", "type", 0, 0), b("p2sh", "type", 0, 0),
                             b("p2wpkh", "type", w, n), b("p2wsh", "type", 0, 0),
                             b("p2tr", "type", 0, 0), b("other", "type", 0, 0)],
            "concentration": {"top10_ppm": 1_000_000, "top100_ppm": 1_000_000},
            "source": PLANTED
        })
    };
    json!({
        "height": 150, "hash": format!("{:064x}", 150), "utxo_total_sat": 750_012_345_678u64,
        "digest": "cd".repeat(32), "attestations": 6, "invalid": 0, "counting": 5,
        "peer": PLANTED,
        "keys": [
            {"key": "a/b <c>", "weight_sat": 1_500_000, "outpoints": 1, "coverage_ppm": 2,
             "withdrawn": {"weight_sat": 0, "outpoints": 0},
             "values": [value("x&y", 1_500_000, 1, 1_000_000, 2, [0, 1_500_000, 0, 0])]},
            {"key": "bip_xyz.support", "weight_sat": 12_550_000_000u64, "outpoints": 3,
             "coverage_ppm": 16733, "withdrawn": {"weight_sat": 20_000, "outpoints": 1},
             "values": [
                 value("yes", 12_500_000_000, 2, 996_015, 16_666, [0, 0, 2_500_000_000, 10_000_000_000]),
                 value("no", 50_000_000, 1, 3_984, 66, [0, 50_000_000, 0, 0])]}
        ]
    })
}

const PLANTED: &str = "198.51.100.23:8333";

/// More keys and values than the overview draws.
const MANY_KEYS: usize = 130;
const MANY_VALUES: usize = 9;

/// An address a visitor checks.
const CHECKED: &str = "203.0.113.50:8333";

/// An address the stand-in node says was checked too recently.
const TOO_SOON: &str = "192.0.2.99";

/// `checkcrawlnode` as satd answers it: the record and ID only when the
/// requester is the address's IP; the address itself in the answer, as the
/// node puts it there.
fn check_answer(params: &Value) -> Result<Value, Value> {
    let address = params[0].as_str().unwrap_or("");
    let requester = params[1].as_str().unwrap_or("");
    if address.starts_with(TOO_SOON) {
        return Err(json!({"code": -1,
            "message": "This address was checked recently: try again in 412 s",
            "data": {"retry_after_secs": 412}}));
    }
    let host = address
        .rsplit_once(':')
        .map_or(address, |(h, _)| h)
        .trim_matches(['[', ']']);
    let own = host == requester;
    let record = own.then(|| {
        json!({"id": "3f0c00112233445566778899aabbccdd", "counted": true,
               "last_reachable": 1795000000, "last_dialled": 1795000060,
               "transport": "v2_and_v1", "family": "core", "fingerprint": "core/high",
               "user_agent": "/Satoshi:32.1.0(my node)/", "height": 150,
               "address": address})
    });
    Ok(json!({"address": address, "network": "ipv4", "own": own,
              "check": {"reachable": true, "transport": "v2", "v2_advertised": true,
                        "family": "core", "fingerprint": "core/high"},
              "record": record}))
}

/// A keyed export of three nodes, or with `planted` a fourth listed by its
/// clearnet address.
fn keyed_export(planted: bool) -> Value {
    let node_with = |network: &str, transport: &str, family: &str, services: u64| {
        json!([70016, "/Satoshi:32.1.0/", null, services, 150, null, null, null, null, null, null,
            "other", null,
            {"network": network, "port": "default", "transport": transport,
             "v2_advertised": false, "family": family, "fingerprint": format!("{family}/high"),
             "confidence": "high", "claimed": family, "mismatch": false,
             "chain_check": null, "last_seen": 1}])
    };
    let node =
        |network: &str, transport: &str, family: &str| node_with(network, transport, family, 3081);
    let mut nodes = json!({
        "00112233445566778899aabbccddeeff": node("ipv4", "v2_and_v1", "core"),
        "ffeeddccbbaa99887766554433221100": node("ipv6", "v1_only", "core"),
        "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion":
            node_with("onion", "v1_v2_untried", "satd", 3081 | (1 << 30)),
    });
    if planted {
        nodes[PLANTED] = node("ipv4", "v1_only", "btcd");
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    json!({"timestamp": now, "total_nodes": 3, "latest_height": 150, "nodes": nodes,
           "satd": {"export": "keyed", "chain": "regtest", "liveness": 7200,
                    "learned_not_dialled": {"i2p": 0, "cjdns": 0},
                    "node_id": "hmac-sha256-128", "asn_min_count": 10, "countries": null}})
}

async fn fake_node() -> (Arc<FakeNode>, SocketAddr) {
    let node = Arc::new(FakeNode::default());
    node.height.store(150, Ordering::SeqCst);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/", post(rpc)).with_state(node.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (node, addr)
}

fn config(node: SocketAddr) -> Config {
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: None,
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
            rpc_token_file: None,
            poll_secs: 1,
            crawl_poll_secs: 60,
            crawl_export_token_file: None,
            crawl_export_secs: 3600,
            crawl_check_token_file: None,
            nap_submit_token_file: None,
        }],
    }
}

async fn get(addr: SocketAddr, path: &str) -> (u16, HeaderMap, String) {
    let response = reqwest::get(format!("http://{addr}{path}")).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.text().await.unwrap())
}

/// Poll `path` until `want` holds of its body, or fail after ten seconds.
async fn wait_for(addr: SocketAddr, path: &str, want: impl Fn(u16, &str) -> bool) -> String {
    for _ in 0..200 {
        let (status, _, body) = get(addr, path).await;
        if want(status, &body) {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{path} never reached the wanted state");
}

#[tokio::test]
async fn status_is_served_from_the_snapshot_with_named_fields_only() {
    let (node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();

    let body = wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["network"], "regtest");
    assert_eq!(v["stale"], false);
    assert_eq!(v["node"]["height"], 150);
    assert_eq!(v["node"]["user_agent"], "/satd:0.8.0/");
    assert_eq!(v["node"]["connections_out"], 8);
    assert_eq!(v["node"]["uptime_secs"], 1234);
    // What the node said beyond the projected fields is not passed on.
    assert!(!body.contains("203.0.113.7"), "{body}");
    assert!(!body.contains("internal warning text"), "{body}");

    // The node was asked only allowlisted methods.
    let calls = node.calls.lock().unwrap().clone();
    assert!(!calls.is_empty());
    for call in &calls {
        assert!(
            [
                "getblockchaininfo",
                "getnetworkinfo",
                "uptime",
                "getcrawlinfo",
                "getnapreport"
            ]
            .contains(&call.as_str()),
            "unexpected node call {call}"
        );
    }
}

#[tokio::test]
async fn the_crawl_is_served_with_named_counts_only() {
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();

    let body = wait_for(gw.addr, "/api/v1/regtest/network", |s, _| s == 200).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["network"], "regtest");
    let c = &v["crawl"];
    assert_eq!(c["stale"], false);
    assert_eq!(c["state"], "running");
    assert_eq!(c["liveness_secs"], 7200);
    assert_eq!(c["reachable"]["total"], 21000);
    assert_eq!(c["transport"]["v2_only"], 40);
    assert_eq!(c["families"]["core"], 19810);
    assert_eq!(c["families"]["other"], 50);
    assert_eq!(c["families"]["claimed"], 360);
    assert_eq!(c["families"]["closed_early"], 240);
    // Countries are served: totals by code, nothing per node.
    assert_eq!(
        c["countries"],
        json!({"by_country": [{"code": "ZZ", "count": 4100}], "other": 0, "unknown": 0, "onion": 0})
    );
    for absent in [
        "knotsnext",
        // The proxy's failure count (77) is checked by its key: a bare
        // number can turn up in a timestamp.
        "proxy",
        "failures",
        "book",
        "61234",
        "sessions",
        "totalbytes",
        "retries",
        "share",
        "bind",
    ] {
        assert!(!body.contains(absent), "{absent} in {body}");
    }
    // The node status is served apart, without the crawl.
    let (_, _, status) = get(gw.addr, "/api/v1/regtest/status").await;
    assert!(!status.contains("reachable"), "{status}");
    assert_eq!(get(gw.addr, "/api/v1/nonet/network").await.0, 404);
}

#[tokio::test]
async fn a_node_without_the_crawl_is_served_as_such() {
    let (node, node_addr) = fake_node().await;
    node.crawl.store(1, Ordering::SeqCst);
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    let body = wait_for(gw.addr, "/api/v1/regtest/network", |s, _| s == 200).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["crawl"]["stale"], false, "{body}");
    assert_eq!(v["crawl"]["state"], "unsupported");
    assert_eq!(v["crawl"]["reachable"]["total"], 0);
    // The rest of the site is unaffected.
    assert_eq!(get(gw.addr, "/readyz").await.0, 200);
    assert_eq!(get(gw.addr, "/api/v1/regtest/status").await.0, 200);
}

#[tokio::test]
async fn a_failing_crawl_keeps_its_last_counts_and_leaves_the_node_fresh() {
    let (node, node_addr) = fake_node().await;
    let mut config = config(node_addr);
    config.networks[0].crawl_poll_secs = 1;
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/network", |s, b| {
        s == 200 && b.contains("\"state\":\"running\"")
    })
    .await;

    node.crawl.store(2, Ordering::SeqCst);
    let body = wait_for(gw.addr, "/api/v1/regtest/network", |_, b| {
        b.contains("\"stale\":true")
    })
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["crawl"]["reachable"]["total"], 21000,
        "the last counts are kept"
    );
    // The node answered its status: it is fresh and ready.
    let (_, _, status) = get(gw.addr, "/api/v1/regtest/status").await;
    assert!(status.contains("\"stale\":false"), "{status}");
    assert_eq!(get(gw.addr, "/readyz").await.0, 200);

    node.crawl.store(0, Ordering::SeqCst);
    wait_for(gw.addr, "/api/v1/regtest/network", |_, b| {
        b.contains("\"stale\":false")
    })
    .await;
}

#[tokio::test]
async fn a_slow_crawl_does_not_hold_back_the_nodes_status() {
    let (node, node_addr) = fake_node().await;
    node.crawl.store(3, Ordering::SeqCst);
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    // The status is served while getcrawlinfo is still answering.
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let (_, _, body) = get(gw.addr, "/api/v1/regtest/network").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(v["crawl"].is_null(), "the crawl answered first: {body}");
    assert_eq!(get(gw.addr, "/readyz").await.0, 200);
    wait_for(gw.addr, "/api/v1/regtest/network", |_, b| {
        b.contains("\"state\":\"running\"")
    })
    .await;
}

#[tokio::test]
async fn a_crawl_that_never_answered_is_null_and_the_node_is_ready() {
    let (node, node_addr) = fake_node().await;
    node.crawl.store(2, Ordering::SeqCst);
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    let body = wait_for(gw.addr, "/api/v1/regtest/network", |s, _| s == 200).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(v["crawl"].is_null(), "{body}");
    assert_eq!(get(gw.addr, "/readyz").await.0, 200);
}

#[tokio::test]
async fn the_crawl_is_asked_once_a_minute_not_every_poll() {
    let (node, node_addr) = fake_node().await;
    // Polled every second.
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/network", |s, _| s == 200).await;
    let uptimes = || {
        node.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == "uptime")
            .count()
    };
    while uptimes() < 3 {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let crawls = node
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| *c == "getcrawlinfo")
        .count();
    assert_eq!(crawls, 1);
}

/// A gateway that keeps the crawl's history, with its export token.
fn with_history(node: SocketAddr, dir: &std::path::Path) -> Config {
    let token = dir.join("export.token");
    std::fs::write(&token, "export-secret\n").unwrap();
    let mut config = config(node);
    config.data_dir = Some(dir.join("data"));
    config.networks[0].crawl_export_token_file = Some(token);
    config
}

#[tokio::test]
async fn the_keyed_export_is_kept_and_its_counts_served() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&with_history(node_addr, dir.path()))
        .await
        .unwrap();
    let body = wait_for(gw.addr, "/api/v1/regtest/network/history", |s, b| {
        s == 200 && b.contains("\"t\":")
    })
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["kept"], true);
    let p = &v["points"][0];
    assert_eq!(p["reachable"]["total"], 3);
    assert_eq!(p["reachable"]["onion"], 1);
    assert_eq!(p["transport"]["v1_only"], 1);
    assert_eq!(p["families"]["core"], 2);
    assert_eq!(p["families"]["satd"], 1);

    // The export was asked for in its keyed form only (no parameters), with
    // the export token; the status poll never shows that token.
    let exports = node.exports.lock().unwrap().clone();
    assert!(!exports.is_empty());
    for (params, auth) in &exports {
        assert_eq!(params, &json!([]));
        assert_eq!(auth, "Bearer export-secret");
    }
    let calls = node.calls.lock().unwrap().clone();
    let status_calls = calls.iter().filter(|c| *c != "dumpcrawlsnapshot").count();
    let with_token = node
        .authorizations
        .lock()
        .unwrap()
        .iter()
        .filter(|a| *a == "Bearer export-secret")
        .count();
    assert_eq!(with_token, exports.len(), "{status_calls} status calls");

    // The projection is on disk, one file per point.
    let files: Vec<_> = std::fs::read_dir(dir.path().join("data/regtest/exports"))
        .unwrap()
        .collect();
    assert_eq!(files.len(), 1);
}

#[tokio::test]
async fn the_breakdown_is_served_and_its_pages_filled_from_the_export() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&with_history(node_addr, dir.path()))
        .await
        .unwrap();
    let body = wait_for(gw.addr, "/api/v1/regtest/network/breakdown", |_, b| {
        b.contains("\"total\":3")
    })
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["kept"], true);
    let b = &v["breakdown"];
    assert_eq!(b["confidence"]["core"]["high"], 2);
    assert_eq!(b["confidence"]["satd"]["high"], 1);
    assert_eq!(
        b["user_agents_other"], 3,
        "three nodes, under the minimum of ten"
    );
    assert_eq!(b["transport"]["ipv6"]["v1_only"], 1);
    assert_eq!(b["asns_other"], 3);
    assert_eq!(b["learned_i2p"], 0);
    // No address is in it.
    assert!(!body.contains(PLANTED.split(':').next().unwrap()), "{body}");
    assert_eq!(get(gw.addr, "/api/v1/nonet/network/breakdown").await.0, 404);
}

#[tokio::test]
async fn without_an_export_token_there_is_no_breakdown() {
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let (_, _, body) = get(gw.addr, "/api/v1/regtest/network/breakdown").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["kept"], false);
    assert!(v["breakdown"].is_null());
}

#[tokio::test]
async fn a_restarted_gateway_reads_its_kept_history() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let config = with_history(node_addr, dir.path());
    let first = satd_site::start(&config).await.unwrap();
    wait_for(first.addr, "/api/v1/regtest/network/history", |_, b| {
        b.contains("\"t\":")
    })
    .await;
    first.server.abort();
    // The second reads what the first kept, and its own first export is an
    // hour away: the point it serves is the kept one.
    let (node2, node2_addr) = fake_node().await;
    let mut again = config.clone();
    again.networks[0].rpc_url = format!("http://{node2_addr}/");
    let second = satd_site::start(&again).await.unwrap();
    let body = wait_for(second.addr, "/api/v1/regtest/network/history", |_, b| {
        b.contains("\"t\":")
    })
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["points"].as_array().unwrap().len(), 1);
    assert!(node2.exports.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_export_with_a_clearnet_address_is_never_kept_or_served() {
    let (node, node_addr) = fake_node().await;
    node.export.store(1, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&with_history(node_addr, dir.path()))
        .await
        .unwrap();
    // Wait until the export has been asked for and refused.
    for _ in 0..200 {
        if !node.exports.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (status, _, body) = get(gw.addr, "/api/v1/regtest/network/history").await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["points"], json!([]), "{body}");
    let exports = dir.path().join("data/regtest/exports");
    assert_eq!(std::fs::read_dir(&exports).unwrap().count(), 0);
    assert!(!dir.path().join("data/regtest/series.json").exists());
    let address = PLANTED.split(':').next().unwrap();
    for path in [
        "/api/v1/regtest/network/history",
        "/api/v1/regtest/network",
        "/api/v1/regtest/status",
    ] {
        let (_, _, body) = get(gw.addr, path).await;
        assert!(!body.contains(address), "{path}: {body}");
    }
}

#[tokio::test]
async fn without_an_export_token_no_history_is_kept_and_none_is_asked() {
    let (node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let (_, _, body) = get(gw.addr, "/api/v1/regtest/network/history").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["kept"], false);
    assert_eq!(v["points"], json!([]));
    assert!(node.exports.lock().unwrap().is_empty());
    assert_eq!(get(gw.addr, "/api/v1/nonet/network/history").await.0, 404);
}

#[tokio::test]
async fn requests_do_not_reach_the_node() {
    let (node, node_addr) = fake_node().await;
    let mut config = config(node_addr);
    // One poll at start, then none for the length of the test.
    config.networks[0].poll_secs = 3600;
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;

    let before = node.calls.lock().unwrap().len();
    for _ in 0..50 {
        let (status, _, _) = get(gw.addr, "/api/v1/regtest/status").await;
        assert_eq!(status, 200);
    }
    assert_eq!(node.calls.lock().unwrap().len(), before);
}

#[tokio::test]
async fn a_node_outage_serves_the_last_snapshot_marked_stale() {
    let (node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    assert_eq!(get(gw.addr, "/readyz").await.0, 200);

    node.down.store(true, Ordering::SeqCst);
    let body = wait_for(gw.addr, "/api/v1/regtest/status", |s, b| {
        s == 200 && b.contains("\"stale\":true")
    })
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["node"]["height"], 150, "the last answer is kept");
    assert_eq!(get(gw.addr, "/readyz").await.0, 503);
    assert_eq!(get(gw.addr, "/healthz").await.0, 200);

    node.height.store(151, Ordering::SeqCst);
    node.down.store(false, Ordering::SeqCst);
    let body = wait_for(gw.addr, "/api/v1/regtest/status", |s, b| {
        s == 200 && b.contains("\"stale\":false")
    })
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["node"]["height"], 151);
}

#[tokio::test]
async fn before_the_node_answers_status_is_503_and_not_ready() {
    let (node, node_addr) = fake_node().await;
    node.down.store(true, Ordering::SeqCst);
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    // Wait until the first poll has been made and failed.
    for _ in 0..200 {
        if !node.calls.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let (status, _, body) = get(gw.addr, "/api/v1/regtest/status").await;
    assert_eq!(status, 503, "{body}");
    assert_eq!(get(gw.addr, "/readyz").await.0, 503);
}

#[tokio::test]
async fn over_the_limit_is_429_with_retry_after_and_health_is_not_charged() {
    let (_node, node_addr) = fake_node().await;
    let mut config = config(node_addr);
    config.limits.page = Bucket::per_minute(1, 3);
    let gw = satd_site::start(&config).await.unwrap();

    let mut statuses = Vec::new();
    for _ in 0..5 {
        statuses.push(get(gw.addr, "/api/v1/networks").await.0);
    }
    assert_eq!(statuses, [200, 200, 200, 429, 429]);

    let (status, headers, body) = get(gw.addr, "/api/v1/networks").await;
    assert_eq!(status, 429);
    let retry: u64 = headers["retry-after"].to_str().unwrap().parse().unwrap();
    assert!((1..=60).contains(&retry), "retry-after {retry}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["retry_after_secs"], retry);

    // Health checks are outside the limit.
    for _ in 0..10 {
        assert_eq!(get(gw.addr, "/healthz").await.0, 200);
    }
}

#[tokio::test]
async fn unknown_network_and_unknown_endpoint_are_404_json() {
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    let (status, _, body) = get(gw.addr, "/api/v1/main/status").await;
    assert_eq!(status, 404);
    assert!(body.contains("no such network"), "{body}");
    let (status, _, body) = get(gw.addr, "/api/v1/regtest/getcrawlnodes").await;
    assert_eq!(status, 404);
    assert!(body.contains("no such endpoint"), "{body}");
    let (status, headers, body) = get(gw.addr, "/api/v1/networks").await;
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"networks":["regtest"],"onion":null}"#);
    assert_eq!(headers["x-content-type-options"], "nosniff");
}

#[tokio::test]
async fn the_cookie_is_read_on_every_call() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let cookie = dir.path().join(".cookie");
    std::fs::write(&cookie, "__cookie__:first\n").unwrap();
    let mut config = config(node_addr);
    config.networks[0].rpc_cookie_file = Some(cookie.clone());
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    // base64("__cookie__:first")
    let first = "Basic X19jb29raWVfXzpmaXJzdA==";
    assert!(
        node.authorizations
            .lock()
            .unwrap()
            .iter()
            .all(|a| a == first)
    );

    // The node restarts and writes a new cookie; the gateway is not restarted.
    std::fs::write(&cookie, "__cookie__:second\n").unwrap();
    let second = "Basic X19jb29raWVfXzpzZWNvbmQ=";
    for _ in 0..200 {
        if node
            .authorizations
            .lock()
            .unwrap()
            .iter()
            .any(|a| a == second)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the new cookie was never presented");
}

#[tokio::test]
async fn a_bearer_token_file_is_presented() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let token = dir.path().join("token");
    std::fs::write(&token, "s3cret\n").unwrap();
    let mut config = config(node_addr);
    config.networks[0].rpc_token_file = Some(token);
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    assert!(
        node.authorizations
            .lock()
            .unwrap()
            .iter()
            .all(|a| a == "Bearer s3cret")
    );
}

/// A small built frontend: the same files and markers `web/` builds, for
/// one prefixed network (regtest) and the root.
fn fixture_frontend() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let page = |name: &str| {
        format!(
            r#"<!doctype html><html data-served="__SATD_served__"><title>{name}</title>
<p data-fresh="__SATD_fresh__">block <b>__SATD_height__</b> with __SATD_peers__, up __SATD_uptime__</p>
<p data-named="__SATD_named__">by __SATD_operator__; methods __SATD_methods__</p>
<script type="application/json" id="satd-data">__SATD_data__</script></html>"#
        )
    };
    for (file, name) in [
        ("index.html", "main home"),
        ("about.html", "main about"),
        ("regtest.html", "regtest home"),
        ("404.html", "not found"),
    ] {
        std::fs::write(dir.path().join(file), page(name)).unwrap();
    }
    std::fs::create_dir_all(dir.path().join("regtest")).unwrap();
    std::fs::write(dir.path().join("regtest/about.html"), page("regtest about")).unwrap();
    std::fs::create_dir_all(dir.path().join("_app/immutable")).unwrap();
    std::fs::write(dir.path().join("_app/immutable/app.js"), "console.log(1)").unwrap();
    std::fs::write(dir.path().join("favicon.svg"), "<svg/>").unwrap();
    std::fs::write(dir.path().join("LICENSE"), "MIT").unwrap();
    dir
}

fn no_redirects() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn embedded(body: &str) -> Value {
    let start = body.find(r#"id="satd-data">"#).unwrap() + r#"id="satd-data">"#.len();
    let end = start + body[start..].find("</script>").unwrap();
    serde_json::from_str(&body[start..end]).unwrap()
}

#[tokio::test]
async fn a_page_is_sent_with_its_markers_filled_from_the_cache() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = config(node_addr);
    config.static_dir = Some(dir.path().to_owned());
    config.site.operator = Some("Example <Ops>".into());
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;

    let (status, headers, body) = get(gw.addr, "/regtest").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "text/html; charset=utf-8");
    assert_eq!(headers["cache-control"], "no-cache");
    assert!(body.contains("<title>regtest home</title>"), "{body}");
    assert!(body.contains(r#"data-served="regtest""#), "{body}");
    assert!(body.contains(r#"data-fresh="live""#), "{body}");
    assert!(
        body.contains("block <b>150</b> with 10 peers, up 20 minutes"),
        "{body}"
    );
    assert!(body.contains("by Example &lt;Ops&gt;"), "{body}");
    assert!(
        body.contains(
            "methods getblockchaininfo, getnetworkinfo, uptime, getcrawlinfo, dumpcrawlsnapshot, checkcrawlnode, getblockhash, getnapreport"
        ),
        "{body}"
    );
    assert!(!body.contains("__SATD_"), "{body}");
    // What the node said beyond the projected fields is not in the page.
    assert!(
        !body.contains("203.0.113.7") && !body.contains("internal warning"),
        "{body}"
    );

    let data = embedded(&body).await;
    assert_eq!(data["network"], "regtest");
    assert_eq!(data["networks"], json!(["regtest"]));
    assert_eq!(data["status"]["node"]["height"], 150);
    assert_eq!(data["site"]["operator"], "Example <Ops>");

    let (status, _, body) = get(gw.addr, "/regtest/about").await;
    assert_eq!(status, 200);
    assert!(body.contains("<title>regtest about</title>"), "{body}");
}

#[tokio::test]
async fn a_page_before_the_node_answers_says_so() {
    let (node, node_addr) = fake_node().await;
    node.down.store(true, Ordering::SeqCst);
    let dir = fixture_frontend();
    let mut config = config(node_addr);
    config.static_dir = Some(dir.path().to_owned());
    let gw = satd_site::start(&config).await.unwrap();
    let (status, _, body) = get(gw.addr, "/regtest").await;
    assert_eq!(status, 200);
    assert!(body.contains(r#"data-fresh="none""#), "{body}");
    assert!(body.contains("block <b></b>"), "{body}");
    assert!(embedded(&body).await["status"].is_null());
}

#[tokio::test]
async fn a_built_page_is_never_sent_unfilled() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = config(node_addr);
    config.static_dir = Some(dir.path().to_owned());
    let gw = satd_site::start(&config).await.unwrap();
    for path in [
        "/index.html",
        "/regtest.html",
        "/regtest/about.html",
        "/404.html",
        "/nope",
        "/regtest/nope",
        "/signet",
        // The file server decodes escapes; the page check must too.
        "/index%2ehtml",
        "/index%2Ehtml",
        "/regtest%2fabout.html",
        "/INDEX.HTML",
        "/bad%zz",
    ] {
        let (status, _, body) = get(gw.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(body.contains("<title>not found</title>"), "{path}: {body}");
        assert!(!body.contains("__SATD_"), "{path}: {body}");
    }
    // An API miss is JSON, not the page, under any version. `/api` itself
    // is a page's path: without the page, it is the page's miss.
    let (status, _, body) = get(gw.addr, "/api").await;
    assert_eq!(status, 404);
    assert!(body.contains("<title>not found</title>"), "{body}");
    for path in ["/api/v1/nope", "/api/v2/regtest/status"] {
        let (status, _, body) = get(gw.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(body.starts_with('{'), "{path}: {body}");
    }
}

#[tokio::test]
async fn the_root_goes_to_the_first_network_when_mainnet_is_not_served() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = config(node_addr);
    config.static_dir = Some(dir.path().to_owned());
    let gw = satd_site::start(&config).await.unwrap();
    let client = no_redirects();
    for (from, to) in [
        ("/", "/regtest"),
        ("/about", "/regtest/about"),
        ("/regtest/", "/regtest"),
        ("/regtest/about/", "/regtest/about"),
    ] {
        let r = client
            .get(format!("http://{}{from}", gw.addr))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 302, "{from}");
        assert_eq!(r.headers()["location"], to, "{from}");
    }
}

#[tokio::test]
async fn the_apps_files_are_served_and_cached() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = config(node_addr);
    config.static_dir = Some(dir.path().to_owned());
    let gw = satd_site::start(&config).await.unwrap();
    let (status, headers, body) = get(gw.addr, "/_app/immutable/app.js").await;
    assert_eq!((status, body.as_str()), (200, "console.log(1)"));
    assert_eq!(
        headers["cache-control"],
        "public, max-age=31536000, immutable"
    );
    let (status, headers, _) = get(gw.addr, "/favicon.svg").await;
    assert_eq!(status, 200);
    assert_eq!(headers["cache-control"], "public, max-age=300");
    let (status, _, body) = get(gw.addr, "/_app/immutable/gone.js").await;
    assert_eq!(status, 404);
    assert!(body.contains("<title>not found</title>"), "{body}");
    // A file without an extension is served like any other.
    let (status, _, body) = get(gw.addr, "/LICENSE").await;
    assert_eq!((status, body.as_str()), (200, "MIT"));
    // A directory is a plain miss, not a listing or a redirect.
    let r = no_redirects()
        .get(format!("http://{}/_app", gw.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);
    assert!(r.text().await.unwrap().contains("<title>not found</title>"));
}

#[tokio::test]
async fn pages_are_charged_to_the_client_and_files_are_not() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = config(node_addr);
    config.static_dir = Some(dir.path().to_owned());
    config.limits.page = Bucket::per_minute(1, 2);
    config.limits.idle_secs = 120;
    let gw = satd_site::start(&config).await.unwrap();
    for _ in 0..5 {
        assert_eq!(get(gw.addr, "/_app/immutable/app.js").await.0, 200);
    }
    assert_eq!(get(gw.addr, "/regtest").await.0, 200);
    assert_eq!(get(gw.addr, "/regtest/about").await.0, 200);
    let (status, headers, _) = get(gw.addr, "/regtest").await;
    assert_eq!(status, 429);
    assert!(headers.contains_key("retry-after"));
    // Every rendered miss is charged too: a missing file, a template asked
    // for by name, and a path whose escapes do not decode.
    for path in ["/nope.js", "/index.html", "/x%zz"] {
        assert_eq!(get(gw.addr, path).await.0, 429, "{path}");
    }
}

/// The real build, when CI has made one: every page it holds is sent with
/// no marker left and with its data readable.
#[tokio::test]
async fn the_built_frontend_is_filled_in_on_every_page() {
    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run this test");
        return;
    };
    let (_node, node_addr) = fake_node().await;
    let mut config = config(node_addr);
    config.static_dir = Some(build.into());
    config.check_files().unwrap();
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    for path in [
        "/regtest",
        "/regtest/about",
        "/regtest/network",
        "/regtest/network/method",
        "/regtest/network/software",
        "/regtest/network/transport",
        "/regtest/network/networks",
        "/regtest/network/countries",
        "/regtest/network/check",
        "/regtest/network/archive",
        "/regtest/network/api",
        "/regtest/api",
        "/regtest/network/nodes",
        "/regtest/nap",
        "/regtest/nap/attest",
        "/regtest/nap/bip_xyz.support",
        "/nope",
    ] {
        let (status, _, body) = get(gw.addr, path).await;
        assert_eq!(status, if path == "/nope" { 404 } else { 200 }, "{path}");
        assert!(!body.contains("__SATD_"), "{path}: {body}");
        assert_eq!(embedded(&body).await["network"], "regtest", "{path}");
        assert!(body.contains(r#"data-served="regtest""#), "{path}");
    }
    // The root's API page is at /api, beside the JSON under /api/v1 (here,
    // without mainnet, it leads to regtest's), and a miss under /api/ is
    // still the API's JSON miss.
    let (status, headers, body) = get(gw.addr, "/api").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(headers["content-type"], "text/html; charset=utf-8");
    assert!(body.contains("The site’s API"), "{body}");
    assert!(!body.contains("__SATD_"), "{body}");
    let response = no_redirects()
        .get(format!("http://{}/api/", gw.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 302);
    assert_eq!(response.headers()["location"], "/api");
    let (status, _, body) = get(gw.addr, "/api/v2/regtest/status").await;
    assert_eq!(status, 404);
    assert!(body.starts_with('{'), "{body}");
    let (_, _, home) = get(gw.addr, "/regtest").await;
    assert!(home.contains(r#">150</span>"#), "{home}");
    // The countries' rows are in the page, for a visitor with script off.
    let (_, _, countries) = get(gw.addr, "/regtest/network/countries").await;
    assert!(countries.contains(r#"data-co="ready""#), "{countries}");
    assert!(
        countries.contains(r#"<span class="cc">ZZ</span>"#),
        "{countries}"
    );
    // No check token: the check page says the site offers none.
    let (_, _, check) = get(gw.addr, "/regtest/network/check").await;
    assert!(check.contains(r#"data-offered="no""#), "{check}");
    assert!(home.contains("10 peers"), "{home}");
    // The survey's numbers are in the page itself, for a visitor with
    // script off.
    let (_, _, network) = get(gw.addr, "/regtest/network").await;
    assert!(network.contains(r#"data-crawl="counting""#), "{network}");
    // This gateway keeps no history: the page says so to its styles.
    assert!(network.contains(r#"data-history="no""#), "{network}");
    // One that keeps it says so, and its page embeds the flag for the app.
    let dir = tempfile::tempdir().unwrap();
    let mut kept = with_history(node_addr, dir.path());
    kept.static_dir = config.static_dir.clone();
    let gw_kept = satd_site::start(&kept).await.unwrap();
    // Kept once its task has read what is kept.
    let kept_page = wait_for(gw_kept.addr, "/regtest/network", |_, b| {
        b.contains(r#"data-history="yes""#)
    })
    .await;
    assert_eq!(embedded(&kept_page).await["history"], true);
    // The new pages are filled from the export for a visitor with script
    // off: the tables' rows are in the HTML.
    let software = wait_for(gw_kept.addr, "/regtest/network/software", |_, b| {
        b.contains(r#"data-bd="ready""#)
    })
    .await;
    assert!(software.contains(">Bitcoin Core<"), "{software}");
    assert!(!software.contains("__SATD_"), "{software}");
    let (_, _, networks) = get(gw_kept.addr, "/regtest/network/networks").await;
    assert!(networks.contains(r#"data-bd="ready""#), "{networks}");
    let (_, _, transport) = get(gw_kept.addr, "/regtest/network/transport").await;
    assert!(transport.contains(r#"data-bd="ready""#), "{transport}");
    // The archive's rows are in the page, each linking its export, and the
    // list is embedded for the app; no other page embeds it.
    let archive = wait_for(gw_kept.addr, "/regtest/network/archive", |_, b| {
        b.contains(r#"data-ar="ready""#)
    })
    .await;
    assert!(
        archive.contains(r#"<a href="/api/v1/regtest/network/snapshots/"#),
        "{archive}"
    );
    assert_eq!(
        embedded(&archive).await["archive"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(embedded(&software).await.get("archive").is_none());
    let (_, _, no_archive) = get(gw.addr, "/regtest/network/archive").await;
    assert!(no_archive.contains(r#"data-ar="none""#), "{no_archive}");
    // The API page states the limits in force.
    let (_, _, api) = get(gw.addr, "/regtest/network/api").await;
    assert!(api.contains("6,000 a minute, 1,000 at once"), "{api}");
    assert!(api.contains("sat-cli getcrawlinfo"), "{api}");
    // The site's API page states every limit, the MCP ones too, and the
    // JSON under it is still JSON.
    let (status, _, site_api) = get(gw.addr, "/regtest/api").await;
    assert_eq!(status, 200);
    for words in [
        "6,000 a minute, 1,000 at once",
        "1 an hour, 1 at once",
        "30 a minute, 30 at once",
        "600 a minute, 300 at once",
        "sat-cli -regtest getnapreport",
    ] {
        assert!(site_api.contains(words), "{words}: {site_api}");
    }
    let (status, headers, networks) = get(gw.addr, "/api/v1/networks").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "application/json");
    assert!(networks.contains("regtest"), "{networks}");
    // Without the export: the pages say so.
    let (_, _, plain) = get(gw.addr, "/regtest/network/software").await;
    assert!(plain.contains(r#"data-bd="none""#), "{plain}");
    assert!(network.contains("21,000"), "{network}");
    // v2 and v1: 9,000 of 21,000.
    assert!(network.contains("42.9%"), "{network}");
    // The counts are tables, and each note is text in the page that its
    // row's label points at, for touch screens and screen readers.
    assert_eq!(network.matches("<table").count(), 4, "{network}");
    assert!(
        network.contains(r#"aria-describedby="transport-note-tr_v2_only""#),
        "{network}"
    );
    assert!(
        network.contains(r#"<li id="transport-note-tr_v2_only""#),
        "{network}"
    );
    assert!(
        network.contains(r#"<th scope="col" class="num"#),
        "{network}"
    );
    assert!(!network.contains("knotsnext"), "{network}");
    let (_, _, method) = get(gw.addr, "/regtest/network/method").await;
    assert!(method.contains("/satd:0.8.0(crawler)/"), "{method}");
}

/// A download of `path`: its status, headers and body as read, with no
/// decoding.
async fn download(addr: SocketAddr, path: &str, gzip: bool) -> (u16, HeaderMap, Vec<u8>) {
    let mut request = reqwest::Client::new().get(format!("http://{addr}{path}"));
    if gzip {
        request = request.header("accept-encoding", "gzip");
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.bytes().await.unwrap().to_vec())
}

fn gunzip(bytes: &[u8]) -> String {
    let mut out = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(bytes), &mut out).unwrap();
    out
}

#[tokio::test]
async fn the_archive_lists_and_serves_each_kept_export() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let gw = satd_site::start(&with_history(node_addr, dir.path()))
        .await
        .unwrap();
    let body = wait_for(gw.addr, "/api/v1/regtest/network/snapshots", |_, b| {
        b.contains("\"count\":1")
    })
    .await;
    let list: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(list["kept"], true);
    assert!(list["next"].is_null() && list["previous"].is_null());
    let entry = &list["results"][0];
    let t = entry["timestamp"].as_u64().unwrap();
    assert_eq!(entry["total_nodes"], 3);
    assert_eq!(entry["latest_height"], 150);
    assert!(entry["size_bytes"].as_u64().unwrap() > 0);
    let url = entry["url"].as_str().unwrap();
    assert_eq!(url, format!("/api/v1/regtest/network/snapshots/{t}"));

    // Plain JSON for a client that does not take gzip, in Bitnodes' shape.
    let (status, headers, plain) = download(gw.addr, url, false).await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "application/json");
    assert!(!headers.contains_key("content-encoding"));
    assert_eq!(headers["vary"], "accept-encoding");
    let export: Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(export["timestamp"], t);
    assert_eq!(export["total_nodes"], 3);
    assert_eq!(export["satd"]["export"], "keyed");
    let nodes = export["nodes"].as_object().unwrap();
    assert_eq!(nodes.len(), 3);
    for (key, fields) in nodes {
        assert!(key.len() == 32 || key.ends_with(".onion"), "{key}");
        assert_eq!(fields.as_array().unwrap().len(), 14, "{key}");
    }
    // Gzip-encoded for one that does: the same JSON.
    let (status, headers, gz) = download(gw.addr, url, true).await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-encoding"], "gzip");
    let unzipped: Value = serde_json::from_str(&gunzip(&gz)).unwrap();
    assert_eq!(unzipped, export);
    // A refusal of gzip is honoured.
    let refused = reqwest::Client::new()
        .get(format!("http://{}{url}", gw.addr))
        .header("accept-encoding", "gzip;q=0")
        .send()
        .await
        .unwrap();
    assert!(!refused.headers().contains_key("content-encoding"));

    // Anything else under the archive is a miss.
    for miss in [
        format!("/api/v1/regtest/network/snapshots/{}", t + 1),
        format!("/api/v1/regtest/network/snapshots/+{t}"),
        "/api/v1/regtest/network/snapshots/latest".to_owned(),
        format!("/api/v1/nonet/network/snapshots/{t}"),
        "/api/v1/nonet/network/snapshots".to_owned(),
    ] {
        assert_eq!(get(gw.addr, &miss).await.0, 404, "{miss}");
    }
}

#[tokio::test]
async fn without_an_export_token_the_archive_is_empty() {
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let (status, _, body) = get(gw.addr, "/api/v1/regtest/network/snapshots").await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["kept"], false);
    assert_eq!(v["count"], 0);
    assert_eq!(
        get(gw.addr, "/api/v1/regtest/network/snapshots/1").await.0,
        404
    );
}

#[tokio::test]
async fn downloads_are_charged_per_client_and_for_everyone() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    for sub in ["a", "b"] {
        std::fs::create_dir_all(dir.path().join(sub)).unwrap();
    }
    // One download per client.
    let mut per_client = with_history(node_addr, dir.path().join("a").as_path());
    per_client.limits.download = Bucket::per_minute(1, 1);
    // One for everyone, and plenty per client.
    let mut shared = with_history(node_addr, dir.path().join("b").as_path());
    shared.limits.download = Bucket::per_minute(6000, 1000);
    shared.limits.download_global = Bucket::per_minute(1, 1);
    for config in [per_client, shared] {
        let gw = satd_site::start(&config).await.unwrap();
        let body = wait_for(gw.addr, "/api/v1/regtest/network/snapshots", |_, b| {
            b.contains("\"count\":1")
        })
        .await;
        let list: Value = serde_json::from_str(&body).unwrap();
        let url = list["results"][0]["url"].as_str().unwrap().to_owned();
        assert_eq!(get(gw.addr, &url).await.0, 200);
        let (status, headers, _) = get(gw.addr, &url).await;
        assert_eq!(status, 429);
        assert!(headers.contains_key("retry-after"));
        // The list and a miss are not downloads.
        assert_eq!(
            get(gw.addr, "/api/v1/regtest/network/snapshots").await.0,
            200
        );
        assert_eq!(
            get(gw.addr, "/api/v1/regtest/network/snapshots/1").await.0,
            404
        );
    }
}

/// Every route of the survey, with a clearnet address planted wherever the
/// node could put one: its own addresses, the crawl's proxy and bind, and a
/// node listed by its address in the export. The address is in no answer.
#[tokio::test]
async fn no_survey_route_carries_a_planted_address() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = with_history(node_addr, dir.path());
    config.networks[0].crawl_poll_secs = 1;
    // Not a value an operator may set: an export a second, so that one is
    // kept before the planted ones and several planted ones are refused.
    config.networks[0].crawl_export_secs = 1;
    if let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") {
        config.static_dir = Some(build.into());
    }
    let check_token = dir.path().join("check.token");
    std::fs::write(&check_token, "check-secret\n").unwrap();
    config.networks[0].crawl_check_token_file = Some(check_token);
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/network/snapshots", |_, b| {
        b.contains("\"count\":1")
    })
    .await;
    node.plant.store(true, Ordering::SeqCst);
    node.export.store(1, Ordering::SeqCst);
    let asked = node.exports.lock().unwrap().len();
    for _ in 0..200 {
        if node.exports.lock().unwrap().len() >= asked + 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(node.exports.lock().unwrap().len() >= asked + 2);
    // The planted crawl answer has been polled too.
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let address = PLANTED.split(':').next().unwrap();
    let mut routes: Vec<String> = [
        "/api/v1/networks",
        "/api/v1/regtest/status",
        "/api/v1/regtest/network",
        "/api/v1/regtest/network/history",
        "/api/v1/regtest/network/breakdown",
        "/api/v1/regtest/network/snapshots",
        "/api/v1/regtest/network/nodes",
        "/api/v1/regtest/network/nodes?network=ipv4",
        "/api/v1/regtest/network/nodes?ua=Satoshi&page=2",
        "/api/v1/regtest/nap",
        "/api/v1/regtest/nap/keys/bip_xyz.support",
    ]
    .iter()
    .map(|r| (*r).to_owned())
    .collect();
    let (_, _, list) = get(gw.addr, "/api/v1/regtest/network/snapshots").await;
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["count"], 1, "the planted exports were not kept");
    for entry in list["results"].as_array().unwrap() {
        routes.push(entry["url"].as_str().unwrap().to_owned());
    }
    // Every node the explorer lists, by its JSON and, with a build, its page.
    let (_, _, nodes) = get(gw.addr, "/api/v1/regtest/network/nodes").await;
    let nodes: Value = serde_json::from_str(&nodes).unwrap();
    let ids: Vec<String> = nodes["list"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 3, "{nodes}");
    for id in &ids {
        routes.push(format!("/api/v1/regtest/network/nodes/{id}"));
        if config.static_dir.is_some() {
            routes.push(format!("/regtest/network/nodes/{id}"));
        }
    }
    // The address itself is no node's name: a miss, and not echoed.
    for path in [
        format!("/api/v1/regtest/network/nodes/{PLANTED}"),
        format!("/api/v1/regtest/network/nodes/{address}"),
    ] {
        let (status, _, body) = get(gw.addr, &path).await;
        assert_eq!(status, 404, "{path}");
        assert!(!body.contains(address), "{path}: {body}");
    }
    if config.static_dir.is_some() {
        for page in [
            "",
            "/about",
            "/network",
            "/network/method",
            "/network/software",
            "/network/transport",
            "/network/networks",
            "/network/countries",
            "/network/check",
            "/network/archive",
            "/network/api",
            "/network/nodes",
            "/network/nodes?network=ipv4",
            "/nap",
            "/nap/attest",
            "/nap/bip_xyz.support",
            "/nap/a%2Fb%20%3Cc%3E",
        ] {
            routes.push(format!("/regtest{page}"));
        }
        // The check shows the address a visitor gives back to them, in the
        // page answering their form: no other address is in it (the
        // node's own, the crawl's proxy), and the address given is in no
        // other answer, checked below with the planted one.
        let (status, _, answer) = post_check(gw.addr, CHECKED, &[]).await;
        assert_eq!(status, 200, "{answer}");
        assert!(answer.contains(r#"data-ck="answer""#), "{answer}");
        assert!(answer.contains(CHECKED), "{answer}");
        assert!(!answer.contains(address), "{answer}");
    }
    for route in &routes {
        for gzip in [false, true] {
            let (status, headers, body) = download(gw.addr, route, gzip).await;
            assert_eq!(status, 200, "{route}");
            let text = if headers.get("content-encoding").is_some_and(|e| e == "gzip") {
                gunzip(&body)
            } else {
                String::from_utf8(body).unwrap()
            };
            assert!(!text.contains(address), "{route}: {text}");
            assert!(!text.contains(CHECKED), "{route}: {text}");
        }
    }
    // Nor anything the gateway keeps on disk.
    for entry in std::fs::read_dir(dir.path().join("data/regtest/exports")).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        assert!(!gunzip(&bytes).contains(address));
    }
}

/// The node explorer: each node's JSON has the fields its row in the keyed
/// export has, an onion is found by its address, and the list filters.
#[tokio::test]
async fn a_nodes_page_has_its_rows_fields_and_an_onion_is_found_by_its_address() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = with_history(node_addr, dir.path());
    let build = std::env::var_os("SATD_SITE_WEB_BUILD");
    if let Some(build) = &build {
        config.static_dir = Some(build.into());
    }
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/network/nodes", |_, b| {
        b.contains("\"matched\":3")
    })
    .await;
    let export = keyed_export(false);
    for (id, row) in export["nodes"].as_object().unwrap() {
        let (status, _, body) = get(gw.addr, &format!("/api/v1/regtest/network/nodes/{id}")).await;
        assert_eq!(status, 200, "{id}: {body}");
        let v: Value = serde_json::from_str(&body).unwrap();
        let got = &v["node"]["current"];
        let s = &row[13];
        assert_eq!(got["id"], json!(id));
        assert_eq!(got["protocol_version"], row[0]);
        assert_eq!(got["user_agent"], row[1]);
        assert_eq!(got["services"], row[3]);
        assert_eq!(got["height"], row[4]);
        assert_eq!(got["asn"], row[11]);
        assert_eq!(got["network"], s["network"]);
        assert_eq!(got["port"], s["port"]);
        assert_eq!(got["transport"], s["transport"]);
        assert_eq!(got["v2_advertised"], s["v2_advertised"]);
        assert_eq!(got["implementation"], s["family"]);
        assert_eq!(got["confidence"], s["confidence"]);
        assert_eq!(got["last_seen"], s["last_seen"]);
        // The history is kept, said with the node.
        assert_eq!(v["kept"], true);
        // Listed in the one kept export.
        assert_eq!(v["node"]["seen_in"], 1);
        assert_eq!(v["node"]["history"][0]["seen"], true);
    }
    let onion = "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion";
    let (_, _, list) = get(gw.addr, "/api/v1/regtest/network/nodes?network=onion").await;
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["list"]["matched"], 1);
    assert_eq!(list["list"]["nodes"][0]["id"], onion);
    assert_eq!(list["list"]["filters"]["network"], "onion");
    // Not a node's name, or a name no kept export lists: a 404.
    for id in ["nope", "0123456789abcdef0123456789abcdef", "x.onion"] {
        let (status, _, _) = get(gw.addr, &format!("/api/v1/regtest/network/nodes/{id}")).await;
        assert_eq!(status, 404, "{id}");
    }
    // A name no kept export lists says the history is kept: the node is
    // unknown, not the network without a history.
    let (_, _, body) = get(
        gw.addr,
        "/api/v1/regtest/network/nodes/0123456789abcdef0123456789abcdef",
    )
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["kept"], true, "{body}");
    let Some(_) = build else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; the pages were not checked");
        return;
    };
    // The onion's page, by its address, with its fields in the HTML.
    let (status, _, page) = get(gw.addr, &format!("/regtest/network/nodes/{onion}")).await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(r#"data-nd="current""#), "{page}");
    assert!(page.contains("Tor onion"), "{page}");
    assert!(page.contains("/Satoshi:32.1.0/"), "{page}");
    assert!(page.contains("satd (high)"), "{page}");
    assert!(!page.contains("__SATD_"), "{page}");
    assert_eq!(embedded(&page).await["node"]["id"], onion);
    // The list's rows are in its page, filtered by its query, script or not.
    let (_, _, listed) = get(gw.addr, "/regtest/network/nodes?network=ipv6").await;
    assert!(listed.contains(r#"data-nl="ready""#), "{listed}");
    assert!(
        listed.contains("ffeeddccbbaa99887766554433221100"),
        "{listed}"
    );
    assert!(
        !listed.contains("00112233445566778899aabbccddeeff"),
        "{listed}"
    );
    assert!(
        listed.contains(r#"<option value="ipv6" selected>"#),
        "{listed}"
    );
    // Its JSON link is the same list, filters and all.
    assert!(
        listed.contains(r#"href="/api/v1/regtest/network/nodes?network=ipv6""#),
        "{listed}"
    );
    // A name that is not a node's, and the built page at its own name.
    for path in [
        "/regtest/network/nodes/node",
        "/regtest/network/nodes/nope",
        "/regtest/network/nodes/0123456789abcdef0123456789abcdef",
    ] {
        let (status, _, body) = get(gw.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(!body.contains("__SATD_"), "{path}");
    }
    // Mainnet is not served here: its node pages go to the first network's,
    // as every other mainnet page does.
    let response = no_redirects()
        .get(format!("http://{}/network/nodes/{onion}", gw.addr))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 302);
    assert_eq!(
        response.headers()["location"],
        format!("/regtest/network/nodes/{onion}").as_str()
    );
}

/// A built frontend with the one page the check answers on, carrying the
/// check's markers, so the check's tests run without a build.
fn check_frontend() -> tempfile::TempDir {
    let dir = fixture_frontend();
    std::fs::create_dir_all(dir.path().join("regtest/network")).unwrap();
    std::fs::write(
        dir.path().join("regtest/network/check.html"),
        r#"<!doctype html><html data-served="__SATD_served__"><title>check</title>
<article data-offered="__SATD_ck_offered__" data-ck="__SATD_ck_state__" data-reason="__SATD_ck_reason__" data-record="__SATD_ck_record__">
<form method="post"><input name="address" value="__SATD_ck_address__"></form>
<td class="addr">__SATD_ck_address__</td><td>__SATD_ck_id__</td><td>__SATD_ck_retry__</td><td>__SATD_ck_rec_ua__</td>
</article>
<script type="application/json" id="satd-data">__SATD_data__</script></html>"#,
    )
    .unwrap();
    dir
}

/// A gateway with the check offered for regtest, its frontend and its
/// token under `dir`.
fn with_check(node: SocketAddr, dir: &std::path::Path, frontend: &std::path::Path) -> Config {
    let token = dir.join("check.token");
    std::fs::write(&token, "check-secret\n").unwrap();
    let mut config = config(node);
    config.static_dir = Some(frontend.to_owned());
    config.networks[0].crawl_check_token_file = Some(token);
    config
}

/// Post the check form, with extra headers.
async fn post_check(
    addr: SocketAddr,
    address: &str,
    headers: &[(&str, &str)],
) -> (u16, HeaderMap, String) {
    let mut request = reqwest::Client::new()
        .post(format!("http://{addr}/regtest/network/check"))
        .form(&[("address", address)]);
    for (k, v) in headers {
        request = request.header(*k, *v);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    (status, headers, response.text().await.unwrap())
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

/// The plan's "done when": the check answers for a node on the visitor's
/// own address, with its record and ID, and nothing of it is logged at any
/// level. The visitor's address is taken from the socket.
#[tokio::test(flavor = "current_thread")]
async fn the_check_answers_for_the_visitors_own_node_and_logs_nothing() {
    let log = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(log.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = check_frontend();
    let gw = satd_site::start(&with_check(node_addr, dir.path(), frontend.path()))
        .await
        .unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;

    // The visitor's own node: the test connects from 127.0.0.1.
    let (status, headers, page) = post_check(gw.addr, "127.0.0.1:8333", &[]).await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(r#"data-ck="answer""#), "{page}");
    assert!(page.contains(r#"data-record="present""#), "{page}");
    assert!(
        page.contains(">3f0c00112233445566778899aabbccdd<"),
        "{page}"
    );
    // The comment an operator writes in their user agent is dropped.
    assert!(page.contains(">/Satoshi:32.1.0/<"), "{page}");
    assert!(!page.contains("my node"), "{page}");
    assert!(page.contains(r#"value="127.0.0.1:8333""#), "{page}");
    assert_eq!(headers["cache-control"], "private, no-store");
    let checks = node.checks.lock().unwrap().clone();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].0, json!(["127.0.0.1:8333", "127.0.0.1"]));
    // The check's own token, not the status poll's credential.
    assert_eq!(checks[0].1, "Bearer check-secret");

    // Someone else's address: the dial only, no record, no ID.
    let (status, _, page) = post_check(gw.addr, PLANTED, &[]).await;
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(r#"data-record="none""#), "{page}");
    assert!(!page.contains("3f0c00112233445566778899aabbccdd"), "{page}");
    assert_eq!(
        node.checks.lock().unwrap()[1].0,
        json!([PLANTED, "127.0.0.1"])
    );
    // A refusal says when to come back.
    let (_, _, page) = post_check(gw.addr, TOO_SOON, &[]).await;
    assert!(page.contains(r#"data-reason="too_soon""#), "{page}");
    assert!(page.contains(">6 minutes<"), "{page}");

    drop(_guard);
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let planted = PLANTED.split(':').next().unwrap();
    for absent in [planted, "127.0.0.1:8333", TOO_SOON, "3f0c0011"] {
        assert!(!log.contains(absent), "{absent} logged:\n{log}");
    }
}

/// A header the visitor sets does not name the requester: only a trusted
/// proxy's does.
#[tokio::test]
async fn the_requester_is_the_socket_unless_a_trusted_proxy_says_otherwise() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = check_frontend();
    let planted = PLANTED.split(':').next().unwrap();
    let forwarded = [("x-forwarded-for", planted)];

    let untrusted = satd_site::start(&with_check(node_addr, dir.path(), frontend.path()))
        .await
        .unwrap();
    let (_, _, page) = post_check(untrusted.addr, PLANTED, &forwarded).await;
    assert!(page.contains(r#"data-record="none""#), "{page}");
    assert_eq!(node.checks.lock().unwrap()[0].0[1], "127.0.0.1");

    let mut config = with_check(node_addr, dir.path(), frontend.path());
    config.trusted_proxies = vec!["127.0.0.1".parse().unwrap()];
    let behind_proxy = satd_site::start(&config).await.unwrap();
    let (_, _, page) = post_check(behind_proxy.addr, PLANTED, &forwarded).await;
    assert_eq!(node.checks.lock().unwrap()[1].0[1], planted);
    assert!(page.contains(r#"data-record="present""#), "{page}");
}

/// What the node is never asked: a form from another site, an address
/// that is not one, a network the site offers no check for, and a client
/// over its own limit.
#[tokio::test]
async fn a_check_the_gateway_refuses_never_reaches_the_node() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = check_frontend();
    let mut limited = with_check(node_addr, dir.path(), frontend.path());
    limited.limits.check = Bucket::per_minute(1, 1);
    let gw = satd_site::start(&limited).await.unwrap();

    for headers in [
        vec![("origin", "https://elsewhere.example")],
        vec![("sec-fetch-site", "cross-site")],
        vec![("sec-fetch-site", "same-site")],
        // Another site's page with a no-referrer policy: its Origin says
        // nothing, its Sec-Fetch-Site does.
        vec![("origin", "null"), ("sec-fetch-site", "cross-site")],
    ] {
        let (status, _, page) = post_check(gw.addr, "127.0.0.1", &headers).await;
        assert_eq!(status, 403, "{headers:?}");
        assert!(page.contains(r#"data-reason="cross_site""#), "{page}");
    }
    let (status, _, page) = post_check(gw.addr, r#"<script>"x"</script>"#, &[]).await;
    assert_eq!(status, 400);
    assert!(page.contains(r#"data-reason="invalid""#), "{page}");
    assert!(!page.contains("<script>\"x\""), "{page}");
    assert!(page.contains("&lt;script&gt;&quot;x&quot;"), "{page}");
    assert!(node.checks.lock().unwrap().is_empty());

    // This site's own form, as a browser sends it under the site's
    // no-referrer policy: asked.
    let same = [("origin", "null"), ("sec-fetch-site", "same-origin")];
    let (status, _, _) = post_check(gw.addr, "127.0.0.1", &same).await;
    assert_eq!(status, 200);
    // The client's one check is spent.
    let (status, headers, page) = post_check(gw.addr, "127.0.0.1", &same).await;
    assert_eq!(status, 429);
    assert!(headers.contains_key("retry-after"), "{headers:?}");
    assert!(page.contains(r#"data-reason="limited""#), "{page}");
    assert_eq!(node.checks.lock().unwrap().len(), 1);

    // No token: no check offered, and nothing asked.
    let plain = satd_site::start(&Config {
        static_dir: Some(frontend.path().to_owned()),
        ..config(node_addr)
    })
    .await
    .unwrap();
    let (_, _, page) = get(plain.addr, "/regtest/network/check").await;
    assert!(page.contains(r#"data-offered="no""#), "{page}");
    let (status, _, page) = post_check(plain.addr, "127.0.0.1", &[]).await;
    assert_eq!(status, 404);
    assert!(page.contains(r#"data-reason="not_offered""#), "{page}");
    assert_eq!(node.checks.lock().unwrap().len(), 1);
    // A POST anywhere else is not a check.
    let response = reqwest::Client::new()
        .post(format!("http://{}/regtest/network", gw.addr))
        .form(&[("address", "127.0.0.1")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 405);
}

/// A built frontend with NAP's pages: the overview, the page every key is
/// filled from, and the guide, with the markers `web/` builds them with.
fn nap_frontend() -> tempfile::TempDir {
    let dir = fixture_frontend();
    let shell = |name: &str, body: &str| {
        format!(
            r#"<!doctype html><html data-served="__SATD_served__"><title>{name}</title>{body}
<script type="application/json" id="satd-data">__SATD_data__</script></html>"#
        )
    };
    let overview = shell(
        "nap",
        r#"<article data-nap="__SATD_nap_state__" data-nap-fresh="__SATD_nap_fresh__" data-peers="__SATD_nap_peers_state__">
<p class="total">__SATD_nap_counting__ count at block __SATD_nap_height__; the node holds __SATD_nap_held__, invalid __SATD_nap_invalid__; UTXO set __SATD_nap_utxo__ BTC</p>
<p>__SATD_nap_peers__ of __SATD_nap_peers_total__ serve</p>
<div class="keys">__SATD_nap_key_rows__</div></article>"#,
    );
    let key = shell(
        "__SATD_nk_key__",
        r#"<article data-nk="__SATD_nk_state__"><h1>__SATD_nk_key__</h1>
<p>__SATD_nk_weight__ BTC in __SATD_nk_outpoints__ coins, __SATD_nk_coverage__; withdrawn __SATD_nk_wd_weight__ in __SATD_nk_wd_outpoints__</p>
<table><tbody>__SATD_nap_value_rows__</tbody></table>__SATD_nap_breakdowns__
<a href="__SATD_nk_json__">json</a></article>"#,
    );
    for prefix in ["", "regtest/"] {
        std::fs::create_dir_all(dir.path().join(format!("{prefix}nap"))).unwrap();
        std::fs::write(dir.path().join(format!("{prefix}nap.html")), &overview).unwrap();
        std::fs::write(dir.path().join(format!("{prefix}nap/key.html")), &key).unwrap();
        std::fs::write(
            dir.path().join(format!("{prefix}nap/attest.html")),
            shell("attest guide", "<p>how to attest</p>"),
        )
        .unwrap();
    }
    dir
}

/// Satoshis as the pages write bitcoin, worked out apart from the gateway:
/// grouped whole coins, then the fraction without trailing zeros.
fn btc_words(sat: u64) -> String {
    let whole = (sat / 100_000_000).to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let frac = format!("{:08}", sat % 100_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        grouped
    } else {
        format!("{grouped}.{frac}")
    }
}

/// Parts per million as an exact percentage.
fn ppm_words(n: u64) -> String {
    let frac = format!("{:04}", n % 10_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{}%", n / 10_000)
    } else {
        format!("{}.{frac}%", n / 10_000)
    }
}

/// Parts per million to a tenth of a percent, rounded half up.
fn share_words(n: u64) -> String {
    let tenths = (n * 2000 + 1_000_000) / 2_000_000;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

fn html_escaped(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn nap_config(node: SocketAddr) -> (Config, Option<tempfile::TempDir>) {
    let mut config = config(node);
    let fixture = match std::env::var_os("SATD_SITE_WEB_BUILD") {
        Some(build) => {
            config.static_dir = Some(build.into());
            None
        }
        None => {
            let dir = nap_frontend();
            config.static_dir = Some(dir.path().to_owned());
            Some(dir)
        }
    };
    (config, fixture)
}

/// The report page and each key's page show what `getnapreport` says on
/// the same node: every key, every value's weight, coins and share, each
/// key's coverage, the counts of attestations, and each value's buckets.
#[tokio::test]
async fn the_nap_pages_match_getnapreport_on_the_same_node() {
    let (_node, node_addr) = fake_node().await;
    let (config, _fixture) = nap_config(node_addr);
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/nap", |s, b| {
        s == 200 && b.contains(r#""state":"ready""#)
    })
    .await;
    let answer = nap_report();

    let (status, _, page) = get(gw.addr, "/regtest/nap").await;
    assert_eq!(status, 200);
    assert!(!page.contains("__SATD_"), "{page}");
    assert!(page.contains(r#"data-nap="ready""#), "{page}");
    // No crawl history kept: the peers serving NAP are not counted.
    assert!(page.contains(r#"data-peers="none""#), "{page}");
    for (field, words) in [
        ("counting", answer["counting"].to_string()),
        ("attestations", answer["attestations"].to_string()),
        ("height", answer["height"].to_string()),
    ] {
        assert!(page.contains(&words), "{field} {words}: {page}");
    }
    assert!(
        page.contains(&btc_words(answer["utxo_total_sat"].as_u64().unwrap())),
        "{page}"
    );
    // Heaviest key first, though the node lists keys by their bytes.
    let heavy = page.find("bip_xyz.support").unwrap();
    let light = page.find(&html_escaped("a/b <c>")).unwrap();
    assert!(heavy < light, "{page}");
    for key in answer["keys"].as_array().unwrap() {
        let name = key["key"].as_str().unwrap();
        assert!(page.contains(&html_escaped(name)), "{name}: {page}");
        let coins = key["outpoints"].as_u64().unwrap();
        let sum = format!(
            r#"<span class="num">{}</span> BTC in {coins} coin{}, <span class="num">{}</span> of the UTXO set."#,
            btc_words(key["weight_sat"].as_u64().unwrap()),
            if coins == 1 { "" } else { "s" },
            ppm_words(key["coverage_ppm"].as_u64().unwrap()),
        );
        assert!(page.contains(&sum), "{name}: {sum}: {page}");
        for value in key["values"].as_array().unwrap() {
            let row = format!(
                r#"<tr><th scope="row"><code>{}</code></th><td class="num">{}</td><td class="num">{}</td><td class="share">{}</td>"#,
                html_escaped(value["value"].as_str().unwrap()),
                btc_words(value["weight_sat"].as_u64().unwrap()),
                value["outpoints"],
                share_words(value["share_ppm"].as_u64().unwrap()),
            );
            assert!(page.contains(&row), "{name}: {row}: {page}");
        }
    }
    // Nothing of the node's answer that is not named: the peer it came from.
    assert!(!page.contains(PLANTED.split(':').next().unwrap()));
    let data = embedded(&page).await;
    assert_eq!(data["nap"]["report"]["counting"], answer["counting"]);
    assert!(data.get("nap_key").is_none());

    // The JSON has the same numbers, without the breakdowns.
    let (_, _, json) = get(gw.addr, "/api/v1/regtest/nap").await;
    let json: Value = serde_json::from_str(&json).unwrap();
    let report = &json["nap"]["report"];
    for field in [
        "height",
        "utxo_total_sat",
        "digest",
        "attestations",
        "invalid",
        "counting",
    ] {
        assert_eq!(report[field], answer[field], "{field}");
    }
    assert_eq!(report["keys"][0]["key"], "bip_xyz.support");
    assert!(report["keys"][0]["values"][0].get("breakdowns").is_none());
    assert!(json["peers"].is_null());

    // A key's page: each value's numbers, and each bucket of its breakdowns.
    let (status, _, key_page) = get(gw.addr, "/regtest/nap/bip_xyz.support").await;
    assert_eq!(status, 200);
    assert!(!key_page.contains("__SATD_"), "{key_page}");
    assert!(key_page.contains(r#"data-nk="ready""#), "{key_page}");
    let key = &answer["keys"][1];
    assert!(key_page.contains(&btc_words(key["weight_sat"].as_u64().unwrap())));
    assert!(key_page.contains(&ppm_words(key["coverage_ppm"].as_u64().unwrap())));
    assert!(key_page.contains(&btc_words(key["withdrawn"]["weight_sat"].as_u64().unwrap())));
    for value in key["values"].as_array().unwrap() {
        let w = value["weight_sat"].as_u64().unwrap();
        let row = format!(
            r#"<td class="num">{}</td><td class="num">{}</td><td class="share">{}</td><td class="share">{}</td>"#,
            btc_words(w),
            value["outpoints"],
            share_words(value["share_ppm"].as_u64().unwrap()),
            ppm_words(value["coverage_ppm"].as_u64().unwrap()),
        );
        assert!(key_page.contains(&row), "{row}: {key_page}");
        for (field, words) in [
            (
                "value_tiers",
                [
                    "Under 0.01 BTC",
                    "0.01 to 1 BTC",
                    "1 to 100 BTC",
                    "100 BTC or more",
                ]
                .as_slice(),
            ),
            (
                "anchor_age",
                &[
                    "Under 2,016 blocks",
                    "Under 13,104 blocks",
                    "Under 26,208 blocks",
                ],
            ),
            (
                "script_types",
                &["P2PKH", "P2SH", "P2WPKH", "P2WSH", "P2TR", "Other"],
            ),
        ] {
            for (bucket, label) in value[field].as_array().unwrap().iter().zip(words) {
                let bw = bucket["weight_sat"].as_u64().unwrap();
                let share = if bw == 0 {
                    "0%".to_owned()
                } else {
                    let tenths = (u128::from(bw) * 2000 + u128::from(w)) / (2 * u128::from(w));
                    format!("{}.{}%", tenths / 10, tenths % 10)
                };
                let cells = format!(
                    r#"<th scope="row">{label}</th><td class="num">{}</td><td class="num">{}</td><td class="share">{share}</td>"#,
                    btc_words(bw),
                    bucket["outpoints"],
                );
                assert!(key_page.contains(&cells), "{field} {cells}: {key_page}");
            }
        }
    }
    let data = embedded(&key_page).await;
    assert_eq!(data["nap_key"]["name"], "bip_xyz.support");
    assert!(data.get("nap").is_none());

    // The key's JSON: the node's numbers, with the breakdowns.
    let (status, _, json) = get(gw.addr, "/api/v1/regtest/nap/keys/bip_xyz.support").await;
    assert_eq!(status, 200);
    let json: Value = serde_json::from_str(&json).unwrap();
    let got = &json["view"]["key"];
    assert_eq!(got["weight_sat"], key["weight_sat"]);
    assert_eq!(
        got["values"][0]["breakdowns"]["coin_age"][1]["label"],
        "<52416"
    );
    assert_eq!(
        got["values"][0]["breakdowns"]["coin_age"][1]["weight_sat"],
        key["values"][0]["coin_age"][1]["weight_sat"]
    );
}

/// Each state of the node's report reads as words: an empty report is an
/// explanation, a node without the report or the aggregator says so, and
/// a node that stops answering keeps its last report, marked stale.
#[tokio::test]
async fn the_nap_page_says_what_the_node_has() {
    let (node, node_addr) = fake_node().await;
    node.nap.store(3, Ordering::SeqCst);
    let (config, _fixture) = nap_config(node_addr);
    let built = std::env::var_os("SATD_SITE_WEB_BUILD").is_some();
    let gw = satd_site::start(&config).await.unwrap();
    let page = wait_for(gw.addr, "/regtest/nap", |_, b| {
        b.contains(r#"data-nap="empty""#)
    })
    .await;
    if built {
        assert!(page.contains("Nothing to count yet"), "{page}");
        assert!(page.contains("Attesting is opt-in"), "{page}");
    }
    // Held, counted: the empty report still says what the node holds.
    assert!(page.contains("holds 2,"), "{page}");

    // A new tip is asked about at once.
    for (mode, state) in [(2, "off"), (1, "unsupported"), (0, "ready")] {
        node.nap.store(mode, Ordering::SeqCst);
        node.height.fetch_add(1, Ordering::SeqCst);
        let page = wait_for(gw.addr, "/regtest/nap", |_, b| {
            b.contains(&format!(r#"data-nap="{state}""#))
        })
        .await;
        assert!(page.contains(r#"data-nap-fresh="live""#), "{page}");
        let (_, _, key) = get(gw.addr, "/regtest/nap/bip_xyz.support").await;
        let want = if state == "ready" { "ready" } else { state };
        assert!(key.contains(&format!(r#"data-nk="{want}""#)), "{key}");
    }
    // The tip kept changing: the last report stays, marked stale.
    node.nap.store(4, Ordering::SeqCst);
    node.height.fetch_add(1, Ordering::SeqCst);
    let page = wait_for(gw.addr, "/regtest/nap", |_, b| {
        b.contains(r#"data-nap-fresh="stale""#)
    })
    .await;
    assert!(page.contains(r#"data-nap="ready""#), "{page}");
    assert!(page.contains("bip_xyz.support"), "{page}");
}

/// The report is asked once per tip, not on every poll, and a page view
/// never asks.
#[tokio::test]
async fn the_report_is_asked_on_a_new_tip_not_every_poll() {
    let (node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/nap", |_, b| {
        b.contains(r#""state":"ready""#)
    })
    .await;
    let asked = || {
        node.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == "getnapreport")
            .count()
    };
    // Three status polls on the same tip.
    tokio::time::sleep(Duration::from_millis(3200)).await;
    for _ in 0..20 {
        get(gw.addr, "/api/v1/regtest/nap").await;
        get(gw.addr, "/api/v1/regtest/nap/keys/bip_xyz.support").await;
    }
    assert_eq!(asked(), 1);
    node.height.fetch_add(1, Ordering::SeqCst);
    for _ in 0..100 {
        if asked() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(asked(), 2);
}

/// A key's page is at `/nap/<key>`, the key one escaped path segment: a
/// key with a slash, a key named like the guide, a key the report does not
/// have (a 404 that says so), and a name that cannot be a key.
#[tokio::test]
async fn a_keys_page_is_found_by_its_escaped_name() {
    let (_node, node_addr) = fake_node().await;
    let (config, _fixture) = nap_config(node_addr);
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/nap", |_, b| {
        b.contains(r#""state":"ready""#)
    })
    .await;
    // The key with a slash, a space and markup, by its escaped segment.
    let (status, _, page) = get(gw.addr, "/regtest/nap/a%2Fb%20%3Cc%3E").await;
    assert_eq!(status, 200);
    assert!(page.contains(r#"data-nk="ready""#), "{page}");
    assert!(page.contains("a/b &lt;c&gt;"), "{page}");
    assert!(!page.contains("a/b <c>"), "{page}");
    assert!(
        page.contains("/api/v1/regtest/nap/keys/a%2Fb%20%3Cc%3E"),
        "{page}"
    );
    let (status, _, json) = get(gw.addr, "/api/v1/regtest/nap/keys/a%2Fb%20%3Cc%3E").await;
    assert_eq!(status, 200, "{json}");

    // A key the report does not have: its page, saying so, as a 404.
    for path in [
        "/regtest/nap/nope",
        "/regtest/nap/key",
        "/regtest/nap/%61ttest",
    ] {
        let (status, _, page) = get(gw.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(page.contains(r#"data-nk="unknown""#), "{path}: {page}");
        assert!(!page.contains("__SATD_"), "{path}");
    }
    let (status, _, json) = get(gw.addr, "/api/v1/regtest/nap/keys/nope").await;
    assert_eq!(status, 404);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["view"]["nap"]["state"], "ready");
    assert!(json["view"]["key"].is_null());

    // The guide is at its own name.
    let (status, _, page) = get(gw.addr, "/regtest/nap/attest").await;
    assert_eq!(status, 200);
    assert!(!page.contains("data-nk="), "{page}");

    // Not a key: no key's page, and the name is not echoed.
    for path in [
        "/regtest/nap/%09tab",
        &format!("/regtest/nap/{}", "k".repeat(129)),
        "/regtest/nap/%zz",
        "/regtest/nap/%C3%A9",
    ] {
        let (status, _, page) = get(gw.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(!page.contains("data-nk="), "{path}: {page}");
    }
    for path in [
        "/api/v1/regtest/nap/keys/%09tab",
        "/api/v1/regtest/nap/keys/%C3%A9",
    ] {
        let (status, _, body) = get(gw.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(!body.contains("tab") && !body.contains('é'), "{body}");
    }
}

/// With the crawl's history kept, the overview counts the reachable nodes
/// that advertise NAP in the latest snapshot, and the node list filters by
/// the flag.
#[tokio::test]
async fn the_nodes_serving_nap_are_counted_from_the_latest_snapshot() {
    let (_node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = with_history(node_addr, dir.path());
    let fixture = nap_frontend();
    config.static_dir = Some(
        std::env::var_os("SATD_SITE_WEB_BUILD")
            .map(Into::into)
            .unwrap_or_else(|| fixture.path().to_owned()),
    );
    let gw = satd_site::start(&config).await.unwrap();
    let json = wait_for(gw.addr, "/api/v1/regtest/nap", |_, b| {
        b.contains(r#""serving""#)
    })
    .await;
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["peers"]["serving"], 1);
    assert_eq!(json["peers"]["total"], 3);
    let (_, _, page) = get(gw.addr, "/regtest/nap").await;
    assert!(page.contains(r#"data-peers="ready""#), "{page}");
    assert!(page.contains(">1<") || page.contains("1 of 3"), "{page}");
    let (_, _, list) = get(gw.addr, "/api/v1/regtest/network/nodes?services=nap").await;
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["list"]["matched"], 1, "{list}");
}

/// The overview's poll is answered with what the page draws (the heaviest
/// 100 keys with 5 values each, the rest counted) and not the whole report;
/// every key is listed apart, and each key's values on its own.
#[tokio::test]
async fn the_overviews_json_is_what_the_page_draws_and_every_key_is_listed_apart() {
    let (node, node_addr) = fake_node().await;
    node.nap.store(5, Ordering::SeqCst);
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    let body = wait_for(gw.addr, "/api/v1/regtest/nap", |_, b| {
        b.contains(r#""state":"ready""#)
    })
    .await;
    let (_, headers, _) = get(gw.addr, "/api/v1/regtest/nap").await;
    assert_eq!(headers["content-type"], "application/json");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["network"], "regtest");
    assert!(v["peers"].is_null());
    let report = &v["nap"]["report"];
    let keys = report["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 100);
    assert_eq!(report["keys_left_out"], MANY_KEYS - 100);
    for k in keys {
        assert_eq!(k["values"].as_array().unwrap().len(), 5);
        assert_eq!(k["values_left_out"], MANY_VALUES - 5);
        assert!(k["values"][0].get("breakdowns").is_none());
    }

    let (status, headers, body) = get(gw.addr, "/api/v1/regtest/nap/keys").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "application/json");
    let list: Value = serde_json::from_str(&body).unwrap();
    let all = list["keys"]["keys"].as_array().unwrap();
    assert_eq!(all.len(), MANY_KEYS);
    assert_eq!(all[0]["key"], "k0000");
    assert_eq!(all[0]["values"], MANY_VALUES);
    assert_eq!(list["keys"]["state"], "ready");

    // A key past the overview's hundred has its own page and JSON.
    let (status, _, body) = get(gw.addr, "/api/v1/regtest/nap/keys/k0120").await;
    assert_eq!(status, 200);
    let one: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        one["view"]["key"]["values"].as_array().unwrap().len(),
        MANY_VALUES
    );
}

// The onion listener: tor's PROXY line names the circuit, and the onion
// side's buckets are its own.

const ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";

fn with_onion(mut config: Config) -> Config {
    config.onion = Some(satd_site::config::OnionConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        address: Some(ONION.into()),
        nap_stamp_difficulty: satd_site::config::NAP_STAMP_DIFFICULTY,
    });
    config
}

/// One HTTP/1.1 request to the onion listener, as tor sends it: the PROXY
/// line for `circuit` first. The status, the headers (names lowercased)
/// and the body.
async fn onion_request(
    addr: SocketAddr,
    circuit: u32,
    request: &str,
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let line = format!(
        "PROXY TCP6 fc00:dead:beef:4dad::{:x}:{:x} ::1 {} 80\r\n",
        circuit >> 16,
        circuit & 0xffff,
        circuit & 0xffff
    );
    stream.write_all(line.as_bytes()).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    let split = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("an HTTP answer");
    let head = String::from_utf8(answer[..split].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let mut body = answer[split + 4..].to_vec();
    if header(&headers, "transfer-encoding") == Some("chunked") {
        let (mut raw, mut rest) = (Vec::new(), &body[..]);
        while let Some(end) = rest.windows(2).position(|w| w == b"\r\n") {
            let size = std::str::from_utf8(&rest[..end]).unwrap();
            let len = usize::from_str_radix(size, 16).unwrap();
            if len == 0 {
                break;
            }
            raw.extend_from_slice(&rest[end + 2..end + 2 + len]);
            rest = &rest[end + 4 + len..];
        }
        body = raw;
    }
    (status, headers, body)
}

async fn onion_get(
    addr: SocketAddr,
    circuit: u32,
    path: &str,
    extra: &str,
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    onion_request(
        addr,
        circuit,
        &format!("GET {path} HTTP/1.1\r\nHost: {ONION}\r\n{extra}Connection: close\r\n\r\n"),
    )
    .await
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// Each circuit has its own bucket; a header it sends names nobody; and
/// the onion side's buckets are not the clearnet side's, though every
/// onion request comes from loopback as the clearnet proxy's do.
#[tokio::test]
async fn an_onion_client_is_its_circuit_and_never_a_header() {
    let (_node, node_addr) = fake_node().await;
    let mut config = with_onion(config(node_addr));
    config.limits.page = Bucket::per_minute(1, 2);
    config.trusted_proxies = vec!["127.0.0.1".parse().unwrap()];
    let gw = satd_site::start(&config).await.unwrap();
    let onion = gw.onion_addr.unwrap();

    // The clearnet side's loopback client spends its bucket.
    let mut statuses = Vec::new();
    for _ in 0..3 {
        statuses.push(get(gw.addr, "/api/v1/networks").await.0);
    }
    assert_eq!(statuses, [200, 200, 429]);

    // Circuit 7 has a bucket of its own, and a forwarded-for header does
    // not move it to another.
    let mut statuses = Vec::new();
    for n in 0..3 {
        let extra = format!("X-Forwarded-For: 192.0.2.{n}\r\n");
        statuses.push(onion_get(onion, 7, "/api/v1/networks", &extra).await.0);
    }
    assert_eq!(statuses, [200, 200, 429]);
    let (status, headers, body) = onion_get(onion, 7, "/api/v1/networks", "").await;
    assert_eq!(status, 429, "{}", String::from_utf8_lossy(&body));
    assert!(header(&headers, "retry-after").is_some());
    // Another circuit, in the same /64 as every circuit, is another client.
    assert_eq!(
        onion_get(onion, 0x1_0007, "/api/v1/networks", "").await.0,
        200
    );
}

/// A flood of new circuits fills the onion side's table, not the clearnet
/// side's: a clearnet visitor still gets in.
#[tokio::test]
async fn new_circuits_cannot_crowd_out_clearnet_clients() {
    let (_node, node_addr) = fake_node().await;
    let mut config = with_onion(config(node_addr));
    config.limits.max_clients = 2;
    let gw = satd_site::start(&config).await.unwrap();
    let onion = gw.onion_addr.unwrap();
    assert_eq!(onion_get(onion, 1, "/api/v1/networks", "").await.0, 200);
    assert_eq!(onion_get(onion, 2, "/api/v1/networks", "").await.0, 200);
    assert_eq!(onion_get(onion, 3, "/api/v1/networks", "").await.0, 429);
    assert_eq!(get(gw.addr, "/api/v1/networks").await.0, 200);
    assert_eq!(gw.state.limiter.tracked(), 1);
    assert_eq!(gw.onion_state.as_ref().unwrap().limiter.tracked(), 2);
}

/// Without tor's PROXY line there is no circuit to charge: the connection
/// is closed unanswered.
#[tokio::test]
async fn an_onion_connection_without_a_proxy_line_is_closed() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&with_onion(config(node_addr)))
        .await
        .unwrap();
    let mut stream = tokio::net::TcpStream::connect(gw.onion_addr.unwrap())
        .await
        .unwrap();
    stream
        .write_all(b"GET /api/v1/networks HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    // Closed, or reset since what was sent was left unread: no answer.
    let mut answer = Vec::new();
    if let Err(e) = stream.read_to_end(&mut answer).await {
        assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
    }
    assert!(answer.is_empty(), "{}", String::from_utf8_lossy(&answer));
}

/// Clearnet pages say where they are on the onion; the onion's do not, and
/// neither do JSON answers. Both sides send the browser-feature policy the
/// TLS proxy would, and the onion side compresses what is asked compressed.
#[tokio::test]
async fn onion_location_is_on_clearnet_pages_only() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = with_onion(config(node_addr));
    config.static_dir = Some(dir.path().to_owned());
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let onion = gw.onion_addr.unwrap();

    let (status, headers, _) = get(gw.addr, "/regtest/about?x=1").await;
    assert_eq!(status, 200);
    assert_eq!(
        headers["onion-location"],
        format!("http://{ONION}/regtest/about?x=1").as_str()
    );
    assert_eq!(headers["cross-origin-opener-policy"], "same-origin");
    assert!(headers.contains_key("permissions-policy"));
    let (_, headers, _) = get(gw.addr, "/api/v1/networks").await;
    assert!(!headers.contains_key("onion-location"));

    let (status, headers, body) = onion_get(onion, 9, "/regtest/about", "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert!(header(&headers, "onion-location").is_none());
    assert_eq!(
        header(&headers, "cross-origin-opener-policy"),
        Some("same-origin")
    );
    assert!(header(&headers, "permissions-policy").is_some());
    assert!(String::from_utf8_lossy(&body).contains("<title>regtest about</title>"));

    let (status, headers, body) =
        onion_get(onion, 9, "/regtest/about", "Accept-Encoding: gzip\r\n").await;
    assert_eq!(status, 200);
    assert_eq!(header(&headers, "content-encoding"), Some("gzip"));
    let mut page = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&body[..]), &mut page).unwrap();
    assert!(page.contains("<title>regtest about</title>"), "{page}");
}

/// An onion visitor has no address of its own: the check names no
/// requester, so the node only dials. Without `[mcp]`, whose key and spent
/// table a proof-of-work stamp needs, the onion side takes no NAP
/// submission.
#[tokio::test]
async fn an_onion_check_names_no_requester_and_onion_takes_no_submission() {
    let (node, node_addr) = fake_node().await;
    let dir = tempfile::tempdir().unwrap();
    let frontend = check_frontend();
    let token = dir.path().join("nap.token");
    std::fs::write(&token, "nap-secret\n").unwrap();
    let mut config = with_onion(with_check(node_addr, dir.path(), frontend.path()));
    config.networks[0].nap_submit_token_file = Some(token);
    let gw = satd_site::start(&config).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;

    let form = "address=127.0.0.1%3A8333";
    let request = format!(
        "POST /regtest/network/check HTTP/1.1\r\nHost: {ONION}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{form}",
        form.len()
    );
    let (status, _, body) = onion_request(gw.onion_addr.unwrap(), 5, &request).await;
    let page = String::from_utf8_lossy(&body);
    assert_eq!(status, 200, "{page}");
    assert!(page.contains(r#"data-record="none""#), "{page}");
    assert_eq!(
        node.checks.lock().unwrap().clone()[0].0,
        json!(["127.0.0.1:8333"])
    );

    assert_eq!(gw.state.submits.len(), 1);
    assert!(gw.onion_state.as_ref().unwrap().submits.is_empty());
}

const WALLET_ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";

fn with_wallet_onion(config: &mut Config, electrum: Option<u16>, esplora: Option<u16>) {
    config.wallet_onion = Some(WalletOnionConfig {
        address: WALLET_ONION.into(),
        networks: vec![WalletNetworkConfig {
            name: "regtest".into(),
            electrum_port: electrum,
            esplora_port: esplora,
        }],
    });
    config.validate().unwrap();
}

#[tokio::test]
async fn the_api_says_where_the_wallet_onion_serves() {
    let (_node, node_addr) = fake_node().await;
    let mut c = config(node_addr);
    with_wallet_onion(&mut c, Some(60401), None);
    let gw = satd_site::start(&c).await.unwrap();
    let (status, headers, body) = get(gw.addr, "/api/v1/regtest/wallet").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(headers["cache-control"], "public, max-age=300");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v,
        json!({
            "network": "regtest",
            "offered": true,
            "address": WALLET_ONION,
            "electrum": format!("{WALLET_ONION}:60401"),
            "esplora": "",
        })
    );
    let (status, _, _) = get(gw.addr, "/api/v1/signet/wallet").await;
    assert_eq!(status, 404);

    // Without [wallet_onion]: not offered, and nothing named.
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    let (_, _, body) = get(gw.addr, "/api/v1/regtest/wallet").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["offered"], false);
    assert_eq!(v["address"], "");
}

#[tokio::test]
async fn the_built_pages_show_the_wallet_onion_where_it_is_configured() {
    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run this test");
        return;
    };
    let (_node, node_addr) = fake_node().await;
    let mut c = config(node_addr);
    c.static_dir = Some(build.clone().into());
    with_wallet_onion(&mut c, Some(60401), Some(3002));
    let gw = satd_site::start(&c).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    // With script off, the entry and both addresses are in the page as sent.
    for path in ["/regtest", "/regtest/api"] {
        let (_, _, body) = get(gw.addr, path).await;
        assert!(!body.contains("__SATD_"), "{path}: {body}");
        assert!(body.contains(r#"data-wallet="yes""#), "{path}");
        assert!(body.contains(r#"data-wallet-electrum="yes""#), "{path}");
        assert!(body.contains(r#"data-wallet-esplora="yes""#), "{path}");
        assert!(body.contains(&format!("{WALLET_ONION}:60401")), "{path}");
        assert!(
            body.contains(&format!("http://{WALLET_ONION}:3002")),
            "{path}"
        );
        assert_eq!(embedded(&body).await["wallet"]["offered"], true, "{path}");
    }

    // Electrum only: the Esplora line is hidden.
    let (_node, node_addr) = fake_node().await;
    let mut c = config(node_addr);
    c.static_dir = Some(build.clone().into());
    with_wallet_onion(&mut c, Some(60401), None);
    let gw = satd_site::start(&c).await.unwrap();
    let (_, _, home) = get(gw.addr, "/regtest").await;
    assert!(home.contains(r#"data-wallet="yes""#), "{home}");
    assert!(home.contains(r#"data-wallet-esplora="no""#), "{home}");

    // None configured: the entry is hidden and no address is named.
    let (_node, node_addr) = fake_node().await;
    let mut c = config(node_addr);
    c.static_dir = Some(build.into());
    let gw = satd_site::start(&c).await.unwrap();
    for path in ["/regtest", "/regtest/api"] {
        let (_, _, body) = get(gw.addr, path).await;
        assert!(!body.contains("__SATD_"), "{path}: {body}");
        assert!(body.contains(r#"data-wallet="no""#), "{path}");
        assert!(!body.contains(".onion:"), "{path}");
    }
}

/// The site's own onion address, from `[onion] address`: named by the API
/// and shown on every page, on both sides, with script off as sent.
#[tokio::test]
async fn the_api_and_pages_name_the_sites_onion_where_it_is_configured() {
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&with_onion(config(node_addr)))
        .await
        .unwrap();
    let (_, _, body) = get(gw.addr, "/api/v1/networks").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v, json!({"networks": ["regtest"], "onion": ONION}));
    let (_, _, body) = onion_get(gw.onion_addr.unwrap(), 3, "/api/v1/networks", "").await;
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["onion"], ONION);

    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run the pages' half");
        return;
    };
    let (_node, node_addr) = fake_node().await;
    let mut c = with_onion(config(node_addr));
    c.static_dir = Some(build.clone().into());
    let gw = satd_site::start(&c).await.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;
    let onion = gw.onion_addr.unwrap();
    for path in ["/regtest", "/regtest/about", "/regtest/api", "/regtest/mcp"] {
        let (_, _, clear) = get(gw.addr, path).await;
        let (_, _, over_tor) = onion_get(onion, 5, path, "").await;
        for body in [clear, String::from_utf8_lossy(&over_tor).into_owned()] {
            assert!(!body.contains("__SATD_"), "{path}: {body}");
            assert!(body.contains(r#"data-onion="yes""#), "{path}");
            assert!(
                body.contains(&format!(r#"href="http://{ONION}/""#)),
                "{path}"
            );
            assert_eq!(embedded(&body).await["onion"], ONION, "{path}");
        }
    }
    // The home page's entry for Tor Browser carries it too.
    let (_, _, home) = get(gw.addr, "/regtest").await;
    assert!(home.contains(r#"id="connect-tor""#), "{home}");

    // None configured: hidden, and no address named.
    let (_node, node_addr) = fake_node().await;
    let mut c = config(node_addr);
    c.static_dir = Some(build.into());
    let gw = satd_site::start(&c).await.unwrap();
    for path in ["/regtest", "/regtest/about"] {
        let (_, _, body) = get(gw.addr, path).await;
        assert!(!body.contains("__SATD_"), "{path}: {body}");
        assert!(body.contains(r#"data-onion="no""#), "{path}");
        assert!(!body.contains(".onion"), "{path}");
        assert!(embedded(&body).await["onion"].is_null(), "{path}");
    }
}

// The traffic counters: one registry for both listeners, served on a
// loopback listener of its own and never on the public ones.

fn with_metrics(mut config: Config) -> Config {
    config.metrics = Some(satd_site::config::MetricsConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
    });
    config
}

async fn scrape(gw: &satd_site::Running) -> String {
    let r = reqwest::get(format!("http://{}/metrics", gw.metrics_addr.unwrap()))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(
        r.headers()["content-type"],
        "text/plain; version=0.0.4; charset=utf-8"
    );
    r.text().await.unwrap()
}

#[tokio::test]
async fn traffic_is_counted_by_side_and_route_with_bounded_labels() {
    let (_node, node_addr) = fake_node().await;
    let dir = fixture_frontend();
    let mut config = with_metrics(with_onion(config(node_addr)));
    config.static_dir = Some(dir.path().to_owned());
    let gw = satd_site::start(&config).await.unwrap();
    let onion = gw.onion_addr.unwrap();
    wait_for(gw.addr, "/api/v1/regtest/status", |s, _| s == 200).await;

    // Clearnet: two pages, a file, the wallet's API, a junk path with a
    // query, and /metrics, which the public listener does not serve.
    assert_eq!(get(gw.addr, "/regtest").await.0, 200);
    assert_eq!(get(gw.addr, "/regtest/about").await.0, 200);
    assert_eq!(get(gw.addr, "/_app/immutable/app.js").await.0, 200);
    assert_eq!(get(gw.addr, "/api/v1/regtest/wallet").await.0, 200);
    let (status, _, body) = get(gw.addr, "/zz-junk-path/x?secret=zz-query").await;
    assert_eq!(status, 404);
    assert!(!body.contains("zz-"), "{body}");
    let (status, _, body) = get(gw.addr, "/metrics").await;
    assert_eq!(status, 404);
    assert!(!body.contains("satd_site_"), "{body}");

    // Onion: one page, the health check, an RPC endpoint this site does
    // not serve, and /metrics, not served here either.
    assert_eq!(onion_get(onion, 3, "/regtest", "").await.0, 200);
    assert_eq!(onion_get(onion, 3, "/healthz", "").await.0, 200);
    let post = format!(
        "POST /regtest/rpc HTTP/1.1\r\nHost: {ONION}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
    );
    assert_eq!(onion_request(onion, 3, &post).await.0, 404);
    let (status, _, body) = onion_get(onion, 3, "/metrics", "").await;
    assert_eq!(status, 404);
    assert!(!String::from_utf8_lossy(&body).contains("satd_site_"));

    let text = scrape(&gw).await;
    for line in [
        r#"satd_site_page_views_total{side="clearnet",network="regtest"} 2"#,
        r#"satd_site_page_views_total{side="onion",network="regtest"} 1"#,
        r#"satd_site_requests_total{side="clearnet",surface="static",class="2xx"} 1"#,
        r#"satd_site_requests_total{side="clearnet",surface="wallet_info",class="2xx"} 1"#,
        // The junk path and /metrics: the frontend's not-found page.
        r#"satd_site_requests_total{side="clearnet",surface="page",class="4xx"} 2"#,
        r#"satd_site_requests_total{side="onion",surface="page",class="2xx"} 1"#,
        r#"satd_site_requests_total{side="onion",surface="page",class="4xx"} 1"#,
        r#"satd_site_requests_total{side="onion",surface="health",class="2xx"} 1"#,
        r#"satd_site_requests_total{side="onion",surface="rpc",class="4xx"} 1"#,
        "# TYPE satd_site_event_streams_open gauge",
    ] {
        assert!(text.contains(&format!("{line}\n")), "{line}\n{text}");
    }
    assert!(
        text.contains(&format!(
            "satd_site_build_info{{version=\"{}\"}} 1\n",
            env!("CARGO_PKG_VERSION")
        )),
        "{text}"
    );
    // Nothing a visitor sent is a label: every value is from its set.
    assert!(
        !text.contains("zz-") && !text.contains("127.0.0.1"),
        "{text}"
    );
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let (Some(open), Some(close)) = (line.find('{'), line.find('}')) else {
            continue;
        };
        for pair in line[open + 1..close].split(',') {
            let (label, value) = pair.split_once('=').unwrap();
            let value = value.trim_matches('"');
            let allowed: &[&str] = match label {
                "side" => &["clearnet", "onion"],
                "surface" => &[
                    "page",
                    "api",
                    "mcp",
                    "rpc",
                    "events",
                    "nap",
                    "wallet_info",
                    "static",
                    "health",
                    "other",
                ],
                "class" => &["2xx", "3xx", "4xx", "5xx", "other"],
                "network" => &["main", "signet", "testnet4", "testnet5", "regtest", "other"],
                "version" => &[env!("CARGO_PKG_VERSION")],
                other => panic!("unexpected label {other} in {line}"),
            };
            assert!(allowed.contains(&value), "{line}");
        }
    }

    // The metrics listener serves /metrics and nothing else.
    let r = reqwest::get(format!("http://{}/", gw.metrics_addr.unwrap()))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);
}

/// Without [metrics] there is no listener and nothing is counted.
#[tokio::test]
async fn without_metrics_there_is_no_listener() {
    let (_node, node_addr) = fake_node().await;
    let gw = satd_site::start(&config(node_addr)).await.unwrap();
    assert!(gw.metrics_addr.is_none());
    assert!(gw.state.metrics.is_none());
    assert_eq!(get(gw.addr, "/metrics").await.0, 404);
}
