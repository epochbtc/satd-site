use super::*;
use serde_json::json;

/// A projected node: user agent, ASN, then the satd fields that matter.
#[allow(clippy::too_many_arguments)]
fn node(
    ua: Option<&str>,
    asn: Option<&str>,
    network: &str,
    transport: &str,
    family: Option<&str>,
    fingerprint: &str,
    confidence: Option<&str>,
    claimed: Option<&str>,
    mismatch: bool,
) -> Value {
    json!([70016, ua, null, 3081, 900000, null, null, null, null, null, null, asn, null,
        {"network": network, "port": "default", "transport": transport,
         "v2_advertised": transport.starts_with("v2"), "family": family,
         "fingerprint": fingerprint, "confidence": confidence, "claimed": claimed,
         "mismatch": mismatch, "chain_check": null, "last_seen": 1}])
}

fn export(nodes: Vec<Value>, min: Option<u64>) -> Value {
    let mut map = serde_json::Map::new();
    for (i, n) in nodes.into_iter().enumerate() {
        map.insert(format!("{i:032x}"), n);
    }
    json!({"timestamp": 1_790_006_400, "total_nodes": map.len(), "latest_height": 1,
           "nodes": map,
           "satd": {"export": "keyed", "asn_min_count": min,
                    "learned_not_dialled": {"i2p": 200, "cjdns": 34}}})
}

#[test]
fn implementations_by_confidence_claims_fakes_and_mismatches() {
    let core = |conf: &str| {
        node(
            Some("/Satoshi:28.1.0/"),
            Some("AS64496"),
            "ipv4",
            "v2_and_v1",
            Some("core"),
            "core/high",
            Some(conf),
            Some("core"),
            false,
        )
    };
    let nodes = vec![
        core("high"),
        core("high"),
        core("low"),
        // Says btcd, behaves as Core.
        node(
            Some("/btcd:0.24.2/"),
            Some("AS64496"),
            "ipv6",
            "v1_only",
            Some("core"),
            "core/high",
            None,
            Some("btcd"),
            true,
        ),
        // Says Core, nothing matched.
        node(
            Some("/Satoshi:99.0.0/"),
            Some("other"),
            "onion",
            "v1_v2_untried",
            None,
            "core/claimed",
            Some("claimed"),
            Some("core"),
            false,
        ),
        // Says Core, acts as no node does.
        node(
            Some("/Satoshi:25.0.0/"),
            None,
            "ipv4",
            "v1_only",
            None,
            "fake/core",
            None,
            Some("core"),
            false,
        ),
        node(
            Some("/Satoshi:28.1.0/"),
            None,
            "ipv4",
            "v1_only",
            None,
            "closed-early",
            None,
            Some("core"),
            false,
        ),
        // A family this gateway does not name.
        node(
            Some("/newnode:1.0/"),
            Some("AS64497"),
            "ipv4",
            "v2_only",
            Some("newnode"),
            "newnode/high",
            Some("high"),
            None,
            false,
        ),
    ];
    let b = Breakdown::of(&export(nodes, Some(1)));
    assert_eq!(b.total, 8);
    assert_eq!(
        b.confidence["core"],
        Confidence {
            high: 2,
            low: 1,
            mismatch: 1
        }
    );
    assert_eq!(b.confidence["other"].high, 1);
    assert_eq!(b.claimed["core"], 1);
    assert_eq!(b.closed_early, 1);
    assert_eq!(b.unknown, 0);
    // Every node is in exactly one class.
    let judged: u64 = b
        .confidence
        .values()
        .map(|c| c.high + c.low + c.mismatch)
        .sum();
    let claimed: u64 = b.claimed.values().sum();
    let fake: u64 = b.fake.values().sum();
    assert_eq!(
        judged + claimed + fake + b.closed_early + b.unknown,
        b.total
    );
    assert_eq!(b.fake["core"], 1);
    assert_eq!(
        b.mismatches,
        [Mismatch {
            claimed: "btcd".into(),
            observed: "core".into(),
            count: 1
        }]
    );
    assert_eq!(b.transport.ipv4.v2_and_v1, 3);
    assert_eq!(b.transport.ipv6.v1_only, 1);
    assert_eq!(b.transport.onion.v1_v2_untried, 1);
    assert_eq!(b.transport.ipv4.v2_advertised, 4);
    assert_eq!(
        b.asns[0],
        Named {
            name: "AS64496".into(),
            count: 4
        }
    );
    assert_eq!(b.asns_other, 1);
    assert_eq!(b.asns_unknown, 2);
    assert_eq!((b.learned_i2p, b.learned_cjdns), (Some(200), Some(34)));
}

#[test]
fn user_agents_lose_their_comments_and_small_ones_fold() {
    assert_eq!(
        user_agent_name("/Satoshi:28.1.0(home-node)/"),
        "/Satoshi:28.1.0/"
    );
    assert_eq!(
        user_agent_name("/Satoshi:28.1.0(a(b))/Knots:20250305/"),
        "/Satoshi:28.1.0/Knots:20250305/"
    );
    assert_eq!(user_agent_name("/x\u{7}y/"), "/xy/");
    let long = format!("/{}/", "a".repeat(200));
    assert_eq!(user_agent_name(&long).chars().count(), UA_MAX_CHARS);

    let ua = |s: &str| {
        node(
            Some(s),
            None,
            "ipv4",
            "v1_only",
            Some("core"),
            "core/high",
            Some("high"),
            Some("core"),
            false,
        )
    };
    let mut nodes: Vec<Value> = (0..3).map(|_| ua("/Satoshi:28.1.0(alice)/")).collect();
    nodes.extend((0..3).map(|_| ua("/Satoshi:27.0.0/")));
    // Two nodes only: under the minimum count of three, so folded.
    nodes.extend((0..2).map(|_| ua("/Satoshi:26.0.0(rare)/")));
    nodes.push(node(
        None,
        None,
        "ipv4",
        "v1_only",
        None,
        "closed-early",
        None,
        None,
        false,
    ));
    let b = Breakdown::of(&export(nodes, Some(3)));
    assert_eq!(
        b.user_agents,
        [
            Named {
                name: "/Satoshi:27.0.0/".into(),
                count: 3
            },
            Named {
                name: "/Satoshi:28.1.0/".into(),
                count: 3
            },
        ]
    );
    assert_eq!(b.user_agents_other, 2);
    assert_eq!(b.user_agents_none, 1);
    assert_eq!(b.user_agent_min_count, 3);
    // No comment, and so no operator's own text, is kept.
    let served = serde_json::to_string(&b).unwrap();
    assert!(
        !served.contains("alice") && !served.contains("rare"),
        "{served}"
    );
}

