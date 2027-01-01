//! What nobody waits for: the clones are asked for from time to time, those of
//! deleted projects are stopped, and the `ide` worker's events are observed.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use serde_json::{Value, json};

use super::{ASK_MS, ask, on_event, unfinished};
use crate::deps::Deps;
use crate::observed::Delivered;
use crate::projects::Project;
use crate::projects::ide::{self, CloneStatus, IdeError};
use crate::projects::repository::{Unfinished, is_waited_for};

/// The observer target of `shell::repository::on-changed`.
pub const ON_CLONE_CHANGED_ID: &str = "harness::projects::on-clone-changed";

/// How often a clone under way is asked for, should its events get lost.
const ASK_EVERY: Duration = Duration::from_secs(30);
/// A deleted project's clone is stopped before the answer, if that is quick.
const DROP_WAIT: Duration = Duration::from_secs(5);

// ── letting go of a clone ──

/// Stops the clones of deleted projects and clears their leftovers away.
/// `false` when the `ide` worker did not answer; they stay noted until it
/// does.
async fn drop_clones(deps: &Deps, ids: &[String]) -> bool {
    if ids.is_empty() {
        return true;
    }
    let mut answered = true;
    let mut dropped = Vec::new();
    for id in ids {
        match drop_unwanted(deps, id).await {
            Ok(()) => dropped.push(id.clone()),
            Err(IdeError::Refused { message, .. }) => {
                tracing::warn!(%message, "a deleted project's clone could not be cleared away");
            }
            Err(IdeError::Missing | IdeError::Silent) => {
                answered = false;
                break;
            }
        }
    }
    let file_path = deps.cfg().await.projects_file_path.clone();
    if !dropped.is_empty()
        && let Err(error) = deps.projects.clones_dropped(&file_path, &dropped).await
    {
        tracing::warn!(%error, "stopped clones could not be noted");
    }
    answered
}

/// Stops a clone and clears its leftovers away, unless a project waits for it.
/// The folder of one that is done stays.
pub async fn drop_unwanted(deps: &Deps, id: &str) -> Result<(), IdeError> {
    let file_path = deps.cfg().await.projects_file_path.clone();
    match deps.projects.list(&file_path).await {
        Ok(document) if is_waited_for(&document.projects, id) => return Ok(()),
        Ok(_) => {}
        Err(error) => {
            return Err(IdeError::Refused {
                code: String::new(),
                message: format!("nobody knows whether a project waits for it: {error}"),
            });
        }
    }
    match ide::stop(deps, id).await {
        Err(error) if error.is(ide::UNKNOWN) => return Ok(()),
        stopped => stopped?,
    };
    ide::forget(deps, id).await
}

/// `project` was deleted: its clone goes too, for which this waits only
/// shortly. The store has noted it, so it is done after a restart as well.
pub async fn drop_with(deps: &Deps, project: &Project) {
    let Some(unfinished) = Unfinished::of(project) else {
        return;
    };
    deps.clones.forget(&unfinished.clone_id, &project.id);
    let background = deps.clone();
    let work = tokio::spawn(async move {
        if !drop_clones(&background, &[unfinished.clone_id]).await {
            background.kicks.clones.notify_one();
        }
    });
    let _ = tokio::time::timeout(DROP_WAIT, work).await;
}

// ── the watch ──

/// What is still open after a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    /// Something moves, so ask again.
    pub moving: bool,
    /// The `ide` worker did not answer.
    pub silent: bool,
}

/// Asks for all clones that are waited for, and lets go of those nobody wants.
pub async fn settle(deps: &Deps) -> Open {
    let file_path = deps.cfg().await.projects_file_path.clone();
    let document = match deps.projects.list(&file_path).await {
        Ok(document) => document,
        Err(error) => {
            tracing::warn!(%error, "projects store unreadable; its clones are looked at later");
            return Open {
                moving: true,
                silent: false,
            };
        }
    };
    let dropped = drop_clones(deps, &document.dropped_clones).await;
    let waiting = unfinished(&document.projects);
    let answered = ask(deps, &waiting, ASK_MS).await.is_ok();
    let moves = |waiting: &Unfinished| {
        let status = deps.clones.last(&waiting.clone_id);
        status.is_some_and(|status| status.is_active())
    };
    Open {
        moving: waiting.iter().any(moves),
        silent: !(answered && dropped),
    }
}

/// [`settle`] at the start and whenever it can have an effect, for the life of
/// the worker.
pub async fn run(deps: Arc<Deps>) {
    let mut functions = crate::discovery::subscribe_changes();
    loop {
        functions.mark_unchanged();
        let open = settle(&deps).await;
        tokio::select! {
            () = deps.kicks.clones.notified() => {}
            // The worker is there before its functions are.
            _ = functions.changed(), if open.silent => {}
            () = tokio::time::sleep(ASK_EVERY), if open.moving || open.silent => {}
        }
    }
}

/// The target of the observed event. Only the engine's delivery of it counts:
/// a direct call says nothing about a clone.
pub(super) async fn on_delivered(deps: &Deps, delivered: Delivered<Value>) {
    let observed = iii_sdk::current_invocation().is_some_and(|ctx| ctx.activation.is_some());
    let status = delivered.output.filter(|_| observed);
    if let Some(Ok(status)) = status.map(serde_json::from_value::<CloneStatus>) {
        on_event(deps, status).await;
    }
}

/// Observes the `ide` worker's clones and starts [`run`]. The observer stays
/// pending until there is such a worker.
pub fn register(deps: &Arc<Deps>) {
    let target = deps.clone();
    deps.iii.register_function(
        ON_CLONE_CHANGED_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target.clone();
            async move {
                on_delivered(&deps, delivered).await;
                Ok::<_, Error>(json!({ "ok": true }))
            }
        })
        .description(
            "Internal: keep the projects whose repository is being cloned up to date (the \
             observer target of shell::repository::on-changed).",
        )
        .metadata(json!({ "internal": true })),
    );
    let iii = deps.iii.clone();
    let _observer = crate::observers::keep(move || {
        iii.observe(
            Source::function(ide::ON_CHANGED_FN).capture([Capture::Output]),
            ON_CLONE_CHANGED_ID,
        )
    });
    tokio::spawn(run(deps.clone()));
}
