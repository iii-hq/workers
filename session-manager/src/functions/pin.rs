//! `session::pin` — keep a conversation at the top of the lists.
//!
//! Marks the root session with `metadata.pinned` under its write lock,
//! keeping `updated_at`. The place among the pins is kept with it, so every
//! client shows the same order (see [`crate::pins`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::pin";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PinRequest {
    /// A root conversation (`session/invalid_request` for a sub-agent or a
    /// side chat; an unknown session is `session/not_found`).
    pub session_id: String,
    /// Put it right above this pinned conversation. Without `above` and
    /// `below` a new pin goes on top and a pinned one stays where it is, and
    /// so it is when the one named here is not pinned any more.
    #[serde(default)]
    pub above: Option<String>,
    /// Put it right below this pinned conversation. Not together with
    /// `above`.
    #[serde(default)]
    pub below: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PinResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was already pinned at this place (no event fires).
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: PinRequest) -> Result<PinResponse, SessionError> {
    // Whatever became of the call: what was written is told.
    let mut events = Vec::new();
    let pinned = deps.service.pin(req, &mut events).await;
    deps.sink.publish_all(&events).await;
    let (meta, changed) = pinned?;
    Ok(PinResponse { meta, changed })
}
