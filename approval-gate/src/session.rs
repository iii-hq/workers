//! Thin `session::get` wrapper around `iii.call()`.

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// `timeout` goes to the SDK, whose own timer then ends the call and drops
/// its waiting reply. The gate runs this detached (`policy::detached`), so
/// the call reaches that timer even after the gate stopped waiting.
pub async fn get(
    iii: &IIIClient,
    session_id: &str,
    timeout: std::time::Duration,
) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: "session::get".into(),
        payload: json!({ "session_id": session_id }),
        action: None,
        timeout_ms: Some(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX)),
    })
    .await
}
