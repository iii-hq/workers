//! `session::groups::list` — the person's chat groups with their members.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::groups::GroupMembers;

pub const FUNCTION_ID: &str = "session::groups::list";

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListGroupsRequest {}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListGroupsResponse {
    /// By `position`, the smallest first.
    pub groups: Vec<GroupMembers>,
}

pub async fn handle(
    deps: &Deps,
    _req: ListGroupsRequest,
) -> Result<ListGroupsResponse, SessionError> {
    let groups = deps.service.list_groups().await?;
    Ok(ListGroupsResponse { groups })
}
