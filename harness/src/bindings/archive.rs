//! Archived conversations pause the observers that notify them.
//!
//! An archived conversation is put away: nothing it observes may start
//! another turn in it. `session::archive` only marks the root's metadata, and
//! sub-agents and side chats count as archived through it
//! (session-manager/src/archive.rs), so the answer is always read from the
//! sessions ([`mark`]), never from an event.
//!
//! An archive can be undone for [`mark::UNDO_MS`] without a loss: deliveries
//! wait in a queue ([`held`]) and deadlines wait too. Past that the binding
//! pass ([`super::expiry::sweep`]) pauses the observers: it disposes them, so
//! a source nobody else observes can stop, and keeps their records, marked
//! [`Binding::paused_at`]. The same pass brings them back once the
//! conversation is not archived any more, however late.
//!
//! The pass runs at boot, on every worker change, when a conversation is
//! archived or unarchived ([`on_session_meta_updated`]) and at the end of the
//! undo time, and again ([`try_again`]) when it could not read or write what
//! it needed. A delivery asks by itself ([`stops_delivery`]), because an event
//! can be lost and a call can already be on its way. When nobody can say
//! whether the conversation is archived, because it or a parent cannot be read,
//! deliveries wait in the same queue until that is known.
//!
//! Only what the conversation observes to notify itself is paused
//! ([`notifies_itself`]). An observer that calls a function starts no turn and
//! goes on. A child report stays until its child ends, and its gate then
//! retires it without a turn ([`crate::child_report`]).

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::{ObserverHandle, ObserverState};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use held::Held;
pub(super) use held::look_again_in;
use mark::{Mark, Marks, archived_at, mark_of};
pub use mark::{is_archived, read_archived, read_final};

use super::Binding;
use super::expiry::ObserverLost;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observer_deliver::{self, DeliverResult};
use crate::observed::{Delivered, delivered_event};
use crate::timer::OneShots;
use crate::types::message::AgentMessage;

mod held;
mod mark;

/// Internal target of the observer of `session::on-meta-updated`.
pub const ON_SESSION_META_UPDATED_ID: &str = "harness::on-session-meta-updated";
pub const ON_SESSION_META_UPDATED_DESC: &str = "Internal: pause the observers that notify an archived conversation, and bring them back when \
     it is unarchived. Not called directly.";

/// The timers in [`Archive::timer`] that run the binding pass: at the end of
/// an undo time, and after a pass that failed.
const UNDO_TIMER: &str = "undo";
const RETRY_TIMER: &str = "retry";

/// Compare-and-set rounds against concurrent fires; the next delivery or pass
/// pauses what is left.
const PAUSE_ROUNDS: usize = 8;

/// How long after a failed pass the next one runs, doubled for each that fails
/// too, up to [`RETRY_MAX_MS`]: a chat whose deletion failed fails every one.
const RETRY_MS: i64 = 30_000;
const RETRY_MAX_MS: i64 = 60 * 60 * 1_000;

/// The longest list of observers in the conversation's message.
const LIST_MAX: usize = 2_000;

/// What this process knows about archived conversations. Nothing here is the
/// authority: the marks are the sessions', the pauses the bindings'.
#[derive(Clone, Default)]
pub struct Archive {
    held: Held,
    timer: OneShots,
    /// Retries set since the last clean pass.
    retries: Arc<AtomicU32>,
    /// The sessions seen with an `archived_at`: a meta update without one
    /// matters only for these.
    marked: Arc<Mutex<HashSet<String>>>,
    /// Changes with every unarchive, and when a delivery finds a conversation
    /// active whose older events still wait. It wakes the queues.
    undone: Arc<watch::Sender<()>>,
}

impl Archive {
    fn marked(&self) -> MutexGuard<'_, HashSet<String>> {
        self.marked.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many events wait for `binding_id` ([`held`]). Public for the
    /// end-to-end test only.
    pub fn waiting(&self, binding_id: &str) -> usize {
        self.held.waiting(binding_id)
    }
}

/// Run the binding pass at `at`; a later call for the same `timer` replaces it.
fn pass_at(deps: &Deps, timer: &str, at: i64) {
    let kick = deps.kicks.bindings.clone();
    deps.archive
        .timer
        .arm(timer, at, async move { kick.notify_one() });
}

/// A pass could not do all its work, and no event may come that runs the next:
/// run one after a while. A retry that is set already stays as it is, so many
/// failures in a moment make the wait no longer.
pub fn try_again(deps: &Deps) {
    if is_retry_set(deps) {
        return;
    }
    let retries = deps.archive.retries.fetch_add(1, Ordering::Relaxed);
    let at = AgentMessage::now_ms() + retry_wait(retries);
    pass_at(deps, RETRY_TIMER, at);
}

