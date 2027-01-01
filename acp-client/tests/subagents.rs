#![cfg(feature = "test-fixtures")]
//! The agent's own sub-agents (ACP's sub-agents capability), what it says
//! with no prompt open, and the content of a tool call while it runs: each
//! child is a read-only iii session nested under the conversation with its
//! own transcript, the conversation gets one `agent::subagent` card per
//! child, traffic after the prompt's answer is written without a turn, and
//! the process is not stopped for being idle while a child works.

mod support;

use std::time::Duration;

use std::sync::atomic::{AtomicBool, Ordering};

use acp_client::config::RawConfig;
use acp_client::runtime::RunTimings;
use acp_client::subagents::{LOST, Subagents, child_session_id};
use acp_client::transcript::{Mapper, Write};
use serde_json::{Value, json};
#[cfg(unix)]
use support::fake_agent::as_program;
use support::{
    FakeHost, HANG, SLOW, Started, ask_open_echo, boot, boot_with, eventually, fast_run,
    messages_echo, sessions_echo,
};

/// The conversation's ACP session.
const CONV: &str = "fake-1";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

/// `update`, sent on `session`.
fn on(session: &str, mut update: Value) -> Value {
    update["session"] = json!(session);
    update
}

fn announce(child: &str, title: &str) -> Value {
    json!({"sessionUpdate": "subagent_update", "sessionId": child, "title": title,
           "description": "Explore the code", "capabilities": {"cancel": {}},
           "state": {"state": "running"}})
}

fn state(child: &str, state: Value) -> Value {
    json!({"sessionUpdate": "subagent_update", "sessionId": child, "state": state})
}

fn finished() -> Value {
    json!({"state": "idle", "stopReason": "end_turn"})
}

/// The task `child` was given, on its own session.
fn task(child: &str, text: &str) -> Value {
    on(
        child,
        json!({"sessionUpdate": "session_message", "messageId": format!("{child}-task"),
               "senderSessionId": CONV, "recipientSessionId": child,
               "content": [{"type": "text", "text": text}]}),
    )
}

/// `child`'s reply to the conversation, on the conversation's session.
fn reply(child: &str, text: &str) -> Value {
    reply_to(CONV, child, text)
}

/// `child`'s reply to its parent `parent`, sent on `parent`'s session.
fn reply_to(parent: &str, child: &str, text: &str) -> Value {
    let reply = json!({"sessionUpdate": "session_message", "messageId": format!("{child}:reply:{text}"),
                       "senderSessionId": child, "recipientSessionId": parent,
                       "content": [{"type": "text", "text": text}]});
    match parent {
        CONV => reply,
        _ => on(parent, reply),
    }
}

fn idle(ms: u64) -> RunTimings {
    RunTimings {
        idle: Some(Duration::from_millis(ms)),
        ..fast_run()
    }
}

async fn start(script: Value, run: RunTimings) -> Started {
    let s = boot(script, json!({}), run).await;
    sessions_echo(&s.host);
    s
}

fn child(acp: &str) -> String {
    child_session_id("s1", acp)
}

fn calls_to(s: &Started, function_id: &str) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, _)| id == function_id)
        .map(|(_, payload)| payload)
        .collect()
}

/// The statuses written for `session`, with their reasons.
fn statuses(s: &Started, session: &str) -> Vec<(String, Option<String>)> {
    calls_to(s, "session::set-status")
        .into_iter()
        .filter(|p| p["session_id"] == session)
        .map(|p| {
            let reason = p["reason"].as_str().map(str::to_string);
            (p["status"].as_str().unwrap().to_string(), reason)
        })
        .collect()
}

fn done() -> (String, Option<String>) {
    ("done".into(), None)
}

fn working() -> (String, Option<String>) {
    ("working".into(), None)
}

/// The `agent::subagent` calls in `session`'s transcript.
fn cards(s: &Started, session: &str) -> Vec<Value> {
    let entries = s.host.transcript(session);
    let blocks = entries
        .iter()
        .filter_map(|e| e["message"]["content"].as_array())
        .flatten();
    blocks
        .filter(|b| b["function_id"] == "agent::subagent")
        .cloned()
        .collect()
}

/// The result entry of the call `id` in `session`.
fn result(s: &Started, session: &str, id: &str) -> Option<Value> {
    let entries = s.host.transcript(session);
    let found = entries.into_iter().find(|e| {
        e["message"]["role"] == "function_result" && e["message"]["function_call_id"] == id
    });
    found.map(|e| e["message"].clone())
}

fn result_text(s: &Started, session: &str, id: &str) -> Option<String> {
    let message = result(s, session, id)?;
    message["content"][0]["text"].as_str().map(str::to_string)
}

/// Every text block of `session`'s assistant messages, in order.
fn said(s: &Started, session: &str) -> String {
    let entries = s.host.transcript(session);
    let assistant = entries
        .iter()
        .filter(|e| e["message"]["role"] == "assistant");
    let blocks = assistant
        .filter_map(|e| e["message"]["content"].as_array())
        .flatten();
    blocks.filter_map(|b| b["text"].as_str()).collect()
}

fn card_id(acp: &str) -> String {
    format!("subagent_{}", child(acp))
}

async fn ended(s: &Started, session: &str) {
    eventually("the child ended", || async {
        statuses(s, session)
            .last()
            .is_some_and(|(status, _)| status != "working")
    })
    .await;
}

#[tokio::test]
async fn initialize_declares_subagents() {
    let s = start(json!({}), fast_run()).await;
    let first = s.agent.log().into_iter().next().unwrap();
    assert_eq!(first["method"], "initialize");
    assert_eq!(
        first["params"]["clientCapabilities"]["subagents"],
        json!({})
    );
}

#[tokio::test]
async fn a_child_is_a_nested_read_only_session_with_its_own_transcript_and_a_card() {
    let read = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Read a.rs",
                      "kind": "read", "status": "pending"});
    let read_done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
                           "content": [{"type": "content", "content": {"type": "text", "text": "fn a() {}"}}]});
    let script = json!({"prompts": [{"updates": [
        msg("Delegating."),
        announce("child-1", "Explore"),
        task("child-1", "Find the bug"),
        on("child-1", msg("Looking.")),
        on("child-1", read),
        on("child-1", read_done),
        on("child-1", msg("Found it.")),
        reply("child-1", "The bug is in a.rs"),
        state("child-1", finished()),
        msg("Done."),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let id = child("child-1");
    ended(&s, &id).await;

    let ensured = calls_to(&s, "session::ensure");
    assert_eq!(ensured.len(), 1, "{ensured:?}");
    assert_eq!(
        ensured[0],
        json!({"session_id": id, "title": "Explore", "description": "Explore the code",
               "metadata": {"agent": "acp-fake", "parent_session_id": "s1", "parent_turn_id": "t1",
                            "depth": 1, "spawned_by": "agent",
                            "subagent_display": {"name": "Explore", "icon": "agent"},
                            "read_only": true}})
    );
    assert_eq!(statuses(&s, &id), [working(), done()]);

    let entries = s.host.transcript(&id);
    assert_eq!(entries[0]["message"]["role"], "user");
    assert_eq!(
        entries[0]["message"]["content"],
        json!([{"type": "text", "text": "Find the bug"}])
    );
    assert_eq!(said(&s, &id), "Looking.Found it.The bug is in a.rs");
    assert_eq!(result_text(&s, &id, "c1").as_deref(), Some("fn a() {}"));
    let models: Vec<&Value> = entries
        .iter()
        .filter(|e| e["message"]["role"] == "assistant")
        .map(|e| &e["message"]["agent"])
        .collect();
    assert!(models.iter().all(|a| **a == "acp-fake"), "{models:?}");

    assert_eq!(said(&s, "s1"), "Delegating.Done.");
    assert!(result(&s, "s1", "c1").is_none());
    let cards = cards(&s, "s1");
    assert_eq!(
        cards,
        [
            json!({"type": "function_call", "id": card_id("child-1"), "function_id": "agent::subagent",
                "arguments": {"title": "Explore", "description": "Explore the code", "session_id": id}})
        ]
    );
    let card = result(&s, "s1", &card_id("child-1")).unwrap();
    assert_eq!(
        card["content"],
        json!([{"type": "text", "text": "The bug is in a.rs"}])
    );
    assert_eq!(card["is_error"], false);
    let reports: Vec<Value> = calls_to(&s, "harness::turn::report");
    assert!(
        reports
            .iter()
            .all(|r| r["session_id"] == "s1" && r["turn_id"] == "t1"),
        "{reports:?}"
    );
}

#[tokio::test]
async fn a_childs_notice_is_in_its_transcript() {
    let notice =
        json!({"sessionUpdate": "notice", "severity": "warning", "title": "Codex warning"});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        task("child-1", "Find the bug"),
        on("child-1", notice),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let id = child("child-1");
    ended(&s, &id).await;
    let entries = s.host.transcript(&id);
    let notices: Vec<&Value> = entries
        .iter()
        .filter(|e| e["custom"]["custom_type"] == "notice")
        .map(|e| &e["custom"]["data"])
        .collect();
    assert_eq!(
        notices,
        [&json!({"reason": "agent_notice", "message": "Codex warning", "tone": "warn"})],
        "{entries:?}"
    );
}

#[tokio::test]
async fn a_childs_compaction_is_in_its_transcript() {
    let compacted =
        json!({"sessionUpdate": "compaction_update", "compactionId": "c1", "status": "completed"});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        task("child-1", "Find the bug"),
        on("child-1", compacted),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let id = child("child-1");
    ended(&s, &id).await;
    let entries = s.host.transcript(&id);
    let notices: Vec<&Value> = entries
        .iter()
        .filter(|e| e["custom"]["custom_type"] == "notice")
        .map(|e| &e["custom"]["data"])
        .collect();
    assert_eq!(
        notices,
        [
            &json!({"reason": "compaction", "message": "The agent compacted the conversation.", "tone": "info"})
        ],
        "{entries:?}"
    );
}

/// The child ends with `end`; returns its statuses and its card's result.
async fn ends_with(end: Value) -> (Vec<(String, Option<String>)>, Value, String) {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        on("child-1", msg("Trying.")),
        state("child-1", end),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    let card = result(&s, "s1", &card_id("child-1")).unwrap();
    (statuses(&s, &id), card, said(&s, &id))
}

/// What OpenCode 1.19 sends for one call of its `task` tool, up to its end.
fn launch(id: &str) -> [Value; 3] {
    let known = json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "in_progress",
        "kind": "think", "title": "List the folder", "locations": [],
        "rawInput": {"description": "List the folder", "prompt": "List every file.", "subagent_type": "explore"}});
    [
        json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "task", "kind": "think",
               "status": "pending", "locations": [], "rawInput": {}}),
        known.clone(),
        known,
    ]
}

