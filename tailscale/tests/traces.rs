//! A key pasted by mistake goes nowhere. The real `tailscale` binary runs
//! against a loopback engine that keeps every byte the worker sends it, on
//! every connection (the bus, the telemetry), and its log at trace.

#![cfg(unix)]

use std::collections::HashSet;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

const PASTED: &str = "tskey-auth-kMadeUp-PASTED";
const FUNCTIONS: [&str; 5] = [
    "tailscale::keys::list",
    "tailscale::keys::get",
    "tailscale::keys::create",
    "tailscale::keys::delete",
    "tailscale::egress::routes::set",
];

/// A key in every kind of field: text, one of a set, a list, a number, a flag,
/// as a field's name, and in place of the whole input.
fn calls() -> Vec<(&'static str, Value)> {
    let [list, get, create, delete, route] = FUNCTIONS;
    vec![
        (get, json!({ "key_id": PASTED })),
        (delete, json!({ "key_id": PASTED })),
        (create, json!({ "store_as": PASTED })),
        (create, json!({ "store_as": "A", "description": PASTED })),
        (create, json!({ "store_as": "A", "key_type": PASTED })),
        (create, json!({ "store_as": "A", "tags": PASTED })),
        (create, json!({ "store_as": "A", "expiry_seconds": PASTED })),
        (create, json!({ "store_as": "A", PASTED: true })),
        (list, json!({ "all": PASTED })),
        (get, json!(PASTED)),
        (
            route,
            json!({ "route": "a", "exit_nodes": ["x"], "auth_key": PASTED }),
        ),
        (
            route,
            json!({ "route": "a", "exit_nodes": ["x"], "on_down": PASTED }),
        ),
        (
            route,
            json!({ "route": "a", "exit_nodes": ["x"], PASTED: true }),
        ),
        (route, json!({ "route": "a", "exit_nodes": PASTED })),
        (route, json!({ "route": "a", "exit_nodes": [PASTED] })),
        (
            route,
            json!({ "route": "a", "exit_nodes": ["x"], "expected_exit_nodes": [PASTED] }),
        ),
        (
            route,
            json!({ "route": "a", "exit_nodes": ["x"], "hostname": PASTED }),
        ),
        (
            route,
            json!({ "route": "a", "exit_nodes": ["x"], "tag": format!("tag:{PASTED}") }),
        ),
        (route, json!({ "route": PASTED, "exit_nodes": ["x"] })),
        (route, json!(PASTED)),
    ]
}

/// What the worker sent: the path of its connection, and the bytes.
type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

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

/// The ids of these functions' spans that ended, in a frame of telemetry.
fn ended_spans(frame: &[u8]) -> Vec<String> {
    let json = frame.iter().position(|byte| *byte == b'{').unwrap_or(0);
    let sent: Value = serde_json::from_slice(&frame[json..]).unwrap_or_default();
    let each = |of: &Value, key: &str| of[key].as_array().cloned().unwrap_or_default();
    each(&sent, "resourceSpans")
        .iter()
        .flat_map(|resource| each(resource, "scopeSpans"))
        .flat_map(|scope| each(&scope, "spans"))
        .filter(|span| {
            FUNCTIONS
                .iter()
                .any(|function| span["name"] == format!("execute {function}"))
                && span["endTimeUnixNano"] != "0"
        })
        .map(|span| span["spanId"].to_string())
        .collect()
}