/// Whether a pass failed and the next one waits for [`try_again`]'s timer.
pub fn is_retry_set(deps: &Deps) -> bool {
    deps.archive.timer.is_armed(RETRY_TIMER)
}

/// The wait after `retries` that failed.
fn retry_wait(retries: u32) -> i64 {
    (RETRY_MS << retries.min(7)).min(RETRY_MAX_MS)
}

/// `session::on-meta-updated` event (only the fields we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionMetaUpdated {
    pub session_id: String,
    #[serde(default)]
    pub session_metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SessionMetaUpdatedAck {
    pub ok: bool,
}

/// A conversation's metadata changed. Archived or unarchived: run the binding
/// pass. Anything else ends here.
pub async fn on_session_meta_updated(
    deps: &Deps,
    delivered: Delivered<SessionMetaUpdated>,
) -> Result<SessionMetaUpdatedAck, HarnessError> {
    if let Some(event) = delivered_event(delivered) {
        let archived = event
            .session_metadata
            .is_some_and(|metadata| archived_at(&metadata).is_some());
        let undone = {
            let mut marked = deps.archive.marked();
            if archived {
                marked.insert(event.session_id);
                false
            } else {
                marked.remove(&event.session_id)
            }
        };
        if undone {
            deps.archive.undone.send_replace(());
        }
        if archived || undone {
            deps.kicks.bindings.notify_one();
        }
    }
    Ok(SessionMetaUpdatedAck { ok: true })
}

fn is_report(binding: &Binding) -> bool {
    crate::child_report::mode(binding).is_some()
}

/// Whether `binding` is an observer its owner created to notify itself, with
/// a delivery left. Not a call of a function, not a child report, and not a
/// spent one: its last delivery is on its way and retires it.
fn notifies_itself(binding: &Binding) -> bool {
    binding.target.function_id == crate::functions::SEND_ID
        && super::expiry::notified_session(binding) == binding.owner.session_id
        && !is_report(binding)
        && !binding.is_spent()
}

/// Whether an archive concerns `binding` at all.
fn is_concerned(binding: &Binding) -> bool {
    notifies_itself(binding) || (is_report(binding) && !binding.is_spent())
}

/// Whether `mark` puts a concerned `binding` on hold: a report for the undo
/// time, any other for as long as the conversation is archived.
fn is_on_hold(binding: &Binding, mark: Mark) -> bool {
    if is_report(binding) {
        mark.undo_until().is_some()
    } else {
        mark.is_archived()
    }
}

/// At delivery: `Some` when an archive stops it, or may. While the archive can
/// be undone, or nobody can say whether there is one, `event` waits in the
/// binding's queue; past the undo time it is dropped. A child report past it
/// goes on to its gate, which retires it. `started_at` is when the observed
/// call started, if the delivery says so. `readable` is false when the caller
/// could not read the conversation.
pub async fn stops_delivery(
    deps: &Deps,
    binding: &Binding,
    event: &Value,
    started_at: Option<i64>,
    readable: bool,
) -> Option<DeliverResult> {
    const PAUSED: &str =
        "the owner's conversation is archived; unarchiving it brings the observer back";
    if !is_concerned(binding) {
        return None;
    }
    if binding.paused_at.is_some() {
        return Some(DeliverResult::stopped("archived", PAUSED));
    }
    let mark = if readable {
        mark_of(deps, &binding.owner.session_id).await
    } else {
        Mark::Unreadable
    };
    let waits = mark == Mark::Unreadable || mark.undo_until().is_some();
    if held::hold(deps, binding, event, started_at, waits) {
        if mark == Mark::Active {
            // Its task may still wait after looks that failed.
            deps.archive.undone.send_replace(());
        }
        return Some(match mark {
            Mark::Active => {
                DeliverResult::stopped("waits", "older events of this observer are delivered first")
            }
            Mark::Unreadable => DeliverResult::stopped(
                "unreadable",
                "the owner's conversation or a parent cannot be read; delivered in order once it can",
            ),
            Mark::ArchivedAt(_) => DeliverResult::stopped(
                "archived",
                "the owner's conversation was just archived; delivered in order if that is undone",
            ),
        });
    }
    if !is_on_hold(binding, mark) {
        return None;
    }
    deps.kicks.bindings.notify_one();
    Some(DeliverResult::stopped("archived", PAUSED))
}

