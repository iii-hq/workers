//! Boot sequence: the scheduler, `cron::on-tick` (whose observers retain the
//! scheduler's jobs, see [`crate::on_tick`]), the functions that read the
//! schedules ([`crate::schedules`]) and the console UI.

use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::runtime::FunctionRef;

use crate::on_tick::{self, OnTickCaller};
use crate::scheduler::Scheduler;
use crate::schedules;

/// A running worker: the scheduler its observers retain jobs in, and
/// `cron::on-tick`.
pub struct BootHandle {
    pub scheduler: Arc<Scheduler>,
    /// `cron::on-tick`; each of its observers retains a job in `scheduler`.
    pub on_tick: FunctionRef,
    /// `cron::schedules::*`.
    schedules: Vec<FunctionRef>,
    iii: Arc<IIIClient>,
}

impl BootHandle {
    /// Unregisters the functions, clears `cron::on-tick`'s hooks and stops
    /// every job.
    /// The engine holds the function's observers until it is registered
    /// again, by a restarted worker.
    pub async fn shutdown(&self) {
        for function in &self.schedules {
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

/// Registers this worker's functions over a fresh scheduler, and its console
/// UI.
pub fn start(iii: Arc<IIIClient>) -> BootHandle {
    let scheduler = Arc::new(Scheduler::new(Arc::new(OnTickCaller::new(iii.clone()))));
    let on_tick = on_tick::register(&iii, scheduler.clone());
    let schedules = schedules::register(&iii, scheduler.clone());

    crate::ui::register(&iii);

    BootHandle {
        scheduler,
        on_tick,
        schedules,
        iii,
    }
}
