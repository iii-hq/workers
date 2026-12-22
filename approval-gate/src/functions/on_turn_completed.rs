//! `approval::on-turn-completed` — the target of this worker's observer of
//! `harness::on-turn-completed`. Purges the turn's pending records, its
//! filesystem-access-watch attempt counters and its approval receipts when it
//! goes terminal (covers `harness::stop` cancellation cascades and failed turns). A
//! `completed` turn has no live holds by construction — the purge is then
//! a harmless stale-record cleanup.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{Deps, purge};
use crate::filesystem_access_state;
use crate::types::EventAck;

/// `harness::on-turn-completed` event (only the field we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TurnCompletedEvent {
    pub turn_id: String,
}

/// The observer target: the event the observer delivered. A delivery
/// without one is acknowledged and changes nothing.
pub async fn handle_delivered(
    deps: &Deps,
    delivered: crate::observed::Delivered<TurnCompletedEvent>,
) -> Result<EventAck, crate::error::ApprovalError> {
    match crate::observed::delivered_event(delivered) {
        Some(event) => handle(deps, event).await,
        None => Ok(EventAck { ok: true }),
    }
}

pub async fn handle(
    deps: &Deps,
    event: TurnCompletedEvent,
) -> Result<EventAck, crate::error::ApprovalError> {
    let purged = purge::purge_matching(deps, |r| r.turn_id == event.turn_id).await;
    let purged_attempts =
        filesystem_access_state::purge_matching(deps.iii.as_ref(), |r| r.turn_id == event.turn_id)
            .await;
    let purged_receipts = deps.receipts.purge(|r| r.turn_id == event.turn_id);
    deps.held.purge(|_, held| held.turn_id == event.turn_id);
    if purged > 0 || purged_attempts > 0 || purged_receipts > 0 {
        tracing::info!(
            turn_id = %event.turn_id,
            purged,
            purged_attempts,
            purged_receipts,
            "terminal turn: pending approvals, filesystem-access-watch attempts and approval receipts purged"
        );
    }
    Ok(EventAck { ok: true })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::pending::PENDING_SCOPE;
    use crate::testkit::{
        BootOpts, log_snapshot, settle, state_get, state_set, wait_for, with_stack,
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn purges_by_turn_id_and_emits_aborted() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for (sid, cid, tid) in [("s_1", "c_1", "t_1"), ("s_1", "c_2", "t_2")] {
                state_set(
                    &stack.iii,
                    PENDING_SCOPE,
                    &format!("{sid}/{cid}"),
                    json!({
                        "session_id": sid,
                        "turn_id": tid,
                        "function_call_id": cid,
                        "function_id": "shell::run",
                        "kind": "function",
                        "pending_at": 1,
                    }),
                )
                .await;
            }

            handle(
                &stack.deps,
                TurnCompletedEvent {
                    turn_id: "t_1".into(),
                },
            )
            .await
            .unwrap();

            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            assert!(
                !state_get(&stack.iii, PENDING_SCOPE, "s_1/c_2")
                    .await
                    .is_null()
            );
            // Delivery to observers does not wait for them.
            assert!(
                wait_for(3_000, || !log_snapshot(&stack.resolved).is_empty()).await,
                "pending_resolved should reach the recorder"
            );
            settle().await;
            let events = log_snapshot(&stack.resolved);
            assert_eq!(events.len(), 1);
            assert_eq!(events[0]["outcome"], json!("aborted"));
            assert_eq!(events[0]["turn_id"], json!("t_1"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn purges_filesystem_access_watch_attempt_counters_by_turn_id() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for (sid, cid, tid) in [("s_1", "c_1", "t_1"), ("s_1", "c_2", "t_2")] {
                state_set(
                    &stack.iii,
                    filesystem_access_state::ATTEMPTS_SCOPE,
                    &format!("{sid}/{cid}"),
                    json!({
                        "session_id": sid,
                        "function_call_id": cid,
                        "turn_id": tid,
                        "count": 1,
                    }),
                )
                .await;
            }

            handle(
                &stack.deps,
                TurnCompletedEvent {
                    turn_id: "t_1".into(),
                },
            )
            .await
            .unwrap();

            assert!(
                state_get(
                    &stack.iii,
                    filesystem_access_state::ATTEMPTS_SCOPE,
                    "s_1/c_1"
                )
                .await
                .is_null()
            );
            assert!(
                !state_get(
                    &stack.iii,
                    filesystem_access_state::ATTEMPTS_SCOPE,
                    "s_1/c_2"
                )
                .await
                .is_null()
            );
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
        let delivered: Delivered<TurnCompletedEvent> = serde_json::from_value(envelope(
            "harness::on-turn-completed",
            serde_json::json!({ "session_id": "s-1", "turn_id": "t-1" }),
        ))
        .expect("the envelope parses");
        let event = delivered_event(delivered).expect("the envelope carries the event");
        assert_eq!(event.turn_id, "t-1");
    }
}
