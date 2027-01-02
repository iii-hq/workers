//! Following Claude Code's transcript into the Chat.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::cli::chat::{
    map_assistant_blocks, map_result_content, stop_reason, task_summary, user_text,
};
use crate::cli::config::{NS, PROVIDER};
use crate::cli::labels::LabelCtx;
use crate::cli::sess::Msg;
use crate::cli::util::{k_tokens, now_ms};
use crate::cli::worker::Worker;

/// The last bytes read, compared before each read to notice a rewrite.
const TAIL_CHECK: u64 = 64;
/// How much of a transcript's end is looked at, at first.
const STRETCH: u64 = 256 * 1024;

/// Claude Code's answer to a `/` with no name after it, all of the entry and
/// with no tag: a person who sends these very words looks the same.
const USAGE: &str = "Commands are in the form `/command [args]`";

/// Reads `length` bytes of `file` at `position`.
pub(crate) fn read_at(file: &Path, position: u64, length: u64) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(file)?;
    f.seek(SeekFrom::Start(position))?;
    let mut buf = Vec::with_capacity(length as usize);
    f.take(length).read_to_end(&mut buf)?;
    Ok(buf)
}

impl Worker {
    pub fn label_ctx(&self, id: &str) -> LabelCtx {
        let cwd = self.with(id, |s| s.cwd.clone()).unwrap_or_default();
        LabelCtx {
            cwd: Some(cwd).filter(|c| !c.is_empty()),
            home: crate::cli::config::home_dir().map(|h| h.to_string_lossy().into_owned()),
        }
    }

    /// Where the last whole line of a transcript ends: one Claude Code still
    /// writes is read once it is whole.
    pub fn transcript_end(&self, id: &str) -> Option<u64> {
        let file = self.jsonl_path(id)?;
        let size = std::fs::metadata(&file).ok()?.len();
        let mut span = STRETCH;
        loop {
            let from = size.saturating_sub(span);
            let bytes = read_at(&file, from, size - from).ok()?;
            match bytes.iter().rposition(|b| *b == b'\n') {
                Some(at) => return Some(from + at as u64 + 1),
                None if from == 0 => return Some(0),
                None => span *= 8,
            }
        }
    }

    /// Starts following a transcript at its end, knowing the last entry it holds.
    pub fn skip_to_end(&self, id: &str) {
        if let Some(end) = self.transcript_end(id) {
            self.skip_to(id, end);
        }
    }

    /// Starts following a transcript at `end`, a line's, knowing the last
    /// entry before it.
    pub fn skip_to(&self, id: &str, end: u64) {
        let Some(file) = self.jsonl_path(id) else {
            return;
        };
        let last = |most: u64| read_at(&file, end.saturating_sub(most), end.min(most));
        let tail = (end > 0).then(|| last(TAIL_CHECK).ok()).flatten();
        // The newest timestamp in the last stretch of the file: a later reread skips what is older.
        let stretch = last(STRETCH).unwrap_or_default();
        let newest = newest_timestamp(&String::from_utf8_lossy(&stretch));
        self.with(id, |s| {
            s.offset = end;
            s.partial.clear();
            s.tail_bytes = tail;
            if let Some(ts) = newest
                && s.last_ts.as_deref().is_none_or(|last| ts.as_str() > last)
            {
                s.last_ts = Some(ts);
            }
        });
    }

    /// Reads what Claude Code added to a transcript since the last read.
    /// Claude Code also rewrites old lines in place (it shortens
    /// `api-request-blob` lines), which shifts everything after them: when the
    /// bytes before the offset are not the ones last read, the file is read
    /// again from the start, and entries handled before (by uuid, else older
    /// than the last one) are skipped. False when another read was running
    /// (it may have taken the file's size before the newest lines), or when
    /// the transcript could not be read: a read is then still due.
    pub async fn poll_session(self: &Arc<Self>, id: &str) -> bool {
        let stops = self.links.closed();
        let claimed = self.with(id, |s| {
            // How its Claude Code ends with the worker is for the next one.
            // One that does not go on is read to the end here.
            let turn = s.turn.as_ref().map(|t| &t.id);
            let goes_on = turn.is_some() && s.began.as_ref().map(|b| &b.turn) == turn;
            if stops && goes_on && s.way == crate::cli::link::way::Way::Stream {
                return false;
            }
            if s.busy || !s.started {
                return false;
            }
            s.busy = true;
            true
        });
        if claimed != Some(true) {
            return false;
        }
        let read = self.poll_inner(id).await;
        self.with(id, |s| s.busy = false);
        read
    }

