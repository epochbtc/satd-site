use super::*;
use serde_json::json;

const ID_A: &str = "adccb55f12feb805aab99ac4145f6109";
const ID_B: &str = "0123456789abcdef0123456789abcdef";
const ONION: &str = "pg6mmjiyjmcrsslvykfwnntlaru7p5svn6y2ymmju6nubxndf4pscryd.onion";

fn node(network: &str, transport: &str, family: Option<&str>, fingerprint: &str) -> Value {
    json!([70016, "/Satoshi:32.1.0/", null, 3081, 900000, null, null, null, null, null, null,
        "AS64496", null,
        {"network": network, "port": "default", "transport": transport,
         "v2_advertised": transport.starts_with("v2"), "family": family,
         "fingerprint": fingerprint, "confidence": family.map(|_| "high"),
         "claimed": "core", "mismatch": false, "chain_check": null,
         "last_seen": 1790005980, "a_new_field": "203.0.113.7"}])
}

/// A keyed export as satd answers one, with fields this gateway does not
/// keep.
pub(crate) fn keyed(t: u64) -> Value {
    json!({
        "timestamp": t,
        "total_nodes": 4,
        "latest_height": 900002,
        "nodes": {
            ID_A: node("ipv4", "v2_and_v1", Some("core"), "core/high"),
            ID_B: node("ipv6", "v1_only", None, "closed-early"),
            ONION: node("onion", "v1_v2_untried", Some("satd"), "satd/high"),
            format!("{ONION}:8334"): node("onion", "v2_only", None, "fake/core"),
        },
        "satd": {"export": "keyed", "chain": "main", "liveness": 7200,
                 "learned_not_dialled": {"i2p": 200, "cjdns": 34},
                 "node_id": "hmac-sha256-128", "asn_min_count": 10,
                 "countries": {"DE": 4100, "other": 310, "onion": 5900},
                 "country_min_count": 10, "an_extra": "kept nowhere"}
    })
}

#[test]
fn a_keyed_export_is_projected_and_counted() {
    let (projected, point) = check(&keyed(1_790_006_400)).unwrap();
    assert_eq!(point.t, 1_790_006_400);
    assert_eq!(point.reachable.total, 4);
    assert_eq!(point.reachable.ipv4, 1);
    assert_eq!(point.reachable.onion, 2);
    assert_eq!(point.transport.v2_and_v1, 1);
    assert_eq!(point.transport.v2_only, 1);
    assert_eq!(point.transport.v2_advertised, 2);
    assert_eq!(point.families.core, 1);
    assert_eq!(point.families.satd, 1);
    assert_eq!(point.families.closed_early, 1);
    assert_eq!(point.families.fake, 1);
    let kept = projected.to_string();
    // Fields this gateway does not name are not kept, whatever they hold.
    for absent in ["a_new_field", "203.0.113.7", "an_extra"] {
        assert!(!kept.contains(absent), "{absent} in {kept}");
    }
    assert_eq!(projected["satd"]["countries"]["DE"], 4100);
    assert_eq!(projected["nodes"][ID_A][1], "/Satoshi:32.1.0/");
}

#[test]
fn a_raw_export_is_refused_whatever_it_says_it_is() {
    // Marked raw.
    let mut raw = keyed(1);
    raw["satd"]["export"] = json!("raw");
    assert!(check(&raw).is_err());
    // Marked keyed, but a node listed by its address: a planted clearnet
    // address in each form satd writes one.
    for address in [
        "203.0.113.7:8333",
        "[2001:db8::7]:8333",
        "203.0.113.7",
        "2001:db8::7",
    ] {
        let mut planted = keyed(1);
        let n = node("ipv4", "v1_only", Some("core"), "core/high");
        planted["nodes"]
            .as_object_mut()
            .unwrap()
            .insert(address.into(), n);
        let e = check(&planted).unwrap_err().to_string();
        assert!(
            e.contains("neither a node ID nor an onion"),
            "{address}: {e}"
        );
        // The refusal never repeats the address, so it cannot reach a log.
        assert!(!e.contains("203.0.113.7") && !e.contains("2001:db8"), "{e}");
    }
    // An ID in upper case, or a byte short, is not what satd writes.
    for key in [ID_A.to_uppercase(), ID_A[..31].to_owned()] {
        let mut odd = keyed(1);
        let n = node("ipv4", "v1_only", Some("core"), "core/high");
        odd["nodes"].as_object_mut().unwrap().insert(key, n);
        assert!(check(&odd).is_err());
    }
}

