//! What comes from a repository goes to who asked and nowhere else. The real
//! `github` binary runs over a fake `gh` against a loopback engine that keeps
//! every byte the worker sends it, on every connection (the bus, the
//! telemetry), and its log at debug. The words of a pull request, its code and
//! its artifacts may be only in the answers.

#![cfg(unix)]

use std::collections::HashMap;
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
type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

struct Engine {
    port: u16,
    wire: Wire,
    to_worker: mpsc::UnboundedSender<Value>,
    answers: Arc<Mutex<HashMap<String, Value>>>,
    registered: Arc<Mutex<Vec<String>>>,
    calls: Mutex<u64>,
}

impl Engine {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            wire: Wire::default(),
            to_worker,
            answers: Arc::default(),
            registered: Arc::default(),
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
                Some("registerfunction") => self
                    .registered
                    .lock()
                    .unwrap()
                    .push(frame["id"].as_str().unwrap().to_string()),
                // No other worker is there: its config is its seed.
                Some("invokefunction") if frame["invocation_id"].is_string() => {
                    let answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": frame["function_id"],
                        "error": { "code": "function_not_found", "message": "not here" },
                    });
                    let _ = ws.send(Message::Text(answer.to_string().into())).await;
                }
                _ => {}
            }
        }
    }

    /// Calls the worker as anybody on the bus does, and gives its answer.
    async fn call(&self, function_id: &str, data: Value) -> String {
        for _ in 0..600 {
            if self
                .registered
                .lock()
                .unwrap()
                .iter()
                .any(|f| f == function_id)
            {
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
        for _ in 0..600 {
            if let Some(answer) = self.answers.lock().unwrap().remove(&id) {
                assert!(answer["error"].is_null(), "{}", answer["error"]["message"]);
                return answer.to_string();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{function_id} never answered");
    }
}

/// The worker's process. It ends with the test, however the test ends.
struct Worker(Child);

impl Worker {
    /// Asks it to stop, and waits until it did: its last spans go out then.
    async fn stop(&mut self) {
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

fn holds(bytes: &[u8], words: &str) -> bool {
    bytes.windows(words.len()).any(|w| w == words.as_bytes())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_repository_holds_is_in_the_answers_and_nowhere_else() {
    let engine = Engine::start().await;
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    std::fs::write(path("day.json"), r#"{"now":"2026-12-18T17:26:00Z"}"#).unwrap();
    let gh = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/demo-gh.py");
    let config = json!({
        "gh_executable": gh,
        "token": path("day.json"),
        "media": { "path": path("media"), "max_mb": 1 },
        "webhooks": { "enabled": false, "storage_path": path("webhooks.sqlite3") },
    });
    std::fs::write(path("config.yaml"), config.to_string()).unwrap();
    let log = std::fs::File::create(path("log")).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_github"))
        .arg("--config")
        .arg(path("config.yaml"))
        .env("III_URL", format!("ws://127.0.0.1:{}", engine.port))
        // Asked to keep payloads and to log more: neither may bring them back.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env("RUST_LOG", "debug")
        .env("HOME", folder.path())
        .stdout(Stdio::from(log.try_clone().unwrap()))
        .stderr(Stdio::from(log))
        .spawn()
        .expect("spawn github");
    let mut worker = Worker(child);

    let shop = |more: Value| {
        let mut data = json!({ "repo": "acme/shop", "number": 482 });
        data.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        data
    };
    const COMMENT: &str = "The page does not wait for it";
    const CODE: &str = "if (n === pauses.length) break";
    const REPORT: &str = "Recorded on staging";
    const LOG: &str = "the warehouse answered 504 five times";
    const MINE: &str = "Seen, and only by the two of us.";
    for (function, data, words) in [
        ("github::item", shop(json!({})), COMMENT),
        ("github::pr::files", shop(json!({ "patches": true })), CODE),
        (
            "github::pr::artifact",
            shop(json!({ "artifact": 1 })),
            REPORT,
        ),
        (
            "github::run::failed-log",
            json!({ "repo": "acme/shop", "run_id": 482001 }),
            LOG,
        ),
        // What a person writes.
        ("github::issue::comment", shop(json!({ "body": MINE })), ""),
        ("github::item", shop(json!({ "fresh": true })), MINE),
    ] {
        let answer = engine.call(function, data).await;
        assert!(answer.contains(words), "{function}: {answer}");
    }

    worker.stop().await;
    let wire = std::mem::take(&mut *engine.wire.lock().unwrap());
    for function in ["github::item", "github::pr::files"] {
        let span = format!("execute {function}");
        assert!(
            wire.iter()
                .any(|(path, bytes)| path == "/otel" && holds(bytes, &span)),
            "the trace of {function} never arrived: nothing was checked"
        );
    }
    let logged = std::fs::read(path("log")).unwrap();
    assert!(
        holds(&logged, "github worker ready"),
        "the log was not kept"
    );
    for words in [COMMENT, CODE, REPORT, LOG, MINE] {
        for (path, bytes) in &wire {
            assert!(
                !holds(bytes, words),
                "{words:?} went to {path}: {}",
                String::from_utf8_lossy(bytes)
            );
        }
        assert!(!holds(&logged, words), "{words:?} is in the log");
    }
}
