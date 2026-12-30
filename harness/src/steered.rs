//! The messages sent into a running turn, and whether its agent has read them.
//!
//! A worker that takes such a message (`<namespace>::harness::steer`) has it, but the agent
//! reads it only between two steps. A worker that can tell when answers `confirms_read: true`
//! and names the message in `harness::turn::report { read }` once the agent has it. Of any
//! other worker nothing is claimed.
//!
//! In iii's own loop a message is in the transcript once the turn reads it, and in the queue
//! until then: it is noted as read when the turn takes it in ([`read_by_turn`]).
//!
//! What the turn and the status run hands out its own box: they stand deep in the stack.

use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::send::DeliveryChannel;
use crate::state::QueuedMessage;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

/// Closed to other workers.
pub(crate) const SCOPE: &str = "harness_steered";

/// The newest ones of a session; older ones lose their mark in the chat.
const MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Row {
    entry_id: String,
    /// The turn it was sent into.
    turn_id: String,
    /// Absent when the worker does not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read: Option<bool>,
    /// The worker says that the agent never got it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    lost: bool,
    /// The worker can have it and nobody knows, and the chat does not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    given: Option<Given>,
}

/// A message as the worker was given it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Given {
    pub message: AgentMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Value>,
}

/// A message sent into a running turn, as `harness::status` tells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SteeredMessage {
    /// Its transcript entry.
    pub entry_id: String,
    pub state: SteeredState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SteeredState {
    /// The turn's worker has it, and does not tell when the agent reads it.
    Joined,
    /// The agent has not read it yet.
    Waiting,
    /// The agent has read it.
    Read,
    /// The turn ended before the agent confirmed reading it, or its worker could not hand it
    /// over: the agent may not have got it.
    Unconfirmed,
}

async fn rows(deps: &Deps, session_id: &str) -> Result<Vec<Row>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    // A row of a newer harness is no mark, never an error.
    Ok(serde_json::from_value(value).unwrap_or_default())
}

async fn store(deps: &Deps, session_id: &str, rows: &[Row]) -> Result<(), HarnessError> {
    let value = serde_json::to_value(rows)
        .map_err(|e| HarnessError::State(format!("steered messages serialize: {e}")))?;
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_set(&deps.iii, SCOPE, session_id, value, timeout).await
}

/// `harness::on-message-queued` points at `harness::status`, which has the marks too.
async fn ring(deps: &Deps, session_id: &str, entry_id: &str) {
    let now = AgentMessage::now_ms();
    deps.events.emit_queued(session_id, entry_id, now).await;
}

/// The running turn's worker took the message. Best effort: the agent gets it either way. The
/// caller holds the session lock.
pub(crate) fn taken<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
    entry_id: &'a str,
    confirms_read: bool,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let row = Row {
            entry_id: entry_id.into(),
            turn_id: turn_id.into(),
            read: confirms_read.then_some(false),
            lost: false,
            given: None,
        };
        if let Err(error) = note(deps, session_id, row).await {
            tracing::warn!(session_id, entry_id, %error, "a message sent into the turn has no mark");
            return;
        }
        ring(deps, session_id, entry_id).await;
    })
}

/// iii's own turn took in what waited, before its next step: whatever came once it ran has
/// joined it. What was there before it began started it, and `after_turn` waits for its end.
/// Best effort. The caller holds the session lock.
pub(crate) fn read_by_turn<'a>(
    deps: &'a Deps,
    record: &'a TurnRecord,
    taken: &'a [QueuedMessage],
) -> BoxFuture<'a, ()> {
    joined(deps, record, taken, Some(true))
}

/// The same for what is written into the chat of a turn that waits: it reads that with its
/// next step.
pub(crate) fn joined_waiting<'a>(
    deps: &'a Deps,
    record: &'a TurnRecord,
    taken: &'a [QueuedMessage],
) -> BoxFuture<'a, ()> {
    joined(deps, record, taken, None)
}

