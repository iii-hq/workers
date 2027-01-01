//! `iii::background::{list, read, stop, on-changed}` (chat-harnesses H26,
//! chat-activity D8): the commands an iii conversation's agents left running
//! with `shell::exec_bg`, with the wire the other harnesses already use, so the
//! apps show them without knowing whose they are.
//!
//! The shell worker runs the jobs, keeps their output and says what changes
//! (`shell::background::*`); it knows sessions only by id. This module puts a
//! job in its conversation (a sub-agent's is the conversation's too), numbers
//! it, and answers for it once the shell can't: a shell that restarts takes its
//! jobs with it, and an app keeps showing as running what nothing says ended.
//! So every job known here is kept in the harness's state while it matters, and
//! one its shell no longer has is `lost`.
//!
//! Agents reach none of it ([`BACKGROUND_SUFFIXES`] and `harness::*::on-*`): a
//! command line can hold a secret, and these stop another session's processes.
//!
//! [`BACKGROUND_SUFFIXES`]: crate::functions::harnesses::BACKGROUND_SUFFIXES

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::clients::engine::resolve_namespace;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::Delivered;
use crate::observers::Kept;
use crate::types::message::AgentMessage;

pub const LIST_ID: &str = "iii::background::list";
pub const LIST_DESC: &str = "Internal: the commands a conversation of the iii harness left \
     running with shell::exec_bg, its sub-agents' included (a sub-agent's session: its own), \
     oldest first. { items, now_ms }. By default the ones that run and those that ended in the \
     last minute; `all`: every one still kept.";
pub const READ_ID: &str = "iii::background::read";
pub const READ_DESC: &str = "Internal: a background command's output from the byte offset \
     `after` (default: the newest), stdout and stderr as they came. Read on from `next`.";
pub const STOP_ID: &str = "iii::background::stop";
pub const STOP_DESC: &str = "Internal: stop a background command for the person. Answers { id, \
     state: \"stopping\", via }; iii::background::on-changed says when it ended.";
pub const ON_CHANGED_ID: &str = "iii::background::on-changed";
pub const ON_CHANGED_DESC: &str = "Called when a background command of an iii conversation is \
     added, writes (at most 4 times a second) or changes state: the item as \
     iii::background::list answers it, plus session_id (the conversation), change (added | \
     output | state) and now_ms. Filter on input.session_id, or on \
     input.transcript_session_id for a sub-agent's own.";

/// The observer target of each shell's `shell::background::on-changed`.
pub const ON_JOB_CHANGED_ID: &str = "harness::background::on-job-changed";

const SHELL_LIST: &str = "shell::background::list";
const SHELL_READ: &str = "shell::background::read";
const SHELL_STOP: &str = "shell::background::stop";
const SHELL_ON_CHANGED: &str = "shell::background::on-changed";

/// State: the jobs of a conversation, by its root session.
pub const SCOPE: &str = "harness_background";

/// What ended in the last minute is still listed by default.
const ENDED_LISTED_MS: u64 = 60_000;
/// What its shell no longer has stays listed this long after it ended: as long
/// as a shell keeps one, unless its operator says otherwise.
const KEPT_MS: u64 = 3_600_000;
/// How far above what was told a kept `rev` is: a job that only writes has its
/// conversation written down once in this long. See [`Conversation::reserve`].
const REV_RESERVE_MS: u64 = 3_600_000;
/// A shell that does not answer for this long took its jobs with it.
const LOST_GRACE: Duration = Duration::from_secs(30);
/// How often jobs that run are compared with their shells when no engine
/// worker change asks for it sooner.
const RECONCILE_EVERY: Duration = Duration::from_secs(60);
/// The least time between two writes of what is known: a conversation is
/// written whole, and one that starts and ends many jobs changes all the time.
const SAVE_EVERY: Duration = Duration::from_millis(250);
/// The wait after the state did not answer.
const STATE_RETRY: Duration = Duration::from_secs(5);
/// The shells answer from memory; a slow answer is an unhealthy one.
const SHELL_TIMEOUT_MS: u64 = 5_000;

// ---------------------------------------------------------------------------
// The wire (H26; iii has shells only)

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// The conversation's session, or a sub-agent's for its own only.
    pub session_id: String,
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReadRequest {
    pub session_id: String,
    pub id: String,
    /// Read on from this byte offset; omitted: the newest `limit` bytes.
    #[serde(default)]
    pub after: Option<u64>,
    /// 65536 by default, at most 262144.
    #[serde(default)]
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub session_id: String,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Shell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    /// Asked to stop; it still runs.
    Stopping,
    Exited,
    Stopped,
    /// Its shell worker restarted or is gone.
    Lost,
}

impl State {
    fn is_live(self) -> bool {
        matches!(self, State::Running | State::Stopping)
    }

    fn as_str(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Stopping => "stopping",
            State::Exited => "exited",
            State::Stopped => "stopped",
            State::Lost => "lost",
        }
    }
}

/// Who stopped it: the person, the agent's `shell::kill`, or the host's cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StoppedBy {
    User,
    Agent,
    Timeout,
}

