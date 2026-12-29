//! Calls to whoever holds a family's accounts: tmux for Claude Code's, else
//! the worker that describes them ([`super::owners`]).

use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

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

/// The engine's description of a function.
const FUNCTION_INFO_ID: &str = "engine::functions::info";
/// How long the engine gets to describe one.
const INFO_MS: u64 = 2_000;

/// What `function_id` takes, as the engine describes it now; `None` when it
/// doesn't, or has no schema for it.
pub async fn request_schema(iii: &IIIClient, function_id: &str) -> Option<Value> {
    let payload = json!({ "function_id": function_id });
    match call(iii, FUNCTION_INFO_ID, payload, INFO_MS).await {
        Ok(info) => Some(info["request_schema"].clone()).filter(Value::is_object),
        Err(error) => {
            tracing::debug!(?error, %function_id, "its schema could not be read");
            None
        }
    }
}

/// Whether a worker turned a payload down for its shape (a field it misses
/// or doesn't know), not for what it says: its SDK's words when the payload
/// doesn't deserialize, or an engine's code for one its schema refuses.
pub fn refused_shape(error: &CallError) -> bool {
    match error {
        CallError::Sentence(text) => ["missing field", "unknown field", "invalid type"]
            .iter()
            .any(|words| text.contains(words)),
        CallError::Refused(object) => matches!(
            object["code"].as_str(),
            Some("invalid_params" | "invalid_payload" | "validation_failed")
        ),
        _ => false,
    }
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
        Ok(Err(error)) => Err(classify(function_id, &error)),
    }
}

/// What `error` says of the call to `function_id`. "Not found" is about that
/// function only when it can be: an owner passes on the same code when it is
/// one of its own calls that found nothing.
fn classify(function_id: &str, error: &iii_sdk::errors::Error) -> CallError {
    use iii_sdk::errors::Error;
    match error {
        Error::Timeout => CallError::Timeout,
        Error::NotConnected | Error::WebSocket(_) => CallError::Bus(error.to_string()),
        Error::Remote { code, message, .. } => match code.as_str() {
            "function_not_found" | "NOT_FOUND" if !names_another(function_id, message) => {
                CallError::Absent
            }
            // Its worker left while it worked on it.
            "invocation_stopped" => CallError::Bus(error.to_string()),
            _ => refusal(message),
        },
        // No code: the words, when they name the function.
        other => {
            let text = other.to_string();
            let not_found = text.contains("function_not_found") || text.contains("not found");
            if not_found && functions_in(&text).any(|named| named == function_id) {
                CallError::Absent
            } else if !matches!(other, Error::Handler(_)) && text.contains("timed out") {
                CallError::Timeout
            } else {
                refusal(&text)
            }
        }
    }
}

/// Whether nobody was there to take the call of `function_id`: not when a function it called
/// itself is missing.
pub(crate) fn is_absent(function_id: &str, error: &iii_sdk::errors::Error) -> bool {
    matches!(classify(function_id, error), CallError::Absent)
}

/// Whether `message` is about other functions than `function_id`. The SDK of
/// a worker that lacks a function names none.
fn names_another(function_id: &str, message: &str) -> bool {
    let mut named = functions_in(message).peekable();
    named.peek().is_some() && named.all(|named| named != function_id)
}

/// The function ids `text` names.
fn functions_in(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || "_-:.".contains(c)))
        .map(|word| word.trim_matches(['.', ':']))
        .filter(|word| word.contains("::"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::errors::Error;

    // Prevents: a family lost because its worker calls something this engine
    // hasn't, or kept once its worker left.
    #[test]
    fn a_function_is_absent_only_when_it_is_the_one_not_found() {
        const LIST: &str = "provider::acme::accounts::list";
        let remote = |code: &str, message: &str| {
            let error = Error::Remote {
                code: code.into(),
                message: message.into(),
                stacktrace: None,
            };
            classify(LIST, &error)
        };
        // The engine's words, and those of a worker that lacks it.
        for message in [
            "Function provider::acme::accounts::list not found in namespace default.",
            "Function not found",
        ] {
            assert_eq!(remote("function_not_found", message), CallError::Absent);
        }
        // A call of its own that found nothing, passed on with its code or in
        // words.
        let own = "Function secrets::get not found in namespace default.";
        let said = CallError::Sentence(own.into());
        assert_eq!(remote("function_not_found", own), said);
        assert_eq!(remote("invocation_failed", own), said);
        let words = format!("remote error (function_not_found): {own}");
        assert_eq!(
            remote("invocation_failed", &format!("handler error: {words}")),
            CallError::Sentence(words.clone())
        );
        assert!(matches!(
            classify(LIST, &Error::Handler(words)),
            CallError::Sentence(_)
        ));
        // With no code, its own words say it.
        let gone = format!("function_not_found: {LIST}");
        assert_eq!(classify(LIST, &Error::Runtime(gone)), CallError::Absent);
        assert!(matches!(
            remote("invocation_stopped", "gone"),
            CallError::Bus(_)
        ));
    }
}
