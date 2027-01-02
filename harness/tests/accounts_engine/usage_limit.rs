//! A chat already waiting at boot goes on without a send or another chat.

use super::*;
use harness::functions::ext_turn::{self, ExtTurnRecord};
use harness::limit_wait;

const SESSION: &str = "s_1";
const TURN: &str = "acme::harness::turn";
const READ: &str = "tmux::usage::read";

fn waiting(tmux: &Tmux, now: u64, reset: u64) {
    let met = now - 180_000;
    // The turn's next write compares against its serialized record.
    let failed: ExtTurnRecord = serde_json::from_value(json!({
        "session_id": SESSION, "turn_id": "t_failed", "status": "failed",
        "harness": "acme", "namespace": "acme", "name": "Acme", "worker": "acme",
        "started_at": met - 1000, "ended_at": met, "accounts": true, "retry": true,
        "account": { "id": "default", "source": "global" },
        "failure": { "code": "llm.usage_limit", "retryable": false,
            "details": { "usage_limit": true, "window": "five_hour", "resets_at_ms": reset } }
    }))
    .unwrap();
    let wait = json!({
        "session_id": SESSION, "turn_id": "t_failed", "harness": "acme",
        "account": "default", "picked": "default", "window": "five_hour",
        "since_ms": met, "met_at_ms": met, "resets_at_ms": reset, "due_at_ms": reset,
        "state": "waiting", "by": "person", "can_carry_on": true
    });
    let mut world = tmux.world();
    world.harness_of.insert(SESSION.into(), "acme".into());
    world
        .state
        .insert((ext_turn::SCOPE.into(), SESSION.into()), json!(failed));
    world
        .state
        .insert((limit_wait::SCOPE.into(), SESSION.into()), wait);
    let usage = &mut world.claude["accounts"][0]["usage"];
    usage["as_of_ms"] = json!(now);
    usage["five_hour"]["resets_at_ms"] = json!(reset);
    usage["five_hour"]["used_percent"] = json!(12);
}

fn register_retry(tmux: &Tmux) {
    let store = tmux.clone();
    tmux.iii.register_function(
        "harness::state::compare-and-set",
        RegisterFunction::new(move |input: Value| {
            let key = (
                input["scope"].as_str().unwrap().to_owned(),
                input["key"].as_str().unwrap().to_owned(),
            );
            let mut world = store.world();
            let current = world.state.get(&key).cloned().unwrap_or(Value::Null);
            let swapped = current == input["expected"];
            if swapped {
                world.state.insert(key, input["value"].clone());
            }
            Ok::<Value, Error>(json!({"swapped": swapped, "current": current}))
        }),
    );
    tmux.iii.register_function(
        "approval::list-pending",
        RegisterFunction::new(|_: Value| Ok::<Value, Error>(json!({"pending": []}))),
    );
    tmux.iii.register_function(
        "session::set-status",
        RegisterFunction::new(|_: Value| Ok::<Value, Error>(json!({}))),
    );
    tmux.iii.register_function(
        "acme::harness::describe",
        RegisterFunction::new(|_: Value| {
            Ok::<Value, Error>(json!({
                "id": "acme", "name": "Acme", "worker": "acme", "state": "ready",
                "capabilities": { "accounts": true, "retry": true }
            }))
        }),
    );
    let seen = tmux.clone();
    tmux.iii.register_function(
        TURN,
        RegisterFunction::new(move |input: Value| {
            seen.world().calls.push((TURN.into(), input));
            Ok::<Value, Error>(json!({"accepted":true}))
        }),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_usage_reading_resumes_a_wait_found_at_boot() {
    let Some(engine) = isolated_engine_028().await else {
        return;
    };
    let tmux = Tmux::start(&engine, "").await;
    register_retry(&tmux);
    let now = now_ms();
    let reset = now + 4 * 3_600_000;
    waiting(&tmux, now, reset);
    let stack = with_harness(engine, tmux, quick()).await;
    let deps = &stack.harness;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
        if stack.family().await["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "acme")
            && !deps.function_known_absent("approval::list-pending").await
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the retry worker did not register"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    harness::needs_you::approvals::reconcile(deps).await;
    limit_wait::recover(deps).await;
    stack.tmux.hold(READ);
    let looping = tokio::spawn(limit_wait::run(deps.clone()));
    stack
        .tmux
        .wait("a refresh of the waiting account", |tmux| {
            tmux.calls(READ).iter().any(|call| call["refresh"] == true)
        })
        .await;
    assert!(stack.tmux.calls(TURN).is_empty());
    stack.tmux.release(READ);
    stack
        .tmux
        .wait("the agent gets the retry", |tmux| {
            !tmux.calls(TURN).is_empty()
        })
        .await;
    looping.abort();
    assert_eq!(
        stack
            .tmux
            .calls(READ)
            .iter()
            .filter(|call| call["refresh"] == true)
            .count(),
        1
    );
    let turns = stack.tmux.calls(TURN);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["session_id"], SESSION);
    assert_eq!(turns[0]["retry"], true);
    assert_eq!(turns[0]["account"]["id"], "default");
    assert!(now_ms() < reset);
    let key = (limit_wait::SCOPE.to_owned(), SESSION.to_owned());
    assert_eq!(stack.tmux.world().state[&key]["early"]["due_at_ms"], reset);
    stack.finish();
}
