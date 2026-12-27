//! The `chat-client` configuration entry.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CONFIG_ID: &str = "chat-client";
pub const CONFIG_NAME: &str = "Team chat";
pub const CONFIG_DESCRIPTION: &str =
    "Which team's chat this machine opens, and where it keeps its copy.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ChatClientConfig {
    /// Folder of this machine's copy of the messages, readable by its user
    /// only. Relative paths resolve from the Compose project directory. Read
    /// when the worker starts.
    pub data_path: String,
    /// The team to open when this machine is on several: `host[:port]`, as
    /// the chat's team menu sets it.
    pub server: String,
}

impl Default for ChatClientConfig {
    fn default() -> Self {
        Self {
            data_path: iii_worker_paths::default_path("data/chat-client"),
            server: String::new(),
        }
    }
}

impl ChatClientConfig {
    pub fn read(value: &Value) -> Self {
        let mut config: Self = serde_json::from_value(value.clone()).unwrap_or_default();
        if config.data_path.trim().is_empty() {
            config.data_path = Self::default().data_path;
        }
        config.server = config.server.trim().to_owned();
        config
    }

    pub fn folder(&self) -> PathBuf {
        iii_worker_paths::resolve_path(&self.data_path)
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

pub fn schema() -> Value {
    serde_json::to_value(schemars::schema_for!(ChatClientConfig)).unwrap_or(Value::Null)
}
