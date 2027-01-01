//! A session of Claude Code's that began outside the Chat, continued by a
//! conversation (`claude-code::harness::adopt`): the conversation gets its
//! earlier messages (`history.rs`), follows its transcript from there on, and
//! its next message resumes it with the Chat's own settings. From that
//! message on it is as one the Chat began.
//!
//! Until then the session is the person's, wherever it runs:
//!
//! - Nowhere: the first message resumes it, under the same id.
//! - In a terminal: what happens there shows in the conversation
//!   ([`open_in_terminal`] stands in for the pane the worker has of a session
//!   of its own). Two processes on one transcript lose messages, so a message
//!   from the Chat never goes into it: Claude Code itself starts a copy when
//!   it resumes a session that is open elsewhere (2.1.358), and the original
//!   stays as it is.
//! - Handed to the background with `/bg`: the terminal's transcript ends in a
//!   `continued-in` line that names another session. That one has a transcript
//!   of its own, empty until something is said in it, when Claude Code writes
//!   the whole conversation there (2.1.358). Stopped before that, it cannot be
//!   resumed ("source session … not found"), but the first one can: the
//!   conversation keeps it, with the other as [`Sess::moved_to`], until then.
//! - In a background session the person started: as after `/bg`.
//!
//! A conversation deleted before its first message leaves the session alone
//! ([`Sess::outside`]).

use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::Context;
use serde_json::{Value, json};

use crate::cli::bg;
use crate::cli::history::{self, History, Row};
use crate::cli::labels::LabelCtx;
use crate::cli::peer;
use crate::cli::sess::{Sess, Turn};
use crate::cli::surface::{AdoptHistory, AdoptRefusal, AdoptRequest, AdoptResponse};
use crate::cli::util::{now_ms, random_hex, sleep_ms};
use crate::cli::worker::{Worker, transcript_file};

/// How often `/bg` may have moved one conversation.
const MOVES: usize = 32;
/// The most messages, and bytes of them, one `session::append-many` takes.
const BATCH_ROWS: usize = 200;
const BATCH_BYTES: usize = 1024 * 1024;
const WRITE_TIMEOUT_MS: u64 = 30_000;
/// How long the conversations of its earlier sub-agents may take to open.
const CHILDREN_LOOKS: u32 = 240;
const CHILDREN_LOOK_MS: u64 = 500;
/// How long nothing may have happened in a followed turn whose terminal says
/// it is idle, before it ends without a word of Claude Code's.
const IDLE_MS: u64 = 5_000;

/// What the Chat says of a session that is open in a terminal.
const OPEN: &str = "This session is open in a terminal, and what happens there shows here. To go on with the same session from here, type /bg there or close it; until then, a message from here goes on in a copy.";
/// What a Stop says while Claude Code works in the person's terminal.
pub(crate) const STOP_THERE: &str =
    "Claude Code runs in your terminal, not here: press Escape there to stop it.";

/// What a message is told while Claude Code works in a session the Chat has
/// not started yet: it would go in with that process's permissions.
pub(crate) const AT_WORK: &str = "Claude Code is still at work in this session, which began outside the Chat. Wait for that to finish, or stop it there, then send the message again.";
/// What the Chat says when `/bg` moved its session to one another chat has.
const MOVED_TO_ANOTHER_CHAT: &str = "The session runs in the background now, and another chat already continues it there. A message from here goes on from what this chat shows.";

/// A session found on this computer.
struct Found {
    /// The one that has the conversation now.
    claude: String,
    /// Where `/bg` moved it, with nothing said there yet.
    moved_to: Option<String>,
    /// Every id it went by.
    ids: Vec<String>,
    history: History,
}

/// `/bg` moved a session to one that another chat has.
struct InAnotherChat;

fn refused(reason: AdoptRefusal, message: impl Into<String>) -> AdoptResponse {
    AdoptResponse::Refused {
        reason,
        message: message.into(),
    }
}

pub(crate) fn is_uuid(id: &str) -> bool {
    // Only as Claude Code writes one: the id becomes a file's name.
    uuid::Uuid::try_parse(id).is_ok_and(|uuid| uuid.hyphenated().to_string() == id)
}

/// The id Claude Code's daemon gives the background session of `claude`.
fn background_id(claude: &str) -> String {
    claude.chars().take(8).collect()
}

/// The session `claude` of `cwd`, followed to where `/bg` took it.
fn find(folder: &Path, cwd: &str, claude: &str, ctx: &LabelCtx) -> std::io::Result<Option<Found>> {
    let Some(file) = transcript_file(folder, cwd, claude) else {
        return Ok(None);
    };
    let mut found = Found {
        claude: claude.to_string(),
        moved_to: None,
        ids: vec![claude.to_string()],
        history: history::read(&file, ctx)?,
    };
    while let Some(next) = found.history.continued_in.clone() {
        if !is_uuid(&next) || found.ids.contains(&next) || found.ids.len() > MOVES {
            break;
        }
        found.ids.push(next.clone());
        let moved = match transcript_file(folder, cwd, &next) {
            Some(file) => Some(history::read(&file, ctx)?).filter(|h| h.messages > 0),
            None => None,
        };
        let Some(moved) = moved else {
            found.moved_to = Some(next);
            break;
        };
        found.claude = next;
        found.history = moved;
    }
    Ok(Some(found))
}

/// What the live process that has the session `claude` open outside the
/// daemon says of itself, in the Claude Code folder `folder`.
pub(crate) fn open_in_terminal(folder: &Path, claude: &str) -> Option<Value> {
    open_by(folder, claude, |_| true)
}

/// [`open_in_terminal`], of a process whose record is `one`.
fn open_by(folder: &Path, claude: &str, one: impl Fn(&Value) -> bool) -> Option<Value> {
    let claude = uuid::Uuid::try_parse(claude).ok()?;
    std::fs::read_dir(folder.join("sessions"))
        .ok()?
        .flatten()
        .filter_map(|entry| peer::session_file(&entry.path()))
        .find(|said| {
            // A record that does not say what it is may be the daemon's.
            said["kind"].as_str().is_some_and(|kind| kind != "bg")
                && one(said)
                && peer::session_id(said) == Some(claude)
                && said["pid"]
                    .as_u64()
                    .and_then(|pid| u32::try_from(pid).ok())
                    .is_some_and(|pid| peer::runs(pid, said["procStart"].as_str()))
        })
}

