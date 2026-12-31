//! The decision ladder over one config + settings snapshot, shared by
//! `approval::gate` (which acts on the outcome) and `approval::evaluate`
//! (which only reports it), so the probe can never drift from the hook.
//!
//!   1. human-only target → deny (the handlers check this first, before the
//!      snapshot; repeated here so the policy is never asked about one)
//!   2. `never` match → deny, in every mode; no grant lifts it. While
//!      `never`, `always_ask`, `always_judge` or `needs_no_human` lists anything, a configuration write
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
//!      An `always_judge` match comes before both holds: the policy function is
//!      asked in every mode. deny → deny, needs_approval → hold, and so do no
//!      policy, no answer and an unreadable one. allow → the ladder goes on
//!      as if the call were not listed: the list never lets a call run that
//!      would not have run anyway. No grant lifts its hold: the arguments
//!      decided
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
//!   9. a write to the gate's own configuration entry ([`writes_own_entry`])
//!      that all of this allows → hold, in every mode and past every grant:
//!      it could list a marked function in `needs_no_human`
//!  10. a call that is still allowed: a function its own worker marks
//!      `metadata.needs_human` → hold, and so does one whose mark cannot be
//!      read. Not in mode full, where the mark is not read, unless
//!      `ask_unmarked_in_full` is on. An approved_always grant lifts the mark,
//!      unless it is `each_time`; `needs_no_human` lifts every mark: the
//!      person's word over the worker's
//!  11. with `ask_unmarked_in_full`, a call that only mode full (step 4)
//!      allows, of a function without a mark → hold. An allow rule, an
//!      approved_always grant and `needs_no_human` are the person's own word
//!      about the function, so those calls run. The worker's `false` is not:
//!      it counts as no mark
//!
//! With `allow_listing_commands`, a shell command known to only list
//! ([`shell_judge`]) runs at step 8 before the policy is asked, and where step
//! 11 would ask for want of anybody's word. Every other question and every
//! denial stands, and so does the question for a probe, whose arguments are not
//! the call's.
//!
//! Inline rules are the operator's explicit lines; the policy decides the
//! rest. `never`, `always_ask` and `always_judge` are the deployment's floor
//! under both, and under every mode. No writes happen here: holding is the gate's job.

use std::time::Duration;

use serde_json::Value;

use crate::config::WorkerConfig;
use crate::decision;
use crate::permissions::Decision;
use crate::policy::{self, Mark, PolicyClient, PolicyVerdict, Subject};
use crate::shell_judge;
use crate::types::{ApprovalSettings, MatchedConstraint, PermissionMode};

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
    /// `approval::evaluate` with arguments that need not be the call's.
    Probe,
    /// `approval::evaluate` whose caller vouches that these are the arguments
    /// it will run the call with: decided as the hook would.
    ExactProbe,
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
    /// A write to the gate's own configuration entry.
    OwnEntry,
    /// The function's own worker says a person must allow each call.
    Marked,
    /// The same, and no "always" covers the next one. `description`: the
    /// function's own.
    MarkedEachTime { description: Option<String> },
    /// Whether the function is marked could not be read.
    MarkUnread,
    /// Only mode full allows the call, nobody marked its function, and the
    /// deployment asks about those (`ask_unmarked_in_full`).
    Unmarked,
    /// An `always_judge` pattern covers the call and the policy gave no
    /// verdict: none is configured, or it failed or timed out.
    Unjudged { pattern: String },
}

impl HoldCause {
    /// Why the policy wants a person, in its own words: one line, clipped
    /// ([`policy::parse_reply`]). `None` for every other cause.
    pub fn policy_reason(&self) -> Option<&str> {
        match self {
            Self::Policy { reason } => reason.as_deref(),
            _ => None,
        }
    }
}

/// The longest the ladder waits to read a function's mark.
pub(crate) const MARK_LOOKUP_BUDGET_MS: u64 = 500;
/// Until when the mark has to be read, from the start of the hook: what the
/// hook has before it must write a hold, less a little for the hold's own
/// reads. A slow policy leaves the lookup less time, not the call.
const MARK_READ_BY_MS: u64 =
    crate::configuration::HOOK_TIMEOUT_MS - crate::configuration::HOLD_WRITE_RESERVE_MS - 150;
const _: () = assert!(policy::POLICY_TIMEOUT_LIMIT_MS < MARK_READ_BY_MS);

