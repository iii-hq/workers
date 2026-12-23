//! Boot sequence: the scheduler, the activity provider, `cron::on-tick` (whose
//! observers retain the scheduler's jobs, see [`crate::on_tick`]), the saved
//! schedules ([`crate::keeper`]), the functions that read and change schedules
//! ([`crate::schedules`], [`crate::manage`]), the console UI and the native
//! app.

use std::sync::Arc;

use iii_native_ui::NativeUiHandle;
use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;

use crate::bus::EngineBus;
use crate::keeper::Keeper;
use crate::manage;
use crate::native_ui;
use crate::on_tick::{self, OnTickCaller};
use crate::scheduler::Scheduler;
use crate::schedules::{self, Schedules};

/// A running worker: the scheduler its observers retain jobs in, and
/// `cron::on-tick`.
pub struct BootHandle {
    pub scheduler: Arc<Scheduler>,
    /// `cron::on-tick`; each of its observers retains a job in `scheduler`.
    pub on_tick: FunctionRef,
    keeper: Arc<Keeper>,
    /// `cron::schedules::*`, `cron::runs::list` and the events.
    functions: Vec<FunctionRef>,
    native_ui: NativeUiHandle,
    iii: Arc<IIIClient>,
}

impl BootHandle {
    /// Unregisters the functions, clears `cron::on-tick`'s hooks and stops
    /// every job and the timer of every saved schedule.
    /// The engine holds the function's observers until it is registered
    /// again, by a restarted worker.
    pub async fn shutdown(&self) {
        self.keeper.shutdown();
        self.native_ui.unregister();
        for function in &self.functions {
            function.unregister();
        }
        self.on_tick.unregister();
        on_tick::clear_hooks(&self.iii);
        self.scheduler.shutdown().await;
    }
}

/// Resolves with the error that stopped `iii` for good: the engine refused
/// this worker's registration. The engine admits one live worker per worker
/// name and namespace, so a second instance under the same name gets
/// `WORKER_NAMESPACE_CONFLICT` and never registers `cron::on-tick`. The SDK
/// does not reconnect after this error, so the process should exit.
pub async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(err) = iii.fatal_error() {
            return err;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// Registers this worker's functions over a fresh scheduler, its console UI
/// and its native app, and starts to look for State. Nothing waits for it:
/// `cron::on-tick` is served at once.
pub fn start(iii: Arc<IIIClient>) -> BootHandle {
    let activities = crate::activities::register(&iii);
    let caller = OnTickCaller::new(iii.clone(), activities.clone());
    let scheduler = Arc::new(Scheduler::new(Arc::new(caller)));
    activities.run_through(&scheduler);
    let keeper = Keeper::start(Arc::new(EngineBus::new(iii.clone())));
    // The saved schedules are scheduled tasks too, and their runs say so.
    keeper.tell_to(activities.watch());
    // And the person controls them from there (A20).
    activities.control(keeper.clone());
    let changed = keeper.clone();
    let on_tick = on_tick::register(
        &iii,
        scheduler.clone(),
        activities,
        Arc::new(move |id, added| changed.observer_changed(id, added)),
    );
    let schedules = Arc::new(Schedules::new(
        iii.clone(),
        scheduler.clone(),
        keeper.clone(),
    ));
    let mut functions = schedules::register(&iii, schedules.clone());
    functions.extend(manage::register(&iii, keeper.clone(), schedules));

    crate::ui::register(&iii);
    let native_ui = native_ui::register(&iii);

    BootHandle {
        scheduler,
        on_tick,
        keeper,
        functions,
        native_ui,
        iii,
    }
}
