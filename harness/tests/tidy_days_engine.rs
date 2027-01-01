//! Only the person's own apps set after how many days worktrees go, against a
//! real engine (`III_ENGINE_BIN`, or `iii` on PATH; skipped without one).

#[path = "support/engine.rs"]
mod engine;

use std::sync::Arc;
use std::time::Duration;

use engine::{isolated_engine, worker_options};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const SET: &str = "harness::chat-settings::set";

async fn connected(url: &str, name: &str) -> IIIClient {
    let client = register_worker(url, worker_options(name));
    let there = client.wait_until_registered(Duration::from_secs(10)).await;
    there.unwrap_or_else(|error| panic!("{name} did not connect: {error}"));
    client
}

/// The answer, or the error's text, once the function is there: a worker that
/// is connected need not have all its functions at the engine yet.
async fn set(client: &IIIClient, patch: &Value) -> String {
    let until = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let request = CallRequest {
            function_id: SET.into(),
            payload: patch.clone(),
            action: None,
            timeout_ms: Some(10_000),
        };
        let answer = client.call(request).await;
        let said = answer.map_or_else(|error| error.to_string(), |value: Value| value.to_string());
        if !said.contains("function_not_found") || tokio::time::Instant::now() > until {
            return said;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// Prevents: days set by a program or the command line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_own_apps_set_the_days() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is not available");
        return;
    };
    let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    // The entries the settings are stored in.
    harness::configuration::register_config(&iii, None)
        .await
        .expect("the settings have their entries");
    harness::functions::register_all(&iii, &deps);
    let ready = iii.wait_until_registered(Duration::from_secs(10)).await;
    ready.expect("the harness is there");
    let days = json!({ "patch": { "worktrees": { "tidy_after_days": 14 } } });

    let program = connected(&engine.url, "some-worker").await;
    let refused = set(&program, &days).await;
    assert!(refused.contains("person_only"), "{refused}");

    let binary = std::env::var_os("III_ENGINE_BIN").unwrap_or_else(|| "iii".into());
    let typed = tokio::process::Command::new(binary)
        .args(["call", SET, "--engine", &engine.url, "--json"])
        .arg(days.to_string())
        .env("III_TELEMETRY_ENABLED", "false")
        .output()
        .await
        .unwrap();
    let said = [typed.stdout, typed.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(
        !typed.status.success() && said.contains("person_only"),
        "{said}"
    );

    let page = connected(&engine.url, "browser:0a1b2c3d").await;
    // On a busy machine the first call can come too early.
    let until = tokio::time::Instant::now() + Duration::from_secs(10);
    let taken = loop {
        let said = set(&page, &days).await;
        if !said.contains("person_only") || tokio::time::Instant::now() > until {
            break said;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let stored = serde_json::from_str::<Value>(&taken).unwrap_or_default();
    let days = &stored["settings"]["worktrees"]["tidy_after_days"];
    assert_eq!(days, 14, "{taken}");
    for client in [page, program] {
        client.shutdown_async().await;
    }
}
