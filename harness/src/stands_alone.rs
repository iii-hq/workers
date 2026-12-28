//! Queued messages that stand alone: `/clear`, or a message that wants a fresh session.
//!
//! A queued message normally joins the running turn, or the turn that follows it, with
//! everything else that waits. One that starts a fresh session ([`crate::fresh`]) can't:
//! what stands before it belongs to the old session, what stands behind it to the new
//! one. So no turn reads past it. When the turn before it has ended, the fresh session
//! starts, and only then does the queue go on. The answer to a card is for the session
//! that asked, so it goes before ([`place_of_answer`]).
//!
//! It is held like any other message, and one held message before it is enough: the
//! queue waits for the person as a whole. When a fresh session is refused (a card is
//! open, say), it is held with all that stands behind it, and the chat says why.

use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::ForeignTarget;
use crate::state::{QueuedMessage, claim_queued, delete_queued, enqueue_message, list_queued};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Alone {
    /// The agent starts a fresh session before it reads the message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh_session: bool,
    /// Only the command (`/clear`): no turn follows from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub command: bool,
}

impl Alone {
    /// A bare `/clear`.
    pub const CLEAR: Alone = Alone {
        fresh_session: true,
        command: true,
    };
}

/// What of the queue `rows` goes on without the person, in order: not the held ones, and
/// nothing from a message that stands alone on when a held one stands before it.
pub(crate) fn due(rows: Vec<QueuedMessage>) -> Vec<QueuedMessage> {
    let mut held = false;
    let mut due = Vec::new();
    for row in rows {
        if row.held {
            held = true;
        } else if held && row.alone.is_some() {
            break;
        } else {
            due.push(row);
        }
    }
    due
}

/// What one turn may read of the queue `rows`: up to the first that stands alone.
pub(crate) fn readable(rows: Vec<QueuedMessage>) -> Vec<QueuedMessage> {
    let mut rows = due(rows);
    let end = rows.iter().position(|row| row.alone.is_some());
    rows.truncate(end.unwrap_or(rows.len()));
    rows
}

/// Whether the next message of the session's queue stands alone.
pub(crate) async fn is_next(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = due(list_queued(&deps.iii, session_id, timeout).await?);
    Ok(rows.first().is_some_and(|row| row.alone.is_some()))
}

/// Whether the queue goes on with a turn, not only with bare commands. Unreadable counts
/// as no: an end told early does less harm than one nobody hears of.
pub(crate) async fn is_followed(deps: &Deps, session_id: &str) -> bool {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await;
    let is_command = |row: &QueuedMessage| row.alone.is_some_and(|alone| alone.command);
    due(rows.unwrap_or_default())
        .iter()
        .any(|row| !is_command(row))
}

/// Whether a message that stands alone waits to go on by itself: what comes now waits
/// behind it, also when no person sent it.
pub(crate) fn waits<'a>(
    deps: &'a Deps,
    session_id: &'a str,
) -> BoxFuture<'a, Result<bool, HarnessError>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let rows = due(list_queued(&deps.iii, session_id, timeout).await?);
        Ok(rows.iter().any(|row| row.alone.is_some()))
    })
}

/// The first message of the queue that stands alone, held or not. An unreadable queue
/// answers none, as [`crate::held_queue::going_along`] does.
async fn first(deps: &Deps, session_id: &str) -> Option<QueuedMessage> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await.ok()?;
    rows.into_iter().find(|row| row.alone.is_some())
}

/// Whether any message of the queue stands alone, held or not.
pub(crate) fn is_among<'a>(deps: &'a Deps, session_id: &'a str) -> BoxFuture<'a, bool> {
    Box::pin(async move { first(deps, session_id).await.is_some() })
}

/// The place in the queue (`queued_at`) of the answer to a card: before the first message
/// that stands alone, because it is for the session that asked. `None` for any other
/// message, and when nothing stands alone. `person`: they typed it.
pub(crate) fn place_of_answer<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_id: Option<&'a str>,
    person: bool,
) -> BoxFuture<'a, Option<i64>> {
    Box::pin(async move {
        let first = first(deps, session_id).await?;
        let answers = crate::ask_store::is_answer(deps, session_id, entry_id, person).await;
        answers.then_some(first.queued_at - 1)
    })
}

/// Looks at the queue again once the step that runs is over: a turn that is just ending
/// can have looked at it before the message was there. `foreign`: another harness runs
/// the chat.
pub(crate) fn go_on_later(deps: &Deps, session_id: &str, foreign: bool) {
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        let _guard = deps.locks.guard(&session_id).await;
        let gone_on = match foreign {
            true => crate::functions::ext_turn::start_idle(&deps, &session_id, None).await,
            false => crate::turn_loop::alone::start_waiting(&deps, &session_id).await,
        };
        if let Err(error) = gone_on {
            tracing::warn!(%session_id, %error, "could not go on with a queue that has a fresh session in it");
        }
    });
}