/// An agent without the capability: its call is the sub-agent.
#[tokio::test]
async fn a_task_call_is_a_child_named_by_its_description() {
    let [first, known, again] = launch("c1");
    let output = "<task id=\"ses_1\" state=\"completed\">\n<task_result>\nTwo files.\n</task_result>\n</task>";
    let ended_call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "title": "List the folder", "content": [{"type": "content", "content": {"type": "text", "text": output}}],
        "rawOutput": {"output": output}});
    let script = json!({"prompts": [
        {"updates": [msg("Delegating."), first, known, again, ended_call, msg("Done.")]}
    ]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let id = child("call:t1:c1");
    ended(&s, &id).await;

    let ensured = calls_to(&s, "session::ensure");
    assert_eq!(ensured.len(), 1, "{ensured:?}");
    assert_eq!(ensured[0]["session_id"], id);
    assert_eq!(ensured[0]["title"], "List the folder");
    let metadata = &ensured[0]["metadata"];
    assert_eq!(metadata["parent_session_id"], "s1");
    assert_eq!(metadata["subagent_display"]["name"], "List the folder");
    assert_eq!(statuses(&s, &id), [working(), done()]);
    let entries = s.host.transcript(&id);
    assert_eq!(entries[0]["message"]["role"], "user");
    assert_eq!(
        entries[0]["message"]["content"],
        json!([{"type": "text", "text": "List every file."}])
    );
    assert_eq!(said(&s, &id), "Two files.");

    // One card in the conversation, and not the call as well.
    assert_eq!(said(&s, "s1"), "Delegating.Done.");
    let arguments = json!({"title": "List the folder", "description": "explore", "session_id": id});
    let cards = cards(&s, "s1");
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["arguments"], arguments);
    let card = result_text(&s, "s1", &card_id("call:t1:c1"));
    assert_eq!(card.as_deref(), Some("Two files."));
    assert!(result(&s, "s1", "c1").is_none());
}

/// The later updates of a call tell neither the name nor the task again.
#[tokio::test]
async fn a_task_call_whose_session_could_not_be_made_at_first_keeps_its_name_and_task() {
    let [first, known, again] = launch("c1");
    let said = json!([{"type": "content", "content": {"type": "text", "text": "Two files."}}]);
    let output = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
        "status": "in_progress", "content": said});
    let over =
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
    let script = json!({"prompts": [{"updates": [first, known, again, output, over]}]});
    let s = start(script, fast_run()).await;
    let failed = AtomicBool::new(false);
    s.host.answer_with("session::get", move |payload| {
        match failed.swap(true, Ordering::SeqCst) {
            false => Err("session-manager is restarting".into()),
            true => Ok(json!({"meta": {"session_id": payload["session_id"]}})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("call:t1:c1");
    ended(&s, &id).await;
    let ensured = calls_to(&s, "session::ensure");
    assert_eq!(ensured.len(), 1, "{ensured:?}");
    assert_eq!(ensured[0]["title"], "List the folder");
    let entries = s.host.transcript(&id);
    let roles = entries.iter().map(|e| e["message"]["role"].clone());
    assert_eq!(roles.collect::<Vec<_>>(), ["user", "assistant"]);
    assert_eq!(
        entries[0]["message"]["content"],
        json!([{"type": "text", "text": "List every file."}])
    );
    let cards = cards(&s, "s1");
    let arguments = json!({"title": "List the folder", "description": "explore", "session_id": id});
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["arguments"], arguments);
    let card = result_text(&s, "s1", &card_id("call:t1:c1"));
    assert_eq!(card.as_deref(), Some("Two files."));
}

/// What Antigravity 1.6.1 sends for one `invoke_subagent` call: it ends when
/// the sub-agent starts.
fn invoke(id: &str, role: &str) -> [Value; 2] {
    ["in_progress", "completed"].map(|status| {
        let kind = match status {
            "in_progress" => "tool_call",
            _ => "tool_call_update",
        };
        json!({"sessionUpdate": kind, "toolCallId": id, "name": "invoke_subagent", "status": status,
               "kind": "other", "title": "Run invoke_subagent",
               "rawInput": {"Prompt": "Count the files.", "Role": role, "TypeName": "self"}})
    })
}

/// A sub-agent's own call, on the conversation's session.
fn own_call(status: &str) -> Value {
    let kind = match status {
        "pending" => "tool_call",
        _ => "tool_call_update",
    };
    let mut call = json!({"sessionUpdate": kind, "status": status, "kind": "execute",
        "toolCallId": "2218a73e-49e5-47b4-9d92-fe08d64959f0:call_1", "name": "run_command",
        "title": "ls | wc -l", "rawInput": {"CommandLine": "ls | wc -l"}});
    if status == "completed" {
        call["rawOutput"] = json!({"output": "3", "exit_code": 0});
        call["content"] = json!([{"type": "content", "content": {"type": "text", "text": "3"}}]);
    }
    call
}

#[tokio::test]
async fn an_invoked_sub_agent_works_until_the_turn_ends_with_its_own_calls() {
    let [start_call, started] = invoke("c1", "Count files");
    let updates = [
        start_call,
        started,
        msg("Waiting."),
        own_call("pending"),
        own_call("completed"),
        msg("Three."),
    ];
    let s = start(json!({"prompts": [{"updates": updates}]}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let id = child("call:t1:c1");
    ended(&s, &id).await;

    let ensured = calls_to(&s, "session::ensure");
    assert_eq!(ensured.len(), 1, "{ensured:?}");
    assert_eq!(ensured[0]["title"], "Count files");
    assert_eq!(statuses(&s, &id), [working(), done()]);
    let entries = s.host.transcript(&id);
    assert_eq!(
        entries[0]["message"]["content"],
        json!([{"type": "text", "text": "Count the files."}])
    );
    let own = "2218a73e-49e5-47b4-9d92-fe08d64959f0:call_1";
    assert_eq!(result_text(&s, &id, own).as_deref(), Some("3"));

    assert_eq!(said(&s, "s1"), "Waiting.Three.");
    assert!(result(&s, "s1", own).is_none());
    assert!(result(&s, "s1", "c1").is_none());
    let card = result_text(&s, "s1", &card_id("call:t1:c1"));
    assert_eq!(card.as_deref(), Some("The sub-agent finished."));
}

/// Nothing says which of the two made the call, so it stays in sight in the
/// conversation and in neither's transcript.
#[tokio::test]
async fn a_call_of_one_of_two_invoked_sub_agents_stays_in_the_conversation() {
    let mut updates = Vec::from(invoke("c1", "One"));
    updates.extend(invoke("c2", "Two"));
    updates.extend([own_call("pending"), own_call("completed")]);
    let s = start(json!({"prompts": [{"updates": updates}]}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let own = "2218a73e-49e5-47b4-9d92-fe08d64959f0:call_1";
    assert_eq!(result_text(&s, "s1", own).as_deref(), Some("3"));
    assert_eq!(cards(&s, "s1").len(), 2);
    for call in ["call:t1:c1", "call:t1:c2"] {
        let id = child(call);
        ended(&s, &id).await;
        assert_eq!(statuses(&s, &id), [working(), done()]);
        assert!(result(&s, &id, own).is_none());
    }
}

/// What Kiro CLI 2.33.1 sends for its sub-agent `id`: the call that runs it,
/// from its start to its reply `found`.
#[cfg(unix)]
fn kiros_call(id: &str, status: &str, found: Option<&str>) -> Value {
    let kind = match status {
        "pending" => "tool_call",
        _ => "tool_call_update",
    };
    let mut call = json!({"sessionUpdate": kind, "toolCallId": format!("invoke_{id}"),
        "title": "Sub-agent: general-task-execution", "kind": "other", "status": status,
        "rawInput": {"name": "general-task-execution", "prompt": format!("Read {id}.txt."),
                     "explanation": format!("Read file {id}"), "contextFiles": []},
        "_meta": {"kiro": {"kind": "agent-subtask", "agentSubtaskId": id}}});
    if let Some(found) = found {
        call["rawOutput"] = json!(found);
    }
    call
}

/// `update`, of Kiro's sub-agent `id`.
#[cfg(unix)]
fn kiros(id: &str, mut update: Value) -> Value {
    update["_meta"] = json!({"kiro": {"agentSubtaskId": id}});
    update
}

/// Kiro's sub-agent `id` reads its file.
#[cfg(unix)]
fn kiros_read(id: &str) -> [Value; 2] {
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": format!("read_{id}"), "status": "pending",
        "title": "Read File", "kind": "read", "rawInput": {"path": format!("{id}.txt")}});
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": format!("read_{id}"),
        "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": format!("The text of {id}")}}]});
    [kiros(id, call), kiros(id, done)]
}

