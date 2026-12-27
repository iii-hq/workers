//! What session-manager says about a conversation's archive, and whether that
//! can still be undone. The rule for what counts as archived is
//! session-manager's (`session::archived`).

use std::collections::HashMap;

use crate::clients::session::ArchivedBy;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

/// How long after `archived_at` an archive can be undone without a loss.
pub(super) const UNDO_MS: i64 = 60_000;

/// What the sessions say about one conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Active,
    /// Archived, and that can be undone without a loss until then.
    Undo(i64),
    /// Archived, and the undo time is over.
    Final,
    /// It or a parent could not be read. Taken neither for archived nor for
    /// active: what would start a turn waits ([`super::held`]).
    Unreadable,
}

/// The marks of `session_ids`. One that is missing is [`Mark::Unreadable`].
pub(super) async fn marks_of(deps: &Deps, session_ids: &[String]) -> HashMap<String, Mark> {
    match deps.session().await.archived(session_ids).await {
        Ok(answers) => answers
            .into_iter()
            .map(|(id, archive)| (id, mark(deps, archive)))
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "could not ask which conversations are archived");
            HashMap::new()
        }
    }
}

fn mark(deps: &Deps, archive: Option<ArchivedBy>) -> Mark {
    let Some(archive) = archive else {
        return Mark::Active;
    };
    deps.archive.roots().insert(archive.session_id);
    let until = archive.archived_at.saturating_add(UNDO_MS);
    if AgentMessage::now_ms() < until {
        Mark::Undo(until)
    } else {
        Mark::Final
    }
}

/// The mark of one conversation; an error instead of [`Mark::Unreadable`].
pub(super) async fn read_mark(deps: &Deps, session_id: &str) -> Result<Mark, HarnessError> {
    let ids = [session_id.to_string()];
    let mut answers = deps.session().await.archived(&ids).await?;
    let archive = answers.remove(session_id).ok_or_else(|| {
        HarnessError::Dependency(format!(
            "conversation {session_id} or a parent cannot be read right now"
        ))
    })?;
    Ok(mark(deps, archive))
}

/// Whether `session_id` counts as archived, undoable or not.
pub async fn read_archived(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(read_mark(deps, session_id).await? != Mark::Active)
}

/// Whether `session_id` counts as archived and the undo time is over.
pub async fn read_final(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(read_mark(deps, session_id).await? == Mark::Final)
}

/// [`read_archived`], `false` when that cannot be read. For a notice about
/// something that is over already: nothing comes back to it later.
pub async fn is_archived(deps: &Deps, session_id: &str) -> bool {
    read_archived(deps, session_id).await.unwrap_or(false)
}
