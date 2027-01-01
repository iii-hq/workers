//! `harness::stop` — request cancellation of an in-flight turn (harness.md §
//! `harness::stop`). Sets the abort flag the next step observes and aborts an
//! in-flight stream via `router::abort`. The cascade to spawned children
//! layers on with sub-agents.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::calling_chat::Sender;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::stack::boxed;
use crate::types::message::AgentMessage;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub session_id: String,
    /// Omit to stop the current turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// For a stop that means no more turns: a session parked while observing has no
    /// turn to cancel, so also record the stop on it. Its observer's deadline then
    /// retires it without starting a turn, and the last one ends the session as
    /// cancelled; a delivery still notifies it. Omit to leave a parked session to
    /// end on its observer's next notification, its deadline included.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet_deadlines: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StopResponse {
    pub stopping: bool,
}

/// A stop no chat asked for.
pub async fn handle(deps: &Deps, req: StopRequest) -> Result<StopResponse, HarnessError> {
    handle_by(deps, req, deps.cancels.tick(None), None).await
}

/// The registered `harness::stop`: [`handle`], naming the chat whose agent
/// calls ([`crate::calling_chat`]) on every turn it stops.
pub async fn handle_call(deps: &Deps, req: StopRequest) -> Result<StopResponse, HarnessError> {
    // Before anything is awaited: what a person sends from here on is not what
    // was stopped.
    let asked_at = deps.cancels.tick(None);
    let by = crate::calling_chat::current(deps).await;
    // Boxed: a stop's future is deep.
    boxed(|| handle_by(deps, req, asked_at, by.as_ref())).await
}

async fn handle_by(
    deps: &Deps,
    req: StopRequest,
    asked_at: i64,
    by: Option<&Sender>,
) -> Result<StopResponse, HarnessError> {
    // First: a foreign session has no `TurnRecord`, so the checks below
    // would answer `stopping: false` and start the repair.
    if let Some(answer) = super::ext_turn::stop_soon(deps, &req, by).await? {
        return Ok(answer);
    }
    let cfg = deps.cfg().await;
    if let Some(want) = &req.turn_id
        && crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
            .is_none_or(|r| &r.turn_id != want)
    {
        return Ok(StopResponse { stopping: false });
    }
    deps.cancels.note_stop(&req.session_id, asked_at, by);
    let tree = match super::session_tree::collect(deps, &req.session_id).await {
        Ok(tree) if tree.complete || tree.sessions.is_empty() => tree,
        refused => {
            // The turn goes on, and so does what waits for its end.
            deps.cancels.forget_stop(&req.session_id, asked_at);
            let incomplete = || HarnessError::InvalidRequest("incomplete cancellation tree".into());
            return Err(refused.err().unwrap_or_else(incomplete));
        }
    };
    // A stopped tree waits on no child report. Drop them before any child is signalled:
    // a child that completes during the stop must find none, and a parked node must not
    // wait on a child that is itself parked. Lock-free, as a running turn holds its lock.
    let mut dropped = Vec::new();
    for node in &tree.sessions {
        let reports = crate::child_report::drop_own_reports(deps, &node.session_id).await;
        dropped.push((node.session_id.clone(), reports));
    }
    // Signal all descendants before waiting for a single busy session lock. A failed read
    // must not return early: the dropped reports' parents still need `close_parked`.
    let mut done = Done::default();
    let mut nodes = Vec::with_capacity(tree.sessions.len());
    for node in tree.sessions {
        let mut node = Node {
            session_id: node.session_id,
            asked_at,
            turn_id: None,
            found: true,
            runs: false,
            compacts: false,
        };
        deps.cancels.note_stop(&node.session_id, asked_at, by);
        let read =
            crate::state::get_turn_unhydrated(&deps.iii, &node.session_id, cfg.session_timeout_ms)
                .await;
        match read {
            Ok(Some(record)) => {
                node.asked_at = deps.cancels.later_than(asked_at, record.written_at);
                node.runs = !record.status.is_terminal() && !record.began_after(node.asked_at);
                node.compacts = record.compacting.is_some();
                if node.runs {
                    let first = first_stopper(&record, by);
                    deps.cancels.stop(&record.turn_id, node.asked_at, first);
                }
                node.turn_id = Some(record.turn_id);
            }
            // Another harness may run it; it hears of the stop below.
            Ok(None) => {
                node.turn_id = super::ext_turn::running_turn(deps, &node.session_id).await;
                node.runs = node.turn_id.is_some();
            }
            Err(error) => {
                node.found = false;
                done.errors.push(error.to_string());
            }
        }
        // Said here: it may end, and the next one begin, before it is looked at
        // again below.
        done.stopping |= node.runs;
        nodes.push(node);
    }
    let accepted = done.stopping;
    let plan = Plan {
        root: req.session_id,
        quiet_deadlines: req.quiet_deadlines,
        noted_at: asked_at,
        by: by.cloned(),
        turns: nodes.iter().map(Node::turn).collect(),
        dropped,
        swept: Default::default(),
    };
    let (running, idle): (Vec<_>, Vec<_>) = nodes.into_iter().partition(|node| node.runs);
    // Sessions without a running turn come first, and are waited for: nobody holds
    // their locks for long, and a caller that disposes their observers next relies on
    // the flag this leaves on them.
    let first = {
        let (deps, plan) = (deps.clone(), plan.clone());
        async move { stop_idle(&deps, &plan, idle).await }
    };
    if let Some(idle) = within(first, accepted.then_some(FREE_WITHIN)).await? {
        done.stopping |= idle.stopping;
        done.errors.extend(idle.errors);
    }
    let is_busy = |node: &Node| deps.locks.try_guard(&node.session_id).is_none();
    let patience = if running.iter().any(is_busy) {
        BUSY_WITHIN
    } else {
        FREE_WITHIN
    };
    let failed = !done.errors.is_empty();
    let notes = plan.notes(&running);
    let sessions: Vec<_> = plan.turns.iter().map(|(id, _)| id.clone()).collect();
    let swept = plan.swept.clone();
    let rest = {
        let deps = deps.clone();
        async move { settle(&deps, &plan, running, done).await }
    };
    // A session that could not be read or flagged is said, so the caller waits for it.
    if let Some(answer) = within(rest, (accepted && !failed).then_some(patience)).await? {
        return answer;
    }
    // Now, not when the locks are free: the jobs of the turns that were stopped must
    // not outlive them, and by then the person's next turn can have jobs of its own.
    swept.store(true, std::sync::atomic::Ordering::SeqCst);
    let sweep = {
        let deps = deps.clone();
        async move { kill_session_jobs(&deps, sessions).await }
    };
    let (_, answer) = tokio::join!(within(sweep, Some(NOTED_WITHIN)), answer_early(deps, notes));
    Ok(answer)
}