#[test]
fn the_top_is_cut_and_the_rest_counted() {
    let nodes: Vec<Value> = (0..(TOP as u64 + 5))
        .flat_map(|i| {
            let asn = format!("AS{}", 64500 + i);
            (0..=i).map(move |_| asn.clone())
        })
        .map(|asn| {
            node(
                Some("/Satoshi:28.1.0/"),
                Some(&asn),
                "ipv4",
                "v1_only",
                Some("core"),
                "core/high",
                Some("high"),
                Some("core"),
                false,
            )
        })
        .collect();
    let b = Breakdown::of(&export(nodes, None));
    assert_eq!(b.asns.len(), TOP);
    assert_eq!(b.asns[0].name, format!("AS{}", 64500 + TOP as u64 + 4));
    // The five smallest: 1 + 2 + 3 + 4 + 5 nodes.
    assert_eq!(b.asns_other, 15);
    assert_eq!(b.asn_min_count, None);
    assert_eq!(b.user_agent_min_count, DEFAULT_MIN_COUNT);
}

#[test]
fn a_node_nothing_matched_and_that_names_nothing_is_unknown() {
    let nodes = vec![
        node(
            Some("/odd:1/"),
            None,
            "ipv4",
            "v1_only",
            None,
            "unknown",
            None,
            None,
            false,
        ),
        // No observation at all.
        node(None, None, "ipv6", "v1_only", None, "", None, None, false),
    ];
    let b = Breakdown::of(&export(nodes, Some(1)));
    assert_eq!(b.unknown, 2);
    assert_eq!(b.closed_early, 0);
    assert_eq!(b.total, 2);
}

fn agent(s: &str) -> Value {
    node(
        Some(s),
        None,
        "ipv4",
        "v1_only",
        Some("core"),
        "core/high",
        Some("high"),
        Some("core"),
        false,
    )
}

#[test]
fn the_user_agents_in_other_are_listed_most_first_up_to_the_cap() {
    // 16 user agents on 2 nodes each, past the top 15, and one on 1 node,
    // below the minimum count of 2: both kinds are in `other`.
    let mut nodes = Vec::new();
    for i in 0..16 {
        let name = format!("/Satoshi:{i:02}.0.0/");
        nodes.push(agent(&name));
        nodes.push(agent(&name));
    }
    nodes.push(agent("/rare:1/"));
    let b = Breakdown::of(&export(nodes, Some(2)));
    assert_eq!(b.user_agents.len(), TOP);
    assert_eq!(b.user_agents_other, 3);
    let rest: Vec<(&str, u64)> = b
        .user_agents_rest
        .iter()
        .map(|n| (n.name.as_str(), n.count))
        .collect();
    assert_eq!(rest, [("/Satoshi:15.0.0/", 2), ("/rare:1/", 1)]);
    assert_eq!(b.user_agents_unlisted, 0);
    // The rest's counts add up to `other`.
    assert_eq!(
        b.user_agents_rest.iter().map(|n| n.count).sum::<u64>(),
        b.user_agents_other
    );

    // Past the cap, the smallest are counted, not listed.
    let nodes: Vec<Value> = (0..UA_REST_MAX + TOP + 3)
        .map(|i| agent(&format!("/x:{i:04}/")))
        .collect();
    let b = Breakdown::of(&export(nodes, Some(1)));
    assert_eq!(b.user_agents_rest.len(), UA_REST_MAX);
    assert_eq!(b.user_agents_unlisted, 3);
    assert_eq!(b.user_agents_other, (UA_REST_MAX + 3) as u64);
}

#[test]
fn the_rest_rows_link_each_user_agent_to_its_nodes_escaped() {
    let b = Breakdown {
        user_agents_rest: vec![
            Named {
                name: "/a&b\"<c>'/".into(),
                count: 1200,
            },
            Named {
                name: format!("/{}…", "x".repeat(UA_MAX_CHARS - 2)),
                count: 1,
            },
        ],
        user_agents_unlisted: 2,
        ..Breakdown::default()
    };
    let html = rest_rows("signet", &b);
    assert_eq!(
        html,
        format!(
            "<li><a href=\"/signet/network/nodes?ua=%2Fa%26b%22%3Cc%3E%27%2F\">/a&amp;b&quot;&lt;c&gt;&#39;/</a> <span class=\"n\">1,200</span></li>\
             <li><a href=\"/signet/network/nodes?ua=%2F{x}\">/{x}…</a> <span class=\"n\">1</span></li>\
             <li class=\"more\">2 more, each on fewer nodes</li>",
            x = "x".repeat(UA_MAX_CHARS - 2)
        )
    );
    assert_eq!(rest_rows("main", &Breakdown::default()), "");
}