    /// One read of the transcript; false when reading it failed (a missing
    /// transcript has nothing to read).
    async fn poll_inner(self: &Arc<Self>, id: &str) -> bool {
        self.follow_move(id);
        let Some(file) = self.jsonl_path(id) else {
            return true;
        };
        let Ok(meta) = std::fs::metadata(&file) else {
            return false;
        };
        let size = meta.len();
        let Some((offset, tail)) = self.with(id, |s| (s.offset, s.tail_bytes.clone())) else {
            return true;
        };
        if size == offset {
            return true;
        }
        let mut rewritten = size < offset;
        if !rewritten
            && offset > 0
            && let Some(tail) = &tail
        {
            let before =
                read_at(&file, offset - tail.len() as u64, tail.len() as u64).unwrap_or_default();
            rewritten = &before != tail;
        }
        let offset = if rewritten {
            tracing::info!(session = %self.with(id, |s| s.label()).unwrap_or_default(), "transcript rewritten by Claude Code; reading it again");
            self.with(id, |s| {
                s.offset = 0;
                s.partial.clear();
                s.floor = s.last_ts.clone();
            });
            0
        } else {
            offset
        };
        let Ok(chunk) = read_at(&file, offset, size - offset) else {
            return false;
        };
        let new_offset = offset + chunk.len() as u64;
        let tail = read_at(
            &file,
            new_offset.saturating_sub(TAIL_CHECK),
            new_offset.min(TAIL_CHECK),
        )
        .ok();
        let lines = self.with(id, |s| {
            s.offset = new_offset;
            s.tail_bytes = tail;
            let mut data = std::mem::take(&mut s.partial);
            data.extend_from_slice(&chunk);
            match data.iter().rposition(|b| *b == b'\n') {
                None => {
                    s.partial = data;
                    None
                }
                Some(end) => {
                    s.partial = data[end + 1..].to_vec();
                    Some(String::from_utf8_lossy(&data[..end]).into_owned())
                }
            }
        });
        let Some(Some(lines)) = lines else {
            return true;
        };
        let mut handled = false;
        for line in lines.split('\n') {
            if line.trim().is_empty() {
                continue;
            }
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let fresh = self.with(id, |s| {
                let uuid = entry["uuid"].as_str();
                let ts = entry["timestamp"].as_str();
                if uuid.is_some_and(|u| s.seen.contains(&u.to_string())) {
                    return false;
                }
                // Behind the floor, only what is newer than it is new: the
                // set of uuids seen lives only as long as the worker.
                if let Some(floor) = &s.floor {
                    match ts {
                        Some(t) if t > floor.as_str() => s.floor = None,
                        _ => return false,
                    }
                }
                if let Some(u) = uuid {
                    s.seen.insert(u.to_string());
                }
                if let Some(t) = ts
                    && s.last_ts.as_deref().is_none_or(|last| t > last)
                {
                    s.last_ts = Some(t.to_string());
                }
                true
            });
            if fresh == Some(true) {
                handled = true;
                self.handle_entry(id, &entry).await;
            }
        }
        // A sub-agent that wrote new lines runs: its conversation reads `working`.
        if handled {
            self.keep_child_working(id).await;
        }
        self.save_state();
        true
    }

    async fn handle_entry(self: &Arc<Self>, id: &str, entry: &Value) {
        let Some(is_child) = self.with(id, |s| {
            s.last_activity = now_ms();
            s.parent.is_some()
        }) else {
            return;
        };
        // Background shells and monitors (H26), a sub-agent's too.
        self.bg_entry(id, entry);
        if is_child {
            return self.handle_child_entry(id, entry).await;
        }
        if entry["isSidechain"] == true {
            return;
        }
        self.with(id, |s| {
            crate::cli::message::prompt_read(s, entry);
            crate::cli::put_back::follow(s, entry);
        });
        // Sub-agents Claude Code says stopped without finishing.
        self.on_main_entry_for_children(id, entry).await;
        match entry["type"].as_str() {
            Some("assistant") => self.on_assistant(id, entry).await,
            Some("user") => self.on_user(id, entry).await,
            Some("system") => self.on_system(id, entry).await,
            // A message sent into the turn, taken by the model at its next step.
            Some("attachment") if crate::cli::peer::origin(entry).is_some() => {
                self.on_peer(id, entry, true).await
            }
            Some("attachment") => self.on_queued_command(id, &entry["attachment"]),
            // Claude Code's name for the session, written again now and then.
            Some("ai-title") => self.queue_name(id, entry["aiTitle"].as_str()),
            Some("continued-in") => self.on_continued_in(id, entry).await,
            _ => {}
        }
    }

