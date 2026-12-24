//! Writing to the Chat transcript (session-manager), and the shapes the Chat
//! apps draw.

use std::sync::{Arc, LazyLock};

use iii_sdk::{CallAction, CallRequest};
use regex::Regex;
use serde_json::{Value, json};

use crate::cli::config::{NS, PROVIDER};
use crate::cli::sess::Due;
use crate::cli::util::{now_ms, random_hex, sleep_ms};
use crate::cli::worker::Worker;

/// How much of a tool result the Chat gets.
pub const MAX_RESULT_CHARS: usize = 256 * 1024;
/// What the harness did not take goes again after this, times the tries so
/// far (30 at most), and no more after so many.
const DUE_AFTER_MS: u64 = if cfg!(test) { 100 } else { 10_000 };
const DUE_TRIES: u32 = 100;
/// The harness's wrapper for a call: the Chat apps show its `description` as the call's label.
pub const AGENT_CALL: &str = "agent_call";
/// How much of a call's arguments, still arriving, the Chat gets.
pub const STREAMING_TAIL: usize = 400;

impl Worker {
    pub async fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> anyhow::Result<Value> {
        #[cfg(test)]
        {
            // A block of its own: the lock is not held while the answer waits.
            let answer = (self
                .calls
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_mut())
            .map(|calls| {
                calls.push((function_id.to_string(), payload.clone()));
                let reply = self
                    .replies
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(function_id)
                    .cloned();
                reply.map_or_else(|| serde_json::json!({}), |r| r(&payload))
            });
            if let Some(answer) = answer {
                if let Some(ms) = answer.get("__wait_ms").and_then(Value::as_u64) {
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                    if let Some(calls) =
                        (self.calls.lock().unwrap_or_else(|p| p.into_inner())).as_mut()
                    {
                        calls.push((format!("{function_id}#answered"), payload.clone()));
                    }
                }
                if let Some(error) = answer.get("__error").and_then(|e| e.as_str()) {
                    return Err(anyhow::anyhow!("{function_id}: {error}"));
                }
                return Ok(answer);
            }
        }
        self.iii
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .map_err(|e| anyhow::anyhow!("{function_id}: {e}"))
    }

