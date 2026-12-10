//! Claude Code's background work, tracked (D6): the shells a Bash call left
//! running in the background and the watches of its Monitor tool. Claude
//! Code spawns and owns them, and ACP v1 gives a client no list of them and
//! no stop. The worker reads what does arrive:
//!
//! - each call's `_meta.claudeCode`: the tool's name, and the PostToolUse
//!   hook's `toolResponse`, which carries the task id (`backgroundTaskId` of
//!   a Bash call, `taskId` of a Monitor, `task_id` of a TaskStop). It comes
//!   just before the call's result;
//! - the result's text, as a fallback, which also names the task's `.output`
//!   file;
//! - that file, which Claude Code writes the task's output to on this host
//!   and ends with a blank line and `[exited with code N]` (`unknown` when
//!   there is no code) or `[killed]`. A monitor's stdout lines are its events.
//!
//! One `Background` per conversation keeps the items of every agent process
//! the conversation ran. The process a turn starts attaches to it; the
//! process going away ends the items it still ran as `lost`. A task with
//! no `.output` ending 30 s after its deadline is `lost` too. Stop asks the
//! agent to call TaskStop (D7), with `_session/steering`: injected into the
//! running turn, or a short turn of its own when none runs.
//!
//! Each change calls `acp-client::background::on-changed`; the items, without
//! their output, are kept in state scope `acp-client::background` (the last 50
//! per conversation), so a chip reads its outcome after a restart.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, timeout};

use crate::host::{Host, state_get, state_list, state_set};
use crate::manager::Manager;
use crate::permission::single_line;
use crate::rpc::RpcClient;
use crate::subagents::child_session_id;

pub const SCOPE: &str = "acp-client::background";
pub const LIST_FN: &str = "acp-client::background::list";
pub const READ_FN: &str = "acp-client::background::read";
pub const STOP_FN: &str = "acp-client::background::stop";
pub const ON_CHANGED_FN: &str = "acp-client::background::on-changed";
/// The adapter's request that adds a message to the running turn, or starts
/// a turn when none runs (`claude-agent-acp`'s `v1/steering.js`).
pub const STEER_METHOD: &str = "_session/steering";

/// How often a running item's `.output` is read.
const POLL: Duration = Duration::from_millis(500);
/// At most one output or events notice per item this often.
const NOTICE_EVERY: Duration = Duration::from_millis(250);
/// An ended item stays in `list` this long.
pub const ENDED_LISTED_MS: u64 = 60_000;
/// Claude Code stops a background shell after its `timeout`, 30 min when unset, 2 h at most.
const SHELL_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const MONITOR_TIMEOUT: Duration = Duration::from_secs(300);
/// A running item with no ending this long after its deadline, and no output since, is lost.
const LOST_GRACE: Duration = Duration::from_secs(30);
/// A stop that ended nothing in this long gives the item back as running.
const STOP_WAIT: Duration = Duration::from_secs(120);
/// A stop waits this long for the agent's open tool calls to end: a steer
/// that comes while one runs moves that call to the background.
const CALL_WAIT: Duration = Duration::from_secs(60);
/// A call with no final status this long is taken as one the agent dropped
/// (a foreground command runs 10 min at most).
const CALL_OPEN_MAX: Duration = Duration::from_secs(11 * 60);
const STEER_TIMEOUT: Duration = Duration::from_secs(30);
/// An item that ended by a TaskStop's result is still read this long, for its `[killed]`.
const DRAIN: Duration = Duration::from_secs(5);
/// A path from the formula that is missing this long is looked for.
const FIND_AFTER: Duration = Duration::from_secs(2);
/// Kept in memory per shell, for `read` once its file is gone.
const KEEP_BYTES: usize = 256 * 1024;
const READ_DEFAULT: u64 = 64 * 1024;
const READ_MAX: u64 = 256 * 1024;
/// At most this much is read from a file in one poll; an older backlog is skipped.
const BACKLOG: u64 = 1024 * 1024;
const EVENTS_KEPT: usize = 500;
const EVENT_CHARS: usize = 500;
const EVENTS_PER_NOTICE: usize = 20;
const STORED_ITEMS: usize = 50;
/// Ended items kept in memory per conversation.
const KEPT_ITEMS: usize = 200;
const LINE_CHARS: usize = 200;
const LABEL_CHARS: usize = 120;
/// Tool calls remembered per conversation, for their input.
const CALLS_KEPT: usize = 256;

