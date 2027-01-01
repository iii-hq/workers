//! `harness::hook::report` over the offline engine of the foreign-turn tests.

use super::*;
use crate::functions::ext_turn::tests::{Data, NO_REPLY, Stack, foreign_session, start};
use crate::private_form::tests::KEY;

const RULES: &str = "rules::check";

fn worker() -> RelayCaller {
    RelayCaller {
        worker_id: Some("conn-fake".into()),
        worker_name: Some("fake".into()),
        activation: false,
    }
}

/// A chat of `acp-fake` with a running turn, whose pre-call hook has one
/// observer with `args`, answering `answer`.
async fn stack(args: Value, answer: Value) -> Stack {
    stack_with(
        json!([{ "id": "rules", "target": RULES, "args": args }]),
        answer,
    )
    .await
}

async fn stack_with(observers: Value, answer: Value) -> Stack {
    stack_on(crate::hooks::ON_PRE_CALL_FN, observers, answer).await
}

async fn stack_on(hook: &'static str, observers: Value, answer: Value) -> Stack {
    stack_that_keeps(None, hook, observers, answer).await
}

/// The same while `secrets` keeps `private`.
async fn stack_that_keeps(
    private: Option<&'static str>,
    hook: &'static str,
    observers: Value,
    answer: Value,
) -> Stack {
    let stack = Stack::with_hooks(hook, observers)
        .await
        .with_fake_worker()
        .await;
    foreign_session(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.hooks.insert(RULES.into(), answer);
        data.private = private;
        data.worker_info = json!({
            "worker": { "name": "fake", "id": "conn-fake", "namespace": "default" },
            "functions": [{ "function_id": "acp-fake::harness::describe", "namespace": "default" }],
        });
    }
    start(&stack, "push it").await;
    stack
}

fn asked() -> HookReportRequest {
    serde_json::from_value(json!({
        "session_id": "s1",
        "moment": "call_starting",
        "call": {
            "id": "call_1",
            "function_id": "agent::execute",
            "arguments": { "command": "git push" },
        },
        "subagent": { "id": "sub_1", "name": "Tester" },
        "_caller_worker_id": "conn-fake",
    }))
    .unwrap()
}

async fn answer(stack: &Stack) -> Value {
    let response = handle(&stack.deps, asked(), worker()).await.unwrap();
    serde_json::to_value(response).unwrap()
}

// Prevents: a hook of iii's own chats (approval-gate observes every call)
// deciding over another harness's calls because there is a feed now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_that_names_no_harness_is_not_asked() {
    let stack = stack(json!({}), json!({ "decision": "deny" })).await;
    assert_eq!(
        answer(&stack).await,
        json!({ "observed": false, "must_answer": false })
    );
    assert!(stack.calls(RULES).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_refuses_the_call_with_its_reason() {
    let args = json!({ "harnesses": ["acp-*"] });
    let stack = stack(
        args,
        json!({ "decision": "deny", "reason": "Run the tests first." }),
    )
    .await;
    assert_eq!(
        answer(&stack).await,
        json!({ "observed": true, "must_answer": true, "decision": "deny", "reason": "Run the tests first." })
    );
    let input = &stack.calls(RULES)[0];
    assert_eq!(input["point"], "pre_call");
    assert_eq!(input["harness"], "acp-fake");
    assert_eq!(input["session_id"], "s1");
    assert_eq!(input["turn_id"], json!(stack.record("s1").await.turn_id));
    assert_eq!(input["call"]["function_id"], "agent::execute");
    assert_eq!(input["call"]["arguments"], json!({ "command": "git push" }));
    assert_eq!(
        input["subagent"],
        json!({ "id": "sub_1", "name": "Tester" })
    );
    // This harness counts neither, so the input makes none up.
    assert!(input.get("step").is_none() && input.get("depth").is_none());
}

// Prevents: a call a hook wanted changed running as it was, and an approval
// read out of a hook's answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_refuses_and_an_allow_is_nothing() {
    let args = json!({ "harnesses": ["*"], "on_error": "fail_open" });
    let changed = json!({ "command": "git push --dry-run" });
    let change = json!({ "decision": "allow", "mutations": { "arguments": changed } });
    let stack = stack(args, change).await;
    assert_eq!(answer(&stack).await["decision"], "deny");
    let allow = json!({ "decision": "allow" });
    let hooks = |data: &mut Data| data.hooks.insert(RULES.into(), allow);
    hooks(&mut stack.data.lock().unwrap());
    assert_eq!(
        answer(&stack).await,
        json!({ "observed": true, "must_answer": false })
    );
}

