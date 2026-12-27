//! A conversation's background shells and monitors (chat-harnesses H26):
//! `claude-code::background::{list, read, stop, on-changed}`, with the wire
//! of acp-client 0.1.9's background functions.
//!
//! Claude Code starts and owns these processes; the worker follows them from
//! what it already mirrors, the session transcript, and from the `.output`
//! file Claude Code writes for each task on this host:
//!
//! - **Start.** A `Bash` result whose `toolUseResult` carries
//!   `backgroundTaskId` and `backgroundOutputPath` (`run_in_background`, or a
//!   command the person moved there: `backgroundedByUser`) is a shell; a
//!   `Monitor` result (`toolUseResult {taskId, timeoutMs, persistent}`) is a
//!   monitor. The command and description come from the call. Sub-agents'
//!   transcripts count too: their items belong to the conversation, with the
//!   sub-agent's session as `transcript_session_id`.
//! - **End.** A `<task-notification>` with a `<status>` (in a
//!   `queue-operation`, a `queued_command` attachment or a prompt), a
//!   `TaskStop` result, or the file's ending (`[exited with code N]`,
//!   `[killed]` after a blank line), whichever comes first.
//! - **Output.** The file, read in bounded steps: a shell's bytes, a
//!   monitor's lines as events (at most 500 kept). A monitor whose file cannot
//!   be found takes its events from the notifications instead.
//!
//! `stop` ends the task's process group itself ([`crate::cli::bgproc`]).
//! Items are saved with their conversation (`sessions.json`) and followed
//! again after a restart.

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::bgproc;
use crate::cli::sess::Due;
use crate::cli::surface::{
    BACKGROUND_ON_CHANGED_ID, BackgroundListRequest, BackgroundReadRequest, BackgroundStopRequest,
};
use crate::cli::util::now_ms;
use crate::cli::worker::{Worker, slug_for};

/// What ended in the last minute is still listed by default.
pub const ENDED_LISTED_MS: u64 = 60_000;
/// Output and events notices come at most this often per item.
const NOTICE_EVERY_MS: u64 = 250;
/// An ended item's file is read on for this long, for its last output.
const DRAIN_MS: u64 = 5_000;
/// A monitor's file not found in this long: its events come from the
/// notifications.
const FIND_AFTER_MS: u64 = 2_000;
/// A stop not settled in this long (the worker restarted meanwhile): the
/// item runs again, with why.
const STOP_SETTLE_MS: u64 = 15_000;
/// No ending this long after a monitor's deadline (or a shell with no writer,
/// or a file gone): the item is lost.
const LOST_GRACE_MS: u64 = 30_000;
/// How long a line about a task waits for the notice of the stop that ends it.
const STOP_NOTICE_MS: u64 = 5 * 60_000;
/// A shell quiet for this long is checked for a process that still writes
/// its file, and again this often.
const QUIET_CHECK_MS: u64 = 30_000;
const WRITER_CHECK_EVERY_MS: u64 = 10_000;
/// How often a command whose process groups are known is asked for later ones.
const MORE_GROUPS_EVERY_MS: u64 = 30_000;
/// No writer twice, this far apart, and no ending: lost.
const ORPHAN_CONFIRM_MS: u64 = 5_000;
/// A `[killed]` this close to the deadline, or after, is the timeout's.
const TIMEOUT_SLACK_MS: u64 = 10_000;
/// What one tick reads of a file (more while a monitor's events are rebuilt
/// after a restart).
const CHUNK: u64 = 256 * 1024;
const REBUILD_CHUNK: u64 = 1024 * 1024;
/// A shell's last output kept for `read` once the file is gone.
const KEEP_BYTES: usize = 256 * 1024;
const READ_DEFAULT: u64 = 64 * 1024;
const READ_MAX: u64 = 256 * 1024;
/// No ending is this long: what came so far of a line is output.
const LINE_CAP: usize = 64 * 1024;
const LAST_LINE_BYTES: usize = 1024;
const EVENTS_KEPT: usize = 500;
const EVENT_CHARS: usize = 500;
const EVENTS_PER_NOTICE: usize = 20;
/// Saved with the conversation: what runs, then the newest ended.
const STORED_ENDED: usize = 50;
/// Kept in memory: what runs, then the newest ended.
const KEPT_ITEMS: usize = 200;
/// Background-capable calls whose result has not come yet.
const CALLS_KEPT: usize = 64;
/// Task folders a conversation's files were found in.
const DIRS_KEPT: usize = 8;
pub const TEXT_CAP: usize = 2048;
const LINE_CHARS: usize = 200;
const STOP_ERROR_CHARS: usize = 300;
/// How much of a description or command names a task in a note.
const LABEL_CHARS: usize = 120;
const TASK_ID_MAX: usize = 64;
const STDERR_PREFIX: &str = "[stderr] ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Shell,
    Monitor,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Shell => "shell",
            Kind::Monitor => "monitor",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    Stopping,
    Exited,
    Stopped,
    Lost,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Stopping => "stopping",
            State::Exited => "exited",
            State::Stopped => "stopped",
            State::Lost => "lost",
        }
    }

    pub fn is_live(self) -> bool {
        matches!(self, State::Running | State::Stopping)
    }
}

/// How Claude Code ended a task's `.output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// `[exited with code N]`; `None` for `unknown`.
    Exited(Option<i64>),
    /// `[killed]`: TaskStop, the timeout, or a monitor with too much output.
    Killed,
}

/// The ending a line of a `.output` file is, if it is one.
pub fn ending(line: &[u8]) -> Option<Ending> {
    if line == b"[killed]" {
        return Some(Ending::Killed);
    }
    let code = line
        .strip_prefix(b"[exited with code ")?
        .strip_suffix(b"]")?;
    if code == b"unknown" {
        return Some(Ending::Exited(None));
    }
    let code = std::str::from_utf8(code).ok()?.parse().ok()?;
    Some(Ending::Exited(Some(code)))
}

/// Claude Code's task ids are letters and digits; since one names a file,
/// nothing else is taken.
pub fn valid_task_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= TASK_ID_MAX && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The `.output` path of task `id` as Claude Code names it: absolute, no
/// `..`, the file `<id>.output` in a folder named `tasks`. Anything else is
/// dropped.
pub fn output_path(raw: &str, id: &str) -> Option<PathBuf> {
    let path = PathBuf::from(raw.trim());
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let parent = path.parent()?.file_name()?.to_str()?;
    (valid_task_id(id) && name == format!("{id}.output") && parent == "tasks").then_some(path)
}

/// A monitor's event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub at_ms: u64,
    pub line: String,
    pub stderr: bool,
}

impl Event {
    pub fn json(&self) -> Value {
        let mut v = json!({"seq": self.seq, "at_ms": self.at_ms, "line": self.line});
        if self.stderr {
            v["stderr"] = json!(true);
        }
        v
    }
}

/// What is followed of an item, in memory only.
#[derive(Debug, Clone, Default)]
struct Runtime {
    /// How far the file was read.
    offset: u64,
    /// (device, inode) of the file read so far.
    file_id: Option<(u64, u64)>,
    /// The line not ended yet, at most `LINE_CAP` bytes.
    line: Vec<u8>,
    /// The line not ended yet began before `line` (part of it is output).
    continued: bool,
    /// A blank line not taken as output yet: it may be the ending's.
    blank: bool,
    /// A shell's last output bytes, up to `complete`.
    tail: Vec<u8>,
    events: VecDeque<Event>,
    /// Events not in a notice yet.
    unsent: Vec<Event>,
    dirty: bool,
    last_notice_ms: u64,
    /// When the file last grew (or the item started, or was restored).
    grew_ms: u64,
    /// The file could not be opened since then.
    missing_since: Option<u64>,
    /// No process held the shell's file for writing since then.
    orphan_since: Option<u64>,
    writer_checked_ms: u64,
    /// Names its process groups, as `shell::servers::list` does, so that a server the
    /// command opened is found again. Empty until the processes were found.
    groups: Vec<String>,
    groups_asked_ms: u64,
    /// A monitor's events are read again after a restart up to this offset:
    /// no notices for them.
    rebuilding_to: Option<u64>,
    /// The events counted before the restart, kept if the file is gone.
    saved_events: u64,
    /// Read the file to its end once, however long ago the item ended (it
    /// was restored, or learnt of while the worker was away).
    catch_up: bool,
}

/// An end of a task that nobody else tells the person of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Unsaid {
    /// Nobody saw it.
    Lost,
    /// It was over when Claude Code started again.
    Left,
}

/// One background shell or monitor of a conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub n: u32,
    pub tool_call_id: String,
    pub transcript_session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_error: Option<String>,
    pub started_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_requested_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    #[serde(default)]
    pub event_count: u64,
    #[serde(default)]
    pub output_gen: u64,
    pub rev: u64,
    /// The task's `.output` file, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<PathBuf>,
    /// Where the output `read` serves ends, as a file offset.
    #[serde(default)]
    pub complete: u64,
    /// A monitor whose file was not found: its events come from the
    /// notifications.
    #[serde(default)]
    pub events_from_notices: bool,
    /// This worker's `stop` is under way.
    #[serde(default)]
    pub stop_by_user: bool,
    /// The file's ending was read, or nothing more will be.
    #[serde(default)]
    pub file_done: bool,
    /// The Claude Code session that ran the call: a monitor's process
    /// carries it (`CLAUDE_CODE_SESSION_ID`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_session: Option<String>,
    /// Claude Code is being stopped, and the notice of that names what ends with it: until
    /// then nothing is said of this one.
    #[serde(default)]
    stop_until_ms: u64,
    /// That notice named it.
    #[serde(default)]
    told: bool,
    /// How it ended, while no line about it is on its way to the Chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unsaid: Option<Unsaid>,
    #[serde(skip)]
    rt: Runtime,
}

