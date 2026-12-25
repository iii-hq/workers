//! What a turn cost goes to the person who asked for it, once.

#[path = "support/bus.rs"]
mod bus;
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::kv;
use slack::usage::{UsageReq, count, usage};

#[tokio::test]
async fn each_turn_is_counted_once_for_who_asked() {
    let spent = Arc::new(AtomicU64::new(0));
    let now = spent.clone();
    let target = json!({ "team": "T1", "channel": "D1", "thread_ts": "1.0",
        "recipient_user_id": "U1" });
    let (deps, _engine) = bus::deps(
        WorkerConfig::default(),
        &[("session:s1:target", target)],
        move |function, data| match function {
            "harness::metrics" => {
                assert_eq!(data["root_session_id"], "s1");
                let n = now.load(Ordering::SeqCst);
                Some(json!({ "totals": { "input_tokens": n, "output_tokens": 1,
                    "cache_read_tokens": n * 10, "cache_write_tokens": null,
                    "cost_usd": n as f64 / 4.0 } }))
            }
            "session::get" if data["session_id"] == "child" => {
                Some(json!({ "meta": { "metadata": { "parent_session_id": "s1" } } }))
            }
            "session::get" => Some(json!({ "meta": { "metadata": {} } })),
            _ => None,
        },
    )
    .await;

    spent.store(2, Ordering::SeqCst);
    // Its sub-agent ends first: the same conversation.
    count(&deps, "child").await.unwrap();
    count(&deps, "s1").await.unwrap();
    // Somebody else goes on in the thread.
    kv::set_thread_session(&deps, Some("T1"), "D1", "1.0", "s1", Some("U2"))
        .await
        .unwrap();
    spent.store(10, Ordering::SeqCst);
    count(&deps, "s1").await.unwrap();
    // A conversation of another app.
    count(&deps, "elsewhere").await.unwrap();

    let got = usage(&deps, UsageReq { days: Some(1) }).await.unwrap();
    let expected: Value = json!({
        "people": [
            { "user": "U2", "turns": 1, "tokens": 88, "cost_usd": 2.0 },
            { "user": "U1", "turns": 1, "tokens": 23, "cost_usd": 0.5 },
        ],
        "total": { "turns": 2, "tokens": 111, "cost_usd": 2.5 }
    });
    assert_eq!(serde_json::to_value(got).unwrap(), expected);
}

#[tokio::test]
async fn tokens_without_a_price_are_said_and_not_free() {
    let target = json!({ "team": "T1", "channel": "D1", "thread_ts": "1.0",
        "recipient_user_id": "U1" });
    let (deps, _engine) = bus::deps(
        WorkerConfig::default(),
        &[("session:s1:target", target)],
        |_, _| Some(json!({ "totals": { "input_tokens": 7, "cost_usd": null } })),
    )
    .await;
    count(&deps, "s1").await.unwrap();
    count(&deps, "s1").await.unwrap();
    let got = usage(&deps, UsageReq::default()).await.unwrap();
    assert_eq!(
        serde_json::to_value(got).unwrap()["total"],
        json!({ "turns": 2, "tokens": 7, "cost_usd": 0.0, "unpriced_tokens": 7 })
    );
}

#[tokio::test]
async fn a_day_that_cannot_be_read_is_not_written_over() {
    let target = json!({ "team": "T1", "channel": "D1", "thread_ts": "1.0",
        "recipient_user_id": "U1" });
    let today = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() / 86_400;
    let day = format!("usage:{today}");
    let (deps, _engine) = bus::deps(
        WorkerConfig::default(),
        &[("session:s1:target", target), (&day, json!("not a day"))],
        |_, _| Some(json!({ "totals": { "input_tokens": 1 } })),
    )
    .await;
    assert!(count(&deps, "s1").await.is_err());
    let kept = slack::clients::state::get(&deps.iii, "slack", &day, 1_000).await;
    assert_eq!(kept.unwrap(), "not a day");
}
