//! iii's hooks at the PreToolUse gate, with the harness's answers made up.

use super::*;
use crate::cli::hooks::GATE;
use crate::cli::message::Owed;
use crate::cli::sess::Sess;
use crate::cli::worker::tests_support::{self, calls, reply};

/// A worker following `c1` (Claude session `u1`), its engine calls recorded.
fn worker(root: &Path) -> Arc<Worker> {
    let w = tests_support::worker(&root.join("state"));
    std::fs::create_dir_all(w.config.hook_socket().parent().unwrap()).unwrap();
    let mut session = Sess::new("c1", &root.to_string_lossy());
    session.claude_session_id = Some("u1".into());
    session.started = true;
    w.world().sessions.insert("c1".into(), session);
    w.mark_resumed();
    tests_support::record_calls(&w);
    w
}

fn event(tool: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse", "session_id": "u1", "cwd": "/w",
        "tool_name": tool, "tool_use_id": "toolu_1",
        "tool_input": { "command": "git push" },
        GATE: true, WAITS: true,
    })
}

async fn gate(w: &Arc<Worker>, event: Value) -> Option<Value> {
    w.on_hook(event, Abort::default()).await
}

fn decision(answer: &Option<Value>) -> &str {
    let answer = answer.as_ref().map(|a| &a["hookSpecificOutput"]);
    answer
        .and_then(|a| a["permissionDecision"].as_str())
        .unwrap_or("none")
}

fn unreachable_harness(w: &Worker) {
    reply(
        w,
        REPORT_FN,
        |_| json!({ "__error": "function_not_found: gone" }),
    );
}

#[tokio::test]
async fn a_hook_is_asked_with_the_transcripts_names_and_its_refusal_stands() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "observed": true, "must_answer": true, "decision": "deny", "reason": "Run the tests first." }),
    );
    let mut call = event("Bash");
    call["agent_id"] = json!("a1");
    call["agent_type"] = json!("Explore");
    let answer = gate(&w, call).await.unwrap();
    assert_eq!(
        answer,
        json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "Run the tests first.",
        } })
    );
    let asked: Vec<Value> = calls(&w)
        .into_iter()
        .filter_map(|(f, p)| (f == REPORT_FN).then_some(p))
        .collect();
    assert_eq!(
        asked,
        [json!({
            "session_id": "c1",
            "moment": "call_starting",
            "call": { "id": "toolu_1", "function_id": "claude-code::Bash", "arguments": { "command": "git push" } },
            "subagent": { "id": "a1", "name": "Explore" },
            "wait_ms": 51_600,
        })]
    );
}

// Prevents: an answer that is no refusal approving a call.
#[tokio::test]
async fn no_objection_and_claudes_own_question_leave_the_call_alone() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "observed": true, "decision": "allow" }),
    );
    assert_eq!(gate(&w, event("Bash")).await, None);
    let asked = calls(&w).len();
    assert_eq!(gate(&w, event("AskUserQuestion")).await, None);
    assert_eq!(
        calls(&w).len(),
        asked,
        "a question to the person is no call"
    );
}

// Prevents: a check that must pass being skipped because the harness, or
// this worker, is away for a moment; and every other chat standing still
// meanwhile.
#[tokio::test]
async fn while_nobody_can_ask_only_a_chat_whose_hooks_must_answer_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    let file = closed_file(&w.config.hook_socket());
    unreachable_harness(&w);
    assert_eq!(gate(&w, event("Bash")).await, None);
    assert_eq!(offline(&file, &event("Bash")), None);

    reply(
        &w,
        REPORT_FN,
        |_| json!({ "observed": true, "must_answer": true }),
    );
    assert_eq!(gate(&w, event("Bash")).await, None);
    unreachable_harness(&w);
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    assert_eq!(decision(&offline(&file, &event("Bash"))), "deny");
    assert_eq!(offline(&file, &event("AskUserQuestion")), None);
    let mut other = event("Bash");
    other["session_id"] = json!("u2");
    assert_eq!(offline(&file, &other), None);
    // The next worker knows it too.
    assert!(Closed::load(&w.config.hook_socket()).contains("u1"));

    // The hook is gone: so is the rule.
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "observed": false, "must_answer": false }),
    );
    assert_eq!(gate(&w, event("Bash")).await, None);
    assert_eq!(offline(&file, &event("Bash")), None);
    // A file nobody can read refuses, and so does the next worker for every
    // session it knows, until the harness has answered for it.
    std::fs::write(&file, "half a fi").unwrap();
    assert_eq!(decision(&offline(&file, &event("Bash"))), "deny");
    let next = Closed::load(&w.config.hook_socket());
    next.mend(["u1".to_string(), "u2".to_string()]);
    next.set("u1", false);
    assert_eq!(offline(&file, &event("Bash")), None);
    assert_eq!(decision(&offline(&file, &other)), "deny");
    // One that could be read is left as it is.
    Closed::load(&w.config.hook_socket()).mend(["u1".to_string()]);
    assert_eq!(offline(&file, &event("Bash")), None);
}

