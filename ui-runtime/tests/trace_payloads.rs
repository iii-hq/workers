//! What a person types in a worker's screen, and what the screen shows, stay out of the traces. The real
//! `ui-runtime` binary runs against a loopback engine that keeps every byte the worker sends it, on every
//! connection, asked by its environment to keep payloads and to log everything. Only the calls and the VM's events
//! may hold any of it.

#![cfg(unix)]

use std::collections::{HashMap, HashSet};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use iii_ui_runtime::sha256_hex;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as Ws;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const VM: &str = "trace-1";
const NS: &str = "acme";
const BUNDLE_PATH: &str = "acme/app.js";

/// Typed by the person, in an event of the screen.
const TYPED: &str = "Zanzibar marmalade";
/// Put by a caller where a number, a text or an id goes.
const MISPLACED: &str = "Lisbon-umbrella";
/// The script's own, spelled only by the running script: in a prop of the tree, in what it answers an event with,
/// in a line of its console and in an error it doesn't catch.
const SHOWN: &str = "Tromso porcelain";
const ANSWERED: &str = "Kyoto cinnamon";
const LOGGED: &str = "Quito velvet";
const THROWN: &str = "Bergen saffron";

const BUNDLE: &str = r#"
const word = (...parts) => parts.join('');
__vm_receive = function (m) {
  for (const e of JSON.parse(m)) {
    if (e[1] === 'throw') throw new Error(word('no such order: Ber', 'gen saf', 'fron'));
    console.log(word('Qui', 'to vel', 'vet'));
    __host_send([[1, e, word('Kyo', 'to cinna', 'mon')]]);
  }
};
__host_send([[23, { sdk: 'test' }], [2, 7, { text: word('Trom', 'so porce', 'lain') }]]);
"#;

/// Every frame the worker sent: the path of its connection, and its bytes.
type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

struct Engine {
    port: u16,
    wire: Wire,
    /// Frames for the worker's bus connection.
    to_worker: mpsc::UnboundedSender<Value>,
    answers: Mutex<HashMap<String, Value>>,
    registered: Mutex<HashSet<String>>,
}

