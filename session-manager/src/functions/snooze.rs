//! `session::snooze` — put a conversation aside until a time.
//!
//! Marks the root session with `metadata.snoozed` under its write lock,
//! keeping `updated_at`, so the conversation leaves the lists that ask
//! `snoozed: "exclude"` and is back when its time has come. Its sub-agents
//! and side chats sleep with it (see [`crate::snooze`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::snooze";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SnoozeRequest {
    /// A root conversation that is not archived (`session/invalid_request`
    /// otherwise; an unknown session is `session/not_found`).
    pub session_id: String,
    /// When it wakes (epoch ms), after now. Omit to let it sleep until
    /// `session::unsnooze`.
    #[serde(default)]
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SnoozeResponse {
    /// The session after the call.
    pub meta: SessionMeta,
}

pub async fn handle(deps: &Deps, req: SnoozeRequest) -> Result<SnoozeResponse, SessionError> {
    let (meta, events) = deps.service.snooze(&req.session_id, req.until).await?;
    deps.sink.publish_all(&events).await;
    Ok(SnoozeResponse { meta })
}
