//! Messages between Claude Code sessions (held-messages §1.2, §2): the
//! session that sent one, found on this computer by the process Claude Code
//! verified; the whole text it sent; and the entry a message Claude read
//! gets in the conversation.
//!
//! `sessions/<pid>.json` and the transcripts are data another session
//! writes: a file counts only when it is that process's, and a transcript
//! only inside its own folder's `projects/`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::config::NS;
use crate::cli::held::{self, Dialog, Release, Sender};
use crate::cli::message::Fate;
use crate::cli::util::now_ms;
use crate::cli::worker::{Worker, transcript_file};

/// The most read of a `sessions/<pid>.json`.
const SESSION_FILE_BYTES: u64 = 64 * 1024;
/// The most read of the end of a transcript, for the message it sent.
const TRANSCRIPT_BYTES: u64 = 16 * 1024 * 1024;
/// The sub-agents' transcripts looked at, the newest ones.
const SUBAGENTS: usize = 8;
/// Messages delivered here whose transcript line is still to come.
const GIVEN_KEPT: usize = 16;
/// The marker of a turn a delivered message starts ([`Worker::on_turn`]
/// follows it); the send's key and the entry's id come of it.
const MARKER: &str = "peer_";

/// Where a message came from, as Claude Code says it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Address<'a> {
    /// `uds:<socket>` for a session of this computer.
    pub from: Option<&'a str>,
    /// The process at the other end, which Claude Code verified.
    pub pid: Option<u32>,
    /// When that process started, when Claude Code says it.
    pub started: Option<&'a str>,
}

/// A Claude Code session of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The Claude Code folder it runs in.
    pub folder: PathBuf,
    pub id: String,
    pub cwd: String,
}

/// Why Claude read a message without a card, or with one (`how`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// The person delivered it.
    Person,
    /// The conversation's rule did.
    Rule,
    /// Claude Code's setting for every conversation did.
    Setting,
    /// Claude Code asked nobody.
    Direct,
}

/// A message delivered here whose line the transcript has not shown yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Given {
    pub dialog: Dialog,
    pub sender: Sender,
    pub how: How,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
}

/// Keeps `given` for its line, the oldest first.
pub fn keep_given(list: &mut Vec<Given>, given: Given) {
    list.push(given);
    if list.len() > GIVEN_KEPT {
        list.remove(0);
    }
}

/// When the process `pid` started, as Claude Code writes it: the 22nd field
/// of `/proc/<pid>/stat`. None where there is no `/proc`, or no such process.
fn started(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat[stat.rfind(')')? + 1..]
        .split_whitespace()
        .nth(19)
        .map(str::to_string)
}

/// The end of `file`, at most `most` bytes, from a line's start.
fn tail(file: &Path, most: u64) -> Option<String> {
    let size = std::fs::metadata(file).ok().filter(|m| m.is_file())?.len();
    let from = size.saturating_sub(most);
    let bytes = crate::cli::mirror::read_at(file, from, size - from).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(match text.find('\n').filter(|_| from > 0) {
        Some(end) => text[end + 1..].to_string(),
        None => text.into_owned(),
    })
}

/// The session at `address`, looked for in the Claude Code folders
/// `folders`: the one whose `sessions/<pid>.json` says it is that process,
/// listens at that socket and started when that process did. None for an
/// address that is not one of this computer's.
pub fn session_at(folders: &[PathBuf], address: Address) -> Option<Session> {
    let pid = address.pid.filter(|pid| *pid > 1)?;
    let socket = address.from?.strip_prefix("uds:")?;
    // The process may have ended since; its file then has to match what
    // Claude Code verified.
    let started = match address.started {
        Some(started) => Some(started.to_string()),
        None => {
            let live = started(pid);
            if live.is_none() && Path::new("/proc/self/stat").exists() {
                return None;
            }
            live
        }
    };
    folders.iter().find_map(|folder| {
        let file = folder.join("sessions").join(format!("{pid}.json"));
        let meta = std::fs::symlink_metadata(&file).ok()?;
        if !meta.is_file() || meta.len() > SESSION_FILE_BYTES {
            return None;
        }
        let said: Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        let same = said["pid"] == pid
            && said["messagingSocketPath"] == socket
            && started
                .as_deref()
                .is_none_or(|started| said["procStart"] == started);
        let id = uuid::Uuid::try_parse(said["sessionId"].as_str().filter(|_| same)?).ok()?;
        let cwd = said["cwd"].as_str().filter(|cwd| cwd.starts_with('/'))?;
        Some(Session {
            folder: folder.clone(),
            id: id.hyphenated().to_string(),
            cwd: cwd.to_string(),
        })
    })
}

