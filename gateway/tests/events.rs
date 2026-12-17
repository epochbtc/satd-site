//! The public event stream, through satd's own Rust SDK
//! (`satd-events-client`), against a stand-in events node: a gRPC server
//! of `satd.events.v1` that takes one bearer token, records what reaches
//! it, and answers as satd does, with what describes its process in every
//! event so a test can say the gateway took it out.
//!
//! With `SATD_SITE_SATD` naming a satd binary (0.8.0 or later), the last
//! test runs the SDK through the gateway to a real regtest node.

// tonic's `Status` is the error its services return.
#![allow(clippy::result_large_err)]

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use satd_events_client::{Event, StreamClient, SubscribeOptions};
use satd_events_proto::v1 as pb;
use satd_events_proto::v1::node_event_stream_client::NodeEventStreamClient;
use satd_events_proto::v1::node_event_stream_server::{NodeEventStream, NodeEventStreamServer};
use satd_site::config::{
    Bucket, Config, EventsConfig, EventsEndpointConfig, Limits, McpConfig, NetworkConfig,
    OnionConfig,
};
use satd_site::events::EventsInfo;
use satd_site_pow::{Signed, Solver};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::StreamExt as _;
use tonic::{Code, Status, Streaming};

const NODE_TOKEN: &str = "the-gateways-events-token";
const KEY: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";
const NODE_ID: [u8; 16] = [0xab; 16];
const REGION: &str = "rack-7";

// ---- The stand-in JSON-RPC node: the chain's tip, for the mint. ----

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
        "getblockhash" => match body["params"][0].as_u64().filter(|h| *h <= height) {
            Some(h) => json!(hash(h)),
            None => {
                return Json(json!({"result": null, "id": 0,
                    "error": {"code": -8, "message": "Block height out of range"}}))
                .into_response();
            }
        },
        _ => {
            return Json(json!({"result": null, "id": 0,
                "error": {"code": -32601, "message": "Method not found"}}))
            .into_response();
        }
    };
    Json(json!({"result": result, "error": null, "id": 0})).into_response()
}

