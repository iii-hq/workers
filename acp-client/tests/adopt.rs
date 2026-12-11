#![cfg(feature = "test-fixtures")]
//! `Manager::adopt`: before a chat's first turn, the agent session started
//! outside this worker that the turn resumes.

mod support;

use std::time::Duration;

use acp_client::config::check_agent;
use acp_client::runtime::{AdoptRefusal, AdoptRequest, AdoptResponse, RunTimings, SESSION_SCOPE};
use acp_client::turn::iii_cli_note;
use serde_json::{Value, json};
use support::{Started, boot, boot_with, eventually, fast_run, path_folder};

const ADOPT: &str = "acp-fake::harness::adopt";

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
    assert_eq!(
        adopt(&s, "s1", "fake-7", &folder).await,
        AdoptResponse::Adopted
    );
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
        assert_eq!(answer, AdoptResponse::Adopted, "{id:?}");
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
async fn a_turn_accepted_during_the_scan_makes_adopt_refuse() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    s.host
        .delay_state("state::list", SESSION_SCOPE, Duration::from_millis(300), 1);
    let turn = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.turn("s1", "t1", json!({})).await.unwrap();
    };
    let (answer, ()) = tokio::join!(adopt(&s, "s1", "fake-7", &folder), turn);
    assert_eq!(refused(&answer), Some(AdoptRefusal::Started));
    s.completed("s1", "t1").await;
}

#[tokio::test]
async fn a_session_another_chat_continues_is_refused() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    assert_eq!(
        adopt(&s, "s1", "fake-7", &folder).await,
        AdoptResponse::Adopted
    );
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
    assert_eq!(
        adopt(&s, "s1", "fake-7", &folder).await,
        AdoptResponse::Adopted
    );
    s.host.answer("session::get", Value::Null);
    assert_eq!(
        adopt(&s, "s2", "fake-7", &folder).await,
        AdoptResponse::Adopted
    );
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
    assert_eq!(
        adopt(&s, "s1", "fake-7", &folder(&s)).await,
        AdoptResponse::Adopted
    );
    assert_eq!(session_gets(&s), Vec::<Value>::new());
}

#[tokio::test]
async fn an_unknown_agent_is_an_error() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let req = AdoptRequest {
        session_id: "s1".into(),
        agent_session_id: "fake-7".into(),
        cwd: folder(&s),
    };
    let error = s.manager.adopt("nope", req).await.unwrap_err();
    assert_eq!(error, "acp-client has no agent nope");
}

#[tokio::test]
async fn the_function_answers_adopted_and_tolerates_the_callers_key() {
    let s = boot(says("ok"), json!({}), fast_run()).await;
    let folder = folder(&s);
    let answer = s
        .host
        .invoke(
            ADOPT,
            json!({"session_id": "s1", "agent_session_id": "fake-7", "cwd": folder, "_caller_worker_id": "w"}),
        )
        .await;
    assert_eq!(answer, Ok(json!({"status": "adopted"})));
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
    assert_eq!(
        adopt(&s, "s1", "fake-7", &sub).await,
        AdoptResponse::Adopted
    );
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
