//! `session::mark-read` — the person has seen the conversation.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::mark-read";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MarkReadRequest {
    /// A root conversation (`session/invalid_request` for a sub-agent or a
    /// side chat; an unknown session is `session/not_found`).
    pub session_id: String,
    /// How far they have seen it (epoch ms): the `status_since` of what was on
    /// their screen, so a turn that ended meanwhile stays unread. Omit for
    /// all of it; a later time than now counts as now.
    #[serde(default)]
    pub at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MarkReadResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when they had seen as much before (no event fires).
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: MarkReadRequest) -> Result<MarkReadResponse, SessionError> {
    let ((meta, changed), events) = deps.service.mark_read(&req.session_id, req.at).await?;
    deps.sink.publish_all(&events).await;
    Ok(MarkReadResponse { meta, changed })
}
