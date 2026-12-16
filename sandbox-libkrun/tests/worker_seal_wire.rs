// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::num::NonZeroU64;

use iii_network::seal as journal;
use sandbox_libkrun::wire::*;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/worker_seal.json")).unwrap()
}

fn round_trip<T: DeserializeOwned + Serialize>(value: &Value) -> T {
    let parsed = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(&serde_json::to_value(&parsed).unwrap(), value);
    parsed
}

#[test]
fn canonical_fixture_identifies_one_start_notice_and_lossy_read() {
    let f = fixture();
    let start: WorkerStartSealedRequest = round_trip(&f["start"]);
    let ready: WorkerStartSealedResponse = round_trip(&f["ready"]);
    let notice: WorkerSealBreach = round_trip(&f["breach"]);
    let request: WorkerSealEventsRequest = round_trip(&f["events_request"]);
    let page: WorkerSealEventsResponse = round_trip(&f["events_response"]);

    start.validate().unwrap();
    ready.validate_for(&start).unwrap();
    assert_eq!(ready.boundary, SealBoundary::Vm);
    assert_eq!(notice.run, ready.run);
    assert_eq!(request.run, ready.run);
    page.validate_for(&request).unwrap();
    assert_eq!(notice.event.sequence, page.events[0].sequence);
    assert_eq!(page.dropped, 1);

    let mut next_start = start;
    next_start.seal.seal_id = "f".repeat(32).try_into().unwrap();
    assert!(ready.validate_for(&next_start).is_err());
}

#[test]
fn start_never_accepts_boundary_and_diagnostics_omit_caller_data() {
    let f = fixture();
    for key in ["boundary", "backend"] {
        let mut start = f["start"].clone();
        start[key] = json!("jail");
        assert!(serde_json::from_value::<WorkerStartSealedRequest>(start).is_err());
        let mut start = f["start"].clone();
        start["seal"][key] = json!("vm");
        assert!(serde_json::from_value::<WorkerStartSealedRequest>(start).is_err());
    }
    let mut start: WorkerStartSealedRequest = round_trip(&f["start"]);
    let request: WorkerSealEventsRequest = round_trip(&f["events_request"]);
    start
        .env
        .insert("private-key".into(), "private-value".into());
    assert_eq!(format!("{start:?}"), "WorkerStartSealedRequest { .. }");
    assert_eq!(format!("{request:?}"), "WorkerSealEventsRequest { .. }");
    for guest in [
        "/workspace/private",
        "/data/orders/private",
        "relative/private",
    ] {
        start.seal.mounts[1].guest_path = guest.into();
        assert!(!start.validate().unwrap_err().contains("private"));
    }
}

#[test]
fn scalars_and_schema_match_contract_constraints() {
    for host in ["api.example.test", "127.0.0.1", "2001:db8::1"] {
        assert_eq!(SealHost::try_from(host.to_owned()).unwrap().as_str(), host);
    }
    for host in [
        "",
        "API.test",
        "*.test",
        "test.",
        "127.1",
        "test.0xff",
        "[::1]",
        "test:80",
    ] {
        assert!(SealHost::try_from(host.to_owned()).is_err());
    }
    for id in ["A".repeat(32), "f".repeat(31)] {
        assert!(SealId::try_from(id).is_err());
    }
    let schema = serde_json::to_value(schemars::schema_for!(SealId)).unwrap();
    assert_eq!(schema["type"], "string");
    assert_eq!(schema["pattern"], "^[0-9a-f]{32}$");
    assert_eq!(schema["minLength"], 32);
    assert_eq!(schema["maxLength"], 32);
    let f = fixture();
    for (field, value) in [("vm_id", json!(" \t")), ("instance", json!(0))] {
        let mut run = f["ready"]["run"].clone();
        run[field] = value;
        assert!(serde_json::from_value::<SealRun>(run).is_err());
    }
    for field in ["sequence", "port"] {
        let mut event = f["breach"]["event"].clone();
        event[field] = json!(0);
        assert!(serde_json::from_value::<SealEvent>(event).is_err());
    }
}

