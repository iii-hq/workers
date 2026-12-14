#![cfg(feature = "test-fixtures")]
//! `Manager::adopt`: before a chat's first turn, the agent session started
//! outside this worker that the turn resumes.

mod support;

use std::time::Duration;

use acp_client::config::check_agent;
use acp_client::history::{APPEND_MANY_TIMEOUT_MS, HistoryAnswer, HistoryStatus};
use acp_client::runtime::{AdoptRefusal, AdoptRequest, AdoptResponse, RunTimings, SESSION_SCOPE};
use acp_client::turn::iii_cli_note;
use acp_client::writer::WRITE_TIMEOUT_MS;
use serde_json::{Value, json};
use support::replays::{
    agent_chunk, antigravity_replay, opencode_replay, untimed, untimed_rows, user_chunk,
};
use support::{HANG, Started, boot, boot_with, eventually, fast_run, path_folder};

const ADOPT: &str = "acp-fake::harness::adopt";
const ADOPTED: AdoptResponse = AdoptResponse::Adopted { history: None };

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn says(text: &str) -> Value {
    json!({"prompts": [{"updates": [msg(text)]}]})
}

async fn adopt(s: &Started, session: &str, id: &str, cwd: &str) -> AdoptResponse {
    let req = AdoptRequest {
        session_id: session.into(),
        agent_session_id: id.into(),
        cwd: cwd.into(),
        history: false,
    };
    s.manager.adopt("fake", req).await.unwrap()
}

fn refused(answer: &AdoptResponse) -> Option<AdoptRefusal> {
    match answer {
        AdoptResponse::Refused { reason, message } => {
            assert!(!message.is_empty());
            Some(*reason)
        }
        _ => None,
    }
}

fn folder(s: &Started) -> String {
    s.folder.path().display().to_string()
}

/// The payloads of every `session::get` call so far.
fn session_gets(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, _)| id == "session::get")
        .map(|(_, payload)| payload)
        .collect()
}

#[tokio::test]
async fn adopt_writes_the_row_a_turn_resumes() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    assert_eq!(adopt(&s, "s1", "fake-7", &folder).await, ADOPTED);
    let fingerprint = check_agent("fake", &s.config["agents"]["fake"])
        .unwrap()
        .fingerprint();
    assert_eq!(
        s.host.state_value(SESSION_SCOPE, "s1"),
        Some(json!({
            "session_id": "s1", "agent": "fake", "fingerprint": fingerprint,
            "cwd": folder, "acp_session_id": "fake-7", "context_owed": false,
            "adopted": true,
        }))
    );
}

#[tokio::test]
async fn an_id_that_is_not_a_plain_token_is_refused() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    let long = "x".repeat(129);
    for id in ["", "../x", "a/b", "a b", "a.b", &long] {
        let answer = adopt(&s, "s1", id, &folder).await;
        assert_eq!(refused(&answer), Some(AdoptRefusal::InvalidId), "{id:?}");
        assert_eq!(s.host.state_value(SESSION_SCOPE, "s1"), None, "{id:?}");
    }
    let longest = "x".repeat(128);
    for (session, id) in [("s2", "A-b_9"), ("s3", longest.as_str())] {
        let answer = adopt(&s, session, id, &folder).await;
        assert_eq!(answer, ADOPTED, "{id:?}");
    }
}

#[tokio::test]
async fn a_folder_that_is_not_there_is_refused() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let answer = adopt(&s, "s1", "fake-7", "relative/dir").await;
    assert_eq!(refused(&answer), Some(AdoptRefusal::NoFolder));
    let missing = format!("{}/missing", folder(&s));
    let answer = adopt(&s, "s1", "fake-7", &missing).await;
    assert_eq!(refused(&answer), Some(AdoptRefusal::NoFolder));
    let AdoptResponse::Refused { message, .. } = answer else {
        unreachable!()
    };
    assert!(message.contains(&missing), "{message}");
    assert_eq!(
        message,
        format!("The folder {missing} that the Fake session ran in is not there.")
    );
    assert_eq!(s.host.state_value(SESSION_SCOPE, "s1"), None);
}

#[tokio::test]
async fn an_agent_that_cannot_resume_is_refused() {
    let initialize = json!({"result": {"protocolVersion": 1, "agentCapabilities": {}}});
    let script =
        json!({"answers": {"initialize": initialize}, "prompts": [{"updates": [msg("ok")]}]});
    let s = boot(script, json!({}), fast_run()).await;
    let answer = adopt(&s, "s1", "fake-7", &folder(&s)).await;
    assert_eq!(refused(&answer), Some(AdoptRefusal::CannotResume));
    assert_eq!(s.host.state_value(SESSION_SCOPE, "s1"), None);
}

#[tokio::test]
async fn a_chat_that_already_ran_is_refused() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let answer = adopt(&s, "s1", "fake-7", &folder(&s)).await;
    assert_eq!(refused(&answer), Some(AdoptRefusal::Started));
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["acp_session_id"], "fake-1");
}