/// Stops that were answered before they were written on their turn, by session. The
/// next start finishes what a restart cut ([`flag_cut_at_boot`], [`finish_cut`]). Cleared
/// when the stop of iii's own turn is through, for another harness's at the next start.
/// One that is left over is about a turn that has ended, and nothing after it. Private: a
/// public write could end a turn another harness runs.
pub const SCOPE: &str = "harness_stop";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asked {
    pub(super) session_id: String,
    /// The turn it was for; none for a session that only waited on `dropped`.
    pub(super) turn_id: Option<String>,
    pub(super) asked_at: i64,
    /// The chat whose agent asked for it; none when a person did, or nobody known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) by: Option<Sender>,
    /// The child reports the stop took from the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) dropped: Vec<crate::bindings::Binding>,
}

/// How long the answer waits for the note and the sweep of the jobs.
const NOTED_WITHIN: Duration = Duration::from_secs(1);

/// Answer a stop whose rest goes on by itself. The note comes first: without it a
/// restart in between would lose a stop the person was told of.
pub(super) async fn answer_early(deps: &Deps, notes: Vec<Asked>) -> StopResponse {
    let write = {
        let deps = deps.clone();
        async move {
            let timeout = deps.cfg().await.session_timeout_ms;
            let notes = notes.iter().map(|note| {
                let deps = &deps;
                async move {
                    let key = &note.session_id;
                    let written =
                        crate::state::state_set(&deps.iii, SCOPE, key, json!(note), timeout).await;
                    if let Err(error) = written {
                        tracing::warn!(session_id = %key, %error, "could not note a stop; a restart now would lose it");
                    }
                }
            });
            futures_util::future::join_all(notes).await;
        }
    };
    let _ = within(write, Some(NOTED_WITHIN)).await;
    StopResponse { stopping: true }
}

