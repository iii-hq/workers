//! Binding garbage collection and the boot replay.
//!
//! The durable store survives harness restarts; the engine's observers do
//! not — they belong to the harness connection. Startup therefore rewrites
//! records from before 0.26 ([`super::migrate`]), re-creates every surviving
//! binding's observer from its record, and runs the ordinary lifecycle
//! sweeps below:
//!
//! * **Owner gone.** A deleted session leaves bindings that would keep firing
//!   — notifying a session that no longer exists.
//! * **Stale spawn targets.** Records whose target is `harness::spawn` predate
//!   the spawn-target removal: delivery never creates an agent, so they are
//!   retired LOUDLY — the owner gets a notification naming the migration
//!   (observe without a target, spawn directly) — never adapted.
//! * **Provider sources.** A provider carries every session's model calls,
//!   relayed by the router without a session stamp, so a binding observing
//!   one is retired LOUDLY too; `harness::observe` refuses new ones.
//! * **Orphan observers.** An observer aimed at the delivery hop whose
//!   binding record is gone (an in-memory state adapter restarted, a record
//!   deleted while the observer could not be disposed) is disposed.

use std::collections::HashSet;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::deps::Deps;

/// How long a replay waits to learn that its observer id is still held by
/// the previous harness connection.
const REPLAY_READY_WAIT: Duration = Duration::from_secs(5);

/// Whether the owning session is live, provably gone, or unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerState {
    Live,
    Gone,
    Unknown,
}

/// Never GC on doubt: an unreadable session lookup keeps the binding. A
/// wrongly-kept binding fires once too often and is visible; a wrongly-dropped
/// one strands a run silently, and nothing reports it.
pub fn should_gc(state: OwnerState) -> bool {
    state == OwnerState::Gone
}

/// The wait before an unfinished startup sweep runs again; each next wait
/// doubles, up to [`RUN_AGAIN_MAX`].
const RUN_AGAIN_FIRST: std::time::Duration = std::time::Duration::from_secs(1);
const RUN_AGAIN_MAX: std::time::Duration = std::time::Duration::from_secs(60);

/// How many [`Sweep::Blocked`] sweeps run on that clock. After them only a
/// worker change starts the next one (the session-manager coming back is
/// one): a session whose ancestry never reads must not keep the clock going.
const BLOCKED_SWEEPS: u32 = 8;

/// How a startup sweep, or one more try of a catch-up ([`catch_up_again`]),
/// ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sweep {
    Done,
    /// The bindings, or what a catch-up needs, could not be read.
    Unread,
    /// A failed read or write left some bindings as they were.
    Blocked,
}

/// The startup sweep ([`sweep_once`]). One that a failed read left unfinished
/// runs again in the background until it is done: no other pass observes a
/// binding this process never observed, so its owner (a parent waiting for
/// its sub-agent, say) would hear nothing before the binding's deadline.
pub async fn run(deps: &Deps) {
    let first = sweep_once(deps).await;
    if first == Sweep::Done {
        return;
    }
    let deps = deps.clone();
    let changes = crate::engine_events::subscribe_changes();
    tokio::spawn(async move {
        run_again(first, changes, || async {
            let sweep = sweep_once(&deps).await;
            if sweep != Sweep::Unread {
                // The binding pass after the first sweep may have failed as
                // well: it sets the deadlines of what is observed now.
                deps.kicks.bindings.notify_one();
            }
            sweep
        })
        .await;
        tracing::info!("the startup binding sweep finished after a failed read");
    });
}

/// Run `sweep` again after one that ended as `last`, until it is done: on the
/// clock, and once [`BLOCKED_SWEEPS`] were blocked, after a blocked one only
/// on a worker change. An unread one always keeps the clock.
async fn run_again<F, Fut>(
    mut last: Sweep,
    mut changes: tokio::sync::watch::Receiver<u64>,
    sweep: F,
) where
    F: Fn() -> Fut,
    Fut: Future<Output = Sweep>,
{
    let mut wait = RUN_AGAIN_FIRST;
    let mut blocked = 0;
    while last != Sweep::Done {
        if last == Sweep::Blocked && blocked >= BLOCKED_SWEEPS {
            if changes.changed().await.is_err() {
                return;
            }
        } else {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(RUN_AGAIN_MAX);
        }
        // Seen by this sweep: only a later change is worth another one.
        changes.mark_unchanged();
        last = sweep().await;
        if last == Sweep::Blocked {
            blocked += 1;
            if blocked == BLOCKED_SWEEPS {
                tracing::warn!(
                    "the startup binding sweep stays unfinished; the next worker change runs it again"
                );
            }
        }
    }
}

