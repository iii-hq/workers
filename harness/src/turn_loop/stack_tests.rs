//! Turn-loop steps run against a fake engine on the SDK's default-size thread stack.
use super::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::{InitOptions, RegisterFunction, register_worker};
use tokio::sync::{RwLock, mpsc, oneshot};

mod agent_validator;
mod gate_away;

#[test]
fn completion_future_keeps_finalization_out_of_its_inline_state() {
    fn future_size<F: std::future::Future>(
        _: impl FnOnce(&'static Deps, &'static SessionClient, &'static mut TurnRecord, Value) -> F,
    ) -> usize {
        std::mem::size_of::<F>()
    }
    let bytes = future_size(complete_validated);
    assert!(
        bytes <= 8 * 1024,
        "completion future is {bytes} bytes; keep finalization futures boxed"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generated_child_completes_on_a_default_thread_stack() {
    complete_child(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generated_child_survives_a_parent_read_failure_on_the_sdk_stack() {
    complete_child(false).await;
}

async fn complete_child(parent_prompt_present: bool) {
    // The cache is process-wide; parallel cases must not share a prompt.
    let parent_prompt = if parent_prompt_present {
        "parent prompt"
    } else {
        "missing parent prompt"
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed = calls.clone();
    let (ready_tx, ready_rx) = oneshot::channel();
    let (push, mut pushed) = mpsc::unbounded_channel::<Value>();
    let (done_tx, done_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        ready_tx.send(()).unwrap();
        let mut done_tx = Some(done_tx);
        loop {
            let frame = tokio::select! {
                Some(message) = pushed.recv() => {
                    socket.send(tokio_tungstenite::tungstenite::Message::Text(message.to_string().into())).await.unwrap();
                    continue;
                }
                frame = socket.next() => {
                    let Some(Ok(frame)) = frame else { break };
                    frame
                }
            };
            let Ok(text) = frame.to_text() else { continue };
            let Ok(message) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if message["type"] == "invocationresult" {
                done_tx.take().unwrap().send(message).unwrap();
                continue;
            }
            if message["type"] != "invokefunction" {
                continue;
            }
            let function = message["function_id"].as_str().unwrap();
            let data = &message["data"];
            observed
                .lock()
                .unwrap()
                .push((function.to_string(), data.clone()));
            let result = match function {
                "engine::workers::register" => json!({"success": true}),
                "state::get" | "harness::state::get"
                    if data["scope"] == "harness_turn" && data["key"] == "parent" =>
                {
                    json!({
                        "session_id": "parent", "turn_id": "t_parent", "status": "completed",
                        "step": 0, "turn_count": 1, "depth": 0,
                        "options": {"model": "fake", "max_turns": 16,
                            "system_prompt": {"$ref": crate::state::prompt_digest(parent_prompt)},
                            "output": {"type": "text"},
                            "functions": {"allow": ["*"], "deny": [], "expose": "agent_call"}
                        }, "created_at": 1, "updated_at": 1,
                        "context_snapshot": {
                            "session_id": "parent", "turn_id": "t_parent", "step": 0,
                            "model": "fake", "usable": 1000, "effective_max_output_tokens": 100,
                            "total": 10, "free": 990, "compacted": false, "timestamp": 1,
                            "categories": {"system_prompt": 0, "tools": 0, "hook_guidance": 0, "overhead": 0,
                                "messages": {"user": 10, "assistant": 0, "function_result": 0, "custom": 0}}
                        }
                    })
                }
                "state::get" | "harness::state::get"
                    if data["scope"] == "harness_prompt" && parent_prompt_present =>
                {
                    json!({"body": parent_prompt, "created_at": 1})
                }
                "state::get" | "harness::state::get" => Value::Null,
                "state::list" | "harness::state::list" => json!([]),
                "state::list_keys" => json!({"keys": []}),
                "state::set" | "harness::state::set" => json!({}),
                "session::get" => json!({"meta": {
                    "session_id": data["session_id"], "metadata": {}
                }}),
                "session::messages" => json!({"messages": []}),
                "session::set-status" => json!({"ok": true}),
                "session::append" => json!({"entry_id": data["entry_id"]}),
                _ => panic!("unexpected RPC: {function}"),
            };
            if function.ends_with("state::get")
                && data["scope"] == "harness_turn"
                && data["key"] == "parent"
            {
                let mut hydrated = result.clone();
                hydrated["options"]["system_prompt"] = json!(parent_prompt);
                serde_json::from_value::<TurnRecord>(hydrated).unwrap();
            }
            if !message["invocation_id"].is_null() {
                let reply = json!({
                    "type": "invocationresult", "invocation_id": message["invocation_id"],
                    "function_id": function, "result": result
                });
                if socket
                    .send(tokio_tungstenite::tungstenite::Message::Text(
                        reply.to_string().into(),
                    ))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    });
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    ready_rx.await.unwrap();
    let cfg = Arc::new(crate::config::WorkerConfig {
        session_timeout_ms: 2_000,
        ..Default::default()
    });
    let deps = Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(cfg.clone())),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        crate::events::TurnEvents::register(&iii),
        crate::hooks::HookRegistry::register(&iii),
    );
    let record: TurnRecord = serde_json::from_value(json!({
        "session_id": "child", "turn_id": "t_child", "status": "running",
        "step": 0, "turn_count": 0, "depth": 1,
        "parent": {"session_id": "parent", "turn_id": "t_parent", "function_call_id": "spawn"},
        "options": {"model": "fake", "max_turns": 16}, "created_at": 1, "updated_at": 1
    }))
    .unwrap();
    let payload = serde_json::from_value(json!({
        "session_id": "child", "turn_id": "t_child", "step": 0, "depth": 1
    }))
    .unwrap();
    let mut message = empty_assistant("fake", "fake");
    message.content = vec![ContentBlock::text("done")];
    let generated = Box::new(GeneratedStep {
        payload,
        cfg,
        session: deps.session().await,
        record,
        strategy: crate::contract::OutputStrategy::Text,
        outcome: crate::clients::router::ChatOutcome {
            generation_id: None,
            message,
            ok: true,
            stop_reason: None,
            error: None,
            streamed: false,
            retried_usage: None,
        },
        durable_abort: false,
        guard: deps.locks.guard("child").await,
        replayed: false,
    });
    let deps = Arc::new(deps);
    let generated = Arc::new(Mutex::new(Some(generated)));
    iii.register_function(
        "test::finish",
        RegisterFunction::new_async(move |_: Value| {
            let deps = deps.clone();
            let generated = generated.lock().unwrap().take().unwrap();
            async move {
                Box::pin(finish_step(&deps, generated))
                    .await
                    .map_err(iii_sdk::Error::from)
            }
        }),
    );
    push.send(json!({
        "type": "invokefunction", "function_id": "test::finish", "data": {},
        "invocation_id": uuid::Uuid::new_v4().to_string()
    }))
    .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), done_rx).await;
    iii.shutdown();
    server.abort();
    let result = result.unwrap().unwrap();
    assert_eq!(result["result"]["status"], "completed", "{result}");
    let calls = calls.lock().unwrap();
    assert!(calls.iter().any(|(function, data)| {
        function.ends_with("state::set")
            && data["scope"] == "harness_turn"
            && data["value"]["status"] == "completed"
    }));
    let parent_reads = calls
        .iter()
        .filter(|(function, data)| {
            function.ends_with("state::get")
                && data["scope"] == "harness_turn"
                && data["key"] == "parent"
        })
        .count();
    assert_eq!(
        parent_reads,
        if parent_prompt_present { 1 } else { 2 },
        "a failed pre-check must reach the parent resolver's error handling"
    );
}

/// A completing turn decides once whether it ends the exchange. Its extraction
/// proof and its completion event agree even when the session's observer store
/// answers differently between the two writes (unreadable, then empty). Memory
/// acknowledged the turn and left before it ended: no pre_generate observer is
/// left, and the boundary is still recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_completion_gives_its_proof_and_its_event_one_terminal_decision() {
    use crate::events::ON_TURN_COMPLETED_FN;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let observed = calls.clone();
    let (ready_tx, ready_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let send =
            |value: Value| tokio_tungstenite::tungstenite::Message::Text(value.to_string().into());
        let hello = json!({"type": "workerregistered", "worker_id": "w",
            "features": ["observe.v2"]});
        socket.send(send(hello)).await.unwrap();
        ready_tx.send(()).unwrap();
        let mut ledger = json!([{"session_id": "s", "entry_id": "e_user", "channel": "direct",
            "query": null, "continuation": null, "extraction": [{"version": 1,
            "session_id": "s", "turn_id": "t1", "entry_id": "e_user", "text_sha256": "h",
            "policy": "on", "bank": "b"}]}]);
        let mut observer_reads = 0;
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(text) = frame.to_text() else { continue };
            let Ok(message) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if message["type"] == "registerfunction" && message["id"] == ON_TURN_COMPLETED_FN {
                let registered = json!({"type": "functionregistered", "id": ON_TURN_COMPLETED_FN,
                    "revision": 1, "observers": [{"id": "o_completed", "target": "test::gate"}]});
                socket.send(send(registered)).await.unwrap();
                continue;
            }
            if message["type"] != "invokefunction" {
                continue;
            }
            let function = message["function_id"].as_str().unwrap().to_string();
            let data = message["data"].clone();
            observed
                .lock()
                .unwrap()
                .push((function.clone(), data.clone()));
            let scope = data["scope"].as_str().unwrap_or_default();
            let mut reply = json!({"type": "invocationresult",
                "invocation_id": message["invocation_id"], "function_id": function});
            match (function.as_str(), scope) {
                ("harness::state::list", crate::state::BINDING_SCOPE) => {
                    observer_reads += 1;
                    if observer_reads == 1 {
                        reply["error"] = json!({"code": "UNAVAILABLE", "message": "store busy"});
                    } else {
                        reply["result"] = json!([]);
                    }
                }
                ("harness::state::get", crate::hooks::recall::SCOPE) => {
                    reply["result"] = ledger.clone();
                }
                ("harness::state::compare-and-set", crate::hooks::recall::SCOPE) => {
                    ledger = data["value"].clone();
                    reply["result"] = json!({"swapped": true});
                }
                ("state::list" | "harness::state::list", _) => reply["result"] = json!([]),
                _ => reply["result"] = Value::Null,
            }
            if !message["invocation_id"].is_null() && socket.send(send(reply)).await.is_err() {
                break;
            }
        }
        ledger
    });
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    ready_rx.await.unwrap();
    let deps = Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(crate::config::WorkerConfig {
            session_timeout_ms: 2_000,
            ..Default::default()
        }))),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        crate::events::TurnEvents::register(&iii),
        crate::hooks::HookRegistry::register(&iii),
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while !iii.is_observed(ON_TURN_COMPLETED_FN) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the completion event's observer activates");
    let mut record: TurnRecord = serde_json::from_value(json!({
        "session_id": "s", "turn_id": "t1", "status": "running",
        "step": 1, "turn_count": 2, "depth": 0, "recall_sent": true,
        "options": {"model": "fake", "max_turns": 16}, "created_at": 1, "updated_at": 1
    }))
    .unwrap();
    let session = deps.session().await;
    tokio::time::timeout(
        Duration::from_secs(10),
        finalize_completed(&deps, &session, &mut record, None),
    )
    .await
    .unwrap()
    .unwrap();
    iii.shutdown();
    let ledger = server.await.unwrap();
    let proof = ledger[0]["extraction"][0]["terminal"]["exchange_finished"].clone();
    let calls = calls.lock().unwrap();
    let event = calls
        .iter()
        .find(|(function, _)| function == ON_TURN_COMPLETED_FN)
        .map(|(_, data)| data["terminal"].clone())
        .expect("the completion event");
    assert!(proof.is_boolean(), "the proof records a boundary: {ledger}");
    assert_eq!(proof, event, "one terminal decision for proof and event");
}

/// A redelivered step whose reply already dispatched a call (checkpoint still
/// `Dispatched`: the worker died before the result) must not regenerate: the
/// call gets `interrupted_result` and its handler is not invoked again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_step_with_a_dispatched_call_closes_it_and_does_not_regenerate() {
    let (result, calls, turn) = redeliver(
        json!({"call_hold": {"state": "dispatched", "function_id": "test::hold"}}),
        json!([hold_reply()]),
    )
    .await;
    let names: Vec<&str> = calls.iter().map(|(f, _)| f.as_str()).collect();
    assert!(
        !names
            .iter()
            .any(|f| *f == "router::chat" || f.starts_with("context::")),
        "the step regenerated: {names:?}"
    );
    assert!(!names.contains(&"test::hold"), "the handler ran again");
    let result = result.expect("the step finishes with the stored reply");
    assert_eq!(result.next_step, Some(2));
    assert!(
        calls.iter().any(|(f, data)| f == "session::append"
            && data.to_string().contains("call_hold")
            && data.to_string().contains("\"interrupted\"")),
        "the call closes with interrupted_result: {calls:?}"
    );
    assert_eq!(turn["calls"]["call_hold"]["state"], "done");
    assert_eq!(turn["turn_count"], 2, "no new generation is counted");
}

/// With no dispatched call (none checkpointed yet, or all done) the
/// redelivered step regenerates as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_step_without_a_dispatched_call_regenerates() {
    for calls in [
        json!({}),
        json!({"call_hold": {"state": "done", "function_id": "test::hold"}}),
    ] {
        let (_, observed, _) = redeliver(calls, json!([hold_reply()])).await;
        assert!(
            observed.iter().any(|(f, _)| f == "context::assemble"),
            "{observed:?}"
        );
    }
}

/// The result entry `call` logged, as `test::hold` answered it.
fn logged_result(call: &str) -> Value {
    json!({"entry_id": format!("e_t1_{call}"), "message": {
        "role": "function_result", "function_call_id": call, "function_id": "test::hold",
        "content": [{"type": "text", "text": "held"}], "details": {}, "is_error": false,
        "timestamp": 3}})
}

/// `hold_reply` calling `test::hold` once per id in `calls`.
fn hold_reply_calling(calls: &[&str]) -> Value {
    let mut reply = hold_reply();
    let call = reply["message"]["content"][0].clone();
    reply["message"]["content"] = calls
        .iter()
        .map(|id| {
            let mut call = call.clone();
            call["id"] = json!(id);
            call
        })
        .collect();
    reply
}

/// Whether the step generated, or wrote over its stored reply.
fn regenerated(calls: &[(String, Value)]) -> bool {
    calls.iter().any(|(f, data)| {
        f == "router::chat"
            || f == "context::assemble"
            || (f == "session::update-message" && data["entry_id"] == "e_t1_1_assistant")
            || (f == "session::append"
                && data["custom"]["custom_type"] == crate::turn_loop::SUPERSEDED_GENERATION)
    })
}

fn interrupted(calls: &[(String, Value)], call: &str) -> bool {
    calls.iter().any(|(f, data)| {
        f == "session::append"
            && data["entry_id"] == format!("e_t1_{call}")
            && data.to_string().contains("\"interrupted\"")
    })
}

fn enqueued_step(calls: &[(String, Value)]) -> Option<u64> {
    calls
        .iter()
        .find(|(f, _)| f == "harness::turn")
        .and_then(|(_, data)| data["step"].as_u64())
}

/// The state worker lost the writes after the step's reply was generated: the
/// record has no checkpoint, but the transcript holds the reply and the result
/// of its call. The step replays the reply, rebuilds the checkpoint from the
/// logged result, and moves on: nothing generates or runs again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_whose_call_result_is_logged_replays_its_reply_on_a_rolled_back_record() {
    let (result, calls, turn) =
        redeliver(json!({}), json!([hold_reply(), logged_result("call_hold")])).await;
    let result = result.expect("the step finishes with the stored reply");
    assert!(!regenerated(&calls), "the step regenerated: {calls:?}");
    assert!(
        !calls.iter().any(|(f, _)| f == "test::hold"),
        "the call ran again"
    );
    assert!(!interrupted(&calls, "call_hold"), "{calls:?}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{turn}");
    assert_eq!(turn["calls"]["call_hold"]["entry_id"], "e_t1_call_hold");
    assert_eq!(result.next_step, Some(2));
    assert_eq!(enqueued_step(&calls), Some(2), "{calls:?}");
    assert_eq!(
        turn["turn_count"], 3,
        "the replayed generation's lost count comes back"
    );
}

/// On a record proven stale (a logged result with no checkpoint), a call of
/// the same reply with no result may have been in flight at the kill: it is
/// closed as interrupted, never run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stale_record_closes_the_calls_without_a_result_as_interrupted() {
    let stored = json!([
        hold_reply_calling(&["call_a", "call_b"]),
        logged_result("call_a")
    ]);
    let (result, calls, turn) = redeliver(json!({}), stored).await;
    assert_eq!(result.expect("the step replays").next_step, Some(2));
    assert!(!regenerated(&calls), "{calls:?}");
    assert!(
        !calls.iter().any(|(f, _)| f == "test::hold"),
        "a call ran: {calls:?}"
    );
    assert!(!interrupted(&calls, "call_a"), "{calls:?}");
    assert!(interrupted(&calls, "call_b"), "{calls:?}");
    assert_eq!(turn["calls"]["call_a"]["entry_id"], "e_t1_call_a", "{turn}");
    assert_eq!(turn["calls"]["call_b"]["state"], "done", "{turn}");
}

/// A record whose every logged result is `Done` but with no call in flight may
/// have lost only the `Dispatched` write of the next call, which then ran: it
/// closes as interrupted, never runs twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_current_record_closes_a_call_without_a_checkpoint_as_interrupted() {
    let done = json!({"call_a": {"state": "done", "function_id": "test::hold",
        "entry_id": "e_t1_call_a"}});
    let stored = json!([
        hold_reply_calling(&["call_a", "call_b"]),
        logged_result("call_a")
    ]);
    let (result, calls, turn) = redeliver(done, stored).await;
    assert_eq!(result.expect("the step replays").next_step, Some(2));
    assert!(!regenerated(&calls), "{calls:?}");
    assert!(
        !calls.iter().any(|(f, _)| f == "test::hold"),
        "a call ran: {calls:?}"
    );
    assert!(!interrupted(&calls, "call_a"), "{calls:?}");
    assert!(interrupted(&calls, "call_b"), "{calls:?}");
    assert_eq!(turn["calls"]["call_b"]["state"], "done", "{turn}");
    assert_eq!(
        turn["turn_count"], 2,
        "a checkpoint of the reply proves its count survived"
    );
}

/// The harness alone died running `call_a`: the record is exact, so the call
/// after the one in flight never started and runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exact_record_runs_the_calls_after_the_one_in_flight() {
    let dispatched = json!({"call_a": {"state": "dispatched", "function_id": "test::hold"}});
    let stored = json!([hold_reply_calling(&["call_a", "call_b"])]);
    let (result, calls, turn) = redeliver(dispatched, stored).await;
    assert_eq!(result.expect("the step replays").next_step, Some(2));
    assert!(!regenerated(&calls), "{calls:?}");
    let runs = calls.iter().filter(|(f, _)| f == "test::hold").count();
    assert_eq!(runs, 1, "call_b runs, call_a does not: {calls:?}");
    assert!(interrupted(&calls, "call_a"), "{calls:?}");
    assert!(!interrupted(&calls, "call_b"), "{calls:?}");
    assert_eq!(turn["calls"]["call_b"]["state"], "done", "{turn}");
}

/// A replayed reply's submit_result gets no rebuilt checkpoint: the harness
/// still consumes it and the turn completes with its value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replayed_submit_result_is_consumed_without_a_checkpoint() {
    let mut reply = hold_reply_calling(&["call_a"]);
    reply["message"]["content"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "function_call", "id": "call_submit",
            "function_id": "submit_result", "arguments": {"ok": true}}));
    let stored = json!([reply, logged_result("call_a")]);
    let (result, calls, turn) = redeliver(json!({}), stored).await;
    assert_eq!(
        result.expect("the step replays").status,
        TurnStatus::Completed
    );
    assert!(!regenerated(&calls), "{calls:?}");
    assert!(!interrupted(&calls, "call_submit"), "{calls:?}");
    assert!(turn["calls"].get("call_submit").is_none(), "{turn}");
    assert_eq!(turn["result"], json!({"ok": true}), "{turn}");
}

/// A reply with only `submit_result` has no checkpoint to prove its count
/// survived: on a record still at its step, the replay counts its generation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replayed_reply_with_only_submit_result_is_counted() {
    let mut reply = hold_reply();
    reply["message"]["content"] = json!([{"type": "function_call", "id": "call_submit",
        "function_id": "submit_result", "arguments": {"ok": true}}]);
    let mut submitted = logged_result("call_submit");
    submitted["message"]["function_id"] = json!("submit_result");
    let (result, calls, turn) = redeliver(json!({}), json!([reply, submitted])).await;
    assert_eq!(
        result.expect("the step replays").status,
        TurnStatus::Completed
    );
    assert!(!regenerated(&calls), "{calls:?}");
    assert_eq!(turn["result"], json!({"ok": true}), "{turn}");
    assert_eq!(turn["turn_count"], 3, "{turn}");
}

/// At the step cap a step whose call already ran still finishes with its
/// stored reply: the turn's result is its `submit_result`, not the notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_step_cap_replays_a_stored_reply_whose_call_ran() {
    let done = json!({"call_a": {"state": "done", "function_id": "test::hold",
        "entry_id": "e_t1_call_a"}});
    let mut reply = hold_reply_calling(&["call_a"]);
    reply["message"]["content"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "function_call", "id": "call_submit",
            "function_id": "submit_result", "arguments": {"ok": true}}));
    let stored = json!([reply, logged_result("call_a")]);
    let (result, calls, turn) =
        run_on_fake_engine(done, stored, None, json!({}), |deps| async move {
            let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000)
                .await?
                .expect("the turn is stored");
            record.options.max_turns = record.turn_count;
            crate::state::put_turn(&deps.iii, &record, 2_000).await?;
            step_one(deps).await
        })
        .await;
    assert_eq!(
        result.expect("the step replays").status,
        TurnStatus::Completed
    );
    assert!(!regenerated(&calls), "{calls:?}");
    assert_eq!(turn["result"], json!({"ok": true}), "{turn}");
    assert_ne!(turn["stop_reason"], "max_turns", "{turn}");
    assert!(
        !calls
            .iter()
            .any(|(f, data)| f == "session::append" && data["entry_id"] == "e_t1_max_turns"),
        "{calls:?}"
    );
}

/// A session whose results lost their call (a step regenerated over calls that
/// ran) continues: the request never carries a result with no earlier call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_result_with_no_earlier_call_is_left_out_of_the_request() {
    let assembled = json!({"context::assemble": {
        "messages": [{"role": "user", "timestamp": 1,
            "content": [{"type": "text", "text": "hold"}]},
            logged_result("call_gone")["message"]],
        "token_count": 10, "usable": 1000, "effective_max_output_tokens": 100},
        "context::count-tokens": {"tokens": 12}});
    let (result, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        assembled,
        step_one,
    )
    .await;
    result.expect("the step generates");
    let chat = calls
        .iter()
        .find(|(f, _)| f == "router::chat")
        .map(|(_, data)| data)
        .expect("the model is asked");
    assert!(
        !chat["messages"].to_string().contains("call_gone"),
        "{chat}"
    );
}

/// The early replay path (a `Dispatched` checkpoint) on a partly rolled back
/// record: the call whose result is logged is not run again, and the call
/// after it, which may have been in flight, closes as interrupted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dispatched_replay_does_not_rerun_a_call_whose_result_is_logged() {
    let dispatched = json!({"call_a": {"state": "dispatched", "function_id": "test::hold"}});
    let stored = json!([
        hold_reply_calling(&["call_a", "call_b", "call_c"]),
        logged_result("call_b")
    ]);
    let (result, calls, turn) = redeliver(dispatched, stored).await;
    assert_eq!(result.expect("the step replays").next_step, Some(2));
    assert!(!regenerated(&calls), "{calls:?}");
    assert!(
        !calls.iter().any(|(f, _)| f == "test::hold"),
        "a call ran: {calls:?}"
    );
    assert!(interrupted(&calls, "call_a"), "{calls:?}");
    assert!(!interrupted(&calls, "call_b"), "{calls:?}");
    assert!(interrupted(&calls, "call_c"), "{calls:?}");
    assert_eq!(turn["calls"]["call_b"]["entry_id"], "e_t1_call_b", "{turn}");
}

/// A delivery ahead of the record (the write advancing to it was lost) runs
/// the record's step now; an older one is still dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_ahead_of_the_record_replays_the_records_step() {
    let stored = json!([hold_reply(), logged_result("call_hold")]);
    let (result, calls, turn) =
        run_on_fake_engine(json!({}), stored.clone(), None, json!({}), |deps| {
            step_at(deps, 2)
        })
        .await;
    let result = result.expect("the step replays");
    assert!(!result.skipped);
    assert_eq!(result.next_step, Some(2));
    assert_eq!(enqueued_step(&calls), Some(2), "{calls:?}");
    assert!(!regenerated(&calls), "{calls:?}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{turn}");

    let (result, calls, _) =
        run_on_fake_engine(json!({}), stored, None, json!({}), |deps| step_at(deps, 0)).await;
    assert!(result.expect("the step is acked").skipped);
    assert_eq!(enqueued_step(&calls), None, "{calls:?}");
}

/// A parked turn whose resolution writes were lost (the call's result is
/// logged, the record still parks on it) resumes from the logged result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rolled_back_parked_turn_resumes_from_the_logged_result() {
    let stored = json!([hold_reply(), logged_result("call_hold")]);
    let (result, calls, turn) = run_on_fake_engine(
        json!({"call_hold": held_call()}),
        stored,
        None,
        json!({}),
        |deps| async move {
            let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000)
                .await?
                .expect("the turn is stored");
            record.status = TurnStatus::AwaitingFunctions;
            crate::state::put_turn(&deps.iii, &record, 2_000).await?;
            step_at(deps, 2).await
        },
    )
    .await;
    assert_eq!(result.expect("the turn advances").next_step, Some(2));
    assert!(!regenerated(&calls), "{calls:?}");
    assert!(
        !calls.iter().any(|(f, _)| f == "test::hold"),
        "the call ran: {calls:?}"
    );
    assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{turn}");
    assert_eq!(turn["calls"]["call_hold"]["entry_id"], "e_t1_call_hold");
    assert_eq!(turn["status"], "running", "{turn}");
}

/// What a spawn and an accepted ask recorded comes back from their logged
/// results: the child ids, and the marker that ends the turn on the question.
/// So does the marker that keeps a turn going after a hook refused a task.
#[test]
fn restored_checkpoints_keep_a_spawns_child_and_an_accepted_ask() {
    let mut record: TurnRecord = serde_json::from_value(json!({
        "session_id": "s", "turn_id": "t1", "status": "running", "step": 1,
        "turn_count": 2, "depth": 0, "options": {"model": "fake", "max_turns": 16},
        "calls": {}, "created_at": 1, "updated_at": 1}))
    .unwrap();
    let result = |call: &str, function: &str, details: Value| {
        let mut entry = logged_result(call);
        entry["message"]["function_id"] = json!(function);
        entry["message"]["details"] = details;
        entry
    };
    let entries: Vec<LoadedEntry> = serde_json::from_value(json!([
        {"entry_id": "e_user", "message": {"role": "user", "timestamp": 1,
            "content": [{"type": "text", "text": "hold"}]}},
        hold_reply_calling(&["call_spawn", "call_ask", "call_todo", "call_open"]),
        result("call_spawn", crate::functions::SPAWN_ID,
            json!({"child_session_id": "c", "child_turn_id": "ct", "reused": true})),
        result("call_ask", crate::functions::ASK_ID, json!({"status": "awaiting_answer"})),
        result("call_todo", crate::todo::TODO_ID,
            json!({"ok": false, "reason": crate::todo::HOOK_REFUSED})),
    ]))
    .unwrap();
    assert!(restore_checkpoints(&mut record, &entries).is_some());
    let spawn = &record.calls["call_spawn"];
    assert_eq!(spawn.state, CallState::Done);
    assert_eq!(spawn.child_session_id.as_deref(), Some("c"));
    assert_eq!(spawn.child_turn_id.as_deref(), Some("ct"));
    assert!(spawn.child_session_reused);
    assert!(ask_accepted_this_step(&record));
    assert_eq!(record.task_refused_step, Some(record.step));
    assert_eq!(record.calls["call_open"].state, CallState::Dispatched);
    assert_eq!(record.watermark_entry_id.as_deref(), Some("e_user"));
}

/// A redelivered text-only step regenerates over its billed reply, and keeps
/// that generation's usage first: metrics then count both generations, as
/// the running session cost does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_text_only_step_keeps_the_billed_generation_it_regenerates_over() {
    let (_, calls, _) = redeliver(json!({}), json!([text_reply(0.25)])).await;
    let appends: Vec<&Value> = calls
        .iter()
        .filter(|(f, _)| f == "session::append")
        .map(|(_, data)| data)
        .collect();
    let kept = appends
        .iter()
        .position(|data| data["custom"]["custom_type"] == crate::turn_loop::SUPERSEDED_GENERATION)
        .unwrap_or_else(|| panic!("the billed generation is not kept: {appends:?}"));
    let placeholder = appends
        .iter()
        .position(|data| data["entry_id"] == "e_t1_1_assistant")
        .expect("the step regenerates");
    assert!(kept < placeholder, "kept after the reply was overwritten");
    let data = &appends[kept]["custom"]["data"];
    assert_eq!(data["usage"]["cost_usd"], 0.25);

    // The regenerated reply overwrites the stored one; metrics read both.
    let entries: Vec<crate::clients::LoadedEntry> = serde_json::from_value(json!([
        {"entry_id": appends[kept]["entry_id"], "custom": {
            "custom_type": crate::turn_loop::SUPERSEDED_GENERATION, "data": data}},
        text_reply(0.5)
    ]))
    .unwrap();
    let totals = crate::functions::metrics::fold_totals(entries);
    assert_eq!(totals.cost_usd, Some(0.75), "the running cost billed both");
    assert_eq!(totals.turns, 1);
}

/// A third delivery whose second generation billed exactly what the first
/// did is still kept: the kept entry is named by the reply's revision, which
/// every generation's writes move, and the reply's usage is cleared once kept
/// (a delivery that dies before the clear keeps it again under the same id).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generation_billing_what_the_one_before_did_is_still_kept() {
    let first = json!({"usage": {"input": 10, "output": 2, "cost_usd": 0.25},
        "model": "fake", "provider": "fake", "timestamp": 2});
    let (_, calls, _) = redeliver(
        json!({}),
        json!([
            {"entry_id": "e_t1_1_superseded_3", "custom": {
                "custom_type": crate::turn_loop::SUPERSEDED_GENERATION, "data": first}},
            text_reply(0.25)
        ]),
    )
    .await;
    let writes: Vec<(&str, &Value)> = calls
        .iter()
        .filter(|(f, _)| f == "session::append" || f == "session::update-message")
        .map(|(f, data)| (f.as_str(), data))
        .collect();
    let kept = writes
        .iter()
        .position(|(_, data)| data["entry_id"] == "e_t1_1_superseded_7")
        .unwrap_or_else(|| panic!("not kept under the reply's revision: {writes:?}"));
    assert_eq!(writes[kept].1["custom"]["data"], first);
    let cleared = writes
        .iter()
        .position(|(f, data)| {
            *f == "session::update-message"
                && data["entry_id"] == "e_t1_1_assistant"
                && data["usage"] == json!({})
        })
        .unwrap_or_else(|| panic!("the kept usage stays on the reply: {writes:?}"));
    assert!(kept < cleared, "cleared before it was kept");
}

/// The reply's final write stamps the message with the time it finished; the
/// placeholder's append time would otherwise end the turn at its step's
/// start. No other write to the reply touches the time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_final_write_stamps_the_reply_time() {
    let before = AgentMessage::now_ms();
    let (result, calls, _) = generate(text_reply(0.25)["message"].clone()).await;
    result.expect("the step ends");
    let updates: Vec<&Value> = calls
        .iter()
        .filter(|(f, data)| {
            f == "session::update-message" && data["entry_id"] == "e_t1_1_assistant"
        })
        .map(|(_, data)| data)
        .collect();
    let (last, earlier) = updates.split_last().expect("the reply is written");
    assert!(
        last["timestamp"].as_i64().is_some_and(|t| t >= before),
        "{last}"
    );
    assert!(
        earlier.iter().all(|u| u.get("timestamp").is_none()),
        "{updates:?}"
    );
}

