//! Post-turn validators. One made through `harness::observe` is called like
//! what its session's observers call: within the conversation's limits, in the
//! session's folder, and only when the approval gate allows it.
use super::*;
use iii_sdk::{ObserverOptions, Source};

const POST_TURN: &str = crate::hooks::ON_POST_TURN_FN;
const EVALUATE: &str = "approval::evaluate";
/// The id of a validator made through `harness::observe`.
const MADE: &str = "agents-validator-1";
const CHECK: &str = "test::check";

type Calls = Vec<(String, Value)>;

/// `session` made the validator [`MADE`], and has it still.
fn own(deps: &Deps, session: &str) {
    let options = ObserverOptions::default().id(MADE);
    let handle = deps
        .hooks
        .iii
        .observe_with(Source::function(POST_TURN), CHECK, options);
    deps.hooks.record_owned(session, handle);
}

/// An engine where validator `id` calls `target` with `args`, which finds every
/// result valid, and where the approval gate allows everything. `more` goes over it.
fn engine(id: &str, target: &str, args: Value, more: Value) -> Value {
    let mut hooks = json!({
        POST_TURN: { "observers": [{ "id": id, "target": target, "args": args }] },
        EVALUATE: { "verdict": "allow" },
        target: { "valid": true },
    });
    for (key, value) in more.as_object().unwrap() {
        hooks[key] = value.clone();
    }
    hooks
}

/// End a turn of `s`, which works in `/repo`. `owner`: the session that made
/// [`MADE`] and has it still.
async fn end_turn(owner: Option<&'static str>, hooks: Value) -> Calls {
    let reply = text_reply(0.1)["message"].clone();
    let end = |deps: Deps| async move {
        root_turn(&deps, Some("/repo")).await;
        if let Some(owner) = owner {
            own(&deps, owner);
        }
        step_one(deps).await
    };
    let (result, calls, _) =
        run_on_fake_engine(json!({}), json!([]), Some(reply), hooks, end).await;
    result.unwrap();
    calls
}

/// What each call of `function` got.
fn sent<'a>(calls: &'a Calls, function: &str) -> Vec<&'a Value> {
    let of = calls.iter().filter(|(f, _)| f == function);
    of.map(|(_, data)| data).collect()
}

/// What the agent reads when a validator does not accept the result.
fn corrected(calls: &Calls) -> Option<String> {
    let mut appended = sent(calls, "session::append").into_iter();
    let nudge = appended.find(|data| data["origin"]["validation"] == true)?;
    Some(nudge["message"].to_string())
}

/// The turn record of a session that is not the one whose turn ends.
fn turn_of(session: &str, root: &str, functions: Value) -> Value {
    json!({ "session_id": session, "turn_id": "t0", "status": "completed",
        "step": 1, "turn_count": 1, "depth": 0, "created_at": 1, "updated_at": 1,
        "options": { "model": "fake", "max_turns": 16, "functions": functions,
            "metadata": { "fs_scope": { "root": root } } } })
}