#[test]
fn a_node_with_a_location_or_hostname_is_refused() {
    for (i, value) in [(5, "host.example"), (7, "DE"), (8, "52.5")] {
        let mut located = keyed(1);
        located["nodes"][ID_A][i] = json!(value);
        assert!(check(&located).is_err(), "field {i}");
    }
}

#[test]
fn odd_fields_are_refused_not_kept() {
    for (path, bad) in [
        ("/nodes/adccb55f12feb805aab99ac4145f6109/11", json!("AS12x")),
        (
            "/nodes/adccb55f12feb805aab99ac4145f6109/13/network",
            json!("i2p"),
        ),
        (
            "/nodes/adccb55f12feb805aab99ac4145f6109/13/port",
            json!(8333),
        ),
        ("/nodes/adccb55f12feb805aab99ac4145f6109/0", json!("70016")),
        ("/satd/countries/DE", json!("many")),
        ("/timestamp", json!(null)),
    ] {
        let mut odd = keyed(1);
        *odd.pointer_mut(path).unwrap() = bad;
        assert!(check(&odd).is_err(), "{path}");
    }
    let mut odd = keyed(1);
    odd["satd"]["countries"]["203.0.113.7"] = json!(1);
    assert!(check(&odd).is_err());
    for bad in [json!(7), json!("many"), json!([1])] {
        let mut odd = keyed(1);
        odd["satd"]["learned_not_dialled"] = bad;
        assert!(check(&odd).is_err());
    }
}

#[test]
fn an_export_stamped_ahead_of_the_clock_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    let now = 1_800_000_000;
    // Within the grace: a node whose clock runs a little ahead.
    assert_eq!(h.ingest(&keyed(now + 1800), now).unwrap(), Ingested::Kept);
    // Further: kept, it would never age out and nothing could follow it.
    let e = h.ingest(&keyed(now + 3 * 3600), now).unwrap_err();
    assert!(e.to_string().contains("ahead"), "{e}");
    assert_eq!(h.points().len(), 1);
    // An honest export after it is kept.
    assert_eq!(
        h.ingest(&keyed(now + 3600), now + 3600).unwrap(),
        Ingested::Kept
    );
}

#[test]
fn open_removes_files_ahead_of_the_clock_or_past_the_retention() {
    let dir = tempfile::tempdir().unwrap();
    let now = unix_now();
    let exports = dir.path().join("main/exports");
    std::fs::create_dir_all(&exports).unwrap();
    let write = |t: u64| {
        let (projected, _) = check(&keyed(t)).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        serde_json::to_writer(&mut gz, &projected).unwrap();
        std::fs::write(exports.join(format!("{t}.json.gz")), gz.finish().unwrap()).unwrap();
    };
    let ahead = now + 3 * 3600;
    let old = now - KEEP_DAILY_SECS - 86_400;
    let fine = now - 3600;
    for t in [ahead, old, fine] {
        write(t);
    }
    let h = History::new(dir.path(), "main").unwrap();
    assert!(!h.is_kept(), "not kept until read");
    h.reconcile().unwrap();
    assert!(h.is_kept());
    assert_eq!(h.points().iter().map(|p| p.t).collect::<Vec<_>>(), [fine]);
    assert!(!exports.join(format!("{ahead}.json.gz")).exists());
    assert!(!exports.join(format!("{old}.json.gz")).exists());
    // A second start has nothing left to change.
    let series = std::fs::read(dir.path().join("main/series.json")).unwrap();
    History::open(dir.path(), "main").unwrap();
    assert_eq!(
        std::fs::read(dir.path().join("main/series.json")).unwrap(),
        series
    );
}

