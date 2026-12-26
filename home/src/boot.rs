//! Boot sequence: the functions, which answer at once, and three tasks: the
//! keeper of the board, the reader of the widgets there are, and the observer
//! of the engine's functions, which tells both when to look again.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, ObserverHandle, ObserverState, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;
use tokio::task::JoinSet;

use crate::bus::EngineBus;
use crate::functions::{self, Home};

/// Called by the engine when a worker brings functions or takes them with it.
/// (`engine::on-workers-changed` is called for each `iii call` too.)
const ON_FUNCTIONS_CHANGED_FN: &str = "engine::on-functions-changed";
/// What hears it here.
const ON_ENGINE_CHANGE_FN: &str = "home::on-engine-change";

/// Workers come many at a time when an engine starts.
const SETTLE: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(5);

/// What the engine did, without the list of functions it told: the readers ask
/// for it when they are ready.
#[derive(Debug, Deserialize, JsonSchema)]
struct EngineChange {
    /// The function of the engine that was called.
    #[serde(rename = "function_id")]
    _function_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Heard {
    ok: bool,
}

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
    tasks.spawn(observe_functions(iii));
    BootHandle {
        functions,
        _tasks: tasks,
    }
}

/// Not a private function, as the events are: the engine takes none for the
/// target of an observer. Whoever else calls it makes this worker read twice.
fn register_engine_change(iii: &IIIClient, home: &Arc<Home>, changed: &Arc<Notify>) -> FunctionRef {
    let (home, changed) = (home.clone(), changed.clone());
    iii.register_function(
        ON_ENGINE_CHANGE_FN,
        RegisterFunction::new(move |_change: EngineChange| {
            home.keeper.look_again();
            changed.notify_one();
            Ok::<_, Error>(Heard { ok: true })
        })
        .description(
            "Internal: reads the board and the widgets there are again when the functions of this \
             engine change.",
        )
        .metadata(json!({ "internal": true })),
    )
}

/// Observes the engine's functions for as long as this worker runs. The engine
/// disposes the observer of a worker that was away for long, and leaves it to
/// the worker to observe again. Without it the widgets of a worker that comes
/// are found only when somebody names one, so a refusal is not the end either.
async fn observe_functions(iii: Arc<IIIClient>) {
    loop {
        let source = Source::function(ON_FUNCTIONS_CHANGED_FN).capture([]);
        let handle = iii.observe(source, ON_ENGINE_CHANGE_FN);
        while !ended(&handle) {
            tokio::time::sleep(RETRY).await;
        }
        if let (ObserverState::Error, Some(reason)) = (handle.state(), handle.reason()) {
            tracing::warn!(code = %reason.code, "this engine's changes are not told: {}", reason.message);
        }
    }
}

fn ended(handle: &ObserverHandle) -> bool {
    matches!(
        handle.state(),
        ObserverState::Disposed | ObserverState::Error
    )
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