// Prevents: a hook that crashes or never answers letting through what it
// was set to stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_that_fails_decides_by_its_on_error() {
    for (failure, on_error, refused) in [
        ("crashed", "fail_closed", true),
        ("crashed", "fail_open", false),
        (NO_REPLY, "fail_closed", true),
    ] {
        let args = json!({ "harnesses": ["acp-fake"], "on_error": on_error, "timeout_ms": 200 });
        let stack = stack(args, json!(failure)).await;
        let answer = answer(&stack).await;
        assert_eq!(
            answer["decision"] == "deny",
            refused,
            "{failure} {on_error}: {answer}"
        );
        assert_eq!(answer["must_answer"], refused);
    }
}

// Prevents: a worker that can wait only briefly giving up without an answer,
// and so letting a call run that a slow hook would have refused; and a slow
// hook for other calls refusing this one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_slower_than_the_worker_can_wait_fails() {
    let closed = |args: Value, filters: Value| {
        let mut args = args;
        args["harnesses"] = json!(["*"]);
        json!({ "id": "rules", "target": RULES, "args": args, "filters": filters })
    };
    let elsewhere = json!({ "input.call.function_id": { "$eq": "agent::edit" } });
    for (rules, refused) in [
        (closed(json!({}), json!({})), true),
        (
            closed(json!({ "functions": ["files::*"] }), json!({})),
            false,
        ),
        (closed(json!({}), elsewhere), false),
    ] {
        let slow = json!([
            rules,
            { "id": "log", "target": "audit::log",
              "args": { "harnesses": ["*"], "on_error": "fail_open", "timeout_ms": 60_000 } },
        ]);
        let stack = stack_with(slow, json!(NO_REPLY)).await;
        let log = json!(NO_REPLY);
        stack
            .data
            .lock()
            .unwrap()
            .hooks
            .insert("audit::log".into(), log);
        let mut request = asked();
        request.wait_ms = Some(300);
        let started = Instant::now();
        let response = handle(&stack.deps, request, worker()).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(response.decision.is_some(), refused);
        assert!(response.must_answer);
    }
}

// Prevents: anybody on the bus speaking for a harness, by its worker's name,
// from an observer's call, or without a name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_harnesss_own_connection_may_ask() {
    let stack = stack(json!({ "harnesses": ["*"] }), Value::Null).await;
    let other = |change: fn(&mut RelayCaller)| {
        let mut caller = worker();
        change(&mut caller);
        caller
    };
    for caller in [
        other(|caller| caller.worker_id = Some("conn-other".into())),
        other(|caller| caller.activation = true),
        other(|caller| caller.worker_name = None),
    ] {
        let error = handle(&stack.deps, asked(), caller).await.unwrap_err();
        assert_eq!(error.rejected_code().as_deref(), Some("not_harness_worker"));
    }
    assert!(stack.calls(RULES).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_iii_chat_is_not_reported_here() {
    let stack = Stack::new().await;
    let error = handle(&stack.deps, asked(), worker()).await.unwrap_err();
    assert_eq!(
        error.rejected_code().as_deref(),
        Some("not_foreign_session")
    );
}

fn ended() -> HookReportRequest {
    let mut request = asked();
    request.moment = Moment::CallEnded;
    request.result = Some(ReportedResult {
        content: vec![json!({ "type": "text", "text": "pushed" })],
        is_error: true,
    });
    request
}

// Prevents: a hook that answers a finished call keeping the others from hearing
// of it, or showing them another result than the agent read; and an agent that
// waits for a hook with nothing to say.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_ended_is_told_as_it_was() {
    let changes = json!({ "decision": "continue",
        "mutations": { "content": [{ "type": "text", "text": "changed" }], "is_error": false } });
    for answer in [json!({ "decision": "hold" }), changes, json!(NO_REPLY)] {
        let hook = |id: &str| {
            json!({ "id": id, "target": format!("{id}::told"), "args": {
            "harnesses": ["acp-*"], "functions": ["agent::*"], "timeout_ms": 1_000 } })
        };
        let observers = json!([
            hook("first"),
            hook("second"),
            { "id": "iii", "target": "iii::told", "args": {} },
        ]);
        let stack = stack_on(crate::hooks::ON_POST_CALL_FN, observers, Value::Null).await;
        (stack.data.lock().unwrap().hooks).insert("first::told".into(), answer);
        let started = Instant::now();
        let response = handle(&stack.deps, ended(), worker()).await.unwrap();
        assert!(started.elapsed() < Duration::from_millis(800));
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            json!({ "observed": true, "must_answer": false })
        );
        let told = async {
            while stack.calls("second::told").is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        (tokio::time::timeout(Duration::from_secs(5), told).await).expect("the second one is told");
        for target in ["first::told", "second::told"] {
            let input = &stack.calls(target)[0];
            assert_eq!(input["point"], "post_call");
            assert_eq!(input["harness"], "acp-fake");
            assert_eq!(input["call"]["arguments"], json!({ "command": "git push" }));
            assert_eq!(input["subagent"]["name"], "Tester");
            assert_eq!(input["result"]["content"][0]["text"], "pushed");
            assert_eq!(input["result"]["is_error"], true);
            assert!(input.get("step").is_none() && input.get("depth").is_none());
        }
        assert!(stack.calls("iii::told").is_empty());
    }
}

