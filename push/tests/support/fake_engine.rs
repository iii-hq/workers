//! A one-connection fake engine for bus tests. It acknowledges the worker as
//! an engine with observe v2 (and no local dispatch, so the worker's calls to
//! its own functions travel on the wire), answers some calls itself through
//! `auto`, records every frame and lets the test invoke the worker's
//! functions and wait for frames.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::{accept_async, tungstenite::Message};

type Auto = Box<dyn FnMut(&Value) -> Vec<Value> + Send>;

pub struct FakeEngine {
    pub url: String,
    to_worker: mpsc::UnboundedSender<Value>,
    seen: Arc<std::sync::Mutex<Vec<Value>>>,
    next_id: AtomicU64,
    task: JoinHandle<()>,
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeEngine {
    pub async fn start(auto: impl FnMut(&Value) -> Vec<Value> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (to_worker, mut outbound) = mpsc::unbounded_channel::<Value>();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut auto: Auto = Box::new(auto);
        let task = tokio::spawn({
            let seen = seen.clone();
            async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = accept_async(stream).await.unwrap();
                let registered = json!({
                    "type": "workerregistered",
                    "worker_id": "fake-engine-worker",
                    "features": ["observe.v1", "observe.v2"]
                });
                socket
                    .send(Message::Text(registered.to_string().into()))
                    .await
                    .unwrap();
                loop {
                    tokio::select! {
                        frame = socket.next() => {
                            let Some(Ok(frame)) = frame else { return };
                            let Message::Text(text) = frame else { continue };
                            let value: Value = serde_json::from_str(&text).unwrap();
                            let replies = auto(&value);
                            seen.lock().unwrap().push(value);
                            for reply in replies {
                                socket.send(Message::Text(reply.to_string().into())).await.unwrap();
                            }
                        }
                        Some(frame) = outbound.recv() => {
                            socket.send(Message::Text(frame.to_string().into())).await.unwrap();
                        }
                    }
                }
            }
        });
        Self {
            url,
            to_worker,
            seen,
            next_id: AtomicU64::new(1),
            task,
        }
    }

    /// Every frame the worker sent so far.
    pub fn seen(&self) -> Vec<Value> {
        self.seen.lock().unwrap().clone()
    }

    /// The first frame matching `wanted` the worker sent, waiting for it
    /// when it has not arrived yet.
    pub async fn find(&self, wanted: impl Fn(&Value) -> bool) -> Value {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if let Some(frame) = self.seen().into_iter().find(|f| wanted(f)) {
                    return frame;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the expected frame arrives in time")
    }

    /// Wait until the worker registered `function_id`; its registration.
    pub async fn registered(&self, function_id: &str) -> Value {
        self.find(|f| f["type"] == "registerfunction" && f["id"] == function_id)
            .await
    }

    /// Invoke one of the worker's functions as the engine does; the
    /// `invocationresult` frame.
    pub async fn invoke(&self, function_id: &str, data: Value) -> Value {
        let id = format!(
            "00000000-0000-4000-8000-{:012x}",
            self.next_id.fetch_add(1, Ordering::SeqCst)
        );
        self.to_worker
            .send(json!({
                "type": "invokefunction",
                "invocation_id": id,
                "function_id": function_id,
                "data": data,
            }))
            .unwrap();
        self.find(|f| f["type"] == "invocationresult" && f["invocation_id"] == id.as_str())
            .await
    }
}

/// The reply to a call the worker made, as the engine forwards it.
pub fn result_of(call: &Value, result: Value) -> Value {
    json!({
        "type": "invocationresult",
        "invocation_id": call["invocation_id"],
        "function_id": call["function_id"],
        "result": result,
    })
}

/// A failed reply to a call the worker made.
pub fn error_of(call: &Value, code: &str, message: &str) -> Value {
    json!({
        "type": "invocationresult",
        "invocation_id": call["invocation_id"],
        "function_id": call["function_id"],
        "error": { "code": code, "message": message },
    })
}
