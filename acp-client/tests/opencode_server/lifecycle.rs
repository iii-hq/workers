//! Multiple executions in one session, including a child or a follow-up.
use super::*;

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
    assert_eq!(
        calls(&s, "/api/session/ses_chat/prompt")[1]["metadata"]["iiiFollowup"],
        true
    );
    assert!(json!(s.host.transcript("s")).to_string().contains("Done"));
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

/// Prevents a sub-agent's commands from getting the environment of the server.
#[tokio::test]
async fn a_sub_agents_commands_get_the_environment_of_the_chats() {
    let (_dir, s) = start(true, "2.6.7").await;
    support::sessions_echo(&s.host);
    support::messages_echo(&s.host);
    // One that takes the caller's conversation, so that there is one to tell.
    let takes = json!({"functions": [{"function_id": "board::ticket::move", "namespace": "default",
        "metadata": {"caller_session_field": "session_id"}}]});
    s.host.answer("engine::functions::list", takes);
    let given = |session: &str| calls(&s, &format!("/api/session/{session}/environment"));
    for (turn, times) in [("t1", 1), ("t2", 3)] {
        s.turn("s", turn, json!({"message":message("child")}))
            .await
            .unwrap();
        assert_eq!(s.completed("s", turn).await["status"], "completed");
        // Once it is created, and for a new server once more as it is found.
        let child = given("ses_child");
        assert_eq!(child.len(), times);
        for told in &child {
            assert_eq!(told, given("ses_chat").last().unwrap());
            assert!(told["names"].as_array().unwrap().contains(&json!("PATH")));
            assert!(told["whose"].is_string());
        }
        eventually("the server's idle stop", || async {
            s.manager.list().await.agents[0].live_sessions == 0
        })
        .await;
    }
    s.manager.shutdown().await;
}

