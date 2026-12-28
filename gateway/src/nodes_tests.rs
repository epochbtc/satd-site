use serde_json::{Value, json};

use super::*;
use crate::history::check;

const A: &str = "00112233445566778899aabbccddeeff";
const B: &str = "ffeeddccbbaa99887766554433221100";
const ONION: &str = "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion";

#[derive(Clone)]
struct N {
    id: &'static str,
    ua: &'static str,
    height: u64,
    services: u64,
    network: &'static str,
    transport: &'static str,
    family: Option<&'static str>,
    fingerprint: &'static str,
    confidence: &'static str,
    asn: Value,
    last_seen: u64,
}

fn n(id: &'static str) -> N {
    N {
        id,
        ua: "/Satoshi:29.0.0/",
        height: 100,
        services: 1 | 8 | 1024,
        network: if id.ends_with(".onion") {
            "onion"
        } else {
            "ipv4"
        },
        transport: "v2_and_v1",
        family: Some("core"),
        fingerprint: "core/high",
        confidence: "high",
        asn: json!("AS64496"),
        last_seen: 0,
    }
}

/// A keyed export at `t` of `nodes`, as `history::check` projects it.
fn projected(t: u64, nodes: &[N]) -> Value {
    let mut map = serde_json::Map::new();
    for x in nodes {
        map.insert(
            x.id.to_owned(),
            json!([70016, x.ua, null, x.services, x.height, null, null, null, null, null,
                null, x.asn, null,
                {"network": x.network, "port": "default", "transport": x.transport,
                 "v2_advertised": true, "family": x.family, "fingerprint": x.fingerprint,
                 "confidence": x.confidence, "claimed": "core", "mismatch": false,
                 "chain_check": null, "last_seen": if x.last_seen == 0 { t } else { x.last_seen }}]),
        );
    }
    let export = json!({"timestamp": t, "total_nodes": nodes.len(), "latest_height": 106,
        "nodes": map, "satd": {"export": "keyed", "chain": "main"}});
    check(&export).unwrap().0
}

#[test]
fn a_row_is_the_exports_fields_by_name() {
    let mut fake = n(B);
    fake.family = None;
    fake.fingerprint = "fake/core";
    fake.confidence = "high";
    let p = projected(1000, &[n(A), fake, n(ONION)]);
    let rows = rows_of(&p);
    assert_eq!(rows.len(), 3);
    let a = &rows[0];
    assert_eq!(a.id, A);
    assert_eq!(a.user_agent.as_deref(), Some("/Satoshi:29.0.0/"));
    assert_eq!(a.height, Some(100));
    assert_eq!(a.services, Some(1033));
    assert_eq!(a.implementation, "core");
    assert_eq!(a.confidence.as_deref(), Some("high"));
    assert_eq!(a.asn.as_deref(), Some("AS64496"));
    assert_eq!(a.last_seen, Some(1000));
    // A node not told apart carries no confidence.
    let b = rows.iter().find(|r| r.id == B).unwrap();
    assert_eq!(b.implementation, "fake");
    assert_eq!(b.confidence, None);
    let o = rows.iter().find(|r| r.id == ONION).unwrap();
    assert_eq!(o.network, "onion");
}

#[test]
fn a_node_unchanged_in_consecutive_exports_is_one_run() {
    let mut index = NodeIndex::default();
    for t in [100, 200, 300] {
        let mut a = n(A);
        a.height = t;
        index.add(&projected(t, &[a]), t);
    }
    let runs = &index.runs[A];
    assert_eq!(runs.len(), 1);
    assert_eq!((runs[0].from, runs[0].to), (100, 300));
    assert_eq!(runs[0].height, Some(300));
}

