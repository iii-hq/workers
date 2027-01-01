//! `approval::filesystem-access-watch` — the `post_call` hook handler
//! (spec-pr3-approval-gate.md § New function `approval::filesystem-access-watch`).
//! Watches `shell::*` / `coder::*` dispatch failures for a jail-scope
//! `filesystem_access_request` tail and, when one is found and nothing already excuses it,
//! converts the failure into a held `filesystem_access` pending approval so the
//! console can ask for filesystem access instead of surfacing a raw
//! rejection to the model.
//!
//! Observed with `on_error: "fail_open"` (where the pre_call gate is
//! `fail_closed`): a crashed or absent filesystem-access-watch must never turn an
//! already-decided function_result into a stuck call — the ladder's
//! default at every rung, on every failure mode, is `Continue` (deliver
//! the original error to the model unchanged, exactly as if filesystem-access-watch
//! were not observing at all).
//!
//! Ladder steps 1-4 (is_error / code / hint parse / workspace guard) are
//! pure and live in `crate::filesystem_access::extract_hint`; steps 5-8 need state +
//! harness RPCs and live here.

use super::Deps;
use crate::error::ApprovalError;
use crate::filesystem_access::{self, HintOutcome};
use crate::filesystem_access_state::{self, AttemptOutcome};
use crate::harness;
use crate::pending;
use crate::redact::redact;
use crate::types::{
    AccessRequest, HookCall, HookInput, HookOutput, PendingApprovalRecord, PendingKind, now_ms,
    validate_id,
};

pub async fn handle(deps: &Deps, input: HookInput) -> Result<HookOutput, ApprovalError> {
    match filesystem_access::extract_hint(&input) {
        HintOutcome::NoHint => Ok(HookOutput::Continue),
        HintOutcome::WorkspaceItself(hint) => {
            // A harness stamp hole, not something to prompt about — the
            // session's own workspace should never need a grant.
            tracing::error!(
                session_id = %input.session_id,
                turn_id = %input.turn_id,
                requested_root = %hint.requested_root,
                "filesystem-access-watch: workspace itself was rejected — harness stamp hole, not prompting"
            );
            Ok(HookOutput::Continue)
        }
        HintOutcome::Candidate(hint) => Ok(evaluate(deps, &input, hint).await),
    }
}

