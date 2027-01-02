//! `harness::on-session-finished`: a session's work is over. Not one turn of
//! it: a session that waits for an answer, a timer, a sub-agent, a queued
//! message or its usage limit goes on by itself, so its last turn is not its end.
//!
//! [`crate::child_report`] knows this for the parent of a sub-agent; here it is
//! an ordinary event of any session, whichever harness runs it, that agents,
//! workers and code observe. An observer names its session in the args. One
//! that is added after the session finished gets the event at once
//! (`already`), so nobody has to look first and lose the race.
//!
//! Whatever ends a wait calls [`look`]: every way a turn ends, a sub-agent's
//! end, a settled card, a message taken back and a change among the session's
//! observers. `harness::status` says what a session still waits for
//! ([`waits_for`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::protocol::{CallAction, CallRequest};
use iii_sdk::{IIIClient, ObserveRejection, Observer};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::child_report::ChildTurn;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

pub const ON_SESSION_FINISHED_FN: &str = "harness::on-session-finished";

const DESC: &str = "A session finished: its last turn ended and nothing goes on by itself, no open question or \
     approval, no queued message, no observer or timer of its own that it waits for, no sub-agent. Args \
     { session_id } name it. An observer added after it finished gets the event at once, with `already`. \
     `event_id` is the same when an end is told again. \
     `outcome` is finished, failed, stopped or deleted; `result` is its last answer.";

/// When an end that could not be read or told is tried again.
const TRY_AGAIN_MS: i64 = 30_000;

/// A session that waits is looked at when one of its waits ends. This is for an
/// end nobody told, so that no observer is left waiting for good.
const LOOK_AGAIN_MS: i64 = 10 * 60_000;

/// How often an end is told to a one-time observer that did not take it.
const TELLINGS: u64 = 3;

/// A text answer longer than this is cut; a JSON one comes whole.
const RESULT_CHARS: usize = 6_000;

/// The last end each observer was told, so a restart does not tell it again.
pub(crate) const TOLD_SCOPE: &str = "harness_finished";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishedArgs {
    /// The session to observe.
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Finished,
    Failed,
    Stopped,
    Deleted,
}

// The answer comes along because it is what a session waits for another one
// for: it goes on with it, without a turn that only reads. Whoever may not read
// the session any more gets the end without it (`readable`), and
// without the turn, so without `event_id`: `finished_at` tells the ends apart there.
/// `harness::on-session-finished`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionFinishedEvent {
    /// This end: the same when it is told again, another one for the next end.
    pub event_id: String,
    pub session_id: String,
    /// The turn it ended with. Absent when the session is deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub outcome: Outcome,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Its last answer: the value itself when it was asked for JSON, else the
    /// text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The text was too long: `harness::status` with `verbose` has the whole.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    pub finished_at: i64,
    /// It had finished before this observer was added.
    pub already: bool,
}

impl SessionFinishedEvent {
    fn id(session_id: &str, turn_id: Option<&str>) -> String {
        format!("{session_id}/{}", turn_id.unwrap_or("deleted"))
    }

    /// What tells one end from the next.
    fn end(&self) -> &str {
        self.turn_id.as_deref().unwrap_or("deleted")
    }
}

/// What a session still waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    /// It has not begun.
    Message,
    /// A turn runs, or waits for an approval.
    Turn,
    /// It carries on by itself after its provider's usage limit, or once its provider answers.
    Limit,
    /// An answer to its question.
    Answer,
    /// Something it observes once, a timer included.
    Observer,
    Subagent,
    /// A message in its queue.
    Queue,
}

/// Before what a session waits for, in the reason of its status `done`.
const NOT_FINISHED: &str = "not finished: it waits for ";

impl WaitsFor {
    /// What the lists of sessions say beside `done`. Only of a wait whose end
    /// starts the session again and which nothing else there shows.
    fn in_lists(self) -> Option<&'static str> {
        match self {
            Self::Observer => Some("an event or a timer"),
            Self::Subagent => Some("a sub-agent"),
            _ => None,
        }
    }
}