#[test]
fn a_new_version_or_a_missed_export_starts_a_run() {
    let mut index = NodeIndex::default();
    index.add(&projected(100, &[n(A), n(B)]), 100);
    let mut a = n(A);
    a.ua = "/Satoshi:30.0.0/";
    index.add(&projected(200, &[a.clone()]), 200);
    index.add(&projected(300, &[a, n(B)]), 300);
    assert_eq!(index.runs[A].len(), 2);
    assert_eq!(
        index.runs[A][1].user_agent.as_deref(),
        Some("/Satoshi:30.0.0/")
    );
    // B missed the export at 200.
    let b = &index.runs[B];
    assert_eq!(b.len(), 2);
    assert_eq!(
        (b[0].from, b[0].to, b[1].from, b[1].to),
        (100, 100, 300, 300)
    );
    // An export no newer than the last is not added.
    index.add(&projected(300, &[n(A)]), 300);
    assert_eq!(index.times, vec![100, 200, 300]);
}

#[test]
fn retention_trims_runs_drops_empty_ones_and_joins_what_it_closes_up() {
    let mut index = NodeIndex::default();
    index.add(&projected(100, &[n(A), n(B)]), 100);
    index.add(&projected(200, &[n(B)]), 200);
    index.add(&projected(300, &[n(A), n(B)]), 300);
    index.add(&projected(400, &[n(A)]), 400);
    // A missed 200: two runs. B was seen only up to 300.
    assert_eq!(index.runs[A].len(), 2);
    // The export at 200 goes: A's runs now meet, and are one.
    index.retain(&[100, 300, 400]);
    assert_eq!(index.times, vec![100, 300, 400]);
    let a = &index.runs[A];
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!((a[0].from, a[0].to), (100, 400));
    // Then 100 and 300 go: B spans no kept export and is dropped.
    index.retain(&[400]);
    assert!(!index.runs.contains_key(B));
    assert_eq!((index.runs[A][0].from, index.runs[A][0].to), (400, 400));
}

#[test]
fn a_nodes_history_is_newest_first_with_the_exports_it_missed() {
    let mut index = NodeIndex::default();
    index.add(&projected(100, &[n(B)]), 100);
    index.add(&projected(200, &[n(A), n(B)]), 200);
    index.add(&projected(300, &[n(B)]), 300);
    index.add(&projected(400, &[n(A), n(B)]), 400);
    index.add(&projected(500, &[n(B)]), 500);
    let v = index.node(A).unwrap();
    assert_eq!(v.kept, 5);
    assert_eq!(v.seen_in, 2);
    assert_eq!(v.first_seen, Some(200));
    assert_eq!(v.last_seen_in, Some(400));
    assert!(v.current.is_none(), "not in the latest export");
    let shape: Vec<(bool, u64, u64, usize)> = v
        .history
        .iter()
        .map(|e| (e.seen, e.from, e.to, e.snapshots))
        .collect();
    assert_eq!(
        shape,
        vec![
            (false, 500, 500, 1),
            (true, 400, 400, 1),
            (false, 300, 300, 1),
            (true, 200, 200, 1),
            (false, 100, 100, 1),
        ]
    );
    // B is in the latest, with its row.
    let b = index.node(B).unwrap();
    assert_eq!(b.current.unwrap().id, B);
    assert_eq!(b.history.len(), 1);
    assert_eq!(b.history[0].snapshots, 5);
    // A node no kept export lists is none.
    assert!(index.node("0123456789abcdef0123456789abcdef").is_none());
}

#[test]
fn an_onion_is_looked_up_by_its_address() {
    let mut index = NodeIndex::default();
    index.add(&projected(100, &[n(ONION)]), 100);
    let v = index.node(ONION).unwrap();
    assert_eq!(v.current.unwrap().network, "onion");
    assert!(valid_id(ONION));
    assert!(valid_id(&format!("{ONION}:8334")));
    assert!(valid_id(A));
    for bad in [
        "",
        "node",
        "198.51.100.23",
        "198.51.100.23:8333",
        "[2001:db8::1]:8333",
        "00112233445566778899AABBCCDDEEFF",
        "00112233445566778899aabbccddeef",
        "example.onion",
        "../../etc/passwd",
    ] {
        assert!(!valid_id(bad), "{bad}");
    }
}

fn index_of(nodes: &[N]) -> NodeIndex {
    let mut index = NodeIndex::default();
    index.add(&projected(100_000, nodes), 100_000);
    index
}

