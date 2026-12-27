//! `session::mark-unread` — keep a conversation's last result for later.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::mark-unread";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MarkUnreadRequest {
    /// A root conversation whose last turn came to its end
    /// (`session/invalid_request` while it works, after a failure or a stop,
    /// and for a sub-agent or a side chat).
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct MarkUnreadResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was unread already (no event fires).
    pub changed: bool,
}

pub async fn handle(
    deps: &Deps,
    req: MarkUnreadRequest,
) -> Result<MarkUnreadResponse, SessionError> {
    let ((meta, changed), events) = deps.service.mark_unread(&req.session_id).await?;
    deps.sink.publish_all(&events).await;
    Ok(MarkUnreadResponse { meta, changed })
}