/// Steps 5-8. Any miss (including transport failures — this hook is
/// fail-open) resolves to `Continue`; the caller never sees a held call it
/// cannot explain.
async fn evaluate(deps: &Deps, input: &HookInput, hint: AccessRequest) -> HookOutput {
    let Some(mut call) = input.call.clone() else {
        return HookOutput::Continue;
    };
    if validate_id("session_id", &input.session_id).is_err()
        || validate_id("function_call_id", &call.id).is_err()
    {
        return HookOutput::Continue;
    }

    let iii = deps.iii.as_ref();

    // Read the held record first: a post_call that omits the namespace keeps
    // the one the user was shown, and steps 5-8 judge the call there.
    let held = pending::get(iii, &input.session_id, &call.id).await;
    if let Ok(Some(record)) = &held
        && record.turn_id == input.turn_id
        && record.function_id == call.function_id
    {
        call.namespace = call.namespace.take().or_else(|| record.namespace.clone());
        call.implicit_namespace = call
            .implicit_namespace
            .take()
            .or_else(|| record.implicit_namespace.clone());
    }

    // 5. Already granted: an existing durable grant covering `hint.requested_root`
    // means shell/coder still rejected it — a store/stamp skew, not
    // something a re-ask fixes. Deliver the error, don't loop. A harness
    // without this control plane (harness missing filesystem grant functions) also lands
    // here: fail-open, standing the watch down entirely.
    // A released call carries the folder it was given, in any namespace and for
    // any duration; `session` and `always` are stored only after it ran.
    let carries_it = call.arguments["fs_scope"]["grants"]
        .as_array()
        .is_some_and(|grants| {
            grants
                .iter()
                .filter_map(|grant| grant.as_str())
                .any(|root| filesystem_access::dir_contains(root, &hint.requested_root))
        });
    if carries_it {
        return HookOutput::Continue;
    }
    match harness::filesystem_grants(iii, &input.session_id).await {
        Ok(roots) => {
            // A stored grant is stamped only on calls in the implicit namespace, so in another
            // one this rejection is a real request. Its grant lasts one call.
            let in_implicit = call.namespace.is_none() || call.namespace == call.implicit_namespace;
            if in_implicit
                && roots
                    .iter()
                    .any(|root| filesystem_access::dir_contains(root, &hint.requested_root))
            {
                return HookOutput::Continue;
            }
        }
        Err(e) => {
            tracing::debug!(
                session_id = %input.session_id,
                error = %e,
                "filesystem-access-watch: harness::filesystem::grants unavailable; standing down"
            );
            return HookOutput::Continue;
        }
    }

    // 6. Denied memory: the user already said no to this root this session.
    let denied = filesystem_access_state::read_denied(iii, &input.session_id).await;
    if denied
        .iter()
        .any(|d| filesystem_access::dir_contains(d, &hint.requested_root))
    {
        return HookOutput::Continue;
    }

    // Idempotency: a redelivered post_call step re-holds the same call
    // without re-counting an attempt or re-emitting, like gate.rs's hold()
    // (which does not compare namespaces). This only applies when the existing record is a redelivery of
    // THIS SAME failure (its access_request matches `hint`); a record left
    // behind for a different failure (e.g. an orphan from a delete that
    // failed after resolve — see resolve.rs's "retry or purge will collect
    // it" path) must not be silently reused for a genuinely new root/path,
    // or the attempt cap (step 7) and the console never learn about it.
    // A post_call naming a namespace the record does not hold is not a
    // redelivery either: it goes the stale way, so a record held without
    // one (older harness) costs one extra attempt and pending_created, and
    // at the re-ask cap the watch stands down with the record gone.
    match held {
        Ok(Some(existing))
            if existing.access_request.as_ref() == Some(&hint)
                && (call.namespace.is_none() || existing.namespace == call.namespace)
                && (call.implicit_namespace.is_none()
                    || existing.implicit_namespace == call.implicit_namespace) =>
        {
            // A call the harness stamps no scope on (a session with no folder
            // of its own) can't carry the folder it was released with: held
            // here again, it would wait with no card. The model is told.
            return if call.arguments.get("fs_scope").is_some() {
                HookOutput::Hold
            } else {
                HookOutput::Continue
            };
        }
        // Only an allowed call asks for a folder: `approval::resolve` marks the
        // record approved before it releases the call.
        Ok(Some(existing)) if existing.kind == PendingKind::Function && !existing.approved => {
            tracing::warn!(
                session_id = %input.session_id,
                function_call_id = %call.id,
                "filesystem-access-watch: the call still waits for its own answer; keeping its record"
            );
            return HookOutput::Continue;
        }
        Ok(Some(existing))
            if existing.kind == PendingKind::Function
                && existing.turn_id == input.turn_id
                && existing.function_id == call.function_id =>
        {
            // The generic approval currently being resolved, marked approved,
            // is allowed to transition atomically into a filesystem approval
            // for the same call. Keeping it until put() avoids a blind gap in
            // the inbox.
            // Its namespace was taken above when this post_call omits it.
        }
        Ok(Some(_)) => {
            // A second failure of the same call took the namespace the user
            // was shown above when this post_call omits it.
            // Clear the stale record so the write below (step 8) is a clean
            // insert rather than racing `hold`'s own duplicate-write
            // detection, which would otherwise suppress the re-emit this
            // genuinely new failure needs.
            if let Err(e) = pending::delete_with_gate(iii, &input.session_id, &call.id).await {
                tracing::warn!(
                    session_id = %input.session_id,
                    function_call_id = %call.id,
                    error = %e,
                    "filesystem-access-watch: stale pending record cleanup failed; continuing (fail-open)"
                );
                return HookOutput::Continue;
            }
        }
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(
                session_id = %input.session_id,
                function_call_id = %call.id,
                error = %e,
                "filesystem-access-watch: pending record read failed; continuing (fail-open)"
            );
            return HookOutput::Continue;
        }
    }

    // 7. Attempt cap: increment BEFORE holding so a redelivery of the
    // eventual hold (above) never double-counts, but a genuinely new
    // failure for the same call (a different path this time) does.
    let cfg = deps.config().await;
    let bumped = filesystem_access_state::check_and_bump(
        iii,
        &input.session_id,
        &call.id,
        &input.turn_id,
        cfg.grant_reask_limit,
    )
    .await;
    match bumped {
        Ok(AttemptOutcome::Capped) => return HookOutput::Continue,
        Ok(AttemptOutcome::Allowed(_)) => {}
        Err(e) => {
            tracing::warn!(
                session_id = %input.session_id,
                function_call_id = %call.id,
                error = %e,
                "filesystem-access-watch: attempt-cap write failed; continuing (fail-open)"
            );
            return HookOutput::Continue;
        }
    }

    hold(deps, input, &call, hint).await
}