/// Two at once, their updates mixed, all on the conversation's session.
#[cfg(unix)]
#[tokio::test]
async fn kiros_sub_agents_each_have_their_own_text_and_calls() {
    let [read_a, done_a] = kiros_read("a");
    let [read_b, done_b] = kiros_read("b");
    let updates = [
        msg("Asking two."),
        kiros_call("a", "pending", None),
        kiros_call("a", "in_progress", None),
        kiros_call("b", "pending", None),
        kiros("a", msg("Reading")),
        kiros("b", msg("I look at")),
        kiros("a", msg(" a.")),
        kiros("b", msg(" b.")),
        read_a,
        read_b,
        done_b,
        done_a,
        kiros_call("b", "completed", Some("Found b.")),
        kiros("a", msg("Nearly.")),
        kiros_call("a", "completed", Some("Found a.")),
        msg("Both are done."),
    ];
    let (_dir, entry) = as_program("kiro-cli");
    let s = boot(
        json!({"prompts": [{"updates": updates}]}),
        entry,
        fast_run(),
    )
    .await;
    sessions_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");

    assert_eq!(said(&s, "s1"), "Asking two.Both are done.");
    assert_eq!(cards(&s, "s1").len(), 2);
    for (id, text) in [
        ("a", "Reading a.Nearly.Found a."),
        ("b", "I look at b.Found b."),
    ] {
        let acp = format!("call:t1:invoke_{id}");
        let session = child(&acp);
        assert_eq!(said(&s, &session), text);
        assert_eq!(statuses(&s, &session), [working(), done()]);
        let entries = s.host.transcript(&session);
        assert_eq!(
            entries[0]["message"]["content"],
            json!([{"type": "text", "text": format!("Read {id}.txt.")}])
        );
        let read = format!("read_{id}");
        let found = result_text(&s, &session, &read);
        assert_eq!(found, Some(format!("The text of {id}")));
        assert!(result(&s, "s1", &read).is_none());
        let card = cards(&s, "s1")
            .into_iter()
            .find(|c| c["id"] == card_id(&acp));
        assert_eq!(
            card.expect("the card")["arguments"],
            json!({"title": "general-task-execution", "description": format!("Read file {id}"),
                   "session_id": session})
        );
        let reply = result_text(&s, "s1", &card_id(&acp));
        assert_eq!(reply, Some(format!("Found {id}.")));
    }
}

/// Text of a sub-agent nobody saw start, or of one with no session to write
/// it in, is still read in the conversation.
#[cfg(unix)]
#[tokio::test]
async fn text_of_a_kiro_sub_agent_without_a_place_stays_in_the_conversation() {
    let updates = [
        msg("Asking."),
        kiros("unknown", msg(" Who?")),
        kiros_call("a", "pending", None),
        kiros("a", msg(" Reading a.")),
        kiros_call("a", "completed", Some("Found a.")),
        msg(" Done."),
    ];
    let script = json!({"prompts": [{"updates": updates}]});
    for (taken, text) in [
        (false, "Asking. Who? Done."),
        (true, "Asking. Who? Reading a. Done."),
    ] {
        let (_dir, entry) = as_program("kiro-cli");
        let s = boot(script.clone(), entry, fast_run()).await;
        sessions_echo(&s.host);
        if taken {
            s.host.answer_with("session::ensure", |payload| {
                let meta =
                    json!({"session_id": payload["session_id"], "metadata": {"agent": "other"}});
                Ok(json!({"meta": meta, "created": false}))
            });
        }
        s.turn("s1", "t1", json!({})).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        assert_eq!(said(&s, "s1"), text);
        assert_eq!(cards(&s, "s1").len(), usize::from(!taken));
    }
}

/// Another agent's updates are read as they were, whatever is in their `_meta`.
#[cfg(unix)]
#[tokio::test]
async fn kiros_tags_mean_nothing_from_another_agent() {
    let updates = [
        kiros_call("a", "pending", None),
        kiros("a", msg("Reading a.")),
        kiros_call("a", "completed", Some("Found a.")),
    ];
    let (_dir, entry) = as_program("other");
    let s = boot(
        json!({"prompts": [{"updates": updates}]}),
        entry,
        fast_run(),
    )
    .await;
    sessions_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(said(&s, "s1"), "Reading a.");
    assert!(cards(&s, "s1").is_empty());
    assert!(result(&s, "s1", "invoke_a").is_some());
}

/// Nothing tells how the call a stop cut off ended, and the agent runs on.
#[tokio::test]
async fn a_stopped_turn_stops_the_child_of_its_call() {
    let script = json!({"prompts": [{"updates": launch("c1"), "then": "stall"}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let id = child("call:t1:c1");
    eventually("the child works", || async {
        statuses(&s, &id) == [working()]
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", stop)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(
        statuses(&s, &id),
        [working(), ("done".into(), Some("stopped".into()))]
    );
    let card = result(&s, "s1", &card_id("call:t1:c1")).unwrap();
    assert_eq!(card["content"][0]["text"], "The sub-agent was stopped.");
    assert_eq!(card["is_error"], false);
}

/// The same when the agent ends its turn at the person's no: the call it left
/// open would keep the child working for good.
#[tokio::test]
async fn a_turn_that_ends_at_a_no_stops_the_child_of_its_call() {
    let options = json!([{"optionId": "allow", "name": "Allow", "kind": "allow_once"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"}]);
    let permission =
        json!({"toolCall": {"toolCallId": "p1", "title": "Run ls"}, "options": options});
    // Begun before the no, and after it: then the no isn't what ends the turn.
    for (when, status) in [("updates", "completed"), ("answered", "cancelled")] {
        let mut step = json!({"permission": permission, "stop_reason": "cancelled"});
        step[when] = json!(launch("c1"));
        let s = start(json!({"prompts": [step]}), fast_run()).await;
        ask_open_echo(&s.host);
        s.turn("s1", "t1", json!({})).await.unwrap();
        let no = json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
            "answers": [{"header": "Permission", "choice": "Reject"}]});
        eventually("the no is taken", || async {
            let answer = s.host.invoke("acp-fake::harness::answer", no.clone()).await;
            answer.is_ok_and(|answer| answer["delivered"] == true)
        })
        .await;
        assert_eq!(s.completed("s1", "t1").await["status"], status, "{when}");
        assert_eq!(
            statuses(&s, &child("call:t1:c1")),
            [working(), ("done".into(), Some("stopped".into()))],
            "{when}"
        );
    }
}

#[tokio::test]
async fn a_failed_child_is_an_error_and_its_card_failed() {
    let error = json!({"state": "idle", "stopReason": "error", "error": {"code": -32603, "message": "boom"}});
    let (statuses, card, said) = ends_with(error).await;
    assert_eq!(statuses, [working(), ("error".into(), Some("boom".into()))]);
    assert_eq!(card["is_error"], true);
    assert_eq!(card["content"][0]["text"], "The sub-agent failed: boom");
    assert_eq!(said, "Trying.boom");
}

#[tokio::test]
async fn a_cancelled_child_is_stopped() {
    let cancelled = json!({"state": "idle", "stopReason": "cancelled"});
    let (statuses, card, _) = ends_with(cancelled).await;
    assert_eq!(
        statuses,
        [working(), ("done".into(), Some("stopped".into()))]
    );
    assert_eq!(card["is_error"], false);
    assert_eq!(card["content"][0]["text"], "The sub-agent was stopped.");
}

#[tokio::test]
async fn a_child_the_agent_never_ends_is_lost_when_its_process_exits() {
    let script =
        json!({"prompts": [{"updates": [announce("child-1", "Explore")], "then": "exit"}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "failed");
    let id = child("child-1");
    assert_eq!(
        statuses(&s, &id),
        [working(), ("error".into(), Some(LOST.into()))]
    );
    let card = result(&s, "s1", &card_id("child-1")).unwrap();
    assert_eq!(card["content"][0]["text"], LOST);
    // Not known is not finished: the card says so with the session's error.
    assert_eq!(card["is_error"], true);
}

#[tokio::test]
async fn a_working_child_keeps_the_process_until_it_stops_then_is_lost() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")]}]});
    let s = start(script, idle(200)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let id = child("child-1");
    assert_eq!(statuses(&s, &id), [working()]);
    assert!(!s.methods().iter().any(|m| m == "session/close"));
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);

    // The entry goes away: its process stops.
    let none = RawConfig::from_value(&json!({"agents": {}}));
    s.manager.apply_config(none).await;
    ended(&s, &id).await;
    assert_eq!(
        statuses(&s, &id),
        [working(), ("error".into(), Some(LOST.into()))]
    );
    let card = result(&s, "s1", &card_id("child-1")).unwrap();
    assert_eq!(card["content"][0]["text"], LOST);
}

#[tokio::test]
async fn a_nested_child_nests_under_its_parent_and_has_its_card_there() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        on("child-1", announce("child-2", "Deeper")),
        on("child-2", msg("deep")),
        reply_to("child-1", "child-2", "Found it deep down"),
        on("child-1", state("child-2", finished())),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let (one, two) = (child("child-1"), child("child-2"));
    ended(&s, &one).await;

    let ensured = calls_to(&s, "session::ensure");
    let nested = ensured.iter().find(|p| p["session_id"] == two).unwrap();
    assert_eq!(nested["metadata"]["parent_session_id"], one);
    assert_eq!(nested["metadata"]["depth"], 2);
    assert_eq!(statuses(&s, &two), [working(), done()]);
    assert_eq!(said(&s, &two), "deepFound it deep down");
    assert_eq!(cards(&s, "s1").len(), 1);
    assert_eq!(cards(&s, &one)[0]["arguments"]["session_id"], two);
    // The nested child's reply is its card's result, not a task for its parent.
    assert_eq!(
        result_text(&s, &one, &card_id("child-2")).as_deref(),
        Some("Found it deep down")
    );
    let users = s.host.transcript(&one).into_iter();
    let users: Vec<Value> = users.filter(|e| e["message"]["role"] == "user").collect();
    assert!(users.is_empty(), "{users:?}");
}

#[tokio::test]
async fn a_resumed_child_works_again_under_the_same_session_and_card() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        state("child-1", finished()),
        reply("child-1", "First answer"),
        state("child-1", json!({"state": "running"})),
        on("child-1", msg("again")),
        state("child-1", json!({"state": "requires_action"})),
        reply("child-1", "Second answer"),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    eventually("the child ended twice", || async {
        statuses(&s, &id).len() == 4
    })
    .await;
    assert_eq!(statuses(&s, &id), [working(), done(), working(), done()]);
    assert_eq!(calls_to(&s, "session::ensure").len(), 1);
    assert_eq!(cards(&s, "s1").len(), 1);
    let card = card_id("child-1");
    let appended = calls_to(&s, "session::append");
    let results = appended
        .iter()
        .filter(|p| p["message"]["function_call_id"] == card);
    assert_eq!(results.count(), 1);
    // Each reply ends the run that sent it in the child's own transcript.
    assert_eq!(said(&s, &id), "First answeragainSecond answer");
    // The reply that came after the end replaced the line; the resumed run's
    // reply leaves the card as the first run ended.
    assert_eq!(
        result_text(&s, "s1", &card).as_deref(),
        Some("First answer")
    );
}

#[tokio::test]
async fn an_update_for_an_unknown_session_is_dropped() {
    let script = json!({"prompts": [{"updates": [on("stranger", msg("lost words")), msg("ok")]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert_eq!(said(&s, "s1"), "ok");
    let calls = s.host.calls();
    assert!(
        !calls
            .iter()
            .any(|(_, p)| p.to_string().contains("lost words"))
    );
}

fn child_permission() -> Value {
    json!({"method": "session/request_permission", "params": {
        "sessionId": "child-1",
        "toolCall": {"toolCallId": "c9", "title": "Run ls"},
        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                    {"optionId": "reject", "name": "Reject", "kind": "reject_once"}]}})
}

/// The worker's answer to the agent's request `id`, once it is logged.
async fn answer_to(s: &Started, id: &str) -> Value {
    let find = || s.log().into_iter().find(|f| f["id"] == id);
    eventually(&format!("the agent got an answer to {id}"), || async {
        find().is_some()
    })
    .await;
    find().unwrap()["result"].clone()
}

#[tokio::test]
async fn with_auto_allow_on_a_childs_permission_request_is_allowed() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")],
                                     "permission": child_permission()}]});
    let s = boot_with(
        script,
        json!({}),
        json!({"auto_allow": true}),
        fast_run(),
        None,
    )
    .await;
    sessions_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    let allowed = json!({"outcome": {"outcome": "selected", "optionId": "allow"}});
    assert_eq!(answer_to(&s, "perm-1").await, allowed);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert!(calls_to(&s, "harness::ask::open").is_empty());
}

/// Kiro asks on the conversation's session, with the tool's name alone.
#[cfg(unix)]
#[tokio::test]
async fn the_card_of_a_kiro_sub_agent_says_whose_it_is_and_for_which_file() {
    let write = json!({"sessionUpdate": "tool_call", "toolCallId": "w1", "status": "pending",
        "title": "Write File", "kind": "edit", "rawInput": {"path": "notes.txt"}});
    let mut permission = child_permission();
    permission["params"]["sessionId"] = json!("fake-1");
    permission["params"]["toolCall"] = json!({"toolCallId": "w1", "title": "Write File"});
    let updates = [kiros_call("a", "pending", None), kiros("a", write)];
    let (_dir, entry) = as_program("kiro-cli");
    let script = json!({"prompts": [{"updates": updates, "permission": permission}]});
    let s = boot(script, entry, fast_run()).await;
    sessions_echo(&s.host);
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card opens", || async {
        !calls_to(&s, "harness::ask::open").is_empty()
    })
    .await;
    let opened = &calls_to(&s, "harness::ask::open")[0];
    let question = &opened["request"]["questions"][0]["question"];
    assert_eq!(question, "general-task-execution: Write File: notes.txt");
}

