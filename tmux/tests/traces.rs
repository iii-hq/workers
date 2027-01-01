//! What a person types in the Console's terminal, the code a sign-in page gave
//! them and an account's token go to who asked, and nowhere else. The real
//! binary runs against an engine in this process that keeps every frame it is
//! sent, on every connection.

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
        let hello = json!({ "type": "workerregistered", "worker_id": "tmux-test",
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
    const CODE: &str = "made-up-code-7431#state";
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

    // A home and a tmux server of its own: nothing here is this computer's.
    let home = std::env::temp_dir().join(format!("tmux-traces-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&home).unwrap();
    let log = home.join("log");
    let out = std::fs::File::create(&log).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tmux"));
    for (name, _) in std::env::vars_os() {
        let known = name.to_str().unwrap_or_default();
        if ["III_", "XDG_", "OTEL_", "TMUX"]
            .iter()
            .any(|own| known.starts_with(own))
        {
            command.env_remove(&name);
        }
    }
    let worker = command
        .args(["--url", &url])
        .env("HOME", &home)
        .env("TMUX_TMPDIR", &home)
        // Asked to keep payloads and to log everything.
        .env("III_DISABLE_TRACE_PAYLOADS", "0")
        .env("RUST_LOG", "trace")
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .unwrap();
    let worker = Worker(worker, home.clone());

    let mut refused = Vec::new();
    for (name, data) in [
        (
            "accounts::login_code",
            json!({ "login_id": "none", "code": CODE }),
        ),
        // Copied wrong: the error does not repeat it.
        (
            "accounts::login_code",
            json!({ "login_id": "none", "code": [CODE] }),
        ),
        (
            "accounts::login_code",
            json!({ "login_id": "none", "secret_code": 74_317_431 }),
        ),
        (
            "terminal::write",
            json!({ "terminal_id": "none", "access_key": "made-up-key", "data": CODE }),
        ),
        (
            "terminal::write",
            json!({ "terminal_id": "none", "access_key": "made-up-key", "data": 74_317_431 }),
        ),
        (
            "terminal::upload",
            json!({ "terminal_id": "none", "access_key": "made-up-key", "name": "a", "data": 74_317_431 }),
        ),
        ("accounts::login_code", json!(CODE)),
        ("terminal::write", json!(CODE)),
        ("terminal::upload", json!(CODE)),
        // Not in the worker's list: only the switch for the whole worker keeps
        // its key out of the traces. Too narrow, so its error is about the size.
        (
            "terminal::resize",
            json!({ "terminal_id": "none", "access_key": "made-up-key", "cols": 1, "rows": 24 }),
        ),
    ] {
        let function_id = format!("tmux::{name}");
        frame(&wire, &function_id, |f| {
            f["type"] == "registerfunction" && f["id"] == function_id
        })
        .await;
        let id = uuid::Uuid::new_v4().to_string();
        to_worker
            .send(json!({ "type": "invokefunction", "invocation_id": id, "function_id": function_id, "data": data }))
            .unwrap();
        let answer = frame(&wire, &function_id, |f| {
            f["type"] == "invocationresult" && f["invocation_id"] == id
        })
        .await;
        refused.push(answer["error"]["message"].as_str().unwrap().to_string());
    }

    for (name, calls) in [
        ("accounts::login_code", 4),
        ("terminal::write", 3),
        ("terminal::upload", 2),
        ("terminal::resize", 1),
    ] {
        let span = format!("execute tmux::{name}");
        for _ in 0..1200 {
            if ended(&wire, &span) >= calls {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            ended(&wire, &span) >= calls,
            "`{span}` never came: nothing was checked"
        );
    }
    let logged = std::fs::read(&log).unwrap();
    drop(worker);

    for told in [CODE, "7431"] {
        assert!(
            !refused.iter().any(|error| error.contains(told)),
            "{refused:?}"
        );
    }
    // It names the field that was wrong.
    for (at, field) in [
        (1, "`code`"),
        (2, "`secret_code`"),
        (4, "`data`"),
        (5, "`data`"),
    ] {
        assert!(refused[at].contains(field), "{refused:?}");
    }
    let wire = wire.lock().unwrap();
    let traced = |what: &str| {
        wire.iter()
            .any(|(path, bytes)| path != "/" && holds(bytes, what))
    };
    // The last two are errors of `login_code` and `write`.
    for kept in [
        CODE,
        "74317431",
        "made-up-key",
        "This sign-in is over",
        "engine-stamped caller identity",
    ] {
        assert!(!traced(kept), "{kept} is in the traces");
    }
    assert!(holds(&logged, "DEBUG"), "the log has no debug lines");
    for kept in [CODE, "74317431", "made-up-key"] {
        assert!(!holds(&logged, kept), "{kept} is in the log");
    }
}
