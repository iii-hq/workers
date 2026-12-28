//! Deps on a fake engine: a state store in memory, and `answer` for every
//! function of another worker (`None` is one that is not there).

#[path = "../../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::HashMap;
use std::sync::Arc;

use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::deps::Deps;

pub async fn deps<F>(
    cfg: WorkerConfig,
    state: &[(&str, Value)],
    answer: F,
) -> (Deps, fake_engine::FakeEngine)
where
    F: Fn(&str, &Value) -> Option<Value> + Send + Sync + 'static,
{
    let mut state: HashMap<String, Value> = state
        .iter()
        .map(|(key, value)| (key.to_string(), value.clone()))
        .collect();
    let engine = fake_engine::start(move |message| {
        if message["type"] != "invokefunction" {
            return Vec::new();
        }
        let function = message["function_id"].as_str().unwrap();
        let data = &message["data"];
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let result = match function {
            "state::get" => Some(state.get(&key).cloned().unwrap_or(Value::Null)),
            "state::set" => {
                state.insert(key, data["value"].clone());
                Some(Value::Null)
            }
            // The SDK's own.
            own if own.starts_with("engine::") => Some(Value::Null),
            other => answer(other, data),
        };
        let mut reply = json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"], "function_id": function });
        match result {
            Some(result) => reply["result"] = result,
            None => {
                reply["error"] = json!({ "code": "function_not_found", "message": "not found" })
            }
        }
        vec![reply]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let deps = Deps::with_secret_fetch(
        iii,
        Arc::new(RwLock::new(Arc::new(cfg))),
        super::support::standin::fetch(Arc::default()),
    );
    (deps, engine)
}
