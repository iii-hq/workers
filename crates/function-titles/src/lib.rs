//! For a worker's tests: every public function says what a person calls it.
//!
//! That is `metadata.title`, which the iii app and the registry show in place
//! of the description, written for agents. It is 1 to 40 characters on one
//! line, without a period at the end. It begins with a verb ("Skip only the
//! next run"); an event's says what happened ("A run ended"). A function with
//! `metadata.internal` needs none.
//!
//! ```no_run
//! # async fn test(start: fn(std::sync::Arc<iii_sdk::IIIClient>)) {
//! let functions = iii_function_titles::registered(async |iii| start(iii)).await;
//! assert_eq!(iii_function_titles::problems(&functions), [""; 0]);
//! # }
//! ```

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

const MAX_CHARACTERS: usize = 40;

/// The metadata of each function, by the function's id.
pub type Functions = BTreeMap<String, Value>;

/// What a worker registers while `start` runs. It talks to a stand-in for the
/// engine, which writes down the functions and answers every call with an
/// empty list of workers.
pub async fn registered<Started>(start: impl AsyncFnOnce(Arc<IIIClient>) -> Started) -> Functions {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let url = format!("ws://{}", listener.local_addr().expect("its address"));
    let functions = Arc::new(Mutex::new(Functions::new()));
    let engine = tokio::spawn(stand_in(listener, functions.clone()));

    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    // The SDK holds an event's registration back until the engine says that it
    // serves observers, and then sends it after whatever it sent before.
    tokio::time::timeout(Duration::from_secs(10), async {
        while iii.engine_supports_observe().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the stand-in greets the worker");
    let _started = start(iii.clone()).await;
    // Sent after every registration, so its answer comes after them too.
    iii.call(CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new("engine::workers::list", json!({}))
    })
    .await
    .expect("the stand-in answers");
    iii.shutdown_async().await;
    engine.abort();
    std::mem::take(&mut functions.lock().expect("the functions"))
}

async fn stand_in(listener: TcpListener, functions: Arc<Mutex<Functions>>) {
    let (socket, _) = listener.accept().await.expect("the worker connects");
    let mut worker = accept_async(socket).await.expect("a WebSocket");
    let greeting = json!({
        "type": "workerregistered",
        "worker_id": "stand-in",
        "features": ["observe.v1", "observe.v2"],
    });
    worker
        .send(Message::text(greeting.to_string()))
        .await
        .expect("the worker listens");
    while let Some(Ok(message)) = worker.next().await {
        let Message::Text(text) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).expect("a frame is JSON");
        match frame["type"].as_str() {
            Some("registerfunction") => {
                let id = frame["id"].as_str().expect("an id").to_string();
                let metadata = frame["metadata"].clone();
                functions
                    .lock()
                    .expect("the functions")
                    .insert(id, metadata);
            }
            Some("invokefunction") if !frame["invocation_id"].is_null() => {
                let answer = json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": frame["function_id"],
                    "result": { "workers": [] },
                });
                let answer = Message::text(answer.to_string());
                worker.send(answer).await.expect("the worker listens");
            }
            _ => {}
        }
    }
}

/// A line for each public function without a good title.
pub fn problems(functions: &Functions) -> Vec<String> {
    functions
        .iter()
        .filter(|(_, metadata)| metadata["internal"] != json!(true))
        .filter_map(|(id, metadata)| Some(format!("{id}: {}", wrong(&metadata["title"])?)))
        .collect()
}

fn wrong(title: &Value) -> Option<String> {
    let Some(title) = title.as_str().filter(|title| !title.trim().is_empty()) else {
        return Some("metadata.title is missing".to_string());
    };
    let characters = title.chars().count();
    let what = if characters > MAX_CHARACTERS {
        format!("has {characters} characters, more than {MAX_CHARACTERS}")
    } else if title.ends_with('.') {
        "ends in a period".to_string()
    } else if title.trim() != title || title.contains(char::is_control) {
        "is not one plain line".to_string()
    } else {
        return None;
    };
    Some(format!("{title:?} {what}"))
}

#[cfg(test)]
mod tests {
    use iii_sdk::{Error, RegisterFunction};

    use super::*;

    fn function(metadata: Option<Value>) -> RegisterFunction {
        let function = RegisterFunction::new(|input: Value| Ok::<_, Error>(input));
        match metadata {
            Some(metadata) => function.metadata(metadata),
            None => function,
        }
    }

    #[tokio::test]
    async fn sees_what_a_worker_registers_before_and_after_a_call() {
        let functions = registered(async |iii| {
            iii.register_function(
                "acme::one",
                function(Some(json!({ "title": "Pay a bill" }))),
            );
            let listed = iii
                .call(CallRequest::new("engine::workers::list", json!({})))
                .await
                .unwrap();
            assert_eq!(listed, json!({ "workers": [] }));
            iii.register_function("acme::two", function(None));
            iii.register_function("acme::on-paid", function(None).private());
        })
        .await;
        assert_eq!(functions["acme::one"], json!({ "title": "Pay a bill" }));
        assert_eq!(
            problems(&functions),
            [
                "acme::on-paid: metadata.title is missing",
                "acme::two: metadata.title is missing"
            ]
        );
    }

    #[test]
    fn a_title_is_one_short_line_without_a_period() {
        let of = |metadata: Value| problems(&Functions::from([("f".to_string(), metadata)]));
        let titled = |title: &str| of(json!({ "title": title }));
        assert!(titled(&"é".repeat(40)).is_empty());
        assert!(of(json!({ "internal": true })).is_empty());
        assert_eq!(of(Value::Null).len(), 1);
        for wrong in ["", " ", "Pay a bill.", "Pay\na bill", " Pay a bill"] {
            assert_eq!(titled(wrong).len(), 1, "{wrong:?}");
        }
        let long = "a".repeat(41);
        assert_eq!(
            titled(&long),
            [format!("f: {long:?} has 41 characters, more than 40")]
        );
    }
}
