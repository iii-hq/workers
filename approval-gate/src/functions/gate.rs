//! `approval::gate` — the `pre_call` hook (approval-gate.md § The
//! approval::gate hook). Maps `HookInput` → `HookOutput`. Never errors:
//! every failure mode resolves to a fail-closed `deny` so a confused
//! harness cannot interpret an exception as anything but denial (its
//! `on_error: fail_closed` would do the same).
//!
//! Runs inside the harness's at-least-once steps and is idempotent: a
//! redelivered step re-runs the gate for the same `function_call_id`; the
//! pending-record write is keyed on it, so a duplicate hold is a no-op on the
//! existing record (and emits no second `pending_created`). A folder request
//! under that key is not the call's own card, which replaces it. With a policy
//! that may be asked about it, a call that already has a pending record holds again before
//! anything is decided anew: a redelivered step does not ask the policy
//! twice, and a second answer cannot release a call a person has yet to
//! decide. Two copies of one step running at once may both ask it. The
//! floor's denials (`never`, the configuration-write guard) run before that
//! check, so a call added to `never` after it was held is denied.
//!
//! A call a person approved passes: while `approval::resolve` resumes it,
//! its `function` record is marked approved, and a later binding of this
//! gate on the same function id and namespace in the same turn answers
//! `continue` (after the human-only, id, `never` and deny-rule checks, which
//! still deny). With a policy configured, such a call walks the ladder
//! without asking the policy again: the person's allow stands over it.

use super::Deps;
use crate::config::WorkerConfig;
use crate::decision;
use crate::denial::{
    floor_guard_envelope, gate_unavailable_envelope, human_only_denial, never_deny_envelope,
    permissions_deny_envelope, policy_deny_envelope, policy_unavailable_envelope,
};
use crate::describe;
use crate::error::ApprovalError;
use crate::ladder::{self, Asker, CallView, Denial, HoldCause, Outcome};
use crate::pending;
use crate::policy::{Mark, PolicyClient};
use crate::redact::redact;
use crate::session;
use crate::settings;
use crate::types::{
    AllowedBy, HookCall, HookInput, HookOutput, JsonMap, PendingApprovalRecord, PendingKind,
    PendingResolvedEvent, ResolvedOutcome, now_ms, validate_id,
};

/// The harness gives the whole hook this long before it denies the call: the
/// `timeout_ms` the gate registers its hook with.
const HOOK_BUDGET: std::time::Duration =
    std::time::Duration::from_millis(crate::configuration::HOOK_TIMEOUT_MS);
/// Kept back from the hook's budget for writing the pending record.
const WRITE_RESERVE: std::time::Duration =
    std::time::Duration::from_millis(crate::configuration::HOLD_WRITE_RESERVE_MS);

pub async fn handle(deps: &Deps, input: HookInput) -> Result<HookOutput, ApprovalError> {
    // One deadline for the whole hook: what the policy takes, the session
    // read cannot take again.
    let started = std::time::Instant::now();
    let Some(call) = input.call.clone() else {
        return Ok(deny(
            "approval-gate received a pre_call hook input without a call payload",
        ));
    };

    // 1. Human-only defense — before the settings snapshot, before
    //    config rules, and regardless of mode (even `full`).
    if decision::is_human_only(&call.function_id) {
        let envelope = human_only_denial(&call.function_id, &call.arguments);
        return Ok(deny(&envelope.reason));
    }

    // A call whose ids can't key a pending record can never be held —
    // and a malformed id is a boundary violation anyway. Fail closed.
    if validate_id("session_id", &input.session_id).is_err()
        || validate_id("function_call_id", &call.id).is_err()
    {
        return Ok(deny(&format!(
            "approval-gate cannot evaluate {}: session_id / function_call_id must be non-empty and must not contain \"/\"",
            call.function_id
        )));
    }

    // 2. One config + settings snapshot per call (race-safe). A state
    //    outage degrades to the configuration defaults: safe, because the
    //    default never widens beyond what the deployment configured.
    let cfg = deps.config().await;

    // With a policy or functions to ask first configured, a redelivered step for a
    // call already held holds again before the ladder can ask them a second time.
    // Without any, or for a call the policy is not there for (`judged_only`), the
    // ladder re-runs, as it always has, so a call a person has since
    // allowed (mode `full`, an inline rule) goes through. A call a person
    // approved walks the ladder, so a deny still denies, and `hold` lets it
    // through. A failed read denies: the call may be waiting for a person
    // already, and asking the policy again could let it through. The floor's
    // denials come first, so a call added to `never` after it was held is
    // denied; with every list empty there are none.
    let view = CallView {
        session_id: &input.session_id,
        function_id: &call.function_id,
        namespace: call.namespace.as_deref(),
        implicit_namespace: call.implicit_namespace.as_deref(),
        arguments: &call.arguments,
        limited: input.limited,
    };
    let mut asker = Asker::Gate;
    if ladder::may_ask_policy(&cfg, &view) || !cfg.ask_first.is_empty() {
        if let Some(denial) = ladder::floor_denial(&cfg, &view) {
            let reason = denial_reason(&call, denial);
            retire_held(deps, &input.session_id, &call.id, &reason).await;
            return Ok(deny(&reason));
        }
        // Anything stored under the key, a record that does not parse
        // included, means the call already waits, unless it is a record a
        // person approved for this very call: that one walks the ladder
        // without asking the policy again.
        match pending::stored(deps.iii.as_ref(), &input.session_id, &call.id).await {
            Ok(Some(value)) => match pending::parse_record(&value) {
                Some(record) if approves(&record, &call, &input.turn_id) => {
                    // Matched as upstream matches it (function, namespace, turn),
                    // not on arguments: hooks between bindings may rewrite them,
                    // and the harness's hook chain is trusted with that.
                    asker = Asker::Approved;
                }
                // Not this call's own card: `hold` puts that one in its place.
                Some(record) if record.kind == PendingKind::FilesystemAccess => {
                    // The policy is not asked again, so it gives no reason.
                    let cause = HoldCause::NoRule;
                    return Ok(hold(deps, &cfg, &input, &call, cause, started).await);
                }
                _ => return Ok(HookOutput::Hold),
            },
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, function_call_id = %call.id, "pending record read failed; denying the call");
                return Ok(deny(
                    &gate_unavailable_envelope(
                        &call.function_id,
                        &format!(
                            "approval-gate could not read whether {} already waits for a person, so it is denied; try again.",
                            call.function_id
                        ),
                    )
                    .reason,
                ));
            }
        }
    }

    let stored = settings::read_tolerant(deps.iii.as_ref(), &input.session_id).await;
    let (effective, _) = settings::effective(stored, &cfg);

    // 3-6. The `never` / `always_ask` floor, mode / allow-list
    //      short-circuits, the inline rules, then the policy function for a
    //      call no rule matched (see `ladder`).
    let outcome = ladder::decide_since(
        started.into(),
        &cfg,
        &effective,
        &view,
        deps.iii.as_ref(),
        asker,
    )
    .await;
    match outcome {
        Outcome::Allow => Ok(HookOutput::Continue),
        Outcome::AllowedBy(allowed_by) => Ok(HookOutput::Allowed {
            annotations: AllowedBy { allowed_by },
        }),
        Outcome::Deny(denial) => {
            let floor = matches!(
                denial,
                Denial::Never { .. } | Denial::FloorGuard | Denial::FloorInvalid { .. }
            );
            let reason = denial_reason(&call, denial);
            if floor {
                retire_held(deps, &input.session_id, &call.id, &reason).await;
            }
            Ok(deny(&reason))
        }
        Outcome::Hold(cause) => Ok(hold(deps, &cfg, &input, &call, cause, started).await),
    }
}

/// The model-facing reason of a ladder denial.
fn denial_reason(call: &HookCall, denial: Denial) -> String {
    let envelope = match denial {
        Denial::HumanOnly => human_only_denial(&call.function_id, &call.arguments),
        Denial::Rule {
            rule_id,
            matched_constraint,
        } => permissions_deny_envelope(
            &call.function_id,
            &rule_id,
            matched_constraint,
            &call.arguments,
        ),
        Denial::Policy {
            rule_id,
            reason,
            matched_constraint,
        } => policy_deny_envelope(
            &call.function_id,
            &rule_id,
            reason.as_deref(),
            matched_constraint,
            &call.arguments,
        ),
        Denial::PolicyUnavailable { policy } => {
            policy_unavailable_envelope(&call.function_id, &policy)
        }
        Denial::Never { pattern } => {
            never_deny_envelope(&call.function_id, &pattern, &call.arguments)
        }
        Denial::FloorGuard => floor_guard_envelope(&call.function_id, &call.arguments),
        Denial::FloorInvalid { error } => gate_unavailable_envelope(
            &call.function_id,
            &format!(
                "approval-gate cannot read its never / always_ask / always_judge lists ({error}), so {} is denied.",
                call.function_id
            ),
        ),
    };
    envelope.reason
}

