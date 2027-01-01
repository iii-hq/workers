#![cfg(feature = "test-fixtures")]
//! Turns that end because the agent exits or goes quiet, its entry is
//! removed or disabled, or the worker stops; the boot sweep that settles the
//! turns a stopped worker left; and reports retried while the harness is away.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{FakeHost, Started, boot, eventually, fast_run};

const RESTARTED: &str = "acp-client restarted during this turn, so the reply ends here.";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

fn entry(s: &Started, session: &str, id: &str) -> Option<Value> {
    let entries = s.host.transcript(session);
    entries.into_iter().find(|e| e["id"] == id)
}

async fn prompted(s: &Started, n: usize) {
    eventually("the turn prompts", || async {
        logged(s, "session/prompt").len() == n
    })
    .await;
}

async fn live_sessions(s: &Started) -> usize {
    s.manager.list().await.agents[0].live_sessions
}

fn calls_to(host: &FakeHost, function_id: &str) -> Vec<Value> {
    host.calls()
        .into_iter()
        .filter(|(id, _)| id == function_id)
        .map(|(_, payload)| payload)
        .collect()
}

async fn apply(s: &Started, agents: Value) {
    let raw = RawConfig::from_value(&json!({"agents": agents}));
    s.manager.apply_config(raw).await;
}

#[tokio::test]
async fn an_agent_that_exits_mid_prompt_fails_with_its_stderr() {
    let script = json!({
        "stderr": ["boom"],
        "prompts": [{"updates": [msg("partial")], "then": "exit", "exit_code": 1}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();

    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["error_kind"], "agent_exited");
    assert_eq!(completed["reason"], "Fake exited (code 1): boom");
    let assistant = entry(&s, "s1", "e_t1_1_assistant").unwrap();
    assert_eq!(assistant["message"]["stop_reason"], "error");
    assert_eq!(
        assistant["message"]["content"],
        json!([
            {"type": "text", "text": "partial"},
            {"type": "text", "text": "Fake exited (code 1).\n\nboom"},
        ])
    );

    s.agent.rewrite(says("ok"));
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(logged(&s, "initialize").len(), 2);
}

#[tokio::test]
async fn an_agent_that_exits_right_after_its_answer_completes_the_turn() {
    let script = json!({"prompts": [{"updates": [msg("done")], "exit_after_end": 0}]});
    let s = boot(script, json!({}), fast_run()).await;
    // A slow writer keeps the loop busy while the answer and the exit land.
    s.host
        .delay_state("session::append", "", Duration::from_millis(200), 64);
    for n in 1..=8 {
        let turn = format!("t{n}");
        s.turn("s1", &turn, json!({})).await.unwrap();
        let completed = s.completed("s1", &turn).await;
        assert_eq!(completed["status"], "completed", "{completed}");
        let assistant = entry(&s, "s1", &format!("e_{turn}_1_assistant")).unwrap();
        assert_eq!(assistant["message"]["stop_reason"], "end", "{assistant}");
    }
    assert_eq!(logged(&s, "initialize").len(), 8);
}

#[tokio::test]
async fn an_agent_that_exits_before_its_prompt_fails_with_its_stderr() {
    let s = boot(
        json!({"exit_on_start": 1, "stderr": ["no API key"]}),
        json!({}),
        fast_run(),
    )
    .await;
    s.turn("s1", "t1", json!({})).await.unwrap();

    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["error_kind"], "agent_exited");
    assert_eq!(completed["reason"], "Fake exited (code 1): no API key");
    let assistant = entry(&s, "s1", "e_t1_1_assistant").unwrap();
    let reply = assistant["message"]["content"].to_string();
    assert!(reply.contains("no API key"), "{reply}");
}

#[tokio::test]
async fn an_agent_that_exits_while_resuming_fails_and_keeps_its_session() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(says("ok"), json!({}), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop", || async { live_sessions(&s).await == 0 }).await;
    s.agent.rewrite(json!({
        "stderr": ["resume broke"],
        "answers": {"session/resume": {"exit": 3}},
    }));
    s.turn("s1", "t2", json!({})).await.unwrap();

    let completed = s.completed("s1", "t2").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["error_kind"], "agent_exited");
    assert_eq!(completed["reason"], "Fake exited (code 3): resume broke");
    assert!(entry(&s, "s1", "e_t2_no_resume").is_none());
    assert_eq!(logged(&s, "session/resume").len(), 1);
    assert_eq!(logged(&s, "session/new").len(), 1);
    eventually("the row keeps the agent's session", || async {
        let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
        row["acp_session_id"] == "fake-1" && row.get("turn_id").is_none()
    })
    .await;
}

