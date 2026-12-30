//! Cross-worker integration: real `harness` + in-process approval-gate on a
//! live engine. Self-skips when the engine, the state worker or the harness
//! binary (`CARGO_BIN_EXE_harness`) is unavailable.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use approval_gate::configuration::observe_filesystem_access_watch_hook;
use approval_gate::testkit::{BootOpts, call, hook_input, state_get, state_set, with_stack};
use harness::types::TurnRecord;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{Capture, InitOptions, RegisterFunction, Source, register_worker};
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

/// A call made straight to `harness::function::call` is held on no turn, so
/// nothing releases it: the harness takes no answer to it, and whoever allows
/// it is not told that they did.
#[tokio::test(flavor = "multi_thread")]
async fn harness_pre_call_hold_on_no_turn_takes_no_answer() {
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
        assert_eq!(res["resolved"], json!(false));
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

/// The approval counted and its reply was lost: the person denies it next, and
/// is told by the harness itself what stands. So are two people who answer at
/// once, whichever of them the harness heard first.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_answers_second_is_told_what_the_harness_did() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            call(iii, "session::ensure", json!({"session_id":"s_two"}))
                .await
                .expect("ensure session");
            let ran = Arc::new(AtomicUsize::new(0));
            let runs = ran.clone();
            iii.register_function(
                "shell::run",
                RegisterFunction::new_async(move |_req: Value| {
                    runs.fetch_add(1, Ordering::SeqCst);
                    async { Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true })) }
                }),
            );
            // `c_other` keeps the turn parked after the rest: no model runs.
            let held = json!({"state": "pending", "function_id": "shell::run",
                "held_by": "approval::gate"});
            let calls = json!({"c_ran": held, "c_denied": held, "c_both": held, "c_other": held});
            let turn = turn_record("s_two", "awaiting_functions", calls);
            state_set(iii, "harness_turn", "s_two", turn).await;
            let hold = async |call_id: &str| {
                let input = hook_input("s_two", call_id, "shell::run");
                let gate = call(iii, "approval::gate", input).await.expect("gate");
                assert_eq!(gate["decision"], json!("hold"));
                let id = json!({"session_id": "s_two", "function_call_id": call_id});
                let record = call(iii, "approval::get-pending", id).await.expect("read");
                let since = record["pending"]["pending_at"].clone();
                assert!(since.is_i64(), "{record}");
                since
            };
            let answer = async |call_id: &str, pending_at: &Value, decision: &str| {
                let request = json!({"session_id": "s_two", "function_call_id": call_id,
                    "decision": decision, "pending_at": pending_at});
                let answer = call(iii, "approval::resolve", request).await;
                let answer = answer.expect("resolve");
                (
                    answer["resolved"] == json!(true),
                    answer["standing"].clone(),
                )
            };

            for (call_id, first, other, stands) in [
                ("c_ran", "allow", "deny", "ran"),
                ("c_denied", "deny", "allow", "denied"),
            ] {
                let at = hold(call_id).await;
                assert_eq!(answer(call_id, &at, first).await, (true, Value::Null));
                until_done(iii, "s_two", call_id).await;
                assert_eq!(answer(call_id, &at, other).await, (false, json!(stands)));
                assert_eq!(answer(call_id, &at, first).await, (true, json!(stands)));
            }
            assert_eq!(ran.load(Ordering::SeqCst), 1, "only the approved one ran");

            let at = hold("c_both").await;
            let (allow, deny) = tokio::join!(
                answer("c_both", &at, "allow"),
                answer("c_both", &at, "deny")
            );
            until_done(iii, "s_two", "c_both").await;
            assert_ne!(allow.0, deny.0, "one of them counted: {allow:?} {deny:?}");
            let approved = ran.load(Ordering::SeqCst) == 2;
            assert_eq!(allow.0, approved, "it ran for the one who allowed it");
            match approved {
                true => assert!(deny.1 == "approved" || deny.1 == "ran", "{deny:?}"),
                false => assert_eq!(allow.1, "denied"),
            }
        },
    )
    .await;
}

