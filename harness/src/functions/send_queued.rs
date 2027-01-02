//! `harness::send_queued`: the person's "Send now" on one message that waits in the
//! queue. A running turn takes it in, past everything else that waits; an idle session
//! starts a turn with it. What else waits stays as it is, paused or not.
//!
//! A `/compact` starts nothing and joins nothing: it runs at once, beside the turn.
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
use crate::locks::LockGuard;
use crate::state::{QueuedMessage, claim_queued, delete_queued, enqueue_message, list_queued};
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
    /// No turn ran: one starts with it. Or it is a `/compact`, which runs beside the turn.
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
    let sent_at = AgentMessage::now_ms();
    let session_id = req.session_id.as_str();
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    // A chat nobody may write in takes no message, as with a send and Resume.
    if let Some(stored) = deps.session().await.stored(session_id).await? {
        super::send::ensure_writable(&stored.metadata, session_id)?;
    }
    let foreign = ext_turn::get_record(deps, session_id).await?.is_some();
    if foreign {
        let _guard = deps.locks.guard(session_id).await;
        // One the agent took, whose row was left over.
        held_queue::drop_taken(deps, session_id).await?;
        if let Some(record) = ext_turn::get_record(deps, session_id).await?
            && record.status == TurnStatus::Running
        {
            let sent = into_running(deps, &record, &req.entry_id, asked_at).await?;
            return Ok(SendQueuedResponse { sent });
        }
    }
    let Some((row, claimed)) = claim(deps, session_id, &req.entry_id, foreign).await? else {
        return Ok(SendQueuedResponse { sent: Sent::Gone });
    };
    if row.alone.is_some_and(|alone| alone.compact) {
        if deps.compactions.is_running(session_id) {
            // It stays as it was: two at once would leave this one undone.
            let sent = if row.held { Sent::Held } else { Sent::Next };
            return Ok(SendQueuedResponse { sent });
        }
        let ready = crate::compact_command::begin_queued(deps, &row).await?;
        drop(claimed);
        held_queue::announce(deps, std::slice::from_ref(&row)).await;
        if let Some(ready) = ready {
            crate::compact_command::run_later(deps, session_id, ready);
        }
        return Ok(SendQueuedResponse {
            sent: Sent::Started,
        });
    }
    drop(claimed);
    let sent = release_one(deps, &row, foreign, asked_at).await?;
    let written = row.written_at.is_some() && row.voice.is_none();
    if !foreign && written && matches!(sent, Sent::Joined | Sent::Started) {
        // As any message the person writes: it answers a question that was open. Words said
        // aloud never do, nor does what somebody else wrote.
        crate::ask_store::note_message(deps, session_id, sent_at, &text_of(&row)).await;
    }
    Ok(SendQueuedResponse { sent })
}

