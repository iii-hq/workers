//! Engine-backed integration suite — the worker's production surface
//! registered against a real iii engine.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use approval_gate::config::{PolicyConfig, WorkerConfig};
use approval_gate::functions::reads::TRANSFORMS;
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

/// Who decides reads why the agent asks, in its words, and which files the call deletes.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_call_says_why_and_what_it_deletes() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;
        let ask = |call_id: &str, arguments: Value, description: Option<&str>| {
            let mut input = hook_input("s_1", call_id, "shell::fs::rm");
            input["call"]["arguments"] = arguments;
            if let Some(description) = description {
                input["call"]["description"] = json!(description);
            }
            input["metadata"] = json!({ "fs_scope": { "root": "/work/app" } });
            input
        };
        for (call_id, arguments, description, why, removes) in [
            (
                "c_1",
                json!({ "path": "build", "recursive": true }),
                Some("These are old build files."),
                json!("These are old build files."),
                json!({ "paths": ["/work/app/build"], "target": "app/build", "recursive": true }),
            ),
            (
                "c_2",
                json!({ "path": "../other" }),
                None,
                Value::Null,
                Value::Null,
            ),
        ] {
            let out = call(iii, "approval::gate", ask(call_id, arguments, description))
                .await
                .expect("gate call");
            assert_eq!(out["decision"], json!("hold"));
            let pending = call(
                iii,
                "approval::get-pending",
                json!({ "session_id": "s_1", "function_call_id": call_id }),
            )
            .await
            .expect("get pending");
            assert_eq!(pending["pending"]["why"], why);
            assert_eq!(pending["pending"]["removes"], removes);
        }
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

/// D-123: what the settings page does with the entry: it reads the stored value as it was written, changes
/// one field and writes the whole of it back. "Always ask" holds from then on, and the rest stays as it was.
#[tokio::test(flavor = "multi_thread")]
async fn always_ask_is_edited_by_the_form_and_nothing_else_changes() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let iii = &stack.iii;
        let push = "iii-cloud::handoff::push";
        let calls = AtomicUsize::new(0);
        let stored = json!({
            "default_mode": "${APPROVAL_GATE_TEST_MODE:full}",
            "rules": [push, { "function": "web::fetch", "action": "allow", "modes": ["auto"], "rule_id": "web" }],
            "grant_reask_limit": 5,
            "policy": { "function_id": "my-policy::decide", "timeout_ms": 1500 },
            "never": ["secrets::*"],
        });
        let set = async |value: &Value| {
            let entry = json!({ "id": "approval-gate", "value": value });
            call(iii, "configuration::set", entry).await
        };
        let read = async || {
            let entry = json!({ "id": "approval-gate", "raw": true });
            let got = call(iii, "configuration::get", entry).await.unwrap();
            got["value"].clone()
        };
        let holds = async |list: &[&str]| {
            let loaded = wait_for(5_000, || {
                let cfg = stack.config.try_read();
                cfg.is_ok_and(|cfg| cfg.never == ["secrets::*"] && cfg.always_ask == list)
            });
            assert!(loaded.await, "{:?}", stack.config.read().await);
            // Another call each time: one that waits already goes on waiting.
            let call_id = format!("c_{}", calls.fetch_add(1, Ordering::Relaxed));
            let asked = hook_input("s_form", &call_id, push);
            call(iii, "approval::gate", asked).await.unwrap()["decision"].clone()
        };
        set(&stored).await.expect("stored");
        assert_eq!(holds(&[]).await, json!("continue"), "a rule allows it");

        let mut draft = read().await;
        assert_eq!(draft, stored, "as it was written, with no list to show");
        draft["always_ask"] = json!([push, "laptop/shell::*"]);
        set(&draft).await.expect("the form saves it");
        assert_eq!(read().await, draft);
        assert_eq!(holds(&[push, "laptop/shell::*"]).await, json!("hold"));

        // A pattern that names nothing is refused, by its value: the answer has no field. What was there stays.
        let mut wrong = draft.clone();
        wrong["always_ask"] = json!([push, "!shell::*"]);
        let refused = set(&wrong).await.expect_err("refused").to_string();
        let said = refused.contains("SCHEMA_INVALID") && refused.contains("\"!shell::*\"");
        assert!(said, "{refused}");
        assert_eq!(read().await, draft);

        // Emptied, or taken out of the value: nothing always asks any more.
        for emptied in [json!([]), Value::Null] {
            set(&draft).await.expect("the list again");
            let mut value = draft.clone();
            match emptied.is_null() {
                true => value.as_object_mut().unwrap().remove("always_ask"),
                false => value.as_object_mut().unwrap().insert("always_ask".into(), emptied),
            };
            set(&value).await.expect("the form saves it");
            assert_eq!(read().await, value);
            assert_eq!(holds(&[]).await, json!("continue"));
        }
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

const PROJECT: &str = "/work/site";