/// `rows` as the calls that write them into the conversation `id`, in order:
/// messages together, a notice alone (only `session::append` takes one).
fn writes(id: &str, rows: Vec<Row>) -> Vec<(&'static str, Value)> {
    let mut calls = Vec::new();
    let mut batch: Vec<Value> = Vec::new();
    let mut size = 0;
    let flush = |batch: &mut Vec<Value>, size: &mut usize, calls: &mut Vec<_>| {
        *size = 0;
        if !batch.is_empty() {
            let messages = std::mem::take(batch);
            calls.push((
                "session::append-many",
                json!({ "session_id": id, "messages": messages }),
            ));
        }
    };
    for row in rows {
        match row {
            Row::Message(message) if crate::cli::chat::has_pictures(&message) => {
                flush(&mut batch, &mut size, &mut calls);
                let call = message["function_call_id"].as_str().unwrap_or_default();
                calls.push((
                    "session::append",
                    json!({
                        "session_id": id, "entry_id": format!("cc_r_{call}"), "message": message,
                    }),
                ));
            }
            Row::Message(message) => {
                let bytes = message.to_string().len();
                if batch.len() == BATCH_ROWS || size + bytes > BATCH_BYTES {
                    flush(&mut batch, &mut size, &mut calls);
                }
                size += bytes;
                batch.push(message);
            }
            Row::Notice(words) => {
                flush(&mut batch, &mut size, &mut calls);
                calls.push((
                    "session::append",
                    json!({
                        "session_id": id,
                        "entry_id": format!("cc_h_{}", random_hex(8)),
                        "custom": {
                            "custom_type": "notice",
                            "data": crate::cli::chat::notice_data(&words),
                        },
                    }),
                ));
            }
        }
    }
    flush(&mut batch, &mut size, &mut calls);
    calls
}

impl Sess {
    /// Whether another conversation may not follow the session `claude`.
    pub(crate) fn holds(&self, claude: &str) -> bool {
        self.parent.is_none()
            && (self.claude_session_id.as_deref() == Some(claude)
                || self.moved_to.as_deref() == Some(claude))
    }
}

impl Worker {
    /// `<ns>::harness::adopt`. An error leaves nothing here of it; what it
    /// had written of the history stays in the conversation, which its
    /// caller deletes.
    pub async fn adopt(self: &Arc<Self>, req: AdoptRequest) -> anyhow::Result<AdoptResponse> {
        let (id, cwd) = (req.session_id, req.cwd);
        if id.is_empty() || !is_uuid(&req.agent_session_id) {
            return Ok(refused(
                AdoptRefusal::InvalidId,
                "This is not a Claude Code session id.",
            ));
        }
        if !Path::new(&cwd).is_absolute() || !Path::new(&cwd).is_dir() {
            return Ok(refused(
                AdoptRefusal::NoFolder,
                format!("The folder {cwd} that the Claude Code session ran in is not there."),
            ));
        }
        let folder = self.config.config_dir.clone();
        let ctx = LabelCtx {
            cwd: Some(cwd.clone()),
            home: crate::cli::config::home_dir().map(|h| h.to_string_lossy().into_owned()),
        };
        let found = {
            let (folder, cwd, claude) = (folder.clone(), cwd.clone(), req.agent_session_id);
            tokio::task::spawn_blocking(move || find(&folder, &cwd, &claude, &ctx)).await??
        };
        let Some(found) = found.filter(|found| found.history.messages > 0) else {
            return Ok(refused(
                AdoptRefusal::CannotResume,
                format!(
                    "Claude Code has no messages of this session in {}, so it cannot continue it.",
                    folder.display()
                ),
            ));
        };
        let row = self.background_of(&found).await.context(
            "Claude Code did not say whether this session runs in the background. Try again",
        )?;
        let in_background = row.as_ref().is_some_and(bg::AgentRow::running);
        let refusal = {
            let mut w = self.world();
            if w.sessions.contains_key(&id) {
                Some(refused(
                    AdoptRefusal::Started,
                    "This chat has already run, so it cannot continue a Claude Code session.",
                ))
            } else if (w.sessions.values()).any(|s| found.ids.iter().any(|claude| s.holds(claude)))
            {
                Some(refused(
                    AdoptRefusal::InUse,
                    "Another chat already continues this Claude Code session.",
                ))
            } else {
                // Not followed until its history is in (`started`).
                let mut s = Sess::new(&id, &cwd);
                s.claude_session_id = Some(found.claude.clone());
                s.moved_to = found.moved_to.clone();
                s.outside = true;
                s.bg = row.map(|row| row.id);
                w.sessions.insert(id.clone(), s);
                None
            }
        };
        if let Some(refusal) = refusal {
            tracing::info!(session = %id, claude = %found.claude, ?refusal, "a Claude Code session is not taken over");
            return Ok(refusal);
        }
        let Found {
            claude, history, ..
        } = found;
        let written = match req.history {
            true => self.write_history(&id, history.rows).await,
            false => Ok(None),
        };
        let written = match written {
            Ok(written) => written,
            Err(error) => {
                self.world().sessions.remove(&id);
                self.save_state();
                return Err(error.context("the session's earlier messages could not be written"));
            }
        };
        self.skip_to(&id, history.end);
        let followed = self.with(&id, |s| {
            for (call, function) in history.calls {
                s.calls.insert(call, function);
            }
            s.started = true;
        });
        anyhow::ensure!(followed.is_some(), "the conversation was deleted meanwhile");
        // Its terminal may keep it once the Chat goes on in a copy: the person
        // answered already (`terminals.rs`).
        for claude in &found.ids {
            self.terminals().answer(claude);
        }
        if let Err(error) = self.save_now().await {
            tracing::warn!(session = %id, %error, "the session taken over is not on disk yet");
        }
        let open = open_in_terminal(&folder, &claude).is_some();
        let runs = open || in_background;
        tracing::info!(session = %id, %claude, open, runs, "a Claude Code session goes on in the Chat");
        if open {
            self.notice(&id, OPEN).await;
        }
        if !runs {
            let (me, id) = (self.clone(), id.clone());
            tokio::spawn(async move { me.end_earlier_children(&id, SystemTime::now()).await });
        }
        let (history_said, commands) = match written {
            Some(commands) => (Some(AdoptHistory::Loaded), commands),
            None => (req.history.then_some(AdoptHistory::None), 0),
        };
        let loaded = history_said == Some(AdoptHistory::Loaded);
        Ok(AdoptResponse::Adopted {
            history: history_said,
            messages: if loaded { history.messages } else { 0 },
            commands,
            first_message: history.first_message.filter(|_| loaded),
        })
    }

