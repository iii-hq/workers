//! `approval::on-session-deleted` — the target of this worker's observer of
//! session-manager's `session::on-deleted`. Purges the session's settings record,
//! every pending record, the filesystem-access-watch attempt counters, and the
//! filesystem-access-watch denied-directory memory (the cascade the prior deployment
//! lacked).

use schemars::JsonSchema;
use serde::Deserialize;

use super::{Deps, purge};
use crate::filesystem_access_state;
use crate::settings;
use crate::types::EventAck;

/// `session::on-deleted` event (only the field we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionDeletedEvent {
    pub session_id: String,
}

/// The observer target: the event the observer delivered. A delivery
/// without one is acknowledged and changes nothing.
pub async fn handle_delivered(
    deps: &Deps,
    delivered: crate::observed::Delivered<SessionDeletedEvent>,
) -> Result<EventAck, crate::error::ApprovalError> {
    match crate::observed::delivered_event(delivered) {
        Some(event) => handle(deps, event).await,
        None => Ok(EventAck { ok: true }),
    }
}

pub async fn handle(
    deps: &Deps,
    event: SessionDeletedEvent,
) -> Result<EventAck, crate::error::ApprovalError> {
    if let Err(e) = settings::clear(deps, &event.session_id).await {
        tracing::warn!(session_id = %event.session_id, error = %e, "settings purge failed");
    }
    if let Err(e) =
        filesystem_access_state::clear_denied(deps.iii.as_ref(), &event.session_id).await
    {
        tracing::warn!(session_id = %event.session_id, error = %e, "grant-denied memory purge failed");
    }
    let purged_attempts = filesystem_access_state::purge_matching(deps.iii.as_ref(), |r| {
        r.session_id == event.session_id
    })
    .await;
    let purged = purge::purge_matching(deps, |r| r.session_id == event.session_id).await;
    tracing::info!(
        session_id = %event.session_id,
        purged,
        purged_attempts,
        "session deleted: approval records purged"
    );
    Ok(EventAck { ok: true })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::pending::PENDING_SCOPE;
    use crate::settings::SETTINGS_SCOPE;
    use crate::testkit::{
        BootOpts, log_snapshot, settle, state_get, state_set, wait_for, with_stack,
    };

    async fn seed_pending(iii: &iii_sdk::IIIClient, sid: &str, cid: &str) {
        state_set(
            iii,
            PENDING_SCOPE,
            &format!("{sid}/{cid}"),
            json!({
                "session_id": sid,
                "turn_id": "t_1",
                "function_call_id": cid,
                "function_id": "shell::run",
                "kind": "function",
                "pending_at": 1,
            }),
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn purges_settings_and_only_the_sessions_pending_records() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            state_set(&stack.iii, SETTINGS_SCOPE, "s_1", json!({ "mode": "auto" })).await;
            seed_pending(&stack.iii, "s_1", "c_1").await;
            seed_pending(&stack.iii, "s_1", "c_2").await;
            seed_pending(&stack.iii, "s_2", "c_3").await;

            handle(
                &stack.deps,
                SessionDeletedEvent {
                    session_id: "s_1".into(),
                },
            )
            .await
            .unwrap();

            assert!(state_get(&stack.iii, SETTINGS_SCOPE, "s_1").await.is_null());
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_2")
                    .await
                    .is_null()
            );
            assert!(
                !state_get(&stack.iii, PENDING_SCOPE, "s_2/c_3")
                    .await
                    .is_null()
            );

            // Delivery to observers does not wait for them.
            assert!(
                wait_for(3_000, || log_snapshot(&stack.resolved).len() >= 2).await,
                "pending_resolved should reach the recorder"
            );
            settle().await;
            let events = log_snapshot(&stack.resolved);
            assert_eq!(events.len(), 2);
            assert!(events.iter().all(|e| e["outcome"] == json!("aborted")));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn purges_grant_denied_memory_and_only_the_sessions_attempt_counters() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            state_set(&stack.iii, SETTINGS_SCOPE, "s_1", json!({ "mode": "auto" })).await;
            state_set(
                &stack.iii,
                filesystem_access_state::DENIED_SCOPE,
                "s_1",
                json!(["/a/b"]),
            )
            .await;
            state_set(
                &stack.iii,
                filesystem_access_state::ATTEMPTS_SCOPE,
                "s_1/c_1",
                json!({ "session_id": "s_1", "function_call_id": "c_1", "turn_id": "t_1", "count": 1 }),
            )
            .await;
            state_set(
                &stack.iii,
                filesystem_access_state::ATTEMPTS_SCOPE,
                "s_2/c_9",
                json!({ "session_id": "s_2", "function_call_id": "c_9", "turn_id": "t_9", "count": 1 }),
            )
            .await;

            handle(
                &stack.deps,
                SessionDeletedEvent {
                    session_id: "s_1".into(),
                },
            )
            .await
            .unwrap();

            assert!(wait_for(3_000, || !log_snapshot(&stack.settings_changed).is_empty()).await);
            settle().await;
            let events = log_snapshot(&stack.settings_changed);
            assert_eq!(events.len(), 1);
            assert_eq!(events[0]["session_id"], "s_1");
            assert!(events[0]["event_id"].as_str().unwrap().starts_with("clear:"));
            assert!(state_get(&stack.iii, filesystem_access_state::DENIED_SCOPE, "s_1")
                .await
                .is_null());
            assert!(state_get(&stack.iii, filesystem_access_state::ATTEMPTS_SCOPE, "s_1/c_1")
                .await
                .is_null());
            assert!(!state_get(&stack.iii, filesystem_access_state::ATTEMPTS_SCOPE, "s_2/c_9")
                .await
                .is_null());
        })
        .await;
    }
}

#[cfg(test)]
mod envelope_tests {
    use super::*;
    use crate::observed::{Delivered, delivered_event, envelope};

    /// The target is called with the `Observed` envelope: the event is its
    /// output.
    #[test]
    fn the_event_is_read_from_the_envelope() {
        let delivered: Delivered<SessionDeletedEvent> = serde_json::from_value(envelope(
            "session::on-deleted",
            serde_json::json!({ "session_id": "s-1" }),
        ))
        .expect("the envelope parses");
        let event = delivered_event(delivered).expect("the envelope carries the event");
        assert_eq!(event.session_id, "s-1");
    }
}
