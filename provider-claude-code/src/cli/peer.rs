//! Messages between Claude Code sessions (held-messages §1.2, §2): the
//! session that sent one, found on this computer by the process Claude Code
//! verified; the whole text it sent; and the entry a message Claude read
//! gets in the conversation.
//!
//! `sessions/<pid>.json` and the transcripts are data another session
//! writes: a file counts only when it is that process's, and a transcript
//! only inside its own folder's `projects/`. The session a file names is
//! its process's word too, and `claude agents` repeats it (2.1.357), so it
//! counts only when no other live process says the same and, for one of the
//! conversations here, when its folder's daemon started that process for it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::config::NS;
use crate::cli::held::{self, Dialog, Release, Sender};
use crate::cli::message::Fate;
use crate::cli::sess::Due;
use crate::cli::util::now_ms;
use crate::cli::worker::{Worker, transcript_file};

/// The most read of a `sessions/<pid>.json`.
const SESSION_FILE_BYTES: u64 = 64 * 1024;
/// The most read of the end of a transcript, for the message it sent.
const TRANSCRIPT_BYTES: u64 = 16 * 1024 * 1024;
/// The most read of the daemon's list of what it runs.
const ROSTER_BYTES: u64 = 4 * 1024 * 1024;
/// How far a `SendMessage` may be from the line that says its message is
/// held: its answer comes 3 to 124 ms after that line, the call itself 8 to
/// 140 ms before when nobody was asked about it (110 of them, 2.1.357).
const SENT_MS: u64 = 2_000;
/// The sub-agents' transcripts looked at, the newest ones.
const SUBAGENTS: usize = 8;
/// Messages delivered here whose transcript line is still to come.
const GIVEN_KEPT: usize = 16;
/// How a prompt that is a message from another session begins, as Claude
/// Code hands it to its hooks (2.1.357).
const PROMPT: &str = "<cross-session-message ";
/// How long a reply waits for the line of the message it answers, in looks.
const LINE_LOOKS: u32 = 4;
const LINE_LOOK_MS: u64 = 100;
/// Messages the setting released whose transcript line is still to come.
const RELEASED_KEPT: usize = 32;
/// The most a result of `SendMessage` waits for who got the message.
const RECIPIENT_TIME: std::time::Duration = std::time::Duration::from_secs(1);
/// What Claude Code says after who got a `SendMessage`, by name and by socket
/// (570 of them read): anything else may be more of another's name.
const AFTER: [&str; 2] = [
    " (another Claude session on this machine; ",
    "; in that session's inbox, ",
];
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
    /// The iii conversation it is, once its process is known to be the one
    /// that runs for it.
    pub conversation: Option<String>,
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
pub(crate) fn started(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat[stat.rfind(')')? + 1..]
        .split_whitespace()
        .nth(19)
        .map(str::to_string)
}

/// Whether the process `pid` runs, the one that started at `at` (None where
/// that is not known).
pub(crate) fn runs(pid: u32, at: Option<&str>) -> bool {
    match started(pid) {
        Some(started) => at.is_none_or(|at| at == started),
        None => {
            !Path::new("/proc/self/stat").exists()
                // SAFETY: signal 0 only asks whether the process is there.
                && i32::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(pid, 0) } == 0)
        }
    }
}

/// What the session file `file` says; None for a link, or one too large.
pub(crate) fn session_file(file: &Path) -> Option<Value> {
    let meta = std::fs::symlink_metadata(file).ok()?;
    if !meta.is_file() || meta.len() > SESSION_FILE_BYTES {
        return None;
    }
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// The session `said`, a session file, names.
pub(crate) fn session_id(said: &Value) -> Option<uuid::Uuid> {
    uuid::Uuid::try_parse(said["sessionId"].as_str()?).ok()
}

/// Whether a live process other than `pid` says it is the session `id` too.
fn claimed_by_another(folders: &[PathBuf], id: uuid::Uuid, pid: u32) -> bool {
    folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder.join("sessions")).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| session_file(&entry.path()))
        .any(|said| {
            session_id(&said) == Some(id)
                && said["pid"]
                    .as_u64()
                    .and_then(|other| u32::try_from(other).ok())
                    .is_some_and(|other| other != pid && runs(other, said["procStart"].as_str()))
        })
}