// Prevents: the hook command going by an old file for as long as the worker
// runs, after one write that failed.
#[test]
fn a_file_that_could_not_be_written_is_written_with_the_next_call() {
    let root = tempfile::tempdir().unwrap();
    let socket = root.path().join("hook.sock");
    let closed = Closed::load(&socket);
    // A folder where the file goes: it cannot be written.
    std::fs::create_dir_all(closed_file(&socket)).unwrap();
    closed.set("u1", true);
    std::fs::remove_dir(closed_file(&socket)).unwrap();
    closed.set("u1", true);
    assert!(Closed::load(&socket).contains("u1"));
}

// Prevents: a Stop that comes while a hook thinks being forgotten, and the
// call it was for running.
#[tokio::test]
async fn a_stop_while_the_hook_thinks_wins() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(&w, REPORT_FN, |_| json!({ "__wait_ms": 200 }));
    let stopping = w.clone();
    let stop = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        stopping.with("c1", |s| s.stop_owed = Some(Owed::now(s)));
    });
    let answer = gate(&w, event("Bash")).await.unwrap();
    stop.await.unwrap();
    assert_eq!(answer["continue"], false);
    assert_eq!(answer["stopReason"], "Stopped from the Chat.");
}

// Prevents: every tool call of every chat waiting out the whole deadline
// while the engine restarts.
#[tokio::test]
async fn without_the_engine_the_gate_does_not_wait() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    *w.calls.lock().unwrap() = None;
    let answer = tokio::time::timeout(Duration::from_secs(1), gate(&w, event("Bash"))).await;
    assert_eq!(answer.expect("no wait"), None);
    w.closed.set("u1", true);
    let answer = tokio::time::timeout(Duration::from_secs(1), gate(&w, event("Bash"))).await;
    assert_eq!(decision(&answer.expect("no wait")), "deny");
}

// Prevents: a question about a call that a hook refuses anyway, and a hook's
// silence letting a call past the limits.
#[tokio::test]
async fn the_limits_are_asked_after_the_hooks() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    w.with("c1", |s| s.limited = true);
    let limits = "harness::limits::check";
    reply(
        &w,
        limits,
        |_| json!({ "calls_iii": true, "decision": "ask", "reason": "Ask first." }),
    );
    reply(&w, REPORT_FN, |_| json!({ "decision": "deny" }));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "deny");
    assert!(calls(&w).iter().all(|(function, _)| function != limits));
    reply(&w, REPORT_FN, |_| json!({ "observed": true }));
    assert_eq!(decision(&gate(&w, event("Bash")).await), "ask");
}

#[tokio::test]
async fn a_call_taken_back_is_not_answered() {
    let root = tempfile::tempdir().unwrap();
    let w = worker(root.path());
    reply(
        &w,
        REPORT_FN,
        |_| json!({ "__wait_ms": 5_000, "decision": "deny" }),
    );
    let abort = Abort::default();
    let fired = abort.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        fired.fire();
    });
    let answer = w.on_hook(event("Bash"), abort);
    let answer = tokio::time::timeout(Duration::from_secs(2), answer).await;
    assert_eq!(answer.expect("no wait for the hook"), None);
}
