//! The activity provider `cron` (kind `schedule`): every observer of
//! `cron::on-tick` is a scheduled task of the local control plane
//! (ARCHITECTURE §3.5).
//!
//! - `external_id` is the observer's id; the id of the activity follows from it.
//! - `waiting` while the observer is active (the job waits for its next
//!   fire), `stopped` once the observer is removed.
//! - `name` is the one `cron::schedules::list` gives it (D-109): of a
//!   schedule a chat made, what the agent called it or else the chat's title;
//!   of any other, the function it calls. When it runs is the attribute
//!   `expression`, which the observers of one job share, and what it calls the
//!   attribute `target` (a function id, as the observer named it).
//! - An observer belongs to whoever registered it: it takes `run`, one tick
//!   for it alone, and nothing that changes it. No Execution Context: nothing
//!   here is called on behalf of an activity, and the control plane makes the
//!   owner a `worker`.
//! - One a chat made (its target is the harness's delivery) is that chat's:
//!   `session_id` names it, and it takes `stop` too, which removes it as the
//!   chat itself would (`harness::observers::dispose`). One that ends after a
//!   number of runs takes no `run`: it would spend one. The harness is asked whose
//!   it is, a moment after: it keeps the observer once the engine took it. It
//!   is asked again after a fire, as a chat's title changes.
//!
//! - `next_run_at` (attribute, ms since the epoch) is the schedule's next fire,
//!   from the agenda. It is refreshed after each fire. A schedule that fires
//!   more often than [`MIN_INTERVAL_SECS`] carries none: its next fire would
//!   be past before anyone read it, and each fire would be an event.
//!
//! The record is published after the scheduler holds (or has released) the
//! job, so a snapshot taken right after the event already agrees with it.
//!
//! The saved schedules (`cron::schedules::*`, [`crate::keeper`]) are
//! scheduled tasks too (ARCHITECTURE-empresa A19), of the same kind:
//! `external_id` is the schedule's id, `name` the name it was given, `target`
//! the function it calls (`harness::send` when it starts an agent), and each
//! of its runs is made from a schedule (`started_from = cron`, with this
//! activity as the reference). They are `waiting`, `paused`, `completed`
//! (`ended`: no fire to come), `failed` (`cannot_run`) or `stopped`
//! (`deleted`). The person controls them from the company view (A20): one
//! that waits takes `pause`, `run` and `stop`, a paused one `resume`, `run`
//! and `stop`, through `cron::activities::command`, which makes the keeper
//! calls `cron::schedules::pause`, `resume`, `run` and `delete` make. A
//! saved schedule is in the project of the call that made it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};

use chrono::{DateTime, Utc};
use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, DesiredState, ExecutionContext, Handlers,
    Health, KindManifest, ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage, now_ms,
};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;

use crate::keeper::Keeper;
use crate::scheduler::Scheduler;
use crate::schedules::{Chat, HARNESS_DELIVER_FN, whose};

pub const PROVIDER: &str = "cron";
pub const KIND: &str = "schedule";
pub const LABEL: &str = "Scheduled task";

/// A schedule whose next two fires are closer than this carries no
/// `next_run_at`.
pub const MIN_INTERVAL_SECS: i64 = 30;

/// Removed schedules kept for snapshots.
const STOPPED_KEPT: usize = 200;

/// The records of saved schedules are kept under their id with this prefix,
/// apart from the observers' (whose fires name them by expression).
const SAVED: &str = "saved:";

/// The actions a saved schedule takes, in the order the manifest lists them.
pub const ACTIONS: [&str; 4] = ["pause", "resume", "run", "stop"];

/// The name of a chat's schedule until the harness says a better one.
const OF_A_CHAT: &str = "A chat’s schedule";

/// Removes an observer of a chat: from the engine, and from what the harness keeps of it.
const HARNESS_DISPOSE_FN: &str = "harness::observers::dispose";
const DISPOSE_TIMEOUT_MS: u64 = 10_000;

/// The answer to an action nothing here takes.
const NOT_SUPPORTED: &str = "not_supported";

/// What a saved schedule is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedIs {
    Waiting,
    Paused,
    /// No fire to come: it ran as many times as it was to, or expired.
    Ended,
    /// The keeper cannot run it any more.
    CannotRun,
    Deleted,
}

/// A saved schedule, as the keeper tells of it. `name` and `target` are empty
/// when the keeper no longer has its definition (deleted, cannot run): the
/// record keeps the ones it had.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub id: String,
    pub name: String,
    pub target: String,
    pub is: SavedIs,
    /// The next fire that will run, ms since the epoch; `None` when it fires
    /// more often than every [`MIN_INTERVAL_SECS`].
    pub next_run_at: Option<i64>,
    /// The context of the call that made it (A21 e).
    pub made_in: Option<ExecutionContext>,
    /// A person saved it: no agent's authority.
    pub by_person: bool,
}

impl Saved {
    pub fn gone(id: &str, is: SavedIs) -> Self {
        Self {
            id: id.to_string(),
            name: String::new(),
            target: String::new(),
            is,
            next_run_at: None,
            made_in: None,
            by_person: false,
        }
    }
}

