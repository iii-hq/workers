//! Claude Code's background work, tracked (D6): the shells a Bash call left
//! running in the background and the watches of its Monitor tool. Claude
//! Code spawns and owns them, and ACP v1 gives a client no list of them and
//! no stop. The worker reads what does arrive:
//!
//! - each call's `_meta.claudeCode`: the tool's name, and the PostToolUse
//!   hook's `toolResponse`, which carries the task id (`backgroundTaskId` of
//!   a Bash call, `taskId` of a Monitor, `task_id` of a TaskStop). It comes
//!   just before the call's result;
//! - the result's text, as a fallback for a call that asked for the
//!   background, which also names the task's `.output` file;
//! - that file, which Claude Code writes the task's output to on this host
//!   and ends with a blank line and `[exited with code N]` (`unknown` when
//!   there is no code) or `[killed]`. A monitor's stdout lines are its events.
//!
//! A file is read only inside the agent's own tasks folder,
//! `<claude tmp>/<folder>/<ACP session>/tasks/`, and only when it is a
//! regular file: a path named in a result's text is checked against that
//! folder first. Files are read off the async runtime and with no lock held.
//!
//! One `Background` per conversation keeps the items of every agent process
//! the conversation ran. The process a turn starts attaches to it; the
//! process going away ends the items it still ran as `lost`. A task with
//! no `.output` ending 30 s after its deadline is `lost` too. Stop asks the
//! agent to call TaskStop (D7), with `_session/steering`: injected into the
//! running turn, or a short turn of its own when none runs.
//!
//! Each change calls `acp-client::background::on-changed`; the items, without
//! their output, are kept in state scope `acp-client::background` (what runs,
//! then the newest ended, 50 per conversation), so a chip reads its outcome
//! after a restart.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::host::{Host, state_get, state_list, state_set};
use crate::manager::Manager;
use crate::permission::single_line;
use crate::rpc::RpcClient;
use crate::subagents::child_session_id;

pub const SCOPE: &str = "acp-client::background";
/// Where the worker keeps its epoch, the start of its `rev`s.
pub const EPOCH_SCOPE: &str = "acp-client::background-epoch";
const EPOCH_KEY: &str = "epoch";
/// The bits of a `rev` below the epoch: 16M changes of an item per worker
/// run, and epochs up to 2^29, keep it exact as a JSON number.
pub const REV_BITS: u32 = 24;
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
/// At most this much is read from a file in one pass; an older backlog is skipped.
const BACKLOG: u64 = 1024 * 1024;
/// A line longer than this is taken as output in parts: no ending is that long.
const LINE_CAP: usize = 64 * 1024;
/// The bytes before the read offset that must still be there: else the file
/// was rewritten in place.
const CHECK_BYTES: usize = 16;
/// The end of a line `last_line` is decoded from.
const LAST_LINE_BYTES: usize = 1024;
const EVENTS_KEPT: usize = 500;
const EVENT_CHARS: usize = 500;
const EVENTS_PER_NOTICE: usize = 20;
const STORED_ITEMS: usize = 50;
/// Items followed at once per conversation; a newer one is not followed.
pub const MAX_LIVE: usize = 64;
/// Ended items kept in memory per conversation.
const KEPT_ITEMS: usize = 200;
/// A command, description or URL is cut to this many bytes.
pub const TEXT_CAP: usize = 2048;
const LINE_CHARS: usize = 200;
const LABEL_CHARS: usize = 120;
const STOP_ERROR_CHARS: usize = 300;
const TASK_ID_MAX: usize = 64;
/// A `[killed]` this close to the deadline, with no stop asked, is the
/// timeout's: Claude Code's clock started a little before the worker's.
const TIMEOUT_SLACK: Duration = Duration::from_secs(10);
/// How long the boot sweep waits for an observer before its notices.
const OBSERVERS_WAIT: Duration = Duration::from_secs(3);
/// How soon a failed read of the store is tried again.
const LOAD_RETRY: Duration = Duration::from_secs(2);
/// How long a conversation made again waits for the old one's store writes
/// before it reads the store.
const DRAIN_WAIT: Duration = Duration::from_secs(3);
/// A failed store write is tried again after this, doubled each time up to
/// `WRITE_RETRY_MAX`.
const WRITE_RETRY_FIRST: Duration = Duration::from_millis(500);
const WRITE_RETRY_MAX: Duration = Duration::from_secs(30);
/// How many times more a failed store write is tried once its conversation
/// is gone.
const WRITE_TRIES_AFTER_CLOSE: u32 = 5;
/// The boot sweep waits for an epoch this many times, the wait doubling from
/// `WRITE_RETRY_FIRST` up to `WRITE_RETRY_MAX`.
const SWEEP_TRIES: u32 = 10;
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

/// Claude Code's task ids are a letter and base-36 characters; since an id
/// names a file, only ASCII letters and digits are taken.
pub fn valid_task_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= TASK_ID_MAX && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// An ACP session id that can name a folder: no separator, no `..`.
pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id != "."
        && !id.contains("..")
        && !id.contains(['/', '\\', '\0'])
}

/// The task id and `.output` path of Claude Code's notice that a Bash call
/// runs in the background: `Command running in background with ID: <id>.
/// Output is being written to: <path>. …`, or one of the notices of a command
/// moved there later (`… (ID: <id>) …`). The text may sit in a code fence.
/// The path is only a candidate: it is followed once it checks out.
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
/// `None` off unix, where no output is read.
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

/// Where an agent process's task files are: under `claude_dir`, in
/// `<folder>/<session>/tasks/`, opened from `claude_dir` down.
#[derive(Debug)]
pub struct Roots {
    claude_dir: PathBuf,
    session: String,
    /// The working folder's name by Claude Code's formula, for a task no
    /// path was named for.
    formula: String,
}

impl Roots {
    /// `None` when the session id cannot name a folder.
    pub fn new(claude_dir: PathBuf, cwd: &str, session: &str) -> Option<Roots> {
        if !valid_session_id(session) {
            return None;
        }
        Some(Roots {
            claude_dir,
            session: session.to_string(),
            formula: project_dir_name(cwd),
        })
    }
}

/// One name of a path: not empty, `.` or `..`, with no separator.
fn one_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

/// The working folder `path` names, when it is `<id>.output` in a tasks
/// folder of this session right under the Claude Code folder:
/// `<claude dir>/<folder>/<session>/tasks/<id>.output`, with no `..`. Only
/// the folder's name is taken: the file is then opened from the Claude Code
/// folder down, so no link in the path leads elsewhere.
pub fn named_folder(path: &Path, roots: &Roots, id: &str) -> Option<String> {
    if !valid_task_id(id) || !path.is_absolute() {
        return None;
    }
    let lexical = path
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    if !lexical || path.file_name()? != format!("{id}.output").as_str() {
        return None;
    }
    let tasks = path.parent()?;
    let session = tasks.parent()?;
    let folder = session.parent()?;
    if tasks.file_name()? != "tasks" || session.file_name()? != roots.session.as_str() {
        return None;
    }
    // The same Claude Code folder, however it is spelled.
    let root = folder.parent()?;
    let same = root == roots.claude_dir
        || std::fs::canonicalize(root)
            .is_ok_and(|r| std::fs::canonicalize(&roots.claude_dir).is_ok_and(|c| c == r));
    let name = folder.file_name()?.to_str()?;
    if !same || !one_name(name) {
        return None;
    }
    // A folder on the way that is there but no real folder (a link) is never
    // opened: the name is dropped, and the item's own folders are read. One
    // not there yet is waited for.
    let mut on_the_way = roots.claude_dir.join(name);
    for next in [roots.session.as_str(), "tasks"] {
        match std::fs::symlink_metadata(&on_the_way) {
            Ok(meta) if !meta.is_dir() => return None,
            Ok(_) => on_the_way.push(next),
            Err(_) => break,
        }
    }
    if std::fs::symlink_metadata(&on_the_way).is_ok_and(|meta| !meta.is_dir()) {
        return None;
    }
    Some(name.to_string())
}

