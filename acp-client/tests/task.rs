#![cfg(feature = "test-fixtures")]
//! `acp-<key>::task` against the fake ACP agent: the task goes to
//! `harness::send` for the agent's own harness, and the end of the turn it
//! runs in is written to `agent_tasks`, once. The harness is faked: its
//! `harness::send` answers, and the test starts the turn the harness would.

mod support;

use acp_client::task::{STOPPED, TASK_SCOPE};
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

const TASK: &str = "acp-fake::task";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

/// The harness accepts every send and starts its turn as `t1`.
fn accepting(s: &Started) {
    s.host.answer_with("harness::send", |p| {
        Ok(json!({"session_id": p["session_id"], "turn_id": "t1", "accepted": true}))
    });
}

fn sends(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, _)| id == "harness::send")
        .map(|(_, p)| p)
        .collect()
}

/// Every `agent_tasks` write so far.
fn outcomes(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, p)| id == "state::set" && p["scope"] == TASK_SCOPE)
        .map(|(_, p)| p)
        .collect()
}

/// The outcome of `session`, without its time.
fn outcome(s: &Started, session: &str) -> Value {
    let mut value = s.host.state_value(TASK_SCOPE, session).expect("an outcome");
    let at = value.as_object_mut().unwrap().remove("updated_at_ms");
    assert!(at.and_then(|at| at.as_u64()).is_some_and(|at| at > 0));
    value
}

async fn task(s: &Started, payload: Value) -> Result<Value, String> {
    s.host.invoke(TASK, payload).await
}

#[tokio::test]
async fn a_task_is_sent_to_its_own_harness_and_returns_at_once() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    accepting(&s);
    let folder = s.folder.path().to_str().unwrap();
    let request = json!({"task": "List the files", "session_id": "s1", "parent_session_id": "p1",
        "cwd": folder, "model": "fake-smart", "_caller_worker_id": "w"});
    let answer = task(&s, request).await.unwrap();
    assert_eq!(answer, json!({"session_id": "s1", "started": true}));
    assert_eq!(
        sends(&s),
        [
            json!({"harness": "acp-fake", "session_id": "s1", "message": "List the files",
            "model": "fake-smart", "options": {"metadata": {"fs_scope": {"root": folder}}},
            "session": {"metadata": {"parent_session_id": "p1", "spawned_by": "agent"}}})
        ]
    );
    // No turn ran: nothing is written yet.
    assert!(outcomes(&s).is_empty());

    // One task at a time in a session.
    let again = task(&s, json!({"task": "again", "session_id": "s1"})).await;
    assert!(again.unwrap_err().contains("already running"));
    assert_eq!(sends(&s).len(), 1);
    assert!(task(&s, json!({"task": " "})).await.is_err());

    // A session id left out is minted.
    let minted = task(&s, json!({"task": "x"})).await.unwrap();
    let id = minted["session_id"].as_str().unwrap();
    assert!(id.starts_with("s_") && id.len() > 10, "{id}");
    assert_eq!(
        sends(&s)[1],
        json!({"harness": "acp-fake", "session_id": id, "message": "x"})
    );
}

#[tokio::test]
async fn a_completed_turn_writes_the_agents_last_reply_once() {
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute", "title": "Run ls", "status": "pending"});
    let done =
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
    let updates = [msg("Looking."), call, done, msg("Done: "), msg("42")];
    let s = boot(
        json!({"prompts": [{"updates": updates}]}),
        json!({}),
        fast_run(),
    )
    .await;
    // A person's turn in another session of the same harness.
    s.turn("s2", "t9", json!({})).await.unwrap();
    s.completed("s2", "t9").await;
    accepting(&s);
    let request = json!({"task": "Count", "session_id": "s1", "parent_session_id": "p1"});
    task(&s, request).await.unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    assert_eq!(
        outcome(&s, "s1"),
        json!({"session_id": "s1", "parent_session_id": "p1", "agent": "acp-fake", "task": "Count",
            "status": "done", "result": "Done: 42", "error": null})
    );
    // The person's next message in the child writes nothing more.
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(outcomes(&s).len(), 1);
    assert!(s.host.state_value(TASK_SCOPE, "s2").is_none());
}

#[tokio::test]
async fn a_failed_turn_writes_its_error() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    accepting(&s);
    task(&s, json!({"task": "Count", "session_id": "s1"}))
        .await
        .unwrap();
    s.turn("s1", "t1", json!({"cwd": null})).await.unwrap();
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    assert_eq!(
        outcome(&s, "s1"),
        json!({"session_id": "s1", "parent_session_id": null, "agent": "acp-fake", "task": "Count",
            "status": "error", "result": null, "error": completed["reason"]})
    );
}

#[tokio::test]
async fn a_stopped_turn_writes_an_error() {
    let script = json!({"prompts": [{"updates": [msg("partial")], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    accepting(&s);
    task(&s, json!({"task": "Wait", "session_id": "s1"}))
        .await
        .unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        s.methods().contains(&"session/prompt".to_string())
    })
    .await;
    let cancel = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    let outcome = outcome(&s, "s1");
    assert_eq!(outcome["status"], "error");
    assert_eq!(outcome["error"], STOPPED);
    assert_eq!(outcome["result"], "partial");
}

#[tokio::test]
async fn a_turn_the_worker_refuses_writes_its_error() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    accepting(&s);
    task(&s, json!({"task": "Count", "session_id": "s1"}))
        .await
        .unwrap();
    let refused = s.turn("s1", "t1", json!({"harness": "acp-other"})).await;
    let error = refused.unwrap_err();
    assert_eq!(outcome(&s, "s1")["status"], "error");
    assert_eq!(outcome(&s, "s1")["error"], error);
    assert_eq!(outcomes(&s).len(), 1);
}

#[tokio::test]
async fn a_refused_send_returns_its_error_and_writes_nothing() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let refusal =
        r#"handler error: {"code":"harness_unavailable","message":"Fake is not available."}"#;
    s.host
        .answer_with("harness::send", move |_| Err(refusal.to_string()));
    let refused = task(&s, json!({"task": "Count", "session_id": "s1"})).await;
    assert_eq!(refused.unwrap_err(), refusal);
    // A later turn in that session is not the task's.
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert!(outcomes(&s).is_empty());
    // The session can be given a task again.
    accepting(&s);
    let again = task(&s, json!({"task": "Count", "session_id": "s1"})).await;
    assert_eq!(again.unwrap()["started"], true);
}