/// What a stored status says its session waits for ([`show_wait`]). Only the
/// words written here: any worker may store a reason.
pub(crate) fn shown_wait(status: Option<&str>, reason: Option<&str>) -> Option<&'static str> {
    let waits = reason.filter(|_| status == Some("done"))?;
    let waits = waits.strip_prefix(NOT_FINISHED)?;
    [WaitsFor::Observer, WaitsFor::Subagent]
        .into_iter()
        .filter_map(WaitsFor::in_lists)
        .find(|words| *words == waits)
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Finished(Box<SessionFinishedEvent>),
    Waits(WaitsFor),
}

/// Who observes which session, in this process: the engine adds every observer
/// again when the harness is back.
#[derive(Clone, Default)]
pub struct Observers {
    by_session: Arc<Mutex<HashMap<String, Vec<String>>>>,
    /// The looks and status writes under way, for tests that count what they do.
    #[cfg(test)]
    looking: Arc<std::sync::atomic::AtomicUsize>,
}

impl Observers {
    pub(crate) fn add(&self, session_id: &str, observer_id: &str) {
        let mut map = self.by_session.lock().unwrap_or_else(|p| p.into_inner());
        let observers = map.entry(session_id.to_string()).or_default();
        if !observers.iter().any(|known| known == observer_id) {
            observers.push(observer_id.to_string());
        }
    }

    fn remove(&self, session_id: &str, observer_id: &str) {
        let mut map = self.by_session.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(observers) = map.get_mut(session_id) {
            observers.retain(|known| known != observer_id);
            if observers.is_empty() {
                map.remove(session_id);
            }
        }
    }

    fn of(&self, session_id: &str) -> Vec<String> {
        let map = self.by_session.lock().unwrap_or_else(|p| p.into_inner());
        map.get(session_id).cloned().unwrap_or_default()
    }

    fn sessions(&self) -> Vec<String> {
        let map = self.by_session.lock().unwrap_or_else(|p| p.into_inner());
        map.keys().cloned().collect()
    }
}

pub(crate) fn register(iii: &Arc<IIIClient>, deps: &Deps) {
    follow_observers(deps);
    let added = deps.clone();
    iii.on_observer_added_for(ON_SESSION_FINISHED_FN, move |obs: Observer| {
        let deps = added.clone();
        async move {
            crate::events::refuse_spawn_target(obs.clone()).await?;
            let args: FinishedArgs = obs.args()?;
            deps.finished.add(&args.session_id, obs.id());
            // Observed first, then looked: an end between the two is told by
            // one of them, and `told` keeps it at one.
            tokio::spawn(async move {
                if obs.accepted().await.is_ok() {
                    tell(&deps, &args.session_id, Some(obs.id())).await;
                }
            });
            Ok::<(), ObserveRejection>(())
        }
    });
    let removed = deps.clone();
    iii.on_observer_removed_for(ON_SESSION_FINISHED_FN, move |obs: Observer| {
        let deps = removed.clone();
        async move {
            let Ok(args) = obs.args::<FinishedArgs>() else {
                return;
            };
            deps.finished.remove(&args.session_id, obs.id());
            tokio::spawn(async move { forget(&deps, &args.session_id, obs.id()).await });
        }
    });
    iii.on_observation_match_for(
        ON_SESSION_FINISHED_FN,
        iii_sdk::Match::predicate(crate::events::for_observer_or_every),
    );
    iii.register_function(
        ON_SESSION_FINISHED_FN,
        crate::events::event_registration(
            DESC,
            crate::surface::schema_value::<SessionFinishedEvent>(),
        )
        .args_format::<FinishedArgs>(),
    );
}

/// Look at a session whenever its observers change: one it waited for may be
/// gone.
pub(crate) fn follow_observers(deps: &Deps) {
    use tokio::sync::broadcast::error::RecvError;
    let (deps, mut changed) = (deps.clone(), deps.events.observers_changed());
    tokio::spawn(async move {
        loop {
            match changed.recv().await {
                Ok(session_id) => look(&deps, &session_id),
                // Some were missed, and nobody knows whose.
                Err(RecvError::Lagged(_)) => {
                    for session_id in deps.finished.sessions() {
                        look(&deps, &session_id);
                    }
                }
                Err(RecvError::Closed) => return,
            }
        }
    });
}

