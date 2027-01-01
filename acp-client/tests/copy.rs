#![cfg(feature = "test-fixtures")]
//! The first turn of a chat that is a whole copy of another one: an agent that can
//! copies its own session, and any other gets the earlier messages as text.

mod support;

use acp_client::runtime::SESSION_SCOPE;
use serde_json::{Value, json};
use support::{Started, boot, eventually, fast_run};

const RENDER: &str = "harness::handoff::render";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

/// An agent that copies its sessions, with `more` in its script.
fn copies(more: Value) -> Value {
    let mut script = json!({"fork": true, "prompts": [{"updates": [msg("ok")]}]});
    for (key, value) in more.as_object().unwrap() {
        script[key] = value.clone();
    }
    script
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    let frames = s.log().into_iter().filter(|f| f["method"] == method);
    frames.map(|f| f["params"].clone()).collect()
}

fn row(s: &Started, session: &str) -> Value {
    s.host
        .state_value(SESSION_SCOPE, session)
        .unwrap_or_default()
}

/// A turn of `session`, over and out of its row.
async fn run(s: &Started, session: &str, turn: &str) -> Value {
    s.turn(session, turn, json!({})).await.unwrap();
    let report = s.completed(session, turn).await;
    eventually("the turn left the row", || async {
        row(s, session)["turn_id"].is_null()
    })
    .await;
    report
}

/// The chat `s1` with one turn, and `s2`, its copy.
async fn copied(script: Value, last_turn_id: Option<&str>) -> Started {
    let s = boot(script, json!({}), fast_run()).await;
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    s.host
        .answer("session::get", json!({"meta": {"forked_from": "s1"}}));
    s.host.answer("session::messages", json!({"messages": []}));
    run(&s, "s1", "t1").await;
    let mut request = json!({"session_id": "s2", "from_session_id": "s1", "entry_id": "e_1"});
    if let Some(turn_id) = last_turn_id {
        request["last_turn_id"] = json!(turn_id);
    }
    let forked = s.host.invoke("acp-fake::harness::fork", request).await;
    assert_eq!(forked.unwrap(), json!({"status": "forked"}));
    s
}

/// What the last prompt said.
fn last_prompt(s: &Started) -> String {
    logged(s, "session/prompt").last().unwrap()["prompt"].to_string()
}

// Prevents: a copy whose agent knows only the text of the chat, where it could have
// had its own session with everything it read; and that session's old messages
// written into the copy once more.
#[tokio::test]
async fn an_agent_that_can_copies_its_own_session() {
    for protocol in [1, 2] {
        let old = json!({"session/fork": [msg("OLD WORDS")]});
        // A question while it copies is none of the person's.
        let asks = json!({"session/fork": {"toolCall": {"toolCallId": "p1"}, "options": []}});
        let script = copies(json!({"protocol": protocol, "before": old, "ask_before": asks}));
        let s = copied(script, Some("t1")).await;
        assert_eq!(run(&s, "s2", "t2").await["status"], "completed");
        let asked = logged(&s, "session/fork");
        assert_eq!(asked.len(), 1, "v{protocol}");
        assert_eq!(asked[0]["sessionId"], "fake-1");
        assert_eq!(asked[0]["cwd"], json!(s.folder.path()));
        assert_eq!(logged(&s, "session/new").len(), 1, "only the original's");
        let prompt = logged(&s, "session/prompt").pop().unwrap();
        assert_eq!(prompt["sessionId"], "fake-1-copy");
        assert!(!last_prompt(&s).contains("EARLIER"));
        let transcript = json!(s.host.transcript("s2")).to_string();
        assert!(!transcript.contains("OLD WORDS"), "{transcript}");
        assert!(!transcript.contains("no_resume"), "{transcript}");
        let copy = row(&s, "s2");
        assert_eq!(copy["acp_session_id"], "fake-1-copy");
        assert!(copy.get("copy_of").is_none(), "{copy}");
        assert_eq!(row(&s, "s1")["acp_session_id"], "fake-1");
    }
}

