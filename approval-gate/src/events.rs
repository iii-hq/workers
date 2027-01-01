//! The three event functions this worker calls —
//! `approval::on-pending-created`, `approval::on-pending-resolved` and
//! `approval::on-settings-changed` — and the [`Emitter`] behind them (the
//! session-manager reactivity model: consumers observe the function, the
//! emitter calls it only while it is observed, iii's delivery is
//! fire-and-forget, at-most-once and unordered; `list_pending` and
//! `get_settings` are the reconciliation reads).
//!
//! All are private functions whose handlers return the event they are
//! called with: only this worker calls them, anyone may observe them, and
//! none takes args. Consumers select calls with filters on the event:
//! `input.session_id`, and for the two pending events
//! `input.session_metadata.<key>`, the tenancy keys the record denormalizes
//! from its session.

use std::sync::Arc;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use serde::Serialize;

use crate::types::{
    PendingApprovalRecord, PendingCreatedEvent, PendingResolvedEvent, SettingsChangedEvent,
};

pub const ON_PENDING_CREATED_FN: &str = "approval::on-pending-created";
pub const ON_PENDING_CREATED_DESC: &str = "Called when a function call was held for human approval and its inbox record written. \
     Event: PendingApprovalRecord with status \"pending\" (redacted args, session context). \
     No args; filter on input.session_id or input.session_metadata.<key>. Observe it from \
     notification workers.";

pub const ON_PENDING_RESOLVED_FN: &str = "approval::on-pending-resolved";
pub const ON_PENDING_RESOLVED_DESC: &str = "Called when a pending approval left the inbox (outcome: allow | deny | aborted). \
     Called exactly once per record; lets UIs clear badges. No args; filter on \
     input.session_id or input.session_metadata.<key>.";

pub const ON_SETTINGS_CHANGED_FN: &str = "approval::on-settings-changed";
pub const ON_SETTINGS_CHANGED_DESC: &str = "Called after a session's approval settings (mode, lists, let-through) are stored or cleared, \
     including on session deletion. No args. Filter on input.session_id. Nothing is replayed. \
     Observe first, then read approval::get-settings once and again on each event or reconnect. \
     The same change keeps its event_id across deliveries.";

/// Register the event functions: private, no args, each handler returning
/// the event it is called with. Runs before `functions::register_all`, whose
/// handlers call them through the [`Emitter`].
pub fn register_functions(iii: &IIIClient) {
    iii.register_function(
        ON_PENDING_CREATED_FN,
        RegisterFunction::new(|event: PendingCreatedEvent| Ok::<_, Error>(event))
            .description(ON_PENDING_CREATED_DESC)
            .private(),
    );
    iii.register_function(
        ON_PENDING_RESOLVED_FN,
        RegisterFunction::new(|event: PendingResolvedEvent| Ok::<_, Error>(event))
            .description(ON_PENDING_RESOLVED_DESC)
            .private(),
    );
    iii.register_function(
        ON_SETTINGS_CHANGED_FN,
        RegisterFunction::new(|event: SettingsChangedEvent| Ok::<_, Error>(event))
            .description(ON_SETTINGS_CHANGED_DESC)
            .private(),
    );
    tracing::info!(
        functions = ?[
            ON_PENDING_CREATED_FN,
            ON_PENDING_RESOLVED_FN,
            ON_SETTINGS_CHANGED_FN
        ],
        "registered event functions"
    );
}

/// Where emissions go. Production calls the event functions; tests record.
#[async_trait]
pub trait EventSink: Send + Sync {
    async fn pending_created(&self, record: &PendingApprovalRecord);
    async fn pending_resolved(&self, event: &PendingResolvedEvent);
    async fn settings_changed(&self, event: &SettingsChangedEvent);
}

/// Fire-and-forget calls of the event functions, made only while something
/// observes them.
pub struct Emitter {
    iii: Arc<IIIClient>,
}

impl Emitter {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }

    async fn emit<T: Serialize>(&self, function_id: &'static str, event: &T) {
        if !self.iii.is_observed(function_id) {
            return;
        }
        let payload = match serde_json::to_value(event) {
            Ok(payload) => payload,
            Err(e) => {
                tracing::warn!(function_id, error = %e, "event failed to serialize");
                return;
            }
        };
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(e) = self.iii.call(request).await {
            tracing::warn!(function_id, error = %e, "void event call failed");
        }
    }
}

