//! Starts the worker on an engine.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, Observed, ObserverOptions, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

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

/// Registers everything. The widgets are in `folder`.
pub fn start(iii: &Arc<IIIClient>, folder: PathBuf, compiler: Compiler) -> Res<Arc<Worker>> {
    let others = Arc::new(Engine::new(iii.clone()));
    let worker = Worker::new(folder, compiler, others)?;
    events::register(iii, &worker);
    bundles::register(iii, &worker);
    functions::register(iii, &worker);
    let feeds = feed::register(iii, &worker);
    feeds.hears_of_archives();
    feeds.hears_of_the_dashboard();
    end_old_feeds(&worker, feeds);
    let following = worker.clone();
    tokio::spawn(async move { following.follow_dashboard().await });
    hear_deletions(iii, &worker);
    let sweeping = worker.clone();
    tokio::spawn(async move {
        // Deleted while this worker was off, when it heard of nothing.
        while let Err(refusal) = sweeping.forget_the_gone().await {
            tracing::info!("which conversations are gone isn't known yet: {refusal}");
            tokio::time::sleep(AGAIN).await;
        }
        loop {
            tokio::time::sleep(SWEEP).await;
            if let Err(refusal) = sweeping.sweep().await {
                tracing::warn!("old widgets weren't looked for: {refusal}");
            }
        }
    });
    Ok(worker)
}

fn end_old_feeds(worker: &Arc<Worker>, feeds: Feeds) {
    let mut changes = worker.changes();
    tokio::spawn(async move {
        loop {
            match changes.recv().await {
                Ok(changed) => feeds.end_all(&changed.widget_id).await,
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
}

#[derive(Debug, Serialize, JsonSchema)]
struct Heard {
    heard: bool,
}

fn hear_deletions(iii: &Arc<IIIClient>, worker: &Arc<Worker>) {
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
    iii.register_function(
        ON_CONVERSATION_DELETED,
        RegisterFunction::new_async(hear)
            .description("Internal: removes the widgets of a conversation that was deleted. Only iii's own deliveries are heard.")
            .metadata(json!({ "title": "Remove the widgets of a conversation", "internal": true })),
    );
    let options = ObserverOptions::default().id(ON_CONVERSATION_DELETED);
    // It waits by itself for a session-manager that isn't here yet.
    let _observer = iii.observe_with(
        Source::function(ON_DELETED),
        ON_CONVERSATION_DELETED,
        options,
    );
}
