#![cfg(feature = "test-fixtures")]
//! Stopping a turn: `acp-<key>::harness::cancel` before and during the
//! prompt, an agent that ignores the cancel, a turn the harness already
//! ended, and a new turn that supersedes a running one.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
#[cfg(unix)]
use support::fake_agent::as_program;
use support::{Started, ask_open_echo, boot, boot_with, eventually, fast_run};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

async fn cancel(s: &Started, session: &str, turn: &str) -> Value {
    let payload = json!({"session_id": session, "turn_id": turn, "_caller_worker_id": "w"});
    let answer = s.host.invoke("acp-fake::harness::cancel", payload);
    answer.await.unwrap()
}

async fn prompted(s: &Started) {
    eventually("the turn prompts", || async {
        s.methods().contains(&"session/prompt".to_string())
    })
    .await;
}

fn entry(s: &Started, id: &str) -> Option<Value> {
    let entries = s.host.transcript("s1");
    entries.into_iter().find(|e| e["id"] == id)
}

/// Waits until the first assistant entry of `turn` shows "partial".
async fn streamed_partial(s: &Started, turn: &str) {
    let id = format!("e_{turn}_1_assistant");
    eventually("the partial text is written", || async {
        entry(s, &id).is_some_and(|e| e["message"]["content"][0]["text"] == "partial")
    })
    .await;
}

async fn live_sessions(s: &Started) -> usize {
    s.manager.list().await.agents[0].live_sessions
}

