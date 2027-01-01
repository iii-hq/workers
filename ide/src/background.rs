//! `shell::background::{list, read, stop, on-changed}`: the background jobs a
//! harness session owns, for the person's Chat. The harness answers
//! `iii::background::*` from them, with the wire of H26
//! (`tech-specs/2026-12-chat-harnesses`).
//!
//! They are internal, and refused to agents wherever the other harnesses'
//! `::background::*` are: a job's command line can hold a secret, which is why
//! `shell::list` leaves it out. Only a job the harness stamped with a session
//! is here, and each call names the sessions it asks for.
//!
//! A job's output is kept here a second time, both streams in the order they
//! arrived and in one bounded buffer, because the record's two texts have no
//! order between them and, while the job runs, no offsets to read on from.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify};

use crate::exec::error::ExecError;
use crate::jobs::{self, JobHandle, JobRecord, JobStatus, StoppedBy};

pub const LIST_FN: &str = "shell::background::list";
pub const READ_FN: &str = "shell::background::read";
pub const STOP_FN: &str = "shell::background::stop";
pub const ON_CHANGED_FN: &str = "shell::background::on-changed";

/// The newest output kept of each job.
const KEEP_BYTES: usize = 256 * 1024;
const READ_DEFAULT: u64 = 64 * 1024;
const READ_MAX: u64 = 256 * 1024;
/// A job that writes sends a notice at most this often.
const OUTPUT_NOTICE_EVERY: Duration = Duration::from_millis(250);
/// The command and the description, at most.
const LABEL_BYTES: usize = 2 * 1024;
/// How far back a job's last line is looked for, and its length.
const LAST_LINE_BYTES: usize = 4 * 1024;
const LAST_LINE_CHARS: usize = 200;

/// Who a job belongs to: what the harness stamps on `shell::exec_bg`, and what
/// the agent said the job is.
#[derive(Debug, Clone, Default)]
pub struct Owner {
    pub session_id: String,
    /// The agent's call that started it.
    pub function_call_id: Option<String>,
    pub description: Option<String>,
    /// The harness says so, not the payload alone. Otherwise the job only ends
    /// with the session (`shell::kill-session-jobs`), as a harness too old to
    /// say it expects: the person's Chat never shows it.
    pub vouched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    /// Asked to stop; it still runs.
    Stopping,
    Exited,
    Stopped,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Stopping => "stopping",
            State::Exited => "exited",
            State::Stopped => "stopped",
        }
    }
}

/// A job as `list` answers it and a notice carries it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BackgroundJob {
    /// This run's id: the job's, with its start time when the caller chose
    /// the job's (a chosen id is free again once its record is pruned).
    pub id: String,
    /// The job's own, as its agent, `shell::status` and `shell::on-job-finished` have it.
    pub job_id: String,
    /// The session that owns it.
    pub session_id: String,
    /// The agent's call that started it, when the harness said it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Cut to 2 KiB.
    pub command: String,
    /// The program's name, without an argument: one can hold a password.
    pub program: String,
    /// Names its process group as `shell::servers::list` does: what it started in another
    /// group doesn't end with it. Absent for a job in a sandbox.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Cut to 2 KiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub state: State,
    /// Only when `exited`, and known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Only when `stopped`, and known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<StoppedBy>,
    pub started_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_requested_at_ms: Option<u64>,
    /// The last line written, without terminal escapes, at most 200 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    /// The output so far.
    pub bytes: u64,
    /// Up on every change of the job.
    pub rev: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Output,
    State,
}