fn joined<'a>(
    deps: &'a Deps,
    record: &'a TurnRecord,
    taken: &'a [QueuedMessage],
    read: Option<bool>,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let rows: Vec<Row> = taken
            .iter()
            .filter(|row| {
                matches!(row.message, AgentMessage::User(_))
                    && row.channel != Some(DeliveryChannel::Notification)
                    && row
                        .origin
                        .as_ref()
                        .is_none_or(|from| from["notification"] != true)
                    && !row.after_turn
                    // Written while the turn was still being made, it joined all the same.
                    && row.written_at.max(Some(row.queued_at)) >= Some(record.created_at)
            })
            .map(|row| Row {
                entry_id: row.entry_id.clone(),
                turn_id: record.turn_id.clone(),
                read,
                lost: false,
                given: None,
            })
            .collect();
        let Some(last) = rows.last().map(|row| row.entry_id.clone()) else {
            return;
        };
        if let Err(error) = note_all(deps, &record.session_id, rows).await {
            tracing::warn!(session_id = %record.session_id, %error, "messages that joined the turn have no mark");
            return;
        }
        ring(deps, &record.session_id, &last).await;
    })
}

async fn note(deps: &Deps, session_id: &str, row: Row) -> Result<(), HarnessError> {
    note_all(deps, session_id, vec![row]).await
}

async fn note_all(deps: &Deps, session_id: &str, new: Vec<Row>) -> Result<(), HarnessError> {
    let mut rows = rows(deps, session_id).await?;
    rows.retain(|noted| new.iter().all(|row| row.entry_id != noted.entry_id));
    rows.extend(new);
    let mut over = rows.len().saturating_sub(MAX);
    // One the agent may have is more than a mark: its words are kept here.
    rows.retain(|row| {
        let goes = over > 0 && row.given.is_none();
        over -= usize::from(goes);
        !goes
    });
    store(deps, session_id, &rows).await
}

/// The worker gets the message next. From here on it may have it, also when the harness dies
/// before it answers: the same send made again is not given to the agent a second time
/// ([`given`]). Answers what was noted of it before, for [`refused`]. When this fails, the
/// worker must not get it. The caller holds the session lock.
pub(crate) fn offered<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
    entry_id: &'a str,
    given: Given,
) -> BoxFuture<'a, Result<Before, HarnessError>> {
    Box::pin(async move {
        let noted = rows(deps, session_id).await?;
        let before = noted.into_iter().find(|row| row.entry_id == entry_id);
        note(deps, session_id, given_row(turn_id, entry_id, given)).await?;
        Ok(Before(before))
    })
}

fn given_row(turn_id: &str, entry_id: &str, given: Given) -> Row {
    Row {
        entry_id: entry_id.into(),
        turn_id: turn_id.into(),
        read: None,
        lost: false,
        given: Some(given),
    }
}

/// What was noted of a message before it was offered.
pub(crate) struct Before(Option<Row>);

/// The worker did not take the message: what was known of it before counts again. Best
/// effort. The caller holds the session lock.
pub(crate) fn refused<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_id: &'a str,
    before: Before,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let done = async {
            let mut rows = rows(deps, session_id).await?;
            rows.retain(|row| row.entry_id != entry_id);
            rows.extend(before.0);
            store(deps, session_id, &rows).await
        };
        if let Err(error) = done.await {
            tracing::warn!(session_id, entry_id, %error, "a message the agent did not take counts as one it may have");
        }
    })
}

/// The worker can have the message, and did not say so or the chat could not write it down.
/// Kept as it was given, for when the worker says that the agent has read it ([`given`]): by
/// then the person can have changed what waits in the queue, or let it go. Best effort. The
/// caller holds the session lock.
pub(crate) fn may_have<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
    entry_id: &'a str,
    given: Given,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let row = given_row(turn_id, entry_id, given);
        if let Err(error) = note(deps, session_id, row).await {
            tracing::warn!(session_id, entry_id, %error, "could not note a message the agent may have");
        }
    })
}

/// The agent has read a message nobody knew that of ([`may_have`]). Fails when that can't be
/// written down: the worker says it again then. The caller holds the session lock.
pub(crate) fn confirmed<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
    entry_id: &'a str,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        let row = Row {
            entry_id: entry_id.into(),
            turn_id: turn_id.into(),
            read: Some(true),
            lost: false,
            given: None,
        };
        note(deps, session_id, row).await?;
        ring(deps, session_id, entry_id).await;
        Ok(())
    })
}