#[test]
fn open_makes_the_series_agree_with_the_files() {
    let dir = tempfile::tempdir().unwrap();
    let now = unix_now();
    let base = now - 10 * 3600;
    {
        let h = History::open(dir.path(), "main").unwrap();
        for i in 0..4 {
            h.ingest(&keyed(base + i * 3600), now).unwrap();
        }
    }
    let main = dir.path().join("main");
    let exports = main.join("exports");
    // A crash between an export's file and the series: a file no point
    // names. A file gone from under a point. A leftover write.
    let orphan = base + 5 * 3600;
    std::fs::copy(
        exports.join(format!("{base}.json.gz")),
        exports.join("x.tmp"),
    )
    .unwrap();
    {
        let h = History::open(dir.path(), "main").unwrap();
        h.ingest(&keyed(orphan), now).unwrap();
    }
    let series: Vec<Point> =
        serde_json::from_slice(&std::fs::read(main.join("series.json")).unwrap()).unwrap();
    let without: Vec<&Point> = series.iter().filter(|p| p.t != orphan).collect();
    std::fs::write(
        main.join("series.json"),
        serde_json::to_vec(&without).unwrap(),
    )
    .unwrap();
    std::fs::remove_file(exports.join(format!("{base}.json.gz"))).unwrap();

    let h = History::open(dir.path(), "main").unwrap();
    let times: Vec<u64> = h.points().iter().map(|p| p.t).collect();
    assert_eq!(times, [base + 3600, base + 7200, base + 3 * 3600, orphan]);
    assert!(!exports.join("x.tmp").exists());
    // The series on disk was rewritten to agree.
    let again: Vec<Point> =
        serde_json::from_slice(&std::fs::read(main.join("series.json")).unwrap()).unwrap();
    assert_eq!(again, h.points());

    // An unreadable series is set aside and built again from the files.
    std::fs::write(main.join("series.json"), b"{not json").unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    assert_eq!(h.points().len(), 4);
    let aside = std::fs::read_dir(&main)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("series.json.unreadable-")
        })
        .count();
    assert_eq!(aside, 1);

    // An export file that does not read as one is set aside, not counted.
    std::fs::write(
        exports.join(format!("{}.json.gz", base + 8 * 3600)),
        b"junk",
    )
    .unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    assert_eq!(h.points().len(), 4);
    assert!(
        exports
            .join(format!("{}.json.gz.unreadable", base + 8 * 3600))
            .exists()
    );
}

#[test]
fn onions_are_listed_by_host_with_a_port_only_when_not_the_networks() {
    assert!(is_onion(ONION));
    assert!(is_onion(&format!("{ONION}:8334")));
    assert!(!is_onion(&format!("{ONION}:")));
    assert!(!is_onion(&format!("{ONION}:123456")));
    assert!(!is_onion("short.onion"));
    assert!(!is_onion(&ONION.to_uppercase()));
    assert!(is_node_id(ID_A));
    assert!(!is_node_id("203.0.113.7:8333"));
}

#[test]
fn retention_is_seven_days_hourly_then_daily_to_ninety() {
    let day = 86_400;
    let now = 100 * day;
    // Hourly for the last 100 days.
    let times: Vec<u64> = (0..100 * 24).map(|h| h * 3600).collect();
    let keep = kept(&times, now);
    let recent = keep.iter().filter(|t| now - **t <= KEEP_ALL_SECS).count();
    assert_eq!(recent, 7 * 24);
    // Older than a week: the first of each UTC day only.
    for t in keep.iter().filter(|t| now - **t > KEEP_ALL_SECS) {
        assert_eq!(t % day, 0, "{t} is not the first of its day");
    }
    // Nothing older than 90 days.
    assert!(keep.iter().all(|t| now - t <= KEEP_DAILY_SECS));
    assert_eq!(keep.len(), 7 * 24 + (90 - 7));
}

#[test]
fn ingest_keeps_prunes_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    let day = 86_400;
    // Real dates: reopening prunes against the clock.
    let now = unix_now();
    let start = now - 100 * day;
    // Two a day for 100 days.
    for d in 0..100u64 {
        h.ingest(&keyed(start + d * day + 60), now).unwrap();
        h.ingest(&keyed(start + d * day + 7200), now).unwrap();
    }
    // An export no newer than the last is skipped.
    assert_eq!(
        h.ingest(&keyed(start + 99 * day + 7200), now).unwrap(),
        Ingested::NotNewer
    );
    let points = h.points();
    assert!(points.iter().all(|p| now - p.t <= KEEP_DAILY_SECS));
    let files = std::fs::read_dir(dir.path().join("main/exports"))
        .unwrap()
        .count();
    assert_eq!(files, points.len(), "one export file per point");
    // A refused export leaves nothing behind.
    let mut raw = keyed(now);
    raw["satd"]["export"] = json!("raw");
    assert!(h.ingest(&raw, now).is_err());
    assert_eq!(h.points().len(), points.len());

    let again = History::open(dir.path(), "main").unwrap();
    assert_eq!(again.points(), points);
    // The kept file is the projection, readable as gzip JSON.
    let last = points.last().unwrap().t;
    let gz = std::fs::File::open(dir.path().join(format!("main/exports/{last}.json.gz"))).unwrap();
    let kept: Value = serde_json::from_reader(flate2::read::GzDecoder::new(gz)).unwrap();
    assert_eq!(kept["timestamp"], last);
    assert_eq!(kept["satd"]["export"], "keyed");
    assert!(!kept.to_string().contains("a_new_field"));
}

