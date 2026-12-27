//! `harness::send_queued`: the person's "Send now" on one message that waits in the
//! queue. A running turn takes it in, past everything else that waits; an idle session
//! starts a turn with it. What else waits stays as it is, paused or not.
//!
//! A turn that can't take it (its harness has no `steer`, it refuses, or the message is a
//! command or starts a fresh session) goes on, and the message is the next one after it.
//! When the worker doesn't say whether it took the message, nobody sends it again by
//! itself ([`HeldFor::Unconfirmed`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{self, ExtTurnRecord, Offer};
use crate::functions::send::{MoveQueuedRequest, claim_parked, move_queued};
use crate::held_queue::{self, HeldFor, Release};
use crate::state::{QueuedMessage, delete_queued, list_queued, swap_queued};
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SendQueuedRequest {
    pub session_id: String,
    /// The queued row to send (its client-visible `entry_id`).
    pub entry_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sent {
    /// The running turn has it, or reads it at its next step.
    Joined,
    /// No turn ran: one starts with it.
    Started,
    /// The running turn can't take it: it goes first once that has ended.
    Next,
    /// The agent did not say whether it took it. It is held, so that it isn't sent twice.
    Unconfirmed,
    /// A stop came meanwhile: it is held.
    Held,
    /// It doesn't wait any more: the agent has it, or somebody took it back.
    Gone,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SendQueuedResponse {
    pub sent: Sent,
}

pub async fn handle(
    deps: &Deps,
    req: SendQueuedRequest,
) -> Result<SendQueuedResponse, HarnessError> {
    // Before anything is awaited, as a send's: a stop that comes later is about it.
    let asked_at = deps.cancels.tick(None);
    super::delete_session_tree::ensure_live(deps, &req.session_id).await?;
    let sent = send_now(deps, &req.session_id, &req.entry_id, asked_at).await?;
    Ok(SendQueuedResponse { sent })
}

async fn send_now(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    asked_at: i64,
) -> Result<Sent, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let foreign = ext_turn::get_record(deps, session_id).await?.is_some();
    if foreign {
        let _guard = deps.locks.guard(session_id).await;
        if let Some(record) = ext_turn::get_record(deps, session_id).await?
            && record.status == TurnStatus::Running
        {
            return into_running(deps, &record, entry_id, asked_at).await;
        }
    }
    let Some((row, claimed)) = claim_parked(deps, session_id, entry_id, timeout).await? else {
        return Ok(Sent::Gone);
    };
    drop(claimed);
    let running = !foreign && held_queue::runs(deps, session_id).await?;
    put_first(deps, session_id, entry_id).await?;
    let released =
        held_queue::resume_at(deps, session_id, Release::One(entry_id), asked_at).await?;
    if crate::state::is_queued_held(&deps.iii, session_id, &row.id, timeout).await? {
        return Ok(Sent::Held);
    }
    if !foreign && row.alone.is_none() {
        // As any message the person sends: it answers a question that is open.
        let now = AgentMessage::now_ms();
        crate::ask_store::note_message(deps, session_id, now, &text_of(&row)).await;
    }
    Ok(match (running, row.alone.is_some()) {
        (true, true) => Sent::Next,
        (true, false) => Sent::Joined,
        // Nothing to release: it was about to go by itself.
        (false, _) if foreign && released == 0 => Sent::Next,
        (false, _) => Sent::Started,
    })
}

/// Hands the message `entry_id` to the turn `record` that another harness runs. The caller
/// holds the session lock.
async fn into_running(
    deps: &Deps,
    record: &ExtTurnRecord,
    entry_id: &str,
    asked_at: i64,
) -> Result<Sent, HarnessError> {
    let session_id = record.session_id.as_str();
    let timeout = deps.cfg().await.session_timeout_ms;
    // Claimed until the worker has answered: an edit meanwhile would be told that it worked.
    let Some((row, claimed)) = claim_parked(deps, session_id, entry_id, timeout).await? else {
        return Ok(Sent::Gone);
    };
    let command = text_of(&row).starts_with(crate::delegation::COMMAND_PREFIXES);
    let takes = record.steer
        && !record.stopping
        && !command
        && row.alone.is_none()
        && !ext_turn::is_own_workers(&row);
    if takes {
        let offered =
            ext_turn::offer(deps, record, &row.message, entry_id, row.origin.as_ref()).await;
        match offered {
            Ok(Offer::Taken) => {
                // Left over, it would go out once more when the turn ends.
                if let Err(error) = delete_queued(&deps.iii, session_id, &row.id, timeout).await {
                    tracing::warn!(session_id, %error, "retrying queued message deletion after a steer");
                    delete_queued(&deps.iii, session_id, &row.id, timeout).await?;
                }
                drop(claimed);
                held_queue::announce(deps, std::slice::from_ref(&row)).await;
                return Ok(Sent::Joined);
            }
            Ok(Offer::Refused) => {}
            // Also an append that failed after the worker took it.
            Ok(Offer::Unanswered) | Err(_) => {
                drop(claimed);
                let held = held_queue::hold(deps, vec![row], HeldFor::Unconfirmed).await?;
                held_queue::announce(deps, &held).await;
                return Ok(Sent::Unconfirmed);
            }
        }
    }
    drop(claimed);
    put_first(deps, session_id, entry_id).await?;
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    let Some(row) = rows.into_iter().find(|row| row.entry_id == entry_id) else {
        return Ok(Sent::Gone);
    };
    // It waits for the end of the turn, and keeps nothing else from joining that.
    let next = QueuedMessage {
        held: false,
        after_turn: row.alone.is_none(),
        written_at: Some(asked_at),
        ..row.clone()
    };
    if !swap_queued(&deps.iii, &row, Some(&next), timeout).await? {
        return Ok(Sent::Gone);
    }
    let released = std::slice::from_ref(&next);
    held_queue::announce(deps, released).await;
    match held_queue::held_by_a_stop(deps, session_id, asked_at, released).await? {
        true => Ok(Sent::Held),
        false => Ok(Sent::Next),
    }
}

/// Moves the message before all others that wait.
async fn put_first(deps: &Deps, session_id: &str, entry_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    let Some(first) = rows.first().filter(|row| row.entry_id != entry_id) else {
        return Ok(());
    };
    let request = MoveQueuedRequest {
        session_id: session_id.to_string(),
        entry_id: entry_id.to_string(),
        before_entry_id: Some(first.entry_id.clone()),
    };
    move_queued(deps, request).await.map(|_| ())
}

fn text_of(row: &QueuedMessage) -> String {
    match &row.message {
        AgentMessage::User(user) => ContentBlock::join_text(&user.content),
        _ => String::new(),
    }
}
