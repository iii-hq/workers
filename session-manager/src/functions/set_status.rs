//! `session::set-status` — set the session lifecycle status.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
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
    /// milliseconds: neither is refused, so the status is always written.
    #[serde(default, deserialize_with = "lenient_failure")]
    pub failure: Option<StatusFailure>,
}

/// Reads `failure` field by field: what cannot be read is absent, and never
/// costs the session its status.
fn lenient_failure<'de, D>(deserializer: D) -> Result<Option<StatusFailure>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.as_ref().and_then(|failure| {
        Some(StatusFailure {
            code: failure.get("code")?.as_str()?.to_string(),
            resets_at_ms: failure.get("resets_at_ms").and_then(Value::as_u64),
        })
    }))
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