fn bump(rev: u64, base: u64) -> u64 {
    (rev + 1).max(base)
}

/// `text` cut to at most `max` bytes, at a character, with `…` when cut.
pub fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

/// On one line with no control characters, trimmed, at most `max` characters.
fn single_line(text: &str, max: usize) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.trim()
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

impl Item {
    fn new(id: &str, kind: Kind, n: u32, call: &str, transcript: &str, root: &str) -> Self {
        Item {
            id: id.to_string(),
            kind,
            n,
            tool_call_id: call.to_string(),
            transcript_session_id: transcript.to_string(),
            subagent_session_id: (transcript != root).then(|| transcript.to_string()),
            command: None,
            ws_url: None,
            description: None,
            state: State::Running,
            exit_code: None,
            stopped_by: None,
            stop_error: None,
            started_at_ms: 0,
            ended_at_ms: None,
            deadline_ms: None,
            stop_requested_at_ms: None,
            last_line: None,
            event_count: 0,
            output_gen: 0,
            rev: 0,
            output: None,
            complete: 0,
            events_from_notices: false,
            stop_by_user: false,
            file_done: false,
            claude_session: None,
            stop_until_ms: 0,
            told: false,
            unsaid: None,
            rt: Runtime::default(),
        }
    }

    /// The item as `list` answers it.
    pub fn json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "kind": self.kind.as_str(),
            "n": self.n,
            "tool_call_id": self.tool_call_id,
            "transcript_session_id": self.transcript_session_id,
            "state": self.state.as_str(),
            "started_at_ms": self.started_at_ms,
            "bytes": self.bytes(),
            "rev": self.rev,
        });
        let o = v.as_object_mut().expect("an object");
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                o.insert(key.into(), value);
            }
        };
        put(
            "subagent_session_id",
            self.subagent_session_id.clone().map(Value::from),
        );
        put("command", self.command.clone().map(Value::from));
        put("ws_url", self.ws_url.clone().map(Value::from));
        put("description", self.description.clone().map(Value::from));
        put("ended_at_ms", self.ended_at_ms.map(Value::from));
        put("deadline_ms", self.deadline_ms.map(Value::from));
        put(
            "stop_requested_at_ms",
            self.stop_requested_at_ms.map(Value::from),
        );
        put("last_line", self.last_line.clone().map(Value::from));
        put("stop_error", self.stop_error.clone().map(Value::from));
        put(
            "groups",
            (!self.rt.groups.is_empty()).then(|| json!(self.rt.groups)),
        );
        if self.kind == Kind::Monitor {
            put("event_count", Some(self.event_count.into()));
        } else {
            put("output_gen", Some(self.output_gen.into()));
        }
        if self.state == State::Exited {
            o.insert(
                "exit_code".into(),
                self.exit_code.map_or(Value::Null, Value::from),
            );
        }
        if self.state == State::Stopped {
            o.insert(
                "stopped_by".into(),
                self.stopped_by.clone().map_or(Value::Null, Value::from),
            );
        }
        v
    }

    /// The output `read` may serve: up to the line not ended yet, unless a
    /// blank line is held, since what follows it may be the ending.
    pub fn bytes(&self) -> u64 {
        if self.rt.blank {
            self.complete
        } else {
            self.complete + self.rt.line.len() as u64
        }
    }

    fn wants_file(&self, now: u64) -> bool {
        !self.file_done
            && !self.events_from_notices
            && (self.state.is_live()
                || self.rt.catch_up
                || self.ended_at_ms.is_some_and(|at| now < at + DRAIN_MS))
    }

    /// The output read so far is gone: read from `start` on.
    fn restart_at(&mut self, start: u64, base: u64) {
        self.rev = bump(self.rev, base);
        if self.kind == Kind::Shell && (self.complete > 0 || self.last_line.is_some()) {
            self.last_line = None;
            self.rt.dirty = true;
            self.output_gen += 1;
        }
        self.rt.offset = start;
        self.complete = start;
        self.rt.line.clear();
        self.rt.continued = false;
        self.rt.blank = false;
        self.rt.tail.clear();
    }

    /// Takes `data`, read from the file at `self.rt.offset`; `eof` when it
    /// reached the file's end. The ending when it was read: the file's last
    /// line, after a blank line.
    fn take(&mut self, data: &[u8], eof: bool, now: u64, base: u64) -> Option<Ending> {
        if data.is_empty() {
            return None;
        }
        self.rev = bump(self.rev, base);
        self.rt.offset += data.len() as u64;
        let mut rest = data;
        while let Some(at) = rest.iter().position(|&b| b == b'\n') {
            let mut line = std::mem::take(&mut self.rt.line);
            line.extend_from_slice(&rest[..at]);
            rest = &rest[at + 1..];
            if std::mem::take(&mut self.rt.continued) {
                self.finish_long(&line);
                continue;
            }
            if self.rt.blank
                && eof
                && rest.is_empty()
                && let Some(end) = ending(&line)
            {
                self.rt.blank = false;
                self.file_done = true;
                return Some(end);
            }
            if std::mem::take(&mut self.rt.blank) {
                self.commit(b"", now);
            }
            if line.is_empty() {
                self.rt.blank = true;
            } else {
                self.commit(&line, now);
            }
        }
        self.rt.line.extend_from_slice(rest);
        if self.rt.line.len() > LINE_CAP {
            if std::mem::take(&mut self.rt.blank) {
                self.commit(b"", now);
            }
            let part = std::mem::take(&mut self.rt.line);
            self.long_part(&part, now);
            self.rt.continued = true;
        }
        if self.kind == Kind::Shell && !self.rt.blank && !self.rt.line.is_empty() {
            let text = last_text(&self.rt.line);
            self.set_last_line(&text);
            self.rt.dirty = true;
        }
        None
    }

    fn commit(&mut self, line: &[u8], now: u64) {
        self.complete += line.len() as u64 + 1;
        self.rt.dirty = true;
        match self.kind {
            Kind::Shell => {
                self.keep(line);
                self.keep(b"\n");
                if line.iter().any(|b| !b.is_ascii_whitespace()) {
                    let text = last_text(line);
                    self.set_last_line(&text);
                }
            }
            Kind::Monitor => self.event_from_line(line, now),
        }
    }

    fn long_part(&mut self, part: &[u8], now: u64) {
        let first = !self.rt.continued;
        self.complete += part.len() as u64;
        self.rt.dirty = true;
        match self.kind {
            Kind::Shell => {
                self.keep(part);
                let text = last_text(part);
                self.set_last_line(&text);
            }
            Kind::Monitor if first => self.event_from_line(part, now),
            Kind::Monitor => {}
        }
    }

    fn finish_long(&mut self, rest: &[u8]) {
        self.complete += rest.len() as u64 + 1;
        self.rt.dirty = true;
        if self.kind == Kind::Shell {
            self.keep(rest);
            self.keep(b"\n");
        }
    }

    fn keep(&mut self, bytes: &[u8]) {
        self.rt.tail.extend_from_slice(bytes);
        if self.rt.tail.len() > 2 * KEEP_BYTES {
            let cut = self.rt.tail.len() - KEEP_BYTES;
            self.rt.tail.drain(..cut);
        }
    }

    fn kept_tail(&self) -> &[u8] {
        &self.rt.tail[self.rt.tail.len().saturating_sub(KEEP_BYTES)..]
    }

    fn event_from_line(&mut self, line: &[u8], now: u64) {
        let head = &line[..line.len().min(EVENT_CHARS * 4)];
        let (_, _, text) = whole_chars(head);
        let text = strip_escapes(&text);
        let (text, stderr) = match text.strip_prefix(STDERR_PREFIX) {
            Some(text) => (text, true),
            None => (text.as_str(), false),
        };
        self.push_event(text, stderr, now);
    }

    fn push_event(&mut self, text: &str, stderr: bool, now: u64) {
        let text = after_returns(text);
        if text.trim().is_empty() {
            return;
        }
        let text: String = text.chars().take(EVENT_CHARS).collect();
        self.set_last_line(&text);
        self.event_count += 1;
        self.rt.dirty = true;
        let event = Event {
            seq: self.event_count,
            at_ms: now,
            line: text,
            stderr,
        };
        if self.rt.events.len() == EVENTS_KEPT {
            self.rt.events.pop_front();
        }
        self.rt.events.push_back(event.clone());
        if self.rt.unsent.len() == EVENTS_KEPT {
            self.rt.unsent.remove(0);
        }
        self.rt.unsent.push(event);
    }

    fn set_last_line(&mut self, text: &str) {
        let text = strip_escapes(text);
        self.last_line = Some(single_line(after_returns(&text), LINE_CHARS));
    }

    fn end(
        &mut self,
        state: State,
        exit_code: Option<i64>,
        stopped_by: Option<&str>,
        now: u64,
        base: u64,
    ) {
        self.rev = bump(self.rev, base);
        self.state = state;
        self.exit_code = exit_code;
        self.stopped_by = stopped_by.map(str::to_string);
        self.ended_at_ms = Some(now);
        self.stop_by_user = false;
        self.stop_error = None;
    }

    /// Ends the item as `how` says, if it still runs; who stopped it
    /// follows the stop under way. An exit with an unknown code learns it
    /// later. True when the item changed.
    fn finish(&mut self, how: Finish, now: u64, base: u64) -> bool {
        if !self.state.is_live() {
            if let (State::Exited, None, Finish::Exited(Some(code))) =
                (self.state, self.exit_code, how)
            {
                self.rev = bump(self.rev, base);
                self.exit_code = Some(code);
                return true;
            }
            return false;
        }
        if self.state == State::Stopping && self.stop_by_user {
            self.end(State::Stopped, None, Some("user"), now, base);
            return true;
        }
        match how {
            Finish::Exited(code) => self.end(State::Exited, code, None, now, base),
            Finish::Killed => {
                let by = self
                    .deadline_ms
                    .is_some_and(|d| now + TIMEOUT_SLACK_MS >= d)
                    .then_some("timeout");
                self.end(State::Stopped, None, by, now, base);
            }
            Finish::ByAgent => self.end(State::Stopped, None, Some("agent"), now, base),
            Finish::ByUser => self.end(State::Stopped, None, Some("user"), now, base),
            Finish::Lost => self.end(State::Lost, None, None, now, base),
        }
        true
    }

    fn begin_stop(&mut self, now: u64, base: u64) {
        self.rev = bump(self.rev, base);
        self.state = State::Stopping;
        self.stop_requested_at_ms = Some(now);
        self.stop_by_user = true;
        self.stop_error = None;
    }

    fn resume(&mut self, error: &str, base: u64) {
        self.rev = bump(self.rev, base);
        self.state = State::Running;
        self.stop_requested_at_ms = None;
        self.stop_by_user = false;
        self.stop_error = Some(single_line(error, STOP_ERROR_CHARS));
    }

    /// Stopped, or being stopped, by this worker's `stop`: by the person,
    /// from the Chat.
    fn stopped_from_chat(&self) -> bool {
        self.stop_by_user
            || (self.state == State::Stopped && self.stopped_by.as_deref() == Some("user"))
    }

    /// The task as the model and the Chat know it: its description, else
    /// its command.
    fn label(&self) -> String {
        let what = self
            .description
            .as_deref()
            .or(self.command.as_deref())
            .unwrap_or(&self.id);
        single_line(what, LABEL_CHARS)
    }

    /// What the model is told with the notification of a task the person
    /// stopped from the Chat, which reads as a failure (the stop's SIGTERM
    /// is "exit code 144").
    fn stop_note(&self) -> String {
        let what = match self.kind {
            Kind::Shell => "command",
            Kind::Monitor => "monitor",
        };
        format!(
            "The person stopped the background {what} \"{}\" (task {}) themselves, from the Chat. \
             It did not fail: the failure or exit code its notification reports comes from that stop. \
             Do not start it again unless the person asks.",
            self.label(),
            self.id
        )
    }

    /// The Chat's line for that notification, in place of Claude Code's.
    fn stopped_line(&self) -> String {
        let what = match self.kind {
            Kind::Shell => "Background command",
            Kind::Monitor => "Monitor",
        };
        format!("{what} \"{}\" was stopped from the Chat.", self.label())
    }

    fn notice_due(&self, now: u64) -> Option<&'static str> {
        let due = now >= self.rt.last_notice_ms + NOTICE_EVERY_MS;
        (self.rt.dirty && due && self.rt.rebuilding_to.is_none()).then_some(match self.kind {
            Kind::Shell => "output",
            Kind::Monitor => "events",
        })
    }

    /// The item as it is saved: without what is followed of it in memory.
    fn saved(&self) -> Item {
        Item {
            id: self.id.clone(),
            kind: self.kind,
            n: self.n,
            tool_call_id: self.tool_call_id.clone(),
            transcript_session_id: self.transcript_session_id.clone(),
            subagent_session_id: self.subagent_session_id.clone(),
            command: self.command.clone(),
            ws_url: self.ws_url.clone(),
            description: self.description.clone(),
            state: self.state,
            exit_code: self.exit_code,
            stopped_by: self.stopped_by.clone(),
            stop_error: self.stop_error.clone(),
            started_at_ms: self.started_at_ms,
            ended_at_ms: self.ended_at_ms,
            deadline_ms: self.deadline_ms,
            stop_requested_at_ms: self.stop_requested_at_ms,
            last_line: self.last_line.clone(),
            event_count: match self.rt.rebuilding_to {
                Some(_) => self.event_count.max(self.rt.saved_events),
                None => self.event_count,
            },
            output_gen: self.output_gen,
            rev: self.rev,
            output: self.output.clone(),
            // Mid-rebuild, what was known before it.
            complete: self.rt.rebuilding_to.unwrap_or(self.complete),
            events_from_notices: self.events_from_notices,
            stop_by_user: self.stop_by_user,
            file_done: self.file_done,
            claude_session: self.claude_session.clone(),
            stop_until_ms: self.stop_until_ms,
            told: self.told,
            unsaid: self.unsaid,
            rt: Runtime::default(),
        }
    }

    /// The notice of a change: the item, and for a monitor its new events.
    fn notice(&mut self, session_id: &str, change: &str, now: u64) -> Value {
        let mut v = self.json();
        v["session_id"] = json!(session_id);
        v["change"] = json!(change);
        v["now_ms"] = json!(now);
        if self.kind == Kind::Monitor && !self.rt.unsent.is_empty() {
            let from = self.rt.unsent.len().saturating_sub(EVENTS_PER_NOTICE);
            let events: Vec<Value> = self.rt.unsent[from..].iter().map(Event::json).collect();
            v["events"] = json!(events);
            v["next"] = json!(self.event_count);
            self.rt.unsent.clear();
        }
        self.rt.dirty = false;
        self.rt.last_notice_ms = now;
        v
    }

    /// After a restart: follow the file again from where the output served
    /// ended (a monitor's events from the start, so their `seq`s come out the
    /// same).
    fn restored(&mut self, now: u64) {
        self.rt = Runtime {
            grew_ms: now,
            catch_up: true,
            ..Runtime::default()
        };
        if self.kind == Kind::Monitor && !self.events_from_notices && self.output.is_some() {
            self.rt.rebuilding_to = Some(self.complete);
            self.rt.saved_events = self.event_count;
            self.complete = 0;
            self.event_count = 0;
            self.file_done = false;
        } else {
            self.rt.offset = self.complete;
        }
    }

    /// The file is not there (any more).
    fn missing(&mut self, now: u64) {
        self.rt.missing_since.get_or_insert(now);
        self.rt.catch_up = false;
        if let Some(to) = self.rt.rebuilding_to.take() {
            // Its events are gone with it: what was known stays.
            self.complete = to;
            self.rt.offset = to;
            self.event_count = self.rt.saved_events;
            self.file_done = true;
        }
    }
}

