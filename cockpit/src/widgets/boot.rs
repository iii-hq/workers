//! Starts the worker on an engine.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, Observed, ObserverHandle, ObserverOptions, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinSet;

use crate::widgets::error::Res;
use crate::widgets::feed::Feeds;
use crate::widgets::others::Engine;
use crate::widgets::worker::Worker;
use crate::widgets::{bundles, events, feed, functions};
use iii_widget_compiler::child::Compiler;

/// Called by session-manager when a conversation and what is in it are gone.
const ON_DELETED: &str = "session::on-deleted";
/// What hears it here.
const ON_CONVERSATION_DELETED: &str = "cockpit::widgets::on-conversation-deleted";
/// How long after a session-manager that didn't answer it is asked again which
/// conversations are gone.
const AGAIN: Duration = Duration::from_secs(60);
/// How often widgets that nobody looks at are looked for.
const SWEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// The widgets while they are on: their functions, what they observe, and what
/// runs for them. All of it ends with [`Widgets::stop`].
pub struct Widgets {
    pub worker: Arc<Worker>,
    functions: Vec<FunctionRef>,
    observers: Vec<ObserverHandle>,
    feeds: Feeds,
    /// Stopped with it.
    _tasks: JoinSet<()>,
}

/// Registers everything. The widgets are in `folder`.
pub fn start(iii: &Arc<IIIClient>, folder: PathBuf, compiler: Compiler) -> Res<Widgets> {
    let others = Arc::new(Engine::new(iii.clone()));
    let worker = Worker::new(folder, compiler, others)?;
    let mut tasks = JoinSet::new();
    let (events, telling) = events::register(iii, &worker);
    tasks.spawn(telling);
    let mut functions = vec![bundles::register(iii, &worker)];
    functions.extend(events);
    functions.extend(functions::register(iii, &worker));
    let (feeds, of_feeds) = feed::register(iii, &worker);
    functions.extend(of_feeds);
    let (on_deleted, deletions) = hear_deletions(iii, &worker);
    functions.push(on_deleted);
    let observers = vec![
        feeds.hears_of_archives(),
        feeds.hears_of_the_dashboard(),
        deletions,
    ];
    tasks.spawn(end_old_feeds(worker.clone(), feeds.clone()));
    tasks.spawn(feeds.clone().hear_of_pushes());
    let following = worker.clone();
    tasks.spawn(async move { following.follow_dashboard().await });
    tasks.spawn(sweep(worker.clone()));
    Ok(Widgets {
        worker,
        functions,
        observers,
        feeds,
        _tasks: tasks,
    })
}

impl Widgets {
    /// What is written stays in its folder.
    pub async fn stop(self) {
        for function in &self.functions {
            function.unregister();
        }
        self.worker.stop().await;
        for observer in &self.observers {
            if let Err(error) = observer.dispose().await {
                tracing::debug!(%error, "an observer of the widgets that are off stays");
            }
        }
        self.feeds.end_every().await;
    }
}

/// Starts and stops the widgets, as `on` says. Does not end.
pub async fn follow(iii: &Arc<IIIClient>, folder: PathBuf, mut on: impl AsyncFnMut() -> bool) {
    let mut running: Option<Widgets> = None;
    loop {
        match (on().await, running.take()) {
            (true, None) => {
                let started =
                    Compiler::own()
                        .map_err(|error| error.to_string())
                        .and_then(|compiler| {
                            let started = start(iii, folder.clone(), compiler);
                            started.map_err(|refusal| refusal.to_string())
                        });
                match started {
                    Ok(started) => {
                        tracing::info!(folder = %folder.display(), "the widgets that agents write are on");
                        running = Some(started);
                    }
                    // The Dashboard needs no folder, and goes on without them.
                    Err(error) => {
                        tracing::error!(folder = %folder.display(), %error, "the widgets that agents write can't be on");
                    }
                }
            }
            (false, Some(running)) => {
                running.stop().await;
                tracing::info!("the widgets that agents write are off");
            }
            (_, same) => running = same,
        }
    }
}

async fn sweep(worker: Arc<Worker>) {
    // Deleted while this worker was off, when it heard of nothing.
    while let Err(refusal) = worker.forget_the_gone().await {
        tracing::info!("which conversations are gone isn't known yet: {refusal}");
        tokio::time::sleep(AGAIN).await;
    }
    loop {
        tokio::time::sleep(SWEEP).await;
        if let Err(refusal) = worker.sweep().await {
            tracing::warn!("old widgets weren't looked for: {refusal}");
        }
    }
}

async fn end_old_feeds(worker: Arc<Worker>, feeds: Feeds) {
    let mut changes = worker.changes();
    loop {
        match changes.recv().await {
            Ok(changed) if changed.context => {}
            Ok(changed) => feeds.end_all(&changed.widget_id).await,
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct Heard {
    heard: bool,
}

fn hear_deletions(iii: &Arc<IIIClient>, worker: &Arc<Worker>) -> (FunctionRef, ObserverHandle) {
    let worker = worker.clone();
    let hear = move |observed: Observed| {
        let worker = worker.clone();
        async move {
            // Anybody can call a function, and observe one of their own with this as
            // its target. Only iii says through which observer it comes, and what it
            // observed is ours to say.
            let activation = iii_sdk::current_invocation().and_then(|call| call.activation);
            let ours = activation.is_some_and(|from| from.observer_id == ON_CONVERSATION_DELETED);
            let told = ours && observed.function_id == ON_DELETED;
            let session_id = observed.input.as_ref().map(|input| &input["session_id"]);
            let session_id = session_id.and_then(Value::as_str).filter(|_| told);
            let Some(session_id) = session_id else {
                return Ok::<_, Error>(Heard { heard: false });
            };
            worker.forget(session_id.to_string()).await?;
            Ok(Heard { heard: true })
        }
    };
    let function = iii.register_function(
        ON_CONVERSATION_DELETED,
        RegisterFunction::new_async(hear)
            .description("Internal: removes the widgets of a conversation that was deleted. Only iii's own deliveries are heard.")
            .metadata(json!({ "title": "Remove the widgets of a conversation", "internal": true })),
    );
    let options = ObserverOptions::default().id(ON_CONVERSATION_DELETED);
    // It waits by itself for a session-manager that isn't here yet.
    let observer = iii.observe_with(
        Source::function(ON_DELETED),
        ON_CONVERSATION_DELETED,
        options,
    );
    (function, observer)
}