/// Rewrite records from before 0.26, drop bindings whose owner is provably
/// gone, loudly retire records that still target `harness::spawn`, dispose
/// observers whose record disappeared — then re-create every surviving
/// binding's observer from the durable record and deliver one-shot state
/// observers whose key was written while no observer existed for it.
///
/// Boxed here, not at the call: it sends notices, and [`run`] would hold that
/// state in its poll frame more than once, below every delivery of the sweep.
fn sweep_once(deps: &Deps) -> BoxFuture<'_, Sweep> {
    Box::pin(sweep_once_inner(deps))
}

async fn sweep_once_inner(deps: &Deps) -> Sweep {
    let migrated = super::migrate::run(deps).await;
    let store = deps.bindings().await;
    let bindings = match store.list().await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "binding sweep unfinished: store unreadable; trying again");
            return Sweep::Unread;
        }
    };

    let orphans = reconcile_orphan_observers(deps, &bindings).await;

    let mut dropped = 0usize;
    let mut stale_spawn = 0usize;
    let mut provider_source = 0usize;
    let mut private_state_source = 0usize;
    let mut survivors: Vec<crate::bindings::Binding> = Vec::new();
    for binding in bindings {
        let owner_gone = should_gc(owner_state(deps, &binding.owner.session_id).await);
        if owner_gone {
            if binding.observer_id.is_some() {
                super::dispose_observer(deps, &binding.id).await;
            }
            if store.delete(&binding.id).await.is_ok() {
                dropped += 1;
            }
            continue;
        }
        if let Some(why) = Retirement::of(&binding) {
            retire_binding(deps, &binding, why).await;
            match why {
                Retirement::SpawnTarget => stale_spawn += 1,
                Retirement::ProviderSource => provider_source += 1,
                Retirement::PrivateStateSource => private_state_source += 1,
            }
            continue;
        }
        survivors.push(binding);
    }

    let Replay {
        reattached,
        caught_up,
        blocked,
    } = replay_observers(deps, survivors).await;
    if migrated.rewritten > 0
        || migrated.retired > 0
        || dropped > 0
        || stale_spawn > 0
        || provider_source > 0
        || private_state_source > 0
        || orphans > 0
        || reattached > 0
        || caught_up > 0
        || blocked > 0
    {
        tracing::info!(
            rewritten = migrated.rewritten,
            untranslated = migrated.retired,
            owner_gone = dropped,
            stale_spawn = stale_spawn,
            provider_source = provider_source,
            private_state_source = private_state_source,
            orphan_observers = orphans,
            reattached = reattached,
            caught_up = caught_up,
            blocked = blocked,
            "swept observer bindings at startup"
        );
    }
    if blocked > 0 || migrated.unfinished {
        Sweep::Blocked
    } else {
        Sweep::Done
    }
}

/// What one replay did.
#[derive(Default)]
struct Replay {
    reattached: usize,
    caught_up: usize,
    /// Bindings a failed read left without an observer.
    blocked: usize,
}

/// What became of one binding's observer.
enum Recreated {
    /// Observed again, or there is nothing (left) to observe.
    Settled { reattached: bool, caught_up: bool },
    /// A failed read stopped it before it could be observed.
    Blocked,
}

impl Recreated {
    const NOTHING: Self = Self::Settled {
        reattached: false,
        caught_up: false,
    };
}

/// Re-create the observer of every surviving binding.
///
/// Observers are connection-scoped: an engine restart or a harness restart
/// loses them while the durable record stays active — before this replay the
/// owner then waited forever on a watch that no longer existed
/// (console-04e02cb7 postmortem). The store is the authority; the observer is
/// re-derived at every boot. Within one process the SDK's own replay covers a
/// reconnect within the engine's grace period; [`observe_again`] covers a
/// longer absence.
async fn replay_observers(deps: &Deps, bindings: Vec<crate::bindings::Binding>) -> Replay {
    let mut replay = Replay::default();
    for binding in bindings {
        // This process already observes it (created after boot), or an
        // archive paused it ([`super::archive`]).
        if deps.observer_handles.contains(&binding.id) || binding.paused_at.is_some() {
            continue;
        }
        match recreate_observer(deps, binding, true).await {
            Recreated::Settled {
                reattached,
                caught_up,
            } => {
                replay.reattached += usize::from(reattached);
                replay.caught_up += usize::from(caught_up);
            }
            Recreated::Blocked => replay.blocked += 1,
        }
    }
    replay
}