/// A live process that says it is a session, as its file says it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Live {
    pid: u32,
    /// `uds:<socket>`, as an [`Address`] has it.
    from: String,
    started: Option<String>,
    name: Option<String>,
}

/// A `SendMessage` whose result is still to come: who it is for, as the call
/// says it, when it was made, and the sender's folder then, where Claude Code
/// looked for the name (the conversation may have moved to another since).
#[derive(Debug, Clone)]
pub struct Going {
    pub to: String,
    pub made: u64,
    pub folder: PathBuf,
}

/// The session a `SendMessage` to `to`, called at `made`, went to: the one
/// that has that socket, in any of `folders`, or that had that name by then,
/// in `own`, the sender's folder then (Claude Code finds by name only there);
/// it ran by then.
/// None when it is not one alone.
fn addressed(folders: &[PathBuf], own: &Path, to: &str, made: u64) -> Option<Live> {
    let socket = to.strip_prefix("uds:");
    let own = [own.to_path_buf()];
    let folders = if socket.is_some() { folders } else { &own };
    let by_then = |at: &Value| at.as_u64().is_none_or(|at| at <= made);
    let mut found = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder.join("sessions")).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| session_file(&entry.path()))
        .filter(|said| match socket {
            Some(socket) => said["messagingSocketPath"] == socket,
            None => said["name"] == to,
        })
        .filter_map(|said| {
            let pid = u32::try_from(said["pid"].as_u64()?).ok()?;
            let started = said["procStart"].as_str();
            let live = Live {
                pid,
                from: format!("uds:{}", said["messagingSocketPath"].as_str()?),
                started: started.map(str::to_string),
                name: said["name"].as_str().map(str::to_string),
            };
            let had_it =
                by_then(&said["startedAt"]) && (socket.is_some() || by_then(&said["nameSince"]));
            runs(pid, started).then_some((live, had_it))
        });
    // One that has the name only since may have it from the one that got the
    // message, which ended; and one that began since, its number and socket.
    let (one, had_it) = found.next()?;
    (had_it && found.all(|(other, _)| other.pid == one.pid)).then_some(one)
}

/// Whether `block`, the result of a `SendMessage` to `to`, says the message
/// went there. Not for one to a sub-agent, which has no message id, one that
/// did not go (`success: false`, and no error), one a hook sent elsewhere
/// (2.1.357), and one to a name with the ` [ref]` that tells two of it apart,
/// which the result leaves out: no session file says whose the reference is,
/// so once the other has ended the one left may not be the one that got it.
fn went_to(block: &Value, to: &str) -> bool {
    if block["is_error"] == true {
        return false;
    }
    let text = crate::cli::background::text_of(&block["content"]);
    let said: Value = serde_json::from_str(text.trim()).unwrap_or_default();
    if said["success"] != true || !said["msg_id"].is_string() {
        return false;
    }
    said["message"]
        .as_str()
        .and_then(|message| message.rsplit_once("→ ")?.1.strip_prefix(to))
        .is_some_and(|after| AFTER.iter().any(|known| after.starts_with(known)))
}

/// What the daemon of the Claude Code folder `folder` runs, by background
/// session: the list it keeps.
fn daemon_list(folder: &Path) -> Option<Value> {
    let file = folder.join("daemon/roster.json");
    let meta = std::fs::metadata(&file).ok()?;
    if !meta.is_file() || meta.len() > ROSTER_BYTES {
        return None;
    }
    let mut known: Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
    known.get_mut("workers").map(Value::take)
}

/// The process of the background session `bg` in `list` ([`daemon_list`]),
/// and when it started. The session's id there is not read: `/clear` in its
/// terminal gives the process another one, and the list keeps the first.
fn daemon_row(list: &Value, bg: &str) -> Option<(u32, Option<String>)> {
    let row = &list[bg];
    let pid = row["replPid"]
        .as_u64()
        .and_then(|pid| u32::try_from(pid).ok())?;
    Some((pid, row["replProcStart"].as_str().map(str::to_string)))
}

