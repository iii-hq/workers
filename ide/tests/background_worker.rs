//! The worker itself, against an engine in this process: whose job it believes
//! it was given, and what it says of its jobs when it closes.
#![cfg(unix)]

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

const ON_CHANGED: &str = "shell::background::on-changed";

struct Engine {
    socket: WebSocketStream<TcpStream>,
    /// What the configuration worker holds.
    configuration: Value,
    registered: Vec<Value>,
    /// The notices of the background jobs.
    notices: Vec<Value>,
    worker: Child,
    _dir: tempfile::TempDir,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.worker.kill();
        let _ = self.worker.wait();
    }
}

impl Engine {
    /// The worker, once it registered all it has.
    async fn with_worker() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let worker = Command::new(env!("CARGO_BIN_EXE_ide"))
            .args(["--url", &url, "--config", "none.yaml"])
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("III_ENGINE_WS_URL", &url)
            .env("III_URL", &url)
            .env_remove("III_NAMESPACE")
            .env_remove("III_WORKER_NAME")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // The worker looks whether the port answers before it connects.
        let socket = loop {
            let (tcp, _) = listener.accept().await.unwrap();
            if let Ok(socket) = accept_async(tcp).await {
                break socket;
            }
        };
        let mut engine = Engine {
            socket,
            configuration: Value::Null,
            registered: Vec::new(),
            notices: Vec::new(),
            worker,
            _dir: dir,
        };
        engine
            .send(json!({ "type": "workerregistered", "worker_id": "ide",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"] }))
            .await;
        while !engine.registered.iter().any(|f| f["id"] == ON_CHANGED) {
            assert!(engine.next().await, "the worker closed");
        }
        engine
    }

    async fn send(&mut self, message: Value) {
        let text = Message::Text(message.to_string().into());
        self.socket.send(text).await.unwrap();
    }

    /// Takes one message of the worker's in; whether there was one.
    async fn next(&mut self) -> bool {
        let next = tokio::time::timeout(Duration::from_secs(20), self.socket.next());
        let Some(Ok(message)) = next.await.expect("the worker went quiet") else {
            return false;
        };
        let Ok(message) = serde_json::from_str::<Value>(message.to_text().unwrap_or("")) else {
            return true;
        };
        if message["type"] == "registerfunction" {
            self.registered.push(message.clone());
            // Somebody observes the notices, so they are sent.
            let seen = message["id"] == ON_CHANGED;
            let observers = seen.then(|| json!({ "id": "o_1", "target": "test::app" }));
            let observers: Vec<Value> = observers.into_iter().collect();
            self.send(
                json!({ "type": "functionregistered", "id": message["id"], "namespace": "default",
                    "revision": self.registered.len(), "local_dispatch": !seen,
                    "observers": observers }),
            )
            .await;
        } else if message["type"] == "invokefunction" {
            let function = message["function_id"].as_str().unwrap();
            let data = &message["data"];
            let answer = match function {
                ON_CHANGED => {
                    self.notices.push(data.clone());
                    json!({})
                }
                "configuration::ensure" => {
                    self.configuration = data["initial_value"].clone();
                    json!({ "action": "seeded" })
                }
                "configuration::get" if data["id"] == "ide" => {
                    json!({ "value": self.configuration })
                }
                "configuration::get" => json!({ "value": null }),
                _ => json!({}),
            };
            if !message["invocation_id"].is_null() {
                self.send(
                    json!({ "type": "invocationresult", "invocation_id": message["invocation_id"],
                        "function_id": function, "result": answer }),
                )
                .await;
            }
        }
        true
    }

    async fn call(&mut self, function: &str, data: Value, metadata: Value) -> Value {
        static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("00000000-0000-4000-8000-{n:012}");
        self.send(json!({ "type": "invokefunction", "invocation_id": id,
            "function_id": function, "data": data, "metadata": metadata,
            "caller": { "worker_id": "test-harness" } }))
            .await;
        loop {
            let next = tokio::time::timeout(Duration::from_secs(20), self.socket.next());
            let message = next.await.expect("no answer").unwrap().unwrap();
            let Ok(message) = serde_json::from_str::<Value>(message.to_text().unwrap_or("")) else {
                continue;
            };
            if message["type"] == "invocationresult" && message["invocation_id"] == id {
                let error = &message["error"]["message"];
                assert!(error.is_null(), "{function}: {error}");
                return message["result"].clone();
            }
            if message["function_id"] == ON_CHANGED && message["type"] == "invokefunction" {
                self.notices.push(message["data"].clone());
            }
        }
    }

    async fn jobs_of(&mut self, session: &str) -> usize {
        let request = json!({ "session_ids": [session] });
        let answer = self
            .call("shell::background::list", request, Value::Null)
            .await;
        answer["jobs"].as_array().unwrap().len()
    }
}

/// Only the harness says whose a job is, in the call's metadata: the payload
/// may be an agent's, through a pipe, a script or a schedule.
#[tokio::test]
async fn a_job_is_whose_the_harness_says() {
    let mut engine = Engine::with_worker().await;
    let job = |session: &str| {
        json!({ "command": "sleep", "args": ["60"], "session_id": session,
            "function_call_id": "call_1" })
    };
    let stamp = json!({ "__harness_session": "s_own" });
    engine
        .call("shell::exec_bg", job("s_own"), stamp.clone())
        .await;
    engine.call("shell::exec_bg", job("s_other"), stamp).await;
    engine
        .call("shell::exec_bg", job("s_other"), Value::Null)
        .await;
    assert_eq!(engine.jobs_of("s_own").await, 1);
    assert_eq!(engine.jobs_of("s_other").await, 0);
}

/// The notice carries command lines: only who observes it by the harness's
/// rules hears it, and nobody calls it to forge one.
#[tokio::test]
async fn the_notices_are_the_worker_s_own_to_send() {
    let engine = Engine::with_worker().await;
    let mut events = engine.registered.iter().filter(|f| f["id"] == ON_CHANGED);
    assert_eq!(events.next().unwrap()["private"], true);
}

/// The worker takes its jobs with it, and nothing else tells the harness.
#[tokio::test]
async fn a_worker_that_closes_says_how_its_jobs_ended() {
    let mut engine = Engine::with_worker().await;
    for n in 0..12 {
        let session = format!("s_{n}");
        let job = json!({ "command": "sleep", "args": ["60"], "session_id": session });
        let stamp = json!({ "__harness_session": session });
        engine.call("shell::exec_bg", job, stamp).await;
    }
    let pid = engine.worker.id() as libc::pid_t;
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    while engine.next().await {}
    for n in 0..12 {
        let session = json!(format!("s_{n}"));
        let mut of_it = engine
            .notices
            .iter()
            .filter(|notice| notice["session_id"] == session);
        let last = of_it.next_back().expect("a notice");
        assert_eq!(last["state"], "stopped", "{last}");
    }
}

#[tokio::test]
async fn a_foreground_call_is_read_only_while_its_harness_is_connected() {
    const RUNNING: &str = "shell::background::running";
    const DISCONNECT: &str = "shell::background::on-disconnect";
    let mut engine = Engine::with_worker().await;
    for id in [RUNNING, DISCONNECT] {
        let function = engine.registered.iter().find(|f| f["id"] == id).unwrap();
        assert_eq!(function["metadata"]["internal"], true);
        assert_eq!(function["observable"], false);
        assert_eq!(function["metadata"]["trace_hidden"], true);
    }
    let command = "printf 'one\n'; i=0; while [ ! -f finish ] && [ $i -lt 200 ]; do sleep .02; i=$((i+1)); done";
    let id = "10000000-0000-4000-8000-000000000001";
    engine
        .send(json!({
            "type": "invokefunction", "invocation_id": id, "function_id": "shell::exec",
            "data": {"command":"sh", "args":["-c",command], "timeout_ms":5000},
            "metadata": {"__harness_session":"s", "__harness_call":"c", "__harness_run":"r"},
            "caller": {"worker_id":"test-harness"}
        }))
        .await;
    let request = json!({"session_id":"s", "call_id":"c", "run":"r"});
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let row = engine.call(RUNNING, request.clone(), Value::Null).await;
            if row["output"]["text"] == "one\n" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("the command wrote while running");
    assert_eq!(engine.jobs_of("s").await, 0);
    assert!(engine.notices.is_empty());
    let event = json!({
        "function_id":"engine::on-workers-changed", "observer_id":"o", "activation_id":"a",
        "invocation_id":"i", "status":"success", "started_at_ms":1, "duration_ms":0.1,
        "output":{"event":"worker_disconnected", "worker_id":"test-harness"}
    });
    engine.call(DISCONNECT, event, Value::Null).await;
    assert_eq!(engine.call(RUNNING, request, Value::Null).await, json!({}));
    std::fs::write(engine._dir.path().join("finish"), "").unwrap();
    loop {
        let message = tokio::time::timeout(Duration::from_secs(6), engine.socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let Ok(message) = serde_json::from_str::<Value>(message.to_text().unwrap_or("")) else {
            continue;
        };
        if message["type"] == "invocationresult" && message["invocation_id"] == id {
            assert_eq!(message["result"]["stdout"], "one\n");
            assert_eq!(message["result"]["exit_code"], 0);
            break;
        }
    }
}