/// A turn that names only a model appends its reply with an empty provider
/// (the router picks one): the final write records the provider that served
/// it, so metrics and usage telemetry can name it. Streaming writes do not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_final_write_records_the_provider_the_router_chose() {
    let (result, calls, _) = generate(text_reply(0.25)["message"].clone()).await;
    result.expect("the step ends");
    let updates: Vec<&Value> = calls
        .iter()
        .filter(|(f, data)| {
            f == "session::update-message" && data["entry_id"] == "e_t1_1_assistant"
        })
        .map(|(_, data)| data)
        .collect();
    let (last, earlier) = updates.split_last().expect("the reply is written");
    assert_eq!(last["provider"], "fake", "{last}");
    assert!(
        earlier.iter().all(|u| u.get("provider").is_none()),
        "{updates:?}"
    );
}

/// The write that ends the reply: no other one stamps its time.
fn ends_the_reply(function: &str, data: &Value) -> bool {
    function == "session::update-message" && !data["timestamp"].is_null()
}

/// The session store is away when the answer is finished: the same answer is
/// written again until it is there, and the model is asked once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_reply_is_kept_while_the_session_store_is_away() {
    static AWAY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2);
    fn refuse(function: &str, data: &Value) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        ends_the_reply(function, data)
            && AWAY
                .fetch_update(SeqCst, SeqCst, |left| left.checked_sub(1))
                .is_ok()
    }
    let (result, calls, _) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({}),
        refuse,
        |_, _| false,
        json!({"code": "function_not_found", "message": "Function not found"}),
        None,
        step_one,
    )
    .await;
    let result = result.expect("the step ends with its answer");
    assert_eq!(result.status, TurnStatus::Completed);
    let writes: Vec<&Value> = calls
        .iter()
        .filter(|(f, data)| ends_the_reply(f, data))
        .map(|(_, data)| data)
        .collect();
    assert_eq!(writes.len(), 3, "{writes:?}");
    assert!(writes.iter().all(|write| *write == writes[0]), "{writes:?}");
    let asked = calls.iter().filter(|(f, _)| f == "router::chat").count();
    assert_eq!(asked, 1, "the model answered again");
}

/// An answer about the write itself is not asked for twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_the_session_store_refuses_is_written_once() {
    let (result, calls, _) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.25)["message"].clone()),
        json!({}),
        ends_the_reply,
        |_, _| false,
        json!({"code": "invocation_failed",
            "message": "handler error: session/entry_not_found: entry e_t1_1_assistant"}),
        None,
        step_one,
    )
    .await;
    let error = result.expect_err("the step fails").to_string();
    assert!(error.contains("session/entry_not_found"), "{error}");
    let writes = calls.iter().filter(|(f, data)| ends_the_reply(f, data));
    assert_eq!(writes.count(), 1);
}

/// A step redelivered after its reply's final write regenerates into the
/// same entry (the append is idempotent): the clear marks it streaming
/// again, so the old stop reason never passes for the new generation's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_regeneration_over_a_finished_reply_marks_it_streaming_again() {
    let (_, calls, _) = redeliver(json!({}), json!([text_reply(0.25)])).await;
    let clear = calls
        .iter()
        .find(|(f, data)| f == "session::update-message" && data["entry_id"] == "e_t1_1_assistant")
        .map(|(_, data)| data)
        .expect("the finished reply is cleared");
    assert_eq!(clear["content"], json!([]), "{clear:?}");
    assert_eq!(clear["streaming"], true, "{clear:?}");
}

/// The reply's writes that carry content, split into the streamed revisions
/// and the final write.
/// The fake engine's active path: the base user message, then `stored`.
fn base_path(stored: &Value) -> Vec<Value> {
    let mut path = vec![json!({"entry_id": "e_user", "message": {
        "role": "user", "timestamp": 1,
        "content": [{"type": "text", "text": "hold"}]}})];
    path.extend(stored.as_array().unwrap().iter().cloned());
    path
}

/// `session::messages` over `path` as a session-manager serving `start_at`:
/// `roles`, `include_custom`, `custom_types`, `limit`, `cursor` and
/// `after_entry_id` too. As there, a cursor wins over a watermark, and
/// `start_at` places only a first page that has neither.
fn serve_path(path: &[Value], data: &Value) -> Value {
    let roles = data["roles"].as_array();
    let types = data["custom_types"].as_array();
    let filtered: Vec<(usize, &Value)> = path
        .iter()
        .enumerate()
        .filter(|(_, e)| match e.get("custom") {
            None => roles.is_none_or(|r| r.contains(&e["message"]["role"])),
            Some(c) => {
                roles.is_none()
                    && data["include_custom"] == true
                    && types.is_none_or(|t| t.contains(&c["custom_type"]))
            }
        })
        .collect();
    let of_type = |e: &Value, t: &Value| e["custom"]["custom_type"] == *t;
    let offset = data
        .get("start_at")
        .filter(|s| s.is_object() && data["cursor"].is_null() && data["after_entry_id"].is_null())
        .map(|s| {
            if let Some(t) = s.get("latest_custom_type") {
                path.iter().rposition(|e| of_type(e, t)).unwrap_or(0)
            } else if let Some(t) = s.get("first_custom_type") {
                path.iter().position(|e| of_type(e, t)).unwrap_or(0)
            } else {
                path.iter()
                    .position(|e| e["entry_id"] == s["entry_id"])
                    .unwrap_or(0)
            }
        });
    // Just after `id` among the entries the filters keep; a test that asks
    // past an entry the path lacks fails here.
    let after = |id: &Value| {
        filtered
            .iter()
            .position(|(_, e)| e["entry_id"] == *id)
            .unwrap()
            + 1
    };
    let start = match data["cursor"].as_str() {
        Some(cursor) => after(&json!(cursor)),
        None if !data["after_entry_id"].is_null() => after(&data["after_entry_id"]),
        None => offset.map_or(0, |o| filtered.partition_point(|(i, _)| *i < o)),
    };
    let end = (start + data["limit"].as_u64().unwrap_or(50) as usize).min(filtered.len());
    let page: Vec<Value> = filtered[start..end]
        .iter()
        .map(|(_, e)| (*e).clone())
        .collect();
    let mut response = json!({ "messages": page });
    if end < filtered.len() {
        response["next_cursor"] = page.last().unwrap()["entry_id"].clone();
    }
    if let Some(offset) = offset {
        response["start_offset"] = json!(offset);
    }
    response
}

fn reply_writes(calls: &[(String, Value)]) -> (Vec<&Value>, &Value) {
    let mut writes: Vec<&Value> = calls
        .iter()
        .filter(|(f, data)| {
            f == "session::update-message"
                && data["entry_id"] == "e_t1_1_assistant"
                && data["content"] != json!([])
        })
        .map(|(_, data)| data)
        .collect();
    let last = writes.pop().expect("the reply is written");
    assert!(last.get("streaming").is_none(), "the final write: {last}");
    assert!(writes.iter().all(|w| w["streaming"] == true), "{writes:?}");
    (writes, last)
}

/// `hold_reply` with `content`.
fn reply_with(content: Value) -> Value {
    let mut reply = hold_reply()["message"].clone();
    reply["content"] = content;
    reply
}

/// A call to `test::hold` made under the target's own name.
fn direct_hold(id: &str, arguments: Value) -> Value {
    json!({"type": "function_call", "id": id, "function_id": "test::hold",
        "arguments": arguments})
}

fn thinking(text: &str) -> Value {
    json!({"type": "thinking", "text": text, "signature": format!("sig-{text}")})
}

/// A call the model made under its target's own name runs as an
/// `agent_call` and is recorded as one in the final write, under the model's
/// call id, so readers show its description; the target gets the payload
/// object. Streamed revisions keep what the model emitted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_direct_call_is_recorded_as_the_agent_call_it_ran_as() {
    let written = direct_hold(
        "call_hold",
        json!({"description": "Hold for a moment", "payload": "{\"n\":1}"}),
    );
    let (result, calls, _) = generate(reply_with(json!([written.clone()]))).await;
    assert_eq!(result.expect("the step advances").next_step, Some(2));
    let (streamed, last) = reply_writes(&calls);
    assert!(!streamed.is_empty(), "the done frame streams the reply");
    for write in streamed {
        assert_eq!(write["content"], json!([written.clone()]), "{write}");
    }
    assert_eq!(
        last["content"],
        json!([{"type": "function_call", "id": "call_hold", "function_id": "agent_call",
            "arguments": {"function": "test::hold", "description": "Hold for a moment",
                "payload": {"n": 1}}}])
    );
    let (_, sent) = calls
        .iter()
        .find(|(f, _)| f == "test::hold")
        .expect("the target runs");
    assert_eq!(sent["n"], 1, "{sent}");
    assert!(sent.get("payload").is_none() && sent.get("description").is_none());
}

/// Whether a call may be recorded depends on what follows it: with thinking
/// interleaved, a call a later thinking block follows keeps its form. Only
/// the final write records calls, so no streamed revision flips a call to
/// the wrapper form and back (nor the `{}` placeholder of a call just
/// started), and the final form is the one the whole reply allows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_streamed_revision_never_records_a_direct_call() {
    let a = direct_hold(
        "call_a",
        json!({"description": "First", "payload": {"n": 1}}),
    );
    let b = direct_hold(
        "call_b",
        json!({"description": "Second", "payload": {"n": 2}}),
    );
    let started = direct_hold("call_a", json!({}));
    let frame = |kind: &str, content: Value| json!({"type": kind, "partial": reply_with(content)});
    let frames = json!([
        frame("thinking_end", json!([thinking("one")])),
        frame("functioncall_start", json!([thinking("one"), started])),
        frame("functioncall_end", json!([thinking("one"), a.clone()])),
        frame(
            "thinking_end",
            json!([thinking("one"), a.clone(), thinking("two")])
        ),
        frame(
            "functioncall_end",
            json!([thinking("one"), a.clone(), thinking("two"), b.clone()])
        ),
    ]);
    let reply = reply_with(json!([thinking("one"), a.clone(), thinking("two"), b]));
    let (result, calls, _) = generate_observed(reply, json!({ "stream_frames": frames })).await;
    assert_eq!(result.expect("the step advances").next_step, Some(2));
    let (streamed, last) = reply_writes(&calls);
    assert!(streamed.len() >= 5, "every frame is written: {streamed:?}");
    for write in streamed {
        let content = write["content"].as_array().unwrap();
        assert!(
            content
                .iter()
                .all(|block| block["function_id"] != "agent_call"),
            "{write}"
        );
    }
    assert_eq!(
        last["content"],
        json!([thinking("one"), a, thinking("two"),
            {"type": "function_call", "id": "call_b", "function_id": "agent_call",
                "arguments": {"function": "test::hold", "description": "Second",
                    "payload": {"n": 2}}}])
    );
}

/// Prevents: words a hook hides seen while they are streamed, or lost to the
/// model afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_decides_what_is_shown_of_a_reply() {
    const SHOWN: &str = "harness::hook::on-pre-message-shown";
    let said = |text: &str| json!([{"type": "text", "text": text}]);
    for (answer, shown) in [
        (json!({"mutations": {"text": "It is ***."}}), "It is ***."),
        (
            json!({"decision": "deny", "reason": "a secret"}),
            "[A hook kept this reply back: a secret]",
        ),
        // Meant to change it, and says so in no way that can be read.
        (
            json!({"mutations": {"text": 123}}),
            "[A hook kept this reply back: `mutations.text` must be a string]",
        ),
        (json!({"decision": "continue"}), "It is 42."),
    ] {
        let mut reply = text_reply(0.1)["message"].clone();
        reply["content"] = said("It is 42.");
        let mut partial = reply.clone();
        partial["content"] = said("It is 4");
        let frame = json!({"type": "text_delta", "partial": partial});
        let mut hooks = json!({ "stream_frames": [frame] });
        hooks[SHOWN] = answer;
        let (result, calls, _) = generate_observed(reply, hooks).await;
        assert_eq!(result.unwrap().status, TurnStatus::Completed);

        let asked = calls.iter().find(|(function, _)| function == SHOWN);
        let message = &asked.expect("the hook is asked").1["message"];
        let input = json!({"entry_id": "e_t1_1_assistant", "text": "It is 42."});
        assert_eq!(message, &input);
        let (streamed, last) = reply_writes(&calls);
        assert!(streamed.is_empty(), "before the hook: {streamed:?}");
        let streams = calls.iter().any(|(function, data)| {
            function == "session::update-message" && data["streaming"] == true
        });
        assert!(streams, "the reply was streamed");
        assert_eq!(last["content"], said(shown));
        let written = calls
            .iter()
            .find(|(_, data)| data["custom"]["custom_type"] == crate::shown_reply::WRITTEN_ROW);
        let written = written.map(|(_, data)| &data["custom"]["data"]);
        let changed = shown != "It is 42.";
        let content = written.map(|row| &row["content"]);
        assert_eq!(content, changed.then_some(&said("It is 42.")), "{shown}");
        // The reply is stored with the time its row names.
        let time = written.map(|row| &row["finished_at"]);
        assert_eq!(time, changed.then_some(&last["timestamp"]), "{shown}");
    }
}

/// The hooks of a reply run out of their time together: `on_error` decides.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_whose_hook_ran_out_of_time_follows_on_error() {
    let hook = "harness::hook::on-pre-message-shown";
    for (on_error, kept_back) in [("fail_closed", true), ("fail_open", false)] {
        let mut reply = text_reply(0.1)["message"].clone();
        reply["content"] = json!([{"type": "text", "text": "It is 42."}]);
        let hooks = json!({ hook: {"silent": true, "args": {"on_error": on_error}} });
        let (result, calls, _) = run_on_fake_engine(
            json!({}),
            json!([]),
            Some(reply),
            hooks,
            |mut deps| async move {
                // Sooner than the observer's own `timeout_ms`.
                deps.hooks.chain_timeout = std::time::Duration::from_millis(200);
                step_one(deps).await
            },
        )
        .await;
        result.unwrap();
        let shown = reply_writes(&calls).1["content"][0]["text"].clone();
        let shown = shown.as_str().unwrap();
        assert_eq!(shown != "It is 42.", kept_back, "{on_error}: {shown}");
    }
}

/// Prevents: the model losing its own words for good because they could not be
/// kept beside what is shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_reply_is_not_stored_without_what_the_model_wrote() {
    let (result, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        Some(text_reply(0.1)["message"].clone()),
        json!({"harness::hook::on-pre-message-shown": {"mutations": {"text": "***"}}}),
        |function, data| {
            function == "session::append"
                && data["custom"]["custom_type"] == crate::shown_reply::WRITTEN_ROW
        },
        step_one,
    )
    .await;
    assert!(result.is_err(), "as when the reply itself can't be stored");
    let tries = calls
        .iter()
        .filter(|(_, data)| data["custom"]["custom_type"] == crate::shown_reply::WRITTEN_ROW);
    assert_eq!(tries.count(), 4);
    let stored = calls.iter().any(|(function, data)| {
        function == "session::update-message" && data["content"].to_string().contains("***")
    });
    assert!(!stored, "{calls:?}");
}

/// Prevents: a turn's first hook asked again about a message whose answer a
/// hook hid.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hidden_reply_still_answers_its_message() {
    let user = |id: &str, text: &str| {
        json!({"entry_id": id, "message": {"role": "user", "timestamp": 1,
            "content": [{"type": "text", "text": text}]}})
    };
    let mut hidden = text_reply(0.1);
    hidden["entry_id"] = json!("e_t0_1_assistant");
    hidden["message"]["content"] = json!([]);
    let row = json!({"entry_id": "e_t0_1_assistant_w", "custom": {
        "custom_type": crate::shown_reply::WRITTEN_ROW, "data": {"entry_id": "e_t0_1_assistant",
            "finished_at": 2, "content": [{"type": "text", "text": "It is 42."}]}}});
    let hook = "harness::hook::on-pre-turn";
    let (asked, calls, _) = run_on_fake_engine(
        json!({}),
        json!([
            user("e_1", "token?"),
            hidden,
            row,
            user("e_2", "And doubled?")
        ]),
        None,
        json!({ hook: {"decision": "continue"} }),
        |deps| async move {
            let stored = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await;
            let record = stored.unwrap().unwrap();
            let session = deps.session().await;
            super::pre_turn(&deps, &session, &record, 0).await
        },
    )
    .await;
    asked.unwrap().unwrap();
    let (_, input) = calls.iter().find(|(f, _)| f == hook).expect("asked");
    let prompt: Vec<&Value> = input["prompt"].as_array().unwrap().iter().collect();
    assert_eq!(prompt.len(), 1, "{prompt:?}");
    assert_eq!(prompt[0]["entry_id"], "e_2");
}

/// Prevents: the model taking the changed text for its own words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_model_goes_on_from_what_it_wrote() {
    let said = |text: &str| json!([{"type": "text", "text": text}]);
    let mut shown = text_reply(0.1);
    shown["entry_id"] = json!("e_before");
    shown["message"]["content"] = said("It is ***.");
    let row = json!({"entry_id": "e_before_w", "custom": {
        "custom_type": crate::shown_reply::WRITTEN_ROW, "data": {"entry_id": "e_before",
            "finished_at": 2, "content": said("It is 42.")}}});
    let next = json!({"entry_id": "e_next", "message": {"role": "user", "timestamp": 3,
        "content": said("And doubled?")}});
    let reply = text_reply(0.1)["message"].clone();
    let stored = json!([shown, row, next]);
    let (result, calls, _) =
        run_on_fake_engine(json!({}), stored, Some(reply), json!({}), step_one).await;
    result.unwrap();
    let asked = calls.iter().find(|(f, _)| f == "context::assemble");
    let messages = asked.expect("a context").1["messages"].to_string();
    assert!(messages.contains("It is 42."), "{messages}");
    assert!(!messages.contains("***"), "{messages}");
}

/// A direct call the turn loop refuses keeps what the model wrote: the
/// refusal quotes that text, and nothing ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_direct_call_is_recorded_as_the_model_wrote_it() {
    let written = direct_hold(
        "call_hold",
        json!({"description": "Hold", "payload": "{\"n\":1}},\"m\":2}"}),
    );
    let (result, calls, _) = generate(reply_with(json!([written.clone()]))).await;
    assert_eq!(result.expect("the step advances").next_step, Some(2));
    let (_, last) = reply_writes(&calls);
    assert_eq!(last["content"], json!([written]));
    assert!(!calls.iter().any(|(f, _)| f == "test::hold"));
}

fn hold_reply() -> Value {
    json!({"entry_id": "e_t1_1_assistant", "message": {
        "role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
        "content": [{"type": "function_call", "id": "call_hold",
            "function_id": "agent_trigger",
            "arguments": {"function": "test::hold", "payload": {}}}]}})
}

fn text_reply(cost: f64) -> Value {
    json!({"entry_id": "e_t1_1_assistant", "message": {
        "role": "assistant", "stop_reason": "end",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": cost},
        "content": [{"type": "text", "text": "done"}]}})
}

/// `waiting for <model>` used to stay up with no model request in flight:
/// through the tools, the enqueue retries and the wait in the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_running_its_calls_stops_claiming_to_wait_for_the_model() {
    let (result, calls, _) = generate(hold_reply()["message"].clone()).await;
    assert_eq!(result.expect("the step advances").next_step, Some(2));
    assert_eq!(
        phases(&calls),
        [
            "preparing context",
            "waiting for fake",
            "running tools",
            "test::hold",
            "queueing next step",
            "harness::turn"
        ]
    );
}

/// A send can narrow a running side chat while its model request is in flight.
/// The generated call must see that durable ceiling, and finalization must not
/// overwrite it with the wider policy that generated the reply.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_narrowed_during_generation_applies_before_dispatch() {
    let (result, calls, turn) = generate_observed(
        hold_reply()["message"].clone(),
        json!({"narrow_during_generate": true}),
    )
    .await;

    assert_eq!(result.expect("the denied call advances").next_step, Some(2));
    assert!(!calls.iter().any(|(function, _)| function == "test::hold"));
    assert_eq!(
        turn["options"]["functions"],
        json!({"allow": ["session::get"], "deny": [], "expose": "agent_call"})
    );
    assert_eq!(turn["functions_acknowledged"], json!([999]));
}

/// A stop and a message after it can reach the record while its model request
/// is in flight: the turn ends for the one, and the next answers the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_after_a_stop_during_generation_gets_its_own_turn() {
    for (written_at, continues) in [(6, true), (4, false)] {
        let stopped = json!({"abort": true, "stopped_at": 5, "written_at": written_at});
        let (result, calls, _) = generate_observed(
            text_reply(0.25)["message"].clone(),
            json!({ "during_generate": stopped }),
        )
        .await;
        assert_eq!(result.unwrap().status, TurnStatus::Cancelled);
        let next = calls
            .iter()
            .any(|(function, _)| function == "harness::turn");
        assert_eq!(next, continues);
    }
}

/// So can a send with a key: the turn's own writes keep it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_that_joins_during_generation_stays_known() {
    let send = json!({"session_id": "s", "turn_id": "t1", "entry_id": "e_idem_k", "ts": 1});
    let (result, _, turn) = generate_observed(
        text_reply(0.25)["message"].clone(),
        json!({ "during_generate": { "sends": [send] } }),
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert_eq!(turn["sends"][0]["entry_id"], "e_idem_k");
}

/// A live phase written after the terminal projection would leave a finished
/// session `working`: nothing writes its status again until the next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_ending_the_turn_writes_no_live_phase_after_its_projection() {
    let (result, calls, _) = generate(text_reply(0.25)["message"].clone()).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert_eq!(
        phases(&calls),
        ["preparing context", "waiting for fake", "done"]
    );

    let mut reply = hold_reply()["message"].clone();
    reply["content"].as_array_mut().unwrap().push(json!({
        "type": "function_call", "id": "call_submit",
        "function_id": "submit_result", "arguments": {"ok": true}}));
    let (result, calls, _) = generate(reply).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert_eq!(
        phases(&calls),
        [
            "preparing context",
            "waiting for fake",
            "running tools",
            "test::hold",
            "done"
        ]
    );
}

/// A `shell::fs::read` result is a stream handle: the turn records it with its
/// `access_key` withheld, in its place a note naming the call that reads text
/// (MOT-5827).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_handle_result_is_recorded_with_its_access_key_withheld() {
    let mut reply = hold_reply()["message"].clone();
    reply["content"][0]["arguments"] =
        json!({"function": "shell::fs::read", "payload": {"path": "MARKER.txt"}});
    let read = json!({"content": {"channel_id": "c", "access_key": "secret-key",
        "direction": "read"}, "size": 16});
    let (result, calls, _) = generate_observed(reply, json!({"shell::fs::read": read})).await;
    assert_eq!(result.expect("the step advances").next_step, Some(2));
    assert!(
        calls.iter().any(|(f, _)| f == "shell::fs::read"),
        "dispatched"
    );
    let recorded = calls
        .iter()
        .find(|(f, d)| f == "session::append" && d.to_string().contains("function_result"))
        .map(|(_, d)| d.to_string())
        .expect("the result is appended");
    assert!(!recorded.contains("secret-key"), "{recorded}");
    assert!(recorded.contains("coder::read-file"), "{recorded}");
}

/// Recall provenance is read only when the step calls Memory's pre_generate
/// hook: a stack without Memory reads no ledger, neither per step nor when the
/// turn ends, even with another pre_generate observer called every step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_step_calling_memory_reads_the_recall_ledger() {
    let ledger_reads = |calls: &[(String, Value)]| {
        calls
            .iter()
            .filter(|(f, data)| {
                f.ends_with("state::get") && data["scope"] == crate::hooks::recall::SCOPE
            })
            .count()
    };
    let finished = || text_reply(0.25)["message"].clone();
    let (result, calls, _) = generate(finished()).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert_eq!(ledger_reads(&calls), 0, "{calls:?}");

    let gate = json!({"harness::hook::on-pre-generate": {"decision": "continue"}});
    let (result, calls, turn) = generate_observed(finished(), gate).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert!(phases(&calls).contains(&"harness::hook::on-pre-generate"));
    assert_eq!(ledger_reads(&calls), 0, "{calls:?}");
    assert!(turn.get("recall_sent").is_none(), "{turn}");

    let memory = json!({"harness::hook::on-pre-generate":
        {"decision": "continue", "target": "memory::hook::pre-generate"}});
    let (result, calls, turn) = generate_observed(hold_reply()["message"].clone(), memory).await;
    assert_eq!(result.unwrap().next_step, Some(2));
    assert_eq!(ledger_reads(&calls), 1, "Memory gets the source");
    // Stored: the turn's end records its boundary even once Memory left.
    assert_eq!(turn["recall_sent"], true, "{turn}");
}

/// A compaction that summarized the `harness::todo` call away tells an open
/// list back once; the state read happens only when the window lacks it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compacted_window_with_an_open_list_gets_it_back_once() {
    const NOTE: &str = "NOTE: your execution list from harness::todo";
    let list_reads = |calls: &[(String, Value)]| {
        calls
            .iter()
            .filter(|(f, data)| f == "harness::state::get" && data["scope"] == "harness_todo")
            .count()
    };
    let todo_notices = |calls: &[(String, Value)]| {
        calls
            .iter()
            .filter(|(f, data)| {
                f == "session::append"
                    && data["custom"]["custom_type"] == crate::window::MODEL_NOTICE
                    && data["custom"]["data"]["kind"] == "todo"
            })
            .count()
    };
    let compacted = json!([
        {"entry_id": "e_t0_1_assistant", "message": {"role": "assistant",
            "stop_reason": "function_call", "model": "fake", "provider": "fake", "timestamp": 2,
            "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
            "content": [{"type": "function_call", "id": "call_todo",
                "function_id": "harness::todo", "arguments": {"items": []}}]}},
        {"entry_id": "e_t0_call_todo", "message": {"role": "function_result",
            "function_call_id": "call_todo", "function_id": "harness::todo",
            "content": [{"type": "text", "text": "ok"}], "details": null,
            "is_error": false, "timestamp": 3}},
        {"entry_id": "e_t0_2_compaction", "custom": {"custom_type": "compaction",
            "data": {"summary": "S", "tail_start_entry_id": null}}},
        {"entry_id": "e_u2", "message": {"role": "user", "timestamp": 4,
            "content": [{"type": "text", "text": "u2"}]}}
    ]);
    // A notice changes the request, so the step re-counts it.
    let stored_list = |status: &str| {
        json!({"harness_todo": {"items": [{"label": "A", "status": status}], "updated_at_ms": 1},
            "context::count-tokens": {"tokens": 12}})
    };
    let open = stored_list("in_progress");
    let run = |stored: Value, hooks: Value| {
        run_on_fake_engine(
            json!({}),
            stored,
            Some(text_reply(0.25)["message"].clone()),
            hooks,
            step_one,
        )
    };

    // (a) Nothing stored: never compacted, no read.
    let (result, calls, _) = run(json!([]), open.clone()).await;
    result.unwrap();
    assert_eq!(list_reads(&calls), 0, "{calls:?}");
    assert_eq!(todo_notices(&calls), 0, "{calls:?}");

    // (b) Compacted with an open list: one read, one notice, sent last.
    let (result, calls, _) = run(compacted.clone(), open.clone()).await;
    result.unwrap();
    assert_eq!(list_reads(&calls), 1, "{calls:?}");
    assert_eq!(todo_notices(&calls), 1, "{calls:?}");
    let chat = calls
        .iter()
        .find(|(f, _)| f == "router::chat")
        .map(|(_, data)| data)
        .expect("the model is asked");
    let last = chat["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["role"], "user", "{last}");
    let text = last["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with(NOTE), "{text}");

    // (c) The notice is still in the window: no read, no second notice.
    let mut told = compacted.clone();
    told.as_array_mut().unwrap().push(json!(
        {"entry_id": "e_t0_2_notice_0", "custom": {"custom_type": "model_notice",
            "data": {"kind": "todo", "text": format!("{NOTE}, kept across the compaction.")}}}
    ));
    let (result, calls, _) = run(told, open.clone()).await;
    result.unwrap();
    assert_eq!(list_reads(&calls), 0, "{calls:?}");
    assert_eq!(todo_notices(&calls), 0, "{calls:?}");

    // (d) Every item completed: one read, no notice.
    let (result, calls, _) = run(compacted.clone(), stored_list("completed")).await;
    result.unwrap();
    assert_eq!(list_reads(&calls), 1, "{calls:?}");
    assert_eq!(todo_notices(&calls), 0, "{calls:?}");

    // A session-manager serving `start_at`: the step reads from the record,
    // which leaves the todo result out; the log is checked once the open
    // list would be told back.
    let result_lookups = |calls: &[(String, Value)]| {
        calls
            .iter()
            .filter(|(f, data)| {
                f == "session::messages" && data["roles"] == json!(["function_result"])
            })
            .count()
    };
    let mut serving = open.clone();
    serving["serves_start_at"] = json!(true);
    // (e) The result before the record: the same read and notice.
    let (result, calls, _) = run(compacted.clone(), serving.clone()).await;
    // Nothing follows the watermark, so the step completes the turn.
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert!(
        calls.iter().any(|(f, data)| f == "session::messages"
            && data["start_at"]["latest_custom_type"] == "compaction"),
        "{calls:?}"
    );
    assert_eq!(result_lookups(&calls), 1, "{calls:?}");
    // On the path the step read, not whatever branch is active by now.
    assert!(
        calls.iter().any(|(f, data)| f == "session::messages"
            && data["roles"] == json!(["function_result"])
            && data["from_entry_id"] == "e_u2"),
        "{calls:?}"
    );
    assert_eq!(list_reads(&calls), 1, "{calls:?}");
    assert_eq!(todo_notices(&calls), 1, "{calls:?}");
    // (f) No todo result on the path at all: no notice, as on the whole path.
    let mut no_result = compacted.as_array().unwrap().clone();
    no_result.remove(1);
    let (result, calls, _) = run(json!(no_result), serving).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert_eq!(result_lookups(&calls), 1, "{calls:?}");
    assert_eq!(todo_notices(&calls), 0, "{calls:?}");
}

/// A stop mid-generation still runs the post_generate hooks: writing the next
/// phase over its `stopping` ack would show the stop as not taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_generation_keeps_its_stopping_ack() {
    let mut reply = text_reply(0.25)["message"].clone();
    reply["stop_reason"] = json!("aborted");
    let (result, calls, _) = generate(reply).await;
    assert_eq!(result.unwrap().status, TurnStatus::Cancelled);
    assert_eq!(
        phases(&calls),
        ["preparing context", "waiting for fake", "stopped"]
    );
}

/// A held call runs nothing until someone decides, possibly hours later:
/// `running tools` pulsed a sub-agent chip that was waiting on a person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_parked_on_a_held_call_stops_claiming_to_run_tools() {
    let (result, calls, turn) = generate_observed(
        hold_reply()["message"].clone(),
        json!({"harness::hook::on-pre-call": {"decision": "hold", "held_by": "test::gate"}}),
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::AwaitingFunctions);
    assert_eq!(turn["calls"]["call_hold"]["state"], "pending");
    assert_eq!(
        phases(&calls),
        [
            "preparing context",
            "waiting for fake",
            "running tools",
            "harness::hook::on-pre-call",
            "waiting for pending calls"
        ]
    );
}

/// Nobody is asked about a call that would be refused after their yes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_queues_what_is_refused_is_held_by_no_hook() {
    const HOOK: &str = "harness::hook::on-pre-call";
    for (function, waits) in [("shop::refund", false), ("shop::ship", true)] {
        let mut reply = hold_reply()["message"].clone();
        reply["content"][0]["arguments"] = json!({"function": "queue::enqueue",
            "payload": {"queue": "later", "function_id": function, "data": {}}});
        let hooks = json!({HOOK: {"decision": "hold", "held_by": "test::gate"},
            "approval::evaluate": {"verdict": "needs_approval"},
            "turn_functions": {"allow": ["*"], "deny": ["shop::refund"]}});
        let (result, calls, _) = generate_observed(reply, hooks).await;
        let parked = result.unwrap().status == TurnStatus::AwaitingFunctions;
        let asked = calls.iter().any(|(called, _)| called == HOOK);
        assert_eq!((asked, parked), (waits, waits), "{function}: {calls:?}");
    }
}