/// Something `session_id` may have waited for ended, or the session is gone:
/// say so where sessions are listed, and tell whoever observes it, if it
/// finished with that. Detached: the caller may hold the session's lock.
pub(crate) fn look(deps: &Deps, session_id: &str) {
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    #[cfg(test)]
    let under_way = end_tests::UnderWay::of(&deps);
    tokio::spawn(async move {
        #[cfg(test)]
        let _under_way = under_way;
        if let Err(error) = show_wait(&deps, &session_id).await {
            tracing::warn!(%session_id, %error, "a list of sessions may not say what this one waits for");
        }
        if !deps.finished.of(&session_id).is_empty() {
            tell(&deps, &session_id, None).await;
        }
    });
}

/// Keep the reason of a `done` session up to what it waits for. `done` says
/// that its turn ended, and whoever reads only that takes the session for
/// finished. Another reason, such as `stopped`, stays.
async fn show_wait(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    // Read first without the lock: who only tries for it, as a wait for a usage
    // limit does, takes a held one for a turn that runs.
    if shown_now(deps, session_id).await?.is_none() {
        return Ok(());
    }
    // Every status is written under it, so no turn that starts is called done,
    // and one that is ending has ended.
    let _status = deps.locks.guard(session_id).await;
    let Some(shown) = shown_now(deps, session_id).await? else {
        return Ok(());
    };
    let waits = waits_for(deps, session_id).await?;
    let waits = waits.and_then(WaitsFor::in_lists);
    if waits == shown {
        return Ok(());
    }
    let reason = waits.map(|waits| format!("{NOT_FINISHED}{waits}"));
    let session = deps.session().await;
    session
        .set_status(session_id, "done", reason.as_deref())
        .await
}

/// What the lists say that `session_id` waits for, if that is for [`show_wait`]
/// to say: it is `done`, for no other reason, and no other agent's own.
async fn shown_now(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<Option<&'static str>>, HarnessError> {
    let Some(stored) = deps.session().await.summary(session_id).await? else {
        return Ok(None);
    };
    let (status, reason) = (stored.status.as_deref(), stored.status_reason.as_deref());
    let shown = shown_wait(status, reason);
    let agents_own = crate::session_status::run_by_another_agent;
    let others = status != Some("done")
        || (reason.is_some() && shown.is_none())
        || stored.metadata.as_ref().is_some_and(agents_own);
    Ok((!others).then_some(shown))
}

/// Tell every observer of `session_id` that it finished, if it did and they
/// were not told this end yet. `added` is the one that was added just now.
async fn tell(deps: &Deps, session_id: &str, added: Option<&str>) {
    let _one_at_a_time = deps.finished_locks.guard(session_id).await;
    let observers = deps.finished.of(session_id);
    if observers.is_empty() {
        return;
    }
    let event = match settled_state(deps, session_id).await {
        Ok(State::Finished(event)) => *event,
        Ok(State::Waits(_)) => return look_later(deps, session_id, LOOK_AGAIN_MS),
        Err(error) => {
            tracing::warn!(session_id, %error, "could not tell whether a session finished; looking again");
            return look_later(deps, session_id, TRY_AGAIN_MS);
        }
    };
    let mut missed = false;
    for observer in observers {
        let already = added == Some(observer.as_str());
        missed |= !told(deps, &observer, &event, already).await;
    }
    // One that stands is told the next end too.
    if !deps.finished.of(session_id).is_empty() {
        let in_ms = if missed { TRY_AGAIN_MS } else { LOOK_AGAIN_MS };
        look_later(deps, session_id, in_ms);
    }
}

/// [`state`], and an end only while no turn of the session is ending or
/// starting: a turn that ends takes the last message out of the queue before
/// the turn that answers it is there.
async fn settled_state(deps: &Deps, session_id: &str) -> Result<State, HarnessError> {
    match state(deps, session_id).await? {
        State::Finished(_) => {
            let _between_turns = deps.locks.guard(session_id).await;
            state(deps, session_id).await
        }
        waits => Ok(waits),
    }
}

fn look_later(deps: &Deps, session_id: &str, in_ms: i64) {
    let (worker, id) = (deps.clone(), session_id.to_string());
    let at = AgentMessage::now_ms() + in_ms;
    deps.finished_timers.arm(session_id, at, async move {
        tell(&worker, &id, None).await;
    });
}

