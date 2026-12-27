//! `session::groups::save` — make a chat group, or change it for all of its
//! members.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::groups::ChatGroup;

pub const FUNCTION_ID: &str = "session::groups::save";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SaveGroupRequest {
    /// The group to change. Omit for a new one. An id no conversation carries
    /// makes a group with that id, which is how a deleted one comes back.
    #[serde(default)]
    pub group_id: Option<String>,
    /// 1 to 80 characters on one line. A name another group has, whatever its
    /// case, is refused.
    pub name: String,
    /// One or two letters or an emoji. Omitted or empty: none.
    #[serde(default)]
    pub icon: Option<String>,
    /// A colour name. Omitted or empty: none.
    #[serde(default)]
    pub color: Option<String>,
    /// Its place among the groups, the smallest first. Omitted: a group keeps
    /// its place, a new one goes on top.
    #[serde(default)]
    pub position: Option<f64>,
    /// The revision this change is based on: another one is
    /// `session/conflict`. Omit to change it in any case.
    #[serde(default)]
    pub revision: Option<u64>,
    /// Root conversations that join it, at most 500. A new group needs one.
    #[serde(default)]
    pub session_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SaveGroupResponse {
    /// The group after the call.
    pub group: ChatGroup,
    /// The given conversations that don't exist.
    pub missing: Vec<String>,
}

pub async fn handle(deps: &Deps, req: SaveGroupRequest) -> Result<SaveGroupResponse, SessionError> {
    let mut events = Vec::new();
    let response = deps.service.save_group(req, &mut events).await;
    // What was written is told, also when the rest failed.
    deps.sink.publish_all(&events).await;
    response
}