#[test]
fn pages_require_exact_order_interval_run_and_loss_even_at_max() {
    let f = fixture();
    let mut request: WorkerSealEventsRequest = round_trip(&f["events_request"]);
    let mut page: WorkerSealEventsResponse = round_trip(&f["events_response"]);
    let event = page.events[0].clone();
    for after in [0, u64::MAX - 4] {
        request.after = after;
        page.next = after + 4;
        for mask in 0..16 {
            page.events = (1..=4)
                .filter(|n| mask & (1 << (n - 1)) != 0)
                .map(|n| SealEvent {
                    sequence: NonZeroU64::new(after + n).unwrap(),
                    ..event.clone()
                })
                .collect();
            for dropped in 0..=5 {
                page.dropped = dropped;
                assert_eq!(
                    page.validate_for(&request).is_ok(),
                    page.events.len() as u64 + dropped == 4
                );
            }
        }
    }
    request.after = 1;
    page.next = 3;
    page.dropped = 0;
    for seq in [[2, 2], [3, 2], [1, 2], [2, 4]] {
        page.events = seq
            .map(|n| SealEvent {
                sequence: NonZeroU64::new(n).unwrap(),
                ..event.clone()
            })
            .into();
        assert!(page.validate_for(&request).is_err());
    }
    page.events.clear();
    page.next = u64::MAX;
    request.after = u64::MAX;
    page.validate_for(&request).unwrap();
    page.next -= 1;
    assert!(page.validate_for(&request).is_err());
}

#[test]
fn journal_snapshot_and_notice_convert_without_fabricating_run_or_loss() {
    let f = fixture();
    let request: WorkerSealEventsRequest = round_trip(&f["events_request"]);
    let run = journal::SealRun::try_from(&request.run).unwrap();
    assert_eq!(SealRun::try_from(run.clone()).unwrap(), request.run);
    let journal = journal::SealJournal::new(run.clone(), 1).unwrap();
    let mut receiver = journal.subscribe();
    journal.record_refusal("api.example.test", 443);
    let raw = receiver.try_recv().unwrap();
    let notice = WorkerSealBreach::try_from(raw.clone()).unwrap();
    assert_eq!(notice.run, request.run);
    assert_eq!(notice.event.host.as_str(), "api.example.test");
    let mut malformed = raw;
    malformed.event.port = 0;
    assert!(WorkerSealBreach::try_from(malformed).is_err());
    journal.record_refusal("127.0.0.1", 80);
    let page = journal.snapshot(&run, request.after).unwrap();
    let result = WorkerSealEventsResponse::from_journal(&request, page.clone()).unwrap();
    assert_eq!((result.next, result.dropped), (2, 1));
    assert_eq!(result.events[0].sequence.get(), 2);
    let mut stale = request.clone();
    stale.run.instance = NonZeroU64::new(stale.run.instance.get() + 1).unwrap();
    assert!(WorkerSealEventsResponse::from_journal(&stale, page.clone()).is_err());
    let mut corrupt = page;
    corrupt.dropped = 0;
    assert!(WorkerSealEventsResponse::from_journal(&request, corrupt).is_err());
}

/// The contract's `SEALED_GUEST_ENV`, `SEALED_ENGINE_GATEWAY` and the two
/// direct operations, as literals: a rename on either side fails here.
#[test]
fn sealed_guest_env_and_gateway_constants_are_pinned() {
    assert_eq!(
        SEALED_GUEST_ENV,
        [
            "III_TOKEN",
            "III_NAMESPACE",
            "III_CONFIG_NAME",
            "III_COMPOSE_DIR"
        ]
    );
    for never in ["III_FX", "III_INTERFACE", "III_URL", "III_ENGINE_URL"] {
        assert!(!SEALED_GUEST_ENV.contains(&never), "{never}");
    }
    assert_eq!(SEALED_ENGINE_GATEWAY, "100.96.0.1");
    assert_eq!(
        (WORKER_START_SEALED, WORKER_SEAL_EVENTS),
        ("worker::start-sealed", "worker::seal-events")
    );
}