/// A background command, as `list` answers it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    /// Numbers the conversation's shells: shell 1, shell 2.
    pub n: u32,
    /// The call that started it; its own id when the shell did not say.
    pub tool_call_id: String,
    /// The session whose transcript holds that call: the conversation's, or a
    /// sub-agent's.
    pub transcript_session_id: String,
    /// The sub-agent's session, when a sub-agent started it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_session_id: Option<String>,
    /// Cut to 2 KiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Cut to 2 KiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub state: State,
    /// Only when `exited`; null when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<Option<i64>>,
    /// Only when `stopped`; null when nothing says why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<Option<StoppedBy>>,
    pub started_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_requested_at_ms: Option<u64>,
    /// The last line of output, without terminal escapes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_line: Option<String>,
    /// The output so far.
    pub bytes: u64,
    /// Up on every change of the item: apply a notice only when its `rev` is
    /// above the last applied.
    pub rev: u64,
    /// Up each time the output starts over, which a job's never does.
    pub output_gen: u64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListAnswer {
    /// Oldest first.
    pub items: Vec<Item>,
    /// The worker's clock.
    pub now_ms: u64,
}

/// A command's output from the byte offset `from` to `next`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReadAnswer {
    pub id: String,
    pub kind: Kind,
    pub state: State,
    /// Only when `exited`; null when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<Option<i64>>,
    /// Only when `stopped`; null when nothing says why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<Option<StoppedBy>>,
    pub rev: u64,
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

/// How the stop went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    /// The command's process group was signalled.
    Signal,
    /// A stop asked before is still on its way, the command runs in a sandbox
    /// until its timeout, or it had already ended and the item ends now.
    Pending,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StopAnswer {
    pub id: String,
    /// Always `stopping`.
    pub state: State,
    pub via: Via,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Output,
    State,
}

/// `iii::background::on-changed`'s payload.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Notice {
    #[serde(flatten)]
    pub item: Item,
    /// The conversation's session.
    pub session_id: String,
    pub change: Change,
    /// The worker's clock.
    pub now_ms: u64,
    /// The shell's id of the job, for this harness alone: an item's has its run in it, and
    /// when it was listed again.
    #[serde(skip)]
    #[schemars(skip)]
    job_id: String,
}

// ---------------------------------------------------------------------------
// What the shells answer

/// Who stopped a job, as its shell says it. A newer shell may name somebody this
/// harness doesn't know: that is "not known", and the rest of its answer stands.
fn known_stopper<'de, D: Deserializer<'de>>(from: D) -> Result<Option<StoppedBy>, D::Error> {
    let said = Option::<Value>::deserialize(from)?;
    Ok(said.and_then(|by| serde_json::from_value(by).ok()))
}

/// A job as `shell::background::list` answers it and a notice carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// This run's.
    id: String,
    /// The job's own. An older shell doesn't say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    job_id: Option<String>,
    session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exit_code: Option<i64>,
    #[serde(
        default,
        deserialize_with = "known_stopper",
        skip_serializing_if = "Option::is_none"
    )]
    stopped_by: Option<StoppedBy>,
    started_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop_requested_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_line: Option<String>,
    #[serde(default)]
    bytes: u64,
    rev: u64,
}

impl Job {
    fn job_id(&self) -> &str {
        let cut = || crate::functions::waiting::job_id(&self.id, self.started_at_ms as i64);
        self.job_id.as_deref().unwrap_or_else(cut)
    }
}

#[derive(Debug, Deserialize)]
struct Jobs {
    jobs: Vec<Job>,
}

#[derive(Debug, Deserialize)]
struct Output {
    state: State,
    #[serde(default)]
    exit_code: Option<i64>,
    #[serde(default, deserialize_with = "known_stopper")]
    stopped_by: Option<StoppedBy>,
    from: u64,
    next: u64,
    text: String,
    more: bool,
    truncated: bool,
}

#[derive(Debug, Deserialize)]
struct Stopping {
    via: Via,
}

// ---------------------------------------------------------------------------
// The jobs known, by conversation

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Known {
    n: u32,
    /// Where its shell runs.
    namespace: String,
    /// As its shell last said it. Its `rev` only orders what that shell says.
    job: Job,
    /// What the apps are told; see [`Known::raise`].
    #[serde(default)]
    rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lost_at_ms: Option<u64>,
    /// It ended and its shell has no record of it any more: pruned, or gone
    /// with a restart. Its output with it.
    #[serde(skip)]
    forgotten: bool,
    /// A list brought what it wrote before the shell's notice of it, which
    /// still tells the others: lists asked in a row must not tell it more
    /// often than the shell does.
    #[serde(skip)]
    untold: bool,
    /// Its shell stopped answering then.
    #[serde(skip)]
    missing_since: Option<Instant>,
    /// Its shell last spoke of it then; `None` for one read from the state.
    #[serde(skip)]
    seen: Option<Instant>,
}

impl Known {
    fn state(&self) -> State {
        match self.lost_at_ms {
            Some(_) => State::Lost,
            None => self.job.state,
        }
    }

    /// Something of the item changed: puts `rev` above all that was told of it.
    /// The apps drop a notice that is not above the last. The clock is above, as
    /// the harness hears of a job far less often than once a millisecond;
    /// provider-claude-code counts the same way. The shell's own `rev` is no
    /// count of that: it goes up with every write, a hundred times a millisecond
    /// in a burst.
    fn raise(&mut self, now_ms: u64) {
        self.rev = (self.rev + 1).max(now_ms);
    }

    /// Whether its shell can still say what it wrote.
    fn has_output(&self) -> bool {
        self.lost_at_ms.is_none() && !self.forgotten
    }

    fn is_over(&self, now_ms: u64) -> bool {
        let ended = self.ended_at_ms().unwrap_or(self.job.started_at_ms);
        !self.has_output() && now_ms.saturating_sub(ended) >= KEPT_MS
    }

    fn ended_at_ms(&self) -> Option<u64> {
        self.lost_at_ms.or(self.job.ended_at_ms)
    }

