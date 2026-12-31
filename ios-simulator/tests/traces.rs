//! What is typed in a simulator goes to the simulator, and nowhere else. The
//! real binary runs against an engine in this process that keeps every frame it
//! is sent, on every connection. It needs no Xcode: scripts say there is one,
//! with one simulator that is on.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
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
        let hello = json!({ "type": "workerregistered", "worker_id": "ios-simulator-test",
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

/// An Xcode with a simulator that is on, and a bridge to it that only starts.
const XCRUN: &str = r#"#!/bin/sh
case "$*" in
  *"list devices"*)
    echo '{"devices":{"iOS":[{"udid":"00000000-0000-4000-8000-0000000000AA","name":"iPhone","state":"Booted"}]}}' ;;
  swiftc*)
    printf '#!/bin/sh\necho "{\\"type\\":\\"ready\\"}"\nwhile read -r _; do :; done\n' > "$6"
    /bin/chmod +x "$6" ;;
esac
"#;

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

    let home = std::env::temp_dir().join(format!("ios-simulator-traces-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let log = home.join("log");
    let out = std::fs::File::create(&log).unwrap();
    for (tool, script) in [
        ("xcode-select", "#!/bin/sh\necho /no-xcode\n"),
        ("xcrun", XCRUN),
    ] {
        std::fs::write(home.join(tool), script).unwrap();
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(home.join(tool), runs).unwrap();
    }
    let worker = Command::new(env!("CARGO_BIN_EXE_ios-simulator"))
        .args(["--url", &url])
        .env("HOME", &home)
        .env("III_COMPOSE_DIR", &home)
        .env("PATH", &home)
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

    let on = "00000000-0000-4000-8000-0000000000AA";
    let mut refused = Vec::new();
    for (at, (name, data)) in [
        ("type", json!({ "udid": "U1", "text": TYPED })),
        // Sent wrong: the error does not repeat it.
        ("type", json!(TYPED)),
        ("key", json!(TYPED)),
        ("key", json!({ "udid": on, "keys": [TYPED] })),
        // Not in the worker's list: only the switch for the whole worker keeps
        // its address out of the traces.
        (
            "open-url",
            json!({ "udid": "00000000-0000-4000-8000-0000000000BB",
                "url": format!("https://example.test/?code={TYPED}") }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let function_id = format!("ios-simulator::{name}");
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
    let spans = [
        ("execute ios-simulator::type", 2),
        ("execute ios-simulator::key", 2),
        ("execute ios-simulator::open-url", 1),
    ];
    let all_ended = || {
        spans
            .iter()
            .all(|(span, calls)| ended(&wire, span) >= *calls)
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
    // It got as far as the key itself.
    assert!(refused[3].contains("unknown key"), "{refused:?}");
    assert!(
        !refused.iter().any(|error| error.contains(TYPED)),
        "{refused:?}"
    );
    let wire = wire.lock().unwrap();
    assert!(!wire.iter().any(|(_, bytes)| holds(bytes, TYPED)));
    assert!(holds(&logged, "DEBUG"), "the log has no debug lines");
    assert!(!holds(&logged, TYPED), "what was typed is in the log");
    // Nor is any other error of these in the traces.
    for told in ["invalid udid", "unknown key"] {
        let mut traces = wire.iter().filter(|(path, _)| path != "/");
        assert!(!traces.any(|(_, bytes)| holds(bytes, told)), "{told}");
    }
}
