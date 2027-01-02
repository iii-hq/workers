//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eval::events::EvalEvents;
use eval::functions::register_all;
use eval::runtime::Deps;
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::{Value, json};

const NEEDS_NO_HUMAN: &[&str] = &["eval::recurrence"];

const NOT_MARKED: &[&str] = &[
    "eval::analyze-session",
    "eval::attach-validation",
    "eval::cancel",
    "eval::config",
    "eval::configure",
    "eval::delete",
    "eval::list",
    "eval::on-completed",
    "eval::on-turn-completed",
    "eval::reproduce",
    "eval::result",
    "eval::review",
    "eval::reviews",
    "eval::start-validation",
    "eval::status",
    "eval::step",
    "eval::sweep",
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
        Some("invokefunction") if message["invocation_id"].is_string() => {
            vec![json!({ "type": "invocationresult",
                "invocation_id": message["invocation_id"],
                "function_id": message["function_id"], "result": null })]
        }
        _ => Vec::new(),
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let deps = Deps::new(iii.clone(), EvalEvents::register(&iii));
    register_all(&iii, &deps);
    // Sent after the registrations, so its answer means all of them arrived.
    iii.call(CallRequest {
        function_id: "test::registered".into(),
        payload: Value::Null,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .unwrap();

    let expected: BTreeMap<String, Value> =
        [(NEEDS_NO_HUMAN, json!(false)), (NOT_MARKED, Value::Null)]
            .into_iter()
            .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
            .collect();
    // The SDK registers some functions only once the engine said what it supports:
    // done when all are there and no other came for a while.
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        let mut before = 0;
        loop {
            let now = registered.lock().unwrap().len();
            if now >= expected.len() && now == before {
                break;
            }
            before = now;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
    .await;
    assert_eq!(*registered.lock().unwrap(), expected);
    iii.shutdown_async().await;
}