    /// Its shell has it no more, as was seen at `at`.
    fn lose(&mut self, at: Instant, now_ms: u64) {
        self.lost_at_ms = Some(now_ms);
        self.seen = Some(at);
        self.raise(now_ms);
    }

    /// What its shell said of it at `at`. `None`: nothing new.
    fn hear(&mut self, job: Job, at: Instant, now_ms: u64) -> Option<Change> {
        self.seen = self.seen.max(Some(at));
        self.missing_since = None;
        self.forgotten = false;
        let untold = std::mem::take(&mut self.untold);
        if job.rev <= self.job.rev {
            // Notices may arrive out of order.
            return untold.then_some(Change::Output);
        }
        let change = if job.state == self.job.state {
            Change::Output
        } else {
            Change::State
        };
        self.lost_at_ms = None;
        self.job = job;
        self.raise(now_ms);
        Some(change)
    }

    fn item(&self, id: &str, root: &str) -> Item {
        let job = &self.job;
        let state = self.state();
        Item {
            id: id.to_string(),
            kind: Kind::Shell,
            n: self.n,
            tool_call_id: job.tool_call_id.clone().unwrap_or_else(|| job.id.clone()),
            transcript_session_id: job.session_id.clone(),
            subagent_session_id: (job.session_id != root).then(|| job.session_id.clone()),
            command: job.command.clone(),
            description: job.description.clone(),
            state,
            exit_code: (state == State::Exited).then_some(job.exit_code),
            stopped_by: (state == State::Stopped).then_some(job.stopped_by),
            started_at_ms: job.started_at_ms,
            ended_at_ms: self.ended_at_ms(),
            stop_requested_at_ms: job.stop_requested_at_ms,
            last_line: job.last_line.clone(),
            bytes: job.bytes,
            rev: self.rev,
            output_gen: 0,
        }
    }
}

/// A conversation's jobs, as kept in [`SCOPE`] too.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Conversation {
    session_id: String,
    /// The last number given.
    last_n: u32,
    /// No `rev` above this was told; see [`Conversation::reserve`].
    #[serde(default)]
    rev_reserved: u64,
    /// By item: a job's own id, or `<id>~<when>` for one back after it was lost.
    jobs: BTreeMap<String, Known>,
}

impl Conversation {
    fn of(root: &str) -> Self {
        Conversation {
            session_id: root.to_string(),
            ..Conversation::default()
        }
    }

    /// What the shell of `namespace` said of a job at `at`: the item it changed.
    /// `None`: nothing new.
    fn apply(
        &mut self,
        namespace: &str,
        job: Job,
        at: Instant,
        now_ms: u64,
    ) -> Option<(String, Change)> {
        // Its record may be gone since it was lost, and an app may still show it.
        // Only a job older than a record is kept can be back from that; the name
        // does no harm to one that is only heard of late.
        let old = now_ms.saturating_sub(job.started_at_ms) >= KEPT_MS;
        let mut again = old && job.state.is_live();
        // The keys that begin with the job's id: its items, not a look at every
        // job for each one a shell lists.
        let from = (Bound::Included(&*job.id), Bound::Unbounded);
        let items = self.jobs.range_mut::<str, _>(from);
        let items = items
            .take_while(|(item, _)| item.starts_with(&job.id))
            .filter(|(_, known)| known.job.id == job.id);
        let mut when = now_ms;
        if let Some((item, known)) = items.max_by_key(|(_, known)| known.n) {
            let lost = known.lost_at_ms.is_some();
            // A job is only its own shell's to speak of. And this may be from
            // before that shell was seen without it.
            if known.namespace != namespace || (lost && known.seen >= Some(at)) {
                return None;
            }
            if !(lost && job.state.is_live()) {
                let change = known.hear(job, at, now_ms);
                return change.map(|change| (item.clone(), change));
            }
            // Its shell was only away. An open app takes no live news of an
            // item that ended, so the job goes on as another.
            known.missing_since = None;
            again = true;
            // The clock may have gone back since the last time, to its name.
            let last = item
                .strip_prefix(&*job.id)
                .and_then(|on| on.strip_prefix('~'));
            when = last
                .and_then(|when| when.parse::<u64>().ok())
                .map_or(now_ms, |last| now_ms.max(last + 1));
        }
        let id = match again {
            true => format!("{}~{when}", job.id),
            false => job.id.clone(),
        };
        self.last_n += 1;
        let mut known = Known {
            n: self.last_n,
            namespace: namespace.to_string(),
            job,
            rev: 0,
            lost_at_ms: None,
            forgotten: false,
            untold: false,
            missing_since: None,
            seen: Some(at),
        };
        known.raise(now_ms);
        self.jobs.insert(id.clone(), known);
        Some((id, Change::Added))
    }