/// `shell::background::on-changed`'s payload.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Notice {
    #[serde(flatten)]
    pub job: BackgroundJob,
    pub change: Change,
    /// The worker's clock.
    pub now_ms: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    pub session_ids: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListAnswer {
    /// Oldest first; one that ended stays while its record does.
    pub jobs: Vec<BackgroundJob>,
    /// The worker's clock.
    pub now_ms: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadRequest {
    /// The job must belong to one of these.
    pub session_ids: Vec<String>,
    pub id: String,
    /// Read on from this byte; omitted: the newest `limit` bytes.
    #[serde(default)]
    pub after: Option<u64>,
    /// 65536 by default, at most 262144.
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct ReadAnswer {
    pub id: String,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<StoppedBy>,
    pub rev: u64,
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

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    /// The job must belong to one of these.
    pub session_ids: Vec<String>,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// The job's process group is being signalled.
    Signal,
    /// Nothing to signal: a stop is on its way, the job runs in a sandbox until
    /// its timeout, or its command had already ended and the job ends now.
    Pending,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct StopAnswer {
    pub id: String,
    /// Always `stopping`.
    pub state: State,
    pub via: Via,
}

/// What an owned job carries for the person's Chat, beside its record.
///
/// Its lock is taken last and never held across an await. What changes a job's
/// state goes through a method called with the job's own lock held, so a view
/// built under that lock never mixes two states.
pub struct Background {
    id: String,
    owner: Owner,
    command: String,
    live: StdMutex<Live>,
    /// Wakes the job's notice task.
    changed: Notify,
    /// Somebody asked it to stop: wakes the task that owns the process.
    stop: Notify,
}

#[derive(Default)]
struct Live {
    output: Output,
    rev: u64,
    stop_requested_at_ms: Option<u64>,
    /// The signal that ended the process, which has no exit code then.
    exit_signal: Option<i32>,
    /// The job ended for the agent, and what its command left in the process
    /// group runs on ([`Background::left_running`]).
    left_running: bool,
    /// When that ended.
    left_ended_at_ms: Option<u64>,
    pending: Pending,
    /// The last notice went out.
    told: bool,
}

/// What no notice said yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Pending {
    added: bool,
    output: bool,
    state: bool,
    /// Nothing comes after the notices still pending.
    ended: bool,
}

impl Background {
    /// `job_id` is the job's; `chosen`, whether its caller picked it.
    pub fn new(
        owner: Owner,
        job_id: &str,
        chosen: bool,
        started_at_ms: u64,
        argv: &[String],
    ) -> Arc<Self> {
        let description = owner
            .description
            .as_deref()
            .map(|d| single_line(d, LABEL_BYTES))
            .filter(|d| !d.is_empty())
            .map(|d| clip(&d, LABEL_BYTES));
        Arc::new(Self {
            id: if chosen {
                format!("{job_id}@{started_at_ms}")
            } else {
                job_id.to_string()
            },
            owner: Owner {
                description,
                function_call_id: owner.function_call_id.filter(|id| !id.is_empty()),
                session_id: owner.session_id,
                vouched: owner.vouched,
            },
            command: clip(&command_line(argv), LABEL_BYTES),
            live: StdMutex::new(Live {
                rev: 1,
                pending: Pending {
                    added: true,
                    ..Pending::default()
                },
                ..Live::default()
            }),
            changed: Notify::new(),
            stop: Notify::new(),
        })
    }

    pub fn session_id(&self) -> &str {
        &self.owner.session_id
    }

    /// Whether the harness says whose it is ([`Owner::vouched`]).
    pub fn is_vouched(&self) -> bool {
        self.owner.vouched
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        self.live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn change(&self, apply: impl FnOnce(&mut Live)) {
        {
            let mut live = self.live();
            live.rev += 1;
            apply(&mut live);
        }
        self.changed.notify_one();
    }

    fn write(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.change(|live| {
            live.output.push(bytes);
            live.pending.output = true;
        });
    }

    /// Someone asked the job to stop. The first request's time stands.
    pub fn stopping(&self) {
        self.change(|live| {
            live.stop_requested_at_ms.get_or_insert_with(jobs::now_ms);
            live.pending.state = true;
        });
    }

    /// The job's record is final, and what its command left in the process group
    /// runs on (`npm run dev &`). The agent's job is its command, whose end it
    /// waits for; the person's is what runs, and stays theirs to stop.
    pub fn leaves_running(&self) {
        self.live().left_running = true;
    }

    /// Whether something of a job that ended for the agent still runs.
    pub fn left_running(&self) -> bool {
        self.live().left_running
    }

    /// When what the job left running ended, if it left something.
    pub fn left_ended_at_ms(&self) -> Option<u64> {
        self.live().left_ended_at_ms
    }

    /// The job's record is final and nothing of it runs. `note` is what the
    /// worker adds to its output: why it killed the job.
    pub fn ended(&self, exit_signal: Option<i32>, note: Option<&str>) {
        self.change(|live| {
            live.exit_signal = exit_signal;
            if std::mem::take(&mut live.left_running) {
                live.left_ended_at_ms = Some(jobs::now_ms());
            }
            if let Some(note) = note {
                let line = if live.output.ends_a_line() { "" } else { "\n" };
                live.output.push(format!("{line}{note}\n").as_bytes());
            }
            live.pending.state = true;
            live.pending.ended = true;
        });
    }

    /// Asks the task that owns the job's process to end its group: SIGTERM, then
    /// SIGKILL. Called with the job's lock held, `record` being the job's, once
    /// something of it was seen to run.
    pub fn ask_to_stop(&self, record: &mut JobRecord, by: StoppedBy) {
        record.stopped_by = Some(by);
        self.stopping();
        self.stop.notify_one();
    }

    /// Resolves when the person asks the job to stop, even if they did before
    /// this was called.
    pub async fn stop_asked(&self) {
        self.stop.notified().await
    }

    /// The job as the person sees it. Called with the job's lock held.
    fn view(&self, handle: &JobHandle) -> BackgroundJob {
        let ended_at_ms = handle.ended_at_ms();
        let live = self.live();
        let record = &handle.record;
        let state = state_of(
            record,
            ended_at_ms.is_some(),
            live.stop_requested_at_ms.is_some(),
        );
        BackgroundJob {
            id: self.id.clone(),
            job_id: record.id.clone(),
            session_id: self.owner.session_id.clone(),
            tool_call_id: self.owner.function_call_id.clone(),
            command: self.command.clone(),
            program: jobs::program(&record.argv),
            group: handle.group_key(),
            description: self.owner.description.clone(),
            state,
            exit_code: (state == State::Exited)
                .then(|| exit_code(record.exit_code, live.exit_signal))
                .flatten(),
            stopped_by: (state == State::Stopped)
                .then_some(record.stopped_by)
                .flatten(),
            started_at_ms: record.started_at_ms,
            ended_at_ms,
            stop_requested_at_ms: live.stop_requested_at_ms,
            last_line: live.output.last_line(),
            bytes: live.output.end,
            rev: live.rev,
        }
    }
}

/// Whether the job runs, by the record and by what is still to come:
/// `shell::kill` writes the end before the process is gone, and a command's end
/// is not that of what it left running.
fn state_of(record: &JobRecord, ended: bool, stop_requested: bool) -> State {
    let killed = record.status == JobStatus::Killed;
    match ended {
        true if killed || record.stopped_by.is_some() => State::Stopped,
        true => State::Exited,
        false if killed || stop_requested => State::Stopping,
        false => State::Running,
    }
}

/// A process a signal ended has no exit code; a shell reports 128 plus the
/// signal.
fn exit_code(code: Option<i32>, signal: Option<i32>) -> Option<i32> {
    code.or(signal.map(|s| 128 + s))
}

// ---------------------------------------------------------------------------
// The output

/// The newest output of a job, by its byte offsets.
#[derive(Default)]
struct Output {
    kept: VecDeque<u8>,
    /// The bytes written so far: the offset after the last one kept.
    end: u64,
}

#[derive(Debug, PartialEq)]
struct Part {
    from: u64,
    next: u64,
    text: String,
    more: bool,
    truncated: bool,
}

impl Output {
    fn push(&mut self, bytes: &[u8]) {
        self.end += bytes.len() as u64;
        self.kept.extend(bytes);
        if self.kept.len() > KEEP_BYTES {
            let mut cut = self.kept.len() - KEEP_BYTES;
            // Start on a character, so a read from the start is whole.
            while self.kept.get(cut).is_some_and(|b| b & 0xC0 == 0x80) {
                cut += 1;
            }
            self.kept.drain(..cut);
        }
    }

    fn start(&self) -> u64 {
        self.end - self.kept.len() as u64
    }

    fn ends_a_line(&self) -> bool {
        self.kept.back().is_none_or(|b| *b == b'\n')
    }

    fn bytes(&self, from: u64, to: u64) -> Vec<u8> {
        let start = self.start();
        self.kept
            .range((from - start) as usize..(to - start) as usize)
            .copied()
            .collect()
    }

    fn read(&self, after: Option<u64>, limit: Option<u64>) -> Part {
        let limit = limit.unwrap_or(READ_DEFAULT).clamp(1, READ_MAX);
        let asked = after.unwrap_or_else(|| self.end.saturating_sub(limit));
        let from = asked.clamp(self.start(), self.end);
        let to = from.saturating_add(limit).min(self.end);
        let data = self.bytes(from, to);
        let (skipped, used, text) = whole_chars(&data);
        let (from, next, text) = if to == self.end || used == 0 {
            // Nothing completes what is broken here: a stream ended inside a
            // character, or the limit is shorter than one. Pass over it, or
            // the reader asks for the same bytes for ever.
            let text = String::from_utf8_lossy(&data[skipped..]).into_owned();
            (from + skipped as u64, to, text)
        } else {
            let from = from + skipped as u64;
            (from, from + used as u64, text)
        };
        Part {
            from,
            next,
            text,
            more: next < self.end,
            truncated: match after {
                Some(asked) => asked < self.start(),
                None => from > 0,
            },
        }
    }

    fn last_line(&self) -> Option<String> {
        let from = self
            .end
            .saturating_sub(LAST_LINE_BYTES as u64)
            .max(self.start());
        let (_, _, text) = whole_chars(&self.bytes(from, self.end));
        strip_escapes(&text)
            .rsplit('\n')
            .map(|line| single_line(after_returns(line), LAST_LINE_CHARS))
            .find(|line| !line.is_empty())
    }
}

/// Writes one stream into its job's output, a character at a time at least:
/// the other stream's bytes may come between two reads of this one. Dropped
/// when the stream closed, or nobody reads it any more: nothing completes what
/// is held then.
pub struct StreamWriter {
    job: Option<Arc<Background>>,
    held: Vec<u8>,
}

impl StreamWriter {
    pub fn new(job: Option<Arc<Background>>) -> Self {
        Self {
            job,
            held: Vec::new(),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        let Some(job) = &self.job else { return };
        self.held.extend_from_slice(bytes);
        let whole = self.held.len() - unfinished(&self.held);
        job.write(&self.held[..whole]);
        self.held.drain(..whole);
    }
}

impl Drop for StreamWriter {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.write(&self.held);
        }
    }
}

/// The command as a person would type it: the script itself for `sh -c`.
fn command_line(argv: &[String]) -> String {
    let program = argv.first().map(|p| p.rsplit('/').next().unwrap_or(p));
    if matches!(program, Some("sh" | "bash" | "zsh" | "dash" | "ash")) {
        let mut args = argv[1..].iter();
        while let Some(flag) = args.next() {
            if !flag.starts_with('-') || flag.starts_with("--") {
                break;
            }
            if flag.ends_with('c') {
                if let Some(script) = args.next() {
                    return script.trim().to_string();
                }
                break;
            }
        }
    }
    shell_words::join(argv)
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

/// What a line shows once its carriage returns wrote over it.
fn after_returns(line: &str) -> &str {
    line.rsplit('\r')
        .find(|s| !s.trim().is_empty())
        .unwrap_or(line)
}

/// `text` without ANSI/VT escape sequences, as provider-claude-code's
/// `strip_escapes`: CSI, OSC and the other string sequences up to their BEL or
/// ST, two- and three-character escapes, a lone ESC.
fn strip_escapes(text: &str) -> String {
    if !text.contains([
        '\x1b', '\u{90}', '\u{98}', '\u{9b}', '\u{9d}', '\u{9e}', '\u{9f}',
    ]) {
        return text.to_string();
    }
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
                Some('\x20'..='\x2f') => {
                    while chars.next_if(|c| ('\x20'..='\x2f').contains(c)).is_some() {}
                    chars.next_if(|c| ('\x30'..='\x7e').contains(c));
                }
                Some('\x30'..='\x7e') => {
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
    while chars.next_if(|c| ('\x20'..='\x3f').contains(c)).is_some() {}
    chars.next_if(|c| ('\x40'..='\x7e').contains(c));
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

/// The bytes at the end that begin a character and don't finish it.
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

// ---------------------------------------------------------------------------
// The functions

/// The jobs the Chat of `session_ids` shows, with their handles.
async fn owned(session_ids: &[String]) -> Vec<(Arc<Mutex<JobHandle>>, Arc<Background>)> {
    let mut out = Vec::new();
    for handle in jobs::handles().await {
        let background = handle.lock().await.background.clone();
        if let Some(background) = background
            && background.owner.vouched
            && session_ids.iter().any(|id| id == background.session_id())
        {
            out.push((handle, background));
        }
    }
    out
}

async fn find(
    session_ids: &[String],
    id: &str,
) -> Result<(Arc<Mutex<JobHandle>>, Arc<Background>), ExecError> {
    owned(session_ids)
        .await
        .into_iter()
        .find(|(_, background)| background.id == id)
        .ok_or_else(|| ExecError::new("S211", format!("no such background job: {id}")))
}

pub async fn list(req: ListRequest) -> ListAnswer {
    let mut jobs = Vec::new();
    for (handle, background) in owned(&req.session_ids).await {
        jobs.push(background.view(&*handle.lock().await));
    }
    jobs.sort_by(|a, b| (a.started_at_ms, &a.id).cmp(&(b.started_at_ms, &b.id)));
    ListAnswer {
        jobs,
        now_ms: jobs::now_ms(),
    }
}

pub async fn read(req: ReadRequest) -> Result<ReadAnswer, ExecError> {
    let (handle, background) = find(&req.session_ids, &req.id).await?;
    // Both under the job's lock: a state that says it ended goes with the
    // whole output.
    let handle = handle.lock().await;
    let job = background.view(&handle);
    let part = background.live().output.read(req.after, req.limit);
    Ok(ReadAnswer {
        id: job.id,
        state: job.state,
        exit_code: job.exit_code,
        stopped_by: job.stopped_by,
        rev: job.rev,
        from: part.from,
        next: part.next,
        text: part.text,
        more: part.more,
        truncated: part.truncated,
    })
}

/// Stops a job for the person. A host job's process group is asked to end
/// (SIGTERM) and killed if it does not, by the task that owns the process.
pub async fn stop(req: StopRequest) -> Result<StopAnswer, ExecError> {
    let (handle, background) = find(&req.session_ids, &req.id).await?;
    let mut h = handle.lock().await;
    if h.ended_at_ms().is_some() {
        let state = background.view(&h).state.as_str();
        return Err(ExecError::new(
            "S210",
            format!("background job {} already ended ({state})", req.id),
        ));
    }
    let answer = |via| {
        Ok(StopAnswer {
            id: req.id.clone(),
            state: State::Stopping,
            via,
        })
    };
    if h.record.status == JobStatus::Killed || h.record.stopped_by.is_some() {
        return answer(Via::Pending);
    }
    let Some(pid) = h.host_pid else {
        // As shell::kill: nothing reaches the process in the sandbox, whose
        // answer ends the job.
        h.killed(Some(StoppedBy::User));
        return answer(Via::Pending);
    };
    // The command ended, and what still holds its output left its group: no
    // signal goes out, and the job ends now, by itself.
    if !crate::exec::host::group_runs(pid).await {
        background.stop.notify_one();
        return answer(Via::Pending);
    }
    background.ask_to_stop(&mut h.record, StoppedBy::User);
    drop(h);
    answer(Via::Signal)
}

// ---------------------------------------------------------------------------
// The notices

/// The client notices go through, installed once at startup; `None` in unit
/// tests, as in [`crate::job_events`].
static CLIENT: OnceLock<IIIClient> = OnceLock::new();

/// Sends a job's notices until it ended, one after the other.
pub fn follow(handle: Arc<Mutex<JobHandle>>, background: Arc<Background>) {
    tokio::spawn(async move {
        let mut last_output: Option<Instant> = None;
        loop {
            let pending = background.live().pending;
            let change = if pending.added {
                Change::Added
            } else if pending.state {
                Change::State
            } else if pending.output {
                let wait = last_output
                    .map(|at| OUTPUT_NOTICE_EVERY.saturating_sub(at.elapsed()))
                    .unwrap_or_default();
                if !wait.is_zero() {
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        // A change of state does not wait.
                        _ = background.changed.notified() => {}
                    }
                    continue;
                }
                last_output = Some(Instant::now());
                Change::Output
            } else if pending.ended {
                background.live().told = true;
                return;
            } else {
                background.changed.notified().await;
                continue;
            };
            let notice = {
                let h = handle.lock().await;
                // The notice carries the whole job, so it says all of it.
                let mut live = background.live();
                live.pending = Pending {
                    ended: live.pending.ended,
                    ..Pending::default()
                };
                drop(live);
                Notice {
                    job: background.view(&h),
                    change,
                    now_ms: jobs::now_ms(),
                }
            };
            if background.owner.vouched {
                send(notice).await;
            }
        }
    });
}

async fn send(notice: Notice) {
    #[cfg(test)]
    tests::record(&notice);
    let Some(iii) = CLIENT.get().filter(|iii| iii.is_observed(ON_CHANGED_FN)) else {
        return;
    };
    let Ok(payload) = serde_json::to_value(&notice) else {
        return;
    };
    let request = CallRequest {
        function_id: ON_CHANGED_FN.to_string(),
        payload,
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    if let Err(e) = iii.call(request).await {
        tracing::warn!(job = %notice.job.id, error = %e, "{ON_CHANGED_FN} call failed");
    }
}

/// The worker is closing: ends its host jobs and says so. How many it ended.
pub async fn close() -> usize {
    let killed = jobs::kill_running_host_jobs().await;
    flush().await;
    killed
}

/// Waits, briefly, until the notices of the jobs that ended are out: nothing
/// else tells the harness.
async fn flush() {
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        let mut unsent = false;
        for handle in jobs::handles().await {
            if let Some(background) = &handle.lock().await.background {
                let live = background.live();
                unsent |= live.pending.ended && !live.told;
            }
        }
        if !unsent || Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn register(iii: &IIIClient) {
    let _ = CLIENT.set(iii.clone());
    let internal = || serde_json::json!({ "internal": true });
    iii.register_function(
        LIST_FN,
        RegisterFunction::new_async(
            |req: ListRequest| async move { Ok::<_, Error>(list(req).await) },
        )
        .description(
            "Harness-internal: the background jobs the given harness session_ids own, with \
                 their command lines, for the person's Chat. Returns { jobs, now_ms }.",
        )
        .metadata(internal()),
    );
    iii.register_function(
        READ_FN,
        RegisterFunction::new_async(|req: ReadRequest| async move {
            read(req).await.map_err(Error::from)
        })
        .description(
            "Harness-internal: a background job's output, stdout and stderr as they came, from \
             the byte offset `after` (default: the newest). The newest 256 KiB are kept.",
        )
        .metadata(internal()),
    );
    iii.register_function(
        STOP_FN,
        RegisterFunction::new_async(|req: StopRequest| async move {
            stop(req).await.map_err(Error::from)
        })
        .description(
            "Harness-internal: stop a background job for the person. Returns { id, state: \
             \"stopping\", via }; shell::background::on-changed says when it ended.",
        )
        .metadata(internal()),
    );
    iii.register_function(
        ON_CHANGED_FN,
        RegisterFunction::new(|event: serde_json::Value| Ok::<_, Error>(event))
            .description(
                "Called when a background job a harness session owns is added, writes (at most 4 \
                 times a second) or changes state, with the job as shell::background::list \
                 answers it, `change` and `now_ms`. For the harness.",
            )
            .request_format(serde_json::json!(schemars::schema_for!(Notice)))
            .response_format(serde_json::json!(schemars::schema_for!(Notice)))
            .metadata(internal())
            .private(),
    );
}

#[cfg(test)]
mod tests;
