//! `approval::evaluate` — what would `approval::gate` decide for this call,
//! WITHOUT deciding it.
//!
//! The gate is a `pre_call` hook: it can only answer while a turn is
//! dispatching, and a `needs_approval` verdict WRITES a pending record for a
//! human to resolve. Callers that need the verdict ahead of time — the
//! harness, when an agent asks to observe a function with an ordinary
//! function as the target — cannot use it: an observer's target runs with
//! worker authority outside the turn loop, so it never reaches the gate at
//! all, and probing the gate itself would spawn phantom pendings nobody asked
//! for.
//!
//! This runs the SAME decision ladder as [`super::gate`] ([`crate::ladder`]:
//! human-only defense, mode/always-allow short-circuit, the configured rules,
//! then the policy function for a call no rule matched) and reports the
//! verdict. It never writes: no pending record, no settings seeding. Asking
//! the policy function is a call, not a write; a policy that writes on being
//! asked breaks that promise, so keep policies side-effect free.
//!
//! SECURITY: the point of the probe is the invariant "a reaction may not do
//! what a direct call could not do unapproved". An observer is only safe when
//! this answers `allow`; `needs_approval` means the deployment wants a human
//! in the loop, and an observer's target has no way to ask one.

use super::Deps;
use crate::decision;
use crate::error::ApprovalError;
use crate::ladder::{self, Asker, CallView, Denial, HoldCause, Outcome};
use crate::settings;
use crate::types::{EvaluateRequest, EvaluateResponse, EvaluateVerdict, validate_id};

pub async fn handle(deps: &Deps, req: EvaluateRequest) -> Result<EvaluateResponse, ApprovalError> {
    validate_id("session_id", &req.session_id)?;
    if req.function_id.trim().is_empty() {
        return Err(ApprovalError::InvalidPayload(
            "function_id must be a non-empty function id".into(),
        ));
    }

    // 1. Human-only defense — same precedence as the gate: before settings,
    //    before config rules, regardless of mode.
    if decision::is_human_only(&req.function_id) {
        return Ok(EvaluateResponse {
            verdict: EvaluateVerdict::Deny,
            reason: Some(format!(
                "{} is human-only and can never be called by an agent",
                req.function_id
            )),
        });
    }

    let cfg = deps.config().await;
    // Tolerant read like the gate's: a state outage degrades to configuration
    // defaults rather than failing the probe open.
    let stored = settings::read_tolerant(deps.iii.as_ref(), &req.session_id).await;
    let (effective, _) = settings::effective(stored, &cfg);

    let arguments = req
        .arguments
        .clone()
        .unwrap_or_else(|| serde_json::json!({}));
    let view = CallView {
        session_id: &req.session_id,
        function_id: &req.function_id,
        namespace: req.namespace.as_deref(),
        implicit_namespace: req.implicit_namespace.as_deref(),
        arguments: &arguments,
        limited: req.limited,
    };
    // Only a caller that names the arguments can vouch for them.
    let asker = if req.exact && req.arguments.is_some() {
        Asker::ExactProbe
    } else {
        Asker::Probe
    };
    let outcome = ladder::decide(&cfg, &effective, &view, deps.iii.as_ref(), asker).await;
    answer(&req.function_id, outcome)
}

/// What the probe answers. The gate holds a call whose mark it cannot read,
/// but a probe that cannot read it has no verdict: `needs_approval` would tell
/// a caller that asks after the fact that a person had been asked.
fn answer(function_id: &str, outcome: Outcome) -> Result<EvaluateResponse, ApprovalError> {
    match outcome {
        Outcome::Hold(HoldCause::MarkUnread) => Err(ApprovalError::MarkUnavailable),
        outcome => Ok(response(function_id, outcome)),
    }
}

/// The verdict and reason the probe reports for a ladder outcome.
pub fn response(function_id: &str, outcome: Outcome) -> EvaluateResponse {
    let (verdict, reason) = match outcome {
        Outcome::Allow | Outcome::AllowedBy(_) => {
            return EvaluateResponse {
                verdict: EvaluateVerdict::Allow,
                reason: None,
            };
        }
        Outcome::Deny(denial) => (EvaluateVerdict::Deny, deny_reason(function_id, denial)),
        Outcome::Hold(cause) => (
            EvaluateVerdict::NeedsApproval,
            hold_reason(function_id, cause),
        ),
    };
    EvaluateResponse {
        verdict,
        reason: Some(reason),
    }
}

