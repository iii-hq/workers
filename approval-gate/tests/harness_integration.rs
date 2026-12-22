//! Cross-worker integration: real `harness` + in-process approval-gate on a
//! live engine. Self-skips when the engine, the state worker or the harness
//! binary (`CARGO_BIN_EXE_harness`) is unavailable.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use approval_gate::testkit::{BootOpts, call, hook_input, state_get, state_set, with_stack};
use harness::types::TurnRecord;
use iii_sdk::RegisterFunction;
use serde_json::{Value, json};

async fn with_harness_stack<F, Fut>(opts: BootOpts, f: F)
where
    F: FnOnce(approval_gate::testkit::TestStack) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_stack(opts, f).await;
}

/// A `harness_turn` record as the harness stores it, checked against the
/// harness's own `TurnRecord` before a test writes it.
fn turn_record(session_id: &str, status: &str, calls: Value) -> Value {
    let record = json!({
        "turn_id": "t_1",
        "session_id": session_id,
        "status": status,
        "step": 1,
        "turn_count": 0,
        "depth": 0,
        "abort": false,
        "options": {
            "model": "test",
            "max_turns": 8,
            "output": { "type": "text" },
            "functions": { "allow": ["*"], "expose": "agent_call" },
            "max_validation_retries": 2,
        },
        "calls": calls,
        "created_at": 1,
        "updated_at": 1,
    });
    if let Err(e) = serde_json::from_value::<TurnRecord>(record.clone()) {
        panic!("the harness_turn seed is not a harness TurnRecord: {e}");
    }
    record
}

async fn seed_held_turn(
    stack: &approval_gate::testkit::TestStack,
    session_id: &str,
    call_id: &str,
) {
    call(
        &stack.iii,
        "session::ensure",
        json!({"session_id":session_id}),
    )
    .await
    .expect("ensure session");
    let mut calls = BTreeMap::new();
    calls.insert(
        call_id.to_string(),
        json!({
            "state": "pending",
            "function_id": "shell::run",
            "held_by": "approval::gate",
            "pending_timeout_ms": null,
            "pending_at": 1,
        }),
    );
    let record = turn_record(session_id, "awaiting_functions", json!(calls));
    state_set(&stack.iii, "harness_turn", session_id, record).await;
}

