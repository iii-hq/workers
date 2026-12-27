//! Deterministic loopback-only engine for HTTP integration tests. No external
//! service, real engine registration, telemetry endpoint, or skipped assertions.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify, mpsc};
use tokio::task::{JoinHandle, JoinSet};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{Request, Response},
};

struct Channel {
    sender: mpsc::UnboundedSender<Message>,
    receiver: Option<mpsc::UnboundedReceiver<Message>>,
}

#[derive(Default)]
struct State {
    channels: Mutex<HashMap<String, Channel>>,
    config: Mutex<Value>,
    /// `registerfunction` frames for `http::on-request`.
    on_request_registrations: AtomicUsize,
    /// Frames pushed to the worker's (latest) control connection.
    push: StdMutex<Option<mpsc::UnboundedSender<Value>>>,
    /// Observer revision counter, as the engine keeps per function.
    revision: AtomicU64,
    /// `observerack` frames by observer id (the latest one).
    acks: StdMutex<HashMap<String, Value>>,
    acked: Notify,
    /// Function ids the worker registered (`registerfunction`).
    functions: StdMutex<HashSet<String>>,
    /// The latest `registerfunction` frame per function id.
    registrations: StdMutex<HashMap<String, Value>>,
    registered: Notify,
    /// Every `invokefunction` frame the worker sent, in order.
    invocations: StdMutex<Vec<Value>>,
    /// Confirm each registration with `functionregistered { local_dispatch:
    /// true }`, as the engine does: the worker's calls of its own functions
    /// then run in-process.
    local_dispatch: bool,
    /// Channel reader connections: ever opened, and open now.
    readers_opened: AtomicUsize,
    readers_open: AtomicUsize,
}

pub struct FakeEngine {
    pub url: String,
    pub iii: Arc<IIIClient>,
    state: Arc<State>,
    task: JoinHandle<()>,
}

impl FakeEngine {
    /// An engine with observe v2: advertises `observe.v1` and `observe.v2`,
    /// and the test plays the observer lifecycle with
    /// [`FakeEngine::add_observer`] / [`FakeEngine::remove_observer`]. Every
    /// invocation it does not answer itself is echoed back, so the worker
    /// serves it: the server's calls of `http::on-request`, and the deliver
    /// hook's calls through an observer, whose target must be registered on
    /// [`FakeEngine::iii`].
    pub async fn start() -> Self {
        Self::start_with(State::default()).await
    }

    /// [`FakeEngine::start`], confirming every registration for local
    /// dispatch like the engine: the server's calls of `http::on-request`
    /// run in-process, so the fake engine sees none of them.
    pub async fn start_with_local_dispatch() -> Self {
        Self::start_with(State {
            local_dispatch: true,
            ..State::default()
        })
        .await
    }

