//! Engine-level check of the boot observers: the approval observers exist
//! whether or not approval-gate is connected, stay `pending` while it is
//! absent and become `active` when it registers its functions.
//! Without an engine the tests skip (`support/engine.rs`).

mod support;

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;
use tokio::time::sleep;

use slack::WorkerConfig;
use slack::deps::Deps;
use slack::functions::bindings;
use support::engine::{call, engine_or_skip, named};

const APPROVAL_FNS: [&str; 2] = [
    bindings::APPROVAL_PENDING_CREATED_FN,
    bindings::APPROVAL_PENDING_RESOLVED_FN,
];

/// `function_id -> state` of slack's observers of the approval functions.
async fn approval_observer_states(client: &IIIClient) -> Vec<(String, String)> {
    let Ok(list) = call(client, "engine::observers::list", json!({})).await else {
        return Vec::new();
    };
    let mut states: Vec<(String, String)> = list["observers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|o| o["worker"]["worker_name"] == "slack")
        .filter_map(|o| {
            let function_id = o["function_id"].as_str()?;
            let state = o["state"].as_str()?;
            APPROVAL_FNS
                .contains(&function_id)
                .then(|| (function_id.to_string(), state.to_string()))
        })
        .collect();
    states.sort();
    states
}

async fn wait_for_states(client: &IIIClient, state: &str) -> Vec<(String, String)> {
    let want: Vec<(String, String)> = APPROVAL_FNS
        .iter()
        .map(|f| (f.to_string(), state.to_string()))
        .collect();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let states = approval_observer_states(client).await;
        if states == want || Instant::now() > deadline {
            return states;
        }
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn approval_observers_exist_without_the_gate_and_activate_when_it_registers() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };

    // Slack's targets and boot observers, the way main.rs creates them.
    let worker = Arc::new(register_worker(&engine.url, named("slack")));
    let cell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
    let deps = Arc::new(Deps::new(worker.clone(), cell));
    bindings::register(&worker, &deps);
    bindings::observe_events(&worker);

    let inspector = register_worker(&engine.url, named("slack-test-inspector"));
    let states = wait_for_states(&inspector, "pending").await;
    assert_eq!(
        states,
        vec![
            (APPROVAL_FNS[0].to_string(), "pending".to_string()),
            (APPROVAL_FNS[1].to_string(), "pending".to_string()),
        ],
        "both approval observers exist and wait for approval-gate"
    );

    // approval-gate connects after slack and registers its event functions.
    let gate = register_worker(&engine.url, named("approval-gate"));
    for id in APPROVAL_FNS {
        gate.register_function(
            id,
            RegisterFunction::new(|event: Value| Ok::<_, Error>(event)).private(),
        );
    }
    let states = wait_for_states(&inspector, "active").await;
    assert_eq!(
        states,
        vec![
            (APPROVAL_FNS[0].to_string(), "active".to_string()),
            (APPROVAL_FNS[1].to_string(), "active".to_string()),
        ],
        "the observers become active once approval-gate registers"
    );

    gate.shutdown_async().await;
    inspector.shutdown_async().await;
    worker.shutdown_async().await;
}

#[tokio::test]
async fn worker_boots_using_process_env_when_config_is_blank_or_unexpanded_template() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };

    // Seed configuration with an unexpanded `${SLACK_BOT_TOKEN}` template that
    // the engine process itself does not have in its environment, causing
    // `configuration::get` to return `EXPAND_FAILED` unless `raw: true` is read.
    let inspector = register_worker(&engine.url, named("slack-env-test-inspector"));
    call(
        &inspector,
        "configuration::ensure",
        json!({
            "id": "slack",
            "name": "Slack",
            "description": "Slack test config",
            "schema": WorkerConfig::json_schema(),
            "initial_value": { "bot_token": "${SLACK_BOT_TOKEN}" },
        }),
    )
    .await
    .expect("seed slack config template");

    let bin = env!("CARGO_BIN_EXE_slack");
    let mut slack_proc = Command::new(bin)
        .arg("--url")
        .arg(&engine.url)
        .env("SLACK_BOT_TOKEN", "xoxb-from-worker-env")
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn slack binary");

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut registered = false;
    while Instant::now() < deadline {
        if let Ok(Some(status)) = slack_proc.try_wait() {
            let out = slack_proc.wait_with_output().expect("read stderr");
            panic!(
                "slack exited early ({status}): {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        if let Ok(list) = call(&inspector, "engine::functions::list", json!({})).await {
            let found = list["functions"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|f| f["function_id"] == "slack::config-status");
            if found {
                registered = true;
                break;
            }
        }
        sleep(Duration::from_millis(100)).await;
    }

    let _ = slack_proc.kill();
    let _ = slack_proc.wait();
    inspector.shutdown_async().await;
    assert!(
        registered,
        "slack worker should boot and register using SLACK_BOT_TOKEN from its own environment"
    );
}