/// The harness takes a decision before it carries it out: wait for the call.
async fn until_done(iii: &iii_sdk::IIIClient, session_id: &str, call_id: &str) {
    for _ in 0..200 {
        let turn = state_get(iii, "harness_turn", session_id).await;
        if turn["calls"][call_id]["state"] == json!("done") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{call_id} never settled");
}

#[tokio::test(flavor = "multi_thread")]
async fn harness_held_call_survives_sweep_pending() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            seed_held_turn(&stack, "s_hold", "c_hold").await;

            let swept = call(&stack.iii, "harness::sweep-pending", json!({}))
                .await
                .expect("sweep");
            assert_eq!(swept["resolved"], json!(0));

            let turn = state_get(&stack.iii, "harness_turn", "s_hold").await;
            assert_eq!(turn["calls"]["c_hold"]["state"], json!("pending"));
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn harness_pre_call_hold_then_resolve_allow() {
    with_harness_stack(BootOpts::needs_approval_with_harness(), |stack| async move {
        let iii = &stack.iii;
        call(iii, "session::ensure", json!({"session_id":"s_1"}))
            .await
            .expect("ensure session");

        iii.register_function(
            "shell::run",
            RegisterFunction::new_async(|_req: serde_json::Value| async {
                Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
            }),
        );

        let turn = turn_record("s_1", "running", json!({}));
        state_set(iii, "harness_turn", "s_1", turn).await;

        let gate = call(
            iii,
            "approval::gate",
            hook_input("s_1", "c_1", "shell::run"),
        )
        .await
        .expect("gate");
        assert_eq!(gate["decision"], json!("hold"));

        let pending = call(
            iii,
            "harness::function::call",
            json!({
                "session_id": "s_1",
                "call": { "id": "c_1", "function_id": "shell::run", "arguments": { "cmd": "echo hi" } }
            }),
        )
        .await
        .expect("call");
        assert_eq!(pending["pending"], json!(true));
        assert!(pending.get("pending_timeout_ms").is_none());

        let res = call(
            iii,
            "approval::resolve",
            json!({ "session_id": "s_1", "function_call_id": "c_1", "decision": "allow" }),
        )
        .await
        .expect("resolve");
        assert_eq!(res["resolved"], json!(true));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_deny_delivers_is_error_through_harness() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            // The stack runs the real session-manager: the harness appends there.
            call(iii, "session::ensure", json!({"session_id":"s_2"}))
                .await
                .expect("ensure session");

            // The turn waits on the call the gate holds and on one more held
            // call, so delivering the denial leaves it awaiting functions.
            let turn = turn_record(
                "s_2",
                "awaiting_functions",
                json!({
                    "c_deny": {
                        "state": "pending",
                        "function_id": "shell::run",
                        "held_by": "approval::gate",
                    },
                    "c_other": {
                        "state": "pending",
                        "function_id": "shell::run",
                        "held_by": "approval::gate",
                    },
                }),
            );
            state_set(iii, "harness_turn", "s_2", turn).await;

            let gate = call(
                iii,
                "approval::gate",
                hook_input("s_2", "c_deny", "shell::run"),
            )
            .await
            .expect("gate hold");
            assert_eq!(gate["decision"], json!("hold"));

            let res = call(
                iii,
                "approval::resolve",
                json!({
                    "session_id": "s_2",
                    "function_call_id": "c_deny",
                    "decision": "deny",
                    "reason": "nope"
                }),
            )
            .await
            .expect("resolve");
            assert_eq!(res["resolved"], json!(true));
            assert_eq!(res["turn_resumed"], json!(false));

            until_done(iii, "s_2", "c_deny").await;

            // The harness wrote the denial into the transcript as an error result.
            let transcript = call(iii, "session::messages", json!({"session_id":"s_2"}))
                .await
                .expect("session messages");
            let appended = transcript["messages"].as_array().expect("messages");
            assert_eq!(appended.len(), 1, "one appended result: {appended:?}");
            let message = &appended[0]["message"];
            assert_eq!(message["role"], json!("function_result"));
            assert_eq!(message["function_call_id"], json!("c_deny"));
            assert_eq!(message["is_error"], json!(true));

            let turn = state_get(iii, "harness_turn", "s_2").await;
            assert_eq!(turn["calls"]["c_other"]["state"], json!("pending"));
        },
    )
    .await;
}

/// Whoever approves a function that takes long reads at once that the decision
/// was taken, and the request leaves the inbox while the function runs. Two
/// people who allow it at the same moment run it once.
#[tokio::test(flavor = "multi_thread")]
async fn an_approval_does_not_wait_for_the_approved_function() {
    const TAKES: Duration = Duration::from_secs(4);
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            call(iii, "session::ensure", json!({"session_id":"s_slow"}))
                .await
                .expect("ensure session");
            let (started, ended) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let (starts, ends) = (started.clone(), ended.clone());
            iii.register_function(
                "shell::run",
                RegisterFunction::new_async(move |_req: Value| {
                    let (starts, ends) = (starts.clone(), ends.clone());
                    async move {
                        starts.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(TAKES).await;
                        ends.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
                    }
                }),
            );
            // `c_other` keeps the turn parked after `c_slow`: no model runs.
            let held = json!({"state": "pending", "function_id": "shell::run",
                "held_by": "approval::gate"});
            let calls = json!({"c_slow": held, "c_other": held});
            let turn = turn_record("s_slow", "awaiting_functions", calls);
            state_set(iii, "harness_turn", "s_slow", turn).await;
            for call_id in ["c_slow", "c_other"] {
                let input = hook_input("s_slow", call_id, "shell::run");
                let gate = call(iii, "approval::gate", input).await.expect("gate");
                assert_eq!(gate["decision"], json!("hold"));
            }

            let allow = json!({"session_id": "s_slow", "function_call_id": "c_slow",
                "decision": "allow"});
            let asked = Instant::now();
            let (one, other) = tokio::join!(
                call(iii, "approval::resolve", allow.clone()),
                call(iii, "approval::resolve", allow.clone())
            );
            let waited = asked.elapsed();
            assert!(waited < TAKES / 2, "the approvals waited {waited:?}");
            let taken = [one.expect("one"), other.expect("other")]
                .iter()
                .filter(|answer| answer["resolved"] == json!(true))
                .count();
            assert_eq!(taken, 1, "one of the two allows is the decision");
            let listed = call(
                iii,
                "approval::list-pending",
                json!({"session_id": "s_slow"}),
            )
            .await
            .expect("list");
            let waiting: Vec<&Value> = listed["pending"]
                .as_array()
                .expect("pending")
                .iter()
                .map(|record| &record["function_call_id"])
                .collect();
            assert_eq!(waiting, [&json!("c_other")]);
            assert_eq!(ended.load(Ordering::SeqCst), 0, "the function still runs");

            until_done(iii, "s_slow", "c_slow").await;
            assert_eq!(started.load(Ordering::SeqCst), 1);
            assert_eq!(ended.load(Ordering::SeqCst), 1);
        },
    )
    .await;
}
