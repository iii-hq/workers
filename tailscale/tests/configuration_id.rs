//! Boots the worker against a stand-in engine and asks it for its configuration entry id.

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};

const FUNCTION: &str = "tailscale::configuration-id";
const ENTRY: &str = "project-tailscale";
const INVOCATION: &str = "00000000-0000-4000-8000-000000000001";

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn a_renamed_entry_is_the_one_registered_and_the_one_reported() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let _worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_tailscale"))
            // The SDK writes a marker for `iii ps` under $HOME.
            .env("HOME", env!("CARGO_TARGET_TMPDIR"))
            .env("III_URL", &url)
            .env("III_CONFIG_NAME", ENTRY)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let (entry, registration, answer) =
        tokio::time::timeout(Duration::from_secs(20), ask(listener))
            .await
            .expect("the worker registers the function and answers");

    assert_eq!(entry, ENTRY, "the entry the worker registers");
    assert_eq!(registration["metadata"]["internal"], true);
    assert_eq!(answer, json!({ "id": ENTRY }));
}

/// Serves the worker's boot, calls the function once it is registered, and returns the entry id
/// the worker registered its settings under, the function's registration and its answer.
async fn ask(listener: TcpListener) -> (Value, Value, Value) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "stand-in",
        "features": ["observe.v1", "observe.v2"],
    });
    socket.send(Message::text(hello.to_string())).await.unwrap();
    let (mut entry, mut registration) = (Value::Null, Value::Null);
    while let Some(Ok(frame)) = socket.next().await {
        let Message::Text(text) = frame else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap();
        let reply = match frame["type"].as_str() {
            Some("invocationresult") if frame["invocation_id"] == INVOCATION => {
                return (entry, registration, frame["result"].clone());
            }
            Some("registerfunction") if frame["id"] == FUNCTION => {
                registration = frame;
                json!({
                    "type": "invokefunction",
                    "invocation_id": INVOCATION,
                    "function_id": FUNCTION,
                    // The engine adds the caller to a routed call.
                    "data": { "_caller_worker_id": "ade" },
                })
            }
            Some("invokefunction") if frame["invocation_id"].is_string() => {
                let result = match frame["function_id"].as_str() {
                    Some("configuration::ensure") => {
                        entry = frame["data"]["id"].clone();
                        json!({
                            "action": "seeded",
                            "entry": { "id": entry, "value": frame["data"]["initial_value"] },
                        })
                    }
                    Some("configuration::get") => json!({ "value": null }),
                    _ => json!({}),
                };
                json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": frame["function_id"],
                    "result": result,
                })
            }
            _ => continue,
        };
        socket.send(Message::text(reply.to_string())).await.unwrap();
    }
    panic!("the worker closed the connection before it answered");
}
