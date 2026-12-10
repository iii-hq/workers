#![cfg(feature = "test-fixtures")]
//! `acp-<key>::harness::release`, which `harness::switch` calls between
//! turns, and a turn for another agent than the one that ran the
//! conversation.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use acp_client::background::{ListRequest, STEER_METHOD, StopRequest};
use acp_client::config::check_agent;
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, ask_open_echo, boot, eventually, fast_run};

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

fn methods_since(s: &Started, mark: usize) -> Vec<String> {
    let since = s.log().split_off(mark);
    since
        .iter()
        .filter_map(|f| f["method"].as_str().map(str::to_string))
        .collect()
}

fn has_entry(s: &Started, id: &str) -> bool {
    s.host.transcript("s1").iter().any(|e| e["id"] == id)
}

/// The harness of each process started for a turn of s1, in order.
fn turn_harnesses(s: &Started) -> Vec<Value> {
    let envs = s
        .agent
        .envs()
        .into_iter()
        .filter(|e| e["III_SESSION_ID"] == "s1");
    envs.map(|e| e["III_HARNESS_ID"].clone()).collect()
}

#[tokio::test]
async fn a_turn_for_another_agent_opens_its_own_session_and_stops_the_old_process() {
    let (script, run) = talks_after(fast_run());
    let s = boot(script, json!({}), run).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent talks between turns", || async {
        appended(&s, "t1_after")
    })
    .await;
    let mark = s.log().len();

    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert!(
        closed(&s, "t1_after"),
        "the old process was not stopped first"
    );
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/new", "session/prompt"]
    );
    assert_eq!(turn_harnesses(&s), ["acp-fake", "acp-other"]);
    assert!(!has_entry(&s, "e_t2_no_resume"));
    assert_eq!(
        s.host.state_value(SESSION_SCOPE, "s1").unwrap()["agent"],
        "other"
    );
}

#[tokio::test]
async fn a_turn_for_another_agent_supersedes_the_running_turn() {
    let script = json!({"prompts": [{"updates": [msg("partial")], "then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        !logged(&s, "session/prompt").is_empty()
    })
    .await;
    s.agent.rewrite(says("ok"));

    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/cancel"),
        [json!({"sessionId": "fake-1"})]
    );
    let reports = s.host.reports("s1");
    assert!(
        !reports
            .iter()
            .any(|r| r["turn_id"] == "t1" && r["kind"] == "completed")
    );
    // The stale turn cancelled its prompt before the new agent's process started.
    let methods = s.methods();
    let cancelled = methods.iter().position(|m| m == "session/cancel").unwrap();
    let started = methods.iter().rposition(|m| m == "initialize").unwrap();
    assert!(cancelled < started, "{methods:?}");
    assert_eq!(turn_harnesses(&s), ["acp-fake", "acp-other"]);
    assert_eq!(live_sessions(&s).await, 0);
}

#[tokio::test]
async fn a_refused_turn_for_another_agent_still_stops_the_old_process() {
    let (script, run) = talks_after(fast_run());
    let s = boot(script, json!({}), run).await;
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the agent talks between turns", || async {
        appended(&s, "t1_after")
    })
    .await;
    s.host
        .answer_with("state::set", |p| match p["scope"] == SESSION_SCOPE {
            true => Err("refused".into()),
            false => Ok(json!({})),
        });

    let refused = s
        .turn_for("other", "s1", "t2", json!({}))
        .await
        .unwrap_err();
    assert!(
        refused.contains("Could not save the conversation's state"),
        "{refused}"
    );
    eventually("the old process closed what it said", || async {
        closed(&s, "t1_after")
    })
    .await;
}

#[tokio::test]
async fn a_row_another_agent_left_is_not_resumed() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.add_agent("other").await;
    let fingerprint = check_agent("fake", &s.config["agents"]["fake"])
        .unwrap()
        .fingerprint();
    // A worker restart keeps the row and forgets the conversation.
    s.host.set_state_value(
        SESSION_SCOPE,
        "s1",
        json!({
            "session_id": "s1", "agent": "fake", "fingerprint": fingerprint,
            "cwd": s.folder.path(), "acp_session_id": "fake-7",
        }),
    );
    let mark = s.log().len();

    s.turn_for("other", "s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/new", "session/prompt"]
    );
    assert!(!has_entry(&s, "e_t1_no_resume"));
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(
        (&row["agent"], &row["acp_session_id"]),
        (&json!("other"), &json!("fake-1"))
    );
}

