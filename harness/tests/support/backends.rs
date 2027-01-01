//! What the harness needs of other workers to start on a real engine, kept in
//! memory: the state functions and `session::get`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};

use crate::engine::worker_options;

pub type Store = Arc<Mutex<BTreeMap<(String, String), Value>>>;

fn scope_key(data: &Value) -> (String, String) {
    (
        data["scope"].as_str().unwrap_or_default().to_owned(),
        data["key"].as_str().unwrap_or_default().to_owned(),
    )
}

/// State and session stubs: the harness's private accessors over one map,
/// and `session::get` naming every session.
pub async fn stub_backends(url: &str, store: &Store) -> IIIClient {
    let stub = register_worker(url, worker_options("test-backends"));
    for id in ["harness::state::get", "state::get"] {
        let store = store.clone();
        stub.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                let value = store.lock().unwrap().get(&scope_key(&data)).cloned();
                Ok::<_, iii_sdk::Error>(value.unwrap_or(Value::Null))
            }),
        );
    }
    let set_store = store.clone();
    stub.register_function(
        "state::set",
        RegisterFunction::new(move |data: Value| {
            let key = scope_key(&data);
            set_store.lock().unwrap().insert(key, data["value"].clone());
            Ok::<_, iii_sdk::Error>(json!({}))
        }),
    );
    for id in ["harness::state::list", "state::list"] {
        let store = store.clone();
        stub.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                let scope = data["scope"].as_str().unwrap_or_default().to_owned();
                let values: Vec<Value> = store
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|((s, _), _)| *s == scope)
                    .map(|(_, value)| value.clone())
                    .collect();
                Ok::<_, iii_sdk::Error>(json!({ "values": values }))
            }),
        );
    }
    let cas_store = store.clone();
    stub.register_function(
        "harness::state::compare-and-set",
        RegisterFunction::new(move |data: Value| {
            let key = scope_key(&data);
            let mut store = cas_store.lock().unwrap();
            let current = store.get(&key).cloned().unwrap_or(Value::Null);
            if data.get("expected").unwrap_or(&Value::Null) != &current {
                return Ok::<_, iii_sdk::Error>(json!({ "swapped": false, "current": current }));
            }
            if data["value"].is_null() {
                store.remove(&key);
            } else {
                store.insert(key, data["value"].clone());
            }
            Ok(json!({ "swapped": true }))
        }),
    );
    stub.register_function(
        "session::get",
        RegisterFunction::new(|data: Value| {
            Ok::<_, iii_sdk::Error>(json!({ "meta": { "session_id": data["session_id"] } }))
        }),
    );
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("backends registered");
    stub
}
