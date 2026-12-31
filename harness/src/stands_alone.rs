//! Queued messages that stand alone: `/clear`, a message that wants a fresh session, or
//! `/compact`.
//!
//! A queued message normally joins the running turn, or the turn that follows it, with
//! everything else that waits. One that starts a fresh session ([`crate::fresh`]) can't:
//! what stands before it belongs to the old session, what stands behind it to the new
//! one. So no turn reads past it. When the turn before it has ended, the fresh session
//! starts, and only then does the queue go on. The answer to a card is for the session
//! that asked, so it goes before ([`place_of_answer`]).
//!
//! `/compact` in the same way: what stands behind it was written to be read after it, so
//! the queue goes on when the compaction is over ([`crate::compact_command`]).
//!
//! It is held like any other message, and one held message before it is enough: the
//! queue waits for the person as a whole. When a fresh session is refused (a card is
//! open, say), it is held with all that stands behind it, and the chat says why.
//!
//! A message that only waits for the turn to end ([`QueuedMessage::after_turn`]) gets a
//! turn of its own in the same way, but nothing waits behind it: what joins the running
//! turn passes it. It isn't due while the last turn's question is open, which it would
//! answer.

use std::collections::BTreeMap;

use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::ForeignTarget;
use crate::state::{QueuedMessage, claim_queued, delete_queued, enqueue_message, list_queued};
use crate::types::model::ThinkingLevel;
use crate::types::turn::{FunctionPolicy, TurnOptions};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Alone {
    /// The agent starts a fresh session before it reads the message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh_session: bool,
    /// The conversation is compacted ([`crate::compact_command`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compact: bool,
    /// With `compact`: also when the conversation still fits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub force: bool,
    /// Only the command (`/clear`, `/compact`): no turn follows from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub command: bool,
}

impl Alone {
    /// A bare `/clear`.
    pub const CLEAR: Alone = Alone {
        fresh_session: true,
        compact: false,
        force: false,
        command: true,
    };

    /// A `/compact`, with or without words on what to keep.
    pub const COMPACT: Alone = Alone {
        fresh_session: false,
        compact: true,
        force: false,
        command: true,
    };
}

/// What the send of a message that waits for the turn to end picked for its own turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Picks {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

impl Picks {
    pub(crate) fn of(options: &TurnOptions) -> Self {
        Self {
            model: options.model.clone(),
            provider: options.provider.clone(),
            thinking_level: options.thinking_level,
            provider_options: options.provider_options.clone(),
            functions: options.functions.clone(),
            metadata: options.metadata.clone(),
        }
    }

    /// The model of the turn that starts with the message, and its effort.
    pub(crate) fn put_model(&self, options: &mut TurnOptions) {
        options.model = self.model.clone();
        options.provider = self.provider.clone();
        options.thinking_level = self.thinking_level;
        options.provider_options = self.provider_options.clone();
    }

    /// The turn that starts with the message takes them, `options` being those of the turn
    /// before it: its folder, and what holds the session, are not theirs to undo.
    pub(crate) fn apply(&self, options: &mut TurnOptions) {
        let prior = options.clone();
        self.put_model(options);
        options.functions = self.functions.clone();
        options.metadata = self.metadata.clone();
        // Sent before the chat was held to another folder: that one stays.
        if let Some(hold) = prior.hold()
            && options
                .filesystem_root()
                .is_some_and(|root| !hold.may_move_to(root))
        {
            options.take_folder_of(&prior);
        }
        crate::functions::send::keep_place(options, &prior);
    }
}

/// Whether `row` waits for the end of the turn before it: it stands alone, or its sender
/// asked for a turn of its own.
pub(crate) fn has_own_turn(row: &QueuedMessage) -> bool {
    row.alone.is_some() || row.after_turn
}

/// What of the queue `rows` goes on without the person, in order: not the held ones, and
/// nothing from a message that stands alone on when a held one stands before it
/// ([`crate::held_queue::holds_up`]).
pub(crate) fn due(rows: Vec<QueuedMessage>) -> Vec<QueuedMessage> {
    let mut held = false;
    let mut due = Vec::new();
    for row in rows {
        if row.held {
            held |= crate::held_queue::holds_up(&row);
        } else if held && row.alone.is_some() {
            break;
        } else {
            due.push(row);
        }
    }
    due
}