/// What a deadline that passed has to do with an archive.
pub enum Overdue {
    /// Nothing.
    Free,
    /// An archive keeps the binding. A pass comes when that is over: at an
    /// unarchive, at the end of the undo time, and once the events that came
    /// before the deadline are delivered.
    Kept,
    /// Nobody can say: the deadline looks again by itself. It does not leave
    /// that to the pass, whose retry one broken conversation makes rare for all.
    Unknown,
}

pub async fn overdue(deps: &Deps, binding: &Binding) -> Overdue {
    if binding.paused_at.is_some() || deps.archive.held.contains(&binding.id) {
        return Overdue::Kept;
    }
    if !is_concerned(binding) {
        return Overdue::Free;
    }
    match mark_of(deps, &binding.owner.session_id).await {
        Mark::Unreadable => Overdue::Unknown,
        mark if is_on_hold(binding, mark) => {
            // The archive's own event may be lost, and with it the pass's timer.
            deps.kicks.bindings.notify_one();
            Overdue::Kept
        }
        _ => Overdue::Free,
    }
}

/// In the binding pass: pause what notifies an archived conversation, bring
/// back what was paused in one that is not archived any more, and return the
/// bindings no archive holds. While an archive can be undone its bindings are
/// left alone, and the pass runs again when the first of these times is over.
/// What cannot be read stays as it is, and the pass tries again.
pub async fn settle(deps: &Deps, bindings: Vec<Binding>) -> Vec<Binding> {
    let mut marks = Marks::default();
    let mut next_pass: Option<i64> = None;
    let mut failed = false;
    let mut free = Vec::new();
    let mut to_pause: BTreeMap<String, Vec<Binding>> = BTreeMap::new();
    let mut back: BTreeMap<String, Vec<Binding>> = BTreeMap::new();
    for binding in bindings {
        if !is_concerned(&binding) {
            free.push(binding);
            continue;
        }
        let owner = binding.owner.session_id.clone();
        let mark = marks.of(deps, &owner).await;
        failed |= mark == Mark::Unreadable;
        if is_on_hold(&binding, mark) {
            match mark.undo_until() {
                Some(until) => next_pass = Some(next_pass.map_or(until, |at| at.min(until))),
                None if binding.paused_at.is_none() => {
                    to_pause.entry(owner).or_default().push(binding);
                }
                None => {}
            }
        } else if binding.paused_at.is_none() {
            free.push(binding);
        } else {
            let resumed = match mark {
                Mark::Active => bring_back(deps, &binding).await,
                _ => None,
            };
            let Some(resumed) = resumed else {
                failed = true;
                continue;
            };
            // One past its deadline is retired by the rest of the pass.
            if resumed.observer_id.is_some() {
                back.entry(owner).or_default().push(binding);
            }
            free.push(resumed);
        }
    }
    if let Some(at) = next_pass {
        pass_at(deps, UNDO_TIMER, at);
    }
    for (owner, bindings) in to_pause {
        failed |= pause_all(deps, owner, bindings).await.is_err();
    }
    if failed {
        try_again(deps);
    } else {
        deps.archive.retries.store(0, Ordering::Relaxed);
        deps.archive.timer.cancel(RETRY_TIMER);
    }
    for (owner, bindings) in back {
        let deps = deps.clone();
        tokio::spawn(async move {
            if let Err(error) = tell(&deps, &owner, &bindings).await {
                tracing::warn!(session_id = %owner, %error, "an unarchived conversation could not be told about its observers");
            }
        });
    }
    free
}

/// Pause `bindings` of the archived `session_id` and end the exchange that
/// waited on them, as cancelled: whoever waits for its end may never see an
/// unarchive. In a task of its own, because a running step holds the
/// session's lock. An error when one of them could not be paused.
async fn pause_all(
    deps: &Deps,
    session_id: String,
    bindings: Vec<Binding>,
) -> Result<(), HarnessError> {
    let mut paused = Vec::new();
    let mut outcome = Ok(());
    for binding in bindings {
        let id = binding.id.clone();
        match pause(deps, binding).await {
            Ok(binding) => paused.extend(binding),
            Err(error) => {
                tracing::warn!(binding = %id, %error, "an archived conversation's observer could not be paused");
                outcome = Err(error);
            }
        }
    }
    if paused.is_empty() {
        return outcome;
    }
    // Unarchived between the pass's read and the pause: its event may be over.
    if mark_of(deps, &session_id).await == Mark::Active {
        deps.kicks.bindings.notify_one();
        return outcome;
    }
    tracing::info!(
        session_id,
        paused = paused.len(),
        "conversation archived: its observers are paused"
    );
    let deps = deps.clone();
    tokio::spawn(async move {
        crate::child_report::close_parked(&deps, &session_id, &paused).await;
    });
    outcome
}

