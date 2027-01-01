//! `session::reopen` — take back that a conversation is done.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::reopen";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReopenRequest {
    /// A root conversation, as `session::settle` takes.
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ReopenResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was open (no event fires).
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: ReopenRequest) -> Result<ReopenResponse, SessionError> {
    let ((meta, changed), events) = deps.service.reopen(&req.session_id).await?;
    deps.sink.publish_all(&events).await;
    Ok(ReopenResponse { meta, changed })
}