/// Send `event` to one observer unless it had this end. False when it has to
/// be looked at again: it could not be sent, or nobody knows yet whether an
/// agent's one-time observer took it. A harness that dies in between would
/// otherwise leave a session waiting for good.
async fn told(deps: &Deps, observer: &str, event: &SessionFinishedEvent, already: bool) -> bool {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let before = match crate::state::state_get(&deps.iii, TOLD_SCOPE, observer, timeout_ms).await {
        Ok(before) => before,
        Err(error) => {
            tracing::warn!(observer, %error, "could not read what an observer was told");
            return false;
        }
    };
    let times = if before["end"] == event.end() {
        before["times"].as_u64().unwrap_or(TELLINGS)
    } else {
        0
    };
    if times > 0 {
        match waits_still(deps, observer).await {
            Ok(true) if times < TELLINGS => {}
            Ok(_) => return true,
            Err(error) => {
                tracing::warn!(observer, %error, "could not read whether an end arrived");
                return false;
            }
        }
    }
    let already = match times {
        // One it was not told while the harness was away is news, not history.
        0 => already && before.is_null(),
        _ => before["already"] == true,
    };
    let event = SessionFinishedEvent {
        already,
        ..event.clone()
    };
    let end = json!({ "end": event.end(), "times": times + 1, "already": already });
    let request = CallRequest::new(ON_SESSION_FINISHED_FN, json!(event))
        .metadata(json!({ "for_observer": observer }))
        .action(CallAction::Void);
    if let Err(error) = deps.iii.call(request).await {
        tracing::warn!(observer, %error, "session finished event failed");
        return false;
    }
    let stored = crate::state::state_set(&deps.iii, TOLD_SCOPE, observer, end, timeout_ms).await;
    if let Err(error) = stored {
        tracing::warn!(observer, %error, "an end may be told again after a restart");
    }
    !matches!(waits_still(deps, observer).await, Ok(true) | Err(_))
}

/// Whether `observer` is an agent's one-time observer that has not fired. Its
/// engine observer has the binding's id.
async fn waits_still(deps: &Deps, observer: &str) -> Result<bool, HarnessError> {
    let binding = deps.bindings().await.get(observer).await?;
    Ok(binding.is_some_and(|b| b.lifecycle.once && !b.is_spent()))
}

/// Drop what a removed observer was told. Later, and only if it is gone for
/// good: a worker that restarts adds its observers again, and an agent's one
/// stands as long as its binding.
async fn forget(deps: &Deps, session_id: &str, observer: &str) {
    tokio::time::sleep(std::time::Duration::from_millis(TRY_AGAIN_MS as u64)).await;
    let _one_at_a_time = deps.finished_locks.guard(session_id).await;
    let back = deps.finished.of(session_id).iter().any(|id| id == observer);
    if back || !matches!(deps.bindings().await.get(observer).await, Ok(None)) {
        return;
    }
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let _ = crate::state::state_delete(&deps.iii, TOLD_SCOPE, observer, timeout_ms).await;
}

/// Whether `session_id` finished, and with what, or what it waits for.
pub async fn state(deps: &Deps, session_id: &str) -> Result<State, HarnessError> {
    let session = deps.session().await;
    let Some(summary) = session.summary(session_id).await? else {
        return Ok(State::Finished(Box::new(SessionFinishedEvent {
            event_id: SessionFinishedEvent::id(session_id, None),
            session_id: session_id.to_string(),
            turn_id: None,
            title: None,
            outcome: Outcome::Deleted,
            reason: None,
            result: None,
            cut: false,
            finished_at: AgentMessage::now_ms(),
            already: false,
        })));
    };
    let Some(turn) = crate::child_report::read_child(deps, session_id, None).await? else {
        return Ok(State::Waits(WaitsFor::Message));
    };
    if let Some(waits) = waits_beside(deps, session_id, &turn).await? {
        return Ok(State::Waits(waits));
    }
    let title = Some(summary.title).filter(|title| !title.is_empty());
    Ok(State::Finished(Box::new(
        event(deps, session_id, title, &turn).await?,
    )))
}

