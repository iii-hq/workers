//! The decision ladder over one config + settings snapshot, shared by
//! `approval::gate` (which acts on the outcome) and `approval::evaluate`
//! (which only reports it), so the probe can never drift from the hook.
//!
//!   1. human-only target → deny (the handlers check this first, before the
//!      snapshot; repeated here so the policy is never asked about one)
//!   2. `never` match → deny, in every mode; no grant lifts it. While
//!      `never` or `always_ask` lists anything, a configuration write
//!      ([`CONFIGURATION_WRITES`]) → deny too, in every mode: the floor
//!      protects itself from an agent that would rewrite the gate's entry
//!   3. `always_ask` match → hold, in every mode, unless the first inline
//!      rule to match the call is a `deny`, or no inline rule matches and the
//!      policy denies it or cannot answer (it stays denied: the floor only
//!      ever makes the gate stricter), or an approved_always grant covers this
//!      exact call (written only by `approval::approve-always`, whenever it
//!      was made);
//!      `always_allow`, allow rules and the policy do not lift it
//!   4. mode full → allow
//!   5. approved_always hit → allow
//!   6. mode auto AND always_allow hit → allow
//!   7. configuration `rules`, first match: allow → allow, deny → deny
//!   8. no rule matched: the configured policy function decides
//!      (allow / deny / needs_approval → hold; unparseable → hold;
//!      failure or timeout → deny, `gate_unavailable`); without one → hold.
//!      For `approval::evaluate` a policy `allow` is a hold: a probe's
//!      arguments are not the call's, which the policy may judge
//!
//! Inline rules are the operator's explicit lines; the policy decides the
//! rest. `never` and `always_ask` are the deployment's floor under both, and
//! under every mode. No writes happen here: holding is the gate's job.

use serde_json::Value;

use crate::config::WorkerConfig;
use crate::decision;
use crate::permissions::Decision;
use crate::policy::{self, PolicyClient, PolicyVerdict, Subject};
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
    /// A `never` pattern covers the call.
    Never { pattern: String },
    /// A configuration write while the floor lists anything: the floor
    /// protects itself.
    FloorGuard,
    /// The floor lists do not compile. `WorkerConfig::from_json` refuses
    /// such a value, so only a config built in code gets here; fail closed.
    FloorInvalid { error: String },
}

/// Who asks: the hook deciding a call, the hook deciding a call a person
/// already allowed (its resume reaching a later binding), or
/// `approval::evaluate` probing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    Gate,
    /// A person allowed this very call: the policy is not asked again, since
    /// the person's allow stands over it; where the ladder would ask, the
    /// call holds, and the hold path lets it through.
    Approved,
    Probe,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HoldCause {
    /// No rule matched and no policy is configured.
    NoRule,
    /// The policy function answered `needs_approval`.
    Policy { reason: Option<String> },
    /// The policy function's reply did not parse.
    PolicyUnparseable { policy: String, error: String },
    /// An `always_ask` pattern covers the call.
    AlwaysAsk { pattern: String },
    /// The policy allowed a probe. Its arguments are placeholders or a
    /// binding's, not those of the call that will run, so it allows nothing
    /// unattended (the gate without a policy answers an unmatched probe this
    /// way too).
    PolicyAllowedProbe,
    /// A person allowed this very call; the policy was not asked again.
    PersonAllowed,
}

pub async fn decide(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Outcome {
    if decision::is_human_only(call.function_id) {
        return Outcome::Deny(Denial::HumanOnly);
    }
    if let Some(floor) = floor(cfg, settings, call, policy_client, asker).await {
        return floor;
    }
    if decision::pre_policy_allow(
        settings,
        call.namespace,
        call.implicit_namespace,
        call.function_id,
    ) {
        return Outcome::Allow;
    }
    // A `rules` list that does not compile is dropped whole (every call then
    // holds, as it always has). Its denies are dropped with it, so the policy
    // is not asked either: it would decide calls the operator's lines deny.
    let (permissions, rules_valid) = match cfg.rules_if_valid() {
        Some(permissions) => (permissions, true),
        None => (cfg.permissions(), false),
    };
    match permissions.check_call(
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
            Some(_) if !rules_valid => Outcome::Hold(HoldCause::NoRule),
            Some(policy_cfg) => ask_policy(policy_cfg, call, policy_client, asker).await,
        },
    }
}