/// Flag the turns whose stop a restart cut, before `harness::turn` is there to run a
/// step of them. Answers every note, for [`finish_cut`].
pub async fn flag_cut_at_boot(deps: &Deps) -> Vec<Asked> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let read = crate::needs_you::at_boot("read the stops a restart cut", || async {
        crate::state::list_values::<serde_json::Value>(&deps.iii, SCOPE, timeout).await
    });
    let notes = match read.await {
        Ok(notes) => notes,
        Err(error) => {
            tracing::error!(%error, "stops from before the restart may be lost");
            return Vec::new();
        }
    };
    let notes: Vec<Asked> = notes
        .into_iter()
        .filter_map(|note| {
            let read = serde_json::from_value(note);
            read.inspect_err(|error| {
                tracing::error!(%error, "a stop from before the restart cannot be read and is lost");
            })
            .ok()
        })
        .collect();
    for note in &notes {
        if let Err(error) = flag_cut(deps, note, timeout).await {
            // Only this one: `finish_cut` tries it again, and it keeps its note.
            tracing::warn!(session_id = %note.session_id, %error, "could not flag a stop from before the restart");
        }
    }
    notes
}

async fn flag_cut(deps: &Deps, note: &Asked, timeout: u64) -> Result<(), HarnessError> {
    let read = crate::state::get_turn_unhydrated(&deps.iii, &note.session_id, timeout).await?;
    let Some(mut record) = read.filter(|r| Some(&r.turn_id) == note.turn_id.as_ref()) else {
        return Ok(());
    };
    if record.status.is_terminal() {
        return Ok(());
    }
    record.stopped_by = first_stopper(&record, note.by.as_ref()).cloned();
    record.abort = true;
    record.stopped_at = record.stopped_at.max(Some(note.asked_at));
    crate::state::put_turn(&deps.iii, &record, timeout).await
}

/// The rest of those stops: a turn that is parked, or that another harness
/// runs, has no step to see the flag, and jobs and parents outlive the harness.
pub async fn finish_cut(deps: &Deps, notes: Vec<Asked>) {
    let mut finished = Vec::new();
    for note in notes {
        match Box::pin(finish_turn(deps, &note)).await {
            Ok(()) => finished.push(note),
            Err(error) => {
                tracing::warn!(session_id = %note.session_id, %error, "could not finish a stop from before the restart");
            }
        }
    }
    let mut sessions = Vec::new();
    for note in &finished {
        crate::child_report::close_parked(deps, &note.session_id, &note.dropped).await;
        if !went_on(deps, &note.session_id, note.turn_id.as_deref()).await {
            sessions.push(note.session_id.clone());
        }
    }
    kill_session_jobs(deps, sessions).await;
    clear(deps, &finished).await;
}

/// Take back the notes of stops that are through.
async fn clear(deps: &Deps, notes: &[Asked]) {
    let timeout = deps.cfg().await.session_timeout_ms;
    for note in notes {
        let key = &note.session_id;
        // A newer stop of the session may have left its own by now.
        let stored = crate::state::state_get(&deps.iii, SCOPE, key, timeout).await;
        if stored.is_ok_and(|stored| stored == json!(note))
            && let Err(error) = crate::state::state_delete(&deps.iii, SCOPE, key, timeout).await
        {
            tracing::warn!(session_id = %key, %error, "could not clear the note of a finished stop");
        }
    }
}

async fn finish_turn(deps: &Deps, note: &Asked) -> Result<(), HarnessError> {
    let Some(turn_id) = &note.turn_id else {
        return Ok(());
    };
    let req = StopRequest {
        session_id: note.session_id.clone(),
        turn_id: Some(turn_id.clone()),
        quiet_deadlines: false,
    };
    let by = note.by.as_ref();
    if super::ext_turn::stop(deps, &req, by).await?.is_none() {
        stop_one_at(deps, req, note.asked_at, by).await?;
    }
    Ok(())
}

/// How long a stop waits for a session whose lock is taken. A step holds it for as
/// long as its hooks and functions run, and no person waits for that: the turn has
/// its signal, and what is left to do goes on by itself.
pub(super) const BUSY_WITHIN: Duration = Duration::from_millis(250);
/// And for one whose lock is free: a slow engine still gets to say what failed.
pub(super) const FREE_WITHIN: Duration = Duration::from_secs(5);

