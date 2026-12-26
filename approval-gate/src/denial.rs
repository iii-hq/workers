//! Denial envelope assembly + text rendering (the `reason` strings are
//! ported verbatim from harness/src/approval-gate/denial.ts — they are
//! written for the model as much as the human).

use serde_json::Value;

use crate::redact::redact;
use crate::types::{
    DENIAL_SCHEMA_VERSION, DenialEnvelope, DeniedBy, MatchedConstraint, TextBlock, text_block,
};

pub const HUMAN_ONLY_RULE_ID: &str = "human_only_function";

/// The rule id of a configuration write the floor refuses
/// ([`crate::ladder::CONFIGURATION_WRITES`]).
pub const FLOOR_GUARD_RULE_ID: &str = "floor_protects_itself";

pub fn reason_for_permissions_deny(
    function_id: &str,
    rule_id: &str,
    matched: Option<&MatchedConstraint>,
) -> String {
    match matched {
        Some(m) => format!(
            "Permission denied: {function_id} matched rule {rule_id} on {} {} {}. Try different arguments or use a different function.",
            m.field,
            m.operator,
            serde_json::to_string(&m.value).unwrap_or_else(|_| "null".to_string())
        ),
        None => format!(
            "Permission denied: {function_id} matched rule {rule_id}. This function is blocked by policy; try a different function."
        ),
    }
}

pub fn permissions_deny_envelope(
    function_id: &str,
    rule_id: &str,
    matched_constraint: Option<MatchedConstraint>,
    args: &Value,
) -> DenialEnvelope {
    DenialEnvelope {
        schema_version: DENIAL_SCHEMA_VERSION,
        status: "denied".to_string(),
        denied_by: DeniedBy::Permissions,
        function_id: function_id.to_string(),
        rule_id: Some(rule_id.to_string()),
        rule_action: Some("deny".to_string()),
        reason: reason_for_permissions_deny(function_id, rule_id, matched_constraint.as_ref()),
        matched_constraint,
        args_excerpt: Some(redact(args)),
    }
}

/// A `deny` from the configured policy function: the permissions envelope,
/// with the policy's own reason in the text when it gave one.
pub fn policy_deny_envelope(
    function_id: &str,
    rule_id: &str,
    reason: Option<&str>,
    matched_constraint: Option<MatchedConstraint>,
    args: &Value,
) -> DenialEnvelope {
    let mut envelope = permissions_deny_envelope(function_id, rule_id, matched_constraint, args);
    if let Some(reason) = reason {
        envelope.reason = format!(
            "Permission denied: {function_id} matched rule {rule_id}: {reason}. Try different arguments or use a different function."
        );
    }
    envelope
}

/// The configured policy function failed or timed out: fail closed. The
/// transport error stays in the gate's log; the model reads only that the
/// policy did not answer.
pub fn policy_unavailable_envelope(function_id: &str, policy: &str) -> DenialEnvelope {
    gate_unavailable_envelope(
        function_id,
        &format!(
            "The policy {policy} did not answer, so {function_id} is denied. Try again later."
        ),
    )
}

/// A call a `never` pattern covers: the permissions envelope, with the
/// pattern as its rule and a reason that names the floor.
pub fn never_deny_envelope(function_id: &str, pattern: &str, args: &Value) -> DenialEnvelope {
    let mut envelope = permissions_deny_envelope(function_id, pattern, None, args);
    envelope.reason = format!(
        "Permission denied: {function_id} matched {pattern} in `never`: it is never callable by an agent on this deployment, in any mode. Use a different function."
    );
    envelope
}

/// A configuration write while the deployment keeps a floor: the
/// permissions envelope, with a reason that says why.
pub fn floor_guard_envelope(function_id: &str, args: &Value) -> DenialEnvelope {
    let mut envelope = permissions_deny_envelope(function_id, FLOOR_GUARD_RULE_ID, None, args);
    envelope.reason = format!(
        "Permission denied: {function_id} matched rule {FLOOR_GUARD_RULE_ID}: this deployment keeps a never / always_ask floor, and no agent may write configuration while it does, in any mode. Ask a person to change the configuration."
    );
    envelope
}

