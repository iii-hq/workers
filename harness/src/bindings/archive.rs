//! Archived conversations pause the observers that notify them.
//!
//! An archived conversation is put away: nothing it observes may start
//! another turn in it. Whether one counts as archived is always asked of
//! session-manager ([`mark`]), never taken from an event.
//!
//! An archive can be undone for [`mark::UNDO_MS`] without a loss: deliveries
//! wait in a queue ([`held`]) and deadlines wait too. Past that an observer is
//! paused: its record stays, marked [`Binding::paused_at`], and the engine's
//! observer goes, so a source nobody else observes can stop. Once the
//! conversation is not archived for good any more, however late, it is back.
//!
//! The binding pass ([`super::expiry::sweep`]) does all of this ([`settle`]),
//! and the record says what it still has to do. So a pass that was cut off, by
//! a failure or a restart, is finished by the next:
//!
//! * `paused_at` with an `observer_id`: the exchange that waited on the
//!   observer may not have ended, or the engine's observer may still be there;
//! * a `gap`: the conversation has not been told that events may be missing.
//!
//! The pass runs at boot, on every worker change, when a conversation is
//! archived or unarchived ([`on_session_meta_updated`]) and at the end of the
//! undo time, and again ([`try_again`]) when it could not finish. A delivery
//! asks by itself ([`stops_delivery`]), because an event can be lost and a call
//! can already be on its way. When nobody can say whether the conversation is
//! archived, because it or a parent cannot be read, deliveries wait in the same
//! queue until that is known.
//!
//! Only what the conversation observes to notify itself is paused
//! ([`notifies_itself`]). An observer that calls a function starts no turn and
//! goes on. A child report stays until its child ends, and its gate then
//! retires it without a turn ([`crate::child_report`]).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::{ObserverHandle, ObserverState};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use held::Held;
pub(super) use held::look_again_in;
use mark::{Mark, marks_of, read_mark};
pub use mark::{is_archived, read_archived, read_final};

use super::expiry::ObserverLost;
use super::{Binding, Gap};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::observer_deliver::{self, DeliverResult};
use crate::locks::SessionLocks;
use crate::observed::{Delivered, delivered_event};
use crate::timer::OneShots;
use crate::turn_loop::ExchangeEnd;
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

/// How long after a failed pass the next one runs, doubled for each that fails
/// too, up to [`RETRY_MAX_MS`]: a chat whose deletion failed fails every one.
const RETRY_MS: i64 = 30_000;
const RETRY_MAX_MS: i64 = 60 * 60 * 1_000;

/// How long a pass waits, once for each session, to end an exchange there. A
/// step that runs holds the session's lock longer; the next pass tries again.
const EXCHANGE_WAIT: Duration = Duration::from_secs(10);

/// The longest list of observers in the conversation's message.
const LIST_MAX: usize = 2_000;

/// What this process knows about archived conversations. Nothing here is the
/// authority: the marks are the sessions', the pauses and gaps the bindings'.
#[derive(Clone, Default)]
pub struct Archive {
    held: Held,
    timer: OneShots,
    /// Retries set since the last clean pass.
    retries: Arc<AtomicU32>,
    /// The conversations that were archived when last asked, by their roots: an
    /// unarchive is a meta update of one that is not any more.
    roots: Arc<Mutex<HashSet<String>>>,
    /// Changes when a conversation is unarchived, when an observer is back,
    /// and when a delivery finds a conversation active whose older events
    /// still wait. It wakes the queues.
    undone: Arc<watch::Sender<()>>,
    /// One [`tell`] at a time for a conversation.
    telling: SessionLocks,
}