    pub async fn on_assistant(self: &Arc<Self>, id: &str, entry: &Value) {
        let m = &entry["message"];
        // An API error ("API Error: …", a usage limit): the turn fails with it.
        if entry["isApiErrorMessage"] == true {
            let text = assistant_text(&m["content"]);
            let message = if text.is_empty() {
                "Claude Code got an API error.".to_string()
            } else {
                text
            };
            let failure = crate::cli::accounts::Failure::Api {
                message: message.clone(),
            };
            // Noted as Claude Code said it: a sign-in error ("Not logged
            // in", a refused token) has the turn run again, or gets words
            // that say where to sign the account in, where the turn ends on
            // it (`Worker::run_again_after_sign_in`), not while it is read.
            let sign_in = crate::cli::accounts::sign_in_error(&message).is_some();
            let wake = self
                .with(id, |s| {
                    if s.turn.is_none() {
                        // A wake's turn still on its way (D396): its
                        // failure waits for it.
                        if s.waking && sign_in {
                            s.early_failure = Some(failure);
                        }
                        return None;
                    }
                    if s.failure.as_ref().is_none_or(|old| old.yields_to(&failure)) {
                        s.failure = Some(failure);
                    }
                    s.turn.as_ref().filter(|t| t.wake).map(|t| t.id.clone())
                })
                .flatten();
            // A turn Claude Code started by itself ends with no word of its
            // own after a sign-in error (no `turn_duration`, 2.1.348 and
            // 2.1.353): it ends now, and runs again where the sign-in is.
            if let Some(turn_id) = wake.filter(|_| sign_in) {
                self.end_failed_wake_soon(id, &turn_id);
            }
            return;
        }
        // Claude Code's own filler (`model: "<synthetic>"`, such as "No response requested." on --resume): not a reply.
        if m["model"] == "<synthetic>" {
            return;
        }
        let ctx = self.label_ctx(id);
        let (blocks, calls) = map_assistant_blocks(&m["content"], &ctx);
        if blocks.is_empty() {
            return;
        }
        for b in m["content"].as_array().into_iter().flatten() {
            if let ("tool_use", Some(call), Some(tool)) = (
                b["type"].as_str().unwrap_or_default(),
                b["id"].as_str(),
                b["name"].as_str(),
            ) {
                self.call_began(id, call, tool, &b["input"]);
            }
        }
        let msg_id = m["id"]
            .as_str()
            .or(entry["uuid"].as_str())
            .unwrap_or_default()
            .to_string();
        // During a "Switch now", output the stop caused (the answer it
        // ended, the sub-agents it told of) opens no turn (`wake_on_output`).
        if self.needs_wake(id) {
            self.wake_on_output(id, "Claude Code went on by itself in the terminal.")
                .await;
        }
        let stop = stop_reason(m["stop_reason"].as_str());
        // Already in the Chat, token by token, from the stream proxy.
        let Some(plan) = self
            .with(id, |s| {
                for (call, function) in calls {
                    s.calls.insert(call, function);
                }
                if s.streamed.contains(&msg_id) {
                    return None;
                }
                if s.messages.get(&msg_id).is_none() {
                    s.messages.insert(
                        msg_id.clone(),
                        Msg {
                            entry_id: format!("cc_{msg_id}"),
                            content: Vec::new(),
                            appended: false,
                            append_failed: false,
                        },
                    );
                }
                let msg = s.messages.get_mut(&msg_id)?;
                msg.content.extend(blocks);
                Some((
                    !msg.appended,
                    msg.append_failed,
                    msg.entry_id.clone(),
                    msg.content.clone(),
                ))
            })
            .flatten()
        else {
            return;
        };
        let (first, retry, entry_id, content) = plan;
        if first {
            let mut payload = json!({
                "session_id": id, "entry_id": entry_id,
                "message": {
                    "role": "assistant", "content": content, "stop_reason": stop,
                    "agent": NS, "provider": PROVIDER, "model": m["model"].as_str().unwrap_or("claude"),
                    "timestamp": now_ms(),
                },
            });
            let origin = self.origin_of(id);
            if !origin.is_null() {
                payload["origin"] = origin;
            }
            // Appended only once the Chat has the entry: `update-message`
            // refuses a missing one, so the next line appends all of it again.
            // (One transcript reader at a time: no other line races this one.)
            let appended = self.write("session::append", payload).await.is_some();
            self.with(id, |s| {
                if let Some(msg) = s.messages.get_mut(&msg_id) {
                    msg.appended = appended;
                    msg.append_failed |= !appended;
                }
            });
            if !(appended && retry) {
                return;
            }
            // The failed append may have made the entry after all, with the
            // lines it had: this append then changed nothing, so the content
            // so far follows as an update.
        }
        let mut payload = json!({
            "session_id": id, "entry_id": entry_id, "content": content, "stop_reason": stop,
            "timestamp": now_ms(),
        });
        let origin = self.origin_of(id);
        if !origin.is_null() {
            payload["origin"] = origin;
        }
        self.write("session::update-message", payload).await;
    }

    pub async fn on_tool_results(self: &Arc<Self>, id: &str, content: &Value) {
        self.write_results(id, content, &Value::Null).await;
    }

    async fn write_results(self: &Arc<Self>, id: &str, content: &Value, entry: &Value) {
        for b in content.as_array().into_iter().flatten() {
            if b["type"] != "tool_result" {
                continue;
            }
            let call = b["tool_use_id"].as_str().unwrap_or_default().to_string();
            self.call_ended(id, &call);
            let function = self
                .with(id, |s| s.calls.get(&call).cloned())
                .flatten()
                .unwrap_or_else(|| "claude-code::tool".to_string());
            let mut result = json!({
                "role": "function_result",
                "function_call_id": call,
                "function_id": function,
                "content": result_content(&function, b),
                "is_error": b["is_error"] == true,
                "timestamp": now_ms(),
            });
            if crate::cli::link::watch::skipped(entry, b) {
                let message = "This call did not run because you sent a message while it waited.";
                result["content"] = json!([{ "type": "text", "text": message }]);
                result["details"] =
                    json!({ "error": "cancelled", "cancelled_by": "user", "message": message });
            }
            self.append(id, format!("cc_r_{call}"), result).await;
        }
    }