/// Serves one connection. On the bus, makes every call once all five functions
/// are registered.
async fn serve(tcp: TcpStream, wire: Wire) {
    let mut path = String::new();
    #[allow(clippy::result_large_err)]
    let seen = |request: &Request, response: Response| {
        path = request.uri().path().to_string();
        Ok(response)
    };
    let Ok(mut socket) = tokio_tungstenite::accept_hdr_async(tcp, seen).await else {
        return;
    };
    let text = |frame: Value| Message::text(frame.to_string());
    let bus = path == "/" || path.is_empty();
    if bus {
        let hello = json!({
            "type": "workerregistered",
            "worker_id": "traces-test",
            "features": ["observe.v1", "observe.v2"],
        });
        socket.send(text(hello)).await.unwrap();
    }
    let mut registered = 0;
    while let Some(Ok(message)) = socket.next().await {
        let bytes = match message {
            Message::Text(text) => text.as_bytes().to_vec(),
            Message::Binary(bytes) => bytes.to_vec(),
            _ => continue,
        };
        let frame: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        wire.lock().unwrap().push((path.clone(), bytes));
        if !bus {
            continue;
        }
        if frame["type"] == "invokefunction" && frame["invocation_id"].is_string() {
            let mut answer = json!({
                "type": "invocationresult",
                "invocation_id": frame["invocation_id"],
                "function_id": frame["function_id"],
            });
            match frame["function_id"].as_str().unwrap() {
                "configuration::ensure" => answer["result"] = json!({}),
                "configuration::get" => answer["result"] = json!({ "value": null }),
                _ => {
                    answer["error"] = json!({ "code": "function_not_found", "message": "not here" })
                }
            }
            socket.send(text(answer)).await.unwrap();
        }
        if frame["type"] == "registerfunction"
            && FUNCTIONS.iter().any(|function| frame["id"] == *function)
        {
            registered += 1;
            if registered == FUNCTIONS.len() {
                for (nth, (function_id, data)) in calls().into_iter().enumerate() {
                    let call = json!({
                        "type": "invokefunction",
                        "invocation_id": invocation(nth),
                        "function_id": function_id,
                        "data": data,
                    });
                    socket.send(text(call)).await.unwrap();
                }
            }
        }
    }
}

fn invocation(nth: usize) -> String {
    format!("00000000-0000-4000-8000-{nth:012}")
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(60), wait)
        .await
        .unwrap_or_else(|_| panic!("never happened: {what}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pasted_key_reaches_no_trace_no_observer_and_no_log() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let wire = Wire::default();
    let accepting = wire.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            tokio::spawn(serve(tcp, accepting.clone()));
        }
    });

    let folder = std::env::temp_dir().join(format!("tailscale-traces-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let log = folder.join("log");
    let out = std::fs::File::create(&log).unwrap();
    let worker = Worker(
        Command::new(env!("CARGO_BIN_EXE_tailscale"))
            .env("III_URL", url)
            .env("HOME", &folder)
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

    let answer = |nth: usize| {
        wire.lock().unwrap().iter().find_map(|(_, bytes)| {
            let frame: Value = serde_json::from_slice(bytes).ok()?;
            (frame["type"] == "invocationresult" && frame["invocation_id"] == invocation(nth))
                .then_some(frame)
        })
    };
    until("every call is answered", || {
        (0..calls().len()).all(|nth| answer(nth).is_some())
    })
    .await;
    for (nth, (function, data)) in calls().into_iter().enumerate() {
        let error = answer(nth).unwrap()["error"].to_string();
        assert!(
            error.contains("invalid_request:"),
            "{function} {data}: {error}"
        );
    }

    // A span is also sent as it starts, with nothing in it yet.
    until("the spans of all calls are there, ended", || {
        let ended: HashSet<String> = wire
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/otel")
            .flat_map(|(_, bytes)| ended_spans(bytes))
            .collect();
        ended.len() == calls().len()
    })
    .await;
    until("the log is kept", || {
        holds(&std::fs::read(&log).unwrap(), "tailscale worker ready")
    })
    .await;
    drop(worker);

    let logged = std::fs::read(&log).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(!holds(&logged, PASTED), "the key is in the log");
    let wire = wire.lock().unwrap();
    for (path, bytes) in wire.iter() {
        let sent = String::from_utf8_lossy(bytes);
        assert!(!holds(bytes, PASTED), "the key went to {path}: {sent}");
    }
    let event = wire
        .iter()
        .filter_map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).ok())
        .find(|frame| {
            frame["type"] == "registerfunction" && frame["id"] == "tailscale::egress::on-changed"
        })
        .expect("the egress event was registered");
    assert_eq!(event["private"], true);
    assert_ne!(event["observable"], false);
    assert_eq!(event["request_format"], event["response_format"]);
    assert_eq!(
        event["request_format"]["properties"]["event_id"]["type"],
        "string"
    );
    for function in FUNCTIONS {
        let hidden = wire.iter().any(|(_, bytes)| {
            let frame: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
            frame["type"] == "registerfunction"
                && frame["id"] == function
                && frame["observable"] == false
        });
        assert!(hidden, "{function} may be observed");
    }
}