/// The engine disposed `binding_id`'s observer while the harness was away
/// past its grace period, and the SDK's replay does not bring it back:
/// observe it again from its record, as the boot replay does, unless it was
/// retired, disposed or observed again meanwhile. Events of the absence are
/// lost, as across a restart; a one-shot state observer catches up. The dead
/// handle stays in [`Deps::observer_handles`] until an observer replaces it,
/// so every binding sweep ([`super::expiry::sweep`]) retries a pass that
/// could not finish.
pub(crate) async fn observe_again(deps: &Deps, binding_id: &str) {
    if !is_dead(deps, binding_id) {
        return;
    }
    let store = deps.bindings().await;
    let binding = match store.get(binding_id).await {
        Ok(Some(binding)) if binding.paused_at.is_none() => binding,
        Ok(_) => {
            deps.observer_handles.remove(binding_id);
            return;
        }
        Err(error) => {
            tracing::warn!(binding = %binding_id, %error, "binding not observed again: store unreadable");
            return;
        }
    };
    // The owner's deletion may have come while the harness was away.
    if should_gc(owner_state(deps, &binding.owner.session_id).await) {
        super::dispose_observer(deps, binding_id).await;
        let _ = store.delete(binding_id).await;
        return;
    }
    // The dead handle stays, so the next binding sweep tries a blocked one again.
    let Recreated::Settled {
        reattached,
        caught_up,
    } = recreate_observer(deps, binding, false).await
    else {
        return;
    };
    // An unobserve or a retirement that raced the new observer deleted the record
    // after the read above, or an archive paused it, and its dispose missed the
    // new observer.
    // shortcut: one whose dispose ran before the new observer and whose delete
    // lands after this read still leaves it until the next sweep's orphan
    // pass; upgrade by making removals delete before they dispose.
    let live = deps
        .observer_handles
        .get(binding_id)
        .is_some_and(|handle| handle.state() != iii_sdk::ObserverState::Disposed);
    if live
        && let Ok(current) = store.get(binding_id).await
        && current.is_none_or(|binding| binding.paused_at.is_some())
    {
        super::dispose_observer(deps, binding_id).await;
        return;
    }
    tracing::info!(binding = %binding_id, reattached, caught_up, "binding observed again after the harness was away");
}

/// [`observe_again`] in a task of its own when `binding_id`'s observer is
/// dead, so a binding sweep never waits on its RPCs to retire or schedule the rest.
/// While that task runs, a further request makes it pass once more instead
/// ([`super::ObservingAgain`]).
pub(crate) fn spawn_observe_again(deps: &Deps, binding_id: &str) {
    if !is_dead(deps, binding_id) || !deps.observing_again.start(binding_id) {
        return;
    }
    let (deps, binding_id) = (deps.clone(), binding_id.to_string());
    tokio::spawn(async move {
        observe_again(&deps, &binding_id).await;
        while deps.observing_again.pass_again(&binding_id) {
            observe_again(&deps, &binding_id).await;
        }
    });
}

fn is_dead(deps: &Deps, binding_id: &str) -> bool {
    deps.observer_handles
        .get(binding_id)
        .is_some_and(|handle| crate::observers::disposed_while_away(&handle))
}

/// Re-create one surviving binding's observer from its record; whether its
/// observer id was reattached, and whether a missed state notification was
/// delivered, or that a failed read stopped it.
/// At boot an id another observer holds is taken over; after an absence it
/// is not, since that holder is a newer harness process.
async fn recreate_observer(
    deps: &Deps,
    mut binding: crate::bindings::Binding,
    at_boot: bool,
) -> Recreated {
    let store = deps.bindings().await;
    // Deletion owns cleanup. Do not resurrect its observers during
    // concurrent startup recovery, or deliver a stale catch-up notification.
    let _topology = deps.topology.lock().await;
    // Observed meanwhile: by another pass, or by the turn that added it.
    let observed = match at_boot {
        true => deps.observer_handles.contains(&binding.id),
        false => !is_dead(deps, &binding.id),
    };
    if observed {
        return Recreated::NOTHING;
    }
    match observable_record(deps, &binding).await {
        Ok(Some(current)) => binding = current,
        Ok(None) => return Recreated::NOTHING,
        Err(error) => {
            tracing::warn!(binding = %binding.id, %error, "binding observer re-creation blocked by an unreadable deletion guard or record");
            return Recreated::Blocked;
        }
    }
    let Some(handle) = super::observe_binding(deps, &binding) else {
        // A record without a source: nothing to observe.
        return Recreated::NOTHING;
    };
    if at_boot {
        spawn_take_over(deps, &binding, handle);
    }
    let mut reattached = false;
    match store.reattach_observer_id(&binding, &binding.id).await {
        Ok(crate::bindings::AttachOutcome::Attached(current)) => {
            binding = *current;
            reattached = true;
        }
        Ok(crate::bindings::AttachOutcome::Gone) => {
            super::dispose_observer(deps, &binding.id).await;
            return Recreated::NOTHING;
        }
        Err(e) => {
            tracing::warn!(binding = %binding.id, error = %e, "observer id reattach failed");
            // The observer itself is live and delivers by binding id;
            // only the recorded marker is stale. Keep going.
        }
    }
    super::compose::schedule(deps, &binding);
    drop(_topology);
    Recreated::Settled {
        reattached,
        caught_up: catch_up(deps, &binding).await,
    }
}

