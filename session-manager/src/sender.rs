//! Who sent a message, when it did not come from a person at this chat.
//!
//! A field of its own on the entry, never part of `origin`: any `origin`
//! marks a message as nobody's own words (search, the harness's memory,
//! titles and hand-off read it that way), and a sender must not.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::types::JsonMap;

/// What sent a message. Kept as written: this worker reads none of it, so a
/// kind it does not know is stored and handed out like any other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MessageSender {
    /// `session`: the agent of a chat. A reader ignores a kind it does not
    /// know.
    pub kind: String,
    /// `session`: the chat that sent it, this one included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// `session`: that chat's title when it sent the message. Only for a chat
    /// that is gone; a reader shows the live title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What other kinds carry.
    #[serde(flatten)]
    pub other: JsonMap,
}
