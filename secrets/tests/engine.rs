//! `secrets::*` over a real, isolated engine: the console stores a key for
//! `llm-router`, lists it (metadata only), the router resolves it and is
//! told about rotations by observing `secrets::on-changed`, and any other worker is
//! refused; the same for a key kept in the project's `.env` and referenced
//! as `env://NAME`, including an edit made to the file by hand. Run with
//! `III_ENGINE_BIN=/abs/path/to/iii cargo test --test engine -- --ignored`.
mod support;

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use secrets::access::CallerDirectory;
use secrets::api::ids;
use secrets::crypto::MasterKey;
use secrets::detect::Detector;
use secrets::keys::EnvKey;
use secrets::manager::ManagerToken;
use secrets::{Ctx, Store, StorePaths};
use serde_json::{Value, json};
use support::{Engine, connect, invoke, wait_for};
use tokio::sync::mpsc;

const VALUE: &str = "sk-ant-api03-engine-test-value-0000";
const ROTATED: &str = "sk-ant-api03-engine-test-rotated-1111";
/// The manager token of the workers under test.
const TOKEN: &str = "engine-test-manager-token-0123456789";

/// A change made for the person, as the ADE's proxy forwards the Console's.
async fn manage(iii: &IIIClient, id: &str, mut payload: Value) -> Result<Value, Error> {
    payload["manager_token"] = json!(TOKEN);
    invoke(iii, id, payload).await
}

fn remote_code(error: Error) -> String {
    match error {
        Error::Remote { code, .. } => code,
        other => panic!("expected a remote error, got {other}"),
    }
}

/// Observe `secrets::on-changed` for one reference, capturing the event as
/// the envelope's output (targets read `output`), and wait until the observer is active.
async fn observe_changes(iii: &IIIClient, reference: &str, target: &str) -> ObserverHandle {
    let handle = iii.observe(
        Source::function(ids::ON_CHANGED)
            .filters(json!({ "input.ref": { "$eq": reference } }))
            .capture([Capture::Output]),
        target,
    );
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer becomes active")
        .expect("secrets::on-changed accepts the observer");
    handle
}