const OUTPUT_AT: &str = "Output is being written to: ";
const STOPPED_AT: &str = "Successfully stopped task: ";
const STDERR_PREFIX: &str = "[stderr] ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Shell,
    Monitor,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Shell => "shell",
            Kind::Monitor => "monitor",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    /// Asked to stop; it is still running.
    Stopping,
    Exited,
    Stopped,
    /// The worker can no longer follow it: its agent process went away, or
    /// it never ended in its file.
    Lost,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Stopping => "stopping",
            State::Exited => "exited",
            State::Stopped => "stopped",
            State::Lost => "lost",
        }
    }

    fn is_live(self) -> bool {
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

/// Whether `rest`, a line not ended yet, may still become an ending.
fn may_end(rest: &[u8]) -> bool {
    const KILLED: &[u8] = b"[killed]";
    const EXITED: &[u8] = b"[exited with code ";
    if KILLED.starts_with(rest) {
        return true;
    }
    if rest.len() <= EXITED.len() {
        return EXITED.starts_with(rest);
    }
    let Some(code) = rest.strip_prefix(EXITED) else {
        return false;
    };
    let code = code.strip_suffix(b"]").unwrap_or(code);
    b"unknown".starts_with(code) || code.iter().all(|b| b.is_ascii_digit() || *b == b'-')
}

/// The task id and `.output` path of Claude Code's notice that a Bash call
/// runs in the background: `Command running in background with ID: <id>.
/// Output is being written to: <path>. …`, or one of the notices of a command
/// moved there later (`… (ID: <id>) …`). The text may sit in a code fence.
pub fn shell_notice(text: &str) -> Option<(String, Option<PathBuf>)> {
    let body = text.trim_start();
    let body = match body.strip_prefix("```") {
        Some(fenced) => fenced.split_once('\n').map_or("", |(_, rest)| rest),
        None => body,
    };
    if !body.starts_with("Command ") || !body.contains("background") {
        return None;
    }
    let id = ["with ID: ", "(ID: "].iter().find_map(|marker| {
        let at = body.find(marker)? + marker.len();
        let id: String = body[at..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        (!id.is_empty()).then_some(id)
    })?;
    let path = body.find(OUTPUT_AT).and_then(|at| {
        let rest = &body[at + OUTPUT_AT.len()..];
        let end = rest.find(".output")? + ".output".len();
        let path = &rest[..end];
        let absolute = Path::new(path).is_absolute() || path.starts_with('/');
        (absolute && !path.contains('\n')).then(|| PathBuf::from(path))
    });
    Some((id, path))
}

/// The task id of `Monitor started (task <id>, …`.
pub fn monitor_notice(text: &str) -> Option<String> {
    let rest = text.trim_start().strip_prefix("Monitor started (task ")?;
    let id: String = rest
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    (!id.is_empty()).then_some(id)
}

/// The task id of a TaskStop result: `Successfully stopped task: <id> (…)`,
/// as text or inside the JSON of its `toolResponse`.
pub fn stopped_notice(text: &str) -> Option<String> {
    let at = text.find(STOPPED_AT)? + STOPPED_AT.len();
    let id: String = text[at..]
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect();
    (!id.is_empty()).then_some(id)
}

/// Claude Code's folder name for a working folder: every character that is
/// not an ASCII letter or digit becomes `-`.
pub fn project_dir_name(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Where Claude Code keeps its temporary files for this user: the agent's
/// `CLAUDE_CODE_TMPDIR`, else its `TMPDIR`, else `/tmp`, then `claude-<uid>`.
/// `None` off unix, where only the result's notice names the folder.
pub fn claude_tmp_dir(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        let base = ["CLAUDE_CODE_TMPDIR", "TMPDIR"]
            .iter()
            .find_map(|name| env(name).filter(|v| !v.is_empty()))
            .unwrap_or_else(|| "/tmp".into());
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        Some(Path::new(&base).join(format!("claude-{uid}")))
    }
    #[cfg(not(unix))]
    {
        let _ = env;
        None
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn millis(d: Duration) -> u64 {
    d.as_millis() as u64
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub at_ms: u64,
    pub line: String,
    pub stderr: bool,
}

impl Event {
    fn json(&self) -> Value {
        let mut v = json!({"seq": self.seq, "at_ms": self.at_ms, "line": self.line});
        if self.stderr {
            v["stderr"] = json!(true);
        }
        v
    }
}

struct Item {
    id: String,
    kind: Kind,
    n: u32,
    tool_call_id: String,
    subagent_session_id: Option<String>,
    command: Option<String>,
    ws_url: Option<String>,
    description: Option<String>,
    state: State,
    /// Only for `exited`; `None` when Claude Code wrote `unknown`.
    exit_code: Option<i64>,
    started_at_ms: u64,
    ended_at_ms: Option<u64>,
    deadline_ms: Option<u64>,
    stop_requested_at_ms: Option<u64>,
    last_line: Option<String>,
    event_count: u64,
    /// The agent process that runs it.
    generation: u64,
    path: Option<PathBuf>,
    /// The path came from the formula, not from the agent.
    guessed: bool,
    /// How far the file was read.
    offset: u64,
    /// Where the output read so far ends, as a file offset: what `read` serves.
    complete: u64,
    /// The line not ended yet.
    line: Vec<u8>,
    /// A blank line not taken as output yet: it may be the ending's.
    blank: bool,
    tail: String,
    events: VecDeque<Event>,
    next_seq: u64,
    /// Events not in a notice yet.
    unsent: Vec<Event>,
    dirty: bool,
    last_notice: Option<Instant>,
    started: Instant,
    deadline: Option<Instant>,
    ended: Option<Instant>,
    stop_asked: Option<Instant>,
    /// The worker asked for the stop; the agent's own TaskStop failing does
    /// not give it back.
    stop_by_worker: bool,
    /// The file's ending was read, or nothing more will be.
    file_done: bool,
    /// When the file last grew.
    grew: Instant,
}

impl Item {
    /// The item as `list` answers it and the store keeps it.
    fn json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "kind": self.kind.as_str(),
            "n": self.n,
            "tool_call_id": self.tool_call_id,
            "state": self.state.as_str(),
            "started_at_ms": self.started_at_ms,
            "bytes": self.bytes(),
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
        if self.kind == Kind::Monitor {
            put("event_count", Some(self.event_count.into()));
        }
        if self.state == State::Exited {
            o.insert(
                "exit_code".into(),
                self.exit_code.map_or(Value::Null, Value::from),
            );
        }
        v
    }

    /// The output `read` may serve: up to the line not ended yet, unless it
    /// may still be the ending, or follows a blank line held back.
    fn bytes(&self) -> u64 {
        if self.blank || may_end(&self.line) {
            self.complete
        } else {
            self.complete + self.line.len() as u64
        }
    }

    fn label(&self) -> String {
        let text = self
            .description
            .as_deref()
            .or(self.command.as_deref())
            .or(self.ws_url.as_deref())
            .unwrap_or(self.kind.as_str());
        single_line(text, LABEL_CHARS)
    }

    fn needs_reading(&self, now: Instant) -> bool {
        if self.dirty || self.state.is_live() {
            return true;
        }
        self.path.is_some() && !self.file_done && self.ended.is_some_and(|at| now < at + DRAIN)
    }

    /// Takes `data`, read from the file at `self.offset`; `eof` when it
    /// reached the file's end. Returns the ending when it was read.
    fn take(&mut self, data: &[u8], eof: bool) -> Option<Ending> {
        self.offset += data.len() as u64;
        let mut rest = data;
        while let Some(at) = rest.iter().position(|&b| b == b'\n') {
            let mut line = std::mem::take(&mut self.line);
            line.extend_from_slice(&rest[..at]);
            rest = &rest[at + 1..];
            if eof
                && rest.is_empty()
                && let Some(end) = ending(&line)
            {
                // The blank line before it is the ending's own.
                self.blank = false;
                self.file_done = true;
                return Some(end);
            }
            if std::mem::take(&mut self.blank) {
                self.commit(b"");
            }
            if line.is_empty() {
                self.blank = true;
            } else {
                self.commit(&line);
            }
        }
        self.line.extend_from_slice(rest);
        if self.kind == Kind::Shell && !self.blank && !may_end(&self.line) && !self.line.is_empty()
        {
            let text = String::from_utf8_lossy(&self.line).into_owned();
            self.set_last_line(text.trim_end_matches('\u{FFFD}'));
        }
        None
    }

    /// One line of output, without its newline.
    fn commit(&mut self, line: &[u8]) {
        self.complete += line.len() as u64 + 1;
        self.dirty = true;
        let text = String::from_utf8_lossy(line);
        match self.kind {
            Kind::Shell => {
                self.tail.push_str(&text);
                self.tail.push('\n');
                if self.tail.len() > KEEP_BYTES {
                    let mut cut = self.tail.len() - KEEP_BYTES;
                    while !self.tail.is_char_boundary(cut) {
                        cut += 1;
                    }
                    self.tail.drain(..cut);
                }
                if !text.trim().is_empty() {
                    self.set_last_line(&text);
                }
            }
            Kind::Monitor => {
                if text.trim().is_empty() {
                    return;
                }
                let (line, stderr) = match text.strip_prefix(STDERR_PREFIX) {
                    Some(line) => (line, true),
                    None => (text.as_ref(), false),
                };
                let line: String = line.chars().take(EVENT_CHARS).collect();
                self.set_last_line(&line);
                self.next_seq += 1;
                self.event_count += 1;
                let event = Event {
                    seq: self.next_seq,
                    at_ms: now_ms(),
                    line,
                    stderr,
                };
                if self.events.len() == EVENTS_KEPT {
                    self.events.pop_front();
                }
                self.events.push_back(event.clone());
                if self.unsent.len() == EVENTS_KEPT {
                    self.unsent.remove(0);
                }
                self.unsent.push(event);
            }
        }
    }

    /// The last segment of a progress line that redraws itself with `\r`.
    fn set_last_line(&mut self, text: &str) {
        let text = text
            .rsplit('\r')
            .find(|s| !s.trim().is_empty())
            .unwrap_or(text);
        self.last_line = Some(single_line(text, LINE_CHARS));
    }

    fn end(&mut self, state: State, exit_code: Option<i64>) {
        self.state = state;
        self.exit_code = exit_code;
        self.ended = Some(Instant::now());
        self.ended_at_ms = Some(now_ms());
        self.stop_asked = None;
    }

    /// The notice of a change: the item, and for a monitor its new events.
    fn notice(&mut self, session_id: &str, change: &str) -> Value {
        let mut v = self.json();
        v["session_id"] = json!(session_id);
        v["change"] = json!(change);
        if self.kind == Kind::Monitor && !self.unsent.is_empty() {
            let from = self.unsent.len().saturating_sub(EVENTS_PER_NOTICE);
            let events: Vec<Value> = self.unsent[from..].iter().map(Event::json).collect();
            v["events"] = json!(events);
            v["next"] = json!(self.next_seq);
            self.unsent.clear();
        }
        self.dirty = false;
        self.last_notice = Some(Instant::now());
        v
    }
}

/// A tool call of the agent's, as far as it was seen.
#[derive(Default)]
struct Seen {
    tool: Option<String>,
    input: Value,
    /// The ACP session of a sub-agent; `None` for the conversation's own.
    child: Option<String>,
}

/// The agent process the items follow.
struct Process {
    rpc: RpcClient,
    acp_session_id: String,
    generation: u64,
    /// The folder of the last `.output` path the agent named.
    tasks_dir: Option<PathBuf>,
    /// `<tmp>/claude-<uid>`, for the formula and the search.
    claude_dir: Option<PathBuf>,
    /// `<claude dir>/<cwd>/<session>/tasks`.
    formula: Option<PathBuf>,
}

#[derive(Default)]
struct Inner {
    items: Vec<Item>,
    /// Items the store holds that this worker has not seen.
    stored: Vec<Value>,
    loaded: bool,
    next_n: [u32; 2],
    process: Option<Process>,
    generation: u64,
    calls: HashMap<String, Seen>,
    order: VecDeque<String>,
    /// The conversation's own tool calls with no final status yet, and when
    /// they began.
    open: HashMap<String, Instant>,
    polling: bool,
}

enum Out {
    Notice(Value),
    Persist(Value),
}

/// One conversation's background items.
pub(crate) struct Background {
    host: Arc<dyn Host>,
    session_id: String,
    inner: Mutex<Inner>,
    /// Bumped when an item is added or ends: the idle stop's hold changes.
    changes: watch::Sender<u64>,
    outbox: OnceLock<mpsc::UnboundedSender<Out>>,
}

/// A process attached to its conversation's `Background`; dropped, it ends
/// the items it ran.
pub(crate) struct Attached {
    background: Arc<Background>,
    generation: u64,
}

impl Attached {
    pub(crate) fn update(&self, update: &Value, session: Option<&str>) {
        self.background.update(update, session);
    }

    /// Until when the running items hold off the idle stop.
    pub(crate) fn hold_until(&self) -> Option<Instant> {
        self.background.hold_until()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.background.changes.subscribe()
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        self.background.detach(self.generation);
    }
}

impl Background {
    pub(crate) fn new(host: Arc<dyn Host>, session_id: &str) -> Arc<Background> {
        Arc::new(Background {
            host,
            session_id: session_id.to_string(),
            inner: Mutex::default(),
            changes: watch::Sender::new(0),
            outbox: OnceLock::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    /// Notices and store writes go out in order, from one task.
    fn send(&self, out: Vec<Out>) {
        if out.is_empty() {
            return;
        }
        let tx = self.outbox.get_or_init(|| {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let host = self.host.clone();
            let session_id = self.session_id.clone();
            tokio::spawn(async move {
                while let Some(out) = rx.recv().await {
                    match out {
                        Out::Notice(payload) => host.emit(ON_CHANGED_FN, payload).await,
                        Out::Persist(value) => {
                            if let Err(error) =
                                state_set(host.as_ref(), SCOPE, &session_id, value).await
                            {
                                tracing::warn!(%session_id, %error, "could not keep the background items");
                            }
                        }
                    }
                }
            });
            tx
        });
        for out in out {
            let _ = tx.send(out);
        }
    }

    /// The store's value: the newest items, without their output.
    fn snapshot(&self, inner: &Inner) -> Out {
        let mut items: Vec<Value> = inner.stored.clone();
        items.extend(inner.items.iter().map(Item::json));
        items.sort_by_key(|v| v["started_at_ms"].as_u64().unwrap_or(0));
        let from = items.len().saturating_sub(STORED_ITEMS);
        Out::Persist(json!({"session_id": self.session_id, "items": items[from..]}))
    }

    /// Reads the store once: items an earlier worker kept, and the numbers
    /// to go on from. What they ran has no process any more.
    async fn load(&self) {
        if self.lock().loaded {
            return;
        }
        let stored = match state_get(self.host.as_ref(), SCOPE, &self.session_id).await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(session_id = %self.session_id, %error, "could not read the background items");
                None
            }
        };
        let mut items = stored_items(stored);
        lose_stored(&mut items, now_ms());
        let mut inner = self.lock();
        if inner.loaded {
            return;
        }
        inner.loaded = true;
        for item in &items {
            let kind = match item["kind"].as_str() {
                Some("monitor") => Kind::Monitor,
                _ => Kind::Shell,
            };
            let n = item["n"].as_u64().unwrap_or(0) as u32;
            let next = &mut inner.next_n[kind.index()];
            *next = (*next).max(n);
        }
        let known: HashSet<String> = inner.items.iter().map(|i| i.id.clone()).collect();
        items.retain(|v| v["id"].as_str().is_some_and(|id| !known.contains(id)));
        inner.stored = items;
    }

    /// A new agent process of this conversation: its items follow it until
    /// the returned guard is dropped.
    pub(crate) async fn attach(
        self: &Arc<Self>,
        rpc: RpcClient,
        acp_session_id: &str,
        cwd: &str,
        claude_dir: Option<PathBuf>,
    ) -> Attached {
        self.load().await;
        let mut inner = self.lock();
        inner.generation += 1;
        let generation = inner.generation;
        let formula = claude_dir.as_ref().map(|dir| {
            dir.join(project_dir_name(cwd))
                .join(acp_session_id)
                .join("tasks")
        });
        inner.process = Some(Process {
            rpc,
            acp_session_id: acp_session_id.to_string(),
            generation,
            tasks_dir: None,
            claude_dir,
            formula,
        });
        inner.calls.clear();
        inner.order.clear();
        inner.open.clear();
        Attached {
            background: self.clone(),
            generation,
        }
    }

    /// The process `generation` is gone: a last read of what it ran, then
    /// what still runs is lost.
    fn detach(&self, generation: u64) {
        let mut out = Vec::new();
        let mut inner = self.lock();
        if inner
            .process
            .as_ref()
            .is_some_and(|p| p.generation == generation)
        {
            inner.process = None;
            inner.open.clear();
        }
        let mut changed = false;
        for item in inner
            .items
            .iter_mut()
            .filter(|i| i.generation == generation)
        {
            if !item.state.is_live() {
                continue;
            }
            if let Some(change) = read_item(item, Instant::now()) {
                out.push(Out::Notice(item.notice(&self.session_id, change)));
            }
            if item.state.is_live() {
                item.end(State::Lost, None);
                item.file_done = true;
                out.push(Out::Notice(item.notice(&self.session_id, "state")));
            }
            changed = true;
        }
        if changed {
            out.push(self.snapshot(&inner));
        }
        drop(inner);
        if changed {
            self.bump();
        }
        self.send(out);
    }

    /// One `session/update` of the agent's, on the conversation's session
    /// or, for a sub-agent's, on `session`.
    pub(crate) fn update(self: &Arc<Self>, update: &Value, session: Option<&str>) {
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        if !matches!(kind, Some("tool_call" | "tool_call_update")) {
            return;
        }
        let Some(call_id) = update.get("toolCallId").and_then(Value::as_str) else {
            return;
        };
        let meta = update.pointer("/_meta/claudeCode");
        let tool = meta.and_then(|m| m.get("toolName")).and_then(Value::as_str);
        let response = meta
            .and_then(|m| m.get("toolResponse"))
            .filter(|r| r.is_object());
        let status = update.get("status").and_then(Value::as_str);
        let done = matches!(status, Some("completed" | "failed"));
        let mut out = Vec::new();
        let mut inner = self.lock();
        let Some(process) = &inner.process else {
            return;
        };
        let child = session
            .filter(|s| *s != process.acp_session_id)
            .map(str::to_string);
        if child.is_none() {
            if done {
                inner.open.remove(call_id);
            } else if kind == Some("tool_call") {
                inner.open.insert(call_id.to_string(), Instant::now());
            }
        }
        let execute = update.get("kind").and_then(Value::as_str) == Some("execute");
        let tracked = tool.map_or(execute, |t| tracked_tool(t).is_some());
        if !inner.calls.contains_key(call_id) {
            if !tracked {
                return;
            }
            if inner.order.len() == CALLS_KEPT
                && let Some(old) = inner.order.pop_front()
            {
                inner.calls.remove(&old);
            }
            inner.order.push_back(call_id.to_string());
        }
        let seen = inner.calls.entry(call_id.to_string()).or_default();
        if let Some(tool) = tool {
            seen.tool = Some(tool.to_string());
        }
        if let Some(input) = update
            .get("rawInput")
            .filter(|i| i.as_object().is_some_and(|o| !o.is_empty()))
        {
            seen.input = input.clone();
        }
        seen.child = child;
        let tool = seen.tool.as_deref().map_or(Some(Tool::Shell), tracked_tool);
        let input = seen.input.clone();
        let child = seen.child.clone();
        let text = done.then(|| result_text(update));
        let call = Call {
            id: call_id,
            input: &input,
            child: child.as_deref(),
        };
        let changed = match tool {
            Some(Tool::Shell) => {
                let task = response
                    .and_then(|r| r.get("backgroundTaskId"))
                    .and_then(Value::as_str)
                    .map(|id| (id.to_string(), None));
                let notice = (status == Some("completed"))
                    .then(|| text.as_deref().and_then(shell_notice))
                    .flatten();
                let mut changed = false;
                for (task, path) in task.into_iter().chain(notice) {
                    changed |= self.add(
                        &mut inner,
                        &mut out,
                        Kind::Shell,
                        &task,
                        path,
                        &call,
                        response,
                    );
                }
                changed
            }
            Some(Tool::Monitor) => {
                let task = response
                    .and_then(|r| r.get("taskId"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let notice = (status == Some("completed"))
                    .then(|| text.as_deref().and_then(monitor_notice))
                    .flatten();
                let mut changed = false;
                for task in task.into_iter().chain(notice) {
                    changed |= self.add(
                        &mut inner,
                        &mut out,
                        Kind::Monitor,
                        &task,
                        None,
                        &call,
                        response,
                    );
                }
                changed
            }
            Some(Tool::Stop) => {
                let target = input
                    .get("task_id")
                    .or_else(|| input.get("shell_id"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let stopped = response
                    .and_then(|r| r.get("task_id"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        (status == Some("completed"))
                            .then(|| text.as_deref().and_then(stopped_notice))
                            .flatten()
                    });
                if let Some(task) = stopped {
                    self.stopped(&mut inner, &mut out, &task)
                } else if status == Some("failed") {
                    target.is_some_and(|t| self.stop_failed(&mut inner, &mut out, &t))
                } else if !done && let Some(task) = target {
                    self.stopping(&mut inner, &mut out, &task, false);
                    false
                } else {
                    false
                }
            }
            None => false,
        };
        if changed {
            out.push(self.snapshot(&inner));
            if !inner.polling && inner.items.iter().any(|i| i.state.is_live()) {
                inner.polling = true;
                let weak = Arc::downgrade(self);
                tokio::spawn(async move {
                    loop {
                        sleep(POLL).await;
                        let Some(background) = weak.upgrade() else {
                            return;
                        };
                        if !background.poll() {
                            return;
                        }
                    }
                });
            }
        }
        drop(inner);
        if changed {
            self.bump();
        }
        self.send(out);
    }

    /// A new item, or a better path for a known one. True when an item was added.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &self,
        inner: &mut Inner,
        out: &mut Vec<Out>,
        kind: Kind,
        task: &str,
        path: Option<PathBuf>,
        call: &Call,
        response: Option<&Value>,
    ) -> bool {
        let Some(process) = inner.process.as_mut() else {
            return false;
        };
        if let Some(path) = &path {
            process.tasks_dir = path.parent().map(Path::to_path_buf);
        }
        let generation = process.generation;
        let guess = process
            .tasks_dir
            .clone()
            .or_else(|| process.formula.clone())
            .map(|dir| dir.join(format!("{task}.output")));
        if let Some(item) = inner.items.iter_mut().find(|i| i.id == task) {
            let Some(path) = path else { return false };
            if item.path.as_ref() != Some(&path) {
                if item.path.is_some() && !item.guessed {
                    return false;
                }
                // Read again from the start, at the path the agent named.
                item.path = Some(path);
                item.offset = 0;
                item.complete = 0;
                item.line.clear();
                item.blank = false;
            }
            item.guessed = false;
            return false;
        }
        let input = call.input;
        let text = |key: &str| {
            input
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
        };
        let ms = |v: Option<&Value>| v.and_then(Value::as_u64).map(Duration::from_millis);
        let deadline = match kind {
            // A background shell is stopped after its `timeout`. A command
            // moved there later had a foreground `timeout`, which it outlived.
            Kind::Shell => {
                let timeout = ms(input.get("timeout"));
                let timeout = match input.get("run_in_background").and_then(Value::as_bool) {
                    Some(true) => timeout.unwrap_or(SHELL_TIMEOUT),
                    _ => timeout.unwrap_or_default().max(SHELL_TIMEOUT),
                };
                Some(timeout.min(MAX_TIMEOUT))
            }
            Kind::Monitor => {
                let persistent = response
                    .and_then(|r| r.get("persistent"))
                    .or_else(|| input.get("persistent"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let timeout = ms(response.and_then(|r| r.get("timeoutMs")))
                    .or_else(|| ms(input.get("timeout_ms")))
                    .unwrap_or(MONITOR_TIMEOUT);
                (!persistent).then_some(timeout.min(MAX_TIMEOUT))
            }
        };
        let n = {
            let next = &mut inner.next_n[kind.index()];
            *next += 1;
            *next
        };
        let now = Instant::now();
        let started_at_ms = now_ms();
        let guessed = path.is_none();
        let mut item = Item {
            id: task.to_string(),
            kind,
            n,
            tool_call_id: call.id.to_string(),
            subagent_session_id: call
                .child
                .map(|child| child_session_id(&self.session_id, child)),
            command: text("command"),
            ws_url: input
                .pointer("/ws/url")
                .and_then(Value::as_str)
                .map(str::to_string),
            description: text("description"),
            state: State::Running,
            exit_code: None,
            started_at_ms,
            ended_at_ms: None,
            deadline_ms: deadline.map(|d| started_at_ms + millis(d)),
            stop_requested_at_ms: None,
            last_line: None,
            event_count: 0,
            generation,
            path: path.or(guess),
            guessed,
            offset: 0,
            complete: 0,
            line: Vec::new(),
            blank: false,
            tail: String::new(),
            events: VecDeque::new(),
            next_seq: 0,
            unsent: Vec::new(),
            dirty: false,
            last_notice: None,
            started: now,
            deadline: deadline.map(|d| now + d),
            ended: None,
            stop_asked: None,
            stop_by_worker: false,
            file_done: false,
            grew: now,
        };
        out.push(Out::Notice(item.notice(&self.session_id, "added")));
        inner.items.push(item);
        // Ended items beyond the cap leave memory; the store keeps the newest.
        while inner.items.len() > KEPT_ITEMS {
            let Some(at) = inner.items.iter().position(|i| !i.state.is_live()) else {
                break;
            };
            inner.items.remove(at);
        }
        true
    }

    fn stopping(&self, inner: &mut Inner, out: &mut Vec<Out>, task: &str, by_worker: bool) {
        let Some(item) = inner.items.iter_mut().find(|i| i.id == task) else {
            return;
        };
        if !item.state.is_live() {
            return;
        }
        item.stop_by_worker |= by_worker;
        item.stop_asked = Some(Instant::now());
        if item.state == State::Stopping {
            return;
        }
        item.state = State::Stopping;
        item.stop_requested_at_ms = Some(now_ms());
        out.push(Out::Notice(item.notice(&self.session_id, "state")));
    }

    /// TaskStop said it stopped `task`; the file's `[killed]` may follow.
    fn stopped(&self, inner: &mut Inner, out: &mut Vec<Out>, task: &str) -> bool {
        let Some(item) = inner.items.iter_mut().find(|i| i.id == task) else {
            return false;
        };
        if !item.state.is_live() {
            return false;
        }
        item.end(State::Stopped, None);
        out.push(Out::Notice(item.notice(&self.session_id, "state")));
        true
    }

    /// The agent's own TaskStop failed: its stop no longer stands.
    fn stop_failed(&self, inner: &mut Inner, out: &mut Vec<Out>, task: &str) -> bool {
        let Some(item) = inner.items.iter_mut().find(|i| i.id == task) else {
            return false;
        };
        if item.state != State::Stopping || item.stop_by_worker {
            return false;
        }
        item.state = State::Running;
        item.stop_asked = None;
        item.stop_requested_at_ms = None;
        out.push(Out::Notice(item.notice(&self.session_id, "state")));
        false
    }

    /// Reads what the running items' files added; false once nothing needs
    /// reading, which ends the poller.
    fn poll(&self) -> bool {
        let now = Instant::now();
        let mut out = Vec::new();
        let mut inner = self.lock();
        let search = inner
            .process
            .as_ref()
            .and_then(|p| Some((p.claude_dir.clone()?, p.acp_session_id.clone())));
        let mut ended = false;
        for item in inner.items.iter_mut().filter(|i| i.needs_reading(now)) {
            let was_live = item.state.is_live();
            if item.guessed
                && now >= item.started + FIND_AFTER
                && item.path.as_ref().is_some_and(|p| !p.exists())
                && let Some((dir, session)) = &search
                && let Some(found) = find_output(dir, session, &item.id)
            {
                item.path = Some(found);
                item.guessed = false;
            }
            if let Some(change) = read_item(item, now) {
                out.push(Out::Notice(item.notice(&self.session_id, change)));
            }
            if item.state == State::Stopping
                && item.stop_asked.is_some_and(|at| now >= at + STOP_WAIT)
            {
                item.state = State::Running;
                item.stop_asked = None;
                item.stop_requested_at_ms = None;
                item.stop_by_worker = false;
                out.push(Out::Notice(item.notice(&self.session_id, "state")));
            }
            if item.state.is_live()
                && item
                    .deadline
                    .is_some_and(|d| now >= d + LOST_GRACE && item.grew < d)
            {
                item.end(State::Lost, None);
                item.file_done = true;
                out.push(Out::Notice(item.notice(&self.session_id, "state")));
            }
            ended |= was_live && !item.state.is_live();
        }
        let more = inner.items.iter().any(|i| i.needs_reading(now));
        if !more {
            inner.polling = false;
        }
        if ended {
            out.push(self.snapshot(&inner));
        }
        drop(inner);
        if ended {
            self.bump();
        }
        self.send(out);
        more
    }

    /// Until when the running items hold off the idle stop: the latest
    /// deadline, and its grace, of what runs.
    pub(crate) fn hold_until(&self) -> Option<Instant> {
        self.lock()
            .items
            .iter()
            .filter(|i| i.state.is_live())
            .map(|i| i.deadline.unwrap_or(i.started + MAX_TIMEOUT) + LOST_GRACE)
            .max()
    }

    /// The items of `list`: what runs and what ended in the last minute, or
    /// with `all` every item known, the store's too.
    pub(crate) async fn list(&self, all: bool) -> Vec<Value> {
        if all {
            self.load().await;
        }
        let inner = self.lock();
        let mut items: Vec<Value> = inner.items.iter().map(Item::json).collect();
        if all {
            items.extend(inner.stored.iter().cloned());
        }
        drop(inner);
        listed(items, all, now_ms())
    }

    /// Part of an item's output: bytes of a shell, events of a monitor.
    pub(crate) fn read(
        &self,
        id: &str,
        after: Option<u64>,
        limit: Option<u64>,
    ) -> Result<Value, String> {
        let inner = self.lock();
        let Some(item) = inner.items.iter().find(|i| i.id == id) else {
            return Err(no_item(id, inner.stored.iter().any(|v| v["id"] == id)));
        };
        let mut answer =
            json!({"id": item.id, "kind": item.kind.as_str(), "state": item.state.as_str()});
        if item.state == State::Exited {
            answer["exit_code"] = item.exit_code.map_or(Value::Null, Value::from);
        }
        if item.kind == Kind::Monitor {
            let after = after.unwrap_or(0);
            let limit = limit
                .unwrap_or(EVENTS_KEPT as u64)
                .clamp(1, EVENTS_KEPT as u64) as usize;
            let events: Vec<&Event> = item.events.iter().filter(|e| e.seq > after).collect();
            let first = item.events.front().map_or(item.next_seq + 1, |e| e.seq);
            let more = events.len() > limit;
            let events: Vec<Value> = events.into_iter().take(limit).map(Event::json).collect();
            let next = events
                .last()
                .and_then(|e| e["seq"].as_u64())
                .unwrap_or(after.max(first.saturating_sub(1)));
            answer["events"] = json!(events);
            answer["next"] = json!(next);
            answer["more"] = json!(more);
            answer["truncated"] = json!(first > after + 1);
            return Ok(answer);
        }
        let end = item.bytes();
        let limit = limit.unwrap_or(READ_DEFAULT).clamp(1, READ_MAX);
        let asked = after.unwrap_or_else(|| end.saturating_sub(limit)).min(end);
        let path = item
            .path
            .clone()
            .filter(|_| !item.guessed || item.offset > 0);
        let tail = (item.tail.clone(), item.complete);
        drop(inner);
        let (from, text) = match path.and_then(|p| read_range(&p, asked, (asked + limit).min(end)))
        {
            Some(read) => read,
            None => from_tail(&tail.0, tail.1, asked, limit),
        };
        let next = from + text.len() as u64;
        answer["from"] = json!(from);
        answer["next"] = json!(next);
        answer["text"] = json!(text);
        answer["more"] = json!(next < end);
        answer["truncated"] = json!(from > asked || (after.is_none() && from > 0));
        Ok(answer)
    }

    /// Asks the agent to stop `id` with TaskStop (D7). The item reads
    /// `stopping` until its file ends or TaskStop's result says so, and goes
    /// back to `running` when neither came in 2 min.
    pub(crate) async fn stop(self: &Arc<Self>, id: &str) -> Result<Value, String> {
        let mut out = Vec::new();
        let (rpc, acp_session_id, generation, text) = {
            let mut inner = self.lock();
            let process = inner
                .process
                .as_ref()
                .map(|p| (p.rpc.clone(), p.acp_session_id.clone(), p.generation));
            let stored = inner.stored.iter().any(|v| v["id"] == id);
            let Some(item) = inner.items.iter().find(|i| i.id == id) else {
                return Err(no_item(id, stored));
            };
            match item.state {
                State::Running => {}
                State::Stopping => {
                    return Ok(json!({"id": id, "state": "stopping", "via": "pending"}));
                }
                state => {
                    return Err(format!(
                        "The background task {id} already ended ({}).",
                        state.as_str()
                    ));
                }
            }
            let generation = item.generation;
            let Some((rpc, acp_session_id, _)) = process.filter(|p| p.2 == generation) else {
                return Err(format!(
                    "The agent process that ran the background task {id} is gone."
                ));
            };
            let text = stop_text(id, &item.label());
            self.stopping(&mut inner, &mut out, id, true);
            (rpc, acp_session_id, generation, text)
        };
        self.send(out);
        let params =
            json!({"sessionId": acp_session_id, "prompt": [{"type": "text", "text": text}]});
        if self.call_open(generation) {
            // W1-P2: a steer while a tool call runs moves that call to the
            // background, so the stop waits for it, up to `CALL_WAIT`.
            let background = self.clone();
            let task = id.to_string();
            tokio::spawn(async move {
                let id = task;
                let deadline = Instant::now() + CALL_WAIT;
                while background.call_open(generation) && Instant::now() < deadline {
                    sleep(Duration::from_millis(200)).await;
                }
                if !background.is_stopping(&id, generation) {
                    return;
                }
                if let Err(error) = background.steer(&rpc, params).await {
                    background.give_back(&id, &error);
                }
            });
            return Ok(json!({"id": id, "state": "stopping", "via": "after_call"}));
        }
        match self.steer(&rpc, params).await {
            Ok(via) => Ok(json!({"id": id, "state": "stopping", "via": via})),
            Err(error) => {
                self.give_back(id, &error);
                Err(error)
            }
        }
    }

    /// `steering` when the message joined the running turn, `turn` when the
    /// agent started a turn for it.
    async fn steer(&self, rpc: &RpcClient, params: Value) -> Result<&'static str, String> {
        let answer = timeout(STEER_TIMEOUT, rpc.request(STEER_METHOD, params)).await;
        match answer {
            Ok(Ok(answer)) => Ok(match answer.get("outcome").and_then(Value::as_str) {
                Some("startedNewTurn") => "turn",
                _ => "steering",
            }),
            Ok(Err(error)) => Err(format!("The agent could not be asked to stop it: {error}")),
            Err(_) => Err(format!(
                "The agent did not answer the stop within {} s.",
                STEER_TIMEOUT.as_secs()
            )),
        }
    }

    /// The stop the worker asked for failed: the item runs on.
    fn give_back(&self, id: &str, error: &str) {
        let mut inner = self.lock();
        let Some(item) = inner.items.iter_mut().find(|i| i.id == id) else {
            return;
        };
        if item.state != State::Stopping {
            return;
        }
        item.state = State::Running;
        item.stop_asked = None;
        item.stop_requested_at_ms = None;
        item.stop_by_worker = false;
        let mut notice = item.notice(&self.session_id, "state");
        notice["stop_error"] = json!(error);
        drop(inner);
        self.send(vec![Out::Notice(notice)]);
    }

    fn call_open(&self, generation: u64) -> bool {
        let inner = self.lock();
        let now = Instant::now();
        inner
            .process
            .as_ref()
            .is_some_and(|p| p.generation == generation)
            && inner.open.values().any(|at| now < *at + CALL_OPEN_MAX)
    }

    fn is_stopping(&self, id: &str, generation: u64) -> bool {
        let inner = self.lock();
        inner
            .process
            .as_ref()
            .is_some_and(|p| p.generation == generation)
            && inner
                .items
                .iter()
                .any(|i| i.id == id && i.state == State::Stopping)
    }
}

#[derive(Clone, Copy)]
enum Tool {
    Shell,
    Monitor,
    Stop,
}

fn tracked_tool(name: &str) -> Option<Tool> {
    match name {
        "Bash" | "PowerShell" => Some(Tool::Shell),
        "Monitor" => Some(Tool::Monitor),
        "TaskStop" | "KillShell" | "KillBash" => Some(Tool::Stop),
        _ => None,
    }
}

struct Call<'a> {
    id: &'a str,
    input: &'a Value,
    child: Option<&'a str>,
}

/// A final update's text: `rawOutput` when it is text, else its content's.
fn result_text(update: &Value) -> String {
    if let Some(raw) = update.get("rawOutput").and_then(Value::as_str) {
        return raw.to_string();
    }
    update
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.pointer("/content/text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The message that asks Claude Code to stop a task (D7).
pub fn stop_text(id: &str, label: &str) -> String {
    format!(
        "Stop background task {id} ({label}) now with TaskStop, task_id \"{id}\". Then carry on."
    )
}

fn no_item(id: &str, stored: bool) -> String {
    match stored {
        true => format!(
            "The background task {id} ended before acp-client last started; only list knows it."
        ),
        false => format!("This conversation has no background task {id}."),
    }
}

/// Reads what `item`'s file added; the change to tell, if any.
fn read_item(item: &mut Item, now: Instant) -> Option<&'static str> {
    let ended = read_file(item, now);
    if ended.is_some() {
        return ended;
    }
    let due = item.last_notice.is_none_or(|at| now >= at + NOTICE_EVERY);
    (item.dirty && due).then_some(match item.kind {
        Kind::Shell => "output",
        Kind::Monitor => "events",
    })
}

/// `state` when the file's ending was read now.
fn read_file(item: &mut Item, now: Instant) -> Option<&'static str> {
    let path = item.path.clone()?;
    let mut file = File::open(&path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < item.offset {
        // Not the file it was: read it again from the start.
        item.offset = 0;
        item.complete = 0;
        item.line.clear();
        item.blank = false;
    }
    if len == item.offset {
        return None;
    }
    if len - item.offset > BACKLOG {
        item.offset = len - BACKLOG;
        item.complete = item.offset;
        item.line.clear();
        item.blank = false;
    }
    file.seek(SeekFrom::Start(item.offset)).ok()?;
    let mut data = Vec::with_capacity((len - item.offset) as usize);
    file.take(len - item.offset).read_to_end(&mut data).ok()?;
    item.grew = now;
    let ending = item.take(&data, item.offset + data.len() as u64 >= len)?;
    // An item TaskStop's result ended already only gets its last output.
    if !item.state.is_live() {
        return None;
    }
    match ending {
        Ending::Exited(code) => item.end(State::Exited, code),
        Ending::Killed => item.end(State::Stopped, None),
    }
    Some("state")
}

/// `[from, to)` of a file, cut to whole characters: from the first character
/// that starts at or after `from`, to the last that ends by `to`.
fn read_range(path: &Path, from: u64, to: u64) -> Option<(u64, String)> {
    let mut file = File::open(path).ok()?;
    if file.metadata().ok()?.len() < to {
        return None;
    }
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut data = Vec::with_capacity((to - from) as usize);
    file.take(to - from).read_to_end(&mut data).ok()?;
    let (skip, text) = whole_chars(&data);
    Some((from + skip as u64, text))
}

/// `data` without a broken character at either end: how many bytes were
/// dropped at the start, and the text.
fn whole_chars(data: &[u8]) -> (usize, String) {
    let skip = data
        .iter()
        .take(3)
        .take_while(|b| (**b & 0xC0) == 0x80)
        .count();
    let data = &data[skip..];
    let end = match std::str::from_utf8(data) {
        Ok(_) => data.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => data.len(),
    };
    (skip, String::from_utf8_lossy(&data[..end]).into_owned())
}

/// What the memory tail holds of `[asked, asked + limit)`; the tail ends at `end`.
fn from_tail(tail: &str, end: u64, asked: u64, limit: u64) -> (u64, String) {
    let start = end.saturating_sub(tail.len() as u64);
    let from = asked.max(start).min(end);
    let to = (from + limit).min(end);
    let mut a = (from - start) as usize;
    let mut b = (to - start) as usize;
    while a < tail.len() && !tail.is_char_boundary(a) {
        a += 1;
    }
    while b > a && !tail.is_char_boundary(b) {
        b -= 1;
    }
    (start + a as u64, tail[a..b].to_string())
}

/// `<claude dir>/*/<session>/tasks/<id>.output`, for a working folder whose
/// name the formula did not get right.
fn find_output(claude_dir: &Path, session: &str, id: &str) -> Option<PathBuf> {
    std::fs::read_dir(claude_dir)
        .ok()?
        .flatten()
        .map(|entry| {
            entry
                .path()
                .join(session)
                .join("tasks")
                .join(format!("{id}.output"))
        })
        .find(|path| path.is_file())
}

fn stored_items(stored: Option<Value>) -> Vec<Value> {
    stored
        .and_then(|v| v.get("items").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v["id"].is_string())
        .collect()
}

/// The stored items that were running when their worker stopped are lost.
/// True when one changed.
fn lose_stored(items: &mut [Value], now: u64) -> bool {
    let mut changed = false;
    for item in items.iter_mut() {
        if matches!(item["state"].as_str(), Some("running" | "stopping")) {
            item["state"] = json!("lost");
            item["ended_at_ms"] = json!(now);
            if let Some(o) = item.as_object_mut() {
                o.remove("stop_requested_at_ms");
            }
            changed = true;
        }
    }
    changed
}

/// `items` for `list`: what runs, and what ended in the last minute, unless
/// `all`; oldest first.
fn listed(mut items: Vec<Value>, all: bool, now: u64) -> Vec<Value> {
    if !all {
        items.retain(|v| match v["state"].as_str() {
            Some("running" | "stopping") => true,
            _ => v["ended_at_ms"]
                .as_u64()
                .is_some_and(|at| at + ENDED_LISTED_MS >= now),
        });
    }
    items.sort_by_key(|v| v["started_at_ms"].as_u64().unwrap_or(0));
    items
}

/// At boot: the items an earlier worker left running are lost, since their
/// agent processes went with it.
pub async fn sweep(host: &dyn Host) {
    let values = match state_list(host, SCOPE).await {
        Ok(values) => values,
        Err(error) => {
            tracing::warn!(%error, "could not read the background items to settle them");
            return;
        }
    };
    let now = now_ms();
    for mut value in values {
        let Some(session_id) = value["session_id"].as_str().map(str::to_string) else {
            continue;
        };
        let Some(items) = value.get_mut("items").and_then(Value::as_array_mut) else {
            continue;
        };
        if !lose_stored(items, now) {
            continue;
        }
        if let Err(error) = state_set(host, SCOPE, &session_id, value).await {
            tracing::warn!(%session_id, %error, "could not settle the background items");
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// The iii session of the conversation.
    pub session_id: String,
    /// Every item known, the ended ones too; default: what runs, and what
    /// ended in the last minute.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadRequest {
    pub session_id: String,
    /// The task id.
    pub id: String,
    /// A shell: the byte offset to read from (default: the last `limit`
    /// bytes). A monitor: the last event `seq` already seen (default: 0).
    pub after: Option<u64>,
    /// A shell: bytes, default 65536, at most 262144. A monitor: events, at most 500.
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub session_id: String,
    /// The task id.
    pub id: String,
}

impl Manager {
    pub async fn background_list(&self, req: ListRequest) -> Result<Value, String> {
        let items = match self.runs.background(&req.session_id) {
            Some(background) => background.list(req.all).await,
            None => {
                let stored = state_get(self.host().as_ref(), SCOPE, &req.session_id).await?;
                let mut items = stored_items(stored);
                lose_stored(&mut items, now_ms());
                listed(items, req.all, now_ms())
            }
        };
        Ok(json!({"items": items}))
    }

    pub async fn background_read(&self, req: ReadRequest) -> Result<Value, String> {
        match self.runs.background(&req.session_id) {
            Some(background) => background.read(&req.id, req.after, req.limit),
            None => Err(no_item(&req.id, false)),
        }
    }

    pub async fn background_stop(&self, req: StopRequest) -> Result<Value, String> {
        match self.runs.background(&req.session_id) {
            Some(background) => background.stop(&req.id).await,
            None => Err(no_item(&req.id, false)),
        }
    }
}

/// The description of `acp-client::background::on-changed`.
pub const ON_CHANGED_DESC: &str = "A background shell or monitor of an ACP agent's conversation (Claude Code's run_in_background Bash calls and Monitor tool) changed: added, new output, new monitor events, or a new state. Observers filter on input.session_id. The payload is the item as acp-client::background::list answers it, plus session_id, change (added | output | events | state) and, for a monitor, its new events (at most 20) and next, the last event seq; stop_error when a stop failed. At most 4 calls a second per item.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_are_read_and_their_prefixes_held() {
        assert_eq!(ending(b"[killed]"), Some(Ending::Killed));
        assert_eq!(
            ending(b"[exited with code 0]"),
            Some(Ending::Exited(Some(0)))
        );
        assert_eq!(
            ending(b"[exited with code 137]"),
            Some(Ending::Exited(Some(137)))
        );
        assert_eq!(
            ending(b"[exited with code unknown]"),
            Some(Ending::Exited(None))
        );
        assert_eq!(ending(b"[exited with code x]"), None);
        assert_eq!(ending(b"killed"), None);
        for prefix in [
            "",
            "[",
            "[kil",
            "[killed]",
            "[exited",
            "[exited with code ",
            "[exited with code 1",
            "[exited with code 12]",
            "[exited with code unk",
        ] {
            assert!(may_end(prefix.as_bytes()), "{prefix}");
        }
        for not in ["tick 1", "[killedx", "[exited with code 1x", "[stderr] x"] {
            assert!(!may_end(not.as_bytes()), "{not}");
        }
    }

    // The notices of Claude Code 2.1.333, as the W1 run (and W0, from the CLI) saw them.
    const RUNNING: &str = "Command running in background with ID: bpn6s5zzb. Output is being written to: /tmp/claude-1000/-work-demo/da168a5f-fa60-492a-a204-bd11614f5972/tasks/bpn6s5zzb.output. You will be notified when it completes. To check interim output, use Read on that file path.";

    #[test]
    fn shell_notices_name_the_task_and_its_file() {
        let path = PathBuf::from(
            "/tmp/claude-1000/-work-demo/da168a5f-fa60-492a-a204-bd11614f5972/tasks/bpn6s5zzb.output",
        );
        assert_eq!(
            shell_notice(RUNNING),
            Some(("bpn6s5zzb".into(), Some(path.clone())))
        );
        let fenced = format!("```console\n{RUNNING}\n```");
        assert_eq!(
            shell_notice(&fenced),
            Some(("bpn6s5zzb".into(), Some(path)))
        );
        let moved = "Command was moved to the background (ID: bkwix5n7o) so that a message that arrived while it was running can reach you; it was not interrupted. Output is being written to: /t/tasks/bkwix5n7o.output. You will be notified when it completes.";
        assert_eq!(
            shell_notice(moved),
            Some(("bkwix5n7o".into(), Some("/t/tasks/bkwix5n7o.output".into())))
        );
        let timeout = "Command did not complete within its 120s timeout and was moved to the background (ID: b12345678). Output is being written to: /t/b12345678.output.";
        assert_eq!(shell_notice(timeout).unwrap().0, "b12345678");
        let later = "Command was moved to the background (ID: b00000001) after running for 30s. Output is being written to: /t/b00000001.output.";
        assert_eq!(shell_notice(later).unwrap().0, "b00000001");
        let user = "Command was manually backgrounded by user with ID: b00000002. Output is being written to: /t/b00000002.output.";
        assert_eq!(shell_notice(user).unwrap().0, "b00000002");
        // A command's own output is not a notice.
        assert_eq!(shell_notice("slept\n\n[exited with code 0]"), None);
        assert_eq!(shell_notice("found it with ID: x1 in the log"), None);
        // No path, or a relative one: the id alone.
        assert_eq!(
            shell_notice("Command running in background with ID: b1."),
            Some(("b1".into(), None))
        );
        assert_eq!(
            shell_notice(
                "Command running in background with ID: b1. Output is being written to: rel/b1.output."
            ),
            Some(("b1".into(), None))
        );
    }

    #[test]
    fn monitor_and_stop_notices_name_the_task() {
        let started = "Monitor started (task b835g81ao, expires in 1m unless the source ends first; you get one notice at expiry \u{2014} re-arm if you still need the watch). You will be notified on each event.";
        assert_eq!(monitor_notice(started).as_deref(), Some("b835g81ao"));
        assert_eq!(
            monitor_notice("Monitor started (task s1ab2, timeout 300000ms).").as_deref(),
            Some("s1ab2")
        );
        assert_eq!(monitor_notice("Monitor stopped"), None);
        let json = r#"{"message":"Successfully stopped task: bpn6s5zzb (for i in $(seq 1 20); do echo tick $i; sleep 3; done)","task_id":"bpn6s5zzb"}"#;
        assert_eq!(stopped_notice(json).as_deref(), Some("bpn6s5zzb"));
        assert_eq!(
            stopped_notice("Successfully stopped task: b1 (sleep 9)").as_deref(),
            Some("b1")
        );
        assert_eq!(stopped_notice("No task found with ID: b1"), None);
    }

    #[test]
    fn the_tasks_folder_follows_claude_codes_names() {
        assert_eq!(
            project_dir_name("/var/tmp/iii-acp-w1/home/work/demo"),
            "-var-tmp-iii-acp-w1-home-work-demo"
        );
        assert_eq!(
            project_dir_name("/home/me/My Project_1.2"),
            "-home-me-My-Project-1-2"
        );
        #[cfg(unix)]
        {
            let uid = unsafe { libc::getuid() };
            let env = |pairs: &'static [(&'static str, &'static str)]| {
                move |name: &str| {
                    pairs
                        .iter()
                        .find(|(k, _)| *k == name)
                        .map(|(_, v)| v.to_string())
                }
            };
            assert_eq!(
                claude_tmp_dir(&env(&[])),
                Some(PathBuf::from(format!("/tmp/claude-{uid}")))
            );
            assert_eq!(
                claude_tmp_dir(&env(&[("TMPDIR", "/var/x")])),
                Some(PathBuf::from(format!("/var/x/claude-{uid}")))
            );
            assert_eq!(
                claude_tmp_dir(&env(&[
                    ("TMPDIR", "/var/x"),
                    ("CLAUDE_CODE_TMPDIR", "/var/tmp")
                ])),
                Some(PathBuf::from(format!("/var/tmp/claude-{uid}")))
            );
        }
    }

    fn item(kind: Kind) -> Item {
        let now = Instant::now();
        Item {
            id: "b1".into(),
            kind,
            n: 1,
            tool_call_id: "c1".into(),
            subagent_session_id: None,
            command: None,
            ws_url: None,
            description: None,
            state: State::Running,
            exit_code: None,
            started_at_ms: 0,
            ended_at_ms: None,
            deadline_ms: None,
            stop_requested_at_ms: None,
            last_line: None,
            event_count: 0,
            generation: 1,
            path: None,
            guessed: false,
            offset: 0,
            complete: 0,
            line: Vec::new(),
            blank: false,
            tail: String::new(),
            events: VecDeque::new(),
            next_seq: 0,
            unsent: Vec::new(),
            dirty: false,
            last_notice: None,
            started: now,
            deadline: None,
            ended: None,
            stop_asked: None,
            stop_by_worker: false,
            file_done: false,
            grew: now,
        }
    }

    #[test]
    fn a_shell_file_is_output_until_its_ending() {
        let mut shell = item(Kind::Shell);
        // The tick loop's file, as W1's run left it, read in uneven pieces.
        let file = b"tick 1\ntick 2\ntick 3\n\n[killed]\n";
        assert_eq!(shell.take(&file[..10], false), None);
        assert_eq!(shell.bytes(), 7 + 3, "the line not ended yet is readable");
        assert_eq!(shell.last_line.as_deref(), Some("tic"));
        assert_eq!(shell.take(&file[10..22], false), None);
        // "tick 3\n" ends with a blank line held: it may be the ending's.
        assert_eq!(shell.take(&file[22..23], false), None);
        assert_eq!(shell.bytes(), 21);
        assert_eq!(shell.take(&file[23..], true), Some(Ending::Killed));
        assert_eq!(shell.tail, "tick 1\ntick 2\ntick 3\n");
        assert_eq!(shell.bytes(), 21);
        assert_eq!(shell.last_line.as_deref(), Some("tick 3"));
        // No output at all.
        let mut empty = item(Kind::Shell);
        assert_eq!(
            empty.take(b"\n[exited with code 0]\n", true),
            Some(Ending::Exited(Some(0)))
        );
        assert_eq!((empty.bytes(), empty.tail.as_str()), (0, ""));
        // Output with no last newline: the ending's newline ends the line.
        let mut partial = item(Kind::Shell);
        assert_eq!(
            partial.take(b"50%\n[exited with code 2]\n", true),
            Some(Ending::Exited(Some(2)))
        );
        assert_eq!(partial.tail, "50%\n");
        // Blank lines inside the output stay; an ending-like line followed by more is output.
        let mut blanks = item(Kind::Shell);
        assert_eq!(blanks.take(b"a\n\n[killed]\nb\n", true), None);
        assert_eq!(blanks.tail, "a\n\n[killed]\nb\n");
        // The ending counts only at the file's end.
        let mut early = item(Kind::Shell);
        assert_eq!(early.take(b"x\n\n[exited with code 0]\n", false), None);
    }

    #[test]
    fn a_monitor_file_is_events_one_per_line() {
        let mut monitor = item(Kind::Monitor);
        assert_eq!(
            monitor.take(b"event 1\nevent 2\n[stderr] oops\nevent", false),
            None
        );
        let lines: Vec<(u64, &str, bool)> = monitor
            .events
            .iter()
            .map(|e| (e.seq, e.line.as_str(), e.stderr))
            .collect();
        assert_eq!(
            lines,
            [
                (1, "event 1", false),
                (2, "event 2", false),
                (3, "oops", true)
            ]
        );
        assert_eq!(
            monitor.take(b" 3\n\n[exited with code 0]\n", true),
            Some(Ending::Exited(Some(0)))
        );
        assert_eq!(monitor.events.len(), 4);
        assert_eq!(monitor.events[3].line, "event 3");
        assert_eq!(monitor.event_count, 4);
        let notice = monitor.notice("s", "events");
        assert_eq!(notice["events"].as_array().unwrap().len(), 4);
        assert_eq!(notice["next"], 4);
        assert!(monitor.unsent.is_empty());
        // Long lines are cut; at most 20 events ride a notice.
        let mut busy = item(Kind::Monitor);
        let many: String =
            (1..=30).map(|i| format!("e{i}\n")).collect::<String>() + &"x".repeat(900) + "\n";
        busy.take(many.as_bytes(), false);
        assert_eq!(
            busy.events.back().unwrap().line.chars().count(),
            EVENT_CHARS
        );
        let notice = busy.notice("s", "events");
        let events = notice["events"].as_array().unwrap();
        assert_eq!((events.len(), events[0]["seq"].as_u64()), (20, Some(12)));
    }

    #[test]
    fn reads_cut_to_whole_characters() {
        let text = "aé€😀";
        let bytes = text.as_bytes();
        assert_eq!(whole_chars(bytes), (0, text.to_string()));
        assert_eq!(whole_chars(&bytes[2..]), (1, "€😀".to_string()));
        assert_eq!(
            whole_chars(&bytes[..bytes.len() - 1]),
            (0, "aé€".to_string())
        );
        assert_eq!(
            from_tail("tick 1\ntick 2\n", 100, 0, 7),
            (86, "tick 1\n".to_string())
        );
        assert_eq!(
            from_tail("tick 1\ntick 2\n", 100, 93, 100),
            (93, "tick 2\n".to_string())
        );
        assert_eq!(from_tail("é", 2, 1, 1), (2, String::new()));
    }

    #[test]
    fn list_keeps_ended_items_a_minute_unless_all() {
        let items = vec![
            json!({"id": "a", "state": "running", "started_at_ms": 3}),
            json!({"id": "b", "state": "exited", "started_at_ms": 1, "ended_at_ms": 100_000}),
            json!({"id": "c", "state": "lost", "started_at_ms": 2, "ended_at_ms": 30_000}),
        ];
        let ids = |v: Vec<Value>| {
            v.iter()
                .map(|i| i["id"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(listed(items.clone(), false, 120_000)), ["b", "a"]);
        assert_eq!(ids(listed(items.clone(), true, 120_000)), ["b", "c", "a"]);
        let mut stored = items;
        assert!(lose_stored(&mut stored, 7));
        assert_eq!(stored[0]["state"], "lost");
        assert_eq!(stored[0]["ended_at_ms"], 7);
        assert!(!lose_stored(&mut stored, 8));
    }

    #[test]
    fn the_stop_message_names_the_task_twice() {
        assert_eq!(
            stop_text("b1", "sleep 120"),
            "Stop background task b1 (sleep 120) now with TaskStop, task_id \"b1\". Then carry on."
        );
    }
}