    async fn start_with(state: State) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let state = Arc::new(state);
        let shared = state.clone();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let (stream, _) = accepted.unwrap();
                        connections.spawn(connection(stream, shared.clone()));
                    }
                    Some(result) = connections.join_next() => { result.unwrap(); }
                }
            }
        });
        let iii = Arc::new(register_worker(&url, InitOptions::default()));
        tokio::time::timeout(Duration::from_secs(5), async {
            while iii.get_connection_state() != iii_sdk::runtime::IIIConnectionState::Connected {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("local fake engine handshake");
        Self {
            url,
            iii,
            state,
            task,
        }
    }

    pub async fn set_config(&self, value: Value) {
        *self.state.config.lock().await = value;
    }

    /// How many channel reader connections the worker opened.
    pub fn readers_opened(&self) -> usize {
        self.state.readers_opened.load(Ordering::SeqCst)
    }

    /// How many channel reader connections are open now.
    pub fn readers_open(&self) -> usize {
        self.state.readers_open.load(Ordering::SeqCst)
    }

    /// How many times the worker registered `http::on-request`.
    pub fn on_request_registrations(&self) -> usize {
        self.state.on_request_registrations.load(Ordering::SeqCst)
    }

    /// The latest `registerfunction` frame per function id.
    pub fn registrations(&self) -> HashMap<String, Value> {
        self.state.registrations.lock().unwrap().clone()
    }

    /// The latest `registerfunction` frame for `function_id`.
    pub fn registration(&self, function_id: &str) -> Option<Value> {
        self.state
            .registrations
            .lock()
            .unwrap()
            .get(function_id)
            .cloned()
    }

    /// The `invokefunction` frames the worker sent for `function_id`, in
    /// order: its calls of that function.
    pub fn calls_of(&self, function_id: &str) -> Vec<Value> {
        self.state
            .invocations
            .lock()
            .unwrap()
            .iter()
            .filter(|frame| frame["function_id"] == function_id)
            .cloned()
            .collect()
    }

    /// The function ids of every `invokefunction` frame the worker sent, in
    /// order.
    pub fn called(&self) -> Vec<String> {
        self.state
            .invocations
            .lock()
            .unwrap()
            .iter()
            .filter_map(|frame| frame["function_id"].as_str().map(str::to_string))
            .collect()
    }

    /// Sends `observeradded` for `function_id` with `observer` (an observer
    /// view: `id`, `target`, `args`, `filters` in normal form) and waits for
    /// the host's `observerack`. Returns the ack's `error`, `None` when the
    /// host accepted the observer.
    pub async fn add_observer(&self, function_id: &str, observer: Value) -> Option<Value> {
        let id = observer["id"].as_str().expect("observer id").to_string();
        // Like the engine: observers of a function are announced once its
        // host registered it.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let registered = self.state.registered.notified();
                if self.state.functions.lock().unwrap().contains(function_id) {
                    return;
                }
                registered.await;
            }
        })
        .await
        .expect("registerfunction");
        let revision = self.state.revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.push(json!({
            "type": "observeradded",
            "function_id": function_id,
            "revision": revision,
            "observer": observer,
        }));
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let acked = self.state.acked.notified();
                if let Some(ack) = self.state.acks.lock().unwrap().get(&id)
                    && ack["revision"].as_u64() == Some(revision)
                {
                    return ack.get("error").cloned();
                }
                acked.await;
            }
        })
        .await
        .expect("observerack")
    }

    /// Sends `observerremoved` for observer `id` of `function_id`.
    pub fn remove_observer(&self, function_id: &str, id: &str) {
        let revision = self.state.revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.push(json!({
            "type": "observerremoved",
            "function_id": function_id,
            "revision": revision,
            "id": id,
        }));
    }

    fn push(&self, frame: Value) {
        let push = self.state.push.lock().unwrap();
        push.as_ref()
            .expect("worker connected")
            .send(frame)
            .expect("worker connection open");
    }

    pub async fn shutdown(self) {
        self.iii.shutdown_async().await;
        self.task.abort();
    }
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

