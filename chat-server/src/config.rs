//! The `chat-server` configuration entry.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CONFIG_ID: &str = "chat-server";
pub const CONFIG_NAME: &str = "Chat server";
pub const CONFIG_DESCRIPTION: &str =
    "Where the team's messages are kept, and how large a file may be.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ChatServerConfig {
    /// Folder of the messages and files. Relative paths resolve from the
    /// Compose project directory. Read when the worker starts.
    pub data_path: String,
    /// The largest file a person can send, in megabytes (1 to 200). Read when
    /// the worker starts.
    #[schemars(range(min = 1, max = 200))]
    pub max_file_mb: u64,
    /// Let the person of this machine use the chat from this same engine,
    /// under the host's name in `identity`, without a token. Leave it off on
    /// a computer that several people reach directly: any of them could be
    /// the host.
    pub host_can_chat: bool,
}

impl Default for ChatServerConfig {
    fn default() -> Self {
        Self {
            data_path: iii_worker_paths::default_path("data/chat-server"),
            max_file_mb: 25,
            host_can_chat: false,
        }
    }
}

impl ChatServerConfig {
    /// The stored value with what can not be used replaced, so that a file
    /// half edited never takes the chat down.
    pub fn read(value: &Value) -> Self {
        let mut config: Self = serde_json::from_value(value.clone()).unwrap_or_default();
        if config.data_path.trim().is_empty() {
            config.data_path = Self::default().data_path;
        }
        config.max_file_mb = config.max_file_mb.clamp(1, 200);
        config
    }

    pub fn folder(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_path)
    }

    pub fn max_file_bytes(&self) -> u64 {
        self.max_file_mb * 1024 * 1024
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

pub fn schema() -> Value {
    serde_json::to_value(schemars::schema_for!(ChatServerConfig)).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_not_be_used_is_replaced() {
        let read = |value| ChatServerConfig::read(&value);
        assert_eq!(read(json!(null)), ChatServerConfig::default());
        assert_eq!(read(json!({ "max_file_mb": 0 })).max_file_mb, 1);
        assert_eq!(
            read(json!({ "max_file_mb": "big" })),
            ChatServerConfig::default()
        );
        assert_eq!(
            read(json!({ "data_path": " " })).data_path,
            "data/chat-server"
        );
        assert_eq!(
            read(json!({ "data_path": "/srv/chat" })).folder(),
            PathBuf::from("/srv/chat")
        );
    }
}
