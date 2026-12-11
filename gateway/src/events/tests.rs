use super::*;
use pb::node_event::Body;
use pb::subscribe_control::Msg;

const CAPS: Caps = Caps {
    max_watches: 3,
    max_replay_blocks: 100,
    tip: 1000,
};

fn control(msg: Msg) -> pb::SubscribeControl {
    pb::SubscribeControl { msg: Some(msg) }
}

fn hash(n: u8) -> Vec<u8> {
    vec![n; 32]
}

fn add(hashes: &[u8]) -> pb::SubscribeControl {
    control(Msg::AddScripts(pb::AddScripts {
        scripthashes: hashes.iter().map(|n| hash(*n)).collect(),
        min_values: vec![],
    }))
}

fn rejected_add(judged: Judged) -> pb::WatchAddRejected {
    match judged {
        Judged::Answer(pb::NodeEvent {
            body: Some(Body::WatchAddRejected(r)),
            ..
        }) => r,
        other => panic!("not a refused add: {other:?}"),
    }
}

fn rejected_set(judged: Judged) -> pb::WatchSetRejected {
    match judged {
        Judged::Answer(pb::NodeEvent {
            body:
                Some(Body::SetWatchSetResult(pb::WatchSetResult {
                    outcome: Some(pb::watch_set_result::Outcome::Rejected(r)),
                })),
            ..
        }) => r,
        other => panic!("not a refused set: {other:?}"),
    }
}

#[test]
fn script_watches_pass_up_to_the_cap_and_no_further() {
    let mut w = WatchSet::default();
    assert!(matches!(
        judge(add(&[1, 2]), &mut w, &CAPS),
        Judged::Forward(_)
    ));
    // A script already watched costs nothing again, and one that is not a
    // scripthash is not counted.
    let mut odd = add(&[2]);
    if let Some(Msg::AddScripts(a)) = &mut odd.msg {
        a.scripthashes.push(vec![9; 20]);
    }
    assert!(matches!(judge(odd, &mut w, &CAPS), Judged::Forward(_)));
    assert_eq!(w.len(), 2);
    // Past the cap: refused whole, in the stream, with the new ones echoed.
    let r = rejected_add(judge(add(&[3, 4]), &mut w, &CAPS));
    assert_eq!(r.kind, pb::watch_add_rejected::Kind::Scripts as i32);
    assert_eq!(r.reason, pb::watch_add_rejected::Reason::CapExceeded as i32);
    assert_eq!((r.required, r.held, r.quota), (4, 2, 3));
    assert_eq!(r.scripthashes.len(), 2);
    assert_eq!(w.len(), 2, "nothing of a refused add is counted");
    // A removal makes room.
    let remove = control(Msg::RemoveScripts(pb::RemoveScripts {
        scripthashes: vec![hash(1)],
    }));
    assert!(matches!(judge(remove, &mut w, &CAPS), Judged::Forward(_)));
    assert!(matches!(
        judge(add(&[3, 4]), &mut w, &CAPS),
        Judged::Forward(_)
    ));
    assert_eq!(w.len(), 3);
}

#[test]
fn a_watch_set_is_scripts_only_and_capped() {
    let mut w = WatchSet::default();
    let set = |hashes: &[u8]| pb::SetWatchSet {
        scripthashes: hashes.iter().map(|n| hash(*n)).collect(),
        ..Default::default()
    };
    let r = rejected_set(judge(
        control(Msg::SetWatchSet(set(&[1, 2, 3, 4]))),
        &mut w,
        &CAPS,
    ));
    assert_eq!(r.reason, pb::watch_set_rejected::Reason::CapExceeded as i32);
    assert_eq!((r.required, r.quota), (4, 3));
    let mut with_outpoint = set(&[1]);
    with_outpoint.outpoints.push(pb::Outpoint {
        txid: hash(7),
        vout: 0,
    });
    let r = rejected_set(judge(
        control(Msg::SetWatchSet(with_outpoint)),
        &mut w,
        &CAPS,
    ));
    assert_eq!(r.reason, pb::watch_set_rejected::Reason::Malformed as i32);
    let mut with_target = set(&[1]);
    with_target
        .silent_payments
        .push(pb::SilentPaymentTarget::default());
    rejected_set(judge(control(Msg::SetWatchSet(with_target)), &mut w, &CAPS));
    assert!(w.is_empty());

    // Accepted: the categories it asks for are the site's, and the set is
    // what is counted.
    let mut ok = set(&[1, 2]);
    ok.categories = 2 | 16;
    match judge(control(Msg::SetWatchSet(ok)), &mut w, &CAPS) {
        Judged::Forward(pb::SubscribeControl {
            msg: Some(Msg::SetWatchSet(s)),
        }) => assert_eq!(s.categories, 2),
        other => panic!("{other:?}"),
    }
    assert_eq!(w.len(), 2);
}