/// What `session_id` still waits for; `None` when its work is over.
pub async fn waits_for(deps: &Deps, session_id: &str) -> Result<Option<WaitsFor>, HarnessError> {
    match crate::child_report::read_child(deps, session_id, None).await? {
        Some(turn) => waits_beside(deps, session_id, &turn).await,
        None => Ok(Some(WaitsFor::Message)),
    }
}

async fn waits_beside(
    deps: &Deps,
    session_id: &str,
    turn: &ChildTurn,
) -> Result<Option<WaitsFor>, HarnessError> {
    if !turn.ended_for_good() {
        return Ok(Some(WaitsFor::Turn));
    }
    if crate::limit_wait::holds_report(deps, session_id).await? {
        return Ok(Some(WaitsFor::Limit));
    }
    if crate::ask_store::open_count(deps, session_id).await? > 0 {
        return Ok(Some(WaitsFor::Answer));
    }
    let bindings = deps.bindings().await.list_for_owner(session_id).await?;
    for binding in &bindings {
        if let Some(waits) = waits_on(binding, deps.deliveries.contains(&binding.id)) {
            return Ok(Some(waits));
        }
        if runs_silently(deps, binding).await? {
            return Ok(Some(WaitsFor::Subagent));
        }
    }
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let queued = crate::state::list_queued(&deps.iii, session_id, timeout_ms).await?;
    if !queued.is_empty() {
        return Ok(Some(WaitsFor::Queue));
    }
    // What ended one of these waits started a turn, maybe after the turn was
    // read above. Read last, because every wait passes on in this order.
    let last = crate::child_report::read_child(deps, session_id, None).await?;
    let same = last.is_some_and(|last| last.turn_id() == turn.turn_id() && last.ended_for_good());
    Ok((!same).then_some(WaitsFor::Turn))
}

/// What `binding` keeps its session waiting for. A standing observer does not:
/// "every time the build fails" never ends, and its session is done between
/// two builds. A one-time one does until its call has answered, not only until
/// it fired: a function it calls may be about to send the session a message.
fn waits_on(binding: &crate::bindings::Binding, delivering: bool) -> Option<WaitsFor> {
    if !binding.lifecycle.once || (binding.is_spent() && !delivering) {
        return None;
    }
    match crate::child_report::mode(binding) {
        Some(crate::child_report::Mode::All) => Some(WaitsFor::Subagent),
        // Reports only a failure: [`runs_silently`] looks at the child.
        Some(crate::child_report::Mode::Failures) => None,
        None => Some(WaitsFor::Observer),
    }
}

/// Whether `binding` stands for a sub-agent that still runs and would report
/// only a failure.
async fn runs_silently(
    deps: &Deps,
    binding: &crate::bindings::Binding,
) -> Result<bool, HarnessError> {
    use crate::child_report::{Mode, child_of, mode, read_child};
    let silent = mode(binding) == Some(Mode::Failures) && !binding.is_spent();
    let Some(child) = child_of(binding).filter(|_| silent) else {
        return Ok(false);
    };
    let turn = read_child(deps, child, None).await?;
    Ok(turn.is_some_and(|turn| !turn.ended_for_good())
        || crate::limit_wait::holds_report(deps, child).await?)
}

/// `event` as the owner of `binding` may read it now. Its right to read the
/// other session was asked when it observed, and may be gone since: then it is
/// told the end all the same, or it would wait for good, but not the words.
/// Of collected events, each.
pub(crate) async fn readable(
    deps: &Deps,
    binding: &crate::bindings::Binding,
    event: Value,
) -> Value {
    let Some(other) = named_session(binding) else {
        return event;
    };
    let policy = crate::policy::CompiledPolicy::from(binding.capability.as_ref());
    let me = &binding.owner.session_id;
    match crate::functions::observe::may_read(deps, me, &policy, other).await {
        Ok(()) => event,
        Err(why) => {
            tracing::info!(binding = %binding.id, %why, "a session's end is told without its words");
            without_words(event)
        }
    }
}

