//! `session::unpin` — take a conversation's pin off.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::unpin";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UnpinRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnpinResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was not pinned (no event fires).
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: UnpinRequest) -> Result<UnpinResponse, SessionError> {
    let ((meta, changed), events) = deps.service.unpin(&req.session_id).await?;
    deps.sink.publish_all(&events).await;
    Ok(UnpinResponse { meta, changed })
}