pub async fn decide(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Outcome {
    let started = tokio::time::Instant::now();
    decide_since(started, cfg, settings, call, policy_client, asker).await
}

/// [`decide`] for a hook that has been running since `started`: what it has
/// spent already, a mark's lookup cannot take again.
pub async fn decide_since(
    started: tokio::time::Instant,
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Outcome {
    let only_lists = only_lists(cfg, settings, call, asker);
    let outcome = decide_by_settings(cfg, settings, call, only_lists, policy_client, asker).await;
    // Only an allow changes from here on, so nothing below gets a call denied.
    if outcome != Outcome::Allow {
        return outcome;
    }
    if writes_own_entry(call.function_id, call.arguments) {
        return Outcome::Hold(HoldCause::OwnEntry);
    }
    // Full is for people who don't want to be asked, unless they say otherwise.
    if settings.mode == PermissionMode::Full && !cfg.ask_unmarked_in_full {
        return Outcome::Allow;
    }
    let spent = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let left = MARK_READ_BY_MS.saturating_sub(spent).max(1);
    let timeout_ms = left.min(MARK_LOOKUP_BUDGET_MS);
    match mark(cfg, settings, call, policy_client, timeout_ms).await {
        Outcome::Hold(HoldCause::Unmarked) if only_lists => Outcome::Allow,
        outcome => outcome,
    }
}

/// Whether the deployment judges shell commands and this one is known to
/// only list. Never where the operator's `rules` have a say: a line that
/// matches the call (mode full does not read them, so it would not have shown),
/// or a list that is not valid as a whole, since a line in it may have been
/// meant for this call. A `policy` is not asked about such a command.
fn only_lists(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    asker: Asker,
) -> bool {
    if !cfg.allow_listing_commands || asker == Asker::Probe {
        return false;
    }
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    // The command is judged by this chat's folder, which another machine or
    // project doesn't have.
    if ns.is_some() && ns != implicit {
        return false;
    }
    let unruled = cfg.rules_if_valid().is_some_and(|rules| {
        rules.check_call(ns, implicit, id, call.arguments, settings.mode) == Decision::NeedsApproval
    });
    if !unruled {
        return false;
    }
    match shell_judge::judge(call.function_id, call.arguments) {
        Some(shell_judge::Verdict::NeedsNoHuman) => true,
        Some(shell_judge::Verdict::NeedsHuman(why)) => {
            tracing::debug!(function_id = %call.function_id, why, "the command needs a person");
            false
        }
        None => false,
    }
}

/// Step 10: what a function's own mark makes of a call everything else allows.
async fn mark(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    client: &dyn PolicyClient,
    timeout_ms: u64,
) -> Outcome {
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    if mark_is_ignored(cfg, ns.or(implicit), id) {
        return Outcome::Allow;
    }
    match client.needs_human(id, ns.or(implicit), timeout_ms).await {
        Ok(Mark::None) if only_full_allows(cfg, settings, call) => {
            Outcome::Hold(HoldCause::Unmarked)
        }
        Ok(Mark::None) => Outcome::Allow,
        Ok(Mark::NeedsHuman) if decision::approved_always_hit(settings, ns, implicit, id) => {
            Outcome::Allow
        }
        Ok(Mark::NeedsHuman) => Outcome::Hold(HoldCause::Marked),
        Ok(Mark::EachTime { description }) => {
            Outcome::Hold(HoldCause::MarkedEachTime { description })
        }
        Err(error) => {
            tracing::warn!(function_id = %id, error = %error, "could not read whether the function needs a human; holding the call");
            Outcome::Hold(HoldCause::MarkUnread)
        }
    }
}

/// Step 11: whether the deployment asks about unmarked functions in mode full
/// and nothing but that mode allows this call: no grant for the function and no
/// allow rule. A `rules` list that is not valid as a whole allows nothing.
fn only_full_allows(cfg: &WorkerConfig, settings: &ApprovalSettings, call: &CallView<'_>) -> bool {
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    cfg.ask_unmarked_in_full
        && settings.mode == PermissionMode::Full
        && !decision::approved_always_hit(settings, ns, implicit, id)
        && !cfg.rules_if_valid().is_some_and(|rules| {
            let decision = rules.check_call(ns, implicit, id, call.arguments, settings.mode);
            matches!(decision, Decision::Allow { .. })
        })
}

/// Whether `needs_no_human` lists the function, so that its mark says nothing.
pub(crate) fn mark_is_ignored(cfg: &WorkerConfig, namespace: Option<&str>, id: &str) -> bool {
    cfg.needs_no_human_patterns()
        .is_ok_and(|ignored| ignored.names(namespace, id))
}

/// Steps 1 to 8: what the deployment and the person's settings decide.
async fn decide_by_settings(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    only_lists: bool,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Outcome {
    if decision::is_human_only(call.function_id) {
        return Outcome::Deny(Denial::HumanOnly);
    }
    if let Some(denial) = floor_denial(cfg, call) {
        return Outcome::Deny(denial);
    }
    let spent = match judged(cfg, settings, call, policy_client, asker).await {
        Judged::Stops(outcome) => return outcome,
        Judged::Passes { spent } => spent,
    };
    // From here on a judged call is any other call: where the policy is asked
    // about those, it is asked about this one too, in what is left of its time.
    let policy = cfg.policy_for_the_rest().map(|policy| policy.after(spent));
    let policy = policy.as_ref();
    if let Some(floor) = floor(cfg, settings, call, policy_client, asker, policy).await {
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
    // A `rules` list that is not valid as a whole (it does not compile, or
    // the parser could not read an entry) runs only its readable deny lines:
    // any other call that gets this far holds. The policy is not asked either: it would
    // decide calls the operator's unreadable lines meant to deny.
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
        Decision::NeedsApproval if only_lists => Outcome::Allow,
        Decision::NeedsApproval => match policy {
            None if rules_valid && call.limited && settings.limits_ask => Outcome::Allow,
            None => Outcome::Hold(HoldCause::NoRule),
            Some(_) if !rules_valid => Outcome::Hold(HoldCause::NoRule),
            Some(policy_cfg) => ask_policy(policy_cfg, call, policy_client, asker, false).await,
        },
    }
}

/// Step 8: what the policy function says about a call no inline rule matched.
async fn ask_policy(
    policy_cfg: &crate::config::PolicyConfig,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
    judged: bool,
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
        judged,
    };
    let policy_id = policy_cfg.function_id.clone();
    match policy::consult(policy_client, policy_cfg, &subject).await {
        PolicyVerdict::Allow => match asker {
            Asker::Gate | Asker::ExactProbe => Outcome::Allow,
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
            tracing::warn!(policy = %policy_id, error = %error, "the policy gave no answer; a judged call holds, any other is denied");
            Outcome::Deny(Denial::PolicyUnavailable { policy: policy_id })
        }
    }
}

/// The `configuration` worker's writes. Any of them could replace the gate's
/// own entry and drop `never`, `always_ask`, `always_judge` or `needs_no_human`,
/// so while one lists anything they are denied in every mode, whatever the
/// grants, rules or policy. The human-only check covers only `approval::*`.
pub const CONFIGURATION_WRITES: [&str; 4] = [
    "configuration::set",
    "configuration::ensure",
    "configuration::register",
    "configuration::migrate",
];

/// Whether the call writes the configuration entry this gate runs on. Marks
/// hold on every deployment, also one that lists nothing, so an agent must not
/// lift them there by itself. An entry that isn't named counts as the gate's;
/// one of that name in another namespace does too, as in [`floor_denial`].
pub(crate) fn writes_own_entry(function_id: &str, arguments: &Value) -> bool {
    let named = |key: &str| {
        arguments[key]
            .as_str()
            .is_none_or(|id| id.trim() == crate::configuration::config_id())
    };
    CONFIGURATION_WRITES.contains(&function_id)
        && match function_id {
            // It replaces one entry with the other and archives that.
            "configuration::migrate" => named("from_id") || named("to_id"),
            _ => named("id"),
        }
}

/// Step 2: the floor's denials, which need neither the session's settings
/// nor its pending record: a `never` match, the configuration-write guard,
/// or lists that do not compile. `approval::gate` runs this before it holds
/// a redelivered step again, so a call added to `never` after it was held is
/// denied, not held. `None` with every list empty.
pub fn floor_denial(cfg: &WorkerConfig, call: &CallView<'_>) -> Option<Denial> {
    let never = match (
        cfg.never_patterns(),
        cfg.always_ask_patterns(),
        cfg.always_judge_patterns(),
    ) {
        (Ok(never), Ok(_), Ok(_)) => never,
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => {
            return Some(Denial::FloorInvalid { error });
        }
    };
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    if let Some(pattern) = never.matching(ns, implicit, id) {
        return Some(Denial::Never { pattern });
    }
    // In every namespace: a write to any configuration worker is refused
    // rather than guessing which one holds the gate's entry.
    if cfg.has_floor() && CONFIGURATION_WRITES.contains(&id) {
        return Some(Denial::FloorGuard);
    }
    None
}

/// Whether the deployment denies or holds this call by name, in any mode: what
/// the gate itself may then not call either. Stricter than for an agent's call:
/// every spelling of the namespace counts, and a list that is not valid as a
/// whole blocks. The policy isn't asked.
pub(crate) fn is_blocked(
    cfg: &WorkerConfig,
    namespace: Option<&str>,
    function_id: &str,
    arguments: &Value,
) -> bool {
    use crate::types::PermissionMode::{Auto, Full, Manual};
    let call = CallView {
        session_id: "",
        function_id,
        namespace,
        implicit_namespace: None,
        arguments,
        limited: false,
    };
    let always_ask = cfg.always_ask_patterns();
    let held = always_ask.map_or(true, |list| {
        list.matching(namespace, None, function_id).is_some()
    });
    let denied = cfg.rules_if_valid().is_none_or(|rules| {
        [Manual, Auto, Full].into_iter().any(|mode| {
            let decision = rules.check_call(namespace, None, function_id, arguments, mode);
            matches!(decision, Decision::Deny { .. })
        })
    });
    decision::is_human_only(function_id) || floor_denial(cfg, &call).is_some() || held || denied
}

/// Whether an inline rule lets everybody make this call, in every mode. Such a
/// line is the operator's own, so the policy isn't asked.
pub(crate) fn is_allowed_by_rule(
    cfg: &WorkerConfig,
    namespace: Option<&str>,
    function_id: &str,
    arguments: &Value,
) -> bool {
    use crate::types::PermissionMode::{Auto, Full, Manual};
    cfg.rules_if_valid().is_some_and(|rules| {
        [Manual, Auto, Full].into_iter().all(|mode| {
            let decision = rules.check_call(namespace, None, function_id, arguments, mode);
            matches!(decision, Decision::Allow { .. })
        })
    })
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
    policy: Option<&crate::config::PolicyConfig>,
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
            if let Some(policy_cfg) = policy
                && let Outcome::Deny(denial) =
                    ask_policy(policy_cfg, call, policy_client, asker, false).await
            {
                return Outcome::Deny(denial);
            }
        }
        Decision::Allow { .. } => {}
    }
    Outcome::Hold(HoldCause::ForeignSpawn)
}