/// How an item ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Finish {
    Exited(Option<i64>),
    Killed,
    ByAgent,
    ByUser,
    Lost,
}

/// A call that may start or stop a background task, until its result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub id: String,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub persistent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

/// A conversation's background items, kept with it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Tracker {
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<Call>,
    #[serde(default)]
    pub shells: u32,
    #[serde(default)]
    pub monitors: u32,
    /// The `tasks` folders its files were in: where a monitor's is looked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirs: Vec<PathBuf>,
    /// A tick of its files runs.
    #[serde(skip)]
    pub busy: bool,
}

/// What a transcript entry says about background tasks.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    Call(Call),
    /// A tool result: its call, whether it failed, its text and Claude
    /// Code's `toolUseResult`.
    Result {
        call_id: String,
        is_error: bool,
        text: String,
        result: Value,
    },
    Notification(Notification),
}

/// A `<task-notification>`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notification {
    pub task_id: String,
    pub tool_use_id: Option<String>,
    pub output: Option<String>,
    pub status: Option<String>,
    pub summary: Option<String>,
    /// A monitor's event (no status).
    pub event: Option<String>,
}

const TRACKED_TOOLS: &[&str] = &["Bash", "Monitor", "TaskStop", "KillShell"];

pub fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn capped(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clip(s, TEXT_CAP))
}

/// What `entry`, a line of Claude Code's transcript, says about background
/// tasks.
pub fn parse_entry(entry: &Value) -> Vec<Seen> {
    let mut out = Vec::new();
    match entry["type"].as_str() {
        Some("assistant") => {
            for b in entry["message"]["content"].as_array().into_iter().flatten() {
                let name = b["name"].as_str().unwrap_or_default();
                if b["type"] != "tool_use" || !TRACKED_TOOLS.contains(&name) {
                    continue;
                }
                let Some(id) = b["id"].as_str() else { continue };
                let input = &b["input"];
                let timeout = input["timeout_ms"].as_u64().or(input["timeoutMs"].as_u64());
                out.push(Seen::Call(Call {
                    id: id.to_string(),
                    tool: name.to_string(),
                    command: capped(&input["command"]),
                    description: capped(&input["description"]),
                    timeout_ms: timeout,
                    persistent: input["persistent"] == true,
                    task_id: input["task_id"]
                        .as_str()
                        .or(input["shell_id"].as_str())
                        .map(str::to_string),
                }));
            }
        }
        Some("user") => {
            let content = &entry["message"]["content"];
            let results: Vec<&Value> = content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| b["type"] == "tool_result")
                .collect();
            if results.is_empty() {
                out.extend(
                    notifications(&text_of(content))
                        .into_iter()
                        .map(Seen::Notification),
                );
                return out;
            }
            let result = &entry["toolUseResult"];
            // The result Claude Code describes is the block that names its
            // task, else the first.
            let task = result["backgroundTaskId"]
                .as_str()
                .or(result["taskId"].as_str())
                .or(result["task_id"].as_str());
            let pick = task
                .and_then(|t| results.iter().find(|b| text_of(&b["content"]).contains(t)))
                .or(results.first())
                .copied();
            for b in &results {
                let Some(call_id) = b["tool_use_id"].as_str() else {
                    continue;
                };
                let described = pick.is_some_and(|p| std::ptr::eq(p, *b));
                out.push(Seen::Result {
                    call_id: call_id.to_string(),
                    is_error: b["is_error"] == true,
                    text: text_of(&b["content"]),
                    result: if described {
                        result.clone()
                    } else {
                        Value::Null
                    },
                });
            }
        }
        Some("attachment") if entry["attachment"]["type"] == "queued_command" => {
            let prompt = text_of(&entry["attachment"]["prompt"]);
            out.extend(notifications(&prompt).into_iter().map(Seen::Notification));
        }
        Some("queue-operation") if entry["operation"] == "enqueue" => {
            let content = text_of(&entry["content"]);
            out.extend(notifications(&content).into_iter().map(Seen::Notification));
        }
        _ => {}
    }
    out
}