/// [`catch_up_state_observer`], tried again in the background until it is
/// known; whether a missed notification was delivered now.
pub(super) async fn catch_up(deps: &Deps, binding: &crate::bindings::Binding) -> bool {
    let caught_up = catch_up_state_observer(deps, binding).await;
    if caught_up == CatchUp::Unknown {
        spawn_catch_up_again(deps, &binding.id);
    }
    caught_up == CatchUp::Delivered
}

/// `binding` as it is stored now, when it may still be observed: `None` once
/// its owner is being deleted, or it was removed, fired, ran out or was paused
/// by an archive since it was read. An observer without a record would stay
/// until the next orphan pass. Read under [`Deps::topology`], so no deletion
/// starts meanwhile.
async fn observable_record(
    deps: &Deps,
    binding: &crate::bindings::Binding,
) -> Result<Option<crate::bindings::Binding>, crate::error::HarnessError> {
    let owner = &binding.owner.session_id;
    if crate::functions::delete_session_tree::guard_owner(deps, owner)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    let current = deps.bindings().await.get(&binding.id).await?;
    // Expiry (bindings::expiry) owns the retirement of a spent one and its
    // owner notice.
    let now = crate::subscriptions::fired::now_ms();
    Ok(current.filter(|b| !b.is_exhausted(now) && b.paused_at.is_none()))
}

/// Why the engine refuses an observer whose id another one holds.
const OBSERVER_ID_CONFLICT: &str = "OBSERVER_ID_CONFLICT";

/// Take `binding`'s observer id over ([`take_over`]) when the engine refuses
/// `handle` for it, in the background so the replay never waits on it. Tried
/// [`BLOCKED_SWEEPS`] times on the startup sweep's clock and then given up:
/// much later, the holder may be a newer harness process. A harness that
/// restarted within the engine's suspension grace needs none of this: its
/// previous connection's suspended observer is replaced by the new observe,
/// since both connections declare the worker name `harness` in the same
/// namespace.
pub(super) fn spawn_take_over(
    deps: &Deps,
    binding: &crate::bindings::Binding,
    mut handle: iii_sdk::ObserverHandle,
) {
    let (deps, binding) = (deps.clone(), binding.clone());
    tokio::spawn(async move {
        let mut wait = RUN_AGAIN_FIRST;
        for _ in 0..BLOCKED_SWEEPS {
            // Without the topology lock: every send waits for it.
            let Ok(Err(_)) = tokio::time::timeout(REPLAY_READY_WAIT, handle.ready()).await else {
                return;
            };
            handle = match take_over(&deps, &binding).await {
                Some(next) => next,
                None => return,
            };
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(RUN_AGAIN_MAX);
        }
        // The last one had its answer during the last wait.
        let kept = deps.observer_handles.get(&binding.id);
        if kept.is_some_and(|handle| refused_for_its_id(&handle)) {
            tracing::warn!(binding = %binding.id, "observer id not taken over from the observer that holds it");
        }
    });
}

/// Whether the engine refused `handle`'s observer because another one holds
/// its id.
fn refused_for_its_id(handle: &iii_sdk::ObserverHandle) -> bool {
    handle.state() == iii_sdk::ObserverState::Error
        && handle
            .reason()
            .is_some_and(|reason| reason.code == OBSERVER_ID_CONFLICT)
}

/// When the observer kept for `binding` was refused because another one holds
/// its id (`OBSERVER_ID_CONFLICT`), dispose that one through the engine and
/// observe the stored binding again. Returns the handle whose answer decides
/// whether to try again; `None` when there is nothing (left) to take over.
///
/// All of it under [`Deps::topology`]: a spawn that runs again replaces its
/// report's observer under that lock, and the new one has the same id. Held
/// for two [`REPLAY_READY_WAIT`]s at most, however long the engine takes, and
/// queued for by one takeover at a time ([`Deps::takeovers`]): a send never
/// waits behind more than one.
async fn take_over(
    deps: &Deps,
    binding: &crate::bindings::Binding,
) -> Option<iii_sdk::ObserverHandle> {
    // Dropped after the topology lock, so the next one queues behind the sends.
    let _takeover = deps.takeovers.lock().await;
    let _topology = deps.topology.lock().await;
    let kept = deps.observer_handles.get(&binding.id)?;
    if kept.state() == iii_sdk::ObserverState::Pending {
        // A newer one the engine has not answered yet: it may be refused too.
        return Some(kept);
    }
    if !refused_for_its_id(&kept) {
        return None;
    }
    let read = tokio::time::timeout(REPLAY_READY_WAIT, observable_record(deps, binding)).await;
    let current = match read {
        Ok(Ok(current)) => current?,
        Ok(Err(_)) | Err(_) => return Some(kept),
    };
    // Observed again whatever the answer: while the id is still held, that is
    // refused as well, and tried again.
    let _ = tokio::time::timeout(
        REPLAY_READY_WAIT,
        super::dispose_engine_observer(deps, &binding.id),
    )
    .await;
    // Fired or removed during the wait: its handle went with it.
    if !deps.observer_handles.contains(&binding.id) {
        return None;
    }
    // Frees the id in the SDK; a refused observer sends nothing.
    let _ = kept.dispose().await;
    let handle = super::observe_binding(deps, &current)?;
    tracing::info!(binding = %binding.id, "observing again after disposing the observer that held the id");
    Some(handle)
}