/// The record of a saved schedule, `None` for one never seen whose
/// definition is gone.
pub fn saved_record(
    namespace: &str,
    saved: &Saved,
    previous: Option<&ActivityRecord>,
) -> Option<ActivityRecord> {
    let name = match saved.name.as_str() {
        "" => previous?.name.clone(),
        name => name.to_string(),
    };
    let target = match saved.target.as_str() {
        "" => previous.and_then(|p| p.attributes.get("target").cloned()),
        target => Some(json!(target)),
    };
    let mut record = ActivityRecord::new(namespace, PROVIDER, KIND, &saved.id, &name);
    record.label = LABEL.into();
    if let Some(target) = target {
        record.attributes.insert("target".into(), target);
    }
    let (state, reason, health) = match saved.is {
        SavedIs::Waiting => (ObservedState::Waiting, None, Health::Healthy),
        SavedIs::Paused => (ObservedState::Paused, Some("paused"), Health::Healthy),
        SavedIs::Ended => (ObservedState::Completed, Some("ended"), Health::Healthy),
        SavedIs::CannotRun => (ObservedState::Failed, Some("cannot_run"), Health::Unhealthy),
        SavedIs::Deleted => (ObservedState::Stopped, Some("deleted"), Health::Unknown),
    };
    record.observed_state = state;
    record.reason = reason.map(str::to_string);
    record.health = health;
    record.desired_state = match saved.is {
        SavedIs::Paused => DesiredState::Paused,
        SavedIs::Deleted => DesiredState::Stopped,
        _ => DesiredState::Running,
    };
    if let (SavedIs::Waiting, Some(next)) = (saved.is, saved.next_run_at) {
        record.attributes.insert("next_run_at".into(), json!(next));
    }
    let actions: &[&str] = match saved.is {
        SavedIs::Waiting => &["pause", "run", "stop"],
        SavedIs::Paused => &["resume", "run", "stop"],
        SavedIs::Ended | SavedIs::CannotRun | SavedIs::Deleted => &[],
    };
    record.capabilities = actions.iter().map(|a| a.to_string()).collect();
    said_who_saved_it(&mut record, saved, previous);
    if let Some(previous) = previous {
        record.created_at = previous.created_at;
        record.started_at = previous.started_at;
    }
    if state.is_terminal() {
        record.finished_at = previous
            .filter(|p| p.observed_state == state)
            .and_then(|p| p.finished_at)
            .or_else(|| Some(now_ms()));
    }
    Some(record)
}

/// Where a saved schedule was made, and by whom (A20 c, A21 e): its project,
/// the tree the call came from (its root, whose origin it shows) and that
/// origin. No parent: it outlives the turn that saved it, and a parent that
/// ended would make it an orphan. A person's that came with no tree and no
/// origin was saved by you (D-31). One that is gone keeps what it said.
fn said_who_saved_it(
    record: &mut ActivityRecord,
    saved: &Saved,
    previous: Option<&ActivityRecord>,
) {
    let Some(made_in) = saved.made_in.as_ref() else {
        if saved.by_person {
            record.context.started_from = Some(CONSOLE.into());
        }
        if let Some(previous) = previous.filter(|_| !saved.by_person) {
            record.root_id = previous.root_id.clone();
            record.context = previous.context.clone();
        }
        return;
    };
    record.root_id = made_in.root_activity_id.clone();
    record.context.project_id = made_in.project_id.clone();
    record.context.session_id = made_in.session_id.clone();
    record.context.started_from_ref = made_in.started_from_ref.clone();
    record.context.started_from = made_in.started_from.clone().or_else(|| {
        (saved.by_person && made_in.root_activity_id.is_none()).then(|| CONSOLE.into())
    });
}

/// Where a person's work came from when nothing else says (`started_from`).
const CONSOLE: &str = "console";

/// Whether two records of a saved schedule say the same thing.
fn same_saved(a: &ActivityRecord, b: &ActivityRecord) -> bool {
    let said = |r: &ActivityRecord| {
        (
            r.name.clone(),
            r.observed_state,
            r.reason.clone(),
            r.attributes.clone(),
            r.capabilities.clone(),
            r.root_id.clone(),
            r.context.clone(),
        )
    };
    said(a) == said(b)
}

pub fn manifest() -> ProviderManifest {
    ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION")).kind(
        KindManifest::new(KIND, LABEL)
            .capabilities(ACTIONS)
            .attributes(["target", "expression", "next_run_at"]),
    )
}

/// The next fire of `expression` after `after`, in ms since the epoch, from
/// the agenda; `None` when the expression does not parse, has no fire left,
/// or fires more often than [`MIN_INTERVAL_SECS`].
pub fn next_run_at(expression: &str, after: DateTime<Utc>) -> Option<i64> {
    let schedule = crate::scheduler::parse_expression(expression).ok()?;
    let mut fires = schedule.after(&after);
    let next = fires.next()?;
    if let Some(following) = fires.next()
        && (following - next).num_seconds() < MIN_INTERVAL_SECS
    {
        return None;
    }
    Some(next.timestamp_millis())
}

/// The Execution Context of the call a fire makes: the work it starts came
/// from a schedule. `reference` is that schedule's activity id, which only
/// one schedule can claim.
pub fn fire_context(reference: Option<&str>) -> ExecutionContext {
    ExecutionContext::default().started_from("cron", reference)
}

/// Whether two records of a schedule say the same thing, bar its next fire.
fn same_schedule(a: &ActivityRecord, b: &ActivityRecord) -> bool {
    let strip = |record: &ActivityRecord| {
        let mut attributes = record.attributes.clone();
        attributes.remove("next_run_at");
        (record.name.clone(), attributes)
    };
    strip(a) == strip(b)
}

/// The record of an active schedule.
pub fn record_of(
    namespace: &str,
    observer_id: &str,
    expression: &str,
    target: &str,
) -> ActivityRecord {
    let name = if target == HARNESS_DELIVER_FN {
        OF_A_CHAT
    } else {
        target
    };
    let mut record = ActivityRecord::new(namespace, PROVIDER, KIND, observer_id, name);
    record.label = LABEL.into();
    record.observed_state = ObservedState::Waiting;
    record.health = Health::Healthy;
    record
        .attributes
        .insert("target".into(), json!(target.to_string()));
    record
        .attributes
        .insert("expression".into(), json!(expression));
    if let Some(next) = next_run_at(expression, Utc::now()) {
        record.attributes.insert("next_run_at".into(), json!(next));
    }
    // Of a chat's, once the harness said how many runs it has.
    if target != HARNESS_DELIVER_FN {
        record.capabilities = vec!["run".to_owned()];
    }
    record
}

/// Whether an observer was made by a chat.
fn of_a_chat(record: &ActivityRecord) -> bool {
    record.attributes.get("target") == Some(&json!(HARNESS_DELIVER_FN))
}

/// Whether an observer runs on `expression`.
fn runs_on(record: &ActivityRecord, expression: &str) -> bool {
    record.attributes.get("expression") == Some(&json!(expression))
}