/// What it says after its own end is written whole, not left open.
#[cfg(unix)]
#[tokio::test]
async fn late_text_of_a_kiro_sub_agent_does_not_stay_streaming() {
    let [read_a, done_a] = kiros_read("a");
    let updates = [
        kiros_call("a", "pending", None),
        kiros_call("a", "completed", Some("Found a.")),
        kiros("a", msg("One more ")),
        kiros("a", msg("thing.")),
        read_a,
        done_a,
        msg("Done."),
    ];
    let (_dir, entry) = as_program("kiro-cli");
    let script = json!({"prompts": [{"updates": updates}]});
    let s = boot(script, entry, fast_run()).await;
    sessions_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let session = child("call:t1:invoke_a");
    assert_eq!(said(&s, &session), "Found a.One more thing.");
    // Its call keeps its own result.
    let found = result_text(&s, &session, "read_a");
    assert_eq!(found, Some("The text of a".to_string()));
    let entries = s.host.transcript(&session);
    let open =
        |e: &&Value| e["message"]["role"] == "assistant" && e["message"]["stop_reason"].is_null();
    assert_eq!(entries.iter().find(open), None);
}

#[tokio::test]
async fn without_auto_allow_a_childs_permission_request_is_a_card_in_the_turn() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")],
                                     "permission": child_permission()}]});
    let s = start(script, fast_run()).await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card opens", || async {
        !calls_to(&s, "harness::ask::open").is_empty()
    })
    .await;
    let opened = &calls_to(&s, "harness::ask::open")[0];
    assert_eq!(opened["session_id"], "s1");
    assert_eq!(opened["turn_id"], "t1");
    let answer = json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
                        "answers": [{"header": "Permission", "choice": "Allow"}],
                        "answer_text": "Permission: Allow", "dismissed": false});
    s.host
        .invoke("acp-fake::harness::answer", answer)
        .await
        .unwrap();
    let allowed = json!({"outcome": {"outcome": "selected", "optionId": "allow"}});
    assert_eq!(answer_to(&s, "perm-1").await, allowed);
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
}

/// The agent's request `id` for `child-1`, as a whole frame.
fn raw_permission(id: &str) -> Value {
    let ask = child_permission();
    json!({"jsonrpc": "2.0", "id": id, "method": ask["method"], "params": ask["params"]})
}

#[tokio::test]
async fn a_child_works_on_after_the_prompt_answer_and_holds_off_the_idle_stop() {
    let script = json!({"prompts": [{
        "updates": [announce("child-1", "Explore"), task("child-1", "Look around")],
        "later_delay_ms": 400,
        "later": [on("child-1", msg("still working")), raw_permission("bg-1"),
                  reply("child-1", "All clear"), state("child-1", finished())],
    }]});
    let s = start(script, idle(300)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let id = child("child-1");

    // Each later update comes after more than the idle timeout.
    ended(&s, &id).await;
    assert_eq!(statuses(&s, &id), [working(), done()]);
    assert_eq!(said(&s, &id), "still workingAll clear");
    // Nobody can see a card between turns.
    assert_eq!(
        answer_to(&s, "bg-1").await,
        json!({"outcome": {"outcome": "cancelled"}})
    );
    assert!(calls_to(&s, "harness::ask::open").is_empty());
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some("All clear")
    );
    let reports = calls_to(&s, "harness::turn::report");
    assert_eq!(reports.len(), 1, "{reports:?}");

    // Once it ended, the process stops for being idle.
    eventually("the idle stop", || async {
        s.methods().iter().any(|m| m == "session/close")
    })
    .await;
}

async fn release(s: &Started) -> Value {
    let payload = json!({"session_id": "s1", "_caller_worker_id": "w"});
    s.host
        .invoke("acp-fake::harness::release", payload)
        .await
        .unwrap()
}

