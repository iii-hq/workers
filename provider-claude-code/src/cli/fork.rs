//! Side chats of a conversation (chat-harnesses H34): a copy of its Claude
//! Code session up to a reply, which the side chat's first message
//! continues.
//!
//! `claude --bg --resume <uuid>` copies a session only at its end: it
//! ignores `--resume-session-at` without a word (2.1.358). Print mode heeds
//! it, and a local command (`/rename`) makes the copy with no request to the
//! model. So the copy is made there, up to the chosen row, and the
//! background session starts from it with the first message, under the
//! copy's own id. Until then nothing of the side chat runs. The
//! conversation's transcript is only read, also while Claude Code writes it.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use serde_json::{Value, json};

use crate::cli::bg;
use crate::cli::sess::{LAUNCH_VERSION, Launch, Sess};
use crate::cli::worker::{Worker, transcript_file};

/// A side chat whose first message has not started Claude Code, and whose
/// copy is gone: started anew it would know nothing of the conversation.
pub const COPY_GONE: &str = "The side chat's copy of the conversation is gone from Claude Code's \
     folder. Close this side chat and open another one.";

/// One message of Claude's in a transcript, with what its calls returned.
#[derive(Debug, Default, PartialEq)]
struct Step {
    /// The message's id, which names its Chat entry (`cc_<id>`).
    id: String,
    /// The last row of it with no call before it, and its last row.
    said: Option<String>,
    row: String,
    /// Its calls that have no result yet.
    open: Vec<String>,
    /// Its calls, and the last result: the row, and the call it is of.
    calls: Vec<String>,
    result: Option<(String, String)>,
    /// Claude Code wrote why it stopped: no block of it is to come.
    whole: bool,
}

/// Where a side chat starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// The reply's Chat entry.
    pub entry_id: String,
    /// The last Chat entry the copy holds.
    pub through: String,
    /// The transcript row the copy ends at.
    pub row: String,
}

/// Why there is none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum No {
    /// Claude answered nothing yet.
    NoReply,
    /// The transcript does not hold that reply.
    NotInSession,
    /// The reply is still being written.
    StillWriting,
    /// A sub-agent's conversation.
    SubAgent,
    /// The worker does not follow the conversation, or its transcript is
    /// gone.
    NotFollowed,
}

impl No {
    fn reason(self) -> &'static str {
        match self {
            No::NoReply => "no_reply",
            No::NotInSession => "not_in_session",
            No::StillWriting => "still_writing",
            No::SubAgent => "sub_agent",
            No::NotFollowed => "not_followed",
        }
    }
}

