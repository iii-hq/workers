//! `session::groups::delete` — end a chat group. Its conversations stay.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::groups::ChatGroup;

pub const FUNCTION_ID: &str = "session::groups::delete";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeleteGroupRequest {
    pub group_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeleteGroupResponse {
    /// The group as it was.
    pub group: ChatGroup,
    /// The conversations that were in it. With both, `session::groups::save`
    /// brings it back: without the old `revision`, and in calls of at most 500
    /// ids. A call that failed halfway answers the next time only with those
    /// that were left, so an undo of both takes the ids from before the first.
    pub session_ids: Vec<String>,
}

pub async fn handle(
    deps: &Deps,
    req: DeleteGroupRequest,
) -> Result<DeleteGroupResponse, SessionError> {
    let mut events = Vec::new();
    let response = deps.service.delete_group(req, &mut events).await;
    // What was written is told, also when the rest failed.
    deps.sink.publish_all(&events).await;
    response
}