/// The answer of `work`, or `None` when it takes longer than `patience`: it then goes
/// on by itself.
pub(super) async fn within<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
    patience: Option<Duration>,
) -> Result<Option<T>, HarnessError> {
    use iii_helpers::observability::opentelemetry::{Context, trace::FutureExt as _};
    let work = tokio::spawn(work.with_context(Context::current()));
    let done = match patience {
        Some(patience) => match tokio::time::timeout(patience, work).await {
            Ok(done) => done,
            Err(_) => return Ok(None),
        },
        None => work.await,
    };
    done.map(Some)
        .map_err(|error| HarnessError::State(format!("the stop broke off: {error}")))
}

/// A session whose stop fails is tried again: the answer can be out already, or go out
/// while another session of the tree is busy, and then nobody hears of the error.
pub(super) struct Tries {
    left: u8,
}

impl Tries {
    pub(super) fn new() -> Self {
        Self { left: 2 }
    }

    pub(super) async fn again(&mut self, session_id: &str, error: &HarnessError) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        tracing::warn!(session_id, %error, "a stop failed; trying again");
        tokio::time::sleep(Duration::from_millis(500)).await;
        true
    }
}

/// One session of the tree, as [`handle`] found it.
struct Node {
    session_id: String,
    /// When its stop was asked for.
    asked_at: i64,
    turn_id: Option<String>,
    /// Its turn could be read.
    found: bool,
    /// Its turn runs, and was told to stop.
    runs: bool,
    /// It has its reply and only compacts at its end (D158).
    compacts: bool,
}

impl Node {
    fn turn(&self) -> (String, Option<String>) {
        (self.session_id.clone(), self.turn_id.clone())
    }
}

#[derive(Clone)]
struct Plan {
    root: String,
    quiet_deadlines: bool,
    noted_at: i64,
    by: Option<Sender>,
    /// Every session of the tree, and the turn it had.
    turns: Vec<(String, Option<String>)>,
    /// The child reports taken from each.
    dropped: Vec<(String, Vec<crate::bindings::Binding>)>,
    /// The jobs of every session were killed when the stop was answered early.
    swept: Arc<AtomicBool>,
}

impl Plan {
    /// What a restart must not lose of a stop that is answered early. Not that a turn
    /// only compacted: its reply is final, and the stop was about the compaction.
    fn notes(&self, running: &[Node]) -> Vec<Asked> {
        let turns = running.iter().map(|node| (&node.session_id, node));
        let turns: BTreeMap<_, _> = turns.collect();
        let notes = self.dropped.iter().map(|(session_id, dropped)| {
            let node = turns.get(session_id);
            Asked {
                session_id: session_id.clone(),
                turn_id: node
                    .filter(|node| !node.compacts)
                    .and_then(|node| node.turn_id.clone()),
                asked_at: node.map_or(self.noted_at, |node| node.asked_at),
                by: self.by.clone(),
                dropped: dropped.clone(),
            }
        });
        notes
            .filter(|note| note.turn_id.is_some() || !note.dropped.is_empty())
            .collect()
    }
}

#[derive(Default)]
struct Done {
    stopping: bool,
    errors: Vec<String>,
}

impl Done {
    /// An error is logged here: the caller may have its answer already.
    fn add(&mut self, session_id: &str, stopped: Result<bool, HarnessError>) {
        match stopped {
            Ok(stopping) => self.stopping |= stopping,
            Err(error) => {
                tracing::warn!(session_id, %error, "could not stop a session");
                self.errors.push(error.to_string());
            }
        }
    }
}

async fn stop_idle(deps: &Deps, plan: &Plan, nodes: Vec<Node>) -> Done {
    let mut done = Done::default();
    for node in &nodes {
        done.add(&node.session_id, stop_node(deps, plan, node).await);
    }
    done
}

/// The rest of [`handle`]: write down which running turns were stopped, close what
/// waited on them, and stop what the sessions started.
async fn settle(
    deps: &Deps,
    plan: &Plan,
    running: Vec<Node>,
    mut done: Done,
) -> Result<StopResponse, HarnessError> {
    // All at once: one that waits for its lock must not keep the others from
    // being stopped.
    let stops = running
        .iter()
        .map(|node| Box::pin(stop_node(deps, plan, node)));
    let stopped = futures_util::future::join_all(stops).await;
    // One that could not be stopped keeps its note: a restart tries again.
    let mut through = plan.notes(&running);
    for (node, stopped) in running.iter().zip(stopped) {
        if stopped.is_err() {
            through.retain(|note| note.session_id != node.session_id);
        }
        done.add(&node.session_id, stopped);
    }
    for (session_id, reports) in &plan.dropped {
        crate::child_report::close_parked(deps, session_id, reports).await;
    }
    // Again, for a job whose start was on its way.
    let swept = plan.swept.load(std::sync::atomic::Ordering::SeqCst);
    let mut stopped = Vec::new();
    for (session_id, turn_id) in &plan.turns {
        if !swept || !went_on(deps, session_id, turn_id.as_deref()).await {
            stopped.push(session_id.clone());
        }
    }
    kill_session_jobs(deps, stopped).await;
    if swept {
        clear(deps, &through).await;
    }
    if !done.errors.is_empty() {
        return Err(HarnessError::Dependency(done.errors.join("; ")));
    }
    Ok(StopResponse {
        stopping: done.stopping,
    })
}