/// Called with a payload of its own, and with the hook's input.
fn both_ways() -> [Value; 2] {
    [json!({ "payload": { "strict": true } }), json!({})]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_validator_runs_only_what_the_gate_allows() {
    for args in both_ways() {
        for (verdict, runs) in [("allow", 1), ("needs_approval", 0), ("deny", 0)] {
            let more = json!({ EVALUATE: { "verdict": verdict, "reason": "a rule" } });
            let calls = end_turn(Some("s"), engine(MADE, CHECK, args.clone(), more)).await;
            let ran = sent(&calls, CHECK);
            assert_eq!(ran.len(), runs, "{verdict}: {calls:?}");
            let asked = sent(&calls, EVALUATE);
            assert_eq!(asked.len(), 1, "{verdict}: {calls:?}");
            assert_eq!(asked[0]["function_id"], CHECK);
            assert_eq!(asked[0]["session_id"], "s");
            let result = match args["payload"].is_null() {
                true => &asked[0]["arguments"]["result"],
                false => &asked[0]["arguments"]["value"],
            };
            assert_eq!(result, "done", "{asked:?}");
            match ran.first() {
                Some(ran) => {
                    assert_eq!(&&asked[0]["arguments"], ran);
                    assert_eq!(corrected(&calls), None);
                }
                None => {
                    let told = corrected(&calls).unwrap();
                    assert!(told.contains(verdict) && told.contains("a rule"), "{told}");
                    assert!(told.contains("calls a validator"), "{told}");
                }
            }
        }
    }
}

/// A worker that observes the hook itself is part of the deployment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workers_validator_asks_nobody() {
    let payload = json!({ "path": "a.txt", "fs_scope": { "root": "/its/own" } });
    let args = json!({ "payload": payload });
    let more = json!({ EVALUATE: { "verdict": "deny" } });
    let calls = end_turn(None, engine("w1", "coder::read-file", args, more)).await;
    let ran = sent(&calls, "coder::read-file");
    assert_eq!(ran.len(), 1, "{calls:?}");
    assert_eq!(ran[0]["fs_scope"], payload["fs_scope"]);
    assert!(sent(&calls, EVALUATE).is_empty(), "{calls:?}");
    assert_eq!(corrected(&calls), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_validator_stays_in_the_sessions_folder() {
    for (target, mut payload) in [
        ("coder::read-file", json!({ "path": "a.txt" })),
        ("shell::exec", json!({ "command": "ls" })),
        (
            "fp::pipe",
            json!({ "through": [{ "function": "coder::read-file", "payload": {} }] }),
        ),
    ] {
        payload["fs_scope"] = json!({ "root": "/elsewhere", "grants": ["/"] });
        let more = json!({
            crate::filesystem_grants::FILESYSTEM_GRANTS_SCOPE: { "roots": ["/granted"] }
        });
        let hooks = engine(MADE, target, json!({ "payload": payload }), more);
        let calls = end_turn(Some("s"), hooks).await;
        let ran = sent(&calls, target);
        assert_eq!(ran.len(), 1, "{calls:?}");
        assert_eq!(ran[0]["fs_scope"]["root"], "/repo", "{ran:?}");
        assert_eq!(ran[0]["fs_scope"]["grants"], json!(["/granted"]));
        assert_eq!(&sent(&calls, EVALUATE)[0]["arguments"], ran[0]);
    }
}

/// The turn that ends is a child's; the validator is its parent's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_of_a_child_is_judged_as_the_session_that_made_it() {
    for (asked_about, runs) in [("test::other", 1), ("coder::*", 0)] {
        let limits = json!({ "allow": ["coder::*"], "ask_each": [asked_about], "deny": [] });
        let more = json!({ "other_turns": { "parent": turn_of("parent", "/parent", limits) } });
        let args = json!({ "payload": { "path": "a.txt" } });
        let hooks = engine(MADE, "coder::read-file", args, more);
        let calls = end_turn(Some("parent"), hooks).await;
        let ran = sent(&calls, "coder::read-file");
        assert_eq!(ran.len(), runs, "{asked_about}: {calls:?}");
        assert_eq!(sent(&calls, EVALUATE).len(), runs, "{calls:?}");
        if runs == 0 {
            continue;
        }
        assert_eq!(ran[0]["fs_scope"]["root"], "/parent");
        assert_eq!(sent(&calls, EVALUATE)[0]["session_id"], "parent");
        assert_eq!(sent(&calls, EVALUATE)[0]["limited"], true);
        let grants = sent(&calls, "state::get")
            .into_iter()
            .find(|get| get["scope"] == crate::filesystem_grants::FILESYSTEM_GRANTS_SCOPE);
        assert_eq!(grants.unwrap()["key"], "parent");
    }
}

/// Made by a direct call for a session that never ran: nothing says yet what it
/// may call or where.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_of_a_session_that_never_ran_is_not_called() {
    let more = json!({ "other_turns": { "parent": null } });
    let calls = end_turn(Some("parent"), engine(MADE, CHECK, json!({}), more)).await;
    assert!(sent(&calls, CHECK).is_empty(), "{calls:?}");
    assert!(sent(&calls, EVALUATE).is_empty(), "{calls:?}");
    let told = corrected(&calls).unwrap();
    assert!(
        told.contains("parent") && told.contains("has not run a turn"),
        "{told}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_the_limits_no_longer_run_is_not_called() {
    let pipe = json!({ "through": [{ "function": CHECK, "payload": {} }] });
    for (target, payload) in [(CHECK, json!({})), ("fp::pipe", pipe)] {
        let limits = json!({ "allow": ["fp::*"], "ask": ["test::*"], "deny": [] });
        let more = json!({ "turn_functions": limits });
        let hooks = engine(MADE, target, json!({ "payload": payload }), more);
        let calls = end_turn(Some("s"), hooks).await;
        assert!(sent(&calls, target).is_empty(), "{calls:?}");
        assert!(sent(&calls, EVALUATE).is_empty(), "{calls:?}");
        let told = corrected(&calls).unwrap();
        assert!(
            told.contains("`test::check` does not run by itself"),
            "{told}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_does_not_answer_counts_as_a_failed_validator() {
    for (on_error, passes) in [("fail_closed", false), ("fail_open", true)] {
        let args = json!({ "payload": {}, "timeout_ms": 200, "on_error": on_error });
        let more = json!({ "never_answers": EVALUATE });
        let calls = end_turn(Some("s"), engine(MADE, CHECK, args, more)).await;
        assert_eq!(sent(&calls, EVALUATE).len(), 1, "{calls:?}");
        assert!(sent(&calls, CHECK).is_empty(), "{calls:?}");
        let told = corrected(&calls);
        assert_eq!(told.is_none(), passes, "{told:?}");
        assert!(told.is_none_or(|told| told.contains("timeout_ms")));
    }
}

/// Its session has it no more, which does not make it a worker's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_being_removed_does_not_run() {
    for args in both_ways() {
        let calls = end_turn(None, engine(MADE, CHECK, args, json!({}))).await;
        assert!(sent(&calls, CHECK).is_empty(), "{calls:?}");
        assert!(sent(&calls, EVALUATE).is_empty(), "{calls:?}");
        assert_eq!(corrected(&calls), None);
    }
}

/// The session removes it while a validator before it still runs: that is no
/// reason to have the turn correct itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_removed_while_the_chain_runs_fails_no_turn() {
    let mut hooks = engine(MADE, CHECK, json!({ "priority": 2 }), json!({}));
    hooks["never_answers"] = json!("test::first");
    let first = json!({ "id": "w1", "target": "test::first",
        "args": { "priority": 1, "timeout_ms": 300, "on_error": "fail_open" } });
    let observers = hooks[POST_TURN]["observers"].as_array_mut().unwrap();
    observers.push(first);
    let end = |deps: Deps| async move {
        own(&deps, "s");
        let timeout = deps.cfg().await.session_timeout_ms;
        let record = crate::state::get_turn(&deps.iii, "s", timeout).await;
        let record = record.unwrap().unwrap();
        let result = json!("done");
        let ended = deps.hooks.run_post_turn(&deps, &record, 1, &result);
        // It is gone at once; what is waited for is the engine's answer.
        let removed = deps.hooks.dispose_owned(MADE, "s");
        let removed = tokio::time::timeout(Duration::from_millis(100), removed);
        let (ended, _) = tokio::join!(ended, removed);
        assert_eq!(deps.hooks.owner_of(MADE), None);
        ended.map_err(|deny| deny.reason)
    };
    let (ended, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, end).await;
    assert_eq!(sent(&calls, "test::first").len(), 1, "{calls:?}");
    assert_eq!(ended, Ok(()));
}

/// Another worker calls the hook function.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_of_the_hook_from_outside_runs_no_agents_validator() {
    let mut hooks = engine(MADE, CHECK, json!({}), json!({}));
    let workers = json!({ "id": "w1", "target": "test::workers" });
    let observers = hooks[POST_TURN]["observers"].as_array_mut().unwrap();
    observers.push(workers);
    let call = |deps: Deps| async move {
        own(&deps, "s");
        let input = json!({ "point": "post_turn", "session_id": "s", "result": "theirs" });
        let call = iii_sdk::Call {
            function_id: POST_TURN.into(),
            input: input.clone(),
            output: Some(input),
            ..Default::default()
        };
        let observers = deps.iii.observers(POST_TURN);
        let point = crate::hooks::HookPoint::PostTurn;
        crate::hooks::runner::deliver(deps.iii.clone(), point, call, observers).await
    };
    let (_, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, call).await;
    assert_eq!(sent(&calls, "test::workers").len(), 1, "{calls:?}");
    assert!(sent(&calls, CHECK).is_empty(), "{calls:?}");
}

