//! `session::set-harness` — move a session to another harness.
//!
//! Internal: harness::switch calls it between turns. It stores the new
//! harness, records the one it replaces in `SessionMeta.earlier_harnesses`
//! when that one ran, and removes the metadata keys the old harness owned (a
//! switch names `model`, `thinking_level`, `speed`) in one write under the
//! session's write lock, so readers never see the new harness with the old
//! agent's settings. What was picked for the new harness (`set`) is in the same
//! write.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{JsonMap, SessionMeta};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SetHarnessRequest {
    pub session_id: String,
    /// The harness that runs the session from now on: a worker name
    /// (lowercase letters, digits and `-`, starting with a letter, at most 64
    /// characters).
    pub harness: String,
    /// Top-level metadata keys to remove in the same write (a switch removes
    /// `model`, `thinking_level`, `speed`); `archived_at` is refused
    /// (`session/invalid_request`): only `session::unarchive` removes it.
    pub unset: Option<Vec<String>>,
    /// Top-level metadata keys to write in the same write, after `unset`: a
    /// key named in both is written. `archived_at` is refused here too.
    pub set: Option<JsonMap>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetHarnessResponse {
    /// The session after the write.
    pub meta: SessionMeta,
}

pub async fn handle(
    deps: &Deps,
    req: SetHarnessRequest,
) -> Result<SetHarnessResponse, SessionError> {
    let (resp, events) = deps.service.set_harness(req).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