/// Whether the process `pid` is the one the daemon of `list` runs for `bg`:
/// false when that is another one, alive. None when the list says neither:
/// it is in another shape, or the session is not in it (stopped, maybe gone
/// on in a terminal) or has ended.
fn daemon_runs(list: &Value, bg: &str, pid: u32) -> Option<bool> {
    let (own, at) = daemon_row(list, bg)?;
    if own != pid {
        return runs(own, at.as_deref()).then_some(false);
    }
    let same = started(pid).is_none_or(|live| at.is_none_or(|at| at == live));
    same.then_some(true)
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
/// address that is not one of this computer's, and for a session another
/// live process says it is.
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
        let said = session_file(&folder.join("sessions").join(format!("{pid}.json")))?;
        let same = said["pid"] == pid
            && said["messagingSocketPath"] == socket
            && started
                .as_deref()
                .is_none_or(|started| said["procStart"] == started);
        let id = session_id(&said).filter(|_| same)?;
        if claimed_by_another(folders, id, pid) {
            tracing::warn!(session = %id, pid, "two processes say they are this session: neither is taken for it");
            return None;
        }
        let cwd = said["cwd"].as_str().filter(|cwd| cwd.starts_with('/'))?;
        Some(Session {
            folder: folder.clone(),
            id: id.hyphenated().to_string(),
            cwd: cwd.to_string(),
            conversation: None,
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
    /// with `SendMessage` just before Claude Code held it. None when no text
    /// it sent then is the one held, when two different ones could be, or
    /// when more were held than it sent: what Claude will read is then not
    /// known.
    pub(crate) fn text_of(&self, dialog: &Dialog, held: &HeldAt) -> Option<String> {
        let calls = self.calls(dialog);
        let mut texts = held.now.iter().map(|now| {
            let near = |at: u64| at.abs_diff(*now) <= SENT_MS;
            let mut sent: Vec<&str> = calls
                .iter()
                .filter(|call| near(call.at))
                .map(|call| call.text.as_str())
                .collect();
            // The text as drawn, over one something may be left out of.
            if sent.iter().any(|text| dialog.is(text)) {
                sent.retain(|text| dialog.is(text));
            }
            let first = *sent.first()?;
            let alone = sent.iter().all(|text| *text == first);
            let all = held.said.iter().filter(|at| near(**at)).count() <= sent.len();
            (alone && all).then_some(first)
        });
        // Any of those it holds may be the one that shows.
        let first = texts.next()??;
        texts
            .all(|text| text == Some(first))
            .then(|| first.to_string())
    }

    /// The calls of `SendMessage` whose text may be the message `dialog`
    /// shows.
    fn calls(&self, dialog: &Dialog) -> Vec<Sent> {
        let mut calls: Vec<Sent> = Vec::new();
        for file in self.transcripts() {
            let Some(text) = tail(&file, TRANSCRIPT_BYTES) else {
                continue;
            };
            let first = calls.len();
            for line in text.lines() {
                let answers = || calls[first..].iter().any(|c| line.contains(&c.id));
                if !line.contains("\"SendMessage\"") && !answers() {
                    continue;
                }
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let Some(at) = entry["timestamp"]
                    .as_str()
                    .and_then(crate::cli::background::timestamp_ms)
                else {
                    continue;
                };
                for block in entry["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_use"
                        && block["name"] == "SendMessage"
                        && let Some(id) = block["id"].as_str()
                        && let Some(text) = block["input"]["message"].as_str()
                        && dialog.may_be(text)
                    {
                        calls.push(Sent {
                            id: id.to_string(),
                            text: text.to_string(),
                            at,
                        });
                    } else if block["type"] == "tool_result"
                        && let Some(call) = calls[first..]
                            .iter_mut()
                            .find(|call| block["tool_use_id"] == call.id)
                    {
                        call.at = at;
                    }
                }
            }
        }
        calls
    }
}

/// A `SendMessage` a session made.
struct Sent {
    id: String,
    text: String,
    /// When it was answered: the person may be asked first whether it may
    /// send. When it was made, while it has no answer.
    at: u64,
}

/// When Claude Code held what a dialog shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct HeldAt {
    /// Each it holds now that reads the same, the oldest first: the one that
    /// shows is one of them.
    pub now: Vec<u64>,
    /// Each it ever held that does.
    said: Vec<u64>,
}

/// A message Claude Code's transcript says it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holding {
    pub at: u64,
    pub from: String,
    /// Its first line as drawn, and how long it is when not all of it is.
    first: String,
    chars: Option<usize>,
}