/// A stored export that cannot be opened (its permissions, a disk error)
/// is skipped like one whose contents are wrong; the others are read.
#[cfg(unix)]
#[test]
fn an_export_file_that_cannot_be_opened_is_skipped_not_fatal() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let now = unix_now();
    {
        let h = History::open(dir.path(), "main").unwrap();
        h.ingest(&keyed(now - 7200), now).unwrap();
        h.ingest(&keyed(now - 3600), now).unwrap();
    }
    let main = dir.path().join("main");
    // Lose the series, so every file is read, and make one unreadable.
    std::fs::remove_file(main.join("series.json")).unwrap();
    let locked = main.join(format!("exports/{}.json.gz", now - 7200));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&locked).is_ok() {
        // Running as root: permissions do not stop a read.
        eprintln!("skipped: this user can read a file with mode 000");
        return;
    }
    let h = History::open(dir.path(), "main").unwrap();
    assert!(h.is_kept());
    assert_eq!(
        h.points().iter().map(|p| p.t).collect::<Vec<_>>(),
        [now - 3600]
    );
}

#[test]
fn the_latest_exports_breakdown_is_kept_and_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let now = unix_now();
    {
        let h = History::open(dir.path(), "main").unwrap();
        assert!(h.breakdown().is_none());
        h.ingest(&keyed(now - 7200), now).unwrap();
        h.ingest(&keyed(now - 3600), now).unwrap();
        let b = h.breakdown().unwrap();
        assert_eq!(b.t, now - 3600);
        assert_eq!(b.total, 4);
    }
    let main = dir.path().join("main");
    // Read back from breakdown.json.
    let h = History::open(dir.path(), "main").unwrap();
    assert_eq!(h.breakdown().unwrap().t, now - 3600);
    // Lost, or another export's: built again from the latest export.
    std::fs::remove_file(main.join("breakdown.json")).unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    assert_eq!(h.breakdown().unwrap().t, now - 3600);
    assert!(main.join("breakdown.json").exists());
    let mut stale = h.breakdown().unwrap();
    stale.t = now - 7200;
    std::fs::write(
        main.join("breakdown.json"),
        serde_json::to_vec(&stale).unwrap(),
    )
    .unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    assert_eq!(h.breakdown().unwrap().t, now - 3600);
}

/// The breakdown is derived from the export: a breakdown.json that cannot
/// be written does not fail the ingest, which keeps the export, the series
/// and the breakdown in memory alike.
#[test]
fn a_breakdown_that_cannot_be_written_does_not_fail_the_ingest() {
    let dir = tempfile::tempdir().unwrap();
    let now = unix_now();
    let h = History::open(dir.path(), "main").unwrap();
    h.ingest(&keyed(now - 7200), now).unwrap();
    // Its atomic write goes through breakdown.tmp: a directory there makes
    // it fail.
    std::fs::create_dir(dir.path().join("main/breakdown.tmp")).unwrap();
    assert_eq!(h.ingest(&keyed(now - 3600), now).unwrap(), Ingested::Kept);
    assert_eq!(h.points().last().unwrap().t, now - 3600);
    assert_eq!(h.breakdown().unwrap().t, now - 3600);
    let series: Vec<Point> =
        serde_json::from_slice(&std::fs::read(dir.path().join("main/series.json")).unwrap())
            .unwrap();
    assert_eq!(series, h.points());
}

#[test]
fn a_user_agents_comment_is_not_kept() {
    let mut export = keyed(1_790_006_400);
    export["nodes"][ID_A][1] = json!("/Satoshi:28.1.0(alice's node)/Knots:20250305/");
    let (projected, _) = check(&export).unwrap();
    assert_eq!(
        projected["nodes"][ID_A][1],
        "/Satoshi:28.1.0/Knots:20250305/"
    );
    assert!(!projected.to_string().contains("alice"));
}

