//! Engine-backed integration suite — the worker's production surface
//! registered against a real iii engine.

use serde_json::json;

use approval_gate::testkit::{
    BootOpts, NO_PROJECT_SESSION_ID, PROJECT_SESSION_ID, TestStack, call, hook_input, log_snapshot,
    settle, wait_for, with_stack,
};
use approval_gate::types::PermissionMode;

#[tokio::test(flavor = "multi_thread")]
async fn hold_writes_record_emits_once_and_is_idempotent() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;

        let out = call(
            iii,
            "approval::gate",
            hook_input("s_1", "c_1", "shell::run"),
        )
        .await
        .expect("gate call");
        assert_eq!(out["decision"], json!("hold"));
        assert!(out.get("pending_timeout_ms").is_none());

        let record = call(
            iii,
            "state::get",
            json!({ "scope": "approval_pending", "key": "s_1/c_1" }),
        )
        .await
        .expect("state get");
        assert_eq!(record["function_id"], json!("shell::run"));
        assert_eq!(record["arguments_excerpt"]["api_key"], json!("<redacted>"));
        assert_eq!(
            record["words"],
            json!(r#"Call shell::run with `{"api_key":"<redacted>","cmd":"ls"}`"#)
        );
        assert_eq!(record["session_title"], json!("Integration session"));

        let again = call(
            iii,
            "approval::gate",
            hook_input("s_1", "c_1", "shell::run"),
        )
        .await
        .expect("gate call");
        assert_eq!(again["decision"], json!("hold"));

        assert!(
            wait_for(3_000, || !log_snapshot(&stack.created).is_empty()).await,
            "approval::on-pending-created should reach the observing recorder"
        );
        settle().await;
        assert_eq!(log_snapshot(&stack.created).len(), 1);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_allow_releases_and_deny_delivers_through_the_fake_harness() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;

        for cid in ["c_allow", "c_deny"] {
            let out = call(iii, "approval::gate", hook_input("s_1", cid, "shell::run"))
                .await
                .unwrap();
            assert_eq!(out["decision"], json!("hold"));
            assert!(out.get("pending_timeout_ms").is_none());
        }

        let res = call(
            iii,
            "approval::resolve",
            json!({ "session_id": "s_1", "function_call_id": "c_allow", "decision": "allow" }),
        )
        .await
        .unwrap();
        assert_eq!(res["resolved"], json!(true));

        let res = call(
            iii,
            "approval::resolve",
            json!({
                "session_id": "s_1",
                "function_call_id": "c_deny",
                "decision": "deny",
                "reason": "not on prod"
            }),
        )
        .await
        .unwrap();
        assert_eq!(res["resolved"], json!(true));

        let harness = log_snapshot(&stack.harness_calls);
        assert_eq!(harness.len(), 2);
        assert_eq!(harness[0]["action"], json!("execute"));
        assert_eq!(harness[1]["action"], json!("deliver"));
        assert_eq!(harness[1]["details"]["denied_by"], json!("user"));

        let listed = call(iii, "approval::list-pending", json!({}))
            .await
            .unwrap();
        assert_eq!(listed["pending"].as_array().unwrap().len(), 0);

        assert!(
            wait_for(3_000, || log_snapshot(&stack.resolved).len() >= 2).await,
            "approval::on-pending-resolved should reach the observing recorder"
        );
        settle().await;
        assert_eq!(log_snapshot(&stack.resolved).len(), 2);
    })
    .await;
}