/// Says that the chat `session_id` made this schedule. It is a child of the chat's session, which
/// is all it exists for: stopping the session takes it along. One that somebody saved
/// (`saved_record`) has no parent, and outlives the chat it was saved from.
fn made_by(record: &mut ActivityRecord, session_id: &str, limited: bool) {
    record.parent_id = Some(iii_activity::activity_id(
        &record.namespace,
        "harness",
        "agent.session",
        session_id,
    ));
    record.context.session_id = Some(session_id.to_owned());
    record.capabilities = chats_take(limited);
}

/// What a chat's schedule takes.
fn chats_take(limited: bool) -> Vec<String> {
    let actions: &[&str] = if limited { &["stop"] } else { &["run", "stop"] };
    actions.iter().map(|&action| action.to_owned()).collect()
}

/// How long to wait before each time the harness is asked whose a schedule is.
const WHOSE_WAITS_MS: [u64; 6] = [250, 1_000, 3_000, 10_000, 30_000, 60_000];

/// What the provider knows of each observer, by observer id.
type Records = BTreeMap<String, ActivityRecord>;

pub struct Provider {
    runtime: ProviderRuntime,
    namespace: String,
    /// Held while a record is built and sent, so events leave in the order
    /// the schedules changed.
    records: Arc<tokio::sync::Mutex<Records>>,
    /// What carries out an action on a saved schedule, once the worker made it.
    keeper: Arc<std::sync::OnceLock<Arc<Keeper>>>,
    /// What sends an observer a tick by hand. The scheduler holds this
    /// provider, through its ticker.
    scheduler: Arc<std::sync::OnceLock<Weak<Scheduler>>>,
    iii: IIIClient,
    /// The harness is being asked whose the chats' schedules are.
    asking: std::sync::atomic::AtomicBool,
}

impl Provider {
    /// The observer is active: its job is retained.
    pub async fn scheduled(self: &Arc<Self>, observer_id: &str, expression: &str, target: &str) {
        let mut records = self.records.lock().await;
        let mut record = record_of(&self.namespace, observer_id, expression, target);
        let previous = records.get(observer_id);
        match previous.and_then(|p| p.context.session_id.as_deref()) {
            Some(session_id) => {
                let limited = previous.is_some_and(|p| !p.capabilities.iter().any(|c| c == "run"));
                made_by(&mut record, session_id, limited);
                record.name = previous.map(|p| p.name.clone()).unwrap_or_default();
            }
            None if of_a_chat(&record) => self.ask_whose(),
            None => {}
        }
        if let Some(previous) = previous {
            if !previous.observed_state.is_terminal() && same_schedule(previous, &record) {
                return;
            }
            record.created_at = previous.created_at;
            record.started_at = previous.started_at;
        }
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        record.instance_id = self.runtime.instance_id().to_string();
        records.insert(observer_id.to_string(), record);
    }

    /// Asks the harness whose the chats' schedules are, until it said it of each. Called with
    /// the records held, as [`Self::learn_whose`] ends it, so none is left out in between.
    fn ask_whose(self: &Arc<Self>) {
        use std::sync::atomic::Ordering::SeqCst;
        if self.asking.swap(true, SeqCst) {
            return;
        }
        let provider = self.clone();
        tokio::spawn(async move {
            for wait in WHOSE_WAITS_MS {
                tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                if provider.learn_whose().await {
                    return;
                }
            }
            provider.asking.store(false, SeqCst);
        });
    }

    /// Puts its chat and its name on each schedule the harness names one for; `true` when none is
    /// left without a chat.
    async fn learn_whose(&self) -> bool {
        let chats = whose(&self.iii).await.unwrap_or_default();
        self.learn(&chats).await
    }

    async fn learn(&self, chats: &HashMap<String, Chat>) -> bool {
        let mut records = self.records.lock().await;
        let mut left = false;
        for (observer_id, record) in records.iter_mut() {
            if !of_a_chat(record) || record.observed_state.is_terminal() {
                continue;
            }
            let known = record.context.session_id.is_some();
            let Some(chat) = chats.get(observer_id) else {
                left |= !known;
                continue;
            };
            let name = chat.schedule_name().unwrap_or(&record.name).to_owned();
            let same = name == record.name && record.capabilities == chats_take(chat.limited);
            if known && same {
                continue;
            }
            record.name = name;
            made_by(record, &chat.session_id, chat.limited);
            record.revision = self.runtime.emit_upsert(record.clone()).await;
            record.instance_id = self.runtime.instance_id().to_string();
        }
        if !left {
            self.asking
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        !left
    }

    /// The activity id a fire of `expression` is made on behalf of: the one
    /// schedule that holds it. With several observers on one expression the
    /// fire is one call for all of them, so it names none.
    pub async fn reference_of(&self, expression: &str) -> Option<String> {
        let records = self.records.lock().await;
        let mut holding = observers(&records)
            .filter(|r| !r.observed_state.is_terminal() && runs_on(r, expression));
        let only = holding.next()?;
        holding.next().is_none().then(|| only.id.clone())
    }

    /// `expression` fired at `fired`: its schedules carry the fire after it.
    pub async fn fired(self: &Arc<Self>, expression: &str, fired: DateTime<Utc>) {
        let next = next_run_at(expression, fired);
        let mut records = self.records.lock().await;
        let held: Vec<String> = observers(&records)
            .filter(|r| !r.observed_state.is_terminal() && runs_on(r, expression))
            .map(|r| r.external_id.clone())
            .collect();
        let of_chats = |id: &String| records.get(id).is_some_and(of_a_chat);
        if next.is_some() && held.iter().any(of_chats) {
            self.ask_whose();
        }
        for observer_id in held {
            let Some(mut record) = records.get(&observer_id).cloned() else {
                continue;
            };
            let known = record
                .attributes
                .get("next_run_at")
                .and_then(|v| v.as_i64());
            if known == next {
                continue;
            }
            match next {
                Some(next) => record.attributes.insert("next_run_at".into(), json!(next)),
                None => record.attributes.remove("next_run_at"),
            };
            record.revision = self.runtime.emit_upsert(record.clone()).await;
            record.instance_id = self.runtime.instance_id().to_string();
            records.insert(observer_id, record);
        }
    }

    /// The observer is gone: its job was released.
    pub async fn removed(&self, observer_id: &str) {
        let mut records = self.records.lock().await;
        let Some(mut record) = records
            .get(observer_id)
            .filter(|r| !r.observed_state.is_terminal())
            .cloned()
        else {
            return;
        };
        record.observed_state = ObservedState::Stopped;
        record.desired_state = DesiredState::Stopped;
        record.health = Health::Unknown;
        record.reason = Some("removed".into());
        record.capabilities.clear();
        record.finished_at = Some(now_ms());
        record.last_seen_at = now_ms();
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        records.insert(observer_id.to_string(), record);
        prune(&mut records);
    }
}

impl Provider {
    /// A saved schedule changed: its record says so, once.
    pub async fn saved(&self, saved: Saved) {
        let mut records = self.records.lock().await;
        let key = format!("{SAVED}{}", saved.id);
        let previous = records.get(&key);
        let Some(mut record) = saved_record(&self.namespace, &saved, previous) else {
            return;
        };
        if previous.is_some_and(|p| same_saved(p, &record)) {
            return;
        }
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        record.instance_id = self.runtime.instance_id().to_string();
        records.insert(key, record);
        prune(&mut records);
    }

