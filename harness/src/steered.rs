//! The messages sent into another harness's running turn, and whether its agent has
//! read them.
//!
//! A worker that takes such a message (`<namespace>::harness::steer`) has it, but the agent
//! reads it only between two steps. A worker that can tell when answers `confirms_read: true`
//! and names the message in `harness::turn::report { read }` once the agent has it. Of any
//! other worker nothing is claimed.
//!
//! iii's own loop needs none of this: a message is in the transcript once the turn reads it,
//! and in the queue until then.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

const SCOPE: &str = "harness_steered";

/// The newest ones of a session; older ones lose their mark in the chat.
const MAX: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Row {
    entry_id: String,
    /// The turn it was sent into.
    turn_id: String,
    /// Absent when the worker does not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read: Option<bool>,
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
    /// The turn ended before the agent confirmed reading it: it may not have got it.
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

/// The running turn's worker took the message. Best effort: the agent gets it either way. The
/// caller holds the session lock.
pub(crate) async fn taken(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    entry_id: &str,
    confirms_read: bool,
) {
    let noted = async {
        let mut rows = rows(deps, session_id).await?;
        rows.retain(|row| row.entry_id != entry_id);
        rows.push(Row {
            entry_id: entry_id.into(),
            turn_id: turn_id.into(),
            read: confirms_read.then_some(false),
        });
        let over = rows.len().saturating_sub(MAX);
        rows.drain(..over);
        store(deps, session_id, &rows).await
    };
    if let Err(error) = noted.await {
        tracing::warn!(session_id, entry_id, %error, "a message sent into the turn has no mark");
        return;
    }
    ring(deps, session_id, entry_id).await;
}

/// `harness::on-message-queued` points at `harness::status`, which has the marks too.
async fn ring(deps: &Deps, session_id: &str, entry_id: &str) {
    let now = AgentMessage::now_ms();
    deps.events.emit_queued(session_id, entry_id, now).await;
}

/// The agent has read these. A turn may be over by then: an agent that was stopped can still
/// read what was typed for it. Ids that were not sent into a turn of this session are passed
/// over. The caller holds the session lock.
pub(crate) async fn read(
    deps: &Deps,
    session_id: &str,
    entry_ids: &[String],
) -> Result<(), HarnessError> {
    if entry_ids.is_empty() {
        return Ok(());
    }
    let mut rows = rows(deps, session_id).await?;
    let mut changed = None;
    for row in &mut rows {
        if row.read != Some(true) && entry_ids.contains(&row.entry_id) {
            row.read = Some(true);
            changed = Some(row.entry_id.clone());
        }
    }
    if let Some(entry_id) = changed {
        store(deps, session_id, &rows).await?;
        ring(deps, session_id, &entry_id).await;
    }
    Ok(())
}

/// The session's marks, oldest first. `running` is its running turn.
pub(crate) async fn list(
    deps: &Deps,
    session_id: &str,
    running: Option<&str>,
) -> Result<Vec<SteeredMessage>, HarnessError> {
    let rows = rows(deps, session_id).await?;
    Ok(rows.into_iter().map(|row| told(row, running)).collect())
}

fn told(row: Row, running: Option<&str>) -> SteeredMessage {
    let state = match row.read {
        None => SteeredState::Joined,
        Some(true) => SteeredState::Read,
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