    /// The background session the daemon runs `found` in, or keeps of it
    /// once it ended. An error: it could not say.
    async fn background_of(&self, found: &Found) -> anyhow::Result<Option<bg::AgentRow>> {
        let rows = bg::agents(&self.config, true).await?;
        let now = found.moved_to.as_ref().unwrap_or(&found.claude);
        // One moved and not used yet may be listed by its own id alone.
        let own = found.moved_to.as_deref().map(background_id);
        Ok(rows.into_iter().find(|row| {
            row.session_id.as_ref() == Some(now) || own.as_ref().is_some_and(|b| *b == row.id)
        }))
    }

    /// Writes `rows` into the conversation `id`, if it has no message yet,
    /// and answers how many of them are results of calls. None: nothing was
    /// written.
    async fn write_history(&self, id: &str, rows: Vec<Row>) -> anyhow::Result<Option<usize>> {
        let chat = self
            .call("session::get", json!({ "session_id": id }), 10_000)
            .await?;
        if chat["meta"]["message_count"] != 0 {
            return Ok(None);
        }
        let commands = rows
            .iter()
            .filter(|row| matches!(row, Row::Message(m) if m["role"] == "function_result"))
            .count();
        for (function, payload) in writes(id, rows) {
            // Its caller gave up and deleted it.
            anyhow::ensure!(
                self.with(id, |_| ()).is_some(),
                "the conversation was deleted meanwhile"
            );
            if payload["message"]["role"] == "function_result" {
                self.append_pictured_result(id, payload).await?;
            } else {
                self.call(function, payload, WRITE_TIMEOUT_MS).await?;
            }
        }
        Ok(Some(commands))
    }

    /// The sub-agents a closed session left unfinished never end by
    /// themselves: those of `id` that last wrote before `closed` end once
    /// their conversations are open (`scan_children`).
    async fn end_earlier_children(self: &Arc<Self>, id: &str, closed: SystemTime) {
        let count = self.subagents_dir(id).map_or(0, |dir| {
            let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
            entries
                .filter(|e| e.file_name().to_string_lossy().ends_with(".meta.json"))
                .count()
        });
        for _ in 0..CHILDREN_LOOKS {
            let Some(children) = self.with(id, |s| s.children.clone()) else {
                return;
            };
            let ready = children
                .iter()
                .filter(|(_, cid)| self.with(cid, |c| c.ready) == Some(true))
                .count();
            if ready >= count {
                break;
            }
            sleep_ms(CHILDREN_LOOK_MS).await;
        }
        self.end_children_stopped_before(id, closed, "its session was closed")
            .await;
    }

    /// [`Self::beside_the_chat`], for a session the worker has no other way to
    /// see: no background session of it is known, and no Claude Code it talks
    /// to itself works in it (`link`).
    pub(crate) fn followed_in_terminal(&self, id: &str) -> Option<Value> {
        if self.with(id, |s| s.bg.is_none()) != Some(true)
            || self.links.get(id).is_some_and(|open| open.at_work())
        {
            return None;
        }
        self.beside_the_chat(id)
    }

    /// The process that has the session of `id` open in a terminal. None of the
    /// worker's own: one it talks to (`link`) keeps the same record, as
    /// `sdk-cli`.
    pub(crate) fn beside_the_chat(&self, id: &str) -> Option<Value> {
        let claude = self.with(id, |s| s.claude_session_id.clone()).flatten()?;
        let folder = self.claude_config(id).config_dir;
        open_by(&folder, &claude, |said| said["entrypoint"] != "sdk-cli")
    }

    /// A look at the turn of `id` that runs in the person's terminal, whose
    /// process says `said` of itself: it ends when that is idle on two looks
    /// with nothing new in the transcript (a command, an error: Claude Code
    /// writes no end of those).
    pub(crate) async fn look_in_terminal(
        self: &Arc<Self>,
        id: &str,
        turn: &Turn,
        last_activity: u64,
        said: &Value,
    ) {
        let quiet = now_ms().saturating_sub(last_activity.max(turn.started_at)) >= IDLE_MS;
        if said["status"] != "idle" || !quiet {
            self.with(id, |s| {
                if let Some(turn) = &mut s.turn {
                    turn.idle_since = None;
                }
            });
            return;
        }
        if self.idle_twice(id, &turn.id) {
            tracing::info!(session = %id, turn = %turn.id, "turn ended: the session sits idle in the person's terminal");
            self.end_turn_of(id, Some(&turn.id), "completed", json!({}), false)
                .await;
        }
    }

    /// `/bg` in the terminal: `entry` ends its transcript, and names the
    /// session the daemon runs from now on.
    pub(crate) async fn on_continued_in(self: &Arc<Self>, id: &str, entry: &Value) {
        let bg = match self.hand_over(id, entry) {
            Some(Ok(bg)) => bg,
            Some(Err(InAnotherChat)) => return self.notice(id, MOVED_TO_ANOTHER_CHAT).await,
            None => return,
        };
        self.save_state();
        // The first message starts Claude Code now: it says what becomes of
        // the session (`goes_on_alone`).
        if self.with(id, |s| s.launching.try_lock().is_err()) == Some(true) {
            return;
        }
        let attach = self.attach_line(id, &bg);
        self.notice(
            id,
            &format!("The session runs in the background now, and messages from here go on in it. To open the same terminal: {attach}"),
        )
        .await;
    }

    fn attach_line(&self, id: &str, bg: &str) -> String {
        let config = self.claude_config(id);
        crate::cli::folder::attach_command(config.config_dir_env.as_deref(), bg)
    }

    /// Records that `entry`, a line of the transcript of `id`, moved its
    /// session to the background, and answers which background session has it
    /// now. None: it says no such thing, or the conversation has one already.
    fn hand_over(&self, id: &str, entry: &Value) -> Option<Result<String, InAnotherChat>> {
        let next = entry["continuedInSessionId"]
            .as_str()
            .filter(|next| entry["type"] == "continued-in" && is_uuid(next))?;
        let mut w = self.world();
        let taken = (w.sessions.iter()).any(|(other, s)| other != id && s.holds(next));
        let s = w.sessions.get_mut(id)?;
        if s.bg.is_some() || s.holds(next) {
            return None;
        }
        if taken {
            tracing::info!(session = %id, claude = %next, "the terminal handed the session to the background, where another chat has it");
            return Some(Err(InAnotherChat));
        }
        let bg = background_id(next);
        s.bg = Some(bg.clone());
        s.moved_to = Some(next.to_string());
        tracing::info!(session = %id, %bg, claude = %next, "the terminal handed the session to the background");
        Some(Ok(bg))
    }

