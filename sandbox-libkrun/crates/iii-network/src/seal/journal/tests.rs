// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

use super::*;
use serde_json::{Value, json};

// Contract 1.8 tests/fixtures/worker_seal.json (no dependency on a sibling checkout).
fn fixture_run() -> Value {
    json!({"vm_id":"orders-sandbox","instance":3,"seal_id":"00000000000040008000000000000001"})
}

fn run() -> SealRun {
    serde_json::from_value(fixture_run()).unwrap()
}

#[test]
fn canonical_breach_and_rolled_page_match_the_fixture() {
    let journal = SealJournal::new(run(), 1).unwrap();
    journal.record_refusal("api.example.test", 443); // No live subscribers yet.
    let mut first = journal.subscribe();
    let mut second = journal.subscribe();
    journal.record_refusal("203.0.113.9", 443);
    let notice = first.try_recv().unwrap();
    assert_eq!(notice, second.try_recv().unwrap());
    let event = json!({"sequence":2,"at_ms":notice.event.at_ms,"host":"203.0.113.9","port":443});
    assert_eq!(
        serde_json::to_value(&notice).unwrap(),
        json!({"run": fixture_run(), "event": event})
    );
    let page = journal.snapshot(&run(), 0).unwrap();
    assert_eq!(
        serde_json::to_value(page).unwrap(),
        json!({"run":fixture_run(),"events":[event],"next":2,"dropped":1})
    );
}

#[test]
fn late_and_lagged_subscribers_can_reconcile_every_cursor() {
    let journal = SealJournal::new(run(), 2).unwrap();
    let mut slow = journal.subscribe();
    for _ in 0..5 {
        journal.record_refusal("::1", 443);
    }
    assert_eq!(
        slow.try_recv(),
        Err(broadcast::error::TryRecvError::Lagged(3))
    );
    let mut late = journal.subscribe();
    for after in 0..=5 {
        let page = journal.snapshot(&run(), after).unwrap();
        let expected: Vec<_> = ((after + 1).max(4)..=5).collect();
        assert_eq!(
            page.events.iter().map(|e| e.sequence).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(page.next, 5);
        assert_eq!(page.dropped, 3_u64.saturating_sub(after));
        assert_eq!(page.dropped + page.events.len() as u64, page.next - after);
    }
    journal.record_refusal("::1", 443);
    assert_eq!(
        late.try_recv().unwrap().event,
        journal.snapshot(&run(), 5).unwrap().events[0]
    );
}

#[test]
fn invalid_identity_capacity_and_foreign_or_future_cursors_are_rejected() {
    assert!(SealJournal::new(run(), 0).is_err());
    assert!(SealJournal::new(run(), usize::MAX).is_err());
    let journal = SealJournal::new(run(), 1).unwrap();
    for (key, value) in [
        ("vm_id", json!(" \t")),
        ("instance", json!(0)),
        ("seal_id", json!("0000000000004000800000000000000A")),
        ("seal_id", json!("01")),
    ] {
        let mut raw = fixture_run();
        raw[key] = value;
        assert!(SealJournal::new(serde_json::from_value(raw).unwrap(), 1).is_err());
    }
    for (key, value) in [
        ("vm_id", json!("elsewhere")),
        ("instance", json!(4)),
        ("seal_id", json!("00000000000040008000000000000002")),
    ] {
        let mut raw = fixture_run();
        raw[key] = value;
        assert!(
            journal
                .snapshot(&serde_json::from_value(raw).unwrap(), 0)
                .is_err()
        );
    }
    assert!(journal.snapshot(&run(), 1).is_err());
    assert!(journal.is_healthy());
}

#[test]
fn unrepresentable_refusal_permanently_invalidates_even_caught_up_pages() {
    for (host, port) in [
        ("::1", 0),
        ("Example.test", 443),
        ("127.1", 443),
        ("host.0xff", 443),
        ("example.test.", 443),
    ] {
        let journal = SealJournal::new(run(), 2).unwrap();
        journal.record_refusal("example.test", 443);
        journal.record_refusal(host, port);
        journal.record_refusal("example.test", 443);
        assert!(!journal.is_healthy());
        assert!(journal.snapshot(&run(), 0).is_err());
        assert!(journal.snapshot(&run(), 1).is_err());
    }
}

#[test]
fn sequence_exhaustion_never_restarts_or_reports_a_clean_page() {
    let journal = SealJournal::new(run(), 1).unwrap();
    journal.state.lock().unwrap().next = u64::MAX - 1;
    journal.record_refusal("::1", 443);
    let page = journal.snapshot(&run(), 0).unwrap();
    assert_eq!(page.events[0].sequence, u64::MAX);
    assert_eq!(page.dropped, u64::MAX - 1);
    assert_eq!(journal.snapshot(&run(), u64::MAX).unwrap().dropped, 0);
    journal.record_refusal("::1", 443);
    assert!(!journal.is_healthy());
    assert!(journal.snapshot(&run(), u64::MAX).is_err());
}

#[test]
fn concurrent_publishers_notify_both_subscribers_in_retained_order() {
    let journal = SealJournal::new(run(), 32).unwrap();
    let mut a = journal.subscribe();
    let mut b = journal.subscribe();
    std::thread::scope(|scope| {
        for port in [80, 443] {
            let writer = &journal;
            scope.spawn(move || {
                for _ in 0..16 {
                    writer.record_refusal("example.test", port);
                }
            });
        }
        for sequence in 1..=32 {
            let notice = a.blocking_recv().unwrap();
            assert_eq!(notice, b.blocking_recv().unwrap());
            assert_eq!(notice.event.sequence, sequence);
            let page = journal.snapshot(&run(), sequence - 1).unwrap();
            assert_eq!(page.dropped, 0);
            assert_eq!(page.events.first(), Some(&notice.event));
        }
    });
}