#[test]
fn a_set_the_node_refuses_counts_the_one_it_kept() {
    let mut w = WatchSet::default();
    assert!(matches!(
        judge(add(&[1, 2, 3]), &mut w, &CAPS),
        Judged::Forward(_)
    ));
    let set = pb::SetWatchSet {
        scripthashes: vec![hash(4)],
        ..Default::default()
    };
    assert!(matches!(
        judge(control(Msg::SetWatchSet(set)), &mut w, &CAPS),
        Judged::Forward(_)
    ));
    assert_eq!(w.len(), 1);
    // The node refused it (its quota): it still watches 1, 2 and 3.
    let watch = Mutex::new(w);
    let refusal = pb::NodeEvent {
        body: Some(Body::SetWatchSetResult(pb::WatchSetResult {
            outcome: Some(pb::watch_set_result::Outcome::Rejected(
                pb::WatchSetRejected {
                    reason: pb::watch_set_rejected::Reason::QuotaExceeded as i32,
                    required: 900,
                    quota: 6400,
                },
            )),
        })),
        ..Default::default()
    };
    let passed = sanitize(refusal, Some(&watch)).unwrap();
    let mut w = watch.into_inner().unwrap();
    assert_eq!(w.len(), 4);
    // The node's quota is everyone's: its numbers are not passed on.
    match passed.body {
        Some(Body::SetWatchSetResult(pb::WatchSetResult {
            outcome: Some(pb::watch_set_result::Outcome::Rejected(r)),
        })) => assert_eq!((r.required, r.quota), (0, 0)),
        other => panic!("{other:?}"),
    }
    rejected_add(judge(add(&[5]), &mut w, &CAPS));
}

#[test]
fn watches_the_site_does_not_offer_are_refused_in_the_stream() {
    use pb::watch_add_rejected::{Kind, Reason};
    let mut w = WatchSet::default();
    let cases = [
        (
            Msg::AddOutpoints(pb::AddOutpoints {
                outpoints: vec![pb::Outpoint {
                    txid: hash(1),
                    vout: 1,
                }],
            }),
            Kind::Outpoints,
        ),
        (
            Msg::AddTransactions(pb::AddTransactions {
                txids: vec![hash(1)],
                ..Default::default()
            }),
            Kind::Transactions,
        ),
        (
            Msg::AddTransactions(pb::AddTransactions {
                txids: vec![hash(1)],
                min_depths: vec![6],
                ..Default::default()
            }),
            Kind::DepthAlarms,
        ),
        (
            Msg::AddDescriptor(pb::AddDescriptor {
                descriptor: "wpkh(xpub/0/*)".into(),
                gap_limit: 20,
                start: 0,
            }),
            Kind::Descriptor,
        ),
        (
            Msg::AddScriptPrefixes(pb::AddScriptPrefixes {
                prefixes: vec![pb::ScriptPrefix {
                    prefix: vec![1],
                    bits: 8,
                }],
            }),
            Kind::ScriptPrefixes,
        ),
        (
            Msg::AddSilentPayments(pb::AddSilentPayments {
                targets: vec![pb::SilentPaymentTarget {
                    scan_secret: vec![7; 32],
                    spend_pubkey: vec![2; 33],
                    labels: vec![0],
                }],
            }),
            Kind::SilentPayments,
        ),
    ];
    for (msg, kind) in cases {
        let r = rejected_add(judge(control(msg), &mut w, &CAPS));
        assert_eq!(r.kind, kind as i32);
        assert_eq!(r.reason, Reason::PermissionDenied as i32);
        // A scan secret is never echoed.
        assert!(r.scan_pubkeys.is_empty());
    }
    for msg in [
        Msg::RemoveOutpoints(Default::default()),
        Msg::RemoveTransactions(Default::default()),
        Msg::RemoveDescriptor(Default::default()),
        Msg::RemoveScriptPrefixes(Default::default()),
        Msg::RemoveSilentPayments(Default::default()),
    ] {
        assert_eq!(judge(control(msg), &mut w, &CAPS), Judged::Ignore);
    }
    // A kind this code does not know.
    assert_eq!(
        judge(pb::SubscribeControl { msg: None }, &mut w, &CAPS),
        Judged::Ignore
    );
}

