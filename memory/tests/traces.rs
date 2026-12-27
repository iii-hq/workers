//! What a memory says goes to no trace and no log of this worker's, and a
//! question looked for by words alone goes to nobody. The real `memory`
//! binary runs against a loopback engine that keeps every byte the worker
//! sends it, on every connection (the bus, the telemetry), and its log at
//! debug.

use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const MEMORY: &str = "Mira answers for the billing portal.";
const WORDS: &str = "is the billing portal down";
const MEANING: &str = "who should I ask about invoices";
const TITLE: &str = "Release 2.4 and the portal";
/// What somebody sends where a list, a number or a boolean belongs.
const MISPLACED: &str = "Ana is allergic, expected nuts";

struct Engine {
    port: u16,
    data_dir: String,
    /// Every frame the worker sent: the path of its connection, and its bytes.
    wire: Mutex<Vec<(String, Vec<u8>)>>,
    to_worker: mpsc::UnboundedSender<Value>,
    answers: Mutex<HashMap<String, Value>>,
    registered: Mutex<Vec<String>>,
    /// What the worker asked `router::embed`.
    embedded: Mutex<Vec<String>>,
    calls: Mutex<u64>,
}

impl Engine {
    async fn start(data_dir: String) -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            data_dir,
            wire: Mutex::default(),
            to_worker,
            answers: Mutex::default(),
            registered: Mutex::default(),
            embedded: Mutex::default(),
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

    /// What the workers `memory` calls would answer.
    fn reply(&self, function_id: &str, data: &Value) -> Value {
        match function_id {
            "configuration::get" => json!({
                "id": data["id"], "value": { "data_dir": self.data_dir },
            }),
            "session::get" => json!({ "meta": { "session_id": "s", "title": TITLE } }),
            "router::embed" => {
                let texts = data["input"].as_array().unwrap();
                let mut embedded = self.embedded.lock().unwrap();
                embedded.extend(texts.iter().map(|t| t.as_str().unwrap().to_string()));
                json!({
                    "provider": "openai",
                    "model": "text-embedding-3-small",
                    "embeddings": texts.iter().map(|_| [0.6, 0.8]).collect::<Vec<_>>(),
                })
            }
            _ => json!({}),
        }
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
                "worker_id": "memory-test",
                "features": ["observe.v1", "observe.v2"],
            });
            let hello = WsMessage::Text(hello.to_string().into());
            ws.send(hello).await.unwrap();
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
                    let _ = ws.send(WsMessage::Text(outbound.to_string().into())).await;
                    continue;
                }
                inbound = ws.next() => inbound,
            };
            let Some(Ok(message)) = inbound else { return };
            let bytes = match &message {
                WsMessage::Text(text) => text.as_bytes().to_vec(),
                WsMessage::Binary(bytes) => bytes.to_vec(),
                _ => continue,
            };
            self.wire
                .lock()
                .unwrap()
                .push((path.clone(), bytes.clone()));
            let Ok(frame) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if !bus {
                continue;
            }
            match frame["type"].as_str() {
                Some("registerfunction") => self
                    .registered
                    .lock()
                    .unwrap()
                    .push(frame["id"].as_str().unwrap().to_string()),
                Some("invocationresult") => {
                    let id = frame["invocation_id"].as_str().unwrap().to_string();
                    self.answers.lock().unwrap().insert(id, frame);
                }
                Some("invokefunction") if frame["invocation_id"].is_string() => {
                    let function_id = frame["function_id"].as_str().unwrap();
                    let answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": function_id,
                        "result": self.reply(function_id, &frame["data"]),
                    });
                    let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                }
                _ => {}
            }
        }
    }

    async fn registered(&self, function_id: &str) {
        for _ in 0..600 {
            let registered = self.registered.lock().unwrap().clone();
            if registered.iter().any(|f| f == function_id) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{function_id} never registered");
    }

    /// Calls the worker as anybody on the bus does.
    async fn call(&self, function_id: &str, data: Value) -> Value {
        let answer = self.answer(function_id, data).await;
        assert!(answer["error"].is_null(), "{function_id}: {answer}");
        answer["result"].clone()
    }

    async fn answer(&self, function_id: &str, data: Value) -> Value {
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
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{function_id} never answered");
    }

    fn embedded(&self) -> Vec<String> {
        self.embedded.lock().unwrap().clone()
    }
}

