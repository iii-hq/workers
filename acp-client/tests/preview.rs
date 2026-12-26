#![cfg(feature = "test-fixtures")]
//! `Manager::preview`: the end of a listed session, as the fake agent replays it.

mod support;

use std::time::{Duration, Instant};

use acp_client::preview::{PreviewRequest, PreviewResponse};
use acp_client::runtime::{AdoptRequest, AdoptResponse, SESSION_SCOPE};
use acp_client::turn::iii_cli_note;
use serde_json::{Value, json};
use support::replays::{agent_chunk, opencode_replay, user_chunk};
use support::{Started, boot, eventually, fast_run};

fn note() -> String {
    iii_cli_note(Duration::from_secs(600), None)
}

fn req(s: &Started, id: &str) -> PreviewRequest {
    PreviewRequest {
        harness: "acp-fake".into(),
        agent_session_id: id.into(),
        cwd: s.folder.path().display().to_string(),
    }
}

async fn preview(s: &Started, id: &str) -> PreviewResponse {
    s.manager.preview(req(s, id)).await.unwrap()
}

fn failed(m: &str) -> PreviewResponse {
    PreviewResponse::Failed { message: m.into() }
}

fn loading(answer: Value) -> Value {
    json!({"before": {"session/load": opencode_replay(&note())}, "answers": {"session/load": answer}})
}

fn gone(s: &Started) {
    #[cfg(target_os = "linux")]
    assert!(
        !support::agent_running(&s.agent),
        "the preview left its agent running"
    );
    #[cfg(not(target_os = "linux"))]
    let _ = s;
}

#[tokio::test]
async fn a_replay_becomes_the_end_of_the_session_without_iiis_note() {
    let s = boot(
        json!({"before": {"session/load": opencode_replay(&note())}}),
        json!({}),
        fast_run(),
    )
    .await;
    let starts = s.agent.envs().len();
    let answer = serde_json::to_value(preview(&s, "ses_7").await).unwrap();
    assert_eq!(
        answer,
        json!({"status": "ok", "truncated": false, "messages": [
            {"id": "h0", "role": "user", "text": "Remember the word cobalt for later."},
            {"id": "h1", "role": "assistant", "text": "Noted."},
            {"id": "h2", "role": "user", "text": "Which word did I give you?"},
            {"id": "h3", "role": "assistant", "text": "cobalt"},
            {"id": "h4", "role": "user", "text": "Read notes.txt in this folder."},
            {"id": "h5", "role": "assistant", "text": "", "calls": [{"id": "c0", "function_id": "agent::read",
                "arguments": {"title": "read", "kind": "read", "path": "/work/app/notes.txt"}}]},
            {"id": "h6", "role": "function_result", "text": "", "call_id": "c0", "function_id": "agent::read", "is_error": false},
            {"id": "h7", "role": "assistant", "text": "The file says granite."},
        ]})
    );
    assert!(!answer.to_string().contains("[Note from iii"));
    assert_eq!(s.methods(), ["initialize", "session/load"]);
    assert_eq!(s.agent.envs().len(), starts + 1);
    gone(&s);
}

#[tokio::test]
async fn a_cut_replay_with_no_person_left_still_shows_its_end() {
    let mut before = vec![user_chunk("u", None)];
    for _ in 0..17 {
        before.push(agent_chunk(&"a".repeat(250 * 1024), None));
    }
    let s = boot(
        json!({"before": {"session/load": before}}),
        json!({}),
        fast_run(),
    )
    .await;
    let PreviewResponse::Ok {
        messages,
        truncated,
    } = preview(&s, "ses_7").await
    else {
        panic!("the preview did not answer ok");
    };
    assert!(truncated);
    assert!(!messages.is_empty());
    gone(&s);
}

#[tokio::test]
async fn the_agents_own_initialize_decides_not_the_cached_probe() {
    // The probe found loadSession; the agent no longer advertises it.
    let s = boot(json!({}), json!({}), fast_run()).await;
    assert!(s.manager.cache("fake").await.unwrap().caps.load_session);
    s.agent
        .rewrite(json!({"answers": {"initialize": {"result": {"agentCapabilities": {}}}}}));
    assert_eq!(
        preview(&s, "ses_7").await,
        PreviewResponse::Unsupported {
            message: "Fake does not replay a session's messages.".into()
        }
    );
    gone(&s);

    // The probe did not find it; the agent now advertises it.
    let s = boot(
        json!({"answers": {"initialize": {"result": {"agentCapabilities": {"sessionCapabilities": {"resume": {}}}}}}}),
        json!({}),
        fast_run(),
    )
    .await;
    assert!(!s.manager.cache("fake").await.unwrap().caps.load_session);
    s.agent.rewrite(
        json!({"before": {"session/load": [user_chunk("hi", None), agent_chunk("hello", None)]}}),
    );
    assert_eq!(
        serde_json::to_value(preview(&s, "ses_7").await).unwrap(),
        json!({"status": "ok", "truncated": false, "messages": [
            {"id": "h0", "role": "user", "text": "hi"},
            {"id": "h1", "role": "assistant", "text": "hello"},
        ]})
    );
    gone(&s);
}

