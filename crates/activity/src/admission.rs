//! Client of admission control (ARCHITECTURE §6.4), for the providers that ask
//! before starting expensive work for an agent (ide before a job, harness
//! before a subagent).
//!
//! The control plane must never be a mandatory path (§10, D14): when
//! `control-plane::resources::request` is missing, fails or does not answer in
//! time, [`request`] returns [`Decision::Unavailable`] and the provider goes on,
//! recording `admission: "unavailable"` on its record.

use crate::context::ExecutionContext;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

pub const REQUEST_FUNCTION: &str = "control-plane::resources::request";
pub const RELEASE_FUNCTION: &str = "control-plane::resources::release";
/// `admission.request_timeout_ms` default.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(1000);

/// The activity about to start. Only safe parts: `command_name` is
/// `basename(argv[0])` and `subcommand` `argv[1]` when it is one plain word
/// (see [`command_parts`]); never the rest of argv.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AdmissionActivity {
    pub provider: String,
    pub kind: String,
    pub external_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subcommand: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdmissionRequest {
    pub activity: AdmissionActivity,
    /// The Execution Context of the caller (defaults to the current one when
    /// built with [`AdmissionRequest::new`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ExecutionContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// What the work is expected to take, when the provider knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<Value>,
}

impl AdmissionRequest {
    /// A request for `activity` carrying the current Execution Context.
    pub fn new(activity: AdmissionActivity) -> Self {
        let context = ExecutionContext::current();
        Self {
            activity,
            context: (!context.is_empty()).then_some(context),
            priority: None,
            amount: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Granted,
    /// The provider holds the work (a `pending` activity) until a command
    /// `admit` with the lease arrives.
    Queued,
    Denied,
    RequiresApproval,
    /// No answer: go on. Also what a decision from a newer control plane reads as.
    #[serde(other)]
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AdmissionDecision {
    pub decision: Decision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<String>,
    /// Place in the queue, from 1, when `queued`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// Short code: `class_limit`, `project_limit`, `memory_reserve`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The attention item asking the person, when `requires_approval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_id: Option<String>,
}

impl AdmissionDecision {
    pub fn unavailable() -> Self {
        Self {
            decision: Decision::Unavailable,
            lease_id: None,
            position: None,
            reason: None,
            attention_id: None,
        }
    }
}

/// Asks with the default timeout ([`DEFAULT_TIMEOUT`]).
pub async fn request(iii: &IIIClient, request: AdmissionRequest) -> AdmissionDecision {
    request_with_timeout(iii, request, DEFAULT_TIMEOUT).await
}

/// Asks the control plane. Any failure (function missing, error, timeout,
/// answer that is not a decision) is `Unavailable`; it never returns an error.
pub async fn request_with_timeout(
    iii: &IIIClient,
    request: AdmissionRequest,
    timeout: Duration,
) -> AdmissionDecision {
    let Ok(payload) = serde_json::to_value(&request) else {
        return AdmissionDecision::unavailable();
    };
    let call = CallRequest {
        function_id: REQUEST_FUNCTION.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout.as_millis() as u64),
    };
    match tokio::time::timeout(timeout, iii.call(call)).await {
        Ok(Ok(answer)) => decision_from(answer),
        Ok(Err(error)) => {
            tracing::debug!(%error, "admission unavailable");
            AdmissionDecision::unavailable()
        }
        Err(_) => {
            tracing::debug!("admission timed out");
            AdmissionDecision::unavailable()
        }
    }
}

fn decision_from(answer: Value) -> AdmissionDecision {
    serde_json::from_value(answer).unwrap_or_else(|_| AdmissionDecision::unavailable())
}

/// Gives a lease back (best effort: the lease also ends with the activity).
pub async fn release(iii: &IIIClient, lease_id: &str) {
    let call = CallRequest {
        function_id: RELEASE_FUNCTION.into(),
        payload: json!({ "lease_id": lease_id }),
        action: None,
        timeout_ms: Some(DEFAULT_TIMEOUT.as_millis() as u64),
    };
    let _ = tokio::time::timeout(DEFAULT_TIMEOUT, iii.call(call)).await;
}

/// `(command_name, subcommand)` for [`AdmissionActivity`]: `basename(argv[0])`
/// and `argv[1]` only when it matches `^[a-z][a-z0-9-]{0,31}$`.
pub fn command_parts<S: AsRef<str>>(argv: &[S]) -> (Option<String>, Option<String>) {
    let name = argv.first().and_then(|first| {
        let first = first.as_ref();
        let base = first.rsplit(['/', '\\']).next().unwrap_or(first);
        (!base.is_empty()).then(|| base.to_owned())
    });
    let sub = argv
        .get(1)
        .map(AsRef::as_ref)
        .filter(|word| is_plain_word(word))
        .map(str::to_owned);
    (name, sub)
}

fn is_plain_word(word: &str) -> bool {
    let bytes = word.as_bytes();
    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::{InitOptions, register_worker};

    #[test]
    fn command_parts_keeps_the_basename_and_a_plain_subcommand() {
        assert_eq!(
            command_parts(&["/usr/bin/cargo", "build", "--release"]),
            (Some("cargo".into()), Some("build".into()))
        );
        assert_eq!(
            command_parts(&["pnpm", "install"]),
            (Some("pnpm".into()), Some("install".into()))
        );
    }

    #[test]
    fn command_parts_drops_what_is_not_a_word() {
        for arg in [
            "--release",
            "Build",
            "9lives",
            "a/b",
            "a b",
            "x=1",
            "",
            &"a".repeat(33),
        ] {
            assert_eq!(command_parts(&["cargo", arg]).1, None, "{arg:?}");
        }
        assert_eq!(
            command_parts(&["cargo", &"a".repeat(32)])
                .1
                .map(|s| s.len()),
            Some(32)
        );
        assert_eq!(command_parts::<&str>(&[]), (None, None));
        assert_eq!(command_parts(&["make"]), (Some("make".into()), None));
    }

    #[test]
    fn decisions_read_and_unknown_ones_are_unavailable() {
        let d: AdmissionDecision = serde_json::from_value(json!({
            "decision": "queued", "lease_id": "l1", "position": 2, "reason": "class_limit"
        }))
        .unwrap();
        assert_eq!(d.decision, Decision::Queued);
        assert_eq!(d.position, Some(2));
        let d: AdmissionDecision = serde_json::from_value(json!({ "decision": "later" })).unwrap();
        assert_eq!(d.decision, Decision::Unavailable);
        assert_eq!(
            decision_from(json!("nonsense")),
            AdmissionDecision::unavailable()
        );
        assert_eq!(
            serde_json::to_value(Decision::RequiresApproval).unwrap(),
            "requires_approval"
        );
    }

    #[test]
    fn the_request_json_is_the_documented_one() {
        let request = AdmissionRequest {
            activity: AdmissionActivity {
                provider: "shell".into(),
                kind: "shell.job".into(),
                external_id: "job-1".into(),
                command_name: Some("cargo".into()),
                subcommand: None,
            },
            context: None,
            priority: None,
            amount: None,
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({ "activity": { "provider": "shell", "kind": "shell.job",
                                  "external_id": "job-1", "command_name": "cargo" } })
        );
    }

    #[tokio::test]
    async fn an_unreachable_control_plane_is_unavailable() {
        let iii = register_worker("ws://127.0.0.1:1", InitOptions::default());
        let activity = AdmissionActivity {
            provider: "shell".into(),
            kind: "shell.job".into(),
            external_id: "job-1".into(),
            command_name: None,
            subcommand: None,
        };
        let decision = request_with_timeout(
            &iii,
            AdmissionRequest::new(activity),
            Duration::from_millis(200),
        )
        .await;
        assert_eq!(decision, AdmissionDecision::unavailable());
        release(&iii, "l1").await;
    }
}