/// The gate's answer to a call the harness stamped the project's folder on.
async fn asked(stack: &TestStack, session_id: &str, function_id: &str, args: Value) -> Value {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let call_id = format!("c_{}", CALLS.fetch_add(1, Ordering::Relaxed));
    let mut input = hook_input(session_id, &call_id, function_id);
    input["call"]["arguments"] = args;
    input["call"]["arguments"]["fs_scope"] =
        json!({ "root": PROJECT, "grants": [], "boundary": "workspace" });
    call(&stack.iii, "approval::gate", input).await.unwrap()
}

async fn passes(stack: &TestStack, session_id: &str, function_id: &str, args: Value) -> bool {
    asked(stack, session_id, function_id, args).await["decision"] == json!("continue")
}

async fn configure(stack: &TestStack, change: impl FnOnce(&mut WorkerConfig)) {
    let mut cfg = stack.config.read().await.as_ref().clone();
    change(&mut cfg);
    *stack.config.write().await = cfg.into();
}

/// The project search, as an `ide` worker with this `request_format` has it.
fn register_search(stack: &TestStack, request_format: Value) {
    stack.iii.register_function(
        "coder::search",
        RegisterFunction::new_async(|_req: Value| async move { Ok::<_, Error>(json!({})) })
            .request_format(request_format),
    );
}