/// A one-shot state observer that has never fired watches exactly one key; that
/// key may have been written while no observer existed for it. When this
/// binding qualifies for the replay catch-up read, name the watched
/// `(scope, key)`.
fn state_observer_catchup(binding: &crate::bindings::Binding) -> Option<(String, String)> {
    if binding.fires != 0 || !binding.lifecycle.once {
        return None;
    }
    match binding.state_watch() {
        (Some(scope), Some(key)) => Some((scope.to_string(), key.to_string())),
        _ => None,
    }
}

/// What one catch-up of a state observer found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatchUp {
    Delivered,
    /// Nothing was missed, or this binding does not take it (any more).
    Nothing,
    /// Not known or not claimed yet, so worth another try: a read or the
    /// claim failed, or the session to notify cannot be reached.
    Unknown,
}

/// Deliver the notification a lost observer missed: the watched key already holds a
/// value, so the value read NOW stands in for the missed event (the
/// `state::on-changed` event shape). Biased deliberately toward firing — a
/// spurious notification costs one extra turn once, a lost one strands the owner
/// forever — and the delivery claim keeps it exactly-once against a racing
/// live fire. A dispatch that fails after the claim is not tried again, as for
/// a live fire.
async fn catch_up_state_observer(deps: &Deps, binding: &crate::bindings::Binding) -> CatchUp {
    let Some((scope, key)) = state_observer_catchup(binding) else {
        return CatchUp::Nothing;
    };
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let value = match crate::state::state_get(&deps.iii, &scope, &key, timeout_ms).await {
        Ok(v) if v.is_null() => return CatchUp::Nothing,
        Ok(v) => v,
        Err(error) => {
            tracing::warn!(binding = %binding.id, %error, "state observer catch-up could not read its key; trying again");
            return CatchUp::Unknown;
        }
    };
    let event = json!({
        "type": "state",
        "event_type": "state:updated",
        "scope": scope,
        "key": key,
        "old_value": null,
        "new_value": value,
        "replayed": true,
    });
    // Asked before the claim: a dispatch that finds no worker spends it.
    if let Err(error) = notified_session_route(deps, binding).await {
        tracing::warn!(binding = %binding.id, %error, "state observer catch-up cannot reach its session; trying again");
        return CatchUp::Unknown;
    }
    match crate::functions::observer_deliver::replay(deps, event, &binding.id).await {
        Ok(result) => {
            tracing::info!(
                binding = %binding.id,
                scope = %scope,
                key = %key,
                result = ?result,
                "replayed missed state notification"
            );
            match result.gate.as_deref() {
                None => CatchUp::Delivered,
                // The record could not be read or claimed.
                Some("store") => CatchUp::Unknown,
                // Dropped before a pass has paused the binding. Unarchived
                // before that, nothing else would catch it up.
                Some("archived") if !super::archive::holds(deps, &binding.id) => CatchUp::Unknown,
                Some(_) => CatchUp::Nothing,
            }
        }
        Err(e) => {
            tracing::warn!(binding = %binding.id, error = %e, "state observer catch-up failed; trying again");
            CatchUp::Unknown
        }
    }
}

/// An error while the session `binding` notifies cannot be reached: another
/// harness runs it, and that one's worker has not registered yet, say. While
/// a turn of that harness is still recorded as running, the notification is
/// queued behind it, worker or not.
async fn notified_session_route(
    deps: &Deps,
    binding: &crate::bindings::Binding,
) -> Result<(), crate::error::HarnessError> {
    if binding.target.function_id != crate::functions::SEND_ID {
        return Ok(());
    }
    let session_id = super::expiry::notified_session(binding);
    let route = crate::functions::harnesses::resolve_route(deps, None, Some(session_id)).await;
    let Err(error) = route else {
        return Ok(());
    };
    if error.rejected_code().as_deref() == Some("harness_unavailable")
        && crate::functions::ext_turn::get_record(deps, session_id)
            .await?
            .is_some_and(|turn| turn.status == crate::types::turn::TurnStatus::Running)
    {
        return Ok(());
    }
    Err(error)
}

/// Catch `binding_id` up again in the background, on the startup sweep's
/// clock ([`run_again`]), until it is known whether its observer missed a
/// notification. Its observer stays as it is.
fn spawn_catch_up_again(deps: &Deps, binding_id: &str) {
    let (deps, binding_id) = (deps.clone(), binding_id.to_string());
    let changes = crate::engine_events::subscribe_changes();
    tokio::spawn(async move {
        run_again(Sweep::Unread, changes, || {
            catch_up_again(&deps, &binding_id)
        })
        .await;
    });
}