    /// At the start, before the transcript of `id` is skipped to `end`: a
    /// `/bg` typed in the terminal while the worker was away.
    pub(crate) fn moved_while_away(&self, id: &str, end: u64) {
        use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
        let from = self.with(id, |s| {
            (s.outside && s.bg.is_none() && end > s.offset).then_some(s.offset)
        });
        let Some((from, file)) = from.flatten().zip(self.jsonl_path(id)) else {
            return;
        };
        let Ok(mut file) = std::fs::File::open(&file) else {
            return;
        };
        if file.seek(SeekFrom::Start(from)).is_err() {
            return;
        }
        // Line by line, however much there is.
        for line in BufReader::new(file.take(end - from)).split(b'\n') {
            let Ok(line) = line else {
                return;
            };
            let line = String::from_utf8_lossy(&line);
            if line.contains("\"continued-in\"")
                && let Ok(entry) = serde_json::from_str(&line)
            {
                self.hand_over(id, &entry);
            }
        }
    }

    /// Says where the session is that `/bg` handed over, as the background
    /// session `bg`, while the first message started Claude Code: that one
    /// goes on without the Chat.
    pub(crate) async fn goes_on_alone(self: &Arc<Self>, id: &str, bg: &str) {
        let attach = self.attach_line(id, bg);
        self.notice(
            id,
            &format!("The session that /bg started in the terminal goes on by itself, and what happens there does not show here. To open it: {attach}"),
        )
        .await;
    }

    /// Follows the session `/bg` moved `id` to, once something was said in
    /// it: its transcript starts with the conversation so far, which the
    /// Chat has.
    pub(crate) fn follow_move(self: &Arc<Self>, id: &str) {
        let Some((next, cwd)) = self
            .with(id, |s| Some((s.moved_to.clone()?, s.cwd.clone())))
            .flatten()
        else {
            return;
        };
        let Some(file) = transcript_file(&self.claude_config(id).config_dir, &cwd, &next) else {
            return;
        };
        if !history::has_messages(&file) {
            return;
        }
        let follows = self.with(id, |s| {
            if s.moved_to.as_ref() != Some(&next) {
                return false;
            }
            s.moved_to = None;
            s.claude_session_id = Some(next.clone());
            s.read_from_the_start();
            true
        });
        if follows == Some(true) {
            tracing::info!(session = %id, claude = %next, "the conversation goes on in the session /bg moved it to");
            self.save_state();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::cli::worker::tests_support::{
        calls, notices, record_calls, reply, turn_reports, worker,
    };

    const FIRST: &str = "11111111-0000-4000-8000-000000000000";
    const NEXT: &str = "22222222-0000-4000-8000-000000000000";

    /// A `claude` whose daemon knows the background sessions in `jobs/`
    /// (ended ones in `ended/`, ones at work in `busy/`; none can be listed
    /// while there is a file `deaf`), and like 2.1.358's starts a copy when it
    /// resumes one it knows, or one `open` in a terminal, with flags. A copy
    /// is `33333333-…`, with the conversation so far.
    const CLAUDE: &str = r#"#!/bin/bash
PATH=/usr/bin:/bin
OUT='@ROOT@/out'
FOLDER='@ROOT@/claude-config'
REST=-0000-4000-8000-000000000000
echo "$*" >> "$OUT/calls"
case "$1" in
  --bg)
    while [ -e "$OUT/slow" ]; do sleep 0.05; done
    uuid=$3; bg=${uuid%%-*}; projects=$(dirname "$FOLDER"/projects/*/"$uuid.jsonl")
    if [ -e "$OUT/jobs/$bg" ] || [ -e "$OUT/open" ]; then
      cp "$projects/$uuid.jsonl" "$projects/33333333$REST.jsonl"; bg=33333333
    fi
    touch "$OUT/jobs/$bg"; mkdir -p "$FOLDER/jobs/$bg"
    printf '{"cwd":"%s"}' "$PWD" > "$FOLDER/jobs/$bg/state.json"
    echo "backgrounded · $bg" ;;
  agents)
    if [ -e "$OUT/deaf" ]; then echo 'no daemon' >&2; exit 1; fi
    rows=
    for f in "$OUT"/jobs/*; do
      [ -e "$f" ] || continue
      bg=${f##*/}; state='"pid":7,"status":"idle"'
      if [ -e "$OUT/busy/$bg" ]; then state='"pid":7,"status":"busy"'; fi
      if [ -e "$OUT/ended/$bg" ]; then [ "$3" = --all ] || continue; state='"state":"stopped"'; fi
      rows="$rows,{\"id\":\"$bg\",\"cwd\":\"@ROOT@/app\",\"kind\":\"background\",\"sessionId\":\"$bg$REST\",$state}"
    done
    echo "[${rows#,}]" ;;
  stop) touch "$OUT/ended/$2" ;;
  rm) rm -f "$OUT/jobs/$2" "$OUT/ended/$2" ;;
  attach) stty raw -echo 2>/dev/null; printf '\033[?2004h\033[2J\033[H\342\235\257 \r\n? for shortcuts\r\n'; exec cat > /dev/null ;;
