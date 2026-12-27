//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use codex::config::Config;
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const NEEDS_HUMAN: &[&str] = &["codex::run", "codex::start"];

const NOT_MARKED: &[&str] = &["codex::sessions::list", "codex::status", "codex::stop"];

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
        Some("invokefunction") if message["invocation_id"].is_string() => {
            vec![json!({ "type": "invocationresult",
                "invocation_id": message["invocation_id"],
                "function_id": message["function_id"], "result": null })]
        }
        _ => Vec::new(),
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let config = Arc::new(RwLock::new(Arc::new(Config::default())));
    codex::functions::register_all(&iii, config);
    // Sent after the registrations, so its answer means all of them arrived.
    iii.call(CallRequest {
        function_id: "test::registered".into(),
        payload: Value::Null,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .unwrap();

    let expected: BTreeMap<String, Value> = [(NEEDS_HUMAN, json!(true)), (NOT_MARKED, Value::Null)]
        .into_iter()
        .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
        .collect();
    assert_eq!(*registered.lock().unwrap(), expected);
    iii.shutdown_async().await;
}