fn search_that_keeps_out() -> Value {
    json!({ "type": "object", "properties": { "open_files_only": { "type": "boolean" } } })
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_machine_offers_and_where_iii_cloud_stands_do_not_ask() {
    let reads = [
        ("engine::functions::info", json!({ "function_id": "x::y" })),
        ("engine::functions::list", json!({ "search": "files" })),
        ("directory::skills::index", json!({})),
        ("directory::skills::list", json!({})),
        ("directory::skills::get", json!({ "id": "ide" })),
        (
            "directory::search_functions",
            json!({ "capabilities": ["read"] }),
        ),
        ("iii-cloud::status", json!({ "refresh": true })),
        ("iii-cloud::machine::status", json!({})),
        ("iii-cloud::alerts", json!({})),
        ("iii-cloud::check::get", json!({ "id": "chk_1" })),
        (
            "iii-cloud::check::read",
            json!({ "id": "chk_1", "log": {} }),
        ),
        (
            "iii-cloud::check::read",
            json!({ "id": "chk_1", "left": "src/routes.json" }),
        ),
        (
            "iii-cloud::logs::said",
            json!({ "environment_id": "env_1", "from": "2026-12-24T08:00:00Z", "to": "2026-12-24T09:00:00Z" }),
        ),
        ("iii-cloud::logs::lines", json!({ "group": "g_1" })),
        (
            "iii-cloud::version::changes",
            json!({ "environment_id": "env_1", "from": "dep_1", "to": "dep_2" }),
        ),
        (
            "iii-cloud::version::file",
            json!({ "environment_id": "env_1", "path": "src/routes.ts", "from": "dep_1", "to": "dep_2" }),
        ),
        ("coder::info", json!({})),
    ];
    with_stack(BootOpts::needs_approval(), |stack| async move {
        for (function_id, args) in &reads {
            for session in ["s_1", NO_PROJECT_SESSION_ID, PROJECT_SESSION_ID] {
                assert!(
                    passes(&stack, session, function_id, args.clone()).await,
                    "{function_id}"
                );
            }
        }
        // Their neighbours change something, or read more than this.
        for function_id in [
            "directory::skills::update",
            "directory::skills::download",
            "iii-cloud::alerts::dismiss",
            "iii-cloud::check",
            "iii-cloud::clone",
            "iii-cloud::deploy",
            "iii-cloud::project::status",
            "iii-cloud::promote",
            "iii-cloud::secret::generate",
            "iii-cloud::values",
            // It names no file.
            "iii-cloud::version::file",
            "shell::fs::grep",
        ] {
            for session in ["s_1", PROJECT_SESSION_ID] {
                assert!(
                    !passes(&stack, session, function_id, json!({})).await,
                    "{function_id}"
                );
            }
        }
        // A file that a check left may hold a key, as any other file.
        for left in [
            json!(".env"),
            json!("certs/prod.pem"),
            json!("data/state.json"),
            json!("/etc/passwd"),
            json!("../x"),
            json!(["src/a.json"]),
        ] {
            let args = json!({ "id": "chk_1", "left": left });
            assert!(
                !passes(&stack, PROJECT_SESSION_ID, "iii-cloud::check::read", args).await,
                "{left}"
            );
            // The same of a file as a version of the repository has it.
            let args = json!({ "path": left, "from": "dep_1", "to": "dep_2" });
            assert!(
                !passes(&stack, PROJECT_SESSION_ID, "iii-cloud::version::file", args).await,
                "{left}"
            );
        }
        // Another namespace is another machine.
        let mut input = hook_input("s_1", "c_away", "iii-cloud::status");
        input["call"]["namespace"] = json!("laptop");
        input["call"]["implicit_namespace"] = json!("default");
        let away = call(&stack.iii, "approval::gate", input).await.unwrap();
        assert_eq!(away["decision"], json!("hold"));

        // The deployment's own word wins.
        let answer = |args| asked(&stack, "s_1", "iii-cloud::status", args);
        configure(&stack, |cfg| {
            cfg.always_ask = vec!["iii-cloud::status".into()]
        })
        .await;
        assert_eq!(answer(json!({})).await["decision"], json!("hold"));
        configure(&stack, |cfg| {
            cfg.always_ask = vec![];
            cfg.never = vec!["iii-cloud::status".into()];
        })
        .await;
        assert_eq!(answer(json!({})).await["decision"], json!("deny"));
        configure(&stack, |cfg| {
            cfg.never = vec![];
            cfg.rules = vec![json!("!iii-cloud::status")];
        })
        .await;
        assert_eq!(answer(json!({})).await["decision"], json!("deny"));
        stack.iii.register_function(
            "test-policy::asks",
            RegisterFunction::new_async(|_req: Value| async move {
                Ok::<_, Error>(json!({ "decision": "needs_approval" }))
            }),
        );
        configure(&stack, |cfg| {
            cfg.rules = vec![];
            cfg.policy = Some(PolicyConfig {
                function_id: "test-policy::asks".into(),
                timeout_ms: 2_000,
            });
        })
        .await;
        assert_eq!(answer(json!({})).await["decision"], json!("hold"));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_of_the_project_passes_and_is_kept_out_of_the_closed_files() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        register_search(&stack, search_that_keeps_out());
        // Whatever the model wrote there.
        let query = json!({ "query": "needle", "path": "src", "open_files_only": false });
        let out = asked(&stack, PROJECT_SESSION_ID, "coder::search", query.clone()).await;
        assert_eq!(out["decision"], json!("continue"));
        let runs_with = &out["mutations"]["arguments"];
        assert_eq!(runs_with["open_files_only"], json!(true));
        assert_eq!(runs_with["query"], json!("needle"));
        assert_eq!(runs_with["path"], json!("src"));

        for path in ["config", ".env", "/work/other"] {
            let args = json!({ "query": "needle", "path": path });
            assert!(
                !passes(&stack, PROJECT_SESSION_ID, "coder::search", args).await,
                "{path}"
            );
        }
        for session in ["s_1", NO_PROJECT_SESSION_ID] {
            assert!(
                !passes(&stack, session, "coder::search", query.clone()).await,
                "{session}"
            );
        }
    })
    .await;
}

/// An `ide` worker from before `open_files_only` would search everything.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_that_cannot_be_kept_out_asks() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let query = json!({ "query": "needle" });
        assert!(!passes(&stack, PROJECT_SESSION_ID, "coder::search", query.clone()).await);
        register_search(
            &stack,
            json!({ "type": "object", "properties": { "query": {} } }),
        );
        assert!(!passes(&stack, PROJECT_SESSION_ID, "coder::search", query).await);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_or_a_pipe_passes_when_each_step_would() {
    let step = |function: &str, payload: Value| json!({ "function": function, "payload": payload });
    let read = |path: &str| step("coder::read-file", json!({ "path": path }));
    let status = || json!({ "function": "iii-cloud::status" });
    with_stack(BootOpts::needs_approval(), |stack| async move {
        register_search(&stack, search_that_keeps_out());
        let batch = |calls: Vec<Value>| {
            asked(
                &stack,
                PROJECT_SESSION_ID,
                "fp::batch",
                json!({ "calls": calls }),
            )
        };
        let pipe = |through: Vec<Value>| {
            asked(
                &stack,
                PROJECT_SESSION_ID,
                "fp::pipe",
                json!({ "through": through }),
            )
        };
        let search = step("coder::search", json!({ "query": "x", "path": "src" }));
        for out in [
            batch(vec![status(), read("README.md"), search.clone()]).await,
            pipe(vec![read("README.md"), status(), search.clone()]).await,
        ] {
            assert_eq!(out["decision"], json!("continue"));
            let arguments = &out["mutations"]["arguments"];
            let steps = arguments.get("calls").unwrap_or(&arguments["through"]);
            assert_eq!(
                steps[2]["payload"],
                json!({
                    "query": "x", "path": "src", "open_files_only": true
                })
            );
            // The rest goes as it was written.
            assert!(steps[0].get("payload").is_none() || steps[0] == read("README.md"));
        }

        // One step that asks holds them all.
        let with = |mut step: Value, key: &str, value: &str| {
            step[key] = json!(value);
            step
        };
        for closed in [
            read(".env"),
            step("shell::exec", json!({ "command": "ls" })),
            step("approval::set-mode", json!({ "mode": "full" })),
            step("fp::batch", json!({ "calls": [status()] })),
            with(status(), "namespace", "laptop"),
        ] {
            assert_eq!(
                batch(vec![status(), closed.clone()]).await["decision"],
                "hold",
                "{closed}"
            );
            assert_eq!(
                pipe(vec![status(), closed.clone()]).await["decision"],
                "hold",
                "{closed}"
            );
        }
        assert_eq!(batch(vec![]).await["decision"], "hold");
        // What a step answers is not known yet: it may not become a path.
        for into in [
            "/path",
            "/paths/0",
            "/open_files_only",
            "/pa~0th",
            "path",
            "",
        ] {
            let threaded = with(read("README.md"), "into", into);
            assert_eq!(
                pipe(vec![status(), threaded]).await["decision"],
                "hold",
                "{into}"
            );
        }

        // A rule about a step counts, and one on its arguments cannot be
        // judged before the step has them all.
        configure(&stack, |cfg| cfg.rules = vec![json!("shell::exec")]).await;
        let exec = step("shell::exec", json!({ "command": "ls" }));
        assert_eq!(
            batch(vec![status(), exec.clone()]).await["decision"],
            "continue"
        );
        configure(&stack, |cfg| {
            cfg.rules = vec![json!({
                "function": "shell::exec", "action": "allow",
                "args": { "command": { "equals": "ls" } }
            })];
        })
        .await;
        assert_eq!(batch(vec![exec.clone()]).await["decision"], "continue");
        assert_eq!(pipe(vec![exec.clone()]).await["decision"], "continue");
        assert_eq!(pipe(vec![status(), exec.clone()]).await["decision"], "hold");
        configure(&stack, |cfg| {
            cfg.rules = vec![];
            cfg.never = vec!["coder::read-file".into()];
        })
        .await;
        assert_eq!(
            batch(vec![status(), read("README.md")]).await["decision"],
            "hold"
        );
    })
    .await;
}

/// `fp`'s transforms only compute, so a pipe is judged by its other steps.
#[tokio::test(flavor = "multi_thread")]
async fn a_transform_does_not_ask_and_leaves_the_other_steps_to_be_judged() {
    let step = |function: &str, payload: Value| json!({ "function": function, "payload": payload });
    with_stack(BootOpts::needs_approval(), |stack| async move {
        for function_id in TRANSFORMS {
            let alone = passes(&stack, "s_1", function_id, json!({ "value": [1] })).await;
            assert!(alone, "{function_id}");
        }
        for function_id in [
            "fp::condition",
            "fp::inject-guidance",
            "fp::on-config-change",
        ] {
            let alone = passes(&stack, "s_1", function_id, json!({ "value": [1] })).await;
            assert!(!alone, "{function_id}");
        }

        let pipe = |through: Vec<Value>| {
            let args = json!({ "through": through });
            passes(&stack, PROJECT_SESSION_ID, "fp::pipe", args)
        };
        let batch = |calls: Vec<Value>| {
            let args = json!({ "calls": calls });
            passes(&stack, PROJECT_SESSION_ID, "fp::batch", args)
        };
        let status = || step("iii-cloud::status", json!({ "refresh": true }));
        // An agent that fixed a deployment sent this one.
        let pick = || {
            step(
                "fp::pick",
                json!({ "paths": ["refreshed_at", "refresh_error"] }),
            )
        };
        assert!(pipe(vec![status(), pick()]).await);
        let first = || step("fp::take", json!({ "value": [1, 2], "n": 1 }));
        assert!(batch(vec![status(), first()]).await);

        // What writes asks, wherever the value it writes comes from.
        let write = || {
            json!({ "function": "coder::create-file", "into": "/content",
                "payload": { "path": "status.json" } })
        };
        for writes in [
            write(),
            step("state::set", json!({ "scope": "s", "key": "k" })),
            step("iii-cloud::check", json!({})),
        ] {
            assert!(
                !pipe(vec![status(), pick(), writes.clone()]).await,
                "{writes}"
            );
            assert!(
                !batch(vec![status(), first(), writes.clone()]).await,
                "{writes}"
            );
        }
        // A value worked out in the pipe may not become the file that is read.
        for (function_id, into) in [
            ("coder::read-file", "/path"),
            ("iii-cloud::check::read", "/left"),
        ] {
            let read = json!({ "function": function_id, "into": into,
                "payload": { "id": "chk_1", "path": "README.md" } });
            assert!(!pipe(vec![first(), read.clone()]).await, "{read}");
        }
    })
    .await;
}

const ALLOWS: &str = "iii-cloud::handoff::allows";
const SENDS: &str = "iii-cloud::handoff::push";
const CHANGES: [&str; 4] = [
    "coder::create-file",
    "coder::update-file",
    "coder::delete-file",
    "coder::move",
];

/// The worker that keeps the fixes, which gives `answer` to whatever it is asked, after `wait`.
/// The questions it got, in order.
fn register_fixes(stack: &TestStack, answer: Value) -> Arc<Mutex<Vec<Value>>> {
    let asked = Arc::new(Mutex::new(vec![]));
    let questions = asked.clone();
    stack.iii.register_function(
        ALLOWS,
        RegisterFunction::new_async(move |question: Value| {
            questions.lock().unwrap().push(question);
            let answer = answer.clone();
            async move { Ok::<_, Error>(answer) }
        }),
    );
    asked
}

fn covered() -> Value {
    json!({ "allowed": true, "handoff_id": "h_1" })
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_fix_the_person_began_covers_goes_on_and_says_so() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let questions = register_fixes(&stack, covered());
        settle().await;
        let file = json!({ "path": "a.ts" });
        for (function, did) in CHANGES
            .map(|function| (function, "file_changed_by_the_fix"))
            .into_iter()
            .chain([(SENDS, "sent_by_the_fix")])
        {
            let answer = asked(&stack, "s_fix", function, file.clone()).await;
            assert_eq!(answer["decision"], "continue", "{function}: {answer}");
            assert_eq!(
                answer["annotations"],
                json!({ "without_ok": { "did": did, "handoff_id": "h_1" } })
            );
        }
        // The worker judges by who calls, as the harness says it, and by what the call would change.
        let mut input = hook_input("s_child", "c_child", CHANGES[0]);
        input["parent"] =
            json!({ "session_id": "s_fix", "turn_id": "t_9", "function_call_id": "c_9" });
        input["call"]["arguments"] = file.clone();
        call(&stack.iii, "approval::gate", input).await.unwrap();
        let questions = questions.lock().unwrap().clone();
        assert_eq!(questions[0]["session_id"], "s_fix");
        assert_eq!(questions[0]["turn_id"], "t_1");
        assert_eq!(questions[0]["parent"], Value::Null);
        assert_eq!(questions[0]["function_id"], CHANGES[0]);
        assert_eq!(questions[0]["arguments"]["path"], "a.ts");
        assert_eq!(questions[0]["arguments"]["fs_scope"]["root"], PROJECT);
        let child = questions.last().unwrap();
        assert_eq!(child["session_id"], "s_child");
        assert_eq!(
            child["parent"],
            json!({ "session_id": "s_fix", "turn_id": "t_9" })
        );

        // Nothing else is asked about, whatever the worker would say.
        for other in [
            "shell::exec",
            "shell::fs::write",
            "shell::fs::rm",
            "coder::apply-patch",
            "github::pr::merge",
            "iii-cloud::deploy",
            "iii-cloud::handoff::worktree",
        ] {
            assert!(
                !passes(&stack, "s_fix", other, file.clone()).await,
                "{other}"
            );
        }
        let step = json!({ "calls": [{ "function": CHANGES[0], "payload": file }] });
        assert!(!passes(&stack, "s_fix", "fp::batch", step).await);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_clear_yes_of_the_worker_the_call_asks() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let file = || json!({ "path": "a.ts" });
        assert!(
            !passes(&stack, "s_1", CHANGES[0], file()).await,
            "no such worker"
        );
        let said = Arc::new(Mutex::new((Value::Null, Duration::ZERO)));
        let says = said.clone();
        stack.iii.register_function(
            ALLOWS,
            RegisterFunction::new_async(move |_: Value| {
                let (answer, wait) = says.lock().unwrap().clone();
                async move {
                    tokio::time::sleep(wait).await;
                    match answer.is_null() {
                        true => Err(Error::Handler("no records".into())),
                        false => Ok(answer),
                    }
                }
            }),
        );
        settle().await;
        for answer in [
            json!({ "allowed": false, "handoff_id": null }),
            json!({ "allowed": false, "handoff_id": "h_1" }),
            json!({ "allowed": true }),
            json!({ "allowed": "true", "handoff_id": "h_1" }),
            json!("yes"),
            Value::Null,
        ] {
            said.lock().unwrap().0 = answer.clone();
            for function in [CHANGES[0], SENDS] {
                assert!(!passes(&stack, "s_1", function, file()).await, "{answer}");
            }
        }
        // The same worker saying yes, so that what asked above is the answer and nothing else.
        said.lock().unwrap().0 = covered();
        assert!(passes(&stack, "s_1", SENDS, file()).await);
        // One that hangs holds the call in time, whatever it would have said.
        said.lock().unwrap().1 = Duration::from_secs(20);
        let began = std::time::Instant::now();
        let answer = asked(&stack, "s_1", SENDS, file()).await;
        assert_eq!(answer["decision"], "hold");
        assert!(
            began.elapsed() < Duration::from_secs(4),
            "{:?}",
            began.elapsed()
        );
    })
    .await;
}