    /// Every saved schedule there is (State was read): one this provider
    /// showed that is not among them is gone.
    pub async fn saved_all(&self, all: Vec<Saved>) {
        let listed: std::collections::HashSet<String> = all.iter().map(|s| s.id.clone()).collect();
        for saved in all {
            self.saved(saved).await;
        }
        let gone: Vec<String> = self
            .records
            .lock()
            .await
            .iter()
            .filter(|(key, r)| key.starts_with(SAVED) && !r.observed_state.is_terminal())
            .map(|(_, r)| r.external_id.clone())
            .filter(|id| !listed.contains(id))
            .collect();
        for id in gone {
            self.saved(Saved::gone(&id, SavedIs::Deleted)).await;
        }
    }

    /// Actions on the saved schedules are carried out by `keeper`.
    pub fn control(&self, keeper: Arc<Keeper>) {
        let _ = self.keeper.set(keeper);
    }

    /// A run by hand of an observer is a tick of `scheduler`.
    pub fn run_through(&self, scheduler: &Arc<Scheduler>) {
        let _ = self.scheduler.set(Arc::downgrade(scheduler));
    }

    /// The record of the saved schedule `id`, when nothing holds the records.
    #[cfg(test)]
    pub(crate) fn saved_now(&self, id: &str) -> Option<ActivityRecord> {
        let records = self.records.try_lock().ok()?;
        records.get(&format!("{SAVED}{id}")).cloned()
    }

    /// `cron::activities::command`, as the control plane calls it.
    pub async fn command(&self, request: CommandRequest) -> CommandResponse {
        let scheduler = self.scheduler.get().and_then(Weak::upgrade);
        command(
            &self.iii,
            &self.records,
            self.keeper.get(),
            scheduler,
            request,
        )
        .await
    }

    /// The Execution Context a run of the schedule `id` is made in: what it
    /// starts came from that schedule.
    pub fn context_of(&self, id: &str) -> ExecutionContext {
        let activity = iii_activity::activity_id(&self.namespace, PROVIDER, KIND, id);
        fire_context(Some(&activity))
    }

    /// What the keeper tells, in the order it tells it.
    pub fn watch(self: &Arc<Self>) -> Arc<dyn crate::keeper::Watch> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Vec<Saved>, bool)>();
        let provider = self.clone();
        tokio::spawn(async move {
            while let Some((schedules, all)) = rx.recv().await {
                match all {
                    true => provider.saved_all(schedules).await,
                    false => {
                        for saved in schedules {
                            provider.saved(saved).await;
                        }
                    }
                }
            }
        });
        Arc::new(Watcher {
            provider: self.clone(),
            tx,
        })
    }
}

/// The keeper's [`crate::keeper::Watch`]: hands what it tells to one task.
struct Watcher {
    provider: Arc<Provider>,
    tx: tokio::sync::mpsc::UnboundedSender<(Vec<Saved>, bool)>,
}

impl crate::keeper::Watch for Watcher {
    fn saw(&self, schedules: Vec<Saved>, all: bool) {
        let _ = self.tx.send((schedules, all));
    }

    fn context_of(&self, id: &str) -> ExecutionContext {
        self.provider.context_of(id)
    }
}

/// The records of the observers of `cron::on-tick`.
fn observers(records: &Records) -> impl Iterator<Item = &ActivityRecord> {
    records
        .iter()
        .filter(|(key, _)| !key.starts_with(SAVED))
        .map(|(_, r)| r)
}

/// Forgets the oldest removed schedules beyond [`STOPPED_KEPT`].
fn prune(records: &mut Records) {
    let mut stopped: Vec<(i64, String)> = records
        .values()
        .filter(|r| r.observed_state.is_terminal())
        .map(|r| (r.finished_at.unwrap_or_default(), r.external_id.clone()))
        .collect();
    let excess = stopped.len().saturating_sub(STOPPED_KEPT);
    stopped.sort();
    for (_, id) in stopped.into_iter().take(excess) {
        records.remove(&id);
    }
}

/// Removes the observer of a chat, as the chat itself would.
async fn remove_from_chat(iii: &IIIClient, observer_id: &str) -> CommandResponse {
    let Some(chats) = whose(iii).await else {
        return CommandResponse::failed("harness_unavailable", "the harness did not answer");
    };
    let chat = chats.get(observer_id);
    let Some((chat, kept_as)) = chat.and_then(|c| Some((c, c.observer_id.as_ref()?))) else {
        return CommandResponse::failed("not_found", "the harness has no such observer");
    };
    let payload = json!({ "session_id": chat.session_id, "observer_id": kept_as });
    let removed = iii
        .call(CallRequest {
            timeout_ms: Some(DISPOSE_TIMEOUT_MS),
            ..CallRequest::new(HARNESS_DISPOSE_FN, payload)
        })
        .await;
    match removed {
        Ok(_) => CommandResponse::completed(),
        Err(error) => CommandResponse::failed("not_removed", &error.to_string()),
    }
}