/// Those of `entry_ids` that nobody knew the agent had ([`may_have`]).
pub(crate) fn given<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_ids: &'a [String],
) -> BoxFuture<'a, Result<Vec<(String, Given)>, HarnessError>> {
    Box::pin(async move {
        if entry_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows = rows(deps, session_id).await?.into_iter();
        let named = rows.filter(|row| entry_ids.contains(&row.entry_id));
        Ok(named
            .filter_map(|row| Some((row.entry_id, row.given?)))
            .collect())
    })
}

/// What the worker says of messages it took: the agent has read them, or never got them. Their
/// turn may be over by then: an agent that was stopped can still read what was typed for it.
/// Ids that were not sent into a turn of this session are passed over. That `turn_id` never
/// got one says nothing of a later turn it was sent into again. The caller holds the session
/// lock.
pub(crate) fn told<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
    read: &'a [String],
    lost: &'a [String],
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        if read.is_empty() && lost.is_empty() {
            return Ok(());
        }
        let mut rows = rows(deps, session_id).await?;
        let never_got = |row: &Row| row.turn_id == turn_id && lost.contains(&row.entry_id);
        // The agent never got it, so nothing is open about what waits in the queue.
        let noted = rows.len();
        rows.retain(|row| row.given.is_none() || !never_got(row));
        if rows.len() < noted {
            store(deps, session_id, &rows).await?;
        }
        let mut changed = None;
        for row in &mut rows {
            let was = (row.read, row.lost);
            if read.contains(&row.entry_id) {
                row.read = Some(true);
            } else if row.read != Some(true) && never_got(row) {
                row.lost = true;
            }
            if was != (row.read, row.lost) {
                changed = Some(row.entry_id.clone());
            }
        }
        if let Some(entry_id) = changed {
            store(deps, session_id, &rows).await?;
            ring(deps, session_id, &entry_id).await;
        }
        Ok(())
    })
}

/// The turn is over, and its record says so: a message it left unread is not waited for any
/// more. Whoever shows the marks hears of it, also when the next turn begins at once.
pub(crate) fn turn_over<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let rows = rows(deps, session_id).await.unwrap_or_default();
        let unread = |row: &&Row| row.turn_id == turn_id && row.read == Some(false);
        if let Some(row) = rows.iter().find(unread) {
            ring(deps, session_id, &row.entry_id).await;
        }
    })
}

/// The turn that took the message `entry_id`, for a send that is made again because nobody
/// answered the first one.
pub(crate) fn turn_of<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_id: &'a str,
) -> BoxFuture<'a, Result<Option<String>, HarnessError>> {
    Box::pin(async move {
        let rows = rows(deps, session_id).await?;
        // Not one the chat could not write down: that send is to be made again.
        let row = (rows.into_iter()).find(|row| row.entry_id == entry_id && row.given.is_none());
        Ok(row.map(|row| row.turn_id))
    })
}

/// The session's marks, oldest first; none when they can't be read, which is no reason to say
/// nothing of the session. `running` is its running turn.
pub(crate) fn list<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    running: Option<&'a str>,
) -> BoxFuture<'a, Vec<SteeredMessage>> {
    Box::pin(async move {
        match rows(deps, session_id).await {
            // One the agent may have stands in the queue, which says so.
            Ok(rows) => (rows.into_iter())
                .filter(|row| row.given.is_none())
                .map(|row| shown(row, running))
                .collect(),
            Err(error) => {
                tracing::warn!(session_id, %error, "could not read which messages the agent has read");
                Vec::new()
            }
        }
    })
}

fn shown(row: Row, running: Option<&str>) -> SteeredMessage {
    let state = match row.read {
        Some(true) => SteeredState::Read,
        _ if row.lost => SteeredState::Unconfirmed,
        None => SteeredState::Joined,
        Some(false) if running == Some(row.turn_id.as_str()) => SteeredState::Waiting,
        Some(false) => SteeredState::Unconfirmed,
    };
    SteeredMessage {
        entry_id: row.entry_id,
        state,
    }
}

/// Drop a session's marks when the session itself is deleted.
pub(crate) async fn purge(
    deps: &Deps,
    session_id: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout_ms).await
}
