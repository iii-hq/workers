//! `session::go-back` — end the active path before one of its messages, and
//! find the way back. What came after stays where it is: a `went_back` entry
//! takes its place on the path and says where the other way ends.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::events::EventKind;

/// The type of the entry that stands where a path was left. Its data:
/// `{ leaf, messages, brought_back, timestamp }`. `leaf` is the last entry of the
/// way that was left, `null` in a fork, which only has the one it was made of.
pub const WENT_BACK: &str = "went_back";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GoBackRequest {
    pub session_id: String,
    /// Go back to before this message of a person, which is on the active path.
    /// Exactly one of `before_entry_id` / `marker_id` must be supplied.
    pub before_entry_id: Option<String>,
    /// Bring back what this `went_back` entry left; it is on the active path.
    pub marker_id: Option<String>,
    /// Caller-supplied id of the new `went_back` entry, for idempotent calls: a
    /// session that has it already is left as it is.
    pub entry_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GoBackResponse {
    /// The new `went_back` entry, the end of the active path now. Give it as
    /// `marker_id` to undo this.
    pub entry_id: String,
    /// How many messages the way that was left has from there on.
    pub messages: u64,
}

pub async fn handle(deps: &Deps, req: GoBackRequest) -> Result<GoBackResponse, SessionError> {
    let wants_event = deps.sink.wants(EventKind::MessageAdded);
    let (resp, events) = deps.service.go_back(req, wants_event).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