async fn chain() -> (Arc<Chain>, SocketAddr) {
    let chain = Arc::new(Chain {
        height: AtomicU64::new(150),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/", post(rpc))
        .with_state(chain.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (chain, addr)
}

// ---- The stand-in events node. ----

#[derive(Default)]
struct Seen {
    /// Each Subscribe request, as it arrived.
    subscribes: Vec<pb::SubscribeRequest>,
    /// Each control message on a Watch stream, as it arrived.
    controls: Vec<pb::SubscribeControl>,
    /// The authorization each call carried.
    authorizations: Vec<String>,
    /// Every request header name the node saw.
    headers: Vec<String>,
}

#[derive(Clone, Default)]
struct FakeEvents {
    seen: Arc<Mutex<Seen>>,
}

type Events = Pin<Box<dyn tokio_stream::Stream<Item = Result<pb::NodeEvent, Status>> + Send>>;

fn stamp() -> pb::EdgeStamp {
    pb::EdgeStamp {
        node_id: NODE_ID.to_vec(),
        region: REGION.into(),
        edge_seen_at_ns: 987_654_321_000,
        edge_wall_ns: 1_765_000_000_123_456_789,
        seq: 1,
    }
}

fn event(body: pb::node_event::Body) -> pb::NodeEvent {
    pb::NodeEvent {
        schema_version: satd_events_proto::SCHEMA_VERSION,
        stamp: Some(stamp()),
        cursor: None,
        body: Some(body),
    }
}

fn block(height: u32) -> pb::NodeEvent {
    let mut e = event(pb::node_event::Body::Chain(pb::ChainEvent {
        body: Some(pb::chain_event::Body::BlockConnected(pb::BlockConnected {
            hash: vec![height as u8; 32],
            height,
        })),
    }));
    e.cursor = Some(pb::Cursor {
        height,
        ..Default::default()
    });
    e
}

/// What the node streams first on every stream: its health (which the site
/// never passes on), a heartbeat with its uptime, then a block.
fn opening() -> Vec<pb::NodeEvent> {
    vec![
        event(pb::node_event::Body::Status(pb::StatusEvent {
            message: "disk low on the data volume".into(),
            ..Default::default()
        })),
        event(pb::node_event::Body::Heartbeat(pb::Heartbeat {
            uptime_ns: 86_400_000_000_000,
        })),
        block(150),
    ]
}

impl FakeEvents {
    fn admit(&self, metadata: &tonic::metadata::MetadataMap) -> Result<(), Status> {
        let auth = metadata
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let mut seen = self.seen.lock().unwrap();
        seen.authorizations.push(auth.clone());
        seen.headers.extend(
            metadata
                .clone()
                .into_headers()
                .keys()
                .map(|k| k.as_str().to_owned()),
        );
        if auth != format!("Bearer {NODE_TOKEN}") {
            return Err(Status::unauthenticated("bad token"));
        }
        Ok(())
    }

    fn respond(stream: Events) -> tonic::Response<Events> {
        let mut r = tonic::Response::new(stream);
        let md = r.metadata_mut();
        md.insert("satd-version", "0.8.0".parse().unwrap());
        md.insert("satd-events-schema", "1".parse().unwrap());
        md.insert("satd-head-cursor", "150:0:0:7".parse().unwrap());
        md.insert("satd-datadir", "/srv/node-data".parse().unwrap());
        r
    }
}

#[tonic::async_trait]
impl NodeEventStream for FakeEvents {
    type SubscribeStream = Events;
    type WatchStream = Events;

    async fn subscribe(
        &self,
        request: tonic::Request<pb::SubscribeRequest>,
    ) -> Result<tonic::Response<Events>, Status> {
        self.admit(request.metadata())?;
        self.seen
            .lock()
            .unwrap()
            .subscribes
            .push(request.into_inner());
        let stream =
            tokio_stream::iter(opening().into_iter().map(Ok)).chain(tokio_stream::pending());
        Ok(Self::respond(Box::pin(stream)))
    }

    async fn watch(
        &self,
        request: tonic::Request<Streaming<pb::SubscribeControl>>,
    ) -> Result<tonic::Response<Events>, Status> {
        self.admit(request.metadata())?;
        let mut inbound = request.into_inner();
        let (tx, rx) = mpsc::channel(16);
        for e in opening() {
            tx.send(Ok(e)).await.unwrap();
        }
        let seen = self.seen.clone();
        tokio::spawn(async move {
            while let Ok(Some(control)) = inbound.message().await {
                seen.lock().unwrap().controls.push(control.clone());
                let answer = match control.msg {
                    // A match for the first script added, as soon as it is.
                    Some(pb::subscribe_control::Msg::AddScripts(add)) => Some(event(
                        pb::node_event::Body::ScriptMatched(pb::ScriptMatched {
                            scripthash: add.scripthashes[0].clone(),
                            txid: vec![0x11; 32],
                            is_output: true,
                            ..Default::default()
                        }),
                    )),
                    Some(pb::subscribe_control::Msg::SetWatchSet(_)) => Some(event(
                        pb::node_event::Body::SetWatchSetResult(pb::WatchSetResult {
                            outcome: Some(pb::watch_set_result::Outcome::Accepted(
                                pb::WatchSetAccepted::default(),
                            )),
                        }),
                    )),
                    _ => None,
                };
                if let Some(answer) = answer
                    && tx.send(Ok(answer)).await.is_err()
                {
                    return;
                }
            }
        });
        Ok(Self::respond(Box::pin(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        )))
    }
}

async fn fake_events() -> (FakeEvents, SocketAddr) {
    let node = FakeEvents::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let svc = NodeEventStreamServer::new(node.clone());
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(svc)
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener))
            .await
            .unwrap()
    });
    (node, addr)
}

// ---- The gateway. ----

fn wide() -> Bucket {
    Bucket::per_minute(6000, 1000)
}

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

fn config(rpc: SocketAddr, events: SocketAddr, dir: &std::path::Path) -> Config {
    let key_file = dir.join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let token_file = dir.join("events.token");
    std::fs::write(&token_file, format!("{NODE_TOKEN}\n")).unwrap();
    let mut mcp = McpConfig::new(key_file);
    mcp.memory_kib = 64;
    mcp.difficulty = 4;
    let mut e: EventsConfig = toml::from_str("").unwrap();
    e.endpoints = vec![EventsEndpointConfig {
        network: "regtest".into(),
        url: format!("http://{events}"),
        token_file,
    }];
    e.address = Some("events.example.org".into());
    e.max_watches = 3;
    e.max_replay_blocks = 100;
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: None,
        data_dir: Some(dir.join("data")),
        trusted_proxies: vec![],
        onion: None,
        wallet_onion: None,
        metrics: None,
        events: Some(e),
        site: Default::default(),
        mcp: Some(mcp),
        rpc: None,
        limits: Limits {
            page: wide(),
            mcp_challenge: wide(),
            mcp_token: wide(),
            mcp_mint: wide(),
            events_opens: wide(),
            events_opens_global: wide(),
            events_controls: wide(),
            ..Limits::default()
        },
        // signet has no event stream.
        networks: vec![network("regtest", rpc), network("signet", rpc)],
    }
}