/// One more try, from the stored record: done as well once the binding fired,
/// was removed or ran out. A dead observer is left to [`observe_again`], and a
/// paused one to the unarchive: both catch up themselves.
async fn catch_up_again(deps: &Deps, binding_id: &str) -> Sweep {
    if is_dead(deps, binding_id) {
        return Sweep::Done;
    }
    let binding = match deps.bindings().await.get(binding_id).await {
        Ok(Some(binding)) => binding,
        Ok(None) => return Sweep::Done,
        Err(_) => return Sweep::Unread,
    };
    if binding.is_exhausted(crate::subscriptions::fired::now_ms()) || binding.paused_at.is_some() {
        return Sweep::Done;
    }
    match catch_up_state_observer(deps, &binding).await {
        CatchUp::Unknown => Sweep::Unread,
        CatchUp::Delivered | CatchUp::Nothing => Sweep::Done,
    }
}

/// Why a stored binding may no longer run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retirement {
    /// It targets `harness::spawn`, from before the spawn-target removal.
    SpawnTarget,
    /// It observes a provider, which carries every session's model calls
    /// ([`super::is_unobservable_source`]).
    ProviderSource,
    /// It observes a worker's private state, from before that was refused for
    /// every worker ([`crate::functions::observe::is_private_state`]).
    PrivateStateSource,
}

impl Retirement {
    pub fn of(binding: &crate::bindings::Binding) -> Option<Self> {
        if binding.target.function_id == crate::functions::SPAWN_ID {
            return Some(Self::SpawnTarget);
        }
        let source = &binding.source.as_ref()?.function_id;
        if crate::functions::observe::is_private_state(source) {
            return Some(Self::PrivateStateSource);
        }
        super::is_unobservable_source(source).then_some(Self::ProviderSource)
    }

    /// The owner-facing reason, after "was RETIRED: ".
    fn notice(self) -> &'static str {
        match self {
            Self::SpawnTarget => {
                "`harness::spawn` is not a binding target — delivery never creates an agent. \
                 Observe the same function without a `target`, so it notifies this session, \
                 and spawn workers directly from the turn that notification starts."
            }
            Self::ProviderSource => {
                "a provider is not observable — the router relays every session's model call \
                 to it, so it would deliver other sessions' transcripts."
            }
            Self::PrivateStateSource => {
                "a worker's private state is not available to agents, including as an observed \
                 function. Observe one of that worker's public functions instead."
            }
        }
    }

    /// The fired record's detail.
    fn detail(self) -> &'static str {
        match self {
            Self::SpawnTarget => "harness::spawn is not a binding target; the binding was retired",
            Self::ProviderSource => "a provider is not observable; the binding was retired",
            Self::PrivateStateSource => {
                "a worker's private state is not observable; the binding was retired"
            }
        }
    }
}

/// Tear down a stored binding that may no longer run. Loud on the owner side:
/// a silent dispose would leave the owner believing in an active reaction it no
/// longer has. Called from the startup sweep (mass-retire) and from delivery
/// resolve (the race backstop for a fire already in flight).
pub async fn retire_binding(deps: &Deps, binding: &crate::bindings::Binding, why: Retirement) {
    if binding.observer_id.is_some() {
        super::dispose_observer(deps, &binding.id).await;
    }
    if let Err(e) = deps.bindings().await.delete(&binding.id).await {
        tracing::warn!(binding = %binding.id, error = %e, "retired binding delete failed");
    }
    let watch = binding
        .source_text()
        .map(|source| format!(" (was observing {source})"))
        .unwrap_or_default();
    let notice = format!(
        "[notification] binding {}{watch} was RETIRED: {}",
        binding.id,
        why.notice()
    );
    let message = crate::types::message::AgentMessage::user_text(notice);
    if let Err(e) = super::archive::inject_notice(
        deps,
        binding,
        message,
        &format!("e_stalespawn_{}", binding.id),
    )
    .await
    {
        tracing::warn!(binding = %binding.id, error = %e, "retired binding notice failed");
    }
    crate::subscriptions::fired::emit(
        &deps.session().await,
        &binding.owner.session_id,
        &format!("e_obsstale_{}", binding.id),
        crate::subscriptions::fired::retirement_record(
            binding,
            crate::subscriptions::fired::FireOutcome::Invalidated,
            crate::subscriptions::fired::RetirementReason::Invalidated,
            Some(why.detail()),
            crate::subscriptions::fired::now_ms(),
        ),
    )
    .await;
}