    /// What the shells asked at `asked` answered for `sessions`: `None` for one
    /// that did not. Gives the items that changed, but for what they wrote: the
    /// shell's own notice tells that.
    fn compare(
        &mut self,
        sessions: &BTreeSet<String>,
        answers: Vec<(String, Option<Vec<Job>>)>,
        asked: Instant,
        now_ms: u64,
    ) -> Vec<(String, Change)> {
        let mut changes = Vec::new();
        for (namespace, jobs) in answers {
            let listed: Option<BTreeSet<String>> = jobs
                .as_ref()
                .map(|jobs| jobs.iter().map(|job| job.id.clone()).collect());
            let mut jobs = jobs.unwrap_or_default();
            // The numbers follow the order they started in.
            jobs.sort_by_key(|job| job.started_at_ms);
            for job in jobs {
                match self.apply(&namespace, job, asked, now_ms) {
                    Some((id, Change::Output)) => {
                        if let Some(known) = self.jobs.get_mut(&id) {
                            known.untold = true;
                        }
                    }
                    change => changes.extend(change),
                }
            }
            for (id, known) in &mut self.jobs {
                if known.namespace != namespace {
                    continue;
                }
                let lost = known.lost_at_ms.is_some();
                if let Some(jobs) = &listed {
                    // Said after the question: the answer is the older news.
                    let newer = known.seen.is_some_and(|seen| seen > asked);
                    if newer || !sessions.contains(&known.job.session_id) {
                        continue;
                    }
                    known.missing_since = None;
                    if lost || jobs.contains(&known.job.id) {
                        continue;
                    }
                    // Its shell answers and has no such job: it restarted.
                } else {
                    let since = *known.missing_since.get_or_insert(asked);
                    if lost || asked.duration_since(since) < LOST_GRACE {
                        continue;
                    }
                }
                if known.job.state.is_live() {
                    known.lose(asked, now_ms);
                    changes.push((id.clone(), Change::State));
                } else {
                    // The person still sees how it ended.
                    known.forgotten = true;
                }
            }
        }
        self.jobs.retain(|_, known| !known.is_over(now_ms));
        changes
    }

    fn items(&self, only: Option<&str>) -> Vec<Item> {
        let mut items: Vec<Item> = self
            .jobs
            .iter()
            .filter(|(_, known)| only.is_none_or(|id| known.job.session_id == id))
            .map(|(id, known)| known.item(id, &self.session_id))
            .collect();
        items.sort_by_key(|item| (item.started_at_ms, item.n));
        items
    }

    /// Keeps the `rev`s going up when the harness starts again under a clock
    /// that went back: what a job wrote is told and not written down, but a mark
    /// above it is, and the next run goes on from there. Whether it has to be
    /// written now.
    fn reserve(&mut self) -> bool {
        let told = self.jobs.values().map(|known| known.rev).max();
        let passed = told.filter(|told| *told > self.rev_reserved);
        if let Some(told) = passed {
            self.rev_reserved = told + REV_RESERVE_MS;
        }
        passed.is_some()
    }

    /// As read from the state, for the run that starts now.
    fn restored(mut self, now_ms: u64) -> Self {
        for known in self.jobs.values_mut() {
            known.rev = known.rev.max(self.rev_reserved);
            known.raise(now_ms);
            // Its shell may have been only away: asked at least once.
            known.missing_since = known.lost_at_ms.map(|_| Instant::now());
        }
        self
    }

    /// Whether one of its jobs is to be asked about though nobody looks: it
    /// runs, or was not in reach (lost for that, it may still be there).
    fn is_open(&self) -> bool {
        let mut jobs = self.jobs.values();
        jobs.any(|known| known.state().is_live() || known.missing_since.is_some())
    }

    /// Whether a job ended so long ago that only its shell may still keep it.
    fn has_old(&self, now_ms: u64) -> bool {
        let mut ended = self.jobs.values().filter_map(Known::ended_at_ms);
        ended.any(|at| now_ms.saturating_sub(at) >= KEPT_MS)
    }
}

/// Every conversation's jobs. Cloned into [`Deps`].
#[derive(Clone, Default)]
pub struct Background {
    world: Arc<Mutex<World>>,
    /// The state was read, once.
    restored: Arc<tokio::sync::OnceCell<()>>,
    /// Something to tell ([`announce`]).
    untold: Arc<Notify>,
    /// Something to write down ([`keep`]).
    unsaved: Arc<Notify>,
}

#[derive(Default)]
struct World {
    /// Only those with a job.
    conversations: HashMap<String, Conversation>,
    /// The conversation a session belongs to, as looked up.
    roots: HashMap<String, String>,
    /// The observer of each shell's notices, by the shell's namespace.
    watched: BTreeMap<String, Kept>,
    /// What changed and nobody was told yet, in the order it did.
    outbox: VecDeque<Notice>,
    /// The conversations whose jobs are not written down as they are.
    unsaved: BTreeSet<String>,
    /// The sessions the state had jobs of, until each is known to exist: one
    /// deleted while the harness was away left them there.
    unchecked: BTreeSet<String>,
    /// The sessions deleted in the last minutes; see [`World::deleted_since`].
    deleted: HashMap<String, Instant>,
}

impl World {
    /// Whether `session_id` was deleted after `since`: who looked it up before
    /// that must not bring its jobs back.
    fn deleted_since(&self, session_id: &str, since: Instant) -> bool {
        self.deleted.get(session_id).is_some_and(|at| *at >= since)
    }
}

impl Background {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Applies `f` to `root`'s jobs, looked up at `since`, and has what changed
    /// told and written down. The changes are queued with the jobs still
    /// locked: a list and a shell's notice apply theirs at once, and an app
    /// must not hear what a job wrote before that it exists.
    fn change(
        &self,
        root: &str,
        since: Instant,
        now_ms: u64,
        f: impl FnOnce(&mut Conversation) -> Vec<(String, Change)>,
    ) {
        let mut world = self.world();
        if world.deleted_since(root, since) {
            return;
        }
        let conversation = world.conversations.remove(root);
        let mut c = conversation.unwrap_or_else(|| Conversation::of(root));
        let before = c.jobs.len();
        let changes = f(&mut c);
        c.jobs
            .retain(|_, known| !world.deleted_since(&known.job.session_id, since));
        let notices = changes
            .iter()
            .filter_map(|(id, change)| notice(&c, id, *change, now_ms));
        world.outbox.extend(notices);
        // What it wrote isn't worth a write of its own: a `rev` never goes back
        // for want of it.
        let passed = c.reserve();
        let more = changes.iter().any(|(_, change)| *change != Change::Output);
        if passed || more || c.jobs.len() < before {
            world.unsaved.insert(root.to_string());
            self.unsaved.notify_one();
        }
        if !c.jobs.is_empty() {
            world.conversations.insert(root.to_string(), c);
        }
        if !changes.is_empty() {
            self.untold.notify_one();
        }
    }

