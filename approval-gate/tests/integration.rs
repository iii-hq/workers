//! Engine-backed integration suite — the worker's production surface
//! registered against a real iii engine.

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, register_worker};
use serde_json::json;

use approval_gate::testkit::{
    BootOpts, call, hook_input, log_snapshot, settle, wait_for, with_stack,
};
use approval_gate::types::PermissionMode;

#[tokio::test(flavor = "multi_thread")]
async fn hold_writes_record_emits_once_and_is_idempotent() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;

        let mut held = hook_input("s_1", "c_1", "shell::run");
        held["call"]["arguments"]["clientSecret"] = json!("cs_live_secret");
        held["call"]["arguments"]["headers"] = json!({ "x-api-key": "hk_live_secret" });
        let out = call(iii, "approval::gate", held).await.expect("gate call");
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
        assert_eq!(
            record["arguments_excerpt"],
            json!({
                "cmd": "ls",
                "api_key": "<redacted>",
                "clientSecret": "<redacted>",
                "headers": { "x-api-key": "<redacted>" }
            })
        );
        assert!(!record.to_string().contains("_live_secret"), "{record}");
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

// Prevents: a move that can't be confirmed on a real engine, where the console
// asks the gate.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_is_confirmed_and_taken_through_the_engine() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let console = register_worker(
            stack.iii.address(),
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: "ade".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        let taken = json!({ "session_id": "s_1", "to": "two", "end": true });
        let ask = || call(&console, "approval::confirmed-move", taken.clone());
        assert_eq!(ask().await.expect("nothing confirmed yet"), json!({}));
        let mut more = taken.clone();
        more["confirmed"] = json!(true);
        let refused = call(&console, "approval::confirmed-move", more).await;
        assert!(refused.unwrap_err().to_string().contains("`confirmed`"));

        let until = approval_gate::types::now_ms() + 60_000;
        let confirmed = call(
            &console,
            "approval::confirm-move",
            json!({
                "session_id": "s_1", "title": "Integration session", "created_at": 1,
                "from": "iii", "to": "two", "question_id": "q",
                "sentence": "Two may ask less.", "mode": "manual", "until": until
            }),
        )
        .await
        .expect("the move is confirmed");
        assert_eq!(confirmed["until"], json!(until));

        let answer = ask().await.expect("the confirmation is read");
        assert_eq!(answer["question_id"], json!("q"));
        assert_eq!(answer["confirmed_at"], confirmed["confirmed_at"]);
        assert_eq!(ask().await.expect("it was taken"), json!({}));
        console.shutdown();
    })
    .await;
}