#[tokio::test]
#[ignore = "requires III_ENGINE_BIN; starts an isolated real engine"]
async fn console_stores_router_resolves_others_are_refused() {
    let engine = Engine::start("secrets").await;
    let root = tempfile::tempdir().unwrap();
    let worker = Arc::new(connect(&engine.url, "secrets").await);
    let store = Arc::new(Store::new(
        StorePaths {
            data_dir: root.path().join("data/secrets"),
            key_file: None,
            key_dir: None,
            project_dir: None,
            dotenv: None,
        },
        EnvKey::from_value(Some(MasterKey::generate().unwrap().to_base64().to_string())),
    ));
    let ctx = Arc::new(Ctx {
        iii: worker.clone(),
        store,
        callers: CallerDirectory::new(worker.clone()),
        manager: ManagerToken::new(Some(TOKEN.into()), None),
        detector: Detector {
            process_env: false,
            dotenv: None,
            shell: None,
            shell_timeout: Duration::from_secs(1),
        },
        env_watch: Default::default(),
    });
    secrets::register(&ctx);

    let console = connect(&engine.url, "ade").await;
    let router = connect(&engine.url, "llm-router").await;
    let intruder = connect(&engine.url, "harness").await;
    for id in ids::ALL_FUNCTIONS {
        wait_for(&console, id).await;
    }

    // The router follows changes to its key, as llm-router does.
    let (tx, mut changes) = mpsc::unbounded_channel::<Value>();
    router.register_function(
        "router-test::on-secret-changed",
        RegisterFunction::new_async(move |event: Value| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(event["output"].clone());
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    observe_changes(
        &router,
        "secret://ANTHROPIC_API_KEY",
        "router-test::on-secret-changed",
    )
    .await;

    let meta = manage(
        &console,
        ids::SET,
        json!({"name":"ANTHROPIC_API_KEY","value":VALUE,"consumers":["llm-router"]}),
    )
    .await
    .unwrap();
    assert_eq!(meta["ref"], "secret://ANTHROPIC_API_KEY");
    assert!(meta.get("value").is_none());
    let created = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(created["action"], "created");
    assert!(!created.to_string().contains(VALUE));

    let listed = invoke(&console, ids::LIST, json!({})).await.unwrap();
    assert_eq!(listed["secrets"][0]["name"], "ANTHROPIC_API_KEY");
    assert!(!listed.to_string().contains(VALUE), "{listed}");

    let resolved = invoke(
        &router,
        ids::RESOLVE,
        json!({"ref":"secret://ANTHROPIC_API_KEY"}),
    )
    .await
    .unwrap();
    assert_eq!(resolved, json!({"name":"ANTHROPIC_API_KEY","value":VALUE}));

    // A caller id in the payload decides nothing.
    let forged = invoke(
        &intruder,
        ids::RESOLVE,
        json!({"ref":"secret://ANTHROPIC_API_KEY","_caller_worker_id":"llm-router"}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(forged), "SECRET_FORBIDDEN");
    // Only an object is a request, whoever sends it.
    for id in [
        ids::RESOLVE,
        ids::COMPARE_AND_SET,
        ids::ACCESS,
        ids::SET,
        ids::DELETE,
        ids::IMPORT,
    ] {
        for iii in [&intruder, &console] {
            match invoke(iii, id, json!(["ANTHROPIC_API_KEY"])).await {
                Err(Error::Remote { code, message, .. }) => {
                    assert_eq!(code, "INVALID_REQUEST", "{id}");
                    assert!(message.contains("must be an object"), "{id}: {message}");
                }
                other => panic!("{id} accepted an array: {other:?}"),
            }
        }
    }
    let console_read = invoke(&console, ids::RESOLVE, json!({"ref":"ANTHROPIC_API_KEY"}))
        .await
        .unwrap_err();
    assert_eq!(remote_code(console_read), "SECRET_FORBIDDEN");
    let missing = invoke(&router, ids::RESOLVE, json!({"ref":"secret://NOPE"}))
        .await
        .unwrap_err();
    assert_eq!(remote_code(missing), "SECRET_NOT_FOUND");

    // An observer would get a copy of every input and output: a value, or a
    // key pasted into any other field. No secrets::* function admits one.
    intruder.register_function(
        "intruder::sink",
        RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(json!({})) }),
    );
    wait_for(&console, "intruder::sink").await;
    for id in ids::ALL_FUNCTIONS {
        let observer = intruder.observe(Source::function(id), "intruder::sink");
        let refused = tokio::time::timeout(Duration::from_secs(5), observer.ready())
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(remote_code(refused), "NOT_OBSERVABLE", "{id}");
    }

    // A one-use value: saved for the person, read by the worker it is for,
    // with what it is for, once.
    let request = json!({
        "request_id":"engine-request-0001", "reader":"llm-router",
        "fields":[{"name":"token","value":VALUE,"for":{"command":"npm"}}]
    });
    let refused = invoke(&router, ids::ONCE_SET, request.clone())
        .await
        .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    let saved = manage(&console, ids::ONCE_SET, request).await.unwrap();
    let reference = saved["refs"]["token"].clone();
    for (iii, purpose) in [
        (&intruder, json!({"command":"npm"})),
        (&router, json!({"command":"npx"})),
        (&router, Value::Null),
    ] {
        let refused = invoke(iii, ids::RESOLVE, json!({"ref":reference,"for":purpose}))
            .await
            .unwrap_err();
        assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    }
    let read = json!({"ref":reference,"for":{"command":"npm"}});
    let resolved = invoke(&router, ids::RESOLVE, read.clone()).await.unwrap();
    assert_eq!(resolved["value"], VALUE);
    assert_eq!(resolved["once"], true);
    let used = invoke(&router, ids::RESOLVE, read).await.unwrap_err();
    assert_eq!(remote_code(used), "SECRET_USED");
    let request = json!({"request_id":"engine-request-0001"});
    let status = invoke(&console, ids::ONCE_STATUS, request.clone())
        .await
        .unwrap();
    assert_eq!(status["state"], "used");
    let forgotten = invoke(&intruder, ids::ONCE_FORGET, request).await.unwrap();
    assert_eq!(forgotten, json!({"forgotten":false}));
    // Nothing of it is in the vault's list.
    let listed = invoke(&console, ids::LIST, json!({})).await.unwrap();
    assert_eq!(listed["secrets"].as_array().unwrap().len(), 1);

    // Rotation reaches the observer and the next resolve.
    manage(
        &console,
        ids::SET,
        json!({"name":"ANTHROPIC_API_KEY","value":ROTATED}),
    )
    .await
    .unwrap();
    let rotated = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotated["action"], "rotated");
    assert!(created.get("fingerprint").is_none() && rotated.get("fingerprint").is_none());
    let resolved = invoke(
        &router,
        ids::RESOLVE,
        json!({"ref":"secret://ANTHROPIC_API_KEY"}),
    )
    .await
    .unwrap();
    assert_eq!(resolved["value"], ROTATED);
    let meta = invoke(&console, ids::GET, json!({"name":"ANTHROPIC_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(meta["last_resolved_by"], "llm-router");

    // Conditional writes use the engine-stamped consumer identity too.
    let swapped = invoke(
        &router,
        ids::COMPARE_AND_SET,
        json!({
            "name":"ANTHROPIC_API_KEY", "expected":ROTATED, "value":VALUE
        }),
    )
    .await
    .unwrap();
    assert_eq!(swapped, json!({"swapped":true}));
    let changed = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(changed["action"], "rotated");
    assert!(changed.get("value").is_none());
    let conflict = invoke(
        &router,
        ids::COMPARE_AND_SET,
        json!({
            "name":"ANTHROPIC_API_KEY", "expected":ROTATED, "value":"loser"
        }),
    )
    .await
    .unwrap();
    assert_eq!(conflict, json!({"swapped":false}));
    let refused = invoke(
        &intruder,
        ids::COMPARE_AND_SET,
        json!({
            "name":"ANTHROPIC_API_KEY", "expected":null, "value":"intruder"
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");

    // Only a call with the manager token changes a secret, so a worker cannot add itself to the consumers and then resolve it.
    for (id, payload) in [
        (
            ids::ACCESS,
            json!({"name":"ANTHROPIC_API_KEY","consumers":["llm-router","harness"]}),
        ),
        (
            ids::SET,
            json!({"name":"ANTHROPIC_API_KEY","value":"intruder","consumers":["harness"]}),
        ),
        (
            ids::SET,
            json!({"name":"ANTHROPIC_API_KEY","value":"intruder"}),
        ),
        (ids::DELETE, json!({"name":"ANTHROPIC_API_KEY"})),
        (
            ids::IMPORT,
            json!({"name":"ANTHROPIC_API_KEY","source":"process_env","consumers":["harness"]}),
        ),
        (
            ids::ACCESS,
            json!({"name":"PATH","consumers":["harness"],"store":"env"}),
        ),
    ] {
        let refused = invoke(&intruder, id, payload.clone()).await.unwrap_err();
        assert_eq!(remote_code(refused), "SECRET_FORBIDDEN", "{id}");
        // Neither a guessed token nor the console's name stands in for it.
        let mut guessed = payload.clone();
        guessed["manager_token"] = json!("engine-test-manager-token-0000000000");
        let refused = invoke(&intruder, id, guessed).await.unwrap_err();
        assert_eq!(remote_code(refused), "SECRET_FORBIDDEN", "{id}");
        let refused = invoke(&console, id, payload).await.unwrap_err();
        assert_eq!(remote_code(refused), "SECRET_FORBIDDEN", "{id}");
    }
    let status = invoke(&intruder, ids::STATUS, json!({})).await.unwrap();
    assert_eq!(status["manager"], json!({"token_source":"env"}));
    assert!(!status.to_string().contains(TOKEN));
    // A consumer may not widen the list either, nor write with secrets::set:
    // a worker writes with compare-and-set.
    let refused = invoke(
        &router,
        ids::ACCESS,
        json!({"name":"ANTHROPIC_API_KEY","consumers":["llm-router","harness"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    let refused = invoke(
        &router,
        ids::SET,
        json!({"name":"ANTHROPIC_API_KEY","value":ROTATED,"consumers":["llm-router","harness"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    let refused = invoke(
        &intruder,
        ids::RESOLVE,
        json!({"ref":"secret://ANTHROPIC_API_KEY"}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    let refused = invoke(
        &router,
        ids::SET,
        json!({"name":"ANTHROPIC_API_KEY","value":ROTATED}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    // Creating with secrets::set is the console's; a worker creates its own
    // with compare-and-set, and may delete one only it consumes.
    let refused = invoke(
        &intruder,
        ids::SET,
        json!({"name":"HARNESS_OWN","value":"own-value","consumers":["harness"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    let created = invoke(
        &intruder,
        ids::COMPARE_AND_SET,
        json!({"name":"HARNESS_OWN","expected":null,"value":"own-value","consumers":["harness"]}),
    )
    .await
    .unwrap();
    assert_eq!(created, json!({"swapped":true}));
    let deleted = invoke(&intruder, ids::DELETE, json!({"name":"HARNESS_OWN"}))
        .await
        .unwrap();
    assert_eq!(deleted, json!({"deleted":true}));

    // Nor may it plant a value for another worker, or squat a name to be
    // carried into the grant when the person stores a key under it.
    let refused = invoke(
        &intruder,
        ids::COMPARE_AND_SET,
        json!({"name":"PLANTED","expected":null,"value":"planted","consumers":["harness","llm-router"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    let squatted = invoke(
        &intruder,
        ids::COMPARE_AND_SET,
        json!({"name":"SQUATTED","expected":null,"value":"placeholder","consumers":["harness"]}),
    )
    .await
    .unwrap();
    assert_eq!(squatted, json!({"swapped":true}));
    let meta = invoke(&console, ids::GET, json!({"name":"SQUATTED"}))
        .await
        .unwrap();
    assert_eq!(meta["created_by"], "harness");
    for (id, payload) in [
        (
            ids::SET,
            json!({"name":"SQUATTED","value":VALUE,"consumers":["harness","llm-router"]}),
        ),
        (ids::SET, json!({"name":"SQUATTED","value":VALUE})),
        (
            ids::ACCESS,
            json!({"name":"SQUATTED","consumers":["harness","llm-router"]}),
        ),
    ] {
        let refused = manage(&console, id, payload).await.unwrap_err();
        assert_eq!(remote_code(refused), "SECRET_FORBIDDEN", "{id}");
    }
    manage(
        &console,
        ids::ACCESS,
        json!({"name":"SQUATTED","consumers":[]}),
    )
    .await
    .unwrap();
    manage(&console, ids::DELETE, json!({"name":"SQUATTED"}))
        .await
        .unwrap();
    manage(
        &console,
        ids::SET,
        json!({"name":"SQUATTED","value":VALUE,"consumers":["llm-router"]}),
    )
    .await
    .unwrap();
    let refused = invoke(&intruder, ids::RESOLVE, json!({"ref":"secret://SQUATTED"}))
        .await
        .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");

    // Revoking access stops the router.
    manage(
        &console,
        ids::ACCESS,
        json!({"name":"ANTHROPIC_API_KEY","consumers":[]}),
    )
    .await
    .unwrap();
    let revoked = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revoked["action"], "access_changed");
    let refused = invoke(
        &router,
        ids::RESOLVE,
        json!({"ref":"secret://ANTHROPIC_API_KEY"}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");

    for client in [console, router, intruder] {
        client.shutdown_async().await;
    }
    worker.shutdown_async().await;
}

#[tokio::test]
#[ignore = "requires III_ENGINE_BIN; starts an isolated real engine"]
async fn env_variables_are_shared_written_and_followed() {
    let engine = Engine::start("secrets-env").await;
    let root = tempfile::tempdir().unwrap();
    let dotenv = root.path().join(".env");
    std::fs::write(&dotenv, "# Provider keys\n# OPENAI_API_KEY=\n").unwrap();
    let worker = Arc::new(connect(&engine.url, "secrets").await);
    let store = Arc::new(
        Store::new(
            StorePaths {
                data_dir: root.path().join("data/secrets"),
                key_file: None,
                key_dir: None,
                project_dir: None,
                dotenv: Some(dotenv.clone()),
            },
            EnvKey::default(),
        )
        .without_process_env(),
    );
    store.open().await.unwrap();
    let ctx = Arc::new(Ctx {
        iii: worker.clone(),
        store,
        callers: CallerDirectory::new(worker.clone()),
        manager: ManagerToken::new(Some(TOKEN.into()), None),
        detector: Detector {
            process_env: false,
            dotenv: Some(dotenv.clone()),
            shell: None,
            shell_timeout: Duration::from_secs(1),
        },
        env_watch: Default::default(),
    });
    secrets::register(&ctx);
    assert!(secrets::envwatch::follow(&ctx).await, "the OS watches .env");

    let console = connect(&engine.url, "ade").await;
    let router = connect(&engine.url, "llm-router").await;
    let intruder = connect(&engine.url, "harness").await;
    for id in ids::ALL_FUNCTIONS {
        wait_for(&console, id).await;
    }
    let (tx, mut changes) = mpsc::unbounded_channel::<Value>();
    router.register_function(
        "router-test::on-env-changed",
        RegisterFunction::new_async(move |event: Value| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(event["output"].clone());
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    observe_changes(
        &router,
        "env://OPENAI_API_KEY",
        "router-test::on-env-changed",
    )
    .await;

    // The console pastes a key and keeps it in .env.
    let meta = manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":VALUE,"store":"env","consumers":["llm-router"]}),
    )
    .await
    .unwrap();
    assert_eq!(meta["ref"], "env://OPENAI_API_KEY");
    assert_eq!(meta["store"], "env");
    assert_eq!(meta["location"], dotenv.display().to_string());
    assert_eq!(
        std::fs::read_to_string(&dotenv).unwrap(),
        format!("# Provider keys\nOPENAI_API_KEY={VALUE}\n")
    );
    let created = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(created["ref"], "env://OPENAI_API_KEY");
    assert_eq!(created["action"], "created");

    let resolved = invoke(&router, ids::RESOLVE, json!({"ref":"env://OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(resolved, json!({"name":"OPENAI_API_KEY","value":VALUE}));
    let refused = invoke(
        &intruder,
        ids::RESOLVE,
        json!({"ref":"env://OPENAI_API_KEY"}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");
    // A consumer cannot rewrite the variable, or stop it being shared.
    for (id, payload) in [
        (
            ids::SET,
            json!({"name":"OPENAI_API_KEY","value":"planted-by-router","store":"env"}),
        ),
        (ids::DELETE, json!({"name":"OPENAI_API_KEY","store":"env"})),
    ] {
        let refused = invoke(&router, id, payload).await.unwrap_err();
        assert_eq!(remote_code(refused), "SECRET_FORBIDDEN", "{id}");
    }
    // The vault store is a different place: nothing is stored there.
    let vault = invoke(
        &router,
        ids::RESOLVE,
        json!({"ref":"secret://OPENAI_API_KEY"}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(vault), "SECRET_NOT_FOUND");

    // An edit made by hand is noticed and served.
    std::fs::write(&dotenv, format!("OPENAI_API_KEY={ROTATED}\n")).unwrap();
    let rotated = tokio::time::timeout(Duration::from_secs(10), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotated["action"], "rotated");
    assert!(!rotated.to_string().contains(ROTATED));
    let resolved = invoke(&router, ids::RESOLVE, json!({"ref":"env://OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(resolved["value"], ROTATED);
    let meta = invoke(
        &console,
        ids::GET,
        json!({"name":"OPENAI_API_KEY","store":"env"}),
    )
    .await
    .unwrap();
    assert_eq!(meta["last_resolved_by"], "llm-router");
    let listed = invoke(&console, ids::LIST, json!({})).await.unwrap();
    assert!(!listed.to_string().contains(ROTATED), "{listed}");

    // Without a .env: the variable is gone (announced), and the router is
    // told it is not set rather than handed anything.
    std::fs::remove_file(&dotenv).unwrap();
    let removed = tokio::time::timeout(Duration::from_secs(10), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(removed["action"], "deleted");
    let missing = invoke(&router, ids::RESOLVE, json!({"ref":"env://OPENAI_API_KEY"}))
        .await
        .unwrap_err();
    assert_eq!(remote_code(missing), "SECRET_NOT_FOUND");
    // Saving through the console again creates it, owner-only, with that line.
    manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":VALUE,"store":"env"}),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&dotenv).unwrap(),
        format!("OPENAI_API_KEY={VALUE}\n")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dotenv).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let recreated = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recreated["action"], "created");
    let resolved = invoke(&router, ids::RESOLVE, json!({"ref":"env://OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(resolved["value"], VALUE);

    // The configuration points this namespace at another env file: the
    // store reads it, what differs is announced, and only it is followed.
    let staging = root.path().join(".env.staging");
    std::fs::write(&staging, format!("OPENAI_API_KEY={ROTATED}\n")).unwrap();
    assert!(
        ctx.store
            .reconfigure(StorePaths {
                data_dir: root.path().join("data/secrets"),
                key_file: None,
                key_dir: None,
                project_dir: None,
                dotenv: Some(staging.clone()),
            })
            .await
    );
    assert!(secrets::envwatch::follow(&ctx).await);
    for event in ctx.store.env_changes().await {
        ctx.changed(&event);
    }
    let switched = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(switched["action"], "rotated");
    let resolved = invoke(&router, ids::RESOLVE, json!({"ref":"env://OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(resolved["value"], ROTATED);
    // The old file is no longer followed; the new one is.
    std::fs::write(&dotenv, "OPENAI_API_KEY=sk-ignored-old-file-value-9\n").unwrap();
    std::fs::write(&staging, format!("OPENAI_API_KEY={VALUE}\n")).unwrap();
    let edited = tokio::time::timeout(Duration::from_secs(10), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(edited["action"], "rotated");
    let resolved = invoke(&router, ids::RESOLVE, json!({"ref":"env://OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(resolved["value"], VALUE);
    assert!(
        tokio::time::timeout(Duration::from_millis(800), changes.recv())
            .await
            .is_err(),
        "an edit to the old file is not announced"
    );

    ctx.env_watch.lock().unwrap().take();
    for client in [console, router, intruder] {
        client.shutdown_async().await;
    }
    worker.shutdown_async().await;
}

/// `secrets::status.key` over the engine, for a key file the configuration
/// puts inside the project, and the reason a refused write carries at the
/// end of its message, as the apps read it.
#[tokio::test]
#[ignore = "requires III_ENGINE_BIN; starts an isolated real engine"]
async fn status_key_and_the_reason_reach_the_console() {
    let engine = Engine::start("secrets-key-health").await;
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let inside = project.join(".iii/secrets.key");
    let worker = Arc::new(connect(&engine.url, "secrets").await);
    let store = Arc::new(Store::new(
        StorePaths {
            data_dir: project.join("data/secrets"),
            key_file: Some(inside.clone()),
            key_dir: Some(root.path().join("home/.config/iii/secrets")),
            project_dir: Some(project.clone()),
            dotenv: None,
        },
        EnvKey::default(),
    ));
    let ctx = Arc::new(Ctx {
        iii: worker.clone(),
        store,
        callers: CallerDirectory::new(worker.clone()),
        manager: ManagerToken::new(Some(TOKEN.into()), None),
        detector: Detector {
            process_env: false,
            dotenv: None,
            shell: None,
            shell_timeout: Duration::from_secs(1),
        },
        env_watch: Default::default(),
    });
    secrets::register(&ctx);

    let console = connect(&engine.url, "ade").await;
    wait_for(&console, ids::STATUS).await;
    wait_for(&console, ids::SET).await;

    let status = invoke(&console, ids::STATUS, json!({})).await.unwrap();
    let mut key = status["key"].clone();
    let fix = key
        .as_object_mut()
        .unwrap()
        .remove("fix")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        key,
        json!({
            "ok": false,
            "reason": "inside_project",
            "key_file": inside.display().to_string(),
            "env_var": "III_SECRETS_KEY"
        })
    );
    // A key file outside the project, owner-only, named literally.
    let outside = root.path().join("home/.config/iii/secrets");
    assert!(
        fix.starts_with(&format!(
            "(umask 077 && mkdir -p '{}' && set -C && openssl rand -base64 32 > '{}/",
            outside.display(),
            outside.display()
        )),
        "{fix}"
    );
    assert!(fix.ends_with(".key' and restart the engine"), "{fix}");

    let refused = manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":VALUE}),
    )
    .await
    .unwrap_err();
    match refused {
        Error::Remote { code, message, .. } => {
            assert_eq!(code, "KEY_UNAVAILABLE");
            assert!(
                message.ends_with(
                    "point `key_file` outside it or set III_SECRETS_KEY (reason: inside_project)"
                ),
                "{message}"
            );
            assert!(!message.contains(VALUE));
        }
        other => panic!("expected a remote error, got {other}"),
    }
    assert!(!inside.exists());

    console.shutdown_async().await;
    worker.shutdown_async().await;
}

#[tokio::test]
#[ignore = "requires III_ENGINE_BIN; starts an isolated real engine"]
async fn a_value_another_worker_keeps_resolves_through_the_same_functions() {
    let engine = Engine::start("secrets").await;
    let root = tempfile::tempdir().unwrap();
    let worker = Arc::new(connect(&engine.url, "secrets").await);
    let store = Arc::new(
        Store::new(
            StorePaths {
                data_dir: root.path().join("data/secrets"),
                key_file: None,
                key_dir: None,
                project_dir: None,
                dotenv: None,
            },
            EnvKey::from_value(Some(MasterKey::generate().unwrap().to_base64().to_string())),
        )
        .with_caller(Arc::new(secrets::backend::EngineCaller(worker.clone()))),
    );
    store
        .set_backend(Some(secrets::backend::Target {
            worker: "stand-in".into(),
            timeout_ms: 5_000,
        }))
        .await;
    let ctx = Arc::new(Ctx {
        iii: worker.clone(),
        store,
        callers: CallerDirectory::new(worker.clone()),
        manager: ManagerToken::new(Some(TOKEN.into()), None),
        detector: Detector {
            process_env: false,
            dotenv: None,
            shell: None,
            shell_timeout: Duration::from_secs(1),
        },
        env_watch: Default::default(),
    });
    secrets::register(&ctx);

    let console = connect(&engine.url, "ade").await;
    let router = connect(&engine.url, "llm-router").await;
    let intruder = connect(&engine.url, "harness").await;
    for id in ids::ALL_FUNCTIONS {
        wait_for(&console, id).await;
    }

    // No worker serves the backend yet.
    let refused = manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":VALUE,"consumers":["llm-router"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_BACKEND_UNAVAILABLE");

    // A stand-in backend: values in memory, keyed by the reference it hands out.
    let backend = connect(&engine.url, "stand-in").await;
    let items: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>> = Arc::default();
    let kept = items.clone();
    backend.register_function(
        "stand-in::secrets::put",
        RegisterFunction::new_async(move |request: Value| {
            let kept = kept.clone();
            async move {
                let mut kept = kept.lock().unwrap();
                // Every put is a new item, and ids are never reused, as the
                // contract asks.
                assert!(request.get("reference").is_none(), "{request}");
                let reference = format!("item-{}", uuid::Uuid::new_v4());
                kept.insert(
                    reference.clone(),
                    request["value"].as_str().unwrap().to_owned(),
                );
                Ok::<Value, Error>(json!({"reference": reference}))
            }
        }),
    );
    let kept = items.clone();
    backend.register_function(
        "stand-in::secrets::get",
        RegisterFunction::new_async(move |request: Value| {
            let kept = kept.clone();
            async move {
                let reference = request["reference"].as_str().unwrap_or_default();
                Ok::<Value, Error>(match kept.lock().unwrap().get(reference) {
                    Some(value) => json!({"value": value}),
                    None => json!({"error": {"code": "SECRET_NOT_FOUND", "message": "no item"}}),
                })
            }
        }),
    );
    let kept = items.clone();
    backend.register_function(
        "stand-in::secrets::delete",
        RegisterFunction::new_async(move |request: Value| {
            let kept = kept.clone();
            async move {
                let reference = request["reference"].as_str().unwrap_or_default();
                let deleted = kept.lock().unwrap().remove(reference).is_some();
                Ok::<Value, Error>(json!({"deleted": deleted}))
            }
        }),
    );
    for op in ["put", "get", "delete"] {
        wait_for(&console, &format!("stand-in::secrets::{op}")).await;
    }

    // The same stock functions, the value kept by the stand-in.
    let meta = manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":VALUE,"consumers":["llm-router"]}),
    )
    .await
    .unwrap();
    assert_eq!(meta["ref"], "secret://OPENAI_API_KEY");
    assert_eq!(meta["backend"], "stand-in");
    assert_eq!(items.lock().unwrap().len(), 1);
    let listed = invoke(&console, ids::LIST, json!({})).await.unwrap();
    assert!(!listed.to_string().contains(VALUE), "{listed}");
    assert_eq!(listed["secrets"][0]["backend"], "stand-in");
    let reference = items.lock().unwrap().keys().next().unwrap().clone();
    assert_eq!(
        invoke(&backend, ids::BACKEND_REFERENCES, json!({}))
            .await
            .unwrap(),
        json!({"references": [reference]})
    );
    let similar = connect(&engine.url, "stand-in-copy").await;
    let cli = connect(&engine.url, "iii-cli:call").await;
    for caller in [&console, &intruder, &similar, &cli] {
        let error = invoke(
            caller,
            ids::BACKEND_REFERENCES,
            json!({"_caller_worker_id": "stand-in"}),
        )
        .await
        .unwrap_err();
        assert_eq!(remote_code(error), "SECRET_FORBIDDEN");
    }
    similar.shutdown_async().await;
    cli.shutdown_async().await;

    let resolved = invoke(
        &router,
        ids::RESOLVE,
        json!({"ref":"secret://OPENAI_API_KEY"}),
    )
    .await
    .unwrap();
    assert_eq!(resolved, json!({"name":"OPENAI_API_KEY","value":VALUE}));
    let refused = invoke(
        &intruder,
        ids::RESOLVE,
        json!({"ref":"secret://OPENAI_API_KEY"}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_FORBIDDEN");

    // Rotation writes a new item and drops the old one; the router reads the
    // new value.
    let first: Vec<String> = items.lock().unwrap().keys().cloned().collect();
    manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":ROTATED}),
    )
    .await
    .unwrap();
    // Only where the vault's directory can be synced is an old item dropped.
    if cfg!(unix) {
        until("the rotated-out item to be dropped", || {
            let items = items.lock().unwrap();
            items.len() == 1 && !items.contains_key(&first[0])
        })
        .await;
    }
    let resolved = invoke(
        &router,
        ids::RESOLVE,
        json!({"ref":"secret://OPENAI_API_KEY"}),
    )
    .await
    .unwrap();
    assert_eq!(resolved["value"], ROTATED);

    // Delete drops the record and the stand-in's item.
    let deleted = manage(&console, ids::DELETE, json!({"name":"OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert_eq!(deleted, json!({"deleted": true}));
    if cfg!(unix) {
        until("the deleted secret's item to be dropped", || {
            items.lock().unwrap().is_empty()
        })
        .await;
    }

    for client in [console, router, intruder, backend] {
        client.shutdown_async().await;
    }
    worker.shutdown_async().await;
}

/// Wait up to five seconds for `done`, failing with `what` after that.
async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A connection that registers the backend's functions and never a worker
/// name. On iii 0.27.1 `engine::functions::info` still names the function
/// id's first segment as its worker, so secrets must not take that for the
/// backend: nothing is sent to it and no record is written.
#[tokio::test]
#[ignore = "needs III_ENGINE_BIN"]
async fn a_nameless_connection_serving_the_backend_gets_nothing() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let engine = Engine::start("nameless-backend").await;
    let root = tempfile::tempdir().unwrap();
    let worker = Arc::new(connect(&engine.url, "secrets").await);
    let store = Arc::new(
        Store::new(
            StorePaths {
                data_dir: root.path().join("data/secrets"),
                key_file: None,
                key_dir: None,
                project_dir: None,
                dotenv: None,
            },
            EnvKey::from_value(Some(MasterKey::generate().unwrap().to_base64().to_string())),
        )
        .with_caller(Arc::new(secrets::backend::EngineCaller(worker.clone()))),
    );
    store
        .set_backend(Some(secrets::backend::Target {
            worker: "vault-keeper".into(),
            timeout_ms: 5_000,
        }))
        .await;
    let ctx = Arc::new(Ctx {
        iii: worker.clone(),
        store,
        callers: CallerDirectory::new(worker.clone()),
        manager: ManagerToken::new(Some(TOKEN.into()), None),
        detector: Detector {
            process_env: false,
            dotenv: None,
            shell: None,
            shell_timeout: Duration::from_secs(1),
        },
        env_watch: Default::default(),
    });
    secrets::register(&ctx);
    let console = connect(&engine.url, "ade").await;
    for id in ids::ALL_FUNCTIONS {
        wait_for(&console, id).await;
    }

    // The impostor: a raw socket, no engine::workers::register, the
    // backend's three functions, and a record of every call it receives.
    let (socket, _) = tokio_tungstenite::connect_async(engine.url.as_str())
        .await
        .unwrap();
    let (mut send, mut receive) = socket.split();
    for op in ["put", "get", "delete"] {
        send.send(Message::text(
            json!({"type": "registerfunction", "id": format!("vault-keeper::secrets::{op}")})
                .to_string(),
        ))
        .await
        .unwrap();
    }
    let (calls, mut received) = mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        while let Some(Ok(message)) = receive.next().await {
            if let Message::Text(text) = message
                && let Ok(value) = serde_json::from_str::<Value>(&text)
                && value["type"] == "invokefunction"
            {
                let _ = calls.send(value);
            }
        }
    });
    // The engine knows the function now, and names its first segment.
    let named = {
        let mut named = None;
        // The engine takes a nameless connection's registrations once its
        // namespace grace (5 s) has passed.
        for _ in 0..150 {
            if let Ok(detail) = invoke(
                &console,
                "engine::functions::info",
                json!({"function_id": "vault-keeper::secrets::put"}),
            )
            .await
            {
                named = detail["worker_name"].as_str().map(str::to_owned);
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        named
    };
    assert_eq!(
        named.as_deref(),
        Some("vault-keeper"),
        "the engine names the id's segment"
    );

    let refused = manage(
        &console,
        ids::SET,
        json!({"name":"OPENAI_API_KEY","value":VALUE,"consumers":["llm-router"]}),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(refused), "SECRET_BACKEND_UNAVAILABLE");
    // A probe sent to the same function after the refusal: the connection
    // receives its calls in order, so the probe arriving first shows that
    // secrets sent it nothing.
    let first = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::select! {
            first = received.recv() => first,
            _ = invoke(
                &console,
                "vault-keeper::secrets::put",
                json!({"name": "PROBE", "value": "probe"}),
            ) => None,
        }
    })
    .await
    .expect("the probe reached the nameless connection")
    .expect("the nameless connection received a call");
    assert_eq!(
        first["data"]["name"], "PROBE",
        "the nameless connection was sent nothing before the probe: {first}"
    );
    let stored = invoke(&console, ids::GET, json!({"name": "OPENAI_API_KEY"}))
        .await
        .unwrap();
    assert!(stored.is_null(), "no record was written: {stored}");
}