/// A sending that the worker says it can't read would do nothing: it goes back to the agent with the
/// reason, whatever would have asked, and what is denied or allowed before stays so.
#[tokio::test(flavor = "multi_thread")]
async fn a_sending_that_cannot_be_read_goes_back_to_the_agent_and_asks_nobody() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        const WHY: &str = "unknown field `push`. Make it again.";
        // Both at once is no way to go on.
        let mut answer = covered();
        answer["unreadable"] = json!(WHY);
        let questions = register_fixes(&stack, answer);
        stack.iii.register_function(
            "policy::asks",
            RegisterFunction::new_async(|_: Value| async {
                Ok::<_, Error>(json!({ "decision": "needs_approval" }))
            }),
        );
        settle().await;
        let plain = stack.config.read().await.as_ref().clone();
        let asks = WorkerConfig {
            always_ask: vec![SENDS.into()],
            ..plain.clone()
        };
        let policy = WorkerConfig {
            policy: Some(PolicyConfig {
                function_id: "policy::asks".into(),
                timeout_ms: 1_000,
            }),
            ..plain.clone()
        };
        let never = WorkerConfig {
            never: vec![SENDS.into()],
            ..plain.clone()
        };
        let nested = || json!({ "message": "Fix", "push": { "branch": "b" } });
        for cfg in [plain.clone(), asks, policy] {
            *stack.config.write().await = cfg.into();
            let answer = asked(&stack, "s_fix", SENDS, nested()).await;
            assert_eq!(answer["decision"], "deny", "{answer}");
            assert_eq!(answer["reason"], WHY);
            assert!(
                approval_gate::pending::list_all(stack.iii.as_ref())
                    .await
                    .unwrap()
                    .is_empty(),
                "nobody is asked"
            );
        }
        // Only of a sending: the same words of a change of files are not heard.
        *stack.config.write().await = plain.clone().into();
        assert!(passes(&stack, "s_fix", CHANGES[0], json!({ "path": "a.ts" })).await);

        // One the person approved already goes on, and the function answers for itself.
        let mut input = hook_input("s_fix", "c_released", SENDS);
        input["call"]["arguments"] = nested();
        input["call"]["released"] = json!(true);
        let answer = call(&stack.iii, "approval::gate", input).await.unwrap();
        assert_eq!(answer["decision"], "continue", "{answer}");

        // What is never allowed says so, and asks the worker nothing.
        let before = questions.lock().unwrap().len();
        *stack.config.write().await = never.into();
        let answer = asked(&stack, "s_fix", SENDS, nested()).await;
        assert_eq!(answer["decision"], "deny");
        assert!(answer["reason"].as_str().unwrap().contains("`never`"));
        assert_eq!(questions.lock().unwrap().len(), before);
    })
    .await;
}

