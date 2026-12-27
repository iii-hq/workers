//! `session::unsnooze` — wake a snoozed conversation.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::unsnooze";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UnsnoozeRequest {
    /// A root conversation, as `session::snooze` takes.
    pub session_id: String,
    /// When what wakes it happened (epoch ms). A snooze that began later
    /// stays: a question that was open when the person put the conversation
    /// aside does not bring it back. Omit to wake it in any case.
    #[serde(default)]
    pub since: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnsnoozeResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when there was no snooze to end (no event fires).
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: UnsnoozeRequest) -> Result<UnsnoozeResponse, SessionError> {
    let ((meta, changed), events) = deps.service.unsnooze(&req.session_id, req.since).await?;
    deps.sink.publish_all(&events).await;
    Ok(UnsnoozeResponse { meta, changed })
}
