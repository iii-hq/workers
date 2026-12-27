//! One test for every provider, which includes this file: the real binary runs
//! against a loopback engine that keeps every byte the worker sends for the
//! traces, asked by its environment to keep payloads and to log everything.
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{Request, Response},
};

/// What the caller asks about, spelled only here.
const STATE: &str = "Zanzibar marmalade";

type Traces = Arc<Mutex<Vec<Vec<u8>>>>;

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Serves one connection: telemetry goes to `traces`, and the worker's own is
/// asked `function_id` once.
async fn serve(tcp: TcpStream, function_id: String, traces: Traces) {
    let mut path = String::new();
    #[allow(clippy::result_large_err)]
    let look = |request: &Request, response: Response| {
        path = request.uri().path().to_string();
        Ok(response)
    };
    let mut socket = tokio_tungstenite::accept_hdr_async(tcp, look)
        .await
        .unwrap();
    if path == "/otel" {
        while let Some(Ok(message)) = socket.next().await {
            traces.lock().unwrap().push(message.into_data().to_vec());
        }
        return;
    }
    let text = |frame: Value| Message::text(frame.to_string());
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "payloads-test",
        "features": ["observe.v1", "observe.v2"],
    });
    socket.send(text(hello)).await.unwrap();
    let mut stored = Value::Null;
    while let Some(Ok(message)) = socket.next().await {
        let Message::Text(frame) = message else {
            continue;
        };
        let frame: Value = serde_json::from_str(&frame).unwrap();
        match frame["type"].as_str().unwrap() {
            "invokefunction" if frame["invocation_id"].is_string() => {
                if frame["function_id"] == "configuration::ensure" {
                    stored = frame["data"]["initial_value"].clone();
                }
                let result = match frame["function_id"].as_str().unwrap() {
                    "configuration::ensure" => json!({
                        "action": "seeded",
                        "entry": { "id": frame["data"]["id"], "value": stored },
                    }),
                    _ => json!({ "value": stored }),
                };
                let result = json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": frame["function_id"],
                    "result": result,
                });
                socket.send(text(result)).await.unwrap();
            }
            "registerfunction" if frame["id"] == *function_id => {
                let call = json!({
                    "type": "invokefunction",
                    "invocation_id": "00000000-0000-4000-8000-000000000001",
                    "function_id": function_id,
                    "data": { "timeout_ms": 1_000, "evaluations": [{
                        "id": "task",
                        "state": { "goal": STATE },
                        "questions": { "done": { "type": "noul", "instructions": STATE } },
                    }] },
                });
                socket.send(text(call)).await.unwrap();
            }
            _ => {}
        }
    }
}

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

/// Whether `span` ended, in a frame of telemetry. It is also sent as it
/// starts, with nothing in it yet.
fn ended(frame: &[u8], span: &str) -> bool {
    let json = frame.iter().position(|byte| *byte == b'{').unwrap_or(0);
    let sent: Value = serde_json::from_slice(&frame[json..]).unwrap_or_default();
    let each = |of: &Value, key: &str| of[key].as_array().cloned().unwrap_or_default();
    each(&sent, "resourceSpans")
        .iter()
        .flat_map(|resource| each(resource, "scopeSpans"))
        .flat_map(|scope| each(&scope, "spans"))
        .any(|sent| sent["name"] == span && sent["endTimeUnixNano"] != "0")
}

/// Asks `<worker>::evaluate` about a marked state, whatever the answer is, and
/// fails if the state is in a trace or in the log.
pub async fn stay_out(binary: &str, worker: &str, env: &[(&str, &Path)]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let traces = Traces::default();
    let function_id = format!("{worker}::evaluate");
    let engine = {
        let (function_id, traces) = (function_id.clone(), traces.clone());
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(serve(tcp, function_id.clone(), traces.clone()));
            }
        })
    };

    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("worker.log");
    let out = std::fs::File::create(&log).unwrap();
    let mut child = Worker(
        Command::new(binary)
            .env("HOME", home.path())
            .env("III_URL", url)
            .envs(env.iter().copied())
            .env_remove("OPENAI_API_KEY")
            .env_remove("TYPESAFE_API_KEY")
            .env("III_DISABLE_TRACE_PAYLOADS", "0")
            .env("RUST_LOG", "trace")
            .env("OTEL_ENABLED", "true")
            .env("NO_PROXY", "127.0.0.1")
            .stdout(Stdio::from(out.try_clone().unwrap()))
            .stderr(Stdio::from(out))
            .spawn()
            .unwrap(),
    );
    let span = format!("execute {function_id}");
    let seen = || {
        traces
            .lock()
            .unwrap()
            .iter()
            .any(|frame| ended(frame, &span))
    };
    let arrived = async {
        while !seen() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(60), arrived)
        .await
        .expect("the call's trace never came");

    let stopped = Command::new("kill")
        .args(["-TERM", &child.0.id().to_string()])
        .status()
        .unwrap();
    assert!(stopped.success());
    tokio::task::spawn_blocking(move || child.0.wait())
        .await
        .unwrap()
        .unwrap();
    engine.abort();

    let traces = traces.lock().unwrap();
    assert!(
        !traces.iter().any(|bytes| holds(bytes, STATE)),
        "the state went to the traces"
    );
    let logged = std::fs::read(&log).unwrap();
    assert!(holds(&logged, "ready"), "the log was not kept");
    assert!(!holds(&logged, STATE), "the state went to the log");
}