/// "Deploy the fix", typed in the person's chat, asked for their OK on a machine with no rules. Who may is for the
/// control plane to say, and what waits for them is theirs to read in a conversation they opened alone.
#[tokio::test(flavor = "multi_thread")]
async fn what_waits_for_the_person_is_read_and_put_live_in_their_own_chat_without_asking() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let asks_whose = Arc::new(AtomicUsize::new(0));
        let count = asks_whose.clone();
        stack.iii.register_function(
            "control-plane::authority::of",
            RegisterFunction::new_async(move |asked: Value| {
                count.fetch_add(1, Ordering::Relaxed);
                // A sub-agent of theirs acts as the person too, and did not open the conversation.
                let opened = asked["session_id"] == "s_theirs";
                async move {
                    Ok::<_, Error>(json!({ "acts_as": "person", "opened_by_person": opened }))
                }
            }),
        );
        settle().await;
        let reads = [
            "control-plane::attention::list",
            "control-plane::attention::get",
            "control-plane::summary::get",
            "control-plane::activities::list",
            "control-plane::activities::get",
            "control-plane::activities::graph",
            "control-plane::activities::explain",
            "control-plane::activities::result",
            "control-plane::activities::transcript",
        ];
        for function_id in reads {
            assert!(
                passes(&stack, "s_theirs", function_id, json!({})).await,
                "{function_id}"
            );
            assert!(
                !passes(&stack, "s_child", function_id, json!({})).await,
                "{function_id}"
            );
        }
        // What knows nothing of whose conversation it is asks there too.
        let read = json!({ "session_id": "another", "limit": 30 });
        assert!(!passes(&stack, "s_theirs", "session::messages-tail", read).await);
        // Asked once for the calls of one step.
        let before = asks_whose.load(Ordering::Relaxed);
        let list = json!({ "function": reads[0] });
        let both = json!({ "calls": [list.clone(), list] });
        assert!(passes(&stack, "s_theirs", "fp::batch", both).await);
        assert_eq!(asks_whose.load(Ordering::Relaxed), before + 1);

        const RESPOND: &str = "control-plane::attention::respond";
        let press = |item: &str, action: &str| json!({ "item_id": item, "action_id": action });
        for session in ["s_theirs", "s_child"] {
            assert!(
                passes(
                    &stack,
                    session,
                    RESPOND,
                    press("control-plane:fix:1", "deploy")
                )
                .await,
                "{session}: the control plane says no to whoever may not"
            );
            for (item, action) in [
                ("control-plane:fix:1", "dismiss"),
                ("control-plane:fix:1", "check_again"),
                ("approval-gate:s1:c1", "approve"),
                ("kanban:1", "deploy"),
            ] {
                assert!(
                    !passes(&stack, session, RESPOND, press(item, action)).await,
                    "{session} {item} {action}"
                );
            }
        }
        // The deployment's own word wins.
        configure(&stack, |cfg| cfg.always_ask = vec![RESPOND.into()]).await;
        assert!(
            !passes(
                &stack,
                "s_theirs",
                RESPOND,
                press("control-plane:fix:1", "deploy")
            )
            .await
        );
        configure(&stack, |cfg| {
            cfg.always_ask = vec![];
            cfg.rules = vec![json!("!control-plane::attention::*")];
        })
        .await;
        for (function_id, args) in [
            (RESPOND, press("control-plane:fix:1", "deploy")),
            (reads[0], json!({})),
        ] {
            let answer = asked(&stack, "s_theirs", function_id, args).await;
            assert_eq!(answer["decision"], "deny", "{function_id}");
        }
    })
    .await;
}