/// Step 8: write the pending record synchronously, THEN emit
/// `pending_created` fire-and-forget, THEN return hold — the exact same
/// ordering discipline as `gate::hold`.
async fn hold(deps: &Deps, input: &HookInput, call: &HookCall, hint: AccessRequest) -> HookOutput {
    let iii = deps.iii.as_ref();
    let (session_title, session_description, session_metadata) =
        super::gate::fetch_session_context(
            deps,
            &input.session_id,
            super::gate::SESSION_CONTEXT_BUDGET,
        )
        .await;

    let record = PendingApprovalRecord {
        session_id: input.session_id.clone(),
        turn_id: input.turn_id.clone(),
        function_call_id: call.id.clone(),
        function_id: call.function_id.clone(),
        namespace: call.namespace.clone(),
        implicit_namespace: call.implicit_namespace.clone(),
        arguments_excerpt: redact(&call.arguments),
        pending_at: now_ms(),
        session_title,
        session_description,
        session_metadata,
        depth: input.depth,
        assistant_excerpt: None,
        kind: PendingKind::FilesystemAccess,
        access_request: Some(hint),
        approved: false,
        arguments_complete: None,
        held_by: None,
        arguments: None,
        held_by_gate: None,
    };
    // An allow of a folder request issues no receipt.
    deps.held
        .forget(&record.session_id, &record.function_call_id);

    match pending::put(iii, &record).await {
        Err(e) => {
            tracing::warn!(
                session_id = %input.session_id,
                function_call_id = %call.id,
                error = %e,
                "filesystem-access-watch: pending record write failed; continuing (fail-open, mirrors gate's fail-closed-toward-delivery discipline)"
            );
            HookOutput::Continue
        }
        // put() may have replaced a record: the generic approval that
        // approval::resolve is still running, or one a concurrent duplicate
        // wrote. The new one is told either way, since an answer names its
        // `pending_at`.
        Ok(()) => {
            let sink = deps.sink.clone();
            tokio::spawn(async move {
                sink.pending_created(&record).await;
            });
            HookOutput::Hold
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::pending::PENDING_SCOPE;
    use crate::testkit::{
        BootOpts, SLOW_SESSION_ID, TestStack, log_snapshot, settle, state_get, state_set,
        with_stack,
    };

    fn jail_message(requested_root: &str) -> String {
        format!(
            "outside jail filesystem_access_request={{\"v\":1,\"requested_root\":\"{requested_root}\",\"attempted_path\":\"{requested_root}/x\",\"error_code\":\"S215\"}}"
        )
    }

    fn post_call_input(
        session_id: &str,
        call_id: &str,
        function_id: &str,
        is_error: bool,
        code: Option<&str>,
        message: &str,
        metadata: Option<serde_json::Value>,
    ) -> HookInput {
        let mut base = json!({
            "point": "post_call",
            "session_id": session_id,
            "turn_id": "t_1",
            "step": 3,
            "depth": 0,
            "call": { "id": call_id, "function_id": function_id,
                "arguments": { "path": "/x", "fs_scope": { "root": "/w" } } },
            "result": {
                "function_call_id": call_id,
                "function_id": function_id,
                "content": [{ "type": "text", "text": message }],
                "is_error": is_error,
                "details": { "error": code.map(|c| json!({ "code": c, "message": message })) },
            },
        });
        if let Some(metadata) = metadata {
            base["metadata"] = metadata;
        }
        serde_json::from_value(base).unwrap()
    }

    fn jail_input(session_id: &str, call_id: &str, requested_root: &str) -> HookInput {
        post_call_input(
            session_id,
            call_id,
            "shell::fs::read",
            true,
            Some("S215"),
            &jail_message(requested_root),
            None,
        )
    }

    /// Register the fakes `evaluate()` depends on beyond the standard
    /// testkit boot: `harness::filesystem::grants` (empty by default) and
    /// `harness::filesystem::grant`. Both log to `stack.harness_calls` under
    /// a `{"__fn": ...}` tag so a test can distinguish them from
    /// `harness::function::resolve` log entries if needed.
    fn register_workspace_fakes(stack: &TestStack, existing_roots: Vec<String>) {
        let iii = stack.iii.clone();
        let roots = existing_roots;
        iii.register_function(
            "harness::filesystem::grants",
            iii_sdk::RegisterFunction::new_async(move |_req: serde_json::Value| {
                let roots = roots.clone();
                async move { Ok::<_, iii_sdk::errors::Error>(json!({ "roots": roots })) }
            }),
        );
        let log = stack.harness_calls.clone();
        iii.register_function(
            "harness::filesystem::grant",
            iii_sdk::RegisterFunction::new_async(move |req: serde_json::Value| {
                let log = log.clone();
                async move {
                    crate::testkit::log_push(&log, req.clone());
                    let root = req.get("root").cloned().unwrap_or(serde_json::Value::Null);
                    Ok::<_, iii_sdk::errors::Error>(json!({
                        "session_id": req.get("session_id"),
                        "roots": [root],
                    }))
                }
            }),
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn non_error_result_continues() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let input = post_call_input(
                "s_1",
                "c_1",
                "shell::fs::read",
                false,
                Some("S215"),
                &jail_message("/a/b"),
                None,
            );
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn non_jail_scope_code_continues() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let input = post_call_input(
                "s_1",
                "c_1",
                "shell::exec",
                true,
                Some("S499"),
                &jail_message("/a/b"),
                None,
            );
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_hint_in_message_continues() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let input = post_call_input(
                "s_1",
                "c_1",
                "shell::exec",
                true,
                Some("S215"),
                "outside the jail",
                None,
            );
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn workspace_itself_continues() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let input = post_call_input(
                "s_1",
                "c_1",
                "shell::fs::read",
                true,
                Some("S215"),
                &jail_message("/ws/sub"),
                Some(json!({ "fs_scope": { "root": "/ws" } })),
            );
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn already_granted_continues() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec!["/a".to_string()]);
            let input = jail_input("s_1", "c_1", "/a/b");
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn no_harness_workspace_support_stands_down() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            // No `harness::filesystem::grants` fake registered at all — the
            // function simply doesn't exist.
            let input = jail_input("s_1", "c_1", "/a/b");
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn denied_memory_continues() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            state_set(
                &stack.iii,
                filesystem_access_state::DENIED_SCOPE,
                "s_1",
                json!(["/a/b"]),
            )
            .await;
            let input = jail_input("s_1", "c_1", "/a/b/c");
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn attempt_cap_continues_after_the_configured_limit() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let mut cfg = (*stack.config.read().await).as_ref().clone();
            cfg.grant_reask_limit = 1;
            crate::configuration::apply_config(&stack.config, cfg).await;

            // 1st attempt for c_1: allowed, holds.
            let out1 = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b"))
                .await
                .unwrap();
            assert_eq!(out1, HookOutput::Hold);

            // Resolve it away (deny) so the pending record no longer exists
            // and a 2nd genuinely-new failure for the SAME call is possible.
            crate::testkit::call(
                &stack.iii,
                "approval::resolve",
                json!({ "session_id": "s_1", "function_call_id": "c_1", "decision": "deny" }),
            )
            .await
            .unwrap();

            // 2nd attempt (a different path failing on the same call_id):
            // the cap (limit=1) is already met -> Continue.
            let out2 = handle(&stack.deps, jail_input("s_1", "c_1", "/c/d"))
                .await
                .unwrap();
            assert_eq!(out2, HookOutput::Continue);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn generic_approval_transitions_into_a_visible_filesystem_approval() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let generic = PendingApprovalRecord {
                session_id: "s_1".into(),
                turn_id: "t_1".into(),
                function_call_id: "c_1".into(),
                function_id: "shell::fs::read".into(),
                namespace: None,
                implicit_namespace: None,
                arguments_excerpt: json!({ "path": "/a/b" }),
                pending_at: 100,
                session_title: None,
                session_description: None,
                session_metadata: None,
                depth: 0,
                assistant_excerpt: None,
                kind: PendingKind::Function,
                access_request: None,
                approved: true,
                arguments_complete: None,
                held_by: None,
                arguments: None,
                held_by_gate: None,
            };
            state_set(
                &stack.iii,
                PENDING_SCOPE,
                "s_1/c_1",
                serde_json::to_value(generic).unwrap(),
            )
            .await;

            let out = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b"))
                .await
                .unwrap();
            assert_eq!(out, HookOutput::Hold);

            let current = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(current["kind"], json!("filesystem_access"));
            assert_eq!(current["access_request"]["requested_root"], json!("/a/b"));
            assert!(
                crate::testkit::wait_for(3_000, || { !log_snapshot(&stack.created).is_empty() })
                    .await
            );
            assert_eq!(
                log_snapshot(&stack.created)[0]["kind"],
                json!("filesystem_access")
            );
        })
        .await;
    }

    /// Stores the function record of `s_1/c_1` in `laptop`, already approved.
    async fn seed_laptop_generic(stack: &TestStack) {
        let generic = PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            function_call_id: "c_1".into(),
            function_id: "shell::fs::read".into(),
            namespace: Some("laptop".into()),
            implicit_namespace: Some("default".into()),
            arguments_excerpt: json!({ "path": "/a/b" }),
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
            kind: PendingKind::Function,
            access_request: None,
            approved: true,
            arguments_complete: None,
            held_by: None,
            arguments: None,
            held_by_gate: None,
        };
        state_set(
            &stack.iii,
            PENDING_SCOPE,
            "s_1/c_1",
            serde_json::to_value(generic).unwrap(),
        )
        .await;
    }

    /// The watch leaves the card of a call still waiting for its answer as it
    /// is, whether the failure names that call, another function or another turn.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_watch_leaves_a_waiting_calls_card_in_place() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            seed_laptop_generic(&stack).await;
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            held["approved"] = json!(false);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", held.clone()).await;

            let same_call = jail_input("s_1", "c_1", "/a/b");
            let mut other_function = same_call.clone();
            other_function.call.as_mut().unwrap().function_id = "shell::exec".into();
            let mut other_turn = same_call.clone();
            other_turn.turn_id = "t_2".into();
            for input in [same_call, other_function, other_turn] {
                let out = handle(&stack.deps, input.clone()).await;
                assert_eq!(out.unwrap(), HookOutput::Continue, "{input:?}");
                assert_eq!(
                    state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                    held,
                    "{input:?}"
                );
            }
            settle().await;
            assert!(log_snapshot(&stack.created).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn filesystem_approval_keeps_the_held_namespace_when_post_call_omits_it() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            seed_laptop_generic(&stack).await;

            let input = jail_input("s_1", "c_1", "/a/b");
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let current = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(current["kind"], json!("filesystem_access"));
            assert_eq!(current["namespace"], json!("laptop"));
            assert_eq!(current["implicit_namespace"], json!("default"));

            let always = crate::types::ResolveRequest {
                session_id: "s_1".into(),
                function_call_id: "c_1".into(),
                decision: crate::types::ResolveDecision::Allow,
                reason: None,
                access_duration: Some(crate::types::AccessDuration::Always),
                namespace: None,
                pending_at: None,
            };
            let out = crate::functions::resolve::handle(&stack.deps, always).await;
            assert!(
                matches!(out, Err(crate::error::ApprovalError::InvalidPayload(_))),
                "{out:?}"
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn filesystem_approval_for_a_call_in_another_namespace_needs_the_namespace_echo() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            seed_laptop_generic(&stack).await;

            let mut input = jail_input("s_1", "c_1", "/a/b");
            let call = input.call.as_mut().unwrap();
            call.namespace = Some("laptop".into());
            call.implicit_namespace = Some("default".into());
            assert_eq!(handle(&stack.deps, input).await.unwrap(), HookOutput::Hold);
            let current = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(current["kind"], json!("filesystem_access"));
            assert_eq!(current["namespace"], json!("laptop"));
            assert_eq!(current["implicit_namespace"], json!("default"));

            let allow = |namespace: Option<&str>| crate::types::ResolveRequest {
                session_id: "s_1".into(),
                function_call_id: "c_1".into(),
                decision: crate::types::ResolveDecision::Allow,
                reason: None,
                access_duration: None,
                namespace: namespace.map(str::to_string),
                pending_at: None,
            };
            let old = crate::functions::resolve::handle(&stack.deps, allow(None)).await;
            assert!(
                matches!(old, Err(crate::error::ApprovalError::InvalidPayload(_))),
                "{old:?}"
            );
            assert!(
                crate::functions::resolve::handle(&stack.deps, allow(Some("laptop")))
                    .await
                    .unwrap()
                    .resolved
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn happy_path_holds_a_filesystem_access_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let out = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b"))
                .await
                .unwrap();
            assert_eq!(out, HookOutput::Hold);

            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["kind"], json!("filesystem_access"));
            assert_eq!(record["access_request"]["requested_root"], json!("/a/b"));
            assert_eq!(record["access_request"]["error_code"], json!("S215"));
            assert_eq!(record["function_id"], json!("shell::fs::read"));

            assert!(
                crate::testkit::wait_for(3_000, || { !log_snapshot(&stack.created).is_empty() })
                    .await
            );
            let created = log_snapshot(&stack.created);
            assert_eq!(created[0]["kind"], json!("filesystem_access"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn duplicate_post_call_delivery_is_a_noop_on_the_existing_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let out1 = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b"))
                .await
                .unwrap();
            assert_eq!(out1, HookOutput::Hold);
            let before = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;

            let out2 = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b"))
                .await
                .unwrap();
            assert_eq!(out2, HookOutput::Hold);
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                before
            );

            settle().await;
            assert_eq!(log_snapshot(&stack.created).len(), 1);
        })
        .await;
    }

    /// A session with no folder of its own stamps no scope on its calls, so
    /// the released call never carries the folder and is refused again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_released_call_that_cannot_carry_the_folder_is_not_held_again() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let mut input = jail_input("s_1", "c_1", "/a/b");
            input.call.as_mut().unwrap().arguments = json!({ "path": "/x" });
            let asked = handle(&stack.deps, input.clone()).await.unwrap();
            assert_eq!(asked, HookOutput::Hold);
            let released = handle(&stack.deps, input).await.unwrap();
            assert_eq!(released, HookOutput::Continue);
        })
        .await;
    }

    /// `session` and `always` are stored after the released call ran, so what
    /// says that the folder was given is the call itself, whatever the duration.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_released_call_that_carries_the_folder_is_not_held_again() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let asked = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b")).await;
            assert_eq!(asked.unwrap(), HookOutput::Hold);

            let released = |refused: &str| {
                let mut input = jail_input("s_1", "c_1", refused);
                input.call.as_mut().unwrap().arguments["fs_scope"]["grants"] = json!(["/a/b"]);
                input
            };
            for refused in ["/a/b", "/a/b/c"] {
                let again = handle(&stack.deps, released(refused)).await;
                assert_eq!(again.unwrap(), HookOutput::Continue, "{refused}");
            }
            // A folder the call was not given is still asked for.
            let other = handle(&stack.deps, released("/c/d")).await;
            assert_eq!(other.unwrap(), HookOutput::Hold);
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(held["access_request"]["requested_root"], json!("/c/d"));
        })
        .await;
    }

    /// Two copies of one step at once: whoever writes last is held, so people
    /// are told about that record and answer with its `pending_at`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_hold_written_over_another_is_told() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            // The session read keeps this copy between its check and its write.
            let deps = stack.deps.clone();
            let late = tokio::spawn(async move {
                handle(&deps, jail_input(SLOW_SESSION_ID, "c_1", "/a/b")).await
            });
            tokio::time::sleep(crate::functions::gate::SESSION_CONTEXT_BUDGET / 2).await;
            let key = format!("{SLOW_SESSION_ID}/c_1");
            state_set(
                &stack.iii,
                PENDING_SCOPE,
                &key,
                json!({
                    "session_id": SLOW_SESSION_ID,
                    "turn_id": "t_1",
                    "function_call_id": "c_1",
                    "function_id": "shell::fs::read",
                    "kind": "filesystem_access",
                    "arguments_excerpt": {},
                    "pending_at": 100,
                    "depth": 0,
                }),
            )
            .await;

            assert_eq!(late.await.unwrap().unwrap(), HookOutput::Hold);
            let held = state_get(&stack.iii, PENDING_SCOPE, &key).await;
            assert_ne!(held["pending_at"], json!(100));
            settle().await;
            let created = log_snapshot(&stack.created);
            assert_eq!(created.len(), 1, "{created:?}");
            assert_eq!(created[0]["pending_at"], held["pending_at"]);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stale_record_for_a_different_dir_is_replaced_not_reused() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);

            // A prior hold for c_1 on /a/b left an orphaned record behind
            // (simulating a resolve whose delete-after-resolve failed —
            // resolve.rs's "retry or purge will collect it" path).
            let out1 = handle(&stack.deps, jail_input("s_1", "c_1", "/a/b"))
                .await
                .unwrap();
            assert_eq!(out1, HookOutput::Hold);
            settle().await;
            assert_eq!(log_snapshot(&stack.created).len(), 1);

            // The same call_id now fails again on a genuinely different
            // path. The stale /a/b record must not be reused as-is: the
            // new failure gets its own record, attempt count, and emission.
            let out2 = handle(&stack.deps, jail_input("s_1", "c_1", "/c/d"))
                .await
                .unwrap();
            assert_eq!(out2, HookOutput::Hold);

            let record = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(record["access_request"]["requested_root"], json!("/c/d"));

            settle().await;
            let created = log_snapshot(&stack.created);
            assert_eq!(
                created.len(),
                2,
                "the new root gets its own pending_created"
            );
            assert_eq!(
                created[1]["access_request"]["requested_root"],
                json!("/c/d")
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stale_filesystem_record_keeps_the_held_namespace_for_another_dir() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);

            let mut first = jail_input("s_1", "c_1", "/a/b");
            let call = first.call.as_mut().unwrap();
            call.namespace = Some("laptop".into());
            call.implicit_namespace = Some("default".into());
            assert_eq!(handle(&stack.deps, first).await.unwrap(), HookOutput::Hold);

            let out = handle(&stack.deps, jail_input("s_1", "c_1", "/c/d"))
                .await
                .unwrap();
            assert_eq!(out, HookOutput::Hold);
            let current = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(current["access_request"]["requested_root"], json!("/c/d"));
            assert_eq!(current["namespace"], json!("laptop"));
            assert_eq!(current["implicit_namespace"], json!("default"));

            let always = crate::types::ResolveRequest {
                session_id: "s_1".into(),
                function_call_id: "c_1".into(),
                decision: crate::types::ResolveDecision::Allow,
                reason: None,
                access_duration: Some(crate::types::AccessDuration::Always),
                namespace: None,
                pending_at: None,
            };
            let out = crate::functions::resolve::handle(&stack.deps, always).await;
            assert!(
                matches!(out, Err(crate::error::ApprovalError::InvalidPayload(_))),
                "{out:?}"
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_namespace_the_post_call_carries_wins_over_the_held_one() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let carries_laptop = |call_id: &str, root: &str| {
                let mut input = jail_input("s_1", call_id, root);
                let call = input.call.as_mut().unwrap();
                call.namespace = Some("laptop".into());
                call.implicit_namespace = Some("default".into());
                input
            };
            let always_without_echo = |call_id: &str| crate::types::ResolveRequest {
                session_id: "s_1".into(),
                function_call_id: call_id.into(),
                decision: crate::types::ResolveDecision::Allow,
                reason: None,
                access_duration: Some(crate::types::AccessDuration::Always),
                namespace: None,
                pending_at: None,
            };

            // Generic-record arm: held for (default, default).
            seed_laptop_generic(&stack).await;
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            held["namespace"] = json!("default");
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", held).await;
            let out = handle(&stack.deps, carries_laptop("c_1", "/a/b")).await;
            assert_eq!(out.unwrap(), HookOutput::Hold);

            // Stale-record arm: a first failure held for (default, default).
            let mut first = jail_input("s_1", "c_2", "/a/b");
            let call = first.call.as_mut().unwrap();
            call.namespace = Some("default".into());
            call.implicit_namespace = Some("default".into());
            assert_eq!(handle(&stack.deps, first).await.unwrap(), HookOutput::Hold);
            let out = handle(&stack.deps, carries_laptop("c_2", "/c/d")).await;
            assert_eq!(out.unwrap(), HookOutput::Hold);

            // Same-hint arm: the same root held for (default, default).
            let mut first = jail_input("s_1", "c_3", "/a/b");
            let call = first.call.as_mut().unwrap();
            call.namespace = Some("default".into());
            call.implicit_namespace = Some("default".into());
            assert_eq!(handle(&stack.deps, first).await.unwrap(), HookOutput::Hold);
            let out = handle(&stack.deps, carries_laptop("c_3", "/a/b")).await;
            assert_eq!(out.unwrap(), HookOutput::Hold);

            // Same-hint arm, implicit half: held local for (laptop, laptop),
            // redelivered by a harness whose own namespace is now `default`.
            let mut first = jail_input("s_1", "c_4", "/a/b");
            let call = first.call.as_mut().unwrap();
            call.namespace = Some("laptop".into());
            call.implicit_namespace = Some("laptop".into());
            assert_eq!(handle(&stack.deps, first).await.unwrap(), HookOutput::Hold);
            let out = handle(&stack.deps, carries_laptop("c_4", "/a/b")).await;
            assert_eq!(out.unwrap(), HookOutput::Hold);

            for call_id in ["c_1", "c_2", "c_3", "c_4"] {
                let key = format!("s_1/{call_id}");
                let current = state_get(&stack.iii, PENDING_SCOPE, &key).await;
                assert_eq!(current["kind"], json!("filesystem_access"), "{call_id}");
                assert_eq!(current["namespace"], json!("laptop"), "{call_id}");
                assert_eq!(current["implicit_namespace"], json!("default"), "{call_id}");
                let out =
                    crate::functions::resolve::handle(&stack.deps, always_without_echo(call_id))
                        .await;
                assert!(
                    matches!(out, Err(crate::error::ApprovalError::InvalidPayload(_))),
                    "{call_id}: {out:?}"
                );
            }
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stored_grant_does_not_silence_a_folder_request_from_another_namespace() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec!["/work".to_string()]);
            let in_namespace = |call_id: &str, namespace: &str| {
                let mut input = jail_input("s_1", call_id, "/work/x");
                let call = input.call.as_mut().unwrap();
                call.namespace = Some(namespace.into());
                call.implicit_namespace = Some("default".into());
                input
            };

            let out = handle(&stack.deps, in_namespace("c_1", "zz-a")).await;
            assert_eq!(out.unwrap(), HookOutput::Hold);
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(held["kind"], json!("filesystem_access"));
            assert_eq!(held["namespace"], json!("zz-a"));

            let out = handle(&stack.deps, in_namespace("c_2", "default")).await;
            assert_eq!(out.unwrap(), HookOutput::Continue);
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_2")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stored_grant_does_not_silence_a_held_call_from_another_namespace() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec!["/work".to_string()]);
            // Held for laptop by an approval prompt; the post_call names no namespace.
            seed_laptop_generic(&stack).await;
            let out = handle(&stack.deps, jail_input("s_1", "c_1", "/work/x")).await;
            assert_eq!(out.unwrap(), HookOutput::Hold);
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            assert_eq!(held["kind"], json!("filesystem_access"));
            assert_eq!(held["namespace"], json!("laptop"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn invalid_ids_fail_open_to_continue() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_workspace_fakes(&stack, vec![]);
            let input: HookInput = serde_json::from_value(json!({
                "point": "post_call",
                "session_id": "s/1",
                "turn_id": "t_1",
                "call": { "id": "c_1", "function_id": "shell::fs::read", "arguments": {} },
                "result": {
                    "function_call_id": "c_1",
                    "function_id": "shell::fs::read",
                    "is_error": true,
                    "content": [],
                    "details": { "error": { "code": "S215", "message": jail_message("/a/b") } },
                },
            }))
            .unwrap();
            assert_eq!(
                handle(&stack.deps, input).await.unwrap(),
                HookOutput::Continue
            );
        })
        .await;
    }
}
