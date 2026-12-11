//! The policy function the gate asks about a call no inline rule matched
//! (approval-gate.md § Yaml policy dependency). Configured by
//! [`crate::config::PolicyConfig`]; absent, a call no rule matched holds.
//!
//! Request: `{ function_id, namespace?, session_id, args }`, `args` whole
//! except for credential-keyed values ([`redact_secrets`]): the policy
//! decides on the arguments, so it sees them unclipped. Reply:
//! `{ decision: "allow" | "deny" | "needs_approval", reason?, rule_id?,
//! matched_constraint? }`.
//!
//! The spec's mapping: an unparseable reply degrades to `needs_approval` (a
//! human look is the safe reading of "don't know"); a transport failure or a
//! timeout fails closed to deny (`gate_unavailable`), so a crashed policy
//! worker neither waves calls through nor piles up unattended holds. Only
//! `decision` decides what a reply is: a malformed optional field is dropped,
//! so it can never turn a `deny` into a hold.

use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::{CallRequest, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::PolicyConfig;
use crate::redact::{clip, redact, redact_secrets};
use crate::types::MatchedConstraint;

/// Default budget for one policy call.
pub const DEFAULT_POLICY_TIMEOUT_MS: u64 = 2_000;

/// A policy budget must stay below this. The harness gives the gate hook
/// 5000 ms and fails closed past it; a policy that answers `needs_approval`
/// late must leave the hold time to write its pending record.
pub const POLICY_TIMEOUT_LIMIT_MS: u64 = 4_000;

/// How the gate reaches the policy function. The engine client in
/// production; a fake in the unit tests of the decision ladder.
#[async_trait]
pub trait PolicyClient: Send + Sync {
    /// Call `function_id` with `payload`, failing after `timeout_ms`.
    async fn ask(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, String>;
}

#[async_trait]
impl PolicyClient for IIIClient {
    async fn ask(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        let client = self.clone();
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        };
        detached(async move { client.call(request).await.map_err(|e| e.to_string()) }).await
    }
}

/// Run `call` as a task of its own and wait for it. A caller that stops
/// waiting (the gate, at the end of its budget) drops only the wait: the task
/// still runs to the SDK's own deadline, whose timeout branch removes the
/// SDK's waiting reply. Dropping the SDK's future instead would leave that
/// reply registered until an answer came.
pub(crate) async fn detached<F>(call: F) -> Result<Value, String>
where
    F: Future<Output = Result<Value, String>> + Send + 'static,
{
    tokio::spawn(call)
        .await
        .map_err(|e| format!("the policy call's task ended: {e}"))?
}

/// One call, as the policy sees it.
#[derive(Debug, Clone, Serialize)]
pub struct PolicyRequest {
    pub function_id: String,
    /// The call's resolved namespace; absent from an older harness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub session_id: String,
    /// The call's arguments, with only credential-keyed values replaced.
    pub args: Value,
}

impl PolicyRequest {
    pub fn new(function_id: &str, namespace: Option<&str>, session_id: &str, args: &Value) -> Self {
        Self {
            function_id: function_id.to_string(),
            namespace: namespace.map(str::to_string),
            session_id: session_id.to_string(),
            args: redact_secrets(args),
        }
    }
}

#[derive(Debug)]
enum ReplyDecision {
    Allow,
    Deny,
    NeedsApproval,
}

/// What a `decision` must be, as a diagnostic says it.
const DECISIONS: &str = "expected one of the strings allow, deny, needs_approval";

/// A JSON value's type, for a diagnostic that must not quote the value.
fn json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// What the policy step decided.
#[derive(Debug, Clone, PartialEq)]
pub enum PolicyVerdict {
    Allow,
    Deny {
        /// The policy's `rule_id`, else the policy function's id.
        rule_id: String,
        reason: Option<String>,
        matched_constraint: Option<MatchedConstraint>,
    },
    NeedsApproval {
        reason: Option<String>,
    },
    /// The reply did not parse: held, like `needs_approval`.
    Unparseable {
        error: String,
    },
    /// Transport failure or timeout: denied (`gate_unavailable`).
    Unavailable {
        error: String,
    },
}

/// Ask the policy about one call. The gate waits `timeout_ms` and no longer,
/// so a client that never answers ends in a deny within the budget. The
/// budget also goes to the client, whose call runs detached
/// ([`detached`]) and ends at its own deadline even after the gate stopped
/// waiting.
pub async fn consult(
    client: &dyn PolicyClient,
    policy: &PolicyConfig,
    request: &PolicyRequest,
) -> PolicyVerdict {
    let payload = serde_json::to_value(request).expect("PolicyRequest serializes");
    let budget = Duration::from_millis(policy.timeout_ms);
    let asked = client.ask(&policy.function_id, payload, policy.timeout_ms);
    match tokio::time::timeout(budget, asked).await {
        Ok(Ok(reply)) => parse_reply(reply, &policy.function_id),
        Ok(Err(error)) => PolicyVerdict::Unavailable { error },
        Err(_elapsed) => PolicyVerdict::Unavailable {
            error: format!("no answer within {} ms", policy.timeout_ms),
        },
    }
}

/// Map a reply to a verdict. `default_rule_id` names a deny whose reply
/// carries no usable `rule_id`. Unknown fields are ignored: a policy may say
/// more than the gate reads.
pub fn parse_reply(reply: Value, default_rule_id: &str) -> PolicyVerdict {
    let Value::Object(fields) = reply else {
        return PolicyVerdict::Unparseable {
            error: "the reply is not an object".into(),
        };
    };
    // Only one of the three strings: serde would also read `{"allow": null}`
    // as `allow`. The diagnostic, which reaches the log, names what was
    // expected and the JSON type that came, never the value: a policy's
    // reply may carry what it was asked about.
    let decision = match fields.get("decision").map(|d| match d {
        Value::String(name) => match name.as_str() {
            "allow" => Ok(ReplyDecision::Allow),
            "deny" => Ok(ReplyDecision::Deny),
            "needs_approval" => Ok(ReplyDecision::NeedsApproval),
            _ => Err(format!("{DECISIONS}, got another string")),
        },
        other => Err(format!("{DECISIONS}, got {}", json_type(other))),
    }) {
        Some(Ok(decision)) => decision,
        Some(Err(e)) => {
            return PolicyVerdict::Unparseable {
                error: format!("decision: {e}"),
            };
        }
        None => {
            return PolicyVerdict::Unparseable {
                error: "missing field `decision`".into(),
            };
        }
    };
    let reason = text_field(&fields, "reason");
    match decision {
        ReplyDecision::Allow => PolicyVerdict::Allow,
        ReplyDecision::Deny => PolicyVerdict::Deny {
            rule_id: text_field(&fields, "rule_id").unwrap_or_else(|| default_rule_id.to_string()),
            reason,
            matched_constraint: fields
                .get("matched_constraint")
                .and_then(|c| MatchedConstraint::deserialize(c).ok())
                .map(bounded_constraint),
        },
        ReplyDecision::NeedsApproval => PolicyVerdict::NeedsApproval { reason },
    }
}

/// A string field of the reply, made fit for the model-facing message;
/// absent when missing, not a string, or blank.
fn text_field(fields: &Map<String, Value>, key: &str) -> Option<String> {
    fields.get(key).and_then(Value::as_str).and_then(model_text)
}

/// Policy text bound for a message the model reads: every run of
/// whitespace, control or bidi-format characters becomes one space, and the
/// result is clipped like an argument excerpt. `None` when nothing is left.
pub fn model_text(raw: &str) -> Option<String> {
    let collapsed = raw
        .split(|c: char| c.is_whitespace() || c.is_control() || is_format_control(c))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!collapsed.is_empty()).then(|| clip(&collapsed))
}

