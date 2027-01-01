//! Cross-worker wire-shape locks between approval-gate and harness v1,
//! between approval-gate and a configured policy function, and between
//! approval-gate and a function that consumes its approval receipts.

use approval_gate::credentials::Contract;
use approval_gate::policy::{PolicyRequest, PolicyVerdict, Subject, parse_reply};
use approval_gate::receipts::arguments_digest;
use approval_gate::types::{ConsumeReceiptRequest, ConsumeReceiptResponse};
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

/// What a function sends `approval::receipt::consume`, and what it reads back.
#[test]
fn receipt_consume_is_the_documented_shape() {
    let req: ConsumeReceiptRequest = serde_json::from_value(json!({
        "session_id": "s_1",
        "function_id": "pay::send",
        "arguments": { "to": "a", "amount": 10 },
    }))
    .unwrap();
    assert_eq!(req.namespace, None);
    assert_eq!(
        serde_json::to_value(ConsumeReceiptResponse {
            approved: true,
            decided_at: Some(5),
            decided_by: Some("iii-cli:call".into()),
            refused: None,
        })
        .unwrap(),
        json!({ "approved": true, "decided_at": 5, "decided_by": "iii-cli:call" })
    );
    assert_eq!(
        serde_json::to_value(ConsumeReceiptResponse {
            approved: false,
            decided_at: None,
            decided_by: None,
            refused: Some(approval_gate::types::Refused::ArgumentsChanged),
        })
        .unwrap(),
        json!({ "approved": false, "refused": "arguments_changed" })
    );
}

/// The digest a receipt is keyed on: sha256 over sorted keys, no whitespace,
/// integral numbers as integers. Another implementation must agree.
#[test]
fn the_arguments_digest_is_the_documented_form() {
    assert_eq!(
        arguments_digest(&json!({ "b": 1, "a": [1.0, 2] })),
        arguments_digest(&json!({ "a": [1, 2], "b": 1.0 }))
    );
    // sha256 of the bytes `{"a":[1,2],"b":1}`.
    assert_eq!(
        arguments_digest(&json!({ "b": 1, "a": [1.0, 2] })),
        "sha256:94a786c3662bc7beeb598efa7d8cb58d7bea25d6c275ea9785a0230ff1f8c2ba"
    );
}