#[tokio::test]
async fn a_stored_row_alone_marks_a_chat_that_ran() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    let base = json!({"session_id": "s1", "agent": "fake", "fingerprint": "f", "cwd": folder});
    // With a session, with a turn, and released (neither).
    for extra in [
        json!({"acp_session_id": "x"}),
        json!({"turn_id": "t1"}),
        json!({}),
    ] {
        let mut row = base.clone();
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        s.host.set_state_value(SESSION_SCOPE, "s1", row.clone());
        let answer = adopt(&s, "s1", "fake-7", &folder).await;
        assert_eq!(refused(&answer), Some(AdoptRefusal::Started), "{row}");
        assert_eq!(s.host.state_value(SESSION_SCOPE, "s1"), Some(row));
    }
}

#[tokio::test]
async fn a_chat_that_ran_and_was_released_is_refused() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    run_turn(&s, "t1", json!({})).await;
    let released = s
        .host
        .invoke("acp-fake::harness::release", json!({"session_id": "s1"}))
        .await;
    assert_eq!(released, Ok(json!({"status": "released"})));
    let answer = adopt(&s, "s1", "fake-7", &folder(&s)).await;
    assert_eq!(refused(&answer), Some(AdoptRefusal::Started));
    assert!(row(&s).get("acp_session_id").is_none(), "{}", row(&s));
}

#[tokio::test]
async fn a_turn_during_the_scan_is_refused_and_the_adopt_goes_on() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    s.host
        .delay_state("state::list", SESSION_SCOPE, Duration::from_millis(300), 1);
    let turn = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.turn("s1", "t1", json!({})).await
    };
    let (answer, turn) = tokio::join!(adopt(&s, "s1", "fake-7", &folder), turn);
    assert_eq!(turn, Err(PREPARING.to_string()));
    assert_eq!(answer, ADOPTED);
}

#[tokio::test]
async fn a_session_another_chat_continues_is_refused() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    assert_eq!(adopt(&s, "s1", "fake-7", &folder).await, ADOPTED);
    s.host
        .answer("session::get", json!({"meta": {"session_id": "s1"}}));
    let answer = adopt(&s, "s2", "fake-7", &folder).await;
    assert_eq!(refused(&answer), Some(AdoptRefusal::InUse));
    assert_eq!(s.host.state_value(SESSION_SCOPE, "s2"), None);
    assert_eq!(session_gets(&s), vec![json!({"session_id": "s1"})]);
}

#[tokio::test]
async fn a_session_whose_chat_is_gone_can_be_adopted_again() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    assert_eq!(adopt(&s, "s1", "fake-7", &folder).await, ADOPTED);
    s.host.answer("session::get", Value::Null);
    assert_eq!(adopt(&s, "s2", "fake-7", &folder).await, ADOPTED);
}

#[tokio::test]
async fn another_agents_row_with_the_same_id_does_not_count() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    s.host.set_state_value(
        SESSION_SCOPE,
        "s9",
        json!({
            "session_id": "s9", "agent": "other", "fingerprint": "f",
            "cwd": "/tmp", "acp_session_id": "fake-7",
        }),
    );
    assert_eq!(adopt(&s, "s1", "fake-7", &folder(&s)).await, ADOPTED);
    assert_eq!(session_gets(&s), Vec::<Value>::new());
}

#[tokio::test]
async fn an_unknown_agent_is_an_error() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let req = AdoptRequest {
        session_id: "s1".into(),
        agent_session_id: "fake-7".into(),
        cwd: folder(&s),
        history: false,
    };
    let error = s.manager.adopt("nope", req).await.unwrap_err();
    assert_eq!(error, "acp-client has no agent nope");
}

#[tokio::test]
async fn the_function_answers_adopted_and_tolerates_the_callers_key() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    let starts = s.agent.envs().len();
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "fake-7", "cwd": folder, "_caller_worker_id": "w"}),
        )
        .await;
    assert_eq!(answer, Ok(json!({"status": "adopted"})));
    assert_eq!(s.agent.envs().len(), starts);
}

#[tokio::test]
async fn a_refusal_is_an_answer_with_a_reason_and_a_sentence() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "../x", "cwd": folder}),
        )
        .await
        .unwrap();
    assert_eq!(answer["status"], "refused");
    assert_eq!(answer["reason"], "invalid_id");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(!message.is_empty(), "{answer}");
}

#[tokio::test]
async fn a_payload_without_an_id_is_an_error() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let error = s
        .host
        .invoke(ADOPT, json!({"session_id": "s1"}))
        .await
        .unwrap_err();
    assert!(error.starts_with("Not an adopt request:"), "{error}");
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    let frames = s.log().into_iter().filter(|f| f["method"] == method);
    frames.map(|f| f["params"].clone()).collect()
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