impl Session {
    /// Its transcript, then its newest sub-agents': each inside its Claude
    /// Code folder's `projects/`, links resolved.
    fn transcripts(&self) -> Vec<PathBuf> {
        let Ok(projects) = std::fs::canonicalize(self.folder.join("projects")) else {
            return Vec::new();
        };
        let inside = |file: &Path| {
            std::fs::canonicalize(file)
                .ok()
                .filter(|file| file.starts_with(&projects) && file.is_file())
        };
        let Some(main) = transcript_file(&self.folder, &self.cwd, &self.id) else {
            return Vec::new();
        };
        let mut agents: Vec<(std::time::SystemTime, PathBuf)> =
            std::fs::read_dir(main.with_extension("").join("subagents"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|file| file.extension().is_some_and(|e| e == "jsonl"))
                .filter_map(|file| {
                    let file = inside(&file)?;
                    Some((std::fs::metadata(&file).ok()?.modified().ok()?, file))
                })
                .collect();
        agents.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        inside(&main)
            .into_iter()
            .chain(agents.into_iter().take(SUBAGENTS).map(|(_, file)| file))
            .collect()
    }

    /// The whole text of the message `dialog` shows, which this session sent
    /// with `SendMessage`. None when no text it sent is the one held, or
    /// when two different ones could be: what Claude will read is then not
    /// known.
    pub fn text_of(&self, dialog: &Dialog) -> Option<String> {
        let mut found: BTreeSet<String> = BTreeSet::new();
        for file in self.transcripts() {
            let Some(text) = tail(&file, TRANSCRIPT_BYTES) else {
                continue;
            };
            for line in text.lines() {
                if !line.contains("\"SendMessage\"") {
                    continue;
                }
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                for block in entry["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_use"
                        && block["name"] == "SendMessage"
                        && let Some(text) = block["input"]["message"].as_str()
                        && dialog.is(text)
                    {
                        found.insert(text.to_string());
                    }
                }
            }
        }
        let first = found.pop_first()?;
        found.is_empty().then_some(first)
    }
}

/// The origin of `entry` (a transcript line) when it is a message from
/// another session that Claude read: a prompt of its own, or one it took
/// while it worked. A sub-agent's report has the same kind and is none.
pub fn origin(entry: &Value) -> Option<&Value> {
    let origin = match entry["type"].as_str()? {
        "user" if entry["isMeta"] == true => &entry["origin"],
        "attachment" if entry["attachment"]["type"] == "queued_command" => {
            &entry["attachment"]["origin"]
        }
        _ => return None,
    };
    (origin["kind"] == "peer" && origin["senderTaskId"].is_null() && origin["body"].is_string())
        .then_some(origin)
}

/// Whether the permission mode of the message's sender is of another class
/// than the conversation's (`bypass` where the line does not say), which
/// only the setting then lets through.
fn modes_differ(entry: &Value, origin: &Value, bypass: bool) -> bool {
    let own = entry["permissionMode"]
        .as_str()
        .map_or(bypass, |mode| mode == "bypassPermissions");
    origin["fromMode"]
        .as_str()
        .is_some_and(|from| (from == "bypass") != own)
}

impl Worker {
    /// The session at `address`, among every Claude Code folder known here.
    pub(crate) async fn session_at(&self, address: Address<'_>) -> Option<Session> {
        address.pid?;
        let folders = self.claude_folders().await;
        let (from, pid, started) = (
            address.from.map(str::to_string),
            address.pid,
            address.started.map(str::to_string),
        );
        tokio::task::spawn_blocking(move || {
            session_at(
                &folders,
                Address {
                    from: from.as_deref(),
                    pid,
                    started: started.as_deref(),
                },
            )
        })
        .await
        .ok()
        .flatten()
    }

    /// Who `session` is, and `claimed` the name it says it has: its iii
    /// conversation, by its title, when it is one.
    pub(crate) async fn sender(&self, session: Option<&Session>, claimed: Option<&str>) -> Sender {
        let Some(session) = session else {
            return Sender::unknown(claimed);
        };
        let conversation = self
            .world()
            .sessions
            .values()
            .find(|s| s.parent.is_none() && s.claude_session_id.as_deref() == Some(&session.id))
            .map(|s| s.session_id.clone());
        let title = match &conversation {
            None => None,
            Some(id) => self
                .call("session::get", json!({ "session_id": id }), 10_000)
                .await
                .ok()
                .and_then(|stored| stored["meta"]["title"].as_str().map(str::to_string))
                .filter(|title| !title.trim().is_empty()),
        };
        Sender::here(title.as_deref().or(claimed), conversation, &session.cwd)
    }

