//! Boot sequence: the functions, which answer at once, the timer, and the
//! observers of settings and deleted chats.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Capture, IIIClient, ObserverHandle, ObserverState, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::task::JoinSet;

use crate::bus::EngineBus;
use crate::configuration;
use crate::console::Console;
use crate::functions::{self, Notifications};

/// Called by session-manager when a session and what is in it are gone.
const ON_DELETED_FN: &str = "session::on-deleted";
/// What hears it here.
const ON_SESSION_DELETED_FN: &str = "notifications::on-session-deleted";

const RETRY: Duration = Duration::from_secs(5);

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

/// `stay_loud`: questions of a chat keep their sound when its agent switches it off.
pub fn start(iii: Arc<IIIClient>, stay_loud: bool) -> BootHandle {
    let namespace = iii.namespace().unwrap_or_else(|| "default".into());
    let console = Console::new(iii_console_token::read);
    let bus = Arc::new(EngineBus::new(iii.clone()));
    let all = Notifications::new(bus, namespace, console, stay_loud);
    let mut functions = functions::register(&iii, &all);
    functions.push(register_session_deleted(&iii, &all));

    let mut tasks = JoinSet::new();
    tasks.spawn(configuration::observe(&iii, &all, RETRY));
    tasks.spawn(all.clone().tell_ways());
    tasks.spawn(async move { all.desk.tend().await });
    let deleted = Source::function(ON_DELETED_FN).capture([Capture::Output]);
    tasks.spawn(observe(iii, deleted, ON_SESSION_DELETED_FN));
    BootHandle {
        functions,
        _tasks: tasks,
    }
}

fn register_session_deleted(iii: &IIIClient, all: &Arc<Notifications>) -> FunctionRef {
    let all = all.clone();
    iii.register_function(
        ON_SESSION_DELETED_FN,
        RegisterFunction::new_async(move |deleted: Deleted| {
            let all = all.clone();
            async move {
                if let Some(session) = deleted.output {
                    all.chat_is_gone(&session.session_id).await?;
                }
                Ok::<_, Error>(Heard { ok: true })
            }
        })
        .description("Internal: forgets the settings of a chat that was deleted.")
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
