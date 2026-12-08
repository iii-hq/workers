//! `approval::gate` — the `pre_call` hook (approval-gate.md § The
//! approval::gate hook). Maps `HookInput` → `HookOutput`. Never errors:
//! every failure mode resolves to a fail-closed `deny` so a confused
//! harness cannot interpret an exception as anything but denial (its
//! `on_error: fail_closed` would do the same).
//!
//! Runs inside the harness's at-least-once steps and is idempotent: a
//! redelivered step re-runs the gate for the same `function_call_id`; the
//! pending-record write is keyed on it, so a duplicate hold is a no-op on the
//! existing record (and emits no second `pending_created`). With a policy
//! configured, a call that already has a pending record holds again before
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
//! still deny, as do a policy's deny and a policy that cannot answer).

use super::Deps;
use crate::decision;
use crate::denial::{
    floor_guard_envelope, gate_unavailable_envelope, human_only_denial, never_deny_envelope,
    permissions_deny_envelope, policy_deny_envelope, policy_unavailable_envelope,
};
use crate::error::ApprovalError;
use crate::ladder::{self, Asker, CallView, Denial, Outcome};
use crate::pending;
use crate::redact::redact;
use crate::session;
use crate::settings;
use crate::types::{
    HookCall, HookInput, HookOutput, JsonMap, PendingApprovalRecord, PendingKind, now_ms,
    validate_id,
};

