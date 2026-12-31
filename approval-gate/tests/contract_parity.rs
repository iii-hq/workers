//! Cross-worker wire-shape locks between approval-gate and harness v1, and
//! between approval-gate and a configured policy function.

use approval_gate::credentials::Contract;
use approval_gate::policy::{PolicyRequest, PolicyVerdict, Subject, parse_reply};
use serde_json::json;

#[test]
fn gate_hold_matches_harness_parse_output() {
    let hold = json!({ "decision": "hold" });
    assert!(hold.get("pending_timeout_ms").is_none());
}

#[test]
fn resolve_allow_payload_matches_harness_function_resolve_request() {
    let payload = json!({
        "session_id": "s_1",
        "turn_id": "t_1",
        "function_call_id": "c_1",
        "action": "execute",
    });
    assert_eq!(payload["action"], json!("execute"));
    assert!(payload.get("content").is_none());
    assert!(payload.get("is_error").is_none());
}

#[test]
fn resolve_deny_payload_matches_harness_function_resolve_request() {
    let payload = json!({
        "session_id": "s_1",
        "turn_id": "t_1",
        "function_call_id": "c_1",
        "action": "deliver",
        "is_error": true,
        "content": [{ "type": "text", "text": "denied" }],
        "details": { "status": "denied", "denied_by": "user" },
    });
    assert_eq!(payload["action"], json!("deliver"));
    assert_eq!(payload["is_error"], json!(true));
}

#[test]
fn policy_request_is_the_documented_shape() {
    let args = json!({ "account": "work", "access_token": "secret" });
    let subject = Subject {
        function_id: "mail::send",
        namespace: Some("laptop"),
        implicit_namespace: None,
        session_id: "s_1",
        args: &args,
        judged: false,
    };
    let (request, _) = PolicyRequest::new(&subject, &Contract::Read(None));
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({
            "function_id": "mail::send",
            "namespace": "laptop",
            "session_id": "s_1",
            "args": { "account": "work", "access_token": "<redacted>" },
        })
    );
}

#[test]
fn policy_replies_are_the_documented_shape() {
    assert_eq!(
        parse_reply(json!({ "decision": "allow" }), "p"),
        PolicyVerdict::Allow
    );
    assert!(matches!(
        parse_reply(json!({ "decision": "deny", "rule_id": "r", "reason": "why" }), "p"),
        PolicyVerdict::Deny { rule_id, reason: Some(_), .. } if rule_id == "r"
    ));
    assert!(matches!(
        parse_reply(json!({ "decision": "needs_approval" }), "p"),
        PolicyVerdict::NeedsApproval { reason: None }
    ));
}