/// Lets `row` go, alone: a turn of iii's own loop reads it at its next step, an idle
/// session starts one.
async fn release_one(
    deps: &Deps,
    row: &QueuedMessage,
    foreign: bool,
    asked_at: i64,
) -> Result<Sent, HarnessError> {
    let (session_id, entry_id) = (row.session_id.as_str(), row.entry_id.as_str());
    let timeout = deps.cfg().await.session_timeout_ms;
    let running = !foreign && held_queue::runs(deps, session_id).await?;
    put_first(deps, session_id, entry_id).await?;
    let released =
        held_queue::resume_at(deps, session_id, Release::One(entry_id), asked_at).await?;
    if released == 0 && !running {
        // It was free to go, and nothing started it.
        let _guard = deps.locks.guard(session_id).await;
        match foreign {
            true => ext_turn::start_idle(deps, session_id, Some(asked_at)).await?,
            false => crate::turn_loop::alone::start_waiting(deps, session_id, true).await?,
        }
    }
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    let left = rows.iter().find(|left| left.entry_id == entry_id);
    Ok(match left {
        Some(left) if deps.ext_turns.asked_unknowing(left, asked_at) => Sent::Unconfirmed,
        Some(left) if left.held => Sent::Held,
        Some(_) if running && row.alone.is_none() => Sent::Joined,
        Some(_) => Sent::Next,
        None if running => Sent::Joined,
        None => Sent::Started,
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
    // Claimed until it is settled what became of it: a Stop or an edit waits for that.
    let Some((row, claimed)) = claim(deps, session_id, entry_id, true).await? else {
        return Ok(Sent::Gone);
    };
    if deps.ext_turns.asked_unknowing(&row, asked_at) {
        return Ok(Sent::Unconfirmed);
    }
    let command = text_of(&row).starts_with(crate::delegation::COMMAND_PREFIXES);
    let takes = ext_turn::takes_messages(record)
        && !command
        && row.alone.is_none()
        // Words said aloud are for a turn of their own, never typed into this one.
        && row.voice.is_none()
        && !ext_turn::is_own_workers(&row);
    if takes {
        // As for a send that joins the turn: never to an agent that nothing holds to the
        // conversation's limits any more. The message waits on as it did.
        let (route, _) = super::harnesses::resolve_route(deps, None, Some(session_id)).await?;
        if let super::harnesses::Route::Foreign(target) = route {
            ext_turn::refuse_unheld(deps, &target, record.limits.as_ref()).await?;
        }
        // Noted before the worker gets it. Whatever cuts this short, the message is not
        // sent again by itself.
        let unconfirmed = QueuedMessage {
            held: true,
            held_for: Some(HeldFor::Unconfirmed),
            ..row.clone()
        };
        enqueue_message(&deps.iii, &unconfirmed, timeout).await?;
        let offered = ext_turn::offer(
            deps,
            record,
            &row.message,
            entry_id,
            ext_turn::Marks {
                origin: row.origin.as_ref(),
                sender: row.sender.as_ref(),
                at_once: false,
            },
            row.turn_opts.as_ref().is_some_and(|opts| opts.person),
            Some(asked_at),
        )
        .await;
        match offered {
            Ok(Offer::Taken) => {
                // Left over it stays held, and Resume finds it in the transcript.
                if let Err(error) = delete_queued(&deps.iii, session_id, &row.id, timeout).await {
                    tracing::warn!(session_id, %error, "a message that was sent is still in the queue");
                }
                drop(claimed);
                held_queue::announce(deps, std::slice::from_ref(&row)).await;
                return Ok(Sent::Joined);
            }
            Ok(Offer::Refused) => {}
            // Also an append that failed after the worker took it.
            Ok(Offer::Unanswered) | Err(_) => {
                drop(claimed);
                held_queue::announce(deps, &[unconfirmed]).await;
                return Ok(Sent::Unconfirmed);
            }
        }
    }
    // It waits for the end of the turn, and keeps nothing else from joining that. Words said
    // aloud wait as they did: they are given back when something else is to be waited for.
    // As at any release, only the person's own keeps a stamp, and what stands alone.
    let stamped = row.written_at.is_some() || row.alone.is_some();
    let next = QueuedMessage {
        held: false,
        held_for: held_queue::left_behind(row.held_for),
        after_turn: row.alone.is_none() && row.voice.is_none(),
        written_at: stamped.then_some(asked_at),
        ..row.clone()
    };
    enqueue_message(&deps.iii, &next, timeout).await?;
    drop(claimed);
    put_first(deps, session_id, entry_id).await?;
    let released = std::slice::from_ref(&next);
    held_queue::announce(deps, released).await;
    match held_queue::held_by_a_stop(deps, session_id, asked_at, released).await? {
        true => Ok(Sent::Held),
        false => Ok(Sent::Next),
    }
}

/// The waiting message, locked. `None` once it has left the queue: one that only changed
/// in between is looked at again. In iii's own loop one that stands in the transcript has
/// left it: the next turn reads it there. Another harness gets messages one by one, and one
/// written for a turn that never started was not given to it.
pub(super) async fn claim(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    foreign: bool,
) -> Result<Option<(QueuedMessage, LockGuard)>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    for _ in 0..3 {
        let rows = list_queued(&deps.iii, session_id, timeout).await?;
        let Some(row) = rows.into_iter().find(|row| row.entry_id == entry_id) else {
            break;
        };
        if !foreign {
            if let Some(claimed) = claim_parked(deps, session_id, entry_id, timeout).await? {
                return Ok(Some(claimed));
            }
        } else if let Some(guard) = claim_queued(&deps.iii, &row, timeout).await? {
            return Ok(Some((row, guard)));
        }
    }
    Ok(None)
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