    fn find(&self, asked: &Asked, id: &str) -> Option<Known> {
        let world = self.world();
        let known = world.conversations.get(&asked.root)?.jobs.get(id)?;
        let only = asked.only.as_ref();
        only.is_none_or(|session| known.job.session_id == *session)
            .then(|| known.clone())
    }

    fn items(&self, asked: &Asked) -> Vec<Item> {
        let world = self.world();
        let c = world.conversations.get(&asked.root);
        c.map(|c| c.items(asked.only.as_deref()))
            .unwrap_or_default()
    }

    /// The conversations whose jobs must be compared with their shells though
    /// nobody asks: one runs or was not in reach, or is to be forgotten.
    fn due(&self, now_ms: u64) -> Vec<String> {
        let world = self.world();
        let due = world.conversations.values();
        due.filter(|c| c.is_open() || c.has_old(now_ms))
            .map(|c| c.session_id.clone())
            .collect()
    }

    fn any_missing(&self) -> bool {
        let world = self.world();
        let mut jobs = world.conversations.values().flat_map(|c| c.jobs.values());
        jobs.any(|known| known.missing_since.is_some() && known.state().is_live())
    }
}

// ---------------------------------------------------------------------------
// The shells

/// Where background jobs may run: this harness's own shell, and every other
/// that lists `shell::exec_bg`, as `harness::stop` finds them.
async fn shells(deps: &Deps) -> BTreeSet<String> {
    let mut shells: BTreeSet<String> = deps
        .functions()
        .await
        .functions
        .iter()
        .filter(|f| f.function_id == "shell::exec_bg")
        .map(|f| f.namespace.clone())
        .collect();
    shells.insert(own_shell());
    shells
}

fn own_shell() -> String {
    resolve_namespace(SHELL_LIST, None)
}

async fn call_shell(
    deps: &Deps,
    function_id: &str,
    namespace: &str,
    payload: Value,
) -> Result<Value, Error> {
    let request: iii_sdk::protocol::CallRequestWithMetadata = iii_sdk::protocol::CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(SHELL_TIMEOUT_MS),
    }
    .into();
    let request = if namespace == own_shell() {
        request
    } else {
        request.namespace(namespace.to_string())
    };
    deps.iii.call(request).await
}

/// The jobs a shell has of `sessions`; `None` when it does not answer, or is
/// too old to.
async fn jobs_in(deps: &Deps, namespace: &str, sessions: &BTreeSet<String>) -> Option<Vec<Job>> {
    let answer = call_shell(
        deps,
        SHELL_LIST,
        namespace,
        json!({ "session_ids": sessions }),
    )
    .await
    .inspect_err(|error| tracing::debug!(%error, namespace, "{SHELL_LIST} failed"))
    .ok()?;
    serde_json::from_value::<Jobs>(answer)
        .inspect_err(|error| tracing::warn!(%error, namespace, "{SHELL_LIST} answered no jobs"))
        .ok()
        .map(|answer| answer.jobs)
}

/// Compares `root`'s jobs with what the shells have of `sessions` and of the
/// jobs known. The conversation was there at `since`.
///
/// `heard`: one of them just answered. The functions list may not have it yet, a
/// moment after it came back.
async fn refresh(
    deps: &Deps,
    root: &str,
    mut sessions: BTreeSet<String>,
    since: Instant,
    heard: bool,
) {
    let mut namespaces = shells(deps).await;
    if let Some(c) = deps.background.world().conversations.get(root) {
        for known in c.jobs.values() {
            sessions.insert(known.job.session_id.clone());
            namespaces.insert(known.namespace.clone());
        }
    }
    let asked = Instant::now();
    // Calling a function nobody registered is an error in the engine's log
    // each time, and an older shell has none of these.
    let absent = !heard && deps.function_known_absent(SHELL_LIST).await;
    let sessions_ref = &sessions;
    let answers = namespaces.into_iter().map(|namespace| async move {
        observe(deps, &namespace);
        let jobs = if absent {
            None
        } else {
            jobs_in(deps, &namespace, sessions_ref).await
        };
        (namespace, jobs)
    });
    let answers = futures_util::future::join_all(answers).await;
    let now_ms = now_ms();
    deps.background.change(root, since, now_ms, |c| {
        c.compare(&sessions, answers, asked, now_ms)
    });
}

fn notice(c: &Conversation, id: &str, change: Change, now_ms: u64) -> Option<Notice> {
    let known = c.jobs.get(id)?;
    Some(Notice {
        item: known.item(id, &c.session_id),
        session_id: c.session_id.clone(),
        change,
        now_ms,
        job_id: known.job.job_id().to_string(),
    })
}

/// Calls [`ON_CHANGED_ID`] with what is still to say, in order.
async fn announce(deps: &Deps) {
    loop {
        let next = deps.background.world().outbox.pop_front();
        let Some(notice) = next else { return };
        let ended = (!notice.item.state.is_live()).then(|| notice.job_id.clone());
        let payload = serde_json::to_value(notice).expect("a notice serializes");
        crate::events::emit_void(&deps.iii, ON_CHANGED_ID, payload).await;
        if let Some(job_id) = ended {
            crate::functions::waiting::job_ended(deps, &job_id).await;
        }
    }
}

fn now_ms() -> u64 {
    AgentMessage::now_ms().max(0) as u64
}

