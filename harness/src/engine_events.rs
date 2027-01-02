//! The engine's worker change feed, driving the harness's recovery passes.
//!
//! Drift used to be found on timers: a 30 s binding sweep, a 120 s
//! orphaned-turn scan, 5-minute function/skill catalog reloads. Each of them
//! was really waiting for the same few things — a worker (the state store,
//! the queue, an event source's host, another harness instance) connecting,
//! going away, or announcing its registrations — and the engine publishes
//! exactly those as calls of `engine::on-workers-changed`. This module
//! observes that function once and turns each event into coalesced kicks:
//!
//! | `event`                                      | kicks                                   |
//! |----------------------------------------------|-----------------------------------------|
//! | `worker_connected`, `worker_disconnected`    | binding pass, orphaned-turn pass        |
//! | `worker_metadata_updated` (registrations in) | the same, plus a catalog refresh        |
//!
//! The engine emits `worker_metadata_updated` only after the announcing
//! worker's buffered function registrations were applied, so it is the
//! moment a restarted worker's functions (and their schemas) are readable —
//! including this harness's own reconnect, since the SDK replays this
//! observer before announcing.
//!
//! A kick is a [`Notify`] permit: a burst of events while a pass runs
//! collapses into one follow-up pass, and no pass ever runs on a clock. The
//! same events bump a process-wide generation ([`subscribe_changes`]) that an
//! in-flight dispatch re-samples the engine epoch on, to notice an engine
//! restart without probing every second.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};

use crate::observed::{Delivered, delivered_event};
use serde_json::json;
use tokio::sync::Notify;

use crate::deps::Deps;

/// Internal handler observing the engine's worker changes.
pub const ENGINE_CHANGE_FN_ID: &str = "harness::on-engine-change";
/// Called by the engine when a worker connects, disconnects, or announces
/// its metadata (`engine::workers::register`).
pub const ON_WORKERS_CHANGED_FN: &str = "engine::on-workers-changed";

/// Signals for the passes the change feed drives. Each is consumed by one
/// long-lived driver task; see [`crate::bindings::expiry::run`],
/// [`crate::inflight::run`], and [`run_catalog`].
#[derive(Clone, Default)]
pub struct RecoveryKicks {
    /// Binding reconciliation: orphan delivery observers, Compose observer
    /// recovery, and setting every stored binding's deadline timer again.
    pub bindings: Arc<Notify>,
    /// Orphaned-turn re-drive.
    pub turns: Arc<Notify>,
    /// Function-registry (with schemas) and skill catalog refresh.
    pub catalog: Arc<Notify>,
    /// The liveness check of turns other harnesses run; a started foreign
    /// turn rings it too.
    pub ext_turns: Arc<Notify>,
    /// The Needs-you index's reconcile with approval-gate's held calls; see
    /// [`crate::needs_you::approvals`].
    pub needs_you: Arc<Notify>,
    /// The comparison of background jobs with the shells that run them; see
    /// [`crate::background`].
    pub background: Arc<Notify>,
    /// What goes on by itself after a restart; see
    /// [`crate::held_queue::after_restart`].
    pub held: Arc<Notify>,
    /// The private forms that wait for a person; see
    /// [`crate::private_form`].
    pub private_forms: Arc<Notify>,
}

/// Process-wide engine change generation, bumped on every
/// `engine::on-workers-changed` event. Waiters that hold no [`Deps`] — an
/// in-flight dispatch watching for an engine restart — re-check once per
/// change instead of on a timer.
static ENGINE_CHANGES: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new(0));

/// Observe engine changes from now on. Subscribe BEFORE reading the state
/// being waited on, so a change between the read and the wait is not lost.
pub fn subscribe_changes() -> tokio::sync::watch::Receiver<u64> {
    ENGINE_CHANGES.subscribe()
}

fn note_engine_change() {
    ENGINE_CHANGES.send_modify(|generation| *generation = generation.wrapping_add(1));
}

/// What one `engine::on-workers-changed` event reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineChange {
    WorkerConnected,
    WorkerDisconnected,
    /// `worker_metadata_updated`: the worker's registrations are applied.
    WorkerAnnounced,
    /// A tag this build does not know; treated like a connect/disconnect so a
    /// newer engine never silently stops driving recovery.
    Other,
}

impl EngineChange {
    pub fn parse(event: Option<&str>) -> Self {
        match event {
            Some("worker_connected") => Self::WorkerConnected,
            Some("worker_disconnected") => Self::WorkerDisconnected,
            Some("worker_metadata_updated") => Self::WorkerAnnounced,
            _ => Self::Other,
        }
    }
}

/// Every worker change can strand something the passes recover: a binding
/// whose record or provider moved, a turn whose step lived on the departed
/// worker (or never reached a queue that just came back). Only an announce
/// carries new registrations, so only it refreshes the catalogs. A
/// disconnect can take a foreign turn's worker with it, so every change runs
/// the liveness check too.
pub fn kick(kicks: &RecoveryKicks, change: EngineChange) {
    kicks.bindings.notify_one();
    kicks.turns.notify_one();
    kicks.ext_turns.notify_one();
    kicks.needs_you.notify_one();
    kicks.background.notify_one();
    kicks.private_forms.notify_one();
    if change == EngineChange::WorkerAnnounced {
        kicks.catalog.notify_one();
    }
}

/// `harness::on-engine-change` payload: the `engine::on-workers-changed`
/// event, delivered as the output. Only the event tag is read; the
/// `worker_id` is logged for tracing the cause of a pass.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct EngineChangeEvent {
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub worker_id: Option<String>,
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub struct EngineChangeAck {
    pub ok: bool,
}