/// A conversation's limits judge what the hooks let through: what a hook
/// denies or holds is its own to answer for, and a yes on approval-gate's card
/// is not asked for twice. What waits for their own card runs by its answer
/// alone, and not because another worker releases the call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversations_limits_come_after_the_hooks() {
    let gate = crate::hooks::APPROVAL_GATE_ID;
    let limits = json!({"allow": [], "ask": ["test::*"], "deny": []});
    for (hook, held_by) in [
        (
            json!({"decision": "continue"}),
            json!(crate::limits::HOLDER),
        ),
        (json!({"decision": "hold", "target": gate}), json!(gate)),
        (json!({"decision": "deny", "reason": "no"}), Value::Null),
    ] {
        let hooks = json!({"harness::hook::on-pre-call": hook, "turn_functions": limits});
        let (result, calls, turn) = generate_observed(hold_reply()["message"].clone(), hooks).await;
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(turn["calls"]["call_hold"]["held_by"], held_by, "{hook}");
        assert!(!calls.iter().any(|(f, _)| f == "test::hold"), "{hook}");
        // The gate may leave the asking to what comes after it.
        let mut asked = calls.iter();
        let (_, input) = asked
            .find(|(f, _)| f == "harness::hook::on-pre-call")
            .unwrap();
        assert_eq!(input["limited"], true, "{input}");
    }
    let hooks = json!({"harness::hook::on-pre-call": {"decision": "continue"},
        "turn_functions": limits});
    for (holder, runs) in [
        (gate, true),
        (crate::limits::HOLDER, true),
        ("test::gate", false),
    ] {
        let mut held = held_call();
        held["held_by"] = json!(holder);
        let checkpoints = json!({"call_hold": held});
        let by_card = holder == crate::limits::HOLDER;
        if by_card {
            let (result, calls, turn) = release(checkpoints.clone(), hooks.clone()).await;
            assert!(!result.unwrap().resolved);
            assert!(!calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
            assert_eq!(turn["calls"]["call_hold"]["state"], "pending");
            let said = json!({ "session_id": "s", "turn_id": "t1",
                "function_call_id": "call_hold", "action": "execute", "by_card": true });
            let request: crate::functions::function_resolve::FunctionResolveRequest =
                serde_json::from_value(said).unwrap();
            assert!(!request.by_card, "nobody says so from outside");
        }
        let (_, calls, turn) = run_on_fake_engine(
            checkpoints,
            json!([]),
            None,
            hooks.clone(),
            |deps| async move {
                let mut request = resolve_request("call_hold", "execute");
                request.by_card = by_card;
                crate::deferred::resolve(&deps, request).await
            },
        )
        .await;
        let ran = calls.iter().any(|(f, _)| f == "test::hold");
        assert_eq!(ran, runs, "{holder}: {calls:?}");
        if !runs {
            assert_eq!(turn["calls"]["call_hold"]["held_by"], crate::limits::HOLDER);
        }
    }
}

/// A call from the connection `id` of the worker `name`, as the engine stamps it.
fn called_by(id: Option<&str>, name: &str, activation: bool) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: crate::functions::FUNCTION_RESOLVE_ID.into(),
        invocation_id: "inv-1".into(),
        caller: Some(iii_sdk::protocol::Caller {
            worker_id: id.map(str::to_string),
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        activation: activation.then(|| iii_sdk::protocol::Activation {
            observer_id: "obs-1".into(),
            activation_id: Some("act-1".into()),
        }),
        observe_depth: u32::from(activation),
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

/// The engine's record of the one connected worker: `conn-gate`, whose
/// function `test::gate` holds [`held_call`]. It registers approval-gate's two
/// hooks as well.
fn gate_connected() -> Value {
    json!({"engine::workers::info": {"worker": {"id": "conn-gate"},
        "functions": [{"function_id": "test::gate"},
            {"function_id": crate::hooks::APPROVAL_GATE_ID},
            {"function_id": crate::filesystem_scope::FILESYSTEM_ACCESS_WATCH_ID}]}})
}

/// Each way to settle `call_hold` over the wire: release it, release it with
/// one more folder, and give its result.
fn wire_resolves() -> [crate::functions::function_resolve::FunctionResolveRequest; 3] {
    let mut widened = resolve_request("call_hold", "execute");
    widened.fs_scope = Some(crate::functions::function_resolve::ResolveFsScope {
        grants: vec!["/once".into()],
    });
    let mut delivered = resolve_request("call_hold", "deliver");
    delivered.content = Some(vec![ContentBlock::text("a result")]);
    [resolve_request("call_hold", "execute"), widened, delivered]
}

/// `caller` settles `call_hold`, which `holder` holds, over the wire.
async fn resolve_over_the_wire(
    caller: iii_sdk::InvocationCtx,
    holder: &str,
    request: crate::functions::function_resolve::FunctionResolveRequest,
) -> (
    Result<crate::functions::function_resolve::FunctionResolveResponse, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    let mut held = held_call();
    held["held_by"] = json!(holder);
    run_on_fake_engine(
        json!({"call_hold": held}),
        json!([]),
        None,
        gate_connected(),
        |deps| async move {
            let resolved = crate::functions::function_resolve::handle(&deps, request);
            iii_sdk::scope(caller, Box::pin(resolved)).await
        },
    )
    .await
}

/// `caller` is refused every way, and the call stays as it was: pending, not
/// run, with no result.
async fn assert_not_the_holder(caller: iii_sdk::InvocationCtx, holder: &str) {
    for request in wire_resolves() {
        let case = format!("{holder}: {:?} by {caller:?}", request.action);
        let (result, calls, turn) = resolve_over_the_wire(caller.clone(), holder, request).await;
        assert_eq!(
            result.unwrap_err().rejected_code().as_deref(),
            Some("function.resolve_not_holder"),
            "{case}"
        );
        assert_eq!(turn["calls"]["call_hold"]["state"], "pending", "{case}");
        assert!(
            !calls
                .iter()
                .any(|(f, _)| f == "test::hold" || f == "session::append" || f == "harness::turn"),
            "{case}: {calls:?}"
        );
    }
}

/// What a worker's hook holds waits for that worker's decision: another
/// connection neither runs the call, nor widens it, nor gives its result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_holders_connection_settles_a_held_call() {
    for caller in [
        called_by(Some("conn-other"), "other", false),
        // The holder's name on another connection.
        called_by(Some("conn-other"), "gate", false),
        // An observer's activation is not the holder's own call.
        called_by(Some("conn-gate"), "gate", true),
        // No connection stamped.
        called_by(None, "gate", false),
    ] {
        assert_not_the_holder(caller, "test::gate").await;
    }
    for request in wire_resolves() {
        let runs = request.action.as_deref() == Some("execute");
        let gate = called_by(Some("conn-gate"), "gate", false);
        let (result, calls, turn) = resolve_over_the_wire(gate, "test::gate", request).await;
        assert!(result.unwrap().resolved);
        assert_eq!(turn["calls"]["call_hold"]["state"], "done");
        let ran = calls.iter().any(|(f, _)| f == "test::hold");
        assert_eq!(ran, runs, "{calls:?}");
    }
}

/// approval-gate sends `fs_scope` only with the answer to a folder request, and
/// its folder watch holds the calls that wait for one. The call its gate holds
/// waits for the answer to its own card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_answer_releases_only_a_call_that_waits_for_a_folder() {
    let gate = crate::hooks::APPROVAL_GATE_ID;
    let watch = crate::filesystem_scope::FILESYSTEM_ACCESS_WATCH_ID;
    let [allowed, folder, _] = wire_resolves();
    let mut unnamed_folder = folder.clone();
    unnamed_folder.fs_scope = Some(Default::default());
    for (holder, request, releases) in [
        (gate, folder.clone(), false),
        (gate, unnamed_folder, false),
        (gate, allowed, true),
        (watch, folder, true),
    ] {
        let case = format!("{holder}: {:?}", request.fs_scope);
        let caller = called_by(Some("conn-gate"), "gate", false);
        let (result, calls, turn) = resolve_over_the_wire(caller, holder, request).await;
        assert_eq!(result.unwrap().resolved, releases, "{case}");
        let ran = calls.iter().any(|(f, _)| f == "test::hold");
        assert_eq!(ran, releases, "{case}: {calls:?}");
        if !releases {
            let call = &turn["calls"]["call_hold"];
            assert_eq!(call["state"], "pending", "{case}");
            assert_eq!(call["held_by"], holder, "{case}");
        }
    }
}

/// A holder that says yes twice at once releases its own hold: the hold a
/// later hook put on the call meanwhile waits for that hook's worker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_release_leaves_the_next_holders_hold() {
    for second in ["execute", "deliver"] {
        let mut engine = gate_connected();
        engine["harness::hook::on-pre-call"] =
            json!({"decision": "hold", "targets": ["test::gate", "test::next"]});
        let ((first, second), calls, turn) = run_on_fake_engine(
            json!({"call_hold": held_call()}),
            json!([]),
            None,
            engine,
            |deps| async move {
                // The lock is fair: each reads the holder before either settles.
                let settle = |action| {
                    let request = resolve_request("call_hold", action);
                    let deps = deps.clone();
                    let resolved = async move {
                        crate::functions::function_resolve::handle(&deps, request).await
                    };
                    let gate = called_by(Some("conn-gate"), "gate", false);
                    iii_sdk::scope(gate, Box::pin(resolved))
                };
                tokio::join!(settle("execute"), settle(second))
            },
        )
        .await;
        assert!(first.unwrap().resolved);
        assert!(!second.unwrap().resolved);
        let call = &turn["calls"]["call_hold"];
        assert_eq!(call["state"], "pending", "{call}");
        assert_eq!(call["held_by"], "test::next", "{call}");
        assert!(!calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
    }
}

/// What the harness itself holds, for a conversation's card or a side chat's,
/// is settled from inside it only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_the_harness_itself_holds_is_not_settled_from_outside() {
    for holder in [
        crate::limits::HOLDER,
        crate::side_chat::consult::judge::HOLDER,
    ] {
        assert_not_the_holder(called_by(Some("conn-gate"), "gate", false), holder).await;
        let mut held = held_call();
        held["held_by"] = json!(holder);
        let (result, _, turn) = run_on_fake_engine(
            json!({"call_hold": held}),
            json!([]),
            None,
            json!({}),
            |deps| async move {
                crate::deferred::resolve(&deps, resolve_request("call_hold", "deliver")).await
            },
        )
        .await;
        assert!(result.unwrap().resolved, "{holder}");
        assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{holder}");
    }
}

/// A holder can decide before the step that got its hold has stored it. That
/// step has the session's lock: the decision waits for it and is not lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_that_arrives_before_the_hold_is_stored_waits_for_it() {
    let (result, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        None,
        gate_connected(),
        |deps| async move {
            let step = deps.locks.guard("s").await;
            let release = crate::functions::function_resolve::handle(
                &deps,
                resolve_request("call_hold", "execute"),
            );
            let gate = called_by(Some("conn-gate"), "gate", false);
            let stores_the_hold = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let stored = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await;
                let mut record = stored.unwrap().unwrap();
                let held = serde_json::from_value(held_call()).unwrap();
                record.calls.insert("call_hold".into(), held);
                crate::state::put_turn(&deps.iii, &record, 2_000)
                    .await
                    .unwrap();
                drop(step);
            };
            tokio::join!(iii_sdk::scope(gate, Box::pin(release)), stores_the_hold).0
        },
    )
    .await;
    assert!(result.unwrap().resolved);
    assert!(calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
}

/// The controls this harness answers itself wait for the person too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversations_limits_hold_a_spawn_and_an_observe() {
    let limits = json!({"allow": [], "ask": ["*"], "deny": []});
    for function in [
        crate::functions::SPAWN_ID,
        crate::functions::observe::OBSERVE_ID,
        crate::functions::SEND_ID,
    ] {
        let mut reply = hold_reply()["message"].clone();
        reply["content"][0]["arguments"] = json!({"function": function,
            "payload": {"task": "tidy up", "message": "hi", "session_id": "s",
                "function_id": "state::on-changed"}});
        let (_, _, turn) = generate_observed(reply, json!({"turn_functions": limits})).await;
        let call = &turn["calls"]["call_hold"];
        assert_eq!(call["held_by"], crate::limits::HOLDER, "{function}: {call}");
        assert!(call["child_session_id"].is_null(), "{call}");
    }
}

/// A resolve resumes a parked turn through the enqueue retries and the queue
/// wait: the parked reason would stay up with nothing pending any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resolve_resuming_the_turn_says_it_is_queueing_the_next_step() {
    let held = json!({"call_hold": {
        "state": "pending", "function_id": "test::hold", "held_by": "test::gate"}});
    let (result, calls, turn) =
        run_on_fake_engine(held, json!([]), None, json!({}), |deps| async move {
            let req = crate::functions::function_resolve::FunctionResolveRequest {
                session_id: "s".into(),
                turn_id: "t1".into(),
                function_call_id: "call_hold".into(),
                content: Some(vec![ContentBlock::text("denied")]),
                is_error: Some(true),
                ..Default::default()
            };
            crate::deferred::resolve(&deps, req).await
        })
        .await;
    assert!(result.unwrap().turn_resumed);
    assert_eq!(turn["step"], 2);
    assert_eq!(phases(&calls), ["queueing next step", "harness::turn"]);
}

/// Once the last held call is decided, the step is queued again, so that who
/// decided does not wait for the hook. That delivery asks it: it sees the
/// step's calls and tells the model something after their results, or ends the
/// turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_batch_hook_runs_once_the_last_call_is_done() {
    let hook = "harness::hook::on-post-call-batch";
    let decided = |answer: Value| {
        let stored = json!([hold_reply(), logged_result("call_hold")]);
        let held = json!({"call_hold": held_call()});
        run_on_fake_engine(
            held,
            stored,
            None,
            json!({ hook: answer }),
            |deps| async move {
                let request = resolve_request("call_hold", "execute");
                let resolved = crate::deferred::resolve(&deps, request).await.unwrap();
                assert!(resolved.turn_resumed);
                let queued = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await;
                let queued = queued.unwrap().unwrap();
                assert_eq!((queued.step, queued.status), (1, TurnStatus::Running));
                // On its own task: see `phases` of a stopped turn above.
                tokio::spawn(step_one(deps)).await.unwrap().unwrap()
            },
        )
    };
    let note = json!({"role": "user", "content": [{"type": "text", "text": "Lint is red."}]});
    let (step, calls, turn) =
        decided(json!({"decision": "continue", "mutations": {"append_messages": [note]}})).await;
    assert_eq!(step.next_step, Some(2), "{turn}");
    assert!(!regenerated(&calls), "{calls:?}");
    let at = |wanted: &str| calls.iter().position(|(function, _)| function == wanted);
    assert!(
        at("harness::turn") < at(hook),
        "queued before the hook is asked: {calls:?}"
    );
    let asked: Vec<&Value> = calls
        .iter()
        .filter(|(function, _)| function == hook)
        .map(|(_, input)| input)
        .collect();
    assert_eq!(asked.len(), 1, "{calls:?}");
    assert_eq!(asked[0]["point"], "post_call_batch");
    assert_eq!(asked[0]["calls"][0]["id"], "call_hold", "{}", asked[0]);
    let told = calls.iter().find(|(function, data)| {
        function == "session::append" && data["entry_id"] == "e_t1_1_batch_0"
    });
    let told = &told.expect("the note is logged").1["custom"];
    assert_eq!(told["custom_type"], crate::window::MODEL_NOTICE);
    assert_eq!(told["data"]["text"], "Lint is red.");

    let (step, _, turn) = decided(json!({"decision": "deny", "reason": "Budget spent."})).await;
    assert_eq!(step.status, TurnStatus::Failed, "{turn}");
    assert_eq!(turn["failure"]["code"], "harness.post_call_batch_denied");
}

/// A message that waits while the last call is decided is not this step's to
/// read: when the hook then ends the turn, it still gets a turn of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_message_outlives_a_batch_hook_that_ends_the_turn() {
    let hook = "harness::hook::on-post-call-batch";
    let (step, calls, turn) = run_on_fake_engine(
        json!({"call_hold": held_call()}),
        json!([hold_reply(), logged_result("call_hold")]),
        None,
        json!({ hook: {"decision": "deny", "reason": "Budget spent."} }),
        |deps| async move {
            let cfg = deps.cfg().await;
            let late = crate::state::QueuedMessage {
                id: "q_late".into(),
                session_id: "s".into(),
                message: AgentMessage::user_text("And the docs?"),
                entry_id: "e_late".into(),
                origin: None,
                channel: None,
                written_at: None,
                turn_opts: None,
                voice: None,
                queued_at: 1,
            };
            crate::state::enqueue_message(&deps.iii, &late, cfg.session_timeout_ms)
                .await
                .unwrap();
            let request = resolve_request("call_hold", "execute");
            crate::deferred::resolve(&deps, request).await.unwrap();
            tokio::spawn(step_one(deps)).await.unwrap()
        },
    )
    .await;
    step.unwrap();
    let at = |wanted: &dyn Fn(&str, &Value) -> bool| calls.iter().position(|(f, d)| wanted(f, d));
    let asked = at(&|function, _| function == hook).expect("the hook is asked");
    let read = at(&|function, data| function == "session::append" && data["entry_id"] == "e_late");
    assert!(
        read > Some(asked),
        "read before the hook ended the turn: {calls:?}"
    );
    assert_ne!(turn["turn_id"], "t1", "the message gets its turn: {turn}");
}

/// The ordinary case: a reply with several calls asks the hook once, when the
/// last one is done, with all of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_batch_hook_runs_once_for_all_calls_of_a_reply() {
    let hook = "harness::hook::on-post-call-batch";
    let reply = hold_reply_calling(&["call_a", "call_b"]);
    let logged = json!([reply, logged_result("call_a"), logged_result("call_b")]);
    let (result, calls, turn) = generate_observed(
        reply["message"].clone(),
        json!({ hook: {"decision": "continue"}, "after_two_calls": logged }),
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    let at = |wanted: &str| -> Vec<usize> {
        let found = calls.iter().enumerate();
        let found = found.filter(|(_, (function, _))| function == wanted);
        found.map(|(index, _)| index).collect()
    };
    let (ran, asked) = (at("test::hold"), at(hook));
    assert_eq!((ran.len(), asked.len()), (2, 1), "{calls:?}");
    assert!(
        ran[1] < asked[0] && asked[0] < at("harness::turn")[0],
        "{calls:?}"
    );
    let batch = &calls[asked[0]].1["calls"];
    assert_eq!(batch.as_array().unwrap().len(), 2, "{batch}");
}

/// The step's calls cannot be read for the hook: an observer that must judge
/// them (`on_error: fail_closed`) ends the turn, any other one is skipped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_that_cannot_be_read_follows_on_error() {
    let hook = "harness::hook::on-post-call-batch";
    for (on_error, status) in [("fail_closed", "failed"), ("fail_open", "running")] {
        let (ended, calls, turn) = run_on_fake_engine(
            json!({}),
            json!([]),
            None,
            json!({ hook: {"decision": "continue", "args": {"on_error": on_error}} }),
            |deps| async move {
                let stored = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await;
                let mut record = stored.unwrap().unwrap();
                let session = deps.session().await;
                go_on_after_calls(&deps, &session, &mut record).await
            },
        )
        .await;
        ended.unwrap();
        assert_eq!(turn["status"], status, "{on_error}: {turn}");
        assert!(
            !calls.iter().any(|(function, _)| function == hook),
            "{calls:?}"
        );
    }
}

/// The hooks after a batch run out of their time together: one that must judge
/// these calls (`on_error: fail_closed`) ends the turn and says how to fix it,
/// any other one is skipped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_hook_out_of_time_follows_on_error() {
    let hook = "harness::hook::on-post-call-batch";
    for (on_error, status) in [("fail_closed", "failed"), ("fail_open", "running")] {
        let (ended, calls, turn) = run_on_fake_engine(
            json!({}),
            json!([hold_reply(), logged_result("call_hold")]),
            None,
            json!({ hook: {"silent": true, "args": {"on_error": on_error}} }),
            |mut deps| async move {
                // Sooner than the observer's own `timeout_ms`.
                deps.hooks.chain_timeout = std::time::Duration::from_millis(200);
                let stored = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await;
                let mut record = stored.unwrap().unwrap();
                let session = deps.session().await;
                go_on_after_calls(&deps, &session, &mut record).await
            },
        )
        .await;
        ended.unwrap();
        assert!(
            calls.iter().any(|(function, _)| function == hook),
            "{calls:?}"
        );
        assert_eq!(turn["status"], status, "{on_error}: {turn}");
        assert_eq!(
            turn.to_string().contains("did not finish within"),
            on_error == "fail_closed",
            "{turn}"
        );
    }
}

/// The step cannot be queued after a person approved the last call: the call
/// counts as resolved all the same, and the turn is stored as running with it
/// done, so the step is delivered later. Parked on a call that ran, nothing
/// would ever move it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resolved_call_whose_step_cannot_be_queued_stays_resolved() {
    let (result, calls, turn) = run_on_faulty_engine(
        json!({"call_hold": held_call()}),
        json!([hold_reply()]),
        None,
        json!({"harness::hook::on-post-call-batch": {"decision": "continue"}}),
        |function, _| function == "harness::turn",
        |deps| async move {
            let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000)
                .await?
                .expect("the turn is stored");
            record.status = TurnStatus::AwaitingFunctions;
            crate::state::put_turn(&deps.iii, &record, 2_000).await?;
            crate::deferred::resolve(&deps, resolve_request("call_hold", "execute")).await
        },
    )
    .await;
    let resolved = result.expect("the call is resolved");
    assert!(resolved.resolved && !resolved.turn_resumed);
    assert!(calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
    assert_eq!(turn["status"], "running", "{turn}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{turn}");
}

/// A rejected `submit_result` sends the model on, so the calls beside it are
/// the hook's to see before the model reads their results.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_batch_hook_runs_beside_a_rejected_result() {
    let hook = "harness::hook::on-post-call-batch";
    let mut reply = hold_reply_calling(&["call_a"]);
    reply["message"]["content"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "function_call", "id": "call_submit",
            "function_id": "submit_result", "arguments": {"ok": true}}));
    let done = json!({"call_a": {"state": "done", "function_id": "test::hold",
        "entry_id": "e_t1_call_a"}});
    let mut rejected = logged_result("call_submit");
    rejected["message"]["function_id"] = json!("submit_result");
    let stored = json!([reply, logged_result("call_a"), rejected]);
    let (result, calls, turn) = run_on_fake_engine(
        done,
        stored,
        None,
        json!({ hook: {"decision": "continue"} }),
        |deps| async move {
            let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000)
                .await?
                .expect("the turn is stored");
            record.options.max_validation_retries = 1;
            record.options.output = crate::types::output::OutputContract::Json {
                schema: Some(json!({"type": "object", "required": ["rows"]})),
            };
            crate::state::put_turn(&deps.iii, &record, 2_000).await?;
            step_one(deps).await
        },
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    let asked = calls.iter().filter(|(function, _)| function == hook);
    let asked: Vec<&Value> = asked.map(|(_, input)| &input["calls"]).collect();
    assert_eq!(asked.len(), 1, "{calls:?}");
    assert_eq!(
        asked[0].as_array().unwrap().len(),
        1,
        "the result is no call: {}",
        asked[0]
    );
    assert_eq!(asked[0][0]["id"], "call_a");
}

/// A hook that refuses a sub-agent starts no session, and the model reads why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_refuses_to_start_a_sub_agent() {
    let hook = "harness::hook::on-pre-subagent";
    let mut reply = hold_reply()["message"].clone();
    reply["content"][0]["arguments"] =
        json!({"function": "harness::spawn", "payload": {"task": "Rewrite the parser."}});
    let (result, calls, turn) = generate_observed(
        reply,
        json!({ hook: {"decision": "deny", "reason": "Not during a release."} }),
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    let asked = calls.iter().find(|(function, _)| function == hook);
    let input = &asked.expect("the hook is asked").1;
    assert_eq!(input["session_id"], "s", "{input}");
    assert_eq!(input["subagent"]["task"], "Rewrite the parser.", "{input}");
    assert_eq!(input["subagent"]["harness"], "iii", "{input}");
    assert_eq!(input["subagent"]["function_call_id"], "call_hold");
    let started = |function: &str| function == "session::ensure" || function == "session::create";
    assert!(!calls.iter().any(|(f, _)| started(f)), "{calls:?}");
    let result = calls.iter().find(|(function, data)| {
        function == "session::append" && data["message"]["function_id"] == "harness::spawn"
    });
    let result = &result.expect("the call has its result").1["message"];
    assert_eq!(result["is_error"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("Not during a release."), "{text}");
}

/// An approved call really runs: the parked reason read as still waiting on a
/// person, with nothing left to wait on but the running tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_stops_claiming_to_wait_for_pending_calls() {
    let (result, calls, _) = release(json!({"call_hold": held_call()}), json!({})).await;
    assert!(result.unwrap().turn_resumed);
    assert_eq!(
        phases(&calls),
        [
            "running tools",
            "test::hold",
            "queueing next step",
            "harness::turn"
        ]
    );
}

/// A released call post_call holds again runs nothing until someone decides:
/// `running tools` would stay up for as long as that takes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_held_again_stops_claiming_to_run_tools() {
    let (result, calls, turn) = release(
        json!({"call_hold": held_call()}),
        json!({"harness::hook::on-post-call": {"decision": "hold", "held_by": "test::gate"}}),
    )
    .await;
    assert!(!result.unwrap().turn_resumed);
    assert_eq!(turn["calls"]["call_hold"]["state"], "pending");
    assert_eq!(
        phases(&calls),
        [
            "running tools",
            "test::hold",
            "harness::hook::on-post-call",
            "waiting for pending calls"
        ]
    );
}

/// The chat holds what a post_call hook left of a result, not what the function
/// answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_result_a_post_call_hook_took_is_not_stored() {
    let masked = json!({"content": [{"type": "text", "text": "masked"}]});
    for (answer, stored) in [
        (json!({"decision": "deny"}), "result_withheld"),
        (
            json!({"decision": "continue", "mutations": masked}),
            "masked",
        ),
    ] {
        let hooks = json!({"harness::hook::on-post-call": answer,
            "test::hold": {"token": "token-1234"}});
        let (result, calls, _) = release(json!({"call_hold": held_call()}), hooks).await;
        assert!(result.unwrap().turn_resumed);
        let hooked = calls
            .iter()
            .find(|(function, _)| function == "harness::hook::on-post-call")
            .expect("post_call ran");
        assert!(hooked.1.to_string().contains("token-1234"), "{hooked:?}");
        let appended: Vec<String> = calls
            .iter()
            .filter(|(function, _)| function == "session::append")
            .map(|(_, data)| data.to_string())
            .collect();
        assert_eq!(appended.len(), 1, "{appended:?}");
        assert!(appended[0].contains(stored), "{appended:?}");
        assert!(!appended[0].contains("token-1234"), "{appended:?}");
    }
}

/// A person approved the call for one namespace: the release must run it there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_runs_in_the_namespace_it_was_held_for() {
    let mut held = held_call();
    held["namespace"] = json!("zz-a");
    let hooks =
        json!({"harness::hook::on-post-call": {"decision": "hold", "held_by": "test::gate"}});
    let (_, calls, _) = release(json!({"call_hold": held}), hooks).await;
    let post = calls
        .iter()
        .find(|(function, _)| function == "harness::hook::on-post-call")
        .expect("post_call ran");
    assert_eq!(post.1["call"]["namespace"], "zz-a");
    assert_eq!(sent_namespace(&calls, "test::hold"), "zz-a");
}

/// The hooks after the holder see the wrapper's description on release, as
/// they would have without the hold: it lives only in the transcript.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_shows_later_hooks_its_description() {
    let stored = json!([{"entry_id": "e_t1_1_assistant", "message": {
        "role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
        "content": [{"type": "function_call", "id": "call_hold",
            "function_id": "agent_call",
            "arguments": {"function": "test::hold", "arguments": {},
                "description": "Writing tests"}}]}}]);
    let hooks = json!({"harness::hook::on-pre-call": {
        "decision": "continue", "targets": ["test::gate", "test::stamp"]}});
    let (result, calls, _) = run_on_fake_engine(
        json!({"call_hold": held_call()}),
        stored,
        None,
        hooks,
        |deps| async move {
            crate::deferred::resolve(&deps, resolve_request("call_hold", "execute")).await
        },
    )
    .await;
    assert!(result.unwrap().turn_resumed);
    let resumed: Vec<&Value> = calls
        .iter()
        .filter(|(function, _)| function == "harness::hook::on-pre-call")
        .map(|(_, data)| data)
        .collect();
    assert_eq!(resumed.len(), 1, "only the hook after the holder runs");
    assert_eq!(resumed[0]["call"]["description"], "Writing tests");
}

/// The released call finished and a sibling still waits on a person, for
/// hours maybe: `running tools` would stay up with nothing running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_with_a_held_sibling_stops_claiming_to_run_tools() {
    let (result, calls, _) = release(
        json!({"call_hold": held_call(), "call_sibling": held_call()}),
        json!({}),
    )
    .await;
    assert!(!result.unwrap().turn_resumed);
    assert_eq!(
        phases(&calls),
        ["running tools", "test::hold", "waiting for pending calls"]
    );
}

/// The namespace the invoke frame of `function` named.
fn sent_namespace<'a>(calls: &'a [(String, Value)], function: &str) -> &'a Value {
    let key = format!("namespace of {function}");
    &calls
        .iter()
        .find(|(f, _)| *f == key)
        .unwrap_or_else(|| panic!("{function} was not invoked: {calls:?}"))
        .1
}

fn hold_reply_in(namespace: &str) -> Value {
    let mut reply = hold_reply()["message"].clone();
    reply["content"][0]["arguments"]["namespace"] = json!(namespace);
    reply
}

/// Whether this harness answered `function`, named in namespace `zz-a`, with
/// the refusal its own controls get there, and sent no frame for it.
fn refused_in_zz_a(calls: &[(String, Value)], function: &str) -> bool {
    let refusal = format!("{function} was called in namespace zz-a");
    !calls.iter().any(|(f, _)| f == function)
        && calls
            .iter()
            .any(|(f, data)| f == "session::append" && data.to_string().contains(&refusal))
}

/// The model named a namespace: the call goes out in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_runs_in_the_namespace_the_model_named() {
    let (_, calls, _) = generate(hold_reply_in("zz-a")).await;
    assert_eq!(sent_namespace(&calls, "test::hold"), "zz-a");
}

fn hold_in(namespace: &str) -> crate::clients::engine::FunctionDescriptor {
    crate::clients::engine::FunctionDescriptor {
        function_id: "test::hold".into(),
        namespace: namespace.into(),
        description: None,
        parameters: None,
    }
}

/// The stored turn switched to native exposure, with `native_names` set.
async fn go_native(deps: &Deps, native_names: Value) -> Result<(), HarnessError> {
    let record = crate::state::get_turn_unhydrated(&deps.iii, "s", 2_000).await?;
    let mut record = serde_json::to_value(record.expect("the turn is stored")).unwrap();
    record["options"]["functions"]["expose"] = json!("native");
    record["native_names"] = native_names;
    let record = serde_json::from_value(record).unwrap();
    crate::state::put_turn(&deps.iii, &record, 2_000).await
}

/// The model's native call `zz-a::test::hold` named the `zz_a` copy, the only
/// one when the request went out. `zz-a` registering meanwhile sorts first
/// and takes that name in a newer table: the call must still run in `zz_a`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_native_call_runs_where_its_generation_named_it() {
    let mut reply = hold_reply()["message"].clone();
    reply["content"][0]["function_id"] = json!("zz-a::test::hold");
    reply["content"][0]["arguments"] = json!({});
    for joins in [false, true] {
        let (_, calls, _) = run_on_fake_engine(
            json!({}),
            json!([]),
            Some(reply.clone()),
            json!({}),
            |deps| async move {
                go_native(&deps, json!({})).await?;
                crate::discovery::apply(&deps.functions, vec![hold_in("zz_a")]).await;
                let payload =
                    serde_json::from_value(json!({"session_id": "s", "turn_id": "t1", "step": 1}))
                        .unwrap();
                let PreparedStep::Generated(generated) =
                    Box::pin(generate_step(&deps, payload)).await?
                else {
                    panic!("the step generates");
                };
                if joins {
                    let both = vec![hold_in("zz-a"), hold_in("zz_a")];
                    crate::discovery::apply(&deps.functions, both).await;
                }
                Box::pin(finish_step(&deps, generated)).await
            },
        )
        .await;
        assert_eq!(
            sent_namespace(&calls, "test::hold"),
            "zz_a",
            "joins: {joins}"
        );
    }
}