fn deny(reason: &str) -> HookOutput {
    HookOutput::Deny {
        reason: reason.to_string(),
    }
}

/// Remove the pending record a redelivered step left, when the floor now
/// denies its call, and tell those watching that it was denied, as
/// `approval::resolve` would: otherwise a call that can no longer run stays
/// waiting for a person. A fresh call has no record and costs one read.
async fn retire_held(deps: &Deps, session_id: &str, function_call_id: &str, reason: &str) {
    if !matches!(
        pending::stored(deps.iii.as_ref(), session_id, function_call_id).await,
        Ok(Some(_))
    ) {
        return;
    }
    match pending::delete_with_gate(deps.iii.as_ref(), session_id, function_call_id).await {
        Ok(Some(deleted)) => {
            deps.sink
                .pending_resolved(&PendingResolvedEvent {
                    session_id: deleted.session_id,
                    turn_id: deleted.turn_id,
                    function_call_id: deleted.function_call_id,
                    function_id: deleted.function_id,
                    outcome: ResolvedOutcome::Deny,
                    reason: Some(reason.to_string()),
                    decided_by: None,
                    session_metadata: deleted.session_metadata,
                    resolved_at: now_ms(),
                })
                .await;
        }
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(error = %e, function_call_id, "could not remove the pending record of a call the floor now denies; turn or session cleanup will");
        }
    }
}

/// The hold path. The pending record is written **synchronously, before
/// the hook returns hold** — a held call must never be invisible to the
/// inbox. Write failure → fail-closed deny, never hold blind.
/// `pending_created` emits asynchronously after the record is written —
/// the notification call never blocks the hook hot path.
///
/// Holds never expire: the hook returns `{ decision: "hold" }` with no
/// timeout. A held call stays held until a human resolves it or turn/session
/// cleanup collects it.
async fn hold(
    deps: &Deps,
    cfg: &WorkerConfig,
    input: &HookInput,
    call: &HookCall,
    cause: HoldCause,
    started: std::time::Instant,
) -> HookOutput {
    let iii = deps.iii.as_ref();

    // Idempotency backstop: a duplicate that raced past the check in
    // `handle` re-holds the same call, unless a person already approved it
    // and its resume reaches this gate again. A folder request is not this
    // call's own card, which takes its place below.
    let prior = match pending::stored(iii, &input.session_id, &call.id).await {
        Ok(prior) => prior.unwrap_or_default(),
        Err(e) => {
            let envelope = gate_unavailable_envelope(
                &call.function_id,
                &format!("pending record read failed: {e}"),
            );
            return deny(&envelope.reason);
        }
    };
    match pending::parse_record(&prior) {
        Some(existing) if approves(&existing, call, &input.turn_id) => {
            return HookOutput::Continue;
        }
        Some(existing) if existing.kind == PendingKind::Function => return HookOutput::Hold,
        _ => {}
    }

    // Whatever the hook has left after keeping back time for the write. With
    // nothing left the harness may already have denied the call: hold nothing
    // that no turn would ever release.
    let left = HOOK_BUDGET
        .saturating_sub(WRITE_RESERVE)
        .saturating_sub(started.elapsed());
    if left.is_zero() {
        let envelope = gate_unavailable_envelope(
            &call.function_id,
            &format!(
                "approval-gate ran out of the hook's time before it could hold {}, so it is denied; try again.",
                call.function_id
            ),
        );
        return deny(&envelope.reason);
    }
    // Whatever held the call: the person should know what the function does, and
    // that no "always" counts.
    let mark_ms = u64::try_from(left.as_millis())
        .unwrap_or(u64::MAX)
        .min(ladder::MARK_LOOKUP_BUDGET_MS);
    let namespace = call
        .namespace
        .as_deref()
        .or(call.implicit_namespace.as_deref());
    let policy_reason = cause.policy_reason().map(str::to_string);
    let mark = async {
        match cause {
            // The mark was read just now.
            HoldCause::MarkedEachTime { description } => Ok(Mark::EachTime { description }),
            HoldCause::Marked | HoldCause::MarkUnread | HoldCause::Unmarked => Ok(Mark::None),
            _ if ladder::mark_is_ignored(cfg, namespace, &call.function_id) => Ok(Mark::None),
            _ => iii.needs_human(&call.function_id, namespace, mark_ms).await,
        }
    };
    // From here on the call waits, so its worker is asked once and not in vain.
    let held = describe::Held {
        session_id: &input.session_id,
        function_id: &call.function_id,
        namespace,
        arguments: &call.arguments,
    };
    let ((session_title, session_description, session_metadata), mark, sentence) = tokio::join!(
        fetch_session_context(deps, &input.session_id, left.min(SESSION_CONTEXT_BUDGET)),
        mark,
        describe::sentence(iii, cfg, held, left.min(describe::DESCRIBE_BUDGET)),
    );
    let (each_time, summary) = match mark {
        Ok(Mark::EachTime { description }) => {
            (true, description.as_deref().and_then(first_paragraph))
        }
        _ => (false, None),
    };
    // About this very call, so it says more than the function's description.
    let sentence = sentence
        .map(|sentence| on_the_card(&sentence))
        .filter(|sentence| !sentence.is_empty());
    let summary = sentence.or(summary);
    // Whatever held it, no "always" covers the next one either.
    let each_time = each_time || ladder::writes_own_entry(&call.function_id, &call.arguments);

    let pending_at = now_ms();
    let record = PendingApprovalRecord {
        session_id: input.session_id.clone(),
        turn_id: input.turn_id.clone(),
        function_call_id: call.id.clone(),
        function_id: call.function_id.clone(),
        namespace: call.namespace.clone(),
        implicit_namespace: call.implicit_namespace.clone(),
        arguments_excerpt: redact(&call.arguments),
        each_time,
        summary,
        pending_at,
        session_title,
        session_description,
        session_metadata,
        depth: input.depth,
        assistant_excerpt: None,
        policy_reason,
        kind: PendingKind::Function,
        access_request: None,
        approved: false,
    };

    let value = serde_json::to_value(&record).unwrap_or_default();
    match pending::swap(iii, &input.session_id, &call.id, &prior, value).await {
        Err(e) => {
            let envelope = gate_unavailable_envelope(
                &call.function_id,
                &format!("pending record write failed: {e}"),
            );
            deny(&envelope.reason)
        }
        // Lost a write race with a concurrent duplicate hold: the first
        // writer's record (and emission) stands, with the `pending_at` people
        // answer with.
        Ok(false) => HookOutput::Hold,
        Ok(true) => {
            let sink = deps.sink.clone();
            tokio::spawn(async move {
                sink.pending_created(&record).await;
            });
            HookOutput::Hold
        }
    }
}

/// The most of a worker's words a pending record keeps, in characters.
const WORDS_LEN_CAP: usize = 300;

/// The first paragraph of a function's description, as one line for the card.
fn first_paragraph(description: &str) -> Option<String> {
    let paragraph: Vec<&str> = description
        .trim()
        .lines()
        .take_while(|line| !line.trim().is_empty())
        .collect();
    Some(on_the_card(&paragraph.join(" "))).filter(|line| !line.is_empty())
}