esac
"#;

    struct Fixture {
        dir: tempfile::TempDir,
        w: Arc<Worker>,
    }

    impl Fixture {
        /// A computer with the session [`FIRST`] of the folder `app`, closed:
        /// one prompt, a command and Claude's words.
        fn new() -> Self {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            // As `pwd` says it in the fake (macOS links `/var`).
            let root = std::fs::canonicalize(dir.path()).unwrap();
            for folder in [
                "app",
                "out/jobs",
                "out/ended",
                "out/busy",
                "claude-config/sessions",
            ] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            let bin = root.join("claude");
            std::fs::write(&bin, CLAUDE.replace("@ROOT@", &root.display().to_string())).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            let w = worker(&root);
            record_calls(&w);
            reply(
                &w,
                "session::get",
                |_| json!({ "meta": { "message_count": 0 } }),
            );
            let me = Self { dir, w };
            me.say(FIRST, &user("u1", 1, "List the files"));
            me.say(
                FIRST,
                &json!({
                    "type": "assistant", "uuid": "a1", "parentUuid": "u1", "timestamp": at(2),
                    "message": { "id": "m1", "model": "claude-opus-5-6", "content": [
                        { "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } },
                    ] },
                }),
            );
            me.say(
                FIRST,
                &json!({
                    "type": "user", "uuid": "r1", "parentUuid": "a1", "timestamp": at(3),
                    "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "a.txt" }] },
                }),
            );
            me.say(FIRST, &assistant("a2", "r1", 4, "One file."));
            me
        }

        fn root(&self) -> PathBuf {
            std::fs::canonicalize(self.dir.path()).unwrap()
        }

        fn cwd(&self) -> String {
            self.root().join("app").display().to_string()
        }

        fn transcript(&self, claude: &str) -> PathBuf {
            self.root()
                .join("claude-config/projects")
                .join(crate::cli::worker::slug_for(&self.cwd()))
                .join(format!("{claude}.jsonl"))
        }

        /// Claude Code writes `entry` in the transcript of `claude`.
        fn say(&self, claude: &str, entry: &Value) {
            use std::io::Write;
            let file = self.transcript(claude);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let mut file = std::fs::File::options()
                .create(true)
                .append(true)
                .open(file)
                .unwrap();
            writeln!(file, "{entry}").unwrap();
        }

        /// A process of the person's has `claude` open in a terminal, and
        /// says it is `status`: this one, which runs.
        fn open(&self, claude: &str, status: &str) {
            let said = json!({
                "pid": std::process::id(), "sessionId": claude, "cwd": self.root(),
                "kind": "interactive", "entrypoint": "cli", "status": status,
            });
            std::fs::write(self.session_file(), said.to_string()).unwrap();
            std::fs::write(self.root().join("out/open"), "").unwrap();
        }

        fn session_file(&self) -> PathBuf {
            self.root().join("claude-config/sessions/1.json")
        }

        /// The daemon runs `bg`, of the folder `app`.
        fn daemon_runs(&self, bg: &str) {
            std::fs::write(self.root().join("out/jobs").join(bg), "").unwrap();
            let job = self.root().join("claude-config/jobs").join(bg);
            std::fs::create_dir_all(&job).unwrap();
            std::fs::write(
                job.join("state.json"),
                json!({ "cwd": self.cwd() }).to_string(),
            )
            .unwrap();
        }

        async fn adopt(&self, chat: &str, claude: &str) -> anyhow::Result<AdoptResponse> {
            self.w
                .adopt(AdoptRequest {
                    session_id: chat.into(),
                    agent_session_id: claude.into(),
                    cwd: self.cwd(),
                    history: true,
                })
                .await
        }

        async fn refusal(&self, chat: &str, claude: &str) -> AdoptRefusal {
            match self.adopt(chat, claude).await.unwrap() {
                AdoptResponse::Refused { reason, .. } => reason,
                other => panic!("taken over: {other:?}"),
            }
        }

        /// Starts Claude Code as the first message of the Chat does.
        async fn start(&self) {
            let started = self.w.ensure_claude("c1", &Default::default()).await;
            assert!(
                matches!(started, Ok(true)),
                "{:?} {:?}",
                started.err().map(|e| format!("{e:?}")),
                self.claude_calls()
            );
        }

        /// What was run of `claude` but its listings.
        fn claude_calls(&self) -> Vec<String> {
            std::fs::read_to_string(self.root().join("out/calls"))
                .unwrap_or_default()
                .lines()
                .filter(|call| !call.starts_with("agents") && !call.starts_with("attach"))
                .map(str::to_string)
                .collect()
        }

        /// The texts of the messages written since the history.
        fn mirrored(&self) -> Vec<String> {
            calls(&self.w)
                .into_iter()
                .filter(|(function, _)| function == "session::append")
                .filter_map(|(_, payload)| {
                    let text = &payload["message"]["content"][0]["text"];
                    text.as_str().map(str::to_string)
                })
                .collect()
        }
    }

    fn at(second: u32) -> String {
        format!("2026-12-31T04:00:{second:02}.000Z")
    }

    fn user(uuid: &str, second: u32, text: &str) -> Value {
        json!({
            "type": "user", "uuid": uuid, "timestamp": at(second),
            "message": { "role": "user", "content": text },
        })
    }

    fn assistant(uuid: &str, parent: &str, second: u32, text: &str) -> Value {
        json!({
            "type": "assistant", "uuid": uuid, "parentUuid": parent, "timestamp": at(second),
            "message": { "id": uuid, "model": "claude-opus-5-6", "content": [{ "type": "text", "text": text }] },
        })
    }

    fn moved_to(next: &str) -> Value {
        json!({ "type": "continued-in", "timestamp": at(5), "sessionId": FIRST, "continuedInSessionId": next })
    }

    // Prevents: an imported conversation with its messages twice or cut, or
    // one that stops at the import instead of following the session.
    #[tokio::test]
    async fn a_closed_session_opens_with_its_history_and_is_followed_from_there() {
        let f = Fixture::new();
        let answer = f.adopt("c1", FIRST).await.unwrap();
        assert_eq!(
            answer,
            AdoptResponse::Adopted {
                history: Some(AdoptHistory::Loaded),
                // The prompt and Claude's words, not the message that only
                // runs the command.
                messages: 2,
                commands: 1,
                first_message: Some("List the files".into()),
            }
        );
        let written: Vec<Value> = calls(&f.w)
            .into_iter()
            .filter(|(function, _)| function == "session::append-many")
            .flat_map(|(_, payload)| payload["messages"].as_array().cloned().unwrap())
            .collect();
        let roles: Vec<&str> = written.iter().filter_map(|m| m["role"].as_str()).collect();
        assert_eq!(roles, ["user", "assistant", "function_result", "assistant"]);
        assert!(f.w.poll_session("c1").await);
        assert_eq!(f.mirrored(), Vec::<String>::new());
        f.say(FIRST, &assistant("a3", "a2", 9, "And more."));
        assert!(f.w.poll_session("c1").await);
        assert_eq!(f.mirrored(), ["And more."]);
        // Nothing of it is open anywhere: nothing to say.
        assert_eq!(notices(&f.w), Vec::<String>::new());
    }

    // Prevents: a session resumed in the mode, or without the hooks, that
    // the terminal left it with, or as a copy, so the Chat's cards and
    // settings would not hold in an imported conversation.
    #[tokio::test]
    async fn its_first_message_starts_it_as_one_of_the_chats() {
        let f = Fixture::new();
        let mut unasked = user("u2", 8, "Without asking");
        unasked["permissionMode"] = json!("bypassPermissions");
        f.say(FIRST, &unasked);
        f.adopt("c1", FIRST).await.unwrap();
        f.start().await;
        let calls = f.claude_calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(
            calls[0].starts_with(&format!("--bg --resume {FIRST} --settings ")),
            "{calls:?}"
        );
        // The mode a background session starts in.
        assert!(calls[0].contains("--permission-mode auto"), "{calls:?}");
        let notices = notices(&f.w);
        assert!(
            notices[0].starts_with("Claude Code is running in the background")
                && notices[0].ends_with("claude attach 11111111"),
            "{notices:?}"
        );
        assert_eq!(f.w.with("c1", |s| s.outside), Some(false));
        f.w.stop();
    }

    // Prevents: a message typed into a transcript a terminal also writes.
    // The Chat goes on in Claude Code's copy, and says so.
    #[tokio::test]
    async fn one_open_in_a_terminal_goes_on_in_a_copy() {
        let f = Fixture::new();
        f.open(FIRST, "idle");
        f.adopt("c1", FIRST).await.unwrap();
        assert_eq!(notices(&f.w), [OPEN]);
        f.start().await;
        let said = notices(&f.w);
        assert!(
            said[1].starts_with("This session is still open in a terminal")
                && said[1].ends_with("claude attach 33333333"),
            "{said:?}"
        );
        // The copy starts with what the Chat has.
        assert!(f.w.poll_session("c1").await);
        assert_eq!(f.mirrored(), Vec::<String>::new());
        // The terminal still has the original, and the person is not asked
        // about it as if it were new (`terminals.rs`).
        assert!(!f.w.world().sessions["c1"].holds(FIRST));
        assert_eq!(f.w.terminals_list().sessions, []);
        f.w.stop();
    }

    // Prevents: the ADE offering the session of a chat it began itself as a
    // new one, once that chat goes on in a copy and the terminal keeps it.
    #[tokio::test]
    async fn the_session_a_chat_leaves_for_a_copy_is_not_a_new_one() {
        let f = Fixture::new();
        f.open(FIRST, "idle");
        let mut s = Sess::new("c1", &f.cwd());
        s.claude_session_id = Some(FIRST.into());
        s.started = true;
        f.w.world().sessions.insert("c1".into(), s);
        f.start().await;
        assert!(!f.w.world().sessions["c1"].holds(FIRST));
        assert_eq!(f.w.terminals_list().sessions, []);
        f.w.stop();
    }

    // Prevents: a turn that runs in the person's terminal failed as "Claude
    // Code exited", or left running once Claude Code sits idle there.
    #[tokio::test]
    async fn a_turn_in_the_terminal_lasts_as_long_as_it_works() {
        let f = Fixture::new();
        f.open(FIRST, "busy");
        f.adopt("c1", FIRST).await.unwrap();
        f.w.with("c1", |s| {
            s.turn = Some(Turn::new("t1", now_ms() - 60_000));
        });
        f.w.liveness().await;
        f.w.liveness().await;
        assert_eq!(turn_reports(&f.w), []);
        f.open(FIRST, "idle");
        f.w.liveness().await;
        assert_eq!(turn_reports(&f.w), []);
        f.w.liveness().await;
        assert_eq!(turn_reports(&f.w), [("t1".into(), "completed".into())]);

        f.w.with("c1", |s| {
            s.turn = Some(Turn::new("t2", now_ms() - 60_000));
        });
        std::fs::remove_file(f.session_file()).unwrap();
        f.w.liveness().await;
        assert_eq!(turn_reports(&f.w)[1], ("t2".into(), "failed".into()));
    }

    // Prevents: a Stop that says nothing while Claude Code goes on in the
    // person's terminal, where the Chat cannot press Escape.
    #[tokio::test]
    async fn a_stop_says_where_claude_code_runs() {
        let f = Fixture::new();
        f.open(FIRST, "busy");
        f.adopt("c1", FIRST).await.unwrap();
        f.w.with("c1", |s| s.turn = Some(Turn::new("t1", now_ms())));
        f.w.on_cancel(json!({ "session_id": "c1", "turn_id": "t1" }))
            .await;
        for _ in 0..100 {
            if notices(&f.w).len() > 1 {
                break;
            }
            sleep_ms(20).await;
        }
        assert_eq!(notices(&f.w), [OPEN, STOP_THERE]);
    }

    // Prevents: a conversation left behind by `/bg`, or one that shows
    // everything again when it follows it.
    #[tokio::test]
    async fn a_session_sent_to_the_background_is_followed_there() {
        let f = Fixture::new();
        f.open(FIRST, "idle");
        f.adopt("c1", FIRST).await.unwrap();
        f.say(FIRST, &moved_to(NEXT));
        f.say(NEXT, &json!({ "type": "ai-title", "aiTitle": "Files" }));
        f.w.poll_session("c1").await;
        let ids = |s: &mut Sess| {
            (
                s.bg.clone().unwrap(),
                s.claude_session_id.clone().unwrap(),
                s.moved_to.clone(),
            )
        };
        assert_eq!(
            f.w.with("c1", ids).unwrap(),
            ("22222222".into(), FIRST.into(), Some(NEXT.into()))
        );
        assert!(notices(&f.w)[1].ends_with("claude attach 22222222"));
        // The first message there brings the whole conversation.
        f.say(NEXT, &user("u1", 1, "List the files"));
        f.say(NEXT, &assistant("a2", "r1", 4, "One file."));
        f.say(NEXT, &assistant("a3", "a2", 9, "And more."));
        f.w.poll_session("c1").await;
        assert_eq!(
            f.w.with("c1", ids).unwrap(),
            ("22222222".into(), NEXT.into(), None)
        );
        assert_eq!(f.mirrored(), ["And more."]);
    }

    // Prevents: "source session … not found", the end of a conversation
    // sent to the background and stopped before anything was said there.
    #[tokio::test]
    async fn one_moved_with_nothing_said_since_is_resumed_from_the_first() {
        let f = Fixture::new();
        f.say(FIRST, &moved_to(NEXT));
        f.say(NEXT, &json!({ "type": "ai-title", "aiTitle": "Files" }));
        f.daemon_runs("22222222");
        f.adopt("c1", FIRST).await.unwrap();
        // It survives a restart of the worker.
        let again = worker(&f.root());
        again.load_state().await;
        assert_eq!(
            again.with("c1", |s| s.moved_to.clone()).flatten(),
            Some(NEXT.into())
        );
        f.start().await;
        let calls = f.claude_calls();
        assert_eq!(calls[0], "stop 22222222", "{calls:?}");
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with(&format!("--bg --resume {FIRST} --settings "))),
            "{calls:?}"
        );
        let (bg, claude, moved) =
            f.w.with("c1", |s| {
                (
                    s.bg.clone(),
                    s.claude_session_id.clone(),
                    s.moved_to.clone(),
                )
            })
            .unwrap();
        assert_eq!(
            (bg.as_deref(), claude.as_deref(), moved),
            (Some("11111111"), Some(FIRST), None)
        );
        f.w.stop();
    }

    // Prevents: the import of a session whose conversation went on elsewhere
    // showing only its first part.
    #[tokio::test]
    async fn a_session_moved_before_the_import_is_taken_where_it_is_now() {
        let f = Fixture::new();
        f.say(FIRST, &moved_to(NEXT));
        f.say(NEXT, &user("u1", 1, "List the files"));
        f.say(NEXT, &assistant("a9", "u1", 9, "Here."));
        f.daemon_runs("22222222");
        f.adopt("c1", FIRST).await.unwrap();
        let (bg, claude) =
            f.w.with("c1", |s| (s.bg.clone(), s.claude_session_id.clone()))
                .unwrap();
        assert_eq!(
            (bg.as_deref(), claude.as_deref()),
            (Some("22222222"), Some(NEXT))
        );
        // Under any of its ids, it is this conversation's.
        for claude in [FIRST, NEXT] {
            assert_eq!(f.refusal("c2", claude).await, AdoptRefusal::InUse);
        }
        // The Chat only followed it: deleted, the person's session stays.
        f.w.forget("c1").await;
        assert_eq!(f.claude_calls(), Vec::<String>::new());
    }

    // Prevents: a session that the Chat itself started left running when its
    // conversation is deleted, for want of a record of how it started.
    #[tokio::test]
    async fn one_the_chat_started_ends_with_its_conversation() {
        let f = Fixture::new();
        f.daemon_runs("22222222");
        let mut s = Sess::new("c1", &f.cwd());
        s.bg = Some("22222222".into());
        s.claude_session_id = Some(NEXT.into());
        s.started = true;
        f.w.world().sessions.insert("c1".into(), s);
        f.w.forget("c1").await;
        for _ in 0..100 {
            if f.claude_calls().iter().any(|call| call == "stop 22222222") {
                return;
            }
            sleep_ms(20).await;
        }
        panic!("left running: {:?}", f.claude_calls());
    }

    // Prevents: a chat bound to a session it cannot continue, or two chats
    // on one.
    #[tokio::test]
    async fn what_cannot_be_continued_is_refused() {
        let f = Fixture::new();
        for id in ["", "../../secrets", "11111111-0000-4000-8000-00000000000Z"] {
            assert_eq!(f.refusal("c1", id).await, AdoptRefusal::InvalidId);
        }
        assert_eq!(f.refusal("c1", NEXT).await, AdoptRefusal::CannotResume);
        f.say(NEXT, &json!({ "type": "ai-title", "aiTitle": "Empty" }));
        assert_eq!(f.refusal("c1", NEXT).await, AdoptRefusal::CannotResume);
        f.adopt("c1", FIRST).await.unwrap();
        assert_eq!(f.refusal("c1", FIRST).await, AdoptRefusal::Started);
        assert_eq!(f.refusal("c2", FIRST).await, AdoptRefusal::InUse);
        std::fs::remove_dir(f.root().join("app")).unwrap();
        assert_eq!(f.refusal("c3", FIRST).await, AdoptRefusal::NoFolder);
    }

    // Prevents: a failed import that keeps the session from a later one, and
    // a history written over a conversation that has messages.
    #[tokio::test]
    async fn a_history_goes_only_into_an_empty_chat_and_whole() {
        let f = Fixture::new();
        reply(
            &f.w,
            "session::append-many",
            |_| json!({ "__error": "store down" }),
        );
        assert!(f.adopt("c1", FIRST).await.is_err());
        assert!(f.w.with("c1", |_| ()).is_none());
        record_calls(&f.w);
        reply(
            &f.w,
            "session::get",
            |_| json!({ "meta": { "message_count": 2 } }),
        );
        let answer = f.adopt("c1", FIRST).await.unwrap();
        assert!(
            matches!(
                answer,
                AdoptResponse::Adopted {
                    history: Some(AdoptHistory::None),
                    messages: 0,
                    commands: 0,
                    ..
                }
            ),
            "{answer:?}"
        );
        assert!(
            !calls(&f.w)
                .iter()
                .any(|(function, _)| function == "session::append-many")
        );
    }

    // Prevents: an import that takes "cannot say" for "runs nowhere", and
    // loses where `/bg` took the session.
    #[tokio::test]
    async fn an_import_waits_for_a_daemon_that_can_say() {
        let f = Fixture::new();
        f.say(FIRST, &moved_to(NEXT));
        f.daemon_runs("22222222");
        let deaf = f.root().join("out/deaf");
        std::fs::write(&deaf, "").unwrap();
        let error = format!("{:#}", f.adopt("c1", FIRST).await.unwrap_err());
        assert!(error.contains("Try again"), "{error}");
        assert!(f.w.with("c1", |_| ()).is_none());
        std::fs::remove_file(deaf).unwrap();
        f.adopt("c1", FIRST).await.unwrap();
        let moved = f.w.with("c1", |s| s.moved_to.clone()).flatten();
        assert_eq!(moved.as_deref(), Some(NEXT));
    }

    // Prevents: a sub-agent that never ends in the Chat, of a session the
    // daemon still lists though its process is gone.
    #[tokio::test]
    async fn a_sub_agent_of_a_stopped_background_session_ends() {
        let f = Fixture::new();
        f.daemon_runs("11111111");
        std::fs::write(f.root().join("out/ended/11111111"), "").unwrap();
        f.adopt("c1", FIRST).await.unwrap();
        // Kept, so that the first message finds it.
        let bg = f.w.with("c1", |s| s.bg.clone()).flatten();
        assert_eq!(bg.as_deref(), Some("11111111"));
        let child = f.w.new_child("c1", "a1", "child").unwrap();
        let file = f.transcript(FIRST).with_extension("");
        std::fs::create_dir_all(file.join("subagents")).unwrap();
        std::fs::write(file.join("subagents/agent-a1.jsonl"), "").unwrap();
        std::fs::write(file.join("subagents/agent-a1.meta.json"), "{}").unwrap();
        let written = SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(file.join("subagents/agent-a1.jsonl"))
            .unwrap()
            .set_modified(written)
            .unwrap();
        f.w.with(&child, |c| c.ready = true);
        for _ in 0..100 {
            if f.w.with(&child, |c| c.done) == Some(true) {
                return;
            }
            sleep_ms(20).await;
        }
        panic!("the sub-agent still reads as working");
    }

    // Prevents: two chats in one session, when `/bg` moves the one a chat
    // follows to a session another chat was given meanwhile.
    #[tokio::test]
    async fn a_session_another_chat_has_is_not_followed() {
        let f = Fixture::new();
        f.open(FIRST, "idle");
        f.adopt("c1", FIRST).await.unwrap();
        f.say(NEXT, &user("u1", 1, "List the files"));
        f.daemon_runs("22222222");
        f.adopt("c2", NEXT).await.unwrap();
        f.say(FIRST, &moved_to(NEXT));
        f.w.poll_session("c1").await;
        f.w.poll_session("c1").await;
        let (bg, claude, moved) =
            f.w.with("c1", |s| {
                (
                    s.bg.clone(),
                    s.claude_session_id.clone(),
                    s.moved_to.clone(),
                )
            })
            .unwrap();
        assert_eq!((bg, claude.as_deref(), moved), (None, Some(FIRST), None));
        assert_eq!(notices(&f.w).last().unwrap(), MOVED_TO_ANOTHER_CHAT);
    }

    // Prevents: a `/bg` typed while the worker was away that the Chat never
    // learns of.
    #[tokio::test]
    async fn a_move_while_the_worker_was_away_is_followed() {
        let f = Fixture::new();
        f.open(FIRST, "idle");
        f.adopt("c1", FIRST).await.unwrap();
        f.say(FIRST, &assistant("a3", "a2", 5, "Meanwhile."));
        f.say(FIRST, &moved_to(NEXT));
        let again = worker(&f.root());
        again.load_state().await;
        let (bg, moved) = again
            .with("c1", |s| (s.bg.clone(), s.moved_to.clone()))
            .unwrap();
        assert_eq!(
            (bg.as_deref(), moved.as_deref()),
            (Some("22222222"), Some(NEXT))
        );
    }

    // Prevents: a message from the Chat typed into a Claude Code that began
    // elsewhere, in its permission mode (it may ask nothing) and with none of
    // the Chat's cards.
    #[tokio::test]
    async fn nothing_is_typed_into_a_session_at_work_elsewhere() {
        let f = Fixture::new();
        f.daemon_runs("11111111");
        std::fs::write(f.root().join("out/busy/11111111"), "").unwrap();
        f.adopt("c1", FIRST).await.unwrap();
        match f.w.ensure_claude("c1", &Default::default()).await {
            Err(crate::cli::turns::EnsureError::Failed(why)) => assert_eq!(why, AT_WORK),
            other => panic!("{:?}", other.map_err(|e| format!("{e:?}"))),
        }
        // What it does goes on.
        assert_eq!(f.claude_calls(), Vec::<String>::new());
        // Nor into the turn the Chat follows there.
        let refused = f.w.with("c1", |s| {
            let mut turn = Turn::new("t1", now_ms());
            turn.prompt_seen = true;
            s.turn = Some(turn);
            crate::cli::steer::refusal(s, "t1")
        });
        assert!(refused.unwrap().is_some());
        // Idle, it starts again as one of the Chat's.
        f.w.with("c1", |s| s.turn = None);
        std::fs::remove_file(f.root().join("out/busy/11111111")).unwrap();
        f.start().await;
        assert!(
            f.claude_calls()
                .iter()
                .any(|call| call.contains("--permission-mode auto"))
        );
        f.w.stop();
    }

    // Prevents: a session handed over with `/bg` while the first message
    // starts Claude Code, that goes on unseen: the Chat says where it is.
    #[tokio::test]
    async fn a_move_during_the_first_start_is_said() {
        let f = Fixture::new();
        f.open(FIRST, "idle");
        f.adopt("c1", FIRST).await.unwrap();
        std::fs::write(f.root().join("out/slow"), "").unwrap();
        let start = f.start();
        let hand_over = async {
            while f.claude_calls().is_empty() {
                sleep_ms(20).await;
            }
            f.say(FIRST, &moved_to(NEXT));
            f.w.poll_session("c1").await;
            std::fs::remove_file(f.root().join("out/slow")).unwrap();
        };
        tokio::join!(start, hand_over);
        let (bg, moved) =
            f.w.with("c1", |s| (s.bg.clone(), s.moved_to.clone()))
                .unwrap();
        assert_eq!((bg.as_deref(), moved), (Some("33333333"), None));
        let said = notices(&f.w);
        assert!(
            said.iter()
                .any(|n| n.starts_with("The session that /bg")
                    && n.ends_with("claude attach 22222222")),
            "{said:?}"
        );
        f.w.stop();
    }

    // Prevents: a conversation of the Chat's own whose record says nothing of
    // what it runs in (or that the daemon runs it) told that it is open in a
    // terminal, and that it goes on in a copy.
    #[test]
    fn only_a_record_that_says_so_is_a_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let claude = "0b1c2d3e-0000-4000-8000-000000000000";
        let open = |kind: Value| {
            let mut said = json!({ "pid": std::process::id(), "sessionId": claude });
            if !kind.is_null() {
                said["kind"] = kind;
            }
            std::fs::write(sessions.join("1.json"), said.to_string()).unwrap();
            open_in_terminal(dir.path(), claude).is_some()
        };
        assert!(open(json!("interactive")));
        assert!(!open(json!("bg")));
        assert!(!open(Value::Null));
    }

    #[tokio::test]
    async fn an_imported_picture_has_the_same_entry_as_a_live_one() {
        let f = Fixture::new();
        f.w.world()
            .sessions
            .insert("c1".into(), Sess::new("c1", &f.cwd()));
        reply(
            &f.w,
            "session::put-attachment",
            |_| json!({ "attachment": { "attachment_id": "a1" } }),
        );
        let row = Row::Message(json!({
            "role": "function_result", "function_call_id": "t1",
            "content": [{ "type": "image", "mime": "image/png", "data": "YQ==" }],
        }));
        assert_eq!(f.w.write_history("c1", vec![row]).await.unwrap(), Some(1));
        let (_, append) = calls(&f.w)
            .into_iter()
            .find(|(name, _)| name == "session::append")
            .unwrap();
        assert_eq!(append["entry_id"], "cc_r_t1");
        assert_eq!(append["message"]["content"][0]["attachment_id"], "a1");
        assert_eq!(append["message"]["content"][0]["data"], "");
    }

    // Prevents: a history out of order around its notices, and a batch the
    // store takes too long to write.
    #[test]
    fn a_history_is_written_in_order_and_in_parts() {
        let message = |n: usize| Row::Message(json!({ "role": "user", "n": n }));
        let mut rows: Vec<Row> = (0..BATCH_ROWS + 1).map(message).collect();
        rows.push(Row::Notice("Compacted.".into()));
        rows.push(message(999));
        rows.push(Row::Message(json!({ "text": "x".repeat(BATCH_BYTES) })));
        let calls = writes("c1", rows);
        let sizes: Vec<usize> = calls
            .iter()
            .map(|(_, payload)| payload["messages"].as_array().map_or(0, Vec::len))
            .collect();
        assert_eq!(sizes, [BATCH_ROWS, 1, 0, 1, 1]);
        assert_eq!(calls[2].1["custom"]["data"]["message"], "Compacted.");
    }
}