/// A redelivered step replays its stored reply with the table its generation
/// stored, whatever registered since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replayed_native_call_runs_where_its_generation_named_it() {
    let mut stored = hold_reply();
    let mut next = stored["message"]["content"][0].clone();
    next["id"] = json!("call_next");
    stored["message"]["content"]
        .as_array_mut()
        .unwrap()
        .push(next);
    for call in stored["message"]["content"].as_array_mut().unwrap() {
        call["function_id"] = json!("zz-a::test::hold");
        call["arguments"] = json!({});
    }
    let dispatched = json!({"call_hold": {"state": "dispatched", "function_id": "test::hold",
        "namespace": "zz_a"}});
    let (_, calls, _) = run_on_fake_engine(
        dispatched,
        json!([stored]),
        None,
        json!({}),
        |deps| async move {
            go_native(&deps, json!({"zz-a::test::hold": ["zz_a", "test::hold"]})).await?;
            let both = vec![hold_in("zz-a"), hold_in("zz_a")];
            crate::discovery::apply(&deps.functions, both).await;
            step_one(deps).await
        },
    )
    .await;
    assert_eq!(sent_namespace(&calls, "test::hold"), "zz_a");
}

/// A deny qualified with the namespace the model named stops the call there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_denied_in_the_namespace_it_named_is_not_dispatched() {
    let (_, calls, turn) = generate(hold_reply_in("zz-denied")).await;
    assert!(!calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{turn}");
}

/// A held call is released later, from its checkpoint: the namespace must be
/// on it, or an approval for another namespace runs in the implicit one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_call_keeps_the_namespace_the_model_named() {
    let (_, _, turn) = generate_observed(
        hold_reply_in("zz-a"),
        json!({"harness::hook::on-pre-call": {"decision": "hold", "held_by": "test::gate"}}),
    )
    .await;
    assert_eq!(turn["calls"]["call_hold"]["namespace"], "zz-a");
}

/// A reply whose one call names `function` through `agent_call`.
fn call_reply(function: &str) -> Value {
    let mut reply = hold_reply()["message"].clone();
    reply["content"][0]["arguments"]["function"] = json!(function);
    reply
}

/// A pre_call hook that holds every call, and the engine's answer to
/// `engine::functions::info` (`null`: no answer the harness can read).
fn holding_hook(info: Value) -> Value {
    json!({
        "harness::hook::on-pre-call": {"decision": "hold", "held_by": "test::gate"},
        "engine::functions::info": info,
    })
}

/// Step 1 with the registry snapshot loaded with `ids` (each in the namespace
/// a bare call reaches), or never loaded when `ids` is `None`.
async fn step_one_with_registry(
    deps: Deps,
    ids: Option<&[&str]>,
) -> Result<TurnStepResult, HarnessError> {
    if let Some(ids) = ids {
        let listed = ids
            .iter()
            .map(|id| crate::clients::engine::FunctionDescriptor {
                function_id: id.to_string(),
                namespace: crate::clients::engine::resolve_namespace(id, None),
                description: None,
                parameters: None,
            })
            .collect();
        crate::discovery::apply(&deps.functions, listed).await;
    }
    step_one(deps).await
}

fn pre_call_ran(calls: &[(String, Value)]) -> bool {
    calls.iter().any(|(f, _)| f == "harness::hook::on-pre-call")
}

/// A call to an id no registry knows can never run: it is refused with the id
/// the model most likely meant before any pre_call hook can hold it for a
/// person, and the turn goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unregistered_function_is_refused_before_any_pre_call_hook() {
    let typo = "harness__agent__extend";
    let not_found = json!({"functions": [{"function_id": typo, "error": "not_found"}]});
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(call_reply(typo)),
        holding_hook(not_found),
        |deps| {
            step_one_with_registry(
                deps,
                Some(&["test::hold", crate::agent_extend::EXTEND_ID][..]),
            )
        },
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(!pre_call_ran(&calls), "{calls:?}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "done", "{turn}");
    let lookup = calls
        .iter()
        .find(|(f, data)| f == "engine::functions::info" && data["function_ids"] == json!([typo]))
        .map(|(_, data)| data)
        .expect("the engine is asked before the call is refused");
    assert_eq!(
        lookup["namespace"],
        crate::clients::engine::resolve_namespace(typo, None)
    );
    let refusal = calls
        .iter()
        .find(|(f, data)| f == "session::append" && data["message"]["role"] == "function_result")
        .map(|(_, data)| &data["message"])
        .expect("the refusal is written");
    assert_eq!(refusal["is_error"], true, "{refusal}");
    let text = refusal["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("harness__agent__extend: no function with this id is registered"),
        "{text}"
    );
    assert!(
        text.contains("Did you mean harness::agent::extend?"),
        "{text}"
    );
    assert_eq!(
        refusal["details"]["error"]["code"], "function_not_found",
        "{refusal}"
    );
}

/// The refusal counts toward the repeated-failure breaker like the engine's
/// own `not_found` would: a third identical call is answered locally, without
/// another engine lookup.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_third_call_to_an_unregistered_function_trips_the_breaker() {
    let typo = "harness__agent__extend";
    let not_found = json!({"functions": [{"function_id": typo, "error": "not_found"}]});
    let (_, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(call_reply(typo)),
        holding_hook(not_found),
        |deps: Deps| async move {
            let timeout = deps.cfg().await.session_timeout_ms;
            Box::pin(step_one_with_registry(
                deps.clone(),
                Some(&["test::hold"][..]),
            ))
            .await
            .unwrap();
            for step in 2..=3 {
                // Forget the call id so the step runs the same call again.
                let mut record = crate::state::get_turn(&deps.iii, "s", timeout)
                    .await
                    .unwrap()
                    .unwrap();
                record.calls.clear();
                crate::state::put_turn(&deps.iii, &record, timeout)
                    .await
                    .unwrap();
                let payload = serde_json::from_value(
                    json!({"session_id": "s", "turn_id": "t1", "step": step}),
                )
                .unwrap();
                Box::pin(run_step(&deps, payload)).await.unwrap();
            }
        },
    )
    .await;
    let results: Vec<&Value> = calls
        .iter()
        .filter(|(f, data)| f == "session::append" && data["message"]["role"] == "function_result")
        .map(|(_, data)| &data["message"])
        .collect();
    assert_eq!(results.len(), 3, "{calls:?}");
    for refusal in &results[..2] {
        assert_eq!(
            refusal["details"]["error"]["code"], "function_not_found",
            "{refusal}"
        );
    }
    assert_eq!(
        results[2]["details"]["error"], "repeated_failure",
        "{}",
        results[2]
    );
    let lookups = calls
        .iter()
        .filter(|(f, data)| f == "engine::functions::info" && data["function_ids"] == json!([typo]))
        .count();
    assert_eq!(lookups, 2, "{calls:?}");
    assert!(!pre_call_ran(&calls), "{calls:?}");
}

/// A registered function is never judged by the engine lookup: it reaches the
/// pre_call hook as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_registered_function_still_reaches_the_pre_call_hook() {
    let (_, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(call_reply("test::hold")),
        holding_hook(Value::Null),
        |deps| step_one_with_registry(deps, Some(&["test::hold"][..])),
    )
    .await;
    assert!(pre_call_ran(&calls), "{calls:?}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "pending", "{turn}");
}

/// Before the registry snapshot is loaded nothing is known absent: even an id
/// the engine would not know goes to the pre_call hook as before, unasked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_reaches_the_pre_call_hook_while_the_registry_snapshot_is_not_loaded() {
    let typo = "harness__agent__extend";
    let not_found = json!({"functions": [{"function_id": typo, "error": "not_found"}]});
    let (_, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(call_reply(typo)),
        holding_hook(not_found),
        |deps| step_one_with_registry(deps, None),
    )
    .await;
    assert!(pre_call_ran(&calls), "{calls:?}");
    assert_eq!(turn["calls"]["call_hold"]["state"], "pending", "{turn}");
    assert!(
        !calls.iter().any(
            |(f, data)| f == "engine::functions::info" && data["function_ids"] == json!([typo])
        ),
        "{calls:?}"
    );
}

/// The snapshot lags a fresh registration: an id it does not list yet is
/// refused only on the engine's own `not_found`. An engine that knows it, or
/// a lookup that fails, lets the call reach the pre_call hook as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_function_the_snapshot_has_not_seen_yet_reaches_the_pre_call_hook() {
    let detail = json!({"functions": [{"function_id": "test::hold", "description": "Hold."}]});
    for lookup_fails in [false, true] {
        let refuse: fn(&str, &Value) -> bool = if lookup_fails {
            |function, _| function == "engine::functions::info"
        } else {
            |_, _| false
        };
        let (_, calls, turn) = run_on_faulty_engine(
            json!({}),
            json!([]),
            Some(call_reply("test::hold")),
            holding_hook(detail.clone()),
            refuse,
            |deps| step_one_with_registry(deps, Some(&[crate::agent_extend::EXTEND_ID][..])),
        )
        .await;
        assert!(
            calls.iter().any(|(f, data)| f == "engine::functions::info"
                && data["function_ids"] == json!(["test::hold"])),
            "lookup_fails: {lookup_fails}: {calls:?}"
        );
        assert!(
            pre_call_ran(&calls),
            "lookup_fails: {lookup_fails}: {calls:?}"
        );
        assert_eq!(
            turn["calls"]["call_hold"]["state"], "pending",
            "lookup_fails: {lookup_fails}: {turn}"
        );
    }
}

/// An old approval gate cannot show a namespace: the call is refused before it runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_in_another_namespace_is_refused_under_an_old_gate() {
    let hooks =
        json!({"harness::hook::on-pre-call": {"decision": "continue", "target": "approval::gate"}});
    let (_, calls, _) = generate_observed(hold_reply_in("zz-a"), hooks).await;
    assert!(!calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
    assert!(
        calls.iter().any(|(f, data)| f == "session::append"
            && data.to_string().contains("approval_gate_too_old")),
        "{calls:?}"
    );
}

/// A call held for another namespace before a gate rollback: the old gate
/// releases it unseen, so the release refuses it before it runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_call_in_another_namespace_is_refused_under_an_old_gate() {
    let mut held = held_call();
    held["namespace"] = json!("zz-a");
    held["held_by"] = json!("approval::gate");
    let hooks =
        json!({"harness::hook::on-pre-call": {"decision": "continue", "target": "approval::gate"}});
    let (_, calls, _) = release(json!({"call_hold": held}), hooks).await;
    assert!(!calls.iter().any(|(f, _)| f == "test::hold"), "{calls:?}");
    assert!(
        calls.iter().any(|(f, data)| f == "session::append"
            && data.to_string().contains("approval_gate_too_old")),
        "{calls:?}"
    );
}

/// A control this harness answers itself, named in another namespace, is
/// refused: neither answered here nor dispatched to that namespace's harness.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_control_the_model_named_in_another_namespace_is_refused() {
    for control in [
        crate::functions::ASK_ID,
        crate::functions::SPAWN_ID,
        crate::agent_extend::EXTEND_ID,
    ] {
        let mut reply = hold_reply_in("zz-a");
        reply["content"][0]["arguments"]["function"] = json!(control);
        let (_, calls, turn) = generate(reply).await;
        assert!(refused_in_zz_a(&calls, control), "{control}: {calls:?}");
        assert!(
            turn["calls"]["call_hold"]["child_session_id"].is_null(),
            "{turn}"
        );
    }
}

/// The pre-call hook observed by approval-gate, which lets the call go on
/// (an older gate, or one whose policy allows it outright).
fn gate_lets_it_through() -> Value {
    json!({"harness::hook::on-pre-call": {"decision": "continue",
        "target": crate::hooks::APPROVAL_GATE_ID}})
}

/// A spawn into another harness (H32) that no person approved: where
/// approval-gate runs and did not hold it, nothing starts and the agent
/// reads why; where no approval gate runs, it goes on (by the engine's
/// trust) to the delegation guards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_in_another_harness_the_gate_did_not_hold_starts_nothing() {
    let another_hook = json!({"harness::hook::on-pre-call": {"decision": "continue"}});
    for (hooks, refused) in [(gate_lets_it_through(), true), (another_hook, false)] {
        let mut reply = hold_reply()["message"].clone();
        reply["content"][0]["arguments"] = json!({"function": crate::functions::SPAWN_ID,
            "payload": {"task": "fix the test", "harness": "claude-code"}});
        let (_, calls, turn) = generate_observed(reply, hooks).await;
        let needs_approval = calls.iter().any(|(f, data)| {
            f == "session::append" && data.to_string().contains("delegation_needs_approval")
        });
        assert_eq!(needs_approval, refused, "{calls:?}");
        if !refused {
            // No such harness on this fake engine: the next guard answers.
            assert!(
                calls.iter().any(|(f, data)| f == "session::append"
                    && data.to_string().contains("unsupported_harness")),
                "{calls:?}"
            );
        }
        assert!(
            !calls.iter().any(|(f, _)| f.starts_with("claude-code::")),
            "{calls:?}"
        );
        assert!(
            turn["calls"]["call_hold"]["child_session_id"].is_null(),
            "{turn}"
        );
    }
}

/// Where approval-gate runs, the release of a spawn into another harness is
/// the person's approval only when that gate held it: another hook's hold is
/// not. Where none runs, another hook's release goes by the engine's trust.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_approval_gates_release_starts_a_sub_agent_in_another_harness() {
    for (holder, hooks, refused) in [
        ("test::gate", gate_lets_it_through(), true),
        (
            crate::hooks::APPROVAL_GATE_ID,
            gate_lets_it_through(),
            false,
        ),
        // Another hook observes the pre-call point; approval-gate does not.
        (
            "test::gate",
            json!({"harness::hook::on-pre-call": {"decision": "continue"}}),
            false,
        ),
    ] {
        let mut held = held_call();
        held["function_id"] = json!(crate::functions::SPAWN_ID);
        held["held_by"] = json!(holder);
        held["held_arguments"] = json!({"task": "fix the test", "harness": "claude-code"});
        let (_, calls, _) = release(json!({"call_hold": held}), hooks).await;
        let refusal = calls.iter().any(|(f, data)| {
            f == "session::append" && data.to_string().contains("delegation_needs_approval")
        });
        assert_eq!(refusal, refused, "{holder}: {calls:?}");
    }
}

/// A spawn approved for another namespace is refused: the generic release
/// path would dispatch it to that namespace's harness, which seeds a child
/// with none of this turn's guards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_spawn_named_in_another_namespace_is_refused() {
    let mut held = held_call();
    held["function_id"] = json!(crate::functions::SPAWN_ID);
    held["namespace"] = json!("zz-a");
    let (_, calls, turn) = release(json!({"call_hold": held}), json!({})).await;
    assert!(
        refused_in_zz_a(&calls, crate::functions::SPAWN_ID),
        "{calls:?}"
    );
    assert!(
        turn["calls"]["call_hold"]["child_session_id"].is_null(),
        "{turn}"
    );
}

/// External work cannot be confirmed stopped, so a stop leaves the turn parked
/// on its `stopping` ack: a live phase over it would show a stopped turn as
/// running until the next delivery observes the abort. A call approved after the
/// stop does not run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resolves_after_a_stop_keep_its_stopping_ack() {
    let parked = json!({
        "call_hold": held_call(),
        "call_external": {"state": "pending", "function_id": "test::external"},
    });
    let (result, calls, _) =
        run_on_fake_engine(parked, json!([]), None, json!({}), |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::AwaitingFunctions;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            stop(&deps).await;
            for req in [
                resolve_request("call_hold", "execute"),
                resolve_request("call_external", "deliver"),
            ] {
                crate::deferred::resolve(&deps, req).await.unwrap();
            }
            let payload =
                serde_json::from_value(json!({"session_id": "s", "turn_id": "t1", "step": 2}))
                    .unwrap();
            // On its own task, as the SDK runs the step handler: under this test's frames
            // a debug build's step overflows the default thread stack.
            tokio::spawn(async move { run_step(&deps, payload).await })
                .await
                .expect("step task")
        })
        .await;
    assert_eq!(result.unwrap().status, TurnStatus::Cancelled);
    assert_eq!(phases(&calls), ["stopping", "harness::turn", "stopped"]);
}

/// A notification queued during a parking turn's final step reseeds the session once
/// the turn finishes. The parking turn is not the run's outcome: a consumer
/// that settled on it lost the reseeded turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finalize_that_drains_a_notification_reports_the_turn_as_continuing() {
    let hooks = json!({ "harness::on-turn-completed": {} });
    let (result, calls, turn) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
            let cfg = deps.cfg().await;
            let notice = crate::state::QueuedMessage {
                id: "q_notice".into(),
                session_id: "s".into(),
                message: AgentMessage::user_text("[notification] fired"),
                entry_id: "e_fire_sub_1".into(),
                origin: None,
                channel: None,
                written_at: None,
                turn_opts: None,
                voice: None,
                queued_at: 1,
            };
            crate::state::enqueue_message(&deps.iii, &notice, cfg.session_timeout_ms)
                .await
                .unwrap();
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            finalize_completed(&deps, &deps.session().await, &mut record, None).await
        })
        .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    let completed: Vec<&Value> = calls
        .iter()
        .filter(|(function, _)| function == "harness::on-turn-completed")
        .map(|(_, data)| data)
        .collect();
    assert_eq!(completed.len(), 1, "{calls:?}");
    assert_eq!(completed[0]["turn_id"], "t1");
    assert_eq!(completed[0]["terminal"], false);
    // `harness::status` reads `continues` on every write of the finished turn,
    // so it reports `observing` until the reseed replaces the record.
    let finished: Vec<&Value> = calls
        .iter()
        .filter(|(function, data)| {
            function == "state::set"
                && data["scope"] == "harness_turn"
                && data["value"]["turn_id"] == "t1"
        })
        .map(|(_, data)| &data["value"])
        .collect();
    assert!(!finished.is_empty());
    assert!(
        finished
            .iter()
            .all(|record| record["status"] == "completed" && record["continues"] == true),
        "{finished:?}"
    );
    assert_eq!(turn["status"], "running");
    assert_ne!(
        turn["turn_id"], "t1",
        "the drained notification reseeds the session"
    );
    assert!(turn.get("continues").is_none(), "{turn}");
}

/// The reseed after a finalize drain fails before any reseeded turn is stored.
/// Nothing replaces the finished turn, so it completes again, terminally.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_reseed_ends_the_exchange() {
    let refuse = |function: &str, data: &Value| function == "state::set" && reseeds(data);
    let (status, calls, turn) = finalize_with_a_queued_notification(refuse, false).await;
    assert_eq!(
        completions(&calls),
        [(json!("t1"), json!(false)), (json!("t1"), json!(true))]
    );
    assert_eq!(turn["turn_id"], "t1");
    assert_eq!(turn["status"], "completed");
    assert!(turn.get("continues").is_none(), "{turn}");
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(!status.observing);
    assert_eq!(
        turn["fired_observers"],
        json!(["sub"]),
        "its finalize drained the notification"
    );
}

/// A turn that completes terminally stores it: a stop's closer that dropped an
/// observer the turn no longer waited on must not complete it a second time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_completion_marks_its_exchange_finished() {
    let hooks = json!({ "harness::on-turn-completed": {} });
    let (result, calls, turn) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            finalize_completed(&deps, &deps.session().await, &mut record, None).await
        })
        .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed);
    assert_eq!(completions(&calls), [(json!("t1"), json!(true))]);
    assert_eq!(turn["exchange_finished"], true, "{turn}");
}

/// A sub-agent's end for good emits the report event stamped for its parent: the
/// deliver hop admits only a call made for the report's owner.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_child_end_emits_a_stamped_report_event() {
    let hooks = json!({ crate::child_report::SOURCE_ID: {} });
    let (result, calls, _) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
            crate::child_report::register(&deps.iii, &deps);
            tokio::time::timeout(Duration::from_secs(5), async {
                while !deps.iii.is_observed(crate::child_report::SOURCE_ID) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("the report event's observer activates");
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.parent = Some(crate::types::turn::ParentLink {
                session_id: "p".into(),
                turn_id: "t_p".into(),
                function_call_id: "call-1".into(),
            });
            let result = finalize_completed(&deps, &deps.session().await, &mut record, None).await;
            // The emit is detached from the finalize.
            tokio::time::sleep(Duration::from_millis(500)).await;
            result.map(|r| (r, record.updated_at))
        })
        .await;
    let (result, ended_at) = result.unwrap();
    assert_eq!(result.status, TurnStatus::Completed);
    let emitted: Vec<&Value> = calls
        .iter()
        .filter(|(f, _)| f == crate::child_report::SOURCE_ID)
        .map(|(_, data)| data)
        .collect();
    assert_eq!(
        emitted,
        [
            &json!({"session_id": "s", "parent_session_id": "p", "turn_id": "t1",
            "ended_at": ended_at})
        ]
    );
    let stamps: Vec<&Value> = calls
        .iter()
        .filter(|(f, _)| *f == format!("metadata of {}", crate::child_report::SOURCE_ID))
        .map(|(_, metadata)| metadata)
        .collect();
    assert_eq!(stamps, [&json!({"__harness_session": "p"})]);
}

/// Stop the drain while its append is in flight. A fresh drain has only
/// the rows in state to recover from, just as after a worker restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_drain_keeps_the_unappended_message() {
    let (interrupt, interrupted) = oneshot::channel();
    let ((remaining, delivered, left), _, _) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        None,
        json!({}),
        |_, _| false,
        |_, _| false,
        store_busy(),
        Some(interrupt),
        |deps| async move {
            queue_three_messages(&deps).await;
            let session = deps.session().await;
            tokio::select! {
                signal = interrupted => signal.unwrap(),
                result = drain_queued(&deps, &session, "s") => panic!("drain finished: {result:?}"),
            }
            let remaining = queued_entries(&deps).await;
            let mut delivered = Vec::new();
            drain_rows(&deps, &deps.session().await, "s", "t", None, &mut delivered)
                .await
                .unwrap();
            let ids: Vec<_> = delivered.into_iter().map(|row| row.entry_id).collect();
            (remaining, ids, queued_entries(&deps).await)
        },
    )
    .await;
    assert_eq!(remaining, ["e_1", "e_2", "e_3"]);
    assert_eq!(delivered, remaining);
    assert!(left.is_empty());
}

/// The console lists the row while its append is outstanding. It cannot
/// pull back the original once that append succeeds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unqueue_during_a_drain_cannot_retract_the_appended_message() {
    let (signal, started) = oneshot::channel();
    let ((count, removed), _, _) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        None,
        json!({"append_after_list": true}),
        |_, _| false,
        |_, _| false,
        store_busy(),
        Some(signal),
        |deps| async move {
            queue_three_messages(&deps).await;
            let session = deps.session().await;
            let unqueue = async {
                started.await.unwrap();
                crate::functions::send::unqueue(
                    &deps,
                    crate::functions::send::UnqueueRequest {
                        session_id: "s".into(),
                        entry_id: "e_1".into(),
                    },
                )
                .await
                .unwrap()
                .removed
            };
            let (count, removed) = tokio::join!(drain_queued(&deps, &session, "s"), unqueue);
            (count.unwrap(), removed)
        },
    )
    .await;
    assert_eq!(count, 3);
    assert!(!removed);
}

/// A failed delete leaves the row for an idempotent retry and stops the
/// drain, but the caller must still account for the successful append.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drain_reports_the_append_even_when_deletion_fails() {
    let ((failed, delivered, remaining), calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        |function, data| function == "state::delete" && data["scope"] == crate::state::QUEUE_SCOPE,
        |deps| async move {
            queue_three_messages(&deps).await;
            let mut delivered = Vec::new();
            let result =
                drain_rows(&deps, &deps.session().await, "s", "t", None, &mut delivered).await;
            let ids: Vec<_> = delivered.into_iter().map(|row| row.entry_id).collect();
            (result.is_err(), ids, queued_entries(&deps).await)
        },
    )
    .await;
    assert!(failed);
    assert_eq!(
        calls
            .iter()
            .filter(|(f, data)| f == "state::delete" && data["scope"] == crate::state::QUEUE_SCOPE)
            .count(),
        2
    );
    assert_eq!(delivered, ["e_1"]);
    assert_eq!(remaining, ["e_1", "e_2", "e_3"]);
}

/// A step whose drain fails after it delivered a notification still notes it:
/// the re-drain on a retry no longer lists that row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_drain_failing_after_a_notification_still_notes_it() {
    let refuse = |function: &str, data: &Value| {
        function == "session::append" && data["entry_id"] == "e_user_2"
    };
    let ((result, queued), _, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        refuse,
        |deps| async move {
            queue_notification_then_message(&deps).await;
            let result = step_one(deps.clone()).await;
            (result, queued_entries(&deps).await)
        },
    )
    .await;
    assert!(result.is_err());
    assert_eq!(turn["fired_observers"], json!(["sub"]), "{turn}");
    assert_eq!(queued, ["e_user_2"]);
}

/// A stuck delete must start a turn for the delivered message, but must
/// not keep starting new turns if the reseeded step fails on that same row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finalize_drain_with_a_stuck_delete_reseeds_once() {
    assert_stuck_delete_reseeds_once(None).await;
    assert_stuck_delete_reseeds_once(Some(INTERNAL_FAILURE)).await;
    assert_stuck_delete_reseeds_once(Some(ENQUEUE_FAILURE)).await;
}

async fn assert_stuck_delete_reseeds_once(failure: Option<FailureInfo<'static>>) {
    let (reseeded_id, _, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        |function, data| function == "state::delete" && data["scope"] == crate::state::QUEUE_SCOPE,
        |deps| async move {
            let cfg = deps.cfg().await;
            if let Some(failure) = failure {
                let mut record =
                    crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                        .await
                        .unwrap()
                        .unwrap();
                record.step = 0;
                record.turn_count = 0;
                queue_notification_then_message(&deps).await;
                Box::pin(finalize_failed(
                    &deps,
                    &deps.session().await,
                    &mut record,
                    "startup failed",
                    failure,
                ))
                .await
                .unwrap();
            } else {
                finalize_t1_with_a_queued_notification(&deps, false).await;
            }
            let reseeded =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            assert_ne!(reseeded.turn_id, "t1");
            assert_eq!(reseeded.status, TurnStatus::Running);
            let payload = serde_json::from_value(json!({
                "session_id": "s", "turn_id": reseeded.turn_id, "step": 0
            }))
            .unwrap();
            let error = Box::pin(run_step(&deps, payload)).await.unwrap_err();
            Box::pin(fail_turn(&deps, "s", &reseeded.turn_id, &error.to_string()))
                .await
                .unwrap();
            let queued = queued_entries(&deps).await;
            if failure.is_some() {
                assert_eq!(queued, ["e_fire_sub_1", "e_user_2"]);
            } else {
                assert_eq!(queued, ["e_fire_sub_1"]);
            }
            reseeded.turn_id
        },
    )
    .await;
    assert_eq!(turn["turn_id"], reseeded_id);
    assert_eq!(turn["status"], "failed");
}

/// The enqueue failure path finalizes inline. A stuck row must not
/// recursively start another turn when scheduling its retry fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stuck_delete_and_failed_enqueue_do_not_recurse() {
    let (status, calls, turn) = finalize_with_a_queued_notification(
        |function, data| {
            (function == "state::delete" && data["scope"] == crate::state::QUEUE_SCOPE)
                || (function == "harness::turn" && reseeds(data))
        },
        false,
    )
    .await;
    let starts: Vec<_> = calls
        .iter()
        .filter(|(function, data)| {
            function == "state::set"
                && data["scope"] == crate::state::TURN_SCOPE
                && reseeds(data)
                && data["value"]["status"] == "running"
        })
        .collect();
    assert_eq!(starts.len(), 1);
    assert_eq!(turn["turn_id"], starts[0].1["value"]["turn_id"]);
    assert_eq!(turn["status"], "failed");
    assert!(!status.observing);
}

/// A later append failure must not strand an already delivered notification.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finalize_drain_failing_after_a_notification_still_reseeds() {
    let ((fired_observers, reseeds, queued), _, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        |function, data| function == "session::append" && data["entry_id"] == "e_user_2",
        |deps| async move {
            queue_notification_then_message(&deps).await;
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            let session = deps.session().await;
            let reseeds = drain_queued_best_effort(&deps, &session, &mut record, None).await;
            (record.fired_observers, reseeds, queued_entries(&deps).await)
        },
    )
    .await;
    assert_eq!(fired_observers, ["sub"]);
    assert!(reseeds, "the delivered notification needs a turn");
    assert_eq!(queued, ["e_user_2"]);
}

/// A row the console takes back for an edit (`harness::unqueue`) after a
/// drain listed it is not delivered by that drain: the claim is atomic, so
/// the original never goes out under the person's edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_taken_back_for_an_edit_is_not_drained() {
    let ((first, second, stale_rewrite, delivered, left), _, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        |_, _| false,
        |deps| async move {
            queue_notification_then_message(&deps).await;
            let cfg = deps.cfg().await;
            let rows = crate::state::list_queued(&deps.iii, "s", cfg.session_timeout_ms)
                .await
                .unwrap();
            let user = rows
                .iter()
                .find(|r| r.entry_id == "e_user_2")
                .unwrap()
                .clone();
            // The edit's unqueue claims the row first...
            let first = crate::state::swap_queued(&deps.iii, &user, None, cfg.session_timeout_ms)
                .await
                .unwrap();
            // ...so a drain holding the same listed row cannot claim it too,
            let second = crate::state::swap_queued(&deps.iii, &user, None, cfg.session_timeout_ms)
                .await
                .unwrap();
            // nor can a stale rewrite (edit_queued, move_queued) bring it back.
            let mut moved = user.clone();
            moved.queued_at = 99;
            let stale_rewrite =
                crate::state::swap_queued(&deps.iii, &user, Some(&moved), cfg.session_timeout_ms)
                    .await
                    .unwrap();
            let session = deps.session().await;
            let mut delivered = Vec::new();
            drain_rows(&deps, &session, "s", "t", None, &mut delivered)
                .await
                .unwrap();
            let delivered: Vec<String> = delivered.into_iter().map(|r| r.entry_id).collect();
            (
                first,
                second,
                stale_rewrite,
                delivered,
                queued_entries(&deps).await,
            )
        },
    )
    .await;
    assert!(first, "the edit takes the row");
    assert!(!second, "the drain's claim on the same row fails");
    assert!(!stale_rewrite, "a stale rewrite cannot resurrect it");
    assert_eq!(
        delivered,
        ["e_fire_sub_1"],
        "only the untouched row goes out"
    );
    assert!(left.is_empty());
}

/// Three user messages parked in the queue, `e_1`, `e_2`, `e_3` at 1, 2, 3.
async fn queue_three_messages(deps: &Deps) {
    let cfg = deps.cfg().await;
    for queued_at in 1..=3 {
        let row = crate::state::QueuedMessage {
            id: format!("q_{queued_at}"),
            session_id: "s".into(),
            message: AgentMessage::user_text("hi"),
            entry_id: format!("e_{queued_at}"),
            origin: None,
            channel: None,
            written_at: None,
            turn_opts: None,
            voice: None,
            queued_at,
        };
        crate::state::enqueue_message(&deps.iii, &row, cfg.session_timeout_ms)
            .await
            .unwrap();
    }
}

fn move_e3_first() -> crate::functions::send::MoveQueuedRequest {
    serde_json::from_value(json!({
        "session_id": "s",
        "entry_id": "e_3",
        "before_entry_id": "e_1",
    }))
    .unwrap()
}

/// `harness::move_queued` reorders the queue: the moved row goes first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_a_queued_message_reorders_the_queue() {
    let ((moved, order), _, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        |_, _| false,
        |deps| async move {
            queue_three_messages(&deps).await;
            let moved = crate::functions::send::move_queued(&deps, move_e3_first())
                .await
                .unwrap()
                .moved;
            (moved, queued_entries(&deps).await)
        },
    )
    .await;
    assert!(moved);
    assert_eq!(order, ["e_3", "e_1", "e_2"]);
}