fn row(s: &Started) -> Value {
    s.host.state_value(SESSION_SCOPE, "s1").unwrap()
}

fn prompts(s: &Started) -> Vec<Value> {
    let prompts = logged(s, "session/prompt").into_iter();
    prompts.map(|p| p["prompt"].clone()).collect()
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn note() -> Value {
    text(&iii_cli_note(fast_run().turn_idle.unwrap()))
}

fn says_text(text: &str) -> Value {
    json!({"message": {"role": "user", "timestamp": 0, "content": [{"type": "text", "text": text}]}})
}

fn idle(ms: u64) -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(ms)),
        ..fast_run()
    }
}

async fn idle_stopped(s: &Started) {
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}

/// The fake agent with `iii` on its PATH, on a worker that connected to an engine.
async fn boot_iii(path: &tempfile::TempDir, run: RunTimings) -> Started {
    let entry = json!({"env": {"PATH": path.path()}});
    boot_with(
        says("ok"),
        entry,
        json!({}),
        run,
        Some("ws://127.0.0.1:49999"),
    )
    .await
}

async fn run_turn(s: &Started, turn: &str, extra: Value) -> Value {
    s.turn("s1", turn, extra).await.unwrap();
    s.completed("s1", turn).await
}

#[tokio::test]
async fn the_first_turn_resumes_the_adopted_session() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    adopt(&s, "s1", "fake-7", &folder).await;
    let mark = s.log().len();
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/resume", "session/prompt"]
    );
    assert_eq!(
        logged(&s, "session/resume")[0],
        json!({"sessionId": "fake-7", "cwd": folder, "mcpServers": []})
    );
    let calls = s.host.calls();
    assert!(!calls.iter().any(|(id, _)| id == "harness::handoff::render"));
    assert!(!has_entry(&s, "e_t1_no_resume"));
    assert_eq!(row(&s)["acp_session_id"], "fake-7");
}

#[tokio::test]
async fn the_resume_runs_in_the_chats_folder() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    let sub = format!("{folder}/sub");
    std::fs::create_dir(&sub).unwrap();
    assert_eq!(adopt(&s, "s1", "fake-7", &sub).await, ADOPTED);
    run_turn(&s, "t1", json!({})).await;
    // The row's folder is a record; a turn runs where the chat is.
    assert_eq!(logged(&s, "session/resume")[0]["cwd"], folder);
}

#[tokio::test]
async fn the_first_prompt_of_an_adopted_session_carries_the_iii_note_once() {
    let path = path_folder(true);
    let s = boot_iii(&path, fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    run_turn(&s, "t1", json!({})).await;
    assert!(row(&s).get("adopted").is_none(), "{}", row(&s));
    run_turn(&s, "t2", json!({})).await;
    assert_eq!(
        prompts(&s),
        [json!([note(), text("hi")]), json!([text("hi")])]
    );
}

#[tokio::test]
async fn without_iii_the_adoption_is_settled_by_the_first_prompt() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    run_turn(&s, "t1", json!({})).await;
    assert_eq!(prompts(&s), [json!([text("hi")])]);
    assert!(row(&s).get("adopted").is_none(), "{}", row(&s));
}

#[tokio::test]
async fn a_slash_command_keeps_the_note_for_the_next_prompt() {
    let path = path_folder(true);
    let s = boot_iii(&path, idle(300)).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    run_turn(&s, "t1", says_text("/help")).await;
    assert_eq!(row(&s)["adopted"], true);
    idle_stopped(&s).await;
    run_turn(&s, "t2", json!({})).await;
    assert_eq!(
        prompts(&s),
        [json!([text("/help")]), json!([note(), text("hi")])]
    );
    assert!(row(&s).get("adopted").is_none(), "{}", row(&s));
}