/// What the `always_judge` list makes of a call.
enum Judged {
    /// Not listed, or the policy has nothing against it: the ladder goes on.
    /// `spent` is what asking took, nothing when it was not asked.
    Passes {
        spent: Duration,
    },
    Stops(Outcome),
}

/// Whether the ladder may ask the policy about this call: every call, or with
/// `judged_only` those `always_judge` lists.
pub fn may_ask_policy(cfg: &WorkerConfig, call: &CallView<'_>) -> bool {
    cfg.policy_for_the_rest().is_some()
        || (cfg.policy.is_some()
            && cfg.always_judge_patterns().is_ok_and(|listed| {
                listed
                    .matching(call.namespace, call.implicit_namespace, call.function_id)
                    .is_some()
            }))
}

/// A call an `always_judge` pattern covers, which the policy judges in every
/// mode, before anything could let it through. Doubt holds: where the policy
/// would deny an unmatched call for want of an answer, this asks the person.
async fn judged(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
) -> Judged {
    let (ns, implicit, id) = (call.namespace, call.implicit_namespace, call.function_id);
    let always_judge = match cfg.always_judge_patterns() {
        Ok(always_judge) => always_judge,
        Err(error) => return Judged::Stops(Outcome::Deny(Denial::FloorInvalid { error })),
    };
    let Some(pattern) = always_judge.matching(ns, implicit, id) else {
        return Judged::Passes {
            spent: Duration::ZERO,
        };
    };
    // What the operator's own rules refuse is refused, in every mode, without
    // asking anybody. Of a list not valid as a whole, its readable deny lines.
    if let Decision::Deny {
        rule_id,
        matched_constraint,
    } = cfg
        .permissions()
        .check_call(ns, implicit, id, call.arguments, settings.mode)
    {
        return Judged::Stops(Outcome::Deny(Denial::Rule {
            rule_id,
            matched_constraint,
        }));
    }
    let Some(policy_cfg) = &cfg.policy else {
        return Judged::Stops(Outcome::Hold(HoldCause::Unjudged { pattern }));
    };
    let started = tokio::time::Instant::now();
    match ask_policy(policy_cfg, call, policy_client, asker, true).await {
        Outcome::Allow => Judged::Passes {
            spent: started.elapsed(),
        },
        Outcome::Deny(Denial::PolicyUnavailable { .. }) => {
            Judged::Stops(Outcome::Hold(HoldCause::Unjudged { pattern }))
        }
        stopped => Judged::Stops(stopped),
    }
}