impl Archive {
    fn roots(&self) -> MutexGuard<'_, HashSet<String>> {
        self.roots.lock().unwrap_or_else(|p| p.into_inner())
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

/// `session::on-meta-updated` event (only the field we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionMetaUpdated {
    pub session_id: String,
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
        let was_archived = deps.archive.roots().remove(&event.session_id);
        // When it cannot be read, the pass finds out.
        let is_archived = read_archived(deps, &event.session_id).await.unwrap_or(true);
        if was_archived && !is_archived {
            deps.archive.undone.send_replace(());
        }
        if was_archived || is_archived {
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

/// At delivery: `Some` when an archive stops it, or may. While the archive can
/// be undone, or nobody can say whether there is one, or the observer is not
/// back yet, `event` waits in the binding's queue; past the undo time it is
/// dropped. A child report past it goes on to its gate, which retires it.
/// `started_at` is when the observed call started, if the delivery says so.
/// `readable` is false when the caller could not read the conversation.
pub async fn stops_delivery(
    deps: &Deps,
    binding: &Binding,
    event: &Value,
    started_at: Option<i64>,
    readable: bool,
) -> Option<DeliverResult> {
    if !is_concerned(binding) {
        return None;
    }
    let mark = if readable {
        read_mark(deps, &binding.owner.session_id)
            .await
            .unwrap_or(Mark::Unreadable)
    } else {
        Mark::Unreadable
    };
    let paused = binding.paused_at.is_some();
    let waits = match mark {
        Mark::Active => paused,
        Mark::Final => false,
        Mark::Undo(_) | Mark::Unreadable => true,
    };
    if held::hold(deps, binding, event, started_at, waits) {
        if mark == Mark::Active {
            // Its task may still wait after looks that failed.
            deps.archive.undone.send_replace(());
        }
        return Some(match mark {
            Mark::Unreadable => DeliverResult::stopped(
                "unreadable",
                "the owner's conversation or a parent cannot be read; delivered in order once it can",
            ),
            Mark::Undo(_) => DeliverResult::stopped(
                "archived",
                "the owner's conversation was just archived; delivered in order if that is undone",
            ),
            Mark::Active | Mark::Final => {
                DeliverResult::stopped("waits", "older events of this observer are delivered first")
            }
        });
    }
    if mark != Mark::Final || is_report(binding) {
        return None;
    }
    // The archive's own event may be lost, and with it the pass.
    deps.kicks.bindings.notify_one();
    Some(DeliverResult::stopped(
        "archived",
        "the owner's conversation is archived; unarchiving it brings the observer back",
    ))
}

/// Whether events of the binding wait for the end of the undo time or for a
/// read. One that an archive stops and that is not among them is gone.
pub(super) fn holds(deps: &Deps, binding_id: &str) -> bool {
    deps.archive.held.contains(binding_id)
}

/// What a deadline that passed has to do with an archive.
pub enum Overdue {
    /// Nothing.
    Free,
    /// An archive keeps the binding. A pass comes when that is over: at an
    /// unarchive, at the end of the undo time, once the events that came
    /// before the deadline are delivered, and once its gap is told.
    Kept,
    /// Nobody can say: the deadline looks again by itself. It does not leave
    /// that to the pass, whose retry one broken conversation makes rare for all.
    Unknown,
}

pub async fn overdue(deps: &Deps, binding: &Binding) -> Overdue {
    if binding.paused_at.is_some()
        || binding.gap.is_some()
        || deps.archive.held.contains(&binding.id)
    {
        return Overdue::Kept;
    }
    if !is_concerned(binding) {
        return Overdue::Free;
    }
    match read_mark(deps, &binding.owner.session_id).await {
        Err(_) | Ok(Mark::Unreadable) => Overdue::Unknown,
        Ok(Mark::Active) => Overdue::Free,
        Ok(Mark::Final) if is_report(binding) => Overdue::Free,
        Ok(Mark::Undo(_) | Mark::Final) => {
            // The archive's own event may be lost, and with it the pass.
            deps.kicks.bindings.notify_one();
            Overdue::Kept
        }
    }
}

/// In the binding pass: make each binding what its conversation says. It is
/// paused exactly when the archive is final. Whatever is left to do for that
/// is on the record, so this is safe to repeat and to cut off anywhere.
///
/// Returns the bindings of conversations that are not archived, for the rest
/// of the pass. What cannot be read stays as it is. When something failed, the
/// pass runs again.
pub async fn settle(deps: &Deps, bindings: Vec<Binding>) -> Vec<Binding> {
    let owners: BTreeSet<String> = bindings
        .iter()
        .filter(|binding| is_concerned(binding))
        .map(|binding| binding.owner.session_id.clone())
        .collect();
    let owners: Vec<String> = owners.into_iter().collect();
    let marks = marks_of(deps, &owners).await;
    let mut next_pass: Option<i64> = None;
    let mut failed = false;
    let mut busy = HashSet::new();
    let mut free = Vec::new();
    let mut gaps: BTreeMap<(String, bool), Vec<Binding>> = BTreeMap::new();
    for binding in bindings {
        if !is_concerned(&binding) {
            free.push(binding);
            continue;
        }
        let owner = &binding.owner.session_id;
        let mark = marks.get(owner).copied().unwrap_or(Mark::Unreadable);
        if mark == Mark::Unreadable {
            failed = true;
            if binding.paused_at.is_none() {
                free.push(binding);
            }
            continue;
        }
        if mark == Mark::Final && !is_report(&binding) {
            let id = binding.id.clone();
            if let Err(error) = pause(deps, binding, &mut busy).await {
                failed = true;
                tracing::warn!(binding = %id, %error, "an archived conversation's observer is not paused yet");
            }
            continue;
        }
        let binding = if binding.paused_at.is_some() {
            let Some(back) = bring_back(deps, &binding).await else {
                failed = true;
                continue;
            };
            back
        } else {
            binding
        };
        if let Mark::Undo(until) = mark {
            next_pass = Some(next_pass.map_or(until, |at| at.min(until)));
            continue;
        }
        if let Some(gap) = &binding.gap
            && !deps.archive.held.contains(&binding.id)
        {
            let of = (binding.owner.session_id.clone(), gap.lost);
            gaps.entry(of).or_default().push(binding.clone());
        }
        free.push(binding);
    }
    if let Some(at) = next_pass {
        pass_at(deps, UNDO_TIMER, at);
    }
    if failed {
        try_again(deps);
    } else if gaps.is_empty() {
        // With a gap to tell nobody knows yet: a message that is refused each
        // time makes the wait longer, too.
        deps.archive.retries.store(0, Ordering::Relaxed);
        deps.archive.timer.cancel(RETRY_TIMER);
    }
    for ((owner, lost), bindings) in gaps {
        let deps = deps.clone();
        tokio::spawn(async move {
            if let Err(error) = tell(&deps, &owner, lost, &bindings).await {
                tracing::warn!(session_id = %owner, %error, "a conversation could not be told yet that events may be missing");
                try_again(&deps);
            }
        });
    }
    free
}

/// Pause `binding`, or finish that: first the record, so a delivery that is on
/// its way finds it changed at its claim, then the exchange that waited on it,
/// then the engine's observer. The `observer_id` goes last and says that all is
/// done. `busy`: the sessions this pass has waited for in vain.
async fn pause(
    deps: &Deps,
    binding: Binding,
    busy: &mut HashSet<String>,
) -> Result<(), HarnessError> {
    let store = deps.bindings().await;
    let paused = if binding.paused_at.is_some() {
        binding
    } else {
        let paused = store.update(&binding.id, |binding| {
            (notifies_itself(binding) && binding.paused_at.is_none()).then(|| Binding {
                paused_at: Some(AgentMessage::now_ms()),
                observer_id: Some(binding.id.clone()),
                ..binding.clone()
            })
        });
        // Gone meanwhile, or its last delivery is on its way.
        let Some(paused) = paused.await? else {
            return Ok(());
        };
        paused
    };
    deps.expiry_timers.cancel(&paused.id);
    // An observer created since, or for a return that failed, is not on the record.
    if paused.observer_id.is_none() && !deps.observer_handles.contains(&paused.id) {
        return Ok(());
    }
    let owner = &paused.owner.session_id;
    if read_mark(deps, owner).await? != Mark::Final {
        // Unarchived since the pass asked, and perhaps archived anew: the next
        // pass brings it back. Its events are still in their queue.
        deps.kicks.bindings.notify_one();
        return Ok(());
    }
    // Whoever waits for the end of the exchange may never see an unarchive.
    let waited_on = Binding {
        paused_at: None,
        ..paused.clone()
    };
    let waited_on = std::slice::from_ref(&waited_on);
    let ended =
        crate::child_report::try_close_parked(deps, owner, waited_on, ExchangeEnd::Archived);
    let ended = if busy.contains(owner) {
        None
    } else {
        tokio::time::timeout(EXCHANGE_WAIT, ended).await.ok()
    };
    let Some(ended) = ended else {
        busy.insert(owner.clone());
        return Err(HarnessError::Dependency(format!("session {owner} is busy")));
    };
    ended?;
    if !super::dispose_observer(deps, &paused.id).await {
        return Err(HarnessError::Dependency(
            "the engine's observer is still there".to_string(),
        ));
    }
    store
        .update(&paused.id, |binding| {
            (binding.paused_at == paused.paused_at).then(|| Binding {
                observer_id: None,
                ..binding.clone()
            })
        })
        .await?;
    Ok(())
}

/// Take the pause off the record and observe again from it, in one step for
/// `harness::observe` and a deletion, which take the same lock. What the pause
/// kept from the conversation is a gap it has to hear of. `None` when that did
/// not work, or may not have: the record moved, its conversation is being
/// deleted, or the store did not answer. The next pass sorts it out.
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
    let overdue = binding.is_exhausted(AgentMessage::now_ms());
    let resumed = Binding {
        paused_at: None,
        observer_id: (!overdue).then(|| binding.id.clone()),
        gap: binding.paused_at.filter(|_| !overdue).map(|since| Gap {
            since,
            lost: false,
            dropped: 0,
        }),
        ..binding.clone()
    };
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
    if overdue {
        // Its expiry tells the conversation.
    } else if deps.observer_handles.contains(&binding.id) {
        // Still observed, or since a return whose write failed: what came
        // while the record said paused was not told.
        let (deps, resumed) = (deps.clone(), resumed.clone());
        tokio::spawn(async move { super::gc::catch_up(&deps, &resumed).await });
    } else if let Some(handle) = super::observe_binding(deps, &resumed) {
        super::gc::spawn_take_over(deps, &resumed, handle.clone());
        tokio::spawn(watch_over(deps.clone(), resumed.clone(), handle));
    }
    deps.archive.undone.send_replace(());
    written.then_some(resumed)
}

/// An observer that is back: deliver the value it missed, as after a restart,
/// and give up on it when its source refuses it. One whose function no worker
/// has yet stays, as after a restart.
async fn watch_over(deps: Deps, binding: Binding, handle: ObserverHandle) {
    super::gc::catch_up(&deps, &binding).await;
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

/// Remove an observer its source refuses, and tell its conversation. In one
/// that is archived again it waits: undone in time, it is told then, and
/// otherwise the pass pauses it, and the next return asks the source again.
async fn give_up(deps: &Deps, binding_id: &str, reason: &str) -> Result<(), HarnessError> {
    let store = deps.bindings().await;
    let binding = store.get(binding_id).await?;
    let Some(binding) = binding.filter(|binding| binding.paused_at.is_none()) else {
        super::dispose_observer(deps, binding_id).await;
        return Ok(());
    };
    if read_archived(deps, &binding.owner.session_id).await? {
        return Ok(());
    }
    if !store.delete_if_unchanged(&binding).await? {
        return Err(HarnessError::State("its record moved".to_string()));
    }
    super::dispose_observer(deps, binding_id).await;
    super::expiry::report_observer_lost(deps, &binding, ObserverLost::Refused { reason }).await;
    Ok(())
}

/// Tell the conversation once about the gaps of `bindings`, then take them off
/// the records. The pass may have read them long ago, so what is still true is
/// decided here: another call may have told them, the events may have arrived,
/// and the conversation may be archived again. Then its unarchive runs the pass.
///
/// Events that are lost start a turn, because the conversation may wait for
/// one of them, unless it was stopped. What a pause kept from it starts none.
async fn tell(
    deps: &Deps,
    session_id: &str,
    lost: bool,
    bindings: &[Binding],
) -> Result<(), HarnessError> {
    use sha2::{Digest, Sha256};

    let _telling = deps.archive.telling.guard(session_id).await;
    let store = deps.bindings().await;
    let mut owed = Vec::new();
    for binding in bindings {
        // In this order: a queue settles the record before it goes.
        if !deps.archive.held.contains(&binding.id)
            && let Some(current) = store.get(&binding.id).await?
            && current.gap == binding.gap
        {
            owed.push(current);
        }
    }
    if owed.is_empty() || read_archived(deps, session_id).await? {
        return Ok(());
    }
    let mut gaps = Sha256::new();
    for binding in &owed {
        let since = binding.gap.as_ref().map_or(0, |gap| gap.since);
        gaps.update(format!("{}:{since};", binding.id));
    }
    let entry_id = format!("e_gap_{:.32}", format!("{:x}", gaps.finalize()));
    let message = AgentMessage::user_text(gap_text(lost, &owed));
    if lost {
        tracing::warn!(session_id, observers = %listed(&owed), "events of these observers did not reach their conversation");
    }
    if lost
        && super::expiry::stopped_turn(deps, session_id)
            .await
            .is_none()
    {
        let origin = json!({ "notification": true });
        crate::functions::send::inject(deps, session_id, message, Some(&entry_id), Some(&origin))
            .await?;
    } else {
        leave_message(deps, session_id, message, entry_id).await?;
    }
    for told in &owed {
        let mut failures = 0;
        // Until it works, and before the next call: that one would tell it again.
        while let Err(error) = store
            .update(&told.id, |binding| {
                (binding.gap == told.gap).then(|| Binding {
                    gap: None,
                    ..binding.clone()
                })
            })
            .await
        {
            tracing::warn!(binding = %told.id, %error, "could not note that a gap is told; trying again");
            tokio::time::sleep(look_again_in(failures)).await;
            failures += 1;
        }
    }
    // A deadline may have waited for this ([`overdue`]).
    deps.kicks.bindings.notify_one();
    Ok(())
}

/// Leave the conversation a message its next step reads, in a running turn or
/// the next one. It starts none, though a turn about to end takes one more step
/// for it. An agent of another harness does not read iii's transcript, so it
/// gets none.
async fn leave_message(
    deps: &Deps,
    session_id: &str,
    message: AgentMessage,
    entry_id: String,
) -> Result<(), HarnessError> {
    use crate::functions::harnesses::{III, session_harness};

    let (session, timeout_ms) = (deps.session().await, deps.cfg().await.session_timeout_ms);
    let Some(stored) = session.stored(session_id).await? else {
        return Ok(());
    };
    if session_harness(stored.harness.as_deref(), Some(&stored.metadata)) != III {
        return Ok(());
    }
    let origin = json!({ "notification": true });
    // Under the lock, so a turn that runs here does not end before it has the
    // message, which would then start the next one.
    let _guard = deps.locks.guard(session_id).await;
    let running = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms)
        .await?
        .is_some_and(|turn| !turn.status.is_terminal());
    if !running {
        session
            .append(session_id, &message, Some(&entry_id), None, Some(&origin))
            .await?;
        return Ok(());
    }
    let row = crate::state::QueuedMessage {
        id: entry_id.clone(),
        session_id: session_id.to_string(),
        message,
        entry_id,
        origin: Some(origin),
        sender: None,
        channel: Some(crate::functions::send::DeliveryChannel::Notification),
        written_at: None,
        turn_opts: None,
        voice: None,
        queued_at: AgentMessage::now_ms(),
    };
    crate::state::enqueue_message(&deps.iii, &row, timeout_ms).await
}

fn gap_text(lost: bool, bindings: &[Binding]) -> String {
    let observers = listed(bindings);
    if lost {
        format!(
            "[notification] events of these observers came while this conversation was archived \
             or could not be read, and did not reach it: {observers}. If it \
             matters, read the current state."
        )
    } else {
        format!(
            "[notification] this conversation was archived, which paused its observers. It is \
             back, and so are they, under the same ids: {observers}. What happened in between may \
             not have reached this session: if it matters, read the current state."
        )
    }
}

/// What `bindings` observe, with their labels and how many events are missing
/// for sure.
fn listed(bindings: &[Binding]) -> String {
    let list: Vec<String> = bindings
        .iter()
        .map(|binding| {
            let source = binding
                .source
                .as_ref()
                .map_or("an unknown function", |source| source.function_id.as_str());
            let mut notes = Vec::new();
            notes
                .extend(crate::functions::observers_list::binding_label(binding).map(String::from));
            if let Some(gap) = binding.gap.as_ref().filter(|gap| gap.dropped > 0) {
                notes.push(format!("{} events", gap.dropped));
            }
            if notes.is_empty() {
                format!("`{source}`")
            } else {
                format!("`{source}` ({})", notes.join(", "))
            }
        })
        .collect();
    observer_deliver::truncate_chars(&list.join(", "), LIST_MAX)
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
        let gone = std::slice::from_ref(binding);
        crate::child_report::close_parked(deps, session_id, gone, ExchangeEnd::Archived).await;
        return Ok(());
    }
    let origin = json!({ "notification": true, "binding": binding.id });
    crate::functions::send::inject(deps, session_id, message, Some(entry_id), Some(&origin))
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests;
