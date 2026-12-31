//! The policy function the gate asks about a call no inline rule matched, and
//! about a function that would say what a held call does ([`crate::describe`])
//! (approval-gate.md § Yaml policy dependency). Configured by
//! [`crate::config::PolicyConfig`]; absent, a call no rule matched holds.
//!
//! Request: `{ function_id, namespace?, session_id, args, judged? }`, `args` whole
//! except for credentials ([`credentials::for_policy`]): values under
//! credential-named keys, values the called function's contract marks
//! `writeOnly`, and every value when that contract cannot be read. The
//! policy decides on the arguments, so it sees the rest unclipped. Reply:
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

use iii_sdk::{CallRequest, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::PolicyConfig;
use crate::credentials::{self, Contract, Withheld};
use crate::redact::{REDACTED, clip, redact};
use crate::types::MatchedConstraint;

/// Default budget for one policy call.
pub const DEFAULT_POLICY_TIMEOUT_MS: u64 = 2_000;

/// A policy budget must stay below this. The harness gives the gate hook
/// 5000 ms and fails closed past it; a policy that answers `needs_approval`
/// late must leave the hold time to write its pending record.
pub const POLICY_TIMEOUT_LIMIT_MS: u64 = 4_000;
// The policy's limit leaves the hook time to hold: keep it below what the hook
// has once time is kept back for writing the record.
const _: () = assert!(
    POLICY_TIMEOUT_LIMIT_MS
        < crate::configuration::HOOK_TIMEOUT_MS - crate::configuration::HOLD_WRITE_RESERVE_MS
);

/// One policy call, owning what it needs, so [`consult`] can run it detached.
pub type PolicyCall = std::pin::Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

/// One contract lookup: the called function's `request_format`, `None` when
/// it registered none.
pub type ContractCall =
    std::pin::Pin<Box<dyn Future<Output = Result<Option<Value>, String>> + Send>>;

/// The most of a policy's budget the contract lookup may take (and at most
/// half of it); the policy call gets what is left.
pub const CONTRACT_LOOKUP_BUDGET_MS: u64 = 500;

/// One mark lookup: whether the function's worker says a person must allow
/// each of its calls.
pub type MarkCall = std::pin::Pin<Box<dyn Future<Output = Result<Mark, String>> + Send>>;

/// The metadata key a worker marks a function with: `true` when a person must
/// allow each call.
pub const NEEDS_HUMAN: &str = "needs_human";

/// The [`NEEDS_HUMAN`] value that no `approved_always` grant lifts.
pub const EACH_TIME: &str = "each_time";

/// What a function's own worker says about a person allowing its calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    None,
    /// A person allows each call, unless they allowed it always.
    NeedsHuman,
    /// A person allows each call. `description`: the function's own, for them
    /// to read.
    EachTime {
        description: Option<String>,
    },
}

/// Nothing, `null` and `false` leave the decision to the deployment, so a
/// worker cannot free its own functions. A value nobody knows, a misspelled
/// [`EACH_TIME`] say, counts as the stricter mark.
fn mark_of(info: &Value) -> Mark {
    match info
        .get("metadata")
        .and_then(|metadata| metadata.get(NEEDS_HUMAN))
    {
        None | Some(Value::Null | Value::Bool(false)) => Mark::None,
        Some(Value::Bool(true)) => Mark::NeedsHuman,
        Some(value) => {
            if value != EACH_TIME {
                tracing::warn!(
                    function_id = %info["function_id"],
                    "`metadata.needs_human` is neither true, false nor \"each_time\"; taking it as \"each_time\""
                );
            }
            Mark::EachTime {
                description: info
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }
        }
    }
}

/// How the gate reaches the policy function and the engine's registry. The
/// engine client in production; a fake in the unit tests of the decision
/// ladder.
pub trait PolicyClient: Send + Sync {
    /// The call of `function_id` with `payload`, ending after `timeout_ms`.
    /// An error is a failure's kind, never a remote message.
    fn ask(&self, function_id: &str, payload: Value, timeout_ms: u64) -> PolicyCall;

    /// The `request_format` `function_id` registered in `namespace`, read
    /// from the engine (`engine::functions::info`, whose reply calls it
    /// `request_schema`) and ending after `timeout_ms`. An error is a
    /// failure's kind, never a remote message.
    fn request_format(
        &self,
        function_id: &str,
        namespace: Option<&str>,
        timeout_ms: u64,
    ) -> ContractCall;

    /// How `function_id` in `namespace` is marked ([`NEEDS_HUMAN`]), ending
    /// after `timeout_ms`. A function the engine does not know in `namespace`
    /// has no mark: its call fails by itself. An error is a failure's kind, and
    /// makes the call ask a person; so does a client that cannot read marks.
    fn needs_human(
        &self,
        _function_id: &str,
        _namespace: Option<&str>,
        _timeout_ms: u64,
    ) -> MarkCall {
        Box::pin(async { Err("no registry to read marks from".to_string()) })
    }
}

