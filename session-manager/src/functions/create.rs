//! `session::create` — create a session at status `idle`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{JsonMap, SessionKind, SessionMeta};

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct CreateRequest {
    /// Session title; may be refined later with `session::set-meta`. Default "".
    pub title: Option<String>,
    /// Session description. Default "".
    pub description: Option<String>,
    /// Session kind. Default `user`.
    pub kind: Option<SessionKind>,
    /// The harness that runs the session (`iii`, or the agent worker that
    /// runs it, such as `claude-code`); a worker-style name. Only
    /// `session::set-harness` changes it later. Omit to leave it unrecorded,
    /// which reads as `metadata.agent`, then `iii`.
    pub harness: Option<String>,
    /// App-defined metadata persisted onto `SessionMeta` — the tenancy
    /// hook (e.g. `{ "owner": "u_1" }`) that `session::list` filters on and
    /// every session event carries as `session_metadata`. `archived_at`, `settled`,
    /// `snoozed`, `chat_group`, `read_at` and `pinned` are refused
    /// (`session/invalid_request`): only their own functions write them.
    pub metadata: Option<JsonMap>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CreateResponse {
    pub session_id: String,
    pub meta: SessionMeta,
}

pub async fn handle(deps: &Deps, req: CreateRequest) -> Result<CreateResponse, SessionError> {
    let (resp, events) = deps.service.create(req).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