#[test]
fn the_archive_lists_kept_exports_newest_first_with_their_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    let now = unix_now();
    let (a, b) = (now - 7200, now - 3600);
    h.ingest(&keyed(a), now).unwrap();
    h.ingest(&keyed(b), now).unwrap();
    let list = h.archive();
    assert_eq!(list.iter().map(|e| e.timestamp).collect::<Vec<_>>(), [b, a]);
    for e in &list {
        assert_eq!(e.total_nodes, 4);
        assert_eq!(e.latest_height, Some(900_002));
        let file = dir
            .path()
            .join(format!("main/exports/{}.json.gz", e.timestamp));
        assert_eq!(e.size_bytes, std::fs::metadata(file).unwrap().len());
    }
    // The sizes are read again on reopening.
    let again = History::open(dir.path(), "main").unwrap();
    assert_eq!(again.archive(), list);
    // A history not yet read lists nothing.
    let unread = History::new(dir.path(), "main").unwrap();
    assert!(unread.archive().is_empty());
}

#[test]
fn a_snapshot_is_read_back_checked_again() {
    let dir = tempfile::tempdir().unwrap();
    let h = History::open(dir.path(), "main").unwrap();
    let now = unix_now();
    let t = now - 60;
    h.ingest(&keyed(t), now).unwrap();
    let served = h.snapshot(t).unwrap().unwrap();
    assert_eq!(served["timestamp"], t);
    assert_eq!(served["nodes"].as_object().unwrap().len(), 4);
    // A name that is not kept is not served.
    assert!(h.snapshot(t + 1).unwrap().is_none());
    // A file changed on disk to list a node by its address is refused on
    // the way out, not served.
    let mut planted = keyed(t);
    planted["nodes"]["203.0.113.7:8333"] = planted["nodes"][ID_A].clone();
    let path = dir.path().join(format!("main/exports/{t}.json.gz"));
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    serde_json::to_writer(&mut gz, &planted).unwrap();
    std::fs::write(&path, gz.finish().unwrap()).unwrap();
    let e = h.snapshot(t).unwrap_err();
    assert!(matches!(e, HistoryError::Refused(_)), "{e}");
    assert!(!e.to_string().contains("203.0.113.7"), "{e}");
}

#[test]
fn a_refused_export_says_what_the_token_lacks() {
    let denied = NodeError::Rpc {
        code: -32004,
        message: "method dumpcrawlsnapshot requires crawl:export".into(),
        data: None,
    };
    assert!(export_hint(&denied).unwrap().contains("crawl:export"));
    let missing = NodeError::Rpc {
        code: -32601,
        message: "Method not found".into(),
        data: None,
    };
    assert!(export_hint(&missing).unwrap().contains("0.8.0"));
    assert!(export_hint(&NodeError::Http(401)).is_some());
    assert!(export_hint(&NodeError::Transport("refused".into())).is_none());
}

/// The archive never holds one lock while it waits for another: a list
/// asked for while an ingest holds the points leaves the sizes free for
/// that ingest to take.
#[test]
fn the_archive_does_not_hold_the_sizes_while_waiting_for_the_points() {
    let dir = tempfile::tempdir().unwrap();
    let h = std::sync::Arc::new(History::open(dir.path(), "main").unwrap());
    let now = unix_now();
    h.ingest(&keyed(now - 60), now).unwrap();
    let points = h.points.write().unwrap();
    let lister = {
        let h = h.clone();
        std::thread::spawn(move || h.archive().len())
    };
    std::thread::sleep(std::time::Duration::from_millis(200));
    // What an ingest takes next, with the points still held.
    assert!(
        h.sizes.try_write().is_ok(),
        "the archive holds the sizes while it waits for the points"
    );
    drop(points);
    assert_eq!(lister.join().unwrap(), 1);
}

/// A new export's size is recorded before its point, so an archive listed
/// while an ingest is under way never shows the point at size 0.
#[test]
fn a_new_exports_size_is_known_before_its_point_is_listed() {
    let dir = tempfile::tempdir().unwrap();
    let h = std::sync::Arc::new(History::open(dir.path(), "main").unwrap());
    let now = unix_now();
    h.ingest(&keyed(now - 120), now).unwrap();
    // Holding the breakdown stops the ingest after it has taken the points
    // and before it has let them go.
    let held = h.breakdown.write().unwrap();
    let t = now - 60;
    let ingest = {
        let h = h.clone();
        std::thread::spawn(move || h.ingest(&keyed(t), now).unwrap())
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    // The ingest waits with the points held; the size is already there.
    assert!(
        h.sizes.read().unwrap().get(&t).is_some_and(|s| *s > 0),
        "the size is recorded after the point"
    );
    drop(held);
    assert_eq!(ingest.join().unwrap(), Ingested::Kept);
    assert!(h.archive().iter().all(|e| e.size_bytes > 0));
}