/// Opens `<claude dir>/<folder>/<session>/tasks/<id>.output` from the Claude
/// Code folder down, one name at a time, never through a link, and only a
/// regular file, without blocking: no link on the way or by that name is
/// followed, and no FIFO or device is read. Off unix, nothing is read.
fn open_output(roots: &Roots, folder: &str, id: &str) -> Option<(File, Metadata)> {
    if !one_name(folder) || !valid_task_id(id) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::fs::OpenOptionsExt;
        let at = |dir: &OwnedFd, name: &str, flags: libc::c_int| -> Option<OwnedFd> {
            let name = CString::new(name).ok()?;
            let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            // SAFETY: an open directory and a NUL-terminated name; the
            // descriptor returned is owned here.
            let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
            // SAFETY: `fd` was just opened and nothing else owns it.
            (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
        };
        let dir = libc::O_RDONLY | libc::O_DIRECTORY;
        let root: OwnedFd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open(&roots.claude_dir)
            .ok()?
            .into();
        let folder = at(&root, folder, dir)?;
        let session = at(&folder, &roots.session, dir)?;
        let tasks = at(&session, "tasks", dir)?;
        let name = format!("{id}.output");
        // Only a regular file is opened; one swapped in after this check is
        // opened without blocking and, not being one, never read.
        let c_name = CString::new(name.as_str()).ok()?;
        // SAFETY: a zeroed `stat` is valid to fill.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: an open directory, a NUL-terminated name and a `stat` to
        // fill.
        let found = unsafe {
            libc::fstatat(
                tasks.as_raw_fd(),
                c_name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if found != 0 || stat.st_mode & libc::S_IFMT != libc::S_IFREG {
            return None;
        }
        let file = File::from(at(&tasks, &name, libc::O_RDONLY | libc::O_NONBLOCK)?);
        let meta = file.metadata().ok()?;
        meta.is_file().then_some((file, meta))
    }
    #[cfg(not(unix))]
    {
        let _ = roots;
        None
    }
}

/// The task's file in another working folder of this session, for one
/// whose name the formula did not get right.
fn find_output(roots: &Roots, id: &str) -> Option<(String, (File, Metadata))> {
    std::fs::read_dir(&roots.claude_dir)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .find_map(|folder| {
            let opened = open_output(roots, &folder, id)?;
            Some((folder, opened))
        })
}

/// A file's identity: a file replaced at the same path is another one.
type FileId = (u64, u64);

fn file_id(meta: &Metadata) -> Option<FileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// What a file held past an offset.
#[derive(Debug)]
struct Chunk {
    /// Where `data` starts: the offset asked for, else where reading began
    /// again (the file was replaced or rewritten, or a backlog was skipped).
    start: u64,
    data: Vec<u8>,
    /// The file's length when it was read.
    len: u64,
    file_id: Option<FileId>,
}

/// Reads an opened file from `offset`. `known` is the file read so far and
/// `check` the bytes it held just before `offset`: another file, or other
/// bytes there, start the read over from the beginning.
fn read_chunk(
    (mut file, meta): (File, Metadata),
    offset: u64,
    known: Option<FileId>,
    check: &[u8],
) -> Option<Chunk> {
    let id = file_id(&meta);
    let len = meta.len();
    let same = known.is_none_or(|k| Some(k) == id) && len >= offset;
    let mut start = if same { offset } else { 0 };
    if same && !check.is_empty() && check.len() as u64 <= offset {
        let mut seen = vec![0; check.len()];
        file.seek(SeekFrom::Start(offset - check.len() as u64))
            .ok()?;
        if file.read_exact(&mut seen).is_err() || seen != check {
            start = 0;
        }
    }
    if len - start > BACKLOG {
        start = len - BACKLOG;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut data = Vec::with_capacity((len - start) as usize);
    file.take(len - start).read_to_end(&mut data).ok()?;
    Some(Chunk {
        start,
        data,
        len,
        file_id: id,
    })
}

/// One item's read, done off the lock.
struct Job {
    id: String,
    roots: Arc<Roots>,
    /// The working folder its file is in, or is thought to be.
    folder: Option<String>,
    /// A path a result's text named, to check.
    candidate: Option<PathBuf>,
    /// Its file was not found where the formula put it: look elsewhere.
    search: bool,
    offset: u64,
    file_id: Option<FileId>,
    check: Vec<u8>,
}

/// What a job found.
struct Done {
    id: String,
    /// The job's folder and offset: a change meanwhile drops its result.
    folder: Option<String>,
    offset: u64,
    candidate: Option<PathBuf>,
    /// The folder a named path gave, when it checked out.
    named: Option<String>,
    searched: bool,
    /// The folder whose file opened, and what it read.
    read: Option<(String, Option<Chunk>)>,
}

fn work(job: Job) -> Done {
    let named = job.candidate.as_deref().and_then(|path| {
        let folder = named_folder(path, &job.roots, &job.id);
        if folder.is_none() {
            tracing::debug!(id = %job.id, "a result named an output file outside the session's tasks folder; it is not read");
        }
        folder
    });
    // A named folder wins over the one the item had, even before its file
    // is there.
    let folder = named.clone().or_else(|| job.folder.clone());
    let mut opened = folder.and_then(|folder| {
        let file = open_output(&job.roots, &folder, &job.id)?;
        Some((folder, file))
    });
    // A named path is not searched past: its file is awaited there.
    if opened.is_none() && job.search && named.is_none() {
        opened = find_output(&job.roots, &job.id);
    }
    let read = opened.map(|(folder, file)| {
        let chunk = if job.folder.as_deref() == Some(folder.as_str()) {
            read_chunk(file, job.offset, job.file_id, &job.check)
        } else {
            read_chunk(file, 0, None, &[])
        };
        (folder, chunk)
    });
    Done {
        id: job.id,
        folder: job.folder,
        offset: job.offset,
        candidate: job.candidate,
        named,
        searched: job.search,
        read,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The `rev` after `rev`, in this worker's range from `base` on: a worker's
/// first change of an item is above anything an earlier worker gave it,
/// whatever the store kept.
fn next_rev(rev: u64, base: u64) -> u64 {
    if rev >= base { rev + 1 } else { base + 1 }
}

/// What every conversation of a worker shares: the epoch its `rev`s start
/// from, and the boot sweep's hold on each conversation's stored items.
#[derive(Default)]
pub(crate) struct Shared {
    /// This worker's epoch, once read and kept.
    epoch: tokio::sync::Mutex<Option<u64>>,
    /// Per conversation: held while the sweep or the conversation itself
    /// reads and rewrites its stored items; `true` once the conversation
    /// took them over, so the sweep leaves them.
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<bool>>>>,
    /// Per session, what its trackers share to write the store.
    kept: Mutex<HashMap<String, Weak<Kept>>>,
}

/// What the trackers of one session share to write its stored items. A
/// conversation removed and made again (its agent turned off and on) is a
/// new tracker with a writer of its own, while the old one's writes may
/// still be queued: they are numbered and written one at a time across
/// both, never an older over a newer, and the new one reads the store once
/// the old one's are done.
struct Kept {
    /// Numbers the store writes, in the order of the changes.
    seq: AtomicU64,
    /// The last number written; held while a write runs.
    written: tokio::sync::Mutex<u64>,
    /// Store writes queued and not settled yet.
    queued: watch::Sender<usize>,
    /// The tracker that last read the store: only its writes are queued,
    /// so one that left the conversation writes nothing more.
    owner: AtomicU64,
}

impl Default for Kept {
    fn default() -> Kept {
        Kept {
            seq: AtomicU64::new(0),
            written: tokio::sync::Mutex::new(0),
            queued: watch::Sender::new(0),
            owner: AtomicU64::new(0),
        }
    }
}

/// Numbers the trackers, for `Kept::owner`.
static TRACKERS: AtomicU64 = AtomicU64::new(1);

impl Kept {
    /// A store write was queued.
    fn queue(&self) -> u64 {
        self.queued.send_modify(|n| *n += 1);
        self.seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// A queued store write was written, dropped for a newer, or given up.
    fn settle(&self) {
        self.queued.send_modify(|n| *n = n.saturating_sub(1));
    }
}

impl Shared {
    /// Where this worker's `rev`s start: its epoch, one above the last
    /// worker's as kept in state (or the minutes since 1970, when higher),
    /// times 2^24. `None` until it is read and the new one kept: no rev of
    /// an epoch another worker may have used goes out, and the next call
    /// tries again.
    async fn base(&self, host: &dyn Host) -> Option<u64> {
        let mut epoch = self.epoch.lock().await;
        if let Some(epoch) = *epoch {
            return Some(epoch << REV_BITS);
        }
        let kept = match state_get(host, EPOCH_SCOPE, EPOCH_KEY).await {
            Ok(value) => value.and_then(|v| v["epoch"].as_u64()).unwrap_or(0),
            Err(error) => {
                tracing::warn!(%error, "could not read the background epoch; trying again later");
                return None;
            }
        };
        let next = (kept + 1).max(now_ms() / 60_000);
        if let Err(error) = state_set(host, EPOCH_SCOPE, EPOCH_KEY, json!({"epoch": next})).await {
            tracing::warn!(%error, "could not keep the background epoch; trying again later");
            return None;
        }
        *epoch = Some(next);
        Some(next << REV_BITS)
    }

    /// What the trackers of `session_id` share to write the store.
    fn kept(&self, session_id: &str) -> Arc<Kept> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.retain(|_, k| k.strong_count() > 0);
        if let Some(k) = kept.get(session_id).and_then(Weak::upgrade) {
            return k;
        }
        let k = Arc::new(Kept::default());
        kept.insert(session_id.to_string(), Arc::downgrade(&k));
        k
    }

    fn gate(&self, session_id: &str) -> Arc<tokio::sync::Mutex<bool>> {
        let mut gates = self.gates.lock().unwrap_or_else(|e| e.into_inner());
        gates.entry(session_id.to_string()).or_default().clone()
    }
}

fn millis(d: Duration) -> u64 {
    d.as_millis() as u64
}

/// `text` cut to at most `max` bytes, at a character, with `…` when cut.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut cut = max.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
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
    /// The iii session whose transcript holds the call: the conversation's,
    /// or a sub-agent's.
    transcript_session_id: String,
    subagent_session_id: Option<String>,
    command: Option<String>,
    ws_url: Option<String>,
    description: Option<String>,
    state: State,
    /// Only for `exited`; `None` when Claude Code wrote `unknown`.
    exit_code: Option<i64>,
    /// Only for `stopped`: `user`, `agent` or `timeout`.
    stopped_by: Option<&'static str>,
    /// Why the last stop failed, until the state changes again.
    stop_error: Option<String>,
    /// Bumped on every change, kept with the item: a client applies a
    /// notice only when its `rev` is above the last it applied.
    rev: u64,
    /// Where this worker's `rev`s start: above every earlier worker's.
    base: u64,
    started_at_ms: u64,
    ended_at_ms: Option<u64>,
    deadline_ms: Option<u64>,
    stop_requested_at_ms: Option<u64>,
    last_line: Option<String>,
    event_count: u64,
    /// A shell's output generation: up each time the output shown so far
    /// is gone and it starts over (its file replaced or rewritten).
    output_gen: u64,
    /// The agent process that runs it.
    generation: u64,
    /// The agent process's tasks folders; `None`: no file is read.
    roots: Option<Arc<Roots>>,
    /// The working folder its file is in, or is thought to be.
    folder: Option<String>,
    /// The folder came from a path a result named, not from the formula:
    /// no other is looked for.
    named: bool,
    /// Its file was opened there: the folder is right.
    confirmed: bool,
    /// When other folders were last looked through for its file.
    searched: Option<Instant>,
    /// A path a result's text named, not checked yet.
    candidate: Option<PathBuf>,
    /// The file read so far.
    file_id: Option<FileId>,
    /// How far the file was read.
    offset: u64,
    /// The last bytes read, up to `CHECK_BYTES`.
    seen: Vec<u8>,
    /// Where the output read so far ends, as a file offset: what `read` serves.
    complete: u64,
    /// The line not ended yet, at most `LINE_CAP` bytes.
    line: Vec<u8>,
    /// The line not ended yet began before `line`: part of it was taken as
    /// output already, so it is no ending and no blank line.
    continued: bool,
    /// A blank line not taken as output yet: it may be the ending's.
    blank: bool,
    /// A shell's last output bytes, up to `complete`.
    tail: Vec<u8>,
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
    /// The worker asked for the stop, so a second stop waits for it.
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
                self.stopped_by.map_or(Value::Null, Value::from),
            );
        }
        v
    }

    /// The output `read` may serve: up to the line not ended yet, unless a
    /// blank line is held, since what follows it may be the ending.
    fn bytes(&self) -> u64 {
        if self.blank {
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

    /// Its file is still worth a read.
    fn wants_file(&self, now: Instant) -> bool {
        !self.file_done && (self.state.is_live() || self.ended.is_some_and(|at| now < at + DRAIN))
    }

    fn needs_reading(&self, now: Instant) -> bool {
        self.dirty || self.state.is_live() || self.wants_file(now)
    }

    fn job(&self, now: Instant) -> Option<Job> {
        if !self.wants_file(now) {
            return None;
        }
        // The formula's folder, unconfirmed after a while: look elsewhere
        // too, now and then.
        let search = !self.confirmed
            && !self.named
            && now >= self.started + FIND_AFTER
            && self.searched.is_none_or(|at| now >= at + FIND_AFTER);
        if self.folder.is_none() && self.candidate.is_none() && !search {
            return None;
        }
        Some(Job {
            id: self.id.clone(),
            roots: self.roots.clone()?,
            folder: self.folder.clone(),
            // Once its file was read, the folder is known.
            candidate: self.candidate.clone().filter(|_| !self.confirmed),
            search,
            offset: self.offset,
            file_id: self.file_id,
            check: self.seen.clone(),
        })
    }

    /// No ending and no output for `LOST_GRACE` after its deadline: it is
    /// not followed any more. Output after the deadline puts it off.
    fn overdue(&self, now: Instant) -> bool {
        self.deadline
            .is_some_and(|d| now >= d.max(self.grew) + LOST_GRACE)
    }

    /// The file is in `folder`: what was read elsewhere does not count.
    fn move_to(&mut self, folder: String) {
        if self.folder.as_deref() != Some(folder.as_str()) {
            self.folder = Some(folder);
            self.file_id = None;
            self.restart_at(0);
        }
    }

    /// What follows does not continue what was read: read from `start` on,
    /// with nothing of before kept but the events.
    fn restart_at(&mut self, start: u64) {
        self.rev = next_rev(self.rev, self.base);
        // A shell's output read so far is gone: observers are told, and a
        // new generation tells a viewer to drop what it read.
        if self.kind == Kind::Shell && (self.complete > 0 || self.last_line.is_some()) {
            self.last_line = None;
            self.dirty = true;
            self.output_gen += 1;
        }
        self.offset = start;
        self.complete = start;
        self.seen.clear();
        self.line.clear();
        self.continued = false;
        self.blank = false;
        self.tail.clear();
    }

    /// Takes a job's result; `state` when the file's ending was read now.
    fn apply(&mut self, done: Done, now: Instant) -> Option<&'static str> {
        if self.folder != done.folder || self.offset != done.offset {
            return None;
        }
        if self.confirmed || (done.candidate.is_some() && self.candidate == done.candidate) {
            self.candidate = None;
        }
        if done.searched {
            self.searched = Some(now);
        }
        // A named path wins over a folder its file was not opened in yet.
        if let Some(named) = done.named.filter(|_| !self.confirmed) {
            self.named = true;
            self.move_to(named);
        }
        let (folder, chunk) = done.read?;
        self.move_to(folder);
        // Only a file opened confirms the folder.
        self.confirmed = true;
        let chunk = chunk?;
        if chunk.start != self.offset || self.file_id.is_some_and(|k| Some(k) != chunk.file_id) {
            self.restart_at(chunk.start);
        }
        self.file_id = chunk.file_id;
        if chunk.data.is_empty() {
            return None;
        }
        self.grew = now;
        let mut seen = std::mem::take(&mut self.seen);
        seen.extend_from_slice(&chunk.data[chunk.data.len().saturating_sub(CHECK_BYTES)..]);
        self.seen = seen[seen.len().saturating_sub(CHECK_BYTES)..].to_vec();
        let eof = chunk.start + chunk.data.len() as u64 >= chunk.len;
        let ending = self.take(&chunk.data, eof)?;
        // An item TaskStop's result ended already only gets its last output.
        if !self.state.is_live() {
            return None;
        }
        match ending {
            Ending::Exited(code) => self.end(State::Exited, code),
            Ending::Killed => {
                let by = self.killed_by(now_ms());
                self.end(State::Stopped, None);
                self.stopped_by = by;
            }
        }
        Some("state")
    }

    /// Who a `[killed]` read at `now` came from. The file does not say, and
    /// Claude Code tells only the model why it killed a task: with no stop
    /// under way, a kill at the deadline is the timeout's, and any other
    /// says nothing (a monitor's output limit cannot be told from a stop).
    fn killed_by(&self, now: u64) -> Option<&'static str> {
        if self.state == State::Stopping {
            return Some(self.stopper());
        }
        self.deadline_ms
            .is_some_and(|d| now + millis(TIMEOUT_SLACK) >= d)
            .then_some("timeout")
    }

    /// Who asked for the stop under way.
    fn stopper(&self) -> &'static str {
        match self.stop_by_worker {
            true => "user",
            false => "agent",
        }
    }

    /// Takes `data`, read from the file at `self.offset`; `eof` when it
    /// reached the file's end. Returns the ending when it was read: the
    /// file's last line, after a blank line.
    fn take(&mut self, data: &[u8], eof: bool) -> Option<Ending> {
        if data.is_empty() {
            return None;
        }
        self.rev = next_rev(self.rev, self.base);
        self.offset += data.len() as u64;
        let mut rest = data;
        while let Some(at) = rest.iter().position(|&b| b == b'\n') {
            let mut line = std::mem::take(&mut self.line);
            line.extend_from_slice(&rest[..at]);
            rest = &rest[at + 1..];
            if std::mem::take(&mut self.continued) {
                self.finish_long(&line);
                continue;
            }
            if self.blank
                && eof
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
        if self.line.len() > LINE_CAP {
            // No ending is this long: what came so far is output.
            if std::mem::take(&mut self.blank) {
                self.commit(b"");
            }
            let part = std::mem::take(&mut self.line);
            self.long_part(&part);
            self.continued = true;
        }
        if self.kind == Kind::Shell && !self.blank && !self.line.is_empty() {
            let text = last_text(&self.line);
            self.set_last_line(&text);
        }
        None
    }

    /// One line of output, without its newline.
    fn commit(&mut self, line: &[u8]) {
        self.complete += line.len() as u64 + 1;
        self.dirty = true;
        match self.kind {
            Kind::Shell => {
                self.keep(line);
                self.keep(b"\n");
                if line.iter().any(|b| !b.is_ascii_whitespace()) {
                    let text = last_text(line);
                    self.set_last_line(&text);
                }
            }
            Kind::Monitor => self.event(line),
        }
    }

    /// The first part of a line longer than `LINE_CAP`.
    fn long_part(&mut self, part: &[u8]) {
        let first = !self.continued;
        self.complete += part.len() as u64;
        self.dirty = true;
        match self.kind {
            Kind::Shell => {
                self.keep(part);
                let text = last_text(part);
                self.set_last_line(&text);
            }
            // A monitor's event is the line's start, as Claude Code cuts it.
            Kind::Monitor if first => self.event(part),
            Kind::Monitor => {}
        }
    }

    /// The end of a line whose start was taken already, without its newline.
    fn finish_long(&mut self, rest: &[u8]) {
        self.complete += rest.len() as u64 + 1;
        self.dirty = true;
        if self.kind == Kind::Shell {
            self.keep(rest);
            self.keep(b"\n");
        }
    }

    /// Output bytes kept for `read` once the file is gone.
    /// Trimmed once it holds twice `KEEP_BYTES`, so a line costs no shift
    /// of the whole tail; `kept_tail` is the last `KEEP_BYTES`.
    fn keep(&mut self, bytes: &[u8]) {
        self.tail.extend_from_slice(bytes);
        if self.tail.len() > 2 * KEEP_BYTES {
            let cut = self.tail.len() - KEEP_BYTES;
            self.tail.drain(..cut);
        }
    }

    /// A shell's last output bytes `read` serves once the file is gone.
    fn kept_tail(&self) -> &[u8] {
        &self.tail[self.tail.len().saturating_sub(KEEP_BYTES)..]
    }

    fn event(&mut self, line: &[u8]) {
        let head = &line[..line.len().min(EVENT_CHARS * 4)];
        let (_, _, text) = whole_chars(head);
        let text = strip_escapes(&text);
        let (text, stderr) = match text.strip_prefix(STDERR_PREFIX) {
            Some(text) => (text, true),
            None => (text.as_str(), false),
        };
        let text = after_returns(text);
        if text.trim().is_empty() {
            return;
        }
        let text: String = text.chars().take(EVENT_CHARS).collect();
        self.set_last_line(&text);
        self.next_seq += 1;
        self.event_count += 1;
        let event = Event {
            seq: self.next_seq,
            at_ms: now_ms(),
            line: text,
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

    /// The last segment of a progress line that redraws itself with `\r`.
    /// With no escape sequences, and only what a progress line that
    /// redraws itself with `\r` shows last.
    fn set_last_line(&mut self, text: &str) {
        let text = strip_escapes(text);
        self.last_line = Some(single_line(after_returns(&text), LINE_CHARS));
    }

    fn end(&mut self, state: State, exit_code: Option<i64>) {
        self.rev = next_rev(self.rev, self.base);
        self.state = state;
        self.exit_code = exit_code;
        self.ended = Some(Instant::now());
        self.ended_at_ms = Some(now_ms());
        self.stop_asked = None;
        self.stop_error = None;
    }

    /// Asked to stop: it runs until it ends.
    fn begin_stop(&mut self) {
        self.rev = next_rev(self.rev, self.base);
        self.state = State::Stopping;
        self.stop_requested_at_ms = Some(now_ms());
        self.stop_error = None;
    }

    /// Running again after a stop that ended nothing, and why.
    fn resume(&mut self, error: String) {
        self.rev = next_rev(self.rev, self.base);
        self.state = State::Running;
        self.stop_asked = None;
        self.stop_requested_at_ms = None;
        self.stop_by_worker = false;
        self.stop_error = Some(error);
    }

    /// The output or events notice owed, once the last is old enough.
    fn notice_due(&self, now: Instant) -> Option<&'static str> {
        let due = self.last_notice.is_none_or(|at| now >= at + NOTICE_EVERY);
        (self.dirty && due).then_some(match self.kind {
            Kind::Shell => "output",
            Kind::Monitor => "events",
        })
    }

    /// The notice of a change: the item, and for a monitor its new events.
    fn notice(&mut self, session_id: &str, change: &str) -> Value {
        let mut v = self.json();
        v["session_id"] = json!(session_id);
        v["change"] = json!(change);
        v["now_ms"] = json!(now_ms());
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

/// The last segment of `text` with something in it, after its `\r`s.
fn after_returns(text: &str) -> &str {
    text.rsplit('\r')
        .find(|s| !s.trim().is_empty())
        .unwrap_or(text)
}

/// `text` without ANSI/VT escape sequences (ECMA-48): CSI, SGR's colors
/// among them; OSC, such as titles and links, and the other strings (DCS,
/// SOS, PM, APC) up to their BEL or ST; two- and three-character escapes;
/// and an ESC that begins none. A sequence the line cuts off goes too.
pub(crate) fn strip_escapes(text: &str) -> String {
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
                // nF: intermediates, then a final.
                Some(c) if in_range(c, '\x20', '\x2f') => {
                    while chars.next_if(|&c| in_range(c, '\x20', '\x2f')).is_some() {}
                    chars.next_if(|&c| in_range(c, '\x30', '\x7e'));
                }
                // Fp, Fe and Fs: one character.
                Some(c) if in_range(c, '\x30', '\x7e') => {
                    chars.next();
                }
                // A lone ESC.
                _ => {}
            },
            '\u{9b}' => skip_csi(&mut chars),
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => skip_string(&mut chars),
            c => out.push(c),
        }
    }
    out
}

/// A CSI's parameters and intermediates, then its final character.
fn skip_csi(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while chars.next_if(|&c| ('\x20'..='\x3f').contains(&c)).is_some() {}
    chars.next_if(|&c| ('\x40'..='\x7e').contains(&c));
}

/// A string sequence's body, up to its BEL, ESC \\ or ST.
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

/// The text of a line's last bytes, for `last_line`.
fn last_text(line: &[u8]) -> String {
    let from = line.len().saturating_sub(LAST_LINE_BYTES);
    whole_chars(&line[from..]).2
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
    roots: Option<Arc<Roots>>,
}

/// A tool call by its ACP session (`None`: the conversation's own) and its
/// id, which ACP makes unique within a session only.
type CallKey = (Option<String>, String);

#[derive(Default)]
struct Inner {
    items: Vec<Item>,
    /// Items the store holds that this worker has not seen.
    stored: Vec<Value>,
    /// The store was read. Until then nothing is written over it.
    loaded: bool,
    /// A change waits for the store's read to be written.
    unsaved: bool,
    /// When a read of the store last failed.
    load_failed: Option<Instant>,
    /// This worker's first `rev`, once a process attached.
    base: u64,
    next_n: [u32; 2],
    process: Option<Process>,
    generation: u64,
    calls: HashMap<CallKey, Seen>,
    order: VecDeque<CallKey>,
    /// The conversation's own tool calls with no final status yet, and when
    /// they began.
    open: HashMap<String, Instant>,
    polling: bool,
}

enum Out {
    Notice(Value),
    /// The items to keep, numbered: an older write never lands after a newer.
    Persist(u64, Value),
    /// The store's pointer from a sub-agent's session to the conversation.
    Link(String),
}

/// One conversation's background items.
pub(crate) struct Background {
    host: Arc<dyn Host>,
    session_id: String,
    shared: Arc<Shared>,
    kept: Arc<Kept>,
    /// This tracker's number.
    tracker: u64,
    inner: Mutex<Inner>,
    /// Bumped when an item is added or ends: the idle stop's hold changes.
    changes: watch::Sender<u64>,
    outbox: OnceLock<mpsc::UnboundedSender<Out>>,
    /// The sub-agent sessions whose pointer is written or on its way; one
    /// whose write failed leaves, so the next item writes it again.
    links: Arc<Mutex<HashSet<String>>>,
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

    /// The turn ended: a tool call it left with no final status gets none,
    /// so a stop no longer waits for it.
    pub(crate) fn turn_ended(&self) {
        self.background.lock().open.clear();
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        self.background.detach(self.generation);
    }
}

impl Background {
    pub(crate) fn new(
        host: Arc<dyn Host>,
        session_id: &str,
        shared: Arc<Shared>,
    ) -> Arc<Background> {
        Arc::new(Background {
            host,
            session_id: session_id.to_string(),
            kept: shared.kept(session_id),
            tracker: TRACKERS.fetch_add(1, Ordering::SeqCst),
            shared,
            inner: Mutex::default(),
            changes: watch::Sender::new(0),
            outbox: OnceLock::new(),
            links: Arc::default(),
        })
    }

    /// Marks `child` as linked; true when its pointer is to be written.
    fn link(&self, child: &str) -> bool {
        let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
        links.insert(child.to_string())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    /// Notices and store writes go out in order, from one task. Callers
    /// send while they hold the lock, so they go in the order of the
    /// changes. With no runtime (a drop at shutdown) they are dropped.
    fn send(&self, out: Vec<Out>) {
        if out.is_empty() {
            return;
        }
        let tx = self.outbox.get_or_init(|| {
            let (tx, rx) = mpsc::unbounded_channel();
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let writer = Writer {
                    host: self.host.clone(),
                    session_id: self.session_id.clone(),
                    links: self.links.clone(),
                    kept: self.kept.clone(),
                };
                runtime.spawn(writer.run(rx));
            }
            tx
        });
        for out in out {
            if let Err(mpsc::error::SendError(Out::Persist(..))) = tx.send(out) {
                self.kept.settle();
            }
        }
    }

    /// `send`, but no notice before the store was read: until then this
    /// worker has no epoch of its own, and an item may be one an earlier
    /// worker told with a higher rev. Each item is told once it is read.
    fn publish(&self, inner: &Inner, mut out: Vec<Out>) {
        if !inner.loaded {
            out.retain(|o| !matches!(o, Out::Notice(_)));
        }
        self.send(out);
    }

    /// Whether the store writes this conversation queued before it was
    /// made again are done, waiting a few seconds at most.
    async fn drained(&self) -> bool {
        let mut queued = self.kept.queued.subscribe();
        let done = timeout(DRAIN_WAIT, queued.wait_for(|n| *n == 0)).await;
        done.is_ok_and(|done| done.is_ok())
    }

    /// The store's value: every item that runs, then the newest ended.
    /// Before the store was read, nothing: the write would drop what it
    /// holds; it is written once the read succeeds.
    fn snapshot(&self, inner: &mut Inner) -> Option<Out> {
        if !inner.loaded {
            inner.unsaved = true;
            return None;
        }
        // Counted before the owner is checked: a tracker that takes the
        // store over meanwhile waits for this write, or fences it.
        let seq = self.kept.queue();
        if self.kept.owner.load(Ordering::SeqCst) != self.tracker {
            self.kept.settle();
            return None;
        }
        let mut items: Vec<Value> = inner.stored.clone();
        items.extend(inner.items.iter().map(Item::json));
        let value = json!({"session_id": self.session_id, "items": kept(items)});
        Some(Out::Persist(seq, value))
    }

    /// Reads the store until it succeeds: items an earlier worker kept, and
    /// the numbers to go on from. What they ran has no process any more: an
    /// item still running there is lost, told and kept so, unless the boot
    /// sweep did it first. A failed read is tried again later, and nothing
    /// is written over the store meanwhile.
    async fn load(&self) {
        if self.lock().loaded {
            return;
        }
        let gate = self.shared.gate(&self.session_id);
        let mut taken = gate.lock().await;
        // The boot sweep leaves this conversation's items to it from now on.
        *taken = true;
        if self.lock().loaded {
            return;
        }
        // The store is this tracker's from now on: a tracker this
        // conversation had before writes nothing more, and what it queued
        // is written before the store is read, or the read waits.
        self.kept.owner.store(self.tracker, Ordering::SeqCst);
        if !self.drained().await {
            tracing::warn!(session_id = %self.session_id, "an earlier tracker's background writes are not done; reading the store later");
            self.lock().load_failed = Some(Instant::now());
            return;
        }
        let Some(base) = self.shared.base(self.host.as_ref()).await else {
            self.lock().load_failed = Some(Instant::now());
            return;
        };
        let stored = match state_get(self.host.as_ref(), SCOPE, &self.session_id).await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(session_id = %self.session_id, %error, "could not read the background items; trying again later");
                self.lock().load_failed = Some(Instant::now());
                return;
            }
        };
        let mut items = stored_items(stored, &self.session_id);
        let lost = lose_stored(&mut items, now_ms(), base);
        let mut out = Vec::new();
        let mut inner = self.lock();
        if inner.loaded {
            return;
        }
        inner.loaded = true;
        inner.load_failed = None;
        inner.base = base;
        // What this worker followed before it could read the store moves to
        // its epoch, and is told now.
        let session_id = self.session_id.clone();
        for item in inner.items.iter_mut() {
            item.base = base;
            item.rev = next_rev(item.rev, base);
            let mut notice = item.notice(&session_id, "state");
            // A monitor's events of the notices not sent: its cursor tells a
            // reader what to fetch.
            if item.kind == Kind::Monitor {
                notice["next"] = json!(item.next_seq);
            }
            out.push(Out::Notice(notice));
        }
        if !inner.items.is_empty() {
            inner.unsaved = true;
        }
        // A pointer an earlier write may have missed is written again.
        let children: HashSet<String> = items
            .iter()
            .filter_map(|v| v["subagent_session_id"].as_str().map(str::to_string))
            .collect();
        for child in children {
            if self.link(&child) {
                out.push(Out::Link(child));
            }
        }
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
        for mut item in lost {
            if item["id"].as_str().is_some_and(|id| known.contains(id)) {
                continue;
            }
            item["session_id"] = json!(self.session_id);
            item["change"] = json!("state");
            item["now_ms"] = json!(now_ms());
            out.push(Out::Notice(item));
            inner.unsaved = true;
        }
        inner.stored = items;
        if std::mem::take(&mut inner.unsaved)
            && let Some(snapshot) = self.snapshot(&mut inner)
        {
            out.push(snapshot);
        }
        self.send(out);
        drop(inner);
        drop(taken);
    }

    /// Whether the store's read is due again after a failure.
    fn load_due(&self) -> bool {
        let inner = self.lock();
        !inner.loaded
            && inner
                .load_failed
                .is_none_or(|at| at.elapsed() >= LOAD_RETRY)
    }

    /// A new agent process of this conversation: its items follow it until
    /// the returned guard is dropped. `claude_dir` is where Claude Code keeps
    /// its temporary files for this process; `None` reads no file.
    pub(crate) async fn attach(
        self: &Arc<Self>,
        rpc: RpcClient,
        acp_session_id: &str,
        cwd: &str,
        claude_dir: Option<PathBuf>,
    ) -> Attached {
        self.load().await;
        let roots = claude_dir
            .and_then(|dir| Roots::new(dir, cwd, acp_session_id))
            .map(Arc::new);
        if roots.is_none() {
            tracing::debug!(session_id = %self.session_id, "no tasks folder to read for this agent process");
        }
        let mut inner = self.lock();
        inner.generation += 1;
        let generation = inner.generation;
        inner.process = Some(Process {
            rpc,
            acp_session_id: acp_session_id.to_string(),
            generation,
            roots,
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
    fn detach(self: &Arc<Self>, generation: u64) {
        let live = {
            let mut inner = self.lock();
            if inner
                .process
                .as_ref()
                .is_some_and(|p| p.generation == generation)
            {
                inner.process = None;
                inner.open.clear();
            }
            inner
                .items
                .iter()
                .any(|i| i.generation == generation && i.state.is_live())
        };
        if !live {
            return;
        }
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                let background = self.clone();
                runtime.spawn(async move {
                    background.pass(Some(generation)).await;
                    background.lose(generation);
                });
            }
            Err(_) => self.lose(generation),
        }
    }

    /// What `generation` still runs is lost.
    fn lose(&self, generation: u64) {
        let mut out = Vec::new();
        let mut inner = self.lock();
        let mut changed = false;
        for item in inner
            .items
            .iter_mut()
            .filter(|i| i.generation == generation && i.state.is_live())
        {
            item.end(State::Lost, None);
            item.file_done = true;
            out.push(Out::Notice(item.notice(&self.session_id, "state")));
            changed = true;
        }
        if changed {
            out.extend(self.snapshot(&mut inner));
        }
        self.publish(&inner, out);
        drop(inner);
        if changed {
            self.bump();
        }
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
        let key: CallKey = (child.clone(), call_id.to_string());
        if !inner.calls.contains_key(&key) {
            if !tracked {
                return;
            }
            if inner.order.len() == CALLS_KEPT
                && let Some(old) = inner.order.pop_front()
            {
                inner.calls.remove(&old);
            }
            inner.order.push_back(key.clone());
        }
        let seen = inner.calls.entry(key).or_default();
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
        let completed = status == Some("completed");
        let changed = match tool {
            Some(Tool::Shell) => {
                let hook = response
                    .and_then(|r| r.get("backgroundTaskId"))
                    .and_then(Value::as_str);
                let mut changed = false;
                if let Some(task) = hook {
                    changed |= self.add(
                        &mut inner,
                        &mut out,
                        Kind::Shell,
                        task,
                        None,
                        &call,
                        response,
                    );
                }
                // The text alone makes an item only for a call that asked
                // for the background: a foreground command's output may read
                // like the notice. The hook's item takes the path it names.
                let notice = completed
                    .then(|| text.as_deref().and_then(shell_notice))
                    .flatten();
                if let Some((task, named)) = notice {
                    let asked =
                        input.get("run_in_background").and_then(Value::as_bool) == Some(true);
                    let transcript = call.child.map_or_else(
                        || self.session_id.clone(),
                        |child| child_session_id(&self.session_id, child),
                    );
                    let known = inner.items.iter().any(|i| {
                        i.id == task
                            && i.tool_call_id == call_id
                            && i.transcript_session_id == transcript
                    });
                    if asked || known {
                        changed |= self.add(
                            &mut inner,
                            &mut out,
                            Kind::Shell,
                            &task,
                            named,
                            &call,
                            response,
                        );
                    }
                }
                changed
            }
            Some(Tool::Monitor) => {
                let task = response
                    .and_then(|r| r.get("taskId"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let notice = completed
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
                        completed
                            .then(|| text.as_deref().and_then(stopped_notice))
                            .flatten()
                    });
                if let Some(task) = stopped {
                    self.stopped(&mut inner, &mut out, &task)
                } else if status == Some("failed") {
                    if let Some(task) = target {
                        let why = text.as_deref().unwrap_or_default();
                        self.stop_failed(&mut inner, &mut out, &task, why);
                    }
                    false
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
            out.extend(self.snapshot(&mut inner));
        }
        let now = Instant::now();
        let waiting = !inner.loaded && (inner.unsaved || !inner.items.is_empty());
        let reading = waiting || inner.items.iter().any(|i| i.needs_reading(now));
        if !inner.polling && reading {
            inner.polling = true;
            let weak = Arc::downgrade(self);
            tokio::spawn(async move {
                loop {
                    sleep(POLL).await;
                    let Some(background) = weak.upgrade() else {
                        return;
                    };
                    if !background.pass(None).await {
                        return;
                    }
                }
            });
        }
        self.publish(&inner, out);
        drop(inner);
        if changed {
            self.bump();
        }
    }

    /// A new item, or a path named for a known one. True when an item was added.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &self,
        inner: &mut Inner,
        out: &mut Vec<Out>,
        kind: Kind,
        task: &str,
        named: Option<PathBuf>,
        call: &Call,
        response: Option<&Value>,
    ) -> bool {
        if !valid_task_id(task) {
            tracing::debug!(session_id = %self.session_id, "ignored a background task id that is not letters and digits");
            return false;
        }
        let Some(process) = inner.process.as_ref() else {
            return false;
        };
        let (generation, roots) = (process.generation, process.roots.clone());
        if let Some(item) = inner.items.iter_mut().find(|i| i.id == task) {
            if named.is_some() && !item.confirmed && item.wants_file(Instant::now()) {
                item.candidate = named;
            }
            return false;
        }
        let live = inner.items.iter().filter(|i| i.state.is_live()).count();
        if live >= MAX_LIVE {
            tracing::warn!(session_id = %self.session_id, %task, "{MAX_LIVE} background tasks already run in this conversation; this one is not followed");
            return false;
        }
        let input = call.input;
        let text = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| clip(s, TEXT_CAP))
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
        // The same task kept by an earlier worker (a replayed call) goes on
        // from its `rev`, so no `rev` is used twice.
        let base = inner.base;
        let rev = next_rev(
            inner
                .stored
                .iter()
                .filter(|v| v["id"] == task)
                .filter_map(|v| v["rev"].as_u64())
                .max()
                .unwrap_or(0),
            base,
        );
        let folder = roots.as_ref().map(|roots| roots.formula.clone());
        let subagent_session_id = call
            .child
            .map(|child| child_session_id(&self.session_id, child));
        if let Some(child) = &subagent_session_id
            && self.link(child)
        {
            out.push(Out::Link(child.clone()));
        }
        let mut item = Item {
            id: task.to_string(),
            kind,
            n,
            tool_call_id: call.id.to_string(),
            transcript_session_id: subagent_session_id
                .clone()
                .unwrap_or_else(|| self.session_id.clone()),
            subagent_session_id,
            command: text(input.get("command")),
            ws_url: text(input.pointer("/ws/url")),
            description: text(input.get("description")),
            state: State::Running,
            exit_code: None,
            stopped_by: None,
            stop_error: None,
            rev,
            base,
            started_at_ms,
            ended_at_ms: None,
            deadline_ms: deadline.map(|d| started_at_ms + millis(d)),
            stop_requested_at_ms: None,
            last_line: None,
            event_count: 0,
            output_gen: 0,
            generation,
            roots,
            folder,
            named: false,
            confirmed: false,
            searched: None,
            candidate: named,
            file_id: None,
            offset: 0,
            seen: Vec::new(),
            complete: 0,
            line: Vec::new(),
            continued: false,
            blank: false,
            tail: Vec::new(),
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
        item.begin_stop();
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
        let by = item.stopper();
        item.end(State::Stopped, None);
        item.stopped_by = Some(by);
        out.push(Out::Notice(item.notice(&self.session_id, "state")));
        true
    }

    /// A TaskStop for `task` failed, whoever asked for it: the item runs on,
    /// and the notice says why.
    fn stop_failed(&self, inner: &mut Inner, out: &mut Vec<Out>, task: &str, why: &str) {
        let Some(item) = inner.items.iter_mut().find(|i| i.id == task) else {
            return;
        };
        if item.state != State::Stopping {
            return;
        }
        let why = single_line(why, STOP_ERROR_CHARS);
        item.resume(format!("TaskStop failed: {why}"));
        out.push(Out::Notice(item.notice(&self.session_id, "state")));
    }

    /// Reads what the items' files added, off the lock, then applies it. A
    /// pass for `only` (a process that went away) reads that process's
    /// items and checks nothing else. Returns whether a poller still has
    /// work, and ends the poller's run when not.
    async fn pass(&self, only: Option<u64>) -> bool {
        if only.is_none() && self.load_due() {
            self.load().await;
        }
        let of = |item: &Item| only.is_none_or(|g| item.generation == g);
        let jobs: Vec<Job> = {
            let now = Instant::now();
            let inner = self.lock();
            inner
                .items
                .iter()
                .filter(|i| of(i))
                .filter_map(|i| i.job(now))
                .collect()
        };
        let done: Vec<Done> = match jobs.is_empty() {
            true => Vec::new(),
            false => tokio::task::spawn_blocking(move || jobs.into_iter().map(work).collect())
                .await
                .unwrap_or_default(),
        };
        let mut done: HashMap<String, Done> = done.into_iter().map(|d| (d.id.clone(), d)).collect();
        let now = Instant::now();
        let mut out = Vec::new();
        let mut inner = self.lock();
        let mut ended = false;
        for item in inner
            .items
            .iter_mut()
            .filter(|i| of(i) && i.needs_reading(now))
        {
            let was_live = item.state.is_live();
            let change = done.remove(&item.id).and_then(|d| item.apply(d, now));
            if let Some(change) = change.or_else(|| item.notice_due(now)) {
                out.push(Out::Notice(item.notice(&self.session_id, change)));
            }
            if only.is_none() {
                if item.state == State::Stopping
                    && item.stop_asked.is_some_and(|at| now >= at + STOP_WAIT)
                {
                    item.resume(format!(
                        "Nothing ended it within {} s of the stop.",
                        STOP_WAIT.as_secs()
                    ));
                    out.push(Out::Notice(item.notice(&self.session_id, "state")));
                }
                if item.state.is_live() && item.overdue(now) {
                    item.end(State::Lost, None);
                    item.file_done = true;
                    out.push(Out::Notice(item.notice(&self.session_id, "state")));
                }
            }
            ended |= was_live && !item.state.is_live();
        }
        // Items while the store is not read yet keep the poller, which reads
        // it again.
        let waiting = !inner.loaded && (inner.unsaved || !inner.items.is_empty());
        let more = waiting || inner.items.iter().any(|i| i.needs_reading(now));
        if only.is_none() && !more {
            inner.polling = false;
        }
        if ended {
            out.extend(self.snapshot(&mut inner));
        }
        self.publish(&inner, out);
        drop(inner);
        if ended {
            self.bump();
        }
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
    /// with `all` every item known; the store's count as this worker's do.
    /// With `only`, those whose call is in that sub-agent's transcript.
    pub(crate) async fn list(&self, all: bool, only: Option<&str>) -> Vec<Value> {
        if all {
            self.load().await;
        }
        let inner = self.lock();
        let mut items: Vec<Value> = inner
            .items
            .iter()
            .filter(|i| only.is_none_or(|t| i.transcript_session_id == t))
            .map(Item::json)
            .collect();
        items.extend(
            inner
                .stored
                .iter()
                .filter(|v| only.is_none_or(|t| transcript_of(v, &self.session_id) == t))
                .cloned(),
        );
        drop(inner);
        listed(items, all, now_ms())
    }

    /// Whether `session_id` is a sub-agent's transcript with items here.
    fn has_transcript(&self, session_id: &str) -> bool {
        let inner = self.lock();
        inner
            .items
            .iter()
            .any(|i| i.transcript_session_id == session_id)
            || inner
                .stored
                .iter()
                .any(|v| transcript_of(v, &self.session_id) == session_id)
    }

    /// Part of an item's output: bytes of a shell, events of a monitor.
    pub(crate) async fn read(
        &self,
        id: &str,
        after: Option<u64>,
        limit: Option<u64>,
        only: Option<&str>,
    ) -> Result<Value, String> {
        let (mut answer, plan) = self.plan_read(id, after, limit, only)?;
        let Some(plan) = plan else {
            return Ok(answer);
        };
        let ShellRead {
            file,
            tail,
            complete,
            end,
            asked,
            limit,
        } = plan;
        let to = (asked + limit).min(end);
        let from_file = match file {
            Some(at) => tokio::task::spawn_blocking(move || read_range(&at, asked, to))
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let part = from_file.unwrap_or_else(|| from_tail(&tail, complete, asked, limit));
        answer["from"] = json!(part.from);
        answer["next"] = json!(part.next);
        answer["text"] = json!(part.text);
        answer["more"] = json!(part.next < end);
        answer["truncated"] = json!(part.cut || (after.is_none() && part.from > 0));
        Ok(answer)
    }

    /// Under the lock: a monitor's whole answer, or what a shell's read needs.
    fn plan_read(
        &self,
        id: &str,
        after: Option<u64>,
        limit: Option<u64>,
        only: Option<&str>,
    ) -> Result<(Value, Option<ShellRead>), String> {
        let inner = self.lock();
        let Some(item) = find(&inner.items, id, only) else {
            return Err(no_item(id, self.is_stored(&inner, id, only)));
        };
        let mut answer =
            json!({"id": item.id, "kind": item.kind.as_str(), "state": item.state.as_str()});
        let of = item.json();
        for key in ["exit_code", "stopped_by", "stop_error", "rev", "output_gen"] {
            if let Some(value) = of.get(key) {
                answer[key] = value.clone();
            }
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
            // Events were dropped between `after` and the first kept.
            answer["truncated"] = json!(after < first.saturating_sub(1));
            return Ok((answer, None));
        }
        let end = item.bytes();
        let limit = limit.unwrap_or(READ_DEFAULT).clamp(1, READ_MAX);
        let plan = ShellRead {
            // Only the file this worker read, as it read it.
            file: match (&item.roots, &item.folder, item.file_id) {
                (Some(roots), Some(folder), Some(known)) if item.confirmed => Some(FileAt {
                    roots: roots.clone(),
                    folder: folder.clone(),
                    id: item.id.clone(),
                    known,
                }),
                _ => None,
            },
            tail: item.kept_tail().to_vec(),
            complete: item.complete,
            end,
            asked: after.unwrap_or_else(|| end.saturating_sub(limit)).min(end),
            limit,
        };
        Ok((answer, Some(plan)))
    }

    /// Asks the agent to stop `id` with TaskStop (D7). The item reads
    /// `stopping` until its file ends or TaskStop's result says so; a failed
    /// TaskStop or a steer the agent refuses gives it back as `running` with
    /// `stop_error`, and so does no end in 2 min.
    pub(crate) async fn stop(
        self: &Arc<Self>,
        id: &str,
        only: Option<&str>,
    ) -> Result<Value, String> {
        let mut out = Vec::new();
        let (rpc, acp_session_id, generation, text) = {
            let mut inner = self.lock();
            let process = inner
                .process
                .as_ref()
                .map(|p| (p.rpc.clone(), p.acp_session_id.clone(), p.generation));
            let Some(item) = find(&inner.items, id, only) else {
                return Err(no_item(id, self.is_stored(&inner, id, only)));
            };
            match item.state {
                State::Running => {}
                // The worker's own stop is on its way.
                State::Stopping if item.stop_by_worker => {
                    return Ok(json!({"id": id, "state": "stopping", "via": "pending"}));
                }
                // A TaskStop the agent began by itself: the person's stop is sent too.
                State::Stopping => {}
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
            self.publish(&inner, std::mem::take(&mut out));
            (rpc, acp_session_id, generation, text)
        };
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
        item.resume(single_line(error, STOP_ERROR_CHARS));
        let notice = item.notice(&self.session_id, "state");
        self.publish(&inner, vec![Out::Notice(notice)]);
    }

    fn is_stored(&self, inner: &Inner, id: &str, only: Option<&str>) -> bool {
        inner
            .stored
            .iter()
            .any(|v| v["id"] == id && only.is_none_or(|t| transcript_of(v, &self.session_id) == t))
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

/// A conversation's writer: its notices and store writes, in the order
/// sent.
struct Writer {
    host: Arc<dyn Host>,
    session_id: String,
    links: Arc<Mutex<HashSet<String>>>,
    kept: Arc<Kept>,
}

enum Step {
    Got(Out),
    Closed,
    Retry,
}

/// When a failed store write is tried again: notices meanwhile do not put
/// it off.
struct Retry {
    wait: Duration,
    at: Instant,
}

impl Default for Retry {
    fn default() -> Retry {
        Retry {
            wait: WRITE_RETRY_FIRST,
            at: Instant::now(),
        }
    }
}

impl Retry {
    fn failed(&mut self) {
        self.at = Instant::now() + self.wait;
        self.wait = (self.wait * 2).min(WRITE_RETRY_MAX);
    }
}

impl Writer {
    /// A store write that fails waits and is tried again, until a newer one
    /// replaces it (a few times more once the conversation is gone). A
    /// pointer whose write failed is given up, so the next item of that
    /// sub-agent writes it again.
    async fn run(self, mut rx: mpsc::UnboundedReceiver<Out>) {
        let mut pending: Option<(u64, Value)> = None;
        let mut retry = Retry::default();
        let mut open = true;
        let mut tries_left = WRITE_TRIES_AFTER_CLOSE;
        loop {
            let step = match (&pending, open) {
                (None, false) => break,
                (None, true) => rx.recv().await.map_or(Step::Closed, Step::Got),
                (Some(_), true) => tokio::select! {
                    out = rx.recv() => out.map_or(Step::Closed, Step::Got),
                    () = sleep_until(retry.at) => Step::Retry,
                },
                (Some(_), false) => {
                    if tries_left == 0 {
                        tracing::warn!(session_id = %self.session_id, "gave up keeping the background items");
                        pending = None;
                        self.kept.settle();
                        continue;
                    }
                    tries_left -= 1;
                    sleep_until(retry.at).await;
                    Step::Retry
                }
            };
            match step {
                Step::Closed => open = false,
                Step::Retry => pending = self.write(pending.take(), &mut retry).await,
                Step::Got(Out::Notice(payload)) => self.host.emit(ON_CHANGED_FN, payload).await,
                Step::Got(Out::Link(child)) => self.link(child).await,
                Step::Got(Out::Persist(seq, value)) => {
                    // A newer one replaces the one waiting.
                    if pending.take().is_some() {
                        self.kept.settle();
                    }
                    retry = Retry::default();
                    pending = self.write(Some((seq, value)), &mut retry).await;
                }
            }
        }
    }

    /// Writes `pending` unless a newer one was written; what failed, to try
    /// again at `retry.at`.
    async fn write(
        &self,
        pending: Option<(u64, Value)>,
        retry: &mut Retry,
    ) -> Option<(u64, Value)> {
        let (seq, value) = pending?;
        let mut written = self.kept.written.lock().await;
        if seq <= *written {
            self.kept.settle();
            return None;
        }
        match state_set(self.host.as_ref(), SCOPE, &self.session_id, value.clone()).await {
            Ok(()) => {
                *written = seq;
                self.kept.settle();
                None
            }
            Err(error) => {
                tracing::warn!(session_id = %self.session_id, %error, "could not keep the background items; trying again");
                retry.failed();
                Some((seq, value))
            }
        }
    }

    async fn link(&self, child: String) {
        let link = json!({"session_id": child, "root_session_id": self.session_id});
        if let Err(error) = state_set(self.host.as_ref(), SCOPE, &child, link).await {
            tracing::warn!(session_id = %self.session_id, %error, "could not keep a sub-agent's background link");
            let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
            links.remove(&child);
        }
    }
}

/// The item `id`, of the sub-agent transcript `only` when given.
fn find<'a>(items: &'a [Item], id: &str, only: Option<&str>) -> Option<&'a Item> {
    items
        .iter()
        .find(|i| i.id == id && only.is_none_or(|t| i.transcript_session_id == t))
}

/// The session whose transcript holds a kept item's call.
fn transcript_of<'a>(item: &'a Value, root: &'a str) -> &'a str {
    item["transcript_session_id"]
        .as_str()
        .or(item["subagent_session_id"].as_str())
        .unwrap_or(root)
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
    let id = single_line(id, TASK_ID_MAX);
    match stored {
        true => format!(
            "The background task {id} ended before acp-client last started; only list knows it."
        ),
        false => format!("This conversation has no background task {id}."),
    }
}

/// What a shell's `read` needs, taken under the lock.
struct ShellRead {
    file: Option<FileAt>,
    tail: Vec<u8>,
    complete: u64,
    /// What `read` may serve ends here.
    end: u64,
    asked: u64,
    limit: u64,
}

/// Part of a shell's output.
#[derive(Debug, PartialEq)]
struct Part {
    from: u64,
    /// `from` plus the bytes the text came from.
    next: u64,
    text: String,
    /// Bytes before `from` that were asked for are not served any more.
    cut: bool,
}

/// The file this worker read for an item, and which file it was.
struct FileAt {
    roots: Arc<Roots>,
    folder: String,
    id: String,
    known: FileId,
}

/// `[from, to)` of the file this worker read, cut to whole characters;
/// `None` when it is gone, replaced or shorter.
fn read_range(at: &FileAt, from: u64, to: u64) -> Option<Part> {
    let (mut file, meta) = open_output(&at.roots, &at.folder, &at.id)?;
    if file_id(&meta) != Some(at.known) || meta.len() < to {
        return None;
    }
    let data = read_span(&mut file, from, to - from)?;
    let (skip, used, text) = whole_chars(&data);
    let from = from + skip as u64;
    Some(Part {
        from,
        next: from + used as u64,
        text,
        cut: false,
    })
}

/// `len` bytes of `file` from `from`; `None` when it holds fewer by then
/// (it shrank after its length was read), so the kept tail serves instead.
fn read_span(file: &mut File, from: u64, len: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut data = Vec::with_capacity(len as usize);
    file.take(len).read_to_end(&mut data).ok()?;
    (data.len() as u64 == len).then_some(data)
}

/// What the kept bytes hold of `[asked, asked + limit)`; they end at `end`.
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

/// `data` without a broken character at either end: the bytes dropped at the
/// start, the bytes the text comes from, and the text (an invalid byte
/// inside reads as U+FFFD).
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

/// How many bytes at the end of `data` start a character that is not complete.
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

/// The items a stored value of the conversation `root` keeps, each with
/// its transcript's session.
fn stored_items(stored: Option<Value>, root: &str) -> Vec<Value> {
    let items = stored
        .and_then(|v| v.get("items").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    items
        .into_iter()
        .filter(|v| v["id"].is_string())
        .map(|mut v| {
            if !v["transcript_session_id"].is_string() {
                v["transcript_session_id"] = json!(transcript_of(&v, root).to_string());
            }
            v
        })
        .collect()
}

fn is_live(item: &Value) -> bool {
    matches!(item["state"].as_str(), Some("running" | "stopping"))
}

fn started_at(item: &Value) -> u64 {
    item["started_at_ms"].as_u64().unwrap_or(0)
}

/// The items the store keeps: every one that runs, so none is left
/// `running` there for good, then the newest ended, up to 50 in all;
/// oldest first.
fn kept(items: Vec<Value>) -> Vec<Value> {
    let (mut live, mut ended): (Vec<Value>, Vec<Value>) = items.into_iter().partition(is_live);
    ended.sort_by_key(started_at);
    let room = STORED_ITEMS.saturating_sub(live.len());
    live.extend(ended.split_off(ended.len().saturating_sub(room)));
    live.sort_by_key(started_at);
    live
}

/// The stored items that were running when their worker stopped are lost.
/// Returns the ones that changed.
fn lose_stored(items: &mut [Value], now: u64, base: u64) -> Vec<Value> {
    let mut changed = Vec::new();
    for item in items.iter_mut() {
        if is_live(item) {
            item["rev"] = json!(next_rev(item["rev"].as_u64().unwrap_or(0), base));
            item["state"] = json!("lost");
            item["ended_at_ms"] = json!(now);
            if let Some(o) = item.as_object_mut() {
                o.remove("stop_requested_at_ms");
                o.remove("stop_error");
            }
            changed.push(item.clone());
        }
    }
    changed
}

/// `items` for `list`: what runs, and what ended in the last minute, unless
/// `all`; oldest first.
fn listed(mut items: Vec<Value>, all: bool, now: u64) -> Vec<Value> {
    if !all {
        items.retain(|v| {
            is_live(v)
                || v["ended_at_ms"]
                    .as_u64()
                    .is_some_and(|at| at + ENDED_LISTED_MS >= now)
        });
    }
    items.sort_by_key(started_at);
    items
}

/// At boot: the items an earlier worker left running are lost, since their
/// agent processes went with it. Each gets a `state` notice once an observer
/// is known, or after a few seconds, so an open client sees the change.
///
/// It runs on its own, off the turns' settling: a conversation that starts
/// meanwhile reads its stored items itself, under the same per-conversation
/// gate, and the sweep then leaves them, so neither writes over the other.
pub(crate) async fn sweep(host: Arc<dyn Host>, shared: Arc<Shared>) {
    // Nothing is told or kept with a rev before this worker has an epoch.
    let mut wait = WRITE_RETRY_FIRST;
    let mut tries = SWEEP_TRIES;
    let base = loop {
        if let Some(base) = shared.base(host.as_ref()).await {
            break base;
        }
        tries -= 1;
        if tries == 0 {
            tracing::warn!(
                "no background epoch; the items a stopped worker left running are settled when their conversations start"
            );
            return;
        }
        sleep(wait).await;
        wait = (wait * 2).min(WRITE_RETRY_MAX);
    };
    let values = match state_list(host.as_ref(), SCOPE).await {
        Ok(values) => values,
        Err(error) => {
            tracing::warn!(%error, "could not read the background items to settle them");
            return;
        }
    };
    let now = now_ms();
    let mut notices = Vec::new();
    for mut value in values {
        let Some(session_id) = value["session_id"].as_str().map(str::to_string) else {
            continue;
        };
        let Some(items) = value.get_mut("items").and_then(Value::as_array_mut) else {
            continue;
        };
        let gate = shared.gate(&session_id);
        let taken = gate.lock().await;
        if *taken {
            continue;
        }
        let changed = lose_stored(items, now, base);
        if changed.is_empty() {
            continue;
        }
        if let Err(error) = state_set(host.as_ref(), SCOPE, &session_id, value).await {
            tracing::warn!(%session_id, %error, "could not settle the background items");
        }
        drop(taken);
        for mut item in stored_items(Some(json!({"items": changed})), &session_id) {
            item["session_id"] = json!(session_id);
            item["change"] = json!("state");
            notices.push(item);
        }
    }
    if notices.is_empty() {
        return;
    }
    tokio::spawn(async move {
        host.wait_observed(ON_CHANGED_FN, OBSERVERS_WAIT).await;
        for mut notice in notices {
            notice["now_ms"] = json!(now_ms());
            host.emit(ON_CHANGED_FN, notice).await;
        }
    });
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// The iii session of the conversation, or of a sub-agent in it: then
    /// only the items whose call is in that sub-agent's transcript.
    pub session_id: String,
    /// Every item known, the ended ones too; default: what runs, and what
    /// ended in the last minute.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadRequest {
    /// The conversation's iii session, or the sub-agent's whose transcript
    /// holds the item.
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
    /// The conversation's iii session, or the sub-agent's whose transcript
    /// holds the item.
    pub session_id: String,
    /// The task id.
    pub id: String,
}

/// The JSON Schema of `T`, as the functions register it.
pub fn format<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("a schema serializes")
}

/// The answers of `list`, `read` and `stop` and the `on-changed` notice, for
/// the schemas the functions register. The answers are built as JSON
/// (`Item::json`, `plan_read`, `Item::notice`); the tests check each answer
/// against these.
pub mod shape {
    #![allow(dead_code)]

    use schemars::JsonSchema;

    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum Kind {
        Shell,
        Monitor,
    }

    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum State {
        Running,
        /// Asked to stop; it still runs.
        Stopping,
        Exited,
        Stopped,
        /// No longer followed: its agent process went away, or its file
        /// never ended.
        Lost,
    }

    /// Who stopped it; `timeout` is inferred from the deadline.
    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum StoppedBy {
        User,
        Agent,
        Timeout,
    }

    /// A background shell or monitor, as `list` answers it.
    #[derive(JsonSchema)]
    pub struct Item {
        /// Claude Code's task id.
        pub id: String,
        pub kind: Kind,
        /// Numbers the conversation's shells and its monitors apart (shell
        /// 1, monitor 1).
        pub n: u32,
        /// The Bash or Monitor call that started it.
        pub tool_call_id: String,
        /// The iii session whose transcript holds that call: the
        /// conversation's, or a sub-agent's.
        pub transcript_session_id: String,
        /// The sub-agent's iii session, when a sub-agent started it.
        pub subagent_session_id: Option<String>,
        /// Cut to 2 KiB.
        pub command: Option<String>,
        /// A WebSocket monitor's address, cut to 2 KiB.
        pub ws_url: Option<String>,
        /// Cut to 2 KiB.
        pub description: Option<String>,
        pub state: State,
        /// Only when `exited`; null when Claude Code wrote `unknown`.
        pub exit_code: Option<i64>,
        /// Only when `stopped`; null when nothing says why.
        pub stopped_by: Option<StoppedBy>,
        /// Why the last stop failed, until the state changes again.
        pub stop_error: Option<String>,
        pub started_at_ms: u64,
        pub ended_at_ms: Option<u64>,
        /// When Claude Code stops it: a shell's `timeout`, a monitor's
        /// `timeoutMs`; a persistent monitor has none.
        pub deadline_ms: Option<u64>,
        pub stop_requested_at_ms: Option<u64>,
        /// The last line of output, or a monitor's last event, without
        /// terminal escapes.
        pub last_line: Option<String>,
        /// The output `read` can serve so far.
        pub bytes: u64,
        /// Monitors only: the events so far.
        pub event_count: Option<u64>,
        /// Up on every change of the item, kept across restarts: apply a
        /// notice only when its `rev` is above the last applied.
        pub rev: u64,
        /// Shells only: up each time the output starts over (its file
        /// replaced or rewritten); a viewer that read output drops it and
        /// reads again from the start when it changes.
        pub output_gen: Option<u64>,
    }

    /// `acp-client::background::list`'s answer.
    #[derive(JsonSchema)]
    pub struct ListAnswer {
        /// Oldest first.
        pub items: Vec<Item>,
        /// The worker's clock.
        pub now_ms: u64,
    }

    /// A monitor's event.
    #[derive(JsonSchema)]
    pub struct Event {
        pub seq: u64,
        pub at_ms: u64,
        /// At most 500 characters, without terminal escapes.
        pub line: String,
        /// Present, and true, for a line Claude Code marked `[stderr]`.
        pub stderr: Option<bool>,
    }

    /// What every `read` answer starts with.
    #[derive(JsonSchema)]
    pub struct ReadHead {
        pub id: String,
        pub kind: Kind,
        pub state: State,
        pub exit_code: Option<i64>,
        pub stopped_by: Option<StoppedBy>,
        pub stop_error: Option<String>,
        pub rev: u64,
    }

    /// A shell's output from the byte offset `from` to `next`.
    #[derive(JsonSchema)]
    pub struct ShellRead {
        #[serde(flatten)]
        pub head: ReadHead,
        /// The output's generation, as on the item: offsets of another
        /// generation are of output that is gone.
        pub output_gen: u64,
        pub from: u64,
        /// Read on from here.
        pub next: u64,
        /// As the command wrote it, escapes included.
        pub text: String,
        /// More output after `next`.
        pub more: bool,
        /// Output before `from` was not served.
        pub truncated: bool,
    }

    /// A monitor's events after the `seq` asked for.
    #[derive(JsonSchema)]
    pub struct MonitorRead {
        #[serde(flatten)]
        pub head: ReadHead,
        pub events: Vec<Event>,
        /// The last event's `seq`: read on after it.
        pub next: u64,
        /// More events after `next`.
        pub more: bool,
        /// Events before the first served are no longer kept.
        pub truncated: bool,
    }

    /// `acp-client::background::read`'s answer.
    #[derive(JsonSchema)]
    #[serde(untagged)]
    pub enum ReadAnswer {
        Shell(ShellRead),
        Monitor(MonitorRead),
    }

    /// The answer of a stop is always `stopping`.
    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum Stopping {
        Stopping,
    }

    /// How the stop reached the agent.
    #[derive(JsonSchema)]
    #[serde(rename_all = "snake_case")]
    pub enum Via {
        /// Added to the running turn.
        Steering,
        /// A short turn of its own.
        Turn,
        /// After the tool call that runs now.
        AfterCall,
        /// A stop asked before is still on its way.
        Pending,
    }

    /// `acp-client::background::stop`'s answer.
    #[derive(JsonSchema)]
    pub struct StopAnswer {
        pub id: String,
        pub state: Stopping,
        pub via: Via,
    }

    #[derive(JsonSchema)]
    #[serde(rename_all = "lowercase")]
    pub enum Change {
        Added,
        Output,
        Events,
        State,
    }

    /// `acp-client::background::on-changed`'s payload: the item as `list`
    /// answers it, and what changed.
    #[derive(JsonSchema)]
    pub struct Notice {
        #[serde(flatten)]
        pub item: Item,
        /// The conversation's iii session.
        pub session_id: String,
        pub change: Change,
        /// The worker's clock.
        pub now_ms: u64,
        /// A monitor's new events, at most 20.
        pub events: Option<Vec<Event>>,
        /// With `events`: the last event's `seq`.
        pub next: Option<u64>,
    }
}

/// What a request's `session_id` names.
enum Target {
    /// A conversation the worker holds; with a sub-agent's session, only
    /// that transcript's items.
    Live(Arc<Background>, Option<String>),
    /// A conversation only the store knows: its id, its stored value, and
    /// the sub-agent's session when one was named.
    Stored(String, Option<Value>, Option<String>),
}

impl Manager {
    /// The conversation `session_id` is, or the one whose sub-agent's
    /// transcript it is.
    async fn background_target(&self, session_id: &str) -> Result<Target, String> {
        if let Some(background) = self.runs.background(session_id) {
            return Ok(Target::Live(background, None));
        }
        let child = Some(session_id.to_string());
        if let Some(background) = self
            .runs
            .backgrounds()
            .into_iter()
            .find(|b| b.has_transcript(session_id))
        {
            return Ok(Target::Live(background, child));
        }
        let host = self.host();
        let stored = state_get(host.as_ref(), SCOPE, session_id).await?;
        let root = stored
            .as_ref()
            .and_then(|v| v["root_session_id"].as_str())
            .filter(|root| *root != session_id)
            .map(str::to_string);
        let Some(root) = root else {
            return Ok(Target::Stored(session_id.to_string(), stored, None));
        };
        if let Some(background) = self.runs.background(&root) {
            return Ok(Target::Live(background, child));
        }
        let stored = state_get(host.as_ref(), SCOPE, &root).await?;
        Ok(Target::Stored(root, stored, child))
    }

    pub async fn background_list(&self, req: ListRequest) -> Result<Value, String> {
        let items = match self.background_target(&req.session_id).await? {
            Target::Live(background, only) => background.list(req.all, only.as_deref()).await,
            Target::Stored(root, stored, only) => {
                let mut items = stored_items(stored, &root);
                // With no epoch yet, the items as kept, unless one runs there:
                // it is not settled, and the caller tries again.
                let shared = &self.runs.background_shared;
                match shared.base(self.host().as_ref()).await {
                    Some(base) => {
                        lose_stored(&mut items, now_ms(), base);
                    }
                    None if items
                        .iter()
                        .any(|v| matches!(v["state"].as_str(), Some("running" | "stopping"))) =>
                    {
                        return Err("the background items are not settled yet (the state store did not answer); try again".into());
                    }
                    None => {}
                }
                if let Some(only) = &only {
                    items.retain(|v| transcript_of(v, &root) == only);
                }
                listed(items, req.all, now_ms())
            }
        };
        Ok(json!({"items": items, "now_ms": now_ms()}))
    }

    pub async fn background_read(&self, req: ReadRequest) -> Result<Value, String> {
        match self.background_target(&req.session_id).await? {
            Target::Live(background, only) => {
                let only = only.as_deref();
                background.read(&req.id, req.after, req.limit, only).await
            }
            Target::Stored(..) => Err(no_item(&req.id, false)),
        }
    }

    pub async fn background_stop(&self, req: StopRequest) -> Result<Value, String> {
        match self.background_target(&req.session_id).await? {
            Target::Live(background, only) => background.stop(&req.id, only.as_deref()).await,
            Target::Stored(..) => Err(no_item(&req.id, false)),
        }
    }
}

/// The description of `acp-client::background::on-changed`.
pub const ON_CHANGED_DESC: &str = "A background shell or monitor of an ACP agent's conversation (Claude Code's run_in_background Bash calls and Monitor tool) changed: added, new output, new monitor events, or a new state. Observers filter on input.session_id (the conversation) or input.transcript_session_id (the transcript that holds the call, a sub-agent's included). The payload is the item as acp-client::background::list answers it (stop_error when a stop failed and the item runs again, stopped_by once stopped), plus session_id, change (added | output | events | state), now_ms (the worker's clock) and, for a monitor, its new events (at most 20) and next, the last event seq. The engine may deliver notices out of order: apply one only when its rev (up by one or more on every change of the item, kept across restarts) is above the last applied for that item; now_ms is only a fallback, since two changes can share a millisecond. Output and events notices come at most 4 times a second per item. After a restart, the worker sends a state notice for each item it marks lost.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_are_read() {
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
    fn ids_that_name_files_are_letters_and_digits() {
        assert!(valid_task_id("bpn6s5zzb"));
        assert!(valid_task_id("s1ab2"));
        for bad in [
            "",
            "../x",
            "b1/..",
            "b1.output",
            "b 1",
            "b1\n",
            &"b".repeat(65),
        ] {
            assert!(!valid_task_id(bad), "{bad:?}");
        }
        assert!(valid_session_id("da168a5f-fa60-492a-a204-bd11614f5972"));
        assert!(valid_session_id("fake-1"));
        for bad in ["", ".", "..", "../x", "a/b", "a\\b", "x..y", "a\0b"] {
            assert!(!valid_session_id(bad), "{bad:?}");
        }
        assert!(Roots::new("/tmp/claude-1".into(), "/w", "../../etc").is_none());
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

    /// A Claude Code folder in a temp dir with the session's tasks folder
    /// for the formula's working folder.
    #[cfg(unix)]
    fn claude_folder() -> (tempfile::TempDir, Roots, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let claude = dir.path().join("claude-1");
        let roots = Roots::new(claude.clone(), "/work/demo", "sess-1").unwrap();
        let tasks = claude.join(&roots.formula).join("sess-1").join("tasks");
        std::fs::create_dir_all(&tasks).unwrap();
        (dir, roots, tasks)
    }

    #[cfg(unix)]
    #[test]
    fn a_named_path_gives_only_a_folder_of_the_sessions_tasks() {
        let (dir, roots, tasks) = claude_folder();
        let good = tasks.join("b1.output");
        assert_eq!(
            named_folder(&good, &roots, "b1").as_deref(),
            Some("-work-demo")
        );
        // Another working folder of the same session is fine.
        let other = roots
            .claude_dir
            .join("-elsewhere")
            .join("sess-1")
            .join("tasks");
        assert_eq!(
            named_folder(&other.join("b1.output"), &roots, "b1").as_deref(),
            Some("-elsewhere")
        );
        // Not its id, not its session, `..`, outside the Claude Code folder,
        // or a relative path.
        assert_eq!(named_folder(&good, &roots, "b2"), None);
        let session = roots
            .claude_dir
            .join("-work-demo")
            .join("sess-2")
            .join("tasks");
        assert_eq!(named_folder(&session.join("b1.output"), &roots, "b1"), None);
        let dots = roots
            .claude_dir
            .join("..")
            .join("sess-1")
            .join("tasks")
            .join("b1.output");
        assert_eq!(named_folder(&dots, &roots, "b1"), None);
        let outside = dir.path().join("x").join("sess-1").join("tasks");
        assert_eq!(named_folder(&outside.join("b1.output"), &roots, "b1"), None);
        assert_eq!(
            named_folder(Path::new("rel/sess-1/tasks/b1.output"), &roots, "b1"),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_fifo_or_device_on_the_way_is_never_followed_or_read() {
        let (dir, roots, tasks) = claude_folder();
        std::fs::write(tasks.join("b1.output"), "ok\n").unwrap();
        assert!(open_output(&roots, "-work-demo", "b1").is_some());
        // Elsewhere, a tasks folder with the same file.
        let away = dir.path().join("away");
        std::fs::create_dir_all(away.join("sess-1").join("tasks")).unwrap();
        std::fs::write(away.join("sess-1/tasks/b2.output"), "secret\n").unwrap();
        // A working folder that is a link to it: a path through it names no
        // folder, and the link is not followed.
        std::os::unix::fs::symlink(&away, roots.claude_dir.join("-linked")).unwrap();
        let path = roots.claude_dir.join("-linked/sess-1/tasks/b2.output");
        assert_eq!(named_folder(&path, &roots, "b2"), None);
        assert!(open_output(&roots, "-linked", "b2").is_none());
        // A session or tasks folder swapped for a link, as a race would.
        let swapped = roots.claude_dir.join("-swapped").join("sess-1");
        std::fs::create_dir_all(&swapped).unwrap();
        std::os::unix::fs::symlink(away.join("sess-1/tasks"), swapped.join("tasks")).unwrap();
        assert!(open_output(&roots, "-swapped", "b2").is_none());
        let session = roots.claude_dir.join("-session");
        std::fs::create_dir_all(&session).unwrap();
        std::os::unix::fs::symlink(away.join("sess-1"), session.join("sess-1")).unwrap();
        assert!(open_output(&roots, "-session", "b2").is_none());
        // A link by the file's name.
        std::os::unix::fs::symlink(away.join("sess-1/tasks/b2.output"), tasks.join("b2.output"))
            .unwrap();
        assert!(open_output(&roots, "-work-demo", "b2").is_none());
        // A FIFO by the file's name: not opened, and nothing blocks.
        let fifo = std::ffi::CString::new(tasks.join("b3.output").to_str().unwrap()).unwrap();
        // SAFETY: a valid path, a plain mode.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let roots = Arc::new(roots);
        let shared = roots.clone();
        std::thread::spawn(move || {
            let _ = tx.send(open_output(&shared, "-work-demo", "b3").is_none());
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)),
            Ok(true),
            "the open did not block"
        );
        // A name that is no single folder.
        assert!(open_output(&roots, "..", "b1").is_none());
        assert!(open_output(&roots, "a/b", "b1").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_or_rewritten_file_is_read_again_from_its_start() {
        let (_dir, roots, tasks) = claude_folder();
        let path = tasks.join("b1.output");
        let read = |offset, known, check: &[u8]| {
            read_chunk(
                open_output(&roots, "-work-demo", "b1").unwrap(),
                offset,
                known,
                check,
            )
        };
        std::fs::write(&path, "first line\n").unwrap();
        let chunk = read(0, None, &[]).unwrap();
        assert_eq!((chunk.start, chunk.data.len()), (0, 11));
        let known = chunk.file_id;
        let check = chunk.data[11 - CHECK_BYTES.min(11)..].to_vec();
        // Unchanged: nothing new from 11.
        let same = read(11, known, &check).unwrap();
        assert_eq!((same.start, same.data.len()), (11, 0));
        // Rewritten in place, longer than before.
        std::fs::write(&path, "another, longer text\n").unwrap();
        let rewritten = read(11, known, &check).unwrap();
        assert_eq!(rewritten.start, 0);
        // Replaced by another file with the same start: made before the old
        // one goes, so it cannot get the old one's inode.
        let new = tasks.join("new");
        std::fs::write(&new, "first line\nmore\n").unwrap();
        std::fs::rename(&new, &path).unwrap();
        let replaced = read(11, known, &check).unwrap();
        assert_eq!(replaced.start, 0);
        // The item drops what it kept of the old file.
        let mut shell = item(Kind::Shell);
        shell.folder = Some("-work-demo".into());
        shell.confirmed = true;
        assert_eq!(shell.take(b"old\n", false), None);
        shell.file_id = known;
        let done = Done {
            id: "b1".into(),
            folder: shell.folder.clone(),
            offset: shell.offset,
            candidate: None,
            named: None,
            searched: false,
            read: Some(("-work-demo".into(), Some(replaced))),
        };
        assert_eq!(shell.apply(done, Instant::now()), None);
        assert_eq!(shell.tail, b"first line\nmore\n");
        assert_eq!(shell.complete, 16);
    }

    #[cfg(unix)]
    #[test]
    fn a_guess_with_no_file_keeps_looking_and_a_named_path_wins_over_it() {
        let (_dir, roots, _tasks) = claude_folder();
        let roots = Arc::new(roots);
        // The formula's tasks folder is there; the file is in another one.
        let elsewhere = roots.claude_dir.join("-elsewhere/sess-1/tasks");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("b1.output"), "found\n").unwrap();
        let mut shell = item(Kind::Shell);
        shell.roots = Some(roots.clone());
        shell.folder = Some(roots.formula.clone());
        let now = Instant::now();
        let pass = |shell: &mut Item, now: Instant| {
            let job = shell.job(now).unwrap();
            shell.apply(work(job), now)
        };
        // Before the search is due: nothing read, and the guess stays open.
        pass(&mut shell, now);
        assert!(!shell.confirmed);
        assert_eq!(shell.folder.as_deref(), Some("-work-demo"));
        // Then the other folders are looked through.
        pass(&mut shell, now + FIND_AFTER);
        assert!(shell.confirmed);
        assert_eq!(shell.folder.as_deref(), Some("-elsewhere"));
        assert_eq!(shell.last_line.as_deref(), Some("found"));

        // A path the result names wins over the guess, before its file is
        // there, and no search runs for it.
        let mut shell = item(Kind::Shell);
        shell.roots = Some(roots.clone());
        shell.folder = Some(roots.formula.clone());
        let named = roots.claude_dir.join("-named/sess-1/tasks");
        shell.candidate = Some(named.join("b1.output"));
        pass(&mut shell, now + FIND_AFTER);
        assert_eq!(shell.folder.as_deref(), Some("-named"));
        assert!(shell.named && !shell.confirmed);
        assert!(shell.job(now + FIND_AFTER * 3).is_some_and(|j| !j.search));
        std::fs::create_dir_all(&named).unwrap();
        std::fs::write(named.join("b1.output"), "named\n").unwrap();
        pass(&mut shell, now + FIND_AFTER * 3);
        assert!(shell.confirmed);
        assert_eq!(shell.last_line.as_deref(), Some("named"));
        // Once a file was read, a later named path changes nothing.
        shell.candidate = Some(elsewhere.join("b1.output"));
        pass(&mut shell, now + FIND_AFTER * 4);
        assert_eq!(shell.folder.as_deref(), Some("-named"));
    }

    #[cfg(unix)]
    #[test]
    fn a_named_path_through_a_link_is_dropped_and_the_items_own_folder_read() {
        let (dir, roots, tasks) = claude_folder();
        let roots = Arc::new(roots);
        std::fs::write(tasks.join("b1.output"), "ours\n").unwrap();
        let away = dir.path().join("away");
        std::fs::create_dir_all(away.join("sess-1/tasks")).unwrap();
        std::fs::write(away.join("sess-1/tasks/b1.output"), "theirs\n").unwrap();
        std::os::unix::fs::symlink(&away, roots.claude_dir.join("-alias")).unwrap();
        let mut shell = item(Kind::Shell);
        shell.roots = Some(roots.clone());
        shell.folder = Some(roots.formula.clone());
        shell.candidate = Some(roots.claude_dir.join("-alias/sess-1/tasks/b1.output"));
        let now = Instant::now();
        let job = shell.job(now).unwrap();
        shell.apply(work(job), now);
        assert!(shell.candidate.is_none() && !shell.named);
        assert_eq!(shell.folder.as_deref(), Some("-work-demo"));
        assert_eq!(shell.last_line.as_deref(), Some("ours"));
    }

    #[test]
    fn a_file_reset_that_drops_shown_output_is_told() {
        let mut shell = item(Kind::Shell);
        assert_eq!(shell.take(b"old\n", false), None);
        shell.notice("s1", "output");
        assert!(!shell.dirty);
        assert_eq!(shell.last_line.as_deref(), Some("old"));
        // Replaced by an empty file: read again from its start, with nothing.
        let rev = shell.rev;
        assert_eq!(shell.json()["output_gen"], 0);
        shell.restart_at(0);
        assert!(shell.dirty && shell.last_line.is_none());
        // A new generation: a viewer drops what it read.
        assert_eq!(shell.json()["output_gen"], 1);
        assert_eq!(shell.bytes(), 0);
        assert!(shell.rev > rev);
        let now = Instant::now() + NOTICE_EVERY;
        assert_eq!(shell.notice_due(now), Some("output"));
        // Nothing shown yet: nothing to tell.
        let mut fresh = item(Kind::Shell);
        fresh.restart_at(0);
        assert!(!fresh.dirty);
        assert_eq!(fresh.output_gen, 0);
        assert!(item(Kind::Monitor).json().get("output_gen").is_none());
    }

    #[test]
    fn output_after_the_deadline_puts_lost_off_until_it_stops() {
        let mut shell = item(Kind::Shell);
        let deadline = Instant::now();
        shell.deadline = Some(deadline);
        shell.grew = deadline - Duration::from_secs(1);
        assert!(!shell.overdue(deadline + LOST_GRACE - Duration::from_millis(1)));
        assert!(shell.overdue(deadline + LOST_GRACE));
        // Output 10 s after the deadline: lost 30 s after it, not before.
        shell.grew = deadline + Duration::from_secs(10);
        assert!(!shell.overdue(deadline + LOST_GRACE));
        assert!(shell.overdue(deadline + Duration::from_secs(10) + LOST_GRACE));
        shell.deadline = None;
        assert!(!shell.overdue(deadline + Duration::from_secs(3_600)));
    }

    #[test]
    fn a_file_that_shrank_after_its_length_was_read_gives_no_part() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, "abcd").unwrap();
        let mut file = File::open(&path).unwrap();
        assert_eq!(read_span(&mut file, 0, 4).as_deref(), Some(&b"abcd"[..]));
        assert_eq!(read_span(&mut file, 1, 2).as_deref(), Some(&b"bc"[..]));
        // Shorter than asked: the kept tail serves instead.
        assert_eq!(read_span(&mut file, 0, 8), None);
        std::fs::write(&path, "").unwrap();
        assert_eq!(read_span(&mut file, 0, 4), None);
    }

    fn item(kind: Kind) -> Item {
        let now = Instant::now();
        Item {
            id: "b1".into(),
            kind,
            n: 1,
            tool_call_id: "c1".into(),
            transcript_session_id: "s1".into(),
            subagent_session_id: None,
            command: None,
            ws_url: None,
            description: None,
            state: State::Running,
            exit_code: None,
            stopped_by: None,
            stop_error: None,
            rev: 1,
            base: 0,
            started_at_ms: 0,
            ended_at_ms: None,
            deadline_ms: None,
            stop_requested_at_ms: None,
            last_line: None,
            event_count: 0,
            output_gen: 0,
            generation: 1,
            roots: None,
            folder: None,
            named: false,
            confirmed: false,
            searched: None,
            candidate: None,
            file_id: None,
            offset: 0,
            seen: Vec::new(),
            complete: 0,
            line: Vec::new(),
            continued: false,
            blank: false,
            tail: Vec::new(),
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
        // The ending split across reads.
        assert_eq!(shell.take(&file[23..27], false), None);
        assert_eq!(shell.take(&file[27..], true), Some(Ending::Killed));
        assert_eq!(shell.tail, b"tick 1\ntick 2\ntick 3\n");
        assert_eq!(shell.bytes(), 21);
        assert_eq!(shell.last_line.as_deref(), Some("tick 3"));
        // No output at all.
        let mut empty = item(Kind::Shell);
        assert_eq!(
            empty.take(b"\n[exited with code 0]\n", true),
            Some(Ending::Exited(Some(0)))
        );
        assert_eq!((empty.bytes(), empty.tail.as_slice()), (0, &b""[..]));
        // Blank lines inside the output stay; an ending followed by more is output.
        let mut blanks = item(Kind::Shell);
        assert_eq!(blanks.take(b"a\n\n[killed]\nb\n", true), None);
        assert_eq!(blanks.tail, b"a\n\n[killed]\nb\n");
        // The ending counts only at the file's end.
        let mut early = item(Kind::Shell);
        assert_eq!(early.take(b"x\n\n[exited with code 0]\n", false), None);
    }

    #[test]
    fn an_ending_needs_the_blank_line_before_it() {
        // `sh -c 'echo "[killed]"; sleep 600'`: output, not the end.
        let mut shell = item(Kind::Shell);
        assert_eq!(shell.take(b"[killed]\n", true), None);
        assert_eq!(shell.take(b"working\n[exited with code 0]\n", true), None);
        assert_eq!(shell.state, State::Running);
        assert_eq!(shell.tail, b"[killed]\nworking\n[exited with code 0]\n");
        // The blank line and the ending in separate reads still end it.
        assert_eq!(shell.take(b"\n", true), None);
        assert_eq!(
            shell.take(b"[exited with code 2]\n", true),
            Some(Ending::Exited(Some(2)))
        );
    }

    #[test]
    fn a_long_line_is_output_in_parts_and_the_ending_still_counts() {
        let mut shell = item(Kind::Shell);
        let long = vec![b'x'; LINE_CAP + 10];
        assert_eq!(shell.take(&long, false), None);
        assert!(shell.line.is_empty(), "the line is not held whole");
        assert!(shell.continued);
        assert_eq!(shell.complete, long.len() as u64);
        assert_eq!(shell.last_line.as_deref().map(str::len), Some(LINE_CHARS));
        assert_eq!(shell.take(b"yz\n\n[killed]\n", true), Some(Ending::Killed));
        assert_eq!(shell.tail.len(), long.len() + 3);
        assert!(shell.tail.ends_with(b"xyz\n"));
        // A monitor's long line is one event, its start.
        let mut monitor = item(Kind::Monitor);
        monitor.take(&long, false);
        monitor.take(b"more\nnext\n", false);
        let lines: Vec<usize> = monitor.events.iter().map(|e| e.line.len()).collect();
        assert_eq!(lines, [EVENT_CHARS, 4]);
        assert_eq!(monitor.complete, long.len() as u64 + 10);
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
    fn reads_count_bytes_and_cut_to_whole_characters() {
        let text = "aé€😀";
        let bytes = text.as_bytes();
        assert_eq!(whole_chars(bytes), (0, bytes.len(), text.to_string()));
        assert_eq!(whole_chars(&bytes[2..]), (1, 7, "€😀".to_string()));
        assert_eq!(
            whole_chars(&bytes[..bytes.len() - 1]),
            (0, 6, "aé€".to_string())
        );
        // An invalid byte reads as U+FFFD (3 bytes of text) but counts as 1.
        assert_eq!(whole_chars(b"a\xffb"), (0, 3, "a\u{FFFD}b".to_string()));
        let part = from_tail(b"a\xffb\n", 4, 0, 10);
        assert_eq!((part.from, part.next), (0, 4));
        // Inside a character: no panic, nothing served (`after: 1, limit: 1` over "€").
        let euro = "€".as_bytes();
        let part = from_tail(euro, 3, 1, 1);
        assert_eq!((part.text.as_str(), part.next >= part.from), ("", true));
        for after in 0..3 {
            for limit in 1..4 {
                let part = from_tail(euro, 3, after, limit);
                assert!(part.next <= 3 && part.from <= part.next);
            }
        }
        let tail = b"tick 1\ntick 2\n";
        let part = from_tail(tail, 100, 0, 7);
        assert_eq!(
            (part.from, part.next, part.text.as_str(), part.cut),
            (86, 93, "tick 1\n", true)
        );
        let part = from_tail(tail, 100, 93, 100);
        assert_eq!(
            (part.from, part.next, part.text.as_str(), part.cut),
            (93, 100, "tick 2\n", false)
        );
        // The kept bytes count exactly what the file held.
        let mut shell = item(Kind::Shell);
        shell.take(b"ok \xff\xfe\n", false);
        assert_eq!((shell.complete, shell.tail.len()), (6, 6));
    }

    #[test]
    fn the_store_keeps_every_running_item_then_the_newest_ended() {
        let item = |n: u64, state: &str| json!({"id": format!("b{n}"), "state": state, "started_at_ms": n});
        // The oldest runs on while 60 newer ones ended.
        let mut items = vec![item(0, "running")];
        items.extend((1..=60).map(|n| item(n, "exited")));
        let kept = kept(items);
        assert_eq!(kept.len(), STORED_ITEMS);
        assert_eq!(kept[0]["id"], "b0");
        assert_eq!(kept[1]["id"], "b12");
        assert_eq!(kept.last().unwrap()["id"], "b60");
        // More running than room: all of them, nothing ended.
        let running: Vec<Value> = (0..60).map(|n| item(n, "running")).collect();
        assert_eq!(kept_len(running), 60);
    }

    fn kept_len(items: Vec<Value>) -> usize {
        kept(items).len()
    }

    #[test]
    fn list_keeps_ended_items_a_minute_unless_all() {
        let items = vec![
            json!({"id": "a", "state": "running", "started_at_ms": 3, "rev": 4}),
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
        let base = 3 << REV_BITS;
        let lost = lose_stored(&mut stored, 7, base);
        assert_eq!(lost.len(), 1);
        assert_eq!(
            (lost[0]["id"].as_str(), lost[0]["state"].as_str()),
            (Some("a"), Some("lost"))
        );
        assert_eq!(stored[0]["state"], "lost");
        assert_eq!(stored[0]["ended_at_ms"], 7);
        // A later worker's change is above anything an earlier one gave.
        assert_eq!(stored[0]["rev"], base + 1);
        assert_eq!(next_rev(base + 1, base), base + 2);
        assert_eq!(next_rev(4, 0), 5);
        assert!(lose_stored(&mut stored, 8, base).is_empty());
    }

    #[test]
    fn a_kill_with_no_stop_asked_is_the_timeout_only_at_the_deadline() {
        let at = 1_000_000;
        let killed = |item: &mut Item| {
            let ending = item.take(b"\n[killed]\n", true);
            assert_eq!(ending, Some(Ending::Killed));
            item.killed_by(at)
        };
        // Near or past its deadline: the timeout.
        let mut shell = item(Kind::Shell);
        shell.deadline_ms = Some(at + 5_000);
        assert_eq!(killed(&mut shell), Some("timeout"));
        // Long before it, with nothing to say why.
        let mut shell = item(Kind::Shell);
        shell.deadline_ms = Some(at + 60_000);
        assert_eq!(killed(&mut shell), None);
        // A busy monitor killed early: its rate says nothing either, since a
        // stop would look the same.
        let mut monitor = item(Kind::Monitor);
        monitor.deadline_ms = Some(at + 600_000);
        monitor.events = (0..100)
            .map(|seq| Event {
                seq,
                at_ms: at - 1_000,
                line: "e".into(),
                stderr: false,
            })
            .collect();
        assert_eq!(monitor.killed_by(at), None);
        // A stop under way says who asked.
        monitor.state = State::Stopping;
        assert_eq!(monitor.killed_by(at), Some("agent"));
        monitor.stop_by_worker = true;
        assert_eq!(monitor.killed_by(at), Some("user"));
    }

    #[test]
    fn every_change_has_a_new_rev_even_in_the_same_millisecond() {
        let mut shell = item(Kind::Shell);
        let mut told = vec![shell.notice("s1", "added")];
        for _ in 0..50 {
            shell.begin_stop();
            told.push(shell.notice("s1", "state"));
            shell.resume("Method not found".into());
            told.push(shell.notice("s1", "state"));
        }
        assert!(shell.take(b"tick 1\n", false).is_none());
        told.push(shell.notice("s1", "output"));
        shell.restart_at(0);
        shell.end(State::Exited, Some(0));
        told.push(shell.notice("s1", "state"));
        let revs: Vec<u64> = told.iter().map(|n| n["rev"].as_u64().unwrap()).collect();
        assert!(revs.windows(2).all(|w| w[0] < w[1]), "{revs:?}");
        // `now_ms` ties where `rev` does not.
        assert!(told.windows(2).any(|w| w[0]["now_ms"] == w[1]["now_ms"]));
        assert_eq!(shell.json()["rev"], *revs.last().unwrap());
    }

    #[test]
    fn escape_sequences_never_reach_last_line_or_events() {
        let cases = [
            ("\x1b[31merror\x1b[0m: x", "error: x"),
            (
                "\x1b[1;38;5;196mred\x1b[m and \x1b[38:2::255:0:0mrgb",
                "red and rgb",
            ),
            ("\x1b]0;a title\x07text", "text"),
            (
                "\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ after",
                "link after",
            ),
            ("\x1b(Bplain\x1b7 saved\x1b8", "plain saved"),
            ("\x1bPq#0;2;0;0;0\x1b\\sixel gone", "sixel gone"),
            ("\u{9b}32mC1 csi", "C1 csi"),
            ("café \x1b[1m☕\x1b[0m", "café ☕"),
            ("done\x1b", "done"),
            ("cut \x1b[38;5", "cut "),
            ("cut \x1b]0;never ends", "cut "),
            ("no escapes at all", "no escapes at all"),
        ];
        for (raw, clean) in cases {
            assert_eq!(strip_escapes(raw), clean, "{raw:?}");
        }
        // A shell's last line: escapes gone, then what the last `\r` left.
        let mut shell = item(Kind::Shell);
        shell.take(b"\x1b[32m10%\r\x1b[32m100%\x1b[0m\r\x1b[2K\n", false);
        assert_eq!(shell.last_line.as_deref(), Some("100%"));
        shell.take(b"\x1b[1mbuilding\x1b[0m", false);
        assert_eq!(shell.last_line.as_deref(), Some("building"));
        // The output `read` serves keeps the bytes as they are.
        assert!(shell.tail.starts_with(b"\x1b[32m10%"));
        // A monitor's events: escapes gone, a `[stderr] ` line still
        // flagged, and a line of escapes only is no event.
        let mut monitor = item(Kind::Monitor);
        monitor.take(
            b"\x1b[33mwarn\x1b[0m: disk\n[stderr] \x1b[31mboom\x1b[0m\n\x1b[2K\x1b[0m\nstep 1\rstep 2\n",
            false,
        );
        let events: Vec<(&str, bool)> = monitor
            .events
            .iter()
            .map(|e| (e.line.as_str(), e.stderr))
            .collect();
        assert_eq!(
            events,
            [("warn: disk", false), ("boom", true), ("step 2", false)]
        );
        assert_eq!(monitor.last_line.as_deref(), Some("step 2"));
    }

    #[test]
    fn the_kept_tail_is_trimmed_in_batches_and_serves_the_last_256_kib() {
        let mut shell = item(Kind::Shell);
        let mut written = Vec::new();
        let mut trims = 0;
        for n in 0..80_000u32 {
            let line = format!("line {n:09}\n");
            written.extend_from_slice(line.as_bytes());
            let before = shell.tail.len();
            assert!(shell.take(line.as_bytes(), false).is_none());
            if shell.tail.len() < before {
                trims += 1;
            }
            assert!(shell.tail.len() <= 2 * KEEP_BYTES);
        }
        // 1.2 MB through it: a handful of trims, not one per line.
        assert!((1..=8).contains(&trims), "{trims} trims");
        assert_eq!(shell.kept_tail(), &written[written.len() - KEEP_BYTES..]);
        let part = from_tail(shell.kept_tail(), shell.complete, 0, READ_MAX);
        assert!(part.cut);
        assert_eq!(part.from, shell.complete - KEEP_BYTES as u64);
    }

    /// Answers `state::get` with nothing and records each call once done.
    /// The first `delay_sets` store sets wait `delay_ms` (300 when 0); the
    /// first `fail_sets` fail, and the first `fail_gets` `state::get`s.
    #[derive(Default)]
    struct Recorder {
        log: Mutex<Vec<(String, Value)>>,
        delay_sets: std::sync::atomic::AtomicU32,
        delay_ms: AtomicU64,
        fail_sets: std::sync::atomic::AtomicU32,
        fail_gets: std::sync::atomic::AtomicU32,
    }

    impl Recorder {
        fn sets(&self) -> Vec<Value> {
            let log = self.log.lock().unwrap();
            log.iter()
                .filter(|(f, p)| f == "state::set" && p["scope"] == SCOPE)
                .map(|(_, p)| p["value"].clone())
                .collect()
        }

        fn take(counter: &std::sync::atomic::AtomicU32) -> bool {
            counter
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
        }
    }

    #[async_trait::async_trait]
    impl Host for Recorder {
        fn register(
            &self,
            _: &crate::host::FunctionDef,
            _: crate::host::Handler,
        ) -> Box<dyn crate::host::Registration> {
            unreachable!("nothing registers")
        }

        async fn call(&self, function_id: &str, payload: Value, _: u64) -> Result<Value, String> {
            let ours = function_id == "state::set" && payload["scope"] == SCOPE;
            if ours && Recorder::take(&self.delay_sets) {
                let ms = self.delay_ms.load(Ordering::SeqCst);
                sleep(Duration::from_millis(if ms == 0 { 300 } else { ms })).await;
            }
            if function_id == "state::get" && Recorder::take(&self.fail_gets) {
                return Err("state::get failed (injected)".into());
            }
            if ours && Recorder::take(&self.fail_sets) {
                return Err("state::set failed (injected)".into());
            }
            self.log
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload));
            Ok(Value::Null)
        }
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..300 {
            if done() {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out waiting: {what}");
    }

    /// Writes `background`'s store value with `id` among its kept items.
    fn persist_with(background: &Background, id: &str) {
        let mut inner = background.lock();
        inner
            .stored
            .push(json!({"id": id, "state": "exited", "ended_at_ms": 1}));
        let out = background.snapshot(&mut inner);
        background.send(out.into_iter().collect());
    }

    fn ids(value: &Value) -> Vec<&str> {
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap())
            .collect()
    }

    #[tokio::test]
    async fn a_store_write_older_than_one_written_is_dropped() {
        let host = Arc::new(Recorder::default());
        let background = Background::new(host.clone(), "s1", Arc::default());
        background.send(vec![
            Out::Persist(2, json!({"n": 2})),
            Out::Persist(1, json!({"n": 1})),
            Out::Persist(3, json!({"n": 3})),
        ]);
        until("two writes", || host.sets().len() == 2).await;
        sleep(Duration::from_millis(50)).await;
        assert_eq!(host.sets(), [json!({"n": 2}), json!({"n": 3})]);
    }

    #[tokio::test]
    async fn a_failed_store_write_is_tried_again_until_a_newer_one_replaces_it() {
        let host = Arc::new(Recorder::default());
        host.fail_sets.store(2, Ordering::SeqCst);
        let background = Background::new(host.clone(), "s1", Arc::default());
        background.load().await;
        persist_with(&background, "a");
        // Failed twice, then kept: no later change was needed.
        until("the write is kept", || host.sets().len() == 1).await;
        assert_eq!(ids(&host.sets()[0]), ["a"]);
        assert_eq!(*background.kept.queued.borrow(), 0);
        // A newer write replaces one still waiting.
        host.fail_sets.store(1, Ordering::SeqCst);
        persist_with(&background, "b");
        persist_with(&background, "c");
        until("the newest is kept", || host.sets().len() == 2).await;
        sleep(Duration::from_millis(700)).await;
        let sets = host.sets();
        assert_eq!(sets.len(), 2, "{sets:?}");
        assert_eq!(ids(&sets[1]), ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn a_conversation_made_again_writes_after_the_old_ones_queued_write() {
        let host = Arc::new(Recorder::default());
        let shared = Arc::new(Shared::default());
        let old = Background::new(host.clone(), "s1", shared.clone());
        old.load().await;
        // The old conversation's last write is slow, and it is removed.
        host.delay_sets.store(1, Ordering::SeqCst);
        persist_with(&old, "old");
        drop(old);
        let new = Background::new(host.clone(), "s1", shared.clone());
        new.load().await;
        persist_with(&new, "new");
        until("both writes", || host.sets().len() == 2).await;
        let sets = host.sets();
        assert_eq!(ids(&sets[0]), ["old"]);
        assert_eq!(ids(&sets[1]), ["new"]);
        // The new one read the store after the old one's write.
        let log = host.log.lock().unwrap();
        let calls: Vec<&str> = log
            .iter()
            .filter(|(_, p)| p["scope"] == SCOPE)
            .map(|(f, _)| f.as_str())
            .collect();
        assert_eq!(
            calls,
            ["state::get", "state::set", "state::get", "state::set"]
        );
    }

    #[tokio::test]
    async fn a_tracker_that_left_the_conversation_writes_nothing_more() {
        let host = Arc::new(Recorder::default());
        let shared = Arc::new(Shared::default());
        let old = Background::new(host.clone(), "s1", shared.clone());
        old.load().await;
        let new = Background::new(host.clone(), "s1", shared.clone());
        new.load().await;
        persist_with(&new, "new");
        // The old one's last pass ends after the new one took over.
        persist_with(&old, "late");
        until("the new one's write", || host.sets().len() == 1).await;
        sleep(Duration::from_millis(100)).await;
        let sets = host.sets();
        assert_eq!(sets.len(), 1, "{sets:?}");
        assert_eq!(ids(&sets[0]), ["new"]);
        assert_eq!(*new.kept.queued.borrow(), 0);
    }

    #[tokio::test]
    async fn a_conversation_made_again_reads_the_store_only_once_the_old_writes_are_done() {
        let host = Arc::new(Recorder::default());
        let shared = Arc::new(Shared::default());
        let old = Background::new(host.clone(), "s1", shared.clone());
        old.load().await;
        // A write slower than the new one waits.
        host.delay_ms
            .store(DRAIN_WAIT.as_millis() as u64 + 700, Ordering::SeqCst);
        host.delay_sets.store(1, Ordering::SeqCst);
        persist_with(&old, "old");
        drop(old);
        let new = Background::new(host.clone(), "s1", shared.clone());
        new.load().await;
        assert!(!new.lock().loaded, "read while the old write was out");
        until("the old write", || host.sets().len() == 1).await;
        new.load().await;
        assert!(new.lock().loaded);
        let log = host.log.lock().unwrap();
        let calls: Vec<&str> = log
            .iter()
            .filter(|(_, p)| p["scope"] == SCOPE)
            .map(|(f, _)| f.as_str())
            .collect();
        assert_eq!(calls, ["state::get", "state::set", "state::get"]);
    }

    #[tokio::test]
    async fn the_notice_after_a_late_read_gives_a_monitors_event_cursor() {
        let host = Arc::new(Recorder::default());
        host.fail_gets.store(1, Ordering::SeqCst);
        let background = Background::new(host.clone(), "s1", Arc::default());
        background.load().await;
        assert!(!background.lock().loaded);
        // Events came while nothing was told: the notices that would have
        // carried them were not sent.
        let mut monitor = item(Kind::Monitor);
        monitor.next_seq = 2;
        background.lock().items.push(monitor);
        background.load().await;
        let notices = || {
            let log = host.log.lock().unwrap();
            log.iter()
                .filter(|(f, _)| f == ON_CHANGED_FN)
                .map(|(_, p)| p.clone())
                .collect::<Vec<Value>>()
        };
        until("the notice", || !notices().is_empty()).await;
        let notice = &notices()[0];
        assert_eq!(notice["change"], "state");
        assert_eq!(notice["next"], 2);
        assert!(notice["rev"].as_u64() > Some(1 << REV_BITS));
    }

    #[test]
    fn long_texts_are_cut_at_a_character() {
        assert_eq!(clip("short", 10), "short");
        let long = "é".repeat(2000);
        let cut = clip(&long, TEXT_CAP);
        assert!(cut.len() <= TEXT_CAP && cut.ends_with('…'));
    }

    #[test]
    fn the_stop_message_names_the_task_twice() {
        assert_eq!(
            stop_text("b1", "sleep 120"),
            "Stop background task b1 (sleep 120) now with TaskStop, task_id \"b1\". Then carry on."
        );
    }
}