/// Operator denial via `approval::resolve`. The excerpt comes from the
/// pending record, which is already redacted — it is passed through, not
/// re-redacted.
pub fn user_deny_envelope(
    function_id: &str,
    reason: Option<&str>,
    args_excerpt: Option<Value>,
) -> DenialEnvelope {
    DenialEnvelope {
        schema_version: DENIAL_SCHEMA_VERSION,
        status: "denied".to_string(),
        denied_by: DeniedBy::User,
        function_id: function_id.to_string(),
        rule_id: None,
        rule_action: None,
        matched_constraint: None,
        args_excerpt,
        reason: reason
            .filter(|r| !r.is_empty())
            .unwrap_or("The person said no.")
            .to_string(),
    }
}

/// Fail-closed transport failure: a crashed policy worker or state outage
/// must deny, never wave calls through or hold blind.
pub fn gate_unavailable_envelope(function_id: &str, reason: &str) -> DenialEnvelope {
    DenialEnvelope {
        schema_version: DENIAL_SCHEMA_VERSION,
        status: "denied".to_string(),
        denied_by: DeniedBy::GateUnavailable,
        function_id: function_id.to_string(),
        rule_id: None,
        rule_action: None,
        matched_constraint: None,
        args_excerpt: None,
        reason: reason.to_string(),
    }
}

/// Self-escalation defense: `approval::*` targets are operator surfaces,
/// denied even under `mode: "full"`. (`configuration::*` writes are denied
/// only while a floor is set; see [`floor_guard_envelope`].)
pub fn human_only_denial(function_id: &str, args: &Value) -> DenialEnvelope {
    permissions_deny_envelope(function_id, HUMAN_ONLY_RULE_ID, None, args)
}

/// One text block carrying the envelope's reason — the `content` of a
/// deny/timeout function_result (the envelope itself rides in `details`). A
/// person's no also says whose it is and how to tell them: read as a policy's,
/// the agent reported it as a failure, in English (D-111).
pub fn render_text(envelope: &DenialEnvelope) -> Vec<TextBlock> {
    let reason = &envelope.reason;
    vec![text_block(match envelope.denied_by {
        DeniedBy::User => format!("{USER_DENIED} Reason: {reason}"),
        _ => reason.clone(),
    })]
}

