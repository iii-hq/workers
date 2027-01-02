//! Boot sequence: six tasks. One takes over from an older `home`, which
//! registers the functions; the others are the keeper of the board, the one of
//! the side bar, the reader of the widgets there are, the observer of the
//! engine's functions, which tells these four when to look again, and the
//! observer of deleted chats.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Capture, IIIClient, ObserverHandle, ObserverState, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use crate::dashboard::bus::EngineBus;
use crate::dashboard::functions::Home;
use crate::dashboard::takeover::{Ids, Takeover};
use crate::{open, sidebar};

/// Called by the engine when a worker brings functions or takes them with it.
/// (`engine::on-workers-changed` is called for each `iii call` too.)
const ON_FUNCTIONS_CHANGED_FN: &str = "engine::on-functions-changed";
/// What hears it here.
const ON_ENGINE_CHANGE_FN: &str = "cockpit::dashboard::on-engine-change";

/// Called by session-manager when a session and what is in it are gone.
const ON_DELETED_FN: &str = "session::on-deleted";
/// What hears it here.
const ON_SESSION_DELETED_FN: &str = "cockpit::dashboard::on-session-deleted";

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

/// What an observer of [`ON_DELETED_FN`] is called with.
#[derive(Debug, Deserialize, JsonSchema)]
struct Deleted {
    output: Option<DeletedSession>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct DeletedSession {
    session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Heard {
    ok: bool,
}

pub struct BootHandle {
    ids: Arc<Ids>,
    /// Those that are there from the start, whoever has the Dashboard.
    always: Vec<FunctionRef>,
    /// Stopped with the handle.
    _tasks: JoinSet<()>,
}

impl BootHandle {
    /// Whether the functions are there: not while an older `home` has the
    /// Dashboard.
    pub fn here(&self) -> watch::Receiver<bool> {
        self.ids.here()
    }

    pub fn shutdown(&self) {
        self.ids.withdraw();
        for function in &self.always {
            function.unregister();
        }
    }
}

/// What the engine's news wakes, besides the two keepers.
#[derive(Default)]
pub struct Wakes {
    catalog: Arc<Notify>,
    takeover: Arc<Notify>,
}

/// Starts to look for an older `home`, and for State.
pub fn start(iii: Arc<IIIClient>) -> BootHandle {
    let bus = Arc::new(EngineBus::new(iii.clone()));
    let home = Home::new(bus.clone());
    let wakes = Wakes::default();
    let ids = Arc::new(Ids::default());
    let takeover = Takeover::new(iii.clone(), home.clone(), bus, ids.clone());
    let mut always = register_internal(&iii, &home, &wakes);
    always.extend(open::register(&iii, &home));
    always.extend(sidebar::register(&iii, &home));

    let mut tasks = JoinSet::new();
    tasks.spawn(takeover.tend(wakes.takeover));
    let here = home.clone();
    tasks.spawn(async move {
        here.gate.opened().await;
        here.keeper.tend().await;
    });
    let bar = home.sidebar.clone();
    tasks.spawn(async move { bar.tend().await });
    let catalog = home.catalog.clone();
    tasks.spawn(async move {
        loop {
            while let Err(error) = catalog.read().await {
                tracing::debug!(%error, "the widgets are not read yet");
                tokio::time::sleep(RETRY).await;
            }
            wakes.catalog.notified().await;
            tokio::time::sleep(SETTLE).await;
        }
    });
    let functions_changed = Source::function(ON_FUNCTIONS_CHANGED_FN).capture([]);
    // Without it the widgets of a worker that comes are found only when
    // somebody names one.
    tasks.spawn(observe(iii.clone(), functions_changed, ON_ENGINE_CHANGE_FN));
    let deleted = Source::function(ON_DELETED_FN).capture([Capture::Output]);
    // Without it the app finds out as it sends, and begins another chat.
    tasks.spawn(observe(iii, deleted, ON_SESSION_DELETED_FN));
    BootHandle {
        ids,
        always,
        _tasks: tasks,
    }
}

/// The functions that the engine and session-manager call.
pub fn register_internal(iii: &IIIClient, home: &Arc<Home>, wakes: &Wakes) -> Vec<FunctionRef> {
    vec![
        register_engine_change(iii, home, wakes),
        register_session_deleted(iii, home),
    ]
}

/// Not a private function, as the events are: the engine takes none for the
/// target of an observer. Whoever else calls it makes this worker read twice.
fn register_engine_change(iii: &IIIClient, home: &Arc<Home>, wakes: &Wakes) -> FunctionRef {
    let home = home.clone();
    let (catalog, takeover) = (wakes.catalog.clone(), wakes.takeover.clone());
    iii.register_function(
        ON_ENGINE_CHANGE_FN,
        RegisterFunction::new(move |_change: EngineChange| {
            home.keeper.look_again();
            home.sidebar.look_again();
            catalog.notify_one();
            takeover.notify_one();
            Ok::<_, Error>(Heard { ok: true })
        })
        .description(
            "Internal: reads the board and the widgets there are again when the functions of this \
             engine change.",
        )
        .metadata(json!({ "internal": true })),
    )
}

/// Whoever calls it is taken at no more than their word: the session is looked
/// for before anything is done.
fn register_session_deleted(iii: &IIIClient, home: &Arc<Home>) -> FunctionRef {
    let home = home.clone();
    iii.register_function(
        ON_SESSION_DELETED_FN,
        RegisterFunction::new_async(move |deleted: Deleted| {
            let home = home.clone();
            async move {
                if let Some(session) = deleted.output {
                    home.gate.passed().await?;
                    home.chats.deleted(&session.session_id).await?;
                }
                Ok::<_, Error>(Heard { ok: true })
            }
        })
        .description(
            "Internal: begins another chat on the Dashboard when the one there is was deleted.",
        )
        .metadata(json!({ "internal": true })),
    )
}

/// Has `target` called for what `source` does, for as long as this worker
/// runs. The engine disposes the observer of a worker that was away for long,
/// and leaves it to the worker to observe again. A refusal is not the end
/// either: the worker does without.
async fn observe(iii: Arc<IIIClient>, source: Source, target: &'static str) {
    loop {
        let handle = iii.observe(source.clone(), target);
        while !ended(&handle) {
            tokio::time::sleep(RETRY).await;
        }
        if let (ObserverState::Error, Some(reason)) = (handle.state(), handle.reason()) {
            tracing::warn!(target, code = %reason.code, "not told by the engine: {}", reason.message);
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