/// The `<task-notification>`s in `text`.
pub fn notifications(text: &str) -> Vec<Notification> {
    static BLOCK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<task-notification>(.*?)</task-notification>").unwrap());
    if !text.contains("<task-notification>") {
        return Vec::new();
    }
    let tag = |body: &str, name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let at = body.find(&open)? + open.len();
        let end = body[at..].find(&close)? + at;
        Some(body[at..end].trim().to_string()).filter(|s| !s.is_empty())
    };
    BLOCK
        .captures_iter(text)
        .filter_map(|c| {
            let body = c.get(1)?.as_str();
            let task_id = tag(body, "task-id").filter(|t| valid_task_id(t))?;
            Some(Notification {
                task_id,
                tool_use_id: tag(body, "tool-use-id"),
                output: tag(body, "output-file"),
                status: tag(body, "status"),
                summary: tag(body, "summary"),
                event: tag(body, "event"),
            })
        })
        .collect()
}

/// Whether `text` holds only the notes Claude Code writes as it resumes a
/// session whose last process ended with tasks left (a stop, a restart, a
/// move to another account): "Background shell command didn't finish
/// before the previous session ended", "Background agent "…" was
/// restarted after the previous session ended". Measured on 2.1.348 and
/// 2.1.353: they start no turn, and the model reads them with its next
/// message, so they open no Chat turn either (D402).
/// Its words come after the task's quoted description (which may say
/// anything): `Background <kind> "<description>" <words>`.
pub fn left_by_a_restart(text: &str) -> bool {
    let found = notifications(text);
    !found.is_empty()
        && found
            .iter()
            .all(|n| n.summary.as_deref().is_some_and(restart_summary))
}

/// A summary Claude Code writes of a task its last process left: after
/// `Background <kind> "<description>"`, "didn't finish before the previous
/// session ended" or "was restarted after the previous session ended".
fn restart_summary(summary: &str) -> bool {
    const WORDS: [&str; 2] = [
        "didn't finish before the previous session ended",
        "was restarted after the previous session ended",
    ];
    let Some(rest) = summary.trim().strip_prefix("Background ") else {
        return false;
    };
    // The words that follow the kind and the description, if it has one.
    let words = match (rest.find('"'), rest.rfind('"')) {
        (Some(open), Some(close)) if close > open && !rest[..open].trim().is_empty() => {
            rest[close + 1..].trim_start()
        }
        (None, None) => {
            // No description: the kind is a word or two before them.
            let Some(at) = WORDS.iter().find_map(|w| rest.find(w)) else {
                return false;
            };
            let kind = &rest[..at];
            if kind.trim().is_empty() || !kind.chars().all(|c| c.is_ascii_lowercase() || c == ' ') {
                return false;
            }
            &rest[at..]
        }
        _ => return false,
    };
    WORDS.iter().any(|end| {
        words
            .strip_prefix(end)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with('.'))
    })
}

/// The exit code a notification's summary names (`… (exit code 1)`,
/// `… failed with exit code 144`, `… failed (exit 144)`).
pub fn summary_exit_code(summary: &str) -> Option<i64> {
    static CODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bexit(?: code)? (-?\d+)").unwrap());
    CODE.captures(summary)?.get(1)?.as_str().parse().ok()
}

/// Milliseconds since 1970 of a transcript timestamp
/// (`2026-12-13T12:53:34.342Z`).
pub fn timestamp_ms(ts: &str) -> Option<u64> {
    let b = ts.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || !ts.ends_with('Z') {
        return None;
    }
    let num = |s: &str| s.parse::<i64>().ok();
    let (y, mo, d) = (num(&ts[0..4])?, num(&ts[5..7])?, num(&ts[8..10])?);
    let (h, mi, s) = (num(&ts[11..13])?, num(&ts[14..16])?, num(&ts[17..19])?);
    let frac = ts[19..ts.len() - 1].strip_prefix('.').unwrap_or("");
    let ms = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(3).collect();
        num(&format!("{digits:0<3}"))?
    };
    // Days from civil (Howard Hinnant's algorithm).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total = ((days * 24 + h) * 60 + mi) * 60 + s;
    u64::try_from(total * 1000 + ms).ok()
}

/// Where a change is applied: the conversation, the transcript that holds
/// the entry, and the clocks.
pub struct Ctx<'a> {
    pub root: &'a str,
    pub transcript: &'a str,
    /// When the entry was written (its timestamp), else now.
    pub at: u64,
    pub now: u64,
    pub base: u64,
    /// The conversation's Claude Code session.
    pub claude_session: Option<&'a str>,
}

