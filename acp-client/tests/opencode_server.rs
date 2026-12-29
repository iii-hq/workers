#![cfg(all(feature = "test-fixtures", unix))]
//! The worker, its ordinary ACP probe and the HTTP side of the same fake.
mod support;

use acp_client::{config::RawConfig, manager::Manager, runtime::SESSION_SCOPE};
use serde_json::{Value, json};
use std::time::Duration;
use support::{
    Started, ask_open_echo, boot_with, eventually, fake_agent::as_program, fast_run, options,
};

async fn start(on: bool, version: &str) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("opencode");
    entry["args"] = json!(["acp"]);
    let script = json!({"prints":{"--version":version},"prompts":[{"updates":[
        {"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"by ACP"}}]}]});
    let mut run = fast_run();
    run.idle = Some(Duration::from_millis(300));
    let s = boot_with(
        script,
        entry,
        json!({"opencode_server":on,"protocol_v2":false}),
        run,
        None,
    )
    .await;
    (dir, s)
}

fn message(text: &str) -> Value {
    json!({"role":"user","content":[{"type":"text","text":text}],"timestamp":0})
}

fn calls(s: &Started, path: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|r| r["method"] == path)
        .map(|r| r["params"].clone())
        .collect()
}

/// Prevents switching a version 1 or an opted-out chat to HTTP.
#[tokio::test]
async fn only_version_two_with_the_setting_runs_a_server() {
    for (on, version) in [(false, "2.6.7"), (true, "1.19.6"), (true, "unknown")] {
        let (_dir, s) = start(on, version).await;
        s.turn("s", "t", json!({})).await.unwrap();
        assert_eq!(s.completed("s", "t").await["status"], "completed");
        assert_eq!(calls(&s, "session/prompt").len(), 1);
        assert!(calls(&s, "/api/info").is_empty());
        s.manager.shutdown().await;
    }
}

/// A switch to Full no longer needs rules, but an empty version string
/// shouldn't lose steering when the executable still speaks OpenCode 2.
#[tokio::test]
async fn an_empty_version_can_be_confirmed_by_the_v2_agent_list() {
    let (_dir, mut entry) = as_program("opencode");
    entry["args"] = json!(["acp"]);
    let script = json!({"prints":{"--version":"","debug agents --standalone":
        r#"[{"id":"build","permissions":[]}]"#}});
    let s = boot_with(
        script,
        entry,
        json!({"opencode_server":true}),
        fast_run(),
        None,
    )
    .await;
    s.turn("s", "t", json!({})).await.unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "completed");
    assert_eq!(calls(&s, "/api/session/ses_chat/prompt").len(), 1);
    s.manager.shutdown().await;
}

/// A launcher can report version 2 but serve a web page at /api/info.
/// The ACP fallback is safe only before the server took a prompt.
#[tokio::test]
async fn a_web_page_is_not_a_server_handshake() {
    let (_dir, mut entry) = as_program("opencode");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({"FAKE_OLD_SERVER":"1"});
    let script = json!({"prints":{"--version":"2.6.7"},"prompts":[{}]});
    let s = boot_with(
        script,
        entry,
        json!({"opencode_server":true}),
        fast_run(),
        None,
    )
    .await;
    s.turn("s", "t", json!({})).await.unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "completed");
    assert_eq!(calls(&s, "/api/info").len(), 1);
    assert_eq!(calls(&s, "session/prompt").len(), 1);
    s.manager.shutdown().await;
}

/// Prevents a late end swallowing the new turn, and a snapshot repeating
/// streamed text. A fresh process and a fresh manager both keep the session.
#[tokio::test]
async fn streams_a_turn_and_resumes_the_same_session_twice() {
    let (_dir, mut s) = start(true, "2.6.7").await;
    s.turn(
        "s",
        "t",
        json!({"model":"told/m","reasoning_effort":"high"}),
    )
    .await
    .unwrap();
    let report = s.completed("s", "t").await;
    assert_eq!(report["status"], "completed", "{report}");
    let transcript = json!(s.host.transcript("s")).to_string();
    for word in ["Thinking", "Updated", "-old", "+new", "Done"] {
        assert!(transcript.contains(word), "{transcript}");
    }
    assert!(!transcript.contains("DoDone"));
    assert_eq!(report["context"]["used"], 20);
    s.host
        .invoke("acp-fake::harness::sessions", json!({}))
        .await
        .unwrap();
    assert_eq!(
        calls(&s, "initialize").last().unwrap()["protocolVersion"],
        1
    );
    assert_eq!(
        s.manager.describe("fake").await.unwrap()["capabilities"]["steer"],
        true
    );
    // The ACP v2 normalizer emits available_commands_update from the open
    // result. A new session and a resumed one must both list our command.
    assert!(
        s.manager
            .cache("fake")
            .await
            .unwrap()
            .available_commands
            .unwrap()
            .iter()
            .any(|cmd| cmd["name"] == "local")
    );
    assert_eq!(
        calls(&s, "/api/session/ses_chat/model").last().unwrap()["model"]["variant"],
        "high"
    );
    eventually("idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    s.turn("s", "idle", json!({})).await.unwrap();
    assert_eq!(s.completed("s", "idle").await["status"], "completed");
    s.manager.shutdown().await;
    s.manager = Manager::new(s.host.clone(), options(fast_run(), None));
    s.manager
        .apply_config(RawConfig::from_value(&s.config))
        .await;
    s.turn("s", "restart", json!({})).await.unwrap();
    assert_eq!(s.completed("s", "restart").await["status"], "completed");
    assert!(
        s.manager
            .cache("fake")
            .await
            .unwrap()
            .available_commands
            .unwrap()
            .iter()
            .any(|cmd| cmd["name"] == "local")
    );
    assert_eq!(calls(&s, "/api/session").len(), 1);
    assert_eq!(calls(&s, "/api/session/ses_chat").len(), 2);
    s.manager.shutdown().await;
}

/// Prevents an approval or a form being left pending on the server.
#[tokio::test]
async fn answers_go_back_to_the_request_that_opened_the_card() {
    let (_dir, s) = start(true, "2.6.7").await;
    ask_open_echo(&s.host);
    for (turn, words, choice) in [
        ("one", "ask", "Reject"),
        ("two", "ask", "Allow once"),
        ("three", "question", "Blue"),
    ] {
        s.turn("s", turn, json!({"message":message(words)}))
            .await
            .unwrap();
        let number = format!("q_{turn}_1");
        eventually("card", || async {
            s.host.state_value(SESSION_SCOPE, "s").unwrap_or_default()["question_id"] == number
        })
        .await;
        let header = if words == "ask" {
            "Permission"
        } else {
            "Colour"
        };
        let answer = json!({"session_id":"s","turn_id":turn,"question_id":number,
            "answers":[{"header":header,"choice":choice}],"_caller_worker_id":"w"});
        s.host
            .invoke("acp-fake::harness::answer", answer)
            .await
            .unwrap();
        assert_eq!(s.completed("s", turn).await["status"], "completed");
    }
    let replies = calls(&s, "/api/session/ses_chat/permission/per_1/reply");
    assert_eq!(replies[0]["decision"], "reject");
    assert_eq!(replies[1]["decision"], "once");
    assert_eq!(
        calls(&s, "/api/session/ses_chat/form/frm_1/reply")[0]["answer"]["q0"],
        "b"
    );
    s.manager.shutdown().await;
}

/// Prevents a lost stream or a provider limit keeping a turn open forever.
#[tokio::test]
async fn a_broken_stream_and_a_limit_each_fail_the_turn() {
    for (words, why) in [
        ("lose", "lost"),
        ("broken", "unreadable"),
        ("limit", "limit"),
        ("error", "could not complete"),
        ("duplicate", "reused"),
        ("many", "too much"),
    ] {
        let (_dir, s) = start(true, "2.6.7").await;
        ask_open_echo(&s.host);
        s.turn("s", "t", json!({"message":message(words)}))
            .await
            .unwrap();
        let report = s.completed("s", "t").await;
        assert_eq!(report["status"], "failed", "{report}");
        assert!(report["reason"].as_str().unwrap().contains(why), "{report}");
        assert!(!report.to_string().contains("provider detail"));
        assert_eq!(calls(&s, "/api/session/ses_chat/prompt").len(), 1);
        assert!(calls(&s, "session/prompt").is_empty());
        s.manager.shutdown().await;
    }
}

/// A prompt in the inbox can still be unread at Stop. The next message
/// must not unexpectedly run it, and the chat must say which one it was.
#[tokio::test]
async fn stop_withdraws_a_queued_followup_and_names_it() {
    let (_dir, s) = start(true, "2.6.7").await;
    s.turn("s", "t", json!({"message":message("wait")}))
        .await
        .unwrap();
    eventually("partial reply", || async {
        json!(s.host.transcript("s"))
            .to_string()
            .contains("Waiting")
    })
    .await;
    let payload = json!({"session_id":"s","turn_id":"t","_caller_worker_id":"w"});
    let mut steer = payload.clone();
    steer["message"] = message("queued");
    steer["user_entry_id"] = json!("next");
    assert_eq!(
        s.host
            .invoke("acp-fake::harness::steer", steer)
            .await
            .unwrap()["accepted"],
        true
    );
    eventually("second post", || async {
        calls(&s, "/api/session/ses_chat/prompt").len() == 2
    })
    .await;
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "cancelled");
    assert_eq!(calls(&s, "/api/session/ses_chat/inbox/msg_2").len(), 1);
    let transcript = json!(s.host.transcript("s")).to_string();
    assert!(transcript.contains("follow-up #1"), "{transcript}");
    s.manager.shutdown().await;
}

/// Prevents a steer opening another turn or a stop leaving the server working.
#[tokio::test]
async fn a_second_prompt_joins_the_turn_and_stop_interrupts_it() {
    let (_dir, s) = start(true, "2.6.7").await;
    for (turn, action) in [("one", "steer"), ("two", "cancel")] {
        s.turn("s", turn, json!({"message":message("wait")}))
            .await
            .unwrap();
        eventually("partial reply", || async {
            json!(s.host.transcript("s"))
                .to_string()
                .matches("Waiting")
                .count()
                == if turn == "one" { 1 } else { 2 }
        })
        .await;
        let mut payload = json!({"session_id":"s","turn_id":turn,"_caller_worker_id":"w"});
        if action == "steer" {
            payload["user_entry_id"] = json!("next");
            payload["message"] = message("continue");
        }
        let reply = s
            .host
            .invoke(&format!("acp-fake::harness::{action}"), payload)
            .await
            .unwrap();
        let status = if action == "steer" {
            assert_eq!(reply["accepted"], true);
            "completed"
        } else {
            "cancelled"
        };
        assert_eq!(s.completed("s", turn).await["status"], status);
    }
    assert_eq!(
        calls(&s, "/api/session/ses_chat/prompt")[1]["delivery"],
        "steer"
    );
    assert_eq!(calls(&s, "/api/session/ses_chat/interrupt").len(), 1);
    s.manager.shutdown().await;
}

/// Prevents a child's idle from ending its parent and other sessions from
/// writing into this chat.
#[tokio::test]
async fn the_childs_task_and_reply_stay_with_its_card() {
    let (_dir, s) = start(true, "2.6.7").await;
    support::sessions_echo(&s.host);
    support::messages_echo(&s.host);
    s.turn("s", "t", json!({"message":message("child")}))
        .await
        .unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "completed");
    let child = acp_client::subagents::child_session_id("s", "ses_child");
    let work = json!(s.host.transcript(&child)).to_string();
    assert!(
        work.contains("Look around") && work.contains("Found it"),
        "{work}"
    );
    let root = json!(s.host.transcript("s")).to_string();
    assert!(
        root.contains("agent::subagent") && root.contains("Parent"),
        "{root}"
    );
    assert!(!root.contains("Out of scope"));
    s.manager.shutdown().await;
}

/// Prevents a local slash command without execution events from hanging.
#[tokio::test]
async fn a_command_that_never_calls_the_model_can_end() {
    let (_dir, s) = start(true, "2.6.7").await;
    s.turn("s", "t", json!({"message":message("/local here")}))
        .await
        .unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "completed");
    assert_eq!(
        calls(&s, "/api/session/ses_chat/command"),
        [json!({"name":"local","text":"here"})]
    );
    s.manager.shutdown().await;
}

/// Activity after the first end still belongs in the chat. A second end
/// from the background execution must not consume the next message.
#[tokio::test]
async fn a_new_message_can_join_an_execution_that_started_between_turns() {
    let (_dir, s) = start(true, "2.6.7").await;
    s.turn("s", "first", json!({"message":message("background")}))
        .await
        .unwrap();
    assert_eq!(s.completed("s", "first").await["status"], "completed");
    let path = "/api/session/ses_chat/permission/per_bg/reply";
    eventually("a reply between turns", || async {
        !calls(&s, path).is_empty()
            && json!(s.host.transcript("s"))
                .to_string()
                .contains("Background result")
    })
    .await;
    assert_eq!(calls(&s, path)[0]["decision"], "reject");
    s.turn("s", "next", json!({"message":message("join")}))
        .await
        .unwrap();
    assert_eq!(s.completed("s", "next").await["status"], "completed");
    assert!(json!(s.host.transcript("s")).to_string().contains("Done"));
    s.manager.shutdown().await;
}
