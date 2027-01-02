//! What is typed on a device goes to the device, and nowhere else. The real
//! binary runs against an engine in this process that keeps every frame it is
//! sent, on every connection. As in `ios-simulator/tests/traces.rs`.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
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
        let hello = json!({ "type": "workerregistered", "worker_id": "devices-test",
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

/// How many spans of `name` ended. The SDK also tells of each span as it starts,
/// with no payload yet.
fn ended(wire: &Wire, name: &str) -> usize {
    let each = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    let wire = wire.lock().unwrap();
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

/// The first frame of the bus that `is` the one.
async fn frame(wire: &Wire, what: &str, is: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..1200 {
        let found = wire
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == "/")
            .filter_map(|(_, bytes)| serde_json::from_slice(bytes).ok())
            .find(&is);
        if let Some(found) = found {
            return found;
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
async fn no_payload_goes_to_the_traces_or_the_log() {
    const TYPED: &str = "made-up-Passw0rd";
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

    let home = std::env::temp_dir().join(format!("devices-traces-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let log = home.join("log");
    let out = std::fs::File::create(&log).unwrap();
    let worker = Command::new(env!("CARGO_BIN_EXE_devices"))
        .args(["--url", &url])
        .env("HOME", &home)
        .env("III_COMPOSE_DIR", &home)
        // Asked to keep payloads and to log everything.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env("RUST_LOG", "trace")
        .env_remove("OTEL_ENABLED")
        .env_remove("III_NAMESPACE")
        .env_remove("III_WORKER_NAME")
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .unwrap();
    let worker = Worker(worker, home.clone());

    let mut refused = Vec::new();
    for (at, (name, data)) in [
        ("type", json!({ "device": "D1", "text": TYPED })),
        // Sent wrong: the error does not repeat it.
        ("type", json!(TYPED)),
        ("key", json!(TYPED)),
        ("key", json!({ "device": "D1", "keys": [TYPED] })),
        // Of every function, and not only of those that type: a phone's serial,
        // and what a browser says of itself.
        (
            "open",
            json!({ "model": format!("phone:{TYPED}"), "wait": 0 }),
        ),
        (
            "webrtc::offer",
            json!({ "device": "D1", "session": TYPED, "sdp": TYPED }),
        ),
        ("webrtc::offer", json!(TYPED)),
    ]
    .into_iter()
    .enumerate()
    {
        let function_id = format!("devices::{name}");
        frame(&wire, &function_id, |f| {
            f["type"] == "registerfunction" && f["id"] == function_id
        })
        .await;
        let id = format!("00000000-0000-4000-8000-00000000000{at}");
        to_worker
            .send(json!({ "type": "invokefunction", "invocation_id": id,
                "function_id": function_id, "data": data }))
            .unwrap();
        let answer = frame(&wire, &function_id, |f| {
            f["type"] == "invocationresult" && f["invocation_id"] == id
        })
        .await;
        refused.push(answer["error"]["message"].as_str().unwrap().to_string());
    }
    let spans = [("type", 2), ("key", 2), ("open", 1), ("webrtc::offer", 2)];
    let all_ended = || {
        let came = |(name, times): &(&str, usize)| {
            ended(&wire, &format!("execute devices::{name}")) >= *times
        };
        spans.iter().all(came)
    };
    for _ in 0..1200 {
        if all_ended() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let logged = std::fs::read(&log).unwrap();
    drop(worker);

    assert!(all_ended(), "a span never came: nothing was checked");
    // Both got as far as they could.
    assert!(refused[0].contains("unknown device"), "{refused:?}");
    assert!(refused[3].contains("unknown key"), "{refused:?}");
    assert!(refused[4].contains("real phone"), "{refused:?}");
    assert!(refused[5].contains("unknown device"), "{refused:?}");
    assert!(
        !refused.iter().any(|error| error.contains(TYPED)),
        "{refused:?}"
    );
    let wire = wire.lock().unwrap();
    assert!(!wire.iter().any(|(_, bytes)| holds(bytes, TYPED)));
    assert!(holds(&logged, "DEBUG"), "the log has no debug lines");
    assert!(!holds(&logged, TYPED), "what was typed is in the log");
    // Nor is any other error of these in the traces.
    for told in ["unknown device", "unknown key", "real phone"] {
        let mut traces = wire.iter().filter(|(path, _)| path != "/");
        assert!(!traces.any(|(_, bytes)| holds(bytes, told)), "{told}");
    }
}
