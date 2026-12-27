//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use email::config::WorkerConfig;
use email::configuration::AppState;
use email::events::dispatcher::EngineDispatcher;
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::{Value, json};

const NEEDS_HUMAN: &[&str] = &["email::send"];

const NEEDS_NO_HUMAN: &[&str] = &["email::accounts::list", "email::list"];

/// Nobody decided these yet, or the worker only calls them itself.
const UNDECIDED: &[&str] = &[
    "email::attachment::get",
    "email::flag",
    "email::get",
    "email::move",
    "email::search",
];

#[tokio::test]
async fn every_function_carries_exactly_its_mark() {
    let registered: Arc<Mutex<BTreeMap<String, Value>>> = Arc::default();
    let log = registered.clone();
    let engine = fake_engine::start(move |message| match message["type"].as_str() {
        Some("registerfunction") => {
            log.lock().unwrap().insert(
                message["id"].as_str().unwrap().to_string(),
                message["metadata"]["needs_human"].clone(),
            );
            Vec::new()
        }
        Some("invokefunction") => vec![json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"],
            "function_id": message["function_id"], "result": null })],
        _ => Vec::new(),
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let dispatcher = Arc::new(EngineDispatcher::new(iii.clone()));
    email::handlers::register_all(&iii, &AppState::new(WorkerConfig::default(), dispatcher));
    // Sent after the registrations, so its answer means all of them arrived.
    iii.call(CallRequest {
        function_id: "test::registered".into(),
        payload: Value::Null,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .unwrap();

    let expected: BTreeMap<String, Value> = [
        (NEEDS_HUMAN, json!(true)),
        (NEEDS_NO_HUMAN, json!(false)),
        (UNDECIDED, Value::Null),
    ]
    .into_iter()
    .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
    .collect();
    assert_eq!(*registered.lock().unwrap(), expected);
    iii.shutdown_async().await;
}
