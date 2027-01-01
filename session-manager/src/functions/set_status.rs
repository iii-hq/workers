//! `session::set-status` — set the session lifecycle status.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    /// `status_failure`. Kept only on `error`. One without a code of 1 to 128
    /// characters is left out, and so is a reset that is no whole number of
    /// milliseconds: neither is refused, so the status is always written, and
    /// the answer says it (`failure_problem`).
    #[serde(default)]
    #[schemars(with = "Option<StatusFailure>")]
    pub failure: Option<Value>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetStatusResponse {
    pub status: SessionStatus,
    pub previous_status: SessionStatus,
    /// What of `failure` could not be kept, and what it has to be. The status
    /// was written without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_problem: Option<String>,
}

pub async fn handle(deps: &Deps, req: SetStatusRequest) -> Result<SetStatusResponse, SessionError> {
    let (resp, events) = deps.service.set_status(req).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