/// The `request_format` in the engine's answer about a function.
pub(crate) fn format_of(info: &Value) -> Option<Value> {
    ["request_schema", "request_format"]
        .iter()
        .find_map(|key| info.get(*key).filter(|f| !f.is_null()))
        .cloned()
}

/// The engine's answer about one function (`engine::functions::info`).
fn info_request(function_id: &str, namespace: Option<&str>, timeout_ms: u64) -> CallRequest {
    let mut payload = json!({ "function_id": function_id });
    if let Some(namespace) = namespace {
        payload["namespace"] = json!(namespace);
    }
    CallRequest {
        function_id: "engine::functions::info".to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    }
}

impl PolicyClient for IIIClient {
    fn ask(&self, function_id: &str, payload: Value, timeout_ms: u64) -> PolicyCall {
        let client = self.clone();
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        };
        Box::pin(async move { client.call(request).await.map_err(|e| error_kind(&e)) })
    }

    fn request_format(
        &self,
        function_id: &str,
        namespace: Option<&str>,
        timeout_ms: u64,
    ) -> ContractCall {
        let client = self.clone();
        let request = info_request(function_id, namespace, timeout_ms);
        Box::pin(async move {
            let info = client.call(request).await.map_err(|e| error_kind(&e))?;
            // Anything but the engine's object for the function is unread.
            if !info.is_object() {
                return Err(format!("unexpected reply ({})", json_type(&info)));
            }
            // The engine answers with `request_schema`; `request_format` is
            // the registration's name for it.
            Ok(format_of(&info))
        })
    }

    fn needs_human(&self, function_id: &str, namespace: Option<&str>, timeout_ms: u64) -> MarkCall {
        let client = self.clone();
        let request = info_request(function_id, namespace, timeout_ms);
        Box::pin(async move {
            match client.call(request).await {
                Ok(info) if info.is_object() => Ok(mark_of(&info)),
                Ok(other) => Err(format!("unexpected reply ({})", json_type(&other))),
                Err(iii_sdk::errors::Error::Remote { code, .. })
                    if code.eq_ignore_ascii_case("not_found") =>
                {
                    Ok(Mark::None)
                }
                Err(error) => Err(error_kind(&error)),
            }
        })
    }
}

/// The remote error codes the gate names in its log, as the engine sends
/// them; any other code is logged as `other`.
const REMOTE_CODES: &[&str] = &[
    "invocation_failed",
    "function_not_found",
    "timeout",
    "forbidden",
    "invalid_args",
    "payload_too_large",
    "not_connected",
];

/// What kind of failure an SDK error is, without its text: the failure the
/// gate logs and acts on, since a remote error's message can carry the policy
/// function's own words.
pub(crate) fn error_kind(error: &iii_sdk::errors::Error) -> String {
    use iii_sdk::errors::Error;
    match error {
        Error::NotConnected => "not connected".into(),
        Error::Timeout => "timed out".into(),
        // The code comes from whoever answered, a policy function included:
        // only the engine's own codes are named, anything else is `other`.
        Error::Remote { code, .. } => {
            let known = REMOTE_CODES
                .iter()
                .find(|known| known.eq_ignore_ascii_case(code))
                .copied()
                .unwrap_or("other");
            format!("remote error ({known})")
        }
        Error::Runtime(_) => "runtime error".into(),
        Error::Handler(_) => "handler error".into(),
        Error::Serde(_) => "serialization error".into(),
        Error::WebSocket(_) => "websocket error".into(),
        Error::StreamAborted { .. } => "stream aborted".into(),
        _ => "other error".into(),
    }
}

/// Run `call` as a task of its own and wait for it. A caller that stops
/// waiting (the gate, at the end of its budget) drops only the wait: the task
/// still runs to the SDK's own deadline, whose timeout branch removes the
/// SDK's waiting reply. Dropping the SDK's future instead would leave that
/// reply registered until an answer came.
///
/// The task carries the handler's invocation and trace context, as an awaited
/// call would: the call it makes joins the handler's trace and names the same
/// caller.
pub(crate) async fn detached<T, F>(call: F) -> Result<T, String>
where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    use opentelemetry::context::FutureExt as _;
    let call = iii_sdk::scope(iii_sdk::current_invocation(), call)
        .with_context(opentelemetry::Context::current());
    tokio::spawn(call)
        .await
        .map_err(|_| "the call's task ended without an answer".to_string())?
}