    /// Fire and forget.
    pub fn call_void(&self, function_id: &str, payload: Value) {
        #[cfg(test)]
        if let Some(calls) = self
            .calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            calls.push((function_id.to_string(), payload));
            return;
        }
        let iii = self.iii.clone();
        let function_id = function_id.to_string();
        tokio::spawn(async move {
            let _ = iii
                .call(CallRequest {
                    function_id,
                    payload,
                    action: Some(CallAction::Void),
                    timeout_ms: None,
                })
                .await;
        });
    }

    /// A Chat write, tried a few times.
    pub async fn write(&self, function_id: &str, payload: Value) -> Option<Value> {
        for attempt in 1..=5 {
            match self.call(function_id, payload.clone(), 10_000).await {
                Ok(v) => return Some(v),
                Err(error) if attempt == 5 => tracing::warn!(%error, "chat write failed"),
                Err(_) => sleep_ms(300).await,
            }
        }
        None
    }

    /// Sends `due`, which `id` keeps; true once the harness has it. Else it
    /// goes again, later and later, and an entry behind an older one after it
    /// ([`Self::send_all_due`]).
    pub(crate) async fn send_due(self: &Arc<Self>, id: &str, due: &Due) -> bool {
        self.save_state();
        let waits = self.with(id, |s| {
            let at = s.due.iter().position(|d| due.is_entry() && d.is(due))?;
            let (before, on) = s.due.split_at_mut(at);
            (before.iter())
                .any(|d| d.is_entry() && d.tries < DUE_TRIES)
                .then(|| on[0].next_ms = 0)
        });
        if waits.flatten().is_some() {
            return false;
        }
        let taken = self.write(&due.function, due.payload.clone()).await;
        let left = self.with(id, |s| {
            let at = s.due.iter().position(|d| d.is(due))?;
            if taken.is_some() {
                s.due.remove(at);
                return None;
            }
            let due = &mut s.due[at];
            due.tries += 1;
            due.next_ms = now_ms() + DUE_AFTER_MS * u64::from(due.tries.min(30));
            Some(())
        });
        self.save_state();
        left.flatten().is_none()
    }

    /// Sends again, off the tick and in their order, what is due in `id`.
    pub(crate) fn send_all_due(self: &Arc<Self>, id: &str) {
        let now = now_ms();
        let due = self.with(id, |s| {
            // The entries behind one whose time has not come wait with it.
            let mut waits = false;
            let due = s.due.iter_mut().filter(|d| {
                let left = d.tries < DUE_TRIES;
                let now = left && d.next_ms <= now && !(waits && d.is_entry());
                waits |= left && !now && d.is_entry();
                now
            });
            due.map(|d| {
                d.next_ms = u64::MAX;
                d.clone()
            })
            .collect::<Vec<_>>()
        });
        let Some(due) = due.filter(|due| !due.is_empty()) else {
            return;
        };
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            for due in due {
                me.send_due(&id, &due).await;
            }
        });
    }

    /// `origin` for entries written while a turn runs.
    pub fn origin_of(&self, id: &str) -> Value {
        match self.with(id, |s| s.turn_id()).flatten() {
            Some(turn) => json!({ "turn_id": turn }),
            None => Value::Null,
        }
    }

    pub async fn append(&self, id: &str, entry_id: String, message: Value) {
        let mut payload = json!({ "session_id": id, "entry_id": entry_id, "message": message });
        let origin = self.origin_of(id);
        if !origin.is_null() {
            payload["origin"] = origin;
        }
        self.write("session::append", payload).await;
    }

    pub async fn notice(&self, id: &str, message: &str) {
        self.notice_about(id, message, None).await
    }

    /// A notice about the card `question`, tagged `data.question_id`: an
    /// app that shows the card's relay state hides it (permission-requests
    /// §6.3); an older app reads it.
    pub async fn notice_about(&self, id: &str, message: &str, question: Option<&str>) {
        // A notice may quote a tool's input or the terminal: no hidden text,
        // and none of Claude Code's sign-in words (`accounts.rs`).
        let message = crate::cli::labels::sanitize(
            &crate::cli::accounts::without_sign_in_words(message),
            true,
        );
        let mut data = json!({ "reason": "info", "message": message });
        if let Some(question) = question {
            data["question_id"] = json!(question);
        }
        let mut payload = json!({
            "session_id": id,
            "entry_id": format!("cc_n_{}_{}", now_ms(), random_hex(3)),
            "custom": { "custom_type": "notice", "data": data },
        });
        let origin = self.origin_of(id);
        if !origin.is_null() {
            payload["origin"] = origin;
        }
        self.write("session::append", payload).await;
    }

    /// What a slash command printed: one short line as a notice, more as a
    /// block in an assistant entry.
    pub async fn command_output(&self, id: &str, text: &str, block: bool) {
        // Claude Code's sign-in words reach no one (`accounts.rs`).
        let body = crate::cli::accounts::without_sign_in_words(&command_text(text)).into_owned();
        if body.is_empty() {
            return;
        }
        if !block && !body.contains('\n') && body.chars().count() <= 200 {
            return self.notice(id, &body).await;
        }
        self.append(
            id,
            format!("cc_o_{}_{}", now_ms(), random_hex(3)),
            json!({
                "role": "assistant",
                "content": [{ "type": "text", "text": format!("```\n{body}\n```") }],
                "stop_reason": "end",
                "agent": NS, "provider": PROVIDER, "model": "claude-code", "timestamp": now_ms(),
            }),
        )
        .await;
    }
}

/// Text without terminal colours and styles.
pub fn plain_text(text: &str) -> String {
    static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
    ANSI.replace_all(text, "")
        .replace('\r', "")
        .trim()
        .to_string()
}

/// A command's output as the Chat shows it: the plain text Claude Code wrote
/// (such as "Unknown command: /x").
pub fn command_text(text: &str) -> String {
    plain_text(text)
}

pub fn tool_function_id(name: &str) -> String {
    match name.strip_prefix("mcp__") {
        Some(rest) => rest.replace("__", "::"),
        None => format!("claude-code::{name}"),
    }
}

pub fn stop_reason(raw: Option<&str>) -> &'static str {
    match raw {
        Some("tool_use") => "function_call",
        Some("max_tokens") => "length",
        Some("refusal") => "error",
        _ => "end",
    }
}

/// A tool call as the Chat shows it: `agent_call { function, description,
/// payload }`, the way the harness writes its own calls. While the arguments
/// stream (`partial` is the raw JSON so far), `_streaming` stands in for the
/// payload. The result entry names the real function and pairs by call id.
pub fn call_block(
    id: &str,
    name: &str,
    input: &Value,
    partial: Option<&str>,
    ctx: &crate::cli::labels::LabelCtx,
) -> Value {
    let function = tool_function_id(name);
    let mut args = json!({ "function": function });
    if let Some(description) = crate::cli::labels::describe_call(name, input, ctx) {
        args["description"] = Value::String(description);
    }
    match partial {
        Some(raw) => {
            let tail: String = {
                let chars: Vec<char> = raw.chars().collect();
                chars[chars.len().saturating_sub(STREAMING_TAIL)..]
                    .iter()
                    .collect()
            };
            args["_streaming"] = Value::String(tail);
        }
        None => args["payload"] = input.clone(),
    }
    json!({ "type": "function_call", "id": id, "function_id": AGENT_CALL, "arguments": args })
}