async fn start(
    rpc: SocketAddr,
    events: SocketAddr,
    dir: &std::path::Path,
    edit: impl FnOnce(&mut Config),
) -> satd_site::Running {
    let mut c = config(rpc, events, dir);
    edit(&mut c);
    // Both listeners on port 0 is two ports, though the check cannot tell.
    if c.onion.is_none() {
        c.validate().unwrap();
    }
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
            return v["token"].as_str().unwrap().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no challenge on {network}");
}

/// The SDK, connected to the gateway with `token`. The gateway is plain
/// HTTP/2 here, as it is behind the TLS proxy, so the token is named
/// insecure.
async fn sdk(gw: SocketAddr, token: &str) -> StreamClient {
    StreamClient::builder(format!("http://{gw}"))
        .insecure_bearer_token(token)
        .connect()
        .await
        .unwrap()
}

/// A raw gRPC client of the SDK's generated types, for what the SDK does
/// not show (headers, stamps) and for requests it would not send.
async fn raw(gw: SocketAddr) -> NodeEventStreamClient<tonic::transport::Channel> {
    NodeEventStreamClient::connect(format!("http://{gw}"))
        .await
        .unwrap()
}

fn with_token<T>(message: T, token: &str) -> tonic::Request<T> {
    let mut r = tonic::Request::new(message);
    r.metadata_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    r
}

async fn next(stream: &mut satd_events_client::EventStream) -> Event {
    tokio::time::timeout(Duration::from_secs(10), stream.message())
        .await
        .expect("an event in time")
        .expect("no error")
        .expect("the stream is open")
}

#[tokio::test]
async fn the_sdk_streams_blocks_through_the_gateway_with_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |_| {}).await;
    let token = token(gw.addr, "regtest").await;

    let mut client = sdk(gw.addr, &token).await;
    let mut stream = client.subscribe(SubscribeOptions::default()).await.unwrap();
    // The node's version reached the SDK, which checks it.
    assert_eq!(client.node_version().as_deref(), Some("0.8.0"));
    // The health event is not passed on; the heartbeat's uptime is gone.
    match next(&mut stream).await {
        Event::Heartbeat { uptime_ns } => assert_eq!(uptime_ns, 0),
        other => panic!("{other:?}"),
    }
    match next(&mut stream).await {
        Event::BlockConnected { height, .. } => assert_eq!(height, 150),
        other => panic!("{other:?}"),
    }

    {
        let seen = node.seen.lock().unwrap();
        // The node was asked for the site's three categories, spelled out,
        // under the gateway's own token; no visitor header reached it.
        assert_eq!(seen.subscribes.len(), 1);
        assert_eq!(seen.subscribes[0].categories, 1 | 2 | 4);
        assert!(
            seen.authorizations
                .iter()
                .all(|a| a == &format!("Bearer {NODE_TOKEN}"))
        );
        assert!(!seen.headers.iter().any(|h| h == "x-forwarded-for"));
    }

    // What the SDK does not show: the stamp and the headers.
    let mut raw = raw(gw.addr).await;
    let answer = raw
        .subscribe(with_token(
            pb::SubscribeRequest {
                categories: 2,
                ..Default::default()
            },
            &token,
        ))
        .await
        .unwrap();
    let md = answer.metadata().clone();
    assert_eq!(md.get("satd-events-schema").unwrap(), "1");
    assert_eq!(md.get("satd-head-cursor").unwrap(), "150:0:0:7");
    assert!(
        md.get("satd-datadir").is_none(),
        "only the SDKs' headers pass"
    );
    let mut events = answer.into_inner();
    let mut first = None;
    while let Some(e) = events.message().await.unwrap() {
        if matches!(e.body, Some(pb::node_event::Body::Chain(_))) {
            first = Some(e);
            break;
        }
        assert!(!matches!(e.body, Some(pb::node_event::Body::Status(_))));
    }
    let s = first.unwrap().stamp.unwrap();
    assert!(s.node_id.is_empty());
    assert!(s.region.is_empty());
    assert_eq!(s.edge_seen_at_ns, 0);
    assert_eq!(s.edge_wall_ns % 1_000_000_000, 0);
}