#[tokio::test]
async fn an_update_whose_params_are_not_an_object_is_ignored() {
    let bad = [
        json!({"jsonrpc": "2.0", "method": "session/update", "params": []}),
        json!({"jsonrpc": "2.0", "method": "session/update", "params": 7}),
    ];
    let script = json!({"prompts": [{"raw": bad, "updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();

    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let assistant = entry(&s, "s1", "e_t1_1_assistant").unwrap();
    assert_eq!(
        assistant["message"]["content"],
        json!([{"type": "text", "text": "ok"}])
    );
}

fn quiet_after(ms: u64) -> RunTimings {
    RunTimings {
        turn_idle: Some(Duration::from_millis(ms)),
        ..fast_run()
    }
}

#[tokio::test]
async fn an_agent_that_goes_quiet_is_stopped() {
    let script = json!({"ignore_cancel": true, "prompts": [{"then": "stall"}]});
    let s = boot(script, json!({}), quiet_after(300)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();

    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["error_kind"], "agent_stalled");
    assert_eq!(
        completed["reason"],
        "Fake said nothing for 0.3 s, so acp-client stopped it."
    );
    assert_eq!(
        logged(&s, "session/cancel"),
        [json!({"sessionId": "fake-1"})]
    );
    let assistant = entry(&s, "s1", "e_t1_1_assistant").unwrap();
    assert_eq!(assistant["message"]["stop_reason"], "error");
    eventually("the stalled process is gone", || async {
        live_sessions(&s).await == 0
    })
    .await;
}

// Prevents: a turn that waits on Codex's clock taken for one that hangs.
#[tokio::test]
async fn only_an_agent_that_may_sleep_is_left_silent() {
    for (effort, status) in [("persistent", "completed"), ("low", "failed")] {
        let level = |id: &str| json!({"value": id, "name": id});
        let option = json!({"id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
            "currentValue": effort, "options": [level("low"), level("persistent")]});
        let script = json!({
            "answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": [option]}}},
            "prompts": [{"delay_ms": 900, "updates": [msg("a")]}],
        });
        let s = boot(script, json!({}), quiet_after(300)).await;
        s.turn("s1", "t1", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], status, "{effort}");
    }
}

// Prevents: a chat that looks busy for half a day after its agent died, at the
// effort where silence is allowed that long.
#[tokio::test]
async fn a_dead_agent_ends_its_turn_at_once_where_it_may_sleep_too() {
    // Codex's adapter answers this when the Codex under it is killed (tried
    // with 2.13.0 and Codex 0.179.0: after 57 ms, and the adapter lives on).
    let killed = "The Codex app-server was killed by SIGKILL, which usually means it ran out of memory. The agent starts it again on the next request.";
    let level = |id: &str| json!({"value": id, "name": id});
    let option = json!({"id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
        "currentValue": "persistent", "options": [level("low"), level("persistent")]});
    for (end, said) in [
        (
            json!({"then": "exit", "exit_code": 137}),
            "Fake exited (code 137)",
        ),
        (
            json!({"error": {"code": 1001, "message": killed}}),
            "killed by SIGKILL",
        ),
    ] {
        let mut prompt = end;
        prompt["updates"] = json!([msg("a")]);
        let script = json!({
            "answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": [option]}}},
            "prompts": [prompt],
        });
        let s = boot(script, json!({}), fast_run()).await;
        let started = std::time::Instant::now();
        s.turn("s1", "t1", json!({})).await.unwrap();
        let completed = s.completed("s1", "t1").await;
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(completed["status"], "failed", "{completed}");
        assert!(completed.to_string().contains(said), "{completed}");
        // The chat says why, not only the record.
        let reply = entry(&s, "s1", "e_t1_1_assistant").unwrap();
        assert_eq!(reply["message"]["stop_reason"], "error");
        assert!(reply["message"].to_string().contains(said), "{reply}");
    }
}

#[tokio::test]
async fn an_agent_that_keeps_talking_is_not_stalled() {
    // 800 ms in all, never 500 ms quiet.
    let updates = [msg("a"), msg("b"), msg("c"), msg("d")];
    let script = json!({"prompts": [{"delay_ms": 200, "updates": updates}]});
    let s = boot(script, json!({}), quiet_after(500)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(logged(&s, "session/cancel").is_empty());
}

#[tokio::test]
async fn removing_an_agent_fails_its_running_turn() {
    let script = json!({"prompts": [{"then": "stall"}]});
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s, 1).await;

    apply(&s, json!({})).await;
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(
        completed["reason"],
        "Fake was removed from the acp-client settings."
    );
    assert!(completed.get("error_kind").is_none(), "{completed}");

    // Back again, its conversation starts afresh; then disabled.
    apply(&s, json!({"fake": s.agent.entry()})).await;
    assert_eq!(live_sessions(&s).await, 0);
    s.turn("s1", "t2", json!({})).await.unwrap();
    prompted(&s, 2).await;
    let mut disabled = s.agent.entry();
    disabled["disabled"] = json!(true);
    apply(&s, json!({"fake": disabled})).await;
    assert_eq!(
        s.completed("s1", "t2").await["reason"],
        "Fake was disabled in the acp-client settings."
    );
    assert_eq!(live_sessions(&s).await, 0);
}

