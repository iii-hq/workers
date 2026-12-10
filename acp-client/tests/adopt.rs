#![cfg(feature = "test-fixtures")]
//! `Manager::adopt`: before a chat's first turn, the agent session started
//! outside this worker that the turn resumes.

mod support;

use acp_client::config::check_agent;
use acp_client::runtime::{AdoptRefusal, AdoptRequest, AdoptResponse, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, boot, fast_run};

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
