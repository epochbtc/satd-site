use std::collections::HashMap;

use serde_json::json;

use super::*;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../../web/src/lib/nap-vectors.json")).unwrap()
}

/// `getnapreport` as satd answers it (`node/src/nap/report.rs`): keys by
/// bytes, every bucket listed, and fields this gateway does not name.
pub(crate) fn report_answer() -> Value {
    let value = |value: &str, w: u64, n: u64, share: u64, cov: u64| {
        json!({
            "value": value, "weight_sat": w, "outpoints": n,
            "share_ppm": share, "coverage_ppm": cov,
            "value_tiers": [
                {"tier": "<0.01", "weight_sat": 0, "outpoints": 0},
                {"tier": "0.01-1", "weight_sat": w, "outpoints": n},
                {"tier": "1-100", "weight_sat": 0, "outpoints": 0},
                {"tier": ">=100", "weight_sat": 0, "outpoints": 0}],
            "anchor_age": [
                {"blocks": "<2016", "weight_sat": w, "outpoints": n},
                {"blocks": "<13104", "weight_sat": 0, "outpoints": 0},
                {"blocks": "<26208", "weight_sat": 0, "outpoints": 0}],
            "coin_age": [
                {"blocks": "<13104", "weight_sat": w, "outpoints": n},
                {"blocks": "<52416", "weight_sat": 0, "outpoints": 0},
                {"blocks": "<104832", "weight_sat": 0, "outpoints": 0},
                {"blocks": "<262080", "weight_sat": 0, "outpoints": 0},
                {"blocks": ">=262080", "weight_sat": 0, "outpoints": 0}],
            "script_types": [
                {"type": "p2pkh", "weight_sat": 0, "outpoints": 0},
                {"type": "p2sh", "weight_sat": 0, "outpoints": 0},
                {"type": "p2wpkh", "weight_sat": w, "outpoints": n},
                {"type": "p2wsh", "weight_sat": 0, "outpoints": 0},
                {"type": "p2tr", "weight_sat": 0, "outpoints": 0},
                {"type": "other", "weight_sat": 0, "outpoints": 0}],
            "concentration": {"top10_ppm": 1_000_000, "top100_ppm": 1_000_000},
            "not_named": "do not serve me"
        })
    };
    json!({
        "height": 150, "hash": "ab".repeat(32), "utxo_total_sat": 750_000_000_000u64,
        "digest": "cd".repeat(32), "attestations": 5, "invalid": 0, "counting": 4,
        "unit": "do not serve me",
        "keys": [
            {"key": "a.small", "weight_sat": 2_000_000, "outpoints": 1, "coverage_ppm": 2,
             "withdrawn": {"weight_sat": 0, "outpoints": 0},
             "values": [value("yes", 2_000_000, 1, 1_000_000, 2)]},
            {"key": "bip_xyz.support", "weight_sat": 75_000_000, "outpoints": 2,
             "coverage_ppm": 100, "withdrawn": {"weight_sat": 1_000_000, "outpoints": 1},
             "values": [value("no", 25_000_000, 1, 333_333, 33),
                        value("yes", 50_000_000, 1, 666_666, 66)]}
        ]
    })
}

#[test]
fn formatting_matches_the_frontends_vectors() {
    let v = vectors();
    for c in v["btc"].as_array().unwrap() {
        assert_eq!(btc(c[0].as_u64().unwrap()), c[1], "btc {c}");
    }
    for c in v["ppm"].as_array().unwrap() {
        assert_eq!(ppm(c[0].as_u64().unwrap()), c[1], "ppm {c}");
    }
    for c in v["segment"].as_array().unwrap() {
        assert_eq!(key_segment(c[0].as_str().unwrap()), c[1], "segment {c}");
    }
    for c in v["bucket_words"].as_array().unwrap() {
        let words = bucket_words(c[0].as_str().unwrap(), c[1].as_str().unwrap());
        assert_eq!(words, c[2], "bucket {c}");
    }
}

