//! What a turn cost goes to the person who asked for it, once.

#[path = "support/bus.rs"]
mod bus;
mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use slack::config::ModelRef;
use slack::deps::RunningTurn;
use slack::usage::{Asked, UsageReq, count, usage};
use slack::{WorkerConfig, turn};
use support::standin::{self, Response};

fn asked(user: &str, new: bool) -> Option<Asked> {
    Some(Asked {
        user: user.into(),
        new,
    })
}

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
                Some(json!({ "totals": { "cost_usd": null, "by_model": [
                    { "input_tokens": n, "output_tokens": 1, "cache_read_tokens": n * 10,
                        "cache_write_tokens": null, "cost_usd": n as f64 / 4.0 },
                    // A sub-agent on a model without a price.
                    { "input_tokens": 7, "cost_usd": null },
                ] } }))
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
    count(&deps, "child", None).await.unwrap();
    count(&deps, "s1", asked("U1", true)).await.unwrap();
    // Somebody else goes on in the thread, and then a timer does.
    spent.store(5, Ordering::SeqCst);
    let turn_id = "t2".to_string();
    deps.runtime
        .asked
        .insert(turn_id.clone(), asked("U2", false).unwrap());
    let running = RunningTurn {
        turn_id,
        started_at: 0,
    };
    deps.runtime.turns.insert("s1".into(), running);
    count(&deps, "child", None).await.unwrap();
    deps.runtime.turns.clear();
    spent.store(9, Ordering::SeqCst);
    count(&deps, "s1", asked("U2", false)).await.unwrap();
    spent.store(10, Ordering::SeqCst);
    count(&deps, "s1", None).await.unwrap();
    // A conversation of another app.
    count(&deps, "elsewhere", None).await.unwrap();

    let got = usage(&deps, UsageReq { days: Some(1) }).await.unwrap();
    let expected: Value = json!({
        "people": [
            { "user": "U2", "turns": 1, "tokens": 77, "cost_usd": 1.75 },
            { "user": "U1", "turns": 1, "tokens": 41, "cost_usd": 0.75, "unpriced_tokens": 7 },
        ],
        "total": { "turns": 2, "tokens": 118, "cost_usd": 2.5, "unpriced_tokens": 7 }
    });
    assert_eq!(serde_json::to_value(got).unwrap(), expected);
}

#[tokio::test]
async fn what_a_thread_cost_before_is_not_charged_to_who_goes_on() {
    let target = json!({ "team": "T1", "channel": "D1", "thread_ts": "1.0",
        "recipient_user_id": "U1" });
    let (deps, _engine) = bus::deps(
        WorkerConfig::default(),
        &[("session:s1:target", target)],
        |_, _| Some(json!({ "totals": { "by_model": [{ "input_tokens": 7, "cost_usd": 40.0 }] } })),
    )
    .await;
    count(&deps, "s1", asked("U2", false)).await.unwrap();
    let got = usage(&deps, UsageReq::default()).await.unwrap();
    assert_eq!(
        serde_json::to_value(got).unwrap()["total"],
        json!({ "turns": 1, "tokens": 0, "cost_usd": 0.0 })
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
        |_, _| Some(json!({ "totals": { "by_model": [{ "input_tokens": 1 }] } })),
    )
    .await;
    assert!(count(&deps, "s1", asked("U1", true)).await.is_err());
    let kept = slack::clients::state::get(&deps.iii, "slack", &day, 1_000).await;
    assert_eq!(kept.unwrap(), "not a day");
}

#[tokio::test]
async fn a_message_to_a_running_turn_is_not_another_one() {
    let slack = standin::start(|_| Response::json(json!({ "ok": true, "ts": "9.9" }))).await;
    let cfg = WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        default_model: Some(ModelRef {
            id: "m".into(),
            provider: "p".into(),
        }),
        backfill_thread: false,
        ..WorkerConfig::default()
    };
    let (deps, _engine) = bus::deps(cfg, &[], |function, _| {
        (function == "harness::send")
            .then(|| json!({ "session_id": "s1", "turn_id": "t1", "accepted": true }))
    })
    .await;
    for user in ["U1", "U2"] {
        turn::handle_addressed(&deps, None, "D1", "1.0", Some(user), "go on", &[], user)
            .await
            .unwrap();
    }
    let asked = deps.runtime.asked.get("t1").unwrap();
    assert_eq!((asked.user.as_str(), asked.new), ("U1", true));
}
