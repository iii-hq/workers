//! `approval::*` — resolve held function calls (optional `approval-gate` worker).

use iii_sdk::CallRequest;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde_json::json;

use crate::types::ApprovalCallback;

fn resolve_payload(cb: &ApprovalCallback, allow: bool) -> serde_json::Value {
    let mut payload = json!({
        "session_id": cb.session_id,
        "function_call_id": cb.function_call_id,
        "decision": if allow { "allow" } else { "deny" },
    });
    if let Some(ns) = &cb.namespace {
        payload["namespace"] = json!(ns);
    }
    if let Some(pending_at) = cb.pending_at {
        payload["pending_at"] = json!(pending_at);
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

/// Whether the call was there to decide: not when it was decided elsewhere, or its
/// turn ended, or it is held again since the card was sent.
pub async fn resolve(
    iii: &IIIClient,
    cb: &ApprovalCallback,
    allow: bool,
    timeout_ms: u64,
) -> Result<bool, Error> {
    let payload = resolve_payload(cb, allow);
    let answer = iii
        .call(CallRequest {
            function_id: "approval::resolve".into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await?;
    Ok(answer["resolved"] != false)
}

/// A held call, as the gate keeps it.
pub struct Held {
    /// Somebody approved it, and it runs.
    pub approved: bool,
}

/// The hold the card is for, `None` once it is decided or its turn ended, also
/// when the same call is held again.
pub async fn held(
    iii: &IIIClient,
    cb: &ApprovalCallback,
    timeout_ms: u64,
) -> Result<Option<Held>, Error> {
    let answer = iii
        .call(CallRequest {
            function_id: "approval::get-pending".into(),
            payload: json!({ "session_id": cb.session_id,
                "function_call_id": cb.function_call_id }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await?;
    let held = answer
        .get("pending")
        .filter(|held| !held.is_null() && cb.pending_at.is_none_or(|at| held["pending_at"] == at));
    Ok(held.map(|held| Held {
        approved: held["approved"] == true,
    }))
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

    /// A card, with `more` than a card of the first version kept.
    fn card(more: serde_json::Value) -> ApprovalCallback {
        let mut card = json!({
            "session_id": "s", "function_call_id": "c", "function_id": "f",
            "channel": "C1", "message_ts": "1.2",
        });
        let more = more.as_object().unwrap().clone();
        card.as_object_mut().unwrap().extend(more);
        serde_json::from_value(card).unwrap()
    }

    #[test]
    fn requests_omit_namespace_and_hold_when_none() {
        let payload = resolve_payload(&card(json!({})), true);
        assert!(payload.get("namespace").is_none());
        assert!(payload.get("pending_at").is_none());
        assert!(
            approve_always_payload("s", "f", None)
                .get("namespace")
                .is_none()
        );
    }

    #[test]
    fn requests_carry_namespace_and_hold_when_set() {
        let held = card(json!({ "namespace": "laptop", "pending_at": 7 }));
        let payload = resolve_payload(&held, false);
        assert_eq!(payload["namespace"], "laptop");
        assert_eq!(payload["pending_at"], 7);
        assert_eq!(
            approve_always_payload("s", "f", Some("laptop"))["namespace"],
            "laptop"
        );
    }

    #[test]
    fn old_callback_without_namespace_or_hold_still_parses() {
        let cb = card(json!({}));
        assert!(cb.namespace.is_none() && cb.pending_at.is_none());
        let stored = serde_json::to_value(&cb).unwrap();
        assert!(stored.get("namespace").is_none());
        assert!(stored.get("pending_at").is_none());
    }
}