#[tokio::test]
async fn cancel_sends_session_cancel_and_the_turn_ends_cancelled() {
    let script = json!({"prompts": [{"updates": [msg("partial")], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    streamed_partial(&s, "t1").await;

    assert_eq!(cancel(&s, "s1", "t1").await, json!({"cancelling": true}));
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "cancelled");
    assert!(completed.get("reason").is_none(), "{completed}");
    assert_eq!(
        logged(&s, "session/cancel"),
        [json!({"sessionId": "fake-1"})]
    );
    let assistant = entry(&s, "e_t1_1_assistant").unwrap();
    assert_eq!(assistant["message"]["stop_reason"], "aborted");
    let notice = entry(&s, "e_t1_stopped").expect("the stop notice");
    assert_eq!(notice["custom"]["custom_type"], "notice");
    assert_eq!(
        notice["custom"]["data"],
        json!({"reason": "stopped", "message": "stopped by user."})
    );
}

// Prevents: a turn the agent ended itself (after a declined question, say)
// reading as stopped by the person, who stopped nothing.
#[tokio::test]
async fn a_turn_the_agent_stops_itself_does_not_say_the_person_stopped_it() {
    let step = json!({"updates": [msg("partial")], "then": "end", "stop_reason": "cancelled"});
    let s = boot(json!({"prompts": [step]}), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(logged(&s, "session/cancel").is_empty());
    // Under the id the harness writes "stopped by user." at for every
    // cancelled turn: an entry already there stays, so that line never shows.
    let notice = entry(&s, "e_t1_stopped").expect("the notice");
    assert_eq!(
        notice["custom"]["data"],
        json!({"reason": "cancelled", "message": "The agent stopped the turn itself.", "tone": "warn"})
    );
    assert!(entry(&s, "e_t1_stopped_early").is_none());
}

#[tokio::test]
async fn an_agent_that_ignores_cancel_is_killed_after_the_grace() {
    let script = json!({"ignore_cancel": true, "prompts": [{"then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;

    let asked = Instant::now();
    assert_eq!(cancel(&s, "s1", "t1").await, json!({"cancelling": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "{:?}",
        asked.elapsed()
    );
    eventually("the killed process is gone", || async {
        live_sessions(&s).await == 0
    })
    .await;

    s.agent
        .rewrite(json!({"prompts": [{"updates": [msg("ok")]}]}));
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(logged(&s, "session/resume")[0]["sessionId"], "fake-1");
}

#[tokio::test]
async fn cancel_before_the_prompt_never_prompts() {
    let script = json!({"answers": {"initialize": {"hang": true}}});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn starts the agent", || async {
        s.methods().contains(&"initialize".to_string())
    })
    .await;

    assert_eq!(cancel(&s, "s1", "t1").await, json!({"cancelling": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(
        !s.methods().contains(&"session/prompt".to_string()),
        "{:?}",
        s.methods()
    );
}

#[tokio::test]
async fn cancel_while_the_turn_closes_what_the_agent_said_between_turns_never_prompts() {
    let script = json!({"prompts": [
        {"updates": [msg("first")], "later_delay_ms": 200, "later": [msg("between")]},
        {"updates": [msg("second")]},
    ]});
    // What the agent says between turns stays open until the next turn.
    let run = RunTimings {
        quiet: Duration::from_secs(30),
        ..fast_run()
    };
    let s = boot(script, json!({}), run).await;
    let blocked = Arc::new(AtomicBool::new(true));
    let block = blocked.clone();
    s.host.answer_with("session::update-message", move |p| {
        let closing = p.get("stop_reason").is_some()
            && p["entry_id"]
                .as_str()
                .unwrap_or_default()
                .contains("t1_after");
        match closing && block.load(Ordering::SeqCst) {
            true => Err("refused".into()),
            false => Ok(json!({})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent says something between turns", || async {
        let calls = s.host.calls().into_iter();
        calls.filter(|(f, _)| f == "session::append").any(|(_, p)| {
            p["entry_id"]
                .as_str()
                .unwrap_or_default()
                .contains("t1_after")
        })
    })
    .await;

    s.turn("s1", "t2", json!({})).await.unwrap();
    eventually("the turn closes it before its prompt", || async {
        let calls = s.host.calls().into_iter();
        calls
            .filter(|(f, _)| f == "session::update-message")
            .any(|(_, p)| {
                p.get("stop_reason").is_some()
                    && p["entry_id"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("t1_after")
            })
    })
    .await;
    assert_eq!(cancel(&s, "s1", "t2").await, json!({"cancelling": true}));
    blocked.store(false, Ordering::SeqCst);
    assert_eq!(s.completed("s1", "t2").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
    // Never prompted, the process is kept for the next turn.
    assert_eq!(live_sessions(&s).await, 1);
}

#[tokio::test]
async fn cancel_for_an_unknown_or_ended_turn_is_false() {
    let script = json!({"prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    assert_eq!(cancel(&s, "s9", "t9").await, json!({"cancelling": false}));

    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(cancel(&s, "s1", "t2").await, json!({"cancelling": false}));
    eventually("the ended turn cannot be cancelled", || async {
        cancel(&s, "s1", "t1").await == json!({"cancelling": false})
    })
    .await;
}

#[tokio::test]
async fn a_stale_progress_report_cancels_and_writes_nothing_more() {
    let usage = json!({"sessionUpdate": "usage_update", "used": 10, "size": 1000});
    let script = json!({"prompts": [{"updates": [usage, msg("late")], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer_with("harness::turn::report", |report| {
        Ok(if report["kind"] == "progress" {
            json!({"ok": false, "stale": true})
        } else {
            json!({})
        })
    });
    s.turn("s1", "t1", json!({})).await.unwrap();

    eventually("session/cancel", || async {
        logged(&s, "session/cancel") == [json!({"sessionId": "fake-1"})]
    })
    .await;
    eventually("the turn is cleared from the row", || async {
        let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
        row["acp_session_id"] == "fake-1" && row.get("turn_id").is_none()
    })
    .await;
    // The slot is freed after the row: once cancel answers false the task is over.
    eventually("the turn is over", || async {
        cancel(&s, "s1", "t1").await == json!({"cancelling": false})
    })
    .await;

    let kinds: Vec<Value> = s
        .host
        .reports("s1")
        .iter()
        .map(|r| r["kind"].clone())
        .collect();
    assert_eq!(kinds, ["progress"]);
    let calls = s.host.calls();
    let stale = calls
        .iter()
        .position(|(id, _)| id == "harness::turn::report")
        .unwrap();
    let after: Vec<&String> = calls[stale..]
        .iter()
        .map(|(id, _)| id)
        .filter(|id| id.starts_with("session::"))
        .collect();
    assert!(after.is_empty(), "{after:?}");
}

#[tokio::test]
async fn a_new_turn_supersedes_a_running_one() {
    let script = json!({"prompts": [
        {"updates": [msg("partial")], "then": "stall"},
        {"updates": [msg("ok")]},
    ]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    streamed_partial(&s, "t1").await;
    let mark = s.host.calls().len();

    assert_eq!(
        s.turn("s1", "t2", json!({})).await.unwrap(),
        json!({"accepted": true})
    );
    assert_eq!(
        s.turn("s1", "t2", json!({})).await.unwrap(),
        json!({"accepted": true})
    );
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");

    let reports = s.host.reports("s1");
    assert!(reports.iter().all(|r| r["turn_id"] != "t1"), "{reports:?}");
    let t1_writes: Vec<(String, Value)> = s.host.calls()[mark..]
        .iter()
        .filter(|(id, p)| id.starts_with("session::") && p["origin"]["turn_id"] == "t1")
        .cloned()
        .collect();
    assert!(t1_writes.is_empty(), "{t1_writes:?}");
    assert!(entry(&s, "e_t1_stopped").is_none());
    assert_eq!(logged(&s, "session/prompt").len(), 2);
    assert_eq!(logged(&s, "session/cancel").len(), 1);
    let ok = entry(&s, "e_t2_1_assistant").unwrap();
    assert_eq!(
        ok["message"]["content"],
        json!([{"type": "text", "text": "ok"}])
    );
}

#[tokio::test]
async fn a_permission_request_after_cancel_is_answered_cancelled_without_a_card() {
    ask_after_cancel(json!({})).await;
}

#[tokio::test]
async fn with_auto_allow_on_a_request_after_cancel_is_answered_cancelled() {
    ask_after_cancel(json!({"auto_allow": true})).await;
}

/// `top` is merged into the configuration entry.
async fn ask_after_cancel(top: Value) {
    let ask = json!({
        "toolCall": {"toolCallId": "c1", "title": "Run ls"},
        "options": [
            {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ],
    });
    let script = json!({"prompts": [{"then": "stall", "permission_after_cancel": ask}]});
    let s = boot_with(script, json!({}), top, fast_run(), None).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;

    assert_eq!(cancel(&s, "s1", "t1").await, json!({"cancelling": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    let answer = s.log().into_iter().find(|f| f["id"] == "perm-1");
    assert_eq!(
        answer.expect("the agent got an answer to perm-1")["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );
    let opened = s
        .host
        .calls()
        .into_iter()
        .any(|(id, _)| id == "harness::ask::open");
    assert!(!opened, "a card was opened after the cancel");
}

/// Kiro drops a cancel that comes before it began: it gets it once it did.
#[cfg(unix)]
#[tokio::test]
async fn kiro_gets_the_cancel_once_it_began() {
    let step = json!({"delay_ms": 1500, "updates": [msg("begun")], "then": "stall"});
    let (_dir, entry) = as_program("kiro-cli");
    let run = RunTimings {
        cancel_hold: Duration::from_secs(60),
        cancel_grace: Duration::from_secs(20),
        ..fast_run()
    };
    let s = boot(json!({"prompts": [step]}), entry, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;
    // The stop itself is answered at once.
    assert_eq!(cancel(&s, "s1", "t1").await, json!({"cancelling": true}));
    // Long enough for one sent at once to be in the agent's log.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(logged(&s, "session/cancel").is_empty());
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/cancel").len(), 1);
}

/// It answered while the cancel was held: nothing is left to cancel.
#[cfg(unix)]
#[tokio::test]
async fn a_kiro_that_ended_by_itself_gets_no_cancel() {
    let gate = tempfile::tempdir().unwrap();
    let gate = gate.path().join("go");
    let (_dir, entry) = as_program("kiro-cli");
    let run = RunTimings {
        cancel_hold: Duration::from_secs(60),
        cancel_grace: Duration::from_secs(20),
        ..fast_run()
    };
    let script = json!({
        "answers": {"session/prompt": {"result": {"stopReason": "end_turn"}}},
        "wait_for": {"session/prompt": gate},
    });
    let s = boot(script, entry, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;
    cancel(&s, "s1", "t1").await;
    std::fs::write(&gate, "").unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(logged(&s, "session/cancel").is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn a_kiro_that_says_nothing_gets_the_cancel_after_the_hold() {
    let (_dir, entry) = as_program("kiro-cli");
    let run = RunTimings {
        cancel_hold: Duration::from_millis(1500),
        cancel_grace: Duration::from_secs(20),
        ..fast_run()
    };
    let s = boot(json!({"prompts": [{"then": "stall"}]}), entry, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;
    cancel(&s, "s1", "t1").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(logged(&s, "session/cancel").is_empty());
    // The stalled prompt answers the cancel only.
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/cancel").len(), 1);
    assert_eq!(live_sessions(&s).await, 1);
}

#[cfg(unix)]
#[tokio::test]
async fn the_time_to_the_kill_runs_from_the_stop_not_from_the_held_cancel() {
    let (_dir, entry) = as_program("kiro-cli");
    let run = RunTimings {
        cancel_hold: Duration::from_secs(60),
        ..fast_run()
    };
    let s = boot(json!({"prompts": [{"then": "stall"}]}), entry, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;
    cancel(&s, "s1", "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(live_sessions(&s).await, 0);
}

/// With no close or resume, fx and Antigravity still need a fresh process.
/// Keep the session when load is offered and warn only when it isn't.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_reopens_the_session_with_load_when_there_is_no_resume() {
    let stops = json!({"updates": [msg("partial")], "then": "stall"});
    for (name, loads, left) in [
        ("agy", true, 0),
        ("agy", false, 0),
        ("fx", true, 0),
        ("fx", false, 0),
        ("other", true, 1),
    ] {
        let script = json!({
            "answers": {"initialize": {"result": {"protocolVersion": 1,
                "agentCapabilities": {"loadSession": loads}}}},
            "prompts": [stops],
        });
        let (_dir, agent) = as_program(name);
        let s = boot(script, agent, fast_run()).await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        streamed_partial(&s, "t1").await;
        cancel(&s, "s1", "t1").await;
        assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
        assert_eq!(live_sessions(&s).await, left, "{name}");
        assert!(logged(&s, "session/close").is_empty());

        s.turn("s1", "t2", json!({})).await.unwrap();
        streamed_partial(&s, "t2").await;
        let loaded = logged(&s, "session/load");
        assert_eq!(loaded.len(), usize::from(left == 0 && loads), "{name}");
        let same = |load: &Value| load["sessionId"] == "fake-1";
        assert!(loaded.iter().all(same), "{loaded:?}");
        // An agent that can't open it again starts anew, and the chat says so.
        let told = entry(&s, "e_t2_no_resume").is_some();
        assert_eq!(told, left == 0 && !loads, "{name}");
    }
}

/// Cancel alone leaves fx's sub-agents working. Even a refused close must
/// end the process without losing the conversation or turning Stop into an error.
#[cfg(unix)]
#[tokio::test]
async fn stop_closes_fx_and_the_next_message_resumes_without_a_warning() {
    for refuses in [false, true] {
        let (_dir, agent) = as_program("fx");
        let mut script = json!({"prompts": [{"then": "stall"}]});
        if refuses {
            script["answers"] =
                json!({"session/close": {"error": {"code": -32603, "message": "busy"}}});
        }
        let s = boot(script, agent, fast_run()).await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        prompted(&s).await;
        cancel(&s, "s1", "t1").await;
        assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
        assert_eq!(live_sessions(&s).await, 0);
        assert_eq!(
            logged(&s, "session/close"),
            [json!({"sessionId": "fake-1"})]
        );
        let methods = s.methods();
        assert!(methods.ends_with(&["session/cancel".into(), "session/close".into()]));

        s.agent
            .rewrite(json!({"prompts": [{"updates": [msg("ok")]}]}));
        s.turn("s1", "t2", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t2").await["status"], "completed");
        assert_eq!(logged(&s, "session/new").len(), 1);
        assert_eq!(logged(&s, "session/resume")[0]["sessionId"], "fake-1");
        assert_eq!(logged(&s, "session/prompt")[1]["sessionId"], "fake-1");
        assert!(entry(&s, "e_t2_no_resume").is_none());
    }
}