#[tokio::test]
async fn a_stream_needs_a_token_and_only_what_the_site_streams() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |_| {}).await;
    let signet = token(gw.addr, "signet").await;
    let token = token(gw.addr, "regtest").await;
    let mut raw = raw(gw.addr).await;

    let refused = raw
        .subscribe(pb::SubscribeRequest::default())
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::Unauthenticated);
    let refused = raw
        .subscribe(with_token(
            pb::SubscribeRequest::default(),
            "satd1.nonsense",
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::Unauthenticated);
    // A token for a network with no stream here.
    let refused = raw
        .subscribe(with_token(pb::SubscribeRequest::default(), &signet))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::PermissionDenied, "{refused:?}");
    // The node's health, and tweaks.
    for asked in [
        pb::SubscribeRequest {
            categories: 16,
            ..Default::default()
        },
        pb::SubscribeRequest {
            categories: 8,
            tweaks_only: Some(true),
            ..Default::default()
        },
    ] {
        let refused = raw.subscribe(with_token(asked, &token)).await.unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument);
    }
    // A cursor past the replay window.
    let refused = raw
        .subscribe(with_token(
            pb::SubscribeRequest {
                from_cursor: Some(pb::Cursor::default()),
                ..Default::default()
            },
            &token,
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::OutOfRange);
    assert!(node.seen.lock().unwrap().subscribes.is_empty());
}

#[tokio::test]
async fn watches_are_scripts_only_and_capped_per_stream() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |_| {}).await;
    let token = token(gw.addr, "regtest").await;

    let mut client = sdk(gw.addr, &token).await;
    let (handle, mut stream) = client.watch().await.unwrap();
    // The opening events: the heartbeat and the block.
    next(&mut stream).await;
    next(&mut stream).await;

    handle
        .add_scripts([([1; 32], None), ([2; 32], None)])
        .await
        .unwrap();
    match next(&mut stream).await {
        Event::ScriptMatched { scripthash, .. } => assert_eq!(scripthash, vec![1; 32]),
        other => panic!("{other:?}"),
    }
    // Two more would make four, past the cap of three: refused in the
    // stream, and never sent to the node.
    handle
        .add_scripts([([3; 32], None), ([4; 32], None)])
        .await
        .unwrap();
    let refused = format!("{:?}", next(&mut stream).await);
    assert!(refused.contains("WatchAddRejected"), "{refused}");
    assert!(refused.contains("CapExceeded"), "{refused}");
    // Outpoint watches and rescans are not offered.
    handle.add_outpoints([([9; 32], 0)]).await.unwrap();
    let refused = format!("{:?}", next(&mut stream).await);
    assert!(
        refused.contains("Outpoints") && refused.contains("PermissionDenied"),
        "{refused}"
    );
    handle.rescan(0, 150).await.unwrap();
    let refused = format!("{:?}", next(&mut stream).await);
    assert!(refused.contains("Rescan"), "{refused}");
    // One more script fits.
    handle.add_scripts([([3; 32], None)]).await.unwrap();
    match next(&mut stream).await {
        Event::ScriptMatched { scripthash, .. } => assert_eq!(scripthash, vec![3; 32]),
        other => panic!("{other:?}"),
    }

    let seen = node.seen.lock().unwrap();
    let kinds: Vec<String> = seen
        .controls
        .iter()
        .map(|c| format!("{:?}", c.msg))
        .map(|d| d.split('(').nth(1).unwrap_or("").to_owned())
        .collect();
    assert_eq!(kinds, ["AddScripts", "AddScripts"], "{kinds:?}");
}

