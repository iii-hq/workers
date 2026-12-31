//! Cross-worker integration: real `harness` + in-process approval-gate on a
//! live engine. Self-skips when the engine, the state worker or the harness
//! binary (`CARGO_BIN_EXE_harness`) is unavailable.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use approval_gate::testkit::{BootOpts, call, hook_input, state_get, state_set, with_stack};
use harness::types::TurnRecord;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, RegisterFunction, register_worker};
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

/// A call the harness's hook holds names the harness as the worker that put
/// it in the inbox, from the gate's own copy.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_the_harness_hook_holds_is_held_by_the_harness() {
    with_harness_stack(BootOpts::needs_approval_with_harness(), |stack| async move {
        let iii = &stack.iii;
        call(iii, "session::ensure", json!({"session_id":"s_h"}))
            .await
            .expect("ensure session");
        iii.register_function(
            "shell::run",
            RegisterFunction::new_async(|_req: serde_json::Value| async {
                Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
            }),
        );
        state_set(iii, "harness_turn", "s_h", turn_record("s_h", "running", json!({}))).await;
        let pending = call(
            iii,
            "harness::function::call",
            json!({
                "session_id": "s_h",
                "call": { "id": "c_h", "function_id": "shell::run", "arguments": { "cmd": "echo hi" } }
            }),
        )
        .await
        .expect("call");
        assert_eq!(pending["pending"], json!(true));
        let shown = call(
            iii,
            "approval::get-pending",
            json!({ "session_id": "s_h", "function_call_id": "c_h", "full_arguments": true }),
        )
        .await
        .expect("get-pending");
        let pending = &shown["pending"];
        assert_eq!(pending["held_by"], json!("harness"), "{shown}");
        assert_eq!(pending["held_by_gate"], json!(true), "{shown}");
        assert_eq!(pending["arguments_complete"], json!(true), "{shown}");
        assert_eq!(pending["arguments"]["cmd"], json!("echo hi"), "{shown}");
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
            assert_eq!(turn["calls"]["c_deny"]["state"], json!("done"));
            assert_eq!(turn["calls"]["c_other"]["state"], json!("pending"));
        },
    )
    .await;
}

/// The real harness runs the released function inside the `execute` call
/// `approval::resolve` makes, with the arguments the gate held: the function
/// takes the receipt once, and nothing is left after.
#[tokio::test(flavor = "multi_thread")]
async fn a_released_function_takes_its_receipt_once_through_the_harness() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            call(iii, "session::ensure", json!({"session_id":"s_r"}))
                .await
                .expect("ensure session");

            let answers = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
            {
                let client = iii.clone();
                let answers = answers.clone();
                iii.register_function(
                    "pay::send",
                    RegisterFunction::new_async(move |req: Value| {
                        let client = client.clone();
                        let answers = answers.clone();
                        async move {
                            for _ in 0..2 {
                                let reply = call(
                                    &client,
                                    "approval::receipt::consume",
                                    json!({
                                        "session_id": "s_r",
                                        "function_id": "pay::send",
                                        "arguments": req.clone(),
                                    }),
                                )
                                .await?;
                                answers.lock().unwrap().push(reply["approved"].clone());
                            }
                            Ok::<_, iii_sdk::errors::Error>(json!({ "sent": true }))
                        }
                    }),
                );
            }

            // The turn as the harness parks it on a hold: the call pending, held by
            // the gate, with the arguments the chain had reached. Integral floats
            // and key order as the model wrote them.
            let arguments = json!({ "to": "a", "amount": 10.0 });
            let turn = turn_record(
                "s_r",
                "awaiting_functions",
                json!({ "c_pay": {
                    "state": "pending",
                    "function_id": "pay::send",
                    "held_by": "approval::gate",
                    "held_arguments": arguments,
                    "pending_at": 1,
                }}),
            );
            state_set(iii, "harness_turn", "s_r", turn).await;
            let mut input = hook_input("s_r", "c_pay", "pay::send");
            input["call"]["arguments"] = arguments.clone();
            // As the harness's pre-call hook delivers it: only its holds get
            // the gate's copy, and with it a receipt.
            let input: approval_gate::types::HookInput = serde_json::from_value(input).unwrap();
            let gate = approval_gate::testkit::as_harness(approval_gate::functions::gate::handle(
                &stack.deps,
                input,
            ))
            .await
            .expect("gate");
            assert_eq!(gate, approval_gate::types::HookOutput::Hold);
            let held = state_get(iii, "approval_pending", "s_r/c_pay").await;
            // The digest stays in the gate's memory.
            assert!(held.get("arguments_digest").is_none(), "{held}");
            assert_eq!(held["arguments_complete"], json!(true), "{held}");
            assert!(answers.lock().unwrap().is_empty(), "nothing runs on hold");

            let res = call(
                iii,
                "approval::resolve",
                json!({ "session_id": "s_r", "function_call_id": "c_pay", "decision": "allow" }),
            )
            .await
            .expect("resolve");
            assert_eq!(res["resolved"], json!(true));
            assert_eq!(*answers.lock().unwrap(), vec![json!(true), json!(false)]);

            let after = call(
                iii,
                "approval::receipt::consume",
                json!({
                    "session_id": "s_r",
                    "function_id": "pay::send",
                    "arguments": { "amount": 10, "to": "a" },
                }),
            )
            .await
            .expect("consume");
            assert_eq!(after, json!({ "approved": false, "refused": "no_allow" }));
        },
    )
    .await;
}

