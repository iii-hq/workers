//! Worker manifest generation.

use serde::Serialize;

use crate::config::QueueConfig;
use crate::functions::{
    DEFINE_QUEUE_FN_ID, DISCARD_MESSAGE_FN_ID, DLQ_MESSAGES_FN_ID, DLQ_TOPICS_FN_ID,
    ENQUEUE_FUNCTION_FN_ID, LIST_TOPICS_FN_ID, PUBLISH_FN_ID, QUEUE_DEAD_FN_ID,
    QUEUE_DISCARD_FN_ID, QUEUE_DISCARD_MESSAGES_FN_ID, QUEUE_ENQUEUE_FN_ID, QUEUE_FIND_FN_ID,
    QUEUE_PUBLISH_FN_ID, QUEUE_REDRIVE_FN_ID, QUEUE_REDRIVE_MESSAGE_FN_ID,
    QUEUE_REDRIVE_MESSAGES_FN_ID, QUEUE_REPLACE_FN_ID, QUEUE_STATS_FN_ID, QUEUE_TOPICS_FN_ID,
    QUEUE_WAITING_FN_ID, REDRIVE_FN_ID, REDRIVE_MESSAGE_FN_ID, TOPIC_STATS_FN_ID,
};
use crate::on_message::ON_MESSAGE_FN;
use crate::overview::{OPTIONS_FN_ID, OVERVIEW_FN_ID};

#[derive(Debug, Serialize)]
pub struct ModuleManifest {
    pub name: String,
    pub version: String,
    pub description: String,
    pub default_config: serde_json::Value,
    pub config_schema: serde_json::Value,
    pub functions: Vec<String>,
    pub supported_targets: Vec<String>,
}

pub fn build_manifest() -> ModuleManifest {
    ModuleManifest {
        name: "queue".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        description: "Durable queue worker for iii.".to_string(),
        default_config: QueueConfig::packaged_default().to_json(),
        config_schema: QueueConfig::json_schema(),
        functions: [
            DEFINE_QUEUE_FN_ID,
            ENQUEUE_FUNCTION_FN_ID,
            PUBLISH_FN_ID,
            REDRIVE_FN_ID,
            REDRIVE_MESSAGE_FN_ID,
            DISCARD_MESSAGE_FN_ID,
            LIST_TOPICS_FN_ID,
            TOPIC_STATS_FN_ID,
            DLQ_TOPICS_FN_ID,
            DLQ_MESSAGES_FN_ID,
            OVERVIEW_FN_ID,
            OPTIONS_FN_ID,
            QUEUE_TOPICS_FN_ID,
            QUEUE_STATS_FN_ID,
            QUEUE_DEAD_FN_ID,
            QUEUE_FIND_FN_ID,
            QUEUE_WAITING_FN_ID,
            QUEUE_REDRIVE_FN_ID,
            QUEUE_REDRIVE_MESSAGE_FN_ID,
            QUEUE_REDRIVE_MESSAGES_FN_ID,
            QUEUE_REPLACE_FN_ID,
            QUEUE_DISCARD_FN_ID,
            QUEUE_DISCARD_MESSAGES_FN_ID,
            QUEUE_PUBLISH_FN_ID,
            QUEUE_ENQUEUE_FN_ID,
            ON_MESSAGE_FN,
        ]
        .map(str::to_string)
        .to_vec(),
        supported_targets: vec![option_env!("TARGET").unwrap_or("unknown").to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_has_queue_identity_and_interfaces() {
        let value = serde_json::to_value(build_manifest()).unwrap();
        assert_eq!(value["name"], "queue");
        let functions = value["functions"].as_array().unwrap();
        assert_eq!(functions.len(), 26);
        assert!(functions.iter().any(|id| id == DEFINE_QUEUE_FN_ID));
        assert!(functions.iter().any(|id| id == ON_MESSAGE_FN));
        assert!(functions.iter().any(|id| id == ENQUEUE_FUNCTION_FN_ID));
        assert!(value["config_schema"].is_object());
        assert_eq!(value["default_config"]["subscriber_retention_ms"], 30_000);
        assert_eq!(
            value["config_schema"]["properties"]["subscriber_retention_ms"]["default"],
            30_000
        );
    }
}