/// A search of the project's folder runs without a person, and what runs is the
/// search as the gate lets it: kept out of the closed files, in the folder the
/// harness stamps.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_that_does_not_ask_runs_kept_out_of_the_closed_files() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            let session = json!({"session_id": "s_find", "metadata": {"project_id": "prj_1"}});
            call(iii, "session::ensure", session)
                .await
                .expect("ensure session");
            let ran = Arc::new(Mutex::new(Vec::new()));
            let runs = ran.clone();
            let takes = json!({"type": "object",
                "properties": {"open_files_only": {"type": "boolean"}}});
            iii.register_function(
                "coder::search",
                RegisterFunction::new_async(move |req: Value| {
                    runs.lock().unwrap().push(req);
                    async move { Ok::<_, iii_sdk::errors::Error>(json!({"content_matches": []})) }
                })
                .request_format(takes),
            );
            let mut turn = turn_record("s_find", "running", json!({}));
            turn["options"]["metadata"] = json!({"fs_scope": {"root": "/work/site"}});
            state_set(iii, "harness_turn", "s_find", turn).await;

            let search = |id: &str, arguments: Value| {
                let call_of = json!({"id": id, "function_id": "coder::search",
                    "arguments": arguments});
                let request = json!({"session_id": "s_find", "call": call_of});
                async move {
                    call(iii, "harness::function::call", request)
                        .await
                        .expect("call")
                }
            };
            let asked = json!({"query": "needle", "open_files_only": false,
                "fs_scope": {"root": "/", "grants": ["/"]}});
            // The gate's own second hook, which makes the folder the boundary. The
            // harness binds it a moment later.
            observe_filesystem_access_watch_hook(iii);
            let mut answer = search("c_1", asked.clone()).await;
            for _ in 0..50 {
                if answer["pending"] != json!(true) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
                answer = search("c_1", asked.clone()).await;
            }
            assert_eq!(answer["is_error"], json!(false), "{answer}");
            let closed = search("c_2", json!({"query": "needle", "path": "config"})).await;
            assert_eq!(closed["pending"], json!(true), "{closed}");

            let ran = ran.lock().unwrap();
            assert_eq!(ran.len(), 1, "{ran:?}");
            assert_eq!(ran[0]["query"], json!("needle"));
            assert_eq!(ran[0]["open_files_only"], json!(true));
            assert_eq!(ran[0]["fs_scope"]["root"], json!("/work/site"));
            assert_eq!(ran[0]["fs_scope"]["grants"], json!([]));
        },
    )
    .await;
}