/// Mark the record, then dispose the observer. The mark stops a delivery that
/// is on its way: its claim finds a changed record. A fire that took the last
/// delivery first keeps it. Returns the binding as it was before.
async fn pause(deps: &Deps, mut binding: Binding) -> Result<Option<Binding>, HarnessError> {
    let store = deps.bindings().await;
    for _ in 0..PAUSE_ROUNDS {
        let mut paused = binding.clone();
        paused.observer_id = None;
        paused.paused_at = Some(AgentMessage::now_ms());
        if store.replace_if_unchanged(&binding, &paused).await? {
            deps.expiry_timers.cancel(&binding.id);
            if binding.observer_id.is_some() {
                super::dispose_observer(deps, &binding.id).await;
            }
            return Ok(Some(binding));
        }
        let current = store.get(&binding.id).await?;
        let Some(current) =
            current.filter(|current| notifies_itself(current) && current.paused_at.is_none())
        else {
            return Ok(None);
        };
        binding = current;
    }
    Ok(None)
}

/// Take the pause off the record and observe again from it, in one step for
/// `harness::observe` and a deletion, which take the same lock. `None` when
/// that did not work, or may not have: the record moved, its conversation is
/// being deleted, or the store did not answer. The next pass sorts it out.
async fn bring_back(deps: &Deps, binding: &Binding) -> Option<Binding> {
    let _topology = deps.topology.lock().await;
    let owner = &binding.owner.session_id;
    match crate::functions::delete_session_tree::guard_owner(deps, owner).await {
        Ok(None) => {}
        Ok(Some(_)) => return None,
        Err(error) => {
            tracing::warn!(binding = %binding.id, %error, "observer not brought back: deletion guard unreadable");
            return None;
        }
    }
    let mut resumed = binding.clone();
    resumed.paused_at = None;
    resumed.observer_id =
        (!binding.is_exhausted(AgentMessage::now_ms())).then(|| binding.id.clone());
    let store = deps.bindings().await;
    let written = match store.replace_if_unchanged(binding, &resumed).await {
        Ok(true) => true,
        Ok(false) => return None,
        Err(error) => {
            tracing::warn!(binding = %binding.id, %error, "an unarchived conversation's observer may not be back");
            false
        }
    };
    // Also when only the answer got lost: the record may say it is back.
    if resumed.observer_id.is_some()
        && !deps.observer_handles.contains(&binding.id)
        && let Some(handle) = super::observe_binding(deps, &resumed)
    {
        super::gc::take_over_held_observer_id(deps, &resumed, handle.clone());
        tokio::spawn(watch_over(deps.clone(), resumed.clone(), handle));
    }
    written.then_some(resumed)
}

/// An observer that is back: deliver the value it missed, as after a restart,
/// and give up on it when its source refuses it. One whose function no worker
/// has yet stays, as after a restart.
async fn watch_over(deps: Deps, binding: Binding, handle: ObserverHandle) {
    super::gc::catch_up_state_observer(&deps, &binding).await;
    if handle.ready().await.is_ok() {
        return;
    }
    while let Some(reason) = refusal(&deps, &binding.id) {
        if let Err(error) = give_up(&deps, &binding.id, &reason).await {
            tracing::warn!(binding = %binding.id, %error, "a refused observer could not be removed; trying again");
        }
        tokio::time::sleep(Duration::from_millis(RETRY_MS as u64)).await;
    }
}

/// Why the source refuses the binding's current observer, if it does. Not an
/// id conflict: that observer is taken over.
fn refusal(deps: &Deps, binding_id: &str) -> Option<String> {
    let handle = deps.observer_handles.get(binding_id)?;
    if handle.state() != ObserverState::Error {
        return None;
    }
    match handle.reason() {
        Some(reason) if reason.code == "OBSERVER_ID_CONFLICT" => None,
        Some(reason) => Some(format!("{}: {}", reason.code, reason.message)),
        None => Some("its source refused it".to_string()),
    }
}