#[tokio::test]
async fn stop_and_card_answers_reach_the_other_agents_turn() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    ask_open_echo(&s.host);
    s.add_agent("other").await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let ask = json!({"toolCall": {"toolCallId": "c1", "title": "Run ls"}, "options": [
        {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ]});
    s.agent
        .rewrite(json!({"prompts": [{"permission": ask, "then": "stall"}]}));

    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    eventually("the card is written", || async {
        has_entry(&s, "e_t2_q_t2_1")
    })
    .await;
    let answer = json!({
        "session_id": "s1", "turn_id": "t2", "question_id": "q_t2_1",
        "answers": [{"header": "Permission", "choice": "Allow"}],
        "answer_text": "Permission: Allow", "dismissed": false,
    });
    let delivered = s
        .host
        .invoke("acp-other::harness::answer", answer)
        .await
        .unwrap();
    assert_eq!(delivered, json!({"delivered": true}));
    eventually("the agent got the answer", || async {
        s.log()
            .iter()
            .any(|f| f["id"] == "perm-1" && f["result"]["outcome"]["optionId"] == "allow")
    })
    .await;
    let cancel = json!({"session_id": "s1", "turn_id": "t2"});
    let cancelling = s
        .host
        .invoke("acp-other::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(cancelling, json!({"cancelling": true}));
    assert_eq!(s.completed("s1", "t2").await["status"], "cancelled");
}

const SHELL: &str = "b00000001";

/// A turn whose Bash call leaves a shell in the background, as Claude Code
/// reports it. No `.output` file is ever written: it runs until its process goes.
fn leaves_a_shell() -> Value {
    let meta = json!({"claudeCode": {"toolName": "Bash"}});
    let input = json!({"command": "sleep 600", "run_in_background": true});
    let response = json!({"stdout": "", "backgroundTaskId": SHELL});
    let hook = json!({"claudeCode": {"toolName": "Bash", "toolResponse": response}});
    json!({"prompts": [{"updates": [
        {"sessionUpdate": "tool_call", "toolCallId": "toolu_1", "status": "pending", "title": "Terminal", "kind": "execute", "rawInput": {}, "_meta": meta},
        {"sessionUpdate": "tool_call_update", "toolCallId": "toolu_1", "rawInput": input, "_meta": meta},
        {"sessionUpdate": "tool_call_update", "toolCallId": "toolu_1", "_meta": hook},
        {"sessionUpdate": "tool_call_update", "toolCallId": "toolu_1", "status": "completed", "rawOutput": "", "_meta": meta},
    ]}]})
}

/// The agent's `TMPDIR` in a temp folder, so no file of this machine is read.
fn tmpdir_env(tmp: &tempfile::TempDir) -> Value {
    json!({"env": {"TMPDIR": tmp.path().to_str().unwrap()}})
}

/// The state of `id` in `acp-client::background::list {all: true}` of s1
/// (registered on the iii client, not the fake host: the handler is this call).
async fn background_state(s: &Started, id: &str) -> Option<String> {
    let req = ListRequest {
        session_id: "s1".into(),
        all: true,
    };
    let answer = s.manager.background_list(req).await.unwrap();
    let items = answer["items"].as_array().unwrap();
    let item = items.iter().find(|i| i["id"] == id)?;
    item["state"].as_str().map(str::to_string)
}

async fn shell_running(s: &Started) {
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    turn_over(s, "s1").await;
    assert_eq!(background_state(s, SHELL).await.as_deref(), Some("running"));
}

#[tokio::test]
async fn a_release_ends_the_background_items_as_lost() {
    let tmp = tempfile::tempdir().unwrap();
    let s = boot(leaves_a_shell(), tmpdir_env(&tmp), fast_run()).await;
    shell_running(&s).await;

    // A running background item does not hold the release up.
    assert_eq!(release(&s, "s1").await, json!({"status": "released"}));
    assert_eq!(live_sessions(&s).await, 0);
    eventually("the shell is lost", || async {
        background_state(&s, SHELL).await.as_deref() == Some("lost")
    })
    .await;
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["agent"], "fake");
    assert!(row.get("acp_session_id").is_none(), "{row}");
}

#[tokio::test]
async fn another_agents_turn_ends_the_earlier_agents_background_items() {
    let tmp = tempfile::tempdir().unwrap();
    let s = boot(leaves_a_shell(), tmpdir_env(&tmp), fast_run()).await;
    s.add_agent("other").await;
    shell_running(&s).await;
    s.agent.rewrite(says("ok"));

    // The release was skipped: the row still names the earlier agent.
    s.turn_for("other", "s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    eventually("the earlier agent's shell is lost", || async {
        background_state(&s, SHELL).await.as_deref() == Some("lost")
    })
    .await;
    let stop = StopRequest {
        session_id: "s1".into(),
        id: SHELL.into(),
    };
    let refused = s.manager.background_stop(stop).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(logged(&s, STEER_METHOD).is_empty());
    assert_eq!(turn_harnesses(&s), ["acp-fake", "acp-other"]);
}
