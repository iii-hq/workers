//! The private form over a real, isolated engine: who may ask, fill, read,
//! scrub and forget, and what a watcher gets. The harness here is a
//! connection with its name; `harness/tests/integration/tests/private_form_canary.rs` runs the real
//! one. Run with
//! `III_ENGINE_BIN=/abs/path/to/iii cargo test --test form_engine -- --ignored`.
mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use secrets::access::CallerDirectory;
use secrets::backend::EngineCaller;
use secrets::crypto::MasterKey;
use secrets::detect::Detector;
use secrets::form::forms::Forms;
use secrets::form::ids as form;
use secrets::keys::EnvKey;
use secrets::manager::ManagerToken;
use secrets::{Ctx, Store, StorePaths};
use serde_json::{Value, json};
use support::{Engine, connect, invoke, wait_for};

const VALUE: &str = "qy_live_canary_4d1f";
const TOKEN: &str = "engine-test-manager-token-0123456789";

fn code(result: Result<Value, Error>) -> String {
    match result {
        Err(Error::Remote { code, message, .. }) => {
            assert!(!message.contains("canary"), "{message}");
            code
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

async fn secrets(engine: &Engine, root: &tempfile::TempDir) -> Arc<IIIClient> {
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
        forms: Forms::new(store.clone(), Arc::new(EngineCaller(worker.clone()))),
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
    secrets::register(&ctx).await;
    worker
}

/// `payments`: tries a key, and says it reads private values.
fn payments(iii: &IIIClient, id: &str, observable: bool) -> iii_sdk::runtime::FunctionRef {
    iii.register_function(
        id,
        RegisterFunction::new_async(|request: Value| async move {
            let key = request["values"]["key"].as_str().unwrap_or_default();
            Ok::<Value, Error>(match key.starts_with("qy_live") {
                true => json!({ "ok": true }),
                false => json!({ "ok": false, "message": format!("Quay refused {key}.") }),
            })
        })
        .metadata(json!({ "private_values": { "check": true } }))
        .observable(observable),
    )
}

fn request(name: &str) -> Value {
    json!({
        "session_id": "s1",
        "title": "Connect Quay",
        "why": "to take payments",
        "for": "payments",
        "name": name,
        "fields": [{ "id": "key", "label": "Secret key", "kind": "secret" }],
    })
}

#[tokio::test]
#[ignore = "requires III_ENGINE_BIN; starts an isolated real engine"]
async fn a_form_is_the_harnesss_to_ask_the_persons_to_fill_and_its_workers_to_read() {
    let engine = Engine::start("form").await;
    let root = tempfile::tempdir().unwrap();
    let _secrets = secrets(&engine, &root).await;
    let harness = connect(&engine.url, "harness").await;
    let app = connect(&engine.url, "app").await;
    let reader = connect(&engine.url, "payments").await;
    let other = connect(&engine.url, "shipping").await;
    for id in form::ALL_FUNCTIONS {
        wait_for(&app, id).await;
    }

    // Nobody declares yet; then one that can be watched; then as it must be.
    assert_eq!(
        code(invoke(&harness, form::ASK, request("quay")).await),
        "READER_NOT_READY"
    );
    let watched = payments(&reader, "payments::check", true);
    wait_for(&app, "payments::check").await;
    assert_eq!(
        code(invoke(&harness, form::ASK, request("quay")).await),
        "READER_NOT_READY"
    );
    watched.unregister();
    tokio::time::sleep(Duration::from_millis(200)).await;
    payments(&reader, "payments::check", false);
    wait_for(&app, "payments::check").await;

    // Another harness, a worker, or anybody who says who they are.
    for (iii, sent) in [
        (&other, json!({})),
        (&app, json!({ "_caller_worker_id": "harness" })),
    ] {
        let mut asked = request("quay");
        asked
            .as_object_mut()
            .unwrap()
            .extend(sent.as_object().unwrap().clone());
        match invoke(iii, form::ASK, asked).await {
            Err(Error::Remote { code, message, .. }) => {
                assert_eq!(code, "NOT_HERE");
                assert!(message.contains("Settings, Private"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    let seen = events.clone();
    harness.register_function(
        "harness-test::changed",
        RegisterFunction::new_async(move |event: Value| {
            seen.lock().unwrap().push(event["output"].clone());
            async { Ok::<Value, Error>(json!({})) }
        }),
    );
    let observer = harness.observe(
        Source::function(form::ON_CHANGED).capture([Capture::Output]),
        "harness-test::changed",
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .unwrap()
        .unwrap();

    let asked = invoke(&harness, form::ASK, request("quay")).await.unwrap();
    assert_eq!(asked["state"], "waiting");
    let id = asked["form_id"].as_str().unwrap().to_owned();
    let view = invoke(&app, form::GET, json!({ "form_id": id }))
        .await
        .unwrap();
    assert_eq!(view["checks"], true);

    // Without the token nobody fills it, puts it off or removes it.
    let fill = |value: &str, token: Option<&str>| {
        let mut fill = json!({ "form_id": id, "values": { "key": value } });
        if let Some(token) = token {
            fill["manager_token"] = json!(token);
        }
        fill
    };
    for iii in [&app, &reader, &other] {
        for token in [None, Some("wrong-token-0123456789-0123456789")] {
            assert_eq!(
                code(invoke(iii, form::FILL, fill(VALUE, token)).await),
                "SECRET_FORBIDDEN"
            );
        }
        for id_ in [form::NOT_NOW, form::REMOVE] {
            assert_eq!(
                code(invoke(iii, id_, json!({ "form_id": id })).await),
                "SECRET_FORBIDDEN"
            );
        }
        for (id_, payload) in [
            (form::SCRUB, json!({ "value": VALUE })),
            (form::FORGET, json!({ "session_ids": ["s1"] })),
        ] {
            assert_eq!(code(invoke(iii, id_, payload).await), "SECRET_FORBIDDEN");
        }
        assert_eq!(
            code(invoke(iii, form::ADD, json!({ "for": "payments", "name": "x" })).await),
            "SECRET_FORBIDDEN"
        );
    }

    // The harness closes a form for the person, or takes it back.
    for (name, close, state) in [
        ("put-off", json!({}), "not_now"),
        ("taken-back", json!({ "withdrawn": true }), "withdrawn"),
    ] {
        let asked = invoke(&harness, form::ASK, request(name)).await.unwrap();
        let mut close = close;
        close["form_id"] = asked["form_id"].clone();
        let closed = invoke(&harness, form::NOT_NOW, close).await.unwrap();
        assert_eq!(closed["state"], state, "{closed}");
    }

    let refused = invoke(&app, form::FILL, fill("wrong_canary", Some(TOKEN)))
        .await
        .unwrap();
    assert_eq!(
        refused,
        json!({ "state": "waiting", "refused": { "message": "Quay refused [private].", "by_reader": true } })
    );
    let filled = invoke(&app, form::FILL, fill(VALUE, Some(TOKEN)))
        .await
        .unwrap();
    assert_eq!(filled, json!({ "state": "filled" }));

    // One worker reads it, as any secret; the lists of the vault do not have it.
    let reference = json!({ "ref": "secret://quay" });
    for iii in [&app, &other, &harness] {
        assert_eq!(
            code(invoke(iii, "secrets::resolve", reference.clone()).await),
            "SECRET_FORBIDDEN"
        );
    }
    let given = invoke(&reader, "secrets::resolve", reference)
        .await
        .unwrap();
    assert_eq!(
        given,
        json!({ "name": "quay", "value": VALUE, "fields": { "key": VALUE } })
    );
    let listed = invoke(&other, "secrets::list", json!({})).await.unwrap();
    assert_eq!(listed, json!({ "secrets": [] }));
    let private = invoke(&app, form::LIST, json!({})).await.unwrap();
    assert_eq!(private["forms"][0]["for"], "payments");
    assert!(private["forms"][0]["last_used_at"].is_string());
    assert!(!private.to_string().contains("canary"));
    // And the vault stores nothing under the same name.
    let set = json!({ "name": "quay", "value": "x-made-up", "manager_token": TOKEN });
    assert_eq!(code(invoke(&app, "secrets::set", set).await), "NAME_TAKEN");
    let swap = json!({ "name": "quay", "expected": null, "value": "x-made-up", "consumers": ["shipping"] });
    assert_eq!(
        code(invoke(&other, "secrets::compare-and-set", swap).await),
        "NAME_TAKEN"
    );

    let scrubbed = invoke(
        &harness,
        form::SCRUB,
        json!({ "value": { "error": format!("no {VALUE}") } }),
    )
    .await
    .unwrap();
    assert_eq!(
        scrubbed,
        json!({ "value": { "error": "no [private]" }, "cut": 1, "secrets": 1, "many": false,
            "list": false, "any": true })
    );

    // Nobody watches the functions a value passes through.
    other.register_function(
        "shipping::sink",
        RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(json!({})) }),
    );
    wait_for(&app, "shipping::sink").await;
    for id in form::ALL_FUNCTIONS {
        let refused = tokio::time::timeout(
            Duration::from_secs(5),
            other
                .observe(Source::function(id), "shipping::sink")
                .ready(),
        )
        .await
        .unwrap();
        assert!(
            matches!(refused, Err(Error::Remote { code, .. }) if code == "NOT_OBSERVABLE"),
            "{id}"
        );
    }

    let forgotten = invoke(&harness, form::FORGET, json!({ "session_ids": ["s1"] }))
        .await
        .unwrap();
    assert_eq!(forgotten, json!({ "erased": 0 }));
    let removed = invoke(
        &app,
        form::REMOVE,
        json!({ "form_id": id, "manager_token": TOKEN }),
    )
    .await;
    assert_eq!(removed.unwrap(), json!({ "removed": true }));
    // Both changes are said, in whatever order they arrive.
    let said = |events: &[Value], state: &str, kept: bool| {
        let of = |event: &&Value| event["form_id"] == id && event["kept"] == kept;
        events
            .iter()
            .filter(of)
            .any(|event| event["state"] == state)
    };
    for _ in 0..100 {
        if said(&events.lock().unwrap(), "filled", false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let events = events.lock().unwrap().clone();
    for (state, kept) in [("waiting", false), ("filled", true), ("filled", false)] {
        assert!(said(&events, state, kept), "{state} {kept}: {events:?}");
    }
    assert!(!json!(events).to_string().contains("canary"));

    // A connection without a name cannot pass for a worker.
    let nameless = iii_sdk::register_worker(&engine.url, iii_sdk::InitOptions::default());
    payments(&nameless, "ghost::check", false);
    wait_for(&app, "ghost::check").await;
    let mut ghost = request("ghost");
    ghost["for"] = json!("ghost");
    assert_eq!(
        code(invoke(&harness, form::ASK, ghost).await),
        "READER_NOT_READY"
    );
}
