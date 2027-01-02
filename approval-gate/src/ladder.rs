//! The decision ladder over one config + settings snapshot, shared by
//! `approval::gate` (which acts on the outcome) and `approval::evaluate`
//! (which only reports it), so the probe can never drift from the hook.
//!
//!   1. human-only target → deny (the handlers check this first, before the
//!      snapshot; repeated here so the policy is never asked about one)
//!   2. `never` match → deny, in every mode; no grant lifts it. While
//!      `never` or `always_ask` lists anything, a configuration write
//!      ([`CONFIGURATION_WRITES`]) → deny too, in every mode: the floor
//!      protects itself from an agent that would rewrite the gate's entry.
//!      Then a sub-agent in another harness ([`decision::is_foreign_spawn`])
//!      → hold, in every mode, unless the first inline rule to match the
//!      call is a `deny`, or no inline rule matches and the policy denies it
//!      or cannot answer (it stays denied). No grant, no `always_allow`, no
//!      allow rule and no policy allow lifts it: its agent runs with the
//!      person's own permissions in that harness (chat-harnesses H32)
//!   3. `always_ask` match → hold, in every mode, unless the first inline
//!      rule to match the call is a `deny`, or no inline rule matches and the
//!      policy denies it or cannot answer (it stays denied: the floor only
//!      ever makes the gate stricter), or an approved_always grant covers this
//!      exact call (written only by `approval::approve-always`, whenever it
//!      was made) while the `rules` list is valid as a whole; a probe of such
//!      a call holds while a policy applies;
//!      `always_allow`, allow rules and the policy do not lift it
//!   4. mode full → allow
//!   5. approved_always hit → allow
//!   6. mode auto AND always_allow hit → allow
//!   7. configuration `rules`, first match: allow → allow, deny → deny; a
//!      list not valid as a whole runs only its deny lines
//!   8. no rule matched: the configured policy function decides
//!      (allow / deny / needs_approval → hold; unparseable → hold;
//!      failure or timeout → deny, `gate_unavailable`); without one → hold,
//!      or allow when `rules` is valid as a whole, the person said that the
//!      session's own limits do the asking (`approval::let-through`), and the
//!      harness says that it has some.
//!      For `approval::evaluate` a policy `allow` is a hold: a probe's
//!      arguments are not the call's, which the policy may judge
//!
//! A call that goes by the permission of another function
//! ([`iii_renamed_functions::goes_by`]), and that no line of a list is about
//! alone, gets what that list says of the other: denied where the other is,
//! and where the other runs or holds, allowed, for what it carries on was let
//! through. Two things still hold it: a rule that turns on the other's
//! arguments, which this call doesn't have, and a configured policy, which is
//! asked about the call itself.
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
    /// The session has limits of its own: the harness judges the call after
    /// the gate.
    pub limited: bool,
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
    /// A sub-agent in another harness: the person approves each one.
    ForeignSpawn,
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
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    if decision::pre_policy_allow(settings, ns, implicit, id) {
        return Outcome::Allow;
    }
    // A `rules` list that is not valid as a whole (it does not compile, or
    // the parser could not read an entry) runs only its readable deny lines:
    // any other call that gets this far holds. The policy is not asked either: it would
    // decide calls the operator's unreadable lines meant to deny.
    let (permissions, rules_valid) = match cfg.rules_if_valid() {
        Some(permissions) => (permissions, true),
        None => (cfg.permissions(), false),
    };
    // What a list that is not valid as a whole says of the call alone may be in
    // a line that it cannot read.
    let other = permissions.goes_by(ns, implicit, id, settings.mode);
    let other = other.filter(|_| rules_valid);
    if other.is_some_and(|other| decision::pre_policy_allow(settings, ns, implicit, other)) {
        return Outcome::Allow;
    }
    match permissions.check_call(ns, implicit, id, call.arguments, settings.mode) {
        Decision::Allow { .. } => Outcome::Allow,
        Decision::Deny {
            rule_id,
            matched_constraint,
        } => Outcome::Deny(Denial::Rule {
            rule_id,
            matched_constraint,
        }),
        Decision::NeedsApproval => match &cfg.policy {
            // Whoever is asked about the other is not asked about this too. But a
            // rule that turns on the other's arguments says nothing of a call
            // that doesn't have them.
            None if other.is_some() => {
                match permissions.turns_on_arguments(ns, implicit, id, settings.mode) {
                    true => Outcome::Hold(HoldCause::NoRule),
                    false => Outcome::Allow,
                }
            }
            None if rules_valid && call.limited && settings.limits_ask => Outcome::Allow,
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

/// Step 2, after `never`: a sub-agent in another harness, which the person
/// approves each time. Only a deny makes it stricter, as for `always_ask`: the first
/// inline rule to match it (a list not valid as a whole runs its deny lines
/// only), or, when none matched, the policy's deny or its failure. Nothing
/// lifts the hold: a person's approval of this very call is the hold path's
/// to let through.
async fn foreign_spawn(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Outcome {
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    let first = match cfg.rules_if_valid() {
        Some(rules) => rules.check_call(ns, implicit, id, call.arguments, settings.mode),
        None => cfg
            .permissions()
            .check_call(ns, implicit, id, call.arguments, settings.mode),
    };
    match first {
        Decision::Deny {
            rule_id,
            matched_constraint,
        } => {
            return Outcome::Deny(Denial::Rule {
                rule_id,
                matched_constraint,
            });
        }
        Decision::NeedsApproval => {
            if let Some(policy_cfg) = &cfg.policy
                && let Outcome::Deny(denial) =
                    ask_policy(policy_cfg, call, policy_client, asker).await
            {
                return Outcome::Deny(denial);
            }
        }
        Decision::Allow { .. } => {}
    }
    Outcome::Hold(HoldCause::ForeignSpawn)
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
    if decision::is_foreign_spawn(call.function_id, call.arguments) {
        return Some(foreign_spawn(cfg, settings, call, policy_client, asker).await);
    }
    let always_ask = match cfg.always_ask_patterns() {
        Ok(always_ask) => always_ask,
        Err(error) => return Some(Outcome::Deny(Denial::FloorInvalid { error })),
    };
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    let pattern = always_ask.asking(ns, implicit, id)?;
    // `always_ask` only ever makes the gate stricter: when the first inline
    // rule to match the call is a `deny`, it stays denied, so a person
    // cannot approve what the operator's own rules refuse. A `deny` that an
    // earlier `allow` shadows does not count: the call holds. When no inline
    // rule matched, the policy is asked as it would have been, and its deny
    // (or its fail-closed deny) stands too, before any grant.
    // A list that is not valid as a whole runs only its deny lines (as on
    // the main path), and a grant does not lift it either: the call holds.
    let rules = cfg.rules_if_valid();
    let mut probe_hold = None;
    let first = match &rules {
        Some(rules) => rules.check_call(ns, implicit, id, call.arguments, settings.mode),
        // Only its readable deny lines run (`WorkerConfig::permissions`).
        None => cfg
            .permissions()
            .check_call(ns, implicit, id, call.arguments, settings.mode),
    };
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
            // Here the policy can only make the call stricter (its deny
            // stands over a grant), so it is asked whatever the list.
            if let Some(policy_cfg) = &cfg.policy {
                match ask_policy(policy_cfg, call, policy_client, asker).await {
                    Outcome::Deny(denial) => return Some(Outcome::Deny(denial)),
                    Outcome::Hold(cause) if asker == Asker::Probe => probe_hold = Some(cause),
                    _ => {}
                }
            }
        }
        Decision::Allow { .. } => {}
    }
    // A rule that turns on the arguments judged the probe's, not the call's:
    // the call may meet a deny the probe missed, or miss an allow and meet
    // the policy, so the probe cannot promise an allow.
    if asker == Asker::Probe
        && rules
            .as_ref()
            .is_some_and(|rules| rules.turns_on_arguments(ns, implicit, id, settings.mode))
    {
        probe_hold.get_or_insert(HoldCause::AlwaysAsk {
            pattern: pattern.clone(),
        });
    }
    if rules.is_none() {
        return Some(Outcome::Hold(HoldCause::AlwaysAsk { pattern }));
    }
    if decision::approved_always_hit(settings, ns, implicit, id) {
        // A probe's arguments are not the call's: the policy has not judged
        // the real ones, so a grant does not turn the probe into an allow.
        return Some(probe_hold.map_or(Outcome::Allow, Outcome::Hold));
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
            limited: false,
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
        let asked = p.asked();
        assert_eq!(asked.len(), 1);
        let (function_id, payload, timeout_ms) = &asked[0];
        assert_eq!(function_id, "p::check");
        assert_eq!(
            payload,
            &json!({
                "function_id": "mail::send",
                "namespace": "laptop",
                "session_id": "s_1",
                "args": { "account": "work", "token": "<redacted>", "body": [[["deep"]]] }
            })
        );
        // What is left of the budget once the contract was read.
        assert!(*timeout_ms > 0 && *timeout_ms <= 1_234, "{timeout_ms}");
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
            limited: false,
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

    /// A `rules` list that does not compile runs only its readable deny
    /// lines, each that compiles: the policy is not asked then, or it would
    /// decide calls the operator's broken lines meant to deny. Any other call
    /// holds, as it does with no policy.
    #[tokio::test]
    async fn a_broken_rule_list_holds_without_asking_the_policy() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = config(vec![json!("!shell::*"), json!("*/x")], Some("p::check"));
        assert!(cfg.rules_if_valid().is_none());
        assert!(matches!(
            run(&cfg, &manual(), "shell::exec", &p).await,
            Outcome::Deny(Denial::Rule { .. })
        ));
        assert_eq!(
            run(&cfg, &manual(), "mail::send", &p).await,
            Outcome::Hold(HoldCause::NoRule)
        );
        assert!(p.asked().is_empty());
    }

    /// A rule the parser drops (an unknown `action`) makes the list invalid:
    /// the call holds without asking the policy, which would otherwise decide
    /// a call the operator meant to deny.
    #[tokio::test]
    async fn a_rule_with_an_unknown_action_holds_without_asking_the_policy() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let cfg = config(
            vec![json!({ "function": "shell::*", "action": "dney" })],
            Some("p::check"),
        );
        assert!(cfg.rules_if_valid().is_none());
        assert_eq!(
            run(&cfg, &manual(), "shell::exec", &p).await,
            Outcome::Hold(HoldCause::NoRule)
        );
        assert!(p.asked().is_empty());
    }

    /// A list with any entry the parser drops holds every call, even one a
    /// later line would allow: the lines around a broken one do not run
    /// without it. An unknown mode or a constraint of an unknown kind drops
    /// its entry too.
    #[tokio::test]
    async fn a_dropped_entry_holds_every_call_even_one_a_later_line_allows() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        for broken in [
            json!({ "function": "shell::exec", "action": "dney" }),
            json!({ "function": "shell::exec", "action": "deny", "modes": ["Manual"] }),
            json!({ "function": "shell::exec", "action": "deny", "modes": "manual" }),
            json!({ "function": "shell::exec", "action": "allow", "args": { "cmd": { "regex": "^ls" } } }),
        ] {
            let cfg = config(vec![broken.clone(), json!("shell::*")], None);
            assert!(cfg.rules_if_valid().is_none(), "{broken}");
            assert_eq!(
                run(&cfg, &manual(), "shell::exec", &p).await,
                Outcome::Hold(HoldCause::NoRule),
                "{broken}"
            );
        }
        // A valid list mixing shorthand and structured rules stays valid.
        let cfg = config(
            vec![
                json!("!shell::rm"),
                json!({ "function": "shell::*", "action": "allow", "modes": ["auto", "full"], "args": { "cmd": { "matches": "^ls" } } }),
            ],
            None,
        );
        assert!(cfg.rules_if_valid().is_some());
    }

    /// On the `always_ask` path the policy can only make a call stricter, so
    /// it is asked even when the rule list is not valid: its deny stands
    /// over a grant.
    #[tokio::test]
    async fn an_invalid_list_does_not_skip_the_policy_s_deny_of_a_granted_always_ask_call() {
        let deny = FakePolicy::replying(json!({ "decision": "deny", "rule_id": "no_rm" }));
        let mut cfg = config(
            vec![json!({ "function": "x", "action": "dney" })],
            Some("p::check"),
        );
        cfg.always_ask = vec!["shell::exec".into()];
        let granted = settings(PermissionMode::Manual, &["shell::exec"]);
        assert!(cfg.rules_if_valid().is_none());
        assert!(matches!(
            run(&cfg, &granted, "shell::exec", &deny).await,
            Outcome::Deny(Denial::Policy { .. })
        ));
    }

    /// An auto-mode allow with `args` is a rule, never trust in the whole
    /// function: what it does not cover goes on, and a line before it wins.
    #[tokio::test]
    async fn an_auto_allow_with_args_is_checked_on_every_call() {
        let p = FakePolicy::replying(json!({ "decision": "deny" }));
        let decided = async |rules: Vec<Value>, policy: Option<&str>| {
            let cfg = WorkerConfig {
                default_mode: PermissionMode::Auto,
                ..config(rules, policy)
            };
            let (s, _) = crate::settings::effective(None, &cfg);
            run(&cfg, &s, "shell::exec", &p).await
        };
        // `ARGS` names the account `work`.
        let allow = |account: &str| {
            json!({ "function": "shell::exec", "action": "allow", "modes": ["auto"],
                    "args": { "account": { "equals": account } } })
        };
        assert_eq!(decided(vec![allow("work")], None).await, Outcome::Allow);
        assert_eq!(
            decided(vec![allow("home")], None).await,
            Outcome::Hold(HoldCause::NoRule)
        );
        assert!(matches!(
            decided(vec![json!("!shell::*"), allow("work")], None).await,
            Outcome::Deny(Denial::Rule { .. })
        ));
        assert!(matches!(
            decided(vec![allow("home")], Some("p::check")).await,
            Outcome::Deny(Denial::Policy { .. })
        ));
        assert_eq!(p.asked().len(), 1);
        let any = json!({ "function": "shell::exec", "action": "allow", "modes": ["auto"] });
        assert_eq!(decided(vec![any], None).await, Outcome::Allow);
    }

    /// Anything in a structured rule the parser cannot read drops the entry:
    /// a key it does not know, a `rule_id` that is not a string, a
    /// constraint with two kinds.
    #[test]
    fn a_rule_with_anything_unreadable_makes_the_list_invalid() {
        for broken in [
            json!({ "function": "shell::exec", "action": "allow", "arg": { "cmd": { "matches": "^ls" } } }),
            json!({ "function": "shell::exec", "action": "allow", "mode": ["auto"] }),
            json!({ "function": "shell::exec", "action": "deny", "args": { "cmd": { "matches": "rm", "equals": "x" } } }),
            json!({ "function": "shell::exec", "action": "deny", "rule_id": 7 }),
        ] {
            // Beside a valid auto-mode allow, which would seed on its own.
            let cfg = config(
                vec![
                    json!({ "function": "fs::read", "action": "allow", "modes": ["auto"] }),
                    broken.clone(),
                ],
                None,
            );
            assert!(cfg.rules_if_valid().is_none(), "{broken}");
            assert!(cfg.auto_allow_seed().is_empty(), "{broken}");
        }
        let valid = config(
            vec![
                json!({ "function": "shell::exec", "action": "deny", "rule_id": "no_exec", "args": { "cmd": { "equals": "rm" } } }),
            ],
            None,
        );
        assert!(valid.rules_if_valid().is_some());
    }

    /// An invalid list on the `always_ask` path allows nothing and a grant
    /// does not lift it: the call holds.
    #[tokio::test]
    async fn an_invalid_list_holds_a_granted_always_ask_call() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let mut cfg = config(
            vec![json!({ "function": "shell::exec", "action": "deny", "modes": ["Manual"] })],
            None,
        );
        cfg.always_ask = vec!["shell::exec".into()];
        let granted = settings(PermissionMode::Manual, &["shell::exec"]);
        assert!(matches!(
            run(&cfg, &granted, "shell::exec", &p).await,
            Outcome::Hold(HoldCause::AlwaysAsk { .. })
        ));
    }

    /// A list that is not valid as a whole still runs its readable deny
    /// lines, on both paths: a typo in one line never loosens another's deny.
    #[tokio::test]
    async fn an_invalid_list_still_denies_with_its_readable_deny_lines() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let mut cfg = config(
            vec![
                json!("!secrets::get"),
                json!({ "function": "fs::read", "action": "allow", "modes": ["Manual"] }),
                json!("fs::*"),
            ],
            Some("p::check"),
        );
        cfg.always_ask = vec!["secrets::get".into()];
        assert!(cfg.rules_if_valid().is_none());
        let granted = settings(PermissionMode::Manual, &["secrets::get"]);
        // The floor path, granted or not.
        assert!(matches!(
            run(&cfg, &granted, "secrets::get", &p).await,
            Outcome::Deny(Denial::Rule { .. })
        ));
        // The main path: the deny line denies, the allow line does not allow.
        let mut cfg = cfg.clone();
        cfg.always_ask = Vec::new();
        assert!(matches!(
            run(&cfg, &manual(), "secrets::get", &p).await,
            Outcome::Deny(Denial::Rule { .. })
        ));
        assert_eq!(
            run(&cfg, &manual(), "fs::write", &p).await,
            Outcome::Hold(HoldCause::NoRule)
        );
        assert!(p.asked().is_empty());
    }

    /// A probe of an `always_ask` function with an exact grant does not come
    /// back `Allow` while a policy applies: the policy judged the probe's
    /// arguments, not the call's.
    #[tokio::test]
    async fn a_grant_does_not_make_a_probe_of_always_ask_an_allow_under_a_policy() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let mut cfg = config(vec![], Some("p::check"));
        cfg.always_ask = vec!["compose::add".into()];
        let settings = settings(PermissionMode::Manual, &["compose::add"]);
        let call = CallView {
            session_id: "s_1",
            function_id: "compose::add",
            namespace: None,
            implicit_namespace: None,
            arguments: &json!({}),
            limited: false,
        };
        assert!(matches!(
            decide(&cfg, &settings, &call, &p, Asker::Probe).await,
            Outcome::Hold(HoldCause::PolicyAllowedProbe)
        ));
        assert_eq!(
            decide(&cfg, &settings, &call, &p, Asker::Gate).await,
            Outcome::Allow
        );
    }

    /// On the `always_ask` path a probe holds whenever a rule for the function
    /// turns on arguments: the real call may miss an allow the probe matched
    /// and meet the policy, or meet a deny the probe missed. When only rules
    /// on the function alone apply, the grant still makes the probe an allow.
    #[tokio::test]
    async fn a_rule_on_the_probe_s_arguments_does_not_make_a_granted_probe_an_allow() {
        let p = FakePolicy::replying(json!({ "decision": "deny" }));
        let settings = settings(PermissionMode::Manual, &["compose::add"]);
        let probe_args = json!({ "workers": "x" });
        let call = CallView {
            session_id: "s_1",
            function_id: "compose::add",
            namespace: None,
            implicit_namespace: None,
            arguments: &probe_args,
            limited: false,
        };
        let mut on_arguments = config(
            vec![
                json!({ "function": "compose::add", "action": "allow", "args": { "workers": { "equals": "x" } } }),
            ],
            Some("p::check"),
        );
        on_arguments.always_ask = vec!["compose::add".into()];
        assert!(matches!(
            decide(&on_arguments, &settings, &call, &p, Asker::Probe).await,
            Outcome::Hold(HoldCause::AlwaysAsk { .. })
        ));
        // The real call with those arguments matches the allow and the grant lets it through.
        assert_eq!(
            decide(&on_arguments, &settings, &call, &p, Asker::Gate).await,
            Outcome::Allow
        );
        // A deny that turns on arguments ahead of a function-only allow: the
        // probe misses it, the real call may not, with or without a policy.
        let mut deny_first = config(
            vec![
                json!({ "function": "compose::add", "action": "deny", "args": { "workers": { "equals": "evil" } } }),
                json!("compose::add"),
            ],
            None,
        );
        deny_first.always_ask = vec!["compose::add".into()];
        assert!(matches!(
            decide(&deny_first, &settings, &call, &p, Asker::Probe).await,
            Outcome::Hold(HoldCause::AlwaysAsk { .. })
        ));
        assert_eq!(
            decide(&deny_first, &settings, &call, &p, Asker::Gate).await,
            Outcome::Allow
        );
        let mut on_function = config(vec![json!("compose::add")], Some("p::check"));
        on_function.always_ask = vec!["compose::add".into()];
        assert_eq!(
            decide(&on_function, &settings, &call, &p, Asker::Probe).await,
            Outcome::Allow
        );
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
            limited: false,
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

    /// `harness::spawn` with `args`, decided for `asker`.
    async fn spawn_with(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        args: Value,
        p: &FakePolicy,
        asker: Asker,
    ) -> Outcome {
        let call = CallView {
            session_id: "s_1",
            function_id: decision::SPAWN_ID,
            namespace: None,
            implicit_namespace: None,
            arguments: &args,
            limited: false,
        };
        decide(cfg, s, &call, p, asker).await
    }

    fn foreign() -> Value {
        json!({ "task": "fix the test", "harness": "claude-code" })
    }

    /// Every grant a session can hold for `harness::spawn`, in `mode`.
    fn trusting(mode: PermissionMode) -> ApprovalSettings {
        let entry = AlwaysAllowEntry {
            namespace: None,
            function_id: decision::SPAWN_ID.into(),
            granted_at: 0,
            granted_by: GrantedBy::UserClick,
        };
        ApprovalSettings {
            mode,
            always_allow: vec![entry.clone()],
            approved_always: vec![entry],
            ..Default::default()
        }
    }

    // Prevents: a sub-agent in another harness, whose agent runs with the
    // person's own permissions there, started unasked because a mode, a
    // trust entry, an "approve always" grant, an allow rule, an always_ask
    // grant or the policy's allow said so (chat-harnesses H32).
    #[tokio::test]
    async fn nothing_lifts_the_hold_on_a_sub_agent_in_another_harness() {
        let p = FakePolicy::replying(json!({ "decision": "allow" }));
        let open = WorkerConfig {
            always_ask: vec![decision::SPAWN_ID.to_string()],
            ..config(vec![json!("harness::spawn"), json!("*")], Some("p::check"))
        };
        for mode in MODES {
            for asker in [Asker::Gate, Asker::Probe, Asker::Approved] {
                assert_eq!(
                    spawn_with(&open, &trusting(mode), foreign(), &p, asker).await,
                    Outcome::Hold(HoldCause::ForeignSpawn),
                    "{mode:?} {asker:?}"
                );
            }
            // An iii sub-agent goes by the ladder as before.
            let iii = json!({ "task": "fix the test", "harness": "iii" });
            let plain = config(vec![json!("*")], None);
            assert_eq!(
                spawn_with(&plain, &settings(mode, &[]), iii, &p, Asker::Gate).await,
                Outcome::Allow,
                "{mode:?}"
            );
        }
    }

    // Prevents: the person asked about a sub-agent the deployment refuses: a
    // `never` pattern, a deny rule, the policy's deny or its failure.
    #[tokio::test]
    async fn a_deny_still_denies_a_sub_agent_in_another_harness() {
        let full = trusting(PermissionMode::Full);
        let allows = FakePolicy::replying(json!({ "decision": "allow" }));
        let never = floored(&["harness::spawn"], &[]);
        assert_eq!(
            spawn_with(&never, &full, foreign(), &allows, Asker::Gate).await,
            never_hit("harness::spawn")
        );
        let ruled = config(vec![json!("!harness::spawn"), json!("*")], None);
        assert!(matches!(
            spawn_with(&ruled, &full, foreign(), &allows, Asker::Gate).await,
            Outcome::Deny(Denial::Rule { .. })
        ));
        let unmatched = config(vec![], Some("p::check"));
        let denies = FakePolicy::replying(json!({ "decision": "deny" }));
        assert!(matches!(
            spawn_with(&unmatched, &full, foreign(), &denies, Asker::Gate).await,
            Outcome::Deny(Denial::Policy { .. })
        ));
        let down = FakePolicy::failing("timeout");
        assert!(matches!(
            spawn_with(&unmatched, &full, foreign(), &down, Asker::Gate).await,
            Outcome::Deny(Denial::PolicyUnavailable { .. })
        ));
        // An allow rule matched first: the policy is not asked, and it holds.
        let allowed = config(vec![json!("harness::spawn")], Some("p::check"));
        assert_eq!(
            spawn_with(&allowed, &full, foreign(), &denies, Asker::Gate).await,
            Outcome::Hold(HoldCause::ForeignSpawn)
        );
    }

    fn limits_asking(mode: PermissionMode) -> ApprovalSettings {
        ApprovalSettings {
            limits_ask: true,
            ..settings(mode, &[])
        }
    }

    /// `function_id` called in a session with limits.
    async fn in_limits(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        function_id: &str,
        args: &Value,
        p: &FakePolicy,
    ) -> Outcome {
        let call = CallView {
            session_id: "s_1",
            function_id,
            namespace: Some("laptop"),
            implicit_namespace: Some("default"),
            arguments: args,
            limited: true,
        };
        decide(cfg, s, &call, p, Asker::Gate).await
    }

    /// Two have to say it: the person, once, and the harness, of every call.
    #[tokio::test]
    async fn only_the_limits_ask_where_the_person_said_so_and_there_are_some() {
        let p = FakePolicy::failing("nobody asks it");
        let (cfg, args) = (config(vec![], None), json!({}));
        let held = Outcome::Hold(HoldCause::NoRule);
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            let said = limits_asking(mode);
            let outcome = in_limits(&cfg, &said, "home::look", &args, &p).await;
            assert_eq!(outcome, Outcome::Allow);
            assert_eq!(run(&cfg, &said, "home::look", &p).await, held);
            let unsaid = settings(mode, &[]);
            let outcome = in_limits(&cfg, &unsaid, "home::look", &args, &p).await;
            assert_eq!(outcome, held);
        }
    }

    /// Prevents: a `never`, an `always_ask` or a rule of the operator's lifted
    /// by what the person said of the limits.
    #[tokio::test]
    async fn what_the_deployment_decides_stands_over_the_limits() {
        let args: Value = serde_json::from_str(ARGS).unwrap();
        let deny = json!({ "function": "home::look", "action": "deny" });
        let unreadable = json!({ "function": "x", "action": "maybe" });
        let asks = json!({ "decision": "needs_approval", "reason": "ask" });
        let floor = |never: &[&str], always_ask: &[&str]| WorkerConfig {
            rules: vec![],
            policy: None,
            ..floored(never, always_ask)
        };
        for (cfg, what) in [
            (floor(&["home::*"], &[]), "never"),
            (floor(&[], &["home::look"]), "always_ask"),
            (config(vec![deny], None), "a deny rule"),
            (config(vec![unreadable], None), "rules nobody can read"),
            (config(vec![], Some("p::check")), "the policy asks"),
        ] {
            let p = FakePolicy::replying(asks.clone());
            for mode in [PermissionMode::Manual, PermissionMode::Auto] {
                let s = limits_asking(mode);
                let outcome = in_limits(&cfg, &s, "home::look", &args, &p).await;
                assert_ne!(outcome, Outcome::Allow, "{what}");
            }
        }
        // Nor what is the person's alone, a configuration write while there
        // is a floor, or a sub-agent in another harness.
        let p = FakePolicy::failing("nobody asks it");
        let foreign = json!({ "task": "x", "harness": "claude-code" });
        let s = limits_asking(PermissionMode::Manual);
        for (id, args) in [
            ("approval::set-mode", &args),
            ("configuration::set", &args),
            (decision::SPAWN_ID, &foreign),
        ] {
            let cfg = floor(&["x::y"], &[]);
            let outcome = in_limits(&cfg, &s, id, args, &p).await;
            assert_ne!(outcome, Outcome::Allow, "{id}");
        }
    }

    const PUSH: &str = "cockpit::widgets::push";
    const WRITE: &str = "cockpit::widgets::write";
    /// What fits a push and `write` alike.
    const BOTH: [&str; 4] = [WRITE, "cockpit::widgets::*", "cockpit::*", "*"];
    /// What is about a push alone.
    const OWN: [&str; 3] = [PUSH, "*::push", "cockpit::widgets::p*"];

    async fn pushes(cfg: &WorkerConfig, s: &ApprovalSettings) -> Outcome {
        run(cfg, s, PUSH, &FakePolicy::failing("nobody asks it")).await
    }

    fn ruled(rules: Value) -> WorkerConfig {
        config(rules.as_array().unwrap().clone(), None)
    }

    fn denied(outcome: &Outcome) -> bool {
        matches!(outcome, Outcome::Deny(Denial::Rule { .. }))
    }

    const NO_RULE: Outcome = Outcome::Hold(HoldCause::NoRule);

    /// Prevents: the person asked about each number that a widget they let an
    /// agent write is given, and a push where `write` is refused.
    #[tokio::test]
    async fn a_push_runs_where_write_runs_or_asks_and_is_denied_where_write_is() {
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            let s = settings(mode, &[]);
            // Asked about, as no rule speaks of either.
            assert_eq!(pushes(&ruled(json!([])), &s).await, Outcome::Allow);
            for both in BOTH {
                let allowed = ruled(json!([both]));
                assert_eq!(pushes(&allowed, &s).await, Outcome::Allow, "{both}");
                let refused = ruled(json!([format!("!{both}"), "*"]));
                assert!(denied(&pushes(&refused, &s).await), "{both}");
                let floor = |never: &[&str], always_ask: &[&str]| WorkerConfig {
                    rules: vec![],
                    policy: None,
                    ..floored(never, always_ask)
                };
                let asked = floor(&[], &[both]);
                assert_eq!(pushes(&asked, &s).await, Outcome::Allow, "{both}");
                let never = floor(&[both], &[]);
                assert_eq!(pushes(&never, &s).await, never_hit(both));
            }
        }
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            pushes(&floored(&[WRITE], &[]), &full).await,
            never_hit(WRITE)
        );
    }

    /// Prevents: a rule that somebody wrote for a push and that counts for
    /// nothing.
    #[tokio::test]
    async fn a_line_about_a_push_alone_goes_before_what_is_said_of_write() {
        let s = settings(PermissionMode::Manual, &[]);
        for own in OWN {
            // The first line that fits decides, as for any function.
            let first = ruled(json!([WRITE, "cockpit::*", format!("!{own}")]));
            assert_eq!(pushes(&first, &s).await, Outcome::Allow, "{own}");
            let refused = ruled(json!([WRITE, format!("!{own}"), "cockpit::*"]));
            assert!(denied(&pushes(&refused, &s).await), "{own}");
            let allowed = ruled(json!([format!("!{WRITE}"), own]));
            assert_eq!(pushes(&allowed, &s).await, Outcome::Allow, "{own}");
            let some = json!({ "function": own, "action": "allow", "args": { "state": { "equals": "done" } } });
            assert_eq!(
                pushes(&ruled(json!([some, WRITE])), &s).await,
                NO_RULE,
                "{own}"
            );
            for mode in MODES {
                let s = settings(mode, &[WRITE]);
                let asked = WorkerConfig {
                    policy: None,
                    ..floored(&[], &["cockpit::*", own])
                };
                let outcome = pushes(&asked, &s).await;
                assert!(matches!(
                    outcome,
                    Outcome::Hold(HoldCause::AlwaysAsk { .. })
                ));
                assert_eq!(pushes(&floored(&[own], &[]), &s).await, never_hit(own));
            }
        }
    }

    /// Prevents: a push let through by a rule that weighs what only `write` is
    /// given.
    #[tokio::test]
    async fn a_rule_that_turns_on_what_write_is_given_has_a_push_asked_about() {
        let s = settings(PermissionMode::Manual, &[]);
        for both in BOTH {
            for action in ["allow", "deny"] {
                // Of a field that the push has too, and as it has it.
                for field in ["account", "title"] {
                    let some = json!({ "function": both, "action": action, "args": { field: { "equals": "work" } } });
                    for rules in [json!([some]), json!([some, "*"]), json!([some, "!*"])] {
                        let outcome = pushes(&ruled(rules.clone()), &s).await;
                        assert_eq!(outcome, NO_RULE, "{rules}");
                    }
                    // What comes before it decides, as ever.
                    let outcome = pushes(&ruled(json!([both, some])), &s).await;
                    assert_eq!(outcome, Outcome::Allow);
                    let outcome = pushes(&ruled(json!([format!("!{both}"), some])), &s).await;
                    assert!(denied(&outcome));
                }
            }
        }
        // Nor where the session's limits do the asking: they don't know that rule.
        let cfg = ruled(
            json!([{ "function": WRITE, "action": "allow", "args": { "title": { "equals": "x" } } }]),
        );
        let p = FakePolicy::failing("nobody asks it");
        let said = limits_asking(PermissionMode::Manual);
        assert_eq!(in_limits(&cfg, &said, PUSH, &json!({}), &p).await, NO_RULE);
    }

    /// What the session trusts `write` with, by a click or as auto does.
    #[tokio::test]
    async fn a_push_runs_where_the_session_always_runs_write() {
        let refused = ruled(json!([format!("!{WRITE}")]));
        let trusted = settings(PermissionMode::Manual, &[WRITE]);
        assert_eq!(pushes(&refused, &trusted).await, Outcome::Allow);
        for trusts in BOTH {
            let mut auto = settings(PermissionMode::Auto, &[]);
            auto.always_allow = settings(PermissionMode::Auto, &[trusts]).approved_always;
            assert_eq!(pushes(&refused, &auto).await, Outcome::Allow, "{trusts}");
            auto.mode = PermissionMode::Manual;
            assert!(denied(&pushes(&refused, &auto).await), "{trusts}");
        }
        let own = ruled(json!([format!("!{PUSH}")]));
        assert!(denied(&pushes(&own, &trusted).await));
    }

    /// Prevents: a push let through past a line that nobody can read, which may
    /// be about it, and past the operator's own policy.
    #[tokio::test]
    async fn a_push_holds_where_the_rules_cannot_be_read_and_the_policy_is_asked_about_it() {
        let s = settings(PermissionMode::Manual, &[WRITE]);
        let unreadable = json!({ "function": "x", "action": "maybe" });
        assert_eq!(pushes(&ruled(json!([unreadable])), &s).await, NO_RULE);
        let refused = ruled(json!([unreadable, format!("!{WRITE}")]));
        assert!(denied(&pushes(&refused, &s).await));

        let s = settings(PermissionMode::Manual, &[]);
        let cfg = config(vec![], Some("p::check"));
        let p = FakePolicy::replying(json!({ "decision": "deny", "rule_id": "no" }));
        let outcome = run(&cfg, &s, PUSH, &p).await;
        assert!(matches!(outcome, Outcome::Deny(Denial::Policy { .. })));
        assert_eq!(p.asked()[0].1["function_id"], PUSH);
    }
}