/// The Chat's blocks for an assistant message's content, and the calls in it
/// (call id, function id).
pub fn map_assistant_blocks(
    blocks: &Value,
    ctx: &crate::cli::labels::LabelCtx,
) -> (Vec<Value>, Vec<(String, String)>) {
    let mut out = Vec::new();
    let mut calls = Vec::new();
    for b in blocks.as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("text") => {
                if let Some(text) = b["text"].as_str().filter(|t| !t.is_empty()) {
                    out.push(json!({ "type": "text", "text": text }));
                }
            }
            Some("thinking") => {
                if let Some(text) = b["thinking"].as_str().filter(|t| !t.is_empty()) {
                    out.push(json!({ "type": "thinking", "text": text }));
                }
            }
            Some("tool_use") => {
                if let (Some(id), Some(name)) = (b["id"].as_str(), b["name"].as_str()) {
                    let input = if b["input"].is_object() {
                        b["input"].clone()
                    } else {
                        json!({})
                    };
                    calls.push((id.to_string(), tool_function_id(name)));
                    out.push(call_block(id, name, &input, None, ctx));
                }
            }
            _ => {}
        }
    }
    (out, calls)
}

pub fn map_result_content(raw: &Value) -> Value {
    let mut text = match raw {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| match b["type"].as_str() {
                Some("text") => b["text"].as_str().map(str::to_string),
                Some("image") => Some("[image]".to_string()),
                _ => None,
            })
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    if text.len() > MAX_RESULT_CHARS {
        let mut cut = MAX_RESULT_CHARS;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n… [truncated]");
    }
    json!([{ "type": "text", "text": text }])
}

pub fn user_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// A task notification's summary as Claude Code wrote it (such as
/// "Background command … completed (exit code 0)").
pub fn task_summary(text: &str) -> String {
    static SUMMARY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<summary>(.*?)</summary>").unwrap());
    SUMMARY
        .captures(text)
        .map(|c| c[1].trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "A background task finished.".to_string())
}

/// A stable Chat session id for a sub-agent (a UUID from the parent and the agent id).
pub fn child_session_id(parent_id: &str, agent_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let h: String = Sha256::digest(format!("{parent_id}:{agent_id}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(
        "{}-{}-4{}-a{}-{}",
        &h[0..8],
        &h[8..12],
        &h[13..16],
        &h[17..20],
        &h[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_output_is_claude_codes_plain_text() {
        assert_eq!(
            command_text("Unknown command: /xyz"),
            "Unknown command: /xyz"
        );
        assert_eq!(command_text("\x1b[1mDone\x1b[0m\r"), "Done");
    }

    #[test]
    fn tool_ids_follow_the_chat() {
        assert_eq!(tool_function_id("Bash"), "claude-code::Bash");
        assert_eq!(
            tool_function_id("mcp__notes__read_item"),
            "notes::read_item"
        );
    }

    #[test]
    fn results_are_text_and_bounded() {
        assert_eq!(map_result_content(&json!("ok"))[0]["text"], "ok");
        let blocks = json!([{ "type": "text", "text": "a" }, { "type": "image" }]);
        assert_eq!(map_result_content(&blocks)[0]["text"], "a\n[image]");
        let long = "é".repeat(MAX_RESULT_CHARS);
        assert!(
            map_result_content(&json!(long))[0]["text"]
                .as_str()
                .unwrap()
                .ends_with("[truncated]")
        );
    }

    #[test]
    fn child_ids_look_like_uuids_and_stay_put() {
        let a = child_session_id("p", "a1");
        assert_eq!(a, child_session_id("p", "a1"));
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert_eq!(&a[19..20], "a");
    }

    #[test]
    fn task_summaries_read_as_claude_code_wrote_them() {
        let notice = |summary: &str| {
            task_summary(&format!(
                "<task-notification><summary>{summary}</summary></task-notification>"
            ))
        };
        for summary in [
            r#"Agent "List files" finished"#,
            r#"Background command "grep x" completed (exit code 1: No matches found)"#,
            r#"Agent "Review" stopped at its 20-turn limit (partial result; SendMessage to task-id to continue)"#,
            r#"Monitor "CI" stream ended"#,
            "Background command done",
        ] {
            assert_eq!(notice(summary), summary);
        }
        assert_eq!(notice("  spaced out \n"), "spaced out");
        assert_eq!(
            task_summary("<task-notification>"),
            "A background task finished."
        );
        assert_eq!(
            task_summary("<task-notification><summary> </summary></task-notification>"),
            "A background task finished."
        );
    }
}
