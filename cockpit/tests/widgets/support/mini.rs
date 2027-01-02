//! An engine of a few lines, one socket: what a worker asks it to observe, what
//! it calls, and what a test has it say.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

pub struct Mini {
    pub url: String,
    seen: Arc<Mutex<Vec<Value>>>,
    says: mpsc::UnboundedSender<Value>,
}

/// What it answers `frame` with, and `session::get` with `talk`.
fn answer(frame: &Value, talk: &Value) -> Value {
    let id = &frame["id"];
    match frame["type"].as_str().unwrap_or_default() {
        "registerfunction" => {
            json!({ "type": "functionregistered", "id": id, "namespace": "default",
            "revision": 1, "local_dispatch": false, "observers": [] })
        }
        "observe" => json!({ "type": "observeresult", "id": id, "state": "active" }),
        "unobserve" => {
            json!({ "type": "observerstatechanged", "id": id, "state": "disposed", "fires": 0 })
        }
        "invokefunction" if frame["function_id"] == "session::get" => {
            json!({ "type": "invocationresult", "invocation_id": frame["invocation_id"],
            "function_id": "session::get", "result": talk })
        }
        "invokefunction" if !frame["invocation_id"].is_null() => {
            json!({ "type": "invocationresult", "invocation_id": frame["invocation_id"],
            "function_id": frame["function_id"], "result": null })
        }
        _ => Value::Null,
    }
}

impl Mini {
    /// Every conversation is there.
    pub async fn start() -> Self {
        Self::with_talk(json!({ "meta": { "status": "idle" } })).await
    }

    pub async fn with_talk(talk: Value) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
        let (says, mut to_say) = mpsc::unbounded_channel();
        let kept = seen.clone();
        tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            let text = |frame: Value| Message::Text(frame.to_string().into());
            let hello = json!({ "type": "workerregistered", "worker_id": "w",
                "features": ["observe.v1", "observe.v2"] });
            socket.send(text(hello)).await.unwrap();
            loop {
                tokio::select! {
                    Some(frame) = to_say.recv() => socket.send(text(frame)).await.unwrap(),
                    frame = socket.next() => {
                        let Some(Ok(frame)) = frame else { return };
                        let Ok(frame) = serde_json::from_str(frame.to_text().unwrap_or_default()) else { continue };
                        let answer = answer(&frame, &talk);
                        kept.lock().unwrap().push(frame);
                        if !answer.is_null() {
                            socket.send(text(answer)).await.unwrap();
                        }
                    }
                }
            }
        });
        Self { url, seen, says }
    }

    pub fn say(&self, frame: Value) {
        self.says.send(frame).unwrap();
    }

    /// Calls `function_id`, as what its observer `observer` is delivered.
    pub fn deliver(&self, function_id: &str, observer: &str, data: Value) {
        self.say(
            json!({ "type": "invokefunction", "function_id": function_id,
            "invocation_id": uuid::Uuid::new_v4().to_string(),
            "activation": { "observer_id": observer, "activation_id": "a1" }, "data": data }),
        );
    }

    pub fn all(&self, is: impl Fn(&Value) -> bool) -> Vec<Value> {
        let seen = self.seen.lock().unwrap();
        seen.iter().filter(|frame| is(frame)).cloned().collect()
    }

    pub async fn wait(&self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            if let Some(found) = self.all(&is).pop() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{what} never came: {:#?}", self.all(|_| true));
    }
}

/// `output` of one call of `function_id`, as iii delivers it.
pub fn observed(observer: &str, function_id: &str, input: Value, output: Value) -> Value {
    json!({ "observer_id": observer, "activation_id": "a1", "function_id": function_id,
        "invocation_id": "i1", "status": "success", "started_at_ms": 1, "duration_ms": 1.0,
        "input": input, "output": output })
}
