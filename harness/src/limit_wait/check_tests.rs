use super::*;
use crate::limit_wait::tests::{HOUR, agent, hit, stored};
use crate::limit_wait::{DontWaitRequest, dont_wait};
use serde_json::{Value, json};

const NOW: i64 = 1_000_000;

fn wait(over: Value) -> Wait {
    let mut wait = json!({ "session_id": "s1", "turn_id": "t1", "provider": "openai",
        "model": "gpt-6-sol", "since_ms": 1, "state": "off", "by": "setting",
        "can_carry_on": true, "resets_at_ms": NOW + HOUR });
    let over = over.as_object().unwrap().clone();
    wait.as_object_mut().unwrap().extend(over);
    serde_json::from_value(wait).unwrap()
}

fn asked(over: Value) -> CheckRequest {
    let mut req = json!({ "provider": "openai", "model": "gpt-6-sol" });
    let over = over.as_object().unwrap().clone();
    req.as_object_mut().unwrap().extend(over);
    serde_json::from_value(req).unwrap()
}

// Prevents: a schedule held back by a limit that is not its own, or by a guess.
#[test]
fn a_new_chat_waits_only_for_what_is_certainly_its_own() {
    let ready = |waits: &[Wait], req: Value| of_new_chat(waits, &asked(req), NOW).ready;
    let known = [wait(json!({}))];
    assert!(!ready(&known, json!({})));
    for other in [
        json!({ "provider": "anthropic" }),
        json!({ "model": "gpt-6-luna" }),
        json!({ "model": null }),
        json!({ "harness": "claude-code" }),
        json!({ "account": "work" }),
    ] {
        assert!(ready(&known, other.clone()), "{other}");
    }
    let of_work = [wait(json!({ "account": "work" }))];
    assert!(ready(&of_work, json!({})), "whose account is not known");
    assert!(!ready(&of_work, json!({ "account": "work" })));
    for over in [
        json!({ "resets_at_ms": NOW }),
        json!({ "resets_at_ms": null }),
    ] {
        assert!(ready(&[wait(over.clone())], json!({})), "{over}");
    }
}

#[test]
fn the_latest_time_counts() {
    let waits = [
        wait(json!({ "resets_at_ms": NOW + 9 * HOUR })),
        wait(json!({ "session_id": "s2" })),
    ];
    let answer = of_new_chat(&waits, &asked(json!({})), NOW);
    assert_eq!(answer.until_ms, Some(NOW + 9 * HOUR));
    assert!(answer.provider_named);
}

#[test]
fn a_chat_goes_by_its_own_wait() {
    let of = |over| of_chat(&wait(over), NOW);
    let waiting = of(json!({ "state": "waiting", "due_at_ms": NOW + 5, "step": 1 }));
    assert_eq!(
        (waiting.until_ms, waiting.provider_named),
        (Some(NOW + 5), false)
    );
    // Its time has passed, and something else holds it.
    let held = of(json!({ "state": "waiting", "due_at_ms": NOW - 5 }));
    assert_eq!((held.ready, held.until_ms), (false, None));
    assert!(!of(json!({ "state": "gave_up" })).ready);
    assert!(of(json!({ "resets_at_ms": null })).ready);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_at_its_limit_is_not_ready_until_it_is_back() {
    let stack = agent().await;
    let of_s1 = || CheckRequest {
        session_id: Some("s1".into()),
        ..Default::default()
    };
    assert!(check(&stack.deps, of_s1()).await.unwrap().ready);
    hit(&stack).await;
    let due = stored(&stack, "s1").await.unwrap().shown.due_at_ms;
    let answer = check(&stack.deps, of_s1()).await.unwrap();
    assert_eq!((answer.ready, answer.until_ms), (false, due));

    // Also when the person said not to wait: the limit is still there.
    let session_id = "s1".to_string();
    dont_wait(&stack.deps, DontWaitRequest { session_id })
        .await
        .unwrap();
    assert!(!check(&stack.deps, of_s1()).await.unwrap().ready);
}