/// Prevents a sub-agent from going on with the environment of the server.
#[tokio::test]
async fn a_sub_agent_without_its_environment_ends_the_turn() {
    let (_dir, s) = start(true, "2.6.7").await;
    std::fs::write(s.folder.path().join("no-environment"), "").unwrap();
    support::sessions_echo(&s.host);
    support::messages_echo(&s.host);
    s.turn("s", "t", json!({"message":message("child")}))
        .await
        .unwrap();
    let report = s.completed("s", "t").await;
    assert_eq!(report["status"], "failed");
    assert!(
        report["reason"]
            .to_string()
            .contains("did not take the environment"),
        "{report}"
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

/// The ACP probe speaks v1 even when this chat will steer over the bridge.
#[tokio::test]
async fn steering_is_offered_before_a_turn_and_after_another_probe() {
    for (enabled, version, expected) in [
        (true, "2.6.7", true),
        (false, "2.6.7", false),
        (true, "1.19.6", false),
    ] {
        let (_dir, s) = start(enabled, version).await;
        assert_eq!(
            s.manager.describe("fake").await.unwrap()["capabilities"]["steer"],
            expected
        );
        s.turn("s", "first", json!({})).await.unwrap();
        assert_eq!(s.completed("s", "first").await["status"], "completed");
        // The probe goes over ACP. It must not say so of the chats.
        assert_eq!(s.manager.cache("fake").await.unwrap().direct, expected);
        s.manager.probe("fake").await.unwrap();
        assert_eq!(s.manager.cache("fake").await.unwrap().direct, expected);
        assert_eq!(
            s.manager.describe("fake").await.unwrap()["capabilities"]["steer"],
            expected
        );
        s.manager.shutdown().await;
    }
}

/// A child's second execution need not have another session.created.
#[tokio::test]
async fn a_returning_child_can_ask_and_answer() {
    for words in ["again", "resumed-child"] {
        child_asks(words).await;
    }
}

async fn child_asks(words: &str) {
    let (_dir, s) = start(true, "2.6.7").await;
    support::sessions_echo(&s.host);
    support::messages_echo(&s.host);
    ask_open_echo(&s.host);
    if words == "resumed-child" {
        s.turn("s", "before", json!({"message":message("child")}))
            .await
            .unwrap();
        assert_eq!(s.completed("s", "before").await["status"], "completed");
        eventually("idle stop", || async {
            s.manager.list().await.agents[0].live_sessions == 0
        })
        .await;
    }
    s.turn("s", "t", json!({"message":message(words)}))
        .await
        .unwrap();
    let card = || {
        s.host
            .calls()
            .into_iter()
            .find(|(id, _)| id == "harness::ask::open")
    };
    eventually("the returning child's card", || async { card().is_some() }).await;
    let (_, card) = card().unwrap();
    let answer = json!({"session_id":"s","turn_id":"t","question_id":card["question_id"],
        "answers":[{"header":"Permission","choice":"Reject"}],"_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::answer", answer)
        .await
        .unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "completed");
    assert_eq!(
        calls(&s, "/api/session/ses_child/permission/per_again/reply")[0]["decision"],
        "reject"
    );
    if words == "resumed-child" {
        assert_eq!(
            calls(&s, "/api/session/ses_other/permission/foreign/reply")[0]["decision"],
            "reject"
        );
        assert!(
            json!(s.host.transcript("s"))
                .to_string()
                .contains("unknown session")
        );
    }
    let child = acp_client::subagents::child_session_id("s", "ses_child");
    assert!(
        json!(s.host.transcript(&child))
            .to_string()
            .contains("Second reply")
    );
    s.manager.shutdown().await;
}

/// A child's negative reply must not skip the parent or leave the same
/// process in use on the next turn.
#[tokio::test]
async fn an_unconfirmed_stop_retires_the_server() {
    for failure in ["no", "http-error", "still-active"] {
        stop_both(failure).await;
    }
}

async fn stop_both(failure: &str) {
    let (_dir, s) = start(true, "2.6.7").await;
    std::fs::write(s.folder.path().join(failure), "").unwrap();
    support::sessions_echo(&s.host);
    support::messages_echo(&s.host);
    s.turn("s", "stop", json!({"message":message("stop-both")}))
        .await
        .unwrap();
    eventually("both working", || async {
        json!(s.host.transcript("s"))
            .to_string()
            .contains("Both working")
    })
    .await;
    let cancel = json!({"session_id":"s","turn_id":"stop","_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(s.completed("s", "stop").await["status"], "cancelled");
    for session in ["ses_child", "ses_chat"] {
        assert_eq!(
            calls(&s, &format!("/api/session/{session}/interrupt")).len(),
            1
        );
    }
    s.turn("s", "after", json!({})).await.unwrap();
    assert_eq!(s.completed("s", "after").await["status"], "completed");
    assert_eq!(calls(&s, "/api/info").len(), 2);
    s.manager.shutdown().await;
}

/// A temporary error preserves the session. Only the session's own missing
/// response starts a new one. Resume leaves other clients' messages alone.
#[tokio::test]
async fn resuming_waits_out_a_busy_server_and_removes_only_our_followups() {
    let (_dir, s) = start(true, "2.6.7").await;
    for (turn, status) in [
        ("first", "completed"),
        ("busy", "failed"),
        ("retry", "completed"),
        ("gone", "completed"),
    ] {
        let marker = s.folder.path().join(turn);
        std::fs::write(&marker, "").unwrap();
        s.turn("s", turn, json!({})).await.unwrap();
        let report = s.completed("s", turn).await;
        assert_eq!(report["status"], status, "{report}");
        assert_eq!(
            calls(&s, "/api/session").len(),
            if turn == "gone" { 2 } else { 1 }
        );
        std::fs::remove_file(marker).unwrap();
        eventually("idle stop", || async {
            s.manager.list().await.agents[0].live_sessions == 0
        })
        .await;
    }
    assert_eq!(calls(&s, "/api/session/ses_chat/inbox/mine").len(), 1);
    assert!(calls(&s, "/api/session/ses_chat/inbox/theirs").is_empty());
    s.manager.shutdown().await;
}

/// A successful execution can finish before the next inbox item settles.
/// An explicit withdrawal settles it without waiting for a new execution.
#[tokio::test]
async fn an_early_success_waits_for_the_followup_to_be_withdrawn() {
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
    let steer = json!({"session_id":"s","turn_id":"t","_caller_worker_id":"w","user_entry_id":"next","message":message("withdraw")});
    assert_eq!(
        s.host
            .invoke("acp-fake::harness::steer", steer)
            .await
            .unwrap()["accepted"],
        true
    );
    eventually("output before the withdrawal", || async {
        s.host
            .transcript("s")
            .iter()
            .any(|e| e.to_string().contains("Before withdrawal"))
    })
    .await;
    let rows = s.host.transcript("s");
    let tail = rows
        .iter()
        .find(|e| e.to_string().contains("Before withdrawal"))
        .unwrap();
    assert!(tail["id"].as_str().unwrap().starts_with("e_t_"));
    assert!(!tail["id"].as_str().unwrap().contains("_after"));
    assert!(!s.host.reports("s").iter().any(|r| r["kind"] == "completed"));
    std::fs::write(s.folder.path().join("withdraw-now"), "").unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "completed");
    assert!(
        json!(s.host.transcript("s"))
            .to_string()
            .contains("follow-up #1")
    );
    s.manager.shutdown().await;
}

/// A prompt joining an earlier execution can still be waiting for delivery
/// when Stop arrives, even if it was the first message from this turn.
#[tokio::test]
async fn stop_also_removes_the_first_unread_message() {
    let (_dir, s) = start(true, "2.6.7").await;
    s.turn("s", "t", json!({"message":message("queued")}))
        .await
        .unwrap();
    eventually("inbox admission", || async {
        !calls(&s, "/api/session/ses_chat/prompt").is_empty()
    })
    .await;
    let cancel = json!({"session_id":"s","turn_id":"t","_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(s.completed("s", "t").await["status"], "cancelled");
    assert_eq!(calls(&s, "/api/session/ses_chat/inbox/msg_1").len(), 1);
    s.manager.shutdown().await;
}