#[tokio::test]
async fn a_refused_resume_starts_a_new_session_with_the_earlier_messages() {
    let refused = json!({"code": -32002, "message": "Resource not found"});
    let script = json!({
        "answers": {"session/resume": {"error": refused}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer(
        "harness::handoff::render",
        json!({"text": "EARLIER", "omitted": null}),
    );
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let mark = s.log().len();
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    assert_eq!(
        methods_since(&s, mark),
        [
            "initialize",
            "session/resume",
            "session/new",
            "session/prompt"
        ]
    );
    let entries = s.host.transcript("s1");
    let notice = entries.iter().find(|e| e["id"] == "e_t1_no_resume");
    assert_eq!(
        notice.expect("the no_resume notice")["custom"]["data"]["message"],
        "Fake could not resume this conversation, so a new agent session gets the earlier messages as text."
    );
    assert!(
        prompts(&s)[0]
            .as_array()
            .unwrap()
            .contains(&text("EARLIER"))
    );
    let row = row(&s);
    assert_eq!(row["acp_session_id"], "fake-1");
    assert!(row.get("adopted").is_none(), "{row}");
}

#[tokio::test]
async fn a_refused_resume_of_a_chat_with_no_earlier_messages_says_so_plainly() {
    let refused = json!({"code": -32002, "message": "Resource not found"});
    let script = json!({
        "answers": {"session/resume": {"error": refused}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    let entries = s.host.transcript("s1");
    let notice = entries.iter().find(|e| e["id"] == "e_t1_no_resume");
    assert_eq!(
        notice.expect("the no_resume notice")["custom"]["data"]["message"],
        "Fake could not resume this conversation and does not remember the earlier messages."
    );
    assert_eq!(prompts(&s), [json!([text("hi")])]);
}

#[tokio::test]
async fn a_session_open_in_another_client_fails_the_turn_and_stays_adopted() {
    let sentence = "This session is in use by another client. Close it there, then try again.";
    let refused = json!({
        "code": -32600,
        "message": format!("Invalid request: {sentence}"),
        "data": {"reason": "thread_active_writer", "threadId": "fake-7", "details": "thread fake-7 already has an active writer"},
    });
    let script = json!({"answers": {"session/resume": {"error": refused}}});
    let s = boot(script, json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let mark = s.log().len();
    let report = run_turn(&s, "t1", json!({})).await;
    assert_eq!(report["status"], "failed");
    assert_eq!(report["reason"], sentence);
    assert_eq!(methods_since(&s, mark), ["initialize", "session/resume"]);
    // The next message starts a new agent process and tries again.
    let mark = s.log().len();
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "failed");
    assert_eq!(methods_since(&s, mark), ["initialize", "session/resume"]);
    let entries = s.host.transcript("s1");
    assert!(
        entries.iter().all(|e| e["id"] != "e_t1_no_resume"),
        "{entries:?}"
    );
    let error = entries.iter().find(|e| e["id"] == "e_t1_1_assistant");
    let reply = error.expect("t1's error")["message"]["content"].to_string();
    assert!(reply.contains(sentence), "{reply}");
    assert!(
        entries
            .iter()
            .all(|e| !e.to_string().contains("Invalid request")),
        "{entries:?}"
    );
    let row = row(&s);
    assert_eq!(row["acp_session_id"], "fake-7");
    assert_eq!(row["adopted"], true);
}

#[tokio::test]
async fn an_in_use_refusal_with_no_sentence_still_keeps_the_session() {
    let refused = json!({
        "code": -32600,
        "message": "",
        "data": {"reason": "thread_active_writer", "threadId": "fake-7", "details": "thread fake-7 already has an active writer"},
    });
    let script = json!({"answers": {"session/resume": {"error": refused}}});
    let s = boot(script, json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let mark = s.log().len();
    let report = run_turn(&s, "t1", json!({})).await;
    assert_eq!(report["status"], "failed");
    assert_eq!(methods_since(&s, mark), ["initialize", "session/resume"]);
    let reason = report["reason"].as_str().unwrap_or_default();
    assert!(!reason.trim().is_empty(), "{report}");
    let row = row(&s);
    assert_eq!(row["acp_session_id"], "fake-7");
    assert_eq!(row["adopted"], true);
}

#[tokio::test]
async fn an_in_use_refusal_with_the_sign_in_code_is_still_in_use() {
    let sentence = "This session is in use by another client. Close it there, then try again.";
    let refused = json!({
        "code": -32000,
        "message": sentence,
        "data": {"reason": "thread_active_writer"},
    });
    let script = json!({"answers": {"session/resume": {"error": refused}}});
    let s = boot(script, json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let report = run_turn(&s, "t1", json!({})).await;
    assert_eq!(report["status"], "failed");
    assert_eq!(report["reason"], sentence);
    let row = row(&s);
    assert_eq!(row["acp_session_id"], "fake-7");
    assert_eq!(row["adopted"], true);
}

#[tokio::test]
async fn a_load_refused_as_in_use_fails_the_turn_too() {
    let sentence = "This session is in use by another client. Close it there, then try again.";
    let refused = json!({
        "code": -32600,
        "message": format!("Invalid request: {sentence}"),
        "data": {"reason": "thread_active_writer", "threadId": "fake-7", "details": "thread fake-7 already has an active writer"},
    });
    let initialize =
        json!({"result": {"protocolVersion": 1, "agentCapabilities": {"loadSession": true}}});
    let script = json!({"answers": {"initialize": initialize, "session/load": {"error": refused}}});
    let s = boot(script, json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let mark = s.log().len();
    let report = run_turn(&s, "t1", json!({})).await;
    assert_eq!(report["status"], "failed");
    assert_eq!(report["reason"], sentence);
    assert_eq!(methods_since(&s, mark), ["initialize", "session/load"]);
    let row = row(&s);
    assert_eq!(row["acp_session_id"], "fake-7");
    assert_eq!(row["adopted"], true);
}

#[tokio::test]
async fn a_chat_that_already_ran_keeps_its_session_when_the_resume_is_in_use() {
    let sentence = "This session is in use by another client. Close it there, then try again.";
    let refused = json!({
        "code": -32600,
        "message": format!("Invalid request: {sentence}"),
        "data": {"reason": "thread_active_writer", "threadId": "fake-1", "details": "thread fake-1 already has an active writer"},
    });
    let script = json!({
        "answers": {"session/resume": {"error": refused}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), idle(300)).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    assert_eq!(row(&s)["acp_session_id"], "fake-1");
    idle_stopped(&s).await;
    let mark = s.log().len();
    let report = run_turn(&s, "t2", json!({})).await;
    assert_eq!(report["status"], "failed");
    assert_eq!(report["reason"], sentence);
    let methods = methods_since(&s, mark);
    assert!(!methods.iter().any(|m| m == "session/new"), "{methods:?}");
    assert_eq!(row(&s)["acp_session_id"], "fake-1");
}

#[tokio::test]
async fn a_refusal_with_no_in_use_reason_still_starts_a_new_session() {
    // What Codex's adapter answers a v1 client for an archived thread.
    let refused = json!({
        "code": -32603,
        "message": "Internal error",
        "data": {"details": "session fake-7 is archived. Run `codex unarchive fake-7` to unarchive it first."},
    });
    let script = json!({
        "answers": {"session/resume": {"error": refused}},
        "prompts": [{"updates": [msg("ok")]}],
    });
    let s = boot(script, json!({}), fast_run()).await;
    s.host.answer(
        "harness::handoff::render",
        json!({"text": "EARLIER", "omitted": null}),
    );
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let mark = s.log().len();
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    assert_eq!(
        methods_since(&s, mark),
        [
            "initialize",
            "session/resume",
            "session/new",
            "session/prompt"
        ]
    );
}

#[tokio::test]
async fn a_release_forgets_the_adoption() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    adopt(&s, "s1", "fake-7", &folder(&s)).await;
    let released = s
        .host
        .invoke("acp-fake::harness::release", json!({"session_id": "s1"}))
        .await;
    assert_eq!(released, Ok(json!({"status": "released"})));
    let row = row(&s);
    assert!(row.get("acp_session_id").is_none(), "{row}");
    assert!(row.get("adopted").is_none(), "{row}");
    let mark = s.log().len();
    run_turn(&s, "t1", json!({})).await;
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/new", "session/prompt"]
    );
}

async fn adopt_history(s: &Started, session: &str, id: &str) -> Result<AdoptResponse, String> {
    let req = AdoptRequest {
        session_id: session.into(),
        agent_session_id: id.into(),
        cwd: folder(s),
        history: true,
    };
    s.manager.adopt("fake", req).await
}

/// Every chat exists and has no message yet.
fn empty_chats(s: &Started) {
    s.host.answer_with("session::get", |payload| {
        Ok(json!({"meta": {"session_id": payload["session_id"], "message_count": 0}}))
    });
}

/// The writes among the host calls from `since` on.
fn writes(s: &Started, since: usize) -> Vec<String> {
    let written = ["session::append-many", "session::append", "state::set"];
    let calls = s.host.calls().split_off(since).into_iter();
    calls
        .map(|(id, _)| id)
        .filter(|id| written.contains(&id.as_str()))
        .collect()
}

/// The `messages` of every `session::append-many`, flattened.
fn appended(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, _)| id == "session::append-many")
        .flat_map(|(_, p)| p["messages"].as_array().cloned().unwrap_or_default())
        .collect()
}

fn user_texts(rows: &[Value]) -> Vec<String> {
    let users = rows.iter().filter(|r| r["role"] == "user");
    users
        .map(|r| {
            r["content"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as i64
}

fn note_text() -> String {
    iii_cli_note(fast_run().turn_idle.unwrap())
}

fn loading(before: Vec<Value>) -> Value {
    json!({"before": {"session/load": before}})
}

fn loaded(messages: usize, first_message: &str) -> AdoptResponse {
    AdoptResponse::Adopted {
        history: Some(HistoryAnswer {
            history: HistoryStatus::Loaded,
            messages,
            first_message: Some(first_message.into()),
        }),
    }
}

#[tokio::test]
async fn adopt_with_history_writes_the_replay_then_its_notice_then_the_row() {
    let s = boot(
        loading(opencode_replay(&note_text())),
        json!({}),
        fast_run(),
    )
    .await;
    empty_chats(&s);
    let since = s.host.calls().len();
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "ses_7", "cwd": folder(&s),
                   "history": true, "_caller_worker_id": "w"}),
        )
        .await;
    assert_eq!(
        answer,
        Ok(
            json!({"status": "adopted", "history": "loaded", "messages": 6, "first_message": "Remember the word cobalt for later."})
        )
    );
    assert_eq!(
        writes(&s, since),
        ["session::append-many", "session::append", "state::set"]
    );
    let calls = s.host.calls().split_off(since);
    let payload = |f: &str| calls.iter().find(|(id, _)| id == f).unwrap().1.clone();
    let many = payload("session::append-many");
    assert_eq!(many["session_id"], "s1");
    assert!(many.get("origin").is_none(), "{many}");
    assert_eq!(
        untimed(&appended(&s)),
        untimed_rows(opencode_replay(&note_text()), "acp-fake")
    );
    let timeouts = s.host.timeouts().split_off(since);
    let waits = |f: &str| timeouts.iter().find(|(id, _)| id == f).unwrap().1;
    assert_eq!(waits("session::append-many"), APPEND_MANY_TIMEOUT_MS);
    assert_eq!(waits("session::append"), WRITE_TIMEOUT_MS);
    assert_eq!(
        payload("session::append"),
        json!({"session_id": "s1", "entry_id": "e_continued", "custom": {"custom_type": "notice", "data": {"reason": "continued",
            "message": "Earlier messages of this session, as Fake replays them. Fake does not say when each was sent."}}})
    );
    assert_eq!(row(&s)["acp_session_id"], "ses_7");
    assert_eq!(s.methods(), ["initialize", "session/load"]);
}

#[tokio::test]
async fn copied_rows_carry_the_time_of_the_adopt() {
    let s = boot(
        loading(opencode_replay(&note_text())),
        json!({}),
        fast_run(),
    )
    .await;
    empty_chats(&s);
    let before = now_ms();
    adopt_history(&s, "s1", "ses_7").await.unwrap();
    let after = now_ms();
    let rows = appended(&s);
    assert!(!rows.is_empty());
    for row in rows {
        let at = row["timestamp"].as_i64().expect("a timestamp");
        assert!((before..=after).contains(&at), "{before} {at} {after}");
    }
}

#[tokio::test]
async fn both_agents_replays_show_the_persons_messages_without_the_note() {
    for replay in [
        opencode_replay(&note_text()),
        antigravity_replay(&note_text()),
    ] {
        let s = boot(loading(replay), json!({}), fast_run()).await;
        empty_chats(&s);
        adopt_history(&s, "s1", "ses_7").await.unwrap();
        let rows = appended(&s);
        assert_eq!(
            user_texts(&rows),
            [
                "Remember the word cobalt for later.",
                "Which word did I give you?",
                "Read notes.txt in this folder."
            ]
        );
        let serialized = json!(rows).to_string();
        assert!(!serialized.contains("[Note from iii"), "{serialized}");
    }
}

#[tokio::test]
async fn a_cut_history_starts_with_its_notice() {
    let mut before = Vec::new();
    for i in 0..1001 {
        before.push(user_chunk(&format!("u{i}"), None));
        before.push(agent_chunk(&format!("a{i}"), None));
    }
    let s = boot(loading(before), json!({}), fast_run()).await;
    empty_chats(&s);
    let since = s.host.calls().len();
    assert_eq!(
        adopt_history(&s, "s1", "ses_7").await,
        Ok(loaded(2000, "u1"))
    );
    let mut expected = vec!["session::append"];
    expected.extend(["session::append-many"; 10]);
    expected.extend(["session::append", "state::set"]);
    assert_eq!(writes(&s, since), expected);
    let calls = s.host.calls().split_off(since);
    let first = &calls
        .iter()
        .find(|(id, _)| id == "session::append")
        .unwrap()
        .1;
    assert_eq!(first["entry_id"], "e_continued_cut");
    assert_eq!(
        first["custom"]["data"],
        json!({"reason": "history_cut", "message": "Fake holds more of this session than fits here: its earliest messages are not shown."})
    );
}

#[tokio::test]
async fn an_agent_that_cannot_load_is_adopted_without_history() {
    let init = json!({"result": {"agentCapabilities": {"sessionCapabilities": {"resume": {}}}}});
    let s = boot(
        json!({"answers": {"initialize": init}}),
        json!({}),
        fast_run(),
    )
    .await;
    empty_chats(&s);
    let starts = s.agent.envs().len();
    let since = s.host.calls().len();
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "ses_7", "cwd": folder(&s), "history": true}),
        )
        .await;
    assert_eq!(
        answer,
        Ok(json!({"status": "adopted", "history": "none", "messages": 0}))
    );
    assert_eq!(writes(&s, since), ["state::set"]);
    // The probe already said so: no process is started to find out again.
    assert_eq!(s.agent.envs().len(), starts);
}

#[tokio::test]
async fn an_agent_that_no_longer_loads_is_found_out_by_the_loader() {
    // The probe saw `loadSession`; the agent started for the load does not have it.
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let init = json!({"result": {"agentCapabilities": {"sessionCapabilities": {"resume": {}}}}});
    s.agent.rewrite(json!({"answers": {"initialize": init}}));
    empty_chats(&s);
    let starts = s.agent.envs().len();
    let since = s.host.calls().len();
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "ses_7", "cwd": folder(&s), "history": true}),
        )
        .await;
    assert_eq!(
        answer,
        Ok(json!({"status": "adopted", "history": "none", "messages": 0}))
    );
    assert_eq!(writes(&s, since), ["state::set"]);
    assert_eq!(s.agent.envs().len(), starts + 1);
    assert_eq!(s.methods(), ["initialize"]);
}