#[test]
fn the_overview_matches_the_frontends_vectors() {
    for case in vectors()["overview"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let nap: Option<Nap> = serde_json::from_value(case["nap"].clone()).unwrap();
        let peers: Option<NapPeers> = serde_json::from_value(case["peers"].clone()).unwrap();
        let mut text = HashMap::new();
        let rows = values(
            case["network"].as_str().unwrap(),
            nap.as_ref(),
            peers.as_ref(),
            &mut |k, v| {
                text.insert(k, v);
            },
        );
        assert_eq!(rows, case["rows"], "{name}");
        let want = case["slots"].as_object().unwrap();
        for slot in SLOTS {
            assert_eq!(
                text.get(slot).map_or("", String::as_str),
                want.get(slot).and_then(Value::as_str).unwrap_or(""),
                "{name} {slot}"
            );
        }
        assert_eq!(text.len(), want.len(), "{name}: {text:?}");
    }
}

#[test]
fn a_keys_page_matches_the_frontends_vectors() {
    for case in vectors()["keys"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let view: KeyView = serde_json::from_value(case["view"].clone()).unwrap();
        let mut text = HashMap::new();
        let (rows, breakdowns) =
            key_values(case["network"].as_str().unwrap(), &view, &mut |k, v| {
                text.insert(k, v);
            });
        assert_eq!(rows, case["rows"], "{name}");
        assert_eq!(breakdowns, case["breakdowns"], "{name}");
        let want = case["slots"].as_object().unwrap();
        for slot in KEY_SLOTS {
            assert_eq!(
                text.get(slot).map_or("", String::as_str),
                want.get(slot).and_then(Value::as_str).unwrap_or(""),
                "{name} {slot}"
            );
        }
        assert_eq!(text.len(), want.len(), "{name}: {text:?}");
    }
}

#[test]
fn the_report_is_projected_by_name_heaviest_first() {
    let r = Report::project(&report_answer()).unwrap();
    assert_eq!(
        (r.height, r.attestations, r.invalid, r.counting),
        (150, 5, 0, 4)
    );
    assert_eq!(r.utxo_total_sat, 750_000_000_000);
    let keys: Vec<&str> = r.keys.iter().map(|k| k.key.as_str()).collect();
    assert_eq!(keys, ["bip_xyz.support", "a.small"]);
    let k = &r.keys[0];
    assert_eq!(
        k.withdrawn,
        Sum {
            weight_sat: 1_000_000,
            outpoints: 1
        }
    );
    let values: Vec<&str> = k.values.iter().map(|v| v.value.as_str()).collect();
    assert_eq!(values, ["yes", "no"]);
    let b = k.values[0].breakdowns.as_ref().unwrap();
    assert_eq!(b.value_tiers[1].label, "0.01-1");
    assert_eq!(b.script_types[2].label, "p2wpkh");
    assert_eq!(b.coin_age.len(), 5);
    assert_eq!(b.concentration.top100_ppm, 1_000_000);
    let served = serde_json::to_string(&r).unwrap();
    assert!(!served.contains("do not serve me"), "{served}");
}

#[test]
fn a_missing_or_mistyped_field_is_an_error_not_a_default() {
    let mut a = report_answer();
    a.as_object_mut().unwrap().remove("counting");
    let e = Report::project(&a).unwrap_err();
    assert!(e.to_string().contains("counting"), "{e}");
    let mut a = report_answer();
    a["keys"][0]["values"][0]["anchor_age"][0]["blocks"] = json!(2016);
    let e = Report::project(&a).unwrap_err();
    assert!(e.to_string().contains("anchor_age"), "{e}");
    assert!(Report::project(&json!([])).is_err());
}

