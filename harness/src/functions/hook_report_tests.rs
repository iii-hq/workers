//! `harness::hook::report` over the offline engine of the foreign-turn tests.

use super::*;
use crate::functions::ext_turn::tests::{Data, NO_REPLY, Stack, foreign_session, start};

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
    let stack = Stack::with_pre_call_hooks(observers)
        .await
        .with_fake_worker()
        .await;
    foreign_session(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.hooks.insert(RULES.into(), answer);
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