#[async_trait]
impl EventSink for Emitter {
    async fn pending_created(&self, record: &PendingApprovalRecord) {
        self.emit(
            ON_PENDING_CREATED_FN,
            &PendingCreatedEvent::pending(record.clone()),
        )
        .await;
    }

    async fn pending_resolved(&self, event: &PendingResolvedEvent) {
        self.emit(ON_PENDING_RESOLVED_FN, event).await;
    }

    async fn settings_changed(&self, event: &SettingsChangedEvent) {
        self.emit(ON_SETTINGS_CHANGED_FN, event).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn descriptions_name_the_filterable_fields() {
        assert!(ON_SETTINGS_CHANGED_DESC.contains("input.session_id"));
        for description in [ON_PENDING_CREATED_DESC, ON_PENDING_RESOLVED_DESC] {
            assert!(description.contains("input.session_id"), "{description}");
            assert!(
                description.contains("input.session_metadata.<key>"),
                "{description}"
            );
        }
    }

    #[tokio::test]
    async fn nothing_is_called_while_unobserved() {
        // `IIIClient::new` builds local state only: no engine, no observers.
        let iii = Arc::new(IIIClient::new("ws://127.0.0.1:1"));
        register_functions(&iii);
        assert!(!iii.is_observed(ON_PENDING_CREATED_FN));
        assert!(!iii.is_observed(ON_PENDING_RESOLVED_FN));
        assert!(!iii.is_observed(ON_SETTINGS_CHANGED_FN));
        let emitter = Emitter::new(iii);
        // Returns at once: an unobserved call never reaches the connection.
        emitter
            .pending_resolved(&PendingResolvedEvent {
                session_id: "s_1".into(),
                turn_id: "t_1".into(),
                function_call_id: "c_1".into(),
                function_id: "shell::run".into(),
                outcome: crate::types::ResolvedOutcome::Allow,
                reason: None,
                session_metadata: None,
                resolved_at: 1,
            })
            .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn emitter_delivers_created_events_with_status() {
        crate::testkit::with_stack(
            crate::testkit::BootOpts::needs_approval(),
            |stack| async move {
                let out = crate::testkit::call(
                    &stack.iii,
                    "approval::gate",
                    crate::testkit::hook_input("s_1", "c_1", "shell::run"),
                )
                .await
                .unwrap();
                assert_eq!(out["decision"], json!("hold"));
                assert!(
                    crate::testkit::wait_for(3_000, || {
                        !crate::testkit::log_snapshot(&stack.created).is_empty()
                    })
                    .await
                );
                let created = crate::testkit::log_snapshot(&stack.created);
                assert_eq!(created.len(), 1);
                assert_eq!(created[0]["status"], json!("pending"));
                assert_eq!(created[0]["session_id"], json!("s_1"));
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn emitter_delivers_resolved_events() {
        crate::testkit::with_stack(
            crate::testkit::BootOpts::needs_approval(),
            |stack| async move {
                crate::testkit::state_set(
                    &stack.iii,
                    crate::pending::PENDING_SCOPE,
                    "s_1/c_1",
                    json!({
                        "session_id": "s_1",
                        "turn_id": "t_1",
                        "function_call_id": "c_1",
                        "function_id": "shell::run",
                        "kind": "function",
                        "arguments_excerpt": {},
                        "pending_at": 100,
                        "depth": 0,
                    }),
                )
                .await;
                crate::testkit::call(
                    &stack.iii,
                    "approval::resolve",
                    json!({
                        "session_id": "s_1",
                        "function_call_id": "c_1",
                        "decision": "allow"
                    }),
                )
                .await
                .unwrap();
                assert!(
                    crate::testkit::wait_for(3_000, || {
                        !crate::testkit::log_snapshot(&stack.resolved).is_empty()
                    })
                    .await
                );
                let resolved = crate::testkit::log_snapshot(&stack.resolved);
                assert_eq!(resolved[0]["outcome"], json!("allow"));
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn every_change_of_the_settings_is_said() {
        crate::testkit::with_stack(
            crate::testkit::BootOpts::needs_approval(),
            |stack| async move {
                let changes = [
                    (
                        "approval::set-mode",
                        json!({ "session_id": "s_1", "mode": "auto" }),
                    ),
                    (
                        "approval::add-always-allow",
                        json!({ "session_id": "s_1", "function_id": "shell::run" }),
                    ),
                    (
                        "approval::remove-always-allow",
                        json!({ "session_id": "s_1", "function_id": "shell::run" }),
                    ),
                    (
                        "approval::approve-always",
                        json!({ "session_id": "s_1", "function_id": "shell::run" }),
                    ),
                    (
                        "approval::let-through",
                        json!({ "session_id": "s_1", "limits": true }),
                    ),
                    ("approval::clear-settings", json!({ "session_id": "s_1" })),
                ];
                for (n, (function_id, payload)) in changes.into_iter().enumerate() {
                    let reply = crate::testkit::call(&stack.iii, function_id, payload)
                        .await
                        .unwrap();
                    assert!(
                        crate::testkit::wait_for(3_000, || {
                            crate::testkit::log_snapshot(&stack.settings_changed).len() == n + 1
                        })
                        .await,
                        "{function_id} says so once"
                    );
                    let events = crate::testkit::log_snapshot(&stack.settings_changed);
                    let id = &events[n]["event_id"];
                    let held = crate::testkit::call(
                        &stack.iii,
                        "approval::get-settings",
                        json!({ "session_id": "s_1" }),
                    )
                    .await
                    .unwrap();
                    if function_id == "approval::clear-settings" {
                        assert_eq!(held["source"], "defaults");
                        let previous = events[n - 1]["event_id"].as_str().unwrap();
                        assert_eq!(id, &json!(format!("clear:{previous}")));
                    } else {
                        assert_eq!(id, &reply["settings"]["event_id"]);
                        assert_eq!(id, &held["settings"]["event_id"]);
                    }
                }
                // The same grant twice is one change, and a deleted session's
                // settings are gone too.
                for _ in 0..2 {
                    crate::testkit::call(
                        &stack.iii,
                        "approval::approve-always",
                        json!({ "session_id": "s_2", "function_id": "shell::run" }),
                    )
                    .await
                    .unwrap();
                }
                crate::functions::on_session_deleted::handle(
                    &stack.deps,
                    crate::functions::on_session_deleted::SessionDeletedEvent {
                        session_id: "s_2".into(),
                    },
                )
                .await
                .unwrap();
                // Nothing was stored any more, so nothing changed.
                crate::testkit::call(
                    &stack.iii,
                    "approval::clear-settings",
                    json!({ "session_id": "s_1" }),
                )
                .await
                .unwrap();
                assert!(
                    crate::testkit::wait_for(3_000, || {
                        crate::testkit::log_snapshot(&stack.settings_changed).len() >= 8
                    })
                    .await
                );
                crate::testkit::settle().await;
                let said = crate::testkit::log_snapshot(&stack.settings_changed);
                let of = |session: &str| {
                    said.iter()
                        .filter(|event| event["session_id"] == json!(session))
                        .count()
                };
                assert_eq!((of("s_1"), of("s_2"), said.len()), (6, 2, 8));
                let mut ids = std::collections::HashSet::new();
                for event in &said {
                    let id = event["event_id"].as_str().unwrap();
                    assert!(!id.is_empty() && ids.insert(id));
                    assert!(event["changed_at"].as_i64().unwrap() > 0);
                    assert_eq!(event.as_object().unwrap().len(), 3, "names no value");
                }

                // Deliver the first change a second time, after newer ones.
                let first: SettingsChangedEvent = serde_json::from_value(said[0].clone()).unwrap();
                stack.deps.sink.settings_changed(&first).await;
                assert!(
                    crate::testkit::wait_for(3_000, || {
                        crate::testkit::log_snapshot(&stack.settings_changed).len() == 9
                    })
                    .await
                );
                assert_eq!(
                    crate::testkit::log_snapshot(&stack.settings_changed)[8],
                    said[0]
                );
            },
        )
        .await;
    }
}