fn without_words(event: Value) -> Value {
    let Value::Object(mut event) = event else {
        return Value::Null;
    };
    if let Some(Value::Array(events)) = event.remove("events") {
        let events: Vec<Value> = events.into_iter().map(without_words).collect();
        event.retain(|key, _| matches!(key.as_str(), "collected" | "left_out"));
        event.insert("events".into(), events.into());
        return event.into();
    }
    event.retain(|key, _| {
        matches!(
            key.as_str(),
            "session_id" | "outcome" | "finished_at" | "already"
        )
    });
    event.into()
}

/// Refuse that `me` observes the end of `other` while `other` observes the end
/// of `me`, itself or through others. Observed once, none of them would ever
/// finish; observed every time, they would wake each other without end.
pub(crate) fn reject_circle(
    bindings: &[crate::bindings::Binding],
    me: &str,
    other: &str,
) -> Result<(), HarnessError> {
    let mut seen = vec![other];
    let mut next = 0;
    while let Some(session) = seen.get(next).copied() {
        next += 1;
        let waits_for = bindings
            .iter()
            .filter(|b| b.owner.session_id == session)
            .filter_map(observed_session);
        for awaited in waits_for {
            if awaited == me {
                return Err(HarnessError::InvalidRequest(format!(
                    "`{other}` observes the end of this session already, itself or through others: \
                     they would wait for each other, or wake each other without end. Let one of \
                     the two send the other a message with `harness::send`."
                )));
            }
            if !seen.contains(&awaited) {
                seen.push(awaited);
            }
        }
    }
    Ok(())
}

/// The session whose end `binding` still tells its owner: one it observes, or
/// its sub-agent.
fn observed_session(binding: &crate::bindings::Binding) -> Option<&str> {
    if binding.is_spent() {
        return None;
    }
    if crate::child_report::mode(binding).is_some() {
        return crate::child_report::child_of(binding);
    }
    named_session(binding)
}

/// The session `binding` observes the end of with this event.
fn named_session(binding: &crate::bindings::Binding) -> Option<&str> {
    let source = binding.source.as_ref()?;
    if source.function_id != ON_SESSION_FINISHED_FN {
        return None;
    }
    source.args.as_ref()?.get("session_id")?.as_str()
}

async fn event(
    deps: &Deps,
    session_id: &str,
    title: Option<String>,
    turn: &ChildTurn,
) -> Result<SessionFinishedEvent, HarnessError> {
    let ending = turn.ending(deps).await?;
    let result = turn.result_value(&ending);
    let (result, cut) = cut_text(result);
    Ok(SessionFinishedEvent {
        event_id: SessionFinishedEvent::id(session_id, Some(turn.turn_id())),
        session_id: session_id.to_string(),
        turn_id: Some(turn.turn_id().to_string()),
        title,
        outcome: if ending.failure() {
            Outcome::Failed
        } else if ending.cancelled() {
            Outcome::Stopped
        } else {
            Outcome::Finished
        },
        reason: ending.reason(),
        result,
        cut: cut || ending.shortened(),
        finished_at: turn.ended_at().unwrap_or_else(AgentMessage::now_ms),
        already: false,
    })
}

fn cut_text(result: Option<Value>) -> (Option<Value>, bool) {
    match result {
        Some(Value::String(text)) => match text.char_indices().nth(RESULT_CHARS) {
            Some((end, _)) => (Some(json!(&text[..end])), true),
            None => (Some(Value::String(text)), false),
        },
        other => (other, false),
    }
}