    pub(crate) async fn on_user(self: &Arc<Self>, id: &str, entry: &Value) {
        if crate::cli::peer::origin(entry).is_some() {
            return self.on_peer(id, entry, true).await;
        }
        if entry["isMeta"] == true
            || entry["isCompactSummary"] == true
            || entry["isVisibleInTranscriptOnly"] == true
        {
            return;
        }
        let content = &entry["message"]["content"];
        if content
            .as_array()
            .is_some_and(|a| a.iter().any(|b| b["type"] == "tool_result"))
        {
            return self.write_results(id, content, entry).await;
        }
        let text = user_text(content).trim().to_string();
        if text.is_empty() {
            return;
        }
        if text.starts_with("[Request interrupted by user") {
            // What Claude Code had queued runs right after this, or never.
            let before = self.with(id, |s| {
                s.stop_owed = None;
                crate::cli::steer::turn_ended(s);
                let stream = s.way == crate::cli::link::way::Way::Stream;
                // How the worker before this one ended it (`link/again.rs`).
                if s.began.as_ref().is_some_and(|began| began.reads) {
                    return true;
                }
                s.turn
                    .as_ref()
                    .is_some_and(|t| (t.untyped && !t.stopping) || (stream && t.to_be_read()))
            });
            // The work before a message not typed yet: its turn goes on.
            if before == Some(true) {
                return;
            }
            return self.end_turn(id, "cancelled", json!({}), false).await;
        }
        // Messages the Chat sent into the turn, which Claude Code runs as its
        // next prompt: the Chat has them already. Matched before the notes
        // below, which a message may look like; what is left was typed in the
        // terminal.
        let usage = text == USAGE;
        let Some(text) = self.on_steered_prompt(id, &text).await else {
            return;
        };
        // Over the stream the line says which message it is. One of a turn that
        // ended before it was read is not the next turn's.
        let said = entry["uuid"].as_str();
        let said = said.and_then(|uuid| self.links.said.take(uuid));
        if said.as_ref().is_some_and(|turn| !self.turn_is(id, turn)) {
            self.with(id, |s| {
                s.copy_pending = false;
                s.prompt_owed = None;
            });
            return;
        }
        // Slash commands and their output (older Claude Code writes them as user entries).
        if is_command(&text) {
            return self.on_command(id, &text).await;
        }
        if is_command_output(&text) || (usage && !self.awaits_words(id)) {
            return self.on_command_output(id, &text).await;
        }
        // And one of this turn is, whatever was taken for it before.
        if said.is_some() {
            self.with(id, |s| {
                s.copy_pending = false;
                if let Some(turn) = &mut s.turn {
                    turn.prompt_seen = true;
                }
            });
            return;
        }
        // A `!` message, or a command run in the terminal's shell mode.
        if self.on_shell(id, entry, &text).await {
            return;
        }
        // A background task ended: Claude Code goes on by itself, as a turn of its own in the Chat.
        if text.starts_with("<task-notification") {
            // What the last process left unfinished, said as Claude Code
            // resumes: no turn of its own (D402).
            if crate::cli::background::left_by_a_restart(&text) {
                tracing::info!(session = %id, "Claude Code says what its last process left unfinished; no turn starts for it");
                return;
            }
            // The end of what a stop for a switch stopped: no turn either.
            // Any other task's end during the switch wakes the conversation
            // once the switch ends (`wake`).
            if self.stop_caused(id, &text) {
                tracing::info!(session = %id, "Claude Code says a task the switch stopped ended; no turn starts for it");
                return;
            }
            let summary = self
                .bg_chat_summary(id, &text)
                .unwrap_or_else(|| task_summary(&text));
            let (turn, just_woke, said) = self
                .with(id, |s| {
                    let just = s
                        .last_end
                        .as_ref()
                        .is_some_and(|e| e.wake && now_ms() - e.at < 10_000);
                    (
                        s.turn.is_some(),
                        just,
                        s.woke_for.as_deref() == Some(summary.as_str()),
                    )
                })
                .unwrap_or((true, false, false));
            if turn {
                return;
            }
            // Claude Code writes a sub-agent's notification after the reply it
            // caused: that turn already ran, and its wake may have said this.
            if just_woke {
                if !said {
                    self.notice(id, &summary).await;
                }
            } else {
                self.wake(id, &summary).await;
            }
            return;
        }
        // Other notes Claude Code adds are not prompts the person wrote.
        if is_note(&text) {
            return;
        }
        let ours = self.with(id, |s| {
            // A prompt in the transcript followed: a copy on its way kept
            // this id (`owner.rs`).
            s.copy_pending = false;
            match &mut s.turn {
                Some(turn) if !turn.prompt_seen => {
                    // The prompt this worker pasted for the Chat's turn.
                    turn.prompt_seen = true;
                    true
                }
                // The prompt of a turn a card ended first (`cards.rs`).
                _ if s.prompt_owed.take().is_some_and(|at| {
                    crate::cli::util::now_ms().saturating_sub(at) < crate::cli::sess::PROMPT_OWED_MS
                }) =>
                {
                    true
                }
                _ => false,
            }
        });
        if ours != Some(false) {
            return;
        }
        // Typed straight into the session: make it a Chat message and a turn.
        let uuid = entry["uuid"].as_str().unwrap_or_default().to_string();
        self.with(id, |s| {
            s.external.push_back(uuid.clone());
            s.ended_without_turn = false;
        });
        tracing::info!(session = %id, "prompt typed in the terminal; sending it to the Chat");
        let sent = self
            .call(
                "harness::send",
                json!({ "harness": NS, "session_id": id, "message": text, "idempotency_key": format!("cc_{uuid}") }),
                30_000,
            )
            .await;
        if let Err(error) = sent {
            tracing::warn!(%error, "harness::send of a typed prompt failed");
            self.with(id, |s| s.external.retain(|u| u != &uuid));
            self.write(
                "session::append",
                json!({
                    "session_id": id,
                    "entry_id": format!("cc_u_{uuid}"),
                    "message": { "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": now_ms() },
                }),
            )
            .await;
        }
    }

