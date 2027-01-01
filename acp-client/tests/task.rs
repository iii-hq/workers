#![cfg(feature = "test-fixtures")]
//! `acp-<key>::task` against the fake ACP agent: the task goes to
//! `harness::send` for the agent's own harness, and the end of the turn it
//! runs in is written to `agent_tasks`, once. The harness is faked: its
//! `harness::send` answers, and the test starts the turn the harness would.

mod support;

use std::sync::{Arc, Mutex, mpsc};

use acp_client::task::{DECLINED, STOPPED, TASK_SCOPE};
use serde_json::{Value, json};
use support::{Started, ask_open_echo, boot, eventually, fast_run};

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

/// The turn fields that carry the `nth` send's message: the harness writes
/// it as `e_idem_` and the send's idempotency key.
fn carries(s: &Started, nth: usize) -> Value {
    let key = sends(s)[nth]["idempotency_key"]
        .as_str()
        .unwrap()
        .to_string();
    json!({"user_entry_id": format!("e_idem_{key}")})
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
    let mut sent = sends(&s);
    let key = sent[0].as_object_mut().unwrap().remove("idempotency_key");
    let key = key.as_ref().and_then(Value::as_str).unwrap();
    assert!(key.starts_with("acp_task_") && key.len() > 20, "{key}");
    assert_eq!(
        sent,
        [
            json!({"harness": "acp-fake", "session_id": "s1", "message": "List the files",
            "model": "fake-smart", "options": {"metadata": {"fs_scope": {"root": folder}}},
            "session": {"title": "List the files", "metadata": {"parent_session_id": "p1", "spawned_by": "agent",
                "subagent_display": {"name": "List the files"}}}})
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
    let mut sent = sends(&s).remove(1);
    let other = sent.as_object_mut().unwrap().remove("idempotency_key");
    assert_ne!(other.as_ref().and_then(Value::as_str), Some(key));
    assert_eq!(
        sent,
        json!({"harness": "acp-fake", "session_id": id, "message": "x", "session": {"title": "x"}})
    );
}

#[tokio::test]
async fn a_task_carries_the_name_its_caller_gave() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    accepting(&s);
    let request = json!({"task": "Read every test and say what is missing.", "parent_session_id": "p1",
        "display": {"name": " Test reviewer ", "icon": "test", "color": "orange"}});
    task(&s, request).await.unwrap();
    let blank = json!({"task": "## Read *every* test\n\nThen answer.", "parent_session_id": "p1",
        "display": {"name": " ", "icon": "book"}});
    task(&s, blank).await.unwrap();
    let sent = sends(&s);
    // An icon or a color nobody draws is left out, not refused.
    assert_eq!(
        sent[0]["session"],
        json!({"title": "Test reviewer", "metadata": {"parent_session_id": "p1", "spawned_by": "agent",
            "subagent_display": {"name": "Test reviewer", "icon": "test"}}})
    );
    assert_eq!(sent[1]["session"]["title"], "Read *every* test");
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
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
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
    let mut fields = carries(&s, 0);
    fields["cwd"] = Value::Null;
    s.turn("s1", "t1", fields).await.unwrap();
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
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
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

/// The turn completes in the chat, but what was asked for isn't done.
#[tokio::test]
async fn a_task_the_agent_ends_at_a_no_is_not_done() {
    let options = json!([{"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"}]);
    let permission =
        json!({"toolCall": {"toolCallId": "c1", "title": "Run ls"}, "options": options});
    let step =
        json!({"updates": [msg("partial")], "permission": permission, "stop_reason": "cancelled"});
    let s = boot(json!({"prompts": [step]}), json!({}), fast_run()).await;
    accepting(&s);
    ask_open_echo(&s.host);
    task(&s, json!({"task": "List", "session_id": "s1"}))
        .await
        .unwrap();
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
    let card = |(id, _): &(String, Value)| id == "harness::ask::open";
    eventually("the card is open", || async {
        s.host.calls().iter().any(card)
    })
    .await;
    let no = json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
        "answers": [{"header": "Permission", "choice": "Reject"}]});
    eventually("the no is taken", || async {
        let answer = s.host.invoke("acp-fake::harness::answer", no.clone()).await;
        answer.unwrap()["delivered"] == true
    })
    .await;
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    let outcome = outcome(&s, "s1");
    assert_eq!(outcome["status"], "error");
    assert_eq!(outcome["error"], DECLINED);
    assert_eq!(outcome["result"], "partial");
}

#[tokio::test]
async fn a_turn_the_worker_refuses_writes_its_error() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    accepting(&s);
    task(&s, json!({"task": "Count", "session_id": "s1"}))
        .await
        .unwrap();
    let mut fields = carries(&s, 0);
    fields["harness"] = json!("acp-other");
    let refused = s.turn("s1", "t1", fields).await;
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
    // Sent once more under the same key before giving up.
    let sent = sends(&s);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1]);
    // A later turn in that session is not the task's, even with its message.
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
    s.completed("s1", "t1").await;
    assert!(outcomes(&s).is_empty());
    // The session can be given a task again.
    accepting(&s);
    let again = task(&s, json!({"task": "Count", "session_id": "s1"})).await;
    assert_eq!(again.unwrap()["started"], true);
}