/// What of the session's queue is [`due`] now. While the question its last turn ended on
/// is open, nothing that waits for a turn's end is, nor what stands alone behind it.
pub(crate) async fn list_due(
    deps: &Deps,
    session_id: &str,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = due(list_queued(&deps.iii, session_id, timeout).await?);
    if !rows.iter().any(|row| row.after_turn)
        || !crate::ask_store::holds_the_queue(deps, session_id).await
    {
        return Ok(rows);
    }
    Ok(behind_a_question(rows))
}

fn behind_a_question(rows: Vec<QueuedMessage>) -> Vec<QueuedMessage> {
    let mut passed = false;
    let mut due = Vec::new();
    for row in rows {
        if row.after_turn {
            passed = true;
        } else if passed && row.alone.is_some() {
            break;
        } else {
            due.push(row);
        }
    }
    due
}

/// What one turn may read of the queue `rows`: up to the first that stands alone, without
/// what waits for its end.
pub(crate) fn readable(rows: Vec<QueuedMessage>) -> Vec<QueuedMessage> {
    let mut rows = due(rows);
    let end = rows.iter().position(|row| row.alone.is_some());
    rows.truncate(end.unwrap_or(rows.len()));
    rows.retain(|row| !row.after_turn);
    rows
}

/// Whether the next message of the session's queue has a turn of its own.
pub(crate) async fn is_next(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let rows = list_due(deps, session_id).await?;
    Ok(rows.first().is_some_and(has_own_turn))
}

/// Whether the next message of the session's queue is a `/compact`. An unreadable queue
/// answers no.
pub(crate) async fn is_compaction_next(deps: &Deps, session_id: &str) -> bool {
    let rows = list_due(deps, session_id).await.unwrap_or_default();
    rows.first()
        .is_some_and(|row| row.alone.is_some_and(|alone| alone.compact))
}

/// Whether the queue goes on with a turn, not only with bare commands, nor while it waits
/// for an open question ([`list_due`]). Unreadable counts as no: an end told early does less
/// harm than one nobody hears of.
pub(crate) async fn is_followed(deps: &Deps, session_id: &str) -> bool {
    let is_command = |row: &QueuedMessage| row.alone.is_some_and(|alone| alone.command);
    let rows = list_due(deps, session_id).await.unwrap_or_default();
    rows.iter().any(|row| !is_command(row))
}

/// Whether a message with a turn of its own waits to go on by itself: in an idle session
/// what comes now waits behind it, also when no person sent it.
pub(crate) fn waits<'a>(
    deps: &'a Deps,
    session_id: &'a str,
) -> BoxFuture<'a, Result<bool, HarnessError>> {
    Box::pin(async move {
        let rows = list_due(deps, session_id).await?;
        Ok(rows.iter().any(has_own_turn))
    })
}

/// The first message of the queue that stands alone, held or not. An unreadable queue
/// answers none, as [`crate::held_queue::going_along`] does.
async fn first(deps: &Deps, session_id: &str) -> Option<QueuedMessage> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await.ok()?;
    rows.into_iter().find(|row| row.alone.is_some())
}

/// Whether any message of the queue has a turn of its own, held or not. An unreadable
/// queue answers no, as in [`first`].
pub(crate) fn is_among<'a>(deps: &'a Deps, session_id: &'a str) -> BoxFuture<'a, bool> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let rows = list_queued(&deps.iii, session_id, timeout).await;
        rows.unwrap_or_default().iter().any(has_own_turn)
    })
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
            false => crate::turn_loop::alone::start_waiting(&deps, &session_id, false).await,
        };
        if let Err(error) = gone_on {
            tracing::warn!(%session_id, %error, "could not go on with the queue");
            // Nothing else starts it: the person sees it paused, and has Resume.
            let held = match foreign {
                true => crate::functions::ext_turn::hold_waiting(&deps, &session_id).await,
                false => hold_idle(&deps, &session_id).await,
            };
            if let Err(error) = held {
                tracing::warn!(%session_id, %error, "messages wait that nothing starts");
            }
        }
    });
}

/// [`hold_next`], unless a turn of iii's own loop runs: that one goes on with the queue.
async fn hold_idle(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    match crate::held_queue::runs(deps, session_id).await? {
        true => Ok(()),
        false => hold_next(deps, session_id).await,
    }
}