#[tokio::test]
async fn release_is_busy_while_a_child_works_between_turns() {
    let script = json!({"prompts": [{
        "updates": [announce("child-1", "Explore"), task("child-1", "Look around")],
        "later_delay_ms": 1000,
        "later": [reply("child-1", "All clear"), state("child-1", finished())],
    }]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    // `completed` returns once the report is sent, a moment before the turn frees its slot.
    eventually("the turn is over", || async {
        release(&s).await != json!({"status": "busy", "reason": "turn"})
    })
    .await;

    assert_eq!(
        release(&s).await,
        json!({"status": "busy", "reason": "subagent"})
    );
    let id = child("child-1");
    ended(&s, &id).await;
    eventually("release goes through once the child ended", || async {
        release(&s).await == json!({"status": "released"})
    })
    .await;
    assert_eq!(statuses(&s, &id), [working(), done()]);
}

#[tokio::test]
async fn with_auto_allow_on_a_request_between_turns_is_allowed() {
    let script = json!({"prompts": [{
        "updates": [announce("child-1", "Explore")],
        "later_delay_ms": 100,
        "later": [raw_permission("bg-1")],
    }]});
    let s = boot_with(
        script,
        json!({}),
        json!({"auto_allow": true}),
        fast_run(),
        None,
    )
    .await;
    sessions_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let allowed = json!({"outcome": {"outcome": "selected", "optionId": "allow"}});
    assert_eq!(answer_to(&s, "bg-1").await, allowed);
}

#[tokio::test]
async fn between_turns_the_default_follows_the_chats_permission_mode() {
    for (mode, outcome) in [
        ("full", json!({"outcome": "selected", "optionId": "allow"})),
        ("manual", json!({"outcome": "cancelled"})),
    ] {
        let script = json!({"prompts": [{
            "updates": [announce("child-1", "Explore")],
            "later_delay_ms": 100,
            "later": [raw_permission("bg-1")],
        }]});
        let top = json!({"auto_allow": null});
        let s = boot_with(script, json!({}), top, fast_run(), None).await;
        let settings = json!({"settings": {"mode": mode}, "source": "stored"});
        s.host.answer("approval::get-settings", settings);
        sessions_echo(&s.host);
        s.turn("s1", "t1", json!({})).await.unwrap();
        s.completed("s1", "t1").await;
        assert_eq!(answer_to(&s, "bg-1").await, json!({"outcome": outcome}));
    }
}

#[tokio::test]
async fn output_with_no_prompt_open_is_its_own_assistant_message() {
    let script = json!({"prompts": [{
        "updates": [msg("Started a task.")],
        "later_delay_ms": 100,
        "later": [msg("The task "), msg("finished.")],
    }]});
    // The quiet spell far longer than the gap between the two chunks.
    let quiet = RunTimings {
        quiet: Duration::from_secs(1),
        ..fast_run()
    };
    let s = start(script, quiet).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let entry = || {
        let entries = s.host.transcript("s1");
        entries
            .into_iter()
            .find(|e| e["id"] == "e_t1_after_1_assistant")
    };
    // Closed after the quiet spell.
    eventually("the message between turns closes", || async {
        entry().is_some_and(|e| e["message"].get("streaming").is_none())
    })
    .await;
    let message = entry().unwrap()["message"].clone();
    assert_eq!(message["role"], "assistant");
    assert_eq!(message["stop_reason"], "end");
    assert_eq!(
        message["content"],
        json!([{"type": "text", "text": "The task finished."}])
    );
    assert_eq!(said(&s, "s1"), "Started a task.The task finished.");
    assert_eq!(calls_to(&s, "harness::turn::report").len(), 1);
}

#[tokio::test]
async fn a_turn_right_after_output_between_turns_loses_and_repeats_nothing() {
    const CHUNKS: usize = 30;
    let chunks: Vec<Value> = (0..CHUNKS)
        .map(|n| {
            let mut chunk = msg(&format!("{n} "));
            chunk["messageId"] = json!("m1");
            chunk
        })
        .collect();
    let script = json!({"prompts": [
        {"updates": [msg("first ")], "later_delay_ms": 20, "later": chunks},
        {"updates": [msg("second ")]},
    ]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("some output between turns", || async {
        s.host
            .transcript("s1")
            .iter()
            .any(|e| e["id"] == "e_t1_after_1_assistant")
    })
    .await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    eventually("every chunk is written", || async {
        said(&s, "s1").contains(&format!("{} ", CHUNKS - 1))
    })
    .await;
    // Let the writers flush what they hold.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let all = said(&s, "s1");
    let words: Vec<&str> = all.split_whitespace().collect();
    for n in 0..CHUNKS {
        let seen = words.iter().filter(|w| **w == n.to_string()).count();
        assert_eq!(seen, 1, "chunk {n} in {all}");
    }
    let after = s.host.transcript("s1");
    let after = after
        .iter()
        .find(|e| e["id"] == "e_t1_after_1_assistant")
        .unwrap();
    assert!(after["message"].get("streaming").is_none(), "{after}");
}

#[tokio::test]
async fn a_tool_calls_content_shows_while_it_runs_and_its_result_keeps_it() {
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Fetch",
                      "kind": "fetch", "status": "pending"});
    let content = |t: &str| json!([{"type": "content", "content": {"type": "text", "text": t}}]);
    let step = |t: &str| {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
                                "status": "in_progress", "content": content(t)})
    };
    let script = json!({"prompts": [{"delay_ms": 400, "updates": [
        call, step("half"), msg("Waiting."), step("all"),
        {"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"},
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let call = || {
        let entries = s.host.transcript("s1");
        let message = entries.into_iter().find(|e| e["id"] == "e_t1_1_assistant");
        message.map(|m| m["message"].clone()).unwrap_or_default()
    };
    eventually("the progress shows before the result", || async {
        call()["content"][0]["arguments"]["progress"] == "half" && result(&s, "s1", "c1").is_none()
    })
    .await;
    // Text closed the call's message, and its progress still changes there.
    eventually("the closed message shows the new progress", || async {
        call()["content"][0]["arguments"]["progress"] == "all" && result(&s, "s1", "c1").is_none()
    })
    .await;
    let closed = call();
    assert_eq!(closed["stop_reason"], "function_call");
    assert!(closed.get("streaming").is_none(), "{closed}");
    s.completed("s1", "t1").await;
    assert_eq!(result_text(&s, "s1", "c1").as_deref(), Some("all"));
    assert_eq!(result(&s, "s1", "c1").unwrap()["is_error"], false);
}

#[tokio::test]
async fn children_reported_again_after_a_resume_keep_their_cards_and_statuses() {
    let error = json!({"state": "idle", "stopReason": "error", "error": {"message": "boom"}});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        state("child-1", finished()),
        announce("child-2", "Check"),
        state("child-2", error),
    ]}]});
    let s = start(script, idle(200)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;

    // The next process reports its earlier children once the session is back.
    s.agent.rewrite(json!({
        "after": {"session/resume": [state("child-1", finished()), state("child-2", json!({"state": "unknown"}))]},
        "prompts": [{"updates": [msg("ok")]}],
    }));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert!(s.methods().iter().any(|m| m == "session/resume"));
    let (one, two) = (child("child-1"), child("child-2"));
    assert_eq!(statuses(&s, &one), [working(), done(), done()]);
    assert_eq!(
        statuses(&s, &two),
        [working(), ("error".into(), Some("boom".into()))]
    );
    assert_eq!(calls_to(&s, "session::ensure").len(), 4);
    assert_eq!(cards(&s, "s1").len(), 2);
    let results = calls_to(&s, "session::append");
    let results = results.iter().filter(|p| {
        p["message"]["function_id"] == "agent::subagent"
            && p["message"]["role"] == "function_result"
    });
    assert_eq!(results.count(), 2);
}

#[tokio::test]
async fn a_task_and_a_reply_in_chunks_are_built_whole() {
    let chunk = |id: &str, text: &str| {
        json!({"sessionUpdate": "session_message_chunk", "messageId": id,
               "content": {"type": "text", "text": text}})
    };
    // Participants alone first, then the text in chunks.
    let task = json!({"sessionUpdate": "session_message", "messageId": "task-1",
                      "senderSessionId": CONV, "recipientSessionId": "child-1"});
    let answer = json!({"sessionUpdate": "session_message", "messageId": "reply-1",
                        "senderSessionId": "child-1", "recipientSessionId": CONV});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        on("child-1", task),
        on("child-1", chunk("task-1", "Find ")),
        on("child-1", chunk("task-1", "the bug")),
        // A chunk can come before the upsert that names who sends it.
        chunk("reply-1", "In "),
        answer,
        chunk("reply-1", "a.rs"),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    let entries = s.host.transcript(&id);
    let users: Vec<&Value> = entries
        .iter()
        .filter(|e| e["message"]["role"] == "user")
        .collect();
    assert_eq!(users.len(), 1, "{users:?}");
    assert_eq!(
        users[0]["message"]["content"],
        json!([{"type": "text", "text": "Find the bug"}])
    );
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some("In a.rs")
    );
}

