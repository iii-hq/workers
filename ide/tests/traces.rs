//! What is typed in a terminal, what it shows and the keys to its session go to
//! the page that asked, and nowhere else. The real worker runs a real session
//! against an engine in this process that keeps every frame it is sent, on
//! every connection.
#![cfg(unix)]

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// Typed, and handed to the program. Its first character is no base64 symbol.
const TYPED: &str = "-made-up-Passw0rd-7431";
const PAGE: &str = "iii::shell-ui::pty-output::console-1";

struct Engine {
    /// Every frame the worker sent: the path of its connection, and its bytes.
    wire: Mutex<Vec<(String, Vec<u8>)>>,
    /// What the configuration worker holds.
    configuration: Mutex<Value>,
    to_worker: mpsc::UnboundedSender<Value>,
}

impl Engine {
    async fn start() -> (Arc<Self>, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (to_worker, from_test) = mpsc::unbounded_channel();
        let engine = Arc::new(Self {
            wire: Mutex::default(),
            configuration: Mutex::default(),
            to_worker,
        });
        let from_test = Arc::new(tokio::sync::Mutex::new(from_test));
        let accepting = engine.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(accepting.clone().serve(tcp, from_test.clone()));
            }
        });
        (engine, url)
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
        // The worker looks whether the port answers before it connects.
        let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, seen).await else {
            return;
        };
        let bus = path == "/";
        if bus {
            let hello = json!({ "type": "workerregistered", "worker_id": "ide",
                "features": ["observe.v1", "observe.v2"] });
            let _ = ws.send(Message::Text(hello.to_string().into())).await;
        }
        let mut from_test = match bus {
            true => Some(from_test.lock().await),
            false => None,
        };
        loop {
            let inbound = tokio::select! {
                call = async { from_test.as_mut().unwrap().recv().await }, if bus => {
                    let Some(call) = call else { return };
                    let _ = ws.send(Message::Text(call.to_string().into())).await;
                    continue;
                }
                inbound = ws.next() => inbound,
            };
            let bytes = match inbound {
                Some(Ok(Message::Text(text))) => text.as_bytes().to_vec(),
                Some(Ok(Message::Binary(bytes))) => bytes.to_vec(),
                Some(Ok(_)) => continue,
                _ => return,
            };
            let frame = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
            self.wire.lock().unwrap().push((path.clone(), bytes));
            if !bus || frame["type"] != "invokefunction" || !frame["invocation_id"].is_string() {
                continue;
            }
            let result = match frame["function_id"].as_str().unwrap() {
                "engine::functions::list"
                    if frame["data"]["prefix"] == "iii::background::running" =>
                {
                    json!({"functions":[{"function_id":"iii::background::running"}]})
                }
                "configuration::ensure" => {
                    *self.configuration.lock().unwrap() = frame["data"]["initial_value"].clone();
                    json!({ "action": "seeded" })
                }
                "configuration::get" if frame["data"]["id"] == "ide" => {
                    json!({ "value": *self.configuration.lock().unwrap() })
                }
                _ => json!({ "value": null }),
            };
            let answer = json!({ "type": "invocationresult", "result": result,
                "invocation_id": frame["invocation_id"], "function_id": frame["function_id"] });
            let _ = ws.send(Message::Text(answer.to_string().into())).await;
        }
    }

    /// The first frame of the bus that `is` the one.
    async fn frame(&self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        until(what, || {
            let wire = self.wire.lock().unwrap();
            let bus = wire.iter().filter(|(path, _)| path == "/");
            bus.filter_map(|(_, bytes)| serde_json::from_slice(bytes).ok())
                .find(&is)
        })
        .await
    }

    /// Calls the worker as a page does; the whole answer.
    async fn call(&self, function_id: &str, mut data: Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        if data.is_object() {
            data["_caller_worker_id"] = json!("page");
        }
        self.to_worker
            .send(json!({ "type": "invokefunction", "invocation_id": id,
                "function_id": function_id, "data": data }))
            .unwrap();
        self.frame(function_id, |frame| {
            frame["type"] == "invocationresult" && frame["invocation_id"] == id
        })
        .await
    }

    fn traced(&self, what: &str) -> bool {
        let wire = self.wire.lock().unwrap();
        wire.iter()
            .any(|(path, bytes)| path != "/" && holds(bytes, what))
    }

    /// How many spans of `name` ended. The SDK also tells of each span as it
    /// starts, with no payload yet.
    fn ended(&self, name: &str) -> usize {
        let each = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
        let wire = self.wire.lock().unwrap();
        wire.iter()
            .filter(|(path, _)| path != "/")
            .filter_map(|(_, bytes)| {
                let json = bytes.iter().position(|byte| *byte == b'{')?;
                serde_json::from_slice::<Value>(&bytes[json..]).ok()
            })
            .flat_map(|batch| each(&batch, "resourceSpans"))
            .flat_map(|resource| each(&resource, "scopeSpans"))
            .flat_map(|scope| each(&scope, "spans"))
            .filter(|span| span["name"] == name && span["endTimeUnixNano"] != "0")
            .count()
    }
}

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