    /// The next prompt in the transcript is words the Chat sent, not a command.
    fn awaits_words(&self, id: &str) -> bool {
        self.with(id, |s| {
            s.turn.as_ref().is_some_and(|t| !t.prompt_seen && !t.slash)
                || s.prompt_owed.is_some_and(|at| {
                    now_ms().saturating_sub(at) < crate::cli::sess::PROMPT_OWED_MS
                })
        })
        .unwrap_or(false)
    }

    /// A slash command Claude Code ran: the Chat's own (its prompt), or one typed in the terminal.
    async fn on_command(self: &Arc<Self>, id: &str, text: &str) {
        let handled = self.with(id, |s| {
            let Some(turn) = &mut s.turn else {
                return false;
            };
            if !turn.prompt_seen {
                turn.prompt_seen = true;
                turn.command_seen = true;
                return true;
            }
            if turn.slash {
                turn.command_seen = true;
                return true;
            }
            false
        });
        if handled != Some(false) {
            return;
        }
        if self.quiet(id) {
            return;
        }
        if let Some(line) = command_line(text) {
            self.notice(id, &line).await;
        }
    }

    /// Right after the worker closed a screen, or after a compaction it already told the Chat about.
    fn quiet(&self, id: &str) -> bool {
        self.with(id, |s| now_ms() < s.quiet_until).unwrap_or(false)
    }

    /// What a slash command printed. A Chat turn that was only that command ends here.
    async fn on_command_output(self: &Arc<Self>, id: &str, text: &str) {
        static COMPACTED: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\s*Compacted\b").unwrap());
        let output = command_printed(text);
        // "Compacted (ctrl+o to see full summary)": the compaction's notice says it already.
        let recent = self
            .with(id, |s| now_ms().saturating_sub(s.compacted_at) < 120_000)
            .unwrap_or(false);
        let compacted = COMPACTED.is_match(&crate::cli::chat::plain_text(&output)) && recent;
        if !self.quiet(id) && !compacted {
            self.command_output(id, &output, false).await;
        }
        let ends = self.with(id, |s| {
            // Over the stream it may be the output of the turn before.
            let stream = s.way == crate::cli::link::way::Way::Stream;
            let turn = s.turn.as_ref();
            turn.is_some_and(|t| t.slash && !(stream && t.to_be_read()))
        });
        if ends == Some(true) {
            self.end_turn(id, "completed", json!({}), false).await;
        }
    }

    /// Claude Code ended its turn: the Chat's ends with it, unless a message
    /// sent into it is still to come.
    pub(crate) async fn on_idle(self: &Arc<Self>, id: &str) {
        // What a Stop was owed for ended (`Worker::gate`).
        let stopped = self.with(id, |s| {
            let stopped =
                s.stop_owed.take().is_some() && s.turn.as_ref().is_some_and(|t| t.stopping);
            if stopped {
                crate::cli::steer::turn_ended(s);
            }
            stopped
        });
        if stopped == Some(true) {
            return self.end_turn(id, "cancelled", json!({}), false).await;
        }
        // No Chat turn: the one for this (a typed prompt, a wake) has not
        // started yet, and ends as soon as it does.
        match self
            .with(id, crate::cli::steer::idle)
            .unwrap_or(crate::cli::steer::Idle::NoTurn)
        {
            crate::cli::steer::Idle::NoTurn => {}
            crate::cli::steer::Idle::Before => {
                tracing::info!(session = %id, "Claude Code ended the work before the turn's message, not typed yet; the turn goes on")
            }
            crate::cli::steer::Idle::End => self.end_turn(id, "completed", json!({}), false).await,
            crate::cli::steer::Idle::Hold => {
                tracing::info!(session = %id, "Claude Code ended its turn before a message sent into it; the turn goes on with it")
            }
            crate::cli::steer::Idle::Lost(count) => {
                tracing::warn!(session = %id, count, "messages sent into the turn never reached Claude Code");
                self.notice(id, crate::cli::steer::LOST).await;
                self.end_turn(id, "completed", json!({}), false).await;
            }
        }
    }

    async fn on_system(self: &Arc<Self>, id: &str, entry: &Value) {
        let subtype = entry["subtype"].as_str().unwrap_or_default();
        if subtype == "turn_duration" {
            return self.on_idle(id).await;
        }
        // What became of a message from another session.
        if self.on_told(id, entry) {
            return;
        }
        let text = entry["content"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        if subtype == "compact_boundary" {
            // Claude Code compacted the conversation: by /compact, or by itself near the end of its window.
            let meta = &entry["compactMetadata"];
            let post = meta["postTokens"].as_u64();
            let (turn, model) = self
                .with(id, |s| {
                    s.compacted_at = now_ms();
                    (s.turn_id(), s.launch.as_ref().and_then(|l| l.model.clone()))
                })
                .unwrap_or((None, None));
            self.notice(id, &compacted_line(meta)).await;
            if let (Some(turn), Some(post)) = (turn, post) {
                let model = model.unwrap_or_else(|| "claude-opus-5-6".into());
                let size = self.compact_window(id, &model);
                self.call_void(
                    "harness::turn::report",
                    json!({ "session_id": id, "turn_id": turn, "kind": "progress", "context": { "used": post, "size": size } }),
                );
            }
            return;
        }
        if subtype == "local_command" {
            if text.contains("<command-name>") {
                return self.on_command(id, &text).await;
            }
            if text.contains("<local-command-stdout>") || text.contains("<local-command-stderr>") {
                return self.on_command_output(id, &text).await;
            }
            return;
        }
        // "Unknown command: /x", and other warnings Claude Code prints for a command.
        let slash = self.with(id, |s| s.turn.as_ref().is_some_and(|t| t.slash)) == Some(true);
        if subtype == "informational" && slash && !text.is_empty() {
            self.command_output(id, &text, false).await;
            self.end_turn(id, "completed", json!({}), false).await;
        }
    }

    /// Whether Claude Code's transcript ends with a finished turn (it waits for a prompt).
    pub fn idle_in_transcript(&self, id: &str) -> bool {
        let Some(file) = self.jsonl_path(id) else {
            return false;
        };
        let Ok(size) = std::fs::metadata(&file).map(|m| m.len()) else {
            return false;
        };
        let length = size.min(256 * 1024);
        let Ok(bytes) = read_at(&file, size - length, length) else {
            return false;
        };
        for line in String::from_utf8_lossy(&bytes).split('\n').rev() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry["isSidechain"] == true || entry["isMeta"] == true {
                continue;
            }
            if entry["type"] == "system" && entry["subtype"] == "turn_duration" {
                return true;
            }
            if entry["type"] == "assistant" || entry["type"] == "user" {
                return false;
            }
        }
        false
    }
}