#[cfg(test)]
#[path = "finished_tests.rs"]
pub(crate) mod end_tests;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn binding(once: bool, fires: u64) -> crate::bindings::Binding {
        serde_json::from_value(json!({
            "id": "sub_1",
            "owner": { "session_id": "s1" },
            "target": { "function_id": "harness::send" },
            "source": { "function_id": "harness::on-timer" },
            "lifecycle": { "once": once },
            "fires": fires,
            "created_at": 0,
        }))
        .unwrap()
    }

    /// Prevents: "once chat X is done" starting while X waits for its build,
    /// and never starting because X has a rule that stands for weeks.
    #[test]
    fn a_session_waits_for_what_it_observes_once() {
        assert_eq!(waits_on(&binding(true, 0), false), Some(WaitsFor::Observer));
        assert_eq!(waits_on(&binding(false, 3), false), None);
        assert_eq!(waits_on(&binding(true, 1), false), None);
        // It fired, and the function it calls has not answered yet.
        assert_eq!(waits_on(&binding(true, 1), true), Some(WaitsFor::Observer));
    }

    #[test]
    fn a_child_that_reports_keeps_its_parent_waiting() {
        use crate::child_report::Mode;
        use crate::child_report::tests::report_binding;
        let all = report_binding("cr_1", "p", "c", Mode::All);
        assert_eq!(waits_on(&all, false), Some(WaitsFor::Subagent));
        let failures = report_binding("cr_1", "p", "c", Mode::Failures);
        assert_eq!(waits_on(&failures, false), None);
    }

    fn waits(owner: &str, other: &str, once: bool) -> crate::bindings::Binding {
        let mut binding = binding(once, 0);
        binding.owner.session_id = owner.into();
        binding.source = Some(crate::bindings::SourceSpec {
            function_id: ON_SESSION_FINISHED_FN.into(),
            namespace: None,
            args: Some(json!({ "session_id": other })),
            filters: None,
        });
        binding
    }

    /// Prevents: two chats told to go on "once the other is done", both
    /// waiting for good, or "every time the other is done", both paid for good.
    #[test]
    fn sessions_do_not_wait_for_each_other() {
        use crate::child_report::Mode;
        use crate::child_report::tests::report_binding;
        let line = [waits("b", "c", true), waits("c", "a", true)];
        assert!(reject_circle(&line, "a", "b").is_err());
        assert!(reject_circle(&line, "d", "b").is_ok());
        let standing = [waits("b", "a", false)];
        assert!(reject_circle(&standing, "a", "b").is_err());
        let third = [waits("b", "c", false), waits("c", "a", false)];
        assert!(reject_circle(&third, "a", "b").is_err());
        // One that fired as often as it may tells nobody anything any more.
        let mut spent = waits("b", "a", true);
        spent.fires = 1;
        assert!(reject_circle(&[spent], "a", "b").is_ok());
        // A sub-agent that waits for the session waiting for it.
        let parent = [report_binding("cr_1", "p", "c", Mode::All)];
        assert!(reject_circle(&parent, "c", "p").is_err());
        // A circle among others does not hang the look.
        let others = [waits("b", "c", true), waits("c", "b", true)];
        assert!(reject_circle(&others, "a", "b").is_ok());
    }

    #[test]
    fn without_its_words_an_end_is_an_id_an_outcome_and_a_time() {
        let end = json!({ "session_id": "s", "turn_id": "t", "title": "Plan", "outcome": "failed",
            "reason": "no money", "result": "a word", "cut": true, "finished_at": 3, "already": false });
        let bare =
            json!({ "session_id": "s", "outcome": "failed", "finished_at": 3, "already": false });
        assert_eq!(without_words(end.clone()), bare);
        let two = json!({ "collected": 3, "events": [end, "s"], "left_out": 1 });
        let told = json!({ "collected": 3, "events": [bare, null], "left_out": 1 });
        assert_eq!(without_words(two), told);
    }

    #[test]
    fn a_long_text_is_cut_and_a_value_comes_whole() {
        let text = "é".repeat(RESULT_CHARS + 1);
        let (cut, was_cut) = cut_text(Some(json!(text)));
        assert!(was_cut);
        assert_eq!(cut.unwrap().as_str().unwrap().chars().count(), RESULT_CHARS);
        let value = json!({ "green": true, "findings": ["x".repeat(RESULT_CHARS)] });
        assert_eq!(cut_text(Some(value.clone())), (Some(value), false));
        assert_eq!(cut_text(None), (None, false));
    }

    #[test]
    fn the_event_reads_as_published() {
        let event: SessionFinishedEvent = serde_json::from_value(json!({
            "event_id": "s_1/t_1",
            "session_id": "s_1",
            "turn_id": "t_1",
            "outcome": "stopped",
            "finished_at": 3,
            "already": true,
        }))
        .unwrap();
        assert_eq!(event.end(), "t_1");
        assert_eq!(json!(event).get("cut"), None);
        assert!(serde_json::from_value::<FinishedArgs>(json!({})).is_err());
    }
}