impl Engine {
    async fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            port: listener.local_addr().unwrap().port(),
            wire: Wire::default(),
            to_worker,
            answers: Mutex::default(),
            registered: Mutex::default(),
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
        let mut from_test = if bus {
            let hello = json!({
                "type": "workerregistered",
                "worker_id": "ui-runtime-test",
                "features": ["observe.v1", "observe.v2", "observe.capture", "local-dispatch.v1"],
            });
            let _ = ws.send(Ws::text(hello.to_string())).await;
            Some(from_test.lock().await)
        } else {
            None
        };
        loop {
            let inbound = tokio::select! {
                outbound = async { from_test.as_mut().unwrap().recv().await }, if bus => {
                    let Some(outbound) = outbound else { return };
                    let _ = ws.send(Ws::text(outbound.to_string())).await;
                    continue;
                }
                inbound = ws.next() => inbound,
            };
            let Some(Ok(message)) = inbound else { return };
            let bytes = match &message {
                Ws::Text(text) => text.as_bytes().to_vec(),
                Ws::Binary(bytes) => bytes.to_vec(),
                _ => continue,
            };
            self.wire
                .lock()
                .unwrap()
                .push((path.clone(), bytes.clone()));
            if let Some(frame) = bus
                .then(|| serde_json::from_slice::<Value>(&bytes).ok())
                .flatten()
            {
                self.take(frame);
            }
        }
    }

    /// The engine's part: it answers for the worker whose screen it is, and hands a call to one of ui-runtime's own
    /// functions (its events, its fence) back to it.
    fn take(&self, frame: Value) {
        let text = |key: &str| frame[key].as_str().unwrap_or_default().to_string();
        match frame["type"].as_str() {
            Some("registerfunction") => {
                self.registered.lock().unwrap().insert(text("id"));
            }
            Some("invocationresult") => {
                let id = text("invocation_id");
                if text("function_id").starts_with("ui-runtime::fence") {
                    self.to_worker.send(frame).unwrap();
                } else {
                    self.answers.lock().unwrap().insert(id, frame);
                }
            }
            Some("invokefunction") if text("function_id").starts_with("ui-runtime::") => {
                self.to_worker.send(frame).unwrap();
            }
            Some("invokefunction") if frame["invocation_id"].is_string() => {
                let result = match text("function_id").as_str() {
                    "engine::functions::list" => json!({ "functions": [{
                        "function_id": format!("{NS}::native-ui"),
                        "namespace": "default",
                        "metadata": { "native_ui": { "v": 1, "bundle": {
                            "path": BUNDLE_PATH,
                            "hash": sha256_hex(BUNDLE.as_bytes()),
                            "size": BUNDLE.len(),
                        } } },
                    }] }),
                    "acme::native-ui" => json!({ "content": BUNDLE }),
                    _ => Value::Null,
                };
                self.to_worker
                    .send(json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": frame["function_id"],
                        "result": result,
                    }))
                    .unwrap();
            }
            _ => {}
        }
    }

    async fn until<T>(&self, what: &str, mut look: impl FnMut(&Self) -> Option<T>) -> T {
        for _ in 0..600 {
            if let Some(found) = look(self) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{what} never came");
    }

    /// Calls the worker as the app does; the whole answer.
    async fn call(&self, number: u32, function_id: &str, data: Value) -> Value {
        let id = format!("00000000-0000-4000-8000-{number:012}");
        self.to_worker
            .send(json!({
                "type": "invokefunction",
                "invocation_id": id,
                "function_id": function_id,
                "data": data,
            }))
            .unwrap();
        self.until(function_id, |engine| {
            engine.answers.lock().unwrap().get(&id).cloned()
        })
        .await
    }

    /// The VM's event that holds `what`.
    async fn event(&self, what: &str) {
        self.until(what, |engine| {
            let wire = engine.wire.lock().unwrap();
            wire.iter()
                .any(|(path, bytes)| path != "/otel" && holds(bytes, what))
                .then_some(())
        })
        .await;
    }
}

