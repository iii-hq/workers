#![cfg(feature = "test-fixtures")]
//! Follow-up turns: the live process is reused, an idle one is closed and
//! stopped, and a turn after the idle stop resumes or loads the ACP session,
//! or opens a new one and says so.

mod support;

use std::time::Duration;

use acp_client::config::RawConfig;
use acp_client::runtime::RunTimings;
use acp_client::turn::iii_cli_note;
use serde_json::{Value, json};
use support::{HANG, Started, boot, boot_with, eventually, fast_run, path_folder, raw_question};

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

/// An agent whose `initialize` advertises only `capabilities`.
fn caps(capabilities: Value) -> Value {
    json!({"initialize": {"result": {"protocolVersion": 1, "agentCapabilities": capabilities}}})
}

fn idle(ms: u64) -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(ms)),
        ..fast_run()
    }
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

fn count(s: &Started, method: &str) -> usize {
    logged(s, method).len()
}

async fn live_sessions(s: &Started) -> usize {
    s.manager.list().await.agents[0].live_sessions
}

async fn idle_stopped(s: &Started) {
    eventually("the idle stop", || async { live_sessions(s).await == 0 }).await;
}

async fn run_turn(s: &Started, turn: &str) -> Value {
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

fn no_resume_notice(s: &Started) -> Value {
    let entries = s.host.transcript("s1");
    let notice = entries.iter().find(|e| e["id"] == "e_t2_no_resume");
    notice.expect("the no_resume notice").clone()
}

fn texts(s: &Started) -> String {
    s.host
        .transcript("s1")
        .iter()
        .map(|e| e.to_string())
        .collect()
}

#[tokio::test]
async fn a_follow_up_reuses_the_live_process() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    run_turn(&s, "t1").await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(count(&s, "initialize"), 1);
    assert_eq!(count(&s, "session/new"), 1);
    let prompts = logged(&s, "session/prompt");
    assert_eq!(prompts.len(), 2);
    assert!(
        prompts.iter().all(|p| p["sessionId"] == "fake-1"),
        "{prompts:?}"
    );
}

#[tokio::test]
async fn the_idle_stop_closes_the_session_and_stops_the_process() {
    let s = boot(says("ok"), json!({}), idle(300)).await;
    run_turn(&s, "t1").await;
    eventually("session/close", || async {
        logged(&s, "session/close") == [json!({"sessionId": "fake-1"})]
    })
    .await;
    idle_stopped(&s).await;
}

#[tokio::test]
async fn after_the_idle_stop_a_follow_up_resumes_the_acp_session() {
    let s = boot(says("ok"), json!({}), idle(300)).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    let folder = s.folder.path().to_str().unwrap();
    assert_eq!(count(&s, "initialize"), 2);
    assert_eq!(
        logged(&s, "session/resume"),
        [json!({"sessionId": "fake-1", "cwd": folder, "mcpServers": []})]
    );
    assert_eq!(count(&s, "session/new"), 1);
    assert_eq!(logged(&s, "session/prompt")[1]["sessionId"], "fake-1");
}

#[tokio::test]
async fn without_resume_it_loads_and_ignores_the_replay() {
    let script = json!({
        "answers": caps(json!({"loadSession": true})),
        "before": {"session/load": [msg("old")]},
        "prompts": [{"updates": [msg("new")]}],
    });
    let s = boot(script, json!({}), idle(300)).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    let folder = s.folder.path().to_str().unwrap();
    assert_eq!(
        logged(&s, "session/load"),
        [json!({"sessionId": "fake-1", "cwd": folder, "mcpServers": []})]
    );
    assert_eq!(count(&s, "session/new"), 1);
    assert!(texts(&s).contains("new"));
    assert!(!texts(&s).contains("old"), "{}", texts(&s));
}

#[tokio::test]
async fn a_question_during_a_replay_is_cancelled() {
    let script = json!({
        "answers": caps(json!({"loadSession": true})),
        "before": {"session/load": [raw_question("e1", Some("fake-1"))]},
        "prompts": [{"updates": [msg("new")]}],
    });
    let s = boot(script, json!({}), idle(300)).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    let answer = s.log().into_iter().find(|f| f["id"] == "e1");
    let answer = answer.expect("the question was answered");
    assert_eq!(answer["result"], json!({"action": "cancel"}));
    let opened = s.host.calls().into_iter();
    assert!(
        !opened
            .map(|(id, _)| id)
            .any(|id| id == "harness::ask::open")
    );
}