/// Claude's messages in a transcript, oldest first. A last line half written
/// is left out.
fn steps(rows: impl BufRead) -> std::io::Result<Vec<Step>> {
    let mut steps: Vec<Step> = Vec::new();
    for line in rows.split(b'\n') {
        let line = line?;
        // Most of a long transcript is neither: not parsed.
        let text = String::from_utf8_lossy(&line);
        if !text.contains("\"assistant\"") && !text.contains("\"tool_result\"") {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(uuid) = row["uuid"].as_str().filter(|_| row["isSidechain"] != true) else {
            continue;
        };
        let message = &row["message"];
        let blocks = message["content"].as_array().map_or(&[][..], Vec::as_slice);
        match row["type"].as_str() {
            // Neither an API error nor Claude Code's own filler is a reply.
            Some("assistant")
                if row["isApiErrorMessage"] != true && message["model"] != "<synthetic>" =>
            {
                let id = message["id"].as_str().unwrap_or(uuid);
                let step = match steps.iter().rposition(|s| s.id == id) {
                    Some(at) => &mut steps[at],
                    None => {
                        steps.push(Step {
                            id: id.to_string(),
                            ..Step::default()
                        });
                        steps.last_mut().expect("pushed")
                    }
                };
                for call in blocks.iter().filter(|b| b["type"] == "tool_use") {
                    if let Some(call) = call["id"].as_str() {
                        step.calls.push(call.to_string());
                        step.open.push(call.to_string());
                    }
                }
                step.row = uuid.to_string();
                if step.calls.is_empty() {
                    step.said = Some(uuid.to_string());
                }
                step.whole |= message["stop_reason"].is_string();
            }
            Some("user") => {
                for call in blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_result")
                    .filter_map(|b| b["tool_use_id"].as_str())
                {
                    if let Some(step) = steps
                        .iter_mut()
                        .rev()
                        .find(|s| s.open.iter().any(|open| open == call))
                    {
                        step.open.retain(|open| open != call);
                        step.result = Some((uuid.to_string(), call.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(steps)
}

/// The point at the Chat entry `entry_id` (a reply, or a call's result), or
/// at the newest reply whose calls all returned. `writing`: Claude Code is
/// in a turn, so the last message may have more to come.
fn point(steps: &[Step], entry_id: Option<&str>, writing: bool) -> Result<Point, No> {
    let settled = |at: usize| steps[at].whole || at + 1 < steps.len() || !writing;
    let at = match entry_id {
        None => (0..steps.len())
            .rev()
            .find(|at| settled(*at) && steps[*at].open.is_empty())
            // Its only reply still works on its first calls: up to what it
            // said.
            .or_else(|| {
                (0..steps.len())
                    .rev()
                    .find(|at| settled(*at) && steps[*at].said.is_some())
            })
            .ok_or(No::NoReply)?,
        Some(entry) => {
            let at = steps
                .iter()
                .rposition(|step| match entry.strip_prefix("cc_r_") {
                    Some(call) => step.calls.iter().any(|c| c == call),
                    None => entry.strip_prefix("cc_") == Some(step.id.as_str()),
                })
                .ok_or(No::NotInSession)?;
            if !settled(at) {
                return Err(No::StillWriting);
            }
            at
        }
    };
    let step = &steps[at];
    let entry_id = format!("cc_{}", step.id);
    let (through, row) = match &step.result {
        Some((row, call)) if step.open.is_empty() => (format!("cc_r_{call}"), row.clone()),
        // A call still runs: the copy ends before it, or it would read there
        // as one that never ran.
        _ => (
            entry_id.clone(),
            step.said.clone().unwrap_or_else(|| step.row.clone()),
        ),
    };
    Ok(Point {
        entry_id,
        through,
        row,
    })
}

/// The transcript as it is now: what is written while it is read is not in
/// the point.
fn read_steps(file: &Path) -> std::io::Result<Vec<Step>> {
    let mut file = std::fs::File::open(file)?;
    let end = file.seek(SeekFrom::End(0))?;
    file.seek(SeekFrom::Start(0))?;
    steps(BufReader::with_capacity(1 << 20, file.take(end)))
}

/// `payload` with the turn's `note` after the message, for Claude Code
/// alone: the Chat's transcript has only the person's words. A slash command
/// would take it for its arguments, and goes without.
pub fn with_note(mut payload: Value) -> Value {
    let Some(note) = payload["note"]
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
    else {
        return payload;
    };
    let content = &mut payload["message"]["content"];
    if let Some(text) = content.as_str() {
        *content = json!([{ "type": "text", "text": text }]);
    }
    if let Some(blocks) = content.as_array_mut() {
        let first = blocks.iter().find_map(|b| b["text"].as_str());
        if first.is_none_or(|text| !text.trim_start().starts_with('/')) {
            blocks.push(json!({ "type": "text", "text": note }));
        }
    }
    payload
}

impl Worker {
    /// `<ns>::harness::fork-point`: where a side chat of the conversation
    /// can start.
    pub async fn on_fork_point(self: &Arc<Self>, payload: Value) -> Value {
        let id = payload["session_id"].as_str().unwrap_or_default();
        let entry = payload["entry_id"].as_str().filter(|e| !e.is_empty());
        match self.fork_point(id, entry).await {
            Ok(point) => json!({
                "found": true,
                "entry_id": point.entry_id,
                "through_entry_id": point.through,
                "point": point.row,
            }),
            Err(no) => {
                tracing::info!(session = %id, ?entry, ?no, "no point for a side chat");
                json!({ "found": false, "reason": no.reason() })
            }
        }
    }

    async fn fork_point(&self, id: &str, entry: Option<&str>) -> Result<Point, No> {
        let (sub_agent, claude, writing, streamed) = self
            .with(id, |s| {
                (
                    s.parent.is_some() || s.delegated,
                    s.claude_session_id.is_some(),
                    s.turn.is_some(),
                    entry
                        .and_then(|e| e.strip_prefix("cc_"))
                        .is_some_and(|m| s.streamed.contains(&m.to_string())),
                )
            })
            .ok_or(No::NotFollowed)?;
        if sub_agent {
            return Err(No::SubAgent);
        }
        let Some(file) = self.jsonl_path(id) else {
            // Its first turn is still starting Claude Code.
            return Err(if claude { No::NotFollowed } else { No::NoReply });
        };
        let read = tokio::task::spawn_blocking(move || read_steps(&file)).await;
        let Ok(Ok(steps)) = read else {
            return Err(No::NotFollowed);
        };
        point(&steps, entry, writing).map_err(|no| match no {
            // In the Chat as it is said, before Claude Code writes it down.
            No::NotInSession if streamed && writing => No::StillWriting,
            no => no,
        })
    }

    /// `<ns>::harness::fork`: copies the conversation's Claude Code session
    /// up to `point` for the side chat `side_session_id`.
    pub async fn on_fork(self: &Arc<Self>, payload: Value) -> Value {
        let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
        let (id, side, row) = (text("session_id"), text("side_session_id"), text("point"));
        if id.is_empty() || side.is_empty() || row.is_empty() {
            return json!({ "forked": false, "message": "the request names no point." });
        }
        match self.fork(&id, &side, &row).await {
            Ok(copy) => {
                tracing::info!(session = %id, %side, claude = %copy, "copied the conversation for a side chat");
                json!({ "forked": true })
            }
            Err(why) => {
                tracing::warn!(session = %id, %side, %why, "copying the conversation for a side chat failed");
                json!({ "forked": false, "message": why })
            }
        }
    }

    async fn fork(self: &Arc<Self>, id: &str, side: &str, row: &str) -> Result<String, String> {
        let known = self.with(id, |s| {
            (
                s.claude_session_id.clone(),
                s.cwd.clone(),
                s.config_dir.clone(),
                s.account.clone(),
                s.launch.clone(),
                s.parent.is_some() || s.delegated,
            )
        });
        let Some((Some(claude), cwd, folder, account, launch, false)) = known else {
            return Err("Claude Code does not have this conversation.".into());
        };
        if self.with(side, |_| ()).is_some() {
            return Err("the side chat has a conversation of its own already.".into());
        }
        let config = self.config.on(folder.as_deref());
        let copy = uuid::Uuid::new_v4().to_string();
        let made = bg::copy_up_to(&config, Path::new(&cwd), &claude, row, &copy)
            .await
            .map_err(|error| error.to_string());
        let file = transcript_file(&config.config_dir, &cwd, &copy);
        if let Err(why) = made {
            remove_copy(file.as_deref());
            return Err(why);
        }
        if file.is_none() {
            return Err("it wrote no copy.".into());
        }
        let mut s = Sess::new(side, &cwd);
        s.claude_session_id = Some(copy.clone());
        s.started = true;
        s.unsent_copy = true;
        s.account = account;
        s.config_dir = folder.clone();
        // No daemon knows the copy: its first start passes every flag, and
        // the permission mode of the side chat's own rules, not the one the
        // conversation runs in.
        let mut start = Launch {
            version: LAUNCH_VERSION,
            hooks: false,
            stream: false,
            model: launch.as_ref().and_then(|l| l.model.clone()),
            effort: launch.as_ref().and_then(|l| l.effort.clone()),
            config_dir: folder,
            skip_permissions: Some(false),
            skip_seen: None,
            mode_reset: true,
            waits_ms: None,
            own_settings: false,
        };
        start.forget();
        s.launch = Some(start);
        self.world().sessions.insert(side.to_string(), s);
        // The Chat has its own copy of what was said.
        self.skip_to_end(side);
        // Before the side chat is answered for: one this worker forgot in a
        // crash would start as a new conversation that knows nothing.
        if let Err(why) = self.save_now().await {
            tracing::warn!(%side, %why, "saving a side chat's copy failed; trying again");
        }
        Ok(copy)
    }

    /// The transcript of a side chat that was never written to, for a
    /// conversation being deleted: Claude Code never ran it, so nothing but
    /// this copy is left of it.
    pub(crate) fn unsent_copy(&self, id: &str) -> Option<PathBuf> {
        let unsent = self.with(id, |s| s.unsent_copy && s.bg.is_none())?;
        unsent.then(|| self.jsonl_path(id)).flatten()
    }
}

/// Removes a copy this worker made and nothing ran.
pub(crate) fn remove_copy(file: Option<&Path>) {
    if let Some(file) = file
        && let Err(error) = std::fs::remove_file(file)
    {
        tracing::warn!(%error, file = %file.display(), "removing a side chat's unused copy failed");
    }
}

#[cfg(test)]
#[path = "fork_tests.rs"]
mod tests;
