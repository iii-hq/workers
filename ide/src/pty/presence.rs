//! Letting go of a terminal whose browser is gone.
//!
//! A page lets go of its terminals when it closes. A browser that crashes, or
//! a machine that drops off the network, says nothing, and its output is sent
//! without an answer: the session would read as attached for ever, on no
//! screen and out of everybody's reach.
//!
//! Two proofs are needed, because a terminal somebody looks at must never be
//! let go of:
//!
//! 1. The connection the terminal was attached over has ended. The engine says
//!    so (`engine::on-workers-changed`), with the id it stamps on that
//!    browser's calls. A throttled background tab keeps its connection.
//! 2. After [`GRACE`], nobody has attached since and the engine knows no
//!    handler for the output any more. A page that came back registers it
//!    again, also one that goes on without attaching.
//!
//! Only the IDE page's terminals are let go of ([`UI`]). It attaches again
//! after every drop. The pages of other workers may go on without, and one of
//! those would sit frozen in front of somebody: a detached terminal sends
//! nothing that could tell the page it missed something.
//!
//! Neither proof is a judgement about silence: a slow or frozen page answers late or
//! not at all, and keeps its terminal. A page let go of by mistake would still
//! hold its reconnect token, and gets the terminal back with it unless another
//! one has taken it.
//!
//! What this does not see: a connection that ends while this worker itself is
//! not connected, or together with the engine. Such a terminal is let go of
//! when its browser opens the page again, or with the worker.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_sdk::engine::EngineSources;
use iii_sdk::errors::Error;
use iii_sdk::protocol::{Activation, CallRequest};
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{OutputEvent, PtyManager, detach_failed_output, output_target, output_ui_name};
use crate::observed::{Delivered, delivered_event};

const ON_WORKERS_CHANGED_FN: &str = "shell::pty::on-workers-changed";

/// How long a browser may be away. A page tries to reconnect every few seconds
/// (the console every 5 at most, the SDK every 30), but a background tab may
/// run its timers only once a minute.
pub(super) const GRACE: Duration = Duration::from_secs(60);

/// The IDE page, as `output_ui_name` calls it.
const UI: &str = "shell";

/// How long the output handler has to answer. No answer proves nothing.
const PROBE_TIMEOUT_MS: u64 = 10_000;