#[tokio::test]
async fn streams_are_capped_per_token_and_for_everyone() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        let e = c.events.as_mut().unwrap();
        e.token_streams = 1;
        e.max_streams = 2;
    })
    .await;
    let (a, b, c) = (
        token(gw.addr, "regtest").await,
        token(gw.addr, "regtest").await,
        token(gw.addr, "regtest").await,
    );
    let mut client = sdk(gw.addr, &a).await;
    let first = client.subscribe(SubscribeOptions::default()).await.unwrap();
    // A second stream for the same token.
    let Err(refused) = client.subscribe(SubscribeOptions::default()).await else {
        panic!("a second stream opened");
    };
    assert!(
        format!("{refused:?}").contains("ResourceExhausted"),
        "{refused:?}"
    );
    // Another token's fits, a third's does not: the site's cap.
    let _second = sdk(gw.addr, &b)
        .await
        .subscribe(SubscribeOptions::default())
        .await
        .unwrap();
    let Err(refused) = sdk(gw.addr, &c)
        .await
        .subscribe(SubscribeOptions::default())
        .await
    else {
        panic!("a third stream opened");
    };
    assert!(
        format!("{refused:?}").contains("for everyone"),
        "{refused:?}"
    );
    assert_eq!(gw.state.events.as_ref().unwrap().streams_open(), 2);
    // A stream closed gives its places back.
    drop(first);
    for _ in 0..100 {
        if gw.state.events.as_ref().unwrap().streams_open() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(gw.state.events.as_ref().unwrap().streams_open(), 1);
    client.subscribe(SubscribeOptions::default()).await.unwrap();
}

#[tokio::test]
async fn messages_the_node_prices_share_one_bucket_for_everyone() {
    let dir = tempfile::tempdir().unwrap();
    let (node, events) = fake_events().await;
    let (_chain, rpc) = chain().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.limits.events_controls_global = Bucket::per_hour(1, 2);
    })
    .await;
    let token = token(gw.addr, "regtest").await;
    let mut client = sdk(gw.addr, &token).await;
    let (handle, mut stream) = client.watch().await.unwrap();
    next(&mut stream).await;
    next(&mut stream).await;
    // Answered here (past the cap of three): the bucket gets it back.
    handle
        .add_scripts([
            ([1; 32], None),
            ([2; 32], None),
            ([3; 32], None),
            ([4; 32], None),
        ])
        .await
        .unwrap();
    assert!(format!("{:?}", next(&mut stream).await).contains("CapExceeded"));
    for n in [1u8, 2] {
        handle.add_scripts([([n; 32], None)]).await.unwrap();
        assert!(matches!(
            next(&mut stream).await,
            Event::ScriptMatched { .. }
        ));
    }
    // The bucket is empty: refused in the stream, with a wait.
    handle.add_scripts([([3; 32], None)]).await.unwrap();
    let refused = format!("{:?}", next(&mut stream).await);
    assert!(refused.contains("RateLimited"), "{refused}");
    handle
        .set_cursor(satd_events_client::Cursor {
            height: 150,
            ..Default::default()
        })
        .await
        .unwrap();
    let refused = format!("{:?}", next(&mut stream).await);
    assert!(refused.contains("RateLimited"), "{refused}");
    assert_eq!(node.seen.lock().unwrap().controls.len(), 2);
}

#[tokio::test]
async fn a_quiet_stream_ends_when_its_token_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.events.as_mut().unwrap().check_secs = 1;
        c.limits.events_opens = Bucket::per_hour(1, 1);
        c.mcp.as_mut().unwrap().drop_after = 1;
    })
    .await;
    let token = token(gw.addr, "regtest").await;
    let mut raw = raw(gw.addr).await;
    let mut stream = raw
        .subscribe(with_token(pb::SubscribeRequest::default(), &token))
        .await
        .unwrap()
        .into_inner();
    // The opening events; then the node sends nothing more.
    for _ in 0..2 {
        stream.message().await.unwrap().unwrap();
    }
    // Two opens over the token's bucket: a strike, then the drop.
    let first = raw
        .subscribe(with_token(pb::SubscribeRequest::default(), &token))
        .await
        .unwrap_err();
    assert_eq!(first.code(), Code::ResourceExhausted);
    let second = raw
        .subscribe(with_token(pb::SubscribeRequest::default(), &token))
        .await
        .unwrap_err();
    assert_eq!(second.code(), Code::PermissionDenied);
    // The open stream ends too, though no event comes.
    let ended = tokio::time::timeout(Duration::from_secs(5), stream.message())
        .await
        .expect("the stream ends without an event");
    assert_eq!(ended.unwrap_err().code(), Code::PermissionDenied);
    for _ in 0..100 {
        if gw.state.events.as_ref().unwrap().streams_open() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(gw.state.events.as_ref().unwrap().streams_open(), 0);
}

