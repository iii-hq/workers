//! `session::set-status` — set the session lifecycle status.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{SessionStatus, StatusFailure};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SetStatusRequest {
    pub session_id: String,
    /// Target status: `idle` / `working` / `done` / `error`.
    pub status: SessionStatus,
    /// Short cause/phase stored as `status_reason` — kept on `error`
    /// (failure cause), `working` (live phase detail), and `done` (for
    /// terminal detail such as `stopped`); cleared on `idle`.
    pub reason: Option<String>,
    /// Why the turn failed, as a code a client can act on, stored as
    /// `status_failure`. Kept only on `error`; one without a code of 1 to 128
    /// characters is left out rather than refused, so the status is always
    /// written.
    #[serde(default)]
    pub failure: Option<StatusFailure>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetStatusResponse {
    pub status: SessionStatus,
    pub previous_status: SessionStatus,
}

pub async fn handle(deps: &Deps, req: SetStatusRequest) -> Result<SetStatusResponse, SessionError> {
    let (resp, events) = deps.service.set_status(req).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