#[tokio::test]
async fn a_load_that_fails_after_replaying_writes_nothing_and_still_adopts() {
    let mut script = loading(opencode_replay(&note_text()));
    script["answers"] =
        json!({"session/load": {"error": {"code": -32603, "message": "session gone"}}});
    let s = boot(script, json!({}), fast_run()).await;
    empty_chats(&s);
    let since = s.host.calls().len();
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "ses_7", "cwd": folder(&s), "history": true}),
        )
        .await;
    assert_eq!(
        answer,
        Ok(json!({"status": "adopted", "history": "failed", "messages": 0}))
    );
    assert_eq!(writes(&s, since), ["state::set"]);
    assert_eq!(row(&s)["adopted"], true);
}

#[tokio::test]
async fn a_chat_that_already_has_messages_gets_no_history() {
    let empty = || AdoptResponse::Adopted {
        history: Some(HistoryAnswer {
            history: HistoryStatus::Empty,
            messages: 0,
            first_message: None,
        }),
    };
    for lookup_fails in [false, true] {
        let s = boot(
            loading(opencode_replay(&note_text())),
            json!({}),
            fast_run(),
        )
        .await;
        if lookup_fails {
            s.host
                .answer_with("session::get", |_| Err("lookup failed".into()));
        } else {
            s.host.answer(
                "session::get",
                json!({"meta": {"session_id": "s1", "message_count": 2}}),
            );
        }
        let since = s.host.calls().len();
        assert_eq!(
            adopt_history(&s, "s1", "ses_7").await,
            Ok(empty()),
            "{lookup_fails}"
        );
        assert_eq!(writes(&s, since), ["state::set"], "{lookup_fails}");
    }
}