#[test]
fn rescans_are_refused_and_cursors_reach_back_a_bounded_way() {
    let mut w = WatchSet::default();
    match judge(
        control(Msg::RescanBlocks(pb::RescanBlocks {
            from_height: 0,
            to_height: 1000,
        })),
        &mut w,
        &CAPS,
    ) {
        Judged::Answer(pb::NodeEvent {
            body:
                Some(Body::RescanResult(pb::RescanResult {
                    outcome: Some(pb::rescan_result::Outcome::Rejected(r)),
                })),
            ..
        }) => {
            assert_eq!(r.reason, pb::rescan_rejected::Reason::NoSource as i32);
            assert_eq!(r.tip_height, 1000);
        }
        other => panic!("{other:?}"),
    }
    let cursor = |height| {
        control(Msg::SetCursor(pb::SetCursor {
            cursor: Some(pb::Cursor {
                height,
                ..Default::default()
            }),
        }))
    };
    assert!(matches!(
        judge(cursor(900), &mut w, &CAPS),
        Judged::Forward(_)
    ));
    match judge(cursor(899), &mut w, &CAPS) {
        Judged::Answer(pb::NodeEvent {
            body: Some(Body::SetCursorResult(_)),
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn categories_are_the_sites_three() {
    assert_eq!(categories(0), Some(CATEGORIES));
    assert_eq!(categories(2), Some(2));
    assert_eq!(categories(2 | 8 | 16), Some(2));
    assert_eq!(categories(8 | 16), None);
    let mut w = WatchSet::default();
    let set = |c| control(Msg::SetCategories(pb::SetCategories { categories: c }));
    // Health or tweaks alone: nothing to pass on, and the stream keeps
    // what it had.
    assert_eq!(judge(set(16), &mut w, &CAPS), Judged::Ignore);
    match judge(set(0), &mut w, &CAPS) {
        Judged::Forward(pb::SubscribeControl {
            msg: Some(Msg::SetCategories(c)),
        }) => assert_eq!(c.categories, CATEGORIES, "all is spelled out"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_subscription_asks_for_what_the_site_streams_only() {
    let ok = judge_subscribe(&pb::SubscribeRequest::default(), &CAPS).unwrap();
    assert_eq!(ok.categories, CATEGORIES);
    for asked in [
        pb::SubscribeRequest {
            categories: 16,
            ..Default::default()
        },
        pb::SubscribeRequest {
            categories: 2 | 8,
            ..Default::default()
        },
        pb::SubscribeRequest {
            categories: 2,
            mempool_tweaks: Some(true),
            ..Default::default()
        },
        pb::SubscribeRequest {
            categories: 2,
            tweak_dust_limit: Some(546),
            ..Default::default()
        },
    ] {
        let refused = judge_subscribe(&asked, &CAPS).unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument);
    }
    let old = pb::SubscribeRequest {
        categories: 2,
        from_cursor: Some(pb::Cursor {
            height: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        judge_subscribe(&old, &CAPS).unwrap_err().code(),
        Code::OutOfRange
    );
    let recent = pb::SubscribeRequest {
        categories: 2,
        since_seq: Some(5),
        from_cursor: Some(pb::Cursor {
            height: 950,
            tx_index: 3,
            mempool_seq: 1,
            instance_id: 9,
        }),
        // Defaults a client may send: not asks.
        tweaks_only: Some(false),
        tweak_dust_limit: Some(0),
        ..Default::default()
    };
    let passed = judge_subscribe(&recent, &CAPS).unwrap();
    assert_eq!(passed.since_seq, Some(5));
    assert_eq!(passed.from_cursor, recent.from_cursor);
    assert_eq!(passed.tweaks_only, None);
}

#[test]
fn events_lose_what_describes_the_nodes_process() {
    let stamp = pb::EdgeStamp {
        node_id: vec![0xab; 16],
        region: "us-east1".into(),
        edge_seen_at_ns: 123_456_789_000,
        edge_wall_ns: 1_765_000_000_123_456_789,
        seq: 42,
    };
    let event = |body| pb::NodeEvent {
        schema_version: 1,
        stamp: Some(stamp.clone()),
        cursor: Some(pb::Cursor {
            height: 7,
            ..Default::default()
        }),
        body: Some(body),
    };
    let block = sanitize(
        event(Body::Chain(pb::ChainEvent {
            body: Some(pb::chain_event::Body::BlockConnected(pb::BlockConnected {
                hash: hash(1),
                height: 7,
            })),
        })),
        None,
    )
    .unwrap();
    let s = block.stamp.unwrap();
    assert!(s.node_id.is_empty() && s.region.is_empty());
    assert_eq!(s.edge_seen_at_ns, 0);
    assert_eq!(s.edge_wall_ns, 1_765_000_000_000_000_000);
    assert_eq!(s.seq, 42, "the order the SDKs resume by stays");
    assert_eq!(block.cursor.unwrap().height, 7);

    let beat = sanitize(event(Body::Heartbeat(pb::Heartbeat { uptime_ns: 5 })), None).unwrap();
    assert_eq!(
        beat.body,
        Some(Body::Heartbeat(pb::Heartbeat { uptime_ns: 0 }))
    );

    for body in [
        Body::Status(pb::StatusEvent::default()),
        Body::BlockTweaks(pb::BlockTweaks::default()),
        Body::MempoolTweak(pb::MempoolTweak::default()),
        Body::OutpointSpent(pb::OutpointSpent::default()),
        Body::PrefixMatched(pb::PrefixMatched::default()),
        Body::SilentPaymentMatched(pb::SilentPaymentMatched::default()),
        Body::RescanComplete(pb::RescanComplete::default()),
    ] {
        assert!(sanitize(event(body), None).is_none());
    }
    assert!(
        sanitize(
            pb::NodeEvent {
                body: None,
                ..Default::default()
            },
            None
        )
        .is_none(),
        "a body this code does not know is not passed on"
    );
    // Answers about a watch-set only on a watch stream.
    assert!(sanitize(event(Body::WatchAddRejected(Default::default())), None).is_none());
}

#[test]
fn the_nodes_refusals_are_told_without_its_details() {
    let s = node_status(&Status::permission_denied(
        "token lacks the stream:subscribe capability",
    ));
    assert_eq!(s.code(), Code::Unavailable);
    assert!(!s.message().contains("capability"));
    let s = node_status(&Status::invalid_argument("bad cursor"));
    assert_eq!(
        (s.code(), s.message()),
        (Code::InvalidArgument, "bad cursor")
    );
    let s = node_status(&Status::failed_precondition(
        "no block source at /srv/node/blocks",
    ));
    assert!(!s.message().contains("/srv"));
    let s = node_status(&Status::internal("rocksdb: IO error at /srv/node"));
    assert_eq!(s.code(), Code::Unavailable);
    assert!(!s.message().contains("rocksdb"));
}

#[test]
fn a_set_the_node_refuses_keeps_the_categories_it_had() {
    let mut w = WatchSet::default();
    let cats = |c| control(Msg::SetCategories(pb::SetCategories { categories: c }));
    assert!(matches!(judge(cats(2), &mut w, &CAPS), Judged::Forward(_)));
    let set = |c| {
        control(Msg::SetWatchSet(pb::SetWatchSet {
            categories: c,
            scripthashes: vec![hash(1)],
            ..Default::default()
        }))
    };
    assert!(matches!(judge(set(1), &mut w, &CAPS), Judged::Forward(_)));
    w.settle(true);
    // The node still streams the chain: a set asking only for what this
    // site does not stream keeps that, not the refused set's mempool.
    match judge(set(16), &mut w, &CAPS) {
        Judged::Forward(pb::SubscribeControl {
            msg: Some(Msg::SetWatchSet(s)),
        }) => assert_eq!(s.categories, 2),
        other => panic!("{other:?}"),
    }
    // Accepted, then a refused one after a change of categories: the
    // change stands.
    w.settle(false);
    assert!(matches!(judge(set(1), &mut w, &CAPS), Judged::Forward(_)));
    assert!(matches!(judge(cats(4), &mut w, &CAPS), Judged::Forward(_)));
    w.settle(true);
    assert_eq!(w.categories(), 4);
}

#[test]
fn two_refused_sets_leave_the_mask_the_node_has() {
    let mut w = WatchSet::default();
    let cats = |c| control(Msg::SetCategories(pb::SetCategories { categories: c }));
    let set = |c| {
        control(Msg::SetWatchSet(pb::SetWatchSet {
            categories: c,
            ..Default::default()
        }))
    };
    assert!(matches!(judge(cats(5), &mut w, &CAPS), Judged::Forward(_)));
    assert!(matches!(judge(set(3), &mut w, &CAPS), Judged::Forward(_)));
    assert!(matches!(judge(set(7), &mut w, &CAPS), Judged::Forward(_)));
    assert_eq!(w.categories(), 7);
    w.settle(true);
    assert_eq!(w.categories(), 7, "the later set may still be taken");
    w.settle(true);
    assert_eq!(w.categories(), 5, "never a mask the node did not apply");
    // A refused set between taken changes.
    assert!(matches!(judge(set(1), &mut w, &CAPS), Judged::Forward(_)));
    assert!(matches!(judge(cats(2), &mut w, &CAPS), Judged::Forward(_)));
    assert!(matches!(judge(set(4), &mut w, &CAPS), Judged::Forward(_)));
    w.settle(false);
    w.settle(true);
    assert_eq!(w.categories(), 2);
}