#[tokio::test]
async fn without_resume_or_load_a_new_session_says_so() {
    let script = json!({"answers": caps(json!({})), "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), idle(300)).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(count(&s, "session/new"), 2);
    assert_eq!(count(&s, "session/resume") + count(&s, "session/load"), 0);
    let notice = no_resume_notice(&s);
    assert_eq!(notice["custom"]["custom_type"], "notice");
    assert_eq!(notice["custom"]["data"]["reason"], "no_resume");
    assert_eq!(notice["custom"]["data"]["tone"], "warn");
}

const RENDER: &str = "harness::handoff::render";
const PLAIN: &str =
    "Fake could not resume this conversation and does not remember the earlier messages.";

fn notice_text(s: &Started) -> Value {
    no_resume_notice(s)["custom"]["data"]["message"].clone()
}

fn renders(s: &Started) -> usize {
    s.host.calls().iter().filter(|(id, _)| id == RENDER).count()
}

/// An agent that can neither resume nor load, after its first turn and idle stop.
async fn restarted(run: RunTimings) -> Started {
    let script = json!({"answers": caps(json!({})), "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), run).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    s
}

#[tokio::test]
async fn a_new_session_with_the_earlier_messages_says_it_got_them() {
    let s = restarted(idle(300)).await;
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(
        notice_text(&s),
        "Fake could not resume this conversation, so a new agent session gets the earlier messages as text."
    );
    assert_eq!(
        logged(&s, "session/prompt")[1]["prompt"][0]["text"],
        "EARLIER"
    );
}

#[tokio::test]
async fn a_changed_command_with_the_earlier_messages_says_so() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    run_turn(&s, "t1").await;
    let mut entry = s.agent.entry();
    entry["env"]["X"] = json!("1");
    s.manager
        .apply_config(RawConfig::from_value(&json!({"agents": {"fake": entry}})))
        .await;
    eventually("the changed agent was probed", || async {
        s.manager.cache("fake").await.is_some()
    })
    .await;
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(
        notice_text(&s),
        "Fake's settings changed, so this conversation starts a new agent session, which gets the earlier messages as text."
    );
}

/// An agent that can load a session, after its first turn in the chat's folder.
async fn loads_after_one_turn() -> Started {
    let can_load = caps(json!({"loadSession": true}));
    let script = json!({"answers": can_load, "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    run_turn(&s, "t1").await;
    s
}

#[tokio::test]
async fn a_chat_that_moved_to_another_folder_starts_a_new_session_there() {
    let s = loads_after_one_turn().await;
    let other = tempfile::tempdir().unwrap();
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    let moved = json!({"cwd": other.path()});
    s.turn("s1", "t2", moved).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    // A load in another folder leaves the session where it was, or is refused.
    assert_eq!(count(&s, "session/load"), 0);
    let opened = logged(&s, "session/new");
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1]["cwd"], json!(other.path()));
    assert_eq!(
        notice_text(&s),
        "This chat's folder changed, so Fake starts a new agent session there, which gets the earlier messages as text."
    );
    assert_eq!(
        logged(&s, "session/prompt")[1]["prompt"][0]["text"],
        "EARLIER"
    );
}

#[tokio::test]
async fn a_moved_chat_whose_turn_never_prompts_says_nothing_was_handed_over() {
    let s = loads_after_one_turn().await;
    let other = tempfile::tempdir().unwrap();
    let moved = json!({"cwd": other.path(), "model": "nope"});
    s.turn("s1", "t2", moved).await.unwrap();
    s.completed("s1", "t2").await;
    assert_eq!(
        notice_text(&s),
        "This chat's folder changed, so Fake starts a new agent session there, which does not remember the earlier messages."
    );
}

#[tokio::test]
async fn the_same_folder_spelled_another_way_keeps_the_session() {
    let s = loads_after_one_turn().await;
    // Not equal as a path, the same folder once resolved.
    std::fs::create_dir(s.folder.path().join("sub")).unwrap();
    let spelled = format!("{}/sub/..", s.folder.path().display());
    s.turn("s1", "t2", json!({"cwd": spelled})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    assert_eq!(count(&s, "session/load"), 1);
    assert_eq!(count(&s, "session/new"), 1);
}

#[tokio::test]
async fn an_exit_before_the_prompt_keeps_todays_wording() {
    let slash = json!({"message": {"role": "user", "timestamp": 0, "content": [{"type": "text", "text": "/review"}]}});
    for extra in [json!({"model": "nope"}), slash] {
        let s = restarted(idle(300)).await;
        s.host
            .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
        s.turn("s1", "t2", extra.clone()).await.unwrap();
        s.completed("s1", "t2").await;
        assert_eq!(notice_text(&s), PLAIN, "{extra}");
    }
}

#[tokio::test]
async fn a_stop_before_the_prompt_keeps_todays_wording() {
    let s = restarted(RunTimings {
        render_timeout: Duration::from_secs(5),
        ..idle(300)
    })
    .await;
    s.host.answer_with(RENDER, |_| Err(HANG.into()));
    s.turn("s1", "t2", json!({})).await.unwrap();
    eventually("the render is asked", || async { renders(&s) == 2 }).await;
    let stop = json!({"session_id": "s1", "turn_id": "t2"});
    assert_eq!(
        s.host
            .invoke("acp-fake::harness::cancel", stop)
            .await
            .unwrap(),
        json!({"cancelling": true})
    );
    assert_eq!(s.completed("s1", "t2").await["status"], "cancelled");
    assert_eq!(count(&s, "session/prompt"), 1);
    assert_eq!(notice_text(&s), PLAIN);
}

#[tokio::test]
async fn a_failed_render_writes_the_session_notice_first() {
    let s = restarted(idle(300)).await;
    s.host.answer_with(RENDER, |_| {
        Err("remote error (invocation_failed): handler error: boom".into())
    });
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    let ids: Vec<Value> = s
        .host
        .transcript("s1")
        .into_iter()
        .map(|e| e["id"].clone())
        .filter(|id| *id == "e_t2_no_resume" || *id == "e_t2_context")
        .collect();
    assert_eq!(ids, ["e_t2_no_resume", "e_t2_context"]);
    assert_eq!(notice_text(&s), PLAIN);
}

#[tokio::test]
async fn a_session_with_no_row_gets_the_earlier_messages_and_no_notice() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    run_turn(&s, "t1").await;
    assert!(
        !s.host
            .transcript("s1")
            .iter()
            .any(|e| e["id"] == "e_t1_no_resume")
    );
    assert_eq!(
        logged(&s, "session/prompt")[0]["prompt"][0]["text"],
        "EARLIER"
    );
}

#[tokio::test]
async fn a_failed_resume_falls_back_to_a_new_session() {
    let s = boot(says("ok"), json!({}), idle(300)).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    let broken = json!({"code": -32603, "message": "session not found"});
    s.agent.rewrite(json!({
        "answers": {"session/resume": {"error": broken}},
        "prompts": [{"updates": [msg("ok")]}],
    }));
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(count(&s, "session/resume"), 1);
    assert_eq!(count(&s, "session/load"), 0);
    assert_eq!(count(&s, "session/new"), 2);
    assert_eq!(
        no_resume_notice(&s)["custom"]["data"]["reason"],
        "no_resume"
    );
}

#[tokio::test]
async fn a_changed_command_starts_over_with_a_new_session() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    run_turn(&s, "t1").await;
    let mut entry = s.agent.entry();
    entry["env"]["X"] = json!("1");
    let raw = RawConfig::from_value(&json!({"agents": {"fake": entry}}));
    s.manager.apply_config(raw).await;
    eventually("the changed agent was probed", || async {
        s.manager.cache("fake").await.is_some()
    })
    .await;
    let mark = s.log().len();
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    let since = s.log().split_off(mark);
    let methods: Vec<&str> = since.iter().filter_map(|f| f["method"].as_str()).collect();
    assert_eq!(methods, ["initialize", "session/new", "session/prompt"]);
    let notice = no_resume_notice(&s);
    let message = notice["custom"]["data"]["message"].as_str().unwrap();
    assert!(message.contains("settings changed"), "{message}");
}

#[tokio::test]
async fn live_sessions_counts_running_and_idle_processes() {
    let script = json!({"prompts": [{"delay_ms": 500, "updates": [msg("ok")]}]});
    let s = boot(script, json!({}), idle(1000)).await;
    assert_eq!(live_sessions(&s).await, 0);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the turn prompts", || async {
        count(&s, "session/prompt") == 1
    })
    .await;
    assert_eq!(live_sessions(&s).await, 1);
    s.completed("s1", "t1").await;
    assert_eq!(live_sessions(&s).await, 1);
    idle_stopped(&s).await;
}

