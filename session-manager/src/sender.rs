//! Who sent a message, when it did not come from a person at this chat, and
//! which device a person wrote it on.
//!
//! Fields of their own on the entry, never part of `origin`: any `origin`
//! marks a message as nobody's own words (search, the harness's memory,
//! titles and hand-off read it that way), and neither of these is one. They are
//! two, because a message with a sender is not the words of the person here.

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

/// The device and app a person wrote a message on, as their client said. Kept
/// as written; whoever shows it or tells a model of it bounds it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SentFrom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<SentFromDevice>,
    /// Its operating system: `macOS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// The app it was written in: `iii in Chrome`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// What a later writer adds.
    #[serde(flatten)]
    pub other: JsonMap,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SentFromDevice {
    /// What the person calls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `computer`, `phone`, `tablet` or the client's own word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    #[serde(flatten)]
    pub other: JsonMap,
}