/// Whether the session has a later turn than `turn_id`, the one that was stopped, also
/// one that has ended: a person can go on as soon as the stop is answered, and the jobs
/// are that turn's.
async fn went_on(deps: &Deps, session_id: &str, turn_id: Option<&str>) -> bool {
    let timeout = deps.cfg().await.session_timeout_ms;
    let read = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    // Unreadable counts as yes: the jobs were killed once already.
    read.map_or(true, |record| {
        record.is_some_and(|record| turn_id != Some(&*record.turn_id))
    })
}

/// Stop one session of the tree; answers whether anything of it was running.
async fn stop_node(deps: &Deps, plan: &Plan, node: &Node) -> Result<bool, HarnessError> {
    let mut tries = Tries::new();
    let mut turn_id = None;
    loop {
        match try_stop_node(deps, plan, node, turn_id.clone()).await {
            // By then the session can have gone on: only this turn.
            Err(error) if tries.again(&node.session_id, &error).await => {
                turn_id.clone_from(&node.turn_id);
            }
            stopped => return stopped,
        }
    }
}

async fn try_stop_node(
    deps: &Deps,
    plan: &Plan,
    node: &Node,
    turn_id: Option<String>,
) -> Result<bool, HarnessError> {
    let req = StopRequest {
        session_id: node.session_id.clone(),
        turn_id,
        quiet_deadlines: plan.quiet_deadlines,
    };
    // A sub-agent another harness runs (chat-harnesses H32): its worker
    // cancels the agent, and the Stop deadline ends the turn.
    if node.session_id != plan.root
        && let Some(answer) = super::ext_turn::stop(deps, &req, plan.by.as_ref()).await?
    {
        return Ok(answer.stopping);
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    if !node.found
        && let Err(error) =
            crate::state::get_turn_unhydrated(&deps.iii, &node.session_id, timeout).await
    {
        // Its turn can't be read now either: nothing of it is stopped.
        deps.cancels.forget_stop(&node.session_id, plan.noted_at);
        return Err(error);
    }
    let outcome = stop_one_at(deps, req, node.asked_at, plan.by.as_ref()).await?;
    // The abort is persisted; only deletion needs confirmation.
    for reason in outcome.unconfirmed {
        tracing::warn!(session_id = %node.session_id, %reason, "stop not confirmed");
    }
    Ok(outcome.stopping)
}

/// Background jobs (`shell::exec_bg`) outlive the turn that started them, and
/// idle or parked members are exactly the ones waiting on one, so reap the
/// whole tree's jobs here rather than in `stop_one`. Best effort, like
/// `router::abort`: the stop is already persisted, and the shell worker may
/// not be deployed.
// ponytail: an exec_bg dispatch already in flight when the stop lands can
// register its job after this sweep (MOT-3682 territory); wait on the
// session's dispatch witnesses first if that leak shows up.
async fn kill_session_jobs(deps: &Deps, session_ids: Vec<String>) {
    if session_ids.is_empty() {
        return;
    }
    let payload = serde_json::json!({ "session_ids": session_ids });
    // A job started with `namespace` runs under that namespace's shell. The
    // kill id is internal (never listed), so the exec_bg rows name the shells.
    // shortcut: a shell that no longer lists exec_bg at stop time is not swept.
    let own = crate::clients::engine::resolve_namespace(KILL_SESSION_JOBS, None);
    let others: std::collections::BTreeSet<String> = deps
        .functions()
        .await
        .functions
        .iter()
        .filter(|f| f.function_id == "shell::exec_bg" && f.namespace != own)
        .map(|f| f.namespace.clone())
        .collect();
    let sweeps = std::iter::once(None)
        .chain(others.into_iter().map(Some))
        .map(|namespace| kill_jobs_in(deps, namespace, payload.clone()));
    futures_util::future::join_all(sweeps).await;
}

async fn kill_jobs_in(deps: &Deps, namespace: Option<String>, payload: serde_json::Value) {
    let request: iii_sdk::protocol::CallRequestWithMetadata = iii_sdk::protocol::CallRequest {
        function_id: KILL_SESSION_JOBS.into(),
        payload,
        action: None,
        timeout_ms: Some(KILL_SESSION_JOBS_TIMEOUT_MS),
    }
    .into();
    let request = match &namespace {
        Some(ns) => request.namespace(ns.clone()),
        None => request,
    };
    if let Err(error) = deps.iii.call(request).await {
        tracing::warn!(%error, ?namespace, "shell::kill-session-jobs failed");
    }
}

pub(crate) const KILL_SESSION_JOBS: &str = "shell::kill-session-jobs";

/// The kill only flags jobs and notifies their drain tasks; it never waits on
/// process exit, so a slow answer means the shell worker is unhealthy.
const KILL_SESSION_JOBS_TIMEOUT_MS: u64 = 5_000;

/// What stopping one session established. `harness::stop` reports only
/// `stopping`; deletion additionally fails closed on any `unconfirmed` reason.
#[derive(Debug, Default)]
pub(crate) struct StopOutcome {
    /// A matching non-terminal turn, or a finished one still promising a
    /// continuation, was found and its stop accepted.
    pub stopping: bool,
    /// Why the stop could not be confirmed (router abort failure, unknown
    /// external pending work). The abort flag is persisted regardless.
    pub unconfirmed: Vec<String>,
}

pub(crate) async fn stop_one(deps: &Deps, req: StopRequest) -> Result<StopOutcome, HarnessError> {
    stop_one_at(deps, req, deps.cancels.tick(None), None).await
}

pub(crate) async fn stop_one_at(
    deps: &Deps,
    req: StopRequest,
    asked_at: i64,
    by: Option<&Sender>,
) -> Result<StopOutcome, HarnessError> {
    let cfg = deps.cfg().await;

    // Lock-free pre-read: discover the in-flight stream + spawned children and
    // fast-out for a missing/mismatched/terminal turn. This drives the prompt,
    // lock-free part of cancellation (child cascade + router::abort) so
    // generation is interrupted immediately, even while the running step holds
    // the per-session lock across in-flight function execution. The authoritative
    // abort write happens under the lock below.
    //
    // Nothing to stop (no record, or a terminal one): the store may still say
    // `working` — a terminal projection lost while the session-manager was
    // down, or a state store that dropped the record. Re-derive it in the
    // background so the click repairs what it found instead of silently
    // doing nothing.
    let Some(record) =
        crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
    else {
        crate::session_status::spawn_reconcile(deps, &req.session_id);
        return Ok(StopOutcome::default());
    };
    if let Some(tid) = &req.turn_id
        && &record.turn_id != tid
    {
        return Ok(StopOutcome::default());
    }
    let asked_at = deps.cancels.later_than(asked_at, record.written_at);
    if !record.status.is_terminal() && record.began_after(asked_at) {
        return Ok(StopOutcome::default());
    }
    if record.status.is_terminal() {
        let turn_id = record.turn_id.clone();
        let continues = record.continues;
        // A Stop already abandoned this turn's end-of-turn compaction (D158):
        // that stopped the compaction only, and the messages queued during
        // it keep their continuation. The turn it seeds finds this stop, when
        // it is one more, and starts stopped.
        // Neither does this stop reach a message a person sent after it.
        if continues && (record.compaction_stopped || record.written_since(asked_at)) {
            crate::session_status::spawn_project(deps, record);
            return Ok(StopOutcome {
                stopping: true,
                ..Default::default()
            });
        }
        crate::session_status::spawn_project(deps, record);
        if req.quiet_deadlines || continues {
            let guard = deps.locks.guard(&req.session_id).await;
            match crate::state::get_turn_unhydrated(
                &deps.iii,
                &req.session_id,
                cfg.session_timeout_ms,
            )
            .await?
            {
                Some(mut record) if record.turn_id == turn_id && record.status.is_terminal() => {
                    if record.continues {
                        cancel_continuation(deps, &mut record, by, cfg.session_timeout_ms).await?;
                        return Ok(StopOutcome {
                            stopping: true,
                            ..Default::default()
                        });
                    }
                    if req.quiet_deadlines {
                        flag_parked_turn(deps, &mut record, by, cfg.session_timeout_ms).await?;
                    }
                }
                // The finalize kept the lock through its reseed: the turn it seeded
                // is the one this stop came for.
                Some(next) if continues && !next.status.is_terminal() => {
                    drop(guard);
                    let req = StopRequest {
                        turn_id: Some(next.turn_id),
                        ..req
                    };
                    return boxed(|| stop_one_at(deps, req, asked_at, by)).await;
                }
                _ => {}
            }
        }
        return Ok(StopOutcome::default());
    }
    // Pin the turn we observed so the write under the lock can't land on a newer
    // turn that started in between (matters when `turn_id` was omitted).
    let target_turn = record.turn_id.clone();
    // Only compacting at its end (D158): the reply is final, and this stop
    // stops the compaction only.
    let compacting = record.compacting.is_some();

    // In-process cancel signal, fired lock-free BEFORE anything that awaits:
    // it cuts the in-flight `router.chat` await (backstop when router::abort
    // is a no-op) and is observed between function executions, where the durable
    // flag write below is blocked on the session lock.
    deps.cancels
        .stop(&target_turn, asked_at, first_stopper(&record, by));

    // Prompt stream interruption (lock-free): aborting a stale or already
    // finished request_id is a harmless no-op, so the pre-read id is safe to
    // use without the lock. Best effort, as before deletion existed: a router
    // failure must never skip the durable abort write below. Deletion reads
    // the recorded failure and fails closed.
    let mut outcome = StopOutcome::default();
    if let Some(request_id) = &record.stream_request_id
        && let Err(error) = deps
            .iii
            .call(iii_sdk::protocol::CallRequest {
                function_id: "router::abort".into(),
                payload: serde_json::json!({"request_id": request_id}),
                action: None,
                timeout_ms: Some(cfg.session_timeout_ms),
            })
            .await
    {
        tracing::warn!(request_id, %error, "router::abort failed");
        outcome
            .unconfirmed
            .push(format!("router::abort {request_id}: {error}"));
    }

    // Authoritative abort write UNDER the per-session lock (see locks.rs): the
    // running step persists the whole turn record from a stale in-memory copy
    // at several points, so a lock-free write here would be clobbered. Taking
    // the lock — as `harness::function::resolve` and the pending sweep already
    // do — serializes this read-modify-write with the step and closes the race.
    // Re-read inside the lock so the flag is set on the freshest record rather
    // than reverting the step's other updates.
    let _guard = deps.locks.guard(&req.session_id).await;
    let Some(mut record) =
        crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
    else {
        return Ok(StopOutcome::default());
    };
    if record.turn_id != target_turn {
        // A newer turn started between the pre-read and the lock — don't flag it.
        // When this stop came for a compacting turn, the compaction it
        // abandoned was the stop, and the newer turn runs a queued message.
        return Ok(StopOutcome {
            stopping: compacting,
            ..Default::default()
        });
    }
    outcome.stopping = true;
    if record.status.is_terminal() {
        // The in-process cancel signal and router abort above can finalize the
        // turn before this handler reacquires the session lock. The stop was
        // accepted against the matching non-terminal pre-read; report that
        // acceptance even though the durable abort bit can no longer be set. A
        // finalize whose reseed and settle both failed left its promised turn
        // stored: take it back, or the orphan redrive seeds it after this stop.
        if record.continues {
            // Unless the stop abandoned the turn's compaction, or a person
            // wrote after it: their messages keep their continuation.
            if !record.compaction_stopped && !record.written_since(asked_at) {
                cancel_continuation(deps, &mut record, by, cfg.session_timeout_ms).await?;
            }
        } else if req.quiet_deadlines {
            flag_parked_turn(deps, &mut record, by, cfg.session_timeout_ms).await?;
        }
        return Ok(outcome);
    }
    // Not `by`: an earlier stop may still wait for the lock behind this one.
    let first = deps.cancels.stopped_by(&target_turn);
    record.stopped_by = first_stopper(&record, first.as_ref()).cloned();
    record.abort = true;
    record.stopped_at = record.stopped_at.max(Some(asked_at));
    record.updated_at = AgentMessage::now_ms();
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;

    // A parked approval has no queued step to observe abort. Finalize it
    // under the same lock. Unknown external pending work cannot be confirmed
    // cancelled: keep the persisted abort and the "stopping" ack (the
    // behaviour of `harness::stop` before deletion), and report it so
    // deletion fails closed instead of treating the turn as stopped.
    if record.status == crate::types::turn::TurnStatus::AwaitingFunctions {
        if has_unconfirmed_external_pending(&record) {
            outcome
                .unconfirmed
                .push("pending external function call has no confirmed cancellation".into());
        } else {
            crate::turn_loop::finalize_cancelled(
                deps,
                &deps.session().await,
                &mut record,
                "cancelled by user",
            )
            .await?;
            deps.deletion_changed.notify_waiters();
            return Ok(outcome);
        }
    }

    // "stopping" ack on the existing phase-reason channel (status stays
    // "working" — same semantics as "waiting for <model>"). UNDER the lock and
    // after the terminal re-check: every finalizer emits its own set_status
    // while holding this lock, so a lock-free ack here could land AFTER a
    // concurrent finalize's "done" and leave the session stuck on "working".
    let session = deps.session().await;
    let _ = session
        .set_status(&req.session_id, "working", Some("stopping"))
        .await;

    // The abort bit is only observed by the next step. When no step for this
    // turn executes here, its step may never have been enqueued (an orphaned
    // turn): re-enqueue it so the stop finalizes the turn. A duplicate of a
    // step that is merely queued is acked as stale.
    if let Err(e) = crate::inflight::redrive_if_idle(deps, &record).await {
        tracing::warn!(
            session_id = %req.session_id,
            turn_id = %record.turn_id,
            error = %e,
            "could not enqueue a step to observe the stop; the orphan sweep will retry"
        );
        // Harmless for `harness::stop` (the sweep retries); deletion cannot
        // wait for a turn that has no step to observe the abort.
        outcome
            .unconfirmed
            .push(format!("could not enqueue a step to observe the stop: {e}"));
    }

    Ok(outcome)
}

/// Who stopped `record`'s turn, once `by` stops it: whoever did first, also
/// when that was a person or nobody known.
fn first_stopper<'a>(
    record: &'a crate::types::turn::TurnRecord,
    by: Option<&'a Sender>,
) -> Option<&'a Sender> {
    let stopped = record.abort || record.status == crate::types::turn::TurnStatus::Cancelled;
    if stopped {
        record.stopped_by.as_ref()
    } else {
        by
    }
}