async fn until<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    for _ in 0..1200 {
        if let Some(found) = look() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} never came");
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_typed_stays_out_of_traces_and_errors() {
    let (engine, url) = Engine::start().await;
    let folder = tempfile::tempdir().unwrap();
    let log = folder.path().join("log");
    let out = std::fs::File::create(&log).unwrap();
    let _worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_ide"))
            .args(["--url", &url, "--config", "none.yaml"])
            .current_dir(folder.path())
            .env("HOME", folder.path())
            .env("III_ENGINE_WS_URL", &url)
            .env("III_URL", &url)
            // Asked to keep payloads and to log everything.
            .env("III_DISABLE_TRACE_PAYLOADS", "0")
            .env("RUST_LOG", "trace")
            .env_remove("OTEL_ENABLED")
            .env_remove("III_NAMESPACE")
            .env_remove("III_WORKER_NAME")
            .stdout(Stdio::from(out.try_clone().unwrap()))
            .stderr(Stdio::from(out))
            .spawn()
            .unwrap(),
    );

    // Who observed one of these would get the keys typed, or could type.
    for (name, closed) in [
        ("open", true),
        ("write", true),
        ("attach", true),
        ("adopt", true),
        ("sessions", false),
        ("close", false),
    ] {
        let id = format!("shell::pty::{name}");
        let registration = engine
            .frame(&id, |f| f["type"] == "registerfunction" && f["id"] == id)
            .await;
        assert_eq!(
            registration["observable"] == false,
            closed,
            "{registration}"
        );
    }

    let read = "shell::background::running";
    let marker = "foreground-read-marker";
    let answer = engine
        .call(read, json!({"session_id":"s","call_id":"c","run":marker}))
        .await;
    assert_eq!(answer["result"], json!({}));
    until(read, || {
        (engine.ended("execute shell::background::running") > 0).then_some(())
    })
    .await;
    assert!(!engine.traced(marker));

    let open = |args: Value, env: Value| {
        json!({ "cwd": folder.path(), "cols": 80, "rows": 24, "output_function_id": PAGE,
            "program": "sh", "args": args, "env": env })
    };
    let opened = engine
        .call(
            "shell::pty::open",
            open(json!(["-c", "cat", TYPED]), json!({ "MADE_UP": TYPED })),
        )
        .await["result"]
        .take();
    let session = opened["session_id"].clone();
    let write = |data: Value| json!({ "session_id": session, "access_key": opened["access_key"], "data": data });
    let typed = BASE64.encode(TYPED);
    let written = engine.call("shell::pty::write", write(json!(typed))).await;
    assert_eq!(written["result"]["written"], TYPED.len(), "{written}");
    // The page gets the terminal's echo.
    engine.frame("the echo", |f| f["function_id"] == PAGE).await;

    // What is refused is not repeated.
    for (function_id, data) in [
        ("shell::pty::write", write(json!(TYPED))),
        ("shell::pty::write", write(json!(74_317_431))),
        ("shell::pty::open", open(json!(TYPED), Value::Null)),
        ("shell::pty::open", open(Value::Null, json!(TYPED))),
        ("shell::pty::open", json!(TYPED)),
        ("shell::pty::write", json!(TYPED)),
        ("shell::pty::attach", json!(TYPED)),
        ("shell::pty::adopt", json!(TYPED)),
    ] {
        let refused = engine.call(function_id, data).await;
        assert!(refused["error"].is_object(), "{refused}");
        for told in [TYPED, "7431", "45"] {
            let message = refused["error"]["message"].as_str().unwrap();
            assert!(!message.contains(told), "{message}");
        }
    }

    // The keys of a session, and what it showed.
    let target = json!({ "session_id": session, "reconnect_token": opened["reconnect_token"],
        "output_function_id": PAGE, "cols": 80, "rows": 24, "after_sequence": 0 });
    let attached = engine.call("shell::pty::attach", target.clone()).await["result"].take();
    let detach = json!({ "session_id": session, "access_key": attached["access_key"] });
    let detached = engine.call("shell::pty::detach", detach).await;
    assert!(detached["error"].is_null(), "{detached}");
    let adopted = engine.call("shell::pty::adopt", target).await["result"].take();
    assert!(attached["frames"][0]["data"].is_string(), "{attached}");
    let others = json!({ "marker": "kept-for-the-others" });
    engine.call("shell::pty::sessions", others).await;

    for (name, calls) in [
        ("open", 4),
        ("write", 4),
        ("attach", 2),
        ("adopt", 2),
        ("sessions", 1),
    ] {
        let span = format!("execute shell::pty::{name}");
        until(&span, || (engine.ended(&span) >= calls).then_some(())).await;
    }
    assert!(engine.traced("kept-for-the-others"), "nothing was checked");
    for kept in [
        TYPED,
        &typed,
        "74317431",
        opened["access_key"].as_str().unwrap(),
        adopted["access_key"].as_str().unwrap(),
    ] {
        assert!(!engine.traced(kept), "{kept} is in the traces");
    }
    let logged = std::fs::read(&log).unwrap();
    // Which library logs at trace level depends on the system; the SDK's debug
    // lines are there on each.
    assert!(holds(&logged, "DEBUG"), "the log has no debug lines");
    for kept in [TYPED, &typed] {
        assert!(!holds(&logged, kept), "{kept} is in the log");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replaced_harness_gets_one_post_call_hook() {
    const POST: &str = "shell::turns::on-post-call";
    let (engine, url) = Engine::start().await;
    let folder = tempfile::tempdir().unwrap();
    let _worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_ide"))
            .args(["--url", &url, "--config", "none.yaml"])
            .current_dir(folder.path())
            .env("HOME", folder.path())
            .env("III_ENGINE_WS_URL", &url)
            .env("III_URL", &url)
            .env_remove("III_NAMESPACE")
            .env_remove("III_WORKER_NAME")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let hooks = || {
        engine
            .wire
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/")
            .filter_map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).ok())
            .filter(|f| f["type"] == "observe" && f["target"]["function_id"] == POST)
            .collect::<Vec<_>>()
    };
    let first = until("initial hook", || hooks().first().cloned()).await;
    assert_eq!(first["source"]["args"]["changes_result"], false);
    engine
        .to_worker
        .send(
            json!({"type":"observeresult","id":first["id"],"state":"error",
        "error":{"code":"INVALID_ARGS","message":"unknown changes_result"}}),
        )
        .unwrap();
    for n in 1..=2 {
        let next = until("replacement hook", || hooks().get(n).cloned()).await;
        if n == 1 {
            assert!(next["source"]["args"]["changes_result"].is_null());
        } else {
            assert_eq!(next["source"]["args"]["changes_result"], false);
            let old = hooks()[1]["id"].clone();
            let bus: Vec<Value> = engine
                .wire
                .lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path == "/")
                .filter_map(|(_, bytes)| serde_json::from_slice(bytes).ok())
                .collect();
            let removed = bus
                .iter()
                .position(|f| f["type"] == "unobserve" && f["id"] == old)
                .unwrap();
            assert!(removed < bus.iter().position(|f| *f == next).unwrap());
            engine
                .to_worker
                .send(json!({"type":"observerstatechanged","id":old,"state":"disposed","fires":1}))
                .unwrap();
        }
        engine
            .to_worker
            .send(json!({"type":"observeresult","id":next["id"],"state":"active"}))
            .unwrap();
        let answer=engine.call(POST,json!({"session_id":"s","turn_id":"t","call":{"id":format!("c{n}"),"function_id":"shell::exec"}})).await;
        assert_eq!(answer["result"]["decision"], "continue");
        assert_eq!(hooks().len(), n + 1);
    }
}
