//! `session::groups::assign` — move conversations into a chat group, or out.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;

pub const FUNCTION_ID: &str = "session::groups::assign";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AssignRequest {
    /// Root conversations, at most 500. One in another group leaves it.
    pub session_ids: Vec<String>,
    /// The group they join (`session/not_found` when no conversation carries
    /// it). Null or omitted: they leave their group.
    #[serde(default)]
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AssignResponse {
    /// The conversations that moved.
    pub moved: Vec<String>,
    /// The given conversations that don't exist.
    pub missing: Vec<String>,
}

pub async fn handle(deps: &Deps, req: AssignRequest) -> Result<AssignResponse, SessionError> {
    let mut events = Vec::new();
    let response = deps.service.assign_group(req, &mut events).await;
    // What was written is told, also when the rest failed.
    deps.sink.publish_all(&events).await;
    response
}