// Tungstenite's handshake callback fixes this error type; boxing would violate its API.
#[expect(clippy::result_large_err)]
async fn connection(stream: TcpStream, state: Arc<State>) {
    let path = Arc::new(StdMutex::new(String::new()));
    let captured = path.clone();
    let socket =
        tokio_tungstenite::accept_hdr_async(stream, move |req: &Request, response: Response| {
            *captured.lock().unwrap() = req.uri().to_string();
            Ok(response)
        })
        .await
        .unwrap();
    let path = path.lock().unwrap().clone();
    let (mut sink, mut source) = socket.split();
    if let Some(channel_path) = path.strip_prefix("/ws/channels/") {
        let id = channel_path.split('?').next().unwrap();
        if path.contains("dir=write") {
            let sender = state.channels.lock().await.get(id).unwrap().sender.clone();
            while let Some(Ok(message)) = source.next().await {
                let closed = message.is_close();
                if sender.send(message).is_err() || closed {
                    break;
                }
            }
        } else {
            let receiver = state
                .channels
                .lock()
                .await
                .get_mut(id)
                .unwrap()
                .receiver
                .take();
            let mut receiver = receiver.expect("one reader per channel");
            state.readers_opened.fetch_add(1, Ordering::SeqCst);
            state.readers_open.fetch_add(1, Ordering::SeqCst);
            loop {
                tokio::select! {
                    message = receiver.recv() => {
                        let Some(message) = message else { break };
                        let closed = message.is_close();
                        if sink.send(message).await.is_err() || closed {
                            break;
                        }
                    }
                    // The reader closed its connection.
                    message = source.next() => match message {
                        Some(Ok(message)) if !message.is_close() => {}
                        _ => break,
                    },
                }
            }
            state.readers_open.fetch_sub(1, Ordering::SeqCst);
        }
        return;
    }

    let (push, mut pushed) = mpsc::unbounded_channel();
    // The SDK's telemetry connection (`/otel`) is not the worker's.
    if !path.starts_with("/otel") {
        *state.push.lock().unwrap() = Some(push);
    }
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "fake-worker",
        "features": ["observe.v1", "observe.v2"],
    });
    if sink
        .send(Message::Text(hello.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    loop {
        let reply = tokio::select! {
            message = source.next() => {
                let Some(Ok(message)) = message else { break };
                let Message::Text(text) = message else {
                    continue;
                };
                reply_to(serde_json::from_str(&text).unwrap(), &state).await
            }
            Some(frame) = pushed.recv() => Some(frame),
        };
        if let Some(reply) = reply
            && sink
                .send(Message::Text(reply.to_string().into()))
                .await
                .is_err()
        {
            break;
        }
    }
}

async fn reply_to(frame: Value, state: &State) -> Option<Value> {
    match frame["type"].as_str().unwrap_or_default() {
        "registerfunction" => {
            let id = frame["id"].as_str().unwrap_or_default().to_string();
            if id == "http::on-request" {
                state
                    .on_request_registrations
                    .fetch_add(1, Ordering::SeqCst);
            }
            state.functions.lock().unwrap().insert(id.clone());
            state
                .registrations
                .lock()
                .unwrap()
                .insert(id.clone(), frame);
            state.registered.notify_waiters();
            state.local_dispatch.then(|| {
                json!({"type": "functionregistered", "id": id, "revision": 0, "local_dispatch": true, "observers": []})
            })
        }
        "invocationresult" => Some(frame),
        "observerack" => {
            let id = frame["id"].as_str().unwrap_or_default().to_string();
            state.acks.lock().unwrap().insert(id, frame);
            state.acked.notify_waiters();
            None
        }
        "invokefunction" => {
            state.invocations.lock().unwrap().push(frame.clone());
            let result = match frame["function_id"].as_str().unwrap() {
                "configuration::get" => Some(json!({"value": state.config.lock().await.clone()})),
                "engine::channels::create" => {
                    let id = uuid::Uuid::new_v4().to_string();
                    let (sender, receiver) = mpsc::unbounded_channel();
                    state.channels.lock().await.insert(
                        id.clone(),
                        Channel {
                            sender,
                            receiver: Some(receiver),
                        },
                    );
                    Some(json!({
                        "writer": {"channel_id": id, "access_key": "local", "direction": "write"},
                        "reader": {"channel_id": id, "access_key": "local", "direction": "read"}
                    }))
                }
                // Keep SDK telemetry local and disabled in this fixture.
                "engine::telemetry::config" => Some(json!({"enabled": false})),
                _ => None,
            };
            Some(match result {
                Some(result) => {
                    json!({"type": "invocationresult", "invocation_id": frame["invocation_id"], "function_id": frame["function_id"], "result": result})
                }
                // Echoed: the worker serves it (its own functions, and
                // calls through an observer to targets it registered).
                None => frame,
            })
        }
        _ => None,
    }
}