/// An item that changed, and how.
pub type Change = (String, &'static str);

impl Tracker {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.calls.is_empty() && self.shells == 0 && self.monitors == 0
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Some shell or monitor still runs (a restart would end it). `shells`
    /// and `monitors` count every task ever started (their numbers), not
    /// the ones running.
    pub fn busy(&self) -> bool {
        self.items.iter().any(|i| i.state.is_live())
    }

    /// The shells and monitors that still run, as the Chat names them
    /// (a restart ends them: its notice says which, D392).
    pub fn live_labels(&self) -> Vec<(Kind, String)> {
        self.items
            .iter()
            .filter(|i| i.state.is_live())
            .map(|i| (i.kind, i.label()))
            .collect()
    }

    /// Claude Code is about to be stopped: what runs now ends with it. Its notice names it
    /// ([`Tracker::stop_named`]), or nobody does and each is said for itself.
    pub fn stopping(&mut self, now: u64) {
        for item in &mut self.items {
            if !item.state.is_live() {
                // It ended with an earlier stop: this one's notice does not name it.
                item.stop_until_ms = 0;
            } else {
                item.stop_until_ms = now.saturating_add(STOP_NOTICE_MS);
            }
        }
    }

    /// Whether a notice that names what the stop ended is on its way to the Chat. If not,
    /// the stop failed or nothing named them, and each is said for itself.
    pub fn stop_named(&mut self, named: bool) {
        for item in self.items.iter_mut().filter(|i| i.stop_until_ms > 0) {
            item.told |= named;
            item.stop_until_ms = 0;
        }
    }

    /// What runs, for a line of the Chat ([`named`]).
    pub fn live_names(&self) -> Option<String> {
        let live = self.items.iter().filter(|i| i.state.is_live());
        named(live).map(|(names, _)| names)
    }

    fn item_mut(&mut self, id: &str) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    /// Some item still runs, or still has a file to read.
    pub fn needs_tick(&self, now: u64) -> bool {
        self.items
            .iter()
            .any(|i| i.state.is_live() || i.wants_file(now) || i.rt.dirty || i.unsaid.is_some())
    }

    fn remember_dir(&mut self, output: &Path) {
        if let Some(dir) = output.parent().map(Path::to_path_buf)
            && !self.dirs.contains(&dir)
        {
            self.dirs.push(dir);
            if self.dirs.len() > DIRS_KEPT {
                self.dirs.remove(0);
            }
        }
    }

    /// Applies what an entry said; the items that changed, and how.
    pub fn apply(&mut self, seen: Seen, ctx: &Ctx) -> Vec<Change> {
        match seen {
            Seen::Call(call) => {
                self.calls.retain(|c| c.id != call.id);
                self.calls.push(call);
                if self.calls.len() > CALLS_KEPT {
                    self.calls.remove(0);
                }
                Vec::new()
            }
            Seen::Result {
                call_id,
                is_error,
                text,
                result,
            } => self.on_result(&call_id, is_error, &text, &result, ctx),
            Seen::Notification(n) => self.on_notification(n, ctx),
        }
    }

    fn take_call(&mut self, id: &str) -> Option<Call> {
        let at = self.calls.iter().position(|c| c.id == id)?;
        Some(self.calls.remove(at))
    }

    fn on_result(
        &mut self,
        call_id: &str,
        is_error: bool,
        text: &str,
        result: &Value,
        ctx: &Ctx,
    ) -> Vec<Change> {
        let call = self.take_call(call_id);
        let tool = call.as_ref().map(|c| c.tool.as_str());
        if let Some(task) = result["backgroundTaskId"].as_str()
            && matches!(tool, Some("Bash") | None)
            && !is_error
        {
            let output = result["backgroundOutputPath"]
                .as_str()
                .and_then(|p| output_path(p, task));
            return self.start(
                task,
                Kind::Shell,
                call_id,
                call.as_ref(),
                output,
                None,
                false,
                ctx,
            );
        }
        if let Some(task) = result["taskId"].as_str()
            && (tool == Some("Monitor") || (tool.is_none() && text.starts_with("Monitor started")))
            && !is_error
        {
            let timeout = result["timeoutMs"]
                .as_u64()
                .or(call.as_ref().and_then(|c| c.timeout_ms));
            let persistent =
                result["persistent"] == true || call.as_ref().is_some_and(|c| c.persistent);
            return self.start(
                task,
                Kind::Monitor,
                call_id,
                call.as_ref(),
                None,
                timeout,
                persistent,
                ctx,
            );
        }
        if matches!(tool, Some("TaskStop" | "KillShell")) && !is_error {
            let task = result["task_id"]
                .as_str()
                .or(result["shell_id"].as_str())
                .map(str::to_string)
                .or(call.and_then(|c| c.task_id));
            if let Some(item) = task.as_deref().and_then(|t| self.item_mut(t))
                && item.finish(Finish::ByAgent, ctx.now, ctx.base)
            {
                return vec![(item.id.clone(), "state")];
            }
        }
        Vec::new()
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        task: &str,
        kind: Kind,
        call_id: &str,
        call: Option<&Call>,
        output: Option<PathBuf>,
        timeout: Option<u64>,
        persistent: bool,
        ctx: &Ctx,
    ) -> Vec<Change> {
        if !valid_task_id(task) || self.item(task).is_some() {
            return Vec::new();
        }
        let n = match kind {
            Kind::Shell => {
                self.shells += 1;
                self.shells
            }
            Kind::Monitor => {
                self.monitors += 1;
                self.monitors
            }
        };
        let mut item = Item::new(task, kind, n, call_id, ctx.transcript, ctx.root);
        if let Some(call) = call {
            item.command = call.command.clone();
            item.description = call.description.clone();
        }
        item.started_at_ms = ctx.at;
        item.deadline_ms = match (kind, persistent, timeout) {
            (Kind::Monitor, false, Some(t)) => Some(ctx.at + t),
            _ => None,
        };
        item.rev = bump(0, ctx.base);
        item.rt.grew_ms = ctx.now;
        item.claude_session = ctx.claude_session.map(str::to_string);
        if let Some(output) = &output {
            self.remember_dir(output);
        }
        item.output = output;
        self.items.push(item);
        self.prune();
        vec![(task.to_string(), "added")]
    }

    fn on_notification(&mut self, n: Notification, ctx: &Ctx) -> Vec<Change> {
        let output = n.output.as_deref().and_then(|p| output_path(p, &n.task_id));
        if let Some(output) = &output {
            self.remember_dir(output);
        }
        let Some(item) = self.item_mut(&n.task_id) else {
            return Vec::new();
        };
        if item.output.is_none() && output.is_some() && !item.events_from_notices {
            item.output = output;
        }
        let id = item.id.clone();
        if let Some(event) = n.event.as_deref()
            && n.status.is_none()
        {
            if item.kind == Kind::Monitor && item.events_from_notices && item.state.is_live() {
                item.rt.grew_ms = item.rt.grew_ms.max(ctx.now);
                item.rt.orphan_since = None;
                item.rev = bump(item.rev, ctx.base);
                item.push_event(&strip_escapes(event), false, ctx.now);
            }
            return Vec::new();
        }
        let code = n.summary.as_deref().and_then(summary_exit_code);
        let how = match n.status.as_deref() {
            Some("completed" | "failed") => Finish::Exited(code),
            Some("killed" | "stopped" | "cancelled") => Finish::Killed,
            _ => return Vec::new(),
        };
        let left = n.summary.as_deref().is_some_and(restart_summary);
        if item.finish(how, ctx.now, ctx.base) {
            // The notes come one by one: the next tick says them together.
            if left && !item.stopped_from_chat() {
                item.unsaid = Some(Unsaid::Left);
            }
            vec![(id, "state")]
        } else {
            Vec::new()
        }
    }

    /// What runs or has an end its chat was not told of, then the newest ended, `ended`
    /// of them.
    fn kept(&self, ended: usize) -> Vec<&Item> {
        let stays = |item: &Item| item.state.is_live() || item.unsaid.is_some();
        let mut done: Vec<&Item> = self.items.iter().filter(|i| !stays(i)).collect();
        done.sort_by_key(|i| std::cmp::Reverse(i.ended_at_ms.unwrap_or(i.started_at_ms)));
        let keep: Vec<&str> = done.iter().take(ended).map(|i| i.id.as_str()).collect();
        self.items
            .iter()
            .filter(|i| stays(i) || keep.contains(&i.id.as_str()))
            .collect()
    }

    fn prune(&mut self) {
        if self.items.len() <= KEPT_ITEMS {
            return;
        }
        let keep: Vec<String> = self.kept(KEPT_ITEMS).iter().map(|i| i.id.clone()).collect();
        self.items.retain(|i| keep.contains(&i.id));
    }

    /// What is saved with the conversation.
    pub fn stored(&self) -> Tracker {
        Tracker {
            items: self
                .kept(STORED_ENDED)
                .into_iter()
                .map(Item::saved)
                .collect(),
            calls: self.calls.clone(),
            shells: self.shells,
            monitors: self.monitors,
            dirs: self.dirs.clone(),
            busy: false,
        }
    }

    /// A tracker read back after a restart.
    pub fn restore(&mut self, now: u64) {
        for item in &mut self.items {
            item.restored(now);
        }
    }

    /// `list`'s items: oldest first; by default what runs and what ended in
    /// the last minute; with `only`, those whose call is in that transcript.
    pub fn listed(&self, all: bool, only: Option<&str>, now: u64) -> Vec<Value> {
        let mut items: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| only.is_none_or(|t| i.transcript_session_id == t))
            .filter(|i| {
                all || i.state.is_live()
                    || i.ended_at_ms
                        .is_some_and(|at| now.saturating_sub(at) < ENDED_LISTED_MS)
            })
            .collect();
        items.sort_by_key(|i| i.started_at_ms);
        items.into_iter().map(Item::json).collect()
    }
}

// ---------------------------------------------------------------------------
// Following the files (off the async runtime)

struct Job {
    id: String,
    /// The file is to be read (else only `alive` is checked).
    read: bool,
    path: Option<PathBuf>,
    candidates: Vec<PathBuf>,
    offset: u64,
    file_id: Option<(u64, u64)>,
    cap: u64,
    /// Whether the task's process is still there: a process that writes
    /// the shell's file, the monitor's own group.
    alive: Option<bgproc::Target>,
    /// Whose process groups are to be named.
    unnamed: Option<bgproc::Target>,
}

struct Chunk {
    start: u64,
    data: Vec<u8>,
    len: u64,
    file_id: Option<(u64, u64)>,
}

struct Done {
    id: String,
    read: bool,
    offset: u64,
    found: Option<PathBuf>,
    chunk: Option<Chunk>,
    writer: Option<bool>,
    groups: Option<Vec<String>>,
}

/// Opens a task's `.output` without following a link by that name and
/// without blocking on a FIFO; only a regular file.
fn open_output(path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    meta.is_file().then_some((file, meta))
}

