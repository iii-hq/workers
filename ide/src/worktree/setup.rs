//! How far a worktree is that somebody waits for: the steps of a
//! `shell::worktree::create` that was given a `setup` id, for a page to show.
//!
//! Kept in memory only, and for the last [`KEPT`] of them after their end, so
//! that a page that was reloaded finds its own. The steps and their states
//! are adapted from T3 Code (`WorktreeSetupTracker.ts`), Copyright (c) 2026
//! T3 Tools Inc., MIT License; see NOTICE.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::create::CreateResponse;
use crate::fs::error::FsError;

pub const GET_FN_ID: &str = "shell::worktree::setup::get";
pub const CANCEL_FN_ID: &str = "shell::worktree::setup::cancel";
pub const ON_CHANGED_FN_ID: &str = "shell::worktree::setup::on-changed";

pub const FETCH: &str = "fetch";
pub const CHECKOUT: &str = "checkout";

/// How many are kept after their end.
const KEPT: usize = 50;
/// More at once than anybody starts: a caller that never stops.
const MOST_RUNNING: usize = 100;
const MAX_ID: usize = 200;
/// Git tells a percent many times a second.
const COALESCE: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Running,
    Done,
    Skipped,
    /// Done, but not the way it was asked for; `detail` says what.
    Warning,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    pub id: String,
    /// What a person calls it.
    pub label: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// Of this step, while git tells one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    /// A few words. Never git's own: a remote's address can hold a password.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One worktree being made, as `get` answers it and `on-changed` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    /// The `setup` the caller gave to `shell::worktree::create`.
    pub id: String,
    /// Goes up with every change.
    pub revision: u64,
    pub phase: Phase,
    pub started_at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// What the branch starts from, such as `origin/main`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The worktree's folder, once it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub steps: Vec<Step>,
    /// Why it failed, in the words of the call's own error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What the call answered, for a page that was reloaded meanwhile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<CreateResponse>,
}

