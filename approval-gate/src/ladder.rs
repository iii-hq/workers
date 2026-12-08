//! The decision ladder over one config + settings snapshot, shared by
//! `approval::gate` (which acts on the outcome) and `approval::evaluate`
//! (which only reports it), so the probe can never drift from the hook.
//!
//!   1. human-only target → deny (the handlers check this first, before the
//!      snapshot; repeated here so the policy is never asked about one)
//!   2. mode full → allow
//!   3. approved_always hit → allow
//!   4. mode auto AND always_allow hit → allow
//!   5. configuration `rules`, first match: allow → allow, deny → deny
//!   6. no rule matched: the configured policy function decides
//!      (allow / deny / needs_approval → hold; unparseable → hold;
//!      failure or timeout → deny, `gate_unavailable`); without one → hold
//!
//! Inline rules are the operator's explicit lines; the policy decides the
//! rest. No writes happen here: holding is the gate's job.

use serde_json::Value;

use crate::config::WorkerConfig;
use crate::decision;
use crate::permissions::Decision;
use crate::policy::{self, PolicyClient, PolicyRequest, PolicyVerdict};
use crate::types::{ApprovalSettings, MatchedConstraint};

/// The call being decided.
#[derive(Debug, Clone, Copy)]
pub struct CallView<'a> {
    pub session_id: &'a str,
    pub function_id: &'a str,
    pub namespace: Option<&'a str>,
    pub implicit_namespace: Option<&'a str>,
    pub arguments: &'a Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Allow,
    Deny(Denial),
    Hold(HoldCause),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Denial {
    /// An `approval::*` target.
    HumanOnly,
    /// An inline `deny` rule.
    Rule {
        rule_id: String,
        matched_constraint: Option<MatchedConstraint>,
    },
    /// The policy function answered `deny`.
    Policy {
        rule_id: String,
        reason: Option<String>,
        matched_constraint: Option<MatchedConstraint>,
    },
    /// The policy function failed or timed out. The transport error goes to
    /// the log only: it is no text for the model.
    PolicyUnavailable { policy: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum HoldCause {
    /// No rule matched and no policy is configured.
    NoRule,
    /// The policy function answered `needs_approval`.
    Policy { reason: Option<String> },
    /// The policy function's reply did not parse.
    PolicyUnparseable { policy: String, error: String },
}

pub async fn decide(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
) -> Outcome {
    if decision::is_human_only(call.function_id) {
        return Outcome::Deny(Denial::HumanOnly);
    }
    if decision::pre_policy_allow(
        settings,
        call.namespace,
        call.implicit_namespace,
        call.function_id,
    ) {
        return Outcome::Allow;
    }
    match cfg.permissions().check_call(
        call.namespace,
        call.implicit_namespace,
        call.function_id,
        call.arguments,
        settings.mode,
    ) {
        Decision::Allow { .. } => Outcome::Allow,
        Decision::Deny {
            rule_id,
            matched_constraint,
        } => Outcome::Deny(Denial::Rule {
            rule_id,
            matched_constraint,
        }),
        Decision::NeedsApproval => match &cfg.policy {
            None => Outcome::Hold(HoldCause::NoRule),
            Some(policy_cfg) => {
                let request = PolicyRequest::new(
                    call.function_id,
                    call.namespace,
                    call.session_id,
                    call.arguments,
                );
                let policy_id = policy_cfg.function_id.clone();
                match policy::consult(policy_client, policy_cfg, &request).await {
                    PolicyVerdict::Allow => Outcome::Allow,
                    PolicyVerdict::Deny {
                        rule_id,
                        reason,
                        matched_constraint,
                    } => Outcome::Deny(Denial::Policy {
                        rule_id,
                        reason,
                        matched_constraint,
                    }),
                    PolicyVerdict::NeedsApproval { reason } => {
                        Outcome::Hold(HoldCause::Policy { reason })
                    }
                    PolicyVerdict::Unparseable { error } => {
                        tracing::warn!(policy = %policy_id, error = %error, "unparseable policy reply; holding the call");
                        Outcome::Hold(HoldCause::PolicyUnparseable {
                            policy: policy_id,
                            error,
                        })
                    }
                    PolicyVerdict::Unavailable { error } => {
                        tracing::warn!(policy = %policy_id, error = %error, "policy call failed; denying the call");
                        Outcome::Deny(Denial::PolicyUnavailable { policy: policy_id })
                    }
                }
            }
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::json;

    use super::*;
    use crate::config::PolicyConfig;
    use crate::types::{AlwaysAllowEntry, GrantedBy, PermissionMode};

    /// A policy that answers from a script and records what it was asked.
    pub(crate) struct FakePolicy {
        pub reply: Result<Value, String>,
        pub asked: Mutex<Vec<(String, Value, u64)>>,
    }

    impl FakePolicy {
        pub(crate) fn replying(reply: Value) -> Self {
            Self {
                reply: Ok(reply),
                asked: Mutex::new(Vec::new()),
            }
        }

        pub(crate) fn failing(error: &str) -> Self {
            Self {
                reply: Err(error.to_string()),
                asked: Mutex::new(Vec::new()),
            }
        }

        pub(crate) fn asked(&self) -> Vec<(String, Value, u64)> {
            self.asked.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl PolicyClient for FakePolicy {
        async fn ask(
            &self,
            function_id: &str,
            payload: Value,
            timeout_ms: u64,
        ) -> Result<Value, String> {
            self.asked
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload, timeout_ms));
            self.reply.clone()
        }
    }

    pub(crate) fn config(rules: Vec<Value>, policy: Option<&str>) -> WorkerConfig {
        WorkerConfig {
            rules,
            policy: policy.map(|id| PolicyConfig {
                function_id: id.into(),
                timeout_ms: 1_234,
            }),
            ..WorkerConfig::default()
        }
    }

    pub(crate) fn settings(mode: PermissionMode, approved_always: &[&str]) -> ApprovalSettings {
        ApprovalSettings {
            mode,
            approved_always: approved_always
                .iter()
                .map(|f| AlwaysAllowEntry {
                    namespace: None,
                    function_id: (*f).into(),
                    granted_at: 0,
                    granted_by: GrantedBy::UserClick,
                })
                .collect(),
            ..Default::default()
        }
    }

    const ARGS: &str = r#"{ "account": "work", "token": "t0k", "body": [[["deep"]]] }"#;

    async fn run(cfg: &WorkerConfig, s: &ApprovalSettings, fid: &str, p: &FakePolicy) -> Outcome {
        let args: Value = serde_json::from_str(ARGS).unwrap();
        let call = CallView {
            session_id: "s_1",
            function_id: fid,
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments: &args,
        };
        decide(cfg, s, &call, p).await
    }

    fn manual() -> ApprovalSettings {
        settings(PermissionMode::Manual, &[])
    }

    #[tokio::test]
    async fn without_a_policy_no_match_holds_as_before() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let out = run(&config(vec![], None), &manual(), "mail::send", &p).await;
        assert_eq!(out, Outcome::Hold(HoldCause::NoRule));
        assert!(p.asked().is_empty());
    }

    #[tokio::test]
    async fn the_policy_gets_the_call_with_its_args_and_its_timeout() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let out = run(
            &config(vec![], Some("p::check")),
            &manual(),
            "mail::send",
            &p,
        )
        .await;
        assert_eq!(out, Outcome::Allow);
        assert_eq!(
            p.asked(),
            vec![(
                "p::check".to_string(),
                json!({
                    "function_id": "mail::send",
                    "namespace": "laptop",
                    "session_id": "s_1",
                    "args": { "account": "work", "token": "<redacted>", "body": [[["deep"]]] }
                }),
                1_234
            )]
        );
    }

    #[tokio::test]
    async fn policy_deny_denies_with_its_rule_id_and_reason() {
        let p = FakePolicy::replying(
            json!({ "decision": "deny", "rule_id": "no_send", "reason": "not from work" }),
        );
        let out = run(
            &config(vec![], Some("p::check")),
            &manual(),
            "mail::send",
            &p,
        )
        .await;
        assert_eq!(
            out,
            Outcome::Deny(Denial::Policy {
                rule_id: "no_send".into(),
                reason: Some("not from work".into()),
                matched_constraint: None,
            })
        );
    }

    #[tokio::test]
    async fn policy_needs_approval_holds() {
        let p = FakePolicy::replying(json!({ "decision": "needs_approval", "reason": "a send" }));
        let out = run(
            &config(vec![], Some("p::check")),
            &manual(),
            "mail::send",
            &p,
        )
        .await;
        assert_eq!(
            out,
            Outcome::Hold(HoldCause::Policy {
                reason: Some("a send".into())
            })
        );
    }

    #[tokio::test]
    async fn an_unparseable_reply_holds() {
        let p = FakePolicy::replying(json!({ "verdict": "allow" }));
        let out = run(
            &config(vec![], Some("p::check")),
            &manual(),
            "mail::send",
            &p,
        )
        .await;
        assert!(
            matches!(out, Outcome::Hold(HoldCause::PolicyUnparseable { ref policy, .. }) if policy == "p::check"),
            "{out:?}"
        );
    }

    #[tokio::test]
    async fn a_failed_or_timed_out_policy_call_denies() {
        for error in ["remote error (TIMEOUT): timed out", "function_not_found"] {
            let p = FakePolicy::failing(error);
            let out = run(
                &config(vec![], Some("p::check")),
                &manual(),
                "mail::send",
                &p,
            )
            .await;
            assert_eq!(
                out,
                Outcome::Deny(Denial::PolicyUnavailable {
                    policy: "p::check".into(),
                })
            );
        }
    }

    /// A policy that never answers.
    struct SilentPolicy;

    #[async_trait]
    impl PolicyClient for SilentPolicy {
        async fn ask(&self, _: &str, _: Value, _: u64) -> Result<Value, String> {
            std::future::pending().await
        }
    }

    /// The gate's own budget ends a policy call that never answers: the call
    /// is denied (`gate_unavailable`), not held, so no pending record is
    /// written for it.
    #[tokio::test]
    async fn a_policy_that_never_answers_is_denied_within_its_budget() {
        let mut cfg = config(vec![], Some("p::check"));
        cfg.policy.as_mut().unwrap().timeout_ms = 20;
        let args = json!({});
        let call = CallView {
            session_id: "s_1",
            function_id: "mail::send",
            namespace: None,
            implicit_namespace: None,
            arguments: &args,
        };
        let out = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            decide(&cfg, &manual(), &call, &SilentPolicy),
        )
        .await
        .expect("the policy budget ends the call");
        let Outcome::Deny(Denial::PolicyUnavailable { policy }) = out else {
            panic!("expected a policy_unavailable deny, got {out:?}");
        };
        assert_eq!(policy, "p::check");
        let envelope = crate::denial::policy_unavailable_envelope("mail::send", &policy);
        assert_eq!(envelope.denied_by, crate::types::DeniedBy::GateUnavailable);
    }

    #[tokio::test]
    async fn an_inline_rule_match_wins_and_the_policy_is_not_asked() {
        let p = FakePolicy::replying(json!({ "decision": "deny" }));
        let cfg = config(
            vec![json!("mail::send"), json!("!shell::*")],
            Some("p::check"),
        );
        assert_eq!(run(&cfg, &manual(), "mail::send", &p).await, Outcome::Allow);
        assert!(matches!(
            run(&cfg, &manual(), "shell::exec", &p).await,
            Outcome::Deny(Denial::Rule { .. })
        ));
        assert!(p.asked().is_empty());
    }

    #[tokio::test]
    async fn short_circuits_skip_the_policy() {
        let p = FakePolicy::failing("down");
        let cfg = config(vec![], Some("p::check"));
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(run(&cfg, &full, "mail::send", &p).await, Outcome::Allow);
        let granted = settings(PermissionMode::Manual, &["mail::send"]);
        assert_eq!(run(&cfg, &granted, "mail::send", &p).await, Outcome::Allow);
        assert!(p.asked().is_empty());
    }

    #[tokio::test]
    async fn the_policy_is_never_asked_about_a_human_only_target() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = config(vec![], Some("p::check"));
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            run(&cfg, &full, "approval::resolve", &p).await,
            Outcome::Deny(Denial::HumanOnly)
        );
        assert!(p.asked().is_empty());
    }
}
