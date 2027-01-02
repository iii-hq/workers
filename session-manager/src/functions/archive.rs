//! `session::archive` — put a conversation away without deleting it.
//!
//! Marks the root session with `metadata.archived_at` (now, or the `at` an
//! import gives, epoch ms) under the session's write lock, keeping `updated_at`, so the conversation leaves
//! the lists that ask `archived: "exclude"` and comes back to its old place
//! when unarchived. Its sub-agents and side chats are never marked: they
//! count as archived through their root (see [`crate::archive`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::archive";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ArchiveRequest {
    /// A root conversation: a session whose metadata has no `spawned_by`,
    /// `parent_session_id` or `side_chat_of` (`session/invalid_request`
    /// otherwise; an unknown session is `session/not_found`).
    pub session_id: String,
    /// The archive date to record (epoch ms), for an import or a demo seed:
    /// at most now (`session/invalid_request` otherwise). Default now.
    #[serde(default)]
    pub at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ArchiveResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was already archived: the first `archived_at` stays and
    /// no event fires.
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: ArchiveRequest) -> Result<ArchiveResponse, SessionError> {
    let ((meta, changed), events) = deps.service.archive(&req.session_id, req.at).await?;
    deps.sink.publish_all(&events).await;
    Ok(ArchiveResponse {
        meta: deps.told(meta),
        changed,
    })
}