#[tokio::test]
async fn the_onion_listener_streams_with_budgets_of_its_own() {
    use tokio::io::AsyncWriteExt as _;
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.onion = Some(OnionConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
            address: None,
            nap_stamp_difficulty: satd_site::config::NAP_STAMP_DIFFICULTY,
        });
        c.events.as_mut().unwrap().token_streams = 1;
    })
    .await;
    let token = token(gw.addr, "regtest").await;
    let _clearnet = sdk(gw.addr, &token)
        .await
        .subscribe(SubscribeOptions::default())
        .await
        .unwrap();

    // tor's PROXY line, then HTTP/2 as any gRPC client speaks it.
    let onion = gw.onion_addr.unwrap();
    let channel = tonic::transport::Endpoint::from_static("http://onion.invalid")
        .connect_with_connector(tower::service_fn(move |_| async move {
            let mut tcp = tokio::net::TcpStream::connect(onion).await?;
            tcp.write_all(b"PROXY TCP6 fc00:dead:beef:4dad::0:2a ::1 42 80\r\n")
                .await?;
            Ok::<_, std::io::Error>(hyper_util::rt::TokioIo::new(tcp))
        }))
        .await
        .unwrap();
    let mut raw = NodeEventStreamClient::new(channel);
    // The token's one stream on clearnet does not count here.
    let mut stream = raw
        .subscribe(with_token(pb::SubscribeRequest::default(), &token))
        .await
        .unwrap()
        .into_inner();
    let e = tokio::time::timeout(Duration::from_secs(10), stream.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(e.stamp.unwrap().node_id.is_empty());
    let onion_state = gw.onion_state.as_ref().unwrap();
    assert_eq!(onion_state.events.as_ref().unwrap().streams_open(), 1);
    assert_eq!(gw.state.events.as_ref().unwrap().streams_open(), 1);
}

#[tokio::test]
async fn the_pages_say_where_the_stream_is() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |_| {}).await;
    let http = reqwest::Client::new();
    let get = |network: &'static str| {
        let http = http.clone();
        async move {
            http.get(format!("http://{}/api/v1/{network}/events", gw.addr))
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let regtest = get("regtest").await;
    assert_eq!(regtest["offered"], true);
    assert_eq!(regtest["url"], "https://events.example.org");
    assert_eq!(regtest["max_watches"], 3);
    assert_eq!(
        regtest["categories"],
        json!(["mempool", "chain", "heartbeat"])
    );
    // No onion: no address over it.
    assert_eq!(regtest["onion_url"], "");
    assert_eq!(get("signet").await["offered"], false);
    assert_eq!(get("signet").await["onion_url"], "");
}

const ONION: &str = "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dyp3kead.onion";

fn onion_at(address: Option<&str>) -> OnionConfig {
    OnionConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        address: address.map(Into::into),
        nap_stamp_difficulty: satd_site::config::NAP_STAMP_DIFFICULTY,
    }
}

#[tokio::test]
async fn both_listeners_name_the_onions_address_for_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.onion = Some(onion_at(Some(ONION)));
    })
    .await;
    let onion_url = format!("http://{ONION}");
    let clearnet = EventsInfo::of(&gw.state, "regtest");
    assert!(clearnet.offered);
    assert_eq!(clearnet.url, "https://events.example.org");
    assert_eq!(clearnet.onion_url, onion_url);
    assert_eq!(clearnet.reach(), "direct");
    let onion = EventsInfo::of(gw.onion_state.as_ref().unwrap(), "regtest");
    assert!(onion.offered);
    assert_eq!(onion.url, onion_url);
    assert_eq!(onion.onion_url, onion_url);
    assert_eq!(onion.reach(), "onion");
    // A network without a stream has none over the onion either.
    for state in [&gw.state, gw.onion_state.as_ref().unwrap()] {
        let signet = EventsInfo::of(state, "signet");
        assert!(!signet.offered);
        assert_eq!(signet.onion_url, "");
        assert_eq!(signet.reach(), "no");
    }
    let answer = reqwest::get(format!("http://{}/api/v1/regtest/events", gw.addr))
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(answer["onion_url"], onion_url);
}

#[tokio::test]
async fn without_a_name_of_its_own_clearnet_points_at_the_onion() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.events.as_mut().unwrap().address = None;
        c.onion = Some(onion_at(Some(ONION)));
    })
    .await;
    let answer = reqwest::get(format!("http://{}/api/v1/regtest/events", gw.addr))
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(answer["offered"], false);
    assert_eq!(answer["url"], "");
    assert_eq!(answer["onion_url"], format!("http://{ONION}"));
    assert_eq!(EventsInfo::of(&gw.state, "regtest").reach(), "tor");
    assert_eq!(
        EventsInfo::of(gw.onion_state.as_ref().unwrap(), "regtest").reach(),
        "onion"
    );
}