/// Register [`ENGINE_CHANGE_FN_ID`], observe `engine::on-workers-changed`
/// with it, and start the catalog refresher. The observer stays `pending`
/// until the engine hosts the source; every pass still runs once at boot.
pub fn register(deps: &Arc<Deps>) {
    let kicks = deps.kicks.clone();
    deps.iii.register_function(
        ENGINE_CHANGE_FN_ID,
        RegisterFunction::new_async(move |delivered: Delivered<EngineChangeEvent>| {
            let kicks = kicks.clone();
            async move {
                let event = delivered_event(delivered).unwrap_or_default();
                let change = EngineChange::parse(event.event.as_deref());
                tracing::debug!(
                    event = ?event.event,
                    worker_id = ?event.worker_id,
                    "engine worker change; kicking recovery passes"
                );
                kick(&kicks, change);
                note_engine_change();
                Ok::<_, Error>(EngineChangeAck { ok: true })
            }
        })
        .description(
            "Internal: re-run the harness's recovery passes (binding reconciliation, \
             orphaned-turn re-drive, catalog refresh) when engine workers connect, \
             disconnect, or announce their registrations.",
        )
        .metadata(json!({ "internal": true })),
    );
    let iii = deps.iii.clone();
    let _observer = crate::observers::keep(move || {
        iii.observe(
            Source::function(ON_WORKERS_CHANGED_FN).capture([Capture::Output]),
            ENGINE_CHANGE_FN_ID,
        )
    });
    tracing::info!(
        source = ON_WORKERS_CHANGED_FN,
        function_id = ENGINE_CHANGE_FN_ID,
        "observing engine worker changes"
    );
    tokio::spawn(run_catalog(deps.clone()));
}

/// Refresh the function registry (re-reading every schema, which a worker
/// restart may have changed without changing the id set) and the skill
/// catalog once per announce, and again when not all of the registry was read.
pub async fn run_catalog(deps: Arc<Deps>) {
    loop {
        deps.kicks.catalog.notified().await;
        let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
        let read = crate::discovery::refresh(&deps.iii, &deps.functions, timeout_ms).await;
        if read.listed {
            tracing::debug!(
                count = read.count,
                "function-registry cache refreshed on worker announce"
            );
        }
        // A shell back from a restart is only known to answer from here on.
        deps.kicks.background.notify_one();
        crate::skills::refresh(&deps.iii, &deps.skills, timeout_ms).await;
        // Only now does the registry know what the worker brought.
        deps.limit_waits.look_again();
        deps.kicks.held.notify_one();
        // A contract that changed under an unchanged id is read only here.
        if !read.whole {
            tokio::time::sleep(crate::discovery::READ_AGAIN_AFTER).await;
            deps.kicks.catalog.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The target is called with the `Observed` envelope: the worker
    /// change is its `output`, so an announce still refreshes the catalogs.
    #[test]
    fn the_worker_change_is_read_from_the_envelope() {
        let envelope = crate::observed::envelope(
            ON_WORKERS_CHANGED_FN,
            serde_json::json!({ "event": "worker_metadata_updated", "worker_id": "w-1" }),
        );
        let delivered: Delivered<EngineChangeEvent> =
            serde_json::from_value(envelope).expect("the envelope parses");
        let event = delivered_event(delivered).unwrap_or_default();
        assert_eq!(
            EngineChange::parse(event.event.as_deref()),
            EngineChange::WorkerAnnounced
        );
        assert_eq!(event.worker_id.as_deref(), Some("w-1"));
    }

    #[test]
    fn event_tags_parse_and_unknown_ones_still_drive_recovery() {
        assert_eq!(
            EngineChange::parse(Some("worker_connected")),
            EngineChange::WorkerConnected
        );
        assert_eq!(
            EngineChange::parse(Some("worker_disconnected")),
            EngineChange::WorkerDisconnected
        );
        assert_eq!(
            EngineChange::parse(Some("worker_metadata_updated")),
            EngineChange::WorkerAnnounced
        );
        assert_eq!(EngineChange::parse(Some("future")), EngineChange::Other);
        assert_eq!(EngineChange::parse(None), EngineChange::Other);
    }

    async fn kicked(notify: &Notify) -> bool {
        tokio::time::timeout(std::time::Duration::from_millis(1), notify.notified())
            .await
            .is_ok()
    }

    #[tokio::test]
    async fn every_change_kicks_the_passes_and_only_an_announce_the_catalog() {
        for change in [
            EngineChange::WorkerConnected,
            EngineChange::WorkerDisconnected,
            EngineChange::Other,
        ] {
            let kicks = RecoveryKicks::default();
            kick(&kicks, change);
            assert!(kicked(&kicks.bindings).await, "{change:?}");
            assert!(kicked(&kicks.turns).await, "{change:?}");
            assert!(kicked(&kicks.ext_turns).await, "{change:?}");
            assert!(!kicked(&kicks.catalog).await, "{change:?}");
        }
        let kicks = RecoveryKicks::default();
        kick(&kicks, EngineChange::WorkerAnnounced);
        assert!(kicked(&kicks.bindings).await);
        assert!(kicked(&kicks.turns).await);
        assert!(kicked(&kicks.ext_turns).await);
        assert!(kicked(&kicks.catalog).await);
    }

    #[tokio::test]
    async fn a_burst_of_changes_coalesces_into_one_pending_pass() {
        let kicks = RecoveryKicks::default();
        for _ in 0..5 {
            kick(&kicks, EngineChange::WorkerConnected);
        }
        assert!(
            kicked(&kicks.turns).await,
            "the burst leaves one pass pending"
        );
        assert!(!kicked(&kicks.turns).await, "...and only one");
    }
}