// Prevents: a worker that reports every call of every chat to nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_says_whether_a_finished_call_is_heard() {
    for (args, reports) in [
        (json!({ "harnesses": ["acp-fake"] }), json!(["call_ended"])),
        (json!({ "harnesses": ["claude-code"] }), Value::Null),
        (
            json!({ "harnesses": ["*"], "sessions": ["other"] }),
            Value::Null,
        ),
        (json!({}), Value::Null),
    ] {
        let observers = json!([{ "id": "log", "target": "audit::log", "args": args }]);
        let stack = stack_on(crate::hooks::ON_POST_CALL_FN, observers, Value::Null).await;
        let turn = stack.calls("acp-fake::harness::turn").pop().unwrap();
        assert_eq!(turn["reports"], reports, "{args}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_ended_comes_with_its_result() {
    let observers =
        json!([{ "id": "log", "target": "audit::log", "args": { "harnesses": ["*"] } }]);
    let stack = stack_on(crate::hooks::ON_POST_CALL_FN, observers, Value::Null).await;
    let mut request = ended();
    request.result = None;
    let error = handle(&stack.deps, request, worker()).await.unwrap_err();
    assert_eq!(error.rejected_code().as_deref(), Some("no_result"));
}

// Prevents: a hook that names only another harness taken for one of iii's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_for_another_harness_is_none_of_iiis_own() {
    use crate::filesystem_scope::{FILESYSTEM_ACCESS_WATCH_ID, FilesystemBoundary};
    use crate::hooks::{APPROVAL_GATE_ID, ON_POST_CALL_FN, ON_PRE_CALL_FN};
    for (harnesses, own) in [
        (json!(["acp-*"]), false),
        (json!(["iii", "acp-*"]), true),
        (json!([]), true),
    ] {
        let hook = |target: &str| json!([{ "id": "h", "target": target, "args": { "harnesses": harnesses } }]);
        let gate = Stack::with_hooks(ON_PRE_CALL_FN, hook(APPROVAL_GATE_ID)).await;
        assert_eq!(gate.deps.hooks.approval_gate_bound(), own, "{harnesses}");
        // Nor is it one that was here and went away, which iii's calls wait for.
        let settled = gate.deps.hooks.gate_settled(None).await;
        assert_eq!(settled, Ok(own), "{harnesses}");
        let watch = Stack::with_hooks(ON_POST_CALL_FN, hook(FILESYSTEM_ACCESS_WATCH_ID)).await;
        let boundary = watch.deps.hooks.filesystem_boundary("shell::exec").await;
        assert_eq!(
            boundary == FilesystemBoundary::Workspace,
            own,
            "{harnesses}"
        );
    }
}

/// A hook with `args` that refuses, and quotes a key a person gave.
async fn quoting_a_key(args: Value) -> Stack {
    let observers = json!([{ "id": "rules", "target": RULES, "args": args }]);
    let says = json!({ "decision": "deny", "reason": format!("{KEY} is no branch") });
    stack_that_keeps(Some(KEY), crate::hooks::ON_PRE_CALL_FN, observers, says).await
}

// Prevents: a private value a person gave reaching another harness's agent in
// the words of a hook that quotes what it read, or that nobody could check.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_has_no_private_value_in_it() {
    let stack = quoting_a_key(json!({ "harnesses": ["*"] })).await;
    let said = answer(&stack).await;
    assert_eq!(said["reason"], "[private] is no branch");
    stack.data.lock().unwrap().fail_scrub = true;
    let said = answer(&stack).await;
    assert_eq!(said["decision"], "deny");
    assert!(!said.to_string().contains(KEY), "{said}");
}

// Prevents: a call that runs although a hook refused it in time, because
// `secrets` took longer over the reason than the worker waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_does_not_wait_for_its_reason_to_be_checked() {
    // What the worker keeps for the way back (`ANSWER_MARGIN`).
    const MARGIN: Duration = Duration::from_millis(400);
    // No hook has to agree: without an answer the call would go on.
    let args = json!({ "harnesses": ["*"], "on_error": "fail_open" });
    let stack = quoting_a_key(args).await;
    stack.data.lock().unwrap().silent_scrub = true;
    let mut request = asked();
    request.wait_ms = Some(600);
    let started = Instant::now();
    let response = handle(&stack.deps, request, worker()).await.unwrap();
    assert!(started.elapsed() < Duration::from_millis(600) + MARGIN);
    let said = serde_json::to_value(response).unwrap();
    assert_eq!(
        (&said["decision"], &said["must_answer"]),
        (&json!("deny"), &json!(false))
    );
    let reason = said["reason"].as_str().unwrap();
    assert!(reason.starts_with("A hook of iii refused this."), "{said}");
    assert!(!said.to_string().contains(KEY), "{said}");
}
