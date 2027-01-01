//! Engine-backed integration suite — the worker's production surface
//! registered against a real iii engine.

use serde_json::{Value, json};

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

        // From a connection of its own: the gate's client would answer itself.
        let inbox = iii_sdk::register_worker(
            &stack.engine_url,
            iii_sdk::InitOptions {
                metadata: Some(iii_sdk::runtime::WorkerMetadata {
                    name: "test-inbox".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        // The engine knows the name a moment after the connection.
        let mut is_known = false;
        for _ in 0..100 {
            let workers = call(&inbox, "engine::workers::list", json!({})).await;
            is_known = workers.is_ok_and(|w| w.to_string().contains("\"test-inbox\""));
            if is_known {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(is_known, "the engine never listed the inbox's connection");
        let res = call(
            &inbox,
            "approval::resolve",
            json!({ "session_id": "s_1", "function_call_id": "c_allow", "decision": "allow" }),
        )
        .await
        .unwrap();
        assert_eq!(res["resolved"], json!(true));

        let res = call(
            &inbox,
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
        // The way each decision came in, for the reader of the chat: the name
        // the engine gave the connection that called.
        for (sent, decision) in [(&harness[0], "allow"), (&harness[1], "deny")] {
            assert_eq!(sent["approval"]["decision"], json!(decision));
            assert_eq!(sent["approval"]["by"], json!("test-inbox"));
        }

        let listed = call(iii, "approval::list-pending", json!({}))
            .await
            .unwrap();
        assert_eq!(listed["pending"].as_array().unwrap().len(), 0);

        assert!(
            wait_for(3_000, || log_snapshot(&stack.resolved).len() >= 2).await,
            "approval::on-pending-resolved should reach the observing recorder"
        );
        settle().await;
        let resolved = log_snapshot(&stack.resolved);
        assert_eq!(resolved.len(), 2);
        assert!(
            resolved.iter().all(|e| e["decided_by"] == "test-inbox"),
            "{resolved:?}"
        );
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

/// What the console's settings page relies on when it saves a person's lists
/// (`ade/web/src/lib/backend/approval-gate-config.ts`), whose own tests stand
/// in for the configuration worker.
#[tokio::test(flavor = "multi_thread")]
async fn a_persons_lists_are_saved_the_way_the_console_does_it() {
    with_stack(BootOpts::allow(), |stack| async move {
        let iii = &stack.iii;
        let id = call(iii, "approval-gate::configuration-id", json!({}))
            .await
            .expect("the gate names its entry")["id"]
            .clone();
        let read = || async {
            call(iii, "configuration::get", json!({ "id": id, "raw": true }))
                .await
                .expect("configuration get")["value"]
                .clone()
        };
        let write = |value: Value| {
            call(
                iii,
                "configuration::set",
                json!({ "id": id, "value": value }),
            )
        };
        let with_lists = |entry: &Value, always_ask: Value| {
            let mut next = entry.clone();
            next["always_ask"] = always_ask;
            next
        };

        // The schema says which lists this gate has.
        let schema = call(iii, "configuration::schema", json!({ "id": id }))
            .await
            .expect("configuration schema");
        for list in ["never", "always_ask", "needs_no_human"] {
            assert!(
                schema["schema"]["properties"].get(list).is_some(),
                "{list}: {schema}"
            );
        }

        let decision = |call_id: &'static str| async move {
            call(
                iii,
                "approval::gate",
                hook_input("s_1", call_id, "bank::pay"),
            )
            .await
            .unwrap()["decision"]
                .clone()
        };
        let config = &stack.config;
        let loaded = |always_ask: &'static [&'static str]| {
            wait_for(5_000, move || {
                config
                    .try_read()
                    .is_ok_and(|cfg| cfg.rules == [json!("*")] && cfg.always_ask == always_ask)
            })
        };

        // Everything runs before a person puts something on a list.
        let mut before = read().await;
        before["rules"] = json!(["*"]);
        write(before.clone()).await.expect("allow everything");
        assert!(loaded(&[]).await, "the rules should load");
        assert_eq!(decision("c_1").await, json!("continue"));

        // A save answers with what it replaced, and the gate asks from then on.
        let ours = with_lists(&before, json!(["bank::pay"]));
        let answer = write(ours.clone()).await.expect("save a list");
        assert_eq!(answer["old_value"], before);
        assert_eq!(read().await, ours);
        assert!(loaded(&["bank::pay"]).await, "the list should load");
        assert_eq!(decision("c_2").await, json!("hold"));

        // Two saves from the same reading: the second one sees that it
        // replaced the first, not what it had read.
        let theirs = with_lists(&before, json!(["mail::send"]));
        let answer = write(theirs.clone()).await.expect("save across another");
        assert_eq!(answer["old_value"], ours);

        // A refused one says so by its code, and changes nothing.
        let refused = write(with_lists(&before, json!("mail::send")))
            .await
            .expect_err("a list that is no list");
        assert!(refused.to_string().contains("SCHEMA_INVALID"), "{refused}");
        assert_eq!(read().await, theirs);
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