const USER_DENIED: &str = "The person denied this call. It is their decision, not an error and not a \
policy: do not retry it or reach the same result another way, unless their reason says how. Start your \
reply by telling them, in the language of the conversation, that they denied it, then what was left \
undone. Never start with `FAILED:`.";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn permissions_envelope_carries_rule_and_redacted_args() {
        let envelope = permissions_deny_envelope(
            "shell::run",
            "no_shell",
            Some(MatchedConstraint {
                field: "cmd".into(),
                operator: "contains".into(),
                value: json!("rm"),
            }),
            &json!({ "cmd": "rm -rf /", "api_key": "sk_live" }),
        );
        assert_eq!(envelope.denied_by, DeniedBy::Permissions);
        assert_eq!(envelope.rule_id.as_deref(), Some("no_shell"));
        assert_eq!(envelope.rule_action.as_deref(), Some("deny"));
        assert_eq!(
            envelope.args_excerpt.unwrap()["api_key"],
            json!("<redacted>")
        );
        assert!(
            envelope
                .reason
                .contains("matched rule no_shell on cmd contains \"rm\"")
        );
        assert!(envelope.reason.contains("Try different arguments"));
    }

    #[test]
    fn permissions_reason_without_constraint() {
        let reason = reason_for_permissions_deny("shell::run", "no_shell", None);
        assert!(reason.contains("blocked by policy"));
    }

    #[test]
    fn user_envelope_defaults_reason_and_passes_excerpt_through() {
        let envelope = user_deny_envelope("shell::run", None, Some(json!({ "cmd": "ls" })));
        assert_eq!(envelope.denied_by, DeniedBy::User);
        assert_eq!(envelope.reason, "The person said no.");
        assert_eq!(envelope.args_excerpt, Some(json!({ "cmd": "ls" })));

        let custom = user_deny_envelope("shell::run", Some("too risky"), None);
        assert_eq!(custom.reason, "too risky");
    }

    #[test]
    fn human_only_uses_the_reserved_rule_id() {
        let envelope = human_only_denial("approval::set-mode", &json!({}));
        assert_eq!(envelope.rule_id.as_deref(), Some(HUMAN_ONLY_RULE_ID));
        assert_eq!(envelope.denied_by, DeniedBy::Permissions);
    }

    #[test]
    fn policy_envelope_names_the_rule_and_carries_the_policys_reason() {
        let envelope = policy_deny_envelope(
            "mail::send",
            "no_send",
            Some("not from this account"),
            None,
            &json!({ "account": "work", "password": "x" }),
        );
        assert_eq!(envelope.denied_by, DeniedBy::Permissions);
        assert_eq!(envelope.rule_id.as_deref(), Some("no_send"));
        assert_eq!(
            envelope.args_excerpt.unwrap()["password"],
            json!("<redacted>")
        );
        assert!(
            envelope
                .reason
                .contains("matched rule no_send: not from this account."),
            "{}",
            envelope.reason
        );
        let bare = policy_deny_envelope("mail::send", "no_send", None, None, &json!({}));
        assert!(bare.reason.contains("blocked by policy"), "{}", bare.reason);
    }

    #[test]
    fn never_envelope_names_the_floor() {
        let envelope = never_deny_envelope("secrets::get", "secrets::*", &json!({}));
        assert_eq!(envelope.denied_by, DeniedBy::Permissions);
        assert_eq!(envelope.rule_id.as_deref(), Some("secrets::*"));
        assert!(
            envelope
                .reason
                .contains("never callable by an agent on this deployment"),
            "{}",
            envelope.reason
        );
    }

    #[test]
    fn floor_guard_envelope_names_its_rule() {
        let envelope =
            floor_guard_envelope("configuration::set", &json!({ "id": "approval-gate" }));
        assert_eq!(envelope.denied_by, DeniedBy::Permissions);
        assert_eq!(envelope.rule_id.as_deref(), Some(FLOOR_GUARD_RULE_ID));
        assert!(envelope.reason.contains("floor"), "{}", envelope.reason);
    }

    #[test]
    fn policy_unavailable_is_gate_unavailable() {
        let envelope = policy_unavailable_envelope("mail::send", "p::check");
        assert_eq!(envelope.denied_by, DeniedBy::GateUnavailable);
        assert!(
            envelope
                .reason
                .contains("The policy p::check did not answer"),
            "{}",
            envelope.reason
        );
    }

    #[test]
    fn render_text_is_one_text_block_with_the_reason() {
        let envelope = gate_unavailable_envelope("shell::run", "policy unreachable: boom");
        let blocks = render_text(&envelope);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].block_type, "text");
        assert_eq!(blocks[0].text, "policy unreachable: boom");
    }

    #[test]
    fn a_persons_no_reaches_the_agent_as_the_persons_and_the_record_keeps_only_the_reason() {
        for (given, reason) in [
            (None, "The person said no."),
            (Some("too risky"), "too risky"),
        ] {
            let envelope = user_deny_envelope("shell::run", given, None);
            assert_eq!(envelope.reason, reason, "what the Console shows");
            let text = &render_text(&envelope)[0].text;
            for part in [
                "The person denied this call.",
                "not an error and not a policy",
                "in the language of the conversation",
                "Never start with `FAILED:`",
            ] {
                assert!(text.contains(part), "without {part:?}: {text}");
            }
            assert!(text.ends_with(reason), "{text}");
            assert!(!text.contains("operator"), "{text}");
        }
    }
}