/// The state adapter may lose records the engine's observers outlive (an
/// in-memory adapter restarting while the harness stays connected). Startup
/// and every binding pass (each engine worker connect/disconnect/announce —
/// the state worker coming back among them) dispose observers aimed at the
/// delivery hop whose binding record is gone, so recurring sources do not
/// call a permanent no-op forever. The observer id IS the binding id, which
/// is what makes this possible: the engine's listing never returns metadata.
pub async fn reconcile_orphan_observers(
    deps: &Deps,
    bindings: &[crate::bindings::Binding],
) -> usize {
    let stored: HashSet<String> = bindings.iter().map(|binding| binding.id.clone()).collect();
    let Some(ids) = delivery_observer_ids(deps).await else {
        return 0;
    };
    let store = deps.bindings().await;
    let mut retired = 0usize;
    for id in ids {
        if !is_orphan(&id, &stored) {
            continue;
        }
        // The listing is a snapshot. A registration may insert its record
        // after that snapshot and then create its observer before this loop
        // reaches it; a fresh read prevents us from disposing that valid
        // newcomer.
        match store.get(&id).await {
            Ok(Some(_)) | Err(_) => continue,
            Ok(None) => {}
        }
        if super::dispose_observer(deps, &id).await {
            retired += 1;
            tracing::info!(observer = %id, "disposed a delivery observer with no binding record");
        }
    }
    retired
}

fn is_orphan(observer_id: &str, stored: &HashSet<String>) -> bool {
    !stored.contains(observer_id)
}

/// Every session's bindings, dropped when the session is deleted.
pub async fn sweep_owner(deps: &Deps, session_id: &str) -> usize {
    let store = deps.bindings().await;
    let Ok(bindings) = store.list_for_owner(session_id).await else {
        return 0;
    };
    let mut dropped = 0usize;
    for binding in bindings {
        if binding.observer_id.is_some() {
            super::dispose_observer(deps, &binding.id).await;
        }
        if store.delete(&binding.id).await.is_ok() {
            dropped += 1;
        }
    }
    dropped
}

async fn owner_state(deps: &Deps, session_id: &str) -> OwnerState {
    let resp = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: "session::get".to_string(),
            payload: json!({ "session_id": session_id }),
            action: None,
            timeout_ms: Some(deps.cfg().await.session_timeout_ms),
        })
        .await;
    match resp {
        Ok(v) if v.get("meta").is_some() => OwnerState::Live,
        Ok(_) => OwnerState::Gone,
        Err(_) => OwnerState::Unknown,
    }
}

/// The engine builtin listing observers.
const OBSERVERS_LIST_ID: &str = "engine::observers::list";

/// Ids of the observers aimed at the delivery hop that a harness created.
/// `None` when the listing failed: reconciliation then leaves them alone.
async fn delivery_observer_ids(deps: &Deps) -> Option<Vec<String>> {
    let resp = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: OBSERVERS_LIST_ID.to_string(),
            payload: json!({ "worker": "harness" }),
            action: None,
            timeout_ms: Some(deps.cfg().await.dispatch_timeout_ms),
        })
        .await
        .ok()?;
    Some(delivery_targets(&resp))
}