/// What a saved schedule takes: the keeper call `cron::schedules::pause`,
/// `resume`, `run` or `delete` makes, as the person makes it (the control
/// plane decided who may). An observer of `cron::on-tick` takes `run`, and
/// one a chat made `stop` too.
async fn command(
    iii: &IIIClient,
    records: &tokio::sync::Mutex<Records>,
    keeper: Option<&Arc<Keeper>>,
    scheduler: Option<Arc<Scheduler>>,
    request: CommandRequest,
) -> CommandResponse {
    let id = request.external_id.as_str();
    let (saved, of_chat) = {
        let records = records.lock().await;
        (
            records.contains_key(&format!("{SAVED}{id}")),
            records.get(id).is_some_and(of_a_chat),
        )
    };
    if of_chat && request.action == "stop" {
        return remove_from_chat(iii, id).await;
    }
    if !saved && request.action == "run" {
        let sent = match &scheduler {
            Some(scheduler) => scheduler.run_now(id).await,
            None => None,
        };
        return match sent {
            Some(true) => CommandResponse::completed(),
            Some(false) => {
                CommandResponse::failed("not_sent", "nothing was called: the engine is away")
            }
            None => CommandResponse::refused("not_found", "this schedule is gone"),
        };
    }
    if !saved {
        return CommandResponse::refused(
            NOT_SUPPORTED,
            "an observer of cron::on-tick belongs to whoever registered it: it only takes run",
        );
    }
    let Some(keeper) = keeper else {
        return CommandResponse::failed("not_ready", "the saved schedules are not read yet");
    };
    let done = match request.action.as_str() {
        "pause" => keeper.pause(id).await.map(drop),
        "resume" => keeper.resume(id, None).await.map(drop),
        "run" => keeper.run_now(id, None).await.map(drop),
        "stop" => keeper.delete(id).await,
        other => {
            return CommandResponse::refused(
                NOT_SUPPORTED,
                &format!("a saved schedule takes pause, resume, run and stop, not {other}"),
            );
        }
    };
    match done {
        Ok(()) => CommandResponse::completed(),
        Err(refusal) => CommandResponse::refused(refusal.code, &refusal.message),
    }
}