/// The `engine::on-workers-changed` event.
#[derive(Debug, Deserialize, JsonSchema)]
struct WorkersChanged {
    event: String,
    worker_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct WorkersChangedAck {
    ok: bool,
}

pub(super) fn register(iii: &IIIClient, manager: PtyManager) {
    let observer_id: Arc<OnceLock<String>> = Arc::default();
    let ours = observer_id.clone();
    let client = iii.clone();
    iii.register_function(
        ON_WORKERS_CHANGED_FN,
        RegisterFunction::new_async(move |delivered: Delivered<WorkersChanged>| {
            let activation = iii_sdk::current_invocation().and_then(|call| call.activation);
            let gone = gone_worker(
                ours.get().map(String::as_str),
                activation.as_ref(),
                delivered_event(delivered),
            );
            let manager = manager.clone();
            let client = client.clone();
            async move {
                // Every `iii call` is a connection that ends, too.
                if let Some(worker_id) = gone
                    && manager.has_terminals_of(&worker_id).await
                {
                    tokio::spawn(manager.let_go_later(worker_id, move |function_id| {
                        is_served(client.clone(), function_id)
                    }));
                }
                Ok::<_, Error>(WorkersChangedAck { ok: true })
            }
        })
        .description("Internal: let go of the terminals of a browser that is gone.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
    let observer = iii.observe(ended_connections(), ON_WORKERS_CHANGED_FN);
    let _ = observer_id.set(observer.id().to_string());
}

fn ended_connections() -> Source {
    Source::function(EngineSources::WORKERS_CHANGED)
        .filters(json!({ "input.event": { "$eq": "worker_disconnected" } }))
        .capture([Capture::Output])
}

/// The connection that ended, when the engine says so through this worker's
/// own observer. Anybody can call a function, or point an observer of their
/// own at it, and letting go of a terminal opens it to its console page.
fn gone_worker(
    ours: Option<&str>,
    activation: Option<&Activation>,
    event: Option<WorkersChanged>,
) -> Option<String> {
    let delivered_by = activation?.observer_id.as_str();
    if ours != Some(delivered_by) {
        return None;
    }
    event
        .filter(|event| event.event == "worker_disconnected")
        .map(|event| event.worker_id)
}

/// Whether anybody may still show what goes to `function_id`. Asked with an
/// event of no session, which no pane shows.
async fn is_served(iii: IIIClient, function_id: String) -> bool {
    let Ok(payload) = serde_json::to_value(OutputEvent {
        session_id: String::new(),
        sequence: None,
        data: None,
        eof: false,
        exit_code: None,
        signal: None,
        error: None,
    }) else {
        return true;
    };
    let answer = iii
        .call(CallRequest {
            function_id,
            payload,
            action: None,
            timeout_ms: Some(PROBE_TIMEOUT_MS),
        })
        .await;
    !answer.is_err_and(|error| proves_nobody_serves(&error))
}

/// Only the engine's word that there is no such function. A timeout is a busy
/// page, and any other error says nothing about it.
fn proves_nobody_serves(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}

impl PtyManager {
    /// Whether a terminal was last attached over the connection `worker_id`.
    async fn has_terminals_of(&self, worker_id: &str) -> bool {
        let sessions: Vec<_> = self.sessions.read().await.values().cloned().collect();
        for session in sessions {
            if session.control.lock().await.owner_worker_id() == worker_id {
                return true;
            }
        }
        false
    }

    /// [`Self::let_go_of`], once the browser had [`GRACE`] to come back.
    pub(super) async fn let_go_later<F, Fut>(self, worker_id: String, is_served: F)
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = bool>,
    {
        tokio::time::sleep(GRACE).await;
        self.let_go_of(&worker_id, is_served).await;
    }

    /// Detach the IDE page's terminals still attached over the connection `worker_id`
    /// whose output nobody serves.
    pub(super) async fn let_go_of<F, Fut>(&self, worker_id: &str, is_served: F)
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = bool>,
    {
        let sessions: Vec<_> = self.sessions.read().await.values().cloned().collect();
        for session in sessions {
            if session.control.lock().await.owner_worker_id() != worker_id {
                continue;
            }
            let Some((output_function_id, access_key)) = output_target(&session).await else {
                continue;
            };
            if output_ui_name(&output_function_id) != Some(UI) {
                continue;
            }
            if is_served(output_function_id.clone()).await {
                continue;
            }
            // By the access key: whoever attached meanwhile has another one.
            detach_failed_output(&session, &output_function_id, &access_key).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event: &str) -> Option<WorkersChanged> {
        Some(WorkersChanged {
            event: event.to_string(),
            worker_id: "browser".to_string(),
        })
    }

    #[test]
    fn the_engine_is_asked_for_ended_connections_only() {
        assert_eq!(
            ended_connections(),
            Source::function("engine::on-workers-changed")
                .filters(json!({ "input.event": { "$eq": "worker_disconnected" } }))
                .capture([Capture::Output])
        );
    }

    #[test]
    fn only_the_engines_word_through_our_observer_counts() {
        let from = |observer_id: &str| Activation {
            observer_id: observer_id.to_string(),
            activation_id: Some("activation".to_string()),
        };
        let gone = || event("worker_disconnected");
        assert_eq!(
            gone_worker(Some("ours"), Some(&from("ours")), gone()).as_deref(),
            Some("browser")
        );
        assert_eq!(gone_worker(Some("ours"), None, gone()), None);
        assert_eq!(
            gone_worker(Some("ours"), Some(&from("theirs")), gone()),
            None
        );
        assert_eq!(gone_worker(None, Some(&from("ours")), gone()), None);
        assert_eq!(
            gone_worker(Some("ours"), Some(&from("ours")), event("worker_connected")),
            None
        );
    }

    #[test]
    fn only_a_missing_handler_proves_that_nobody_looks() {
        let remote = |code: &str| Error::Remote {
            code: code.to_string(),
            message: "message".to_string(),
            stacktrace: None,
        };
        assert!(proves_nobody_serves(&remote("function_not_found")));
        assert!(!proves_nobody_serves(&remote("invocation_failed")));
        assert!(!proves_nobody_serves(&Error::Timeout));
        assert!(!proves_nobody_serves(&Error::NotConnected));
    }
}