/// Steps 2-3, after the floor's denials and `always_judge`: the holds of the
/// deployment's floor, if any. `policy` is the one to ask, if any.
async fn floor(
    cfg: &WorkerConfig,
    settings: &ApprovalSettings,
    call: &CallView<'_>,
    policy_client: &dyn PolicyClient,
    asker: Asker,
    policy: Option<&crate::config::PolicyConfig>,
) -> Option<Outcome> {
    if decision::is_foreign_spawn(call.function_id, call.arguments) {
        return Some(foreign_spawn(cfg, settings, call, policy_client, asker, policy).await);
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
            if let Some(policy_cfg) = policy {
                match ask_policy(policy_cfg, call, policy_client, asker, false).await {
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
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;
    use crate::config::PolicyConfig;
    use crate::policy::{ContractCall, MarkCall, PolicyCall};
    use crate::types::{AlwaysAllowEntry, GrantedBy};

    /// A policy that answers from a script and records what it was asked.
    pub(crate) struct FakePolicy {
        pub reply: Result<Value, String>,
        /// What the engine says about the called function's mark.
        pub marked: Result<Mark, String>,
        /// How often the mark was looked up.
        pub marks_read: AtomicUsize,
        pub asked: Mutex<Vec<(String, Value, u64)>>,
    }

    impl FakePolicy {
        pub(crate) fn replying(reply: Value) -> Self {
            Self {
                reply: Ok(reply),
                marked: Ok(Mark::None),
                marks_read: AtomicUsize::new(0),
                asked: Mutex::new(Vec::new()),
            }
        }

        pub(crate) fn failing(error: &str) -> Self {
            Self {
                reply: Err(error.to_string()),
                marked: Ok(Mark::None),
                marks_read: AtomicUsize::new(0),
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

        fn needs_human(&self, _: &str, _: Option<&str>, _: u64) -> MarkCall {
            self.marks_read.fetch_add(1, Ordering::Relaxed);
            let marked = self.marked.clone();
            Box::pin(async move { marked })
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
                judged_only: false,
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

    /// A policy that allows everything, for a function marked `marked`.
    fn allowing_marked(marked: Result<Mark, String>) -> FakePolicy {
        FakePolicy {
            marked,
            ..FakePolicy::replying(json!({ "decision": "allow" }))
        }
    }

    /// Prevents: mode full asking a person because of a mark.
    #[tokio::test]
    async fn full_runs_a_marked_function_without_reading_the_mark() {
        let s = settings(PermissionMode::Full, &[]);
        for marked in [
            Ok(Mark::NeedsHuman),
            Ok(Mark::EachTime { description: None }),
            Err("timed out".into()),
        ] {
            let p = allowing_marked(marked);
            let outcome = run(&config(vec![], None), &s, "mail::send", &p).await;
            assert_eq!(outcome, Outcome::Allow);
            assert_eq!(p.marks_read.load(Ordering::Relaxed), 0);
        }
    }

    /// In manual and auto a marked function holds, whatever trust entry, rule
    /// or policy allows it.
    #[tokio::test]
    async fn a_marked_function_holds_whatever_allows_it() {
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            let mut s = settings(mode, &["mail::send"]);
            s.always_allow = std::mem::take(&mut s.approved_always);
            for cfg in [
                config(vec![json!("*")], None),
                config(vec![], Some("p::check")),
            ] {
                let p = allowing_marked(Ok(Mark::NeedsHuman));
                assert_eq!(
                    run(&cfg, &s, "mail::send", &p).await,
                    Outcome::Hold(HoldCause::Marked),
                    "{mode:?}"
                );
                let p = allowing_marked(Err("timed out".into()));
                assert_eq!(
                    run(&cfg, &s, "mail::send", &p).await,
                    Outcome::Hold(HoldCause::MarkUnread),
                    "{mode:?}"
                );
                let p = allowing_marked(Ok(Mark::None));
                assert_eq!(run(&cfg, &s, "mail::send", &p).await, Outcome::Allow);
            }
        }
    }

    fn asking_unmarked(cfg: WorkerConfig) -> WorkerConfig {
        WorkerConfig {
            ask_unmarked_in_full: true,
            ..cfg
        }
    }

    /// With `ask_unmarked_in_full`, mode full alone no longer runs a function
    /// nobody marked. Without it, it does.
    #[tokio::test]
    async fn full_asks_about_an_unmarked_function_when_the_deployment_wants_it() {
        let p = allowing_marked(Ok(Mark::None));
        let full = settings(PermissionMode::Full, &[]);
        let off = config(vec![], None);
        assert_eq!(run(&off, &full, "mail::send", &p).await, Outcome::Allow);
        // Rules about other functions, a deny (mode full reads none) and a
        // list that cannot be read as a whole are no yes to this one.
        for rules in [
            vec![],
            vec![json!("bank::*")],
            vec![json!("!mail::*")],
            vec![json!("mail::*"), json!({ "function": "x", "action": "?" })],
        ] {
            assert_eq!(
                run(
                    &asking_unmarked(config(rules.clone(), Some("p::check"))),
                    &full,
                    "mail::send",
                    &p
                )
                .await,
                Outcome::Hold(HoldCause::Unmarked),
                "{rules:?}"
            );
        }
        assert!(p.asked().is_empty(), "mode full asks no policy");
    }

    /// What a person said about the function counts: a grant in this chat, an
    /// allow rule, or `needs_no_human`.
    #[tokio::test]
    async fn the_persons_word_answers_for_an_unmarked_function() {
        let p = allowing_marked(Ok(Mark::None));
        let full = settings(PermissionMode::Full, &[]);
        let granted = settings(PermissionMode::Full, &["mail::send"]);
        let closed = || asking_unmarked(config(vec![], None));
        assert_eq!(
            run(&closed(), &granted, "mail::send", &p).await,
            Outcome::Allow
        );
        let ruled = asking_unmarked(config(vec![json!("mail::*")], None));
        assert_eq!(run(&ruled, &full, "mail::send", &p).await, Outcome::Allow);
        let listed = WorkerConfig {
            needs_no_human: vec!["mail::send".into()],
            ..closed()
        };
        assert_eq!(run(&listed, &full, "mail::send", &p).await, Outcome::Allow);
        assert_eq!(
            run(&listed, &full, "mail::wipe", &p).await,
            Outcome::Hold(HoldCause::Unmarked)
        );
        // A rule for another mode, or for other arguments, says nothing here.
        for rule in [
            json!({ "function": "mail::*", "action": "allow", "modes": ["auto"] }),
            json!({ "function": "mail::*", "action": "allow", "args": { "account": { "equals": "home" } } }),
        ] {
            assert_eq!(
                run(
                    &asking_unmarked(config(vec![rule], None)),
                    &full,
                    "mail::send",
                    &p
                )
                .await,
                Outcome::Hold(HoldCause::Unmarked)
            );
        }
    }

    /// The setting only adds questions: whatever it is, the other modes decide
    /// as before, and so do the lists in mode full, which then heeds marks too.
    #[tokio::test]
    async fn asking_about_unmarked_functions_only_turns_an_allow_into_a_question() {
        for mode in MODES {
            for marked in [Mark::None, Mark::NeedsHuman] {
                let p = allowing_marked(Ok(marked.clone()));
                let s = settings(mode, &[]);
                for cfg in [
                    config(vec![], None),
                    config(vec![], Some("p::check")),
                    config(vec![json!("!mail::*")], None),
                    floored(&["mail::*"], &[]),
                    floored(&[], &["mail::*"]),
                ] {
                    let before = run(&cfg, &s, "mail::send", &p).await;
                    let after = run(&asking_unmarked(cfg), &s, "mail::send", &p).await;
                    let expected = match (&before, mode) {
                        (Outcome::Allow, PermissionMode::Full) if marked == Mark::None => {
                            Outcome::Hold(HoldCause::Unmarked)
                        }
                        (Outcome::Allow, PermissionMode::Full) => Outcome::Hold(HoldCause::Marked),
                        _ => before.clone(),
                    };
                    assert_eq!(after, expected, "{mode:?} {marked:?}");
                }
            }
        }
    }

    const SHELL: &str = "shell::exec";

    async fn run_command(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        line: &str,
        p: &FakePolicy,
        asker: Asker,
    ) -> Outcome {
        run_command_in(cfg, s, line, p, asker, false).await
    }

    /// `limited`: the session has limits of its own.
    async fn run_command_in(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        line: &str,
        p: &FakePolicy,
        asker: Asker,
        limited: bool,
    ) -> Outcome {
        let arguments = json!({ "command": line, "fs_scope": { "root": "/work" } });
        let call = CallView {
            session_id: "s_1",
            function_id: SHELL,
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments: &arguments,
            limited,
        };
        decide(cfg, s, &call, p, asker).await
    }

    fn letting_lists_run(cfg: WorkerConfig) -> WorkerConfig {
        WorkerConfig {
            allow_listing_commands: true,
            ..cfg
        }
    }

    /// With `allow_listing_commands`, a command that only lists runs where nobody has
    /// said anything about it. Any other one asks as before.
    #[tokio::test]
    async fn a_command_that_only_lists_runs_where_nobody_said_anything() {
        let p = allowing_marked(Ok(Mark::None));
        let unruled = || asking_unmarked(config(vec![json!("mail::*")], None));
        for mode in MODES {
            let s = settings(mode, &[]);
            let asked = if mode == PermissionMode::Full {
                HoldCause::Unmarked
            } else {
                HoldCause::NoRule
            };
            let asked = Outcome::Hold(asked);
            let cfg = letting_lists_run(unruled());
            assert_eq!(
                run_command(&cfg, &s, "ls -la", &p, Asker::Gate).await,
                Outcome::Allow,
                "{mode:?}"
            );
            for line in ["rm a", "ls /etc", "npm test", "cat a"] {
                assert_eq!(
                    run_command(&cfg, &s, line, &p, Asker::Gate).await,
                    asked,
                    "{mode:?} {line}"
                );
            }
            // Off, and for a probe, whose arguments need not be the call's.
            assert_eq!(
                run_command(&unruled(), &s, "ls -la", &p, Asker::Gate).await,
                asked
            );
            assert_eq!(
                run_command(&cfg, &s, "ls -la", &p, Asker::Probe).await,
                asked
            );
        }
    }

    /// Prevents: a command that only lists running past the policy where the
    /// deployment wants that asked about every call of the shell.
    #[tokio::test]
    async fn the_policy_is_asked_about_a_listing_where_always_judge_has_the_shell() {
        let mut cfg = letting_lists_run(judging_only(vec![]));
        cfg.always_judge = vec![SHELL.into()];
        for mode in MODES {
            let s = settings(mode, &[]);
            let (no, ask, yes) = (denying(), asking(), allowing());
            assert!(matches!(
                run_command(&cfg, &s, "ls -la", &no, Asker::Gate).await,
                Outcome::Deny(Denial::Policy { .. })
            ));
            assert!(matches!(
                run_command(&cfg, &s, "ls -la", &ask, Asker::Gate).await,
                Outcome::Hold(HoldCause::Policy { .. })
            ));
            assert_eq!(
                run_command(&cfg, &s, "ls -la", &yes, Asker::Gate).await,
                Outcome::Allow,
                "{mode:?}"
            );
            for policy in [no, ask, yes] {
                assert_eq!(policy.asked().len(), 1, "{mode:?}");
            }
        }
    }

    /// The chat's folder says nothing about a command that runs somewhere else.
    #[tokio::test]
    async fn a_command_for_another_namespace_asks_though_it_only_lists() {
        let p = allowing_marked(Ok(Mark::None));
        let cfg = letting_lists_run(asking_unmarked(config(vec![json!("mail::*")], None)));
        let arguments = json!({ "command": "ls -la", "fs_scope": { "root": "/work" } });
        for mode in MODES {
            let s = settings(mode, &[]);
            for (namespace, implicit_namespace, runs) in [
                (None, None, true),
                (None, Some("laptop"), true),
                (Some("laptop"), Some("laptop"), true),
                (Some("server"), Some("laptop"), false),
                (Some("server"), None, false),
            ] {
                let call = CallView {
                    session_id: "s_1",
                    function_id: SHELL,
                    namespace,
                    implicit_namespace,
                    arguments: &arguments,
                    limited: false,
                };
                let outcome = decide(&cfg, &s, &call, &p, Asker::Gate).await;
                assert_eq!(
                    outcome == Outcome::Allow,
                    runs,
                    "{mode:?} {namespace:?} {implicit_namespace:?}: {outcome:?}"
                );
            }
        }
    }

    /// A session's own limits judge a call after the gate, so they change
    /// nothing in what the two settings ask, unless the person left the asking
    /// to them; and mode full asks about an unmarked function there too.
    #[tokio::test]
    async fn a_sessions_own_limits_leave_the_two_settings_as_they_are() {
        let p = allowing_marked(Ok(Mark::None));
        let cfg = letting_lists_run(asking_unmarked(config(vec![], None)));
        for mode in MODES {
            for line in ["ls -la", "rm a"] {
                let s = settings(mode, &[]);
                let without = run_command(&cfg, &s, line, &p, Asker::Gate).await;
                let with = run_command_in(&cfg, &s, line, &p, Asker::Gate, true).await;
                assert_eq!(with, without, "{mode:?} {line}");
            }
            let s = limits_asking(mode);
            let expected = if mode == PermissionMode::Full {
                Outcome::Hold(HoldCause::Unmarked)
            } else {
                Outcome::Allow
            };
            assert_eq!(
                run_command_in(&cfg, &s, "rm a", &p, Asker::Gate, true).await,
                expected,
                "{mode:?}"
            );
        }
    }

    /// Whatever a person or the function's worker said stands, also about a
    /// command that only lists.
    #[tokio::test]
    async fn the_command_judge_overrules_nobody() {
        let s = settings(PermissionMode::Manual, &[]);
        let plain = || allowing_marked(Ok(Mark::None));
        let holds = |cause| Outcome::Hold(cause);
        let listed = |never: &[&str], always_ask: &[&str]| WorkerConfig {
            rules: vec![],
            policy: None,
            ..floored(never, always_ask)
        };
        for (cfg, p, expected) in [
            (listed(&[SHELL], &[]), plain(), never_hit(SHELL)),
            (listed(&[], &[SHELL]), plain(), ask_hit(SHELL)),
            (
                config(vec![], None),
                allowing_marked(Ok(Mark::NeedsHuman)),
                holds(HoldCause::Marked),
            ),
            (
                config(vec![], None),
                allowing_marked(Err("timed out".into())),
                holds(HoldCause::MarkUnread),
            ),
            (
                config(vec![json!({ "function": "x", "action": "?" })], None),
                plain(),
                holds(HoldCause::NoRule),
            ),
        ] {
            assert_eq!(
                run_command(&letting_lists_run(cfg), &s, "ls", &p, Asker::Gate).await,
                expected
            );
        }
        let denying = || config(vec![json!("!shell::*")], Some("p::check"));
        let cfg = letting_lists_run(denying());
        assert!(matches!(
            run_command(&cfg, &s, "ls", &plain(), Asker::Gate).await,
            Outcome::Deny(_)
        ));
        // Mode full reads no rules, but there they speak about the command all
        // the same.
        let full = settings(PermissionMode::Full, &[]);
        let cfg = letting_lists_run(asking_unmarked(denying()));
        assert_eq!(
            run_command(&cfg, &full, "ls", &plain(), Asker::Gate).await,
            holds(HoldCause::Unmarked)
        );
    }

    /// The policy hears of every command but one that only lists, whatever it
    /// would have said about that.
    #[tokio::test]
    async fn a_command_that_only_lists_runs_before_the_policy_is_asked() {
        let policy = || config(vec![json!("mail::*")], Some("p::check"));
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            let s = settings(mode, &[]);
            for reply in [
                Ok(json!({ "decision": "deny" })),
                Ok(json!({ "decision": "needs_approval" })),
                Err("timed out".to_string()),
            ] {
                let answering = || FakePolicy {
                    reply: reply.clone(),
                    ..allowing_marked(Ok(Mark::None))
                };
                let p = answering();
                let cfg = letting_lists_run(policy());
                assert_eq!(
                    run_command(&cfg, &s, "ls -la", &p, Asker::Gate).await,
                    Outcome::Allow,
                    "{mode:?}"
                );
                assert!(p.asked().is_empty(), "{mode:?}");
                // Any other command, a probe, and without the setting: as before.
                for (cfg, line, asker) in [
                    (&cfg, "rm a", Asker::Gate),
                    (&cfg, "cat a", Asker::Gate),
                    (&cfg, "ls -la", Asker::Probe),
                    (&policy(), "ls -la", Asker::Gate),
                ] {
                    let p = answering();
                    let outcome = run_command(cfg, &s, line, &p, asker).await;
                    assert_ne!(outcome, Outcome::Allow, "{mode:?} {line}");
                    assert_eq!(p.asked().len(), 1, "{mode:?} {line}");
                }
            }
        }
        // The worker's mark is read all the same.
        let marked = allowing_marked(Ok(Mark::NeedsHuman));
        let s = settings(PermissionMode::Manual, &[]);
        assert_eq!(
            run_command(&letting_lists_run(policy()), &s, "ls", &marked, Asker::Gate).await,
            Outcome::Hold(HoldCause::Marked)
        );
    }

    /// The person's word wins over the worker's mark: their earlier "always"
    /// in this chat, or the deployment's `needs_no_human`.
    #[tokio::test]
    async fn the_person_overrules_a_mark() {
        let p = allowing_marked(Ok(Mark::NeedsHuman));
        let open = config(vec![json!("*")], None);
        let granted = settings(PermissionMode::Manual, &["mail::send"]);
        assert_eq!(run(&open, &granted, "mail::send", &p).await, Outcome::Allow);
        let s = settings(PermissionMode::Manual, &[]);
        let overruled = WorkerConfig {
            needs_no_human: vec!["mail::*".into()],
            ..open
        };
        assert_eq!(run(&overruled, &s, "mail::send", &p).await, Outcome::Allow);
        assert_eq!(
            run(&overruled, &s, "bank::pay", &p).await,
            Outcome::Hold(HoldCause::Marked)
        );
    }

    /// An earlier "always" does not cover a function whose worker wants a person
    /// each time, nor one whose mark cannot be read just then.
    #[tokio::test]
    async fn an_earlier_always_does_not_cover_an_each_time_mark() {
        let granted = |mode| settings(mode, &["mail::send"]);
        let open = config(vec![json!("*")], None);
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            for (marked, cause) in [
                (
                    Ok(Mark::EachTime { description: None }),
                    HoldCause::MarkedEachTime { description: None },
                ),
                (Err("timed out".into()), HoldCause::MarkUnread),
            ] {
                let p = allowing_marked(marked);
                assert_eq!(
                    run(&open, &granted(mode), "mail::send", &p).await,
                    Outcome::Hold(cause),
                    "{mode:?}"
                );
            }
        }
        let p = allowing_marked(Ok(Mark::EachTime { description: None }));
        let overruled = WorkerConfig {
            needs_no_human: vec!["mail::send".into()],
            ..open
        };
        let s = settings(PermissionMode::Manual, &[]);
        assert_eq!(run(&overruled, &s, "mail::send", &p).await, Outcome::Allow);
    }

    /// The list that lifts a question matches only what it names, unlike those
    /// that stop calls: no other worker's function in a namespace of that name,
    /// and no call that names no machine by a machine's pattern.
    #[tokio::test]
    async fn needs_no_human_covers_only_what_it_names() {
        let p = allowing_marked(Ok(Mark::NeedsHuman));
        let s = settings(PermissionMode::Manual, &[]);
        let ignoring = |pattern: &str| WorkerConfig {
            needs_no_human: vec![pattern.into()],
            ..config(vec![json!("*")], None)
        };
        let marked = Outcome::Hold(HoldCause::Marked);
        for (pattern, namespace, id, expected) in [
            ("mail::*", Some("mail"), "bank::pay", &marked),
            ("laptop/mail::send", None, "mail::send", &marked),
            ("laptop/mail::send", Some("hub"), "mail::send", &marked),
            (
                "laptop/mail::send",
                Some("laptop"),
                "mail::send",
                &Outcome::Allow,
            ),
            ("mail::send", Some("hub"), "mail::send", &Outcome::Allow),
        ] {
            let outcome = run_in(&ignoring(pattern), &s, namespace, id, &p).await;
            assert_eq!(&outcome, expected, "{pattern} {namespace:?} {id}");
        }
    }

    /// With no floor either, an agent does not lift a mark itself: a write to
    /// the gate's own entry waits for a person, whatever allows it. Writes to
    /// other entries, and reads, go on as before.
    #[tokio::test]
    async fn a_write_to_the_gates_own_entry_waits_for_a_person() {
        let p = allowing_marked(Ok(Mark::None));
        let lift = json!({ "needs_no_human": ["*"] });
        let own = Outcome::Hold(HoldCause::OwnEntry);
        for mode in MODES {
            let mut s = settings(mode, &CONFIGURATION_WRITES);
            s.always_allow.clone_from(&s.approved_always);
            for cfg in [
                config(vec![json!("*")], None),
                config(vec![], Some("p::check")),
            ] {
                for (function_id, arguments, expected) in [
                    (
                        "configuration::set",
                        json!({ "id": "approval-gate", "value": lift }),
                        &own,
                    ),
                    ("configuration::set", json!({ "value": lift }), &own),
                    (
                        "configuration::ensure",
                        json!({ "id": "approval-gate" }),
                        &own,
                    ),
                    (
                        "configuration::register",
                        json!({ "id": "approval-gate" }),
                        &own,
                    ),
                    (
                        "configuration::migrate",
                        json!({ "from_id": "scratch", "to_id": "approval-gate" }),
                        &own,
                    ),
                    (
                        "configuration::migrate",
                        json!({ "from_id": "approval-gate", "to_id": "scratch" }),
                        &own,
                    ),
                    (
                        "configuration::set",
                        json!({ "id": "mail", "value": lift }),
                        &Outcome::Allow,
                    ),
                    (
                        "configuration::migrate",
                        json!({ "from_id": "scratch", "to_id": "mail" }),
                        &Outcome::Allow,
                    ),
                    (
                        "configuration::get",
                        json!({ "id": "approval-gate" }),
                        &Outcome::Allow,
                    ),
                ] {
                    let call = CallView {
                        session_id: "s_1",
                        function_id,
                        namespace: Some("laptop"),
                        implicit_namespace: Some("laptop"),
                        arguments: &arguments,
                        limited: false,
                    };
                    let outcome = decide(&cfg, &s, &call, &p, Asker::Gate).await;
                    assert_eq!(&outcome, expected, "{mode:?} {function_id} {arguments}");
                }
            }
        }
    }

    /// `needs_no_human` is no permission to run.
    #[tokio::test]
    async fn needs_no_human_allows_nothing_by_itself() {
        let p = allowing_marked(Ok(Mark::None));
        let s = settings(PermissionMode::Manual, &[]);
        let ignoring = |cfg: WorkerConfig| WorkerConfig {
            needs_no_human: vec!["*".into()],
            ..cfg
        };
        assert_eq!(
            run(&ignoring(config(vec![], None)), &s, "mail::send", &p).await,
            Outcome::Hold(HoldCause::NoRule)
        );
        assert_eq!(
            run(&ignoring(floored(&["mail::*"], &[])), &s, "mail::send", &p).await,
            never_hit("mail::*")
        );
        assert_eq!(
            run(&ignoring(floored(&[], &["mail::*"])), &s, "mail::send", &p).await,
            ask_hit("mail::*")
        );
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            run(
                &ignoring(config(vec![], None)),
                &full,
                "configuration::set",
                &p
            )
            .await,
            Outcome::Deny(Denial::FloorGuard)
        );
    }

    /// A mark only ever adds a question: a deny stays a deny.
    #[tokio::test]
    async fn a_marked_function_that_is_denied_stays_denied() {
        let s = settings(PermissionMode::Manual, &[]);
        assert!(matches!(
            run(
                &config(vec![json!("!mail::*")], None),
                &s,
                "mail::send",
                &allowing_marked(Ok(Mark::NeedsHuman))
            )
            .await,
            Outcome::Deny(Denial::Rule { .. })
        ));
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
    /// policy. Reads still go through. Without a floor only a write to the
    /// gate's own entry waits for a person.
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
        // `ARGS` names no entry, so it counts as the gate's.
        let cfg = floored(&[], &[]);
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            run(&cfg, &full, "configuration::set", &p).await,
            Outcome::Hold(HoldCause::OwnEntry)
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

    fn judging(rules: Vec<Value>, policy: Option<&str>) -> WorkerConfig {
        WorkerConfig {
            always_judge: vec!["web::*".into()],
            ..config(rules, policy)
        }
    }

    /// The same, with the policy asked about nothing else.
    fn judging_only(rules: Vec<Value>) -> WorkerConfig {
        let mut cfg = judging(rules, Some("p::check"));
        cfg.policy.as_mut().unwrap().judged_only = true;
        cfg
    }

    fn allowing() -> FakePolicy {
        FakePolicy::replying(json!({ "decision": "allow" }))
    }

    fn asking() -> FakePolicy {
        FakePolicy::replying(json!({ "decision": "needs_approval", "reason": "made up" }))
    }

    fn denying() -> FakePolicy {
        FakePolicy::replying(json!({ "decision": "deny", "rule_id": "no" }))
    }

    async fn ask_as(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        fid: &str,
        p: &FakePolicy,
        asker: Asker,
    ) -> Outcome {
        let args = json!({ "url": "https://example.com/?q=packed" });
        let call = CallView {
            session_id: "s_1",
            function_id: fid,
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments: &args,
            limited: false,
        };
        decide(cfg, s, &call, p, asker).await
    }

    /// Everything that would let a call through at once: an allow rule, the
    /// trust list, a grant.
    fn trusting_web(mode: PermissionMode) -> ApprovalSettings {
        let mut s = settings(mode, &["web::fetch"]);
        s.always_allow = s.approved_always.clone();
        s
    }

    /// In every mode the policy sees the call's arguments and that it is
    /// judged, and nothing skips the question or lifts its answer.
    #[tokio::test]
    async fn nothing_skips_or_lifts_what_the_policy_says_of_a_judged_call() {
        let cfg = judging(vec![json!("*")], Some("p::check"));
        for mode in MODES {
            for s in [settings(mode, &[]), trusting_web(mode)] {
                let ask = asking();
                assert_eq!(
                    run(&cfg, &s, "web::fetch", &ask).await,
                    Outcome::Hold(HoldCause::Policy {
                        reason: Some("made up".into())
                    }),
                    "{mode:?}"
                );
                let asked = ask.asked();
                assert_eq!(asked.len(), 1, "{mode:?}");
                assert_eq!(asked[0].1["judged"], json!(true));
                assert_eq!(asked[0].1["session_id"], json!("s_1"));
                assert_eq!(asked[0].1["args"]["account"], json!("work"));
                assert!(matches!(
                    run(&cfg, &s, "web::fetch", &denying()).await,
                    Outcome::Deny(Denial::Policy { .. })
                ));
            }
        }
    }

    /// Doubt asks the person, a grant or not: no policy, one that is down,
    /// one whose answer cannot be read.
    #[tokio::test]
    async fn a_judged_call_without_a_verdict_holds() {
        let unjudged = Outcome::Hold(HoldCause::Unjudged {
            pattern: "web::*".into(),
        });
        let down = FakePolicy::failing("timed out");
        let garbled = FakePolicy::replying(json!({ "verdict": "allow" }));
        for mode in MODES {
            for s in [settings(mode, &[]), trusting_web(mode)] {
                let none = judging(vec![json!("*")], None);
                assert_eq!(run(&none, &s, "web::fetch", &down).await, unjudged);
                let cfg = judging(vec![json!("*")], Some("p::check"));
                assert_eq!(run(&cfg, &s, "web::fetch", &down).await, unjudged);
                assert!(matches!(
                    run(&cfg, &s, "web::fetch", &garbled).await,
                    Outcome::Hold(HoldCause::PolicyUnparseable { .. })
                ));
            }
        }
    }

    /// The policy's allow makes a call what it would be off the list: the
    /// list never opens anything.
    #[tokio::test]
    async fn a_judged_call_the_policy_allows_goes_on_as_if_unlisted() {
        for rules in [
            vec![],
            vec![json!("web::fetch")],
            vec![json!("!web::fetch")],
        ] {
            for mode in MODES {
                for s in [settings(mode, &[]), trusting_web(mode)] {
                    let listed = judging_only(rules.clone());
                    let unlisted = config(rules.clone(), None);
                    let p = allowing();
                    let off = run(&unlisted, &s, "web::fetch", &p).await;
                    let on = run(&listed, &s, "web::fetch", &p).await;
                    // An inline deny counts on the list in every mode.
                    if rules == [json!("!web::fetch")] {
                        assert!(matches!(on, Outcome::Deny(Denial::Rule { .. })));
                    } else {
                        assert_eq!(on, off, "{rules:?} {mode:?}");
                    }
                }
            }
        }
    }

    /// A policy that is more lenient when it judges: `allow` with the flag,
    /// its other answer without.
    struct TwoAnswers(Value);
    impl PolicyClient for TwoAnswers {
        fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
            Box::pin(async { Ok(None) })
        }

        fn ask(&self, _: &str, payload: Value, _: u64) -> PolicyCall {
            let reply = if payload.get("judged") == Some(&json!(true)) {
                json!({ "decision": "allow" })
            } else {
                self.0.clone()
            };
            Box::pin(async move { Ok(reply) })
        }
    }

    /// A policy that allows whatever it is asked, 1.5 s later, and notes the
    /// time each question was given.
    struct SlowlyAllowing(Mutex<Vec<u64>>);
    impl PolicyClient for SlowlyAllowing {
        fn request_format(&self, _: &str, _: Option<&str>, _: u64) -> ContractCall {
            Box::pin(async { Ok(None) })
        }

        fn ask(&self, _: &str, _: Value, timeout_ms: u64) -> PolicyCall {
            self.0.lock().unwrap().push(timeout_ms);
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                Ok(json!({ "decision": "allow" }))
            })
        }
    }

    /// Both questions about one call share one budget: the second gets what
    /// the first left, and no answer to it denies, as for an unlisted call.
    #[tokio::test(start_paused = true)]
    async fn the_second_question_gets_what_the_first_left() {
        let mut cfg = judging(vec![], Some("p::check"));
        cfg.policy.as_mut().unwrap().timeout_ms = 2000;
        let policy = SlowlyAllowing(Mutex::new(Vec::new()));
        let args = json!({});
        let call = CallView {
            session_id: "s_1",
            function_id: "web::fetch",
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments: &args,
            limited: false,
        };
        let manual = settings(PermissionMode::Manual, &[]);
        let started = tokio::time::Instant::now();
        let outcome = decide(&cfg, &manual, &call, &policy, Asker::Gate).await;
        assert!(
            matches!(outcome, Outcome::Deny(Denial::PolicyUnavailable { .. })),
            "{outcome:?}"
        );
        assert!(started.elapsed() <= Duration::from_millis(2050));
        let given = policy.0.lock().unwrap().clone();
        assert_eq!(given.len(), 2);
        assert!(given[1] <= 500, "{given:?}");
    }

    /// The same where the policy is asked about every call: what it allows
    /// when it judges opens nothing it would hold or deny otherwise, on the
    /// unmatched path and over an `always_ask` grant.
    #[tokio::test]
    async fn a_judged_allow_is_no_answer_for_the_rest_of_the_ladder() {
        let args = json!({});
        let call = CallView {
            session_id: "s_1",
            function_id: "web::fetch",
            namespace: Some("laptop"),
            implicit_namespace: Some("laptop"),
            arguments: &args,
            limited: false,
        };
        for reply in [
            json!({ "decision": "allow" }),
            json!({ "decision": "needs_approval" }),
            json!({ "decision": "deny" }),
        ] {
            let p = TwoAnswers(reply.clone());
            for always_ask in [vec![], vec!["web::fetch".to_string()]] {
                for mode in MODES {
                    for s in [settings(mode, &[]), trusting_web(mode)] {
                        let unlisted = WorkerConfig {
                            always_ask: always_ask.clone(),
                            ..config(vec![], Some("p::check"))
                        };
                        let listed = WorkerConfig {
                            always_judge: vec!["web::*".into()],
                            ..unlisted.clone()
                        };
                        assert_eq!(
                            decide(&listed, &s, &call, &p, Asker::Gate).await,
                            decide(&unlisted, &s, &call, &p, Asker::Gate).await,
                            "{reply} {always_ask:?} {mode:?}"
                        );
                    }
                }
            }
        }
    }

    /// `judged_only`: a policy there for the list alone changes nothing for
    /// any other call, unmatched, `always_ask` or a spawn elsewhere.
    #[tokio::test]
    async fn a_policy_for_judged_calls_only_is_asked_about_no_other() {
        let mut with = judging_only(vec![json!("state::get")]);
        with.always_ask = vec!["shell::*".into()];
        let without = WorkerConfig {
            always_ask: with.always_ask.clone(),
            ..config(vec![json!("state::get")], None)
        };
        let down = FakePolicy::failing("down");
        for mode in MODES {
            for s in [settings(mode, &[]), settings(mode, &["shell::exec"])] {
                for id in ["state::get", "mail::send", "shell::exec"] {
                    assert_eq!(
                        run(&with, &s, id, &down).await,
                        run(&without, &s, id, &down).await,
                        "{mode:?} {id}"
                    );
                }
                assert_eq!(
                    spawn_with(&with, &s, foreign(), &down, Asker::Gate).await,
                    Outcome::Hold(HoldCause::ForeignSpawn)
                );
            }
        }
        assert!(down.asked().is_empty());
    }

    /// On two lists the stricter answer counts: `never`, then the policy's
    /// deny over an `always_ask` grant, then the `always_ask` hold over the
    /// policy's allow. The policy is asked once.
    #[tokio::test]
    async fn a_judged_call_on_another_list_takes_the_stricter_answer() {
        let mut cfg = judging(vec![json!("*")], Some("p::check"));
        cfg.always_ask = vec!["web::fetch".into()];
        let full = settings(PermissionMode::Full, &[]);
        let granted = trusting_web(PermissionMode::Full);
        assert!(matches!(
            run(&cfg, &granted, "web::fetch", &denying()).await,
            Outcome::Deny(Denial::Policy { .. })
        ));
        assert!(matches!(
            run(&cfg, &granted, "web::fetch", &asking()).await,
            Outcome::Hold(HoldCause::Policy { .. })
        ));
        let p = allowing();
        assert_eq!(
            run(&cfg, &full, "web::fetch", &p).await,
            ask_hit("web::fetch")
        );
        assert_eq!(p.asked().len(), 1);
        assert_eq!(
            run(&cfg, &granted, "web::fetch", &allowing()).await,
            Outcome::Allow
        );
        cfg.never = vec!["web::fetch".into()];
        assert_eq!(
            run(&cfg, &granted, "web::fetch", &allowing()).await,
            never_hit("web::fetch")
        );
        // A sub-agent in another harness waits for the person even so.
        let mut spawns = judging(vec![json!("*")], Some("p::check"));
        spawns.always_judge = vec![decision::SPAWN_ID.into()];
        assert_eq!(
            spawn_with(&spawns, &full, foreign(), &allowing(), Asker::Gate).await,
            Outcome::Hold(HoldCause::ForeignSpawn)
        );
        assert!(matches!(
            spawn_with(&spawns, &full, foreign(), &denying(), Asker::Gate).await,
            Outcome::Deny(Denial::Policy { .. })
        ));
    }

    /// A pattern that names a namespace also covers a call that names none.
    #[tokio::test]
    async fn a_judged_pattern_with_a_namespace_covers_a_call_without_one() {
        let mut cfg = judging(vec![json!("*")], Some("p::check"));
        cfg.always_judge = vec!["laptop/web::fetch".into()];
        let full = settings(PermissionMode::Full, &[]);
        for (namespace, holds) in [(None, true), (Some("laptop"), true), (Some("other"), false)] {
            let out = run_in(&cfg, &full, namespace, "web::fetch", &asking()).await;
            assert_eq!(
                matches!(out, Outcome::Hold(_)),
                holds,
                "{namespace:?}: {out:?}"
            );
        }
    }

    /// A probe promises an allow only for the arguments that will run.
    #[tokio::test]
    async fn only_an_exact_probe_takes_the_policys_allow() {
        let cfg = judging(vec![], Some("p::check"));
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            ask_as(&cfg, &full, "web::fetch", &allowing(), Asker::Probe).await,
            Outcome::Hold(HoldCause::PolicyAllowedProbe)
        );
        assert_eq!(
            ask_as(&cfg, &full, "web::fetch", &allowing(), Asker::ExactProbe).await,
            Outcome::Allow
        );
        assert!(matches!(
            ask_as(&cfg, &full, "web::fetch", &asking(), Asker::ExactProbe).await,
            Outcome::Hold(HoldCause::Policy { .. })
        ));
        // The same for a call the policy decides because no rule matched.
        let plain = config(vec![], Some("p::check"));
        assert_eq!(
            ask_as(
                &plain,
                &manual(),
                "web::fetch",
                &allowing(),
                Asker::ExactProbe
            )
            .await,
            Outcome::Allow
        );
    }

    /// A person's allow of this very call stands: the policy is not asked
    /// again, and the hold path lets it through.
    #[tokio::test]
    async fn a_judged_call_a_person_allowed_is_not_judged_again() {
        let deny = denying();
        let cfg = judging(vec![], Some("p::check"));
        let full = settings(PermissionMode::Full, &[]);
        assert_eq!(
            ask_as(&cfg, &full, "web::fetch", &deny, Asker::Approved).await,
            Outcome::Hold(HoldCause::PersonAllowed)
        );
        assert!(deny.asked().is_empty());
    }

    /// The list protects itself: an agent could otherwise empty it.
    #[tokio::test]
    async fn always_judge_alone_keeps_agents_off_configuration_writes() {
        let cfg = judging(vec![json!("*")], Some("p::check"));
        for id in CONFIGURATION_WRITES {
            assert_eq!(
                run(&cfg, &settings(PermissionMode::Full, &[]), id, &allowing()).await,
                Outcome::Deny(Denial::FloorGuard),
                "{id}"
            );
        }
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
        in_limits_as(cfg, s, function_id, args, p, Asker::Gate).await
    }

    async fn in_limits_as(
        cfg: &WorkerConfig,
        s: &ApprovalSettings,
        function_id: &str,
        args: &Value,
        p: &FakePolicy,
        asker: Asker,
    ) -> Outcome {
        let call = CallView {
            session_id: "s_1",
            function_id,
            namespace: Some("laptop"),
            implicit_namespace: Some("default"),
            arguments: args,
            limited: true,
        };
        decide(cfg, s, &call, p, asker).await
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

    /// Prevents: a function's mark lifted by what the person said of the limits.
    #[tokio::test]
    async fn a_marked_function_waits_where_only_the_limits_ask() {
        let (cfg, args) = (config(vec![], None), json!({}));
        for (mark, cause) in [
            (Mark::NeedsHuman, HoldCause::Marked),
            (
                Mark::EachTime { description: None },
                HoldCause::MarkedEachTime { description: None },
            ),
        ] {
            let p = allowing_marked(Ok(mark));
            for mode in [PermissionMode::Manual, PermissionMode::Auto] {
                let outcome = in_limits(&cfg, &limits_asking(mode), "mail::send", &args, &p).await;
                assert_eq!(outcome, Outcome::Hold(cause.clone()), "{mode:?}");
            }
        }
    }

    /// What the policy says of a function `always_judge` lists stands over the
    /// limits too. One it lists nothing of goes by them, also with a policy
    /// that is asked about nothing else.
    #[tokio::test]
    async fn the_judged_question_comes_before_the_limits() {
        let cfg = judging_only(vec![]);
        let args = json!({ "url": "https://example.com" });
        for mode in [PermissionMode::Manual, PermissionMode::Auto] {
            let s = limits_asking(mode);
            for (p, asked) in [(asking(), true), (denying(), true), (allowing(), false)] {
                let outcome = in_limits(&cfg, &s, "web::fetch", &args, &p).await;
                assert_eq!(outcome != Outcome::Allow, asked, "{mode:?} {outcome:?}");
            }
            let silent = FakePolicy::failing("timed out");
            let outcome = in_limits(&cfg, &s, "web::fetch", &args, &silent).await;
            assert!(matches!(outcome, Outcome::Hold(HoldCause::Unjudged { .. })));
            let outcome = in_limits(&cfg, &s, "home::look", &args, &silent).await;
            assert_eq!(outcome, Outcome::Allow, "not listed");
            // A probe's arguments are not the call's, so the policy's allow
            // does not hand it on to the limits.
            let probed =
                in_limits_as(&cfg, &s, "web::fetch", &args, &allowing(), Asker::Probe).await;
            assert_eq!(probed, Outcome::Hold(HoldCause::PolicyAllowedProbe));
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
}