fn ids(list: &ListPage) -> Vec<&str> {
    list.nodes.iter().map(|r| r.id.as_str()).collect()
}

#[test]
fn each_column_filters_the_list() {
    let mut b = n(B);
    b.network = "ipv6";
    b.ua = "/btcwire:0.5.0/btcd:0.24.2/";
    b.height = 90;
    b.services = 1 | 8;
    b.transport = "v1_only";
    b.family = Some("btcd");
    b.fingerprint = "btcd/high";
    b.asn = json!("other");
    b.last_seen = 100_000 - 3 * 3600;
    let mut o = n(ONION);
    o.asn = Value::Null;
    o.family = None;
    o.fingerprint = "closed-early";
    o.confidence = "none";
    let index = index_of(&[n(A), b, o]);
    let q = |query: &str| ids(&index.list(&Filters::parse(query))).join(" ");
    assert_eq!(q(""), format!("{A} {B} {ONION}"));
    assert_eq!(q("network=ipv6"), B);
    assert_eq!(q("ua=BTCD"), B);
    // In slashes, the whole user agent: a prefix of it is no match.
    assert_eq!(q("ua=%2Fbtcwire%3A0.5.0%2Fbtcd%3A0.24.2%2F"), B);
    assert_eq!(q("ua=/btcwire:0.5.0/"), "");
    assert_eq!(q("height=tip"), format!("{A} {ONION}"));
    assert_eq!(q("height=behind"), B);
    assert_eq!(q("services=network_limited"), format!("{A} {ONION}"));
    assert_eq!(q("transport=v1_only"), B);
    assert_eq!(q("implementation=btcd"), B);
    assert_eq!(q("implementation=closed_early"), ONION);
    assert_eq!(q("asn=as64496"), format!("{A}"));
    assert_eq!(q("asn=other"), B);
    assert_eq!(q("asn=none"), ONION);
    assert_eq!(q("seen=1h"), format!("{A} {ONION}"));
    assert_eq!(q("seen=24h"), format!("{A} {B} {ONION}"));
    // Filters combine.
    assert_eq!(q("network=ipv4&height=tip"), A);
    // An unknown value is no filter at all, and is not kept.
    let f = Filters::parse("network=mars&transport=<script>&asn=AS12x");
    assert!(!f.any(), "{f:?}");
    assert_eq!(q("network=mars"), format!("{A} {B} {ONION}"));
}

#[test]
fn the_list_is_paged() {
    let ids_owned: Vec<String> = (0..250).map(|i| format!("{i:032x}")).collect();
    let nodes: Vec<N> = ids_owned
        .iter()
        .map(|id| n(Box::leak(id.clone().into_boxed_str())))
        .collect();
    let index = index_of(&nodes);
    let first = index.list(&Filters::parse(""));
    assert_eq!((first.page, first.pages, first.matched), (1, 3, 250));
    assert_eq!(first.nodes.len(), PER_PAGE);
    let last = index.list(&Filters::parse("page=3"));
    assert_eq!(last.nodes.len(), 50);
    assert_eq!(last.nodes[0].id, ids_owned[200]);
    // A page past the end is the last.
    let past = index.list(&Filters::parse("page=99"));
    assert_eq!(past.page, 3);
    assert_eq!(past.filters.page, 3);
    // Not a page: the first.
    assert_eq!(index.list(&Filters::parse("page=-1")).page, 1);
}

#[test]
fn a_user_agent_filter_is_cut_and_kept_as_text() {
    let long = "x".repeat(200);
    let f = Filters::parse(&format!("ua={long}"));
    assert_eq!(f.ua.as_deref().map(str::len), Some(UA_FILTER_MAX));
    let f = Filters::parse("ua=%3Cb%3E%0A&network=ipv4&page=2");
    assert_eq!(f.ua.as_deref(), Some("<b>"));
    assert_eq!(f.query(2), "network=ipv4&ua=%3Cb%3E&page=2");
    assert_eq!(f.query(1), "network=ipv4&ua=%3Cb%3E");
    assert_eq!(
        Filters::parse("asn=AS0064496").asn.as_deref(),
        Some("AS64496")
    );
    assert_eq!(Filters::parse("asn=64496").asn.as_deref(), Some("AS64496"));
}