/// The worker under test: it ends with the test, one that fails included.
struct Worker(Child);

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
async fn what_a_memory_says_reaches_no_trace_and_a_question_only_whom_it_must() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::start(dir.path().join("store").display().to_string()).await;
    let log = dir.path().join("memory.log");
    let out = std::fs::File::create(&log).unwrap();
    let spawned = Command::new(env!("CARGO_BIN_EXE_memory"))
        .current_dir(dir.path())
        .env("III_URL", format!("ws://127.0.0.1:{}", engine.port))
        // Asked to keep payloads and to log more: neither may bring them back.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env("RUST_LOG", "debug")
        .env("HOME", dir.path())
        .env_remove("III_NAMESPACE")
        .env_remove("III_COMPOSE_DIR")
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .expect("spawn memory");
    let mut worker = Worker(spawned);
    engine.registered("memory::native-ui").await;
    engine.registered("memory::rest").await;

    // Nothing embedded yet: it says so, and names no model.
    let banks = engine.call("memory::bank::list", json!({})).await;
    assert_eq!(banks["embedding"], Value::Null);
    let saved = engine
        .call(
            "memory::save",
            json!({ "bank": "shop", "text": MEMORY, "session_id": "s" }),
        )
        .await;
    assert_eq!(saved["created"], true);
    let listed = engine
        .call("memory::list", json!({ "bank": "shop", "titles": true }))
        .await;
    assert_eq!(listed["memories"][0]["text"], MEMORY);
    assert_eq!(listed["titles"]["s"], TITLE);
    // The memory itself is embedded, off the call that saved it.
    for _ in 0..200 {
        if engine.embedded().iter().any(|t| t == MEMORY) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let words = engine
        .call(
            "memory::preview",
            json!({ "bank": "shop", "query": WORDS, "by_words": true }),
        )
        .await;
    assert_eq!(words["retrieval"], "bm25-entity");
    assert_eq!(words["memories"][0]["memory"]["text"], MEMORY);
    let meaning = engine
        .call(
            "memory::preview",
            json!({ "bank": "shop", "query": MEANING }),
        )
        .await;
    assert_eq!(meaning["retrieval"], "bm25-entity-semantic");
    // Asked again, as a page does when a memory changed: sent once.
    engine
        .call(
            "memory::preview",
            json!({ "bank": "shop", "query": MEANING, "explain": true }),
        )
        .await;
    let embedded = engine.embedded();
    let sent = |question: &str| embedded.iter().filter(|t| *t == question).count();
    assert_eq!((sent(WORDS), sent(MEANING)), (0, 1), "{embedded:?}");
    let banks = engine.call("memory::bank::list", json!({})).await;
    assert_eq!(
        banks["embedding"],
        json!({ "model": "text-embedding-3-small", "provider": "openai", "here": false })
    );
    // A value of the wrong type: it says which field, and not what was in it.
    let wrong = [
        ("memory::save", "entities", "a sequence"),
        ("memory::save", "pinned", "a boolean"),
        ("memory::recall", "limit", "u"),
        ("memory::update", "tags", "a sequence"),
        ("memory::hook::pre-generate", "step", "u64"),
    ];
    for (function_id, field, fits) in wrong {
        let mut data = json!({ "bank": "shop", "text": MEMORY, "query": WORDS, "id": "x" });
        data[field] = json!(MISPLACED);
        let answer = engine.answer(function_id, data).await;
        let said = answer["error"].to_string();
        assert!(!said.contains("Ana"), "{function_id} quotes it: {said}");
        let says = format!("`{field}`: invalid type: string, expected {fits}");
        assert!(said.contains(&says), "{function_id}: {said}");
    }
    let id = &saved["memory"]["id"];
    engine
        .call("memory::delete", json!({ "bank": "shop", "id": id }))
        .await;

    let stopped = Command::new("kill")
        .args(["-INT", &worker.0.id().to_string()])
        .status()
        .unwrap();
    assert!(stopped.success());
    // It says goodbye by itself: its last traces go out then.
    let ended = async {
        while worker.0.try_wait().unwrap().is_none() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), ended)
        .await
        .expect("the worker did not stop");
    let wire = std::mem::take(&mut *engine.wire.lock().unwrap());
    let (bus, traces): (Vec<_>, Vec<_>) = wire
        .into_iter()
        .partition(|(path, _)| path == "/" || path.is_empty());
    assert!(
        bus.iter().any(|(_, bytes)| holds(bytes, MEMORY)),
        "the calls were answered"
    );
    for function_id in ["memory::save", "memory::list", "memory::preview"] {
        let span = format!("execute {function_id}");
        assert!(
            traces.iter().any(|(_, bytes)| holds(bytes, &span)),
            "no trace of {function_id} came: nothing was checked"
        );
    }
    let logged = std::fs::read(&log).unwrap();
    assert!(holds(&logged, "memory ready"), "the log was not kept");
    for words in [MEMORY, WORDS, MEANING, TITLE, MISPLACED, "Ana is"] {
        for (path, bytes) in &traces {
            assert!(!holds(bytes, words), "{words:?} went to {path}");
        }
        assert!(!holds(&logged, words), "{words:?} is in the log");
    }
}