/// The worker under test, which never outlives it, passed or failed.
struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Whether `bytes` hold `what`, as text or inside a base64, wherever it would start there.
fn holds(bytes: &[u8], what: &str) -> bool {
    let base64 = (0..3).map(|before| {
        let padded = [&vec![0; before], what.as_bytes()].concat();
        let whole = padded.len() / 3 * 3;
        let text = base64::engine::general_purpose::STANDARD.encode(&padded[..whole]);
        text[if before == 0 { 0 } else { 4 }..].to_string()
    });
    base64.chain([what.to_string()]).any(|mark| {
        bytes
            .windows(mark.len())
            .any(|window| window == mark.as_bytes())
    })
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
async fn nothing_typed_or_shown_goes_to_the_traces() {
    let engine = Engine::start().await;
    let log = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("trace-payloads-{}.log", std::process::id()));
    let out = std::fs::File::create(&log).unwrap();
    let worker = Command::new(env!("CARGO_BIN_EXE_ui-runtime"))
        .env("III_URL", format!("ws://127.0.0.1:{}", engine.port))
        // Asked to keep payloads and to log more: neither may bring them back.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env("RUST_LOG", "trace")
        .env_remove("OTEL_ENABLED")
        .env("NO_PROXY", "127.0.0.1")
        .env("HOME", env!("CARGO_TARGET_TMPDIR"))
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .expect("spawn ui-runtime");
    let mut worker = Worker(worker);
    let functions = [
        "ui-runtime::open",
        "ui-runtime::post",
        "ui-runtime::on-vm-event",
    ];
    for function_id in functions {
        engine
            .until(function_id, |engine| {
                let registered = engine.registered.lock().unwrap();
                registered.contains(function_id).then_some(())
            })
            .await;
    }

    let opened = engine
        .call(
            1,
            "ui-runtime::open",
            json!({ "vm_id": VM, "ns": NS, "hash": sha256_hex(BUNDLE.as_bytes()) }),
        )
        .await;
    assert_eq!(opened["result"]["lease_ms"], 20_000, "{opened}");
    engine.event(SHOWN).await;

    let entry = |entry: Value| json!([{ "text": entry.to_string() }]);
    let typed = entry(json!([4, "change", TYPED]));
    let posted = engine
        .call(
            2,
            "ui-runtime::post",
            json!({ "vm_id": VM, "seq": 0, "entries": typed }),
        )
        .await;
    assert_eq!(posted["result"], json!({}), "{posted}");
    // The app gets it all: what the person typed, which the script sent back, its own words and its console's.
    engine.event(ANSWERED).await;
    engine.event(TYPED).await;
    engine.event(LOGGED).await;

    let wrong = [
        json!({ "vm_id": VM, "seq": MISPLACED, "entries": [] }),
        json!({ "vm_id": VM, "seq": 1, "entries": MISPLACED }),
        json!({ "vm_id": VM, "seq": 1, "entries": [{ "text": "[]", "drop": MISPLACED }] }),
        json!({ "vm_id": VM, "seq": 1, "entries": [{ "text": MISPLACED }] }),
        json!({ "vm_id": MISPLACED, "seq": 1, "entries": [] }),
        json!(MISPLACED),
    ];
    let mut kept = Vec::new();
    for (number, data) in (3..).zip(wrong) {
        let refused = engine.call(number, "ui-runtime::post", data.clone()).await;
        let error = &refused["error"]["message"];
        assert!(error.is_string(), "{data}: {refused}");
        if holds(error.to_string().as_bytes(), MISPLACED) {
            kept.push(format!("a value in a wrong field, in the error {error}"));
        }
    }

    let thrown = entry(json!([4, "throw", TYPED]));
    for number in 0..8 {
        let data = json!({ "vm_id": VM, "seq": 1 + number, "entries": thrown });
        engine.call(30 + number, "ui-runtime::post", data).await;
    }
    engine.event(THROWN).await;

    // The events are as many as the VM sent; the calls, as many as were made here.
    for (function_id, calls) in functions.into_iter().zip([1..=1, 15..=15, 1..=usize::MAX]) {
        let span = format!("execute {function_id}");
        engine
            .until(&format!("the end of each {span}"), |engine| {
                let wire = engine.wire.lock().unwrap();
                let frames = wire.iter().filter(|(path, _)| path == "/otel");
                let ended = frames.flat_map(|(_, frame)| ended(frame));
                let ended = ended.filter(|name| *name == span).count();
                calls.contains(&ended).then_some(())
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

    let wire = std::mem::take(&mut *engine.wire.lock().unwrap());
    let traces: Vec<_> = wire.iter().filter(|(path, _)| path == "/otel").collect();
    let logged = std::fs::read(&log).unwrap();
    std::fs::remove_file(&log).unwrap();
    assert!(holds(&logged, "ui-runtime ready"), "the log was not kept");
    assert!(holds(&logged, "vm failed"), "the VM never failed");
    let marks = [
        ("what the person typed", TYPED),
        ("a value in a wrong field", MISPLACED),
        ("a prop of the tree", SHOWN),
        ("the script's answer", ANSWERED),
        ("the script's console", LOGGED),
        ("the script's error", THROWN),
    ];
    for (what, mark) in marks {
        if traces.iter().any(|(_, bytes)| holds(bytes, mark)) {
            kept.push(format!("{what}, in the traces"));
        }
        if holds(&logged, mark) {
            kept.push(format!("{what}, in the log"));
        }
    }
    assert!(kept.is_empty(), "kept: {kept:#?}");
    // An error is still told there, by what was expected and where.
    let told = "entries[0].drop: expected a boolean";
    assert!(
        traces.iter().any(|(_, bytes)| holds(bytes, told)),
        "the traces don't say what was wrong"
    );
}
