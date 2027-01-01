//! Boot sequence: the scheduler, `cron::on-tick` (whose observers retain the
//! scheduler's jobs, see [`crate::on_tick`]), the saved schedules
//! ([`crate::keeper`]), the functions that read and change schedules
//! ([`crate::schedules`], [`crate::manage`]), the console UI and the native
//! app.

use std::sync::Arc;

use crate::webhook::{self, RECEIVE};
use iii_native_ui::NativeUiHandle;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, ObserverHandle, ObserverOptions, RegisterFunction, Source};
use serde_json::json;

use crate::bus::{Bus, EngineBus};
use crate::keeper::{Keeper, Patience};
use crate::manage;
use crate::native_ui;
use crate::on_tick::{self, OnTickCaller};
use crate::scheduler::Scheduler;
use crate::schedules::{self, Schedules};
use crate::targets::SavedTargets;

/// A running worker: the scheduler its observers retain jobs in, and
/// `cron::on-tick`.
pub struct BootHandle {
    pub scheduler: Arc<Scheduler>,
    /// `cron::on-tick`; each of its observers retains a job in `scheduler`.
    pub on_tick: FunctionRef,
    keeper: Arc<Keeper>,
    /// `cron::schedules::*`, `cron::runs::list` and the events.
    functions: Vec<FunctionRef>,
    observers: Vec<ObserverHandle>,
    native_ui: NativeUiHandle,
    webhook: ObserverHandle,
    iii: Arc<IIIClient>,
}

impl BootHandle {
    /// Unregisters the functions, clears `cron::on-tick`'s hooks and stops
    /// every job and the timer of every saved schedule.
    /// The engine holds the function's observers until it is registered
    /// again, by a restarted worker.
    pub async fn shutdown(&self) {
        self.keeper.shutdown();
        let _ =
            tokio::time::timeout(std::time::Duration::from_secs(2), self.webhook.dispose()).await;
        self.native_ui.unregister();
        for observer in &self.observers {
            let _ = observer.dispose().await;
        }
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
    start_with(iii, SavedTargets::default())
}

/// The same, with what saved schedules may start.
pub fn start_with(iii: Arc<IIIClient>, targets: SavedTargets) -> BootHandle {
    let scheduler = Arc::new(Scheduler::new(Arc::new(OnTickCaller::new(iii.clone()))));
    let bus = Arc::new(EngineBus::new(iii.clone()));
    let (chat_changed, observers) = bus.chat_changes().register(&iii);
    let keeper = Keeper::start(bus, Patience::default(), targets);
    let changed = keeper.clone();
    let on_tick = on_tick::register(
        &iii,
        scheduler.clone(),
        Arc::new(move |id, added| changed.observer_changed(id, added)),
    );
    let schedules = Arc::new(Schedules::new(
        iii.clone(),
        scheduler.clone(),
        keeper.clone(),
    ));
    let mut functions = schedules::register(&iii, schedules.clone());
    functions.push(chat_changed);
    functions.extend(manage::register(&iii, keeper.clone(), schedules));

    let (receiver, webhook) = register_webhook(&iii, keeper.clone());
    functions.push(receiver);
    crate::ui::register(&iii);
    let native_ui = native_ui::register(&iii);

    BootHandle {
        scheduler,
        on_tick,
        keeper,
        functions,
        observers,
        native_ui,
        webhook,
        iii,
    }
}

pub(crate) fn register_webhook(
    iii: &IIIClient,
    keeper: Arc<Keeper>,
) -> (FunctionRef, ObserverHandle) {
    let id = uuid::Uuid::new_v4().to_string();
    let options = ObserverOptions::default().id(id.clone());
    let receiver = RegisterFunction::new_async(move |request: webhook::Request| {
        let keeper = keeper.clone();
        let ours = iii_sdk::current_invocation()
            .and_then(|c| c.activation)
            .is_some_and(|a| a.observer_id == id);
        async move {
            if !ours {
                request.request_body.cancel().await;
                return Ok::<_, iii_sdk::Error>(webhook::response(false));
            }
            Ok(keeper.receive(request).await)
        }
    })
    .observable(false)
    .description(webhook::DESCRIPTION)
    .metadata(crate::titles::metadata(RECEIVE));
    let function = iii.register_function(RECEIVE, receiver);
    let route = Source::function("http::on-request")
        .args(json!({"method":"POST","path":webhook::ROUTE,"public_webhook":true}));
    (function, iii.observe_with(route, RECEIVE, options))
}
