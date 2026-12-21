//! Calls to whoever holds a family's accounts: tmux for Claude Code's, else
//! the worker that describes them ([`super::owners`]).

use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use serde_json::Value;

/// Why an owner did not answer.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// No such function: no such worker, or one too old for it.
    Absent,
    /// No answer within the facade's bound (D129).
    Timeout,
    /// It refused with its own `{code, message, …}` object (P47: passed
    /// through).
    Refused(Value),
    /// It refused with a plain sentence (tmux's `add`, `update`, `remove`).
    Sentence(String),
    /// The bus failed (not connected, a dropped socket).
    Bus(String),
}

/// One call to an owner, bounded by `timeout_ms` (its own timeout, then a
/// guard a second later).
pub async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, CallError> {
    let request = iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    match tokio::time::timeout(Duration::from_millis(timeout_ms + 1_000), request).await {
        Err(_) => Err(CallError::Timeout),
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(classify(&error)),
    }
}

fn classify(error: &iii_sdk::errors::Error) -> CallError {
    use iii_sdk::errors::Error;
    match error {
        Error::Timeout => CallError::Timeout,
        Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND" => {
            CallError::Absent
        }
        // Its worker left while it worked on it.
        Error::Remote { code, .. } if code == "invocation_stopped" => {
            CallError::Bus(error.to_string())
        }
        Error::Remote { message, .. } | Error::Handler(message) => {
            if message.contains("function_not_found") {
                return CallError::Absent;
            }
            refusal(message)
        }
        Error::NotConnected | Error::WebSocket(_) => CallError::Bus(error.to_string()),
        other => {
            let text = other.to_string();
            if text.contains("function_not_found") {
                CallError::Absent
            } else if text.contains("timed out") {
                CallError::Timeout
            } else {
                refusal(&text)
            }
        }
    }
}

/// A handler's refusal as clients read it: the first `{` to the last `}`
/// when that is an object with a `code` (the SDK wraps it in
/// `handler error: …`), else the sentence itself.
pub fn refusal(message: &str) -> CallError {
    if let (Some(start), Some(end)) = (message.find('{'), message.rfind('}'))
        && start < end
        && let Ok(object) = serde_json::from_str::<Value>(&message[start..=end])
        && object.get("code").and_then(Value::as_str).is_some()
    {
        return CallError::Refused(object);
    }
    let sentence = message
        .trim()
        .trim_start_matches("handler error:")
        .trim()
        .to_string();
    CallError::Sentence(sentence)
}