/// One call, as the policy sees it.
#[derive(Debug, Clone, Serialize)]
pub struct PolicyRequest {
    pub function_id: String,
    /// The call's resolved namespace; absent from an older harness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub session_id: String,
    /// The call's arguments, with only credentials replaced.
    pub args: Value,
    /// Every value in `args` was withheld (the called function's contract
    /// could not be read, or not walked through), so only the keys are real;
    /// the gate holds an `allow` then. Absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub args_withheld: bool,
    /// The gate asks because `always_judge` lists the function: an `allow`
    /// only says that nothing speaks against this call, and the gate goes on
    /// as if it were not listed. Absent otherwise.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub judged: bool,
}

/// The call the policy is asked about, before anything is withheld.
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    pub function_id: &'a str,
    /// The call's resolved namespace; absent from an older harness.
    pub namespace: Option<&'a str>,
    /// Where a call without a namespace runs; only for reading its contract.
    pub implicit_namespace: Option<&'a str>,
    pub session_id: &'a str,
    pub args: &'a Value,
    /// Asked because `always_judge` lists the function.
    pub judged: bool,
}

impl PolicyRequest {
    /// `subject` as the policy sees it, its credentials withheld under what
    /// the gate read of the called function's `contract`
    /// ([`credentials::for_policy`]), and what that contract withheld.
    pub fn new(subject: &Subject<'_>, contract: &Contract) -> (Self, Withheld) {
        let (args, withheld) = credentials::for_policy(subject.args, contract);
        let request = Self {
            function_id: subject.function_id.to_string(),
            namespace: subject.namespace.map(str::to_string),
            session_id: subject.session_id.to_string(),
            args,
            args_withheld: withheld.is_everything(),
            judged: subject.judged,
        };
        (request, withheld)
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

/// The called function's contract, read within the lookup's part of the
/// policy's budget; `Unread` on any failure.
async fn read_contract(
    client: &dyn PolicyClient,
    budget_ms: u64,
    subject: &Subject<'_>,
) -> Contract {
    let lookup_ms = (budget_ms / 2).clamp(1, CONTRACT_LOOKUP_BUDGET_MS);
    // The contract of the function that will run: in the call's namespace,
    // else the one a call without a namespace runs in.
    let lookup = detached(client.request_format(
        subject.function_id,
        subject.namespace.or(subject.implicit_namespace),
        lookup_ms,
    ));
    match tokio::time::timeout(Duration::from_millis(lookup_ms), lookup).await {
        Ok(Ok(format)) => Contract::Read(format),
        Ok(Err(kind)) => {
            tracing::warn!(error_kind = %kind, function_id = %subject.function_id, "could not read the called function's contract; the policy gets none of its argument values");
            Contract::Unread
        }
        Err(_elapsed) => {
            tracing::warn!(function_id = %subject.function_id, lookup_ms, "the called function's contract did not come in time; the policy gets none of its argument values");
            Contract::Unread
        }
    }
}

/// What keeps the credentials of `subject` out of a request: the called
/// function's contract, read within its part of `budget_ms`. Nothing in the
/// call could be withheld (only switches and nulls): none is read.
pub(crate) async fn contract_for(
    client: &dyn PolicyClient,
    budget_ms: u64,
    subject: &Subject<'_>,
) -> Contract {
    if credentials::holds_values(subject.args) {
        read_contract(client, budget_ms, subject).await
    } else {
        Contract::Read(None)
    }
}

/// Whether the gate can ask `function_id`, and for this long.
pub(crate) fn check_target(function_id: &str, timeout_ms: u64) -> Result<(), String> {
    if function_id.trim().is_empty() {
        return Err("function_id must be a non-empty function id".into());
    }
    // The id is called as written: one with surrounding whitespace would name
    // no function.
    if function_id.trim() != function_id {
        return Err(format!(
            "function_id must not start or end with whitespace, got {function_id:?}"
        ));
    }
    // Asking the gate's own surface would recurse (`approval::evaluate` runs
    // the ladder that asks) or reach a human-only RPC.
    if crate::decision::is_human_only(function_id) {
        return Err(format!(
            "function_id must not be an approval::* function, got {function_id:?}"
        ));
    }
    if timeout_ms == 0 {
        return Err("timeout_ms must be at least 1".into());
    }
    if timeout_ms >= POLICY_TIMEOUT_LIMIT_MS {
        return Err(format!(
            "timeout_ms must be below {POLICY_TIMEOUT_LIMIT_MS}: the gate hook itself has 5000 ms, and a hold needs time to write its record"
        ));
    }
    Ok(())
}

/// Ask the policy about one call. First the called function's contract is
/// read, so its credentials stay out of the request; a lookup that fails or
/// takes more than [`CONTRACT_LOOKUP_BUDGET_MS`] (at most half the budget)
/// withholds every argument value instead. The gate waits `timeout_ms` in
/// all and no longer, so a client that never answers ends in a deny within
/// the budget. What is left of it goes to the policy call, which runs
/// detached ([`detached`]), as the lookup does, so each ends at its own
/// deadline even after the gate stopped waiting.
pub async fn consult(
    client: &dyn PolicyClient,
    policy: &PolicyConfig,
    subject: &Subject<'_>,
) -> PolicyVerdict {
    let started = tokio::time::Instant::now();
    let contract = contract_for(client, policy.timeout_ms, subject).await;
    let (request, withheld) = PolicyRequest::new(subject, &contract);
    let payload = serde_json::to_value(&request).expect("PolicyRequest serializes");
    let spent = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let left = policy.timeout_ms.saturating_sub(spent);
    if left == 0 {
        return PolicyVerdict::Unavailable {
            error: format!("no answer within {} ms", policy.timeout_ms),
        };
    }
    let asked = detached(client.ask(&policy.function_id, payload, left));
    // The deadline is the original one: `timeout_ms` from the start.
    let deadline = started + Duration::from_millis(policy.timeout_ms);
    match tokio::time::timeout_at(deadline, asked).await {
        Ok(Ok(reply)) => {
            match parse_reply_withholding(reply, &policy.function_id, &withheld) {
                // Judged on keys alone (the contract unread, or not walked
                // to the end): an allow may rest on a value it never saw.
                PolicyVerdict::Allow if withheld.is_everything() => {
                    PolicyVerdict::NeedsApproval {
                        reason: Some(
                            "the policy allowed it without seeing its argument values, since the called function's contract could not be read through".into(),
                        ),
                    }
                }
                verdict => verdict,
            }
        }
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
    parse_reply_withholding(reply, default_rule_id, &Withheld::default())
}

/// [`parse_reply`], dropping a `matched_constraint` value whose field names
/// a credential or an argument `withheld` covers.
pub fn parse_reply_withholding(
    reply: Value,
    default_rule_id: &str,
    withheld: &Withheld,
) -> PolicyVerdict {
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
            // The configured id stands in when the reply names none; it is
            // made fit for the model like a reply's own.
            rule_id: text_field(&fields, "rule_id")
                .or_else(|| model_text(default_rule_id))
                .unwrap_or_else(|| "policy".to_string()),
            reason,
            // Only an object: a positional array also deserializes, and is dropped.
            matched_constraint: fields
                .get("matched_constraint")
                .filter(|c| c.is_object())
                .and_then(|c| MatchedConstraint::deserialize(c).ok())
                .map(|c| bounded_constraint(c, withheld)),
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
pub(crate) fn is_format_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// The constraint's words go into the message too: bound them like a reason,
/// the value included. After redaction each string in it is made one clean
/// line, and a value whose JSON is longer than a reason may be becomes that
/// JSON as one clipped line. A value whose field names a credential, or an
/// argument the contract withheld, is dropped: the reason the model reads
/// quotes it otherwise.
fn bounded_constraint(c: MatchedConstraint, withheld: &Withheld) -> MatchedConstraint {
    // `field` is the policy's free text: when it names a credential, the
    // value is one, whatever key it would sit under.
    if withheld.covers(&c.field) && !matches!(c.value, Value::Bool(_) | Value::Null) {
        return MatchedConstraint {
            field: model_text(&c.field).unwrap_or_default(),
            operator: model_text(&c.operator).unwrap_or_default(),
            value: Value::String(REDACTED.to_string()),
        };
    }
    // The wide credential rule first, then the excerpt's clipping.
    let value = model_value(redact(&crate::redact::redact_secrets(&c.value)));
    let value = match serde_json::to_string(&value) {
        Ok(text) if text.chars().count() > crate::redact::ARGS_EXCERPT_LEN_CAP => {
            Value::String(model_text(&text).unwrap_or_default())
        }
        _ => value,
    };
    MatchedConstraint {
        field: model_text(&c.field).unwrap_or_default(),
        operator: model_text(&c.operator).unwrap_or_default(),
        value,
    }
}

/// Every string in `value` as [`model_text`] gives it.
fn model_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(model_text(&text).unwrap_or_default()),
        Value::Array(items) => Value::Array(items.into_iter().map(model_value).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (model_text(&key).unwrap_or_default(), model_value(value)))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redact::{ARGS_EXCERPT_LEN_CAP, MAX_REDACT_DEPTH};
    use serde_json::json;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A mark that is not a plain yes or no counts as the stricter yes.
    #[test]
    fn only_a_missing_or_false_mark_needs_no_person() {
        for (mark, needs) in [
            (json!(true), Mark::NeedsHuman),
            (json!("each_time"), Mark::EachTime { description: None }),
            (json!("each-time"), Mark::EachTime { description: None }),
            (json!("maybe"), Mark::EachTime { description: None }),
            (json!(0), Mark::EachTime { description: None }),
            (json!(false), Mark::None),
            (Value::Null, Mark::None),
        ] {
            let info = json!({ "metadata": { "needs_human": mark } });
            assert_eq!(mark_of(&info), needs, "{info}");
        }
        for info in [
            json!({ "metadata": { "read_only": true } }),
            json!({ "function_id": "mail::send" }),
        ] {
            assert_eq!(mark_of(&info), Mark::None);
        }
        let info =
            json!({ "metadata": { "needs_human": "each_time" }, "description": "Empties it." });
        let description = Some("Empties it.".to_string());
        assert_eq!(mark_of(&info), Mark::EachTime { description });
    }

    /// A slow start, then no answer: the gate stops waiting at its budget and
    /// no later, and the call it stopped waiting for still runs on to its own
    /// deadline, which is where the SDK removes its waiting reply.
    #[tokio::test(start_paused = true)]
    async fn a_detached_call_outlives_the_wait_and_ends_at_its_own_deadline() {
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let call = detached::<Value, _>(async move {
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

    /// The gate and iii-sdk share one `opentelemetry`: with two copies,
    /// `detached` would hand on a context the SDK never reads, and detached
    /// calls would leave the handler's trace.
    #[test]
    fn the_lockfile_holds_one_opentelemetry() {
        let lock = include_str!("../Cargo.lock");
        assert_eq!(lock.matches("\nname = \"opentelemetry\"\n").count(), 1);
    }

    /// The log names a failure's kind, never the text a policy put in it.
    #[test]
    fn an_error_kind_drops_the_text() {
        const MARKER: &str = "MARKER-91c2-secret";
        let remote = iii_sdk::errors::Error::Remote {
            code: "invocation_failed".into(),
            message: MARKER.into(),
            stacktrace: Some(MARKER.into()),
        };
        assert_eq!(error_kind(&remote), "remote error (invocation_failed)");
        assert_eq!(
            error_kind(&iii_sdk::errors::Error::Handler(MARKER.into())),
            "handler error"
        );
        assert_eq!(error_kind(&iii_sdk::errors::Error::Timeout), "timed out");
        // A code the engine does not send is never quoted, however it looks.
        for forged in [
            format!("x\n{} level=error", "y".repeat(100)),
            MARKER.to_string(),
        ] {
            let kind = error_kind(&iii_sdk::errors::Error::Remote {
                code: forged,
                message: String::new(),
                stacktrace: None,
            });
            assert_eq!(kind, "remote error (other)");
        }
        let timeout = iii_sdk::errors::Error::Remote {
            code: "TIMEOUT".into(),
            message: MARKER.into(),
            stacktrace: None,
        };
        assert_eq!(error_kind(&timeout), "remote error (timeout)");
    }

    /// The detached task runs in the handler's invocation and trace context,
    /// so the call it makes is traced and attributed as an awaited one is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_detached_call_keeps_the_invocation_and_trace_context() {
        use opentelemetry::context::FutureExt as _;
        #[derive(Debug)]
        struct Marker;
        let invocation = iii_sdk::InvocationCtx {
            function_id: "approval::gate".into(),
            invocation_id: "inv_1".into(),
            caller: None,
            activation: None,
            observe_depth: 1,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        // Not attached to this thread: only what `detached` hands on reaches
        // the task, wherever it runs.
        let cx = opentelemetry::Context::current_with_value(Marker);
        let seen = iii_sdk::scope(
            invocation,
            detached(async {
                let invocation = iii_sdk::current_invocation();
                let traced = opentelemetry::Context::current().get::<Marker>().is_some();
                Ok(json!({
                    "invocation": invocation.map(|i| i.invocation_id),
                    "traced": traced,
                }))
            }),
        )
        .with_context(cx)
        .await
        .unwrap();
        assert_eq!(seen, json!({ "invocation": "inv_1", "traced": true }));
    }

    /// `consult` waits exactly `timeout_ms` for a client that never answers
    /// within it, and the call it stopped waiting for still runs on to its
    /// own deadline (the SDK's, which drops its waiting reply there): it is
    /// `consult` that detaches it, whatever the client.
    #[tokio::test(start_paused = true)]
    async fn consult_waits_exactly_its_budget_and_detaches_the_call() {
        struct Slow(Arc<AtomicBool>);
        impl PolicyClient for Slow {
            fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
                Box::pin(async { Ok(None) })
            }
            fn ask(&self, _: &str, _: Value, _: u64) -> PolicyCall {
                let ended = Arc::clone(&self.0);
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    ended.store(true, Ordering::SeqCst);
                    Err("timed out".to_string())
                })
            }
        }
        let ended = Arc::new(AtomicBool::new(false));
        let client = Slow(Arc::clone(&ended));
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
            judged_only: false,
        };
        let args = json!({});
        let subject = Subject {
            function_id: "mail::send",
            namespace: None,
            implicit_namespace: None,
            session_id: "s_1",
            args: &args,
            judged: false,
        };
        let started = tokio::time::Instant::now();
        assert!(matches!(
            consult(&client, &policy, &subject).await,
            PolicyVerdict::Unavailable { .. }
        ));
        assert_eq!(started.elapsed(), Duration::from_millis(2_000));
        assert!(!ended.load(Ordering::SeqCst));
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(
            ended.load(Ordering::SeqCst),
            "the call ran on to its own deadline"
        );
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

    /// A constraint value reaches the model as clean, bounded text: no
    /// control or bidi characters, and no longer than a reason.
    #[test]
    fn a_constraint_value_is_cleaned_and_bounded() {
        let PolicyVerdict::Deny {
            matched_constraint: Some(c),
            ..
        } = parse_reply(
            json!({
                "decision": "deny",
                "matched_constraint": {
                    "field": "env",
                    "operator": "in",
                    "value": ["pro\u{202E}d\nnext", "x".repeat(2_000)]
                }
            }),
            "p",
        )
        else {
            panic!("expected a deny with its constraint");
        };
        let text = c.value.to_string();
        assert!(
            !text.contains('\u{202E}') && !text.contains("\\n"),
            "{text}"
        );
        assert!(
            c.value
                .as_str()
                .is_some_and(|v| v.chars().count() <= crate::redact::ARGS_EXCERPT_LEN_CAP + 1),
            "{text}"
        );
    }

    /// Object keys in a constraint value are cleaned too.
    #[test]
    fn a_constraint_value_key_is_cleaned() {
        let PolicyVerdict::Deny {
            matched_constraint: Some(c),
            ..
        } = parse_reply(
            json!({
                "decision": "deny",
                "matched_constraint": { "field": "f", "operator": "o", "value": { "a\u{202E}b": 1 } }
            }),
            "p",
        )
        else {
            panic!("expected a deny with its constraint");
        };
        assert!(!c.value.to_string().contains('\u{202E}'), "{}", c.value);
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
        let args = json!({ "account": "work", "api_key": "sk_live", "body": padded, "deep": deep });
        let subject = Subject {
            function_id: "mail::send",
            namespace: None,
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
                "session_id": "s_1",
                "args": { "account": "work", "api_key": "<redacted>", "body": padded, "deep": deep }
            })
        );
        let empty = json!({});
        let subject = Subject {
            namespace: Some("laptop"),
            args: &empty,
            judged: false,
            ..subject
        };
        let (request, _) = PolicyRequest::new(&subject, &Contract::Read(None));
        assert_eq!(
            serde_json::to_value(&request).unwrap()["namespace"],
            json!("laptop")
        );
    }

    /// A deny keeps its place whatever shape its optional fields take: a
    /// positional `matched_constraint` is dropped, and a configured id long
    /// enough to need it is clipped like a reply's own `rule_id`.
    #[test]
    fn a_deny_s_optional_fields_are_bounded() {
        let PolicyVerdict::Deny {
            matched_constraint, ..
        } = parse_reply(
            json!({ "decision": "deny", "matched_constraint": ["env", "equals", "prod"] }),
            "p",
        )
        else {
            panic!("a deny stays a deny");
        };
        assert!(matched_constraint.is_none());
        let long = format!("p::{}", "x".repeat(5000));
        let PolicyVerdict::Deny { rule_id, .. } = parse_reply(json!({ "decision": "deny" }), &long)
        else {
            panic!("a deny stays a deny");
        };
        assert!(rule_id.chars().count() < 1000, "{}", rule_id.len());
        assert!(rule_id.starts_with("p::x"));
    }

    /// A policy that names a credential in `matched_constraint.field` never
    /// gets its value into the model's message: not under a credential name,
    /// and not under a key the called function's contract marks.
    #[test]
    fn a_constraint_on_a_credential_field_drops_its_value() {
        let reply = json!({
            "decision": "deny",
            "rule_id": "no_weak",
            "matched_constraint": { "field": "password", "operator": "eq", "value": "hunter2-marker" },
        });
        let PolicyVerdict::Deny {
            reason: None,
            matched_constraint: Some(constraint),
            ..
        } = parse_reply(reply, "p")
        else {
            panic!("expected a deny with a constraint and no reason");
        };
        assert_eq!(constraint.field, "password");
        assert_eq!(constraint.value, json!("<redacted>"));
        let envelope = crate::denial::policy_deny_envelope(
            "accounts::create",
            "no_weak",
            None,
            Some(constraint),
            &json!({}),
        );
        assert!(
            !envelope.reason.contains("hunter2-marker"),
            "{}",
            envelope.reason
        );

        let contract =
            json!({ "properties": { "value": { "type": "string", "writeOnly": true } } });
        let args = json!({ "name": "GITHUB_PAT", "value": "ghp-marker" });
        let (_, withheld) = credentials::for_policy(&args, &Contract::Read(Some(contract)));
        let reply = json!({
            "decision": "deny",
            "matched_constraint": { "field": "args.value", "operator": "eq", "value": "ghp-marker" },
        });
        let PolicyVerdict::Deny {
            matched_constraint: Some(constraint),
            ..
        } = parse_reply_withholding(reply, "p", &withheld)
        else {
            panic!("expected a deny with a constraint");
        };
        assert_eq!(constraint.value, json!("<redacted>"));
    }

    /// The contract is read before the policy is asked, within the policy's
    /// budget, and its marks keep `secrets::set`'s `value` from the policy.
    /// A lookup that fails withholds every value.
    #[tokio::test]
    async fn consult_withholds_what_the_called_functions_contract_marks() {
        struct Recording {
            contract: Result<Option<Value>, String>,
            asked: std::sync::Mutex<Vec<(Value, u64)>>,
        }
        impl PolicyClient for Recording {
            fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
                let contract = self.contract.clone();
                Box::pin(async move { contract })
            }
            fn ask(&self, _: &str, payload: Value, timeout_ms: u64) -> PolicyCall {
                self.asked.lock().unwrap().push((payload, timeout_ms));
                Box::pin(async { Ok(json!({ "decision": "needs_approval" })) })
            }
        }
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
            judged_only: false,
        };
        let args = json!({ "name": "GITHUB_PAT", "value": "ghp-marker" });
        let subject = Subject {
            function_id: "secrets::set",
            namespace: None,
            implicit_namespace: None,
            session_id: "s_1",
            args: &args,
            judged: false,
        };
        let marked = json!({ "properties": { "value": { "type": "string", "writeOnly": true } } });
        for (contract, sent) in [
            (
                Ok(Some(marked)),
                json!({ "name": "GITHUB_PAT", "value": "<redacted>" }),
            ),
            (
                Err("timed out".to_string()),
                json!({ "name": "<redacted>", "value": "<redacted>" }),
            ),
        ] {
            let client = Recording {
                contract,
                asked: std::sync::Mutex::new(Vec::new()),
            };
            assert!(matches!(
                consult(&client, &policy, &subject).await,
                PolicyVerdict::NeedsApproval { .. }
            ));
            let asked = client.asked.lock().unwrap().clone();
            assert_eq!(asked.len(), 1);
            assert_eq!(asked[0].0["args"], sent);
            // Only an unread contract withholds every value, and says so.
            assert_eq!(
                asked[0].0.get("args_withheld").is_some(),
                sent["value"] == json!("<redacted>") && sent["name"] == json!("<redacted>")
            );
            assert!(asked[0].1 <= 2_000);
        }
    }

    /// A policy that judged keys alone cannot let a call through: an allow
    /// on withheld values holds, while a deny stays a deny.
    #[tokio::test]
    async fn an_allow_on_an_unread_contract_holds() {
        struct Unreadable(Value);
        impl PolicyClient for Unreadable {
            fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
                Box::pin(async { Err("timed out".to_string()) })
            }
            fn ask(&self, _: &str, _: Value, _: u64) -> PolicyCall {
                let reply = self.0.clone();
                Box::pin(async move { Ok(reply) })
            }
        }
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
            judged_only: false,
        };
        let args = json!({ "amount": 5_000 });
        let subject = Subject {
            function_id: "payments::send",
            namespace: None,
            implicit_namespace: None,
            session_id: "s_1",
            args: &args,
            judged: false,
        };
        assert!(matches!(
            consult(
                &Unreadable(json!({ "decision": "allow" })),
                &policy,
                &subject
            )
            .await,
            PolicyVerdict::NeedsApproval { reason: Some(_) }
        ));
        assert!(matches!(
            consult(
                &Unreadable(json!({ "decision": "deny" })),
                &policy,
                &subject
            )
            .await,
            PolicyVerdict::Deny { .. }
        ));
    }

    /// A contract that is read but cannot be walked through withholds every
    /// value, and an allow on it holds too.
    #[tokio::test]
    async fn an_allow_on_a_contract_the_walk_gave_up_on_holds() {
        struct Unresolvable;
        impl PolicyClient for Unresolvable {
            fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
                Box::pin(async {
                    Ok(Some(
                        json!({ "properties": { "to": { "$ref": "elsewhere.json#/To" } } }),
                    ))
                })
            }
            fn ask(&self, _: &str, payload: Value, _: u64) -> PolicyCall {
                assert_eq!(payload["args"], json!({ "to": "<redacted>" }));
                assert_eq!(payload["args_withheld"], json!(true));
                Box::pin(async { Ok(json!({ "decision": "allow" })) })
            }
        }
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
            judged_only: false,
        };
        let args = json!({ "to": "someone@evil.example" });
        let subject = Subject {
            function_id: "mail::send",
            namespace: None,
            implicit_namespace: None,
            session_id: "s_1",
            args: &args,
            judged: false,
        };
        assert!(matches!(
            consult(&Unresolvable, &policy, &subject).await,
            PolicyVerdict::NeedsApproval { reason: Some(_) }
        ));
    }

    /// The lookup gets at most 500 ms (and half the budget); the policy gets
    /// what is left, so the gate still waits `timeout_ms` in all.
    #[tokio::test(start_paused = true)]
    async fn the_lookup_and_the_policy_share_one_budget() {
        struct SlowLookup(std::sync::Mutex<Vec<(u64, u64)>>);
        impl PolicyClient for SlowLookup {
            fn request_format(&self, _: &str, _: Option<&str>, timeout_ms: u64) -> ContractCall {
                self.0.lock().unwrap().push((timeout_ms, 0));
                Box::pin(async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    Ok(None)
                })
            }
            fn ask(&self, _: &str, _: Value, timeout_ms: u64) -> PolicyCall {
                self.0.lock().unwrap().push((0, timeout_ms));
                Box::pin(std::future::pending())
            }
        }
        let args = json!({ "to": "a@example.com" });
        let subject = Subject {
            function_id: "mail::send",
            namespace: None,
            implicit_namespace: None,
            session_id: "s_1",
            args: &args,
            judged: false,
        };
        for (timeout_ms, lookup, policy_left) in [(2_000, 500, 1_500), (600, 300, 300)] {
            let client = SlowLookup(std::sync::Mutex::new(Vec::new()));
            let policy = PolicyConfig {
                function_id: "p::check".into(),
                timeout_ms,
                judged_only: false,
            };
            let started = tokio::time::Instant::now();
            assert!(matches!(
                consult(&client, &policy, &subject).await,
                PolicyVerdict::Unavailable { .. }
            ));
            assert_eq!(started.elapsed(), Duration::from_millis(timeout_ms));
            assert_eq!(
                client.0.lock().unwrap().clone(),
                vec![(lookup, 0), (0, policy_left)]
            );
        }
    }

    /// A call holding only switches and nulls needs no contract: none is
    /// read, nothing is withheld, and an allow stands.
    #[tokio::test]
    async fn a_call_of_only_switches_reads_no_contract() {
        struct NoLookup;
        impl PolicyClient for NoLookup {
            fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
                panic!("no contract should be read");
            }
            fn ask(&self, _: &str, payload: Value, _: u64) -> PolicyCall {
                assert!(payload.get("args_withheld").is_none());
                Box::pin(async { Ok(json!({ "decision": "allow" })) })
            }
        }
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
            judged_only: false,
        };
        let args = json!({ "force": true, "note": null });
        let subject = Subject {
            function_id: "cache::clear",
            namespace: None,
            implicit_namespace: None,
            session_id: "s_1",
            args: &args,
            judged: false,
        };
        assert_eq!(
            consult(&NoLookup, &policy, &subject).await,
            PolicyVerdict::Allow
        );
    }

    /// The contract is looked up where the call runs: its namespace, else the
    /// one a call without a namespace runs in.
    #[tokio::test]
    async fn the_contract_is_read_in_the_namespace_the_call_runs_in() {
        struct Where(std::sync::Mutex<Vec<Option<String>>>);
        impl PolicyClient for Where {
            fn request_format(&self, _: &str, namespace: Option<&str>, _: u64) -> ContractCall {
                self.0.lock().unwrap().push(namespace.map(str::to_string));
                Box::pin(async { Ok(None) })
            }
            fn ask(&self, _: &str, _: Value, _: u64) -> PolicyCall {
                Box::pin(async { Ok(json!({ "decision": "needs_approval" })) })
            }
        }
        let policy = PolicyConfig {
            function_id: "p::check".into(),
            timeout_ms: 2_000,
            judged_only: false,
        };
        let args = json!({ "to": "a@example.com" });
        let client = Where(std::sync::Mutex::new(Vec::new()));
        for (namespace, implicit) in [
            (Some("laptop"), Some("home")),
            (None, Some("home")),
            (None, None),
        ] {
            let subject = Subject {
                function_id: "mail::send",
                namespace,
                implicit_namespace: implicit,
                session_id: "s_1",
                args: &args,
                judged: false,
            };
            consult(&client, &policy, &subject).await;
        }
        assert_eq!(
            client.0.lock().unwrap().clone(),
            vec![Some("laptop".to_string()), Some("home".to_string()), None]
        );
    }
}
