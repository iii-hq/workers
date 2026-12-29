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
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::engine::resolve_namespace;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::Delivered;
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
/// A shell that does not answer for this long took its jobs with it.
const LOST_GRACE: Duration = Duration::from_secs(30);
/// How often jobs that run are compared with their shells when no engine
/// worker change asks for it sooner.
const RECONCILE_EVERY: Duration = Duration::from_secs(60);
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
    /// A stop asked before is still on its way, or the command runs in a
    /// sandbox until its timeout.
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
}

// ---------------------------------------------------------------------------
// What the shells answer

/// A job as `shell::background::list` answers it and a notice carries it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    id: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

#[derive(Debug, Deserialize)]
struct Jobs {
    jobs: Vec<Job>,
}

#[derive(Debug, Deserialize)]
struct Output {
    state: State,
    #[serde(default)]
    exit_code: Option<i64>,
    #[serde(default)]
    stopped_by: Option<StoppedBy>,
    rev: u64,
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
    job: Job,
    /// Added to the shell's `rev`: being lost, and coming back, are changes
    /// the shell knows nothing of.
    #[serde(default)]
    rev_offset: u64,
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

    fn rev(&self) -> u64 {
        self.job.rev + self.rev_offset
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

    fn lose(&mut self, now_ms: u64) {
        self.lost_at_ms = Some(now_ms);
        self.missing_since = None;
        self.rev_offset += 1;
    }

    fn item(&self, root: &str) -> Item {
        let job = &self.job;
        let state = self.state();
        Item {
            id: job.id.clone(),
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
            rev: self.rev(),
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
    jobs: BTreeMap<String, Known>,
}

impl Conversation {
    /// What the shell of `namespace` says of a job now. `None`: nothing new.
    fn apply(&mut self, namespace: &str, job: Job, at: Instant) -> Option<Change> {
        let Some(known) = self.jobs.get_mut(&job.id) else {
            self.last_n += 1;
            self.jobs.insert(
                job.id.clone(),
                Known {
                    n: self.last_n,
                    namespace: namespace.to_string(),
                    job,
                    rev_offset: 0,
                    lost_at_ms: None,
                    forgotten: false,
                    untold: false,
                    missing_since: None,
                    seen: Some(at),
                },
            );
            return Some(Change::Added);
        };
        known.seen = Some(at);
        known.missing_since = None;
        known.forgotten = false;
        let untold = std::mem::take(&mut known.untold);
        if known.lost_at_ms.take().is_some() {
            // Its shell was only away. The apps have seen the last `rev`.
            known.rev_offset = (known.rev() + 1).saturating_sub(job.rev);
        } else if job.rev <= known.job.rev {
            // Notices may arrive out of order.
            return untold.then_some(Change::Output);
        } else if job.state == known.job.state {
            known.job = job;
            return Some(Change::Output);
        }
        known.job = job;
        Some(Change::State)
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
                let id = job.id.clone();
                match self.apply(&namespace, job, asked) {
                    Some(Change::Output) => {
                        if let Some(known) = self.jobs.get_mut(&id) {
                            known.untold = true;
                        }
                    }
                    Some(change) => changes.push((id, change)),
                    None => {}
                }
            }
            for (id, known) in &mut self.jobs {
                if known.namespace != namespace || known.lost_at_ms.is_some() {
                    continue;
                }
                match &listed {
                    // Said after the question: the answer is the older news.
                    Some(_) if known.seen.is_some_and(|seen| seen > asked) => {}
                    Some(ids) if ids.contains(id) || !sessions.contains(&known.job.session_id) => {}
                    // Its shell answers and has no such job: it restarted.
                    Some(_) if known.job.state.is_live() => {
                        known.lose(now_ms);
                        changes.push((id.clone(), Change::State));
                    }
                    // The person still sees how it ended.
                    Some(_) => known.forgotten = true,
                    None if known.job.state.is_live() => {
                        let since = *known.missing_since.get_or_insert(asked);
                        if asked.duration_since(since) >= LOST_GRACE {
                            known.lose(now_ms);
                            changes.push((id.clone(), Change::State));
                        }
                    }
                    None => {}
                }
            }
        }
        self.jobs.retain(|_, known| !known.is_over(now_ms));
        changes
    }

    fn items(&self, only: Option<&str>) -> Vec<Item> {
        let mut items: Vec<Item> = self
            .jobs
            .values()
            .filter(|known| only.is_none_or(|id| known.job.session_id == id))
            .map(|known| known.item(&self.session_id))
            .collect();
        items.sort_by_key(|item| (item.started_at_ms, item.n));
        items
    }

    fn has_live(&self) -> bool {
        self.jobs.values().any(|known| known.state().is_live())
    }
}

/// Every conversation's jobs. Cloned into [`Deps`].
#[derive(Clone, Default)]
pub struct Background {
    world: Arc<Mutex<World>>,
    /// The state was read, once.
    restored: Arc<tokio::sync::OnceCell<()>>,
    /// One write of a conversation at a time, so the last is the newest.
    saving: Arc<tokio::sync::Mutex<()>>,
    /// What changed and nobody was told yet, in the order it did.
    outbox: Arc<Mutex<VecDeque<Notice>>>,
    announcing: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct World {
    conversations: HashMap<String, Conversation>,
    /// The conversation a session belongs to, as looked up.
    roots: HashMap<String, String>,
    /// The namespaces whose shell is observed.
    watched: BTreeSet<String>,
}

impl Background {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn with<T>(&self, root: &str, f: impl FnOnce(&mut Conversation) -> T) -> T {
        let mut world = self.world();
        let conversation = world.conversations.entry(root.to_string()).or_default();
        conversation.session_id = root.to_string();
        f(conversation)
    }