/// The text of every user message appended to `session`, each append counted.
fn user_appends(s: &Started, session: &str) -> Vec<String> {
    let appended = calls_to(s, "session::append").into_iter();
    let users = appended.filter(|p| p["session_id"] == session && p["message"]["role"] == "user");
    users
        .map(|p| {
            p["message"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

/// `session`'s transcript starts with the user message `task`, its only one.
fn starts_with_task(s: &Started, session: &str, task: &str) {
    assert_eq!(user_appends(s, session), [task], "{session}");
    let first = s.host.transcript(session).into_iter().next().unwrap();
    assert_eq!(first["message"]["role"], "user", "{session}: {first}");
}

/// Codex's view of the task `id` to `child` from its sender, on the
/// conversation's session; `linked` is the recipient's view, when it came first.
fn codex_sent(id: &str, child: &str, text: &str, linked: Option<&str>) -> Value {
    let mut sent = json!({"sessionUpdate": "session_message", "messageId": id,
                          "senderSessionId": CONV, "recipientSessionId": child,
                          "content": [{"type": "text", "text": text}]});
    if let Some(linked) = linked {
        sent["recipientMessageId"] = json!(linked);
    }
    sent
}

/// Codex's view of the task `id` from `child`'s side, on its session;
/// `linked` is the sender's view, when it came first.
fn codex_received(id: &str, child: &str, text: &str, linked: Option<&str>) -> Value {
    let mut received = json!({"sessionUpdate": "session_message", "messageId": id,
                              "recipientSessionId": child,
                              "content": [{"type": "text", "text": text}]});
    if let Some(linked) = linked {
        received["senderSessionId"] = json!(CONV);
        received["senderMessageId"] = json!(linked);
    }
    on(child, received)
}

#[tokio::test]
async fn a_codex_task_is_written_once_first_whichever_view_comes_first() {
    let script = json!({"prompts": [{"updates": [
        // The recipient's view first, then the sender's, then the link.
        announce("child-1", "Count"),
        codex_received("amsg-1", "child-1", "Count the workers", None),
        on("child-1", msg("Counting.")),
        codex_sent("spawn-1:to:t1", "child-1", "Count the workers", Some("amsg-1")),
        on("child-1", json!({"sessionUpdate": "session_message", "messageId": "amsg-1",
                             "senderSessionId": CONV, "senderMessageId": "spawn-1:to:t1"})),
        // The sender's view first, the child's own text, then the recipient's.
        announce("child-2", "Check"),
        codex_sent("spawn-2:to:t2", "child-2", "Check the state", None),
        on("child-2", msg("Checking.")),
        codex_received("amsg-2", "child-2", "Check the state", Some("spawn-2:to:t2")),
        json!({"sessionUpdate": "session_message", "messageId": "spawn-2:to:t2",
               "recipientMessageId": "amsg-2"}),
        // The sender's view alone.
        announce("child-3", "Wait"),
        codex_sent("spawn-3:to:t3", "child-3", "Wait for it", None),
        on("child-3", msg("Waiting.")),
        state("child-1", finished()),
        state("child-2", finished()),
        state("child-3", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    for (acp, task) in [
        ("child-1", "Count the workers"),
        ("child-2", "Check the state"),
        ("child-3", "Wait for it"),
    ] {
        ended(&s, &child(acp)).await;
        starts_with_task(&s, &child(acp), task);
    }
    // The sender's view is not a message of the conversation.
    let entries = s.host.transcript("s1");
    assert!(!entries.iter().any(|e| e["message"]["role"] == "user"));
}

#[tokio::test]
async fn a_shared_id_task_and_a_codex_task_side_by_side_are_each_written_once() {
    // One id for both views, the sender's first.
    let shared = json!({"sessionUpdate": "session_message", "messageId": "toolu-1",
                        "senderSessionId": CONV, "recipientSessionId": "child-1",
                        "content": [{"type": "text", "text": "Find the bug"}]});
    let mut sent = shared.clone();
    sent["recipientMessageId"] = json!("toolu-1");
    let mut received = shared;
    received["senderMessageId"] = json!("toolu-1");
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        announce("child-2", "Count"),
        sent,
        on("child-1", received),
        codex_sent("spawn-2:to:t2", "child-2", "Count the workers", None),
        on("child-1", msg("Looking.")),
        on("child-2", msg("Counting.")),
        codex_received("amsg-2", "child-2", "Count the workers", Some("spawn-2:to:t2")),
        state("child-1", finished()),
        state("child-2", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    ended(&s, &child("child-1")).await;
    ended(&s, &child("child-2")).await;
    starts_with_task(&s, &child("child-1"), "Find the bug");
    starts_with_task(&s, &child("child-2"), "Count the workers");
}

#[tokio::test]
async fn a_childs_reply_ends_its_own_transcript() {
    // The child's answer comes only as its reply to the parent.
    let read = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Count",
                      "kind": "execute", "status": "pending"});
    let read_done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
                           "content": [{"type": "content", "content": {"type": "text", "text": "11 lines"}}]});
    let answer = json!({"sessionUpdate": "session_message", "messageId": "toolu-1:reply",
                        "senderSessionId": "child-1", "recipientSessionId": CONV,
                        "content": [{"type": "text", "text": "11 workers"}]});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Count"),
        task("child-1", "Count the workers"),
        on("child-1", read),
        on("child-1", read_done),
        answer,
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    let last = s.host.transcript(&id).pop().unwrap()["message"].clone();
    assert_eq!(last["role"], "assistant", "{last}");
    assert_eq!(
        last["content"],
        json!([{"type": "text", "text": "11 workers"}])
    );
    assert_eq!(last["stop_reason"], "end");
    assert!(last.get("streaming").is_none(), "{last}");
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some("11 workers")
    );
}

#[tokio::test]
async fn a_reply_the_child_already_said_is_not_written_again() {
    // Codex: the child's answer is its own text, then its reply.
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Count"),
        on("child-1", msg("11")),
        state("child-1", finished()),
        reply("child-1", "11\n"),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    let card = card_id("child-1");
    eventually("the reply reaches the card", || async {
        result_text(&s, "s1", &card).as_deref() == Some("11\n")
    })
    .await;
    assert_eq!(said(&s, &id), "11");
}

#[tokio::test]
async fn a_reply_inside_the_childs_earlier_text_is_still_written() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Find"),
        on("child-1", msg("a.rs and b.rs are affected.")),
        reply("child-1", "a.rs"),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    assert_eq!(said(&s, &id), "a.rs and b.rs are affected.a.rs");
}

#[tokio::test]
async fn a_resumed_childs_reply_is_written_though_its_last_run_said_the_same() {
    let again = json!({"sessionUpdate": "session_message", "messageId": "reply-2",
                       "senderSessionId": "child-1", "recipientSessionId": CONV,
                       "content": [{"type": "text", "text": "a.rs and b.rs"}]});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Find"),
        on("child-1", msg("a.rs and b.rs")),
        state("child-1", finished()),
        reply("child-1", "a.rs and b.rs"),
        // The resumed run writes no text of its own, only its reply.
        state("child-1", json!({"state": "running"})),
        again,
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    eventually("the child ended twice", || async {
        statuses(&s, &id).len() == 4
    })
    .await;
    assert_eq!(said(&s, &id), "a.rs and b.rsa.rs and b.rs");
}

/// The first `session::ensure` of child-1 makes its session but answers too late.
fn first_ensure_times_out(s: &Started) {
    let made = std::sync::Mutex::new(std::collections::HashSet::new());
    s.host.answer_with("session::ensure", move |payload| {
        let id = payload["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let created = made.lock().unwrap().insert(id.clone());
        if created && id == child("child-1") {
            return Err("timed out".into());
        }
        let meta = json!({"session_id": id, "metadata": payload["metadata"]});
        Ok(json!({"session_id": id, "meta": meta, "created": created}))
    });
}

#[tokio::test]
async fn a_child_first_made_as_it_ends_gets_its_card_and_reply() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        reply("child-1", "The bug is in a.rs"),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    first_ensure_times_out(&s);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    assert_eq!(statuses(&s, &id), [working(), done()]);
    assert_eq!(cards(&s, "s1").len(), 1);
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some("The bug is in a.rs")
    );
    // Its own transcript ends with the reply too.
    let last = s.host.transcript(&id).pop().unwrap()["message"].clone();
    assert_eq!(last["role"], "assistant", "{last}");
    assert_eq!(
        last["content"],
        json!([{"type": "text", "text": "The bug is in a.rs"}])
    );
}

#[tokio::test]
async fn a_child_first_made_late_takes_the_reply_whose_text_changed_last() {
    let first = json!({"sessionUpdate": "session_message", "messageId": "reply-a",
                       "senderSessionId": "child-1", "recipientSessionId": CONV,
                       "content": [{"type": "text", "text": "a1"}]});
    let more = json!({"sessionUpdate": "session_message_chunk", "messageId": "reply-a",
                      "content": {"type": "text", "text": "a2"}});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        first,
        reply("child-1", "b"),
        more,
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    first_ensure_times_out(&s);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some("a1a2")
    );
}

#[tokio::test]
async fn a_child_first_made_late_keeps_its_latest_reply_when_an_older_one_is_sent_again() {
    let first = json!({"sessionUpdate": "session_message", "messageId": "reply-a",
                       "senderSessionId": "child-1", "recipientSessionId": CONV,
                       "content": [{"type": "text", "text": "a"}]});
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        first.clone(),
        reply("child-1", "b"),
        first,
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    first_ensure_times_out(&s);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some("b")
    );
}

#[tokio::test]
async fn a_childs_new_title_and_description_reach_its_session_and_its_card() {
    let retitle = json!({"sessionUpdate": "subagent_update", "sessionId": "child-1", "title": "Explore auth"});
    let redescribe = json!({"sessionUpdate": "subagent_update", "sessionId": "child-1",
                            "description": "Reads the auth code"});
    let script = json!({"prompts": [{
        "updates": [announce("child-1", "Explore"), retitle],
        // After the turn, its mapper is gone: the card is read back.
        "later_delay_ms": 100,
        "later": [redescribe],
    }]});
    let s = start(script, fast_run()).await;
    messages_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    let card = || cards(&s, "s1").into_iter().next().unwrap_or_default();
    eventually("the card shows the new description", || async {
        card()["arguments"]["description"] == "Reads the auth code"
    })
    .await;
    assert_eq!(
        card()["arguments"],
        json!({"title": "Explore auth", "description": "Reads the auth code", "session_id": id})
    );
    assert_eq!(cards(&s, "s1").len(), 1);
    let patched: Vec<Value> = calls_to(&s, "session::patch-meta");
    let display = json!({"subagent_display": {"name": "Explore auth", "icon": "agent"}});
    assert_eq!(
        patched,
        [
            json!({"session_id": id, "title": "Explore auth", "description": "Explore the code", "set": display}),
            json!({"session_id": id, "title": "Explore auth", "description": "Reads the auth code", "set": display}),
        ]
    );
}

#[tokio::test]
async fn a_child_whose_session_could_not_be_made_is_tried_again() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        state("child-1", json!({"state": "running"})),
        on("child-1", msg("Looking.")),
        state("child-1", finished()),
    ]}]});
    let s = start(script, fast_run()).await;
    // The first read of the parent fails; later ones find it.
    let failed = std::sync::atomic::AtomicBool::new(false);
    s.host.answer_with("session::get", move |payload| {
        match failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            false => Err("session-manager is restarting".into()),
            true => Ok(json!({"meta": {"session_id": payload["session_id"]}})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    let id = child("child-1");
    ended(&s, &id).await;
    assert_eq!(calls_to(&s, "session::ensure").len(), 1);
    assert_eq!(statuses(&s, &id), [working(), done()]);
    assert_eq!(said(&s, &id), "Looking.");
    assert_eq!(cards(&s, "s1").len(), 1);
}

#[tokio::test]
async fn a_child_reported_again_after_a_failed_read_keeps_its_one_card() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        state("child-1", finished()),
    ]}]});
    let s = start(script, idle(200)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;

    // The next process reports the child twice; the first read of its parent fails.
    let failed = AtomicBool::new(false);
    s.host.answer_with("session::get", move |payload| {
        match failed.swap(true, Ordering::SeqCst) {
            false => Err("session-manager is restarting".into()),
            true => Ok(json!({"meta": {"session_id": payload["session_id"]}})),
        }
    });
    s.agent.rewrite(json!({
        "after": {"session/resume": [state("child-1", json!({"state": "running"})), state("child-1", finished())]},
        "prompts": [{"updates": [msg("ok")]}],
    }));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    let id = child("child-1");
    assert_eq!(statuses(&s, &id), [working(), done(), done()]);
    assert_eq!(cards(&s, "s1").len(), 1);
}

#[tokio::test]
async fn no_child_is_made_under_a_conversation_that_is_gone() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        on("child-1", msg("lost words")),
        msg("ok"),
    ]}]});
    let s = start(script, fast_run()).await;
    s.host.answer("session::get", Value::Null);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    assert!(calls_to(&s, "session::ensure").is_empty());
    assert!(statuses(&s, &child("child-1")).is_empty());
    assert!(cards(&s, "s1").is_empty());
    assert!(s.host.transcript(&child("child-1")).is_empty());
}

