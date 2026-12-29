//! `harness::ask::relay` against a real iii 0.28 engine: the engine stamps
//! the calling connection (`caller.worker_id`, `caller.worker_name`) on the
//! call, and only the connection that registered the card's
//! `<deliver_to>::harness::answer` may set its relay state. The provider's
//! own call is taken; a worker of another namespace that connects under the
//! provider's name, and a worker with another name, are refused.
//!
//! Skipped without an iii 0.28+ engine binary (`III_ENGINE_BIN_028`,
//! `III_ENGINE_BIN`, or `iiii` / `iii` on PATH). `III_TEST_ENGINE_PORT`
//! picks the engine's port.

#[path = "support/backends.rs"]
mod backends;
#[path = "support/engine.rs"]
mod engine;

use backends::{Store, stub_backends};
use engine::{isolated_engine_028, worker_options};

use std::sync::Arc;
use std::time::Duration;

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

/// An answered `permfake` card, its answer delivered, as the harness
/// writes it (the store compares whole values).
fn answered_card() -> Value {
    let card = json!({
        "session_id": "s", "question_id": "q", "turn_id": "t",
        "questions": [{"header": "Permission", "question": "Run ls?",
            "options": [{"label": "Allow once"}, {"label": "Reject"}]}],
        "about": {"class": "security"}, "asked_at": 1, "on_expiry": "block",
        "state": "answered", "outcome": "answered", "settled_at": 2,
        "answers": [{"header": "Permission", "choice": "Allow once"}],
        "by": {"channel": "chat"}, "deliver_to": "permfake"
    });
    let entry: harness::ask_store::Entry = serde_json::from_value(card).unwrap();
    serde_json::to_value(entry).unwrap()
}

async fn relay_from(
    worker: &IIIClient,
    namespace: Option<&str>,
    state: &str,
) -> Result<Value, String> {
    let request = CallRequest {
        function_id: "harness::ask::relay".into(),
        payload: json!({"session_id": "s", "question_id": "q", "state": state}),
        action: None,
        timeout_ms: Some(10_000),
    };
    let result = match namespace {
        Some(namespace) => worker.call(request.namespace(namespace)).await,
        None => worker.call(request).await,
    };
    result.map_err(|error| error.to_string())
}

// Prevents: "Open terminal" running a command from a worker that only took
// the provider's name: the relay is checked against the connection the
// engine stamps, not a name a worker picks when it connects.
#[tokio::test]
async fn only_the_answer_functions_connection_relays_its_card() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let store: Store = Arc::default();
    store
        .lock()
        .unwrap()
        .insert(("harness_ask".into(), "s/q".into()), answered_card());
    let _backends = stub_backends(&engine.url, &store).await;

    let iii = Arc::new(register_worker(
        &engine.url,
        worker_options("relay-test-harness"),
    ));
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        dispatch_timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    harness::functions::register_all(&iii, &deps);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("harness registered");

    // The provider: it registers the answer function.
    let provider = register_worker(&engine.url, worker_options("permfake-worker"));
    provider.register_function(
        "permfake::harness::answer",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({ "delivered": true }))),
    );
    provider
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("provider registered");
    // The provider's name, in another namespace.
    let namesake = register_worker(
        &engine.url,
        InitOptions {
            namespace: Some("elsewhere".into()),
            ..worker_options("permfake-worker")
        },
    );
    namesake
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("namesake connected");
    let stranger = register_worker(&engine.url, worker_options("stranger-worker"));
    stranger
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stranger connected");

    for (who, worker, namespace) in [
        ("namesake", &namesake, Some("default")),
        ("stranger", &stranger, None),
    ] {
        let error = relay_from(worker, namespace, "applied").await.unwrap_err();
        assert!(error.contains("ask.relay_not_owner"), "{who}: {error}");
    }
    assert!(
        store.lock().unwrap()[&("harness_ask".into(), "s/q".into())]
            .get("relay")
            .is_none()
    );

    let entry = relay_from(&provider, None, "applied")
        .await
        .expect("the provider's own relay");
    assert_eq!(entry["relay"]["state"], "applied");
    assert_eq!(entry["relay"]["choice"], "Allow once");
    assert_eq!(
        store.lock().unwrap()[&("harness_ask".into(), "s/q".into())]["relay"]["state"],
        "applied"
    );

    provider.shutdown_async().await;
    namesake.shutdown_async().await;
    stranger.shutdown_async().await;
    iii.shutdown_async().await;
}