/// A worker's words as a card shows them: one line, at most
/// [`WORDS_LEN_CAP`] characters, without the marks that turn the direction
/// of the text around them.
fn on_the_card(words: &str) -> String {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = words
        .chars()
        .filter(|c| !crate::policy::is_format_control(*c) && !c.is_control())
        .collect();
    if line.chars().count() <= WORDS_LEN_CAP {
        return line;
    }
    let kept: String = line.chars().take(WORDS_LEN_CAP - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Whether `record` is a `function` record a person approved for this very
/// call: the same function id and namespace, in the same turn.
fn approves(record: &PendingApprovalRecord, call: &HookCall, turn_id: &str) -> bool {
    record.approved
        && record.turn_id == turn_id
        && record.kind == PendingKind::Function
        && record.function_id == call.function_id
        && record.namespace == call.namespace
}

/// How long a hold waits for `session::get`. The harness gives the whole
/// hook 5 s, and the policy may already have spent most of it: past this
/// budget the record is written without the session context.
pub(super) const SESSION_CONTEXT_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);

/// Best-effort `session::get` within `budget` (at most
/// [`SESSION_CONTEXT_BUDGET`]) — fields are omitted on any failure
/// (session-manager absent, timeout, unknown session, no budget left).
/// Shared with `filesystem_access_watch` (the same soft-fetch, so the console
/// card has the same session context for both pending-record kinds). The
/// read runs detached, as the policy call does: when the gate stops waiting,
/// the SDK's own timer still ends it and drops its waiting reply.
pub(super) async fn fetch_session_context(
    deps: &Deps,
    session_id: &str,
    budget: std::time::Duration,
) -> (Option<String>, Option<String>, Option<JsonMap>) {
    if budget.is_zero() {
        return (None, None, None);
    }
    let iii = std::sync::Arc::clone(&deps.iii);
    let session_id = session_id.to_string();
    let read = crate::policy::detached(async move {
        session::get(&iii, &session_id, budget)
            .await
            .map_err(|e| crate::policy::error_kind(&e))
    });
    let Ok(Ok(reply)) = tokio::time::timeout(budget, read).await else {
        return (None, None, None);
    };
    let Some(meta) = reply.get("meta") else {
        return (None, None, None);
    };
    let title = meta
        .get("title")
        .and_then(serde_json::Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let description = meta
        .get("description")
        .and_then(serde_json::Value::as_str)
        .filter(|d| !d.is_empty())
        .map(str::to_string);
    let metadata = meta
        .get("metadata")
        .and_then(serde_json::Value::as_object)
        .cloned();
    (title, description, metadata)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::denial::FLOOR_GUARD_RULE_ID;
    use crate::pending::PENDING_SCOPE;
    use crate::settings::SETTINGS_SCOPE;
    use crate::testkit::{
        BootOpts, SLOW_SESSION_ID, hook_input as test_hook_input, log_snapshot, settle, state_get,
        state_set, wait_for, with_stack,
    };
    use crate::types::{AlwaysAllowEntry, ApprovalSettings, GrantedBy, PermissionMode};

    fn hook_input(function_id: &str) -> HookInput {
        serde_json::from_value(test_hook_input("s_1", "c_1", function_id)).unwrap()
    }

    async fn seed_settings(
        iii: &iii_sdk::IIIClient,
        session_id: &str,
        settings: &ApprovalSettings,
    ) {
        state_set(
            iii,
            SETTINGS_SCOPE,
            session_id,
            serde_json::to_value(settings).unwrap(),
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn full_mode_allows_without_consulting_rules() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Full,
                    ..Default::default()
                },
            )
            .await;
            let out = handle(&stack.deps, hook_input("shell::run")).await.unwrap();
            assert_eq!(out, HookOutput::Continue);
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn manual_mode_without_grants_holds() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Manual,
                    ..Default::default()
                },
            )
            .await;
            let out = handle(&stack.deps, hook_input("shell::run")).await.unwrap();
            assert!(matches!(out, HookOutput::Hold));
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["function_id"], json!("shell::run"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn self_escalation_is_denied_before_everything() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Full,
                    ..Default::default()
                },
            )
            .await;
            for target in ["approval::set-mode", "approval::resolve"] {
                let HookOutput::Deny { reason } =
                    handle(&stack.deps, hook_input(target)).await.unwrap()
                else {
                    panic!("expected deny for {target}");
                };
                assert!(reason.contains("human_only_function"), "{reason}");
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn config_rules_allow_continues() {
        with_stack(BootOpts::allow(), |stack| async move {
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn config_rules_deny_denies() {
        with_stack(BootOpts::deny_function("shell::run"), |stack| async move {
            assert!(matches!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Deny { .. }
            ));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn empty_rules_hold_under_manual_mode() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Manual,
                    ..Default::default()
                },
            )
            .await;
            assert!(matches!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            ));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn duplicate_hold_is_a_noop_on_the_existing_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Manual,
                    ..Default::default()
                },
            )
            .await;
            assert!(matches!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            ));
            let before = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert!(matches!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            ));
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                before
            );
            settle().await;
            assert_eq!(log_snapshot(&stack.created).len(), 1);
        })
        .await;
    }

    /// Two copies of one step at once: the record written first stays, with
    /// the `pending_at` people were shown and answer with.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hold_that_lost_the_race_leaves_the_first_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            // The session read keeps this copy between its check and its write.
            let input = test_hook_input(SLOW_SESSION_ID, "c_1", "shell::run");
            let input: HookInput = serde_json::from_value(input).unwrap();
            let deps = stack.deps.clone();
            let late = tokio::spawn(async move { handle(&deps, input).await });
            tokio::time::sleep(SESSION_CONTEXT_BUDGET / 4).await;
            let key = format!("{SLOW_SESSION_ID}/c_1");
            let first = json!({
                "session_id": SLOW_SESSION_ID,
                "turn_id": "t_1",
                "function_call_id": "c_1",
                "function_id": "shell::run",
                "kind": "function",
                "arguments_excerpt": {},
                "pending_at": 100,
                "depth": 0,
            });
            state_set(&stack.iii, PENDING_SCOPE, &key, first.clone()).await;

            assert_eq!(late.await.unwrap().unwrap(), HookOutput::Hold);
            assert_eq!(state_get(&stack.iii, PENDING_SCOPE, &key).await, first);
            settle().await;
            assert!(log_snapshot(&stack.created).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn slash_in_ids_fails_closed() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let input: HookInput = serde_json::from_value(json!({
                "session_id": "s/1",
                "turn_id": "t_1",
                "call": { "id": "c_1", "function_id": "shell::run", "arguments": {} }
            }))
            .unwrap();
            assert!(matches!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Deny { .. }
            ));
        })
        .await;
    }

    /// `harness::spawn` from turn `t_1`, naming `harness` (none: an iii
    /// sub-agent), as call `call`.
    fn spawn_input(call: &str, harness: Option<&str>) -> HookInput {
        let mut v = test_hook_input("s_1", call, crate::decision::SPAWN_ID);
        v["call"]["arguments"] = json!({ "task": "fix the test" });
        if let Some(harness) = harness {
            v["call"]["arguments"]["harness"] = json!(harness);
        }
        serde_json::from_value(v).unwrap()
    }

    /// An iii sub-agent passes as the policy allows; one in another harness
    /// is held for the person, with its record in the inbox.
    async fn only_the_foreign_spawn_is_held(stack: &crate::testkit::TestStack) {
        for (call, harness) in [("c_iii", None), ("c_iii2", Some("iii"))] {
            assert_eq!(
                handle(&stack.deps, spawn_input(call, harness))
                    .await
                    .unwrap(),
                HookOutput::Continue,
                "{harness:?}"
            );
        }
        assert_eq!(
            handle(&stack.deps, spawn_input("c_cc", Some("claude-code")))
                .await
                .unwrap(),
            HookOutput::Hold
        );
        let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_cc").await;
        assert_eq!(record["function_id"], json!("harness::spawn"));
        assert!(
            state_get(&stack.iii, PENDING_SCOPE, "s_1/c_iii")
                .await
                .is_null()
        );
    }

    // Prevents: a policy that allows harness::spawn (an allow rule, full
    // mode, an auto-mode trust entry, an approve-always grant) starting a
    // sub-agent in another harness without the person's approval: its agent
    // runs with their own permissions there (chat-harnesses H32).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sub_agent_in_another_harness_always_asks_the_person() {
        with_stack(
            BootOpts::allow_function(crate::decision::SPAWN_ID),
            |stack| async move { only_the_foreign_spawn_is_held(&stack).await },
        )
        .await;
        let granted = AlwaysAllowEntry {
            namespace: None,
            function_id: crate::decision::SPAWN_ID.into(),
            granted_at: 0,
            granted_by: GrantedBy::UserClick,
        };
        for mode in [PermissionMode::Full, PermissionMode::Auto] {
            let granted = granted.clone();
            with_stack(BootOpts::needs_approval(), move |stack| async move {
                seed_settings(
                    &stack.iii,
                    "s_1",
                    &ApprovalSettings {
                        mode,
                        always_allow: vec![granted.clone()],
                        approved_always: vec![granted],
                        ..Default::default()
                    },
                )
                .await;
                only_the_foreign_spawn_is_held(&stack).await;
            })
            .await;
        }
    }

    // Prevents: the person's own approval of a sub-agent in another harness
    // held again when its release reaches the gate.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_approved_sub_agent_in_another_harness_passes() {
        with_stack(BootOpts::allow(), |stack| async move {
            let input = spawn_input("c_cc", Some("claude-code"));
            assert_eq!(
                handle(&stack.deps, input.clone()).await.unwrap(),
                HookOutput::Hold
            );
            let mut record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_cc").await;
            record["approved"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_cc", record).await;
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    // The mark a worker registers its function with reaches the gate, and
    // counts for that function only.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_function_its_worker_marks_waits_for_a_person() {
        with_stack(BootOpts::allow(), |stack| async move {
            for (id, metadata) in [
                ("mail::send", json!({ "needs_human": true })),
                ("mail::wipe", json!({ "needs_human": "each_time" })),
                ("mail::list", json!({ "read_only": true })),
            ] {
                stack.iii.register_function(
                    id,
                    iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                        Ok::<_, iii_sdk::errors::Error>(json!({}))
                    })
                    .description("Works on the\nmailbox.\n\nMore about it.")
                    .metadata(metadata),
                );
            }
            settle().await;
            for (id, call, output) in [
                ("mail::send", "c_1", HookOutput::Hold),
                ("mail::list", "c_2", HookOutput::Continue),
                ("mail::unknown", "c_3", HookOutput::Continue),
            ] {
                let input: HookInput =
                    serde_json::from_value(test_hook_input("s_1", call, id)).unwrap();
                assert_eq!(handle(&stack.deps, input).await.unwrap(), output, "{id}");
            }
            let input = serde_json::from_value(test_hook_input("s_1", "c_4", "mail::wipe"));
            assert_eq!(
                handle(&stack.deps, input.unwrap()).await.unwrap(),
                HookOutput::Hold
            );
            // Its record says that no "always" counts, and what the function does.
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_4").await;
            assert_eq!(record["each_time"], json!(true));
            assert_eq!(record["summary"], json!("Works on the mailbox."));
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert!(record.get("each_time").is_none(), "{record}");
            assert!(record.get("summary").is_none(), "{record}");
            // The person said yes: they are asked once about a call.
            let mut record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            record["approved"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", record).await;
            let input = hook_input("mail::send");
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    // In mode manual the call waits anyway; its record says the same.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_held_call_says_that_no_always_counts_in_every_mode() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            stack.iii.register_function(
                "mail::wipe",
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    Ok::<_, iii_sdk::errors::Error>(json!({}))
                })
                .description("Empties the mailbox.")
                .metadata(json!({ "needs_human": "each_time" })),
            );
            settle().await;
            let input = serde_json::from_value(test_hook_input("s_1", "c_1", "mail::wipe"));
            assert_eq!(
                handle(&stack.deps, input.unwrap()).await.unwrap(),
                HookOutput::Hold
            );
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["each_time"], json!(true));
            assert_eq!(record["summary"], json!("Empties the mailbox."));
        })
        .await;
    }

    // No "always" covers a write to the gate's own entry, also where the call
    // waits anyway; other entries are ordinary calls.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_held_write_to_the_gates_own_entry_says_that_no_always_counts() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for (call, entry, each_time) in [
                ("c_1", crate::configuration::config_id(), json!(true)),
                ("c_2", "mail", serde_json::Value::Null),
            ] {
                let mut input = test_hook_input("s_1", call, "configuration::set");
                input["call"]["arguments"] = json!({ "id": entry, "value": {} });
                let input = serde_json::from_value(input).unwrap();
                assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
                let record = state_get(&stack.iii, PENDING_SCOPE, &format!("s_1/{call}")).await;
                assert_eq!(record["each_time"], each_time, "{record}");
            }
        })
        .await;
    }

    /// `<worker>::send`, whose metadata names `<worker>::describe`, which
    /// answers `reply` after `delay_ms`. What it is asked goes into the log.
    fn register_described(
        sends: &iii_sdk::IIIClient,
        describes: &iii_sdk::IIIClient,
        worker: &str,
        reply: serde_json::Value,
        delay_ms: u64,
    ) -> std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>> {
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        sends.register_function(
            format!("{worker}::send"),
            iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                Ok::<_, iii_sdk::errors::Error>(json!({}))
            })
            .description("Sends money.")
            .metadata(json!({ "needs_human": "each_time",
                "approval_describe": format!("{worker}::describe") })),
        );
        let log = asked.clone();
        describes.register_function(
            format!("{worker}::describe"),
            iii_sdk::RegisterFunction::new_async(move |question: serde_json::Value| {
                log.lock().unwrap().push(question);
                let reply = reply.clone();
                async move {
                    tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    Ok::<_, iii_sdk::errors::Error>(reply)
                }
            })
            .metadata(json!({ "read_only": true, "internal": true })),
        );
        asked
    }

    // The person reads what this very call would do, and its worker is asked
    // for it once, only when the call really waits.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_held_call_says_what_it_would_do() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let reply = json!({ "summary": "Send 10 €\nto \u{202e}Ada" });
            let asked = register_described(&stack.iii, &stack.iii, "pay", reply, 0);
            settle().await;
            let mut input = test_hook_input("s_1", "c_1", "pay::send");
            input["call"]["arguments"] = json!({ "to": "ada", "amount": 10 });
            let input: HookInput = serde_json::from_value(input).unwrap();
            for _redelivered in [false, true] {
                assert_eq!(
                    handle(&stack.deps, input.clone()).await.unwrap(),
                    HookOutput::Hold
                );
            }
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["summary"], json!("Send 10 € to Ada"));
            assert_eq!(record["each_time"], json!(true));
            let asked_once = asked.lock().unwrap().clone();
            assert_eq!(asked_once.len(), 1, "{asked_once:?}");
            assert_eq!(
                asked_once[0]["arguments"],
                json!({ "to": "ada", "amount": 10 })
            );
            let within = asked_once[0]["within_ms"].as_u64().unwrap();
            assert!((1..=2_000).contains(&within), "{within}");

            // The operator closed the describer.
            let mut config = (**stack.config.read().await).clone();
            config.never = vec!["pay::describe".into()];
            *stack.config.write().await = std::sync::Arc::new(config);
            let input = serde_json::from_value(test_hook_input("s_1", "c_3", "pay::send"));
            assert_eq!(
                handle(&stack.deps, input.unwrap()).await.unwrap(),
                HookOutput::Hold
            );
            assert_eq!(asked.lock().unwrap().len(), 1);

            // A call that runs asks nobody.
            let mut config = (**stack.config.read().await).clone();
            config.never = Vec::new();
            config.rules = vec![json!("pay::*")];
            config.needs_no_human = vec!["pay::send".into()];
            *stack.config.write().await = std::sync::Arc::new(config);
            let input = serde_json::from_value(test_hook_input("s_1", "c_2", "pay::send"));
            assert_eq!(
                handle(&stack.deps, input.unwrap()).await.unwrap(),
                HookOutput::Continue
            );
            assert_eq!(asked.lock().unwrap().len(), 1);
        })
        .await;
    }

    // Prevents: a credential in the sentence because the worker repeats what it
    // was asked with, under a name that says so or one only the function's own
    // contract marks. With a contract the gate can't follow, any may be one.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_held_call_is_described_without_its_credentials() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let echo = |question: serde_json::Value| async move {
                Ok::<_, iii_sdk::errors::Error>(
                    json!({ "summary": question["arguments"].to_string() }),
                )
            };
            let contract = json!({ "type": "object", "properties": {
                "pin": { "type": "string", "writeOnly": true } } });
            let closed = json!({ "type": "object",
                "patternProperties": { "^p": { "writeOnly": true } } });
            for (id, contract) in [("pay::send", contract), ("pay::closed", closed)] {
                stack.iii.register_function(
                    id,
                    iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                        Ok::<_, iii_sdk::errors::Error>(json!({}))
                    })
                    .request_format(contract)
                    .metadata(json!({ "approval_describe": "pay::describe" })),
                );
            }
            stack.iii.register_function(
                "pay::describe",
                iii_sdk::RegisterFunction::new_async(echo).metadata(json!({ "read_only": true })),
            );
            settle().await;
            let mut input = test_hook_input("s_1", "c_1", "pay::send");
            input["call"]["arguments"] =
                json!({ "to": "ada", "pin": 4711, "api_key": "sk-secret" });
            let input = serde_json::from_value(input).unwrap();
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            let summary = record["summary"].as_str().unwrap();
            assert!(summary.contains("ada"), "{summary}");
            assert!(!summary.contains("4711"), "{summary}");
            assert!(!summary.contains("sk-secret"), "{summary}");

            let mut input = test_hook_input("s_1", "c_2", "pay::closed");
            input["call"]["arguments"] = json!({ "to": "ada" });
            let input = serde_json::from_value(input).unwrap();
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_2").await;
            assert!(record.get("summary").is_none(), "{record}");
        })
        .await;
    }

    // Prevents: the gate running a function on its own that the deployment's
    // policy would not let run.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_policy_decides_whether_a_describer_is_asked() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let reply = json!({ "summary": "Send 10 €" });
            let logs = ["open", "closed", "ruled", "broken"]
                .map(|worker| register_described(&stack.iii, &stack.iii, worker, reply.clone(), 0));
            stack.iii.register_function(
                "test-policy::check",
                iii_sdk::RegisterFunction::new_async(|req: serde_json::Value| async move {
                    let decision = match req["function_id"].as_str() {
                        Some("open::describe") => "allow",
                        Some("closed::describe") => "deny",
                        Some("broken::describe") => "perhaps",
                        _ => "needs_approval",
                    };
                    Ok::<_, iii_sdk::errors::Error>(json!({ "decision": decision }))
                }),
            );
            settle().await;
            let mut config = (**stack.config.read().await).clone();
            config.policy = Some(crate::config::PolicyConfig {
                function_id: "test-policy::check".into(),
                timeout_ms: 1_000,
                judged_only: false,
            });
            // The operator's own line stands above the policy.
            config.rules.push(json!("ruled::describe"));
            *stack.config.write().await = std::sync::Arc::new(config);
            for (worker, asked, summary) in [
                ("open", &logs[0], "Send 10 €"),
                ("closed", &logs[1], "Sends money."),
                ("ruled", &logs[2], "Send 10 €"),
                ("broken", &logs[3], "Sends money."),
            ] {
                let input = test_hook_input("s_1", worker, &format!("{worker}::send"));
                let input = serde_json::from_value(input).unwrap();
                assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
                let record = state_get(&stack.iii, PENDING_SCOPE, &format!("s_1/{worker}")).await;
                assert_eq!(record["summary"], json!(summary), "{worker}");
                let expected = usize::from(summary == "Send 10 €");
                assert_eq!(asked.lock().unwrap().len(), expected, "{worker}");
            }
        })
        .await;
    }

    // Prevents: a describer that `always_judge` lists running because a rule
    // allows it, and the policy being asked about one it is not there for.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_judged_describer_is_asked_only_with_the_policys_allow() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let reply = json!({ "summary": "Send 10 €" });
            let logs = ["open", "ruled", "rest"]
                .map(|worker| register_described(&stack.iii, &stack.iii, worker, reply.clone(), 0));
            let consulted = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let log = consulted.clone();
            stack.iii.register_function(
                "test-policy::check",
                iii_sdk::RegisterFunction::new_async(move |req: serde_json::Value| {
                    let log = log.clone();
                    async move {
                        let id = req["function_id"].as_str().unwrap_or_default().to_string();
                        let decision = if id == "open::describe" {
                            "allow"
                        } else {
                            "deny"
                        };
                        log.lock().unwrap().push((id, req["judged"] == json!(true)));
                        Ok::<_, iii_sdk::errors::Error>(json!({ "decision": decision }))
                    }
                }),
            );
            settle().await;
            let mut config = (**stack.config.read().await).clone();
            config.policy = Some(crate::config::PolicyConfig {
                function_id: "test-policy::check".into(),
                timeout_ms: 1_000,
                judged_only: true,
            });
            config.always_judge = vec!["open::describe".into(), "ruled::describe".into()];
            config.rules.push(json!("ruled::describe"));
            *stack.config.write().await = std::sync::Arc::new(config);
            for (worker, asked, summary) in [
                ("open", &logs[0], "Send 10 €"),
                ("ruled", &logs[1], "Sends money."),
                // Not listed, so this policy has no say about it.
                ("rest", &logs[2], "Send 10 €"),
            ] {
                let input = test_hook_input("s_1", worker, &format!("{worker}::send"));
                let input = serde_json::from_value(input).unwrap();
                assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
                let record = state_get(&stack.iii, PENDING_SCOPE, &format!("s_1/{worker}")).await;
                assert_eq!(record["summary"], json!(summary), "{worker}");
                let expected = usize::from(summary == "Send 10 €");
                assert_eq!(asked.lock().unwrap().len(), expected, "{worker}");
            }
            let judged = |id: &str| (id.to_string(), true);
            assert_eq!(
                *consulted.lock().unwrap(),
                [judged("open::describe"), judged("ruled::describe")]
            );
        })
        .await;
    }

    // Prevents: a call's arguments going to a function of the same name in
    // another namespace.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_held_call_is_described_where_it_runs() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let laptop = iii_sdk::register_worker(
                stack.iii.address(),
                iii_sdk::InitOptions {
                    namespace: Some("laptop".into()),
                    ..Default::default()
                },
            );
            let here = json!({ "summary": "Send it from here" });
            let here = register_described(&stack.iii, &stack.iii, "pay", here, 0);
            let there = json!({ "summary": "Send it from the laptop" });
            let there = register_described(&laptop, &laptop, "pay", there, 0);
            settle().await;
            let mut input = test_hook_input("s_1", "c_1", "pay::send");
            input["call"]["namespace"] = json!("laptop");
            let input = serde_json::from_value(input).unwrap();
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["summary"], json!("Send it from the laptop"));
            assert_eq!(there.lock().unwrap().len(), 1);
            assert!(here.lock().unwrap().is_empty());
            laptop.shutdown_async().await;
        })
        .await;
    }

    // Prevents: a call that is lost or lets something run because its worker
    // has no good answer, and arguments that go to another worker.
    #[tokio::test(flavor = "multi_thread")]
    async fn without_a_sentence_the_call_waits_all_the_same() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            // A worker of its own.
            let other = iii_sdk::register_worker(
                stack.iii.address(),
                iii_sdk::InitOptions {
                    metadata: Some(iii_sdk::runtime::WorkerMetadata {
                        name: "another-worker".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            );
            let good = json!({ "summary": "Send 10 €" });
            let logs = [
                register_described(&stack.iii, &stack.iii, "slow", good.clone(), 3_000),
                register_described(&stack.iii, &stack.iii, "odd", json!({ "text": "x" }), 0),
                register_described(&stack.iii, &other, "foreign", good, 0),
            ];
            settle().await;
            // It is there and answers; only the gate doesn't ask it.
            let request = iii_sdk::CallRequest::new("foreign::describe", json!({}));
            stack.iii.call(request).await.unwrap();
            logs[2].lock().unwrap().clear();
            for (worker, asked, expected) in [
                ("slow", &logs[0], 1),
                ("odd", &logs[1], 1),
                ("foreign", &logs[2], 0),
            ] {
                let started = std::time::Instant::now();
                let input = test_hook_input("s_1", worker, &format!("{worker}::send"));
                let input = serde_json::from_value(input).unwrap();
                assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
                assert!(started.elapsed().as_millis() < 2_900, "{worker}");
                let record = state_get(&stack.iii, PENDING_SCOPE, &format!("s_1/{worker}")).await;
                // The function's own description, as without a describer.
                assert_eq!(record["summary"], json!("Sends money."), "{worker}");
                assert_eq!(asked.lock().unwrap().len(), expected, "{worker}");
            }
            other.shutdown_async().await;
        })
        .await;
    }

    // The deployment ignores the mark, so the record of a call that waits
    // anyway does not have it either.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_mark_the_deployment_ignores_is_not_on_the_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            stack.iii.register_function(
                "mail::wipe",
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    Ok::<_, iii_sdk::errors::Error>(json!({}))
                })
                .description("Empties the mailbox.")
                .metadata(json!({ "needs_human": "each_time" })),
            );
            settle().await;
            let mut config = (**stack.config.read().await).clone();
            config.needs_no_human = vec!["mail::wipe".into()];
            *stack.config.write().await = std::sync::Arc::new(config);
            assert_eq!(
                handle(&stack.deps, hook_input("mail::wipe")).await.unwrap(),
                HookOutput::Hold
            );
            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["function_id"], json!("mail::wipe"));
            assert!(record.get("each_time").is_none(), "{record}");
            assert!(record.get("summary").is_none(), "{record}");
        })
        .await;
    }

    #[test]
    fn a_summary_ends_at_the_first_blank_line() {
        for (description, summary) in [
            ("Empties\nit.\n\nMore.", Some("Empties it.")),
            ("Empties\r\nit.\r\n\r\nMore.", Some("Empties it.")),
            ("\n Empties it.\n  \nMore.", Some("Empties it.")),
            ("Empties it.", Some("Empties it.")),
            (" \n ", None),
            ("", None),
        ] {
            assert_eq!(first_paragraph(description).as_deref(), summary);
        }
    }

    #[test]
    fn a_long_text_is_clipped_between_characters() {
        let clipped = on_the_card(&"ü".repeat(WORDS_LEN_CAP + 1));
        assert_eq!(clipped.chars().count(), WORDS_LEN_CAP);
        assert!(clipped.ends_with('…'));
        let whole = "ü".repeat(WORDS_LEN_CAP);
        assert_eq!(on_the_card(&whole), whole);
        assert_eq!(
            on_the_card("to \u{202E}An\u{061C}na\u{1b}[2J"),
            "to Anna[2J"
        );
    }

    // Prevents: a deployment's policy function allowing a sub-agent in
    // another harness that the person never approved, or asked again (and
    // refusing) once the person did.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_policy_allow_does_not_lift_the_hold_on_a_sub_agent_in_another_harness() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            // The policy reads the called function's contract.
            stack.iii.register_function(
                crate::decision::SPAWN_ID,
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    Ok::<_, iii_sdk::errors::Error>(json!({}))
                }),
            );
            stack.iii.register_function(
                "test-policy::yes",
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    Ok::<_, iii_sdk::errors::Error>(json!({ "decision": "allow" }))
                }),
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::yes".into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            assert_eq!(
                handle(&stack.deps, spawn_input("c_iii", None))
                    .await
                    .unwrap(),
                HookOutput::Continue
            );
            let input = spawn_input("c_cc", Some("claude-code"));
            assert_eq!(
                handle(&stack.deps, input.clone()).await.unwrap(),
                HookOutput::Hold
            );
            let mut record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_cc").await;
            record["approved"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_cc", record).await;
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_deny_rule_still_denies_a_sub_agent_in_another_harness() {
        with_stack(
            BootOpts::deny_function(crate::decision::SPAWN_ID),
            |stack| async move {
                assert!(matches!(
                    handle(&stack.deps, spawn_input("c_cc", Some("claude-code")))
                        .await
                        .unwrap(),
                    HookOutput::Deny { .. }
                ));
            },
        )
        .await;
    }

    fn input_in(namespace: &str) -> HookInput {
        let mut v = test_hook_input("s_1", "c_1", "shell::run");
        v["call"]["namespace"] = json!(namespace);
        v["call"]["implicit_namespace"] = json!("default");
        serde_json::from_value(v).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn legacy_grant_does_not_release_a_call_in_another_namespace() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let grant = AlwaysAllowEntry {
                namespace: None,
                function_id: "shell::run".into(),
                granted_at: 0,
                granted_by: GrantedBy::UserClick,
            };
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Manual,
                    approved_always: vec![grant],
                    ..Default::default()
                },
            )
            .await;
            assert_eq!(
                handle(&stack.deps, input_in("default")).await.unwrap(),
                HookOutput::Continue
            );
            assert_eq!(
                handle(&stack.deps, input_in("laptop")).await.unwrap(),
                HookOutput::Hold
            );
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(held["namespace"], json!("laptop"));
            assert_eq!(held["implicit_namespace"], json!("default"));
        })
        .await;
    }

    /// A pending record for `s_1/c_1` of `function_id` in `namespace`.
    fn held_record(
        function_id: &str,
        namespace: Option<&str>,
        kind: PendingKind,
        approved: bool,
    ) -> PendingApprovalRecord {
        PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            function_call_id: "c_1".into(),
            function_id: function_id.into(),
            namespace: namespace.map(str::to_string),
            implicit_namespace: None,
            // As the hold redacts `hook_input`'s arguments.
            arguments_excerpt: json!({ "cmd": "ls", "api_key": "<redacted>" }),
            each_time: false,
            summary: None,
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
            policy_reason: None,
            kind,
            access_request: None,
            approved,
        }
    }

    /// Manual mode, so a call with no stored record would be held.
    async fn seed_held(
        iii: &iii_sdk::IIIClient,
        record: &PendingApprovalRecord,
    ) -> serde_json::Value {
        seed_settings(
            iii,
            "s_1",
            &ApprovalSettings {
                mode: PermissionMode::Manual,
                ..Default::default()
            },
        )
        .await;
        let value = serde_json::to_value(record).unwrap();
        state_set(iii, PENDING_SCOPE, "s_1/c_1", value.clone()).await;
        value
    }

    fn approved_call() -> PendingApprovalRecord {
        held_record("shell::run", None, PendingKind::Function, true)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_continues_for_an_approved_call() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_held(&stack.iii, &approved_call()).await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    /// A call no inline rule matched goes to the configured policy function;
    /// its answer drives the hook, and a needs_approval writes the record.
    /// The called functions are registered, so their contracts can be read
    /// (an allow on a contract that cannot be read holds instead; see
    /// `policy::tests::an_allow_on_an_unread_contract_holds`).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_policy_function_decides_calls_no_rule_matched() {
        with_stack(BootOpts::with_rules(vec![json!("state::get")]), |stack| async move {
            for id in ["mail::read", "mail::delete", "mail::send"] {
                stack.iii.register_function(
                    id,
                    iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                        Ok::<_, iii_sdk::errors::Error>(json!({}))
                    }),
                );
            }
            stack.iii.register_function(
                "test-policy::check",
                iii_sdk::RegisterFunction::new_async(|req: serde_json::Value| async move {
                    let reply = match req["function_id"].as_str() {
                        Some("mail::read") => json!({ "decision": "allow" }),
                        Some("mail::delete") => {
                            json!({ "decision": "deny", "rule_id": "no_delete", "reason": "mail is kept" })
                        }
                        _ => json!({ "decision": "needs_approval" }),
                    };
                    Ok::<_, iii_sdk::errors::Error>(reply)
                }),
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: vec![json!("state::get")],
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::check".into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            assert_eq!(
                handle(&stack.deps, hook_input("mail::read")).await.unwrap(),
                HookOutput::Continue
            );
            let HookOutput::Deny { reason } =
                handle(&stack.deps, hook_input("mail::delete")).await.unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("no_delete: mail is kept"), "{reason}");
            assert_eq!(
                handle(&stack.deps, hook_input("mail::send")).await.unwrap(),
                HookOutput::Hold
            );
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(held["function_id"], json!("mail::send"));
        })
        .await;
    }

    /// What the policy takes, the session read cannot take again: after a
    /// 3.5 s policy, a slow session read gets only what is left of the
    /// hook's 5 s (0.75 s here, where a fixed 1 s read would end at 4.5 s),
    /// and the record is written in time without the session context.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_policy_leaves_the_session_read_only_what_is_left() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            stack.iii.register_function(
                "test-policy::slow-hold",
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    tokio::time::sleep(std::time::Duration::from_millis(3_500)).await;
                    Ok::<_, iii_sdk::errors::Error>(json!({ "decision": "needs_approval" }))
                }),
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::slow-hold".into(),
                    timeout_ms: 3_900,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            let input: HookInput =
                serde_json::from_value(test_hook_input(SLOW_SESSION_ID, "c_1", "mail::send"))
                    .unwrap();
            let started = std::time::Instant::now();
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let took = started.elapsed();
            let deadline = HOOK_BUDGET - WRITE_RESERVE + std::time::Duration::from_millis(200);
            assert!(took < deadline, "the hook took {took:?}");
            let held =
                state_get(&stack.iii, PENDING_SCOPE, &format!("{SLOW_SESSION_ID}/c_1")).await;
            assert_eq!(held["function_id"], json!("mail::send"));
            assert!(held.get("session_title").is_none(), "{held}");
        })
        .await;
    }

    /// With none of the hook's time left the harness may already have denied
    /// the call: the gate denies it too and writes no record.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hold_with_no_time_left_denies_and_writes_nothing() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let input = hook_input("mail::send");
            let call = input.call.clone().unwrap();
            let started = std::time::Instant::now()
                .checked_sub(HOOK_BUDGET)
                .expect("the clock is past the hook budget");
            let HookOutput::Deny { reason } = hold(
                &stack.deps,
                &WorkerConfig::default(),
                &input,
                &call,
                HoldCause::NoRule,
                started,
            )
            .await
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("ran out of the hook's time"), "{reason}");
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    /// A slow `session::get` cannot push a hold past the harness's 5 s: the
    /// record is written without the session context after 1 s.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_session_read_does_not_hold_up_the_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let input: HookInput =
                serde_json::from_value(test_hook_input(SLOW_SESSION_ID, "c_1", "mail::send"))
                    .unwrap();
            let started = std::time::Instant::now();
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let took = started.elapsed();
            assert!(took < std::time::Duration::from_secs(3), "{took:?}");
            let held =
                state_get(&stack.iii, PENDING_SCOPE, &format!("{SLOW_SESSION_ID}/c_1")).await;
            assert_eq!(held["function_id"], json!("mail::send"));
            assert!(held.get("session_title").is_none(), "{held}");
        })
        .await;
    }

    /// With a policy configured, a redelivered step finds its own hold
    /// before the ladder runs: the policy is not asked again, and a changed
    /// answer cannot release a call that is waiting for a person.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_redelivered_step_holds_again_without_asking_the_policy() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = asked.clone();
            stack.iii.register_function(
                "test-policy::once",
                iii_sdk::RegisterFunction::new_async(move |_req: serde_json::Value| {
                    let counter = counter.clone();
                    async move {
                        // First answer holds, every later one would allow.
                        let reply =
                            if counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                                json!({ "decision": "needs_approval" })
                            } else {
                                json!({ "decision": "allow" })
                            };
                        Ok::<_, iii_sdk::errors::Error>(reply)
                    }
                }),
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::once".into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            assert_eq!(
                handle(&stack.deps, hook_input("mail::send")).await.unwrap(),
                HookOutput::Hold
            );
            let before = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(
                handle(&stack.deps, hook_input("mail::send")).await.unwrap(),
                HookOutput::Hold
            );
            assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                before
            );
            assert!(wait_for(2_000, || !log_snapshot(&stack.created).is_empty()).await);
            assert_eq!(log_snapshot(&stack.created).len(), 1);
        })
        .await;
    }

    /// Without a policy the gate behaves as it always has: a redelivered
    /// step walks the ladder again, so a call a person has since allowed
    /// (here by switching the session to `full`) goes through.
    #[tokio::test(flavor = "multi_thread")]
    async fn without_a_policy_a_redelivered_step_walks_the_ladder_again() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Manual,
                    ..Default::default()
                },
            )
            .await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            );
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Full,
                    ..Default::default()
                },
            )
            .await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_writes_no_pending_record_for_an_approved_call() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let seeded = seed_held(&stack.iii, &approved_call()).await;
            handle(&stack.deps, hook_input("shell::run")).await.unwrap();
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                seeded
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_emits_no_pending_created_for_an_approved_call() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_held(&stack.iii, &approved_call()).await;
            handle(&stack.deps, hook_input("shell::run")).await.unwrap();
            settle().await;
            assert!(log_snapshot(&stack.created).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_still_holds_a_pending_call() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let pending = held_record("shell::run", None, PendingKind::Function, false);
            seed_held(&stack.iii, &pending).await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            );
            settle().await;
            assert!(log_snapshot(&stack.created).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_holds_an_approved_record_for_another_function() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for other in [
                held_record("shell::exec", None, PendingKind::Function, true),
                held_record("shell::run", Some("laptop"), PendingKind::Function, true),
            ] {
                seed_held(&stack.iii, &other).await;
                assert_eq!(
                    handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                    HookOutput::Hold,
                    "{other:?}"
                );
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_holds_an_approved_record_of_another_turn() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let earlier = PendingApprovalRecord {
                turn_id: "t_0".into(),
                ..approved_call()
            };
            let seeded = seed_held(&stack.iii, &earlier).await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            );
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                seeded
            );
            settle().await;
            assert!(log_snapshot(&stack.created).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_denies_an_approved_human_only_call() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let approved = held_record("approval::resolve", None, PendingKind::Function, true);
            seed_held(&stack.iii, &approved).await;
            assert!(matches!(
                handle(&stack.deps, hook_input("approval::resolve"))
                    .await
                    .unwrap(),
                HookOutput::Deny { .. }
            ));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_denies_an_approved_call_a_rule_denies() {
        with_stack(BootOpts::deny_function("shell::run"), |stack| async move {
            seed_held(&stack.iii, &approved_call()).await;
            assert!(matches!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Deny { .. }
            ));
        })
        .await;
    }

    /// A folder request under the key of a call the gate is about to hold is
    /// not that call's card: its own takes the place and is told. With a policy
    /// too, which is not asked: this one cannot answer, so asking it would deny.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_request_gives_way_to_the_calls_own_card() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let mut told = 0;
            for policy in [None, Some("test-policy::absent")] {
                *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                    rules: Vec::new(),
                    policy: policy.map(|id| crate::config::PolicyConfig {
                        function_id: id.into(),
                        timeout_ms: 500,
                        judged_only: false,
                    }),
                    ..crate::config::WorkerConfig::default()
                });
                for approved in [false, true] {
                    let case = format!("policy {policy:?}, approved {approved}");
                    let folder =
                        held_record("shell::run", None, PendingKind::FilesystemAccess, approved);
                    seed_held(&stack.iii, &folder).await;
                    assert_eq!(
                        handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                        HookOutput::Hold,
                        "{case}"
                    );
                    let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
                    let own = pending::parse_record(&held).unwrap();
                    assert_eq!(own.kind, PendingKind::Function, "{case}");
                    assert!(!own.approved, "{case}");
                    assert_ne!(own.pending_at, folder.pending_at, "{case}");
                    told += 1;
                    assert!(
                        wait_for(3_000, || log_snapshot(&stack.created).len() == told).await,
                        "{case}"
                    );
                    let created = log_snapshot(&stack.created);
                    assert_eq!(created[told - 1]["pending_at"], held["pending_at"]);
                }
            }
            settle().await;
            assert_eq!(log_snapshot(&stack.created).len(), told, "each told once");
        })
        .await;
    }

    /// A policy function that is not there fails closed.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unreachable_policy_function_denies() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::absent".into(),
                    timeout_ms: 500,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            let HookOutput::Deny { reason } =
                handle(&stack.deps, hook_input("mail::send")).await.unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("test-policy::absent"), "{reason}");
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    /// With a policy configured, the redelivered-step check does not hold a
    /// call a person approved, and the policy is not asked again: the
    /// person's allow stands over it, even while the policy cannot answer.
    /// `never` and an inline deny still deny it.
    #[tokio::test(flavor = "multi_thread")]
    async fn with_a_policy_an_approved_call_passes_without_asking_it() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counter = asked.clone();
            stack.iii.register_function(
                "test-policy::approved",
                iii_sdk::RegisterFunction::new_async(move |_req: serde_json::Value| {
                    let counter = counter.clone();
                    async move {
                        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        Ok::<_, iii_sdk::errors::Error>(json!({ "decision": "deny" }))
                    }
                }),
            );
            let with_policy = |policy: &str| crate::config::WorkerConfig {
                rules: vec![json!("!mail::delete")],
                policy: Some(crate::config::PolicyConfig {
                    function_id: policy.into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            };
            *stack.config.write().await = std::sync::Arc::new(with_policy("test-policy::approved"));
            seed_held(&stack.iii, &approved_call()).await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Continue
            );
            assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0);
            // A policy that is not there changes nothing for it either.
            *stack.config.write().await = std::sync::Arc::new(with_policy("test-policy::absent"));
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Continue
            );
            // An inline deny still denies it.
            let delete = held_record("mail::delete", None, PendingKind::Function, true);
            seed_held(&stack.iii, &delete).await;
            assert!(matches!(
                handle(&stack.deps, hook_input("mail::delete"))
                    .await
                    .unwrap(),
                HookOutput::Deny { .. }
            ));
            // So does `never`.
            seed_held(&stack.iii, &approved_call()).await;
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                never: vec!["shell::*".into()],
                ..with_policy("test-policy::approved")
            });
            let HookOutput::Deny { reason } =
                handle(&stack.deps, hook_input("shell::run")).await.unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("in `never`"), "{reason}");
        })
        .await;
    }

    /// `always_judge` in full mode: the policy sees the real arguments, its
    /// reason reaches the record a person decides on, a person's allow then
    /// lets that call pass, and a policy that is gone asks instead of denying.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_policy_judges_a_listed_function_under_full_mode() {
        with_stack(BootOpts::allow(), |stack| async move {
            for id in ["web::fetch", "mail::read"] {
                stack.iii.register_function(
                    id,
                    iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                        Ok::<_, iii_sdk::errors::Error>(json!({}))
                    }),
                );
            }
            stack.iii.register_function(
                "test-policy::judge",
                iii_sdk::RegisterFunction::new_async(|req: serde_json::Value| async move {
                    if req["args"]["url"] == json!("https://example.com/again") {
                        return Ok(json!({ "decision": "deny" }));
                    }
                    let known = req["args"]["url"] == json!("https://example.com/docs");
                    Ok::<_, iii_sdk::errors::Error>(if known {
                        json!({ "decision": "allow" })
                    } else {
                        json!({ "decision": "needs_approval", "reason": "made\nup" })
                    })
                }),
            );
            let judged_by = |policy: &str| crate::config::WorkerConfig {
                default_mode: PermissionMode::Full,
                policy: Some(crate::config::PolicyConfig {
                    function_id: policy.into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                always_judge: vec!["web::fetch".into()],
                ..crate::config::WorkerConfig::default()
            };
            let fetch = |id: &str, url: &str| {
                let mut input = test_hook_input("s_1", id, "web::fetch");
                input["call"]["arguments"] = json!({ "url": url });
                serde_json::from_value::<HookInput>(input).unwrap()
            };
            *stack.config.write().await = std::sync::Arc::new(judged_by("test-policy::judge"));
            assert_eq!(
                handle(&stack.deps, fetch("c_1", "https://example.com/docs"))
                    .await
                    .unwrap(),
                HookOutput::Continue
            );
            let packed = "https://example.com/?q=packed";
            assert_eq!(
                handle(&stack.deps, fetch("c_2", packed)).await.unwrap(),
                HookOutput::Hold
            );
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_2").await;
            assert_eq!(held["policy_reason"], json!("made up"));
            // Whoever opens this call reads why; the list doesn't say it.
            let opened = crate::functions::get_pending::handle(
                &stack.deps,
                serde_json::from_value(json!({ "session_id": "s_1", "function_call_id": "c_2" }))
                    .unwrap(),
            )
            .await
            .unwrap()
            .expect("the held call");
            assert_eq!(opened.pending.policy_reason.as_deref(), Some("made up"));
            let listed = crate::functions::list_pending::handle(
                &stack.deps,
                serde_json::from_value(json!({ "session_id": "s_1" })).unwrap(),
            )
            .await
            .unwrap();
            assert_eq!(listed.pending.len(), 1);
            assert_eq!(listed.pending[0].function_call_id, "c_2");
            assert_eq!(listed.pending[0].policy_reason, None);
            // The person allows it: the resume is not judged again, or this
            // address, which the policy denies, would be refused.
            held["approved"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_2", held).await;
            assert_eq!(
                handle(&stack.deps, fetch("c_2", "https://example.com/again"))
                    .await
                    .unwrap(),
                HookOutput::Continue
            );
            // A function the list does not name runs as full mode says.
            assert_eq!(
                handle(&stack.deps, hook_input("mail::read")).await.unwrap(),
                HookOutput::Continue
            );
            *stack.config.write().await = std::sync::Arc::new(judged_by("test-policy::gone"));
            assert_eq!(
                handle(&stack.deps, fetch("c_3", "https://example.com/docs"))
                    .await
                    .unwrap(),
                HookOutput::Hold
            );
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_3").await;
            assert!(held.get("policy_reason").is_none(), "{held}");
        })
        .await;
    }

    /// With `judged_only`, a call the policy is not there for is redelivered as
    /// with no policy: held in manual, it goes through once the mode is full.
    /// One it judges stays held.
    #[tokio::test(flavor = "multi_thread")]
    async fn judged_only_leaves_a_redelivered_step_of_other_calls_alone() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let in_mode = |default_mode| crate::config::WorkerConfig {
                default_mode,
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::gone".into(),
                    timeout_ms: 500,
                    judged_only: true,
                }),
                always_judge: vec!["web::fetch".into()],
                ..crate::config::WorkerConfig::default()
            };
            let step = |call_id: &str, function_id: &str| {
                serde_json::from_value::<HookInput>(test_hook_input("s_1", call_id, function_id))
                    .unwrap()
            };
            for (mode, mail) in [
                (PermissionMode::Manual, HookOutput::Hold),
                (PermissionMode::Full, HookOutput::Continue),
            ] {
                *stack.config.write().await = std::sync::Arc::new(in_mode(mode));
                assert_eq!(
                    handle(&stack.deps, step("c_1", "mail::send"))
                        .await
                        .unwrap(),
                    mail
                );
                assert_eq!(
                    handle(&stack.deps, step("c_2", "web::fetch"))
                        .await
                        .unwrap(),
                    HookOutput::Hold
                );
            }
        })
        .await;
    }

    /// `never` denies and `always_ask` holds even in full mode.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_floor_holds_under_full_mode() {
        with_stack(BootOpts::allow(), |stack| async move {
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: vec![json!("*")],
                never: vec!["secrets::*".into()],
                always_ask: vec!["shell::*".into()],
                ..crate::config::WorkerConfig::default()
            });
            seed_settings(
                &stack.iii,
                "s_1",
                &ApprovalSettings {
                    mode: PermissionMode::Full,
                    ..Default::default()
                },
            )
            .await;
            let HookOutput::Deny { reason } = handle(&stack.deps, hook_input("secrets::get"))
                .await
                .unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("in `never`"), "{reason}");
            // The floor protects itself: no rewriting the gate's entry.
            let HookOutput::Deny { reason } = handle(&stack.deps, hook_input("configuration::set"))
                .await
                .unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains(FLOOR_GUARD_RULE_ID), "{reason}");
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            );
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(held["function_id"], json!("shell::run"));
        })
        .await;
    }

    /// With a policy configured, a held call added to `never` before its
    /// step is redelivered is denied, not held again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_redelivered_step_for_a_call_since_put_in_never_is_denied() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            stack.iii.register_function(
                "test-policy::hold",
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    Ok::<_, iii_sdk::errors::Error>(json!({ "decision": "needs_approval" }))
                }),
            );
            let with_policy = crate::config::WorkerConfig {
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::hold".into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            };
            *stack.config.write().await = std::sync::Arc::new(with_policy.clone());
            assert_eq!(
                handle(&stack.deps, hook_input("mail::send")).await.unwrap(),
                HookOutput::Hold
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                never: vec!["mail::*".into()],
                ..with_policy
            });
            let HookOutput::Deny { reason } =
                handle(&stack.deps, hook_input("mail::send")).await.unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("in `never`"), "{reason}");
            // The record it left goes, and those watching hear it was denied.
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            let denied = wait_for(2_000, || {
                log_snapshot(&stack.resolved)
                    .iter()
                    .any(|e| e["function_call_id"] == json!("c_1") && e["outcome"] == json!("deny"))
            })
            .await;
            assert!(denied, "{:?}", log_snapshot(&stack.resolved));
        })
        .await;
    }

    /// Without a policy too, a redelivered step the floor now denies removes
    /// the record it left and says so.
    #[tokio::test(flavor = "multi_thread")]
    async fn without_a_policy_a_redelivered_step_put_in_never_retires_its_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            assert_eq!(
                handle(&stack.deps, hook_input("mail::send")).await.unwrap(),
                HookOutput::Hold
            );
            assert!(
                !state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                never: vec!["mail::*".into()],
                ..crate::config::WorkerConfig::default()
            });
            let HookOutput::Deny { reason } =
                handle(&stack.deps, hook_input("mail::send")).await.unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("in `never`"), "{reason}");
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            let denied = wait_for(2_000, || {
                log_snapshot(&stack.resolved)
                    .iter()
                    .any(|e| e["function_call_id"] == json!("c_1") && e["outcome"] == json!("deny"))
            })
            .await;
            assert!(denied, "{:?}", log_snapshot(&stack.resolved));
        })
        .await;
    }

    /// With a policy set, anything stored under the call's key means it
    /// waits, a record another version wrote that this one cannot parse
    /// included: the policy is not asked again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stored_record_that_does_not_parse_still_holds_the_step() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::absent".into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            state_set(
                &stack.iii,
                PENDING_SCOPE,
                "s_1/c_1",
                json!({ "kind": "from_a_newer_version" }),
            )
            .await;
            assert_eq!(
                handle(&stack.deps, hook_input("mail::send")).await.unwrap(),
                HookOutput::Hold
            );
        })
        .await;
    }

    /// On the engine, the gate reads the called function's registered
    /// contract before it asks the policy: a value the contract marks
    /// `writeOnly`, as `secrets::set` marks its `value`, never reaches the
    /// policy, though its key names nothing secret.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_policy_never_sees_a_value_the_called_contract_marks() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            stack.iii.register_function(
                "test-vault::set",
                iii_sdk::RegisterFunction::new_async(|_req: serde_json::Value| async move {
                    Ok::<_, iii_sdk::errors::Error>(json!({}))
                })
                .request_format(json!({
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "value": { "type": "string", "writeOnly": true },
                    },
                })),
            );
            let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let recorder = seen.clone();
            stack.iii.register_function(
                "test-policy::seen",
                iii_sdk::RegisterFunction::new_async(move |req: serde_json::Value| {
                    let recorder = recorder.clone();
                    async move {
                        recorder.lock().unwrap().push(req["args"].clone());
                        Ok::<_, iii_sdk::errors::Error>(json!({ "decision": "needs_approval" }))
                    }
                }),
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::seen".into(),
                    timeout_ms: 2_000,
                    judged_only: false,
                }),
                ..crate::config::WorkerConfig::default()
            });
            let mut input = test_hook_input("s_1", "c_1", "test-vault::set");
            input["call"]["arguments"] = json!({ "name": "GITHUB_PAT", "value": "ghp-marker" });
            // As the harness sends it: the namespace the call runs in, so the
            // lookup takes the same shape it takes in production.
            input["call"]["namespace"] = json!("default");
            input["call"]["implicit_namespace"] = json!("default");
            let input: HookInput = serde_json::from_value(input).unwrap();
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            assert_eq!(
                seen.lock().unwrap().clone(),
                vec![json!({ "name": "GITHUB_PAT", "value": "<redacted>" })]
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_registration_advertises_call_namespace() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let list = crate::testkit::call(&stack.iii, "engine::functions::list", json!({}))
                .await
                .unwrap();
            let row = list["functions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["function_id"] == json!("approval::gate"))
                .unwrap()
                .clone();
            assert_eq!(
                row["metadata"],
                json!({
                    "call_namespace": true,
                    "marks": ["needs_human", "needs_human:each_time", "approval_describe"],
                })
            );
        })
        .await;
    }
}