#[tokio::test]
async fn a_shutdown_during_a_turn_ends_its_working_children_as_lost() {
    let script =
        json!({"prompts": [{"updates": [announce("child-1", "Explore")], "then": "stall"}]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let id = child("child-1");
    eventually("the child works", || async {
        statuses(&s, &id) == [working()]
    })
    .await;
    s.manager.shutdown().await;
    assert_eq!(
        statuses(&s, &id),
        [working(), ("error".into(), Some(LOST.into()))]
    );
    assert_eq!(
        result_text(&s, "s1", &card_id("child-1")).as_deref(),
        Some(LOST)
    );
    // The turn itself is left to the next boot's sweep, as before.
    let reports = s.host.reports("s1");
    assert!(
        reports.iter().all(|r| r["kind"] != "completed"),
        "{reports:?}"
    );
}

#[tokio::test]
async fn output_between_turns_holds_off_the_idle_stop() {
    let chunks: Vec<Value> = (0..5).map(|n| msg(&format!("{n} "))).collect();
    // Five chunks 200 ms apart: longer in all than the idle timeout, each
    // well within it of the last.
    let script =
        json!({"prompts": [{"updates": [msg("ok ")], "later_delay_ms": 200, "later": chunks}]});
    let s = start(script, idle(600)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("every chunk between turns", || async {
        said(&s, "s1").contains("4 ")
    })
    .await;
    assert!(!s.methods().iter().any(|m| m == "session/close"));
    eventually("the idle stop", || async {
        s.methods().iter().any(|m| m == "session/close")
    })
    .await;
}

#[tokio::test]
async fn a_turn_that_wakes_the_process_as_it_idles_out_still_gets_it() {
    let script = json!({"prompts": [
        {"updates": [msg("first")], "later_delay_ms": 20, "later": [msg("between")]},
        {"updates": [msg("second")]},
    ]});
    let s = start(script, idle(200)).await;
    // What the agent says between turns is written for longer than the idle timeout.
    s.host.answer_with("session::append", |payload| {
        match payload["entry_id"]
            .as_str()
            .unwrap_or_default()
            .contains("_after")
        {
            true => Err("session-manager is slow".into()),
            false => Ok(json!({})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the slow write", || async {
        let appends = calls_to(&s, "session::append");
        appends
            .iter()
            .any(|p| p["entry_id"].as_str().unwrap().contains("_after"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert!(!s.methods().iter().any(|m| m == "session/close"));
}

/// A call the agent begins with no prompt open.
fn c9() -> Value {
    json!({"sessionUpdate": "tool_call", "toolCallId": "c9", "title": "Run tests",
           "kind": "execute", "status": "in_progress"})
}

fn c9_done() -> Value {
    json!({"sessionUpdate": "tool_call_update", "toolCallId": "c9", "status": "completed",
           "content": [{"type": "content", "content": {"type": "text", "text": "all green"}}]})
}

/// Runs t1, whose agent begins `c9` after the answer, then t2 on `second`.
async fn c9_between_turns(second: Value) -> Started {
    let script = json!({"prompts": [
        {"updates": [msg("first")], "later_delay_ms": 20, "later": [c9()]},
        second,
    ]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the call between turns", || async {
        s.host
            .transcript("s1")
            .iter()
            .any(|e| e["id"] == "e_t1_after_1_assistant")
    })
    .await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    s
}

/// The cards of `c9` in the conversation, and its results.
fn c9_entries(s: &Started) -> (usize, Vec<Value>) {
    let entries = s.host.transcript("s1");
    let blocks = entries
        .iter()
        .filter_map(|e| e["message"]["content"].as_array())
        .flatten();
    let calls = blocks.filter(|b| b["type"] == "function_call" && b["id"] == "c9");
    let results = entries
        .iter()
        .map(|e| e["message"].clone())
        .filter(|m| m["role"] == "function_result" && m["function_call_id"] == "c9");
    (calls.count(), results.collect())
}

#[tokio::test]
async fn a_call_begun_between_turns_is_finished_once_by_the_next_turn() {
    let s = c9_between_turns(json!({"updates": [c9_done(), msg("second")]})).await;
    s.completed("s1", "t2").await;
    let (calls, results) = c9_entries(&s);
    assert_eq!(calls, 1);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["content"][0]["text"], "all green");
    assert_eq!(results[0]["is_error"], false);
}

#[tokio::test]
async fn a_call_still_running_as_the_next_turn_ends_keeps_its_one_card() {
    let second = json!({"updates": [msg("second")], "later_delay_ms": 300, "later": [c9_done()]});
    let s = c9_between_turns(second).await;
    s.completed("s1", "t2").await;
    eventually("the call's result", || async {
        !c9_entries(&s).1.is_empty()
    })
    .await;
    let (calls, results) = c9_entries(&s);
    assert_eq!(calls, 1);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["content"][0]["text"], "all green");
    assert_eq!(results[0]["is_error"], false);
}

#[tokio::test]
async fn a_call_begun_between_turns_ends_as_an_error_when_the_agent_exits_mid_turn() {
    let s = c9_between_turns(json!({"updates": [msg("second")], "then": "exit"})).await;
    assert_eq!(s.completed("s1", "t2").await["status"], "failed");
    let (calls, results) = c9_entries(&s);
    assert_eq!(calls, 1);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["is_error"], true);
}

#[tokio::test]
async fn a_child_the_agent_never_ends_holds_the_process_as_long_as_a_turn_may_be_silent() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")]}]});
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(800)),
        ..idle(100)
    };
    let s = start(script, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let id = child("child-1");
    assert_eq!(statuses(&s, &id), [working()]);
    ended(&s, &id).await;
    assert_eq!(
        statuses(&s, &id),
        [working(), ("error".into(), Some(LOST.into()))]
    );
    assert!(s.methods().iter().any(|m| m == "session/close"));
}

#[tokio::test]
async fn a_shutdown_while_a_turn_takes_the_process_back_ends_its_children_as_lost() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")],
                                     "later_delay_ms": 50, "later": [msg("between")]}]});
    let s = start(script, fast_run()).await;
    // What the agent says between turns is written slowly, so the next
    // turn waits for the process while the shutdown comes.
    s.host.answer_with("session::append", |payload| {
        match payload["entry_id"]
            .as_str()
            .unwrap_or_default()
            .contains("_after")
        {
            true => Err("session-manager is slow".into()),
            false => Ok(json!({})),
        }
    });
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the slow write", || async {
        let appends = calls_to(&s, "session::append");
        appends
            .iter()
            .any(|p| p["entry_id"].as_str().unwrap().contains("_after"))
    })
    .await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.manager.shutdown().await;
    let id = child("child-1");
    assert_eq!(
        statuses(&s, &id),
        [working(), ("error".into(), Some(LOST.into()))]
    );
}

#[tokio::test]
async fn a_shutdown_does_not_wait_out_the_writes_a_hung_engine_retries() {
    let script =
        json!({"prompts": [{"updates": [announce("child-1", "Explore")], "then": "stall"}]});
    let run = RunTimings {
        shutdown: Duration::from_millis(300),
        ..fast_run()
    };
    let s = start(script, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let id = child("child-1");
    eventually("the child works", || async {
        statuses(&s, &id) == [working()]
    })
    .await;
    for function_id in ["session::set-status", "session::append"] {
        s.host.answer_with(function_id, |_| Err(HANG.into()));
    }
    let started = std::time::Instant::now();
    s.manager.shutdown().await;
    // Each write alone hangs for seconds.
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_shutdown_past_its_deadline_ends_a_parked_process_and_its_writes() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")]}]});
    let run = RunTimings {
        shutdown: Duration::from_millis(300),
        ..fast_run()
    };
    let s = start(script, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    for function_id in ["session::set-status", "session::append"] {
        s.host
            .answer_with(function_id, |_| Err("the engine hangs".into()));
    }
    s.manager.shutdown().await;
    // The stop reached the parked reader before the deadline.
    assert_eq!(
        statuses(&s, &child("child-1")),
        [working(), ("error".into(), Some(LOST.into()))]
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    // A process left running would go on retrying its writes.
    let calls = s.host.calls().len();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(s.host.calls().len(), calls);
}

#[tokio::test]
async fn a_shutdown_does_not_wait_out_a_parked_process_write_in_flight() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")]}]});
    let run = RunTimings {
        shutdown: Duration::from_millis(300),
        ..fast_run()
    };
    let s = start(script, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    for function_id in ["session::set-status", "session::append"] {
        s.host.answer_with(function_id, |_| Err(HANG.into()));
    }
    let started = std::time::Instant::now();
    s.manager.shutdown().await;
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    // The stop's first write was under way when the deadline cut it.
    assert_eq!(
        statuses(&s, &child("child-1")),
        [working(), ("error".into(), Some(LOST.into()))]
    );
}

#[tokio::test]
async fn a_shutdown_while_a_turn_parks_its_process_ends_its_children_as_lost() {
    let progress = |text: &str| {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c9",
               "content": [{"type": "content", "content": {"type": "text", "text": text}}]})
    };
    // The second progress comes within the stream batch, so it is held
    // until the turn parks the process.
    let script = json!({"prompts": [
        {"updates": [announce("child-1", "Explore")], "later_delay_ms": 20, "later": [c9()]},
        {"updates": [progress("start"), progress("half"), msg("second")]},
    ]});
    let run = RunTimings {
        shutdown: Duration::from_secs(1),
        ..fast_run()
    };
    let s = start(script, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the call between turns", || async {
        s.host
            .transcript("s1")
            .iter()
            .any(|e| e["id"] == "e_t1_after_1_assistant")
    })
    .await;
    let held = |p: &Value| p["content"].to_string().contains("half");
    s.host
        .answer_with("session::update-message", move |payload| {
            match held(payload) {
                true => Err(HANG.into()),
                false => Ok(json!({})),
            }
        });
    s.turn("s1", "t2", json!({})).await.unwrap();
    eventually("the hung write", || async {
        calls_to(&s, "session::update-message").iter().any(held)
    })
    .await;
    s.manager.shutdown().await;
    assert_eq!(
        statuses(&s, &child("child-1")),
        [working(), ("error".into(), Some(LOST.into()))]
    );
}