/// Another worker of the same engine names the call the gate holds, with either
/// action, and is refused: the call waits for the gate's own decision.
#[tokio::test(flavor = "multi_thread")]
async fn another_worker_cannot_settle_what_the_gate_holds() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            seed_held_turn(&stack, "s_3", "c_3").await;
            let gate = call(
                iii,
                "approval::gate",
                hook_input("s_3", "c_3", "shell::run"),
            )
            .await
            .expect("gate hold");
            assert_eq!(gate["decision"], json!("hold"));

            // A name of its own: the engine keeps one worker of a name.
            let other = register_worker(
                iii.address(),
                InitOptions {
                    metadata: Some(WorkerMetadata {
                        name: "other-worker".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            for action in ["execute", "deliver"] {
                let refused = call(
                    &other,
                    "harness::function::resolve",
                    json!({
                        "session_id": "s_3",
                        "turn_id": "t_1",
                        "function_call_id": "c_3",
                        "action": action,
                    }),
                )
                .await
                .expect_err("not the holder")
                .to_string();
                assert!(
                    refused.contains("function.resolve_not_holder"),
                    "{action}: {refused}"
                );
                let turn = state_get(iii, "harness_turn", "s_3").await;
                assert_eq!(turn["calls"]["c_3"]["state"], json!("pending"), "{action}");
            }
            other.shutdown();

            let res = call(
                iii,
                "approval::resolve",
                json!({ "session_id": "s_3", "function_call_id": "c_3", "decision": "deny" }),
            )
            .await
            .expect("resolve");
            assert_eq!(res["resolved"], json!(true));
        },
    )
    .await;
}

/// A folder request stored under the key of a call the gate holds: allowing it,
/// with or without its `pending_at`, neither runs the call nor opens the folder.
/// The call runs once its own card is allowed.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_answer_leaves_a_call_the_gate_holds_waiting() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            let runs = Arc::new(AtomicUsize::new(0));
            let counter = runs.clone();
            iii.register_function(
                "shell::run",
                RegisterFunction::new_async(move |_req: Value| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    async { Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true })) }
                }),
            );
            seed_held_turn(&stack, "s_4", "c_4").await;

            for pending_at in [Value::Null, json!(100)] {
                let request = json!({
                    "session_id": "s_4",
                    "turn_id": "t_1",
                    "function_call_id": "c_4",
                    "function_id": "shell::run",
                    "kind": "filesystem_access",
                    "access_request": {
                        "requested_root": "/a/b",
                        "attempted_path": "/a/b/x",
                        "error_code": "S215",
                    },
                    "pending_at": 100,
                });
                state_set(iii, "approval_pending", "s_4/c_4", request).await;
                let answer = json!({
                    "session_id": "s_4",
                    "function_call_id": "c_4",
                    "decision": "allow",
                    "access_duration": "session",
                    "pending_at": pending_at,
                });
                call(iii, "approval::resolve", answer)
                    .await
                    .expect("resolve");
                let turn = state_get(iii, "harness_turn", "s_4").await;
                let held = &turn["calls"]["c_4"];
                assert_eq!(held["state"], json!("pending"), "{pending_at}");
                assert_eq!(held["held_by"], json!("approval::gate"), "{pending_at}");
                assert_eq!(runs.load(Ordering::SeqCst), 0, "{pending_at}");
            }
            let grants = call(
                iii,
                "harness::filesystem::grants",
                json!({ "session_id": "s_4" }),
            )
            .await
            .expect("grants");
            assert_eq!(grants["roots"], json!([]));

            let gate = call(
                iii,
                "approval::gate",
                hook_input("s_4", "c_4", "shell::run"),
            )
            .await
            .expect("gate hold");
            assert_eq!(gate["decision"], json!("hold"));
            let res = call(
                iii,
                "approval::resolve",
                json!({ "session_id": "s_4", "function_call_id": "c_4", "decision": "allow" }),
            )
            .await
            .expect("resolve");
            assert_eq!(res["resolved"], json!(true));
            assert_eq!(runs.load(Ordering::SeqCst), 1);
        },
    )
    .await;
}
