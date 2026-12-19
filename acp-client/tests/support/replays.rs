//! The shapes two agents replay on `session/load`, with made-up ids and texts; `note` is iii's note as the code builds it.

use acp_client::history::{Replay, from_replay};
use serde_json::{Value, json};

fn chunk(kind: &str, text: &str, id: Option<&str>) -> Value {
    let mut update = json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}});
    if let Some(id) = id {
        update["messageId"] = json!(id);
    }
    update
}

pub fn user_chunk(text: &str, id: Option<&str>) -> Value {
    chunk("user_message_chunk", text, id)
}

pub fn agent_chunk(text: &str, id: Option<&str>) -> Value {
    chunk("agent_message_chunk", text, id)
}

pub fn thought_chunk(text: &str, id: Option<&str>) -> Value {
    chunk("agent_thought_chunk", text, id)
}

/// One chunk per message, each with an id; a thought has an id of its own and may be empty; the note and the person's text share one chunk.
pub fn opencode_replay(note: &str) -> Vec<Value> {
    vec![
        user_chunk("Remember the word cobalt for later.", Some("msg_u1")),
        thought_chunk("", Some("msg_a1:reasoning:0")),
        agent_chunk("Noted.", Some("msg_a1")),
        user_chunk(
            &format!("{note}\nWhich word did I give you?"),
            Some("msg_u2"),
        ),
        thought_chunk("The person asks for the word.", Some("msg_a2:reasoning:0")),
        agent_chunk("cobalt", Some("msg_a2")),
        user_chunk("Read notes.txt in this folder.", Some("msg_u3")),
        json!({"sessionUpdate": "tool_call", "toolCallId": "call_1", "title": "read", "kind": "read",
               "status": "pending", "locations": [{"path": "/work/app/notes.txt"}],
               "rawInput": {"path": "/work/app/notes.txt"}}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "call_1", "status": "completed",
               "content": [{"type": "content", "content": {"type": "text", "text": "granite"}}],
               "rawOutput": {"metadata": {"truncated": false}}}),
        agent_chunk("The file says granite.", Some("msg_a3")),
    ]
}

/// The person's chunks carry no id and the note is a chunk of its own; replies have `step-N` ids; no thoughts; a call arrives completed, with `rawOutput` and no `content`.
pub fn antigravity_replay(note: &str) -> Vec<Value> {
    vec![
        user_chunk("Remember the word cobalt for later.", None),
        agent_chunk("Noted.", Some("step-1")),
        user_chunk(note, None),
        user_chunk("Which word did I give you?", None),
        agent_chunk("cobalt", Some("step-4")),
        user_chunk("Read notes.txt in this folder.", None),
        json!({"sessionUpdate": "tool_call", "toolCallId": "call_9", "title": "File notes.txt", "kind": "read",
               "status": "completed", "locations": [{"path": "/work/app/notes.txt"}],
               "rawInput": {"Path": "/work/app/notes.txt"}, "rawOutput": "1: granite"}),
        agent_chunk("The file says granite.", Some("step-9")),
    ]
}

/// pi-acp's shapes: a shell command comes completed or failed with a
/// terminal item, then its output and exit only in a later update's `_meta`;
/// another tool comes completed with pi's whole message as `rawOutput`, then
/// its text in a later update; the person's chunks and replies carry no id.
pub fn pi_replay() -> Vec<Value> {
    let terminal = |id: &str, status: &str, command: &str| {
        json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": command, "kind": "execute",
               "status": status, "rawInput": {"command": command},
               "content": [{"type": "terminal", "terminalId": id}],
               "_meta": {"terminal_info": {"terminal_id": id, "cwd": "/work/app"}}})
    };
    let output = |id: &str, status: &str, data: &str, code: i64| {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
               "_meta": {"terminal_output": {"terminal_id": id, "data": data},
                         "terminal_exit": {"terminal_id": id, "exit_code": code, "signal": null}}})
    };
    let read = json!({"role": "toolResult", "toolCallId": "call_3", "toolName": "read",
                      "content": [{"type": "text", "text": "granite"}], "isError": false, "timestamp": 1});
    vec![
        user_chunk("List the files, then run the tests.", None),
        agent_chunk("Listing.", None),
        terminal("call_1", "completed", "ls"),
        output("call_1", "completed", "a.txt\nb.txt\n", 0),
        terminal("call_2", "failed", "make test"),
        output("call_2", "failed", "boom\n\nCommand exited with code 2", 1),
        json!({"sessionUpdate": "tool_call", "toolCallId": "call_3", "title": "read", "kind": "read",
               "status": "completed", "locations": [{"path": "/work/app/notes.txt"}],
               "rawInput": {"path": "notes.txt"}, "rawOutput": read}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "call_3", "status": "completed",
               "content": [{"type": "content", "content": {"type": "text", "text": "granite"}}],
               "rawOutput": read}),
        agent_chunk("The tests fail.", None),
    ]
}

/// The rows without their `timestamp`.
pub fn untimed(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .cloned()
        .map(|mut row| {
            if let Some(row) = row.as_object_mut() {
                row.remove("timestamp");
            }
            row
        })
        .collect()
}

/// The rows `from_replay` makes of `updates`, untimed.
pub fn untimed_rows(updates: Vec<Value>, harness: &str) -> Vec<Value> {
    let mut replay = Replay::default();
    for update in updates {
        replay.push(update);
    }
    untimed(&from_replay(replay, harness, 0).rows)
}