/// Remove an observer its source refuses, and tell its conversation. Archived
/// again: pause it now instead, though the archive may still be undone. The
/// return then asks the source again, and tells if it must. An error, when
/// nobody can say which, changes nothing.
async fn give_up(deps: &Deps, binding_id: &str, reason: &str) -> Result<(), HarnessError> {
    let store = deps.bindings().await;
    let binding = store.get(binding_id).await?;
    let Some(binding) = binding.filter(|binding| binding.paused_at.is_none()) else {
        super::dispose_observer(deps, binding_id).await;
        return Ok(());
    };
    let owner = binding.owner.session_id.clone();
    if read_archived(deps, &owner).await? {
        pause_all(deps, owner, vec![binding]).await?;
        deps.kicks.bindings.notify_one();
        return Ok(());
    }
    if !store.delete_if_unchanged(&binding).await? {
        return Err(HarnessError::State("its record moved".to_string()));
    }
    super::dispose_observer(deps, binding_id).await;
    super::expiry::report_observer_lost(deps, &binding, ObserverLost::Refused { reason }).await;
    Ok(())
}

/// Leave the conversation a message its next turn reads. It starts none; a
/// turn that runs gets it like any other notification. An agent of another
/// harness does not read iii's transcript.
async fn tell(deps: &Deps, session_id: &str, back: &[Binding]) -> Result<(), HarnessError> {
    use crate::functions::harnesses::{III, session_harness};

    let (session, timeout_ms) = (deps.session().await, deps.cfg().await.session_timeout_ms);
    let (Some(first), Some(stored)) = (back.first(), session.stored(session_id).await?) else {
        return Ok(());
    };
    if session_harness(stored.harness.as_deref(), Some(&stored.metadata)) != III {
        return Ok(());
    }
    let message = AgentMessage::user_text(back_text(back));
    // Not the same for a second archive.
    let entry_id = format!(
        "e_unarchived_{}_{}",
        first.id,
        first.paused_at.unwrap_or_default()
    );
    let origin = json!({ "notification": true });
    let (entry_id, origin) = (Some(entry_id.as_str()), Some(&origin));
    // Under the lock, so a turn that runs here does not end before it has the
    // message, which would then start the next one.
    let _guard = deps.locks.guard(session_id).await;
    let running = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms)
        .await?
        .is_some_and(|turn| !turn.status.is_terminal());
    if running {
        crate::functions::send::inject_locked(deps, session_id, message, entry_id, origin).await?;
    } else {
        session
            .append(session_id, &message, entry_id, None, origin)
            .await?;
    }
    Ok(())
}

fn back_text(back: &[Binding]) -> String {
    let list: Vec<String> = back.iter().map(named).collect();
    format!(
        "[notification] this conversation was archived, which paused its observers. It is back, \
         and so are they, under the same ids: {}. What happened in between may not have reached this \
         session: if it matters, read the current state.",
        observer_deliver::truncate_chars(&list.join(", "), LIST_MAX)
    )
}

/// What `binding` observes, with its label.
fn named(binding: &Binding) -> String {
    let source = binding
        .source
        .as_ref()
        .map_or("an unknown function", |source| source.function_id.as_str());
    match crate::functions::observers_list::binding_label(binding) {
        Some(label) => format!("`{source}` ({label})"),
        None => format!("`{source}`"),
    }
}

/// Tell the owner that `dropped` events of `binding` did not fit into its queue
/// ([`held`]), after those that did.
async fn tell_dropped(deps: &Deps, binding: &Binding, dropped: usize) {
    let text = format!(
        "[notification] observer {} (id {}): {dropped} more events came while this conversation \
         was archived or could not be read, and were dropped. If they matter, read the current \
         state.",
        named(binding),
        binding.id
    );
    let entry_id = format!("e_dropped_{}_{}", binding.id, AgentMessage::now_ms());
    let message = AgentMessage::user_text(text);
    if let Err(error) = inject_notice(deps, binding, message, &entry_id).await {
        tracing::warn!(binding = %binding.id, dropped, %error, "dropped events could not be told");
    }
}

/// [`crate::functions::send::inject`] for a notice about `binding` to its
/// owner. An archived conversation does not get it, because it would start a
/// turn; when the binding is gone, what waited on it ends instead.
pub async fn inject_notice(
    deps: &Deps,
    binding: &Binding,
    message: AgentMessage,
    entry_id: &str,
) -> Result<(), HarnessError> {
    let session_id = binding.owner.session_id.as_str();
    if is_archived(deps, session_id).await {
        tracing::info!(
            session_id,
            entry_id,
            "observer notice not sent: the conversation is archived"
        );
        crate::child_report::close_parked(deps, session_id, std::slice::from_ref(binding)).await;
        return Ok(());
    }
    let origin = json!({ "notification": true, "binding": binding.id });
    crate::functions::send::inject(deps, session_id, message, Some(entry_id), Some(&origin))
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests;