/// Registers `cron::activities::*`. The provider starts empty: observers
/// arrive through `on_tick`'s hooks, which call [`Provider::scheduled`], and
/// saved schedules through the keeper's [`Provider::watch`].
pub fn register(iii: &IIIClient) -> Arc<Provider> {
    let namespace = iii.namespace().unwrap_or_else(|| "default".to_string());
    let records: Arc<tokio::sync::Mutex<Records>> = Arc::default();
    let keeper: Arc<std::sync::OnceLock<Arc<Keeper>>> = Arc::default();
    let scheduler: Arc<std::sync::OnceLock<Weak<Scheduler>>> = Arc::default();
    let (commanded, controls, asks) = (records.clone(), keeper.clone(), iii.clone());
    let ticks = scheduler.clone();
    let shown = records.clone();
    let instance = Arc::new(std::sync::OnceLock::<String>::new());
    let stamp = instance.clone();
    let handlers = Handlers::new(move |request: iii_activity::SnapshotRequest| {
        let (records, stamp) = (shown.clone(), stamp.clone());
        async move {
            let records = records.lock().await;
            let since = request.since_ms.unwrap_or(i64::MAX);
            let activities = records
                .values()
                .filter(|r| {
                    !r.observed_state.is_terminal() || r.finished_at.is_some_and(|at| at > since)
                })
                .cloned()
                .map(|mut r| {
                    if let Some(instance) = stamp.get() {
                        r.instance_id.clone_from(instance);
                    }
                    r
                })
                .collect();
            Ok(SnapshotPage {
                activities,
                attention: Vec::new(),
                cursor: None,
            })
        }
    })
    .command(move |request: CommandRequest| {
        let (records, keeper, iii) = (commanded.clone(), controls.clone(), asks.clone());
        let scheduler = ticks.get().and_then(Weak::upgrade);
        async move { Ok(command(&iii, &records, keeper.get(), scheduler, request).await) }
    });
    let runtime = ProviderRuntime::register(iii, manifest(), handlers);
    let _ = instance.set(runtime.instance_id().to_string());
    Arc::new(Provider {
        runtime,
        namespace,
        records,
        keeper,
        scheduler,
        iii: iii.clone(),
        asking: std::sync::atomic::AtomicBool::new(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::{InitOptions, register_worker};
    use serde_json::Value;

    fn provider() -> Arc<Provider> {
        register(&register_worker("ws://127.0.0.1:1", InitOptions::default()))
    }

    #[test]
    fn the_manifest_has_one_kind_whose_saved_schedules_take_four_actions() {
        let m = manifest();
        assert_eq!((m.provider.as_str(), m.kinds.len()), ("cron", 1));
        assert_eq!(m.kinds[0].kind, "schedule");
        assert_eq!(m.kinds[0].label, "Scheduled task");
        assert_eq!(m.kinds[0].capabilities, ["pause", "resume", "run", "stop"]);
        assert!(!m.kinds[0].process);
        assert_eq!(
            m.kinds[0].attributes,
            ["target", "expression", "next_run_at"]
        );
    }

    fn at(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339).unwrap().to_utc()
    }

    #[test]
    fn the_next_run_comes_from_the_agenda() {
        let now = at("2026-12-21T08:00:00+00:00");
        assert_eq!(
            next_run_at("0 0 9 * * *", now),
            Some(at("2026-12-21T09:00:00+00:00").timestamp_millis())
        );
        // Weekdays only: a Saturday waits for the Monday.
        assert_eq!(
            next_run_at("0 0 9 * * Mon-Fri", at("2026-12-19T12:00:00+00:00")),
            Some(at("2026-12-21T09:00:00+00:00").timestamp_millis())
        );
        // Every minute is slow enough; every second is not.
        assert!(next_run_at("0 * * * * *", now).is_some());
        assert_eq!(next_run_at("* * * * * *", now), None);
        assert_eq!(next_run_at("*/10 * * * * *", now), None);
        assert_eq!(next_run_at("not a cron", now), None);
    }

    #[test]
    fn a_schedule_record_carries_its_next_run() {
        let record = record_of("default", "obs-1", "0 0 9 * * *", "app::daily");
        let next = record.attributes["next_run_at"].as_i64().unwrap();
        assert!(next > now_ms(), "{next}");
        for key in record.attributes.keys() {
            assert!(manifest().kinds[0].attributes.contains(key), "{key}");
        }
        let fast = record_of("default", "obs-2", "* * * * * *", "app::tick");
        assert!(!fast.attributes.contains_key("next_run_at"));
    }

    #[test]
    fn a_fire_says_it_came_from_a_schedule() {
        let context = fire_context(Some("default:cron:schedule:obs-1"));
        assert_eq!(context.started_from.as_deref(), Some("cron"));
        assert_eq!(
            context.started_from_ref.as_deref(),
            Some("default:cron:schedule:obs-1")
        );
        assert_eq!(fire_context(None).started_from_ref, None);
    }

    #[tokio::test]
    async fn a_fire_names_the_one_schedule_that_holds_the_expression() {
        let provider = provider();
        provider.scheduled("o1", "0 0 9 * * *", "app::a").await;
        assert_eq!(
            provider.reference_of("0 0 9 * * *").await.as_deref(),
            Some("default:cron:schedule:o1")
        );
        assert_eq!(provider.reference_of("0 0 10 * * *").await, None);
        provider.scheduled("o2", "0 0 9 * * *", "app::b").await;
        assert_eq!(
            provider.reference_of("0 0 9 * * *").await,
            None,
            "two schedules share the fire: it names neither"
        );
        provider.removed("o2").await;
        assert!(provider.reference_of("0 0 9 * * *").await.is_some());
    }

    #[tokio::test]
    async fn each_fire_moves_the_next_run_on() {
        let provider = provider();
        provider.scheduled("o1", "0 0 9 * * *", "app::a").await;
        let seq = provider.runtime.seq();
        // The fire it waits for, whatever today is: the next one is a day on.
        let waits = provider.records.lock().await["o1"].attributes["next_run_at"]
            .as_i64()
            .unwrap();
        let fired = DateTime::from_timestamp_millis(waits).unwrap();
        provider.fired("0 0 9 * * *", fired).await;
        let next = (fired + chrono::TimeDelta::days(1)).timestamp_millis();
        assert_eq!(
            provider.records.lock().await["o1"].attributes["next_run_at"],
            next
        );
        assert_eq!(provider.runtime.seq(), seq + 1);
        // The same fire again changes nothing.
        provider.fired("0 0 9 * * *", fired).await;
        assert_eq!(provider.runtime.seq(), seq + 1);
        // Another expression's fire does not touch it.
        provider.fired("0 0 10 * * *", fired).await;
        assert_eq!(provider.runtime.seq(), seq + 1);
    }

    #[test]
    fn an_active_schedule_waits_and_is_named_as_the_list_names_it() {
        let record = record_of("default", "obs-1", "0 0 9 * * Mon-Fri", "app::nightly");
        assert_eq!(record.id, "default:cron:schedule:obs-1");
        assert_eq!(record.name, "app::nightly");
        assert_eq!(record.attributes["expression"], "0 0 9 * * Mon-Fri");
        // D-109: whose a chat's is comes a moment later, and never as an expression.
        let poll = record_of("default", "obs-2", "0 */5 * * * *", HARNESS_DELIVER_FN);
        assert_eq!(poll.name, "A chat’s schedule");
        assert_eq!(record.label, "Scheduled task");
        assert_eq!(record.observed_state, ObservedState::Waiting);
        assert_eq!(record.capabilities, ["run"]);
        assert!(poll.capabilities.is_empty() && record.process.is_none());
        assert!(record.parent_id.is_none() && record.owner.is_none());
        assert_eq!(record.attributes["target"], "app::nightly");
    }

    /// D-109: what the agent called it, else its chat's title, which changes.
    #[tokio::test]
    async fn a_chats_schedule_has_the_name_the_list_gives_it() {
        let provider = provider();
        let says = |label: Value, title: &str| {
            crate::schedules::chats(&json!({ "observers": [{
                "engine_observer_id": "o1", "observer_id": "obs_1", "session_id": "s1",
                "label": label, "title": title,
            }] }))
        };
        let name = async || provider.records.lock().await["o1"].name.clone();
        provider
            .scheduled("o1", "0 */5 * * * *", HARNESS_DELIVER_FN)
            .await;
        assert_eq!(name().await, "A chat’s schedule");
        assert!(provider.learn(&says(Value::Null, "New chat")).await);
        assert_eq!(name().await, "New chat");
        assert!(
            provider
                .learn(&says(Value::Null, "Build orchestrator"))
                .await
        );
        assert_eq!(name().await, "Build orchestrator");
        assert!(
            provider
                .learn(&says(json!("Backup every 5 minutes"), "Build"))
                .await
        );
        assert_eq!(name().await, "Backup every 5 minutes");
        let seq = provider.runtime.seq();
        assert!(
            provider
                .learn(&says(json!("Backup every 5 minutes"), "Other"))
                .await
        );
        // A harness that is away takes no name back, and the engine handing it over again neither.
        assert!(provider.learn(&HashMap::new()).await);
        provider
            .scheduled("o1", "0 */5 * * * *", HARNESS_DELIVER_FN)
            .await;
        assert_eq!(provider.runtime.seq(), seq);
        // Its fires are found by the expression still, and the harness is asked again after one.
        provider
            .asking
            .store(false, std::sync::atomic::Ordering::SeqCst);
        provider
            .fired("0 */5 * * * *", at("2030-01-01T00:00:00+00:00"))
            .await;
        assert_eq!(provider.runtime.seq(), seq + 1);
        assert!(provider.asking.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// D-139: whoever made it, a person can run it now: one tick for it
    /// alone, whose id is the run's.
    #[tokio::test]
    async fn an_observer_is_run_by_hand_and_no_other_of_its_expression_is() {
        let provider = provider();
        let (scheduler, ticker) = crate::scheduler::tests::recording_scheduler();
        let scheduler = Arc::new(scheduler);
        provider.run_through(&scheduler);
        for id in ["o1", "o2"] {
            scheduler.retain(id, "0 0 9 1 1 *").await.unwrap();
            provider.scheduled(id, "0 0 9 1 1 *", "app::a").await;
        }
        let ask = async |id: &str, action: &str| {
            let request = CommandRequest {
                command_id: "c1".into(),
                activity_id: iii_activity::activity_id("default", PROVIDER, KIND, id),
                external_id: id.into(),
                kind: KIND.into(),
                action: action.into(),
                args: Value::Null,
                keep_external_ids: Vec::new(),
                lease_id: None,
                authority: iii_activity::Authority::local_user(),
            };
            serde_json::to_value(provider.command(request).await).unwrap()
        };
        assert_eq!(ask("o1", "run").await["status"], "completed");
        assert_eq!(*ticker.only.lock().unwrap(), [Some("o1".to_string())]);
        let sent = scheduler.sent("o1").await.unwrap();
        assert_eq!((sent.len(), sent[0].scheduled), (1, None));
        assert_eq!(sent[0].id.len(), 32);
        assert!(scheduler.sent("o2").await.unwrap().is_empty());
        // It is still its worker's: nothing else can be asked of it.
        assert_eq!(ask("o1", "stop").await["status"], "refused");
        scheduler.release("o1").await;
        assert_eq!(ask("o1", "run").await["status"], "refused");
        scheduler.shutdown().await;
    }

    /// One that ends after a number of runs would lose one to a run by hand.
    #[tokio::test]
    async fn a_chats_schedule_takes_run_unless_its_runs_are_counted() {
        let provider = provider();
        let says = |extra: Value| {
            let mut row = json!({ "engine_observer_id": "o1", "session_id": "s1" });
            row.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            crate::schedules::chats(&json!({ "observers": [row] }))
        };
        let takes = async || provider.records.lock().await["o1"].capabilities.clone();
        provider
            .scheduled("o1", "0 0 9 * * *", HARNESS_DELIVER_FN)
            .await;
        for (row, actions) in [
            (json!({ "once": true }), vec!["stop"]),
            (json!({ "once": false }), vec!["run", "stop"]),
            (json!({ "once": false, "max_fires": 3 }), vec!["stop"]),
        ] {
            provider.learn(&says(row.clone())).await;
            assert_eq!(takes().await, actions, "{row}");
        }
    }

    fn nightly(is: SavedIs) -> Saved {
        Saved {
            id: "0123456789abcdef0123456789abcdef".into(),
            name: "Back up Postgres".into(),
            target: "backup::snapshot".into(),
            is,
            next_run_at: Some(1_900_000_000_000),
            made_in: Some(ExecutionContext {
                project_id: Some("p1".into()),
                ..ExecutionContext::default()
            }),
            by_person: true,
        }
    }

    /// D-31: a schedule a person saved from the CLI (no tree, no origin) says
    /// "by you"; one an agent saved in a chat shows under that chat's tree
    /// (its origin comes from the root), with no parent to end under it; one
    /// a call made with an origin keeps it.
    #[test]
    fn a_saved_schedule_says_who_saved_it() {
        let by_cli = Saved {
            made_in: None,
            ..nightly(SavedIs::Waiting)
        };
        let record = saved_record("default", &by_cli, None).unwrap();
        assert_eq!(record.context.started_from.as_deref(), Some("console"));
        assert_eq!(
            (record.parent_id.as_deref(), record.root_id.as_deref()),
            (None, None)
        );

        let chat = "default:harness:agent.session:s_1";
        let by_agent = Saved {
            made_in: Some(ExecutionContext {
                activity_id: Some(chat.into()),
                root_activity_id: Some(chat.into()),
                project_id: Some("p1".into()),
                ..ExecutionContext::default()
            }),
            by_person: false,
            ..nightly(SavedIs::Waiting)
        };
        let record = saved_record("default", &by_agent, None).unwrap();
        assert_eq!(record.root_id.as_deref(), Some(chat));
        assert_eq!(record.parent_id, None, "it outlives the turn that saved it");
        assert_eq!(
            record.context.started_from, None,
            "the root says where it came from"
        );
        assert_eq!(record.context.project_id.as_deref(), Some("p1"));
        // Deleted, it still says it.
        let gone = Saved::gone(&by_agent.id, SavedIs::Deleted);
        let deleted = saved_record("default", &gone, Some(&record)).unwrap();
        assert_eq!(deleted.root_id.as_deref(), Some(chat));

        let from_slack = Saved {
            made_in: Some(ExecutionContext::default().started_from("slack", Some("t-1"))),
            ..nightly(SavedIs::Waiting)
        };
        let record = saved_record("default", &from_slack, None).unwrap();
        assert_eq!(record.context.started_from.as_deref(), Some("slack"));
        assert_eq!(record.context.started_from_ref.as_deref(), Some("t-1"));
    }

    #[test]
    fn a_saved_schedule_is_a_scheduled_task_named_as_it_was_saved() {
        let waiting = saved_record("default", &nightly(SavedIs::Waiting), None).unwrap();
        assert_eq!(
            waiting.id,
            "default:cron:schedule:0123456789abcdef0123456789abcdef"
        );
        assert_eq!(
            (waiting.kind.as_str(), waiting.label.as_str()),
            ("schedule", "Scheduled task")
        );
        assert_eq!(waiting.name, "Back up Postgres");
        assert_eq!(waiting.observed_state, ObservedState::Waiting);
        assert_eq!(waiting.attributes["target"], "backup::snapshot");
        assert_eq!(waiting.attributes["next_run_at"], 1_900_000_000_000_i64);
        for key in waiting.attributes.keys() {
            assert!(manifest().kinds[0].attributes.contains(key), "{key}");
        }
        // What it takes now, in the project it was made in (A20).
        assert_eq!(waiting.capabilities, ["pause", "run", "stop"]);
        assert_eq!(waiting.context.project_id.as_deref(), Some("p1"));
        let paused = saved_record("default", &nightly(SavedIs::Paused), Some(&waiting)).unwrap();
        assert_eq!(
            (paused.observed_state, paused.reason.as_deref()),
            (ObservedState::Paused, Some("paused"))
        );
        assert!(!paused.attributes.contains_key("next_run_at"));
        assert_eq!(paused.capabilities, ["resume", "run", "stop"]);
        let ended = saved_record("default", &nightly(SavedIs::Ended), Some(&waiting)).unwrap();
        assert_eq!(
            (ended.observed_state, ended.reason.as_deref()),
            (ObservedState::Completed, Some("ended"))
        );
        assert!(ended.finished_at.is_some());
        assert!(
            ended.capabilities.is_empty(),
            "nothing to come, nothing to take"
        );
        // Deleted: the keeper no longer has its name or target, the record keeps them.
        let id = &nightly(SavedIs::Waiting).id;
        let deleted = saved_record(
            "default",
            &Saved::gone(id, SavedIs::Deleted),
            Some(&waiting),
        )
        .unwrap();
        assert_eq!(
            (deleted.observed_state, deleted.reason.as_deref()),
            (ObservedState::Stopped, Some("deleted"))
        );
        assert_eq!(deleted.name, "Back up Postgres");
        assert_eq!(deleted.attributes["target"], "backup::snapshot");
        assert_eq!(deleted.context.project_id.as_deref(), Some("p1"));
        assert!(deleted.capabilities.is_empty());
        let broken = saved_record(
            "default",
            &Saved::gone(id, SavedIs::CannotRun),
            Some(&waiting),
        )
        .unwrap();
        assert_eq!(broken.observed_state, ObservedState::Failed);
        // One never seen whose definition is gone has no record.
        assert!(saved_record("default", &Saved::gone(id, SavedIs::Deleted), None).is_none());
    }

    #[tokio::test]
    async fn saved_schedules_are_published_once_per_change_and_kept_apart_from_observers() {
        let provider = provider();
        provider.saved(nightly(SavedIs::Waiting)).await;
        provider.saved(nightly(SavedIs::Waiting)).await;
        assert_eq!(provider.runtime.seq(), 1, "the same schedule again");
        // A saved schedule named like an expression is not one of its observers.
        let mut named = nightly(SavedIs::Waiting);
        named.id = "fedcba9876543210fedcba9876543210".into();
        named.name = "0 0 9 * * *".into();
        provider.saved(named).await;
        provider.scheduled("o1", "0 0 9 * * *", "app::a").await;
        assert_eq!(
            provider.reference_of("0 0 9 * * *").await.as_deref(),
            Some("default:cron:schedule:o1")
        );
        // State was read: the one not among them is gone.
        let seq = provider.runtime.seq();
        provider.saved_all(vec![nightly(SavedIs::Paused)]).await;
        assert_eq!(provider.runtime.seq(), seq + 2, "one paused, one deleted");
        let records = provider.records.lock().await;
        assert_eq!(
            records["saved:fedcba9876543210fedcba9876543210"]
                .reason
                .as_deref(),
            Some("deleted")
        );
        assert_eq!(
            records["saved:0123456789abcdef0123456789abcdef"].observed_state,
            ObservedState::Paused
        );
        assert_eq!(records["o1"].observed_state, ObservedState::Waiting);
    }

    #[tokio::test]
    async fn an_observer_and_an_unread_keeper_take_no_action() {
        let provider = provider();
        provider.scheduled("o1", "0 0 9 * * *", "app::a").await;
        provider.saved(nightly(SavedIs::Waiting)).await;
        let asked = |external_id: &str, action: &str| CommandRequest {
            command_id: "c1".into(),
            activity_id: format!("default:cron:schedule:{external_id}"),
            external_id: external_id.into(),
            kind: KIND.into(),
            action: action.into(),
            args: serde_json::Value::Null,
            keep_external_ids: Vec::new(),
            lease_id: None,
            authority: iii_activity::Authority::local_user(),
        };
        let observer = provider.command(asked("o1", "pause")).await;
        assert_eq!(
            (observer.status, observer.reason.as_deref()),
            (iii_activity::CommandStatus::Refused, Some(NOT_SUPPORTED))
        );
        let saved = nightly(SavedIs::Waiting).id;
        let unread = provider.command(asked(&saved, "pause")).await;
        assert_eq!(unread.status, iii_activity::CommandStatus::Failed);
    }

    #[tokio::test]
    async fn a_saved_schedules_run_says_it_came_from_it() {
        let context = provider().context_of("0123456789abcdef0123456789abcdef");
        assert_eq!(context.started_from.as_deref(), Some("cron"));
        assert_eq!(
            context.started_from_ref.as_deref(),
            Some("default:cron:schedule:0123456789abcdef0123456789abcdef")
        );
    }

    #[tokio::test]
    async fn schedules_come_and_go_and_a_repeat_sends_nothing() {
        let provider = provider();
        provider.scheduled("o1", "* * * * * *", "app::a").await;
        assert_eq!(provider.runtime.seq(), 1);
        provider.scheduled("o1", "* * * * * *", "app::a").await;
        assert_eq!(provider.runtime.seq(), 1, "the same observer again");
        provider.scheduled("o2", "*/2 * * * * *", "app::b").await;
        assert_eq!(provider.runtime.seq(), 2);

        provider.removed("o1").await;
        provider.removed("o1").await;
        provider.removed("nobody").await;
        assert_eq!(provider.runtime.seq(), 3, "one stop for one removal");

        let records = provider.records.lock().await;
        let o1 = &records["o1"];
        assert_eq!(o1.observed_state, ObservedState::Stopped);
        assert_eq!(o1.reason.as_deref(), Some("removed"));
        assert!(o1.finished_at.is_some());
        assert_eq!(records["o2"].observed_state, ObservedState::Waiting);
        // A late hook for a stopped observer changes nothing until it is added again.
        drop(records);
        provider.scheduled("o1", "* * * * * *", "app::a").await;
        assert_eq!(provider.runtime.seq(), 4, "added again");
        assert_eq!(
            provider.records.lock().await["o1"].observed_state,
            ObservedState::Waiting
        );
    }
}
