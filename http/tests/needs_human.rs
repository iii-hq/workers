//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.
mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::fake_engine::FakeEngine;
use iii_http::config::RestApiConfig;
use iii_http::{boot, configuration};
use serde_json::{Value, json};

#[tokio::test]
async fn every_function_carries_exactly_its_mark() {
    let engine = FakeEngine::start().await;
    // It registers its function first. The settings it asks for after that,
    // this engine doesn't keep.
    let _ = configuration::register_config(&engine.iii, None).await;
    let config = RestApiConfig {
        host: "127.0.0.1".into(),
        port: 0,
        ..Default::default()
    };
    let boot = boot::start(engine.iii.clone(), config).await.unwrap();
    let _reload = configuration::register_config_observer(
        &engine.iii,
        boot.config.clone(),
        boot.hot_router.clone(),
        boot.control.clone(),
        boot.apply_lock.clone(),
    );
    configuration::register_listener_status(
        &engine.iii,
        boot.config.clone(),
        boot.hot_router.clone(),
        boot.apply_lock.clone(),
    );
    configuration::register_status(&engine.iii, boot.control.clone(), boot.apply_lock.clone());

    let expected: BTreeMap<String, Value> = [
        ("http::status", json!(false)),
        // Not marked.
        ("http::configuration-id", Value::Null),
        ("http::on-config-change", Value::Null),
        ("http::on-request", Value::Null),
        ("http::webhook-listener::status", Value::Null),
    ]
    .into_iter()
    .map(|(id, mark)| (id.to_string(), mark))
    .collect();
    // Done when all are there and no other came for a while.
    let _ = tokio::time::timeout(Duration::from_secs(10), async {
        let mut before = 0;
        loop {
            let now = engine.registrations().len();
            if now >= expected.len() && now == before {
                break;
            }
            before = now;
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    })
    .await;
    let registered: BTreeMap<String, Value> = engine
        .registrations()
        .into_iter()
        .map(|(id, frame)| (id, frame["metadata"]["needs_human"].clone()))
        .collect();
    assert_eq!(registered, expected);
    boot.shutdown().await;
    engine.shutdown().await;
}