#[tokio::test]
async fn a_bad_id_or_a_missing_folder_fails_before_any_agent_starts() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    let starts = s.agent.envs().len();
    assert_eq!(
        preview(&s, "../x").await,
        failed("\"../x\" is not a Fake session id.")
    );
    let missing = PreviewRequest {
        cwd: "/nonexistent/folder".into(),
        ..req(&s, "ses_7")
    };
    assert_eq!(
        s.manager.preview(missing).await,
        Ok(failed(
            "The folder /nonexistent/folder that the Fake session ran in is not there."
        ))
    );
    assert_eq!(s.agent.envs().len(), starts);
}

#[tokio::test]
async fn a_load_error_fails_with_the_agents_words() {
    let s = boot(
        loading(json!({"error": {"code": -32603, "message": "session gone"}})),
        json!({}),
        fast_run(),
    )
    .await;
    assert_eq!(
        preview(&s, "ses_7").await,
        failed("session/load failed: session gone")
    );
    gone(&s);
}

#[tokio::test]
async fn a_load_past_its_budget_fails_and_leaves_no_agent() {
    let s = boot(loading(json!({"hang": true})), json!({}), fast_run()).await;
    let started = Instant::now();
    let PreviewResponse::Failed { message } = preview(&s, "ses_7").await else {
        panic!("a failure")
    };
    let elapsed = started.elapsed();
    assert!(
        message.starts_with("session/load got no answer within"),
        "{message}"
    );
    // The test budget is 2 s (support::options), the stop grace 300 ms.
    assert!(
        elapsed >= Duration::from_secs(2) && elapsed < Duration::from_secs(3),
        "{elapsed:?}"
    );
    gone(&s);
}

#[tokio::test]
async fn a_session_a_chat_continues_is_not_replayed() {
    let s = boot(
        json!({"before": {"session/load": [user_chunk("hi", None)]}}),
        json!({}),
        fast_run(),
    )
    .await;
    let adopted = AdoptRequest {
        session_id: "s1".into(),
        agent_session_id: "ses_7".into(),
        cwd: s.folder.path().display().to_string(),
        history: false,
    };
    assert_eq!(
        s.manager.adopt("fake", adopted).await,
        Ok(AdoptResponse::Adopted { history: None })
    );
    s.host
        .answer("session::get", json!({"meta": {"session_id": "s1"}}));
    let starts = s.agent.envs().len();
    assert_eq!(
        preview(&s, "ses_7").await,
        PreviewResponse::Continued {
            message: "A chat already continues this Fake session: its messages are in that chat."
                .into()
        }
    );
    assert_eq!(s.agent.envs().len(), starts);
    // The chat was deleted.
    s.host.answer("session::get", Value::Null);
    assert!(matches!(
        preview(&s, "ses_7").await,
        PreviewResponse::Ok { .. }
    ));
    gone(&s);
}

#[tokio::test]
async fn a_shutdown_during_the_scan_of_the_chats_starts_no_agent() {
    let s = boot(
        json!({"before": {"session/load": opencode_replay(&note())}}),
        json!({}),
        fast_run(),
    )
    .await;
    let starts = s.agent.envs().len();
    s.host
        .delay_state("state::list", SESSION_SCOPE, Duration::from_millis(300), 1);
    let since = s.host.calls().len();
    let shutdown = async {
        eventually("the preview scans the chats", || async {
            s.host
                .calls()
                .split_off(since)
                .iter()
                .any(|(id, _)| id == "state::list")
        })
        .await;
        s.manager.shutdown().await;
    };
    let (answer, ()) = tokio::join!(s.manager.preview(req(&s, "ses_7")), shutdown);
    assert_eq!(
        answer,
        Err("The acp-client worker is shutting down.".to_string())
    );
    assert_eq!(
        s.agent.envs().len(),
        starts,
        "an agent started after shutdown"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_second_preview_of_the_agent_while_one_runs_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    std::fs::write(&gate, "").unwrap();
    let command = support::gated(dir.path(), &gate);
    let s = boot(
        json!({"before": {"session/load": [user_chunk("hi", None), agent_chunk("hello", None)]}}),
        json!({"command": command}),
        fast_run(),
    )
    .await;
    std::fs::remove_file(&gate).unwrap();
    let since = s.host.calls().len();
    let first = s.manager.preview(req(&s, "ses_7"));
    let second = async {
        // The first holds the agent's lock right after its scan of the chats.
        eventually("the first preview scanned the chats", || async {
            s.host
                .calls()
                .split_off(since)
                .iter()
                .any(|(id, _)| id == "state::list")
        })
        .await;
        let answer = s.manager.preview(req(&s, "ses_8")).await;
        std::fs::write(&gate, "").unwrap();
        answer
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!(
        second,
        Ok(failed(
            "Fake is replaying another session. Try again in a moment."
        ))
    );
    assert!(
        matches!(first, Ok(PreviewResponse::Ok { ref messages, truncated: false }) if messages.len() == 2)
    );
    gone(&s);
}

#[tokio::test]
async fn an_unknown_harness_is_an_error() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    for harness in ["acp-nope", "fake"] {
        let unknown = PreviewRequest {
            harness: harness.into(),
            ..req(&s, "ses_7")
        };
        assert_eq!(
            s.manager.preview(unknown).await,
            Err(format!("acp-client has no agent {harness}"))
        );
    }
}

#[tokio::test]
async fn a_worker_that_is_shutting_down_refuses() {
    let s = boot(json!({}), json!({}), fast_run()).await;
    s.manager.shutdown().await;
    assert_eq!(
        s.manager.preview(req(&s, "ses_7")).await,
        Err("The acp-client worker is shutting down.".into())
    );
}