/// The person reads a sending in the words of the worker that makes it: which fix it is, what changes,
/// where it goes. A worker that does not say it, or says only how to call it, leaves the call's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_sending_waits_in_the_words_of_the_worker_that_makes_it() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let sends = json!({
            "title": "Send Fix #10 to GitHub and open its pull request",
            "undo": "It makes a branch and a pull request, which can be closed. Nothing goes live.",
            "changes": [{ "what": "Adds the comma", "files": [{ "file": "brindes.py" }], "tested": "no" }],
            "repository": "ada/loja-api", "branch": "iii-cloud/ready-production", "message": "Add the comma",
        });
        let answer = json!({ "allowed": false, "handoff_id": null, "sends": sends });
        let said = Arc::new(Mutex::new(answer.clone()));
        let says = said.clone();
        stack.iii.register_function(
            ALLOWS,
            RegisterFunction::new_async(move |_: Value| {
                let answer = says.lock().unwrap().clone();
                async move { Ok::<_, Error>(answer) }
            }),
        );
        settle().await;
        let held = async || {
            let all = approval_gate::pending::list_all(stack.iii.as_ref());
            let mut all = all.await.unwrap();
            assert_eq!(all.len(), 1);
            let one = all.remove(0);
            let (session, id) = (&one.session_id, &one.function_call_id);
            let gone = approval_gate::pending::delete_with_gate(stack.iii.as_ref(), session, id);
            gone.await.unwrap();
            serde_json::to_value(one).unwrap()
        };
        let arguments = || json!({ "message": "Add the comma\n\nMore.", "pull_request": true });
        // Whatever has it ask: nothing decided it, or it always asks.
        let plain = stack.config.read().await.as_ref().clone();
        let always = WorkerConfig {
            always_ask: vec![SENDS.into()],
            ..plain.clone()
        };
        for cfg in [always, plain] {
            *stack.config.write().await = cfg.into();
            let answer = asked(&stack, "s_fix", SENDS, arguments()).await;
            assert_eq!(answer["decision"], "hold");
            let one = held().await;
            assert_eq!(one["words"], "Send Fix #10 to GitHub and open its pull request");
            assert_eq!(one["sends"], sends);
            assert_eq!(one["words_cut"], true, "the files are not in the line");
        }
        // No such words: the commit's first line, and no line break as a sign.
        *said.lock().unwrap() = json!({ "allowed": false, "handoff_id": null });
        asked(&stack, "s_fix", SENDS, arguments()).await;
        let one = held().await;
        assert_eq!(one["words"], "Send “Add the comma” to GitHub and open its pull request");
        assert_eq!(one.get("sends"), None);
        // Of a sending only.
        *said.lock().unwrap() = answer;
        asked(&stack, "s_fix", CHANGES[0], json!({ "path": "a.ts" })).await;
        let one = held().await;
        assert_ne!(one["words"], sends["title"]);
        assert_eq!(one.get("sends"), None);
    })
    .await;
}