#[tokio::test]
async fn in_use_and_started_refuse_before_any_agent_starts() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let starts = s.agent.envs().len();
    assert_eq!(adopt(&s, "s1", "fake-7", &folder(&s)).await, ADOPTED);
    empty_chats(&s);
    let answer = adopt_history(&s, "s2", "fake-7").await.unwrap();
    assert_eq!(refused(&answer), Some(AdoptRefusal::InUse));
    s.turn("s3", "t1", json!({})).await.unwrap();
    s.completed("s3", "t1").await;
    let answer = adopt_history(&s, "s3", "fake-8").await.unwrap();
    assert_eq!(refused(&answer), Some(AdoptRefusal::Started));
    assert_eq!(s.agent.envs().len(), starts + 1);
    let methods = s.methods();
    assert!(!methods.iter().any(|m| m == "session/load"), "{methods:?}");
}

#[tokio::test]
async fn two_adopts_of_one_session_at_once_write_one_history() {
    let before = vec![user_chunk("hi", None), agent_chunk("hello", None)];
    let s = boot(loading(before), json!({}), fast_run()).await;
    empty_chats(&s);
    let (a, b) = tokio::join!(
        adopt_history(&s, "s1", "ses_7"),
        adopt_history(&s, "s2", "ses_7")
    );
    let answers = [a.unwrap(), b.unwrap()];
    let won = answers
        .iter()
        .position(|a| *a == loaded(2, "hi"))
        .expect("one adopts");
    assert_eq!(refused(&answers[1 - won]), Some(AdoptRefusal::InUse));
    let chat = ["s1", "s2"][won];
    let calls = s.host.calls();
    assert!(calls.iter().any(|(id, _)| id == "session::append-many"));
    let appends = calls
        .iter()
        .filter(|(id, _)| id.starts_with("session::append"));
    for (_, payload) in appends {
        assert_eq!(payload["session_id"], chat, "{payload}");
    }
}

