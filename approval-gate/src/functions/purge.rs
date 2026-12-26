//! Shared purge loop for the two terminal-cleanup handlers
//! (`on_session_deleted`, `on_turn_completed`): delete every matching
//! pending record through the emit gate and fire `pending_resolved`
//! per record actually deleted, with `outcome: "aborted"` unless the harness
//! had taken a decision on it.

use super::Deps;
use crate::harness;
use crate::pending;
use crate::types::{PendingApprovalRecord, PendingResolvedEvent, ResolvedOutcome, now_ms};

pub async fn purge_matching<F>(deps: &Deps, predicate: F) -> usize
where
    F: Fn(&PendingApprovalRecord) -> bool,
{
    let iii = deps.iii.as_ref();
    let records = match pending::list_all(iii).await {
        Ok(records) => records,
        Err(e) => {
            tracing::warn!(error = %e, "purge: pending list failed; retry on next event");
            return 0;
        }
    };

    let mut purged = 0usize;
    for record in records.into_iter().filter(|r| predicate(r)) {
        match pending::delete_with_gate(iii, &record.session_id, &record.function_call_id).await {
            Ok(Some(deleted)) => {
                purged += 1;
                // Answered after all, when the reply to that answer was lost.
                let standing = harness::read_standing(
                    iii,
                    &deleted.session_id,
                    &deleted.function_call_id,
                    deleted.pending_at,
                )
                .await;
                deps.sink
                    .pending_resolved(&PendingResolvedEvent {
                        session_id: deleted.session_id,
                        turn_id: deleted.turn_id,
                        function_call_id: deleted.function_call_id,
                        function_id: deleted.function_id,
                        pending_at: deleted.pending_at,
                        outcome: ResolvedOutcome::of(standing),
                        reason: None,
                        session_metadata: deleted.session_metadata,
                        resolved_at: now_ms(),
                    })
                    .await;
            }
            // Already deleted by a racing path — that path emitted.
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(
                    session_id = %record.session_id,
                    function_call_id = %record.function_call_id,
                    error = %e,
                    "purge: delete failed; retry or turn/session cleanup will collect the record"
                );
            }
        }
    }
    purged
}