impl Snapshot {
    /// It ends as `phase`, and with it the step it was in.
    fn finish(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.ended_at_ms = Some(now);
        for step in &mut self.steps {
            if step.status != Status::Running {
                continue;
            }
            step.status = match phase {
                Phase::Done => Status::Done,
                Phase::Failed => Status::Failed,
                _ => Status::Skipped,
            };
            step.ended_at_ms = Some(now);
            step.percent = None;
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetupRequest {
    /// The `setup` given to `shell::worktree::create`.
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct GetResponse {
    /// Null for one this worker does not know, or no longer.
    pub setup: Option<Snapshot>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct CancelResponse {
    /// False when it had ended before, however it ended.
    pub cancelled: bool,
    pub setup: Option<Snapshot>,
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as u64)
}

struct Kept {
    /// Of this try: the same id can come again.
    number: u64,
    snapshot: Snapshot,
    cancel: watch::Sender<bool>,
    /// What it was in the end, once it has ended.
    ended: watch::Sender<Option<Snapshot>>,
    /// A call of `on-changed` is on its way already.
    due: bool,
}

/// All of them, those that have ended in the order of their ends.
pub struct Setups {
    /// `None` in unit tests.
    iii: Option<IIIClient>,
    kept: Mutex<Vec<Kept>>,
    next: AtomicU64,
}

const CANCELLED: &str = "S225";

/// The error of a call that was cancelled, wherever it was.
pub fn cancelled() -> FsError {
    FsError::new(CANCELLED, "it was cancelled")
}

impl Setups {
    pub fn new(iii: Option<IIIClient>) -> Arc<Self> {
        Arc::new(Self {
            iii,
            kept: Mutex::new(Vec::new()),
            next: AtomicU64::new(0),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start one. An id that is still running is refused: two pages would
    /// show and end each other's.
    pub fn begin(self: &Arc<Self>, id: &str) -> Result<Setup, FsError> {
        let refuse = |why: &str| Err(FsError::new("S210", why.to_string()));
        if id.trim().is_empty() || id.chars().count() > MAX_ID {
            return refuse("setup is an id of 1 to 200 characters");
        }
        let step = |id: &str, label: &str| Step {
            id: id.into(),
            label: label.into(),
            status: Status::Pending,
            started_at_ms: None,
            ended_at_ms: None,
            percent: None,
            detail: None,
        };
        let (cancel, cancelled) = watch::channel(false);
        let mut kept = self.lock();
        let running = |kept: &&Kept| kept.snapshot.phase == Phase::Running;
        if kept.iter().filter(running).any(|k| k.snapshot.id == id) {
            return refuse("a worktree is being made for this setup id already");
        }
        if kept.iter().filter(running).count() >= MOST_RUNNING {
            return refuse("too many worktrees are being made at once");
        }
        // The same id again is a new try. Its revision goes on, so that a
        // page never takes the old one's last word for newer.
        let old = kept.iter().position(|k| k.snapshot.id == id);
        let revision = old.map_or(0, |at| {
            let old = kept.remove(at);
            // Its last word, for a cancel that still waits for it.
            old.ended.send_replace(Some(old.snapshot.clone()));
            old.snapshot.revision + 1
        });
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        kept.push(Kept {
            number,
            snapshot: Snapshot {
                id: id.into(),
                revision,
                phase: Phase::Running,
                started_at_ms: now_ms(),
                ended_at_ms: None,
                branch: None,
                base: None,
                path: None,
                steps: vec![
                    step(FETCH, "Fetch base branch"),
                    step(CHECKOUT, "Check out files"),
                ],
                error: None,
                answer: None,
            },
            cancel,
            ended: watch::channel(None).0,
            due: false,
        });
        drop(kept);
        let setup = Setup {
            all: self.clone(),
            number,
            cancelled,
        };
        setup.change(|_| {});
        Ok(setup)
    }

    pub fn get(&self, id: &str) -> Option<Snapshot> {
        let kept = self.lock();
        let found = kept.iter().find(|k| k.snapshot.id == id);
        found.map(|k| k.snapshot.clone())
    }

    /// Stop it, and answer once everything it made is taken back. One that
    /// was done in this very moment stays done, and nothing is removed.
    pub async fn cancel(&self, id: &str) -> CancelResponse {
        let ended = {
            let kept = self.lock();
            let found = kept.iter().find(|k| k.snapshot.id == id);
            found
                .filter(|k| k.snapshot.phase == Phase::Running)
                .map(|k| {
                    k.cancel.send_replace(true);
                    k.ended.subscribe()
                })
        };
        let Some(mut ended) = ended else {
            return CancelResponse {
                cancelled: false,
                setup: self.get(id),
            };
        };
        // Its own last word: the id can be another try's by now.
        let last = ended.wait_for(Option::is_some).await;
        let setup = last.ok().and_then(|last| last.clone());
        CancelResponse {
            cancelled: setup.as_ref().map(|s| s.phase) == Some(Phase::Cancelled),
            setup,
        }
    }

    fn observed(&self) -> bool {
        let iii = self.iii.as_ref();
        iii.is_some_and(|iii| iii.is_observed(ON_CHANGED_FN_ID))
    }

    /// One call for all that changes within [`COALESCE`], with what it is by
    /// then. The last word is never left out.
    fn announce(self: &Arc<Self>, number: u64) {
        // Without a runtime the worker is going down.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        if !self.observed() {
            return;
        }
        {
            let mut kept = self.lock();
            let Some(one) = kept.iter_mut().find(|k| k.number == number) else {
                return;
            };
            if std::mem::replace(&mut one.due, true) {
                return;
            }
        }
        let this = self.clone();
        runtime.spawn(async move {
            tokio::time::sleep(COALESCE).await;
            let snapshot = {
                let mut kept = this.lock();
                // Gone when the id was used again: the new try tells its own.
                let Some(one) = kept.iter_mut().find(|k| k.number == number) else {
                    return;
                };
                one.due = false;
                one.snapshot.clone()
            };
            let (Some(iii), Ok(payload)) = (&this.iii, serde_json::to_value(snapshot)) else {
                return;
            };
            let request = CallRequest {
                function_id: ON_CHANGED_FN_ID.to_string(),
                payload,
                action: Some(CallAction::Void),
                timeout_ms: None,
            };
            if let Err(e) = iii.call(request).await {
                tracing::warn!(error = %e, "{ON_CHANGED_FN_ID} call failed");
            }
        });
    }
}

/// The one a call works on.
pub struct Setup {
    all: Arc<Setups>,
    number: u64,
    cancelled: watch::Receiver<bool>,
}

impl Setup {
    fn change(&self, change: impl FnOnce(&mut Snapshot)) {
        {
            let mut kept = self.all.lock();
            let Some(one) = kept.iter_mut().find(|k| k.number == self.number) else {
                return;
            };
            change(&mut one.snapshot);
            one.snapshot.revision += 1;
        }
        self.all.announce(self.number);
    }

    pub fn step(&self, id: &str, status: Status, detail: Option<&str>) {
        let now = now_ms();
        self.change(|snapshot| {
            let Some(step) = snapshot.steps.iter_mut().find(|step| step.id == id) else {
                return;
            };
            step.status = status;
            step.detail = detail.map(str::to_string);
            match status {
                Status::Pending => {}
                Status::Running => step.started_at_ms = step.started_at_ms.or(Some(now)),
                _ => {
                    step.started_at_ms = step.started_at_ms.or(Some(now));
                    step.ended_at_ms = Some(now);
                    step.percent = None;
                }
            }
        });
    }

    /// Of the files, and `None` while git writes none. Only a new one is told.
    pub fn percent(&self, percent: Option<u8>) {
        let moves = |step: &Step| {
            step.id == CHECKOUT && step.status == Status::Running && step.percent != percent
        };
        let moved = {
            let kept = self.all.lock();
            let mine = kept.iter().find(|k| k.number == self.number);
            mine.is_some_and(|k| k.snapshot.steps.iter().any(moves))
        };
        if !moved {
            return;
        }
        self.change(|snapshot| {
            for step in &mut snapshot.steps {
                if moves(step) {
                    step.percent = percent;
                }
            }
        });
    }

    pub fn about(&self, branch: &str, path: &str) {
        self.change(|snapshot| {
            snapshot.branch = Some(branch.into());
            snapshot.path = Some(path.into());
        });
    }

    pub fn starts_from(&self, base: &str) {
        self.change(|snapshot| snapshot.base = Some(base.into()));
    }

    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    /// Resolves once somebody cancels it, and never before.
    pub async fn cancelled(&self) {
        let mut cancelled = self.cancelled.clone();
        if cancelled.wait_for(|cancelled| *cancelled).await.is_err() {
            std::future::pending::<()>().await;
        }
    }

    /// The call's end, with its answer or the words of its error.
    pub fn end(self, outcome: Result<&CreateResponse, &FsError>) {
        let now = now_ms();
        let phase = match outcome {
            Ok(_) => Phase::Done,
            Err(error) if error.code == CANCELLED => Phase::Cancelled,
            Err(_) => Phase::Failed,
        };
        self.change(|snapshot| {
            snapshot.finish(phase, now);
            snapshot.answer = outcome.ok().cloned();
            if phase == Phase::Failed {
                snapshot.error = outcome.err().map(|error| error.message.clone());
            }
        });
    }
}

impl Drop for Setup {
    /// Also when its call was dropped half-way: nobody waits for it forever.
    fn drop(&mut self) {
        let mut interrupted = false;
        let mut kept = self.all.lock();
        if let Some(at) = kept.iter().position(|k| k.number == self.number) {
            let mut one = kept.remove(at);
            if one.snapshot.phase == Phase::Running {
                interrupted = true;
                one.snapshot.finish(Phase::Failed, now_ms());
                one.snapshot.revision += 1;
                one.snapshot.error = Some("it was interrupted".into());
            }
            one.ended.send_replace(Some(one.snapshot.clone()));
            // Behind those that ended before it: the first ones go first.
            kept.push(one);
        }
        let ended = |k: &Kept| k.snapshot.phase != Phase::Running;
        let mut over = kept
            .iter()
            .filter(|k| ended(k))
            .count()
            .saturating_sub(KEPT);
        kept.retain(|k| {
            let goes = over > 0 && ended(k);
            over -= usize::from(goes);
            !goes
        });
        drop(kept);
        if interrupted {
            self.all.announce(self.number);
        }
    }
}

/// Register the three functions beside `shell::worktree::create`.
pub fn register(iii: &IIIClient) -> Arc<Setups> {
    let setups = Setups::new(Some(iii.clone()));
    let internal = || serde_json::json!({ "internal": true });
    let all = setups.clone();
    iii.register_function(
        GET_FN_ID,
        RegisterFunction::new_async(move |req: SetupRequest| {
            let setup = all.get(&req.id);
            async move { Ok::<_, Error>(GetResponse { setup }) }
        })
        .description(
            "Console-only: how far the worktree is that shell::worktree::create makes for the \
             `setup` id given there. Returns { setup }: { id, revision, phase, started_at_ms, \
             ended_at_ms?, branch?, base?, path?, steps, error?, answer? }, or null for an unknown \
             one; `answer` is what the call itself answered. \
             Each step has { id, label, status, started_at_ms?, ended_at_ms?, percent?, detail? }.",
        )
        .metadata(internal()),
    );
    let all = setups.clone();
    iii.register_function(
        CANCEL_FN_ID,
        RegisterFunction::new_async(move |req: SetupRequest| {
            let all = all.clone();
            async move { Ok::<_, Error>(all.cancel(&req.id).await) }
        })
        .description(
            "Console-only: stop a shell::worktree::create by its `setup` id. Answers { cancelled, \
             setup } once what that call made is taken back. `cancelled: false` when it had \
             ended already; then nothing is removed.",
        )
        .metadata(internal()),
    );
    iii.register_function(
        ON_CHANGED_FN_ID,
        RegisterFunction::new(|snapshot: Snapshot| Ok::<_, Error>(snapshot))
            .description(
                "Called while shell::worktree::create works for a `setup` id, at most once per \
                 ~100 ms for each, with the setup as shell::worktree::setup::get answers it. \
                 Filter on input.id for one.",
            )
            .metadata(internal())
            .private(),
    );
    setups
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