/// The ids of a listing's observers whose target is the delivery hop.
fn delivery_targets(listing: &Value) -> Vec<String> {
    listing
        .get("observers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|observer| {
            observer
                .get("target")
                .and_then(|target| target.get("function_id"))
                .and_then(Value::as_str)
                == Some(crate::functions::observer_deliver::DELIVER_ID)
        })
        .filter_map(|observer| {
            observer
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_provably_gone_owner_is_swept() {
        assert!(should_gc(OwnerState::Gone));
        assert!(!should_gc(OwnerState::Live));
        // The one that matters: a lookup that failed must NOT drop a binding.
        assert!(!should_gc(OwnerState::Unknown));
    }

    /// Prevents: a listing that cannot be read after eight blocked sweeps,
    /// and then waits for a worker change that may never come.
    #[tokio::test(start_paused = true)]
    async fn only_a_blocked_sweep_leaves_the_clock() {
        const HOUR: Duration = Duration::from_secs(3_600);
        let mut ends = vec![Sweep::Blocked; BLOCKED_SWEEPS as usize];
        ends.extend([Sweep::Unread, Sweep::Unread, Sweep::Done]);
        let ends = std::sync::Mutex::new(ends.into_iter());
        let (change, changes) = tokio::sync::watch::channel(0u64);
        let sweeping = tokio::spawn(run_again(Sweep::Blocked, changes, move || {
            let end = ends
                .lock()
                .unwrap()
                .next()
                .expect("no sweep after the last");
            async move { end }
        }));

        tokio::time::sleep(HOUR).await;
        assert!(
            !sweeping.is_finished(),
            "eight blocked sweeps wait for a worker change"
        );
        change.send(1).unwrap();
        tokio::time::timeout(HOUR, sweeping)
            .await
            .expect("an unread sweep runs again without a worker change")
            .unwrap();
    }

    #[test]
    fn only_delivery_observers_without_a_record_are_orphans() {
        let stored = HashSet::from(["sub_live".to_string()]);
        assert!(!is_orphan("sub_live", &stored));
        assert!(is_orphan("sub_missing", &stored));
    }

    #[test]
    fn the_orphan_scan_reads_only_observers_of_the_delivery_hop() {
        let listing = json!({ "observers": [
            { "id": "sub_a", "target": { "function_id": crate::functions::observer_deliver::DELIVER_ID, "namespace": "default" } },
            { "id": "own", "target": { "function_id": "harness::on-engine-change", "namespace": "default" } },
            { "id": "sub_b", "target": { "function_id": crate::functions::observer_deliver::DELIVER_ID, "namespace": "default" } },
        ]});
        assert_eq!(delivery_targets(&listing), vec!["sub_a", "sub_b"]);
        assert!(delivery_targets(&json!({})).is_empty());
    }

    fn notify_binding(filters: Option<Value>) -> crate::bindings::Binding {
        crate::bindings::Binding {
            id: "sub_r".into(),
            observer_id: Some("sub_r".into()),
            source: Some(crate::bindings::SourceSpec {
                function_id: crate::bindings::STATE_ON_CHANGED_FN.into(),
                namespace: None,
                args: None,
                filters,
            }),
            owner: crate::bindings::OwnerScope {
                session_id: "s1".into(),
                root_session_id: None,
            },
            target: crate::bindings::BindingTarget::new(crate::functions::SEND_ID),
            conditions: Vec::new(),
            lifecycle: crate::bindings::Lifecycle {
                once: true,
                max_fires: None,
                expires_at: None,
            },
            capability: None,
            dedup_key: None,
            fires: 0,
            claimed_at: None,
            paused_at: None,
            gap: None,
            created_at: 0,
        }
    }

    fn scope_key(scope: &str, key: Option<&str>) -> Option<Value> {
        let mut filters = json!({ "input.scope": { "$eq": scope } });
        if let Some(key) = key {
            filters["input.key"] = json!({ "$eq": key });
        }
        Some(filters)
    }

    #[test]
    fn spawn_targets_and_unobservable_sources_are_retired_and_nothing_else() {
        use super::Retirement;
        assert_eq!(Retirement::of(&notify_binding(None)), None);

        let mut spawn = notify_binding(None);
        spawn.target = crate::bindings::BindingTarget::new(crate::functions::SPAWN_ID);
        assert_eq!(Retirement::of(&spawn), Some(Retirement::SpawnTarget));

        for (id, why) in [
            ("provider::openai::stream", Some(Retirement::ProviderSource)),
            (
                "provider::anthropic::embed",
                Some(Retirement::ProviderSource),
            ),
            ("cron::state::get", Some(Retirement::PrivateStateSource)),
            ("cron::state::list", Some(Retirement::PrivateStateSource)),
            (
                "cron::state::compare-and-set",
                Some(Retirement::PrivateStateSource),
            ),
            ("router::chat", None),
            ("state::get", None),
            ("cron::on-tick", None),
            // No agent calls these two, but its bindings observe them.
            (crate::timer::ON_TIMER_FN, None),
            (crate::child_report::SOURCE_ID, None),
        ] {
            let mut observing = notify_binding(None);
            observing.source.as_mut().unwrap().function_id = id.into();
            assert_eq!(Retirement::of(&observing), why, "{id}");
        }
    }

    /// The replay catch-up reads exactly the console-04e02cb7 shape: a
    /// one-shot `state::on-changed` observer on a scope/key, never fired.
    #[test]
    fn catchup_names_the_watched_key_for_unfired_one_shot_state_observers() {
        let b = notify_binding(scope_key("calc-delivery", Some("plan")));
        assert_eq!(
            state_observer_catchup(&b),
            Some(("calc-delivery".to_string(), "plan".to_string()))
        );
    }

    #[test]
    fn catchup_skips_fired_standing_keyless_and_non_state_bindings() {
        let fired = crate::bindings::Binding {
            fires: 1,
            ..notify_binding(scope_key("s", Some("k")))
        };
        assert_eq!(state_observer_catchup(&fired), None);

        let standing = crate::bindings::Binding {
            lifecycle: crate::bindings::Lifecycle {
                once: false,
                max_fires: None,
                expires_at: None,
            },
            ..notify_binding(scope_key("s", Some("k")))
        };
        assert_eq!(state_observer_catchup(&standing), None);

        let keyless = notify_binding(scope_key("s", None));
        assert_eq!(state_observer_catchup(&keyless), None);

        let mut cron = notify_binding(None);
        cron.source = Some(crate::bindings::SourceSpec {
            function_id: "cron::on-tick".into(),
            namespace: None,
            args: Some(json!({ "expression": "0 * * * * *" })),
            filters: None,
        });
        assert_eq!(state_observer_catchup(&cron), None);
    }
}
