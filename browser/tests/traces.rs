//! What is typed in a page, what a page shows, its pictures and what a fetch
//! takes go to who asked, and nowhere else. The real binary runs against an
//! engine in this process that keeps what it sends as telemetry. No page is
//! needed: a call's input is recorded before the call looks for its tab or for
//! the address to fetch.
#![cfg(unix)]

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

/// Every frame the worker sent: the path of its connection, and its bytes.
type Wire = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
/// What the test sends to the worker.
type Calls = Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>;

async fn serve(tcp: TcpStream, wire: Wire, calls: Calls) {
    let mut path = String::new();
    #[allow(clippy::result_large_err)]
    let seen = |request: &Request, response: Response| {
        path = request.uri().path().to_string();
        Ok(response)
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, seen).await else {
        return;
    };
    let bus = path == "/";
    if bus {
        let hello = json!({ "type": "workerregistered", "worker_id": "browser-test",
            "features": ["observe.v1", "observe.v2"] });
        let _ = ws.send(Message::Text(hello.to_string().into())).await;
    }
    let mut calls = match bus {
        true => Some(calls.lock().await),
        false => None,
    };
    loop {
        let inbound = tokio::select! {
            call = async { calls.as_mut().unwrap().recv().await }, if bus => {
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
        wire.lock().unwrap().push((path.clone(), bytes));
        // No other worker is there, and nothing is stored.
        if bus && frame["type"] == "invokefunction" && frame["invocation_id"].is_string() {
            let answer = json!({ "type": "invocationresult", "result": { "value": null },
                "invocation_id": frame["invocation_id"], "function_id": frame["function_id"] });
            let _ = ws.send(Message::Text(answer.to_string().into())).await;
        }
    }
}

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

/// Waits for the first frame of the bus that `is` the one.
async fn frame(wire: &Wire, what: &str, is: impl Fn(&Value) -> bool) {
    for _ in 0..1200 {
        let found = wire
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/")
            .filter_map(|(_, bytes)| serde_json::from_slice(bytes).ok())
            .any(|frame| is(&frame));
        if found {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} never came");
}

/// The worker and its home, gone when the test ends, also when it fails.
struct Worker(std::process::Child, std::path::PathBuf);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn typed_text_and_pictures_stay_out_of_the_traces() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let wire = Wire::default();
    let (to_worker, calls) = mpsc::unbounded_channel();
    let accepted = wire.clone();
    tokio::spawn(async move {
        let calls = Arc::new(tokio::sync::Mutex::new(calls));
        while let Ok((tcp, _)) = listener.accept().await {
            tokio::spawn(serve(tcp, accepted.clone(), calls.clone()));
        }
    });

    let home =
        std::env::temp_dir().join(format!("browser-traces-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&home).unwrap();
    let worker = Command::new(env!("CARGO_BIN_EXE_browser"))
        .args(["--url", &url])
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .env("III_COMPOSE_DIR", &home)
        // Asked to keep payloads.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env_remove("OTEL_ENABLED")
        .env_remove("III_NAMESPACE")
        .env_remove("III_WORKER_NAME")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let worker = Worker(worker, home.clone());

    // The last one shows that the others' payloads would be there.
    let names = [
        "act",
        "run",
        "find-in-page",
        "snapshot",
        "elements",
        "dom::read",
        "frame",
        "on-frame-event",
        "on-picked",
        "fetch",
        "stealthy-fetch",
        "dynamic-fetch",
        "auto-fetch",
        "screenshot-url",
        "session-open",
        "session-fetch",
        "crawl",
        "on-crawl-item",
        "crawl::items",
        "styles::read",
    ];
    let marker = |name: &str| format!("made-up-Passw0rd-in-{name}.");
    for name in names {
        let function_id = format!("browser::{name}");
        frame(&wire, &function_id, |f| {
            f["type"] == "registerfunction" && f["id"] == function_id
        })
        .await;
        let id = uuid::Uuid::new_v4().to_string();
        to_worker
            .send(json!({ "type": "invokefunction", "invocation_id": id,
                "function_id": function_id, "data": { "session_id": marker(name) } }))
            .unwrap();
        frame(&wire, &function_id, |f| {
            f["type"] == "invocationresult" && f["invocation_id"] == id
        })
        .await;
    }

    // It comes with the spans of the calls before it, or after them.
    let traced = |what: &str| {
        let wire = wire.lock().unwrap();
        wire.iter()
            .any(|(path, bytes)| path != "/" && holds(bytes, what))
    };
    for _ in 0..1200 {
        if traced(&marker("styles::read")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    drop(worker);
    for name in names {
        let span = format!("execute browser::{name}");
        assert!(traced(&span), "`{span}` never came: nothing was checked");
        assert_eq!(traced(&marker(name)), name == "styles::read", "{name}");
    }
}
