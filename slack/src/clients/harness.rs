//! `harness::send` / `stop` / `status` — turn execution.

use iii_sdk::CallRequest;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::ModelRef;

#[derive(Debug, Clone, Serialize)]
pub struct SendRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The text, or a user message with blocks.
    pub message: Value,
    pub model: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<SendOptions>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SendOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionsPolicy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// What the person typed, of a message with more in it; empty when nothing in
    /// it is theirs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_text: Option<String>,
    /// The message is this worker's own word to the agent: what it tells it, in a
    /// sentence for the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FunctionsPolicy {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SendResponse {
    pub session_id: String,
    pub turn_id: String,
    #[serde(default)]
    pub accepted: bool,
}

pub async fn send(
    iii: &IIIClient,
    req: SendRequest,
    timeout_ms: u64,
) -> Result<SendResponse, Error> {
    let value = iii
        .call(CallRequest {
            function_id: "harness::send".into(),
            payload: serde_json::to_value(&req).unwrap_or(Value::Null),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await?;
    serde_json::from_value(value).map_err(|e| Error::Handler(format!("harness::send: {e}")))
}

/// Whether there was a turn to stop.
pub async fn stop(iii: &IIIClient, session_id: &str, timeout_ms: u64) -> Result<bool, Error> {
    let answer = iii
        .call(CallRequest {
            function_id: "harness::stop".into(),
            payload: json!({ "session_id": session_id }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await?;
    Ok(answer["stopping"] == true)
}

pub fn metadata(channel: &str, thread_ts: &str, model: &ModelRef) -> Value {
    json!({
        "surface": "slack",
        "slack_channel": channel,
        "slack_thread_ts": thread_ts,
        "model": model.id,
        "provider": model.provider,
    })
}