/// What a fix does without an approval is told as what it did, by the harness: a file it changed,
/// the branch it sent. A call that fails did nothing, and one that a person approved is theirs.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_fix_does_without_an_approval_is_told_as_the_fixs() {
    with_harness_stack(
        BootOpts::needs_approval_with_harness(),
        |stack| async move {
            let iii = &stack.iii;
            call(iii, "session::ensure", json!({"session_id": "s_fix"}))
                .await
                .expect("ensure session");
            let answers = |id: &'static str, answer: fn(Value) -> Value| {
                iii.register_function(
                    id,
                    RegisterFunction::new_async(move |req: Value| async move {
                        Ok::<_, iii_sdk::errors::Error>(answer(req))
                    }),
                );
            };
            // The worker that keeps the fixes: this chat's may change files and send. It answers the gate, which asks
            // for the person: an agent's own call would have the harness's mark, and gets no answer (J4).
            answers("iii-cloud::handoff::allows", |req| {
                let call = iii_sdk::current_invocation().expect("the engine says whose call it is");
                let mark = call.metadata.as_ref().and_then(|m| m.get("__harness_session"));
                if mark.is_some() || call.activation.is_some() {
                    return json!({ "allowed": false, "handoff_id": null });
                }
                if !req["arguments"]["push"].is_null() {
                    return json!({ "allowed": false, "handoff_id": null, "unreadable": "Make it again." });
                }
                if req["decided"] == json!(true) {
                    return json!({ "allowed": false, "handoff_id": "h_1" });
                }
                let its_own = req["session_id"] == "s_fix" && req["turn_id"] == "t_1";
                json!({ "allowed": its_own, "handoff_id": its_own.then_some("h_1") })
            });
            answers("coder::create-file", |_| {
                json!({ "results": [
                    { "path": "a.ts", "success": true, "bytes_written": 1 },
                    { "path": "b.ts", "success": true, "bytes_written": 1 },
                    { "path": "c.ts", "success": false, "error": { "code": "C210", "message": "no" } },
                ]})
            });
            answers("coder::move", |_| {
                json!({ "results": [{ "from": "a.ts", "to": "d.ts", "success": true }] })
            });
            answers("iii-cloud::handoff::push", |req| {
                json!({ "commit": "abc", "sent": req["message"] == "new", "next": "Wait." })
            });
            // The Activity page's side.
            let told = Arc::new(Mutex::new(Vec::new()));
            let tells = told.clone();
            iii.register_function(
                "test::activity",
                RegisterFunction::new_async(move |delivered: Value| {
                    tells.lock().unwrap().push(delivered["input"].clone());
                    async { Ok::<_, iii_sdk::errors::Error>(json!({})) }
                }),
            );
            let handle = iii.observe(
                Source::function("harness::activities::on-changed").capture([Capture::Input]),
                "test::activity",
            );
            tokio::time::timeout(Duration::from_secs(10), handle.ready())
                .await
                .expect("the observer is active in time")
                .expect("the observer is active");
            let turn = turn_record("s_fix", "running", json!({}));
            state_set(iii, "harness_turn", "s_fix", turn).await;

            let run = |id: &'static str, function: &'static str, arguments: Value| async move {
                let request = json!({ "session_id": "s_fix",
                    "call": { "id": id, "function_id": function, "arguments": arguments } });
                call(iii, "harness::function::call", request).await.expect("call")
            };
            let files = json!({ "files": [{ "path": "a.ts" }, { "path": "b.ts" }, { "path": "c.ts" }] });
            let wrote = run("c_1", "coder::create-file", files).await;
            assert_eq!(wrote["is_error"], json!(false), "{wrote}");
            for (id, message) in [("c_2", "new"), ("c_3", "GitHub has it")] {
                let sent = run(id, "iii-cloud::handoff::push", json!({ "message": message })).await;
                assert_eq!(sent["is_error"], json!(false), "{sent}");
            }
            // One that can't be read goes back to the agent with the reason, and waits for nobody.
            let nested = json!({ "message": "new", "push": { "branch": "b" } });
            let refused = run("c_5", "iii-cloud::handoff::push", nested).await;
            assert_eq!(refused["is_error"], json!(true), "{refused}");
            assert_eq!(refused["content"][0]["text"], json!("Make it again."));
            assert_eq!(refused["details"]["error"], json!("hook_denied"));
            // Anything else waits for a person, and is not the fix's.
            let shell = run("c_4", "shell::exec", json!({ "command": "ls" })).await;
            assert_eq!(shell["pending"], json!(true), "{shell}");

            // A rule of the person's lets the next one go on: nobody is asked either (D-187).
            let mut cfg = stack.config.read().await.as_ref().clone();
            cfg.rules = vec![json!("coder::*")];
            *stack.config.write().await = cfg.into();
            let moved = json!({ "from": "a.ts", "to": "d.ts" });
            let moved = run("c_6", "coder::move", moved).await;
            assert_eq!(moved["is_error"], json!(false), "{moved}");

            let seen = || {
                let told = told.lock().unwrap();
                let of_the_fix = told.iter().filter(|e| e["op"].as_str().is_some_and(|op| op.contains("fix")));
                of_the_fix.cloned().collect::<Vec<_>>()
            };
            for _ in 0..50 {
                if seen().len() >= 4 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            // Each says its place: the deliveries may come in another order.
            let mut seen = seen();
            seen.sort_by_key(|event| event["seq"].as_u64());
            let words: Vec<_> = seen.iter().map(|e| e["op"].as_str().unwrap()).collect();
            assert_eq!(
                words,
                [
                    "file_changed_by_the_fix",
                    "file_changed_by_the_fix",
                    "sent_by_the_fix",
                    "file_changed_by_the_fix"
                ],
                "{seen:#?}"
            );
            for event in &seen {
                assert_eq!(event["activity_id"], json!("default:harness:agent.session:s_fix"));
                let whole = event.to_string();
                assert!(!whole.contains("a.ts") && !whole.contains("new"), "{whole}");
            }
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
