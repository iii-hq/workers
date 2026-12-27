//! Whether the call a permission card asks about ended without its hook.
//!
//! Claude Code may end a call while its `PermissionRequest` hook still waits:
//! its own safety check asks for two minutes (also with permissions skipped)
//! and then refuses the call, and it leaves the hook running. Its transcript
//! says so: the call has its result.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::cli::background::timestamp_ms;
use crate::cli::mirror::read_at;
use crate::cli::worker::Worker;

/// How often a waiting card looks at the transcript.
const LOOK_MS: u64 = if cfg!(test) { 100 } else { 1_000 };
/// How much of the transcript from before the card is read: the call was
/// made right before it.
const BEFORE: u64 = 2 * 1024 * 1024;

/// The call a permission card asks about.
pub struct Call<'a> {
    pub tool: &'a str,
    pub input: &'a Value,
    /// Its id, when the hook's event has it.
    pub id: Option<&'a str>,
    /// The sub-agent that made it (the event's `agent_id`).
    pub agent: Option<&'a str>,
}

/// How a call ended with no answer from its hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// It ran: allowed outside the Chat.
    Ran,
    /// The person refused it in the terminal.
    Refused,
    /// Claude Code ended it by itself.
    ByClaude,
}

/// Whether `made` (a call as the transcript has it) may be the call the hook
/// gave `asked` for: Claude Code fills in a tool's defaults for the hook, so
/// a key only one of them has says nothing.
fn may_be(made: &Value, asked: &Value) -> bool {
    match (made.as_object(), asked.as_object()) {
        (Some(made), Some(asked)) => {
            let both = made.keys().filter(|k| asked.contains_key(*k)).count();
            (both > 0 || made.is_empty() && asked.is_empty())
                && made
                    .iter()
                    .all(|(k, v)| asked.get(k).is_none_or(|other| other == v))
        }
        _ => made == asked,
    }
}

/// How the call of a card opened at `since` ended, from the transcript
/// `text`. A hook does not name its call, so it is known by its tool and
/// input: None while any call that may be it has no result, for the card may
/// be about that one. A result from before the card is another call's.
fn ended(text: &str, call: &Call<'_>, since: u64) -> Option<Ended> {
    let mut made: HashMap<String, Option<Ended>> = HashMap::new();
    for line in text.lines().filter(|l| l.contains("\"tool_")) {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        for b in entry["message"]["content"].as_array().into_iter().flatten() {
            match b["type"].as_str() {
                Some("tool_use") => {
                    let Some(id) = b["id"].as_str() else { continue };
                    let its = match call.id {
                        Some(known) => id == known,
                        None => b["name"] == call.tool && may_be(&b["input"], call.input),
                    };
                    if its {
                        made.entry(id.to_string()).or_insert(None);
                    }
                }
                Some("tool_result") => {
                    let id = b["tool_use_id"].as_str().unwrap_or_default();
                    let before = entry["timestamp"]
                        .as_str()
                        .and_then(timestamp_ms)
                        .is_none_or(|at| at < since);
                    if before {
                        made.remove(id);
                    } else if let Some(end) = made.get_mut(id) {
                        *end = Some(match entry["toolDenialKind"].as_str() {
                            None => Ended::Ran,
                            Some("user-rejected") => Ended::Refused,
                            Some(_) => Ended::ByClaude,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    let ends: Option<Vec<Ended>> = made.into_values().collect();
    let ends = ends?;
    // Equal calls that ended in different ways: which one it was is not known.
    let first = *ends.first()?;
    Some(if ends.iter().all(|e| *e == first) {
        first
    } else {
        Ended::ByClaude
    })
}

impl Worker {
    /// While the card about `call`, opened at `since`, waits: answers once
    /// Claude Code's transcript has the call's result. Pends for good
    /// otherwise.
    pub async fn ended_without_hook(
        self: &Arc<Self>,
        id: &str,
        call: &Call<'_>,
        since: u64,
    ) -> Ended {
        // The transcript, where its reading starts, and its size then.
        let mut read: Option<(PathBuf, u64, u64)> = None;
        loop {
            tokio::time::sleep(Duration::from_millis(LOOK_MS)).await;
            let asks = match call.agent {
                Some(agent) => self.world().by_agent.get(agent).cloned(),
                None => Some(id.to_string()),
            };
            let Some(file) = asks.and_then(|asks| self.jsonl_path(&asks)) else {
                continue;
            };
            let Ok(size) = std::fs::metadata(&file).map(|m| m.len()) else {
                continue;
            };
            let start = match &read {
                Some((of, _, seen)) if *of == file && *seen == size => continue,
                Some((of, start, _)) if *of == file && *start <= size => *start,
                _ => size.saturating_sub(BEFORE),
            };
            let Ok(bytes) = read_at(&file, start, size - start) else {
                continue;
            };
            read = Some((file, start, size));
            if let Some(end) = ended(&String::from_utf8_lossy(&bytes), call, since) {
                return end;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Prevents: a call missed because the hook's input has the defaults
    // Claude Code filled in, or one taken for another of the same tool.
    #[test]
    fn a_call_is_known_by_what_both_inputs_have() {
        let made = json!({ "file_path": "/srv/shop/a.txt", "old_string": "a", "new_string": "b" });
        let mut asked = made.clone();
        asked["replace_all"] = json!(false);
        assert!(may_be(&made, &asked));
        asked["old_string"] = json!("c");
        assert!(!may_be(&made, &asked));
        assert!(!may_be(&json!({ "command": "ls" }), &json!({ "url": "x" })));
        assert!(may_be(&json!({}), &json!({})));
    }

    // Prevents: a call the hook named confused with an equal one.
    #[test]
    fn a_named_call_is_that_one_only() {
        let use_of = |id: &str| json!({ "message": { "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } }] } });
        let result = |id: &str| {
            json!({ "timestamp": "2026-12-23T10:00:00.000Z", "toolDenialKind": "permission-rule",
                "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": "x" }] } })
        };
        let input = json!({ "command": "ls" });
        let call = |id| Call {
            tool: "Bash",
            input: &input,
            id,
            agent: None,
        };
        let text = format!("{}\n{}\n{}\n", use_of("t1"), use_of("t2"), result("t1"));
        assert_eq!(ended(&text, &call(Some("t1")), 1), Some(Ended::ByClaude));
        assert_eq!(ended(&text, &call(Some("t2")), 1), None);
        assert_eq!(ended(&text, &call(None), 1), None);
    }
}