/// The tools that run Claude Code's own sub-agents, as the Chat names them.
const SUBAGENT_TOOLS: [&str; 2] = ["claude-code::Agent", "claude-code::Task"];

/// What the Chat gets of `block`, the result of a call of `function`. A
/// sub-agent of Claude Code's that met its sign-in error: each line of
/// Claude Code's own sign-in errors in its text says, for a failed one
/// (`is_error`, as Claude Code writes a sub-agent's end on an API error),
/// that its sign-in was refused, else that it was left out; every other line
/// stays (what it did before, a line about a "/login" page). Claude Code's
/// words reach no one (`accounts.rs`).
pub(crate) fn result_content(function: &str, block: &Value) -> Value {
    if !SUBAGENT_TOOLS.contains(&function) {
        return map_result_content(&block["content"]);
    }
    let mut raw = block["content"].clone();
    without_sign_in_texts(&mut raw, block["is_error"] == true);
    map_result_content(&raw)
}

/// Whether `text`, a user entry's, is a slash command as Claude Code files
/// it, and what one printed (older Claude Code writes both as user entries).
pub(crate) fn is_command(text: &str) -> bool {
    static COMMAND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^<command-(name|message)>").unwrap());
    COMMAND.is_match(text)
}

pub(crate) fn is_command_output(text: &str) -> bool {
    static OUTPUT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^<local-command-std(out|err)>").unwrap());
    OUTPUT.is_match(text)
}

/// Whether `text` is another note Claude Code adds, not a prompt the person
/// wrote.
pub(crate) fn is_note(text: &str) -> bool {
    static NOTES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^<(local-command|system-reminder|bash-|user-memory)").unwrap()
    });
    NOTES.is_match(text)
}

/// Before a command typed in the terminal, in what the Chat says of it.
pub(crate) const TYPED: &str = "Command in the terminal: ";

/// What the Chat says of the slash command `text` files, typed in the
/// terminal.
pub(crate) fn command_line(text: &str) -> Option<String> {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<command-name>(.*?)</command-name>").unwrap());
    static ARGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<command-args>(.*?)</command-args>").unwrap());
    let said = |tag: &Regex| {
        tag.captures(text)
            .map(|c| c[1].trim().to_string())
            .filter(|said| !said.is_empty())
    };
    let name = said(&NAME)?;
    Some(match said(&ARGS) {
        Some(args) => format!("{TYPED}{name} {args}"),
        None => format!("{TYPED}{name}"),
    })
}

/// What a slash command printed, without the tags around it.
pub(crate) fn command_printed(text: &str) -> String {
    static TAGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"</?local-command-std(out|err)>").unwrap());
    TAGS.replace_all(text, "").into_owned()
}

/// What the Chat says of a compaction, from its boundary's `compactMetadata`.
pub(crate) fn compacted_line(meta: &Value) -> String {
    let sizes = match (meta["preTokens"].as_u64(), meta["postTokens"].as_u64()) {
        (Some(pre), Some(post)) => {
            format!(" (from {} to {} tokens)", k_tokens(pre), k_tokens(post))
        }
        _ => String::new(),
    };
    if meta["trigger"] == "auto" {
        format!("Claude Code compacted the conversation on its own{sizes}.")
    } else {
        format!("Claude Code compacted the conversation{sizes}.")
    }
}

/// A sub-agent's result `content` without Claude Code's own sign-in words:
/// each line of its sign-in errors ("Agent terminated early due to an API
/// error: Failed to authenticate. API Error: 401 …", as Claude Code 2.1.348
/// ends a sub-agent its sign-in failed) replaced, every other line kept
/// (what the sub-agent did before): for one that `failed`, by words that
/// say the sign-in was refused and where sign-ins are managed; else by a
/// line that says it was left out.
fn without_sign_in_texts(content: &mut Value, failed: bool) {
    let blocks: Box<dyn Iterator<Item = &mut Value>> = match content {
        Value::Array(blocks) => Box::new(blocks.iter_mut()),
        other => Box::new(std::iter::once(other)),
    };
    for block in blocks {
        let text = match block {
            Value::String(text) => text,
            Value::Object(_) if block["type"] == "text" => match &mut block["text"] {
                Value::String(text) => text,
                _ => continue,
            },
            _ => continue,
        };
        let words = match failed {
            true => crate::cli::accounts::SIGN_IN_REFUSED,
            false => crate::cli::accounts::SIGN_IN_LINE_LEFT_OUT,
        };
        if let std::borrow::Cow::Owned(kept) = crate::cli::accounts::sign_in_lines_as(text, words) {
            *text = kept;
        }
    }
}