/// After a question of `session_id` settled: goes on with a message that waited for that.
/// An answer has started a turn by then, whose end does it.
pub(crate) async fn go_on_behind_question(deps: &Deps, session_id: &str) {
    let timeout = deps.cfg().await.session_timeout_ms;
    let waits = match list_queued(&deps.iii, session_id, timeout).await {
        Ok(rows) => rows.iter().any(|row| row.after_turn && !row.held),
        // Looked at again under the lock.
        Err(_) => true,
    };
    if !waits {
        return;
    }
    match crate::functions::ext_turn::get_record(deps, session_id).await {
        Ok(record) => go_on_later(deps, session_id, record.is_some()),
        Err(error) => {
            tracing::warn!(session_id, %error, "could not go on with the queue behind a question");
        }
    }
}

/// Holds the message that has a turn of its own and is next, with all behind it: a Stop
/// took back the turn it was to follow.
pub(crate) async fn hold_next(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = due(list_queued(&deps.iii, session_id, timeout).await?);
    match rows.first().filter(|row| has_own_turn(row)) {
        Some(row) => crate::held_queue::hold_from(deps, row).await,
        None => Ok(()),
    }
}

/// What became of a message that stands alone when its turn came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Began {
    /// It did its part, or somebody else took it: the queue goes on.
    Done,
    /// Refused, said in the chat, and held.
    Held,
    /// The conversation is being compacted, and the queue goes on after that.
    Compacting,
}

/// Starts the fresh session or the compaction `row` asks for and takes the mark, or the
/// whole command, off the queue: what is left is an ordinary message. `target` as in
/// [`crate::fresh::begin`], and the caller holds the session's lock. Safe to run again for
/// the same row.
pub(crate) async fn begin(
    deps: &Deps,
    target: Option<&ForeignTarget>,
    row: &QueuedMessage,
) -> Result<Began, HarnessError> {
    let session_id = row.session_id.as_str();
    let timeout = deps.cfg().await.session_timeout_ms;
    let alone = row.alone.unwrap_or_default();
    // Until it is done: an edit or a removal meanwhile would be told that it worked.
    let Some(claimed) = claim_queued(&deps.iii, row, timeout).await? else {
        // Taken back, edited or moved: the caller reads the queue again.
        return Ok(Began::Done);
    };
    if alone.compact && deps.compactions.is_running(session_id) {
        // Not a person's: those are waited for.
        drop(claimed);
        crate::compact_command::hold_back(deps, row).await?;
        return Ok(Began::Held);
    }
    if alone.compact {
        let ready = crate::compact_command::begin_queued(deps, row).await?;
        drop(claimed);
        crate::held_queue::announce(deps, std::slice::from_ref(row)).await;
        return Ok(match ready {
            Some(ready) => {
                crate::compact_command::run_later(deps, session_id, ready);
                Began::Compacting
            }
            None => Began::Done,
        });
    }
    if alone.fresh_session
        && let Err(error) = begin_fresh(deps, target, row, alone.command).await
    {
        drop(claimed);
        crate::held_queue::hold_from(deps, row).await?;
        // A release stamps it anew, so each try has its own number.
        let attempt = row.written_at.unwrap_or(row.queued_at);
        crate::fresh::say_refused(deps, session_id, &row.entry_id, attempt, &error).await?;
        return Ok(Began::Held);
    }
    if alone.command {
        delete_queued(&deps.iii, session_id, &row.id, timeout).await?;
    } else {
        let left = QueuedMessage {
            alone: None,
            after_turn: false,
            ..row.clone()
        };
        enqueue_message(&deps.iii, &left, timeout).await?;
    }
    drop(claimed);
    crate::held_queue::announce(deps, std::slice::from_ref(row)).await;
    Ok(Began::Done)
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

    // Prevents: `/clear` and what is written after it stuck behind a message that only the
    // person can send again, in a chat that says nothing of it.
    #[test]
    fn one_the_agent_may_have_holds_nothing_up() {
        let unconfirmed = QueuedMessage {
            held_for: Some(crate::held_queue::HeldFor::Unconfirmed),
            ..row("unconfirmed", true, false)
        };
        let queue = vec![
            unconfirmed,
            row("clear", false, true),
            row("b", false, false),
        ];
        assert_eq!(ids(due(queue)), ["clear", "b"]);
    }

    // Prevents: a held `/clear` stopping what comes in after it.
    #[test]
    fn a_held_one_is_passed_over() {
        let queue = vec![row("clear", true, true), row("a", false, false)];
        assert_eq!(ids(readable(queue)), ["a"]);
    }
}