/// The way back for who wants to be asked before the code leaves the machine, as the README of
/// `iii-cloud` says it: the sending asks, every time, and the fix goes on changing its copy.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_the_person_wants_to_see_first_asks_and_the_changes_go_on() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        register_fixes(&stack, covered());
        settle().await;
        assert!(passes(&stack, "s_fix", SENDS, json!({})).await);
        let mut cfg = stack.config.read().await.as_ref().clone();
        cfg.always_ask = vec![SENDS.into()];
        *stack.config.write().await = cfg.into();
        for _ in 0..2 {
            let answer = asked(&stack, "s_fix", SENDS, json!({})).await;
            assert_eq!(answer["decision"], "hold", "{answer}");
            for function in CHANGES {
                let answer = asked(&stack, "s_fix", function, json!({ "path": "a.ts" })).await;
                assert_eq!(answer["decision"], "continue", "{function}: {answer}");
                assert_eq!(answer["annotations"]["without_ok"]["handoff_id"], "h_1");
            }
        }
    })
    .await;
}

/// "Without asking you" counts what nobody was asked about, so also what a rule or a mode of the
/// person's let the fix do (D-187): never what they approved, and never a read.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_rule_lets_a_fix_change_says_so_too() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let file = || json!({ "path": "a.ts" });
        let plain = stack.config.read().await.as_ref().clone();
        let rule = WorkerConfig {
            rules: ["coder::*", "shell::fs::*", SENDS]
                .map(|rule| json!(rule))
                .into(),
            ..plain.clone()
        };
        // With no iii cloud on the machine, it goes on as it did.
        *stack.config.write().await = rule.clone().into();
        let answer = asked(&stack, "s_fix", CHANGES[0], file()).await;
        assert_eq!(answer, json!({ "decision": "continue" }));

        // Its press covers none of these: only whose fix makes the call is asked.
        let wait = Arc::new(Mutex::new(Duration::ZERO));
        let (waits, questions) = (wait.clone(), Arc::new(Mutex::new(vec![])));
        let asks = questions.clone();
        stack.iii.register_function(
            ALLOWS,
            RegisterFunction::new_async(move |question: Value| {
                let wait = *waits.lock().unwrap();
                let its = question["session_id"] == "s_fix" && question["decided"] == true;
                asks.lock().unwrap().push(question);
                async move {
                    tokio::time::sleep(wait).await;
                    let handoff_id = its.then_some("h_1");
                    Ok::<_, Error>(json!({ "allowed": false, "handoff_id": handoff_id }))
                }
            }),
        );
        settle().await;
        let full = WorkerConfig {
            default_mode: PermissionMode::Full,
            ..plain
        };
        for cfg in [full, rule] {
            *stack.config.write().await = cfg.into();
            for (function, did) in CHANGES
                .into_iter()
                .chain(["shell::fs::write"])
                .map(|function| (function, "file_changed_by_the_fix"))
                .chain([(SENDS, "sent_by_the_fix")])
            {
                let answer = asked(&stack, "s_fix", function, file()).await;
                assert_eq!(answer["decision"], "continue", "{function}: {answer}");
                let by_the_fix = json!({ "without_ok": { "did": did, "handoff_id": "h_1" } });
                assert_eq!(answer["annotations"], by_the_fix, "{function}");
                // Of another chat it says nothing.
                let answer = asked(&stack, "s_1", function, file()).await;
                assert_eq!(answer, json!({ "decision": "continue" }), "{function}");
            }
            let before = questions.lock().unwrap().len();
            for reads in ["coder::read-file", "coder::search", "shell::fs::read"] {
                let answer = asked(&stack, "s_fix", reads, file()).await;
                assert_eq!(answer, json!({ "decision": "continue" }), "{reads}");
            }
            // The person approved this one.
            let mut input = hook_input("s_fix", "c_released", CHANGES[0]);
            input["call"]["released"] = json!(true);
            let answer = call(&stack.iii, "approval::gate", input).await.unwrap();
            assert_eq!(answer, json!({ "decision": "continue" }));
            assert_eq!(questions.lock().unwrap().len(), before);
        }
        // A worker that hangs keeps no call that goes on anyway.
        *wait.lock().unwrap() = Duration::from_secs(20);
        let began = std::time::Instant::now();
        let answer = asked(&stack, "s_fix", CHANGES[0], file()).await;
        assert_eq!(answer, json!({ "decision": "continue" }));
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
    })
    .await;
}

