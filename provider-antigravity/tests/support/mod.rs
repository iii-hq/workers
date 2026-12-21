//! Shared by the integration tests: the fake agy executables (node scripts),
//! a router channel that records frames, and a fake engine that plays the bus
//! on one WebSocket.
#![allow(dead_code)]

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, RwLock};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use iii_sdk::{IIIClient, InitOptions, WorkerIdentityMode, register_worker};
use llm_router::chat::relay::{CallerGone, FrameSink};
use llm_router::types::router::ProviderStreamInput;
use provider_antigravity::antigravity::Antigravity;
use provider_antigravity::provider::Provider;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

pub const WAIT: Duration = Duration::from_secs(15);
/// An engine that never answers: for tests that stay off the bus.
pub const NOWHERE: &str = "ws://127.0.0.1:9";

/// A fake agy: a node script under tests/fixtures. Without node every test
/// that runs one fails here, it never skips.
pub fn fixture(name: &str) -> String {
    static NODE: Once = Once::new();
    NODE.call_once(|| {
        let node = std::process::Command::new("node").arg("--version").output();
        assert!(
            node.is_ok_and(|out| out.status.success()),
            "node is required: the fake agy in tests/fixtures runs on it"
        );
    });
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

pub fn fake_agy() -> String {
    fixture("fake-agy.mjs")
}

pub fn fake_agy_signed_out() -> String {
    fixture("fake-agy-signed-out.mjs")
}

/// The `/bin/sh` line that hands the rest of a [`script`] to the fake agy.
pub fn exec_fake_agy() -> String {
    format!("exec node '{}' \"$@\"", fake_agy().replace('\'', r"'\''"))
}

/// A fresh directory under the temp dir.
pub fn temp_dir(prefix: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An executable `/bin/sh` script with `body`, in a fresh directory; its path.
/// Another process writes it: a file this one had open for writing can't run
/// (ETXTBSY) while a process another test just started still holds it.
pub fn script(body: &str) -> String {
    let path = temp_dir("provider-antigravity-script").join("agy");
    let text = path.with_extension("txt");
    std::fs::write(&text, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut install = std::process::Command::new("install");
    let installed = install.args(["-m", "755"]).arg(&text).arg(&path).status();
    assert!(installed.unwrap().success());
    path.to_string_lossy().into_owned()
}

/// An agy whose `subcommand` (`models`, `usage`) never ends: it writes the pid of its `sleep` to `<script>.pid`.
pub fn stalled(subcommand: &str) -> String {
    script(&format!(
        r#"if [ "$1" = {subcommand} ]; then sleep 30 & echo $! > "$0.pid"; wait; fi"#
    ))
}

/// The pid `stalled` wrote, once it has.
pub async fn stalled_pid(bin: &str) -> libc::pid_t {
    for _ in 0..400 {
        if let Some(pid) = std::fs::read_to_string(format!("{bin}.pid"))
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the stalled agy never started");
}

/// Waits (at most 3 s) for process `pid` to be gone: exited, or a zombie
/// (killed, waiting on a reaper that is not the worker).
pub async fn gone(pid: libc::pid_t) -> bool {
    let zombie = || {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                let (_, rest) = stat.rsplit_once(')')?;
                Some(rest.trim_start().starts_with('Z'))
            })
            .unwrap_or(false)
    };
    for _ in 0..120 {
        // SAFETY: signal 0 only checks that the process exists.
        if unsafe { libc::kill(pid, 0) } != 0 || zombie() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

/// agy at `bin` (shared, so a test can change it). Its home and data dir do
/// not exist: no sign-in hints, and nothing of the real agy's is touched.
pub fn agent(bin: &Arc<RwLock<String>>) -> Antigravity {
    let home = std::env::temp_dir().join(format!(
        "provider-antigravity-none-{}",
        uuid::Uuid::new_v4()
    ));
    Antigravity::with_dirs(bin.clone(), home.clone(), home.join("data"))
}

pub fn shared(bin: &str) -> Arc<RwLock<String>> {
    Arc::new(RwLock::new(bin.to_string()))
}

/// A provider off the bus: streams and status only.
pub fn offline_provider(bin: &str) -> Arc<Provider> {
    Provider::new(IIIClient::new(NOWHERE), agent(&shared(bin)))
}

pub fn user_turn(text: &str) -> Value {
    json!([{ "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1 }])
}

/// A stream input: `fields` over a default model and a dummy channel ref.
pub fn input(fields: Value) -> ProviderStreamInput {
    let mut input = json!({
        "writer_ref": { "channel_id": "ch", "access_key": "k", "direction": "write" },
        "model": "antigravity/default",
    });
    for (key, value) in fields.as_object().unwrap() {
        input[key] = value.clone();
    }
    serde_json::from_value(input).unwrap()
}

/// Runs one turn on a fresh provider and returns what it wrote.
pub async fn turn(fields: Value) -> Arc<Recorder> {
    let sink = Recorder::new();
    offline_provider(&fake_agy())
        .stream_to(input(fields), sink.clone())
        .await;
    sink
}

/// The router's end of the channel: every frame written, in order.
#[derive(Default)]
pub struct Recorder {
    frames: Mutex<Vec<Value>>,
    closed: AtomicBool,
    /// The router hung up: writes fail from now on (still recorded, as attempts).
    gone: AtomicBool,
}

impl FrameSink for Recorder {
    fn send(&self, msg: &str) -> Result<(), CallerGone> {
        self.frames
            .lock()
            .unwrap()
            .push(serde_json::from_str(msg).unwrap());
        if self.gone.load(Ordering::SeqCst) {
            return Err(CallerGone);
        }
        Ok(())
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst) || self.gone.load(Ordering::SeqCst)
    }
}

impl Recorder {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn frames(&self) -> Vec<Value> {
        self.frames.lock().unwrap().clone()
    }

    pub fn types(&self) -> Vec<String> {
        self.frames()
            .iter()
            .map(|frame| frame["type"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    pub fn text(&self) -> String {
        self.frames()
            .iter()
            .filter(|frame| frame["type"] == "text_delta")
            .filter_map(|frame| frame["delta"].as_str().map(String::from))
            .collect()
    }

    pub fn last(&self) -> Value {
        self.frames().last().cloned().unwrap_or(Value::Null)
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn hang_up(&self) {
        self.gone.store(true, Ordering::SeqCst);
    }

    pub async fn wait_for_text(&self) {
        for _ in 0..400 {
            if self.types().iter().any(|kind| kind == "text_delta") {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("no text from agy: {:?}", self.types());
    }
}

/// A call's answer: its result, or the error body `{code, message}`.
pub type Reply = Result<Value, Value>;

/// One worker connection to a fake engine. `answer` plays every function the
/// worker calls (`None`: not found); [`Engine::invoke`] calls the worker's.
pub struct Engine {
    pub url: String,
    frames: Arc<Mutex<Vec<Value>>>,
    changed: Arc<Notify>,
    to_worker: mpsc::UnboundedSender<Value>,
    task: JoinHandle<()>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Engine {
    pub async fn start(
        mut answer: impl FnMut(&str, &Value) -> Option<Reply> + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let frames = Arc::new(Mutex::new(Vec::new()));
        let changed = Arc::new(Notify::new());
        let (to_worker, mut outgoing) = mpsc::unbounded_channel::<Value>();
        let (seen, notify) = (frames.clone(), changed.clone());
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = accept_async(stream).await.unwrap();
            // observe.v1/v2: the SDK sends its observers only to an engine that has them
            let hello = json!({
                "type": "workerregistered",
                "worker_id": "fake-engine-worker",
                "features": ["observe.v1", "observe.v2"],
            });
            let text = |value: Value| Message::Text(value.to_string().into());
            socket.send(text(hello)).await.unwrap();
            loop {
                let frame = tokio::select! {
                    command = outgoing.recv() => match command {
                        Some(command) => {
                            if socket.send(text(command)).await.is_err() {
                                return;
                            }
                            continue;
                        }
                        None => return,
                    },
                    frame = socket.next() => frame,
                };
                let message: Value = match frame {
                    Some(Ok(Message::Text(body))) => serde_json::from_str(&body).unwrap(),
                    Some(Ok(Message::Ping(bytes))) => {
                        let _ = socket.send(Message::Pong(bytes)).await;
                        continue;
                    }
                    Some(Ok(_)) => continue,
                    _ => return,
                };
                let reply = (message["type"] == "invokefunction"
                    && message["invocation_id"].is_string())
                .then(|| {
                    let function_id = message["function_id"].as_str().unwrap_or_default();
                    let mut reply = json!({
                        "type": "invocationresult",
                        "invocation_id": message["invocation_id"],
                        "function_id": function_id,
                    });
                    match answer(function_id, &message["data"]) {
                        Some(Ok(result)) => reply["result"] = result,
                        Some(Err(error)) => reply["error"] = error,
                        None => {
                            reply["error"] =
                                json!({ "code": "function_not_found", "message": function_id })
                        }
                    }
                    reply
                });
                // Recorded before it is answered: a worker that has the answer finds its call recorded.
                seen.lock().unwrap().push(message);
                notify.notify_waiters();
                if let Some(reply) = reply
                    && socket.send(text(reply)).await.is_err()
                {
                    return;
                }
            }
        });
        Self {
            url,
            frames,
            changed,
            to_worker,
            task,
        }
    }

    /// A worker on this engine.
    pub fn worker(&self) -> IIIClient {
        register_worker(
            &self.url,
            InitOptions {
                identity: WorkerIdentityMode::Explicit,
                ..InitOptions::default()
            },
        )
    }

    /// Every frame the worker sent so far.
    pub fn frames(&self) -> Vec<Value> {
        self.frames.lock().unwrap().clone()
    }

    /// The calls the worker made of functions whose id starts with `prefix`, in order.
    pub fn calls(&self, prefix: &str) -> Vec<Value> {
        self.frames()
            .into_iter()
            .filter(|frame| {
                frame["type"] == "invokefunction"
                    && frame["function_id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with(prefix))
            })
            .collect()
    }

    /// The first frame `matches` accepts, waiting for it.
    pub async fn wait_for(&self, matches: impl Fn(&Value) -> bool) -> Value {
        let found = tokio::time::timeout(WAIT, async {
            loop {
                let changed = self.changed.notified();
                if let Some(frame) = self.frames().into_iter().find(|frame| matches(frame)) {
                    return frame;
                }
                changed.await;
            }
        })
        .await;
        found.unwrap_or_else(|_| panic!("no such frame from the worker: {:#?}", self.frames()))
    }

    /// Calls the worker's `function_id`, as the engine routes a call to it.
    pub async fn invoke(&self, function_id: &str, data: Value) -> Reply {
        let id = uuid::Uuid::new_v4().to_string();
        let call = json!({ "type": "invokefunction", "invocation_id": id, "function_id": function_id, "data": data });
        self.to_worker.send(call).unwrap();
        let reply = self
            .wait_for(|frame| frame["type"] == "invocationresult" && frame["invocation_id"] == id)
            .await;
        match reply.get("error") {
            Some(error) if !error.is_null() => Err(error.clone()),
            _ => Ok(reply["result"].clone()),
        }
    }

    /// The `observe` frames the worker sent, as `(source, target)`.
    pub fn observed(&self) -> Vec<(Value, Value)> {
        self.frames()
            .into_iter()
            .filter(|frame| frame["type"] == "observe")
            .map(|frame| (frame["source"].clone(), frame["target"].clone()))
            .collect()
    }
}

/// What the state worker and llm-router answer, as the TS suite's MockIII did.
#[derive(Default)]
pub struct Router {
    /// `state::*`, keyed `scope/key`.
    pub state: std::collections::HashMap<String, Value>,
    pub registrations: Vec<Value>,
    /// How many `state::set` calls fail before they work again.
    pub failing_writes: usize,
}

pub fn router_answers(
    router: Arc<Mutex<Router>>,
) -> impl FnMut(&str, &Value) -> Option<Reply> + Send + 'static {
    move |function_id, data| {
        let mut router = router.lock().unwrap();
        let key = format!(
            "{}/{}",
            data["scope"].as_str().unwrap_or_default(),
            data["key"].as_str().unwrap_or_default()
        );
        match function_id {
            "state::get" => Some(Ok(router.state.get(&key).cloned().unwrap_or(Value::Null))),
            "state::set" if router.failing_writes > 0 => {
                router.failing_writes -= 1;
                Some(Err(
                    json!({ "code": "TIMEOUT", "message": "state timeout" }),
                ))
            }
            "state::set" => {
                router.state.insert(key, data["value"].clone());
                Some(Ok(json!({ "ok": true })))
            }
            "router::provider::register" => {
                router.registrations.push(data.clone());
                Some(Ok(
                    json!({ "ok": true, "id": data["id"], "registration_token": "tok-1" }),
                ))
            }
            _ => None,
        }
    }
}
