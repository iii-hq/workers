//! A whole chat as a run of records, one JSON object each: what
//! `session::export` answers part by part and `session::import` takes, each as
//! a line of text. One per line they are a file (JSON Lines).
//!
//! The order is fixed: [`ChatRecord::Chat`], every entry with its parent
//! before it, every attachment an entry points at (its [`ChatRecord::File`],
//! then its bytes in order), [`ChatRecord::End`]. The counts at the end tell a
//! whole chat from a cut-off one.
//!
//! Entries keep their id, parent, times and revision, on every branch, so
//! whatever names an entry still names the right one after an import.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::types::{AttachmentMeta, JsonMap, SessionEntry, SessionKind};

/// The version this worker writes. It reads this one and every earlier one.
pub const FORMAT: u32 = 1;

/// The session metadata a chat takes along: who named it. Everything else
/// says where the chat is (its project and folder, the chat above it, the
/// account it uses, that it is archived) and means nothing elsewhere.
pub const KEPT_METADATA: [&str; 2] = ["title_by", "title_manual"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "record", rename_all = "snake_case")]
pub enum ChatRecord {
    /// First: the chat itself.
    Chat(ChatHead),
    /// One entry, exactly as stored.
    Entry { entry: SessionEntry },
    /// An attachment; its bytes follow in `file_bytes` records.
    File(ChatFile),
    /// A piece of the attachment announced last.
    FileBytes {
        attachment_id: String,
        /// Where the piece starts, in bytes.
        offset: u64,
        /// Standard base64.
        data: String,
    },
    /// Last: what the records before it add up to.
    End(ChatEnd),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatHead {
    /// The format's version ([`FORMAT`]).
    pub format: u32,
    /// The session the chat was read from.
    pub session_id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kind: SessionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// Milliseconds since epoch.
    pub created_at: i64,
    /// The entry the active path ends with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_entry_id: Option<String>,
    /// The metadata that comes along: `title_by` and `title_manual`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatFile {
    pub attachment_id: String,
    pub name: String,
    pub mime: String,
    /// Decoded byte length.
    pub size: u64,
    /// Lowercase hex SHA-256 of the bytes.
    pub sha256: String,
    /// Milliseconds since epoch.
    pub created_at: i64,
}

impl ChatFile {
    pub fn of(meta: AttachmentMeta) -> Self {
        Self {
            attachment_id: meta.attachment_id,
            name: meta.name,
            mime: meta.mime,
            size: meta.size,
            sha256: meta.sha256,
            created_at: meta.created_at,
        }
    }

    pub fn into_meta(self, session_id: &str) -> AttachmentMeta {
        AttachmentMeta {
            attachment_id: self.attachment_id,
            session_id: session_id.to_string(),
            name: self.name,
            mime: self.mime,
            size: self.size,
            sha256: self.sha256,
            created_at: self.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatEnd {
    /// How many `entry` records came before.
    pub entries: u64,
    /// How many `file` records came before.
    pub files: u64,
    /// Attachments an entry points at that the store no longer has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_files: Vec<String>,
    /// Entries left out because an entry above them is gone from the store.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub missing_entries: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}