#[test]
fn the_index_is_its_own_round_trip() {
    let mut index = NodeIndex::default();
    index.add(&projected(100, &[n(A), n(ONION)]), 100);
    index.add(&projected(200, &[n(A)]), 200);
    let json = serde_json::to_string(&index).unwrap();
    let back: NodeIndex = serde_json::from_str(&json).unwrap();
    assert_eq!(back, index);
}

#[test]
fn rows_go_with_the_export_they_are_from() {
    let mut index = NodeIndex::default();
    index.add(&projected(100, &[n(A)]), 100);
    index.add(&projected(200, &[n(B)]), 200);
    // The newest export is dropped: its rows are not shown as the older one's.
    index.retain(&[100]);
    assert_eq!(index.latest(), Some(100));
    assert!(index.rows.is_empty());
    assert_eq!(index.latest_height, None);
    let list = index.list(&Filters::parse(""));
    assert_eq!(list.matched, 0);
    // Retention that keeps the newest keeps its rows.
    index.add(&projected(300, &[n(A)]), 300);
    index.retain(&[300]);
    assert_eq!(index.rows.len(), 1);
}

#[test]
fn a_user_agent_in_slashes_is_matched_whole() {
    use crate::nodes::ua_matches;
    let knots = "/Satoshi:29.3.0/Knots:20260210/";
    // A Core version the Software page lists is not the Knots built on it.
    assert!(ua_matches("/Satoshi:29.3.0/", "/Satoshi:29.3.0/"));
    assert!(!ua_matches("/Satoshi:29.3.0/", knots));
    assert!(ua_matches("/satoshi:29.3.0/knots:20260210/", knots));
    // A comment is not part of the name the breakdown lists.
    assert!(ua_matches("/Satoshi:28.1.0/", "/Satoshi:28.1.0(home)/"));
    // So is the user agent as the node sent it.
    assert!(ua_matches(
        "/Satoshi:28.1.0(home)/",
        "/Satoshi:28.1.0(home)/"
    ));
    // Without both slashes, a part.
    assert!(ua_matches("Satoshi:29.3.0/", knots));
    assert!(ua_matches("/Satoshi:29.3", knots));
    assert!(ua_matches("/", knots));
    assert!(!ua_matches("/Satoshi:29.3.0/", ""));
}

#[test]
fn the_link_for_a_user_agent_cut_short_finds_its_nodes() {
    use crate::breakdown::{Breakdown, Named, user_agent_name, user_agent_query};
    use crate::nodes::ua_matches;
    // A comment early in a long user agent: the name drops it, then is cut.
    let raw = format!("/Satoshi:29.0.0(home)/{}/", "y".repeat(120));
    let name = user_agent_name(&raw);
    assert!(name.ends_with('…'));
    let b = Breakdown {
        user_agents_rest: vec![Named {
            name: name.clone(),
            count: 1,
        }],
        ..Breakdown::default()
    };
    let html = crate::breakdown::rest_rows("main", &b);
    let q = user_agent_query(&name);
    assert!(html.contains(&q));
    let f = Filters::parse(&q);
    assert!(ua_matches(f.ua.as_deref().unwrap(), &raw));

    // Cut just after a slash: the link is still a part, not a whole name.
    let raw = format!("/{}/{}/", "a".repeat(77), "b".repeat(20));
    let name = user_agent_name(&raw);
    assert!(name.ends_with("/…"), "{name}");
    let q = user_agent_query(&name);
    let f = Filters::parse(&q);
    assert!(!f.ua.as_deref().unwrap().ends_with('/'));
    assert!(ua_matches(f.ua.as_deref().unwrap(), &raw));

    // Cut just after two slashes.
    let raw = format!("/{}//{}/", "a".repeat(76), "b".repeat(20));
    let name = user_agent_name(&raw);
    assert!(name.ends_with("//…"), "{name}");
    let f = Filters::parse(&user_agent_query(&name));
    assert!(ua_matches(f.ua.as_deref().unwrap(), &raw));
}
