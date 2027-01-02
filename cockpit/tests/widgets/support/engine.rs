//! An iii of the test's own, and this worker on it.

use std::ffi::OsString;
use std::fs::File;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::json;
use tempfile::TempDir;

use super::app::call;

/// A process that ends with the test.
pub struct Process(Child);

impl Process {
    pub fn id(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `name`: iii takes one worker of a name.
pub fn connect(url: &str, name: &str) -> Arc<IIIClient> {
    let metadata = WorkerMetadata {
        name: name.to_string(),
        ..WorkerMetadata::default()
    };
    let options = InitOptions {
        metadata: Some(metadata),
        ..InitOptions::default()
    };
    Arc::new(register_worker(url, options))
}

pub async fn until<F: Future<Output = bool>>(what: &str, mut is: impl FnMut() -> F) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !is().await {
        assert!(Instant::now() < deadline, "{what} took too long");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub struct Engine {
    pub url: String,
    process: Option<Process>,
    folder: TempDir,
}

impl Engine {
    pub fn stop(&mut self) {
        self.process = None;
    }

    /// On the same port, with what it kept.
    pub async fn start(&mut self) {
        let log = self.folder.path().join(LOG);
        let log = File::options().create(true).append(true).open(log);
        let log = log.unwrap();
        let process = Command::new(binary())
            .args(["--no-update-check", "--config"])
            .arg(self.folder.path().join("config.yaml"))
            .current_dir(self.folder.path())
            .env("HOME", self.folder.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn();
        self.process = Some(Process(process.unwrap()));
        let probe = connect(&self.url, "test-probe");
        until("the engine", async || {
            call(&probe, "engine::functions::list", json!({}))
                .await
                .is_ok()
        })
        .await;
        probe.shutdown_async().await;
    }
}

fn binary() -> OsString {
    std::env::var_os("III_ENGINE_BIN").unwrap_or_else(|| "iii".into())
}

impl Drop for Engine {
    /// What it logged, when the test fails.
    fn drop(&mut self) {
        if std::thread::panicking() {
            let log = std::fs::read_to_string(self.folder.path().join(LOG));
            eprintln!("the engine on {}:\n{}", self.url, log.unwrap_or_default());
        }
    }
}

const LOG: &str = "engine.log";

/// `None`: there is no engine to test with here. CI has one.
pub async fn engine() -> Option<Engine> {
    let runs = Command::new(binary()).arg("--version").output();
    if !runs.is_ok_and(|ran| ran.status.success()) {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI has an iii engine: III_ENGINE_BIN"
        );
        eprintln!("skipped, for there is no iii engine here (III_ENGINE_BIN)");
        return None;
    }
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("config.yaml");
    let workers = format!(
        "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
    );
    std::fs::write(&config, workers).unwrap();
    let mut engine = Engine {
        url: format!("ws://127.0.0.1:{port}"),
        process: None,
        folder,
    };
    engine.start().await;
    Some(engine)
}

/// Turns the widgets on or off, as the iii app's Settings do.
pub async fn turn(iii: &IIIClient, widgets: &str) {
    let set = json!({ "id": "cockpit", "value": { "widgets": widgets } });
    until("the settings of the cockpit", async || {
        call(iii, "configuration::set", set.clone()).await.is_ok()
    })
    .await;
}

/// This worker, as it is installed: its own process on `url`.
pub fn cockpit(url: &str, folder: &TempDir) -> Process {
    let process = Command::new(env!("CARGO_BIN_EXE_cockpit"))
        .args(["--url", url, "--data-dir"])
        .arg(folder.path())
        .env("RUST_LOG", "warn")
        .stdout(Stdio::null())
        .spawn();
    Process(process.unwrap())
}

/// It, with the widgets on.
pub async fn widgets(url: &str, folder: &TempDir) -> Process {
    let process = cockpit(url, folder);
    let probe = connect(url, "test-probe");
    turn(&probe, "on").await;
    until("the cockpit worker", async || {
        let ask = json!({ "function_ids": ["widget::feed", "cockpit::widgets::write"] });
        let known = call(&probe, "engine::functions::info", ask).await;
        known.is_ok_and(|known| {
            let known = known["functions"].as_array().unwrap();
            known.iter().all(|one| one.get("error").is_none())
        })
    })
    .await;
    probe.shutdown_async().await;
    process
}

/// State, which the Dashboard is kept in. `None`: there is none to test with
/// here (`III_STATE_BIN`).
pub fn state(url: &str, folder: &TempDir) -> Option<Process> {
    let built = concat!(env!("CARGO_MANIFEST_DIR"), "/../state/target/debug/state");
    let binary = std::env::var_os("III_STATE_BIN").unwrap_or_else(|| built.into());
    if !std::path::Path::new(&binary).is_file() {
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "e2e requires a state worker (III_STATE_BIN)"
        );
        eprintln!("skipped, for there is no state worker here (III_STATE_BIN)");
        return None;
    }
    let config = folder.path().join("state.yaml");
    let memory = json!({ "adapter": { "name": "kv", "config": { "store_method": "in_memory" } } });
    std::fs::write(&config, memory.to_string()).unwrap();
    let process = Command::new(binary)
        .args(["--url", url, "--config"])
        .arg(&config)
        .current_dir(folder.path())
        .env("RUST_LOG", "warn")
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .spawn();
    Some(Process(process.unwrap()))
}
