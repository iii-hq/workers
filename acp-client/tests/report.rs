//! Reporting a turn to the harness on the fake host: what is retried and
//! what is not.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use acp_client::report::{Delivery, REPORT_FN, Report, TurnOutcome, send_until_delivered};
use serde_json::json;
use support::FakeHost;

const FAST: [Duration; 1] = [Duration::from_millis(10)];

fn done() -> Report {
    Report::completed("s", "t", TurnOutcome::Completed, None, None, None)
}

#[tokio::test]
async fn errors_are_retried_until_the_harness_answers() {
    let host = FakeHost::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    host.answer_with(REPORT_FN, move |_| {
        if seen.fetch_add(1, Ordering::SeqCst) < 3 {
            // A transient harness error, worded as the SDK hands it to a caller.
            Err("remote error (invocation_failed): handler error: harness/state: down".into())
        } else {
            Ok(json!({"ok": true}))
        }
    });
    assert_eq!(
        send_until_delivered(&*host, &done(), &FAST).await,
        Delivery::Ok
    );
    let reports = host.reports("s");
    assert_eq!(reports.len(), 4);
    assert_eq!(reports[3], serde_json::to_value(done()).unwrap());
}

#[tokio::test]
async fn a_stale_answer_is_not_retried() {
    let host = FakeHost::new();
    host.answer(
        REPORT_FN,
        json!({"ok": false, "stale": true, "live_turn_id": "t2"}),
    );
    assert_eq!(
        send_until_delivered(&*host, &done(), &FAST).await,
        Delivery::Stale {
            live_turn_id: Some("t2".into())
        }
    );
    assert_eq!(host.reports("s").len(), 1);
}

#[tokio::test]
async fn a_rejection_is_not_retried() {
    let body = r#"{"code":"not_foreign_session","message":"Session s runs in the iii harness.","session_id":"s"}"#;
    // The brief's wording, then the wire's: the harness's rejection reaches a
    // caller as `remote error (invocation_failed): handler error: {json}`.
    for error in [
        format!("harness/rejected: {body}"),
        format!("remote error (invocation_failed): handler error: {body}"),
    ] {
        let host = FakeHost::new();
        host.answer_with(REPORT_FN, move |_| Err(error.clone()));
        assert_eq!(
            send_until_delivered(&*host, &done(), &FAST).await,
            Delivery::Stale { live_turn_id: None }
        );
        assert_eq!(host.reports("s").len(), 1);
    }
}