#[tokio::test]
async fn an_onion_without_an_address_names_none() {
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.events.as_mut().unwrap().address = None;
        c.onion = Some(onion_at(None));
    })
    .await;
    for state in [&gw.state, gw.onion_state.as_ref().unwrap()] {
        let info = EventsInfo::of(state, "regtest");
        assert!(!info.offered);
        assert_eq!(info.onion_url, "");
        assert_eq!(info.reach(), "no");
    }
}

#[tokio::test]
async fn the_built_pages_show_the_sdks_where_the_stream_is_served() {
    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run this test");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.static_dir = Some(build.into())
    })
    .await;
    let page = |path: &'static str| async move {
        let mut text = String::new();
        for _ in 0..200 {
            text = reqwest::get(format!("http://{}{path}", gw.addr))
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            if text.contains(r#"data-fresh="live""#) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(!text.contains("__SATD_"), "{path}: a marker is unfilled");
        text
    };
    // With script off: the entry, its address and the SDKs' links are in
    // the page as sent.
    let home = page("/regtest").await;
    assert!(home.contains(r#"data-events-reach="direct""#), "{home}");
    // The snippets are coloured token by token: match their text.
    let words = text_of(&home);
    assert!(words.contains("StreamClient::builder(\"https://events.example.org\")"));
    assert!(words.contains("satdevents.Dial(ctx, \"https://events.example.org\""));
    assert!(home.contains("https://crates.io/crates/satd-events-client"));
    assert!(home.contains("https://pkg.go.dev/github.com/epochbtc/satd/clients/go"));
    let api = page("/regtest/api").await;
    assert!(api.contains(r#"data-events-reach="direct""#));
    assert!(api.contains("mempool, chain, heartbeat"));
    // signet has no stream: the entry is hidden.
    assert!(page("/signet").await.contains(r#"data-events-reach="no""#));
}

/// A page's text with its tags taken out and the usual entities read, so a
/// snippet the page colours token by token can be matched as written.
fn text_of(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[tokio::test]
async fn the_built_pages_show_the_sdks_over_tor_where_only_the_onion_streams() {
    let Some(build) = std::env::var_os("SATD_SITE_WEB_BUILD") else {
        eprintln!("SATD_SITE_WEB_BUILD is not set; build web/ and set it to run this test");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (_chain, rpc) = chain().await;
    let (_node, events) = fake_events().await;
    let gw = start(rpc, events, dir.path(), |c| {
        c.static_dir = Some(build.into());
        c.events.as_mut().unwrap().address = None;
        c.onion = Some(onion_at(Some(ONION)));
    })
    .await;
    let page = |path: &'static str| async move {
        let text = reqwest::get(format!("http://{}{path}", gw.addr))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(!text.contains("__SATD_"), "{path}: a marker is unfilled");
        text
    };
    // With script off, the page as sent says the stream is over Tor only,
    // and carries the snippets that reach it there.
    for path in ["/regtest", "/regtest/api"] {
        let text = page(path).await;
        assert!(text.contains(r#"data-events-reach="tor""#), "{path}");
        assert!(text.contains(&format!("http://{ONION}")), "{path}");
        let words = text_of(&text);
        assert!(
            words.contains(&format!("passthrough:///{ONION}:80")),
            "{path}"
        );
        assert!(
            words.contains(".socks5_proxy(\"127.0.0.1:9050\")"),
            "{path}"
        );
        assert!(text.contains("--socks5-hostname 127.0.0.1:9050"), "{path}");
    }
    let mcp = page("/regtest/mcp").await;
    assert!(mcp.contains(&format!("http://{ONION}/regtest/mcp/")));
}

#[tokio::test]
async fn a_real_node_streams_through_the_gateway() {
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
    let (rpc_port, p2p_port, grpc_port) = (free(), free(), free());
    let sha = |token: &str| {
        use sha2::Digest as _;
        sha2::Sha256::digest(token.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let read_token = "0123456789abcdef0123456789abcdef";
    let stream_token = "fedcba9876543210fedcba9876543210";
    let authfile = dir.path().join("auth.toml");
    std::fs::write(
        &authfile,
        format!(
            "version = 1\n[[token]]\nid = \"site-read\"\nhash = \"sha256:{}\"\n\
             capabilities = [\"rpc:read\"]\n\
             [[token]]\nid = \"site-events\"\nhash = \"sha256:{}\"\n\
             capabilities = [\"stream:subscribe\", \"stream:watch\"]\nwatch_quota = 1000\n\
             rate_limit = \"20/s\"\n",
            sha(read_token),
            sha(stream_token)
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
        .arg(format!("--events-grpc-bind=127.0.0.1:{grpc_port}"))
        .arg("--events-grpc-auth")
        .arg("--events-region=rack-7")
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
    // A regtest address's script, and its scripthash.
    let address = "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080";
    let script = [
        0x00, 0x14, 0x75, 0x1e, 0x76, 0xe8, 0x19, 0x91, 0x96, 0xd4, 0x54, 0x94, 0x1c, 0x45, 0xd1,
        0xb3, 0xa3, 0x23, 0xf1, 0x43, 0x3b, 0xd6,
    ];
    let scripthash: [u8; 32] = {
        use sha2::Digest as _;
        sha2::Sha256::digest(script).into()
    };
    let mine = |n: u64| {
        let rpc = rpc.clone();
        let (user, pass) = (user.to_owned(), pass.to_owned());
        async move {
            for _ in 0..600 {
                let sent = reqwest::Client::new()
                    .post(&rpc)
                    .basic_auth(&user, Some(&pass))
                    .json(
                        &json!({"jsonrpc": "2.0", "id": 1, "method": "generatetoaddress",
                        "params": [n, address]}),
                    )
                    .send()
                    .await;
                if let Ok(answer) = sent
                    && let Ok(v) = answer.json::<Value>().await
                    && v["result"].is_array()
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("the node mined nothing");
        }
    };
    mine(10).await;

    let key_file = dir.path().join("mcp.key");
    std::fs::write(&key_file, KEY).unwrap();
    let read = dir.path().join("read.token");
    std::fs::write(&read, read_token).unwrap();
    let events_token = dir.path().join("events.token");
    std::fs::write(&events_token, stream_token).unwrap();
    let mut mcp = McpConfig::new(key_file);
    mcp.memory_kib = 64;
    mcp.difficulty = 4;
    let mut net = network("regtest", "127.0.0.1:1".parse().unwrap());
    net.rpc_url = rpc.clone();
    net.rpc_token_file = Some(read);
    let mut e: EventsConfig = toml::from_str("").unwrap();
    e.endpoints = vec![EventsEndpointConfig {
        network: "regtest".into(),
        url: format!("http://127.0.0.1:{grpc_port}"),
        token_file: events_token,
    }];
    let config = Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        static_dir: None,
        data_dir: Some(dir.path().join("data")),
        trusted_proxies: vec![],
        onion: None,
        wallet_onion: None,
        metrics: None,
        events: Some(e),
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
        networks: vec![net],
    };
    config.validate().unwrap();
    let gw = satd_site::start(&config).await.unwrap();
    let token = token(gw.addr, "regtest").await;

    let mut client = sdk(gw.addr, &token).await;
    let mut blocks = client
        .subscribe(SubscribeOptions {
            categories: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(client.node_version().is_some_and(|v| v.starts_with("0.")));
    let (handle, mut watch) = client.watch().await.unwrap();
    handle.add_scripts([(scripthash, None)]).await.unwrap();
    // Give the add time to land before the block that pays the script.
    tokio::time::sleep(Duration::from_millis(500)).await;
    mine(1).await;

    let height = loop {
        if let Event::BlockConnected { height, .. } = next(&mut blocks).await {
            break height;
        }
    };
    assert_eq!(height, 11);
    loop {
        match next(&mut watch).await {
            Event::ScriptMatched {
                scripthash: matched,
                confirmed,
                ..
            } if confirmed => {
                assert_eq!(matched, scripthash.to_vec());
                break;
            }
            Event::WatchAddRejected(r) => panic!("{r:?}"),
            _ => {}
        }
    }
    // The stamp the node set (its region among it) never reaches a client.
    // A second token: the first has its two streams open.
    let token = self::token(gw.addr, "regtest").await;
    let mut raw = raw(gw.addr).await;
    let mut s = raw
        .subscribe(with_token(
            pb::SubscribeRequest {
                categories: 2,
                ..Default::default()
            },
            &token,
        ))
        .await
        .unwrap()
        .into_inner();
    mine(1).await;
    let e = tokio::time::timeout(Duration::from_secs(10), s.message())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let stamp = e.stamp.unwrap();
    assert!(stamp.node_id.is_empty() && stamp.region.is_empty());
}
