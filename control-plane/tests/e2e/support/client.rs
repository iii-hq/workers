//! A connected test client and bounded waits.

use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, Error, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

pub async fn connect(url: &str, name: &str) -> Arc<IIIClient> {
    let iii = Arc::new(register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.into(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if call(&iii, "engine::workers::list", json!({})).await.is_ok() {
            return iii;
        }
    }
    panic!("could not connect {name} to {url}");
}

pub async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    call_for(iii, function_id, payload, 20_000).await
}

pub async fn call_for(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
}

/// `call`, but a refusal or error fails the test with the function id.
pub async fn ok(iii: &IIIClient, function_id: &str, payload: Value) -> Value {
    call(iii, function_id, payload.clone())
        .await
        .unwrap_or_else(|e| panic!("{function_id} {payload} failed: {e}"))
}

/// Waits (bounded) until `check` returns `Some`.
pub async fn until<T, F, Fut>(seconds: u64, mut check: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(found) = check().await {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Waits until the engine knows `function_id`.
pub async fn wait_function(iii: &IIIClient, function_id: &str, seconds: u64) {
    let found = until(seconds, || async {
        call(
            iii,
            "engine::functions::info",
            json!({ "function_id": function_id }),
        )
        .await
        .ok()
    })
    .await;
    assert!(found.is_some(), "{function_id} was not registered in time");
}

/// Waits until `control-plane::status` answers `ready`.
pub async fn wait_ready(iii: &IIIClient, seconds: u64) -> Value {
    let status = until(seconds, || async {
        let status = call(iii, "control-plane::status", json!({})).await.ok()?;
        (status["state"] == "ready").then_some(status)
    })
    .await;
    status.expect("the control plane did not become ready")
}

/// Every activity of `filter`, across pages.
pub async fn list_all(iii: &IIIClient, filter: Value) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let page = ok(
            iii,
            "control-plane::activities::list",
            json!({ "filter": filter, "limit": 500, "cursor": cursor }),
        )
        .await;
        all.extend(page["activities"].as_array().cloned().unwrap_or_default());
        if page["cursor"].is_null() {
            return all;
        }
        cursor = page["cursor"].clone();
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}