// Prevents: a copy whose agent knows what was said in the original after it was made.
#[tokio::test]
async fn a_session_that_holds_more_or_less_than_the_copy_is_not_copied() {
    let can_not = json!({"prompts": [{"updates": [msg("ok")]}]});
    for (case, script, last_turn_id) in [
        ("the agent can't", can_not, Some("t1")),
        ("the copy ends earlier", copies(json!({})), None),
        ("another turn was the last", copies(json!({})), Some("t0")),
        ("the original went on", copies(json!({})), Some("t1")),
        ("its sub-agent did", copies(json!({})), Some("t1")),
    ] {
        let s = copied(script, last_turn_id).await;
        if case == "the original went on" {
            run(&s, "s1", "t1b").await;
        }
        if case == "its sub-agent did" {
            let more = json!({"messages": [{"entry_id": "e_2"}]});
            s.host.answer("session::messages", more);
        }
        assert_eq!(run(&s, "s2", "t2").await["status"], "completed", "{case}");
        assert!(logged(&s, "session/fork").is_empty(), "{case}");
        assert!(last_prompt(&s).contains("EARLIER"), "{case}");
        let transcript = json!(s.host.transcript("s2")).to_string();
        assert!(!transcript.contains("no_resume"), "{case}: {transcript}");
    }
}

// Prevents: a copy that can't be used, or doesn't say that its agent only got text.
#[tokio::test]
async fn a_session_that_can_not_be_copied_comes_as_text_and_the_chat_says_so() {
    let line = "Fake could not copy its session, so a new one gets the earlier messages as text.";
    for answer in [
        json!({"error": {"code": -32603, "message": "no such session"}}),
        // The original's own session: the copy would write into it.
        json!({"result": {"sessionId": "fake-1"}}),
        json!({"result": {"sessionId": ""}}),
    ] {
        let script = copies(json!({"answers": {"session/fork": answer}}));
        let s = copied(script, Some("t1")).await;
        assert_eq!(run(&s, "s2", "t2").await["status"], "completed");
        assert_eq!(logged(&s, "session/new").len(), 2, "{answer}");
        assert!(last_prompt(&s).contains("EARLIER"));
        let transcript = json!(s.host.transcript("s2")).to_string();
        assert!(transcript.contains(line), "{transcript}");
    }

    // One that exits over it fails that turn, and only that one.
    let script = copies(json!({"answers": {"session/fork": {"exit": 3}}}));
    let s = copied(script, Some("t1")).await;
    assert_eq!(run(&s, "s2", "t2").await["status"], "failed");
    assert_eq!(run(&s, "s2", "t3").await["status"], "completed");
    assert!(last_prompt(&s).contains("EARLIER"));

    // The code of a sign-in is also a server's first error of its own: the new
    // session tells which it was.
    let sign_in = json!({"error": {"code": -32000, "message": "Authentication required"}});
    let script = copies(json!({"answers": {"session/fork": sign_in}}));
    let s = copied(script, Some("t1")).await;
    assert_eq!(run(&s, "s2", "t2").await["status"], "completed");
    assert!(last_prompt(&s).contains("EARLIER"));
    let both = json!({"answers": {"session/fork": sign_in, "session/new": sign_in}});
    let s = copied(copies(json!({})), Some("t1")).await;
    s.agent.rewrite(copies(both));
    assert_eq!(run(&s, "s2", "t2").await["status"], "failed");
    s.agent.rewrite(copies(json!({})));
    assert_eq!(run(&s, "s2", "t3").await["status"], "completed");
    assert!(last_prompt(&s).contains("EARLIER"));
}

// Prevents: a copy whose agent never hears of its first message, because that turn was
// stopped before the agent got it: the original's session doesn't know it either.
#[tokio::test]
async fn after_a_stop_while_the_agent_copies_the_messages_come_as_text() {
    let script = copies(json!({"answers": {"session/fork": {"hang": true}}}));
    let s = copied(script, Some("t1")).await;
    s.turn("s2", "t2", json!({})).await.unwrap();
    eventually("the agent is asked", || async {
        !logged(&s, "session/fork").is_empty()
    })
    .await;
    let stop = json!({"session_id": "s2", "turn_id": "t2", "_caller_worker_id": "w"});
    let stopped = s.host.invoke("acp-fake::harness::cancel", stop).await;
    stopped.unwrap();
    s.completed("s2", "t2").await;
    s.agent.rewrite(copies(json!({})));
    eventually("the turn left the row", || async {
        row(&s, "s2")["turn_id"].is_null()
    })
    .await;
    assert_eq!(run(&s, "s2", "t3").await["status"], "completed");
    assert_eq!(logged(&s, "session/fork").len(), 1);
    assert!(last_prompt(&s).contains("EARLIER"));
}