pub async fn handle(deps: &Deps, input: HookInput) -> Result<HookOutput, ApprovalError> {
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

    // With a policy configured, a redelivered step for a call already held
    // holds again before the ladder can ask the policy a second time. Without
    // one the ladder re-runs, as it always has, so a call a person has since
    // allowed (mode `full`, an inline rule) goes through. A call a person
    // approved walks the ladder, so a deny still denies, and `hold` lets it
    // through. A failed read denies: the call may be waiting for a person
    // already, and asking the policy again could let it through. The floor's
    // denials come first, so a call added to `never` after it was held is
    // denied; with both floor lists empty there are none.
    let view = CallView {
        session_id: &input.session_id,
        function_id: &call.function_id,
        namespace: call.namespace.as_deref(),
        implicit_namespace: call.implicit_namespace.as_deref(),
        arguments: &call.arguments,
    };
    if cfg.policy.is_some() {
        if let Some(denial) = ladder::floor_denial(&cfg, &view) {
            return Ok(deny(&denial_reason(&call, denial)));
        }
        match pending::get(deps.iii.as_ref(), &input.session_id, &call.id).await {
            Ok(Some(existing)) if approves(&existing, &call, &input.turn_id) => {}
            Ok(Some(_existing)) => return Ok(HookOutput::Hold),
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
    match ladder::decide(&cfg, &effective, &view, deps.iii.as_ref(), Asker::Gate).await {
        Outcome::Allow => Ok(HookOutput::Continue),
        Outcome::Deny(denial) => Ok(deny(&denial_reason(&call, denial))),
        Outcome::Hold(_) => Ok(hold(deps, &input, &call).await),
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
                "approval-gate cannot read its never / always_ask lists ({error}), so {} is denied.",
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

/// The hold path. The pending record is written **synchronously, before
/// the hook returns hold** — a held call must never be invisible to the
/// inbox. Write failure → fail-closed deny, never hold blind.
/// `pending_created` emits asynchronously after the record is written —
/// the notification call never blocks the hook hot path.
///
/// Holds never expire: the hook returns `{ decision: "hold" }` with no
/// timeout. A held call stays held until a human resolves it or turn/session
/// cleanup collects it.
async fn hold(deps: &Deps, input: &HookInput, call: &HookCall) -> HookOutput {
    let iii = deps.iii.as_ref();

    // Idempotency backstop: a duplicate that raced past the check in
    // `handle` re-holds the same call, unless a person already approved it
    // and its resume reaches this gate again.
    match pending::get(iii, &input.session_id, &call.id).await {
        Ok(Some(existing)) if approves(&existing, call, &input.turn_id) => {
            return HookOutput::Continue;
        }
        Ok(Some(_existing)) => {
            return HookOutput::Hold;
        }
        Ok(None) => {}
        Err(e) => {
            let envelope = gate_unavailable_envelope(
                &call.function_id,
                &format!("pending record read failed: {e}"),
            );
            return deny(&envelope.reason);
        }
    }

    let (session_title, session_description, session_metadata) =
        fetch_session_context(deps, &input.session_id).await;

    let pending_at = now_ms();
    let record = PendingApprovalRecord {
        session_id: input.session_id.clone(),
        turn_id: input.turn_id.clone(),
        function_call_id: call.id.clone(),
        function_id: call.function_id.clone(),
        namespace: call.namespace.clone(),
        implicit_namespace: call.implicit_namespace.clone(),
        arguments_excerpt: redact(&call.arguments),
        pending_at,
        session_title,
        session_description,
        session_metadata,
        depth: input.depth,
        assistant_excerpt: None,
        kind: PendingKind::Function,
        access_request: None,
        approved: false,
    };

    match pending::put(iii, &record).await {
        Err(e) => {
            let envelope = gate_unavailable_envelope(
                &call.function_id,
                &format!("pending record write failed: {e}"),
            );
            deny(&envelope.reason)
        }
        // Lost a write race with a concurrent duplicate hold: the first
        // writer's record (and emission) stands.
        Ok(Some(_prior)) => HookOutput::Hold,
        Ok(None) => {
            let sink = deps.sink.clone();
            tokio::spawn(async move {
                sink.pending_created(&record).await;
            });
            HookOutput::Hold
        }
    }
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
const SESSION_CONTEXT_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);

/// Best-effort `session::get` under [`SESSION_CONTEXT_BUDGET`] — fields are
/// omitted on any failure (session-manager absent, timeout, unknown session).
/// Shared with `filesystem_access_watch` (the same soft-fetch, so the console
/// card has the same session context for both pending-record kinds).
pub(super) async fn fetch_session_context(
    deps: &Deps,
    session_id: &str,
) -> (Option<String>, Option<String>, Option<JsonMap>) {
    // The SDK's own timer is the one meant to fire, so it drops its waiting
    // reply; this one is the backstop, a little later.
    let reply = tokio::time::timeout(
        SESSION_CONTEXT_BUDGET + std::time::Duration::from_millis(250),
        session::get(deps.iii.as_ref(), session_id, SESSION_CONTEXT_BUDGET),
    )
    .await;
    let Ok(Ok(reply)) = reply else {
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
            arguments_excerpt: json!({ "cmd": "ls" }),
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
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
    #[tokio::test(flavor = "multi_thread")]
    async fn the_policy_function_decides_calls_no_rule_matched() {
        with_stack(BootOpts::with_rules(vec![json!("state::get")]), |stack| async move {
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

    #[tokio::test(flavor = "multi_thread")]
    async fn gate_ignores_an_approved_filesystem_access_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let access = held_record("shell::run", None, PendingKind::FilesystemAccess, true);
            seed_held(&stack.iii, &access).await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Hold
            );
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
    /// call a person approved: it walks the ladder, so a policy deny still
    /// denies it and anything else lets it through.
    #[tokio::test(flavor = "multi_thread")]
    async fn with_a_policy_an_approved_call_walks_the_ladder() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            stack.iii.register_function(
                "test-policy::approved",
                iii_sdk::RegisterFunction::new_async(|req: serde_json::Value| async move {
                    let reply = match req["function_id"].as_str() {
                        Some("mail::delete") => json!({ "decision": "deny", "rule_id": "no_delete" }),
                        _ => json!({ "decision": "needs_approval" }),
                    };
                    Ok::<_, iii_sdk::errors::Error>(reply)
                }),
            );
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                rules: Vec::new(),
                policy: Some(crate::config::PolicyConfig {
                    function_id: "test-policy::approved".into(),
                    timeout_ms: 2_000,
                }),
                ..crate::config::WorkerConfig::default()
            });
            seed_held(&stack.iii, &approved_call()).await;
            assert_eq!(
                handle(&stack.deps, hook_input("shell::run")).await.unwrap(),
                HookOutput::Continue
            );
            let delete = held_record("mail::delete", None, PendingKind::Function, true);
            seed_held(&stack.iii, &delete).await;
            let HookOutput::Deny { reason } =
                handle(&stack.deps, hook_input("mail::delete")).await.unwrap()
            else {
                panic!("expected deny");
            };
            assert!(reason.contains("no_delete"), "{reason}");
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
            assert_eq!(row["metadata"], json!({ "call_namespace": true }));
        })
        .await;
    }
}