/// The configuration worker refuses a `null` entry through
/// `configuration::set`, and the floor stays. A `null` that reaches the entry
/// another way (its files) is covered by `configuration`'s unit tests.
#[tokio::test(flavor = "multi_thread")]
async fn a_null_set_is_refused_and_the_floor_stays() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;
        call(
            iii,
            "configuration::set",
            json!({ "id": "approval-gate", "value": { "never": ["secrets::*"] } }),
        )
        .await
        .expect("configuration set");
        assert!(
            wait_for(5_000, || {
                stack
                    .config
                    .try_read()
                    .map(|cfg| cfg.never == vec!["secrets::*".to_string()])
                    .unwrap_or(false)
            })
            .await,
            "the floor should load"
        );
        let nulled = call(
            iii,
            "configuration::set",
            json!({ "id": "approval-gate", "value": null }),
        )
        .await;
        assert!(nulled.is_err(), "{nulled:?}");
        settle().await;
        assert_eq!(
            stack.config.read().await.never,
            vec!["secrets::*".to_string()]
        );
        let out = call(
            iii,
            "approval::gate",
            hook_input("s_9", "c_9", "secrets::get"),
        )
        .await
        .unwrap();
        assert_eq!(out["decision"], json!("deny"));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_set_reloads_defaults_reactively() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;

        let out = call(
            iii,
            "approval::gate",
            hook_input("s_2", "c_1", "shell::run"),
        )
        .await
        .unwrap();
        assert_eq!(out["decision"], json!("hold"));
        assert!(out.get("pending_timeout_ms").is_none());

        call(
            iii,
            "configuration::set",
            json!({ "id": "approval-gate", "value": { "default_mode": "full" } }),
        )
        .await
        .expect("configuration set");

        assert!(
            wait_for(5_000, || {
                stack
                    .config
                    .try_read()
                    .map(|cfg| cfg.default_mode == PermissionMode::Full)
                    .unwrap_or(false)
            })
            .await,
            "config should reload reactively"
        );

        let out = call(
            iii,
            "approval::gate",
            hook_input("s_3", "c_2", "shell::run"),
        )
        .await
        .unwrap();
        assert_eq!(out["decision"], json!("continue"));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_are_lazily_seeded_against_real_state() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;
        let before = call(
            iii,
            "approval::get-settings",
            json!({ "session_id": "s_lazy" }),
        )
        .await
        .unwrap();
        assert_eq!(before["source"], json!("defaults"));

        call(
            iii,
            "approval::approve-always",
            json!({ "session_id": "s_lazy", "function_id": "shell::run" }),
        )
        .await
        .unwrap();

        let after = call(
            iii,
            "approval::get-settings",
            json!({ "session_id": "s_lazy" }),
        )
        .await
        .unwrap();
        assert_eq!(after["source"], json!("stored"));

        let out = call(
            iii,
            "approval::gate",
            hook_input("s_lazy", "c_1", "shell::run"),
        )
        .await
        .unwrap();
        assert_eq!(out["decision"], json!("continue"));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn human_only_targets_are_denied_through_the_full_stack() {
    with_stack(BootOpts::allow(), |stack| async move {
        let out = call(
            &stack.iii,
            "approval::gate",
            hook_input("s_1", "c_1", "approval::set-mode"),
        )
        .await
        .unwrap();
        assert_eq!(out["decision"], json!("deny"));
    })
    .await;
}

/// What the gate answers to a read of `path` with the folder the harness
/// stamps on it, and whether the call waits in the inbox.
async fn read_of(stack: &TestStack, session_id: &str, path: &str) -> (String, bool) {
    let call_id = format!("c_{}", path.replace(['/', '.'], "_"));
    let mut input = hook_input(session_id, &call_id, "coder::read-file");
    input["call"]["arguments"] = json!({
        "path": path,
        "fs_scope": { "root": "/work/site", "grants": [], "boundary": "workspace" }
    });
    let out = call(&stack.iii, "approval::gate", input).await.unwrap();
    let record = call(
        &stack.iii,
        "state::get",
        json!({ "scope": "approval_pending", "key": format!("{session_id}/{call_id}") }),
    )
    .await
    .unwrap();
    let decision = out["decision"].as_str().unwrap().to_string();
    (decision, !record.is_null())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_of_the_projects_own_file_does_not_ask() {
    let passes = ("continue".to_string(), false);
    let asks = ("hold".to_string(), true);
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let read = |session, path| read_of(&stack, session, path);
        assert_eq!(read(PROJECT_SESSION_ID, "README.md").await, passes);
        // A secret, iii's own settings and what is outside the folder ask.
        for path in [".env", "config/llm-router.yaml", "/work/other/README.md"] {
            assert_eq!(read(PROJECT_SESSION_ID, path).await, asks, "{path}");
        }
        // With no project the folder is iii's own, which nobody chose.
        for session in ["s_1", NO_PROJECT_SESSION_ID] {
            assert_eq!(read(session, "README.md").await, asks, "{session}");
        }
        // The deployment's own word stands: here, to be asked about reads.
        let mut cfg = stack.config.read().await.as_ref().clone();
        cfg.always_ask = vec!["coder::read-file".into()];
        *stack.config.write().await = cfg.into();
        assert_eq!(read(PROJECT_SESSION_ID, "docs/a.md").await, asks);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_that_denies_reads_denies_the_projects_own_too() {
    with_stack(
        BootOpts::deny_function("coder::read-file"),
        |stack| async move {
            let (decision, held) = read_of(&stack, PROJECT_SESSION_ID, "README.md").await;
            assert_eq!((decision.as_str(), held), ("deny", false));
        },
    )
    .await;
}