/// Zero-width and bidi-override characters: invisible, and able to reorder
/// what a reader sees.
fn is_format_control(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// The constraint's words go into the message too: bound them like a reason.
fn bounded_constraint(c: MatchedConstraint) -> MatchedConstraint {
    MatchedConstraint {
        field: model_text(&c.field).unwrap_or_default(),
        operator: model_text(&c.operator).unwrap_or_default(),
        value: redact(&c.value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redact::{ARGS_EXCERPT_LEN_CAP, MAX_REDACT_DEPTH};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A slow start, then no answer: the gate stops waiting at its budget and
    /// no later, and the call it stopped waiting for still runs on to its own
    /// deadline, which is where the SDK removes its waiting reply.
    #[tokio::test(start_paused = true)]
    async fn a_detached_call_outlives_the_wait_and_ends_at_its_own_deadline() {
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let call = detached(async move {
            // Setting up the request takes longer than the whole budget.
            tokio::time::sleep(Duration::from_millis(300)).await;
            // Then the SDK's own deadline passes with no answer.
            tokio::time::sleep(Duration::from_millis(200)).await;
            flag.store(true, Ordering::SeqCst);
            Err("timed out".to_string())
        });
        let started = tokio::time::Instant::now();
        assert!(
            tokio::time::timeout(Duration::from_millis(200), call)
                .await
                .is_err()
        );
        assert_eq!(started.elapsed(), Duration::from_millis(200));
        assert!(!ended.load(Ordering::SeqCst));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            ended.load(Ordering::SeqCst),
            "the call ran on to its own deadline"
        );
    }

    /// A malformed `decision` holds, and its diagnostic, which reaches the
    /// warning log, never repeats what the policy sent.
    #[test]
    fn an_unreadable_decision_is_never_quoted_in_the_diagnostic() {
        const MARKER: &str = "MARKER-7f3a-secret";
        for reply in [
            json!({ "decision": MARKER }),
            json!({ "decision": { MARKER: null } }),
            json!({ "decision": [MARKER] }),
            json!({ "decision": { "allow": MARKER } }),
        ] {
            let PolicyVerdict::Unparseable { error } = parse_reply(reply.clone(), "p") else {
                panic!("{reply} did not hold");
            };
            assert!(!error.contains(MARKER), "{error}");
            assert!(error.contains("allow, deny, needs_approval"), "{error}");
        }
    }

    /// `consult` waits exactly `timeout_ms` for a client that never answers.
    #[tokio::test(start_paused = true)]
    async fn consult_waits_exactly_its_budget() {
        struct Silent;
        #[async_trait]
        impl PolicyClient for Silent {
            async fn ask(&self, _: &str, _: Value, _: u64) -> Result<Value, String> {
                detached(async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    Err("timed out".to_string())
                })
                .await
            }
        }
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
        };
        let args = json!({});
        let request = PolicyRequest::new("mail::send", None, "s_1", &args);
        let started = tokio::time::Instant::now();
        assert!(matches!(
            consult(&Silent, &policy, &request).await,
            PolicyVerdict::Unavailable { .. }
        ));
        assert_eq!(started.elapsed(), Duration::from_millis(2_000));
    }

    #[test]
    fn allow_and_needs_approval_map_directly() {
        assert_eq!(
            parse_reply(json!({ "decision": "allow" }), "p"),
            PolicyVerdict::Allow
        );
        assert_eq!(
            parse_reply(
                json!({ "decision": "needs_approval", "reason": "sends mail" }),
                "p"
            ),
            PolicyVerdict::NeedsApproval {
                reason: Some("sends mail".into())
            }
        );
    }

    #[test]
    fn deny_carries_rule_id_reason_and_constraint() {
        assert_eq!(
            parse_reply(
                json!({
                    "decision": "deny",
                    "rule_id": "no_prod",
                    "reason": "prod is off limits",
                    "matched_constraint": { "field": "env", "operator": "equals", "value": "prod" },
                    "extra": true
                }),
                "p::check"
            ),
            PolicyVerdict::Deny {
                rule_id: "no_prod".into(),
                reason: Some("prod is off limits".into()),
                matched_constraint: Some(MatchedConstraint {
                    field: "env".into(),
                    operator: "equals".into(),
                    value: json!("prod"),
                }),
            }
        );
    }

    #[test]
    fn deny_without_rule_id_names_the_policy() {
        assert_eq!(
            parse_reply(json!({ "decision": "deny", "rule_id": "" }), "p::check"),
            PolicyVerdict::Deny {
                rule_id: "p::check".into(),
                reason: None,
                matched_constraint: None,
            }
        );
    }

    /// Only `decision` decides: a malformed optional field is dropped, so a
    /// valid deny stays a deny.
    #[test]
    fn a_malformed_optional_field_is_dropped_and_a_deny_stays_a_deny() {
        assert_eq!(
            parse_reply(
                json!({
                    "decision": "deny",
                    "rule_id": 7,
                    "reason": { "text": "no" },
                    "matched_constraint": "env == prod"
                }),
                "p::check"
            ),
            PolicyVerdict::Deny {
                rule_id: "p::check".into(),
                reason: None,
                matched_constraint: None,
            }
        );
        assert_eq!(
            parse_reply(
                json!({ "decision": "needs_approval", "reason": ["a", "b"] }),
                "p"
            ),
            PolicyVerdict::NeedsApproval { reason: None }
        );
    }

    #[test]
    fn an_unknown_or_missing_decision_is_unparseable() {
        for reply in [
            json!(null),
            json!("allow"),
            json!([{ "decision": "allow" }]),
            json!({}),
            json!({ "decision": null }),
            json!({ "decision": "maybe" }),
            json!({ "decision": "ALLOW" }),
            json!({ "decision": 1, "rule_id": "r" }),
            // Not a string: serde would read these maps as the variant.
            json!({ "decision": { "allow": null } }),
            json!({ "decision": { "deny": null } }),
            json!({ "verdict": "deny" }),
        ] {
            assert!(
                matches!(
                    parse_reply(reply.clone(), "p"),
                    PolicyVerdict::Unparseable { .. }
                ),
                "{reply}"
            );
        }
    }

    /// The policy's words reach the model: one line, clipped.
    #[test]
    fn reply_text_is_collapsed_and_clipped() {
        let long = "x".repeat(ARGS_EXCERPT_LEN_CAP * 2);
        let PolicyVerdict::Deny {
            rule_id,
            reason,
            matched_constraint,
        } = parse_reply(
            json!({
                "decision": "deny",
                "rule_id": format!("no\u{202E}_send\n\n{long}"),
                "reason": "line one\n\tline\u{0007} two  ",
                "matched_constraint": { "field": "a\nb", "operator": "eq", "value": long }
            }),
            "p",
        )
        else {
            panic!("expected deny");
        };
        assert!(rule_id.starts_with("no _send x"), "{rule_id}");
        assert_eq!(rule_id.chars().count(), ARGS_EXCERPT_LEN_CAP + 1);
        assert_eq!(reason.as_deref(), Some("line one line two"));
        let constraint = matched_constraint.unwrap();
        assert_eq!(constraint.field, "a b");
        assert_eq!(
            constraint.value.as_str().unwrap().chars().count(),
            ARGS_EXCERPT_LEN_CAP + 1
        );
        assert_eq!(model_text(" \n\u{200B} "), None);
    }

    /// The policy decides on the arguments, so it gets them whole: only
    /// credential-keyed values are replaced. Padding a call past the excerpt
    /// cap or nesting it deep must not hide anything from the policy.
    #[test]
    fn the_request_keeps_args_whole_but_credentials_and_omits_a_missing_namespace() {
        let padded = format!("{}rm -rf /", " ".repeat(ARGS_EXCERPT_LEN_CAP * 2));
        let mut deep = json!({ "cmd": "rm -rf /" });
        for _ in 0..(MAX_REDACT_DEPTH + 5) {
            deep = json!([deep]);
        }
        let request = PolicyRequest::new(
            "mail::send",
            None,
            "s_1",
            &json!({ "account": "work", "api_key": "sk_live", "body": padded, "deep": deep }),
        );
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({
                "function_id": "mail::send",
                "session_id": "s_1",
                "args": { "account": "work", "api_key": "<redacted>", "body": padded, "deep": deep }
            })
        );
        let request = PolicyRequest::new("mail::send", Some("laptop"), "s_1", &json!({}));
        assert_eq!(
            serde_json::to_value(&request).unwrap()["namespace"],
            json!("laptop")
        );
    }
}
