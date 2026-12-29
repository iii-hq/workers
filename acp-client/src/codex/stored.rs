//! What Codex has stored of its threads: the rows of the list, and an old
//! thread's messages as the updates a replay sends. Reading them opens
//! nothing, so a thread that another Codex works in can be read too, and an
//! archived one (tried with 0.156.0 and 0.180.0).

use serde_json::{Value, json};

use super::items::Items;
use crate::sessions::MAX_TITLE_CHARS;

/// Threads a person began, wherever: not those of sub-agents or `codex exec`.
pub const SOURCES: [&str; 4] = ["cli", "vscode", "appServer", "unknown"];

/// A thread as a row of `session/list`.
pub fn row(thread: &Value) -> Value {
    let words = |key: &str| {
        let words = thread[key].as_str().unwrap_or_default().split_whitespace();
        let words = words.collect::<Vec<_>>().join(" ");
        Some(words.chars().take(MAX_TITLE_CHARS).collect::<String>())
            .filter(|words| !words.is_empty())
    };
    json!({
        "sessionId": thread["id"],
        "cwd": thread["cwd"],
        "title": words("name").or_else(|| words("preview")),
        "updatedAt": thread["updatedAt"].as_i64().map(crate::uploads::utc),
    })
}

/// What a stored `turn` says and did.
pub fn updates(turn: &Value) -> Vec<Value> {
    let mut items = Items::default();
    let stored = turn["items"].as_array().into_iter().flatten();
    let mut updates: Vec<Value> = stored.flat_map(|item| items.stored(item)).collect();
    updates.extend(items.finish(true));
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::SAID_ALOUD;

    #[test]
    fn a_thread_is_listed_by_its_name_or_else_its_first_message() {
        let mut thread = json!({"id": "t", "cwd": "/w", "name": null,
            "preview": "Fix\n  the build ", "updatedAt": 1_798_547_074});
        let row = |thread: &Value| super::row(thread);
        assert_eq!(
            row(&thread),
            json!({"sessionId": "t", "cwd": "/w", "title": "Fix the build",
                   "updatedAt": "2026-12-29T12:24:34Z"})
        );
        thread["name"] = json!("The build");
        assert_eq!(row(&thread)["title"], "The build");
        for key in ["name", "preview"] {
            thread[key] = json!(" ");
        }
        assert_eq!(row(&thread)["title"], Value::Null);
    }

    #[test]
    fn a_stored_turn_is_what_was_said_and_done() {
        let turn = json!({"items": [
            {"type": "userMessage", "id": "u", "content": [
                {"type": "text", "text": "Look at this"},
                {"type": "localImage", "path": "/w/p.png"},
                {"type": "text", "text": "and that"},
                {"type": "text", "text": format!("{SAID_ALOUD}then.]\nSaid aloud: hi")},
            ]},
            {"type": "reasoning", "id": "r", "summary": ["I think."], "content": []},
            {"type": "commandExecution", "id": "c", "command": "/bin/bash -lc 'echo hi'",
             "cwd": "/w", "status": "completed", "commandActions": [],
             "aggregatedOutput": "hi\n", "exitCode": 0},
            {"type": "agentMessage", "id": "m", "text": "done"},
        ]});
        let updates = updates(&turn);
        let kinds: Vec<&str> = updates
            .iter()
            .map(|update| update["sessionUpdate"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "user_message_chunk",
                "agent_thought_chunk",
                "tool_call_update",
                "terminal_update",
                "tool_call_update",
                "agent_message_chunk",
            ]
        );
        assert_eq!(updates[0]["content"]["text"], "Look at this\n\nand that");
        assert_eq!(updates[2]["title"], "echo hi");
        assert_eq!(updates[4]["status"], "completed");
        assert_eq!(updates[5]["content"]["text"], "done");
    }

    #[test]
    fn a_skill_picked_without_a_word_is_named() {
        let turn = json!({"items": [{"type": "userMessage", "id": "u",
            "content": [{"type": "skill", "name": "review", "path": "/s"}]}]});
        assert_eq!(updates(&turn)[0]["content"]["text"], "review");
    }

    #[test]
    fn a_message_of_a_picture_alone_still_counts_as_one() {
        let turn = json!({"items": [{"type": "userMessage", "id": "u",
            "content": [{"type": "localImage", "path": "/w/p.png"}]}]});
        let updates = updates(&turn);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["content"], json!({"type": "image"}));
    }

    #[test]
    fn a_command_cut_off_with_its_turn_did_not_succeed() {
        let turn = json!({"items": [{"type": "commandExecution", "id": "c",
            "command": "sleep 60", "cwd": "/w", "status": "inProgress", "commandActions": []}]});
        assert_eq!(updates(&turn).last().unwrap()["status"], "failed");
    }
}