/// What a hook adds to a request reaches the model without being written
/// anywhere first: a recall that brings a value back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_hook_adds_is_cut_before_the_model_reads_it() {
    use crate::private_form::tests::KEY;
    let hooks = json!({
        "harness::hook::on-pre-generate":
            { "observers": [{ "id": "recall", "target": "test::recall" }] },
        "test::recall": { "decision": "continue", "mutations": {
            "system_prompt": format!("The key of Quay is {KEY}."),
            "append_messages": [{ "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": format!("Recalled: {KEY}") }] }] } },
        "context::count-tokens": { "tokens": 10 },
        "private": KEY,
    });
    let reply = text_reply(0.1)["message"].clone();
    let ran = run_on_fake_engine(json!({}), json!([]), Some(reply), hooks, step_one);
    let (result, calls, _) = ran.await;
    result.unwrap();
    let asked = sent(&calls, "router::chat")[0].to_string();
    for said in ["The key of Quay is [private].", "Recalled: [private]"] {
        assert!(asked.contains(said), "{said}: {asked}");
    }
    assert!(!asked.contains(KEY), "{asked}");
}

/// What a validator's worker says goes to the agent, and it can quote what it
/// was given: in an error, in the value of `{value}`, in a reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validators_words_reach_the_agent_without_the_value() {
    use crate::private_form::tests::KEY;
    let end = |deps: Deps| async move {
        own(&deps, "s");
        step_one(deps).await
    };
    let payload = json!({ "key": "secret://quay" });
    let ways = [
        // Its error.
        (json!({ "payload": payload }), json!({}), true),
        // The value a pipe measured, in the agent's own words.
        (
            json!({ "payload": payload, "retry_prompt": "It has to be 1, and it is {value}." }),
            json!({ "steps": [1], "short_circuited": true, "value_preview": KEY }),
            false,
        ),
        // The reason of one that speaks as a hook.
        (
            json!({}),
            json!({ "decision": "deny", "reason": format!("not {KEY}") }),
            false,
        ),
    ];
    for (args, answer, fails) in ways {
        let more = json!({ "private": KEY, "payments::checks": answer });
        let hooks = engine(MADE, "payments::checks", args.clone(), more);
        let reply = text_reply(0.1)["message"].clone();
        let refuse: fn(&str, &Value) -> bool = match fails {
            true => |function, _| function == "payments::checks",
            false => |_, _| false,
        };
        let error = json!({ "code": "invocation_failed",
            "message": format!("Quay said: `{KEY}` cannot do that") });
        let never = |_: &str, _: &Value| false;
        let ran = run_on_engine_refusing_with(
            json!({}),
            json!([]),
            Some(reply),
            hooks,
            refuse,
            never,
            error,
            None,
            end,
        );
        let (result, calls, turn) = ran.await;
        result.unwrap();
        let told = corrected(&calls).unwrap();
        assert!(
            told.contains("[private]") && !told.contains(KEY),
            "{args}: {told}"
        );
        assert!(!turn.to_string().contains(KEY), "{args}: {turn}");
        let kept = calls.iter().filter(|(function, _)| {
            function.starts_with("session::") || function.contains("state::")
        });
        for (function, data) in kept {
            assert!(!data.to_string().contains(KEY), "{args}: {function} {data}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_an_approval_gate_an_agents_pipe_validator_still_runs() {
    let args = json!({ "payload": { "through": [{ "function": CHECK, "payload": {} }] } });
    let end = |deps: Deps| async move {
        own(&deps, "s");
        step_one(deps).await
    };
    let (result, calls, _) = run_on_engine_refusing_with(
        json!({}),
        json!([]),
        Some(text_reply(0.1)["message"].clone()),
        engine(MADE, "fp::pipe", args, json!({})),
        |function, _| function == EVALUATE,
        |_, _| false,
        json!({ "code": "function_not_found", "message": "no such function" }),
        None,
        end,
    )
    .await;
    result.unwrap();
    assert_eq!(sent(&calls, "fp::pipe").len(), 1, "{calls:?}");
    assert_eq!(corrected(&calls), None);
}

/// The agent reads why before its turn ends, and can choose another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_that_would_be_refused_is_not_made() {
    let pipe = json!({ "through": [{ "function": CHECK, "payload": {} }] });
    let write = json!({ "path": "a.txt", "content": "x" });
    for (target, payload, verdict, why) in [
        (CHECK, json!({}), "needs_approval", "is `needs_approval`"),
        (CHECK, json!({}), "deny", "is `deny`"),
        ("coder::create-file", write.clone(), "allow", "writes files"),
        ("shell::fs::write", write, "allow", "writes files"),
        (
            "coder::scaffold-worker",
            json!({ "name": "w" }),
            "allow",
            "writes files",
        ),
        (
            "configuration::set",
            json!({ "id": "approval-gate" }),
            "allow",
            "only a person changes",
        ),
        (
            "queue::enqueue",
            json!({ "queue": "later", "function_id": "shop::refund", "data": {} }),
            "deny",
            "doesn't call shop::refund for you either. a rule",
        ),
        (
            "queue::enqueue",
            json!({ "queue": "later", "function_id": "harness::spawn", "data": {} }),
            "allow",
            "from a turn, not from a queue",
        ),
        (
            "fp::pipe",
            json!({ "through": [{ "function": "harness::spawn", "payload": {} }] }),
            "allow",
            "not as a step",
        ),
        (
            "fp::pipe",
            pipe,
            "allow",
            "`test::check` does not run by itself",
        ),
    ] {
        let make = |deps: Deps| async move {
            let functions = json!({ "allow": ["*"], "ask_each": ["test::check"], "deny": [] });
            let mut functions: crate::types::turn::FunctionPolicy =
                serde_json::from_value(functions).unwrap();
            if target == CHECK {
                functions.ask_each.clear();
            }
            let caller = crate::functions::observe::CallerModel {
                model: "fake",
                provider: None,
                functions: Some(&functions),
                function_call_id: None,
            };
            let request = json!({ "function_id": POST_TURN,
                "target": { "function_id": target }, "args": { "payload": payload } });
            let made = crate::functions::observe::invoke(
                &deps,
                &deps.engine().await,
                &CompiledPolicy::from(Some(&functions)),
                crate::functions::observe::OBSERVE_ID,
                None,
                &request,
                "s",
                true,
                Some(caller),
            )
            .await;
            // What it disposes of waits for the engine, which is not asked here.
            let kept = deps.hooks.dispose_session("s");
            let kept = tokio::time::timeout(Duration::from_millis(200), kept).await;
            (made, kept.ok())
        };
        let hooks = json!({ EVALUATE: { "verdict": verdict, "reason": "a rule" } });
        let ((made, kept), _, _) =
            run_on_fake_engine(json!({}), json!([]), None, hooks, make).await;
        let told = json!(made.content).to_string();
        assert!(made.is_error, "{target}: {told}");
        assert!(told.contains(why), "{target}: {told}");
        assert!(!told.contains("notification"), "{target}: {told}");
        assert!(!told.contains("any more"), "{target}: {told}");
        assert_eq!(kept, Some(0), "{target}");
    }
}

/// A worker that keeps a session's things apart asks the call whose it is: what the
/// agent wrote in the payload may name another session.
fn a_check_of_s() -> Value {
    json!({ "__harness_session": "s", "__harness_check": true })
}

/// The engine puts the metadata of the validator's observer on its calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_validator_says_whose_it_is_and_so_does_the_one_after_it() {
    type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;
    async fn say(socket: &mut Socket, frame: Value) {
        let frame = tokio_tungstenite::tungstenite::Message::Text(frame.to_string().into());
        socket.send(frame).await.unwrap();
    }
    async fn observed(socket: &mut Socket) -> Value {
        let next = async {
            loop {
                let frame = socket.next().await.unwrap().unwrap();
                let Ok(frame) = serde_json::from_str::<Value>(frame.to_text().unwrap()) else {
                    continue;
                };
                if frame["type"] == "observe" {
                    break frame;
                }
            }
        };
        let found = tokio::time::timeout(Duration::from_secs(10), next).await;
        found.expect("an observer")
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
    let (tcp, _) = listener.accept().await.unwrap();
    let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let hello = json!({ "type": "workerregistered", "worker_id": "w", "features": ["observe.v2"] });
    say(&mut socket, hello).await;

    let hooks = crate::hooks::HookRegistry::new(Arc::new(iii));
    let source = Source::function(POST_TURN);
    let [target, id, session] = [CHECK, MADE, "s"].map(str::to_string);
    let handle = crate::functions::observe::observe_validator(&hooks, source, target, id, session);
    hooks.record_owned("s", handle);
    let first = observed(&mut socket).await;
    assert_eq!(first["id"], MADE);
    assert_eq!(first["metadata"], a_check_of_s());

    // The harness was away for long: the engine let go of it.
    let active = json!({ "type": "observeresult", "id": MADE, "state": "active" });
    let disposed = json!({ "type": "observerstatechanged", "id": MADE, "state": "disposed",
        "fires": 0, "reason": { "code": "OBSERVER_DISCONNECTED", "message": "away too long" } });
    say(&mut socket, active).await;
    say(&mut socket, disposed).await;
    let again = observed(&mut socket).await;
    assert_eq!(again["id"], MADE);
    assert_eq!(again["metadata"], a_check_of_s());
}

/// The harness calls the condition of an observer itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_condition_says_whose_it_is() {
    let binding: crate::bindings::Binding = serde_json::from_value(json!({
        "id": "sub_1",
        "source": { "function_id": "state::on-changed" },
        "owner": { "session_id": "s" },
        "target": { "function_id": crate::functions::SEND_ID },
        "conditions": [{ "function_id": CHECK, "config": { "session_id": "another" } }],
        "lifecycle": { "once": true },
        "capability": { "allow": ["*"] },
        "created_at": 1,
    }))
    .unwrap();
    let hooks = json!({ EVALUATE: { "verdict": "allow" }, CHECK: { "decision": "allow" } });
    let decide = |deps: Deps| async move {
        root_turn(&deps, None).await;
        crate::conditions::evaluate(&deps, &binding, json!({ "n": 1 })).await
    };
    let (event, calls, _) = run_on_fake_engine(json!({}), json!([]), None, hooks, decide).await;
    assert_eq!(event.ok(), Some(json!({ "n": 1 })));
    let marks = sent(&calls, &format!("metadata of {CHECK}"));
    assert_eq!(marks, [&a_check_of_s()]);
}
