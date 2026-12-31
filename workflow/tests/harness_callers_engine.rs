//! Who may start a node in another harness, against a real iii engine: the
//! engine names the calling connection and carries its metadata and baggage, and
//! `workflow::start` decides by them. A start that is let through goes on to ask
//! the harness catalogue, which has no `claude-code` here; one that is refused
//! asks nothing.
//!
//! Skipped without an iii engine binary (`III_ENGINE_BIN`, or `iii` on PATH); in
//! CI it fails without one.

#[path = "../../harness/tests/support/engine.rs"]
mod engine;

use engine::{isolated_engine, worker_options};

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;
use workflow::config::WorkerConfig;
use workflow::functions::{Deps, StartGate, register_start};
use workflow::locks::WorkflowLocks;

/// Asks the engine until `there` holds for its answer.
async fn wait(worker: &IIIClient, id: &str, payload: Value, there: impl Fn(&Value) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let answer = worker
            .call(CallRequest {
                function_id: id.into(),
                payload: payload.clone(),
                action: None,
                timeout_ms: Some(2_000),
            })
            .await;
        if answer.as_ref().is_ok_and(&there) {
            return;
        }
        assert!(Instant::now() < deadline, "{id} {payload}: {answer:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A worker the engine knows by `name`, which comes after its connection.
async fn connect(url: &str, name: &str) -> IIIClient {
    let worker = register_worker(url, worker_options(name));
    let listed = format!("\"{name}\"");
    wait(&worker, "engine::workers::list", json!({}), |list| {
        list.to_string().contains(&listed)
    })
    .await;
    worker
}

/// `worker`'s function `id` can be called.
async fn registered(worker: &IIIClient, id: &str) {
    let payload = json!({ "function_id": id });
    wait(worker, "engine::functions::info", payload, |_| true).await;
}

/// Why `workflow::start` did not start a run with a Claude Code node.
async fn start(worker: &IIIClient, metadata: Option<Value>) -> String {
    let request = CallRequest {
        function_id: "workflow::start".into(),
        payload: json!({ "nodes": { "fix": { "harness": "claude-code", "task": "Fix it." } } }),
        action: None,
        timeout_ms: Some(20_000),
    };
    let answer = match metadata {
        Some(metadata) => worker.call(request.metadata(metadata)).await,
        None => worker.call(request).await,
    };
    answer.expect_err("no such harness here").to_string()
}

// Prevents: a worker nobody listed, or an agent behind one that is, starting an
// agent with the person's own permissions.
#[tokio::test]
async fn only_a_listed_caller_starts_a_node_in_another_harness() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipped: no iii engine binary");
        return;
    };
    let asked = Arc::new(AtomicUsize::new(0));
    let catalogue = register_worker(&engine.url, worker_options("catalogue"));
    let count = asked.clone();
    catalogue.register_function(
        "harness::harnesses::list",
        RegisterFunction::new(move |_: Value| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok::<_, iii_sdk::Error>(json!({ "harnesses": [{ "id": "iii", "state": "ready" }] }))
        }),
    );
    registered(&catalogue, "harness::harnesses::list").await;

    let iii = Arc::new(register_worker(&engine.url, worker_options("workflow")));
    let deps = Deps {
        iii: iii.clone(),
        cfg: Arc::new(RwLock::new(Arc::new(WorkerConfig {
            harness_callers: vec!["browser:*".into(), "cron".into()],
            ..WorkerConfig::default()
        }))),
        locks: WorkflowLocks::default(),
        events: iii.clone(),
        accepted: Default::default(),
    };
    let gate = StartGate::default();
    gate.open();
    register_start(&iii, &deps, gate);
    registered(&iii, "workflow::start").await;

    let browser = connect(&engine.url, "browser:854e5a72").await;
    let cron = connect(&engine.url, "cron").await;
    for worker in [&browser, &cron] {
        let error = start(worker, None).await;
        assert!(error.contains("no harness"), "{error}");
    }
    assert_eq!(asked.swap(0, Ordering::SeqCst), 2);

    let unlisted = connect(&engine.url, "reports").await;
    let error = start(&unlisted, None).await;
    assert!(
        error.contains("reports") && error.contains("`harness_callers`"),
        "{error}"
    );
    let stamp = json!({ "__harness_session": "s_chat" });
    let error = start(&cron, Some(stamp)).await;
    assert!(
        error.contains("an agent's turn caused this call"),
        "{error}"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    for worker in [browser, cron, unlisted, catalogue] {
        worker.shutdown_async().await;
    }
    iii.shutdown_async().await;
}
