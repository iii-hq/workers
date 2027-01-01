//! `session::unarchive` — bring an archived conversation back.
//!
//! Removes `metadata.archived_at` from the root session under its write
//! lock, keeping `updated_at`, so the conversation returns to its old place
//! in the list and to its project.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::unarchive";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UnarchiveRequest {
    /// A root conversation, as `session::archive` takes.
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnarchiveResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was not archived (no event fires).
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: UnarchiveRequest) -> Result<UnarchiveResponse, SessionError> {
    let ((meta, changed), events) = deps.service.unarchive(&req.session_id).await?;
    deps.sink.publish_all(&events).await;
    Ok(UnarchiveResponse {
        meta: deps.told(meta),
        changed,
    })
}
