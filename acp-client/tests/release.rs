#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::release`, which `harness::switch` calls between
//! turns, and a turn for another agent than the one that ran the
//! conversation.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

const RELEASE: &str = "acp-fake::harness::release";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    let frames = s.log().into_iter().filter(|f| f["method"] == method);
    frames.map(|f| f["params"].clone()).collect()
}

/// Of `fake`: the list is sorted by key.
async fn live_sessions(s: &Started) -> usize {
    s.manager.list().await.agents[0].live_sessions
}

async fn release_as(s: &Started, id: &str, session: &str) -> Value {
    let payload = json!({"session_id": session, "_caller_worker_id": "w"});
    s.host.invoke(id, payload).await.unwrap()
}

async fn release(s: &Started, session: &str) -> Value {
    release_as(s, RELEASE, session).await
}

/// The agent says "between" 200 ms after its first answer; with 30 s of
/// quiet that message stays open until its process stops.
fn talks_after(run: RunTimings) -> (Value, RunTimings) {
    let script = json!({"prompts": [{
        "updates": [msg("first")], "later_delay_ms": 200, "later": [msg("between")],
    }]});
    (
        script,
        RunTimings {
            quiet: Duration::from_secs(30),
            ..run
        },
    )
}

/// A transcript entry whose id contains `part` was appended.
fn appended(s: &Started, part: &str) -> bool {
    s.host.calls().into_iter().any(|(f, p)| {
        f == "session::append" && p["entry_id"].as_str().unwrap_or_default().contains(part)
    })
}

/// A transcript entry whose id contains `part` was closed.
fn closed(s: &Started, part: &str) -> bool {
    s.host.calls().into_iter().any(|(f, p)| {
        f == "session::update-message"
            && p.get("stop_reason").is_some()
            && p["entry_id"].as_str().unwrap_or_default().contains(part)
    })
}

/// `completed` returns once the report is sent; the turn frees its slot
/// right after it clears the row's turn.
async fn turn_over(s: &Started, session: &str) {
    eventually("the turn is over", || async {
        let row = s.host.state_value(SESSION_SCOPE, session);
        row.is_some_and(|r| r.get("turn_id").is_none())
    })
    .await;
}

#[tokio::test]
async fn release_is_busy_while_a_turn_runs() {
    let s = boot(
        json!({"prompts": [{"then": "stall"}]}),
        json!({}),
        fast_run(),
    )
    .await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        !logged(&s, "session/prompt").is_empty()
    })
    .await;

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "busy", "reason": "turn"})
    );
    assert_eq!(live_sessions(&s).await, 1);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["acp_session_id"], "fake-1");
}

#[tokio::test]
async fn release_is_busy_while_the_turn_reports() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let away = Arc::new(AtomicBool::new(true));
    let gate = away.clone();
    s.host.answer_with("harness::turn::report", move |_| {
        match gate.load(Ordering::SeqCst) {
            true => Err("harness::turn::report is not registered".into()),
            false => Ok(json!({"ok": true})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the report is tried", || async {
        !s.host.reports("s1").is_empty()
    })
    .await;

    assert_eq!(
        release(&s, "s1").await,
        json!({"status": "busy", "reason": "turn"})
    );
    away.store(false, Ordering::SeqCst);
    eventually("release goes through once the turn is over", || async {
        release(&s, "s1").await == json!({"status": "released"})
    })
    .await;
}

#[tokio::test]
async fn release_stops_the_parked_process_before_it_answers_and_clears_the_row() {
    let (script, run) = talks_after(fast_run());
    let s = boot(script, json!({}), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent talks between turns", || async {
        appended(&s, "t1_after")
    })
    .await;
    assert!(!closed(&s, "t1_after"));
    let n = s.host.calls().len();

    assert_eq!(release(&s, "s1").await, json!({"status": "released"}));
    assert!(
        closed(&s, "t1_after"),
        "the process's last writes came after the answer"
    );
    // The switch holds the session lock: release calls nothing of the harness.
    let after: Vec<String> = s
        .host
        .calls()
        .split_off(n)
        .into_iter()
        .map(|(f, _)| f)
        .collect();
    assert!(
        !after.iter().any(|f| f.starts_with("harness::")),
        "{after:?}"
    );
    assert_eq!(live_sessions(&s).await, 0);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["agent"], "fake");
    assert!(row.get("acp_session_id").is_none(), "{row}");
    assert_eq!((&row["fingerprint"], &row["cwd"]), (&json!(""), &json!("")));

    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert!(logged(&s, "session/resume").is_empty());
    assert_eq!(logged(&s, "session/new").len(), 2);
}

#[tokio::test]
async fn release_waits_for_a_process_still_stopping() {
    let idle = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let (mut script, run) = talks_after(idle);
    // The idle stop then sits in `session/close` for its whole 5 s timeout.
    script["answers"] = json!({"session/close": {"hang": true}});
    let s = boot(script, json!({}), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop began", || async {
        !logged(&s, "session/close").is_empty()
    })
    .await;
    // The next turn leaves that process to finish its stop.
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    turn_over(&s, "s1").await;
    assert!(!closed(&s, "t1_after"));

    assert_eq!(release(&s, "s1").await, json!({"status": "released"}));
    assert!(
        closed(&s, "t1_after"),
        "release answered before the stopping process ended"
    );
}

#[tokio::test]
async fn release_with_no_conversation_clears_the_row_and_keeps_its_turn() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let report =
        json!({"session_id": "s9", "turn_id": "t9", "kind": "completed", "status": "completed"});
    s.host.set_state_value(
        SESSION_SCOPE,
        "s9",
        json!({
            "session_id": "s9", "agent": "fake", "fingerprint": "f", "cwd": "/tmp",
            "acp_session_id": "fake-1", "turn_id": "t9", "report": report,
        }),
    );

    assert_eq!(release(&s, "s9").await, json!({"status": "released"}));
    let row = s.host.state_value(SESSION_SCOPE, "s9").unwrap();
    assert!(row.get("acp_session_id").is_none(), "{row}");
    assert_eq!((&row["fingerprint"], &row["cwd"]), (&json!(""), &json!("")));
    assert_eq!(row["turn_id"], "t9");
    assert_eq!(row["report"], report);
    assert_eq!(
        release(&s, "s-unknown").await,
        json!({"status": "released"})
    );
    assert!(s.host.state_value(SESSION_SCOPE, "s-unknown").is_none());
}

#[tokio::test]
async fn any_agents_release_frees_the_session() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    turn_over(&s, "s1").await;
    assert_eq!(live_sessions(&s).await, 1);

    let answer = release_as(&s, "acp-other::harness::release", "s1").await;
    assert_eq!(answer, json!({"status": "released"}));
    assert_eq!(live_sessions(&s).await, 0);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert!(row.get("acp_session_id").is_none(), "{row}");
}
