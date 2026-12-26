//! Boot sequence: the functions, which answer at once, and three tasks: the
//! keeper of the board, the reader of the widgets there are, and the observer
//! of the engine's workers, which tells both when to look again.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, ObserverHandle, ObserverState, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::task::JoinSet;

use crate::bus::EngineBus;
use crate::functions::{self, Home};

/// Called by the engine when a worker comes, goes or says what it registered.
const ON_WORKERS_CHANGED_FN: &str = "engine::on-workers-changed";
/// What hears it here.
const ON_ENGINE_CHANGE_FN: &str = "home::on-engine-change";

/// Workers come many at a time when an engine starts.
const SETTLE: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(5);

pub struct BootHandle {
    functions: Vec<FunctionRef>,
    /// Stopped with the handle.
    _tasks: JoinSet<()>,
}

impl BootHandle {
    pub fn shutdown(&self) {
        for function in &self.functions {
            function.unregister();
        }
    }
}

/// Registers this worker's functions and starts to look for State.
pub fn start(iii: Arc<IIIClient>) -> BootHandle {
    let home = Home::new(Arc::new(EngineBus::new(iii.clone())));
    let mut functions = functions::register(&iii, &home);
    let changed = Arc::new(Notify::new());
    functions.push(register_engine_change(&iii, &home, &changed));

    let mut tasks = JoinSet::new();
    let keeper = home.keeper.clone();
    tasks.spawn(async move { keeper.tend().await });
    let catalog = home.catalog.clone();
    tasks.spawn(async move {
        loop {
            while let Err(error) = catalog.read().await {
                tracing::debug!(%error, "the widgets are not read yet");
                tokio::time::sleep(RETRY).await;
            }
            changed.notified().await;
            tokio::time::sleep(SETTLE).await;
        }
    });
    tasks.spawn(observe_workers(iii));
    BootHandle {
        functions,
        _tasks: tasks,
    }
}

fn register_engine_change(iii: &IIIClient, home: &Arc<Home>, changed: &Arc<Notify>) -> FunctionRef {
    let (home, changed) = (home.clone(), changed.clone());
    iii.register_function(
        ON_ENGINE_CHANGE_FN,
        RegisterFunction::new(move |_event: Value| {
            home.keeper.look_again();
            changed.notify_one();
            Ok::<_, Error>(json!({ "ok": true }))
        })
        .description(
            "Internal: reads the board and the widgets there are again when a worker of this \
             engine comes, goes or changes.",
        )
        .metadata(json!({ "internal": true })),
    )
}

/// Observes the engine's workers for as long as this one runs. The engine
/// disposes the observer of a worker that was away for long, and leaves it to
/// the worker to observe again.
async fn observe_workers(iii: Arc<IIIClient>) {
    loop {
        let handle = iii.observe(Source::function(ON_WORKERS_CHANGED_FN), ON_ENGINE_CHANGE_FN);
        while !disposed(&handle) {
            tokio::time::sleep(RETRY).await;
        }
    }
}

fn disposed(handle: &ObserverHandle) -> bool {
    handle.state() == ObserverState::Disposed
}

/// Resolves with the error that stopped `iii` for good: the engine refused
/// this worker's registration, as it admits one live worker of a name. The SDK
/// does not connect again after it, so the process should exit.
pub async fn refused(iii: &IIIClient) -> iii_sdk::Error {
    loop {
        if let Some(error) = iii.fatal_error() {
            return error;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