fn deny_reason(function_id: &str, denial: Denial) -> String {
    match denial {
        Denial::HumanOnly => {
            format!("{function_id} is human-only and can never be called by an agent")
        }
        Denial::Rule { rule_id, .. } => {
            format!("{function_id} is denied by permission rule {rule_id}")
        }
        Denial::Policy {
            rule_id,
            reason: Some(reason),
            ..
        } => format!("{function_id} is denied by policy rule {rule_id}: {reason}"),
        Denial::Policy { rule_id, .. } => {
            format!("{function_id} is denied by policy rule {rule_id}")
        }
        Denial::PolicyUnavailable { policy } => {
            format!("the policy {policy} did not answer, so {function_id} is denied")
        }
        Denial::Never { pattern } => format!(
            "{function_id} is never callable by an agent on this deployment (never: {pattern})"
        ),
        Denial::FloorGuard => format!(
            "{function_id} writes configuration, which no agent may do while this deployment keeps a never, always_ask, always_judge or needs_no_human list"
        ),
        Denial::FloorInvalid { error } => format!(
            "approval-gate cannot read its never / always_ask / always_judge lists ({error}), so {function_id} is denied"
        ),
    }
}

fn hold_reason(function_id: &str, cause: HoldCause) -> String {
    match cause {
        HoldCause::NoRule => {
            format!("{function_id} requires human approval per this deployment's permission rules")
        }
        HoldCause::Policy {
            reason: Some(reason),
        } => {
            format!("{function_id} requires human approval per this deployment's policy: {reason}")
        }
        HoldCause::Policy { reason: None } => {
            format!("{function_id} requires human approval per this deployment's policy")
        }
        HoldCause::PolicyUnparseable { policy, .. } => format!(
            "{function_id} requires human approval: the policy function {policy} gave no readable answer"
        ),
        HoldCause::AlwaysAsk { pattern } => format!(
            "{function_id} requires human approval every time on this deployment (always_ask: {pattern})"
        ),
        HoldCause::PolicyAllowedProbe => format!(
            "{function_id} is allowed by this deployment's policy only for the arguments it judges, and a probe's are not the call's, so it requires human approval"
        ),
        // Only the gate asks for a call a person allowed; a probe never does.
        HoldCause::PersonAllowed => {
            format!("{function_id} requires human approval for each call")
        }
        HoldCause::OwnEntry => format!(
            "{function_id} requires human approval every time: it changes approval-gate's own configuration"
        ),
        HoldCause::Marked => format!(
            "{function_id} requires human approval every time: its worker says a person must allow it"
        ),
        HoldCause::MarkedEachTime { .. } => format!(
            "{function_id} requires human approval for every single call: its worker says so, and an earlier \"always\" does not cover it"
        ),
        HoldCause::MarkUnread => format!(
            "{function_id} requires human approval: the gate could not read whether its worker says a person must allow it"
        ),
        HoldCause::Unmarked => format!(
            "{function_id} requires human approval on this deployment: its worker does not say whether a person must allow it"
        ),
        HoldCause::ForeignSpawn => format!(
            "{function_id} into another harness requires human approval every time: its agent \
             runs with the person's own permissions there"
        ),
        HoldCause::Unjudged { pattern } => format!(
            "{function_id} requires human approval: this deployment's policy judges each call of it (always_judge: {pattern}) and gave no answer"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::{add_always_allow, approve_always, set_mode};
    use crate::settings::SETTINGS_SCOPE;
    use crate::testkit::{BootOpts, state_get, with_stack};
    use crate::types::{
        AlwaysAllowMutationRequest, ApproveAlwaysRequest, PermissionMode, SetModeRequest,
    };

    /// Every ladder outcome maps to the verdict the gate acts on: allow ↔
    /// continue, deny ↔ deny, hold ↔ needs_approval.
    /// A mark that could not be read has none (the test below).
    #[test]
    fn every_ladder_outcome_maps_to_the_gates_verdict() {
        let denials = [
            Denial::HumanOnly,
            Denial::Rule {
                rule_id: "!shell::*".into(),
                matched_constraint: None,
            },
            Denial::Policy {
                rule_id: "no_send".into(),
                reason: Some("not from work".into()),
                matched_constraint: None,
            },
            Denial::PolicyUnavailable {
                policy: "p::check".into(),
            },
            Denial::Never {
                pattern: "mail::*".into(),
            },
            Denial::FloorGuard,
            Denial::FloorInvalid {
                error: "pattern 0".into(),
            },
        ];
        for denial in denials {
            let out = response("mail::send", Outcome::Deny(denial));
            assert_eq!(out.verdict, EvaluateVerdict::Deny);
            assert!(out.reason.unwrap().contains("mail::send"));
        }
        let holds = [
            HoldCause::NoRule,
            HoldCause::Policy { reason: None },
            HoldCause::PolicyUnparseable {
                policy: "p::check".into(),
                error: "missing field".into(),
            },
            HoldCause::AlwaysAsk {
                pattern: "mail::*".into(),
            },
            HoldCause::PolicyAllowedProbe,
            HoldCause::Unjudged {
                pattern: "mail::*".into(),
            },
            HoldCause::ForeignSpawn,
            HoldCause::OwnEntry,
            HoldCause::Marked,
            HoldCause::Unmarked,
            HoldCause::MarkedEachTime { description: None },
        ];
        for cause in holds {
            let out = response("mail::send", Outcome::Hold(cause));
            assert_eq!(out.verdict, EvaluateVerdict::NeedsApproval);
            assert!(out.reason.unwrap().contains("human approval"));
        }
        let out = response("mail::send", Outcome::Allow);
        assert_eq!(out.verdict, EvaluateVerdict::Allow);
        assert!(out.reason.is_none());
    }

    // Prevents: a history that asks the probe afterwards noting a person's
    // approval because the mark could not be read that time.
    #[test]
    fn a_probe_that_cannot_read_the_mark_has_no_verdict() {
        let error = answer("mail::send", Outcome::Hold(HoldCause::MarkUnread)).unwrap_err();
        assert_eq!(error, ApprovalError::MarkUnavailable);
        // The error must not read like a missing gate.
        let text = error.to_string().to_ascii_lowercase();
        for absent in [
            "function_not_found",
            "not found",
            "no worker",
            "unregistered",
        ] {
            assert!(!text.contains(absent), "reads as no gate: {text}");
        }
        let marked = answer("mail::send", Outcome::Hold(HoldCause::Marked)).unwrap();
        assert_eq!(marked.verdict, EvaluateVerdict::NeedsApproval);
    }

    #[test]
    fn policy_reasons_reach_the_probe() {
        let out = response(
            "mail::send",
            Outcome::Deny(Denial::Policy {
                rule_id: "no_send".into(),
                reason: Some("not from work".into()),
                matched_constraint: None,
            }),
        );
        assert_eq!(
            out.reason.as_deref(),
            Some("mail::send is denied by policy rule no_send: not from work")
        );
    }

    fn req(function_id: &str) -> EvaluateRequest {
        EvaluateRequest {
            session_id: "s_1".into(),
            function_id: function_id.into(),
            namespace: None,
            implicit_namespace: None,
            arguments: None,
            exact: false,
            limited: false,
        }
    }

    /// The probe must report the same ladder the gate walks, and must leave no
    /// trace — a pending record written by a probe is an approval prompt no
    /// human asked for.
    #[tokio::test(flavor = "multi_thread")]
    async fn reports_the_gate_ladder_and_never_writes() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            // Unlisted under a needs-approval deployment: the verdict an
            // agent's observer must be refused on.
            let out = handle(&stack.deps, req("fp::pipe")).await.unwrap();
            assert_eq!(out.verdict, EvaluateVerdict::NeedsApproval);
            assert!(out.reason.unwrap().contains("human approval"));

            // Probing wrote nothing: no settings record, no pending.
            assert!(state_get(&stack.iii, SETTINGS_SCOPE, "s_1").await.is_null());

            // An auto-mode trust-list entry does NOT flip a manual-mode
            // session: `always_allow` only short-circuits in auto mode, so the
            // observer stays refused here.
            add_always_allow::handle(
                &stack.deps,
                AlwaysAllowMutationRequest {
                    session_id: "s_1".into(),
                    namespace: None,
                    function_id: "fp::pipe".into(),
                },
            )
            .await
            .unwrap();
            assert_eq!(
                handle(&stack.deps, req("fp::pipe")).await.unwrap().verdict,
                EvaluateVerdict::NeedsApproval
            );

            // A remembered human decision ("approve always") applies in EVERY
            // mode — a human was in the loop, so the observer is safe.
            approve_always::handle(
                &stack.deps,
                ApproveAlwaysRequest {
                    session_id: "s_1".into(),
                    namespace: None,
                    function_id: "fp::pipe".into(),
                },
            )
            .await
            .unwrap();
            let out = handle(&stack.deps, req("fp::pipe")).await.unwrap();
            assert_eq!(out.verdict, EvaluateVerdict::Allow);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn human_only_targets_are_denied_even_in_full_mode() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            set_mode::handle(
                &stack.deps,
                SetModeRequest {
                    session_id: "s_1".into(),
                    mode: PermissionMode::Full,
                },
            )
            .await
            .unwrap();
            // Full mode allows ordinary calls…
            assert_eq!(
                handle(&stack.deps, req("fp::pipe")).await.unwrap().verdict,
                EvaluateVerdict::Allow
            );
            // …but never a human-only one.
            let out = handle(&stack.deps, req("approval::resolve")).await.unwrap();
            assert_eq!(out.verdict, EvaluateVerdict::Deny);
            assert!(out.reason.unwrap().contains("human-only"));
        })
        .await;
    }

    // Prevents: the probe reporting `allow` for a sub-agent in another
    // harness that the gate itself would hold for the person.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sub_agent_in_another_harness_needs_the_person_even_in_full_mode() {
        with_stack(BootOpts::allow(), |stack| async move {
            set_mode::handle(
                &stack.deps,
                SetModeRequest {
                    session_id: "s_1".into(),
                    mode: PermissionMode::Full,
                },
            )
            .await
            .unwrap();
            let spawn = |harness: &str| EvaluateRequest {
                arguments: Some(serde_json::json!({ "task": "x", "harness": harness })),
                ..req(crate::decision::SPAWN_ID)
            };
            assert_eq!(
                handle(&stack.deps, spawn("iii")).await.unwrap().verdict,
                EvaluateVerdict::Allow
            );
            assert_eq!(
                handle(&stack.deps, spawn("claude-code"))
                    .await
                    .unwrap()
                    .verdict,
                EvaluateVerdict::NeedsApproval
            );
        })
        .await;
    }

    /// `exact` counts only beside the arguments it vouches for.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_probe_takes_the_policys_allow_only_for_exact_arguments() {
        with_stack(BootOpts::allow(), |stack| async move {
            for id in ["web::fetch", "test-policy::allows"] {
                stack.iii.register_function(
                    id,
                    iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                        Ok::<_, iii_sdk::errors::Error>(serde_json::json!({ "decision": "allow" }))
                    }),
                );
            }
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                default_mode: PermissionMode::Full,
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::allows".into(),
                    timeout_ms: 2_000,
                    judged_only: true,
                }),
                always_judge: vec!["web::fetch".into()],
                ..crate::config::WorkerConfig::default()
            });
            let args = || Some(serde_json::json!({ "url": "https://example.com/" }));
            for (arguments, exact, verdict) in [
                (args(), true, EvaluateVerdict::Allow),
                (args(), false, EvaluateVerdict::NeedsApproval),
                (None, true, EvaluateVerdict::NeedsApproval),
            ] {
                let probe = EvaluateRequest {
                    arguments,
                    exact,
                    ..req("web::fetch")
                };
                assert_eq!(
                    handle(&stack.deps, probe).await.unwrap().verdict,
                    verdict,
                    "{exact}"
                );
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn malformed_requests_are_rejected() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            assert!(handle(&stack.deps, req("  ")).await.is_err());
            let bad_session = EvaluateRequest {
                session_id: String::new(),
                function_id: "fp::pipe".into(),
                namespace: None,
                implicit_namespace: None,
                arguments: None,
                exact: false,
                limited: false,
            };
            assert!(handle(&stack.deps, bad_session).await.is_err());
        })
        .await;
    }

    /// `namespace` (the call's) and `implicit_namespace` (the caller's) are
    /// different fields: a grant for the implicit one must not release a call
    /// in the explicit one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_grant_is_matched_on_the_call_namespace_not_the_implicit_one() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let grant = |ns: &str| ApproveAlwaysRequest {
                session_id: "s_1".into(),
                namespace: Some(ns.into()),
                function_id: "fp::pipe".into(),
            };
            let probe = || EvaluateRequest {
                namespace: Some("zz-a".into()),
                implicit_namespace: Some("default".into()),
                ..req("fp::pipe")
            };
            approve_always::handle(&stack.deps, grant("default"))
                .await
                .unwrap();
            assert_eq!(
                handle(&stack.deps, probe()).await.unwrap().verdict,
                EvaluateVerdict::NeedsApproval
            );
            approve_always::handle(&stack.deps, grant("zz-a"))
                .await
                .unwrap();
            assert_eq!(
                handle(&stack.deps, probe()).await.unwrap().verdict,
                EvaluateVerdict::Allow
            );
        })
        .await;
    }
}