#[tokio::test]
async fn shutdown_stops_every_process_and_keeps_the_rows() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.agent.rewrite(json!({"prompts": [{"then": "stall"}]}));
    s.turn("s2", "t2", json!({})).await.unwrap();
    prompted(&s, 2).await;
    assert_eq!(live_sessions(&s).await, 2);

    s.manager.shutdown().await;
    assert_eq!(live_sessions(&s).await, 0);
    assert!(
        s.host.reports("s2").is_empty(),
        "{:?}",
        s.host.reports("s2")
    );
    let row = s.host.state_value(SESSION_SCOPE, "s2").unwrap();
    assert_eq!(row["turn_id"], "t2");
    assert!(s.host.registered_ids().is_empty());
}

fn swept() -> (Arc<FakeHost>, Arc<Manager>) {
    let host = FakeHost::new();
    let options = ManagerOptions {
        run: fast_run(),
        ..ManagerOptions::default()
    };
    let manager = Manager::new(host.clone(), options);
    (host, manager)
}

fn row(extra: Value) -> Value {
    let mut row = json!({
        "session_id": "s9",
        "agent": "fake",
        "fingerprint": "f",
        "cwd": "/tmp",
        "acp_session_id": "fake-1",
        "turn_id": "t9",
    });
    for (key, value) in extra.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

async fn row_cleared(host: &FakeHost) {
    eventually("the row's turn is cleared", || async {
        let row = host.state_value(SESSION_SCOPE, "s9").unwrap();
        row.get("turn_id").is_none() && row.get("report").is_none()
    })
    .await;
    let row = host.state_value(SESSION_SCOPE, "s9").unwrap();
    assert_eq!(row["acp_session_id"], "fake-1");
}

#[tokio::test]
async fn the_boot_sweep_fails_a_turn_the_worker_was_running() {
    let (host, manager) = swept();
    let preloaded = row(json!({"assistant_entry_id": "e_t9_1_assistant", "question_id": "q_t9_1"}));
    host.set_state_value(SESSION_SCOPE, "s9", preloaded);
    host.set_state_value(
        SESSION_SCOPE,
        "s8",
        json!({"session_id": "s8", "agent": "fake", "fingerprint": "f", "cwd": "/tmp"}),
    );
    host.answer(
        "session::get-message",
        json!({"entry": {"kind": "message", "message": {"role": "assistant", "content": [{"type": "text", "text": "partial"}]}}}),
    );

    manager.boot_sweep().await;
    eventually("the restart is reported", || async {
        !host.reports("s9").is_empty()
    })
    .await;
    row_cleared(&host).await;

    let updates = calls_to(&host, "session::update-message");
    assert_eq!(updates.len(), 1, "{updates:?}");
    assert_eq!(updates[0]["entry_id"], "e_t9_1_assistant");
    assert_eq!(
        updates[0]["content"],
        json!([{"type": "text", "text": "partial"}, {"type": "text", "text": RESTARTED}])
    );
    assert_eq!(updates[0]["stop_reason"], "error");
    assert_eq!(
        calls_to(&host, "harness::ask::withdraw"),
        [json!({"session_id": "s9", "question_id": "q_t9_1"})]
    );
    let reports = host.reports("s9");
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0]["turn_id"], "t9");
    assert_eq!(reports[0]["kind"], "completed");
    assert_eq!(reports[0]["status"], "failed");
    assert_eq!(reports[0]["error_kind"], "worker_restarted");
    assert_eq!(reports[0]["reason"], RESTARTED);
    assert!(host.reports("s8").is_empty());
}

#[tokio::test]
async fn the_boot_sweep_resends_an_undelivered_report() {
    let (host, manager) = swept();
    let report =
        json!({"session_id": "s9", "turn_id": "t9", "kind": "completed", "status": "completed"});
    host.set_state_value(SESSION_SCOPE, "s9", row(json!({"report": report})));

    manager.boot_sweep().await;
    row_cleared(&host).await;
    assert_eq!(host.reports("s9"), [report]);
    let writes: Vec<String> = host
        .calls()
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| id.starts_with("session::") || id.starts_with("harness::ask"))
        .collect();
    assert!(writes.is_empty(), "{writes:?}");
}

#[tokio::test]
async fn reports_are_retried_while_the_harness_is_away() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let failures = Arc::new(AtomicUsize::new(0));
    let seen = failures.clone();
    s.host.answer_with("harness::turn::report", move |_| {
        if seen.fetch_add(1, Ordering::SeqCst) < 3 {
            Err("harness::turn::report is not registered".into())
        } else {
            Ok(json!({"ok": true}))
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();

    eventually("the fourth report is delivered", || async {
        failures.load(Ordering::SeqCst) == 4
    })
    .await;
    let reports = s.host.reports("s1");
    assert!(reports.iter().all(|r| r == &reports[0]), "{reports:?}");
    assert_eq!(reports[0]["status"], "completed");
    let assistant = entry(&s, "s1", "e_t1_1_assistant").unwrap();
    assert_eq!(assistant["message"]["stop_reason"], "end");
    assert_eq!(
        assistant["message"]["content"],
        json!([{"type": "text", "text": "ok"}])
    );
    eventually("the row is cleared", || async {
        let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
        row.get("turn_id").is_none() && row.get("report").is_none()
    })
    .await;
}