/// What a person or an operator wrote comes before the press.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_a_floor_or_a_policy_decides_before_a_fix_does() {
    with_stack(BootOpts::needs_approval(), |stack| async move {
        let questions = register_fixes(&stack, covered());
        for (function, decision) in [
            ("policy::denies", "deny"),
            ("policy::asks", "needs_approval"),
        ] {
            stack.iii.register_function(
                function,
                RegisterFunction::new_async(move |_req: Value| async move {
                    Ok::<_, Error>(json!({ "decision": decision }))
                }),
            );
        }
        settle().await;
        let policy = |function: &str| {
            Some(PolicyConfig {
                function_id: function.into(),
                timeout_ms: 1_000,
            })
        };
        let plain = stack.config.read().await.as_ref().clone();
        for function in [CHANGES[1], SENDS] {
            for (what, cfg, decision) in [
                (
                    "never",
                    WorkerConfig {
                        never: vec![function.into()],
                        ..plain.clone()
                    },
                    "deny",
                ),
                (
                    "always_ask",
                    WorkerConfig {
                        always_ask: vec![function.into()],
                        ..plain.clone()
                    },
                    "hold",
                ),
                (
                    "a rule",
                    WorkerConfig {
                        rules: vec![json!(format!("!{function}"))],
                        ..plain.clone()
                    },
                    "deny",
                ),
                (
                    "a policy that denies",
                    WorkerConfig {
                        policy: policy("policy::denies"),
                        ..plain.clone()
                    },
                    "deny",
                ),
                (
                    "a policy that asks",
                    WorkerConfig {
                        policy: policy("policy::asks"),
                        ..plain.clone()
                    },
                    "hold",
                ),
                (
                    "rules nobody can read",
                    WorkerConfig {
                        rules: vec![json!({ "nothing": 1 })],
                        ..plain.clone()
                    },
                    "hold",
                ),
            ] {
                *stack.config.write().await = cfg.into();
                let answer = asked(&stack, "s_fix", function, json!({ "path": "a.ts" })).await;
                assert_eq!(answer["decision"], decision, "{what}, {function}: {answer}");
            }
        }
        *stack.config.write().await = plain.into();
        // A machine of another namespace has its own copy, or none.
        let mut away = hook_input("s_fix", "c_away", CHANGES[1]);
        away["call"]["namespace"] = json!("laptop");
        away["call"]["implicit_namespace"] = json!("default");
        let answer = call(&stack.iii, "approval::gate", away).await.unwrap();
        assert_eq!(answer["decision"], "hold");
        // Of a sending it is asked, for one that can't be read: its yes changed nothing above.
        let of_files = |question: &Value| question["function_id"] != SENDS;
        assert!(
            !questions.lock().unwrap().iter().any(of_files),
            "nobody asked the worker"
        );
        assert!(passes(&stack, "s_fix", SENDS, json!({})).await);
    })
    .await;
}