/// A rewrite that fails partway through a move puts back the rows already
/// rewritten: the queue keeps its old order and the call reports the error,
/// never a half-reordered queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_that_fails_partway_leaves_the_queue_as_it_was() {
    // The moved row is written last; refuse that write.
    let refuse = |function: &str, data: &Value| {
        function == "state::set"
            && data["scope"] == "harness_queue"
            && data["value"]["entry_id"] == "e_3"
            && data["value"]["queued_at"] == 1
    };
    let ((result, order), _, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        refuse,
        |deps| async move {
            queue_three_messages(&deps).await;
            let result = crate::functions::send::move_queued(&deps, move_e3_first()).await;
            (result.is_err(), queued_entries(&deps).await)
        },
    )
    .await;
    assert!(result, "the failed write is reported");
    assert_eq!(order, ["e_1", "e_2", "e_3"], "the old order is restored");
}

/// Queue an observer's notification, then a user message behind it.
async fn queue_notification_then_message(deps: &Deps) {
    let cfg = deps.cfg().await;
    let rows = [
        (
            "q_1",
            "e_fire_sub_1",
            Some(json!({ "notification": true, "binding": "sub" })),
        ),
        ("q_2", "e_user_2", None),
    ];
    for (queued_at, (id, entry_id, origin)) in (1..).zip(rows) {
        let row = crate::state::QueuedMessage {
            id: id.into(),
            session_id: "s".into(),
            message: AgentMessage::user_text(entry_id),
            entry_id: entry_id.into(),
            origin,
            channel: None,
            written_at: None,
            turn_opts: None,
            voice: None,
            queued_at,
        };
        crate::state::enqueue_message(&deps.iii, &row, cfg.session_timeout_ms)
            .await
            .unwrap();
    }
}

/// Entry ids still in the session's queue.
async fn queued_entries(deps: &Deps) -> Vec<String> {
    let cfg = deps.cfg().await;
    crate::state::list_queued(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.entry_id)
        .collect()
}

/// A reseeded turn whose first enqueue fails has finalized itself: the turn
/// before it is not settled again over it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reseed_that_cannot_be_scheduled_is_not_settled_over() {
    let refuse = |function: &str, data: &Value| function == "harness::turn" && reseeds(data);
    let (status, calls, turn) = finalize_with_a_queued_notification(refuse, false).await;
    assert_ne!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "failed", "{turn}");
    assert!(!status.observing);
    assert!(
        !completions(&calls).contains(&(json!("t1"), json!(true))),
        "{calls:?}"
    );
}

/// A failed turn's reseed fails the same way: the second completion carries
/// its failure and ends the exchange.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_whose_reseed_fails_ends_the_exchange() {
    let refuse = |function: &str, data: &Value| function == "state::set" && reseeds(data);
    let (status, calls, turn) = finalize_with_a_queued_notification(refuse, true).await;
    assert_eq!(
        completions(&calls),
        [(json!("t1"), json!(false)), (json!("t1"), json!(true))]
    );
    let settled = &calls
        .iter()
        .rfind(|(function, _)| function == "harness::on-turn-completed")
        .unwrap()
        .1;
    assert_eq!(settled["status"], "failed", "{settled}");
    assert!(settled["result_error"].is_string(), "{settled}");
    assert_eq!(settled["result_error"], turn["result_error"], "{turn}");
    assert_eq!(settled["reason"], turn["result_error"], "{settled}");
    assert_eq!(turn["status"], "failed");
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
    assert!(turn.get("owes_completion").is_none(), "{turn}");
    assert!(!status.observing);
}

/// A store that also refuses the settling write gets no terminal completion
/// yet: the record keeps its promise for the orphan redrive to settle or
/// reseed, so the exchange never continues after a terminal completion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reseed_failure_whose_settle_write_fails_completes_nothing_yet() {
    let refuse =
        |function: &str, data: &Value| function == "state::set" && (reseeds(data) || settles(data));
    let (_, calls, turn) = finalize_with_a_queued_notification(refuse, false).await;
    assert_eq!(
        turn["continues"], true,
        "the settle write was refused: {turn}"
    );
    assert_eq!(completions(&calls), [(json!("t1"), json!(false))]);
}

/// A settle write that errors may still have landed, with `continues` gone: the
/// stored turn then owes its completion, and the next delivery of its step sends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settle_write_that_lands_despite_its_error_still_completes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LOST: AtomicBool = AtomicBool::new(false);
    fn refuse(function: &str, data: &Value) -> bool {
        function == "state::set"
            && (reseeds(data) || (settles(data) && !LOST.swap(true, Ordering::SeqCst)))
    }
    let hooks = json!({ "harness::on-turn-completed": {} });
    let ((after, step), calls, turn) = run_on_misleading_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        refuse,
        |function, data| function == "state::set" && settles(data),
        |deps| async move {
            finalize_t1_with_a_queued_notification(&deps, false).await;
            let cfg = deps.cfg().await;
            let after = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                .await
                .unwrap()
                .unwrap();
            (after, step_one(deps.clone()).await)
        },
    )
    .await;
    assert!(after.awaits_step(), "the settle landed: {after:?}");
    assert!(step.unwrap().skipped);
    assert_eq!(
        completions(&calls),
        [(json!("t1"), json!(false)), (json!("t1"), json!(true))]
    );
    assert_eq!(turn["turn_id"], "t1", "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
    assert!(turn.get("owes_completion").is_none(), "{turn}");
}

/// The process died after the finalize wrote `continues` and before its
/// reseed: the redelivered step seeds the turn that write promised.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_finished_step_redoes_the_reseed_its_finalize_never_reached() {
    for status in [TurnStatus::Completed, TurnStatus::Failed] {
        let ((result, report), calls, turn) =
            redeliver_finished(status, true, false, |_, _| false).await;
        assert!(result.unwrap().skipped);
        assert_ne!(turn["turn_id"], "t1", "{turn}");
        assert_eq!(turn["status"], "running", "{turn}");
        assert!(turn.get("continues").is_none(), "{turn}");
        assert!(
            calls
                .iter()
                .any(|(function, data)| function == "harness::turn" && reseeds(data)),
            "{calls:?}"
        );
        assert_eq!(report.status, TurnStatus::Running, "{report:?}");
    }
}

/// The redone reseed fails like a live one: the finished turn ends the
/// exchange instead of promising a turn nobody seeds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_finished_step_whose_reseed_fails_ends_the_exchange() {
    let refuse = |function: &str, data: &Value| function == "state::set" && reseeds(data);
    let ((result, report), calls, turn) =
        redeliver_finished(TurnStatus::Completed, true, false, refuse).await;
    assert!(result.unwrap().skipped);
    assert_eq!(completions(&calls), [(json!("t1"), json!(true))]);
    assert_eq!(turn["turn_id"], "t1");
    assert!(turn.get("continues").is_none(), "{turn}");
    assert!(!report.observing);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_finished_step_that_does_not_continue_is_only_dropped() {
    let ((result, _), calls, turn) =
        redeliver_finished(TurnStatus::Completed, false, false, |_, _| false).await;
    assert!(result.unwrap().skipped);
    assert_eq!(turn["turn_id"], "t1");
    assert!(completions(&calls).is_empty(), "{calls:?}");
    assert!(
        !calls
            .iter()
            .any(
                |(function, data)| (function == "harness::turn" || function == "state::set")
                    && reseeds(data)
            ),
        "{calls:?}"
    );
}

/// A stop that reaches the session between the crashed finalize and its
/// redelivery takes back the turn that finalize promised: the exchange ends as
/// a stop does, and the redelivery seeds nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_before_the_redelivery_takes_back_the_promised_turn() {
    for (status, ended) in [
        (TurnStatus::Completed, "cancelled"),
        (TurnStatus::Failed, "failed"),
    ] {
        let ((result, report), calls, turn) =
            redeliver_finished(status, true, true, |_, _| false).await;
        assert!(result.unwrap().skipped);
        assert_eq!(turn["turn_id"], "t1", "{turn}");
        assert_eq!(turn["status"], ended, "{turn}");
        assert!(turn.get("continues").is_none(), "{turn}");
        assert_eq!(turn["abort"], true, "{turn}");
        assert_eq!(turn["exchange_finished"], true, "{turn}");
        assert!(turn.get("owes_completion").is_none(), "{turn}");
        let completed: Vec<(Value, Value, Value)> = calls
            .iter()
            .filter(|(function, _)| function == "harness::on-turn-completed")
            .map(|(_, data)| {
                (
                    data["turn_id"].clone(),
                    data["status"].clone(),
                    data["terminal"].clone(),
                )
            })
            .collect();
        assert_eq!(completed, [(json!("t1"), json!(ended), json!(true))]);
        assert!(
            !calls
                .iter()
                .any(
                    |(function, data)| (function == "harness::turn" || function == "state::set")
                        && reseeds(data)
                ),
            "{calls:?}"
        );
        assert!(!report.observing);
    }
}

/// A stop accepted on a running turn that finds it finished under the lock,
/// still promising a turn its finalize could not seed or settle, takes that
/// promise back: the redrive seeds nothing after the stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_finds_the_promise_under_the_lock_takes_it_back() {
    let hooks = json!({ "harness::on-turn-completed": {} });
    let ((stopped, result), calls, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        |_, _| false,
        |deps| async move {
            let cfg = deps.cfg().await;
            let guard = deps.locks.guard("s").await;
            let stopping = deps.clone();
            let stop = tokio::spawn(async move {
                let req = crate::functions::stop::StopRequest {
                    session_id: "s".into(),
                    turn_id: None,
                    quiet_deadlines: false,
                };
                crate::functions::stop::stop_one(&stopping, req).await
            });
            while !deps.cancels.is_fired("t1") {
                tokio::task::yield_now().await;
            }
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            record.continues = true;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            drop(guard);
            let stopped = stop.await.unwrap().unwrap();
            (stopped, step_one(deps).await)
        },
    )
    .await;
    assert!(stopped.stopping);
    result.unwrap();
    assert_eq!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "cancelled", "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
    assert_eq!(turn["abort"], true, "{turn}");
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(
        !calls
            .iter()
            .any(
                |(function, data)| (function == "harness::turn" || function == "state::set")
                    && reseeds(data)
            ),
        "{calls:?}"
    );
}

/// A stop whose write is refused ends nothing: the stored promise would
/// otherwise be redriven into a turn after the stop's terminal completion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cannot_take_back_the_promised_turn_ends_nothing() {
    let hooks = json!({ "harness::on-turn-completed": {} });
    let refuse = |function: &str, data: &Value| {
        function == "state::set"
            && data["scope"] == "harness_turn"
            && data["value"]["abort"] == true
    };
    let (stopped, calls, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        refuse,
        |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Failed;
            record.continues = true;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let req = crate::functions::stop::StopRequest {
                session_id: "s".into(),
                turn_id: None,
                quiet_deadlines: false,
            };
            crate::functions::stop::stop_one(&deps, req).await
        },
    )
    .await;
    assert!(stopped.is_err());
    assert!(completions(&calls).is_empty(), "{calls:?}");
    assert_eq!(turn["continues"], true, "{turn}");
}

/// A stop that took back the promised turn and then failed to end the exchange
/// leaves the turn owing its completion: the redrive's step sends it, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cannot_end_the_exchange_leaves_its_completion_owed() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LISTED: AtomicBool = AtomicBool::new(false);
    static CANCELLED: AtomicBool = AtomicBool::new(false);
    fn observer_list(function: &str, data: &Value) -> bool {
        function == "harness::state::list"
            && data["scope"] == crate::state::BINDING_SCOPE
            && !LISTED.swap(true, Ordering::SeqCst)
    }
    fn cancel_write(function: &str, data: &Value) -> bool {
        function == "state::set"
            && data["scope"] == "harness_turn"
            && data["value"]["status"] == "cancelled"
            && !CANCELLED.swap(true, Ordering::SeqCst)
    }
    let faults: [fn(&str, &Value) -> bool; 2] = [observer_list, cancel_write];
    for refuse in faults {
        let hooks = json!({ "harness::on-turn-completed": {} });
        let ((stopped, after, steps), calls, turn) = run_on_faulty_engine(
            json!({}),
            json!([]),
            None,
            hooks,
            refuse,
            |deps| async move {
                let cfg = deps.cfg().await;
                let mut record =
                    crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                        .await
                        .unwrap()
                        .unwrap();
                record.status = TurnStatus::Completed;
                record.continues = true;
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                    .await
                    .unwrap();
                let req = crate::functions::stop::StopRequest {
                    session_id: "s".into(),
                    turn_id: None,
                    quiet_deadlines: false,
                };
                let stopped = crate::functions::stop::stop_one(&deps, req).await;
                let after =
                    crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                        .await
                        .unwrap()
                        .unwrap();
                let first = step_one(deps.clone()).await;
                (stopped, after, [first, step_one(deps.clone()).await])
            },
        )
        .await;
        assert!(stopped.is_err());
        assert!(after.abort && !after.continues, "{after:?}");
        assert!(after.awaits_step(), "{after:?}");
        assert!(crate::inflight::is_orphan_candidate(
            &after,
            false,
            AgentMessage::now_ms()
        ));
        for step in steps {
            assert!(step.unwrap().skipped);
        }
        assert_eq!(turn["turn_id"], "t1", "{turn}");
        assert_eq!(turn["status"], "cancelled", "{turn}");
        assert_eq!(turn["exchange_finished"], true, "{turn}");
        assert!(turn.get("continues").is_none(), "{turn}");
        assert!(turn.get("owes_completion").is_none(), "{turn}");
        let completed: Vec<(Value, Value)> = calls
            .iter()
            .filter(|(function, _)| function == "harness::on-turn-completed")
            .map(|(_, data)| (data["status"].clone(), data["terminal"].clone()))
            .collect();
        assert_eq!(completed, [(json!("cancelled"), json!(true))]);
        assert_eq!(completions(&calls), [(json!("t1"), json!(true))]);
        assert!(
            !calls
                .iter()
                .any(
                    |(function, data)| (function == "harness::turn" || function == "state::set")
                        && reseeds(data)
                ),
            "{calls:?}"
        );
    }
}

/// On the live finalize path the reseed holds the session lock with the
/// terminal write, so a stop that read the finished turn first finds the turn
/// it seeded once it gets the lock: that turn is the one it came for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_waited_out_the_reseed_stops_the_turn_it_seeded() {
    let (outcome, calls, turn) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            let mut reseeded = record.clone();
            reseeded.turn_id = "t2".into();
            record.status = TurnStatus::Completed;
            record.continues = true;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let guard = deps.locks.guard("s").await;
            let stopping = tokio::spawn({
                let deps = deps.clone();
                async move {
                    let req = crate::functions::stop::StopRequest {
                        session_id: "s".into(),
                        turn_id: None,
                        quiet_deadlines: true,
                    };
                    crate::functions::stop::stop_one(&deps, req).await
                }
            });
            tokio::time::sleep(Duration::from_millis(200)).await;
            crate::state::put_turn(&deps.iii, &reseeded, cfg.session_timeout_ms)
                .await
                .unwrap();
            drop(guard);
            stopping.await.unwrap().unwrap()
        })
        .await;
    assert!(outcome.stopping);
    assert_eq!(turn["turn_id"], "t2", "{turn}");
    assert_eq!(turn["abort"], true, "{turn}");
    let finished = calls
        .iter()
        .position(|(function, data)| {
            function == "state::set"
                && data["scope"] == "harness_turn"
                && data["value"]["continues"] == true
        })
        .unwrap();
    let seeded = calls
        .iter()
        .position(|(function, data)| {
            function == "state::set"
                && data["scope"] == "harness_turn"
                && data["value"]["turn_id"] == "t2"
        })
        .unwrap();
    assert!(
        calls[finished..seeded]
            .iter()
            .any(|(function, data)| function.ends_with("state::get")
                && data["scope"] == "harness_turn"),
        "the stop read the finished turn before the reseed: {calls:?}"
    );
}

/// A stopped turn ended promising the turn of a message sent after the stop,
/// and a second stop came while it ended: that one is about the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_stop_while_the_first_turn_ends_takes_its_promise_back() {
    for (second_stop, seeded) in [(None, true), (Some(3), false)] {
        let (_, calls, turn) =
            run_on_fake_engine(json!({}), json!([]), None, json!({}), |deps| async move {
                let cfg = deps.cfg().await;
                let mut record =
                    crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                        .await
                        .unwrap()
                        .unwrap();
                record.status = TurnStatus::Cancelled;
                record.abort = true;
                record.continues = true;
                (record.stopped_at, record.written_at) = (Some(1), Some(2));
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                    .await
                    .unwrap();
                if let Some(asked_at) = second_stop {
                    deps.cancels.stop("t1", asked_at);
                }
                answer_after_stop(&deps, &mut record, cfg.session_timeout_ms).await;
            })
            .await;
        let reseeded = calls
            .iter()
            .any(|(function, data)| function == "harness::turn" && reseeds(data));
        assert_eq!(reseeded, seeded, "{calls:?}");
        assert_eq!(turn["turn_id"] != "t1", seeded, "{turn}");
        assert!(turn.get("continues").is_none(), "{turn}");
    }
}

/// A store that fails the settling re-read after the reseed failed leaves the
/// redelivery unacknowledged: it is the only delivery that can still finish the
/// promised turn, so its retry does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_finished_step_retries_when_settlement_cannot_reread_the_turn() {
    use std::sync::atomic::{AtomicU8, Ordering};
    // 0: refuse the reseed's write, then 1: refuse turn reads, 2: refuse nothing.
    static STAGE: AtomicU8 = AtomicU8::new(0);
    fn refuse(function: &str, data: &Value) -> bool {
        match STAGE.load(Ordering::SeqCst) {
            0 if function == "state::set" && reseeds(data) => {
                STAGE.store(1, Ordering::SeqCst);
                true
            }
            1 => function.ends_with("state::get") && data["scope"] == "harness_turn",
            _ => false,
        }
    }
    let hooks = json!({ "harness::on-turn-completed": {} });
    let ((first, settled, second), calls, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        refuse,
        |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            record.continues = true;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let first = step_one(deps.clone()).await;
            STAGE.store(2, Ordering::SeqCst);
            let settled = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                .await
                .unwrap()
                .unwrap();
            let second = step_one(deps.clone()).await;
            (first, settled, second)
        },
    )
    .await;
    assert!(first.is_err(), "{first:?}");
    assert!(settled.continues, "nothing settled over the failed read");
    assert!(completions(&calls).is_empty(), "{calls:?}");
    assert!(second.unwrap().skipped);
    assert_ne!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "running", "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
}

/// A finished turn left promising a reseed, with no redelivery coming, is an
/// orphan: the redrive re-enqueues its step and that step seeds the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_orphan_redrive_redelivers_a_finished_turn_that_still_promises_one() {
    let hooks = json!({ "harness::on-turn-completed": {} });
    let ((redriven, step), calls, turn) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            record.continues = true;
            record.updated_at = 1;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let redriven = crate::inflight::redrive_orphans(&deps).await.unwrap();
            (redriven, step_one(deps.clone()).await)
        })
        .await;
    assert_eq!(redriven, 1, "{calls:?}");
    assert!(
        calls
            .iter()
            .any(|(function, data)| function == "harness::turn"
                && data["turn_id"] == "t1"
                && data["step"] == 1),
        "{calls:?}"
    );
    assert!(step.unwrap().skipped);
    assert_ne!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "running", "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
}

/// A prompt body the store failed to read is not lost: the redelivery fails
/// without settling, and its retry reloads the prompt and seeds the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_finished_step_retries_when_its_prompt_cannot_be_read() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static REFUSING: AtomicBool = AtomicBool::new(true);
    fn refuse(function: &str, data: &Value) -> bool {
        REFUSING.load(Ordering::SeqCst)
            && function == "state::get"
            && data["scope"] == crate::state::PROMPT_SCOPE
    }
    let hooks = json!({ "harness::on-turn-completed": {} });
    let ((first, settled, second), calls, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        refuse,
        |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            record.continues = true;
            // The body as another harness process (or this one before a
            // restart) stored it: no process cache answers for the store.
            let prompt = "a_redelivered_finished_step_retries_when_its_prompt_cannot_be_read";
            let digest = crate::state::prompt_digest(prompt);
            let body = json!({ "body": prompt, "created_at": 1 });
            let at = crate::state::PROMPT_SCOPE;
            crate::state::state_set(&deps.iii, at, &digest, body, cfg.session_timeout_ms)
                .await
                .unwrap();
            record.options.system_prompt_ref = Some(digest);
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let first = step_one(deps.clone()).await;
            let settled = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                .await
                .unwrap()
                .unwrap();
            REFUSING.store(false, Ordering::SeqCst);
            let second = step_one(deps.clone()).await;
            (first, settled, second)
        },
    )
    .await;
    assert!(first.is_err(), "{first:?}");
    assert!(settled.continues, "nothing settled over the failed read");
    assert!(completions(&calls).is_empty(), "{calls:?}");
    assert!(second.unwrap().skipped);
    assert_ne!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "running", "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
}

/// Any stop takes back the promised turn, quiet or not. With an observer left
/// the exchange is not over: the stop only records the abort, ends nothing, and
/// still keeps the redelivery from seeding the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_with_an_observer_left_takes_back_the_promised_turn_and_ends_nothing() {
    let hooks = json!({ "harness::on-turn-completed": {} });
    let ((stopping, result), calls, turn) =
        run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            record.continues = true;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let observer = json!({"id": "w", "owner": {"session_id": "s"},
                "target": {"function_id": crate::functions::SEND_ID},
                "lifecycle": {"once": true}, "created_at": 1});
            crate::state::state_set(
                &deps.iii,
                crate::state::BINDING_SCOPE,
                "w",
                observer,
                cfg.session_timeout_ms,
            )
            .await
            .unwrap();
            let req = crate::functions::stop::StopRequest {
                session_id: "s".into(),
                turn_id: None,
                quiet_deadlines: false,
            };
            let outcome = crate::functions::stop::stop_one(&deps, req).await.unwrap();
            (outcome.stopping, step_one(deps.clone()).await)
        })
        .await;
    assert!(stopping);
    assert!(result.unwrap().skipped);
    assert_eq!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "completed", "{turn}");
    assert!(turn.get("continues").is_none(), "{turn}");
    assert_eq!(turn["abort"], true, "{turn}");
    assert_ne!(turn["exchange_finished"], true, "{turn}");
    assert!(turn.get("owes_completion").is_none(), "{turn}");
    assert!(completions(&calls).is_empty(), "{calls:?}");
    assert!(
        !calls
            .iter()
            .any(
                |(function, data)| (function == "harness::turn" || function == "state::set")
                    && reseeds(data)
            ),
        "{calls:?}"
    );
}

/// Store `t1` finished with `status` and `continues`, as a finalize leaves it
/// when the process dies before its reseed, then (after a quiet session stop
/// when `stop`) deliver its step 1 again, refusing every engine call `refuse`
/// matches. Returns the step outcome and the status after it, the engine calls
/// and the stored turn.
async fn redeliver_finished(
    status: TurnStatus,
    continues: bool,
    stop: bool,
    refuse: fn(&str, &Value) -> bool,
) -> (
    (
        Result<TurnStepResult, HarnessError>,
        crate::functions::status::StatusReport,
    ),
    Vec<(String, Value)>,
    Value,
) {
    let hooks = json!({ "harness::on-turn-completed": {} });
    run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        refuse,
        |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = status;
            record.continues = continues;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            if stop {
                let req = crate::functions::stop::StopRequest {
                    session_id: "s".into(),
                    turn_id: None,
                    quiet_deadlines: true,
                };
                let outcome = crate::functions::stop::stop_one(&deps, req).await.unwrap();
                assert!(outcome.stopping);
            }
            let result = step_one(deps.clone()).await;
            let req = crate::functions::status::StatusRequest {
                session_id: "s".into(),
                verbose: false,
            };
            let report = crate::functions::status::handle(&deps, req)
                .await
                .unwrap()
                .unwrap();
            (result, report)
        },
    )
    .await
}

// Prevents: an agent reading Claude Code's own sign-in words ("Please run
// /login") in harness::status of a turn on the Claude Code provider, while
// another provider's error stays as it is.
#[tokio::test]
async fn the_status_of_a_claude_code_turn_never_carries_its_sign_in_words() {
    let ((claude_code, other), _, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        |_, _| false,
        |deps| async move {
            let cfg = deps.cfg().await;
            let mut statuses = Vec::new();
            for provider in ["claude-code", "anthropic"] {
                let mut record =
                    crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                        .await
                        .unwrap()
                        .unwrap();
                record.status = TurnStatus::Failed;
                record.options.provider = Some(provider.into());
                record.result_error = Some("Not logged in · Please run /login".into());
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                    .await
                    .unwrap();
                let req = crate::functions::status::StatusRequest {
                    session_id: "s".into(),
                    verbose: true,
                };
                let report = crate::functions::status::handle(&deps, req)
                    .await
                    .unwrap()
                    .unwrap();
                statuses.push(report.result_error);
            }
            (statuses[0].clone(), statuses[1].clone())
        },
    )
    .await;
    assert_eq!(
        claude_code.as_deref(),
        Some(crate::child_report::CLAUDE_CODE_SIGN_IN)
    );
    assert_eq!(other.as_deref(), Some("Not logged in · Please run /login"));
}

/// Whether an engine call is made for a turn other than `t1`: a reseed's.
fn reseeds(data: &Value) -> bool {
    data["value"]["turn_id"]
        .as_str()
        .or(data["turn_id"].as_str())
        .is_some_and(|id| id != "t1")
}

/// Finalize `t1` with a notification queued, completed or `failed`, refusing every
/// engine call `refuse` matches; returns the status after it, the engine
/// calls and the stored turn.
async fn finalize_with_a_queued_notification(
    refuse: fn(&str, &Value) -> bool,
    failed: bool,
) -> (
    crate::functions::status::StatusReport,
    Vec<(String, Value)>,
    Value,
) {
    let hooks = json!({ "harness::on-turn-completed": {} });
    run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        refuse,
        |deps| async move {
            finalize_t1_with_a_queued_notification(&deps, failed).await;
            let req = crate::functions::status::StatusRequest {
                session_id: "s".into(),
                verbose: false,
            };
            crate::functions::status::handle(&deps, req)
                .await
                .unwrap()
                .unwrap()
        },
    )
    .await
}

async fn finalize_t1_with_a_queued_notification(deps: &Deps, failed: bool) {
    let finalized = finalize_t1_after_queueing_a_notification(deps, failed).await;
    assert!(finalized.unwrap().status.is_terminal());
}

/// Queue a notification for `s`, then finalize `t1` completed or `failed`; returns
/// what the finalize returned.
async fn finalize_t1_after_queueing_a_notification(
    deps: &Deps,
    failed: bool,
) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let notice = crate::state::QueuedMessage {
        id: "q_notice".into(),
        session_id: "s".into(),
        message: AgentMessage::user_text("[notification] fired"),
        entry_id: "e_fire_sub_1".into(),
        origin: Some(json!({ "notification": true, "binding": "sub" })),
        voice: None,
        queued_at: 1,
        channel: None,
        written_at: None,
        turn_opts: None,
    };
    crate::state::enqueue_message(&deps.iii, &notice, cfg.session_timeout_ms)
        .await
        .unwrap();
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    let session = deps.session().await;
    if failed {
        finalize_failed(deps, &session, &mut record, "boom", INTERNAL_FAILURE).await
    } else {
        finalize_completed(deps, &session, &mut record, None).await
    }
}

/// Whether an engine call writes `t1` failed and continuing: the terminal
/// write of a failed turn whose finalize drained a queued notification.
fn writes_t1_failed(function: &str, data: &Value) -> bool {
    function == "state::set"
        && data["scope"] == "harness_turn"
        && data["value"]["turn_id"] == "t1"
        && data["value"]["status"] == "failed"
        && data["value"]["continues"] == true
}

/// The reply of a call whose caller gave up waiting.
fn timed_out() -> Value {
    json!({"code": "TIMEOUT", "message": "invocation timed out"})
}

/// Finalize `t1` failed with a notification queued, on an engine whose failed-turn
/// write of `t1` (the write and its retry) answers `refused_with`, stored all
/// the same when `lands`. Returns what the finalize returned, the engine
/// calls and the stored turn.
async fn finalize_failed_with_its_write_refused(
    lands: bool,
    refused_with: Value,
) -> (
    Result<TurnStepResult, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    let landing: fn(&str, &Value) -> bool = if lands {
        writes_t1_failed
    } else {
        |_, _| false
    };
    let hooks = json!({ "harness::on-turn-completed": {} });
    run_on_engine_refusing_with(
        json!({}),
        json!([]),
        None,
        hooks,
        writes_t1_failed,
        landing,
        refused_with,
        None,
        |deps| async move { finalize_t1_after_queueing_a_notification(&deps, true).await },
    )
    .await
}

/// `status` of every `harness::on-turn-completed` for `t1`, in order.
fn t1_completion_statuses(calls: &[(String, Value)]) -> Vec<Value> {
    calls
        .iter()
        .filter(|(function, data)| {
            function == "harness::on-turn-completed" && data["turn_id"] == "t1"
        })
        .map(|(_, data)| data["status"].clone())
        .collect()
}