/// Step 8: what the policy function says about a call no inline rule matched.
async fn ask_policy(
    policy_cfg: &crate::config::PolicyConfig,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Outcome {
    if asker == Asker::Approved {
        return Outcome::Hold(HoldCause::PersonAllowed);
    }
    let subject = Subject {
        function_id: call.function_id,
        namespace: call.namespace,
        implicit_namespace: call.implicit_namespace,
        session_id: call.session_id,
        args: call.arguments,
    };
    let policy_id = policy_cfg.function_id.clone();
    match policy::consult(policy_client, policy_cfg, &subject).await {
        PolicyVerdict::Allow => match asker {
            Asker::Gate => Outcome::Allow,
            Asker::Probe => Outcome::Hold(HoldCause::PolicyAllowedProbe),
            Asker::Approved => Outcome::Hold(HoldCause::PersonAllowed),
        },
        PolicyVerdict::Deny {
            rule_id,
            reason,
            matched_constraint,
        } => Outcome::Deny(Denial::Policy {
            rule_id,
            reason,
            matched_constraint,
        }),
        PolicyVerdict::NeedsApproval { reason } => Outcome::Hold(HoldCause::Policy { reason }),
        PolicyVerdict::Unparseable { error } => {
            tracing::warn!(policy = %policy_id, error = %error, "unparseable policy reply; holding the call");
            Outcome::Hold(HoldCause::PolicyUnparseable {
                policy: policy_id,
                error,
            })
        }
        PolicyVerdict::Unavailable { error } => {
            // `error` is a kind, never a remote message: the client reports
            // it that way (`policy::error_kind`).
            tracing::warn!(policy = %policy_id, error = %error, "policy call failed; denying the call");
            Outcome::Deny(Denial::PolicyUnavailable { policy: policy_id })
        }
    }
}

/// The `configuration` worker's writes. Any of them could replace the gate's
/// own entry and drop `never` / `always_ask`, so while either lists anything
/// they are denied in every mode, whatever the grants, rules or policy. The
/// human-only check covers only `approval::*`.
pub const CONFIGURATION_WRITES: [&str; 4] = [
    "configuration::set",
    "configuration::ensure",
    "configuration::register",
    "configuration::migrate",
];

/// Step 2: the floor's denials, which need neither the session's settings
/// nor its pending record: a `never` match, the configuration-write guard,
/// or lists that do not compile. `approval::gate` runs this before it holds
/// a redelivered step again, so a call added to `never` after it was held is
/// denied, not held. `None` with both lists empty.
pub fn floor_denial(cfg: &WorkerConfig, call: &CallView<'_>) -> Option<Denial> {
    let never = match (cfg.never_patterns(), cfg.always_ask_patterns()) {
        (Ok(never), Ok(_)) => never,
        (Err(error), _) | (_, Err(error)) => return Some(Denial::FloorInvalid { error }),
    };
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    if let Some(pattern) = never.matching(ns, implicit, id) {
        return Some(Denial::Never { pattern });
    }
    // In every namespace: a write to any configuration worker is refused
    // rather than guessing which one holds the gate's entry.
    if !(cfg.never.is_empty() && cfg.always_ask.is_empty()) && CONFIGURATION_WRITES.contains(&id) {
        return Some(Denial::FloorGuard);
    }
    None
}

/// Steps 2-3: what the deployment's floor decides, if anything.
async fn floor(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Option<Outcome> {
    if let Some(denial) = floor_denial(cfg, call) {
        return Some(Outcome::Deny(denial));
    }
    let always_ask = match cfg.always_ask_patterns() {
        Ok(always_ask) => always_ask,
        Err(error) => return Some(Outcome::Deny(Denial::FloorInvalid { error })),
    };
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    let pattern = always_ask.matching(ns, implicit, id)?;
    // `always_ask` only ever makes the gate stricter: when the first inline
    // rule to match the call is a `deny`, it stays denied, so a person
    // cannot approve what the operator's own rules refuse. A `deny` that an
    // earlier `allow` shadows does not count: the call holds. When no inline
    // rule matched, the policy is asked as it would have been, and its deny
    // (or its fail-closed deny) stands too, before any grant.
    let rules = cfg.rules_if_valid();
    let first = rules.as_ref().unwrap_or(&cfg.permissions()).check_call(
        ns,
        implicit,
        id,
        call.arguments,
        settings.mode,
    );
    match first {
        Decision::Deny {
            rule_id,
            matched_constraint,
        } => {
            return Some(Outcome::Deny(Denial::Rule {
                rule_id,
                matched_constraint,
            }));
        }
        Decision::NeedsApproval => {
            if let (Some(policy_cfg), Some(_)) = (&cfg.policy, &rules)
                && let Outcome::Deny(denial) =
                    ask_policy(policy_cfg, call, policy_client, asker).await
            {
                return Some(Outcome::Deny(denial));
            }
        }
        Decision::Allow { .. } => {}
    }
    if decision::approved_always_hit(settings, ns, implicit, id) {
        return Some(Outcome::Allow);
    }
    Some(Outcome::Hold(HoldCause::AlwaysAsk { pattern }))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::config::PolicyConfig;
    use crate::policy::{ContractCall, PolicyCall};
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

    impl PolicyClient for FakePolicy {
        fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
            Box::pin(async { Ok(None) })
        }

        fn ask(&self, function_id: &str, payload: Value, timeout_ms: u64) -> PolicyCall {
            self.asked
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload, timeout_ms));
            let reply = self.reply.clone();
            Box::pin(async move { reply })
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
        run_in(cfg, s, Some("laptop"), fid, p).await
    }

    async fn run_in(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        namespace: Option<&str>,
        fid: &str,
        p: &FakePolicy,
    ) -> Outcome {
        let args: Value = serde_json::from_str(ARGS).unwrap();
        let call = CallView {
            session_id: "s_1",
            function_id: fid,
            namespace,
            implicit_namespace: namespace,
            arguments: &args,
        };
        decide(cfg, s, &call, p, Asker::Gate).await
    }

    fn floored(never: &[&str], always_ask: &[&str]) -> WorkerConfig {
        WorkerConfig {
            // An allow-everything rule and a permissive policy: the floor
            // must hold against both.
            never: never.iter().map(|p| (*p).to_string()).collect(),
            always_ask: always_ask.iter().map(|p| (*p).to_string()).collect(),
            ..config(vec![json!("*")], Some("p::check"))
        }
    }

    const MODES: [PermissionMode; 3] = [
        PermissionMode::Manual,
        PermissionMode::Auto,
        PermissionMode::Full,
    ];

    fn never_hit(pattern: &str) -> Outcome {
        Outcome::Deny(Denial::Never {
            pattern: pattern.into(),
        })
    }

    fn ask_hit(pattern: &str) -> Outcome {
        Outcome::Hold(HoldCause::AlwaysAsk {
            pattern: pattern.into(),
        })
    }

    #[tokio::test]
    async fn never_denies_in_every_mode_and_no_grant_lifts_it() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = floored(&["secrets::*"], &[]);
        for mode in MODES {
            assert_eq!(
                run(&cfg, &settings(mode, &[]), "secrets::get", &p).await,
                never_hit("secrets::*"),
                "{mode:?}"
            );
            let granted = settings(mode, &["secrets::get"]);
            assert_eq!(
                run(&cfg, &granted, "secrets::get", &p).await,
                never_hit("secrets::*"),
                "{mode:?}"
            );
        }
        // Outside the floor the ladder runs as before.
        assert_eq!(run(&cfg, &manual(), "state::get", &p).await, Outcome::Allow);
        assert!(p.asked().is_empty());
    }

    #[tokio::test]
    async fn always_ask_holds_in_every_mode() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = floored(&[], &["shell::*"]);
        for mode in MODES {
            assert_eq!(
                run(&cfg, &settings(mode, &[]), "shell::exec", &p).await,
                ask_hit("shell::*"),
                "{mode:?}"
            );
        }
        assert!(p.asked().is_empty());
    }

    #[tokio::test]
    async fn an_approve_always_grant_lifts_always_ask_for_that_function_only() {
        let p = FakePolicy::replying(json!({ "decision": "deny" }));
        let cfg = floored(&[], &["shell::*"]);
        for mode in MODES {
            let granted = settings(mode, &["shell::exec"]);
            assert_eq!(
                run(&cfg, &granted, "shell::exec", &p).await,
                Outcome::Allow,
                "{mode:?}"
            );
            assert_eq!(
                run(&cfg, &granted, "shell::pty", &p).await,
                ask_hit("shell::*"),
                "{mode:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_auto_mode_trust_list_does_not_lift_always_ask() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = floored(&[], &["shell::*"]);
        let trusted = ApprovalSettings {
            mode: PermissionMode::Auto,
            always_allow: vec![AlwaysAllowEntry {
                namespace: None,
                function_id: "shell::*".into(),
                granted_at: 0,
                granted_by: GrantedBy::Seed,
            }],
            ..Default::default()
        };
        assert_eq!(
            run(&cfg, &trusted, "shell::exec", &p).await,
            ask_hit("shell::*")
        );
    }

    #[tokio::test]
    async fn an_inline_deny_still_denies_a_call_always_ask_covers() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = WorkerConfig {
            always_ask: vec!["storage::*".to_string()],
            ..config(
                vec![json!("!storage::saveBucket"), json!("*")],
                Some("p::check"),
            )
        };
        for mode in MODES {
            // Neither the floor nor a grant turns the operator's deny into a hold.
            let granted = settings(mode, &["storage::saveBucket"]);
            assert!(
                matches!(
                    run(&cfg, &granted, "storage::saveBucket", &p).await,
                    Outcome::Deny(Denial::Rule { .. })
                ),
                "{mode:?}"
            );
            assert_eq!(
                run(&cfg, &settings(mode, &[]), "storage::getObject", &p).await,
                ask_hit("storage::*"),
                "{mode:?}"
            );
        }
        assert!(p.asked().is_empty());
    }

    /// Only an inline `deny` that is the first rule to match counts: one an
    /// earlier `allow` shadows does not turn the hold into a deny.
    #[tokio::test]
    async fn a_shadowed_inline_deny_does_not_deny_an_always_ask_call() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = WorkerConfig {
            always_ask: vec!["storage::*".to_string()],
            ..config(
                vec![json!("storage::saveBucket"), json!("!storage::*")],
                Some("p::check"),
            )
        };
        for mode in MODES {
            assert_eq!(
                run(&cfg, &settings(mode, &[]), "storage::saveBucket", &p).await,
                ask_hit("storage::*"),
                "{mode:?}"
            );
            assert!(
                matches!(
                    run(&cfg, &settings(mode, &[]), "storage::getObject", &p).await,
                    Outcome::Deny(Denial::Rule { .. })
                ),
                "{mode:?}"
            );
        }
        assert!(p.asked().is_empty());
    }

    /// The floor protects itself: an agent in mode `full` cannot rewrite the
    /// gate's configuration entry to drop it, whatever the grants, rules or
    /// policy. Reads still go through, and without a floor nothing changes.
    #[tokio::test]
    async fn the_floor_denies_configuration_writes_in_every_mode() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        for cfg in [floored(&["secrets::*"], &[]), floored(&[], &["shell::*"])] {
            for mode in MODES {
                for write in CONFIGURATION_WRITES {
                    let granted = settings(mode, &[write]);
                    assert_eq!(
                        run(&cfg, &granted, write, &p).await,
                        Outcome::Deny(Denial::FloorGuard),
                        "{mode:?} {write}"
                    );
                    assert_eq!(
                        run_in(&cfg, &granted, None, write, &p).await,
                        Outcome::Deny(Denial::FloorGuard),
                        "{mode:?} {write} without a namespace"
                    );
                }
                assert_eq!(
                    run(&cfg, &settings(mode, &[]), "configuration::get", &p).await,
                    Outcome::Allow,
                    "{mode:?}"
                );
            }
        }
        // No floor, no guard: `full` allows the write as before.
        let cfg = floored(&[], &[]);
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            run(&cfg, &full, "configuration::set", &p).await,
            Outcome::Allow
        );
        assert!(p.asked().is_empty());
    }

    #[tokio::test]
    async fn never_wins_over_always_ask_and_its_grant() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = floored(&["shell::exec"], &["shell::*"]);
        let granted = settings(PermissionMode::Full, &["shell::exec"]);
        assert_eq!(
            run(&cfg, &granted, "shell::exec", &p).await,
            never_hit("shell::exec")
        );
    }

    #[tokio::test]
    async fn floor_patterns_honour_the_namespace_qualifier() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = floored(&["laptop/shell::*"], &["desk/browser::*"]);
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            run_in(&cfg, &full, Some("laptop"), "shell::exec", &p).await,
            never_hit("laptop/shell::*")
        );
        assert_eq!(
            run_in(&cfg, &full, Some("desk"), "shell::exec", &p).await,
            Outcome::Allow
        );
        assert_eq!(
            run_in(&cfg, &full, Some("desk"), "browser::open", &p).await,
            ask_hit("desk/browser::*")
        );
        assert_eq!(
            run_in(&cfg, &full, Some("laptop"), "browser::open", &p).await,
            Outcome::Allow
        );
        // A call that names no namespace: a qualified floor pattern covers
        // it, failing closed.
        assert_eq!(
            run_in(&cfg, &full, None, "shell::exec", &p).await,
            never_hit("laptop/shell::*")
        );
    }

    #[tokio::test]
    async fn a_floor_that_does_not_compile_denies() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        for cfg in [floored(&["*/x"], &[]), floored(&[], &["!x"])] {
            let full = settings(PermissionMode::Full, &[]);
            assert!(matches!(
                run(&cfg, &full, "state::get", &p).await,
                Outcome::Deny(Denial::FloorInvalid { .. })
            ));
        }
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

    impl PolicyClient for SilentPolicy {
        fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
            Box::pin(async { Ok(None) })
        }

        fn ask(&self, _: &str, _: Value, _: u64) -> PolicyCall {
            Box::pin(std::future::pending())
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
            decide(&cfg, &manual(), &call, &SilentPolicy, Asker::Gate),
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

    /// `always_ask` only ever makes the gate stricter: for a call no inline
    /// rule matches, a policy deny (or its fail-closed deny) still denies, in
    /// every mode and over a grant. Anything else the policy says holds.
    #[tokio::test]
    async fn a_policy_deny_stands_over_always_ask() {
        let mut cfg = config(vec![], Some("p::check"));
        cfg.always_ask = vec!["shell::*".into()];
        let deny = FakePolicy::replying(json!({ "decision": "deny", "rule_id": "no_rm" }));
        for mode in MODES {
            for s in [settings(mode, &[]), settings(mode, &["shell::exec"])] {
                assert!(matches!(
                    run(&cfg, &s, "shell::exec", &deny).await,
                    Outcome::Deny(Denial::Policy { .. })
                ));
            }
        }
        let down = FakePolicy::failing("down");
        assert!(matches!(
            run(&cfg, &manual(), "shell::exec", &down).await,
            Outcome::Deny(Denial::PolicyUnavailable { .. })
        ));
        let allow = FakePolicy::replying(json!({ "decision": "allow" }));
        assert_eq!(
            run(&cfg, &manual(), "shell::exec", &allow).await,
            Outcome::Hold(HoldCause::AlwaysAsk {
                pattern: "shell::*".into()
            })
        );
        // An inline allow is the operator's line: the policy is not asked.
        let mut allowed = cfg.clone();
        allowed.rules = vec![json!("shell::exec")];
        assert!(matches!(
            run(&allowed, &manual(), "shell::exec", &deny).await,
            Outcome::Hold(HoldCause::AlwaysAsk { .. })
        ));
    }

    /// A `rules` list that does not compile is dropped whole, its denies
    /// with it: the policy is not asked then, or it would decide calls the
    /// operator's lines deny. The call holds, as it does with no policy.
    #[tokio::test]
    async fn a_broken_rule_list_holds_without_asking_the_policy() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = config(vec![json!("!shell::*"), json!("*/x")], Some("p::check"));
        assert!(cfg.rules_if_valid().is_none());
        assert_eq!(
            run(&cfg, &manual(), "shell::exec", &p).await,
            Outcome::Hold(HoldCause::NoRule)
        );
        assert!(p.asked().is_empty());
    }

    /// `approval::evaluate` probes with placeholder or binding arguments: a
    /// policy `allow` judged on those allows nothing unattended. A deny stays
    /// a deny.
    #[tokio::test]
    async fn a_policy_allow_holds_a_probe() {
        let cfg = config(vec![], Some("p::check"));
        let args = json!({});
        let call = CallView {
            session_id: "s_1",
            function_id: "compose::add",
            namespace: None,
            implicit_namespace: None,
            arguments: &args,
        };
        let allow = FakePolicy::replying(json!({ "decision": "allow" }));
        assert_eq!(
            decide(&cfg, &manual(), &call, &allow, Asker::Probe).await,
            Outcome::Hold(HoldCause::PolicyAllowedProbe)
        );
        assert_eq!(
            decide(&cfg, &manual(), &call, &allow, Asker::Gate).await,
            Outcome::Allow
        );
        let deny = FakePolicy::replying(json!({ "decision": "deny" }));
        assert!(matches!(
            decide(&cfg, &manual(), &call, &deny, Asker::Probe).await,
            Outcome::Deny(Denial::Policy { .. })
        ));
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