// ---------------------------------------------------------------------------
// The conversation a session belongs to

/// The conversation `session_id` belongs to; `None` when there is no such
/// session (any more). An error when it could not be read: it may be any
/// conversation's.
async fn root_of(deps: &Deps, session_id: &str) -> Result<Option<String>, HarnessError> {
    if let Some(root) = deps.background.world().roots.get(session_id) {
        return Ok(Some(root.clone()));
    }
    let since = Instant::now();
    let tree = crate::needs_you::tree(deps, session_id).await;
    if tree.failed {
        return Err(HarnessError::Dependency(format!(
            "the session {session_id} could not be read"
        )));
    }
    if !tree.known && tree.parent_session_id.is_none() {
        return Ok(None);
    }
    let root = tree.root_session_id;
    let mut world = deps.background.world();
    if tree.known && !world.deleted_since(session_id, since) {
        world.roots.insert(session_id.to_string(), root.clone());
    }
    Ok(Some(root))
}

/// What a request may see.
struct Asked {
    /// The conversation.
    root: String,
    /// The session asked for, when it is a sub-agent's: its own jobs only.
    only: Option<String>,
    /// Before it was looked up.
    since: Instant,
}

/// `None`: there is no session `session_id`.
async fn asked_for(deps: &Deps, session_id: &str) -> Result<Option<Asked>, HarnessError> {
    restore(deps).await?;
    let since = Instant::now();
    let root = root_of(deps, session_id).await?;
    Ok(root.map(|root| Asked {
        only: (root != session_id).then(|| session_id.to_string()),
        root,
        since,
    }))
}

// ---------------------------------------------------------------------------
// The state

/// Reads the jobs the last run of the harness knew, once. Until that worked
/// nothing is taken in: it would be written over them.
async fn restore(deps: &Deps) -> Result<(), HarnessError> {
    let read = || async {
        let timeout_ms = deps.cfg().await.session_timeout_ms;
        let kept = crate::state::list_values::<Value>(&deps.iii, SCOPE, timeout_ms).await?;
        let now_ms = now_ms();
        let mut world = deps.background.world();
        for value in kept {
            // Null: a conversation whose jobs are gone.
            let Ok(c) = serde_json::from_value::<Conversation>(value) else {
                continue;
            };
            let c = c.restored(now_ms);
            for known in c.jobs.values() {
                world.unchecked.insert(known.job.session_id.clone());
            }
            world.unchecked.insert(c.session_id.clone());
            world.conversations.insert(c.session_id.clone(), c);
        }
        Ok(())
    };
    let restored = deps.background.restored.get_or_try_init(read).await;
    restored.map(|_| ()).inspect_err(|error: &HarnessError| {
        tracing::warn!(%error, "the background jobs known before could not be read");
    })
}

/// Writes down the conversations that changed, or removes them; whether the
/// state took them all. Best effort: what is lost with one is a job's number,
/// and the end of one whose shell restarts while the harness does.
async fn keep(deps: &Deps) -> bool {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let unsaved = std::mem::take(&mut deps.background.world().unsaved);
    let mut all = true;
    for root in unsaved {
        // As it is now, and without holding anything while the state writes.
        let kept = {
            let world = deps.background.world();
            let kept = world.conversations.get(&root);
            kept.map(|c| serde_json::to_value(c).expect("jobs serialize"))
        };
        let saved = match kept {
            Some(value) => {
                crate::state::state_set(&deps.iii, SCOPE, &root, value, timeout_ms).await
            }
            None => crate::state::state_delete(&deps.iii, SCOPE, &root, timeout_ms).await,
        };
        if let Err(error) = saved {
            tracing::warn!(session_id = root, %error, "background jobs not kept");
            deps.background.world().unsaved.insert(root);
            all = false;
        }
    }
    all
}

/// A deleted session's jobs go with it.
pub async fn forget(deps: &Deps, session_id: &str) {
    let mut world = deps.background.world();
    let now = Instant::now();
    // Nothing that looked a session up takes longer.
    world
        .deleted
        .retain(|_, at| now.duration_since(*at) < Duration::from_secs(300));
    world.deleted.insert(session_id.to_string(), now);
    world
        .roots
        .retain(|session, root| session != session_id && root != session_id);
    world.unchecked.remove(session_id);
    let mut changed = Vec::new();
    // By its jobs: after a restart nothing else says whose a sub-agent is.
    world.conversations.retain(|root, c| {
        let before = c.jobs.len();
        c.jobs
            .retain(|_, known| root != session_id && known.job.session_id != session_id);
        if c.jobs.len() < before {
            changed.push(root.clone());
        }
        !c.jobs.is_empty()
    });
    if !changed.is_empty() {
        world.unsaved.extend(changed);
        deps.background.unsaved.notify_one();
    }
}

// ---------------------------------------------------------------------------
// The functions

fn no_item(id: &str) -> HarnessError {
    HarnessError::InvalidRequest(format!("This conversation has no background task {id}."))
}

fn already_ended(id: &str, state: State) -> HarnessError {
    HarnessError::InvalidRequest(format!(
        "The background task {id} already ended ({}).",
        state.as_str()
    ))
}

pub async fn list(deps: &Deps, req: ListRequest) -> Result<ListAnswer, HarnessError> {
    let mut items = Vec::new();
    if let Some(asked) = asked_for(deps, &req.session_id).await? {
        look(deps, &asked).await?;
        items = deps.background.items(&asked);
    }
    let now_ms = now_ms();
    items.retain(|item| {
        req.all
            || item.state.is_live()
            || item
                .ended_at_ms
                .is_some_and(|at| now_ms.saturating_sub(at) < ENDED_LISTED_MS)
    });
    Ok(ListAnswer { items, now_ms })
}