fn file_id(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

fn work(job: Job) -> Done {
    let mut done = Done {
        id: job.id,
        read: job.read,
        offset: job.offset,
        found: None,
        chunk: None,
        writer: None,
        groups: job.unnamed.as_ref().map(bgproc::group_keys),
    };
    done.writer = job.alive.as_ref().map(|target| match target {
        bgproc::Target::Shell { output } => bgproc::has_writer(output),
        // Two candidates (or a failed look) are no proof it is gone.
        bgproc::Target::Monitor { .. } => bgproc::groups(target).map_or(true, |g| !g.is_empty()),
    });
    if !job.read {
        return done;
    }
    let opened = match &job.path {
        Some(path) => open_output(path).map(|f| (path.clone(), f)),
        None => job
            .candidates
            .iter()
            .find_map(|p| open_output(p).map(|f| (p.clone(), f))),
    };
    let Some((path, (mut file, meta))) = opened else {
        return done;
    };
    if job.path.is_none() {
        done.found = Some(path.clone());
    }
    let id = file_id(&meta);
    let len = meta.len();
    let start = if job.file_id.is_some_and(|known| known != id) || len < job.offset {
        0
    } else {
        job.offset
    };
    let want = len.saturating_sub(start).min(job.cap);
    let mut data = Vec::with_capacity(want as usize);
    if want > 0 && file.seek(SeekFrom::Start(start)).is_ok() {
        let _ = (&mut file).take(want).read_to_end(&mut data);
    }
    done.chunk = Some(Chunk {
        start,
        data,
        len,
        file_id: Some(id),
    });
    done
}

/// Where a monitor's file may be: the conversation's known `tasks` folders,
/// then Claude Code's formula (`<tmp>/claude-<uid>/<cwd slug>/<session>/tasks`)
/// under the temporary folders it may use.
fn candidates(id: &str, dirs: &[PathBuf], cwd: &str, claude_session: Option<&str>) -> Vec<PathBuf> {
    let file = format!("{id}.output");
    let mut out: Vec<PathBuf> = dirs.iter().rev().map(|d| d.join(&file)).collect();
    if let Some(session) = claude_session.filter(|s| !s.contains(['/', '\\']) && !s.contains(".."))
    {
        // SAFETY: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let mut roots: Vec<PathBuf> = ["CLAUDE_CODE_TMPDIR", "TMPDIR"]
            .iter()
            .filter_map(|k| {
                std::env::var_os(k)
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .collect();
        roots.push(PathBuf::from("/tmp"));
        roots.push(PathBuf::from("/var/tmp"));
        for root in roots {
            let path = root
                .join(format!("claude-{uid}"))
                .join(slug_for(cwd))
                .join(session)
                .join("tasks")
                .join(&file);
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

impl Item {
    fn job(
        &self,
        now: u64,
        dirs: &[PathBuf],
        cwd: &str,
        claude_session: Option<&str>,
    ) -> Option<Job> {
        let read = self.wants_file(now);
        let quiet = now.saturating_sub(self.rt.grew_ms) >= QUIET_CHECK_MS;
        let due = self.state == State::Running
            && quiet
            && now.saturating_sub(self.rt.writer_checked_ms)
                >= if self.rt.orphan_since.is_some() {
                    ORPHAN_CONFIRM_MS
                } else {
                    WRITER_CHECK_EVERY_MS
                };
        let alive = due.then(|| self.target(claude_session).ok()).flatten();
        // Once found, they stay its own. It can start another later (`setsid`).
        let asked = self.rt.groups_asked_ms;
        let again = match self.rt.groups.is_empty() {
            true => WRITER_CHECK_EVERY_MS,
            false => MORE_GROUPS_EVERY_MS,
        };
        let unnamed = (self.state == State::Running
            && (asked == 0 || now.saturating_sub(asked) >= again))
            .then(|| self.target(claude_session).ok())
            .flatten();
        if !read && alive.is_none() && unnamed.is_none() {
            return None;
        }
        Some(Job {
            id: self.id.clone(),
            read,
            path: self.output.clone(),
            candidates: if self.output.is_none() {
                candidates(&self.id, dirs, cwd, claude_session)
            } else {
                Vec::new()
            },
            offset: self.rt.offset,
            file_id: self.rt.file_id,
            cap: if self.rt.rebuilding_to.is_some() {
                REBUILD_CHUNK
            } else {
                CHUNK
            },
            alive,
            unnamed,
        })
    }

    /// What `bgproc` looks for: the shell's file, or the monitor's command
    /// in its Claude Code session.
    fn target(&self, conversation: Option<&str>) -> Result<bgproc::Target, String> {
        match self.kind {
            Kind::Shell => Ok(bgproc::Target::Shell {
                output: self.output.clone().ok_or_else(|| {
                    format!(
                        "The output file of the background task {} is not known, so its process cannot be found.",
                        self.id
                    )
                })?,
            }),
            Kind::Monitor => Ok(bgproc::Target::Monitor {
                command: self.command.clone().ok_or_else(|| {
                    format!(
                        "The command of the monitor {} is not known, so its process cannot be found.",
                        self.id
                    )
                })?,
                session: self
                    .claude_session
                    .clone()
                    .or(conversation.map(str::to_string))
                    .ok_or_else(|| "The conversation has no Claude Code session.".to_string())?,
            }),
        }
    }

    /// Takes a read's result; true when the item's state changed.
    fn apply(&mut self, done: Done, now: u64, base: u64) -> bool {
        if self.rt.offset != done.offset {
            return false;
        }
        if let Some(found) = done.found {
            self.output = Some(found);
        }
        if let Some(writer) = done.writer {
            self.rt.writer_checked_ms = now;
            self.rt.orphan_since = match (writer, self.rt.orphan_since) {
                (true, _) => None,
                (false, None) => Some(now),
                (false, since) => since,
            };
        }
        if let Some(groups) = done.groups {
            self.rt.groups_asked_ms = now;
            for group in groups {
                if !self.rt.groups.contains(&group) {
                    self.rt.groups.push(group);
                }
            }
        }
        let Some(chunk) = done.chunk else {
            if done.read {
                self.missing(now);
            }
            return false;
        };
        self.rt.missing_since = None;
        if chunk.start != self.rt.offset
            || (self.rt.file_id.is_some() && self.rt.file_id != chunk.file_id)
        {
            self.restart_at(chunk.start, base);
        }
        self.rt.file_id = chunk.file_id;
        let reached = chunk.start + chunk.data.len() as u64;
        let eof = reached >= chunk.len;
        if eof {
            self.rt.catch_up = false;
        }
        let end = if chunk.data.is_empty() {
            None
        } else {
            self.rt.grew_ms = now;
            self.rt.orphan_since = None;
            self.take(&chunk.data, eof, now, base)
        };
        if let Some(to) = self.rt.rebuilding_to
            && reached >= to.min(chunk.len)
        {
            // The events read again after a restart are the ones known
            // before: none is news.
            self.rt.rebuilding_to = None;
            self.rt.unsent.clear();
            self.rt.dirty = false;
        }
        let Some(end) = end else {
            return false;
        };
        match end {
            Ending::Exited(code) => self.finish(Finish::Exited(code), now, base),
            Ending::Killed => self.finish(Finish::Killed, now, base),
        }
    }

    /// Lost: a shell whose file nobody writes and which never ended, a file
    /// gone, a monitor past its deadline with no ending; or a monitor whose
    /// file was never found takes its events from the notifications.
    fn check(&mut self, now: u64, base: u64) -> bool {
        if !self.state.is_live() {
            return false;
        }
        if self.state == State::Stopping
            && self
                .stop_requested_at_ms
                .is_some_and(|at| now >= at + STOP_SETTLE_MS)
        {
            self.resume("The stop did not finish; the task may still run.", base);
            return true;
        }
        if self.kind == Kind::Monitor
            && self.output.is_none()
            && !self.events_from_notices
            && now >= self.started_at_ms.max(self.rt.grew_ms) + FIND_AFTER_MS
        {
            self.events_from_notices = true;
        }
        let orphan = self
            .rt
            .orphan_since
            .is_some_and(|since| now >= since + ORPHAN_CONFIRM_MS);
        let gone = self
            .rt
            .missing_since
            .is_some_and(|since| now >= since + LOST_GRACE_MS)
            && self.output.is_some();
        let overdue = self
            .deadline_ms
            .is_some_and(|d| now >= d.max(self.rt.grew_ms) + LOST_GRACE_MS);
        if orphan || gone || overdue {
            return self.finish(Finish::Lost, now, base);
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Text helpers (as acp-client's)

fn after_returns(text: &str) -> &str {
    text.rsplit('\r')
        .find(|s| !s.trim().is_empty())
        .unwrap_or(text)
}

/// `text` without ANSI/VT escape sequences (CSI, OSC and the other string
/// sequences up to their BEL or ST, two- and three-character escapes, a lone
/// ESC).
pub fn strip_escapes(text: &str) -> String {
    if !text.contains([
        '\x1b', '\u{90}', '\u{98}', '\u{9b}', '\u{9d}', '\u{9e}', '\u{9f}',
    ]) {
        return text.to_string();
    }
    let in_range = |c: char, from: char, to: char| (from..=to).contains(&c);
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    skip_csi(&mut chars);
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    skip_string(&mut chars);
                }
                Some(c) if in_range(c, '\x20', '\x2f') => {
                    while chars.next_if(|&c| in_range(c, '\x20', '\x2f')).is_some() {}
                    chars.next_if(|&c| in_range(c, '\x30', '\x7e'));
                }
                Some(c) if in_range(c, '\x30', '\x7e') => {
                    chars.next();
                }
                _ => {}
            },
            '\u{9b}' => skip_csi(&mut chars),
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => skip_string(&mut chars),
            c => out.push(c),
        }
    }
    out
}

fn skip_csi(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while chars.next_if(|&c| ('\x20'..='\x3f').contains(&c)).is_some() {}
    chars.next_if(|&c| ('\x40'..='\x7e').contains(&c));
}

fn skip_string(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while let Some(c) = chars.next() {
        match c {
            '\x07' | '\u{9c}' => return,
            '\x1b' => {
                chars.next_if_eq(&'\\');
                return;
            }
            _ => {}
        }
    }
}

fn last_text(line: &[u8]) -> String {
    let from = line.len().saturating_sub(LAST_LINE_BYTES);
    whole_chars(&line[from..]).2
}

/// `data` without a broken character at either end: the bytes dropped at the
/// start, the bytes the text comes from, and the text.
fn whole_chars(data: &[u8]) -> (usize, usize, String) {
    let skip = data
        .iter()
        .take(3)
        .take_while(|b| (**b & 0xC0) == 0x80)
        .count();
    let body = &data[skip..];
    let body = &body[..body.len() - unfinished(body)];
    (skip, body.len(), String::from_utf8_lossy(body).into_owned())
}

fn unfinished(data: &[u8]) -> usize {
    for back in 1..=data.len().min(3) {
        let b = data[data.len() - back];
        if (b & 0xC0) == 0x80 {
            continue;
        }
        let needs = match b {
            0xF0..=0xF7 => 4,
            0xE0..=0xEF => 3,
            0xC0..=0xDF => 2,
            _ => 1,
        };
        return if needs > back { back } else { 0 };
    }
    0
}

/// Part of a shell's output.
#[derive(Debug, PartialEq)]
struct Part {
    from: u64,
    next: u64,
    text: String,
    cut: bool,
}

/// `[from, to)` of the file, cut to whole characters; `None` when it is gone,
/// another file, or shorter.
fn read_range(path: &Path, known: Option<(u64, u64)>, from: u64, to: u64) -> Option<Part> {
    let (mut file, meta) = open_output(path)?;
    if known.is_some_and(|k| k != file_id(&meta)) || meta.len() < to {
        return None;
    }
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut data = Vec::with_capacity((to - from) as usize);
    (&mut file).take(to - from).read_to_end(&mut data).ok()?;
    if data.len() as u64 != to - from {
        return None;
    }
    let (skip, used, text) = whole_chars(&data);
    let from = from + skip as u64;
    Some(Part {
        from,
        next: from + used as u64,
        text,
        cut: false,
    })
}

fn from_tail(tail: &[u8], end: u64, asked: u64, limit: u64) -> Part {
    let start = end.saturating_sub(tail.len() as u64);
    let from = asked.max(start).min(end);
    let to = from.saturating_add(limit).min(end);
    let bytes = &tail[(from - start) as usize..(to - start) as usize];
    let (skip, used, text) = whole_chars(bytes);
    let from = from + skip as u64;
    Part {
        from,
        next: from + used as u64,
        text,
        cut: asked < start,
    }
}

fn no_item(id: &str) -> String {
    format!("This conversation has no background task {id}.")
}

// ---------------------------------------------------------------------------
// The worker's side

/// What a shell's `read` needs, taken under the lock.
struct ShellPlan {
    path: Option<PathBuf>,
    known: Option<(u64, u64)>,
    tail: Vec<u8>,
    complete: u64,
    end: u64,
    asked: u64,
    limit: u64,
}

impl Worker {
    /// The conversation `id` belongs to, and the sub-agent's transcript
    /// when `id` is one.
    fn bg_root(&self, id: &str) -> Option<(String, Option<String>)> {
        self.with(id, |s| match &s.parent {
            Some(parent) => (parent.clone(), Some(id.to_string())),
            None => (id.to_string(), None),
        })
    }

    /// Where this worker's `rev`s start: above every earlier worker's.
    pub fn bg_base(&self) -> u64 {
        self.bg_base
    }

    /// A transcript line of `id` (a conversation or a sub-agent's).
    pub fn bg_entry(self: &Arc<Self>, id: &str, entry: &Value) {
        let seen = parse_entry(entry);
        if seen.is_empty() {
            return;
        }
        let Some((root, sub)) = self.bg_root(id) else {
            return;
        };
        if sub.is_none() && entry["isSidechain"] == true {
            return;
        }
        let now = now_ms();
        let at = entry["timestamp"]
            .as_str()
            .and_then(timestamp_ms)
            .unwrap_or(now);
        let transcript = sub.clone().unwrap_or_else(|| root.clone());
        let (notices, save) = {
            let mut w = self.world();
            let Some(s) = w.sessions.get_mut(&root) else {
                return;
            };
            let claude = s.claude_session_id.clone();
            let ctx = Ctx {
                root: &root,
                transcript: &transcript,
                at,
                now,
                base: self.bg_base,
                claude_session: claude.as_deref(),
            };
            let mut changes = Vec::new();
            for x in seen {
                changes.extend(s.background.apply(x, &ctx));
            }
            let save = !changes.is_empty();
            (notices_for(&mut s.background, &root, changes, now), save)
        };
        if save {
            self.save_state();
        }
        self.bg_emit(notices);
    }

    /// At the start, before the transcript is skipped to its end: what
    /// Claude Code wrote about background tasks while the worker was away.
    pub fn bg_catch_up(&self, id: &str, end: u64) -> Vec<String> {
        let Some(offset) = self.with(id, |s| s.offset) else {
            return Vec::new();
        };
        let Some(file) = self.jsonl_path(id) else {
            return Vec::new();
        };
        if end <= offset {
            return Vec::new();
        }
        // At most the last 8 MiB: older lines than that only end items,
        // which their files end too.
        let from = offset.max(end.saturating_sub(8 * 1024 * 1024));
        let Ok(bytes) = crate::cli::mirror::read_at(&file, from, end - from) else {
            return Vec::new();
        };
        let now = now_ms();
        let mut changed = Vec::new();
        let mut w = self.world();
        let Some(s) = w.sessions.get_mut(id) else {
            return Vec::new();
        };
        let claude = s.claude_session_id.clone();
        for line in String::from_utf8_lossy(&bytes).lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry["isSidechain"] == true {
                continue;
            }
            let at = entry["timestamp"]
                .as_str()
                .and_then(timestamp_ms)
                .unwrap_or(now);
            // What happened then is dated then.
            let ctx = Ctx {
                root: id,
                transcript: id,
                at,
                now: at.min(now),
                base: self.bg_base,
                claude_session: claude.as_deref(),
            };
            for x in parse_entry(&entry) {
                for (item, _) in s.background.apply(x, &ctx) {
                    if !changed.contains(&item) {
                        changed.push(item);
                    }
                }
            }
        }
        // Their files are read to the end once, however long ago they ended.
        for item in &mut s.background.items {
            item.rt.catch_up = !item.file_done;
            item.rt.grew_ms = item.rt.grew_ms.max(now);
        }
        changed
    }

    /// Reads the files of `root`'s items once, and applies what came.
    pub async fn bg_tick(self: &Arc<Self>, root: &str) {
        let now = now_ms();
        let jobs = self.with(root, |s| {
            if s.background.busy {
                return None;
            }
            s.background.busy = true;
            let dirs = s.background.dirs.clone();
            let jobs: Vec<Job> = s
                .background
                .items
                .iter()
                .filter_map(|i| i.job(now, &dirs, &s.cwd, s.claude_session_id.as_deref()))
                .collect();
            Some(jobs)
        });
        let Some(Some(jobs)) = jobs else {
            return;
        };
        let done = if jobs.is_empty() {
            Vec::new()
        } else {
            tokio::task::spawn_blocking(move || jobs.into_iter().map(work).collect::<Vec<_>>())
                .await
                .unwrap_or_default()
        };
        let now = now_ms();
        let base = self.bg_base;
        let result = self.with(root, |s| {
            s.background.busy = false;
            let mut changes: Vec<Change> = Vec::new();
            for d in done {
                let id = d.id.clone();
                let Some(item) = s.background.item_mut(&id) else {
                    continue;
                };
                let known = item.rt.groups.len();
                // A new group too: a server in it is this command's from now on.
                if item.apply(d, now, base) || item.rt.groups.len() > known {
                    changes.push((id, "state"));
                }
            }
            for item in &mut s.background.items {
                if item.check(now, base) && !changes.iter().any(|(i, _)| i == &item.id) {
                    changes.push((item.id.clone(), "state"));
                }
            }
            let save = !changes.is_empty();
            let items = &mut s.background.items;
            for item in items.iter_mut() {
                if item.state == State::Lost && changes.iter().any(|(id, _)| id == &item.id) {
                    item.unsaid = Some(Unsaid::Lost);
                }
                if item.told {
                    item.unsaid = None;
                }
            }
            let due = |i: &&Item, how| i.unsaid == Some(how) && now >= i.stop_until_ms;
            let left = left_line(items.iter().filter(|i| due(i, Unsaid::Left)));
            let lost = lost_line(items.iter().filter(|i| due(i, Unsaid::Lost)));
            for item in items.iter_mut().filter(|i| now >= i.stop_until_ms) {
                item.unsaid = None;
            }
            let notices = notices_for(&mut s.background, root, changes, now);
            // Kept until the Chat has them.
            let lines: Vec<Due> = [left, lost]
                .into_iter()
                .flatten()
                .map(|line| s.keep_notice(&line))
                .collect();
            (notices, save, lines)
        });
        let Some((notices, save, lines)) = result else {
            return;
        };
        if save {
            self.save_state();
        }
        self.bg_emit(notices);
        for line in &lines {
            self.send_kept(root, line).await;
        }
    }

    /// The conversations whose items want a tick.
    pub fn bg_due(&self) -> Vec<String> {
        let now = now_ms();
        self.world()
            .sessions
            .values()
            .filter(|s| s.parent.is_none() && !s.background.busy && s.background.needs_tick(now))
            .map(|s| s.session_id.clone())
            .collect()
    }

    /// Calls `claude-code::background::on-changed` with each notice, for
    /// its observers.
    pub fn bg_emit(&self, notices: Vec<Value>) {
        if notices.is_empty() {
            return;
        }
        #[cfg(test)]
        if let Some(calls) = self
            .calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            for n in notices {
                calls.push((BACKGROUND_ON_CHANGED_ID.to_string(), n));
            }
            return;
        }
        if !self.iii.is_observed(BACKGROUND_ON_CHANGED_ID) {
            return;
        }
        for n in notices {
            self.call_void(BACKGROUND_ON_CHANGED_ID, n);
        }
    }

    pub fn bg_list(&self, req: BackgroundListRequest) -> Value {
        let now = now_ms();
        let items = match self.bg_root(&req.session_id) {
            Some((root, only)) => self
                .with(&root, |s| {
                    s.background.listed(req.all, only.as_deref(), now)
                })
                .unwrap_or_default(),
            None => Vec::new(),
        };
        json!({ "items": items, "now_ms": now })
    }

    pub async fn bg_read(&self, req: BackgroundReadRequest) -> Result<Value, String> {
        let (root, only) = self
            .bg_root(&req.session_id)
            .ok_or_else(|| no_item(&req.id))?;
        let planned = self
            .with(&root, |s| -> Result<(Value, Option<ShellPlan>), String> {
                let item = s
                    .background
                    .item(&req.id)
                    .filter(|i| only.as_deref().is_none_or(|t| i.transcript_session_id == t))
                    .ok_or_else(|| no_item(&req.id))?;
                let mut answer = json!({"id": item.id, "kind": item.kind.as_str(), "state": item.state.as_str()});
                let of = item.json();
                for key in ["exit_code", "stopped_by", "stop_error", "rev", "output_gen"] {
                    if let Some(value) = of.get(key) {
                        answer[key] = value.clone();
                    }
                }
                if item.kind == Kind::Monitor {
                    let after = req.after.unwrap_or(0);
                    let limit = req
                        .limit
                        .unwrap_or(EVENTS_KEPT as u64)
                        .clamp(1, EVENTS_KEPT as u64) as usize;
                    let events: Vec<&Event> = item.rt.events.iter().filter(|e| e.seq > after).collect();
                    let first = item.rt.events.front().map_or(item.event_count + 1, |e| e.seq);
                    let more = events.len() > limit;
                    let events: Vec<Value> = events.into_iter().take(limit).map(Event::json).collect();
                    let next = events
                        .last()
                        .and_then(|e| e["seq"].as_u64())
                        .unwrap_or(after.max(first.saturating_sub(1)));
                    answer["events"] = json!(events);
                    answer["next"] = json!(next);
                    answer["more"] = json!(more);
                    answer["truncated"] = json!(after < first.saturating_sub(1));
                    return Ok((answer, None));
                }
                let end = item.bytes();
                let limit = req.limit.unwrap_or(READ_DEFAULT).clamp(1, READ_MAX);
                Ok((
                    answer,
                    Some(ShellPlan {
                        path: item.output.clone(),
                        known: item.rt.file_id,
                        tail: item.kept_tail().to_vec(),
                        complete: item.complete,
                        end,
                        asked: req.after.unwrap_or_else(|| end.saturating_sub(limit)).min(end),
                        limit,
                    }),
                ))
            })
            .ok_or_else(|| no_item(&req.id))??;
        let (mut answer, plan) = planned;
        let Some(plan) = plan else {
            return Ok(answer);
        };
        let to = (plan.asked + plan.limit).min(plan.end);
        let from_file = match plan.path.clone() {
            Some(path) => {
                let (known, asked) = (plan.known, plan.asked);
                tokio::task::spawn_blocking(move || read_range(&path, known, asked, to))
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };
        let part = from_file
            .unwrap_or_else(|| from_tail(&plan.tail, plan.complete, plan.asked, plan.limit));
        answer["from"] = json!(part.from);
        answer["next"] = json!(part.next);
        answer["text"] = json!(part.text);
        answer["more"] = json!(part.next < plan.end);
        answer["truncated"] = json!(part.cut || (req.after.is_none() && part.from > 0));
        Ok(answer)
    }

    /// Ends the task's process group itself (`bgproc`): answers `stopping`
    /// at once; the item reads `stopped` (by the user) once the group is
    /// gone, and `running` again, with `stop_error`, when nothing could be
    /// stopped.
    pub async fn bg_stop(self: &Arc<Self>, req: BackgroundStopRequest) -> Result<Value, String> {
        let (root, only) = self
            .bg_root(&req.session_id)
            .ok_or_else(|| no_item(&req.id))?;
        let now = now_ms();
        let base = self.bg_base;
        enum Plan {
            Pending,
            Go(bgproc::Target, Vec<Value>),
        }
        let plan = self
            .with(&root, |s| -> Result<Plan, String> {
                let session = s.claude_session_id.clone();
                let item = s
                    .background
                    .item_mut(&req.id)
                    .filter(|i| only.as_deref().is_none_or(|t| i.transcript_session_id == t))
                    .ok_or_else(|| no_item(&req.id))?;
                match item.state {
                    State::Running => {}
                    State::Stopping if item.stop_by_user => return Ok(Plan::Pending),
                    State::Stopping => {}
                    state => {
                        return Err(format!(
                            "The background task {} already ended ({}).",
                            req.id,
                            state.as_str()
                        ));
                    }
                }
                let target = item.target(session.as_deref())?;
                item.begin_stop(now, base);
                let id = item.id.clone();
                let notices = notices_for(&mut s.background, &root, vec![(id, "state")], now);
                Ok(Plan::Go(target, notices))
            })
            .ok_or_else(|| no_item(&req.id))??;
        let (target, notices) = match plan {
            Plan::Pending => {
                return Ok(json!({"id": req.id, "state": "stopping", "via": "pending"}));
            }
            Plan::Go(target, notices) => (target, notices),
        };
        self.save_state();
        self.bg_emit(notices);
        let me = self.clone();
        let id = req.id.clone();
        tokio::spawn(async move {
            let outcome = tokio::task::spawn_blocking(move || bgproc::stop(&target))
                .await
                .unwrap_or_else(|e| Err(format!("the stop failed: {e}")));
            tracing::info!(task = %id, ?outcome, "background task stop");
            let now = now_ms();
            let notices = me.with(&root, |s| {
                let Some(item) = s.background.item_mut(&id) else {
                    return Vec::new();
                };
                let changed = match &outcome {
                    Ok(bgproc::Outcome::Ended) => item.finish(Finish::ByUser, now, base),
                    Ok(bgproc::Outcome::NotFound) if item.state == State::Stopping => {
                        item.resume(
                            "No process of this task was found to stop; it may have ended already.",
                            base,
                        );
                        true
                    }
                    Err(error) if item.state == State::Stopping => {
                        item.resume(error, base);
                        true
                    }
                    _ => false,
                };
                if changed {
                    notices_for(&mut s.background, &root, vec![(id.clone(), "state")], now)
                } else {
                    Vec::new()
                }
            });
            if let Some(notices) = notices
                && !notices.is_empty()
            {
                me.save_state();
                me.bg_emit(notices);
            }
        });
        Ok(json!({"id": req.id, "state": "stopping", "via": "signal"}))
    }

    /// A prompt's `UserPromptSubmit` hook: a prompt that carries the
    /// `<task-notification>` of a task the person stopped from the Chat
    /// gets a note for the model (`additionalContext`) that the person
    /// stopped it, so the model neither reports a failure nor starts it
    /// again. Claude Code has no stop of its own a worker can reach: the
    /// `stop` signals the task's processes, and Claude Code reports the
    /// exit (144) as a failure, then answers it in a turn.
    pub fn bg_prompt_context(&self, id: &str, prompt: &str) -> Option<Value> {
        let found = notifications(prompt);
        if found.is_empty() {
            return None;
        }
        let notes = self.with(id, |s| {
            let mut ids: Vec<&str> = Vec::new();
            let mut notes = Vec::new();
            // A task's ending, not a monitor's event (Claude Code runs the
            // hook for each queued notification): one note per task.
            for n in found.iter().filter(|n| n.status.is_some()) {
                if ids.contains(&n.task_id.as_str()) {
                    continue;
                }
                ids.push(&n.task_id);
                if let Some(item) = s.background.item(&n.task_id)
                    && item.stopped_from_chat()
                {
                    notes.push(item.stop_note());
                }
            }
            notes
        })?;
        if notes.is_empty() {
            return None;
        }
        tracing::info!(session = %id, count = notes.len(), "telling Claude Code the person stopped a background task");
        Some(json!({
            "hookSpecificOutput": {
                "hookEventName": "UserPromptSubmit",
                "additionalContext": notes.join("\n"),
            },
        }))
    }

    /// The Chat's line for a `<task-notification>` prompt whose task the
    /// person stopped from the Chat (Claude Code's says "failed with exit
    /// code 144"); None for any other.
    pub fn bg_chat_summary(&self, id: &str, text: &str) -> Option<String> {
        let first = notifications(text)
            .into_iter()
            .next()
            .filter(|n| n.status.is_some())?;
        self.with(id, |s| {
            s.background
                .item(&first.task_id)
                .filter(|i| i.stopped_from_chat())
                .map(Item::stopped_line)
        })?
    }

    /// After the boot: a `state` notice for each item whose state changed
    /// while the worker was away, once an observer is known (up to 3 s).
    pub async fn bg_announce(self: &Arc<Self>, changed: Vec<(String, String)>) {
        if changed.is_empty() {
            return;
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !self.iii.is_observed(BACKGROUND_ON_CHANGED_ID) && std::time::Instant::now() < until {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let now = now_ms();
        let mut notices = Vec::new();
        for (root, item) in changed {
            if let Some(n) = self.with(&root, |s| {
                notices_for(&mut s.background, &root, vec![(item.clone(), "state")], now)
            }) {
                notices.extend(n);
            }
        }
        self.bg_emit(notices);
    }
}

/// Tasks in a line of the Chat, and whether they are several. By the agent's description,
/// never by the command, which can hold a password.
fn named<'a>(items: impl Iterator<Item = &'a Item>) -> Option<(String, bool)> {
    let names: Vec<String> = items
        .map(|item| match &item.description {
            Some(name) => format!("“{}”", single_line(name, LABEL_CHARS)),
            None => match item.kind {
                Kind::Shell => "a command".to_string(),
                Kind::Monitor => "a monitor".to_string(),
            },
        })
        .collect();
    let (last, before) = names.split_last()?;
    Some(match before {
        [] => (last.clone(), false),
        _ => (format!("{} and {last}", before.join(", ")), true),
    })
}

/// What the Chat says of tasks that were lost: nobody else tells the person.
fn lost_line<'a>(items: impl Iterator<Item = &'a Item>) -> Option<String> {
    let (names, several) = named(items)?;
    let they = if several { "they" } else { "it" };
    Some(format!(
        "Claude Code lost track of {names} in the background. How {they} ended is not known."
    ))
}

/// And of those Claude Code did not find again after its last process ended, a crash
/// for one.
fn left_line<'a>(items: impl Iterator<Item = &'a Item>) -> Option<String> {
    let (names, _) = named(items)?;
    Some(format!(
        "Claude Code was started again. Ended with its last process: {names}."
    ))
}

/// The notices of `changes` (an item once, its first change; then an output
/// or events notice for every item that has one due).
fn notices_for(t: &mut Tracker, root: &str, changes: Vec<Change>, now: u64) -> Vec<Value> {
    let mut out = Vec::new();
    let mut done: Vec<String> = Vec::new();
    for (id, change) in changes {
        if done.contains(&id) {
            continue;
        }
        if let Some(item) = t.item_mut(&id) {
            out.push(item.notice(root, change, now));
            done.push(id);
        }
    }
    for item in &mut t.items {
        if done.contains(&item.id) {
            continue;
        }
        if let Some(change) = item.notice_due(now) {
            out.push(item.notice(root, change, now));
        }
    }
    out
}

#[cfg(test)]
mod tests;
