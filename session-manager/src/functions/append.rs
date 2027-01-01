//! `session::append` — append one entry, idempotent on `entry_id`.

use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::events::EventKind;
use crate::sender::{MessageSender, SentFrom};
use crate::types::{AgentMessage, CustomPayload, JsonMap};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AppendRequest {
    pub session_id: String,
    /// The message to append (a `kind: "message"` entry). Exactly one
    /// of `message` / `custom` must be supplied.
    pub message: Option<AgentMessage>,
    /// Append a bookkeeping `kind: "custom"` entry instead of a message
    /// (e.g. the harness's compaction record). Custom entries do not
    /// count toward `message_count` and are only returned by
    /// `session::messages` when `include_custom` is set.
    pub custom: Option<CustomPayload>,
    /// Override the parent (default: active leaf). Appending always
    /// moves the active leaf to the new entry.
    pub parent_id: Option<String>,
    /// Caller-supplied id for idempotent appends: appending an id that
    /// already exists is a no-op — the existing entry is returned and
    /// no event fires.
    pub entry_id: Option<String>,
    /// Opaque correlation (e.g. `{ "turn_id": ... }`), echoed on events.
    pub origin: Option<JsonMap>,
    /// Who sent `message`, when it is not a person at this chat: the harness
    /// names the chat whose agent sent it. Stored as given and never read as
    /// `origin` is, so the message still counts as one sent to the chat. A
    /// `custom` entry has no sender.
    pub sender: Option<MessageSender>,
    /// The device and app a person wrote `message` on, as their client said.
    /// Stored as given. A `custom` entry has none.
    pub from: Option<Box<SentFrom>>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AppendResponse {
    pub entry_id: String,
    pub parent_id: Option<String>,
    pub timestamp: i64,
}

/// Callers (the harness turn loop) time out an append at ~10s and fail the
/// turn; log well before that so the slow store shows up in the worker's
/// log next to the caller's timeout instead of only on the caller.
const SLOW_APPEND: Duration = Duration::from_secs(1);

pub async fn handle(deps: &Deps, req: AppendRequest) -> Result<AppendResponse, SessionError> {
    let session_id = req.session_id.clone();
    let started = Instant::now();
    // Timed before `?`: a store that took seconds to fail is the same
    // signal as one that took seconds to succeed.
    let wants_event = deps.sink.wants(EventKind::MessageAdded);
    let result = deps.service.append(req, wants_event).await;
    let elapsed = started.elapsed();
    if elapsed > SLOW_APPEND {
        tracing::warn!(
            session_id,
            elapsed_ms = elapsed.as_millis() as u64,
            ok = result.is_ok(),
            "slow session::append"
        );
    }
    let (resp, events) = result?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
