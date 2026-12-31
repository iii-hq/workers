//! The worker on a real `iii` engine of the test's own, and those who call it.
//! None without an `iii`, as in the other engine tests (`required.rs`).

use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use browser::events::Emitter;
use browser::session::Sessions;
use browser::{events, functions};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::profile_world::Scratch;
use crate::required;

/// An engine of this test's own.
struct Engine {
    process: Child,
    url: String,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

async fn engine(dir: &Path) -> Option<Engine> {
    let iii = required::required(which::which("iii").ok(), "`iii` on PATH")?;
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|free| free.local_addr())
        .expect("a free port")
        .port();
    let config = dir.join("engine.yaml");
    std::fs::write(
        &config,
        format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        ),
    )
    .expect("write the engine's config");
    let process = Command::new(iii)
        .args(["--config", config.to_str()?, "--no-update-check"])
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the engine");
    sleep(Duration::from_millis(1_000)).await;
    Some(Engine {
        process,
        url: format!("ws://127.0.0.1:{port}"),
    })
}

/// A client under its own name: the engine holds one connection per name.
fn connect(url: &str, name: &str) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                name: name.to_string(),
                ..iii_sdk::runtime::WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    )
}

/// A worker on an engine of its own, and somebody who calls it.
pub struct World {
    engine: Engine,
    _scratch: Scratch,
    /// The browser worker's own connection.
    pub worker: Arc<IIIClient>,
    sessions: Arc<Sessions>,
    /// Somebody who calls for themselves.
    pub caller: IIIClient,
}

impl World {
    pub async fn start() -> Option<Self> {
        let scratch = Scratch::new();
        let engine = engine(&scratch.0).await?;
        let worker = Arc::new(connect(&engine.url, "browser"));
        events::register_event_functions(&worker);
        let emitter = Arc::new(Emitter::for_iii(worker.clone()));
        let sessions = Sessions::new(scratch.config().into_shared(), emitter, worker.clone());
        events::keep_to_screens(&worker, &sessions);
        functions::register_all(&worker, &sessions);
        let world = Self {
            caller: connect(&engine.url, "caller"),
            engine,
            _scratch: scratch,
            worker,
            sessions,
        };
        // Until the worker's functions are there.
        timeout(Duration::from_secs(30), async {
            while world
                .ask(false, "browser::profiles::list", json!({}))
                .await
                .is_err()
            {
                sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .expect("the worker registered nothing");
        Some(world)
    }

    /// Where the engine listens.
    #[allow(dead_code)] // Not every test makes a connection by hand.
    pub fn url(&self) -> &str {
        &self.engine.url
    }

    /// Somebody else on the same engine, by this name.
    pub fn join(&self, name: &str) -> IIIClient {
        connect(&self.engine.url, name)
    }

    /// Call as an agent or as a person does.
    pub async fn ask(
        &self,
        agent: bool,
        function_id: &str,
        payload: Value,
    ) -> Result<Value, String> {
        ask(&self.caller, agent, function_id, payload).await
    }

    pub async fn end(self) {
        self.sessions.stop_all().await;
        self.caller.shutdown_async().await;
        self.worker.shutdown_async().await;
    }
}

/// Call as an agent, or as whoever `caller` is.
pub async fn ask(
    caller: &IIIClient,
    agent: bool,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    let request = CallRequest::new(function_id, payload);
    let call = async {
        if agent {
            let stamp = json!({ "__harness_session": "s-1" });
            caller.call(request.metadata(stamp)).await
        } else {
            caller.call(request).await
        }
    };
    timeout(Duration::from_secs(60), call)
        .await
        .expect("an answer in time")
        .map_err(|e| e.to_string())
}

#[allow(dead_code)] // Only the agent and relay tests make these calls.
/// Calls that can otherwise read or operate a watched tab, including replies
/// that arrive after the right to answer has changed.
pub fn viewer_calls(id: &Value) -> Vec<(&'static str, Value)> {
    let viewer = json!({ "session_id": id, "viewer_id": "phone" });
    vec![
        (
            "browser::sessions::take",
            json!({"session_id": id, "by": "person", "viewer_id": "phone"}),
        ),
        (
            "browser::sessions::give_back",
            json!({"session_id": id, "by": "person"}),
        ),
        (
            "browser::recording::start",
            json!({"session_id": id, "by": "person"}),
        ),
        (
            "browser::recording::stop",
            json!({"session_id": id, "by": "person"}),
        ),
        ("browser::steps::read", json!({"session_id": id})),
        ("browser::wrong::read", json!({"session_id": id})),
        ("browser::wrong::detail", json!({"session_id": id, "id": 1})),
        (
            "browser::screencast::start",
            json!({"session_id": id, "viewer_id": "grid", "preview": true, "max_width": 340}),
        ),
        (
            "browser::frame",
            json!({"session_id": id, "viewer_id": "grid", "preview": true, "wait_ms": 1}),
        ),
        ("browser::field::get", viewer.clone()),
        (
            "browser::field::edit",
            json!({"session_id": id, "viewer_id": "phone", "field":"f1", "secret_edits":[]}),
        ),
        ("browser::field::step", json!({"session_id": id, "step":1})),
        ("browser::ask::get", json!({"session_id": id})),
        (
            "browser::ask::answer",
            json!({"session_id": id, "ask_id":"a1", "secret_answer":{"ok":false}}),
        ),
        (
            "browser::ask::file",
            json!({"session_id": id, "ask_id":"a1", "secret_file":{"n":0,"name":"a","at":0,"size":1,"data":"YQ=="}}),
        ),
        (
            "browser::frame",
            json!({"session_id": id, "viewer_id":"phone", "wait_ms":1}),
        ),
        ("browser::screencast::start", viewer.clone()),
        ("browser::screencast::stop", viewer.clone()),
        ("browser::stream::start", viewer.clone()),
        (
            "browser::stream::answer",
            json!({"session_id": id,"viewer_id":"phone","sdp":"answer"}),
        ),
        ("browser::stream::renew", viewer.clone()),
        ("browser::stream::stop", viewer),
        (
            "browser::act",
            json!({"session_id": id, "action":"scroll", "delta_y":1, "ghost_cursor":false}),
        ),
        (
            "browser::resize",
            json!({"session_id": id, "width":400,"height":700,"fit":true}),
        ),
        (
            "browser::history",
            json!({"session_id": id, "action":"back"}),
        ),
    ]
}