#[test]
fn a_report_of_many_keys_keeps_the_heaviest_and_counts_the_rest() {
    let mut a = report_answer();
    let key = a["keys"][0].clone();
    let mut keys = Vec::new();
    for i in 0..MAX_KEYS + 3 {
        let mut k = key.clone();
        k["key"] = json!(format!("k{i:05}"));
        k["weight_sat"] = json!(10_000 + i);
        let values: Vec<Value> = (0..MAX_VALUES + 2)
            .map(|j| {
                let mut v = key["values"][0].clone();
                v["value"] = json!(format!("v{j}"));
                v["weight_sat"] = json!(j);
                v
            })
            .collect();
        k["values"] = json!(values);
        keys.push(k);
    }
    a["keys"] = json!(keys);
    let r = Report::project(&a).unwrap();
    assert_eq!(r.keys.len(), MAX_KEYS);
    assert_eq!(r.keys_left_out, 3);
    assert_eq!(r.keys_total(), (MAX_KEYS + 3) as u64);
    // Heaviest first: the last keys asked are the heaviest.
    assert_eq!(r.keys[0].key, format!("k{:05}", MAX_KEYS + 2));
    assert_eq!(r.keys[0].values.len(), MAX_VALUES);
    assert_eq!(r.keys[0].values_left_out, 2);
    assert_eq!(r.keys[0].values[0].value, format!("v{}", MAX_VALUES + 1));

    // The overview's summary: the top keys and values, no breakdowns, and
    // the rest counted.
    let s = r.summary(TOP_KEYS, TOP_VALUES);
    assert_eq!(s.keys.len(), TOP_KEYS);
    assert_eq!(s.keys_total(), r.keys_total());
    assert_eq!(s.keys[0].values.len(), TOP_VALUES);
    assert_eq!(s.keys[0].values_total(), r.keys[0].values_total());
    assert!(s.keys[0].values.iter().all(|v| v.breakdowns.is_none()));
    let rows = key_rows("main", &s);
    assert_eq!(rows.matches("<section class=\"key\">").count(), TOP_KEYS);
    assert!(rows.ends_with(&format!(
        "<p class=\"more\">{} more keys with less weight are not shown here; \
         <a href=\"/api/v1/main/nap/keys\" rel=\"external\">every key</a> is listed in the JSON.</p>",
        count((MAX_KEYS + 3 - TOP_KEYS) as u64)
    )));
    // The same rows from the whole report: what the app draws from the API.
    assert_eq!(rows, key_rows("main", &r));
}

#[test]
fn a_keys_page_breaks_down_its_heaviest_values_only() {
    let r = Report::project(&report_answer()).unwrap();
    let mut k = r.keys[0].clone();
    let v = k.values[0].clone();
    k.values = (0..BREAKDOWN_VALUES + 2)
        .map(|i| Stated {
            value: format!("v{i}"),
            ..v.clone()
        })
        .collect();
    let html = breakdowns("signet", &k);
    assert_eq!(
        html.matches("<section class=\"value\"").count(),
        BREAKDOWN_VALUES
    );
    assert!(html.ends_with(
        "The other 2 values are broken down the same way in \
         <a href=\"/api/v1/signet/nap/keys/bip_xyz.support\" rel=\"external\">the JSON</a>.</p>"
    ));
}

#[test]
fn keys_and_values_are_escaped_and_linked_by_one_segment() {
    let mut r = Report::project(&report_answer()).unwrap();
    r.keys[0].key = "<a href=\"x\">/../attest".into();
    r.keys[0].values[0].value = "<script>&".into();
    let rows = key_rows("signet", &r);
    assert!(
        !rows.contains("<script>") && !rows.contains("<a href=\"x\""),
        "{rows}"
    );
    assert!(rows.contains("&lt;script&gt;&amp;"), "{rows}");
    assert!(
        rows.contains("href=\"/signet/nap/%3Ca%20href%3D%22x%22%3E%2F..%2Fattest\""),
        "{rows}"
    );
}

#[test]
fn a_key_is_printable_ascii_of_1_to_128_bytes() {
    assert!(valid_key("bip_xyz.support"));
    assert!(valid_key("a b/c?"));
    assert!(valid_key(&"k".repeat(128)));
    assert!(!valid_key(""));
    assert!(!valid_key(&"k".repeat(129)));
    assert!(!valid_key("tab\there"));
    assert!(!valid_key("é"));
}

