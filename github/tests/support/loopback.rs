//! The real `github` binary over a fake `gh`, against a loopback engine that
//! keeps every byte the worker sends it, on every connection.

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// What is on the wire: the path of its connection, and its bytes.
pub type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

pub struct Engine {
    pub port: u16,
    pub wire: Wire,
    to_worker: mpsc::UnboundedSender<Value>,
    answers: Arc<Mutex<HashMap<String, Value>>>,
    registered: Arc<Mutex<Vec<String>>>,
    metadata: Arc<Mutex<HashMap<String, Value>>>,
    /// What the configuration worker says; without it there is none.
    pub configuration: Arc<Mutex<Option<Value>>>,
    calls: Mutex<u64>,
}

impl Engine {
    pub async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            wire: Wire::default(),
            to_worker,
            answers: Arc::default(),
            registered: Arc::default(),
            metadata: Arc::default(),
            configuration: Arc::default(),
            calls: Mutex::new(0),
        });
        let from_test = Arc::new(tokio::sync::Mutex::new(from_test));
        let accepting = engine.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(accepting.clone().serve(tcp, from_test.clone()));
            }
        });
        engine
    }

    async fn serve(
        self: Arc<Self>,
        tcp: TcpStream,
        from_test: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
    ) {
        let mut path = String::new();
        #[allow(clippy::result_large_err)]
        let seen = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, seen).await else {
            return;
        };
        let bus = path == "/" || path.is_empty();
        if bus {
            let hello = json!({
                "type": "workerregistered",
                "worker_id": "github-test",
                "features": ["observe.v1", "observe.v2"],
            });
            ws.send(Message::Text(hello.to_string().into()))
                .await
                .unwrap();
        }
        let mut from_test = if bus {
            Some(from_test.lock().await)
        } else {
            None
        };
        loop {
            let inbound = tokio::select! {
                outbound = async { from_test.as_mut().unwrap().recv().await }, if bus => {
                    let Some(outbound) = outbound else { return };
                    let _ = ws.send(Message::Text(outbound.to_string().into())).await;
                    continue;
                }
                inbound = ws.next() => inbound,
            };
            let Some(Ok(message)) = inbound else { return };
            let bytes = match &message {
                Message::Text(text) => text.as_bytes().to_vec(),
                Message::Binary(bytes) => bytes.to_vec(),
                _ => continue,
            };
            let frame = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
            if bus && frame["type"] == "invocationresult" {
                let id = frame["invocation_id"].as_str().unwrap().to_string();
                self.answers.lock().unwrap().insert(id, frame);
                continue;
            }
            self.wire.lock().unwrap().push((path.clone(), bytes));
            if !bus {
                continue;
            }
            match frame["type"].as_str() {
                Some("registerfunction") => {
                    let id = frame["id"].as_str().unwrap().to_string();
                    let metadata = frame["metadata"].clone();
                    self.metadata.lock().unwrap().insert(id.clone(), metadata);
                    self.registered.lock().unwrap().push(id);
                }
                // No other worker is there: its config is its seed.
                Some("invokefunction") if frame["invocation_id"].is_string() => {
                    let mut answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": frame["function_id"],
                    });
                    let configuration = self.configuration.lock().unwrap().clone();
                    match configuration.filter(|_| frame["function_id"] == "configuration::get") {
                        Some(value) => answer["result"] = json!({ "value": value }),
                        None => {
                            answer["error"] =
                                json!({ "code": "function_not_found", "message": "not here" });
                        }
                    }
                    let _ = ws.send(Message::Text(answer.to_string().into())).await;
                }
                _ => {}
            }
        }
    }

    /// Calls the worker as anybody on the bus does, and gives its answer or its
    /// error.
    pub async fn ask(&self, function_id: &str, data: Value) -> Result<Value, Value> {
        let known = |list: &Vec<String>| list.iter().any(|f| f == function_id);
        for _ in 0..600 {
            if known(&self.registered.lock().unwrap()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let id = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            format!("00000000-0000-4000-8000-{:012}", *calls)
        };
        self.to_worker
            .send(json!({
                "type": "invokefunction",
                "invocation_id": id,
                "function_id": function_id,
                "data": data,
            }))
            .unwrap();
        for _ in 0..3000 {
            if let Some(mut answer) = self.answers.lock().unwrap().remove(&id) {
                return match answer["error"].take() {
                    Value::Null => Ok(answer["result"].take()),
                    error => Err(error),
                };
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{function_id} never answered");
    }

    /// The metadata it registered with.
    pub fn metadata_of(&self, function_id: &str) -> Value {
        self.metadata.lock().unwrap()[function_id].clone()
    }

    /// Whether the worker registered it so far.
    pub fn has(&self, function_id: &str) -> bool {
        let registered = self.registered.lock().unwrap();
        registered.iter().any(|f| f == function_id)
    }

    /// The same, for what has to go well.
    pub async fn call(&self, function_id: &str, data: Value) -> Value {
        match self.ask(function_id, data).await {
            Ok(answer) => answer,
            Err(error) => panic!("{function_id}: {error}"),
        }
    }
}

/// A moment of the day of the fake `gh`. It is always yesterday: what waits goes
/// back 30 days from now, and one of a fixed date would be past that some day.
pub fn at(time: &str) -> String {
    static YESTERDAY: std::sync::LazyLock<chrono::NaiveDate> =
        std::sync::LazyLock::new(|| (chrono::Utc::now() - chrono::Duration::days(1)).date_naive());
    format!("{}T{time}Z", *YESTERDAY)
}

/// When that day is, for its `gh`.
pub fn now() -> String {
    at("17:26:00")
}

/// The real binary against `engine`, with `folder` as its home and the state of
/// its fake `gh` in `day.json` there.
pub fn worker(engine: &Engine, folder: &Path, more: Value, env: &[(&str, &str)]) -> Worker {
    let path = |name: &str| folder.join(name);
    std::fs::write(path("day.json"), json!({ "now": now() }).to_string()).unwrap();
    let mut config = json!({
        "gh_executable": concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/demo-gh.py"),
        "token": path("day.json"),
        "media": { "path": path("media"), "max_mb": 1 },
        "webhooks": { "enabled": false, "storage_path": path("webhooks.sqlite3") },
    });
    for (key, value) in more.as_object().unwrap() {
        config[key] = value.clone();
    }
    std::fs::write(path("config.yaml"), config.to_string()).unwrap();
    let log = std::fs::File::create(path("log")).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_github"))
        .arg("--config")
        .arg(path("config.yaml"))
        .env("III_URL", format!("ws://127.0.0.1:{}", engine.port))
        .env("HOME", folder)
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .envs(env.iter().copied())
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("spawn github");
    Worker(child)
}

/// The worker's process. It ends with the test, however the test ends.
pub struct Worker(pub Child);

impl Worker {
    /// Asks it to stop, and waits until it did: its last spans go out then.
    pub async fn stop(&mut self) {
        let asked = Command::new("kill")
            .args(["-TERM", &self.0.id().to_string()])
            .status()
            .unwrap();
        assert!(asked.success());
        for _ in 0..600 {
            if self.0.try_wait().unwrap().is_some() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the worker did not stop");
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