#[tokio::test]
async fn a_turn_that_opens_a_session_makes_a_failed_agent_ready() {
    let s = boot(json!({"exit_on_start": 1}), json!({}), fast_run()).await;
    let described = || s.host.invoke("acp-fake::harness::describe", json!({}));
    assert_eq!(described().await.unwrap()["state"], "soon");
    s.agent.rewrite(says("ok"));
    assert_eq!(run_turn(&s, "t1").await["status"], "completed");
    let ready = described().await.unwrap();
    assert_eq!(ready["state"], "ready");
    assert!(ready.get("detail").is_none(), "{ready}");
}

#[tokio::test]
async fn a_reopened_session_carries_no_note() {
    let path = path_folder(true);
    let entry = json!({"env": {"PATH": path.path()}});
    let engine = Some("ws://127.0.0.1:49999");
    let s = boot_with(says("ok"), entry, json!({}), idle(300), engine).await;
    run_turn(&s, "t1").await;
    idle_stopped(&s).await;
    assert_eq!(run_turn(&s, "t2").await["status"], "completed");
    assert_eq!(count(&s, "session/resume"), 1);
    let hi = json!({"type": "text", "text": "hi"});
    let note = json!({"type": "text", "text": iii_cli_note(fast_run().turn_idle.unwrap(), None)});
    let prompts: Vec<Value> = logged(&s, "session/prompt")
        .into_iter()
        .map(|p| p["prompt"].clone())
        .collect();
    assert_eq!(prompts, [json!([note, hi]), json!([hi])]);
}
