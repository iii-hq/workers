//! What a caller asks the judge about stays out of the traces. The real hub runs against a loopback engine that keeps
//! every byte it sends, on every connection, asked by its environment to keep payloads and to log everything.
#![cfg(unix)]

use std::collections::{BTreeMap, HashSet};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// Spelled only here: in the state to judge, and in a message of the conversation.
const STATE: &str = "Zanzibar marmalade";
const SAID: &str = "Kyoto cinnamon";

#[derive(Default)]
struct Seen {
    /// Every frame of a connection for telemetry.
    traces: Vec<Vec<u8>>,
    /// The state, as the provider got it.
    forwarded: Vec<Value>,
    registered: HashSet<String>,
    answers: BTreeMap<String, Value>,
}

struct Engine {
    port: u16,
    seen: Mutex<Seen>,
    to_worker: mpsc::UnboundedSender<Value>,
}

impl Engine {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            seen: Mutex::default(),
            to_worker,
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
        let look = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(tcp, look).await else {
            return;
        };
        if path == "/otel" {
            while let Some(Ok(message)) = socket.next().await {
                let bytes = message.into_data().to_vec();
                self.seen.lock().unwrap().traces.push(bytes);
            }
            return;
        }
        let mut from_test = from_test.lock().await;
        let hello = json!({
            "type": "workerregistered",
            "worker_id": "judge-test",
            "features": ["observe.v1", "observe.v2"],
        });
        let _ = socket.send(Message::text(hello.to_string())).await;
        loop {
            tokio::select! {
                Some(frame) = from_test.recv() => {
                    let _ = socket.send(Message::text(frame.to_string())).await;
                }
                message = socket.next() => {
                    let Some(Ok(message)) = message else { return };
                    if let Message::Text(text) = message {
                        self.take(serde_json::from_str(&text).unwrap());
                    }
                }
            }
        }
    }

    fn take(&self, frame: Value) {
        let mut seen = self.seen.lock().unwrap();
        let text = |key: &str| frame[key].as_str().unwrap_or_default().to_string();
        match frame["type"].as_str() {
            Some("registerfunction") => {
                seen.registered.insert(text("id"));
            }
            Some("invocationresult") => {
                seen.answers.insert(text("invocation_id"), frame);
            }
            Some("invokefunction") if frame["invocation_id"].is_string() => {
                let result = match text("function_id").as_str() {
                    "judge-local-llm::evaluate" => {
                        seen.forwarded.push(frame["data"].clone());
                        json!({ "status": "ok", "model": "small", "results": {
                            "task": { "answers": { "done": { "type": "noul", "noul": 0.9 } } },
                        } })
                    }
                    "configuration::ensure" => json!({
                        "action": "seeded",
                        "entry": { "id": frame["data"]["id"], "value": { "provider": "local-llm" } },
                    }),
                    "configuration::get" => json!({ "value": { "provider": "local-llm" } }),
                    _ => json!({}),
                };
                let answer = json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": frame["function_id"],
                    "result": result,
                });
                self.to_worker.send(answer).unwrap();
            }
            _ => {}
        }
    }

    async fn until<T>(&self, what: &str, mut look: impl FnMut(&Seen) -> Option<T>) -> T {
        for _ in 0..600 {
            if let Some(found) = look(&self.seen.lock().unwrap()) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what} never came");
    }

    async fn call(&self, number: u32, function_id: &str, data: Value) -> Value {
        self.until(function_id, |seen| {
            seen.registered.contains(function_id).then_some(())
        })
        .await;
        let id = format!("00000000-0000-4000-8000-{number:012}");
        let call = json!({
            "type": "invokefunction",
            "invocation_id": id,
            "function_id": function_id,
            "data": data,
        });
        self.to_worker.send(call).unwrap();
        self.until(function_id, |seen| seen.answers.get(&id).cloned())
            .await
    }
}

/// The hub, which never outlives the test, passed or failed.
struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

