//! Whether a conversation is archived, and for how long that can be undone,
//! as session-manager's own walk answers it (session-manager/src/archive.rs).

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

/// The root metadata key `session::archive` writes (epoch ms).
const ARCHIVED_AT_KEY: &str = "archived_at";

/// How long after `archived_at` an archive can be undone without a loss.
pub(super) const UNDO_MS: i64 = 60_000;

/// Session reads that fail in a row before a pass reads no more: one session
/// that cannot be read is skipped, a store that is down is not asked for each.
const MAX_FAILED_READS: u32 = 3;

/// What the sessions say about one conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Active,
    /// It or an ancestor has this `archived_at`.
    ArchivedAt(i64),
    /// It or an ancestor could not be read. Taken neither for archived nor for
    /// active: what would start a turn waits ([`super::held`]).
    Unreadable,
}

impl Mark {
    pub(super) fn is_archived(self) -> bool {
        matches!(self, Self::ArchivedAt(_))
    }

    /// While the archive can still be undone: when that ends.
    pub(super) fn undo_until(self) -> Option<i64> {
        let Self::ArchivedAt(at) = self else {
            return None;
        };
        let until = at.saturating_add(UNDO_MS);
        (AgentMessage::now_ms() < until).then_some(until)
    }

    /// Archived, and past the undo time.
    fn is_final(self) -> bool {
        self.is_archived() && self.undo_until().is_none()
    }
}

/// The answers of one binding pass by session, so the sub-agents of a
/// conversation do not read the same root again.
#[derive(Default)]
pub(super) struct Marks {
    known: HashMap<String, Mark>,
    /// Reads that failed in a row.
    failed: u32,
    /// The last of them: which session, and why.
    unread: String,
}

impl Marks {
    /// Whether `session_id` counts as archived: it or an ancestor has a
    /// numeric `archived_at`. A parent that is not stored ends the walk, and
    /// so does a cycle, as in session-manager.
    pub(super) async fn of(&mut self, deps: &Deps, session_id: &str) -> Mark {
        let session = deps.session().await;
        let mut path: Vec<String> = Vec::new();
        let mut next = session_id.to_string();
        let mark = loop {
            if let Some(mark) = self.known.get(&next) {
                break *mark;
            }
            if path.contains(&next) {
                break Mark::Active;
            }
            if self.failed >= MAX_FAILED_READS {
                return Mark::Unreadable;
            }
            let read = session.metadata_of(&next).await;
            path.push(next);
            let metadata = match read {
                Ok(metadata) => metadata.unwrap_or_default(),
                Err(error) => {
                    self.failed += 1;
                    let id = path.last().map_or(session_id, String::as_str);
                    self.unread = format!("session {id} could not be read: {error}");
                    tracing::warn!(session_id, %error, "could not read whether a conversation is archived");
                    break Mark::Unreadable;
                }
            };
            self.failed = 0;
            if let Some(at) = archived_at(&metadata) {
                // `path` ends with the session read last.
                deps.archive.marked().extend(path.last().cloned());
                break Mark::ArchivedAt(at);
            }
            match parent_of(&metadata) {
                Some(parent) => next = parent,
                None => break Mark::Active,
            }
        };
        for id in path {
            self.known.insert(id, mark);
        }
        mark
    }
}

pub(super) async fn mark_of(deps: &Deps, session_id: &str) -> Mark {
    Marks::default().of(deps, session_id).await
}

/// [`mark_of`], with an error for [`Mark::Unreadable`] that names the session
/// that could not be read: `session_id`, or a parent.
pub(super) async fn read_mark(deps: &Deps, session_id: &str) -> Result<Mark, HarnessError> {
    let mut marks = Marks::default();
    match marks.of(deps, session_id).await {
        Mark::Unreadable => Err(HarnessError::Dependency(format!(
            "conversation {session_id} cannot be read right now ({})",
            marks.unread
        ))),
        mark => Ok(mark),
    }
}

/// Whether `session_id` counts as archived, undoable or not.
pub async fn read_archived(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(read_mark(deps, session_id).await?.is_archived())
}

/// Whether `session_id` counts as archived and the undo time is over.
pub async fn read_final(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(read_mark(deps, session_id).await?.is_final())
}

/// [`read_archived`], `false` when that cannot be read. For a notice about
/// something that is over already: nothing comes back to it later.
pub async fn is_archived(deps: &Deps, session_id: &str) -> bool {
    mark_of(deps, session_id).await.is_archived()
}

/// The numeric mark, read as session-manager reads it.
pub(super) fn archived_at(metadata: &Map<String, Value>) -> Option<i64> {
    let value = metadata.get(ARCHIVED_AT_KEY)?;
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|ms| ms as i64))
}

/// The parent session-manager's archive walk follows: `parent_session_id`,
/// else `side_chat_of`, non-empty strings only.
fn parent_of(metadata: &Map<String, Value>) -> Option<String> {
    ["parent_session_id", crate::side_chat::SIDE_CHAT_OF]
        .into_iter()
        .filter_map(|key| metadata.get(key)?.as_str())
        .find(|id| !id.is_empty())
        .map(str::to_string)
}