/// Asks the shells for all that `asked` may see.
async fn look(deps: &Deps, asked: &Asked) -> Result<(), HarnessError> {
    let sessions = match &asked.only {
        Some(session) => BTreeSet::from([session.clone()]),
        None => conversation_sessions(deps, asked).await?,
    };
    refresh(deps, &asked.root, sessions, asked.since, false).await;
    Ok(())
}

/// The conversation's session and its sub-agents'.
async fn conversation_sessions(
    deps: &Deps,
    asked: &Asked,
) -> Result<BTreeSet<String>, HarnessError> {
    let tree = crate::functions::session_tree::collect(deps, &asked.root).await?;
    let sessions: BTreeSet<String> = tree.sessions.into_iter().map(|s| s.session_id).collect();
    let mut world = deps.background.world();
    for session in &sessions {
        if !world.deleted_since(session, asked.since) {
            world.roots.insert(session.clone(), asked.root.clone());
        }
    }
    Ok(sessions)
}

/// The job `id` when it is the asked session's, and what may be seen with it.
async fn known(deps: &Deps, session_id: &str, id: &str) -> Result<(Asked, Known), HarnessError> {
    let Some(asked) = asked_for(deps, session_id).await? else {
        return Err(no_item(id));
    };
    if let Some(known) = deps.background.find(&asked, id) {
        return Ok((asked, known));
    }
    look(deps, &asked).await?;
    let known = deps.background.find(&asked, id);
    known.map(|known| (asked, known)).ok_or_else(|| no_item(id))
}

/// What the item `id` is once its shell refused a call about it with `error`:
/// asked again, since it may have ended or gone meanwhile.
async fn again(
    deps: &Deps,
    asked: &Asked,
    id: &str,
    known: &Known,
    error: &Error,
) -> Option<Known> {
    let sessions = BTreeSet::from([known.job.session_id.clone()]);
    // The shell's own word that it has no such job.
    let heard = matches!(error, Error::Remote { code, .. } if code == "S211");
    refresh(deps, &asked.root, sessions, asked.since, heard).await;
    deps.background.find(asked, id)
}

fn shell_error(error: Error) -> HarnessError {
    match error {
        Error::Remote { message, .. } => HarnessError::Dependency(message),
        error => HarnessError::Dependency(error.to_string()),
    }
}

pub async fn read(deps: &Deps, req: ReadRequest) -> Result<ReadAnswer, HarnessError> {
    let (asked, mut known) = known(deps, &req.session_id, &req.id).await?;
    if known.has_output() {
        let payload = json!({
            "session_ids": [known.job.session_id],
            "id": known.job.id,
            "after": req.after,
            "limit": req.limit,
        });
        match call_shell(deps, SHELL_READ, &known.namespace, payload).await {
            Ok(answer) => {
                let output: Output = serde_json::from_value(answer)
                    .map_err(|error| HarnessError::Dependency(format!("{SHELL_READ}: {error}")))?;
                return Ok(ReadAnswer {
                    id: req.id,
                    kind: Kind::Shell,
                    state: output.state,
                    exit_code: (output.state == State::Exited).then_some(output.exit_code),
                    stopped_by: (output.state == State::Stopped).then_some(output.stopped_by),
                    // From before the shell was asked: what it answered is at
                    // least as new.
                    rev: known.rev,
                    output_gen: 0,
                    from: output.from,
                    next: output.next,
                    text: output.text,
                    more: output.more,
                    truncated: output.truncated,
                });
            }
            Err(error) => match again(deps, &asked, &req.id, &known, &error).await {
                Some(now) if !now.has_output() => known = now,
                Some(_) => return Err(shell_error(error)),
                None => return Err(no_item(&req.id)),
            },
        }
    }
    // Its output went with its shell.
    let end = known.job.bytes;
    let state = known.state();
    Ok(ReadAnswer {
        id: req.id,
        kind: Kind::Shell,
        state,
        exit_code: (state == State::Exited).then_some(known.job.exit_code),
        stopped_by: (state == State::Stopped).then_some(known.job.stopped_by),
        rev: known.rev,
        output_gen: 0,
        from: end,
        next: end,
        text: String::new(),
        more: false,
        truncated: req.after.unwrap_or(0) < end,
    })
}

pub async fn stop(deps: &Deps, req: StopRequest) -> Result<StopAnswer, HarnessError> {
    let (asked, known) = known(deps, &req.session_id, &req.id).await?;
    if !known.state().is_live() {
        return Err(already_ended(&req.id, known.state()));
    }
    let payload = json!({ "session_ids": [known.job.session_id], "id": known.job.id });
    match call_shell(deps, SHELL_STOP, &known.namespace, payload).await {
        Ok(answer) => {
            let Stopping { via } = serde_json::from_value(answer)
                .map_err(|error| HarnessError::Dependency(format!("{SHELL_STOP}: {error}")))?;
            Ok(StopAnswer {
                id: req.id,
                state: State::Stopping,
                via,
            })
        }
        Err(error) => match again(deps, &asked, &req.id, &known, &error).await {
            Some(now) if !now.state().is_live() => Err(already_ended(&req.id, now.state())),
            Some(_) => Err(shell_error(error)),
            None => Err(no_item(&req.id)),
        },
    }
}

// ---------------------------------------------------------------------------
// The shells' notices

/// [`ON_JOB_CHANGED_ID`]'s answer: whether it was a shell's word.
#[derive(Debug, Serialize, JsonSchema)]
struct DeliveryAck {
    ok: bool,
}

