//! A conversation whose agent refuses every message, because its window is
//! full and it doesn't compact by itself: before the next message the harness
//! sends the agent's own `/compact`, and the message waits behind it. Not at
//! once: the failed turn stays the last one until somebody goes on, for
//! whoever reads how it ended. The refused message is not sent again; its turn
//! may have changed something before.

use super::{ExtTurnRecord, append_user, launch, settle};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{ForeignTarget, Route, resolve_route};
use crate::state::QueuedMessage;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

/// What a worker reports for such a turn. Not for a failure that may pass by
/// itself.
pub(crate) const WINDOW_FULL_CODE: &str = "llm.context_overflow";

pub(crate) fn is_compact(message: &AgentMessage) -> bool {
    crate::compaction::parse_message(message).is_some()
}

/// Whether `last` ended on the full window of the model that runs next (`model`;
/// `None`: the same), and not as a `/compact`: that one starts no other. One that
/// can't be read may be that.
async fn refused(deps: &Deps, last: &ExtTurnRecord, model: Option<&str>) -> bool {
    let full = last
        .failure
        .as_ref()
        .is_some_and(|failure| failure.code == WINDOW_FULL_CODE);
    if last.status != TurnStatus::Failed || !full {
        return false;
    }
    // Another model may have room for all of it.
    if model.is_some() && model != last.model.as_deref() {
        return false;
    }
    // A sub-agent takes no command, and a conversation with limits takes one
    // from a person only.
    if last.parent_session_id.is_some() || last.limits.is_some() {
        return false;
    }
    let Some(entry_id) = last.user_entry_id.as_deref() else {
        return true;
    };
    let session = deps.session().await;
    matches!(
        session.message(&last.session_id, entry_id).await,
        Ok(Some(message)) if !is_compact(&message)
    )
}

/// Start `/compact` in `target` when `last` needs it. Best effort: when it
/// does not start, the new message meets the full window itself. True when it
/// was tried, so the session has a newer turn.
pub(super) async fn compact_before_next(
    deps: &Deps,
    target: &ForeignTarget,
    last: &ExtTurnRecord,
    model: Option<&str>,
) -> bool {
    if !target.compact || !refused(deps, last, model).await {
        return false;
    }
    match start(deps, target, last).await {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(session_id = %last.session_id, %error, "could not compact a full conversation");
            false
        }
    }
}

/// [`compact_before_next`] for the messages that wait when `finished` ends:
/// those to start now, none while the `/compact` runs.
pub(super) async fn compact_before_queue(
    deps: &Deps,
    finished: &ExtTurnRecord,
    queued: Vec<QueuedMessage>,
) -> Vec<QueuedMessage> {
    let Some(next) = queued.first().filter(|next| !is_compact(&next.message)) else {
        return queued;
    };
    let model = next
        .turn_opts
        .as_ref()
        .and_then(|opts| opts.model.as_deref());
    if !refused(deps, finished, model).await {
        return queued;
    }
    // Whether it takes `/compact` is not in its record.
    let target = match resolve_route(deps, None, Some(&finished.session_id)).await {
        Ok((Route::Foreign(target), _)) if target.compact => target,
        _ => return queued,
    };
    match start(deps, &target, finished).await {
        Ok(next) => next,
        Err(error) => {
            tracing::warn!(session_id = %finished.session_id, %error, "could not compact a full conversation");
            queued
        }
    }
}

/// The messages to start now: none while it runs, the queue when the worker
/// didn't take it.
async fn start(
    deps: &Deps,
    target: &ForeignTarget,
    last: &ExtTurnRecord,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let session_id = last.session_id.as_str();
    let command =
        crate::functions::send::normalize_message(crate::compaction::COMMAND.to_string().into())?;
    // One per failed turn.
    let entry_id = format!("e_{}_compact", last.turn_id);
    append_user(deps, session_id, &command, &entry_id, None).await?;
    let message = Some((&command, entry_id.as_str()));
    let (turn_id, refused) = launch(deps, target, session_id, message, last.opts()).await?;
    tracing::info!(session_id, failed = %last.turn_id, %turn_id, "the conversation is full: compacting it before the next message");
    let Some(end) = refused else {
        return Ok(Vec::new());
    };
    let ended = settle(deps, session_id, &turn_id, end).await?;
    Ok(ended.map_or_else(Vec::new, |(_, queued)| queued))
}
