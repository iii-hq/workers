//! Thin wrappers around the harness's `harness::function::resolve` and
//! `harness::filesystem::*` control-plane functions (contracts.md §
//! Filesystem grant control-plane functions). All three filesystem RPCs
//! respond `{session_id, roots: string[]}` — plain strings, no
//! timestamps/attribution.

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::types::Standing;

pub async fn function_resolve(iii: &IIIClient, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: "harness::function::resolve".into(),
        payload,
        action: None,
        timeout_ms: None,
    })
    .await
}

/// The decision that stands for the hold the reply is about, which an older
/// harness does not say.
pub fn standing(reply: &Value) -> Option<Standing> {
    match reply["answer"].as_str()? {
        "released" => Some(Standing::Approved),
        "ran" => Some(Standing::Ran),
        "delivered" => Some(Standing::Denied),
        _ => None,
    }
}

/// The decision that stands for the hold of a call since `pending_at`. `None`
/// when the harness does not know, or does not answer soon.
pub async fn read_standing(
    iii: &IIIClient,
    session_id: &str,
    function_call_id: &str,
    pending_at: i64,
) -> Option<Standing> {
    let read = iii.call(CallRequest {
        function_id: "harness::function::resolve".into(),
        payload: json!({
            "session_id": session_id,
            "turn_id": "",
            "function_call_id": function_call_id,
            "action": "read",
            "hold": pending_at,
        }),
        action: None,
        timeout_ms: Some(5_000),
    });
    match read.await {
        Ok(reply) => standing(&reply),
        Err(error) => {
            tracing::warn!(session_id, function_call_id, %error, "could not read the decision that stands");
            None
        }
    }
}

fn parse_roots(reply: &Value) -> Vec<String> {
    reply
        .get("roots")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The session's current durable filesystem grants (may be empty; never an
/// error on "no grants" — only on transport/RPC failure, e.g. an older
/// harness that doesn't implement this control plane yet).
pub async fn filesystem_grants(iii: &IIIClient, session_id: &str) -> Result<Vec<String>, Error> {
    let reply = iii
        .call(CallRequest {
            function_id: "harness::filesystem::grants".into(),
            payload: json!({ "session_id": session_id }),
            action: None,
            timeout_ms: None,
        })
        .await?;
    Ok(parse_roots(&reply))
}

/// Add a durable filesystem grant for the session. Returns the updated root
/// list (unused by callers today, but kept for parity with the wire
/// contract and future use).
pub async fn filesystem_grant(
    iii: &IIIClient,
    session_id: &str,
    root: &str,
) -> Result<Vec<String>, Error> {
    let reply = iii
        .call(CallRequest {
            function_id: "harness::filesystem::grant".into(),
            payload: json!({ "session_id": session_id, "root": root }),
            action: None,
            timeout_ms: None,
        })
        .await?;
    Ok(parse_roots(&reply))
}