    /// A job of `root`, when it is `only`'s.
    fn find(&self, root: &str, only: Option<&str>, id: &str) -> Option<Known> {
        self.world()
            .conversations
            .get(root)?
            .jobs
            .get(id)
            .filter(|known| only.is_none_or(|session| known.job.session_id == session))
            .cloned()
    }

    /// Says that `id` changed, once [`announce`] runs. Called with the change
    /// still locked: a list and a shell's notice apply theirs at once, and an
    /// app must not hear what a job wrote before that it exists.
    fn tell(&self, c: &Conversation, id: &str, change: Change, now_ms: u64) {
        if let Some(notice) = notice(c, id, change, now_ms) {
            self.outbox().push_back(notice);
        }
    }

    fn outbox(&self) -> MutexGuard<'_, VecDeque<Notice>> {
        self.outbox.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn live_roots(&self) -> Vec<String> {
        let world = self.world();
        let live = world.conversations.values().filter(|c| c.has_live());
        live.map(|c| c.session_id.clone()).collect()
    }

    fn any_missing(&self) -> bool {
        let world = self.world();
        let mut jobs = world.conversations.values().flat_map(|c| c.jobs.values());
        jobs.any(|known| known.missing_since.is_some())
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
/// jobs known, and tells who observes what changed.
async fn refresh(deps: &Deps, root: &str, mut sessions: BTreeSet<String>) {
    let mut namespaces = shells(deps).await;
    deps.background.with(root, |c| {
        for known in c.jobs.values() {
            sessions.insert(known.job.session_id.clone());
            namespaces.insert(known.namespace.clone());
        }
    });
    let asked = Instant::now();
    // Calling a function nobody registered is an error in the engine's log
    // each time, and an older shell has none of these.
    let absent = deps.function_known_absent(SHELL_LIST).await;
    let sessions_ref = &sessions;
    let answers = namespaces.into_iter().map(|namespace| async move {
        watch(deps, &namespace);
        let jobs = if absent {
            None
        } else {
            jobs_in(deps, &namespace, sessions_ref).await
        };
        (namespace, jobs)
    });
    let answers = futures_util::future::join_all(answers).await;
    let now_ms = now_ms();
    let changed = deps.background.with(root, |c| {
        let before = c.jobs.len();
        let changes = c.compare(&sessions, answers, asked, now_ms);
        for (id, change) in &changes {
            deps.background.tell(c, id, *change, now_ms);
        }
        c.jobs.len() < before || !changes.is_empty()
    });
    announce(deps).await;
    if changed {
        save(deps, root).await;
    }
    // Most conversations never have one.
    let mut world = deps.background.world();
    if world.conversations.get(root).is_some_and(|c| c.last_n == 0) {
        world.conversations.remove(root);
    }
}

fn notice(c: &Conversation, id: &str, change: Change, now_ms: u64) -> Option<Notice> {
    Some(Notice {
        item: c.jobs.get(id)?.item(&c.session_id),
        session_id: c.session_id.clone(),
        change,
        now_ms,
    })
}

/// Calls [`ON_CHANGED_ID`] with what is still to say, one at a time.
async fn announce(deps: &Deps) {
    let _one = deps.background.announcing.lock().await;
    loop {
        let next = deps.background.outbox().pop_front();
        let Some(notice) = next else { return };
        let payload = serde_json::to_value(notice).expect("a notice serializes");
        crate::events::emit_void(&deps.iii, ON_CHANGED_ID, payload).await;
    }
}

fn now_ms() -> u64 {
    AgentMessage::now_ms().max(0) as u64
}

// ---------------------------------------------------------------------------
// The conversation a session belongs to

/// The conversation `session_id` belongs to. `None` when the lookup failed:
/// the session may be any conversation's.
async fn root_of(deps: &Deps, session_id: &str) -> Option<String> {
    if let Some(root) = deps.background.world().roots.get(session_id) {
        return Some(root.clone());
    }
    let tree = crate::needs_you::tree(deps, session_id).await;
    if tree.failed {
        return None;
    }
    let root = tree.root_session_id;
    if tree.known {
        let mut world = deps.background.world();
        world.roots.insert(session_id.to_string(), root.clone());
    }
    Some(root)
}

/// The conversation of `session_id`, and the session itself when it is a
/// sub-agent's: only its own jobs are asked for then.
async fn asked_for(
    deps: &Deps,
    session_id: &str,
) -> Result<(String, Option<String>), HarnessError> {
    restore(deps).await;
    let root = root_of(deps, session_id).await.ok_or_else(|| {
        HarnessError::Dependency(format!("the session {session_id} could not be read"))
    })?;
    let only = (root != session_id).then(|| session_id.to_string());
    Ok((root, only))
}

// ---------------------------------------------------------------------------
// The state

/// Reads the jobs the last run of the harness knew, once.
async fn restore(deps: &Deps) {
    deps.background
        .restored
        .get_or_init(|| async {
            let timeout_ms = deps.cfg().await.session_timeout_ms;
            let kept = match crate::state::list_values::<Value>(&deps.iii, SCOPE, timeout_ms).await
            {
                Ok(kept) => kept,
                Err(error) => {
                    tracing::warn!(%error, "the background jobs known before could not be read");
                    return;
                }
            };
            let mut world = deps.background.world();
            for value in kept {
                // Null: a conversation whose jobs are gone.
                if let Ok(c) = serde_json::from_value::<Conversation>(value) {
                    world.conversations.entry(c.session_id.clone()).or_insert(c);
                }
            }
        })
        .await;
}

/// Keeps `root`'s jobs. Best effort: what is lost with it is a job's number,
/// and the end of one whose shell restarts while the harness does.
async fn save(deps: &Deps, root: &str) {
    let _one = deps.background.saving.lock().await;
    let kept = {
        let world = deps.background.world();
        let kept = world.conversations.get(root);
        kept.filter(|c| !c.jobs.is_empty())
            .map(|c| serde_json::to_value(c).expect("jobs serialize"))
    };
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let saved = match kept {
        Some(value) => crate::state::state_set(&deps.iii, SCOPE, root, value, timeout_ms).await,
        None => crate::state::state_delete(&deps.iii, SCOPE, root, timeout_ms).await,
    };
    if let Err(error) = saved {
        tracing::warn!(session_id = root, %error, "background jobs not kept");
    }
}

/// A deleted session's jobs go with it.
pub async fn forget(deps: &Deps, session_id: &str) {
    let root = {
        let mut world = deps.background.world();
        let root = world.roots.remove(session_id);
        world.roots.retain(|_, root| root != session_id);
        root.unwrap_or_else(|| session_id.to_string())
    };
    let changed = {
        let mut world = deps.background.world();
        if root == session_id {
            world.conversations.remove(session_id).is_some()
        } else {
            world.conversations.get_mut(&root).is_some_and(|c| {
                let before = c.jobs.len();
                c.jobs.retain(|_, known| known.job.session_id != session_id);
                c.jobs.len() != before
            })
        }
    };
    if changed {
        save(deps, &root).await;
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
    let (root, only) = asked_for(deps, &req.session_id).await?;
    let sessions = match &only {
        Some(session) => BTreeSet::from([session.clone()]),
        None => conversation_sessions(deps, &root).await?,
    };
    refresh(deps, &root, sessions).await;
    let now_ms = now_ms();
    let mut items = deps.background.with(&root, |c| c.items(only.as_deref()));
    items.retain(|item| {
        req.all
            || item.state.is_live()
            || item
                .ended_at_ms
                .is_some_and(|at| now_ms.saturating_sub(at) < ENDED_LISTED_MS)
    });
    Ok(ListAnswer { items, now_ms })
}

/// The conversation's session and its sub-agents'.
async fn conversation_sessions(deps: &Deps, root: &str) -> Result<BTreeSet<String>, HarnessError> {
    let tree = crate::functions::session_tree::collect(deps, root).await?;
    let mut sessions: BTreeSet<String> = tree.sessions.into_iter().map(|s| s.session_id).collect();
    let mut world = deps.background.world();
    for session in &sessions {
        world.roots.insert(session.clone(), root.to_string());
    }
    // One not stored (yet) has no tree; its shell may know it.
    sessions.insert(root.to_string());
    Ok(sessions)
}

/// The job `id` when it is the asked session's.
async fn known(
    deps: &Deps,
    root: &str,
    only: Option<&str>,
    id: &str,
) -> Result<Known, HarnessError> {
    if let Some(known) = deps.background.find(root, only, id) {
        return Ok(known);
    }
    let sessions = match only {
        Some(session) => BTreeSet::from([session.to_string()]),
        None => conversation_sessions(deps, root).await?,
    };
    refresh(deps, root, sessions).await;
    deps.background
        .find(root, only, id)
        .ok_or_else(|| no_item(id))
}

/// What the job is once its shell refused a call about it: asked again, since
/// it may have ended or gone meanwhile.
async fn again(deps: &Deps, root: &str, known: &Known) -> Option<Known> {
    refresh(deps, root, BTreeSet::from([known.job.session_id.clone()])).await;
    deps.background.find(root, None, &known.job.id)
}

fn shell_error(error: Error) -> HarnessError {
    match error {
        Error::Remote { message, .. } => HarnessError::Dependency(message),
        error => HarnessError::Dependency(error.to_string()),
    }
}

pub async fn read(deps: &Deps, req: ReadRequest) -> Result<ReadAnswer, HarnessError> {
    let (root, only) = asked_for(deps, &req.session_id).await?;
    let mut known = known(deps, &root, only.as_deref(), &req.id).await?;
    if known.has_output() {
        let payload = json!({
            "session_ids": [known.job.session_id],
            "id": req.id,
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
                    rev: output.rev + known.rev_offset,
                    output_gen: 0,
                    from: output.from,
                    next: output.next,
                    text: output.text,
                    more: output.more,
                    truncated: output.truncated,
                });
            }
            Err(error) => match again(deps, &root, &known).await {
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
        rev: known.rev(),
        output_gen: 0,
        from: end,
        next: end,
        text: String::new(),
        more: false,
        truncated: req.after.unwrap_or(0) < end,
    })
}

pub async fn stop(deps: &Deps, req: StopRequest) -> Result<StopAnswer, HarnessError> {
    let (root, only) = asked_for(deps, &req.session_id).await?;
    let known = known(deps, &root, only.as_deref(), &req.id).await?;
    if !known.state().is_live() {
        return Err(already_ended(&req.id, known.state()));
    }
    let payload = json!({ "session_ids": [known.job.session_id], "id": req.id });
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
        Err(error) => match again(deps, &root, &known).await {
            Some(now) if !now.state().is_live() => Err(already_ended(&req.id, now.state())),
            Some(_) => Err(shell_error(error)),
            None => Err(no_item(&req.id)),
        },
    }
}

// ---------------------------------------------------------------------------
// The shells' notices

async fn on_job_changed(deps: &Deps, namespace: Option<String>, event: Value) {
    let Ok(job) = serde_json::from_value::<Job>(event) else {
        tracing::warn!("{SHELL_ON_CHANGED} carried no job");
        return;
    };
    restore(deps).await;
    // A notice missed for want of its conversation comes with the next list.
    let Some(root) = root_of(deps, &job.session_id).await else {
        tracing::debug!(session_id = %job.session_id, "a background job of a session that could not be read");
        return;
    };
    let namespace = namespace.unwrap_or_else(own_shell);
    let id = job.id.clone();
    let now_ms = now_ms();
    let change = deps.background.with(&root, |c| {
        let change = c.apply(&namespace, job, Instant::now())?;
        deps.background.tell(c, &id, change, now_ms);
        Some(change)
    });
    let Some(change) = change else { return };
    announce(deps).await;
    if change != Change::Output {
        save(deps, &root).await;
    }
}

/// Observes the notices of `namespace`'s shell, once. The observer stays
/// pending until that shell registers the function: an older one never does.
pub fn watch(deps: &Deps, namespace: &str) {
    if !deps
        .background
        .world()
        .watched
        .insert(namespace.to_string())
    {
        return;
    }
    let iii = deps.iii.clone();
    let namespace = namespace.to_string();
    let _observer = crate::observers::keep(move || {
        let source = Source::function(SHELL_ON_CHANGED).capture([Capture::Output]);
        let source = if namespace == own_shell() {
            source
        } else {
            source.namespace(namespace.clone())
        };
        iii.observe(source, ON_JOB_CHANGED_ID)
    });
}

/// Compares the jobs that run with their shells: now, on every engine worker
/// change (a shell that restarted) and every [`RECONCILE_EVERY`], and sooner
/// while a shell does not answer.
async fn run(deps: Arc<Deps>) {
    restore(&deps).await;
    loop {
        for root in deps.background.live_roots() {
            refresh(&deps, &root, BTreeSet::new()).await;
        }
        let wait = if deps.background.any_missing() {
            LOST_GRACE + Duration::from_secs(1)
        } else {
            RECONCILE_EVERY
        };
        let _ = tokio::time::timeout(wait, deps.kicks.background.notified()).await;
    }
}

/// Registers the four functions and the target of the shells' notices, and
/// starts comparing what is known with the shells.
pub fn register(deps: &Arc<Deps>) {
    let target = deps.clone();
    deps.iii.register_function(
        ON_JOB_CHANGED_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target.clone();
            async move {
                // Only the engine's delivery: a direct call could put a
                // command in anyone's conversation.
                let delivery =
                    iii_sdk::current_invocation().is_some_and(|ctx| ctx.activation.is_some());
                if let Some(event) = delivered.output.filter(|_| delivery) {
                    on_job_changed(&deps, delivered.namespace, event).await;
                }
                Ok::<_, Error>(json!({ "ok": delivery }))
            }
        })
        .description(
            "Internal: put a shell worker's background job in its conversation and call \
             iii::background::on-changed (the observer target of shell::background::on-changed).",
        )
        .metadata(json!({ "internal": true })),
    );
    watch(deps, &own_shell());
    tokio::spawn(run(deps.clone()));
}

#[cfg(test)]
mod tests;