#[tokio::test]
async fn a_failed_write_fails_the_adopt_saves_no_row_and_is_not_retried() {
    let s = boot(loading(vec![user_chunk("hi", None)]), json!({}), fast_run()).await;
    empty_chats(&s);
    s.host
        .answer_with("session::append-many", |_| Err("append failed".into()));
    let since = s.host.calls().len();
    let e = adopt_history(&s, "s1", "ses_7").await.unwrap_err();
    assert!(e.contains("append failed"), "{e}");
    assert_eq!(writes(&s, since), ["session::append-many"]);
    assert_eq!(s.host.state_value(SESSION_SCOPE, "s1"), None);
}

#[tokio::test]
async fn a_write_past_its_budget_fails_the_adopt_saves_no_row_and_is_not_retried() {
    let mut options = support::options(fast_run(), None);
    options.probe.history_write = Duration::from_secs(2);
    let script = loading(vec![user_chunk("hi", None)]);
    let s = support::boot_with_options(script, json!({}), json!({}), options).await;
    empty_chats(&s);
    s.host
        .answer_with("session::append-many", |_| Err(HANG.into()));
    let since = s.host.calls().len();
    let e = adopt_history(&s, "s1", "ses_7").await.unwrap_err();
    assert_eq!(
        e,
        "Could not write the earlier messages of this session within 2 s."
    );
    assert_eq!(writes(&s, since), ["session::append-many"]);
    assert_eq!(s.host.state_value(SESSION_SCOPE, "s1"), None);
    // The emptiness check is inside the budget too.
    let timeouts = s.host.timeouts().split_off(since);
    let get = timeouts
        .iter()
        .find(|(id, _)| id == "session::get")
        .unwrap();
    assert!(get.1 <= 2_000, "{}", get.1);
}