#[tokio::test]
async fn a_queued_task_is_the_turn_that_carries_its_message() {
    let script = json!({"prompts": [{"updates": [msg("A person's answer.")]},
        {"updates": [msg("The task's answer.")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer_with("harness::send", |p| {
        Ok(json!({"session_id": p["session_id"], "turn_id": "t0", "accepted": true, "queued": true}))
    });
    task(&s, json!({"task": "Count", "session_id": "s1"}))
        .await
        .unwrap();
    // A person's message queued before the task starts first.
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert!(outcomes(&s).is_empty());
    s.turn("s1", "t2", carries(&s, 0)).await.unwrap();
    s.completed("s1", "t2").await;
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    assert_eq!(outcome(&s, "s1")["result"], "The task's answer.");
    assert_eq!(outcomes(&s).len(), 1);
}

#[tokio::test]
async fn the_send_answer_does_not_bind_the_task() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    // An answer naming another turn, as one for an earlier task can.
    s.host.answer_with("harness::send", |p| {
        Ok(json!({"session_id": p["session_id"], "turn_id": "t0", "accepted": true}))
    });
    task(&s, json!({"task": "Count", "session_id": "s1"}))
        .await
        .unwrap();
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    assert_eq!(outcome(&s, "s1")["status"], "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_that_fails_after_its_turn_started_keeps_the_task() {
    let script = json!({"prompts": [{"updates": [msg("partial")], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    let (host, folder) = (s.host.clone(), s.folder.path().to_path_buf());
    // As the harness does, the turn starts inside the send; then the answer is lost.
    s.host.answer_with("harness::send", move |p| {
        let key = p["idempotency_key"].as_str().unwrap();
        let turn = json!({"session_id": p["session_id"], "turn_id": "t1", "harness": "acp-fake",
            "message": {"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0},
            "user_entry_id": format!("e_idem_{key}"), "cwd": folder});
        let started = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(host.invoke("acp-fake::harness::turn", turn))
        });
        started?;
        Err("the connection to the engine closed".into())
    });
    let answer = task(&s, json!({"task": "Wait", "session_id": "s1"})).await;
    assert_eq!(
        answer.unwrap(),
        json!({"session_id": "s1", "started": true})
    );
    let again = task(&s, json!({"task": "again", "session_id": "s1"})).await;
    assert!(again.unwrap_err().contains("already running"));
    assert_eq!(sends(&s).len(), 1);
    eventually("the turn prompts", || async {
        s.methods().contains(&"session/prompt".to_string())
    })
    .await;
    let cancel = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    s.completed("s1", "t1").await;
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    assert_eq!(outcome(&s, "s1")["error"], STOPPED);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_takes_no_task_until_the_outcome_is_written() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    accepting(&s);
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let host = Arc::clone(&s.host);
    // Holds the outcome's write until released; other writes land at once.
    s.host.answer_with("state::set", move |p| {
        if p["scope"] == TASK_SCOPE {
            let _ = tokio::task::block_in_place(|| held.lock().unwrap().recv());
        }
        let (scope, key) = (p["scope"].as_str().unwrap(), p["key"].as_str().unwrap());
        host.set_state_value(scope, key, p["value"].clone());
        Ok(json!({}))
    });
    task(&s, json!({"task": "Count", "session_id": "s1"}))
        .await
        .unwrap();
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
    eventually("the outcome is being written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    let again = task(&s, json!({"task": "again", "session_id": "s1"})).await;
    assert!(again.unwrap_err().contains("already running"));
    release.send(()).unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(outcome(&s, "s1")["status"], "done");
    let again = task(&s, json!({"task": "again", "session_id": "s1"})).await;
    assert_eq!(again.unwrap()["started"], true);
}

#[tokio::test]
async fn a_send_that_landed_but_failed_keeps_the_task() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    // The harness queued the first send, but its answer was lost; the same
    // key again answers deduplicated.
    let seen = Mutex::new(Vec::<String>::new());
    s.host.answer_with("harness::send", move |p| {
        let key = p["idempotency_key"].as_str().unwrap().to_string();
        let mut seen = seen.lock().unwrap();
        if seen.contains(&key) {
            return Ok(
                json!({"session_id": p["session_id"], "turn_id": "t0", "accepted": true,
                "queued": true, "deduplicated": true}),
            );
        }
        seen.push(key);
        Err("timed out".into())
    });
    let answer = task(&s, json!({"task": "Count", "session_id": "s1"})).await;
    assert_eq!(
        answer.unwrap(),
        json!({"session_id": "s1", "started": true})
    );
    assert_eq!(sends(&s).len(), 2);
    // The queued turn runs later and is the task's.
    s.turn("s1", "t1", carries(&s, 0)).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the outcome is written", || async {
        !outcomes(&s).is_empty()
    })
    .await;
    assert_eq!(outcome(&s, "s1")["status"], "done");
}
