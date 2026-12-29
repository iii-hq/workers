//! `metadata.started_by` against a real iii 0.28 engine: the engine names the
//! calling connection, and its registry says which one registered the
//! schedules. A worker that asks is recorded under that name, the connection
//! that has the schedules as `schedule`, whatever its name, one of another
//! namespace with the same name as `worker`, and one that doesn't ask not at all.
//!
//! Skipped without an iii 0.28+ engine binary, as `ask_relay_engine.rs` is.

#[path = "support/engine.rs"]
mod engine;

use engine::{isolated_engine_028, worker_options};

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

type Created = Arc<Mutex<Vec<Value>>>;

/// A harness to send to, and a `session::create` that keeps what it is given
/// and makes nothing: the send ends there.
async fn stand_ins(url: &str, created: &Created) -> IIIClient {
    let worker = register_worker(url, worker_options("started-by-stand-ins"));
    worker.register_function(
        "acp-fake::harness::describe",
        RegisterFunction::new(|_: Value| {
            Ok::<_, iii_sdk::Error>(json!({
                "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
                "capabilities": {}
            }))
        }),
    );
    let created = created.clone();
    worker.register_function(
        "session::create",
        RegisterFunction::new(move |request: Value| {
            created.lock().unwrap().push(request);
            Ok::<_, iii_sdk::Error>(json!({}))
        }),
    );
    registered(&worker, "acp-fake::harness::describe").await;
    registered(&worker, "session::create").await;
    worker
}

/// Asks the engine for `payload` until it knows it.
async fn known(worker: &IIIClient, id: &str, payload: Value) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let request = CallRequest {
            function_id: id.into(),
            payload: payload.clone(),
            action: None,
            timeout_ms: Some(2_000),
        };
        let Err(error) = worker.call(request).await else {
            return;
        };
        assert!(Instant::now() < deadline, "{id} {payload}: {error}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// `worker`'s function `id` can be called.
async fn registered(worker: &IIIClient, id: &str) {
    known(
        worker,
        "engine::functions::info",
        json!({ "function_id": id }),
    )
    .await;
}

/// A worker the engine knows by `name`, which comes after its connection.
async fn connect(url: &str, name: &str, namespace: Option<&str>) -> IIIClient {
    let worker = register_worker(
        url,
        InitOptions {
            namespace: namespace.map(str::to_owned),
            ..worker_options(name)
        },
    );
    let namespace = namespace.unwrap_or("default");
    known(
        &worker,
        "engine::workers::info",
        json!({ "name": name, "namespace": namespace }),
    )
    .await;
    worker
}

/// The `started_by` of the session `worker`'s send asked for.
async fn started_by(worker: &IIIClient, created: &Created, metadata: Value) -> Value {
    created.lock().unwrap().clear();
    let request = CallRequest {
        function_id: "harness::send".into(),
        payload: json!({
            "message": "hello", "harness": "acp-fake", "session": { "metadata": metadata }
        }),
        action: None,
        timeout_ms: Some(10_000),
    };
    let answer = worker.call(request.namespace("default")).await;
    let created = created.lock().unwrap();
    let [session] = created.as_slice() else {
        panic!("one session is asked for, not {created:?}: {answer:?}");
    };
    session["metadata"]["started_by"].clone()
}

// Prevents: a conversation that names the wrong worker, or a schedule that had
// nothing to do with it.
#[tokio::test]
async fn the_engine_says_who_started_a_conversation() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let created = Created::default();
    let stand_ins = stand_ins(&engine.url, &created).await;

    let iii = Arc::new(register_worker(
        &engine.url,
        worker_options("started-by-harness"),
    ));
    let functions = harness::discovery::new_cell();
    let fake = ["acp-fake::harness::describe", "acp-fake::harness::turn"];
    harness::discovery::apply_with_internal(
        &functions,
        Vec::new(),
        Some(BTreeSet::from(fake.map(String::from))),
    )
    .await;
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(WorkerConfig {
            session_timeout_ms: 5_000,
            ..WorkerConfig::default()
        }))),
        functions,
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    harness::functions::register_all(&iii, &deps);
    registered(&iii, "harness::send").await;

    let cron = connect(&engine.url, "timers", None).await;
    cron.register_function(
        "cron::schedules::create",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({}))),
    );
    registered(&cron, "cron::schedules::create").await;
    let namesake = connect(&engine.url, "timers", Some("elsewhere")).await;
    let reports = connect(&engine.url, "reports", None).await;

    let says = json!({ "started_by": { "worker": "cron", "kind": "schedule", "name": "Weekly", "id": "a1" } });
    assert_eq!(
        started_by(&cron, &created, says.clone()).await,
        json!({ "kind": "schedule", "worker": "timers", "name": "Weekly", "id": "a1" })
    );
    assert_eq!(
        started_by(&namesake, &created, says.clone()).await,
        json!({ "kind": "worker", "worker": "timers", "name": "Weekly", "id": "a1" })
    );
    assert_eq!(
        started_by(&reports, &created, says).await,
        json!({ "kind": "worker", "worker": "reports", "name": "Weekly", "id": "a1" })
    );
    assert_eq!(
        started_by(&reports, &created, json!({ "started_by": {} })).await,
        json!({ "kind": "worker", "worker": "reports" })
    );
    assert_eq!(
        started_by(&reports, &created, json!({ "keep": 1 })).await,
        Value::Null
    );

    for worker in [cron, namesake, reports, stand_ins] {
        worker.shutdown_async().await;
    }
    iii.shutdown_async().await;
}
