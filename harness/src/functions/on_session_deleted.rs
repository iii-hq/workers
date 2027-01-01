//! `harness::on-session-deleted` — drop a deleted session's ephemeral
//! subscriptions. An observer of session-manager's `session::on-deleted`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::{Delivered, delivered_event};

/// `session::on-deleted` event (only the field we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SessionDeletedEvent {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionDeletedAck {
    pub ok: bool,
    pub removed: u64,
}

/// The observer target: the deletion event the observer delivered. A
/// delivery without one is acknowledged with nothing removed.
pub async fn handle_delivered(
    deps: &Deps,
    delivered: Delivered<SessionDeletedEvent>,
) -> Result<SessionDeletedAck, HarnessError> {
    match delivered_event(delivered) {
        Some(event) => handle(deps, event).await,
        None => Ok(SessionDeletedAck {
            ok: true,
            removed: 0,
        }),
    }
}

pub async fn handle(
    deps: &Deps,
    event: SessionDeletedEvent,
) -> Result<SessionDeletedAck, HarnessError> {
    // One durable sweep: every binding this session owned, unregistered
    // engine-side and deleted from the store. Before the store existed this
    // needed two passes — an in-memory one for bindings this process knew
    // about, and an owner-stamp scan for everything registered before the last
    // restart — and the second pass only ever saw what the first had lost.
    let swept = super::teardown::cleanup_session(deps, &event.session_id).await;
    if swept > 0 {
        tracing::info!(
            session_id = %event.session_id,
            removed = swept,
            "session deleted: observer bindings dropped"
        );
    }
    let (d, id) = (deps.clone(), event.session_id.clone());
    tokio::spawn(async move { crate::child_report::child_gone(&d, &id).await });

    // First: whatever else fails, what a person typed here is erased.
    crate::private_form::forget(deps, &event.session_id).await;

    let cfg = deps.cfg().await;
    crate::filesystem_grants::purge(&deps.iii, &event.session_id, cfg.session_timeout_ms).await?;
    crate::budget::purge(deps, &event.session_id, cfg.session_timeout_ms).await?;
    crate::context_snapshot::delete(&deps.iii, &event.session_id, cfg.session_timeout_ms).await?;
    // Best-effort: a back-off or a log line left behind is harmless (nothing
    // reads a deleted conversation's back-off, and the log ring rotates the
    // line out), so a state error here must not skip the purges after it.
    if let Err(error) = crate::autocompact::forget_session(deps, &event.session_id).await {
        tracing::warn!(
            session_id = %event.session_id,
            %error,
            "session deleted: autocompact back-off and log not cleared"
        );
    }
    crate::ask_settlement::purge(deps, &event.session_id, cfg.session_timeout_ms).await?;
    crate::side_chat::delete_lock(deps, &event.session_id).await?;
    crate::usage_report::delete(&deps.iii, &event.session_id, cfg.session_timeout_ms).await?;
    crate::file_ledger::forget(deps, &event.session_id, cfg.session_timeout_ms).await?;
    deps.context_items.forget(&event.session_id);
    deps.context_widgets.forget(&event.session_id);
    crate::hooks::recall::purge(deps, &event.session_id).await;
    crate::background::forget(deps, &event.session_id).await;
    // Before the locks below: a message on its way holds its own lock and
    // waits for the chat's.
    crate::tell::held::forget(deps, &event.session_id).await?;
    // Last, so a failed purge above keeps the record for the handler's retry.
    // Under the step guards, as delete-session-tree's erase: a running step
    // writes back the record it holds when it ends, so delete after that write
    // rather than have it re-create the record.
    let _activity = deps.turn_activity.guard(&event.session_id).await;
    let _lock = deps.locks.guard(&event.session_id).await;
    let _topology = deps.topology.lock().await;
    crate::todo::delete(&deps.iii, &event.session_id, cfg.session_timeout_ms).await?;
    for row in
        crate::state::list_queued(&deps.iii, &event.session_id, cfg.session_timeout_ms).await?
    {
        crate::state::delete_queued(
            &deps.iii,
            &event.session_id,
            &row.id,
            cfg.session_timeout_ms,
        )
        .await?;
    }
    crate::ask_store::purge(deps, &event.session_id).await?;
    // After its cards: one still in the Needs-you index would be told of again.
    crate::notices::chat_deleted(deps, &event.session_id);
    crate::chat_key::end(deps, &event.session_id).await?;
    super::ext_turn::forget(deps, &event.session_id).await?;
    crate::state::delete_turn(&deps.iii, &event.session_id, cfg.session_timeout_ms).await?;
    // After the turn: while one can run, what judges its calls is there.
    crate::side_chat::consult::delete(deps, &event.session_id).await?;
    crate::limits::forget(deps, &event.session_id).await?;
    crate::said::forget(deps, &event.session_id).await?;
    Ok(SessionDeletedAck {
        ok: true,
        removed: swept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The target is called with the `Observed` envelope: the deleted
    /// session is its `output`.
    #[test]
    fn the_deleted_session_is_read_from_the_envelope() {
        let envelope = crate::observed::envelope(
            "session::on-deleted",
            serde_json::json!({ "session_id": "s-1", "deleted_at": 5 }),
        );
        let delivered: Delivered<SessionDeletedEvent> =
            serde_json::from_value(envelope).expect("the envelope parses");
        let event = delivered_event(delivered).expect("the envelope carries the event");
        assert_eq!(event.session_id, "s-1");
    }
}