/// The newest `"timestamp":"…"` in a stretch of a transcript.
pub fn newest_timestamp(text: &str) -> Option<String> {
    static TS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""timestamp":"([^"]+)""#).unwrap());
    TS.captures_iter(text).map(|c| c[1].to_string()).max()
}

/// The text blocks of an assistant message, joined.
fn assistant_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.trim().to_string(),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::worker::tests_support;

    fn running_with_steer(text: &str) -> crate::cli::sess::Sess {
        let mut s = crate::cli::sess::Sess::new("s1", "/tmp");
        let mut turn = crate::cli::sess::Turn::new("t1", 1);
        turn.prompt_seen = true;
        s.turn = Some(turn);
        s.steers.push(crate::cli::sess::Steer {
            entry_id: "e1".into(),
            turn_id: "t1".into(),
            text: Some(text.into()),
            typed: None,
            held: false,
        });
        s
    }

    // Prevents: a message sent into the turn whose words look like one of
    // Claude Code's own notes (a reminder, a task notification) dropped as
    // one, so it stays on its way and holds the turn's end, then is said
    // lost although Claude Code ran it.
    #[tokio::test]
    async fn a_message_that_looks_like_a_note_is_still_matched() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        for text in [
            "<system-reminder>keep it short</system-reminder> and end with KIWI",
            "<task-notification> is the tag to look for",
            "<bash-input>ls</bash-input> was my last command",
        ] {
            w.world()
                .sessions
                .insert("s1".into(), running_with_steer(text));
            let entry = json!({ "type": "user", "uuid": "u1",
                "message": { "role": "user", "content": text } });

            w.on_user("s1", &entry).await;

            assert_eq!(w.with("s1", |s| s.steers.len()), Some(0), "{text}");
            assert_eq!(w.with("s1", |s| s.external.len()), Some(0), "{text}");
        }
    }

    // Prevents: Claude Code's own answer to a `/` typed in the terminal with
    // no name after it shown as the person's words, and a turn for it.
    #[tokio::test]
    async fn how_a_command_is_written_is_claude_codes_answer() {
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), crate::cli::sess::Sess::new("s1", "/tmp"));

        w.on_user("s1", &prompt(USAGE)).await;

        assert_eq!(tests_support::notices(&w), [USAGE]);
        assert_eq!(w.with("s1", |s| s.external.len()), Some(0));
        assert!(
            !tests_support::calls(&w)
                .iter()
                .any(|(f, _)| f == "harness::send")
        );
    }

    fn prompt(text: &str) -> Value {
        json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": text } })
    }

    // Prevents: a turn that ends with the one before it, whose message was read
    // only once this one had begun, or that message sent to the Chat again.
    #[tokio::test]
    async fn a_line_over_the_stream_counts_for_the_turn_it_was_sent_for() {
        use crate::cli::sess::{Sess, Turn, Want};
        let dir = tempfile::tempdir().unwrap();
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        let line = |uuid: &str, text: &str| json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": text } });
        for uuid in ["u1", "u2"] {
            w.links.said.note(uuid, &uuid.replace('u', "t"));
        }
        let mut s = Sess::new("s1", "/tmp");
        s.way = crate::cli::link::way::Way::Stream;
        let mut turn = Turn::new("t2", 1);
        turn.want = Some(Want::default());
        s.turn = Some(turn);
        w.world().sessions.insert("s1".into(), s);
        let seen = || w.with("s1", |s| s.turn.as_ref().map(|t| t.prompt_seen));

        w.on_user("s1", &line("u1", "bake")).await;
        let stopped = "[Request interrupted by user for tool use]";
        w.on_user("s1", &line("i1", stopped)).await;
        assert_eq!(seen(), Some(Some(false)));
        // One nobody knows is taken for it: its own still counts.
        w.on_user("s1", &line("x1", "a prompt of its own")).await;
        assert_eq!(seen(), Some(Some(true)));
        w.on_user("s1", &line("u2", "with rye")).await;
        assert!(tests_support::calls(&w).is_empty());

        // What a command before it printed ends no command to come.
        w.links.said.note("u3", "t3");
        let mut turn = Turn::new("t3", 1);
        turn.want = Some(Want::default());
        turn.slash = true;
        w.with("s1", |s| s.turn = Some(turn));
        let printed = "<local-command-stdout>done</local-command-stdout>";
        w.on_user("s1", &line("o2", printed)).await;
        assert!(w.turn_is("s1", "t3"));
        w.on_user("s1", &line("u3", "<command-name>/cost</command-name>"))
            .await;
        w.on_user("s1", &line("o3", printed)).await;
        assert!(!w.turn_is("s1", "t3"));
    }

    // Prevents: a person's message that has those words shown again as Claude
    // Code's, its turn waiting for a prompt that came, or one typed in the
    // terminal that never reaches the Chat.
    #[tokio::test]
    async fn a_persons_words_on_how_a_command_is_written_are_theirs() {
        let longer = [
            "Commands are in the form `/deploy staging`: list the ones this repo has".to_string(),
            format!("{USAGE} what does that mean?"),
            format!("{USAGE}\nwhat does that mean?"),
        ];
        let sent = |w: &Arc<Worker>| {
            tests_support::calls(w)
                .into_iter()
                .filter(|(f, _)| f == "harness::send")
                .map(|(_, payload)| payload["message"].clone())
                .collect::<Vec<_>>()
        };
        let dir = tempfile::tempdir().unwrap();

        // A Chat turn's own message, these very words alone too.
        for text in longer.iter().map(String::as_str).chain([USAGE]) {
            let w = tests_support::worker(dir.path());
            tests_support::record_calls(&w);
            let mut s = crate::cli::sess::Sess::new("s1", "/tmp");
            s.turn = Some(crate::cli::sess::Turn::new("t1", 1));
            w.world().sessions.insert("s1".into(), s);
            w.on_user("s1", &prompt(text)).await;
            let seen = w.with("s1", |s| s.turn.as_ref().map(|t| t.prompt_seen));
            assert_eq!(seen, Some(Some(true)), "{text:?}");
            assert!(tests_support::calls(&w).is_empty(), "{text:?}");
        }

        // The message of a turn that a card ended first.
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        let mut s = crate::cli::sess::Sess::new("s1", "/tmp");
        s.prompt_owed = Some(now_ms());
        w.world().sessions.insert("s1".into(), s);
        w.on_user("s1", &prompt(USAGE)).await;
        assert_eq!(w.with("s1", |s| s.prompt_owed), Some(None));
        assert!(tests_support::calls(&w).is_empty());

        // Typed in the terminal beside a message sent into the turn.
        let w = tests_support::worker(dir.path());
        tests_support::record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), running_with_steer("end with KIWI"));
        w.on_user("s1", &prompt(&format!("end with KIWI\n{USAGE}")))
            .await;
        assert_eq!(sent(&w), [json!(USAGE)]);
        assert!(tests_support::notices(&w).is_empty());

        // Typed in the terminal.
        for text in &longer {
            let w = tests_support::worker(dir.path());
            tests_support::record_calls(&w);
            let s = crate::cli::sess::Sess::new("s1", "/tmp");
            w.world().sessions.insert("s1".into(), s);
            w.on_user("s1", &prompt(text)).await;
            assert_eq!(sent(&w), [json!(text)]);
            assert!(tests_support::notices(&w).is_empty(), "{text:?}");
        }
    }

    fn interrupted() -> Value {
        json!({ "type": "user", "uuid": "u1", "message": { "role": "user",
            "content": [{ "type": "text", "text": "[Request interrupted by user]" }] } })
    }

    // Prevents: a message sent into a turn that was stopped, which Claude
    // Code then never ran, holding the next turn's end: that turn waited for
    // the liveness pass (30 s), then said the message lost.
    #[tokio::test]
    async fn a_stopped_turn_leaves_no_message_to_hold_the_next_one() {
        use crate::cli::worker::tests_support::{notices, record_calls, turn_reports, worker};
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), running_with_steer("end with KIWI"));

        w.on_user("s1", &interrupted()).await;
        // The next turn, Claude Code having dropped the message.
        w.with("s1", |s| {
            let mut turn = crate::cli::sess::Turn::new("t2", 2);
            turn.prompt_seen = true;
            s.turn = Some(turn);
        });
        w.on_system(
            "s1",
            &json!({ "type": "system", "subtype": "turn_duration" }),
        )
        .await;

        assert_eq!(
            turn_reports(&w),
            [
                ("t1".to_string(), "cancelled".to_string()),
                ("t2".to_string(), "completed".to_string())
            ]
        );
        assert_eq!(notices(&w), [crate::cli::steer::LOST]);
        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
    }

    // Prevents: the message of a stopped turn, which Claude Code runs right
    // after the interruption, made into a prompt typed in the terminal.
    #[tokio::test]
    async fn a_stopped_turn_s_message_that_claude_code_runs_after_is_still_taken() {
        use crate::cli::worker::tests_support::{calls, record_calls, worker};
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        record_calls(&w);
        w.world()
            .sessions
            .insert("s1".into(), running_with_steer("end with KIWI"));

        w.on_user("s1", &interrupted()).await;
        w.on_user(
            "s1",
            &json!({ "type": "user", "uuid": "u2",
                "message": { "role": "user", "content": "end with KIWI" } }),
        )
        .await;

        assert_eq!(w.with("s1", |s| s.steers.len()), Some(0));
        let sends: Vec<String> = calls(&w)
            .into_iter()
            .filter(|(function, _)| function == "harness::send")
            .map(|(_, payload)| payload["idempotency_key"].as_str().unwrap().to_string())
            .collect();
        // A turn opens to follow it: a wake, not the message again.
        assert_eq!(sends.len(), 1);
        assert!(sends[0].starts_with("cc_wake_"), "{sends:?}");
    }

    #[test]
    fn the_newest_timestamp_wins() {
        let text = r#"{"timestamp":"2026-12-12T14:05:10.000Z"}
{"timestamp":"2026-12-12T14:07:00.000Z"}
{"timestamp":"2026-12-12T14:06:00.000Z"}"#;
        assert_eq!(
            newest_timestamp(text).as_deref(),
            Some("2026-12-12T14:07:00.000Z")
        );
    }
}
