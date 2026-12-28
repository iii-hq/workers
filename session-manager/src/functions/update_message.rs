//! `session::update-message` — replace a message entry's content
//! (streaming deltas, edited function output).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Deps;
use crate::error::SessionError;
use crate::events::EventKind;
use crate::types::{ContentBlock, JsonMap, StopReason, Usage};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateMessageRequest {
    pub session_id: String,
    pub entry_id: String,
    /// New content for the message (full replacement).
    pub content: Vec<ContentBlock>,
    /// New `details` — only for `function_result` / `custom` messages.
    pub details: Option<Value>,
    /// Final token/cost accounting — only for `assistant` messages. Omit for
    /// streaming content updates that do not yet have terminal usage.
    pub usage: Option<Usage>,
    /// Terminal stop reason — only for `assistant` messages. Sent by the
    /// final write of a streamed reply; it also clears the message's
    /// `streaming` flag. Omit on streaming content updates.
    pub stop_reason: Option<StopReason>,
    /// Why the reply failed — only for `assistant` messages, beside
    /// `stop_reason: "error"`. When `content` ends on the same words as a text
    /// block, those are the reason and not the model's. Omit to keep the
    /// stored value.
    #[serde(default)]
    pub error_message: Option<String>,
    /// `true` marks an `assistant` message as streaming again: sent by the
    /// writes of a stream that may regenerate over a finished reply. A
    /// `stop_reason` in the same call still ends the stream.
    #[serde(default)]
    pub streaming: bool,
    /// The message's own time (epoch ms). The final write of a streamed
    /// reply sets it to when the reply finished; omit it to keep the old
    /// value. The entry's `timestamp` (append time, the ordering anchor)
    /// never changes.
    pub timestamp: Option<i64>,
    /// Who served an `assistant` message: the provider the router resolved.
    /// The final write of a streamed reply sends it, because the placeholder
    /// appended before generation may not know it (a turn that names only a
    /// model). Omit or send empty to keep the stored value.
    #[serde(default)]
    pub provider: Option<String>,
    /// The model that served an `assistant` message, as the provider named
    /// it. Same rules as `provider`.
    #[serde(default)]
    pub model: Option<String>,
    /// Optimistic concurrency: when supplied and it does not match the
    /// entry's current revision, nothing is written and
    /// `{ updated: false, revision }` returns the current revision.
    pub expected_revision: Option<u64>,
    /// Opaque correlation echoed on the event.
    pub origin: Option<JsonMap>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateMessageResponse {
    pub updated: bool,
    /// The entry's revision after this call (unchanged on a mismatch).
    pub revision: u64,
}

pub async fn handle(
    deps: &Deps,
    req: UpdateMessageRequest,
) -> Result<UpdateMessageResponse, SessionError> {
    let wants_event = deps.sink.wants(EventKind::MessageUpdated);
    let (resp, events) = deps.service.update_message(req, wants_event).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