/// Holds the message that stands alone and is next, with all behind it: a Stop took back
/// the turn it was to follow.
pub(crate) async fn hold_next(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = due(list_queued(&deps.iii, session_id, timeout).await?);
    match rows.first().filter(|row| row.alone.is_some()) {
        Some(row) => crate::held_queue::hold_from(deps, row).await,
        None => Ok(()),
    }
}

/// Starts the fresh session `row` asks for and takes the mark, or the whole command, off
/// the queue: what is left is an ordinary message. `target` as in [`crate::fresh::begin`],
/// and the caller holds the session's lock. `false`: refused, said in the chat, and held.
/// Safe to run again for the same row.
pub(crate) async fn begin(
    deps: &Deps,
    target: Option<&ForeignTarget>,
    row: &QueuedMessage,
) -> Result<bool, HarnessError> {
    let session_id = row.session_id.as_str();
    let timeout = deps.cfg().await.session_timeout_ms;
    let alone = row.alone.unwrap_or_default();
    // Until it is done: an edit or a removal meanwhile would be told that it worked.
    let Some(claimed) = claim_queued(&deps.iii, row, timeout).await? else {
        // Taken back, edited or moved: the caller reads the queue again.
        return Ok(true);
    };
    if alone.fresh_session
        && let Err(error) = begin_fresh(deps, target, row, alone.command).await
    {
        drop(claimed);
        crate::held_queue::hold_from(deps, row).await?;
        // A release stamps it anew, so each try has its own number.
        let attempt = row.written_at.unwrap_or(row.queued_at);
        crate::fresh::say_refused(deps, session_id, &row.entry_id, attempt, &error).await?;
        return Ok(false);
    }
    if alone.command {
        delete_queued(&deps.iii, session_id, &row.id, timeout).await?;
    } else {
        let left = QueuedMessage {
            alone: None,
            ..row.clone()
        };
        enqueue_message(&deps.iii, &left, timeout).await?;
    }
    drop(claimed);
    crate::held_queue::announce(deps, std::slice::from_ref(row)).await;
    Ok(true)
}

async fn begin_fresh(
    deps: &Deps,
    target: Option<&ForeignTarget>,
    row: &QueuedMessage,
    command: bool,
) -> Result<bool, HarnessError> {
    let session_id = row.session_id.as_str();
    let refuse =
        |reason: &str, message: &str| Err(crate::fresh::refused(session_id, reason, message));
    let _clearing = deps.clearing.enter(session_id);
    // A message on its way into the transcript would land above the line.
    if deps.arriving.contains(session_id) {
        return refuse(
            "turn_running",
            "A message arrived just as the fresh session was to start, so it waits.",
        );
    }
    let Some(_compacting) = deps.compactions.begin(session_id, &row.entry_id) else {
        return refuse(
            "compacting",
            "This chat was being compacted when the fresh session was to start, so it waits.",
        );
    };
    crate::fresh::begin(deps, session_id, target, &row.entry_id, command).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, held: bool, alone: bool) -> QueuedMessage {
        serde_json::from_value(serde_json::json!({
            "id": id, "session_id": "s", "entry_id": id, "queued_at": 1, "held": held,
            "message": { "role": "user", "content": [], "timestamp": 1 },
            "alone": alone.then_some(Alone::CLEAR),
        }))
        .unwrap()
    }

    fn ids(rows: Vec<QueuedMessage>) -> Vec<String> {
        rows.into_iter().map(|row| row.id).collect()
    }

    // Prevents: a message written for the new session read in the old one.
    #[test]
    fn a_turn_reads_up_to_what_stands_alone() {
        let queue = || {
            vec![
                row("a", false, false),
                row("clear", false, true),
                row("b", false, false),
            ]
        };
        assert_eq!(ids(readable(queue())), ["a"]);
        assert_eq!(ids(due(queue())), ["a", "clear", "b"]);
        assert!(ids(readable(queue().split_off(1))).is_empty());
    }

    // Prevents: `/clear` in a paused queue running ahead of what waits before it.
    #[test]
    fn a_held_message_before_it_holds_it_too() {
        let queue = vec![
            row("held", true, false),
            row("a", false, false),
            row("clear", false, true),
            row("b", false, false),
        ];
        assert_eq!(ids(due(queue)), ["a"]);
    }

    // Prevents: a held `/clear` stopping what comes in after it.
    #[test]
    fn a_held_one_is_passed_over() {
        let queue = vec![row("clear", true, true), row("a", false, false)];
        assert_eq!(ids(readable(queue)), ["a"]);
    }
}