/// Whether the finalize started the turn its queued notification asked for.
fn started_a_queued_turn(calls: &[(String, Value)], turn: &Value) -> bool {
    turn["turn_id"] != "t1"
        && calls
            .iter()
            .any(|(function, data)| function == "harness::turn" && reseeds(data))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_ack_failed_write_ends_the_step_failed() {
    let (finalized, calls, _) = finalize_failed_with_its_write_refused(true, timed_out()).await;
    assert_eq!(
        calls
            .iter()
            .filter(|(function, data)| writes_t1_failed(function, data))
            .count(),
        2,
        "the write and its retry both time out: {calls:?}"
    );
    let step = finalized.expect("a stored failed turn ends the step");
    assert_eq!(step.status, TurnStatus::Failed);
    assert!(!step.skipped);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_ack_failed_write_publishes_the_failed_turn() {
    let (_, calls, _) = finalize_failed_with_its_write_refused(true, timed_out()).await;
    assert_eq!(t1_completion_statuses(&calls), [json!("failed")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_ack_failed_write_starts_the_queued_turn() {
    let (_, calls, turn) = finalize_failed_with_its_write_refused(true, timed_out()).await;
    assert!(started_a_queued_turn(&calls, &turn), "{turn} {calls:?}");
    assert_eq!(turn["status"], "running", "{turn}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unlanded_failed_write_keeps_the_timeout_error() {
    let (finalized, calls, turn) = finalize_failed_with_its_write_refused(false, timed_out()).await;
    let error = finalized.expect_err("a write that did not land fails the finalize");
    let text = error.to_string();
    assert!(text.contains("state::set harness_turn/s"), "{text}");
    assert!(text.contains("invocation timed out"), "{text}");
    assert!(t1_completion_statuses(&calls).is_empty(), "{calls:?}");
    assert!(!started_a_queued_turn(&calls, &turn), "{turn} {calls:?}");
    assert_eq!(turn["turn_id"], "t1", "{turn}");
    assert_eq!(turn["status"], "running", "{turn}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_write_with_a_non_timeout_reply_keeps_the_error() {
    let (finalized, calls, turn) = finalize_failed_with_its_write_refused(true, store_busy()).await;
    let error = finalized.expect_err("a rejected write fails the finalize");
    assert!(error.to_string().contains("store busy"), "{error}");
    let refused = calls
        .iter()
        .rposition(|(function, data)| writes_t1_failed(function, data))
        .expect("the failed turn is written");
    assert_eq!(
        calls
            .iter()
            .filter(|(function, data)| writes_t1_failed(function, data))
            .count(),
        1,
        "a rejection is not retried: {calls:?}"
    );
    assert!(
        !calls[refused..].iter().any(|(function, data)| {
            (function == "state::get" || function == "harness::state::get")
                && data["scope"] == "harness_turn"
        }),
        "nothing is read back: {calls:?}"
    );
    assert_eq!(turn["status"], "failed", "the write landed: {turn}");
    assert!(t1_completion_statuses(&calls).is_empty(), "{calls:?}");
}

/// Whether an engine call writes `t1` settled: completed, no longer continuing.
fn settles(data: &Value) -> bool {
    data["scope"] == "harness_turn"
        && data["value"]["turn_id"] == "t1"
        && data["value"]["status"] == "completed"
        && data["value"].get("continues").is_none()
}

/// `(turn_id, terminal)` of every `harness::on-turn-completed`, in order.
fn completions(calls: &[(String, Value)]) -> Vec<(Value, Value)> {
    calls
        .iter()
        .filter(|(function, _)| function == "harness::on-turn-completed")
        .map(|(_, data)| (data["turn_id"].clone(), data["terminal"].clone()))
        .collect()
}

/// `continues` alone keeps `observing` up once the observer's record is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_reports_observing_on_a_finished_turn_that_continues() {
    let (expects, _, _) =
        run_on_fake_engine(json!({}), json!([]), None, json!({}), |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            let mut expects = Vec::new();
            for continues in [true, false] {
                record.continues = continues;
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                    .await
                    .unwrap();
                let req = crate::functions::status::StatusRequest {
                    session_id: "s".into(),
                    verbose: false,
                };
                let report = crate::functions::status::handle(&deps, req).await.unwrap();
                expects.push(report.unwrap().observing);
            }
            expects
        })
        .await;
    assert_eq!(expects, [true, false], "no binding is stored");
}

/// An observer that seeds the next turn and retires between the turn read and
/// the observers read leaves no observer row: the newer turn must win, not the stale one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_does_not_call_final_a_turn_an_observer_replaced_under_the_read() {
    let seeded = json!({
        "session_id": "s", "turn_id": "t2", "status": "running",
        "step": 0, "turn_count": 3, "depth": 0,
        "options": {"model": "fake", "max_turns": 16},
        "created_at": 5, "updated_at": 5
    });
    let hooks = json!({ "turn_seeded_by_an_observer": seeded });
    let (report, _, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
        let cfg = deps.cfg().await;
        let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
            .await
            .unwrap()
            .unwrap();
        record.status = TurnStatus::Completed;
        record.continues = false;
        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
            .await
            .unwrap();
        let req = crate::functions::status::StatusRequest {
            session_id: "s".into(),
            verbose: false,
        };
        crate::functions::status::handle(&deps, req)
            .await
            .unwrap()
            .unwrap()
    })
    .await;
    assert_eq!(report.turn_id.as_deref(), Some("t2"));
    assert_eq!(report.status, TurnStatus::Running);
}

/// A late queue drain marks the same turn as continuing under the read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_does_not_call_final_a_turn_a_queue_drain_continued_under_the_read() {
    let continued = json!({
        "session_id": "s", "turn_id": "t1", "status": "completed", "continues": true,
        "step": 0, "turn_count": 3, "depth": 0,
        "options": {"model": "fake", "max_turns": 16},
        "created_at": 5, "updated_at": 5
    });
    let hooks = json!({ "turn_seeded_by_an_observer": continued });
    let (report, _, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, |deps| async move {
        let cfg = deps.cfg().await;
        let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(record.turn_id, "t1");
        record.status = TurnStatus::Completed;
        record.continues = false;
        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
            .await
            .unwrap();
        let req = crate::functions::status::StatusRequest {
            session_id: "s".into(),
            verbose: false,
        };
        crate::functions::status::handle(&deps, req)
            .await
            .unwrap()
            .unwrap()
    })
    .await;
    assert_eq!(report.turn_id.as_deref(), Some("t1"));
    assert!(report.observing);
}

/// A failed re-check keeps the first read's answer and fails closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_keeps_the_first_read_when_the_turn_re_read_fails() {
    static OBSERVERS_READ: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    fn after_observers_read(function: &str, data: &Value) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        if function == "harness::state::list" && data["scope"] == crate::state::BINDING_SCOPE {
            OBSERVERS_READ.store(true, SeqCst);
        }
        OBSERVERS_READ.load(SeqCst)
            && function.ends_with("state::get")
            && data["scope"] == "harness_turn"
    }
    let (report, _, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        None,
        json!({}),
        after_observers_read,
        |deps| async move {
            let cfg = deps.cfg().await;
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.status = TurnStatus::Completed;
            record.continues = false;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            let req = crate::functions::status::StatusRequest {
                session_id: "s".into(),
                verbose: false,
            };
            crate::functions::status::handle(&deps, req)
                .await
                .unwrap()
                .unwrap()
        },
    )
    .await;
    assert_eq!(report.turn_id.as_deref(), Some("t1"));
    assert_eq!(report.status, TurnStatus::Completed);
    assert!(report.observing, "an unconfirmed final answer fails closed");
}

/// The ide's post_call answer after a `git worktree add`: move the session to
/// `root`.
fn moves_to(root: &str) -> Value {
    json!({"harness::hook::on-post-call": {"decision": "continue",
        "target": "shell::turns::on-post-call",
        "mutations": {"fs_scope": {"root": root}}}})
}

/// A reply calling `shell::exec` (`call_wt`) then `coder::read-file`
/// (`call_next`), after a `call_held` already held when `held`.
fn worktree_reply(held: bool) -> Value {
    let call = |id: &str, function: &str| {
        json!({"type": "function_call", "id": id, "function_id": "agent_call",
            "arguments": {"function": function, "payload": {}}})
    };
    let mut content = vec![
        call("call_wt", "shell::exec"),
        call("call_next", "coder::read-file"),
    ];
    if held {
        content.insert(0, call("call_held", "shell::exec"));
    }
    json!({"role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1}, "content": content})
}

/// Store `t1` rooted at `root` (unscoped when `None`).
async fn root_turn(deps: &Deps, root: Option<&str>) {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    if let Some(root) = root {
        record.options.set_filesystem_root(root);
    }
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
}

/// Run step 1 of `t1` rooted at `root` under `boundary`.
async fn step_rooted(
    root: Option<&'static str>,
    boundary: crate::filesystem_scope::BoundaryMode,
    checkpoints: Value,
    reply: Value,
    hooks: Value,
) -> (
    Result<TurnStepResult, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    run_on_fake_engine(
        checkpoints,
        json!([]),
        Some(reply),
        hooks,
        |deps| async move {
            let cfg = deps.cfg().await;
            *deps.config.write().await = Arc::new(crate::config::WorkerConfig {
                filesystem_boundary: boundary,
                ..(*cfg).clone()
            });
            root_turn(&deps, root).await;
            step_one(deps).await
        },
    )
    .await
}

/// The `fs_scope` stamped on the first call to `function`.
fn stamped<'a>(calls: &'a [(String, Value)], function: &str) -> &'a Value {
    let (_, data) = calls.iter().find(|(f, _)| f == function).unwrap();
    &data["fs_scope"]
}

/// The `session::set-meta` writes, in order.
fn meta_writes(calls: &[(String, Value)]) -> Vec<&Value> {
    calls
        .iter()
        .filter(|(f, _)| f == "session::set-meta")
        .map(|(_, data)| data)
        .collect()
}

/// A root the ide reports re-stamps the step's next call and the record, and
/// reaches the session metadata with the root it left once the record is
/// stored, merged into what the ADE stored there. Under `workspace` a
/// worktree outside the root and grants is followed too: the exec that
/// created it could already write there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_the_ide_reports_moves_the_session() {
    use crate::filesystem_scope::BoundaryMode;
    for (mode, boundary) in [
        (BoundaryMode::ConfiguredRoots, "configured_roots"),
        (BoundaryMode::Workspace, "workspace"),
    ] {
        // The ADE's own metadata (`metadataFor`): every other key survives.
        let mut hooks = moves_to("/repo.feat");
        hooks["session::get"] = json!({"meta": {"session_id": "s", "metadata": {
            "surface": "console", "model": "fake", "fs_scope": {"root": "/repo"}}}});
        let (result, calls, turn) =
            step_rooted(Some("/repo"), mode, json!({}), worktree_reply(false), hooks).await;
        assert_eq!(result.unwrap().next_step, Some(2));
        let scope = |root: &str| json!({"root": root, "grants": [], "boundary": boundary});
        assert_eq!(stamped(&calls, "shell::exec"), &scope("/repo"));
        assert_eq!(stamped(&calls, "coder::read-file"), &scope("/repo.feat"));
        assert_eq!(
            turn["options"]["metadata"]["fs_scope"],
            json!({"root": "/repo.feat"})
        );
        assert_eq!(
            meta_writes(&calls),
            [
                &json!({"session_id": "s", "metadata": {"surface": "console", "model": "fake",
                "fs_scope": {"root": "/repo.feat", "moved_from": "/repo"}}})
            ],
            "one mirror: the next call's equal root moves nothing"
        );
        let stored = calls.iter().position(|(f, data)| {
            f == "state::set"
                && data["value"]["options"]["metadata"]["fs_scope"]["root"] == "/repo.feat"
        });
        let mirrored = calls.iter().position(|(f, _)| f == "session::set-meta");
        assert!(
            stored.unwrap() < mirrored.unwrap(),
            "record first, mirror second"
        );
    }
}

/// A session that asked for the narrow boundary
/// (`metadata.fs_scope.boundary: "workspace"`) gets it on a stack whose own
/// boundary is the worker's configured roots (no approval-gate), and keeps it
/// when its folder moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_held_to_its_folder_is_stamped_workspace_without_approval_gate() {
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(worktree_reply(false)),
        moves_to("/repo.feat"),
        |deps| async move {
            let cfg = deps.cfg().await;
            *deps.config.write().await = Arc::new(crate::config::WorkerConfig {
                filesystem_boundary: crate::filesystem_scope::BoundaryMode::ConfiguredRoots,
                ..(*cfg).clone()
            });
            let mut record =
                crate::state::get_turn_unhydrated(&deps.iii, "s", cfg.session_timeout_ms)
                    .await
                    .unwrap()
                    .unwrap();
            record.options.metadata =
                Some(json!({"fs_scope": {"root": "/repo", "boundary": "workspace"}}));
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            step_one(deps).await
        },
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2));
    let scope = |root: &str| json!({"root": root, "grants": [], "boundary": "workspace"});
    assert_eq!(stamped(&calls, "shell::exec"), &scope("/repo"));
    assert_eq!(stamped(&calls, "coder::read-file"), &scope("/repo.feat"));
    assert_eq!(
        turn["options"]["metadata"]["fs_scope"],
        json!({"root": "/repo.feat", "boundary": "workspace"})
    );
}

/// What it may not call is refused in the words of the person in the chat, who
/// asked for it, and never runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_held_to_its_folder_says_what_does_change_it() {
    let (result, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(worktree_reply(false)),
        json!({"turn_functions": {"allow": ["coder::read-file"], "deny": [], "expose": "agent_call"}}),
        |deps| async move {
            let timeout = deps.cfg().await.session_timeout_ms;
            let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", timeout)
                .await
                .unwrap()
                .unwrap();
            record.options.metadata =
                Some(json!({"fs_scope": {"root": "/repo", "boundary": "workspace"}}));
            crate::state::put_turn(&deps.iii, &record, timeout)
                .await
                .unwrap();
            step_one(deps).await
        },
    )
    .await;
    result.unwrap();
    assert!(calls.iter().all(|(function, _)| function != "shell::exec"));
    let told: Vec<String> = calls
        .iter()
        .filter(|(function, _)| function == "session::append")
        .map(|(_, data)| data.to_string())
        .filter(|text| text.contains("policy_denied"))
        .collect();
    assert_eq!(told.len(), 1, "{calls:?}");
    assert!(
        told[0].contains("Open a new chat to change things."),
        "{told:?}"
    );
}

/// No move on a failed call, on an unscoped session, or while another call of
/// the turn awaits approval; the last one tells the model why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worktree_report_moves_nothing_on_a_failure_an_unscoped_session_or_a_held_sibling() {
    let mut failed = moves_to("/repo.feat");
    failed["harness::hook::on-post-call"]["mutations"]["is_error"] = json!(true);
    let held = json!({"call_held": {"state": "pending", "function_id": "shell::exec",
        "held_by": "test::gate", "held_arguments": {}}});
    for (root, checkpoints, hooks) in [
        (Some("/repo"), json!({}), failed),
        (None, json!({}), moves_to("/repo.feat")),
        (Some("/repo"), held, moves_to("/repo.feat")),
    ] {
        let sibling_held = !checkpoints.as_object().unwrap().is_empty();
        let (_, calls, turn) = step_rooted(
            root,
            crate::filesystem_scope::BoundaryMode::ConfiguredRoots,
            checkpoints,
            worktree_reply(sibling_held),
            hooks,
        )
        .await;
        let root = root.map_or(Value::Null, |root| json!(root));
        assert_eq!(turn["options"]["metadata"]["fs_scope"]["root"], root);
        assert_eq!(stamped(&calls, "coder::read-file")["root"], root);
        assert!(meta_writes(&calls).is_empty(), "{calls:?}");
        let told = calls.iter().any(|(f, data)| {
            f == "session::append"
                && data.to_string().contains("call_wt")
                && data
                    .to_string()
                    .contains("did not move to /repo.feat: another call of this turn")
        });
        assert_eq!(told, sibling_held, "{calls:?}");
    }
}

/// An approved `git worktree add` follows on release.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_worktree_add_moves_the_session() {
    let held = json!({"call_wt": {"state": "pending", "function_id": "shell::exec",
        "held_by": "test::gate", "held_arguments": {}}});
    let (result, calls, turn) = run_on_fake_engine(
        held,
        json!([]),
        None,
        moves_to("/repo.feat"),
        |deps| async move {
            root_turn(&deps, Some("/repo")).await;
            crate::deferred::resolve(&deps, resolve_request("call_wt", "execute")).await
        },
    )
    .await;
    assert!(result.unwrap().turn_resumed);
    assert_eq!(stamped(&calls, "shell::exec")["root"], "/repo");
    assert_eq!(
        turn["options"]["metadata"]["fs_scope"]["root"],
        "/repo.feat"
    );
    assert_eq!(
        meta_writes(&calls),
        [&json!({"session_id": "s",
            "metadata": {"fs_scope": {"root": "/repo.feat", "moved_from": "/repo"}}})]
    );
}

/// A released move is mirrored even when its next step cannot be queued: the
/// record already holds the new root and a retried resolve finds the call
/// settled, so nothing else would mirror it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_released_move_is_mirrored_when_the_next_step_cannot_be_queued() {
    let held = json!({"call_wt": {"state": "pending", "function_id": "shell::exec",
        "held_by": "test::gate", "held_arguments": {}}});
    let (result, calls, turn) = run_on_faulty_engine(
        held,
        json!([]),
        None,
        moves_to("/repo.feat"),
        |f, _| f == "harness::turn",
        |deps| async move {
            root_turn(&deps, Some("/repo")).await;
            crate::deferred::resolve(&deps, resolve_request("call_wt", "execute")).await
        },
    )
    .await;
    assert!(result.is_err(), "{result:?}");
    assert_eq!(
        turn["options"]["metadata"]["fs_scope"]["root"],
        "/repo.feat"
    );
    assert_eq!(turn["calls"]["call_wt"]["state"], "done");
    assert_eq!(
        meta_writes(&calls),
        [&json!({"session_id": "s",
            "metadata": {"fs_scope": {"root": "/repo.feat", "moved_from": "/repo"}}})]
    );
}

/// A folder granted for the session is stamped only on a call in the implicit
/// namespace; the root goes with every call, and a release in another
/// namespace carries only the grants of that release.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_in_another_namespace_carries_no_session_folder_grant() {
    let granted = json!({"harness_filesystem_grants": {"roots": ["/granted"]}});
    let call = |id: &str, namespace: Option<&str>| {
        let mut call = json!({"type": "function_call", "id": id, "function_id": "agent_call",
            "arguments": {"function": "shell::exec", "payload": {}}});
        if let Some(namespace) = namespace {
            call["arguments"]["namespace"] = json!(namespace);
        }
        call
    };
    let mut reply = worktree_reply(false);
    reply["content"] = json!([call("call_own", None), call("call_zz", Some("zz-a"))]);
    let (_, calls, _) = step_rooted(
        Some("/repo"),
        crate::filesystem_scope::BoundaryMode::Auto,
        json!({}),
        reply,
        granted.clone(),
    )
    .await;
    let stamps: Vec<&Value> = calls
        .iter()
        .filter(|(f, _)| f == "shell::exec")
        .map(|(_, data)| &data["fs_scope"])
        .collect();
    assert_eq!(stamps.len(), 2, "{calls:?}");
    assert_eq!(stamps[0]["grants"], json!(["/granted"]));
    assert_eq!(stamps[1]["grants"], json!([]));
    assert!(
        stamps.iter().all(|stamp| stamp["root"] == "/repo"),
        "{stamps:?}"
    );

    let mut held = held_call();
    held["function_id"] = json!("shell::exec");
    held["namespace"] = json!("zz-a");
    let (_, calls, _) = run_on_fake_engine(
        json!({"call_hold": held}),
        json!([]),
        None,
        granted,
        |deps| async move {
            root_turn(&deps, Some("/repo")).await;
            let mut req = resolve_request("call_hold", "execute");
            req.fs_scope = Some(crate::functions::function_resolve::ResolveFsScope {
                grants: vec!["/once".into()],
            });
            crate::deferred::resolve(&deps, req).await
        },
    )
    .await;
    assert_eq!(stamped(&calls, "shell::exec")["grants"], json!(["/once"]));
}

fn held_call() -> Value {
    json!({"state": "pending", "function_id": "test::hold",
        "held_by": "test::gate", "held_arguments": {}})
}

fn resolve_request(
    call: &str,
    action: &str,
) -> crate::functions::function_resolve::FunctionResolveRequest {
    crate::functions::function_resolve::FunctionResolveRequest {
        session_id: "s".into(),
        turn_id: "t1".into(),
        function_call_id: call.into(),
        action: Some(action.into()),
        ..Default::default()
    }
}

async fn stop(deps: &Deps) {
    let req = crate::functions::stop::StopRequest {
        session_id: "s".into(),
        turn_id: None,
        ..Default::default()
    };
    crate::functions::stop::stop_one(deps, req).await.unwrap();
}

const REFUSED: &str = "harness::hook::on-post-call-refused";
const FAILED: &str = "harness::hook::on-post-turn-failed";

/// What the watched hook `point` was told, once `drive` is through.
async fn told<F: std::future::Future<Output = ()>>(
    point: &str,
    checkpoints: Value,
    mut hooks: Value,
    drive: impl FnOnce(Deps) -> F,
) -> Vec<Value> {
    hooks[point] = json!({});
    let ((), calls, _) = Box::pin(run_on_fake_engine(
        checkpoints,
        json!([]),
        None,
        hooks,
        |deps| async move {
            drive(deps).await;
            // Nothing waits for the hook, so the test does.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        },
    ))
    .await;
    let told = calls.into_iter().filter(|(function, _)| function == point);
    told.map(|(_, input)| input).collect()
}

async fn call_hold(deps: Deps) {
    let request = serde_json::from_value(json!({ "session_id": "s", "call": {
        "id": "c_1", "function_id": "test::hold", "arguments": { "path": "/a" } } }));
    let request = request.unwrap();
    let answer = Box::pin(crate::functions::function_call::handle(&deps, request)).await;
    assert_eq!(json!(answer.unwrap())["is_error"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_call_is_told_with_who_refused_it() {
    let rules = json!({ "turn_functions": { "allow": ["*"], "deny": ["test::hold"] } });
    let by_rule = told(REFUSED, json!({}), rules, call_hold).await;
    assert_eq!(by_rule.len(), 1, "{by_rule:?}");
    assert_eq!(by_rule[0]["refusal"]["by"], "rule");
    assert_eq!(by_rule[0]["call"]["function_id"], "test::hold");
    assert_eq!(by_rule[0]["call"]["arguments"], json!({ "path": "/a" }));

    let deny = json!({ "decision": "deny", "reason": "Not here." });
    let hook = json!({ "harness::hook::on-pre-call": deny });
    let by_hook = told(REFUSED, json!({}), hook, call_hold).await;
    assert_eq!(
        by_hook[0]["refusal"],
        json!({ "by": "hook", "reason": "Not here." })
    );

    let mut held = held_call();
    held["held_arguments"] = json!({ "path": "/a" });
    let by_holder = told(
        REFUSED,
        json!({ "call_hold": held }),
        json!({}),
        |deps| async move {
            let request = crate::functions::function_resolve::FunctionResolveRequest {
                content: Some(vec![ContentBlock::text("The person said no.")]),
                is_error: Some(true),
                ..resolve_request("call_hold", "deliver")
            };
            crate::deferred::resolve(&deps, request).await.unwrap();
        },
    )
    .await;
    assert_eq!(
        by_holder[0]["refusal"],
        json!({ "by": "holder", "held_by": "test::gate", "reason": "The person said no." })
    );
    assert_eq!(by_holder[0]["call"]["arguments"], json!({ "path": "/a" }));
    assert_eq!(by_holder[0]["turn_id"], "t1");
}

/// Prevents: a hook's note that never reaches the model, or that turns the
/// refusal into something else, and one that answers a person's no.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_may_say_something_about_a_refused_call() {
    let note = "Note from the hook `test::hook`: Ask for a draft first.";
    let says = json!({ "decision": "continue", "target": "test::hook",
        "mutations": { "note": "Ask for a draft first." } });
    let mut hooks = json!({ "turn_functions": { "allow": ["*"], "deny": ["test::hold"] } });
    hooks[REFUSED] = says.clone();
    let request = serde_json::from_value(json!({ "session_id": "s", "call": {
        "id": "c_1", "function_id": "test::hold", "arguments": {} } }))
    .unwrap();
    let (answer, ..) = Box::pin(run_on_fake_engine(
        json!({}),
        json!([]),
        None,
        hooks,
        |deps| async move {
            json!(
                crate::functions::function_call::handle(&deps, request)
                    .await
                    .unwrap()
            )
        },
    ))
    .await;
    assert_eq!(answer["is_error"], true);
    let read = answer["content"].to_string();
    assert!(read.contains(note), "{answer}");

    let (_, calls, _) = Box::pin(run_on_fake_engine(
        json!({ "call_hold": held_call() }),
        json!([]),
        None,
        json!({ REFUSED: says }),
        |deps| async move {
            let request = crate::functions::function_resolve::FunctionResolveRequest {
                content: Some(vec![ContentBlock::text("The person said no.")]),
                is_error: Some(true),
                ..resolve_request("call_hold", "deliver")
            };
            crate::deferred::resolve(&deps, request).await.unwrap();
        },
    ))
    .await;
    let appended = calls
        .iter()
        .find(|(function, _)| function == "session::append");
    let message = &appended.expect("the refusal is stored").1["message"];
    assert_eq!(message["is_error"], true);
    let content = message["content"].as_array().unwrap();
    assert_eq!(content[0]["text"], "The person said no.");
    assert_eq!(
        content.len(),
        1,
        "a person's no is the last word: {content:?}"
    );
}

/// Prevents: a worktree the agent made that nobody hears of, during a step or
/// after an approval.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_moves_the_conversation_is_told_with_both_folders() {
    const MOVED: &str = "harness::hook::on-post-folder-change";
    let folder = json!({ "from": "/repo", "to": "/repo.feat" });
    let held = json!({ "call_wt": { "state": "pending", "function_id": "shell::exec",
        "held_by": "test::gate", "held_arguments": {} } });
    let released = told(MOVED, held, moves_to("/repo.feat"), |deps| async move {
        root_turn(&deps, Some("/repo")).await;
        let request = resolve_request("call_wt", "execute");
        crate::deferred::resolve(&deps, request).await.unwrap();
    })
    .await;
    assert_eq!(released.len(), 1, "{released:?}");
    assert_eq!(released[0]["folder"], folder);
    assert_eq!(released[0]["turn_id"], "t1");

    let mut hooks = moves_to("/repo.feat");
    hooks[MOVED] = json!({});
    let ((), calls, _) = Box::pin(run_on_fake_engine(
        json!({}),
        json!([]),
        Some(worktree_reply(false)),
        hooks,
        |deps| async move {
            root_turn(&deps, Some("/repo")).await;
            step_one(deps).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        },
    ))
    .await;
    let told: Vec<&Value> = calls
        .iter()
        .filter_map(|(function, input)| (function == MOVED).then_some(&input["folder"]))
        .collect();
    assert_eq!(told, [&folder], "the next call's equal root moves nothing");
}

/// Prevents: a call that ran, or that waits, told as refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_was_let_through_is_not_told_as_refused() {
    let held = json!({ "call_hold": held_call() });
    let released = told(REFUSED, held, json!({}), |deps| async move {
        let request = resolve_request("call_hold", "execute");
        crate::deferred::resolve(&deps, request).await.unwrap();
    })
    .await;
    assert!(released.is_empty(), "{released:?}");
}

/// Prevents: a call told as one that never ran, because the person refused
/// what a post_call hook held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_held_after_it_ran_is_not_told_as_refused() {
    let held = json!({ "call_hold": held_call() });
    let hold = json!({ "harness::hook::on-post-call":
        { "decision": "hold", "target": "test::watch" } });
    let told = told(REFUSED, held, hold, |deps| async move {
        let run = resolve_request("call_hold", "execute");
        crate::deferred::resolve(&deps, run).await.unwrap();
        let turn = crate::state::get_turn(&deps.iii, "s", 1_000).await;
        let held = turn.unwrap().unwrap().calls["call_hold"].clone();
        assert!(held.ran, "held again, after it ran: {held:?}");
        let mut no = resolve_request("call_hold", "deliver");
        no.is_error = Some(true);
        assert!(crate::deferred::resolve(&deps, no).await.unwrap().resolved);
    })
    .await;
    assert!(told.is_empty(), "{told:?}");
}

/// Prevents: a stopped turn told again when what kept its exchange open ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_stopped_exchange_is_told_only_to_who_did_not_hear() {
    for (status, times) in [(TurnStatus::Cancelled, 0), (TurnStatus::Completed, 1)] {
        let told = told(FAILED, json!({}), json!({}), |deps| async move {
            let turn = crate::state::get_turn(&deps.iii, "s", 1_000).await;
            let mut record = turn.unwrap().unwrap();
            record.status = status;
            assert!(end_stopped_exchange(&deps, &mut record).await.unwrap());
        })
        .await;
        assert_eq!(told.len(), times, "{told:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_failed_or_was_stopped_is_told_once() {
    let failed = told(FAILED, json!({}), json!({}), |deps| async move {
        finalize_t1_with_a_queued_notification(&deps, true).await;
    })
    .await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["turn_id"], "t1");
    assert_eq!(failed[0]["failure"]["outcome"], "failed");
    assert!(failed[0]["failure"]["code"].is_string(), "{failed:?}");
    assert_eq!(
        failed[0]["failure"]["continues"], true,
        "a notification waited"
    );

    let completed = told(FAILED, json!({}), json!({}), |deps| async move {
        finalize_t1_with_a_queued_notification(&deps, false).await;
    })
    .await;
    assert!(completed.is_empty(), "{completed:?}");

    let stopped = told(FAILED, json!({}), json!({}), |deps| async move {
        let session = deps.session().await;
        let mut record = crate::state::get_turn(&deps.iii, "s", 1_000)
            .await
            .unwrap()
            .unwrap();
        finalize_cancelled(&deps, &session, &mut record, "cancelled by user")
            .await
            .unwrap();
    })
    .await;
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    assert_eq!(
        stopped[0]["failure"],
        json!({ "outcome": "stopped", "reason": "cancelled by user", "continues": false })
    );
}

/// Approve `call_hold` on a fake engine.
async fn release(
    checkpoints: Value,
    hooks: Value,
) -> (
    Result<crate::functions::function_resolve::FunctionResolveResponse, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    run_on_fake_engine(checkpoints, json!([]), None, hooks, |deps| async move {
        crate::deferred::resolve(&deps, resolve_request("call_hold", "execute")).await
    })
    .await
}

/// Every status write (its reason, or the status without one) in order with
/// the hook chains, the tool call and the enqueue it must precede.
fn phases(calls: &[(String, Value)]) -> Vec<&str> {
    calls
        .iter()
        .filter_map(|(function, data)| match function.as_str() {
            "session::set-status" => data["reason"].as_str().or(data["status"].as_str()),
            "test::hold" | "harness::turn" => Some(function.as_str()),
            hook if hook.starts_with("harness::hook::") => Some(hook),
            _ => None,
        })
        .collect()
}

/// Run step 1 of turn `t1` again on a fake engine, as the queue redelivers it
/// after the worker died: the record with `checkpoints` (with none for the
/// step's reply, it stands for the save before that reply generated) and the
/// entries that step left after the user message (`stored`). Returns the
/// outcome, every RPC, and the last record.
async fn redeliver(
    checkpoints: Value,
    stored: Value,
) -> (
    Result<TurnStepResult, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    run_on_fake_engine(checkpoints, stored, None, json!({}), step_one).await
}

/// Run step 1 with nothing stored, the provider streaming `reply`.
async fn generate(
    reply: Value,
) -> (
    Result<TurnStepResult, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    generate_observed(reply, json!({})).await
}

/// [`generate`] with `hooks` (hook function -> chain outcome) observed. An
/// outcome's `target` names its observer's target (default `test::gate`).
async fn generate_observed(
    reply: Value,
    hooks: Value,
) -> (
    Result<TurnStepResult, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    run_on_fake_engine(json!({}), json!([]), Some(reply), hooks, step_one).await
}

async fn step_one(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    step_at(deps, 1).await
}

async fn step_at(deps: Deps, step: u64) -> Result<TurnStepResult, HarnessError> {
    let payload =
        serde_json::from_value(json!({"session_id": "s", "turn_id": "t1", "step": step})).unwrap();
    run_step(&deps, payload).await
}

/// Without a `reply` the provider's stream channel cannot open: the step ends
/// at that boundary.
async fn run_on_fake_engine<T, F: std::future::Future<Output = T>>(
    checkpoints: Value,
    stored: Value,
    reply: Option<Value>,
    hooks: Value,
    drive: impl FnOnce(Deps) -> F,
) -> (T, Vec<(String, Value)>, Value) {
    run_on_faulty_engine(checkpoints, stored, reply, hooks, |_, _| false, drive).await
}

/// [`run_on_fake_engine`], refusing every engine call `refuse` matches.
async fn run_on_faulty_engine<T, F: std::future::Future<Output = T>>(
    checkpoints: Value,
    stored: Value,
    reply: Option<Value>,
    hooks: Value,
    refuse: fn(&str, &Value) -> bool,
    drive: impl FnOnce(Deps) -> F,
) -> (T, Vec<(String, Value)>, Value) {
    run_on_misleading_engine(
        checkpoints,
        stored,
        reply,
        hooks,
        refuse,
        |_, _| false,
        drive,
    )
    .await
}

/// The hook points a test's `hooks` map observes. Any other key
/// (`session::get`) only answers that function, and the key
/// `harness_filesystem_grants` holds the session's stored folder grants. Kept out of
/// `run_on_misleading_engine`, whose debug poll frame sits near the 2 MiB
/// test-thread stack.
fn observed_hook_points(hooks: &Value) -> Vec<String> {
    hooks
        .as_object()
        .unwrap()
        .keys()
        .filter(|id| id.starts_with("harness::hook::"))
        .cloned()
        .collect()
}

/// The observers of hook point `id`, as `hook` describes them. `observers` gives
/// them as they are: a call through one is recorded and answered under its
/// target, unless its id starts with `o_`.
fn observers_of(id: &str, hook: &Value) -> Vec<Value> {
    if let Some(observers) = hook["observers"].as_array() {
        return observers.clone();
    }
    // `targets` observes the point once per target, in chain order.
    match hook["targets"].as_array() {
        Some(targets) => targets
            .iter()
            .map(|t| json!({"id": format!("o_{id}#{}", t.as_str().unwrap()), "target": t}))
            .collect(),
        None => {
            let target = hook["target"].as_str().unwrap_or("test::gate");
            let args = hook.get("args").cloned().unwrap_or(json!({}));
            vec![json!({"id": format!("o_{id}"), "target": target, "args": args})]
        }
    }
}