/// The target of the observers of [`observe`]. Only what one of them delivers
/// is a shell's word: a direct call, or another observer with this target,
/// could put a command in anyone's conversation, or end one there.
async fn on_delivery(deps: &Deps, delivered: Delivered<Value>) -> bool {
    let activation = iii_sdk::current_invocation().and_then(|ctx| ctx.activation);
    let shell = activation.and_then(|activation| {
        let world = deps.background.world();
        let mut shells = world.watched.iter();
        shells
            .find(|(_, kept)| kept.id().as_ref() == Some(&activation.observer_id))
            .map(|(namespace, _)| namespace.clone())
    });
    let Some(namespace) = shell else {
        tracing::warn!(
            function_id = %delivered.function_id,
            "{ON_JOB_CHANGED_ID} called by no observer of a shell's"
        );
        return false;
    };
    if let Some(event) = delivered.output {
        on_job_changed(deps, &namespace, event).await;
    }
    true
}

async fn on_job_changed(deps: &Deps, namespace: &str, event: Value) {
    let Ok(job) = serde_json::from_value::<Job>(event) else {
        tracing::warn!("{SHELL_ON_CHANGED} carried no job");
        return;
    };
    let heard = Instant::now();
    let session_id = job.session_id.clone();
    let asked = match asked_for(deps, &session_id).await {
        Ok(Some(asked)) => asked,
        // It ended with the conversation that was deleted.
        Ok(None) => return,
        // It comes with the next list.
        Err(error) => {
            tracing::debug!(session_id, %error, "a background job's change was missed");
            return;
        }
    };
    let now_ms = now_ms();
    deps.background
        .change(&asked.root, asked.since, now_ms, |c| {
            let change = c.apply(namespace, job, heard, now_ms);
            change.into_iter().collect()
        });
}

/// Observes the notices of `namespace`'s shell, once. The observer stays
/// pending until that shell registers the function: an older one never does.
fn observe(deps: &Deps, namespace: &str) {
    let mut world = deps.background.world();
    if world.watched.contains_key(namespace) {
        return;
    }
    let iii = deps.iii.clone();
    let shell = namespace.to_string();
    let kept = crate::observers::keep(move || {
        let source = Source::function(SHELL_ON_CHANGED).capture([Capture::Output]);
        let source = if shell == own_shell() {
            source
        } else {
            source.namespace(shell.clone())
        };
        iii.observe(source, ON_JOB_CHANGED_ID)
    });
    world.watched.insert(namespace.to_string(), kept);
}

/// Hears from now on of the jobs of `namespace`'s shell, which is about to be
/// given one. Only of one that is there: an agent writes the namespace.
pub async fn watch(deps: &Deps, namespace: &str) {
    if shells(deps).await.contains(namespace) {
        observe(deps, namespace);
    }
}

/// Compares the jobs that run with their shells: now, on every engine worker
/// change (a shell that restarted) and every [`RECONCILE_EVERY`], and sooner
/// while a shell does not answer.
async fn run(deps: Deps) {
    while restore(&deps).await.is_err() {
        tokio::time::sleep(STATE_RETRY).await;
    }
    loop {
        sweep(&deps).await;
        let wait = if deps.background.any_missing() {
            LOST_GRACE + Duration::from_secs(1)
        } else {
            RECONCILE_EVERY
        };
        let _ = tokio::time::timeout(wait, deps.kicks.background.notified()).await;
    }
}

async fn sweep(deps: &Deps) {
    // One whose jobs came from the state may have been deleted meanwhile.
    let unchecked = std::mem::take(&mut deps.background.world().unchecked);
    for session_id in unchecked {
        match root_of(deps, &session_id).await {
            Ok(Some(_)) => {}
            Ok(None) => forget(deps, &session_id).await,
            Err(_) => {
                deps.background.world().unchecked.insert(session_id);
            }
        }
    }
    // Those a pipe's step may give a job to, too.
    for namespace in shells(deps).await {
        observe(deps, &namespace);
    }
    let since = Instant::now();
    for root in deps.background.due(now_ms()) {
        refresh(deps, &root, BTreeSet::new(), since, false).await;
    }
}

/// Registers the target of the shells' notices, and starts comparing what is
/// known with the shells, telling what changes and writing it down. Each is a
/// task of its own: the engine drops notices when too many of them wait here.
///
/// Before `harness::turn` is registered, which lets queued turns go on: nobody
/// hears later of a job one of them starts and that ends at once.
pub fn register(deps: &Arc<Deps>) {
    let target = deps.clone();
    deps.iii.register_function(
        ON_JOB_CHANGED_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target.clone();
            async move {
                Ok::<_, Error>(DeliveryAck {
                    ok: on_delivery(&deps, delivered).await,
                })
            }
        })
        .description(
            "Internal: put a shell worker's background job in its conversation and call \
             iii::background::on-changed (the observer target of shell::background::on-changed).",
        )
        .metadata(json!({ "internal": true })),
    );
    observe(deps, &own_shell());
    let deps: Deps = Deps::clone(deps);
    tokio::spawn(run(deps.clone()));
    tokio::spawn(tell(deps.clone()));
    tokio::spawn(save(deps));
}

async fn tell(deps: Deps) {
    loop {
        deps.background.untold.notified().await;
        announce(&deps).await;
    }
}

async fn save(deps: Deps) {
    loop {
        deps.background.unsaved.notified().await;
        while !keep(&deps).await {
            tokio::time::sleep(STATE_RETRY).await;
        }
        tokio::time::sleep(SAVE_EVERY).await;
    }
}

#[cfg(test)]
mod tests;