/// The spans that ended, in a frame of telemetry. One is also sent as it starts, with nothing in it yet.
fn ended(frame: &[u8]) -> Vec<String> {
    let json = frame.iter().position(|byte| *byte == b'{').unwrap_or(0);
    let sent: Value = serde_json::from_slice(&frame[json..]).unwrap_or_default();
    let each = |of: &Value, key: &str| of[key].as_array().cloned().unwrap_or_default();
    each(&sent, "resourceSpans")
        .iter()
        .flat_map(|resource| each(resource, "scopeSpans"))
        .flat_map(|scope| each(&scope, "spans"))
        .filter(|span| span["endTimeUnixNano"] != "0")
        .filter_map(|span| Some(span["name"].as_str()?.to_string()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_judged_goes_to_the_traces() {
    let engine = Engine::start().await;
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("judge.log");
    let out = std::fs::File::create(&log).unwrap();
    let mut worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_judge"))
            .env("HOME", home.path())
            .env("III_URL", format!("ws://127.0.0.1:{}", engine.port))
            .env("JUDGE_PROVIDER", "local-llm")
            // Asked to keep payloads and to log more: neither may bring them back.
            .env("III_DISABLE_TRACE_PAYLOADS", "0")
            .env("RUST_LOG", "trace")
            .env("OTEL_ENABLED", "true")
            .env("NO_PROXY", "127.0.0.1")
            .stdout(Stdio::from(out.try_clone().unwrap()))
            .stderr(Stdio::from(out))
            .spawn()
            .unwrap(),
    );

    let evaluation = json!({ "timeout_ms": 1_000, "evaluations": [{
        "id": "task",
        "state": { "goal": STATE },
        "questions": { "done": { "type": "noul", "instructions": "Is it done?" } },
    }] });
    engine.call(1, "judge::evaluate", evaluation).await;
    let forwarded = engine.seen.lock().unwrap().forwarded.clone();
    assert!(
        forwarded[0].to_string().contains(STATE),
        "the provider gets the state"
    );
    let generate =
        json!({ "messages": [{ "role": "user", "content": [{ "type": "text", "text": SAID }] }] });
    let hook = "judge::mentions::pre-generate";
    engine.call(2, hook, json!({ "generate": generate })).await;
    // An error goes to the traces too: one about a value of the wrong type doesn't quote it.
    let resolve = "judge::mentions::resolve";
    for (number, function_id, wrong) in [
        (3, hook, json!({ "generate": SAID })),
        (4, hook, json!({ "generate": { "messages": SAID } })),
        (5, resolve, json!({ "mentions": SAID })),
        (
            6,
            resolve,
            json!({ "mentions": [{ "name": "kanban", "id": [SAID] }] }),
        ),
    ] {
        let answer = engine.call(number, function_id, wrong).await;
        let error = answer["error"].to_string();
        assert!(error.contains("its schema"), "{answer}");
        assert!(!error.contains(SAID), "{error}");
    }

    for (function_id, calls) in [("judge::evaluate", 1), (hook, 3), (resolve, 2)] {
        let span = format!("execute {function_id}");
        engine
            .until(&format!("the end of each {span}"), |seen| {
                let ended = seen.traces.iter().flat_map(|frame| ended(frame));
                (ended.filter(|name| *name == span).count() == calls).then_some(())
            })
            .await;
    }

    let stopped = Command::new("kill")
        .args(["-TERM", &worker.0.id().to_string()])
        .status()
        .unwrap();
    assert!(stopped.success());
    tokio::task::spawn_blocking(move || worker.0.wait())
        .await
        .unwrap()
        .unwrap();

    let traces = std::mem::take(&mut engine.seen.lock().unwrap().traces);
    let logged = std::fs::read(&log).unwrap();
    assert!(holds(&logged, "judge hub ready"), "the log was not kept");
    for mark in [STATE, SAID] {
        assert!(!holds(&logged, mark), "{mark} went to the log");
        let kept = traces.iter().any(|bytes| holds(bytes, mark));
        assert!(!kept, "{mark} went to the traces");
    }
}