/// `frames_before`: what the engine sends before it answers a function, such as
/// an observer that comes or goes.
async fn send_frames(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    frames: &Value,
) {
    let Some(frames) = frames.as_array() else {
        return;
    };
    for frame in frames {
        let frame = tokio_tungstenite::tungstenite::Message::Text(frame.to_string().into());
        socket.send(frame).await.unwrap();
    }
    // The SDK takes an observer in or out in a task of its own.
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// The error a refused engine call answers unless a test names another.
fn store_busy() -> Value {
    json!({"code": "UNAVAILABLE", "message": "store busy"})
}

/// [`run_on_faulty_engine`], storing a refused turn write that `lands` matches all
/// the same: the error does not tell whether the write happened.
async fn run_on_misleading_engine<T, F: std::future::Future<Output = T>>(
    checkpoints: Value,
    stored: Value,
    reply: Option<Value>,
    hooks: Value,
    refuse: fn(&str, &Value) -> bool,
    lands: fn(&str, &Value) -> bool,
    drive: impl FnOnce(Deps) -> F,
) -> (T, Vec<(String, Value)>, Value) {
    run_on_engine_refusing_with(
        checkpoints,
        stored,
        reply,
        hooks,
        refuse,
        lands,
        store_busy(),
        None,
        drive,
    )
    .await
}

/// [`run_on_misleading_engine`], answering every refused call with `refused_with`
/// (`{code, message}`) instead of [`store_busy`].
#[allow(clippy::too_many_arguments)]
async fn run_on_engine_refusing_with<T, F: std::future::Future<Output = T>>(
    checkpoints: Value,
    stored: Value,
    reply: Option<Value>,
    hooks: Value,
    refuse: fn(&str, &Value) -> bool,
    lands: fn(&str, &Value) -> bool,
    refused_with: Value,
    mut interrupt_append: Option<oneshot::Sender<()>>,
    drive: impl FnOnce(Deps) -> F,
) -> (T, Vec<(String, Value)>, Value) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let observed = calls.clone();
    let (ready_tx, ready_rx) = oneshot::channel();
    let turn = Arc::new(Mutex::new(json!({
        "session_id": "s", "turn_id": "t1", "status": "running",
        "step": 1, "turn_count": 2, "depth": 0,
        "options": {"model": "fake", "max_turns": 16,
            "functions": hooks.get("turn_functions").cloned().unwrap_or_else(|| json!(
                {"allow": ["*"], "deny": ["zz-denied/test::hold"], "expose": "agent_call"}))},
        "calls": checkpoints,
        "created_at": 1, "updated_at": 1
    })));
    let stored_turn = turn.clone();
    let narrow_during_generate = hooks["narrow_during_generate"].as_bool() == Some(true);
    // `during_generate`: fields another call writes on the record meanwhile.
    let during_generate = hooks["during_generate"].clone();
    // `stream_frames`: content frames the provider streams before its `done`,
    // each one written to the reply (no coalescing).
    let stream_frames: Vec<String> = hooks["stream_frames"]
        .as_array()
        .map(|frames| frames.iter().map(Value::to_string).collect())
        .unwrap_or_default();
    let every_frame = !stream_frames.is_empty();
    let observed_hooks = observed_hook_points(&hooks);
    let server = tokio::spawn(async move {
        let mut queue = serde_json::Map::new();
        let mut prompts = serde_json::Map::new();
        let mut bindings = serde_json::Map::new();
        let mut pending_append = None;
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        // The hook functions only register on an engine advertising observe.v2.
        let hello = json!({"type": "workerregistered", "worker_id": "w",
            "features": ["observe.v2"]});
        let frame = tokio_tungstenite::tungstenite::Message::Text(hello.to_string().into());
        socket.send(frame).await.unwrap();
        ready_tx.send(()).unwrap();
        let channel = reply.is_some();
        tokio::spawn(async move {
            let Some(reply) = reply else { return };
            let done = json!({"type": "done", "message": reply}).to_string();
            // The stream channel is not the only later dial: answer them all.
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok(mut stream) = tokio_tungstenite::accept_async(tcp).await else {
                    continue;
                };
                let frames: Vec<_> = stream_frames
                    .iter()
                    .chain(std::iter::once(&done))
                    .map(|frame| {
                        tokio_tungstenite::tungstenite::Message::Text(frame.clone().into())
                    })
                    .collect();
                tokio::spawn(async move {
                    for frame in frames {
                        let _ = stream.send(frame).await;
                    }
                    let _ = stream.close(None).await;
                });
            }
        });
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(text) = frame.to_text() else { continue };
            let Ok(message) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if message["type"] == "registerfunction" {
                let id = message["id"].as_str().unwrap();
                if !hooks[id].is_null() {
                    let registered = json!({"type": "functionregistered", "id": id, "revision": 1,
                        "observers": observers_of(id, &hooks[id])});
                    let frame = tokio_tungstenite::tungstenite::Message::Text(
                        registered.to_string().into(),
                    );
                    socket.send(frame).await.unwrap();
                }
                continue;
            }
            if message["type"] != "invokefunction" {
                continue;
            }
            let function = message["function_id"].as_str().unwrap().to_string();
            // The harness runs a hook chain itself and calls each observer's
            // target through its observer: record and answer that call as
            // the hook point the observer observes.
            let function = message["activation"]["observer_id"]
                .as_str()
                .and_then(|id| id.strip_prefix("o_"))
                .and_then(|id| id.split('#').next())
                .map_or(function, str::to_string);
            let data = message["data"].clone();
            {
                let mut observed = observed.lock().unwrap();
                observed.push((function.clone(), data.clone()));
                observed.push((
                    format!("namespace of {function}"),
                    message["namespace"].clone(),
                ));
                observed.push((
                    format!("metadata of {function}"),
                    message["metadata"].clone(),
                ));
            }
            // Here, not at a dial: one can come before the request is made.
            if function == "router::chat" {
                let mut turn = stored_turn.lock().unwrap();
                if narrow_during_generate {
                    turn["options"]["functions"] = json!({
                        "allow": ["session::get"], "deny": [], "expose": "agent_call"
                    });
                    turn["functions_acknowledged"] = json!([999]);
                }
                for (field, value) in during_generate.as_object().into_iter().flatten() {
                    turn[field] = value.clone();
                }
            }
            // `never_answers`: a function whose worker hangs.
            if hooks["never_answers"] == function {
                continue;
            }
            Box::pin(send_frames(&mut socket, &hooks["frames_before"][&function])).await;
            if refuse(&function, &data) {
                if lands(&function, &data) {
                    *stored_turn.lock().unwrap() = data["value"].clone();
                }
                let reply = json!({
                    "type": "invocationresult", "invocation_id": message["invocation_id"],
                    "function_id": function,
                    "error": refused_with.clone()
                });
                let frame = tokio_tungstenite::tungstenite::Message::Text(reply.to_string().into());
                if socket.send(frame).await.is_err() {
                    break;
                }
                continue;
            }
            // `silent`: an observer that never answers.
            if hooks[function.as_str()]["silent"] == true {
                continue;
            }
            let result = match function.as_str() {
                hook if !hooks[hook].is_null() => hooks[hook].clone(),
                "engine::workers::register" => json!({"success": true}),
                // `other_turns`: the turn records of other sessions, by session.
                "state::get" | "harness::state::get" if data["scope"] == "harness_turn" => {
                    let other = hooks["other_turns"].get(data["key"].as_str().unwrap());
                    other.map_or_else(|| stored_turn.lock().unwrap().clone(), Value::clone)
                }
                "state::get"
                    if data["scope"] == crate::filesystem_grants::FILESYSTEM_GRANTS_SCOPE =>
                {
                    hooks[crate::filesystem_grants::FILESYSTEM_GRANTS_SCOPE].clone()
                }
                "state::get" | "harness::state::get" if data["scope"] == crate::todo::SCOPE => {
                    hooks[crate::todo::SCOPE].clone()
                }
                "state::set" if data["scope"] == "harness_turn" => {
                    *stored_turn.lock().unwrap() = data["value"].clone();
                    json!({})
                }
                "state::set" if data["scope"] == crate::state::QUEUE_SCOPE => {
                    let key = data["key"].as_str().unwrap().to_string();
                    queue.insert(key, data["value"].clone());
                    json!({})
                }
                "state::delete" if data["scope"] == crate::state::QUEUE_SCOPE => {
                    queue.remove(data["key"].as_str().unwrap());
                    json!({})
                }
                "state::list" if data["scope"] == crate::state::QUEUE_SCOPE => {
                    Value::Array(queue.values().cloned().collect())
                }
                "state::get" if data["scope"] == crate::state::QUEUE_SCOPE => queue
                    .get(data["key"].as_str().unwrap())
                    .cloned()
                    .unwrap_or(Value::Null),
                "state::set" if data["scope"] == crate::state::PROMPT_SCOPE => {
                    let key = data["key"].as_str().unwrap().to_string();
                    prompts.insert(key, data["value"].clone());
                    json!({})
                }
                "state::get" if data["scope"] == crate::state::PROMPT_SCOPE => prompts
                    .get(data["key"].as_str().unwrap())
                    .cloned()
                    .unwrap_or(Value::Null),
                "state::set" if data["scope"] == crate::state::BINDING_SCOPE => {
                    let key = data["key"].as_str().unwrap().to_string();
                    bindings.insert(key, data["value"].clone());
                    json!({})
                }
                "harness::state::list" if data["scope"] == crate::state::BINDING_SCOPE => {
                    // An observer that fired, seeded this turn and retired just before this read.
                    if !hooks["turn_seeded_by_an_observer"].is_null() {
                        *stored_turn.lock().unwrap() = hooks["turn_seeded_by_an_observer"].clone();
                    }
                    Value::Array(bindings.values().cloned().collect())
                }
                "state::list" | "harness::state::list" => json!([]),
                "state::list_keys" if data["scope"] == "harness_turn" => json!({"keys": ["s"]}),
                "state::list_keys" => json!({"keys": []}),
                "session::get" => json!({"meta": {"session_id": "s", "metadata": {}}}),
                // A session-manager that serves `start_at` (opt-in).
                "session::messages" if hooks["serves_start_at"] == true => {
                    serve_path(&base_path(&stored), &data)
                }
                "session::get-message"
                    if hooks["serves_start_at"] == true
                        && !base_path(&stored)
                            .iter()
                            .any(|e| e["entry_id"] == data["entry_id"]) =>
                {
                    json!({ "entry": null })
                }
                // The stored entries come after the base user message.
                "session::messages" if data["after_entry_id"] == "e_user" => {
                    json!({ "messages": stored.clone() })
                }
                "session::messages" if !data["after_entry_id"].is_null() => {
                    json!({"messages": []})
                }
                "session::messages" => {
                    let mut messages = vec![json!({"entry_id": "e_user", "message": {
                        "role": "user", "timestamp": 1,
                        "content": [{"type": "text", "text": "hold"}]}})];
                    messages.extend(stored.as_array().unwrap().iter().cloned());
                    // `after_two_calls`: what the log holds once both ran.
                    let ran = observed.lock().unwrap();
                    if ran.iter().filter(|(f, _)| f == "test::hold").count() == 2 {
                        let logged = hooks["after_two_calls"].as_array();
                        messages.extend(logged.into_iter().flatten().cloned());
                    }
                    json!({ "messages": messages })
                }
                "session::get-message" => json!({"entry": {
                    "kind": "message", "id": data["entry_id"], "parent_id": null,
                    "timestamp": 2, "revision": 7,
                    "message": text_reply(0.25)["message"]}}),
                "session::update-message" => json!({"updated": true, "revision": 8}),
                "context::assemble" => json!({
                    "messages": [{"role": "user", "timestamp": 1,
                        "content": [{"type": "text", "text": "hold"}]}],
                    "token_count": 10, "usable": 1000, "effective_max_output_tokens": 100
                }),
                "session::set-status" => json!({"ok": true}),
                "session::append" => json!({"entry_id": data["entry_id"]}),
                "state::set" => json!({}),
                "harness::state::compare-and-set" => json!({"swapped": true}),
                "engine::channels::create" if channel => json!({
                    "writer": {"channel_id": "c", "access_key": "k", "direction": "write"},
                    "reader": {"channel_id": "c", "access_key": "k", "direction": "read"},
                }),
                _ => Value::Null,
            };
            if !message["invocation_id"].is_null() {
                let reply = json!({
                    "type": "invocationresult", "invocation_id": message["invocation_id"],
                    "function_id": function, "result": result
                });
                let frame = tokio_tungstenite::tungstenite::Message::Text(reply.to_string().into());
                // Either drop the first append before it lands, or let it
                // finish only after the console has listed the queued row.
                if function == "session::append"
                    && let Some(interrupt) = interrupt_append.take()
                {
                    interrupt.send(()).unwrap();
                    if hooks["append_after_list"] == true {
                        pending_append = Some(frame);
                    }
                    continue;
                }
                if socket.send(frame).await.is_err() {
                    break;
                }
                if function == "state::list"
                    && data["scope"] == crate::state::QUEUE_SCOPE
                    && let Some(append) = pending_append.take()
                {
                    socket.send(append).await.unwrap();
                }
            }
        }
    });
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    ready_rx.await.unwrap();
    let mut cfg = crate::config::WorkerConfig {
        session_timeout_ms: 2_000,
        ..Default::default()
    };
    if every_frame {
        cfg.stream_coalesce_ms = 0;
    }
    let cfg = Arc::new(cfg);
    let deps = Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(cfg)),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        crate::events::TurnEvents::register(&iii),
        crate::hooks::HookRegistry::register(&iii),
    );
    // A hook chain is only called once its observer is active.
    tokio::time::timeout(Duration::from_secs(5), async {
        while observed_hooks.iter().any(|id| !iii.is_observed(id)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the hooks' observers activate");
    let result = tokio::time::timeout(Duration::from_secs(10), drive(deps)).await;
    iii.shutdown();
    server.abort();
    let calls = calls.lock().unwrap().clone();
    let turn = turn.lock().unwrap().clone();
    (result.unwrap(), calls, turn)
}

/// A reply that calls `harness::set-description` through `agent_call`, with
/// or without reply text beside it, and `work_remains` when given.
fn describe_reply(with_text: bool, work_remains: Option<bool>) -> Value {
    let mut content = Vec::new();
    if with_text {
        content.push(json!({"type": "text", "text": "Fixed the login form."}));
    }
    let mut payload = json!({"description": "Fixing   the login form", "title": "Login form fix"});
    if let Some(flag) = work_remains {
        payload["work_remains"] = json!(flag);
    }
    content.push(json!({"type": "function_call", "id": "call_describe",
        "function_id": "agent_call",
        "arguments": {"function": "harness::set-description", "description": "Describe",
            "payload": payload}}));
    json!({"role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
        "content": content})
}

/// A reply that calls `harness::todo` directly with one item per status,
/// with or without reply text beside it.
fn todo_reply(with_text: bool, statuses: &[&str]) -> Value {
    let mut content = Vec::new();
    if with_text {
        content.push(json!({"type": "text", "text": "Fixed the login form."}));
    }
    let items: Vec<Value> = statuses
        .iter()
        .enumerate()
        .map(|(i, status)| json!({"label": format!("step {}", i + 1), "status": status}))
        .collect();
    content.push(json!({"type": "function_call", "id": "call_todo",
        "function_id": "harness::todo", "arguments": {"items": items}}));
    json!({"role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
        "content": content})
}

/// The todo list writes: compare-and-set calls on the todo scope.
fn todo_writes(calls: &[(String, Value)]) -> Vec<&Value> {
    calls
        .iter()
        .filter(|(function, data)| {
            function == "harness::state::compare-and-set" && data["scope"] == "harness_todo"
        })
        .map(|(_, data)| data)
        .collect()
}

/// The appended function results of `harness::todo` calls, in order.
fn todo_results(calls: &[(String, Value)]) -> Vec<&Value> {
    calls
        .iter()
        .filter(|(function, data)| {
            function == "session::append"
                && data["message"]["role"] == "function_result"
                && data["message"]["function_id"] == "harness::todo"
        })
        .map(|(_, data)| &data["message"])
        .collect()
}

/// The reply is appended marked `streaming`, so a reader never takes its
/// placeholder `end` for a finished reply, and the final write records the
/// real stop reason, which ends the stream in the session store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_streamed_reply_ends_with_its_real_stop_reason() {
    let (_, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(false, None)),
        json!({}),
        step_one,
    )
    .await;
    let writes: Vec<(&str, &Value)> = calls
        .iter()
        .filter(|(_, data)| data["entry_id"] == "e_t1_1_assistant")
        .map(|(f, data)| (f.as_str(), data))
        .collect();
    let (first, placeholder) = writes.first().expect("the reply is appended");
    assert_eq!(*first, "session::append", "{writes:?}");
    assert_eq!(placeholder["message"]["streaming"], true);
    let (last, final_write) = writes.last().unwrap();
    assert_eq!(*last, "session::update-message", "{writes:?}");
    assert_eq!(final_write["stop_reason"], "function_call");
}

fn description_result(calls: &[(String, Value)]) -> Value {
    calls
        .iter()
        .find(|(function, data)| {
            function == "session::append" && data["message"]["role"] == "function_result"
        })
        .map(|(_, data)| data["message"].clone())
        .expect("the call's result is written")
}

fn patch_metas(calls: &[(String, Value)]) -> Vec<&Value> {
    calls
        .iter()
        .filter(|(function, _)| function == "session::patch-meta")
        .map(|(_, data)| data)
        .collect()
}

fn queues_a_step(calls: &[(String, Value)]) -> bool {
    calls
        .iter()
        .any(|(function, _)| function == "harness::turn")
}

/// Reply text beside a description that says no work remains is the final
/// reply: the description is written once and the turn ends on the text with
/// no further model step, so the answer is never asked for twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_description_beside_the_final_reply_ends_the_turn_on_it() {
    for checkpoints in [
        json!({}),
        json!({"call_read": {"state": "done", "function_id": "shell::exec"}}),
    ] {
        let (result, calls, turn) = run_on_fake_engine(
            checkpoints,
            json!([]),
            Some(describe_reply(true, Some(false))),
            json!({}),
            step_one,
        )
        .await;
        assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
        assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
        assert!(!queues_a_step(&calls), "no next step: {calls:?}");
        let chats = calls.iter().filter(|(f, _)| f == "router::chat").count();
        assert_eq!(chats, 1, "one generation");
        let patches = patch_metas(&calls);
        assert_eq!(patches.len(), 1, "{calls:?}");
        assert_eq!(patches[0]["session_id"], "s");
        assert_eq!(patches[0]["description"], "Fixing the login form");
        assert_eq!(patches[0]["set"]["description_by"], "agent");
        assert_eq!(patches[0]["title"], "Login form fix");
        assert_eq!(patches[0]["set"]["title_by"], "agent");
        assert!(
            !calls.iter().any(|(f, _)| f == "session::set-meta"),
            "descriptions are merged, never written whole"
        );
        let tools = calls
            .iter()
            .find(|(function, _)| function == "router::chat")
            .map(|(_, data)| data["tools"].clone())
            .unwrap();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(
            names,
            ["agent_call", "harness::set-description", "harness::todo"]
        );
        let result = description_result(&calls);
        assert_eq!(result["function_id"], "harness::set-description");
        assert_eq!(result["details"]["ok"], true);
        assert!(result["details"]["next"].is_null(), "{result}");
    }
}

/// `work_remains` true or missing: the text may announce work, so the step
/// goes on like any call step, with a plain result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_description_beside_text_with_work_remaining_asks_the_model_again() {
    for flag in [Some(true), None] {
        let (result, calls, turn) = generate(describe_reply(true, flag)).await;
        assert_eq!(result.unwrap().next_step, Some(2), "{flag:?} {turn}");
        assert!(queues_a_step(&calls), "{calls:?}");
        assert!(turn["result"].is_null(), "{turn}");
        assert_eq!(turn["kept_reply"], "Fixed the login form.", "{turn}");
        let result = description_result(&calls);
        assert_eq!(result["details"], json!({"ok": true}), "{result}");
    }
}

fn empty_reply() -> Value {
    json!({"role": "assistant", "stop_reason": "end",
        "model": "fake", "provider": "fake", "timestamp": 3,
        "usage": {"input": 10, "output": 0, "cost_usd": 0.1},
        "content": []})
}

/// Step 1 of a turn whose last step kept a reply beside a description and
/// that has read up to the base user message.
async fn step_one_keeping_a_reply(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    record.kept_reply = Some("Paris is the capital of France.".into());
    record.watermark_entry_id = Some("e_user".into());
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

/// After a reply that went on, an empty end completes with that reply: a
/// sub-agent's parent reads the result, not an empty string.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_end_after_a_reply_beside_a_description_keeps_the_reply() {
    let (result, _, turn) = generate_keeping(empty_reply()).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Paris is the capital of France.", "{turn}");
}

/// Later text is the answer: the kept reply only fills an empty end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn later_text_replaces_the_kept_reply() {
    let mut reply = empty_reply();
    reply["content"] = json!([{"type": "text", "text": "Tests pass."}]);
    let (result, _, turn) = generate_keeping(reply).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Tests pass.", "{turn}");
}

/// At the step cap the turn ends on the max_turns signal, with the kept
/// reply as its result instead of the notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_step_cap_after_a_kept_reply_completes_with_it() {
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(empty_reply()),
        json!({}),
        |deps: Deps| async move {
            let cfg = deps.cfg().await;
            let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
                .await
                .unwrap()
                .unwrap();
            record.options.max_turns = 0;
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
                .await
                .unwrap();
            step_one_keeping_a_reply(deps).await
        },
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Paris is the capital of France.", "{turn}");
    assert_eq!(turn["stop_reason"], "max_turns", "{turn}");
}

/// A user message the step reads is answered by that step: the kept reply
/// is dropped, so an empty answer stays empty instead of repeating it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_user_message_drops_the_kept_reply() {
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([{"entry_id": "e_user_b", "message": {"role": "user", "timestamp": 3,
            "content": [{"type": "text", "text": "And Spain?"}]}}]),
        Some(empty_reply()),
        json!({}),
        step_one_keeping_a_reply,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "", "{turn}");
    assert!(turn["kept_reply"].is_null(), "{turn}");
}

/// A lone description after a kept reply goes on, whatever its flag: the
/// kept reply's step said work remains, so it may only announce the work.
/// The reply stays kept for an empty end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lone_description_while_a_reply_is_kept_asks_the_model_again() {
    let (result, calls, turn) = generate_keeping(describe_reply(false, Some(false))).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(queues_a_step(&calls), "{calls:?}");
    assert_eq!(
        turn["kept_reply"], "Paris is the capital of France.",
        "{turn}"
    );
}

/// A lone description that goes on keeps the reply for the next step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lone_description_that_goes_on_keeps_the_reply() {
    let (result, _, turn) = generate_keeping(describe_reply(false, Some(true))).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(
        turn["kept_reply"], "Paris is the capital of France.",
        "{turn}"
    );
}

async fn generate_keeping(
    reply: Value,
) -> (
    Result<TurnStepResult, HarnessError>,
    Vec<(String, Value)>,
    Value,
) {
    run_on_fake_engine(
        json!({}),
        json!([]),
        Some(reply),
        json!({}),
        step_one_keeping_a_reply,
    )
    .await
}

/// A description alone, with no text, goes on: there is no reply yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_description_alone_in_its_step_asks_the_model_again() {
    let (result, calls, _) = generate(describe_reply(false, Some(false))).await;
    assert_eq!(result.unwrap().next_step, Some(2));
    assert!(queues_a_step(&calls));
}

/// Another call beside the description needs the model to read its result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_description_beside_other_work_asks_the_model_again() {
    let mut reply = describe_reply(true, Some(false));
    reply["content"].as_array_mut().unwrap().push(
        json!({"type": "function_call", "id": "call_hold",
            "function_id": "agent_trigger",
            "arguments": {"function": "test::hold", "payload": {}}}),
    );
    let (result, calls, turn) = generate(reply).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(queues_a_step(&calls));
}

/// A refused write (the user wrote the description) still ends on the
/// reply: the refusal stays in the result the model reads next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_description_beside_the_final_reply_still_ends_on_it() {
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(true, Some(false))),
        json!({"session::get": {"meta": {"session_id": "s",
            "metadata": {"description_manual": true}}}}),
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
    assert!(patch_metas(&calls).is_empty(), "{calls:?}");
    let result = description_result(&calls);
    assert_eq!(result["details"]["ok"], false, "{result}");
    assert_eq!(
        result["details"]["reason"],
        crate::description::USER_WROTE_IT
    );
}

/// Degraded arguments never run and their flag is not trusted: the model
/// reads why and the step goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_degraded_description_beside_text_asks_the_model_again() {
    let mut reply = describe_reply(true, None);
    reply["content"][1]["arguments"]["payload"] =
        json!({"_partial": true, "description": "Fix", "work_remains": false});
    let (result, calls, turn) = generate(reply).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(patch_metas(&calls).is_empty(), "{calls:?}");
}

/// A user message after the watermark goes to the model, as after a
/// text-only step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_user_message_keeps_the_final_reply_step_going() {
    // Every read of the messages, the one after the watermark included,
    // returns a user message: one arrived while the model wrote.
    let messages = json!({"messages": [
        {"entry_id": "e_user", "message": {"role": "user", "timestamp": 1,
            "content": [{"type": "text", "text": "hold"}]}},
        {"entry_id": "e_user_b", "message": {"role": "user", "timestamp": 3,
            "content": [{"type": "text", "text": "And Spain?"}]}}]});
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(true, Some(false))),
        json!({"session::messages": messages}),
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(queues_a_step(&calls));
}

/// Step 1 of a turn whose step cap this step reaches.
async fn step_one_at_the_step_cap(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    record.options.max_turns = 3;
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

/// At the step cap the final reply still ends the turn, as a text-only step
/// does, not on the max_turns notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reply_with_a_description_at_the_step_cap_completes() {
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(true, Some(false))),
        json!({}),
        step_one_at_the_step_cap,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
    assert!(turn["stop_reason"].is_null(), "{turn}");
    assert!(!queues_a_step(&calls));
}

/// Step 1 of a turn under a JSON output contract.
async fn step_one_under_json(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    // Native JSON needs a schema; a schema-less contract always goes through submit_result.
    record.options.output = crate::types::OutputContract::Json {
        schema: Some(json!({
            "type": "object",
            "properties": { "answer": { "type": "integer" } },
        })),
    };
    record.options.provider = Some("fake".into());
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

async fn step_one_under_schema_less_json(deps: Deps) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    record.options.output = crate::types::OutputContract::Json { schema: None };
    record.options.provider = Some("fake".into());
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

/// What a JSON turn's generation asked `router::chat` for: its
/// `response_format`, and whether `submit_result` was among its tools.
fn json_mechanisms(calls: &[(String, Value)]) -> (Value, bool) {
    let chat = calls
        .iter()
        .find(|(function, _)| function == "router::chat")
        .map(|(_, data)| data.clone())
        .expect("a generation");
    let submit = chat["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|tool| tool["name"] == crate::policy::SUBMIT_RESULT_NAME);
    (chat["response_format"].clone(), submit)
}

/// On a model that supports structured output, a JSON turn reaches the
/// router with exactly one way to return JSON: native output only with a
/// schema, `submit_result` without one. A schema-less `response_format`
/// would reach a provider with no schema-less JSON mode (Anthropic) and come
/// back as plain text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_json_turn_reaches_the_router_with_exactly_one_json_mechanism() {
    let native_model = json!({"router::models::supports": {"supported": true}});

    let (_, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(true, Some(false))),
        native_model.clone(),
        step_one_under_schema_less_json,
    )
    .await;
    let (format, submit) = json_mechanisms(&calls);
    assert!(format.is_null(), "no schema-less response_format: {format}");
    assert!(submit, "submit_result offered");

    let (_, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(true, Some(false))),
        native_model,
        step_one_under_json,
    )
    .await;
    let (format, submit) = json_mechanisms(&calls);
    assert_eq!(
        format,
        json!({"type": "json", "schema": {
            "type": "object",
            "properties": { "answer": { "type": "integer" } },
        }})
    );
    assert!(!submit, "no submit_result beside native output");
}

/// A contract Anthropic's structured outputs refuse: `oneOf` is not in its
/// subset, and closing every object does not change that.
fn one_of_contract() -> Value {
    json!({
        "type": "object",
        "properties": {
            "answer": { "oneOf": [{ "type": "integer" }, { "type": "string" }] }
        },
        "required": ["answer"],
    })
}

/// Step 1 of a JSON turn under [`one_of_contract`]; `refused` says whether
/// its provider already refused the native schema.
async fn step_one_under_one_of(deps: Deps, refused: bool) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    record.options.output = crate::types::OutputContract::Json {
        schema: Some(one_of_contract()),
    };
    record.options.provider = Some("fake".into());
    record.native_json_refused = refused;
    // One step allowed: the refused attempt must not use it up.
    record.options.max_turns = 1;
    record.turn_count = 0;
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

/// A provider that refuses the native schema before producing anything (as
/// Anthropic refuses `oneOf` with a 400) gets the step again, once, under
/// `submit_result`; a refusal under `submit_result` fails the turn as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_native_schema_is_asked_again_once_with_submit_result() {
    let native_model = json!({"router::models::supports": {"supported": true}});
    // The router answers a provider's own permanent error with this code.
    let rejected = json!({
        "router::models::supports": {"supported": true},
        "router::chat": {"ok": false, "model": "fake", "provider": "fake",
            "error": {"code": "router/provider_rejected", "kind": "permanent",
                "message": "Provider \"fake\" rejected this request."}},
    });
    let refused = json!({"role": "assistant", "stop_reason": "error",
        "error_kind": "permanent",
        "error_message": "output_config.format.schema: Schema type 'oneOf' is not supported",
        "model": "fake", "provider": "fake", "timestamp": 2, "content": []});

    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(refused.clone()),
        rejected.clone(),
        |deps: Deps| step_one_under_one_of(deps, false),
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(turn["native_json_refused"], true, "{turn}");
    assert_eq!(
        turn["turn_count"], 0,
        "the refused attempt is not a step: {turn}"
    );
    assert!(turn["failure"].is_null(), "{turn}");
    let (format, submit) = json_mechanisms(&calls);
    assert_eq!(
        format,
        json!({"type": "json", "schema": one_of_contract()}),
        "the first ask was native"
    );
    assert!(!submit, "no submit_result beside native output");

    let submitted = json!({"role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 3,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
        "content": [{"type": "function_call", "id": "call_submit",
            "function_id": "submit_result", "arguments": {"answer": 42}}]});
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(submitted),
        native_model,
        |deps: Deps| step_one_under_one_of(deps, true),
    )
    .await;
    let (format, submit) = json_mechanisms(&calls);
    assert!(
        format.is_null(),
        "no response_format after the refusal: {format}"
    );
    assert!(submit, "submit_result offered instead");
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], json!({"answer": 42}), "{turn}");

    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(refused.clone()),
        rejected.clone(),
        |deps: Deps| step_one_under_one_of(deps, true),
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Failed, "{turn}");

    // Only a native JSON step is asked again: a turn that never used native
    // output fails on the same refusal, as before.
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(refused),
        rejected,
        step_one_under_schema_less_json,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Failed, "{turn}");
    assert!(turn["native_json_refused"].is_null(), "{turn}");
}

/// Provider-native JSON parses this step's text; under the submit_result
/// fallback the step goes on like any call step, with no nudge.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reply_with_a_description_follows_the_json_contract() {
    let mut reply = describe_reply(true, Some(false));
    reply["content"][0]["text"] = json!("{\"answer\": 42}");
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(reply.clone()),
        json!({"router::models::supports": {"supported": true}}),
        step_one_under_json,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], json!({"answer": 42}), "{turn}");

    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(reply),
        json!({}),
        step_one_under_json,
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(turn["result"].is_null(), "{turn}");
    assert_eq!(turn["validation_retries"], 0, "{turn}");
    assert!(
        !calls
            .iter()
            .any(|(f, data)| f == "session::append" && data["origin"]["validation"] == true),
        "a plain call step, no submit_result nudge: {calls:?}"
    );
}

/// A redelivered step whose description already ran ends on the reply
/// without writing the description again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_final_reply_step_writes_the_description_once() {
    let (result, calls, turn) = run_on_fake_engine(
        json!({"call_describe": {"state": "done", "function_id": "harness::set-description",
            "entry_id": "e_t1_call_describe"}}),
        json!([]),
        Some(describe_reply(true, Some(false))),
        json!({}),
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
    assert!(patch_metas(&calls).is_empty(), "{calls:?}");
}