const PREPARING: &str = "This chat is still being prepared. Send the message again in a moment.";

/// The fake agent behind a script that starts it only once `gate` exists.
#[cfg(unix)]
fn gated(dir: &std::path::Path, gate: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = dir.join("gated");
    let body = format!(
        "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.01; done\nexec '{}' \"$@\"\n",
        gate.display(),
        support::fake_agent::BIN
    );
    std::fs::write(&file, body).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

/// Booted on `gated`, the gate open for the probe and shut after it.
#[cfg(unix)]
async fn boot_gated(dir: &tempfile::TempDir) -> (Started, std::path::PathBuf) {
    let gate = dir.path().join("gate");
    std::fs::write(&gate, "").unwrap();
    let before = vec![user_chunk("hi", None), agent_chunk("hello", None)];
    let command = gated(dir.path(), &gate);
    let s = boot(
        loading(before),
        json!({"command": command, "prompts": []}),
        fast_run(),
    )
    .await;
    std::fs::remove_file(&gate).unwrap();
    empty_chats(&s);
    (s, gate)
}

/// Waits until an adopt started after `since` has marked its chat: its first
/// check of the session rows comes after the mark.
async fn marked(s: &Started, since: usize) {
    eventually("the adopt marked the chat", || async {
        let calls = s.host.calls().split_off(since);
        calls.iter().any(|(id, _)| id == "state::list")
    })
    .await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_turn_while_the_history_loads_is_refused_until_the_adopt_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (s, gate) = boot_gated(&dir).await;
    let since = s.host.calls().len();
    let adopting = adopt_history(&s, "s1", "ses_7");
    let meanwhile = async {
        marked(&s, since).await;
        let refused = s.turn("s1", "t0", json!({})).await;
        std::fs::write(&gate, "").unwrap();
        refused
    };
    let (answer, refused) = tokio::join!(adopting, meanwhile);
    assert_eq!(refused, Err(PREPARING.to_string()));
    // No conversation was made for the refused turn, or adopt would answer `started`.
    assert_eq!(answer, Ok(loaded(2, "hi")));
    let mark = s.log().len();
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    assert_eq!(
        methods_since(&s, mark),
        ["initialize", "session/resume", "session/prompt"]
    );
    assert_eq!(logged(&s, "session/resume")[0]["sessionId"], "ses_7");
}

#[cfg(unix)]
#[tokio::test]
async fn a_second_adopt_of_a_chat_being_prepared_answers_started() {
    let dir = tempfile::tempdir().unwrap();
    let (s, gate) = boot_gated(&dir).await;
    let since = s.host.calls().len();
    let first = adopt_history(&s, "s1", "ses_7");
    let second = async {
        marked(&s, since).await;
        let answer = adopt(&s, "s1", "fake-8", &folder(&s)).await;
        std::fs::write(&gate, "").unwrap();
        answer
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!(refused(&second), Some(AdoptRefusal::Started));
    assert_eq!(first, Ok(loaded(2, "hi")));
}

#[tokio::test]
async fn an_adopt_that_fails_or_is_refused_lets_the_next_turn_in() {
    // Refused: another chat continues the session.
    let s = boot(loading(vec![user_chunk("hi", None)]), json!({}), fast_run()).await;
    assert_eq!(adopt(&s, "s1", "fake-7", &folder(&s)).await, ADOPTED);
    s.host.answer(
        "session::get",
        json!({"meta": {"session_id": "s1", "message_count": 0}}),
    );
    let answer = adopt_history(&s, "s2", "fake-7").await.unwrap();
    assert_eq!(refused(&answer), Some(AdoptRefusal::InUse));
    assert_eq!(
        s.turn("s2", "t1", json!({})).await,
        Ok(json!({"accepted": true}))
    );
    s.completed("s2", "t1").await;
    // Failed: a write the host refuses.
    s.host
        .answer_with("session::append-many", |_| Err("append failed".into()));
    assert!(adopt_history(&s, "s3", "fake-9").await.is_err());
    assert_eq!(
        s.turn("s3", "t1", json!({})).await,
        Ok(json!({"accepted": true}))
    );
    s.completed("s3", "t1").await;
}
