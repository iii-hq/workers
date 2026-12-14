//! `approval::gate` — the `pre_call` hook (approval-gate.md § The
//! approval::gate hook). Maps `HookInput` → `HookOutput`. Never errors:
//! every failure mode resolves to a fail-closed `deny` so a confused
//! harness cannot interpret an exception as anything but denial (its
//! `on_error: fail_closed` would do the same).
//!
//! Runs inside the harness's at-least-once steps and is idempotent: a
//! redelivered step re-runs the gate for the same `function_call_id`;
//! the pending-record write is keyed on it, so a duplicate hold is a
//! no-op on the existing record (and emits no second `pending_created`).
//!
//! A call a person approved passes: while `approval::resolve` resumes it,
//! its `function` record is marked approved, and a later binding of this
//! gate on the same function id and namespace in the same turn answers
//! `continue` (after the
//! human-only, id and deny-rule checks, which still deny).

use super::Deps;
use crate::decision;
use crate::denial::{gate_unavailable_envelope, human_only_denial, permissions_deny_envelope};
use crate::error::ApprovalError;
use crate::pending;
use crate::permissions::Decision;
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
    let stored = settings::read_tolerant(deps.iii.as_ref(), &input.session_id).await;
    let (effective, _) = settings::effective(stored, &cfg);

    // A sub-agent in another harness (chat-harnesses H32): its agent runs
    // with the person's own permissions there, so the person approves each
    // one, in every mode and whatever the trust lists or an allow rule say.
    // A deny rule still denies it.
    if decision::is_foreign_spawn(&call.function_id, &call.arguments) {
        if let Decision::Deny {
            rule_id,
            matched_constraint,
        } = cfg.permissions().check_call(
            call.namespace.as_deref(),
            call.implicit_namespace.as_deref(),
            &call.function_id,
            &call.arguments,
            effective.mode,
        ) {
            let envelope = permissions_deny_envelope(
                &call.function_id,
                &rule_id,
                matched_constraint,
                &call.arguments,
            );
            return Ok(deny(&envelope.reason));
        }
        return Ok(hold(deps, &input, &call).await);
    }

    // 3-5. Mode / allow-list short-circuits.
    if decision::pre_policy_allow(
        &effective,
        call.namespace.as_deref(),
        call.implicit_namespace.as_deref(),
        &call.function_id,
    ) {
        return Ok(HookOutput::Continue);
    }

    // 6. Config rules fallback — evaluate the inline permission rules
    //    (first match wins; no match → hold for human approval).
    match cfg.permissions().check_call(
        call.namespace.as_deref(),
        call.implicit_namespace.as_deref(),
        &call.function_id,
        &call.arguments,
        effective.mode,
    ) {
        Decision::Allow { .. } => Ok(HookOutput::Continue),
        Decision::Deny {
            rule_id,
            matched_constraint,
        } => {
            let envelope = permissions_deny_envelope(
                &call.function_id,
                &rule_id,
                matched_constraint,
                &call.arguments,
            );
            Ok(deny(&envelope.reason))
        }
        Decision::NeedsApproval => Ok(hold(deps, &input, &call).await),
    }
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

    // Idempotency: a redelivered step re-holds the same call, unless a
    // person already approved it and its resume reaches this gate again.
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

/// Best-effort `session::get` — fields are omitted on any failure
/// (session-manager absent, timeout, unknown session). Shared with
/// `filesystem_access_watch` (the same soft-fetch, so the console card has the same
/// session context for both pending-record kinds).
pub(super) async fn fetch_session_context(
    deps: &Deps,
    session_id: &str,
) -> (Option<String>, Option<String>, Option<JsonMap>) {
    let reply = session::get(deps.iii.as_ref(), session_id).await;
    let Ok(reply) = reply else {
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
    use crate::pending::PENDING_SCOPE;
    use crate::settings::SETTINGS_SCOPE;
    use crate::testkit::{
        BootOpts, hook_input as test_hook_input, log_snapshot, settle, state_get, state_set,
        with_stack,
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