/// Reply text beside a list with no open item is the final reply: the list
/// is written once and the turn ends on the text with no further model step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_todo_beside_the_final_reply_ends_the_turn_on_it() {
    let (result, calls, turn) = generate(todo_reply(true, &["completed", "completed"])).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
    let chats = calls.iter().filter(|(f, _)| f == "router::chat").count();
    assert_eq!(chats, 1, "one generation");
    let writes = todo_writes(&calls);
    assert_eq!(writes.len(), 1, "{calls:?}");
    assert_eq!(writes[0]["key"], "s");
    assert_eq!(writes[0]["value"]["items"].as_array().unwrap().len(), 2);
    assert!(
        writes[0]["value"]["updated_at_ms"].is_number(),
        "{}",
        writes[0]
    );
    let results = todo_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(results[0]["is_error"], false, "{}", results[0]);
}

/// A closing list and a closing description beside the reply both run, and
/// the turn still ends on the text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_todo_and_a_closing_description_beside_the_reply_end_the_turn() {
    let mut reply = describe_reply(true, Some(false));
    let todo = todo_reply(false, &["completed"])["content"][0].clone();
    reply["content"].as_array_mut().unwrap().push(todo);
    let (result, calls, turn) = generate(reply).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    let chats = calls.iter().filter(|(f, _)| f == "router::chat").count();
    assert_eq!(chats, 1, "one generation");
    assert_eq!(patch_metas(&calls).len(), 1, "{calls:?}");
    assert_eq!(todo_writes(&calls).len(), 1, "{calls:?}");
}

/// An open item means work remains: the text may announce it, so the step
/// goes on and the text is kept as the turn's answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_todo_with_open_items_beside_text_asks_the_model_again() {
    let (result, calls, turn) = generate(todo_reply(true, &["completed", "in_progress"])).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(queues_a_step(&calls), "{calls:?}");
    assert!(turn["result"].is_null(), "{turn}");
    assert_eq!(turn["kept_reply"], "Fixed the login form.", "{turn}");
}

/// A lone list update, with no text, leaves the kept reply as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lone_todo_while_a_reply_is_kept_keeps_it() {
    let (result, _, turn) = generate_keeping(todo_reply(false, &["in_progress"])).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(
        turn["kept_reply"], "Paris is the capital of France.",
        "{turn}"
    );
}

/// A hook that refuses to close a task saves nothing, and the text beside the
/// call, which says all is done, does not end the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_a_hook_refuses_to_complete_keeps_the_turn_going() {
    let hook = "harness::hook::on-pre-task-complete";
    let (result, calls, turn) = generate_observed(
        todo_reply(true, &["completed", "completed"]),
        json!({ hook: {"decision": "deny", "reason": "The tests are red."} }),
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(queues_a_step(&calls), "{calls:?}");
    assert!(todo_writes(&calls).is_empty(), "{calls:?}");
    let results = todo_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(results[0]["is_error"], true, "{}", results[0]);
    let text = results[0]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("The tests are red."), "{text}");
    let asked = calls.iter().find(|(function, _)| function == hook);
    let input = &asked.expect("the hook is asked").1;
    assert_eq!(input["point"], "pre_task_complete", "{input}");
    assert_eq!(input["tasks"].as_array().unwrap().len(), 2, "{input}");
    // The text stays the answer if the next step ends with none, and the same
    // list asks the hook again instead of tripping the repeated-failure guard.
    assert_eq!(turn["kept_reply"], "Fixed the login form.", "{turn}");
    assert!(turn.get("failed_calls").is_none(), "{turn}");
}

/// A stop does not wait for the hook that looks at the list: the turn ends at
/// once, and nothing is saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_does_not_wait_for_a_task_hook() {
    static ASKED: tokio::sync::Notify = tokio::sync::Notify::const_new();
    fn watch(function: &str, _: &Value) -> bool {
        if function == "harness::hook::on-pre-task-complete" {
            ASKED.notify_one();
        }
        false
    }
    let (result, calls, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        Some(todo_reply(true, &["completed", "completed"])),
        json!({"harness::hook::on-pre-task-complete": {"silent": true}}),
        watch,
        |deps| async move {
            let cancels = deps.cancels.clone();
            let stop = async move {
                ASKED.notified().await;
                cancels.fire("t1");
            };
            tokio::spawn(stop);
            // On its own task: a debug build's step overflows this test's stack.
            let step = tokio::spawn(step_one(deps));
            let step = tokio::time::timeout(std::time::Duration::from_secs(3), step).await;
            step.map(|step| step.unwrap())
        },
    )
    .await;
    result.expect("the step ends before the hook does").unwrap();
    assert_eq!(turn["status"], "cancelled", "{turn}");
    assert!(todo_writes(&calls).is_empty(), "{calls:?}");
    let results = todo_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(
        results[0]["details"]["error"], "cancelled",
        "{}",
        results[0]
    );
}

/// Another call beside the list needs the model to read its result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_todo_beside_other_work_asks_the_model_again() {
    let mut reply = todo_reply(true, &["completed"]);
    reply["content"].as_array_mut().unwrap().push(
        json!({"type": "function_call", "id": "call_hold",
            "function_id": "agent_trigger",
            "arguments": {"function": "test::hold", "payload": {}}}),
    );
    let (result, calls, turn) = generate(reply).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(queues_a_step(&calls));
}

/// The list is the harness's own tool: a turn that may call anything gets it
/// without naming it in its allow list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_todo_outside_the_allow_list_is_answered() {
    let (result, calls, turn) = generate_observed(
        todo_reply(true, &["completed"]),
        json!({"turn_functions": {"allow": ["session::get"], "deny": [], "expose": "agent_call"}}),
    )
    .await;
    result.unwrap();
    assert_eq!(todo_writes(&calls).len(), 1, "{calls:?} {turn}");
    let results = todo_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(results[0]["is_error"], false, "{}", results[0]);
}

/// A deny glob naming the tool, or a turn that may call nothing, refuses it
/// through the ordinary policy refusal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_explicitly_denied_todo_is_refused() {
    for functions in [
        json!({"allow": ["*"], "deny": ["harness::todo"], "expose": "agent_call"}),
        json!({"allow": [], "deny": [], "expose": "agent_call"}),
    ] {
        let (result, calls, turn) = generate_observed(
            todo_reply(true, &["completed"]),
            json!({ "turn_functions": functions }),
        )
        .await;
        result.unwrap();
        assert!(todo_writes(&calls).is_empty(), "{functions} {calls:?}");
        let results = todo_results(&calls);
        assert_eq!(results.len(), 1, "{functions} {calls:?} {turn}");
        assert_eq!(results[0]["is_error"], true, "{}", results[0]);
        assert_eq!(
            results[0]["details"]["error"], "policy_denied",
            "{}",
            results[0]
        );
    }
}

/// The tools a step's `router::chat` request offered, by name, with
/// `functions` as the turn's policy and the registry holding the harness's
/// own tools beside `session::get`.
async fn offered_tools(functions: Value) -> Vec<Value> {
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(text_reply(0.0)["message"].clone()),
        json!({ "turn_functions": functions }),
        |deps| {
            step_one_with_registry(
                deps,
                Some(&["harness::set-description", "harness::todo", "session::get"]),
            )
        },
    )
    .await;
    result.unwrap_or_else(|e| panic!("{functions}: {e:?} {turn}"));
    calls
        .iter()
        .find(|(function, _)| function == "router::chat")
        .map(|(_, data)| data["tools"].as_array().cloned().unwrap_or_default())
        .expect("the model is asked")
}

fn tool_names(tools: &[Value]) -> Vec<&str> {
    tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect()
}

/// Every turn that may call something is offered the list tool, once, in
/// both exposure modes, whether or not its allow list names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn harness_todo_is_offered_once_to_a_turn_that_may_call_something() {
    for functions in [
        json!({"allow": ["*"], "deny": [], "expose": "agent_call"}),
        json!({"allow": ["session::get"], "deny": [], "expose": "agent_call"}),
        json!({"allow": ["*"], "deny": [], "expose": "native"}),
        json!({"allow": ["session::get"], "deny": [], "expose": "native"}),
    ] {
        let tools = offered_tools(functions.clone()).await;
        let todos: Vec<&Value> = tools
            .iter()
            .filter(|tool| tool["name"] == crate::todo::TODO_ID)
            .collect();
        assert_eq!(todos.len(), 1, "{functions} {tools:?}");
        assert_eq!(todos[0]["description"], crate::todo::TOOL_DESC);
        let names = tool_names(&tools);
        if functions["expose"] == "native" {
            let mut sorted = names.clone();
            sorted.sort_unstable();
            assert_eq!(names, sorted, "{functions}");
        } else if functions["allow"][0] == "*" {
            assert_eq!(
                names,
                ["agent_call", "harness::set-description", "harness::todo"]
            );
        }
    }
}

/// A deny naming the tool, a turn that may call nothing, or no policy at all:
/// the list tool is not offered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn harness_todo_is_absent_under_a_deny_and_for_a_turn_that_may_call_nothing() {
    let mut cases = vec![Value::Null];
    for expose in ["agent_call", "native"] {
        cases.push(json!({"allow": ["*"], "deny": ["harness::todo"], "expose": expose}));
        cases.push(json!({"allow": ["*"], "deny": ["harness::*"], "expose": expose}));
        cases.push(json!({"allow": [], "deny": [], "expose": expose}));
    }
    for functions in cases {
        let tools = offered_tools(functions.clone()).await;
        assert!(
            !tool_names(&tools).contains(&crate::todo::TODO_ID),
            "{functions} {tools:?}"
        );
    }
}

/// An empty list clears a stored one: the key is written `null`. With no
/// list stored nothing is written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_list_clears_the_key() {
    let stored = json!({"harness_todo": {"items": [{"label": "A", "status": "in_progress"}],
        "updated_at_ms": 1}});
    for (hooks, write_count) in [(stored, 1), (json!({}), 0)] {
        let (result, calls, turn) = run_on_fake_engine(
            json!({}),
            json!([]),
            Some(todo_reply(true, &[])),
            hooks.clone(),
            step_one,
        )
        .await;
        assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
        let writes = todo_writes(&calls);
        assert_eq!(writes.len(), write_count, "{hooks} {calls:?}");
        if let Some(write) = writes.first() {
            assert_eq!(write.get("value"), Some(&Value::Null), "{write}");
        }
        let results = todo_results(&calls);
        assert_eq!(results.len(), 1, "{calls:?}");
        assert_eq!(results[0]["content"][0]["text"], "List cleared.");
    }
}

/// A list the decision refuses is never written; the model reads why and the
/// step goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_list_is_an_error_result() {
    let (result, calls, turn) = generate(todo_reply(true, &["done"])).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(todo_writes(&calls).is_empty(), "{calls:?}");
    let results = todo_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(results[0]["is_error"], true, "{}", results[0]);
    let text = results[0]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("completed"), "{text}");
}

/// A failed state write is the model's to read, not a failed step. A closing
/// list beside the reply still ends the turn on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_todo_write_is_an_error_result_not_a_failed_step() {
    let (result, calls, turn) = run_on_faulty_engine(
        json!({}),
        json!([]),
        Some(todo_reply(true, &["completed"])),
        json!({}),
        |f, d| f == "harness::state::compare-and-set" && d["scope"] == "harness_todo",
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
    let results = todo_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(results[0]["is_error"], true, "{}", results[0]);
    assert_eq!(results[0]["details"]["reason"], "write_failed");
}

/// Each call replaces the list: the last one is what stays, and one that
/// leaves an item open keeps the step going.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_todo_calls_in_one_step_keep_the_last_list() {
    let mut reply = todo_reply(true, &[]);
    reply["content"].as_array_mut().unwrap().truncate(1);
    for (id, label, status) in [("call_a", "a", "in_progress"), ("call_b", "b", "completed")] {
        reply["content"].as_array_mut().unwrap().push(json!({
            "type": "function_call", "id": id, "function_id": "harness::todo",
            "arguments": {"items": [{"label": label, "status": status}]}}));
    }
    let (result, calls, turn) = generate(reply).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(todo_results(&calls).len(), 2, "{calls:?}");
    let writes = todo_writes(&calls);
    let last = writes.last().expect("the lists are written");
    assert_eq!(
        last["value"]["items"],
        json!([{"label": "b", "status": "completed"}]),
        "{last}"
    );
}

/// Through `agent_call` the list is answered the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrapped_todo_call_is_answered_like_a_direct_one() {
    let mut reply = todo_reply(true, &[]);
    reply["content"][1] = json!({"type": "function_call", "id": "call_todo",
        "function_id": "agent_call",
        "arguments": {"function": "harness::todo",
            "payload": {"items": [{"label": "a", "status": "completed"}]}}});
    let (result, calls, turn) = generate(reply).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(todo_writes(&calls).len(), 1, "{calls:?}");
}

/// Provider-native JSON parses this step's text; under the submit_result
/// fallback the step goes on like any call step, with no nudge.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_reply_with_a_todo_follows_the_json_contract() {
    let mut reply = todo_reply(true, &["completed"]);
    reply["content"][0]["text"] = json!("{\"answer\": 42}");
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(reply.clone()),
        json!({"router::models::supports": {"supported": true}}),
        step_one_under_json,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], json!({"answer": 42}), "{turn}");

    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(reply),
        json!({}),
        step_one_under_json,
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(turn["result"].is_null(), "{turn}");
    assert_eq!(turn["validation_retries"], 0, "{turn}");
    assert!(
        !calls
            .iter()
            .any(|(f, data)| f == "session::append" && data["origin"]["validation"] == true),
        "a plain call step, no submit_result nudge: {calls:?}"
    );
}

/// A redelivered step whose list already ran ends on the reply without
/// writing the list again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redelivered_final_reply_step_writes_the_todo_once() {
    let (result, calls, turn) = run_on_fake_engine(
        json!({"call_todo": {"state": "done", "function_id": "harness::todo",
            "entry_id": "e_t1_call_todo"}}),
        json!([]),
        Some(todo_reply(true, &["completed"])),
        json!({}),
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "Fixed the login form.", "{turn}");
    assert!(todo_writes(&calls).is_empty(), "{calls:?}");
}

/// A reply the output limit cut (`stop_reason: length`) holding `content`.
fn cut_reply(content: Value) -> Value {
    json!({"role": "assistant", "stop_reason": "length",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 16384, "cost_usd": 0.1},
        "content": content})
}

fn reasoning() -> Value {
    json!([{"type": "thinking", "text": "First read the module, then plan the change..."}])
}

/// The output-limit notes the step wrote for the model.
fn length_cut_notes(calls: &[(String, Value)]) -> Vec<&Value> {
    calls
        .iter()
        .filter(|(function, data)| {
            function == "session::append"
                && data["custom"]["custom_type"] == crate::window::MODEL_NOTICE
                && data["custom"]["data"]["kind"] == LENGTH_CUT_NOTICE_KIND
        })
        .map(|(_, data)| data)
        .collect()
}

/// Step 1 of a turn whose last `cuts` replies were cut before any call or text.
async fn step_one_after_cuts(deps: Deps, cuts: u32) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    record.length_cuts = cuts;
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

/// A reply cut at the output limit while reasoning, or with nothing in it,
/// decided nothing: the turn goes on with a note the model reads, under the
/// fixed id `e_<turn>_<step>_length_cut` the session store dedupes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_cut_before_any_call_or_text_goes_on_with_a_note() {
    for content in [reasoning(), json!([])] {
        let (result, calls, turn) = generate(cut_reply(content.clone())).await;
        assert_eq!(result.unwrap().next_step, Some(2), "{content} {turn}");
        assert!(queues_a_step(&calls), "{calls:?}");
        assert!(turn["result"].is_null(), "{turn}");
        assert_eq!(turn["length_cuts"], 1, "{turn}");
        let notes = length_cut_notes(&calls);
        assert_eq!(notes.len(), 1, "{calls:?}");
        assert_eq!(notes[0]["entry_id"], "e_t1_1_length_cut");
        assert_eq!(notes[0]["custom"]["data"]["message"]["role"], "user");
        let text = notes[0]["custom"]["data"]["text"].as_str().unwrap();
        assert!(text.contains("maximum output length"), "{text}");
    }
}

/// Two continuations in a row at most: the third cut reply ends the turn as
/// a reply with no call does, with no note.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_third_cut_reply_in_a_row_ends_the_turn() {
    let after = |cuts: u32| {
        run_on_fake_engine(
            json!({}),
            json!([]),
            Some(cut_reply(reasoning())),
            json!({}),
            move |deps: Deps| step_one_after_cuts(deps, cuts),
        )
    };
    let (result, _, turn) = after(1).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(turn["length_cuts"], 2, "{turn}");

    let (result, calls, turn) = after(2).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "", "{turn}");
    assert!(!queues_a_step(&calls), "{calls:?}");
    assert!(length_cut_notes(&calls).is_empty(), "{calls:?}");
}

/// A step that does anything else ends the streak, so a later cut reply has
/// both continuations again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_that_does_anything_else_resets_the_cut_streak() {
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(describe_reply(false, Some(true))),
        json!({}),
        |deps: Deps| step_one_after_cuts(deps, 2),
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(turn["length_cuts"], 0, "{turn}");
}

/// A failed generation is no reply: its retry leaves the cut streak as it
/// was, so cut, cut, error, cut still ends the turn on the third cut. If the
/// error reset it, the two retries would reset each other up to the step cap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_generation_error_keeps_the_cut_streak() {
    let failed = json!({"role": "assistant", "stop_reason": "error",
        "error_kind": "transient", "error_message": "overloaded",
        "model": "fake", "provider": "fake", "timestamp": 2, "content": []});
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(failed),
        json!({}),
        |deps: Deps| step_one_after_cuts(deps, 2),
    )
    .await;
    result.unwrap();
    assert_eq!(turn["transient_resumes"], 1, "{turn}");
    assert_eq!(turn["length_cuts"], 2, "{turn}");
}

/// A cut step after a kept reply goes on too, and the reply stays kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cut_step_after_a_kept_reply_goes_on_and_keeps_it() {
    let (result, calls, turn) = generate_keeping(cut_reply(reasoning())).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(length_cut_notes(&calls).len(), 1, "{calls:?}");
    assert_eq!(
        turn["kept_reply"], "Paris is the capital of France.",
        "{turn}"
    );
}

/// A reply cut after it wrote text still ends the turn on that text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_cut_after_writing_text_still_ends_on_it() {
    let mut content = reasoning();
    content
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "text", "text": "The fix is in"}));
    let (result, calls, turn) = generate(cut_reply(content)).await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    assert_eq!(turn["result"], "The fix is in", "{turn}");
    assert!(!queues_a_step(&calls), "{calls:?}");
    assert!(length_cut_notes(&calls).is_empty(), "{calls:?}");
}

/// Under the submit_result fallback a cut reply takes the contract's own
/// retry, as before: a validation nudge, not the note.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn under_submit_result_a_cut_reply_keeps_the_validation_retry() {
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(cut_reply(reasoning())),
        json!({}),
        step_one_under_json,
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert_eq!(turn["validation_retries"], 1, "{turn}");
    assert_eq!(turn["length_cuts"], 0, "{turn}");
    assert!(length_cut_notes(&calls).is_empty(), "{calls:?}");
}

/// A reply that calls `harness::agent::extend` for `workflow-run`.
fn extend_reply() -> Value {
    json!({"role": "assistant", "stop_reason": "function_call",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "usage": {"input": 10, "output": 2, "cost_usd": 0.1},
        "content": [{"type": "function_call", "id": "call_extend",
            "function_id": "agent_call",
            "arguments": {"function": "harness::agent::extend",
                "payload": {"profile": "workflow-run"}}}]})
}

/// The directory's `workflow-run`, and the engine's contract for the one
/// function of it that is neither preloaded already nor denied. Its model and
/// `functions_policy` must not reach the session.
fn extend_engine() -> Value {
    json!({
        "directory::agents::get": {
            "name": "Workflow run",
            "system_prompt": "# Workflow run protocol\n\nSteps A to G.",
            "functions": ["shell::exec", "ext::fn", "denied::fn"],
            "model": "other::model",
            "functions_policy": {"allow": ["shell::*"]},
        },
        "engine::functions::info": {"functions": [{
            "function_id": "ext::fn",
            "description": "Extended fn.",
            "request_schema": {"type": "object", "properties": {"k": {"type": "string"}}},
        }]},
        // The engine no longer lists `shell::exec`: the stale notice that
        // says so makes the request differ from its assembly.
        "context::count-tokens": {"tokens": 10},
    })
}

/// The `harness::agent::extend` results the turn wrote, in order.
fn extend_results(calls: &[(String, Value)]) -> Vec<Value> {
    calls
        .iter()
        .filter(|(function, data)| {
            function == "session::append"
                && data["message"]["role"] == "function_result"
                && data["message"]["function_id"] == crate::agent_extend::EXTEND_ID
        })
        .map(|(_, data)| data["message"].clone())
        .collect()
}

/// The system prompt every step assembled its request with, in order.
fn assembled_prompts(calls: &[(String, Value)]) -> Vec<String> {
    calls
        .iter()
        .filter(|(function, _)| function == "context::assemble")
        .map(|(_, data)| {
            data["system_prompt"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

/// Steps 1 and 2 of a turn that runs as `workflow`, preloads `shell::exec`
/// and denies `denied::fn`, both replying with [`extend_reply`]; the call id
/// is forgotten between them so step 2 runs the call again. Returns both
/// outcomes and the record after step 2.
async fn extend_twice(
    deps: Deps,
) -> (
    Result<TurnStepResult, HarnessError>,
    Result<TurnStepResult, HarnessError>,
    TurnRecord,
) {
    let timeout = deps.cfg().await.session_timeout_ms;
    let read = |deps: Deps| async move {
        crate::state::get_turn(&deps.iii, "s", timeout)
            .await
            .unwrap()
            .unwrap()
    };
    run_as_workflow(&deps, read(deps.clone()).await).await;
    let first = Box::pin(step_one(deps.clone())).await;
    let mut record = read(deps.clone()).await;
    record.calls.clear();
    crate::state::put_turn(&deps.iii, &record, timeout)
        .await
        .unwrap();
    let payload =
        serde_json::from_value(json!({"session_id": "s", "turn_id": "t1", "step": 2})).unwrap();
    let second = Box::pin(run_step(&deps, payload)).await;
    (first, second, read(deps).await)
}

/// Stores `record` as a turn that runs as `workflow`, preloads `shell::exec`
/// and denies `denied::fn`.
async fn run_as_workflow(deps: &Deps, mut record: TurnRecord) {
    record.options.agent = Some(crate::types::turn::AgentIdentity {
        id: "workflow".into(),
        name: None,
        icon: None,
        color: None,
        functions_policy: None,
    });
    record.options.system_prompt = Some("Core.".into());
    record.options.preloaded_contracts = Some(std::collections::BTreeMap::from([(
        "shell::exec".into(),
        Some("sha256:core".into()),
    )]));
    record.options.functions = Some(FunctionPolicy {
        allow: vec!["*".into()],
        deny: vec!["denied::fn".into()],
        expose: ExposeMode::AgentCall,
        ..Default::default()
    });
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::put_turn(&deps.iii, &record, timeout)
        .await
        .unwrap();
}

/// A save of the extended prompt that fails fails the step before any result
/// tells the model the profile is in its prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_save_of_an_extension_leaves_no_successful_result() {
    let (outcome, calls, stored) = run_on_faulty_engine(
        json!({}),
        json!([]),
        Some(extend_reply()),
        extend_engine(),
        |function, data| {
            function == "state::set"
                && data["scope"] == "harness_turn"
                && data["value"]["options"]["agent_extensions"]
                    .as_array()
                    .is_some_and(|ids| !ids.is_empty())
        },
        |deps: Deps| async move {
            let timeout = deps.cfg().await.session_timeout_ms;
            let record = crate::state::get_turn(&deps.iii, "s", timeout)
                .await
                .unwrap()
                .unwrap();
            run_as_workflow(&deps, record).await;
            Box::pin(step_one(deps)).await
        },
    )
    .await;
    assert!(outcome.is_err(), "{outcome:?}");
    // The step got as far as resolving the profile, so the refused save is
    // what failed it.
    assert!(
        calls
            .iter()
            .any(|(function, _)| function == "directory::agents::get"),
        "{calls:?}"
    );
    assert!(extend_results(&calls).is_empty(), "{calls:?}");
    assert!(stored["options"]["agent_extensions"].is_null(), "{stored}");
}

/// The profile's text joins the frozen prompt after a blank line, durably,
/// and is what the next step sends: its body, then a preloaded block that
/// renders only the contract the session did not already hold and names the
/// denied one as unavailable. The session's model and policy stay its own; a
/// second call changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_extend_appends_the_profile_to_the_prompt_the_next_step_sends() {
    let (outcome, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(extend_reply()),
        extend_engine(),
        extend_twice,
    )
    .await;
    let (first, second, record) = outcome;
    assert_eq!(first.unwrap().next_step, Some(2));
    assert_eq!(second.unwrap().next_step, Some(3));

    let results = extend_results(&calls);
    assert_eq!(results.len(), 2, "{calls:?}");
    assert_eq!(results[0]["is_error"], false, "{}", results[0]);
    assert_eq!(
        results[0]["details"],
        json!({"extended": true, "profile": "workflow-run", "functions": 1,
            "unavailable": ["denied::fn"],
            "note": "The `workflow-run` profile's text is in your system prompt from your next reply."})
    );
    assert_eq!(
        results[1]["details"],
        json!({"extended": false, "profile": "workflow-run", "functions": 0,
            "unavailable": [],
            "note": "The `workflow-run` profile's text is already in your system prompt."})
    );

    let prompt = record.options.system_prompt.as_deref().unwrap();
    assert!(
        prompt.starts_with(
            "Core.\n\n# Workflow run protocol\n\nSteps A to G.\n\n<preloaded_functions>\n"
        ),
        "{prompt}"
    );
    assert!(prompt.contains("### `ext::fn`\nExtended fn.\nrequest_schema: "));
    assert!(!prompt.contains("### `shell::exec`"), "already preloaded");
    assert!(!prompt.contains("### `denied::fn`"), "denied");
    assert!(prompt.contains("NOT available in this session — do not call: `denied::fn`."));
    assert_eq!(prompt.matches("# Workflow run protocol").count(), 1);
    assert_eq!(record.options.agent_extensions, ["workflow-run"]);
    let preloaded = record.options.preloaded_contracts.as_ref().unwrap();
    assert_eq!(preloaded["shell::exec"].as_deref(), Some("sha256:core"));
    assert!(preloaded["ext::fn"].is_some());
    assert_eq!(preloaded["denied::fn"], None);
    assert_eq!(record.options.model, "fake");
    assert_eq!(
        record.options.functions.as_ref().unwrap().deny,
        ["denied::fn"]
    );

    let prompts = assembled_prompts(&calls);
    assert_eq!(prompts.len(), 2, "{calls:?}");
    assert!(prompts[0].starts_with("Core."), "{}", prompts[0]);
    assert!(
        !prompts[0].contains("Workflow run protocol"),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[1].starts_with(prompt),
        "step 2 sends the extended prompt: {}",
        prompts[1]
    );
    // Step 2's stale check asks the engine about the added contract too.
    let last_info = calls
        .iter()
        .rfind(|(function, _)| function == "engine::functions::info")
        .map(|(_, data)| data["function_ids"].clone())
        .unwrap();
    assert!(
        last_info.as_array().unwrap().contains(&json!("ext::fn")),
        "{last_info}"
    );
}

/// A contract lookup that fails says nothing about the function: the added
/// text and the result list it apart from the unavailable, and its digest
/// stays unread so a later notice can say it is available. The profile names
/// every kind of id: found (`ext::fn`, and padding that fills its batch so
/// `slow::fn` gets a batch of its own), unknown to the engine (`gone::fn`),
/// denied (`denied::fn`), and in the batch that fails (`slow::fn`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_extend_whose_contract_lookup_fails_lists_it_apart_from_the_unavailable() {
    let padding: Vec<String> = (0..crate::agents::INFO_BATCH_MAX - 2)
        .map(|i| format!("pad::f{i}"))
        .collect();
    let mut engine = extend_engine();
    let mut functions = vec![json!("shell::exec"), json!("ext::fn"), json!("gone::fn")];
    functions.extend(padding.iter().map(|id| json!(id)));
    functions.extend([json!("slow::fn"), json!("denied::fn")]);
    engine["directory::agents::get"]["functions"] = json!(functions);
    let info = engine["engine::functions::info"]["functions"]
        .as_array_mut()
        .unwrap();
    info.push(json!({"function_id": "gone::fn", "error": "not_found"}));
    info.extend(padding.iter().map(|id| json!({"function_id": id})));
    let (outcome, calls, _) = run_on_faulty_engine(
        json!({}),
        json!([]),
        Some(extend_reply()),
        engine,
        |function, data| {
            function == "engine::functions::info"
                && data["function_ids"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&json!("slow::fn")))
        },
        |deps: Deps| async move {
            let timeout = deps.cfg().await.session_timeout_ms;
            let read = |deps: Deps| async move {
                crate::state::get_turn(&deps.iii, "s", timeout)
                    .await
                    .unwrap()
                    .unwrap()
            };
            run_as_workflow(&deps, read(deps.clone()).await).await;
            let step = Box::pin(step_one(deps.clone())).await;
            (step, read(deps).await)
        },
    )
    .await;
    let (step, record) = outcome;
    assert_eq!(step.unwrap().next_step, Some(2));
    let results = extend_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(
        results[0]["details"]["unavailable"],
        json!(["gone::fn", "denied::fn"])
    );
    assert_eq!(
        results[0]["details"]["contracts_unread"],
        json!(["slow::fn"])
    );
    let prompt = record.options.system_prompt.as_deref().unwrap();
    assert!(prompt.contains("### `ext::fn`\nExtended fn."), "{prompt}");
    assert!(
        prompt.contains("NOT available in this session — do not call: `gone::fn`, `denied::fn`."),
        "{prompt}"
    );
    assert!(
        prompt.contains("(the lookup failed, which says nothing about the functions): `slow::fn`."),
        "{prompt}"
    );
    let preloaded = record.options.preloaded_contracts.as_ref().unwrap();
    assert!(preloaded["ext::fn"].is_some());
    for id in ["gone::fn", "denied::fn", "slow::fn"] {
        assert_eq!(preloaded[id], None, "{id}");
    }
}

/// A session that runs as no profile is refused with a result the model
/// reads; the turn goes on and the directory is never asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_extend_without_a_profile_is_refused_and_the_turn_goes_on() {
    let (result, calls, turn) = generate_observed(extend_reply(), extend_engine()).await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    let results = extend_results(&calls);
    assert_eq!(results.len(), 1, "{calls:?}");
    assert_eq!(results[0]["is_error"], true);
    assert!(
        results[0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("runs as an agent profile"),
        "{}",
        results[0]
    );
    assert!(
        !calls.iter().any(|(f, _)| f == "directory::agents::get"),
        "{calls:?}"
    );
    assert!(turn["options"]["agent_extensions"].is_null(), "{turn}");
}

/// A profile whose inheritance no longer resolves is refused with a result
/// the model reads; the turn goes on, the session is unchanged, and each
/// identical refusal counts toward the repeated-failure breaker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_extend_whose_profile_does_not_resolve_is_refused_and_the_turn_goes_on() {
    let mut engine = extend_engine();
    engine["directory::agents::get"] = json!({"name": "Workflow run", "system_prompt": "",
        "inheritance_error": "D415 parent `base` not found"});
    let (outcome, calls, _) = run_on_fake_engine(
        json!({}),
        json!([]),
        Some(extend_reply()),
        engine,
        extend_twice,
    )
    .await;
    let (first, second, record) = outcome;
    assert_eq!(first.unwrap().next_step, Some(2));
    assert_eq!(second.unwrap().next_step, Some(3));
    let results = extend_results(&calls);
    assert_eq!(results.len(), 2, "{calls:?}");
    for result in &results {
        assert_eq!(result["is_error"], true, "{result}");
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("agent profile resolution failed: D415"),
            "{result}"
        );
    }
    assert_eq!(record.options.system_prompt.as_deref(), Some("Core."));
    assert!(record.options.agent_extensions.is_empty());
    assert_eq!(
        record.options.preloaded_contracts.as_ref().unwrap().len(),
        1
    );
    // A third identical call is answered locally, without the directory.
    let counts: Vec<u32> = record.failed_calls.values().map(|f| f.count).collect();
    assert_eq!(counts, [crate::call::REPEATED_FAILURE_LIMIT]);
}