#[test]
fn a_keys_view_carries_the_reports_state_and_the_key_when_it_has_it() {
    let nap = Nap {
        fetched_at: 1,
        stale: true,
        state: NapState::Ready,
        report: Some(Report::project(&report_answer()).unwrap()),
    };
    let v = KeyView::of("a.small", Some(&nap));
    assert_eq!(v.key.as_ref().unwrap().weight_sat, 2_000_000);
    let head = v.nap.unwrap();
    assert_eq!((head.stale, head.height), (true, Some(150)));
    assert!(KeyView::of("nope", Some(&nap)).key.is_none());
    assert!(KeyView::of("a.small", None).nap.is_none());
}

/// What the overview's poll is answered with is the summary the page
/// draws, serialized once when the report is stored, and every key is
/// listed apart; a stale report is serialized again, once.
#[test]
fn the_overview_and_key_list_are_serialized_once_per_report() {
    let mut a = report_answer();
    let key = a["keys"][1].clone();
    let keys: Vec<Value> = (0..TOP_KEYS + 7)
        .map(|i| {
            let mut k = key.clone();
            k["key"] = json!(format!("k{i:04}"));
            k["weight_sat"] = json!(1_000_000 - i);
            let v = k["values"][0].clone();
            k["values"] = json!(
                (0..TOP_VALUES + 3)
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
    a["keys"] = json!(keys);
    let cache = NapCache::new("regtest");
    cache.store(NapState::Ready, Some(Report::project(&a).unwrap()));
    let first = cache.get().unwrap();
    let again = cache.get().unwrap();
    assert!(Arc::ptr_eq(&first, &again), "one serialization per report");

    let overview: Nap = serde_json::from_str(&first.overview_json).unwrap();
    assert_eq!(overview, first.overview);
    let r = overview.report.unwrap();
    assert_eq!(r.keys.len(), TOP_KEYS);
    assert_eq!(r.keys_left_out, 7);
    assert!(
        r.keys
            .iter()
            .all(|k| k.values.len() == TOP_VALUES && k.values_left_out == 3)
    );
    assert!(
        r.keys
            .iter()
            .flat_map(|k| &k.values)
            .all(|v| v.breakdowns.is_none())
    );
    // The page the gateway renders is drawn from the same summary.
    assert_eq!(
        key_rows("regtest", &r),
        key_rows("regtest", first.nap.report.as_ref().unwrap())
    );

    let list: KeyList = serde_json::from_str(&first.keys_json).unwrap();
    assert_eq!(list.keys.len(), TOP_KEYS + 7);
    assert_eq!(list.keys[0].key, "k0000");
    assert_eq!(list.keys[0].values, (TOP_VALUES + 3) as u64);

    cache.mark_stale();
    let stale = cache.get().unwrap();
    assert!(!Arc::ptr_eq(&first, &stale));
    assert!(stale.overview_json.contains(r#""stale":true"#));
    assert!(stale.keys_json.contains(r#""stale":true"#));
}

/// After the newest kept export is dropped and before the next, the index
/// has an older export's time and no rows: nothing is counted, rather than
/// none of none.
#[test]
fn nodes_serving_nap_are_not_counted_from_an_index_without_rows() {
    let row: crate::nodes::NodeRow = serde_json::from_value(json!({
        "id": "00112233445566778899aabbccddeeff", "network": "ipv4", "port": "default",
        "protocol_version": 70016, "user_agent": null, "height": 150,
        "services": 1u64 | NODE_NAP, "transport": null, "v2_advertised": null,
        "implementation": "satd", "confidence": null, "asn": null, "last_seen": null
    }))
    .unwrap();
    let mut index = crate::nodes::NodeIndex {
        times: vec![100, 200],
        rows: vec![row],
        ..Default::default()
    };
    assert_eq!(
        NapPeers::of(&index),
        Some(NapPeers {
            t: 200,
            total: 1,
            serving: 1
        })
    );
    index.retain(&[100]);
    assert_eq!(index.latest(), Some(100));
    assert!(index.rows.is_empty());
    assert_eq!(NapPeers::of(&index), None);
    assert_eq!(NapPeers::of(&crate::nodes::NodeIndex::default()), None);
}