    /// The transcript line `entry` is a message from another session that
    /// Claude read: its entry in the conversation, once whatever happens
    /// (the entry's id is the line's), and a turn for what Claude does with
    /// it when none runs. `live`: read as Claude Code wrote it, not after a
    /// restart.
    pub(crate) async fn on_peer(self: &Arc<Self>, id: &str, entry: &Value, live: bool) {
        let (Some(origin), Some(uuid)) = (origin(entry), entry["uuid"].as_str()) else {
            return;
        };
        let Ok(uuid) = uuid::Uuid::try_parse(uuid) else {
            return;
        };
        let body = origin["body"].as_str().unwrap_or_default();
        let pid = origin["verifiedPeerPid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok());
        let known = self
            .with(id, |s| {
                let same = |dialog: &Dialog| dialog.pid == pid && dialog.is(body);
                // Delivered before the one that shows now, which may read
                // the same.
                if let Some(at) = s.let_through.iter().position(|g| same(&g.dialog)) {
                    return Some(s.let_through.remove(at));
                }
                let held = s.held.as_mut().filter(|h| !h.told && same(&h.dialog))?;
                held.told = true;
                held.fate.get_or_insert(Fate::Delivered(Release::Person));
                Some(Given {
                    dialog: held.dialog.clone(),
                    sender: held.sender.clone(),
                    how: held.how(),
                    question: held.card(),
                })
            })
            .flatten();
        let (sender, how, question) = match known {
            Some(given) => (given.sender, given.how, given.question),
            None => {
                let session = self
                    .session_at(Address {
                        from: origin["from"].as_str(),
                        pid,
                        started: origin["verifiedPeerProcStart"].as_str(),
                    })
                    .await;
                let sender = self.sender(session.as_ref(), origin["name"].as_str()).await;
                let (released, bypass) = self
                    .with(id, |s| {
                        let launch = s.launch.as_ref();
                        let bypass = crate::cli::skip::runs_skipping(launch, s.delegated);
                        (s.released.take(), bypass)
                    })
                    .unwrap_or_default();
                let how = if released == Some(Release::Setting)
                    || (modes_differ(entry, origin, bypass)
                        && crate::cli::inbox::accepts(&self.claude_config(id).config_dir))
                {
                    How::Setting
                } else {
                    How::Direct
                };
                (sender, how, None)
            }
        };
        tracing::info!(session = %id, ?how, question = question.as_deref(), "Claude read a message from another session");
        let marker = format!("{MARKER}{uuid}");
        let entry_id = crate::cli::turns::marker_entry_id(&marker);
        let body = crate::cli::labels::sanitize(body, true);
        let mut from = self.origin_of(id);
        if !from.is_object() {
            from = json!({});
        }
        from["notification"] = json!(true);
        from["peer_message"] = json!({
            "v": 1, "sender": sender.json(), "how": how, "msg_id": origin["msg_id"],
        });
        if let Some(question) = question {
            from["peer_message"]["question_id"] = json!(question);
        }
        self.write(
            "session::append",
            json!({
                "session_id": id,
                "entry_id": entry_id,
                "message": {
                    "role": "user",
                    "content": [{ "type": "text", "text": held::notification(&sender, &body) }],
                    "timestamp": now_ms(),
                },
                "origin": from,
            }),
        )
        .await;
        self.save_state();
        if live {
            self.follow_peer(id, marker, &sender).await;
        }
    }

    /// Opens a turn for what Claude does with the message `marker` names,
    /// when none runs. The message's own entry says why it runs: the send
    /// carries that entry's id, which the conversation has already.
    async fn follow_peer(self: &Arc<Self>, id: &str, marker: String, sender: &Sender) {
        if !self.needs_wake(id) {
            return;
        }
        let words = format!("Message from {}", sender.name);
        // A switch under way keeps what wakes the conversation for its end.
        if self.with(id, |s| s.switching > 0) == Some(true) {
            return self.wake(id, &words).await;
        }
        self.with(id, |s| {
            s.external.push_back(marker.clone());
            s.ended_without_turn = false;
        });
        let sent = self
            .call(
                "harness::send",
                json!({
                    "harness": NS,
                    "session_id": id,
                    "idempotency_key": format!("cc_{marker}"),
                    "message": {
                        "role": "custom", "custom_type": "notice",
                        "content": [{ "type": "text", "text": words }],
                        "details": { "reason": "info", "message": words },
                        "timestamp": now_ms(),
                    },
                }),
                30_000,
            )
            .await;
        match sent {
            Ok(answer) if answer["queued"] == true => {}
            // Its turn came during the send, or never comes.
            other => {
                if let Err(error) = other {
                    tracing::warn!(%error, session = %id, "opening a turn for a message from another session failed");
                }
                self.with(id, |s| s.external.retain(|m| *m != marker));
            }
        }
    }

    /// What Claude Code's transcript says of the messages it holds, as
    /// `entry` says it: kept for the card that waits, and a terminal opened
    /// for a session that has none (its dialog shows only there, and only
    /// there its deadline runs).
    pub(crate) fn on_told(self: &Arc<Self>, id: &str, entry: &Value) -> bool {
        let Some(told) = held::told(entry) else {
            return false;
        };
        let at = entry["timestamp"]
            .as_str()
            .and_then(crate::cli::background::timestamp_ms)
            .unwrap_or_else(now_ms);
        let fate = match &told {
            held::Told::Held { .. } => None,
            held::Told::Released { by, .. } => Some(Fate::Delivered(*by)),
            held::Told::Expired => Some(Fate::Expired),
            held::Told::Dropped => Some(Fate::Dropped),
        };
        let blind = self.with(id, |s| {
            if let Some(fate) = fate {
                // Said before the card's dialog showed: another message's.
                if let Some(held) = s.held.as_mut().filter(|h| at >= h.asked_ms) {
                    held.fate.get_or_insert(fate);
                }
                if let Fate::Delivered(by) = fate {
                    s.released = Some(by);
                }
                return None;
            }
            s.bg.clone()
        });
        if let Some(Some(bg)) = blind
            && self.pane(id).is_none()
        {
            let (me, id) = (self.clone(), id.to_string());
            tokio::spawn(async move {
                tracing::info!(session = %id, "Claude Code holds a message and has no terminal here: opening one");
                if let Err(error) = me.attach(&id, &bg).await {
                    tracing::warn!(session = %id, %error, "the terminal that shows a held message could not be opened");
                }
            });
        }
        true
    }

    /// At the start, before the transcript is skipped to its end: the lines
    /// about messages from other sessions Claude Code wrote while the worker
    /// was away, for [`Self::peers_resumed`].
    pub(crate) fn peers_while_away(&self, id: &str) {
        let Some((offset, last)) = self.with(id, |s| (s.offset, s.last_ts.clone())) else {
            return;
        };
        let Some(file) = self.jsonl_path(id) else {
            return;
        };
        let Ok(size) = std::fs::metadata(&file).map(|m| m.len()) else {
            return;
        };
        if size <= offset {
            return;
        }
        let from = offset.max(size.saturating_sub(TRANSCRIPT_BYTES));
        let Ok(bytes) = crate::cli::mirror::read_at(&file, from, size - from) else {
            return;
        };
        let lines: Vec<Value> = String::from_utf8_lossy(&bytes)
            .lines()
            .filter(|line| line.contains("peer") || line.contains(" held "))
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|entry| origin(entry).is_some() || held::told(entry).is_some())
            // A rewritten transcript, or a copy: handled before.
            .filter(|entry| match (entry["timestamp"].as_str(), &last) {
                (Some(ts), Some(last)) => ts > last.as_str(),
                _ => true,
            })
            .collect();
        self.with(id, |s| s.away = lines);
    }