impl Holding {
    /// Whether it is the one `dialog` shows.
    fn shows(&self, dialog: &Dialog) -> bool {
        Some(&self.from) == dialog.from.as_ref()
            && self.chars.is_none_or(|chars| chars == dialog.size().1)
            && (self.chars.is_some() || dialog.may_be(&self.first))
    }

    /// Whether `body`, which came from `from`, may be it.
    fn is(&self, from: Option<&str>, body: &str) -> bool {
        from == Some(&self.from)
            && held::length(body) == self.chars.unwrap_or_else(|| held::length(&self.first))
    }
}

/// The messages the lines of a transcript say Claude Code holds.
#[derive(Debug, Default)]
struct Holds {
    /// Every one it said, the oldest first.
    said: Vec<Holding>,
    /// The ones it holds now. A message the person declined is told by no
    /// line: one may be here still, until the next is held.
    now: Vec<Holding>,
    /// The ones the last line about them let go of.
    released: Vec<Holding>,
}

impl Holds {
    /// What `text` says, up to the line `until` (a uuid) where one is given.
    fn read(text: &str, until: Option<&str>) -> Self {
        let mut holds = Self::default();
        for line in text.lines().filter(|line| line.contains(" held")) {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            match held::told(&entry) {
                Some(held::Told::Held {
                    from,
                    first,
                    chars,
                    waiting,
                }) => {
                    let at = entry["timestamp"]
                        .as_str()
                        .and_then(crate::cli::background::timestamp_ms)
                        .unwrap_or_else(now_ms);
                    let holding = Holding {
                        at,
                        from,
                        first,
                        chars,
                    };
                    holds.said.push(holding.clone());
                    holds.now.push(holding);
                    let extra = holds.now.len().saturating_sub(waiting);
                    holds.now.drain(..extra);
                }
                Some(held::Told::Released { count, .. }) => {
                    let count = count.min(holds.now.len());
                    holds.released = holds.now.drain(..count).collect();
                }
                Some(held::Told::Expired | held::Told::Dropped) if !holds.now.is_empty() => {
                    holds.now.remove(0);
                }
                _ => {}
            }
            if until.is_some() && entry["uuid"].as_str() == until {
                break;
            }
        }
        holds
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
    /// One that says it is a conversation of this worker's is that one when
    /// Claude Code's daemon runs its process for it, and no session at all
    /// when the daemon runs another. When the daemon does not say, it is a
    /// session of this computer, and not known to be the conversation.
    pub(crate) async fn session_at(&self, address: Address<'_>) -> Option<Session> {
        address.pid?;
        let folders = self.claude_folders().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "the Claude Code accounts could not be listed; a session is looked for in the other folders");
            self.known_folders()
        });
        self.session_in(folders, address).await
    }

    /// [`Self::session_at`], among those of `folders`.
    async fn session_in(&self, folders: Vec<PathBuf>, address: Address<'_>) -> Option<Session> {
        let process = address.pid?;
        let (from, pid, started) = (
            address.from.map(str::to_string),
            address.pid,
            address.started.map(str::to_string),
        );
        let mut session = tokio::task::spawn_blocking(move || {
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
        .flatten()?;
        let mut lists = HashMap::new();
        let mut runs_here = |conversation: &str, bg: &str| {
            let folder = self.claude_config(conversation).config_dir;
            let list = lists
                .entry(folder)
                .or_insert_with_key(|folder: &PathBuf| daemon_list(folder));
            daemon_runs(list.as_ref()?, bg, process)
        };
        let Some((conversation, bg)) = self.conversation_at(&session.id) else {
            // `/clear` in its terminal gave the process another session: the
            // daemon knows it all the same.
            session.conversation = self
                .in_background()
                .into_iter()
                .find(|(conversation, bg)| runs_here(conversation, bg) == Some(true))
                .map(|(conversation, _)| conversation);
            return Some(session);
        };
        match bg.and_then(|bg| runs_here(&conversation, &bg)) {
            Some(true) => session.conversation = Some(conversation),
            Some(false) => {
                tracing::warn!(session = %conversation, pid = process, "a process says it is this conversation, and is not the one that runs for it");
                return None;
            }
            None => {
                tracing::info!(session = %conversation, pid = process, "a process says it is this conversation, and Claude Code's daemon does not say so: it is shown by the name it gives");
            }
        }
        Some(session)
    }

    /// The conversation whose Claude Code session is `id`, and its
    /// background session.
    fn conversation_at(&self, id: &str) -> Option<(String, Option<String>)> {
        self.world()
            .sessions
            .values()
            .find(|s| s.parent.is_none() && s.claude_session_id.as_deref() == Some(id))
            .map(|s| (s.session_id.clone(), s.bg.clone()))
    }

    /// The conversations with a background session, and which.
    fn in_background(&self) -> Vec<(String, String)> {
        self.world()
            .sessions
            .values()
            .filter(|s| s.parent.is_none())
            .filter_map(|s| Some((s.session_id.clone(), s.bg.clone()?)))
            .collect()
    }

    /// Who `session` is, and `claimed` the name it says it has: its iii
    /// conversation, by its title, when it is one.
    pub(crate) async fn sender(&self, session: Option<&Session>, claimed: Option<&str>) -> Sender {
        let Some(session) = session else {
            return Sender::unknown(claimed);
        };
        let conversation = session.conversation.clone();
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

    /// The conversation the `SendMessage` `call` of the conversation `id`
    /// went to, when its result `block` says it did, by the checks a sender
    /// goes through. None when that is not sure, or takes too long: the Chat
    /// then shows the call, as it always did.
    pub(crate) async fn recipient(&self, id: &str, call: &str, block: &Value) -> Option<Value> {
        let going = self.with(id, |s| s.sends.remove(&call.to_string()))??;
        if !went_to(block, &going.to) {
            return None;
        }
        let look = async {
            // A conversation runs in a folder the worker knows by itself: no
            // need to ask for the accounts'.
            let folders = self.known_folders();
            let all = folders.clone();
            let live = tokio::task::spawn_blocking(move || {
                addressed(&all, &going.folder, &going.to, going.made)
            })
            .await
            .ok()
            .flatten()?;
            let at = Address {
                from: Some(&live.from),
                pid: Some(live.pid),
                started: live.started.as_deref(),
            };
            let session = self.session_in(folders, at).await?;
            session.conversation.as_ref()?;
            let who = self.sender(Some(&session), live.name.as_deref()).await;
            Some(json!({ "session_id": who.session_id, "name": who.name }))
        };
        // The conversation's next lines wait for this one, and a reply too.
        let until = tokio::time::Instant::now() + RECIPIENT_TIME;
        self.with(id, |s| s.looks_until = Some(until));
        let got = tokio::time::timeout_at(until, look).await;
        self.with(id, |s| s.looks_until = None);
        got.ok().flatten()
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
        // Let go of by the setting: said of this message, and of no later one.
        let released = self.with(id, |s| {
            s.peer_prompt = false;
            let at = s
                .released
                .iter()
                .position(|h| h.is(origin["from"].as_str(), body))?;
            Some(s.released.remove(at))
        });
        let known = self
            .with(id, |s| {
                let same = |dialog: &Dialog| dialog.pid == pid && dialog.may_be(body);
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
                let bypass = self
                    .with(id, |s| {
                        crate::cli::skip::runs_skipping(s.launch.as_ref(), s.delegated)
                    })
                    .unwrap_or_default();
                let how = if released.flatten().is_some()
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
        let chars = held::length(body);
        let (body, hidden) = crate::cli::pane::marked(body);
        let mut from = self.origin_of(id);
        if !from.is_object() {
            from = json!({});
        }
        from["notification"] = json!(true);
        from["peer_message"] = json!({
            "v": 1, "sender": sender.json(), "how": how, "msg_id": origin["msg_id"],
            "chars_total": chars,
        });
        if let Some(question) = question {
            from["peer_message"]["question_id"] = json!(question);
        }
        if hidden > 0 {
            from["peer_message"]["hidden_chars"] = json!(hidden);
        }
        let due = Due::new(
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
        );
        // Its line is not read again: kept until the entry is written.
        self.with(id, |s| {
            s.away.retain(|line| line["uuid"] != entry["uuid"]);
            s.keep_due(due.clone());
        });
        self.send_due(id, &due).await;
        if live {
            self.follow_peer(id, marker, &sender).await;
        }
    }

    /// Claude Code is about to answer `prompt` (its `UserPromptSubmit`
    /// hook, before the request).
    pub(crate) fn prompt_submitted(&self, id: &str, prompt: &str) {
        self.with(id, |s| s.peer_prompt = prompt.starts_with(PROMPT));
    }

    /// Claude answers with no turn here: when it is a message from another
    /// session it answers, whose line may reach the transcript a moment
    /// after the reply began, waits for it. That line opens the turn
    /// ([`Self::on_peer`]) and says why. Any other reply waits for nothing.
    pub(crate) async fn wait_for_peer(self: &Arc<Self>, id: &str) {
        for _ in 0..LINE_LOOKS {
            if self.with(id, |s| s.peer_prompt) != Some(true) || !self.needs_wake(id) {
                break;
            }
            crate::cli::util::sleep_ms(LINE_LOOK_MS).await;
            self.catch_up(id).await;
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
        let released = match fate {
            Some(Fate::Delivered(Release::Setting)) => {
                self.holds(id, entry["uuid"].as_str()).released
            }
            _ => Vec::new(),
        };
        let blind = self.with(id, |s| {
            if let Some(fate) = fate {
                // Said before the card's dialog showed: another message's.
                if let Some(held) = s.held.as_mut().filter(|h| at >= h.asked_ms) {
                    held.fate.get_or_insert(fate);
                }
                s.released.extend(released);
                let extra = s.released.len().saturating_sub(RELEASED_KEPT);
                s.released.drain(..extra);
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
    pub(crate) fn peers_while_away(&self, id: &str, end: u64) {
        use std::io::{BufRead, Read, Seek, SeekFrom};
        let Some((offset, last)) = self.with(id, |s| (s.offset, s.last_ts.clone())) else {
            return;
        };
        let Some(file) = self.jsonl_path(id).filter(|_| end > offset) else {
            return;
        };
        let Ok(mut file) = std::fs::File::open(&file) else {
            return;
        };
        if file.seek(SeekFrom::Start(offset)).is_err() {
            return;
        }
        // Line by line, however much there is: only those are kept.
        let mut away = Vec::new();
        for line in std::io::BufReader::new(file.take(end - offset)).split(b'\n') {
            let Ok(line) = line else {
                break;
            };
            let line = String::from_utf8_lossy(&line);
            if !["peer", " held ", "\"turnPromptId\""]
                .iter()
                .any(|part| line.contains(part))
            {
                continue;
            }
            let Ok(entry) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            // A rewritten transcript, or a copy: handled before.
            if let (Some(ts), Some(last)) = (entry["timestamp"].as_str(), &last)
                && ts <= last.as_str()
            {
                continue;
            }
            if entry["isSidechain"] != true {
                self.with(id, |s| crate::cli::message::prompt_read(s, &entry));
            }
            if origin(&entry).is_some() || held::told(&entry).is_some() {
                away.push(entry);
            }
        }
        self.with(id, |s| s.away.extend(away));
    }

    /// Handles what [`Self::peers_while_away`] found, once the harness
    /// answers, each kept until it was: the worker may stop in the middle.
    /// No turn starts for it: Claude's own output opens one.
    pub(crate) async fn peers_resumed(self: &Arc<Self>, id: &str) {
        while let Some(entry) = self.with(id, |s| s.away.first().cloned()).flatten() {
            if !self.on_told(id, &entry) {
                self.on_peer(id, &entry, false).await;
            }
            self.with(id, |s| s.away.retain(|line| *line != entry));
            self.save_state();
        }
    }

    /// What the conversation's transcript says of the messages Claude Code
    /// holds, up to its line `until` where one is given.
    fn holds(&self, id: &str, until: Option<&str>) -> Holds {
        self.jsonl_path(id)
            .and_then(|file| tail(&file, TRANSCRIPT_BYTES))
            .map(|text| Holds::read(&text, until))
            .unwrap_or_default()
    }

    /// The messages Claude Code holds now, the oldest first ([`Holds::now`]).
    pub(crate) fn holding(&self, id: &str) -> Vec<Holding> {
        self.holds(id, None).now
    }

    /// When Claude Code held the message `dialog` shows; nothing when its
    /// transcript does not say.
    pub(crate) fn held_at(&self, id: &str, dialog: &Dialog) -> HeldAt {
        let holds = self.holds(id, None);
        let shown = |list: Vec<Holding>| {
            list.into_iter()
                .filter(|h| h.shows(dialog))
                .map(|h| h.at)
                .collect()
        };
        HeldAt {
            now: shown(holds.now),
            said: shown(holds.said),
        }
    }
}

#[cfg(test)]
mod tests;
