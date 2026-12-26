//! `approval::*` — resolve held function calls (optional `approval-gate` worker).

use iii_sdk::CallRequest;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde_json::json;

use crate::types::ApprovalCallback;

fn resolve_payload(
    session_id: &str,
    function_call_id: &str,
    allow: bool,
    namespace: Option<&str>,
    pending_at: Option<i64>,
) -> serde_json::Value {
    let mut payload = json!({
        "session_id": session_id,
        "function_call_id": function_call_id,
        "decision": if allow { "allow" } else { "deny" },
    });
    if let Some(ns) = namespace {
        payload["namespace"] = json!(ns);
    }
    if let Some(at) = pending_at {
        payload["pending_at"] = json!(at);
    }
    payload
}

fn approve_always_payload(
    session_id: &str,
    function_id: &str,
    namespace: Option<&str>,
) -> serde_json::Value {
    let mut payload = json!({ "session_id": session_id, "function_id": function_id });
    if let Some(ns) = namespace {
        payload["namespace"] = json!(ns);
    }
    payload
}

/// What the gate said of a decision.
pub struct Answer {
    /// `false` when the call was already answered, or is held for something
    /// else than what the card shows.
    pub counted: bool,
    /// The decision that came first, when the gate says it.
    pub standing: Option<String>,
}

/// Decide the held call that the card (`cb`) shows.
pub async fn resolve(
    iii: &IIIClient,
    cb: &ApprovalCallback,
    allow: bool,
    timeout_ms: u64,
) -> Result<Answer, Error> {
    let payload = resolve_payload(
        &cb.session_id,
        &cb.function_call_id,
        allow,
        cb.namespace.as_deref(),
        cb.pending_at,
    );
    let answer = iii
        .call(CallRequest {
            function_id: "approval::resolve".into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await?;
    Ok(Answer {
        counted: answer["resolved"] != false,
        standing: answer["standing"].as_str().map(str::to_owned),
    })
}

pub async fn approve_always(
    iii: &IIIClient,
    session_id: &str,
    function_id: &str,
    namespace: Option<&str>,
    timeout_ms: u64,
) -> Result<(), Error> {
    let payload = approve_always_payload(session_id, function_id, namespace);
    iii.call(CallRequest {
        function_id: "approval::approve-always".into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_names_the_call_and_the_hold_its_card_shows() {
        let token = ApprovalCallback::token("call_7", Some(1_700));
        assert_eq!(ApprovalCallback::read(&token), ("call_7", Some(1_700)));
        assert_eq!(
            resolve_payload("s", "call_7", true, None, Some(1_700))["pending_at"],
            1_700
        );
        // A card posted before this carries the call alone.
        assert_eq!(ApprovalCallback::read("call_7"), ("call_7", None));
        assert_eq!(ApprovalCallback::read("a@b"), ("a@b", None));
    }

    #[test]
    fn requests_omit_namespace_when_none() {
        assert!(
            resolve_payload("s", "c", true, None, None)
                .get("namespace")
                .is_none()
        );
        assert!(
            approve_always_payload("s", "f", None)
                .get("namespace")
                .is_none()
        );
    }

    #[test]
    fn requests_carry_namespace_when_set() {
        assert_eq!(
            resolve_payload("s", "c", false, Some("laptop"), None)["namespace"],
            "laptop"
        );
        assert_eq!(
            approve_always_payload("s", "f", Some("laptop"))["namespace"],
            "laptop"
        );
    }

    #[test]
    fn old_callback_without_namespace_still_parses() {
        let old = json!({
            "session_id": "s", "function_call_id": "c", "function_id": "f",
            "channel": "C1", "message_ts": "1.2",
        });
        let cb: ApprovalCallback = serde_json::from_value(old).unwrap();
        assert!(cb.namespace.is_none());
        assert!(
            serde_json::to_value(&cb)
                .unwrap()
                .get("namespace")
                .is_none()
        );
    }
}