    /// Handles what [`Self::peers_while_away`] found, once the harness
    /// answers. No turn starts for it: Claude's own output opens one.
    pub(crate) async fn peers_resumed(self: &Arc<Self>, id: &str) {
        for entry in self
            .with(id, |s| std::mem::take(&mut s.away))
            .unwrap_or_default()
        {
            if !self.on_told(id, &entry) {
                self.on_peer(id, &entry, false).await;
            }
        }
    }

    /// The lines of the transcript that say the messages Claude Code holds
    /// now, the oldest first, as (when, from, characters). A message the
    /// person declined is told by no line: one may be here still, until the
    /// next is held.
    pub(crate) fn holding(&self, id: &str) -> Vec<(u64, String, Option<usize>)> {
        let Some(text) = self
            .jsonl_path(id)
            .and_then(|file| tail(&file, TRANSCRIPT_BYTES))
        else {
            return Vec::new();
        };
        let mut holding: Vec<(u64, String, Option<usize>)> = Vec::new();
        for line in text.lines().filter(|line| line.contains(" held")) {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            match held::told(&entry) {
                Some(held::Told::Held {
                    from,
                    chars,
                    waiting,
                    ..
                }) => {
                    let at = entry["timestamp"]
                        .as_str()
                        .and_then(crate::cli::background::timestamp_ms)
                        .unwrap_or_else(now_ms);
                    holding.push((at, from, chars));
                    let extra = holding.len().saturating_sub(waiting);
                    holding.drain(..extra);
                }
                Some(held::Told::Released { count, .. }) => {
                    holding.drain(..count.min(holding.len()));
                }
                Some(held::Told::Expired | held::Told::Dropped) if !holding.is_empty() => {
                    holding.remove(0);
                }
                _ => {}
            }
        }
        holding
    }
}

#[cfg(test)]
mod tests;