#[tokio::test]
async fn a_child_writes_with_the_conversations_current_model() {
    let script = json!({"prompts": [
        {"updates": [announce("child-1", "Explore")]},
        {"updates": [on("child-1", msg("later")), state("child-1", finished())]},
    ]});
    let s = start(script, fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.turn("s1", "t2", json!({"model": "fake-fast"}))
        .await
        .unwrap();
    s.completed("s1", "t2").await;
    let id = child("child-1");
    ended(&s, &id).await;
    let entries = s.host.transcript(&id);
    let message = entries
        .iter()
        .find(|e| e["message"]["role"] == "assistant")
        .unwrap();
    assert_eq!(message["message"]["model"], "fake-fast");
}

#[tokio::test]
async fn a_load_drops_the_childrens_replay_and_takes_their_states_after_it() {
    let script = json!({"prompts": [{"updates": [
        announce("child-1", "Explore"),
        on("child-1", msg("first words")),
        state("child-1", finished()),
    ]}]});
    let s = start(script, idle(200)).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;

    // The next process can only load: it replays the child, then reports it.
    let caps = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    s.agent.rewrite(json!({
        "answers": {"initialize": {"result": caps}},
        "before": {"session/load": [
            announce("child-1", "Explore"),
            on("child-1", msg("replayed words")),
            state("child-1", finished()),
        ]},
        "after": {"session/load": [state("child-1", finished())]},
        "prompts": [{"updates": [msg("ok")]}],
    }));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    assert!(s.methods().iter().any(|m| m == "session/load"));
    let id = child("child-1");
    assert_eq!(said(&s, &id), "first words");
    assert_eq!(statuses(&s, &id), [working(), done(), done()]);
    assert_eq!(cards(&s, "s1").len(), 1);
}

#[tokio::test]
async fn a_shutdown_waits_for_a_stop_a_turn_found_under_way() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")]}]});
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(300)),
        ..idle(100)
    };
    let s = start(script.clone(), run).await;
    // This process's idle stop waits out its close, which never answers.
    let mut hung = script;
    hung["answers"] = json!({"session/close": {"hang": true}});
    s.agent.rewrite(hung);
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the idle stop began", || async {
        s.methods().iter().any(|m| m == "session/close")
    })
    .await;
    // The next turn starts a process of its own meanwhile.
    s.agent
        .rewrite(json!({"prompts": [{"updates": [msg("ok")]}]}));
    s.turn("s1", "t2", json!({})).await.unwrap();
    s.completed("s1", "t2").await;
    let id = child("child-1");
    assert_eq!(statuses(&s, &id), [working()]);
    s.manager.shutdown().await;
    assert_eq!(
        statuses(&s, &id),
        [working(), ("error".into(), Some(LOST.into()))]
    );
}

#[tokio::test]
async fn a_shutdown_stops_a_parked_process_while_another_conversations_stop_hangs() {
    let script = json!({"prompts": [{"updates": [announce("child-1", "Explore")]}]});
    let run = RunTimings {
        shutdown: Duration::from_secs(1),
        ..fast_run()
    };
    let s = start(script, run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    s.agent.rewrite(
        json!({"prompts": [{"updates": [announce("child-2", "Check")], "then": "stall"}]}),
    );
    s.turn("s2", "t1", json!({})).await.unwrap();
    let other = child_session_id("s2", "child-2");
    eventually("the other child works", || async {
        statuses(&s, &other) == [working()]
    })
    .await;
    // Only the other conversation's writes hang.
    let hung = other.clone();
    s.host.answer_with("session::set-status", move |payload| {
        match payload["session_id"] == hung.as_str() {
            true => Err(HANG.into()),
            false => Ok(json!({})),
        }
    });
    s.manager.shutdown().await;
    assert_eq!(
        statuses(&s, &child("child-1")),
        [working(), ("error".into(), Some(LOST.into()))]
    );
}

#[tokio::test]
async fn a_busy_child_between_turns_does_not_hold_off_the_next_turn() {
    const RETITLES: usize = 600;
    let retitles: Vec<Value> = (0..RETITLES)
        .map(|n| {
            json!({"sessionUpdate": "subagent_update", "sessionId": "child-1",
                   "title": format!("Step {n}")})
        })
        .collect();
    let script = json!({"prompts": [
        {"updates": [announce("child-1", "Explore")], "later_delay_ms": 20, "later": retitles},
        {"updates": [msg("second")]},
    ]});
    let s = start(script, fast_run()).await;
    // Each retitle is written more slowly than the next one comes.
    s.host
        .answer_with("session::patch-meta", |_| Err(SLOW.into()));
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    eventually("the child is busy", || async {
        !calls_to(&s, "session::patch-meta").is_empty()
    })
    .await;
    s.turn("s1", "t2", json!({})).await.unwrap();
    // Not timed: the turn ends before the child's backlog is all handled,
    // which takes 30 s; waiting for every retitle would end it only then.
    let completed = || {
        let mut reports = s.host.reports("s1").into_iter();
        reports.find(|r| r["turn_id"] == "t2" && r["kind"] == "completed")
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let report = loop {
        if let Some(report) = completed() {
            break report;
        }
        assert!(tokio::time::Instant::now() < deadline, "t2 never completed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(report["status"], "completed");
    assert!(calls_to(&s, "session::patch-meta").len() < RETITLES);
}

#[tokio::test]
async fn a_loss_cut_off_before_its_status_is_written_ends_the_child_on_the_next_try() {
    let host = FakeHost::new();
    sessions_echo(&host);
    let mut subagents = Subagents::new(host.clone(), "s1", "acp-fake", Duration::ZERO);
    let mut mapper = Mapper::new("t1");
    let announced = announce("child-1", "Explore");
    subagents
        .conversation(&announced, Some("t1"), &mut mapper)
        .await;
    assert!(subagents.working());
    // The first loss status hangs, as a shutdown cuts it off.
    let hung = AtomicBool::new(false);
    host.answer_with("session::set-status", move |_| {
        match hung.swap(true, Ordering::SeqCst) {
            false => Err(HANG.into()),
            true => Ok(json!({})),
        }
    });
    let cut = tokio::time::timeout(Duration::from_millis(200), subagents.lose(&mut mapper));
    assert!(cut.await.is_err());
    subagents.lose(&mut mapper).await;
    let id = child("child-1");
    let written: Vec<Value> = host
        .calls()
        .into_iter()
        .filter(|(f, p)| f == "session::set-status" && p["session_id"] == id)
        .map(|(_, p)| p["status"].clone())
        .collect();
    assert_eq!(written, ["working", "error", "error"]);
    assert!(!subagents.working());
}

#[tokio::test]
async fn a_card_result_cut_off_before_it_is_written_is_written_by_the_stop() {
    let host = FakeHost::new();
    sessions_echo(&host);
    let mut subagents = Subagents::new(host.clone(), "s1", "acp-fake", Duration::ZERO);
    let mut mapper = Mapper::new("t1");
    let announced = announce("child-1", "Explore");
    subagents
        .conversation(&announced, Some("t1"), &mut mapper)
        .await;
    let card = card_id("child-1");
    let result = |w: &Write| matches!(w, Write::AppendResult { call_id, .. } if *call_id == card);
    // The child ends; the caller is cut off before it writes the card's result.
    let finish = state("child-1", finished());
    let writes = subagents
        .conversation(&finish, Some("t1"), &mut mapper)
        .await;
    assert!(writes.iter().any(result));
    assert!(!subagents.working());
    let again = subagents.lose(&mut mapper).await;
    assert_eq!(again.iter().filter(|w| result(w)).count(), 1);
    // Once the caller wrote it, no stop writes it again.
    subagents.settled();
    assert!(subagents.lose(&mut mapper).await.is_empty());
}

/// Subagents with `child-1` and its own child `child-2`, both working.
async fn nested(host: &std::sync::Arc<FakeHost>, mapper: &mut Mapper) -> Subagents {
    sessions_echo(host);
    let mut subagents = Subagents::new(host.clone(), "s1", "acp-fake", Duration::ZERO);
    let announced = announce("child-1", "Explore");
    subagents.conversation(&announced, Some("t1"), mapper).await;
    let announced = announce("child-2", "Dig");
    subagents
        .child(Some("child-1"), &announced, Some("t1"))
        .await;
    subagents
}

/// The appends of `child-2`'s card result to `child-1`'s session.
fn nested_results(host: &FakeHost) -> usize {
    let (on, card) = (child("child-1"), card_id("child-2"));
    let calls = host.calls().into_iter();
    calls
        .filter(|(f, p)| {
            f == "session::append"
                && p["session_id"] == on
                && p["message"]["function_call_id"] == card
        })
        .count()
}

#[tokio::test]
async fn a_nested_childs_end_cut_off_before_its_status_still_gets_its_card_result() {
    let host = FakeHost::new();
    let mut mapper = Mapper::new("t1");
    let mut subagents = nested(&host, &mut mapper).await;
    let hung = AtomicBool::new(false);
    host.answer_with("session::set-status", move |_| {
        match hung.swap(true, Ordering::SeqCst) {
            false => Err(HANG.into()),
            true => Ok(json!({})),
        }
    });
    // A stop aborts the update while it holds `child-1`'s transcript.
    let finish = state("child-2", finished());
    let update = subagents.child(Some("child-1"), &finish, Some("t1"));
    let cut = tokio::time::timeout(Duration::from_millis(200), update);
    assert!(cut.await.is_err());
    subagents.lose(&mut mapper).await;
    assert_eq!(nested_results(&host), 1);
    assert!(!subagents.working());
}

#[tokio::test]
async fn a_nested_card_result_cut_off_before_it_is_written_is_written_by_the_stop() {
    let host = FakeHost::new();
    let mut mapper = Mapper::new("t1");
    let mut subagents = nested(&host, &mut mapper).await;
    let card = card_id("child-2");
    let hung = AtomicBool::new(false);
    host.answer_with("session::append", move |p| {
        if p["message"]["function_call_id"] != card.as_str() || hung.swap(true, Ordering::SeqCst) {
            return Ok(json!({}));
        }
        Err(HANG.into())
    });
    let finish = state("child-2", finished());
    let update = subagents.child(Some("child-1"), &finish, Some("t1"));
    let cut = tokio::time::timeout(Duration::from_millis(200), update);
    assert!(cut.await.is_err());
    assert_eq!(nested_results(&host), 1);
    subagents.lose(&mut mapper).await;
    assert_eq!(nested_results(&host), 2);
}