/// Set `abort` on a parked session's ended turn, which no step will ever read, for
/// the observer's expiry to find. The next turn starts a new record, so a person's next
/// send undoes it. The caller holds the session lock and read `record` under it.
async fn flag_parked_turn(
    deps: &Deps,
    record: &mut crate::types::turn::TurnRecord,
    by: Option<&Sender>,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    if !record.abort && crate::bindings::session_observing(deps, record).await {
        record.stopped_by = first_stopper(record, by).cloned();
        record.abort = true;
        crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
    }
    Ok(())
}

/// Take back the turn a finished one still promises: the stop reached the session
/// before the reseed, so the drained message waits in the transcript for the next
/// send. The exchange ends as cancelled, now or when its last observer goes. The caller
/// holds the session lock and read `record` under it.
pub(crate) async fn cancel_continuation(
    deps: &Deps,
    record: &mut crate::types::turn::TurnRecord,
    by: Option<&Sender>,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    record.continues = false;
    record.stopped_by = first_stopper(record, by).cloned();
    record.abort = true;
    record.owes_completion = true;
    // Written before the exchange ends: the orphan redrive would reseed a
    // stored `continues` after the stop's terminal completion.
    let ended = async {
        crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
        crate::turn_loop::end_stopped_exchange(deps, record).await
    }
    .await;
    if ended.is_err() {
        // Whichever write landed, the stored record still awaits a step.
        crate::inflight::suspect_unenqueued(&record.session_id, &record.turn_id, record.step);
    }
    ended.map(|_| ())
}

/// A pending call that is neither a hook hold nor a legacy child spawn: an
/// external resolver owns it, and nothing here can confirm it stopped.
pub(crate) fn has_unconfirmed_external_pending(record: &crate::types::turn::TurnRecord) -> bool {
    record.calls.values().any(|call| {
        call.state == crate::types::turn::CallState::Pending
            && call.held_by.is_none()
            && call.child_session_id.is_none()
    })
}
