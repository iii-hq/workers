#![allow(dead_code)]
//! An engine, State and the `cron` worker as processes of their own, each of
//! which a test can kill as a crash would.
//!
//! The engine is `III_ENGINE_BIN`, else an `iii` on PATH; State is
//! `III_STATE_BIN`, else this repository's own build
//! (`cargo build --manifest-path state/Cargo.toml --bin state`). Without one
//! of them the test skips; `III_E2E_REQUIRE` turns the skip into a failure.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

static WORLDS: AtomicUsize = AtomicUsize::new(0);

pub struct Live {
    dir: PathBuf,
    port: u16,
    engine_bin: PathBuf,
    state_bin: PathBuf,
    engine: Option<Child>,
    state: Option<Child>,
    cron: Option<Child>,
}

fn engine_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("III_ENGINE_BIN") {
        return Some(path.into());
    }
    let found = Command::new("iii").arg("--version").output().ok()?;
    found.status.success().then(|| "iii".into())
}

fn state_bin() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("III_STATE_BIN") {
        return Some(path.into());
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../state/target/debug/state");
    built.is_file().then_some(built)
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

/// As `kill -9`.
fn kill(child: &mut Option<Child>) {
    if let Some(mut child) = child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Live {
    /// The binaries, and nothing running.
    pub fn new() -> Option<Self> {
        let (Some(engine_bin), Some(state_bin)) = (engine_bin(), state_bin()) else {
            assert!(
                std::env::var_os("III_E2E_REQUIRE").is_none(),
                "e2e requires an iii engine (III_ENGINE_BIN) and a state worker (III_STATE_BIN)"
            );
            eprintln!("[skip] no iii engine (III_ENGINE_BIN) or no state worker (III_STATE_BIN)");
            return None;
        };
        let port = free_port();
        let nth = WORLDS.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("cron-e2e-{}-{nth}", std::process::id()));
        std::fs::create_dir_all(dir.join("home")).expect("create the test's directory");
        let config = format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        );
        std::fs::write(dir.join("engine.yaml"), config).expect("write the engine's config");
        Some(Self {
            dir,
            port,
            engine_bin,
            state_bin,
            engine: None,
            state: None,
            cron: None,
        })
    }

    pub fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    /// A process in the test's directory, with none of the session's proxies
    /// and engine settings.
    fn spawn(&self, name: &str, command: &mut Command) -> Child {
        let log: File = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(format!("{name}.log")))
            .expect("open a log");
        for proxy in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            command.env_remove(proxy).env_remove(proxy.to_lowercase());
        }
        command
            .env_remove("III_URL")
            .env_remove("III_COMPOSE_DIR")
            .env("HOME", self.dir.join("home"))
            .env("III_TELEMETRY_ENABLED", "false")
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("share the log"))
            .stderr(log)
            .spawn()
            .unwrap_or_else(|error| panic!("spawn {name}: {error}"))
    }

    pub async fn start_engine(&mut self) {
        let mut command = Command::new(&self.engine_bin);
        command.arg("--config").arg(self.dir.join("engine.yaml"));
        self.engine = Some(self.spawn("engine", command.arg("--no-update-check")));
        let deadline = Instant::now() + Duration::from_secs(60);
        while std::net::TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(Instant::now() < deadline, "the engine never listened");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// `store` is `file_based` or `in_memory`.
    pub fn start_state_with(&mut self, store: &str) {
        let config = json!({ "adapter": { "name": "kv", "config": {
            "store_method": store, "file_path": self.dir.join("state"),
        } } });
        let path = self.dir.join("state.yaml");
        std::fs::write(&path, config.to_string()).expect("write State's config");
        let mut command = Command::new(&self.state_bin);
        command
            .arg("--config")
            .arg(path)
            .arg("--url")
            .arg(self.url());
        self.state = Some(self.spawn("state", &mut command));
    }

    pub fn start_state(&mut self) {
        self.start_state_with("file_based");
    }

    pub fn start_cron(&mut self) {
        self.start_cron_with(&[]);
    }

    pub fn start_cron_with(&mut self, args: &[&str]) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cron"));
        command.arg("--url").arg(self.url()).args(args);
        self.cron = Some(self.spawn("cron", &mut command));
    }

    /// Everything, in the order a machine would.
    pub async fn start(&mut self) {
        self.start_engine().await;
        self.start_state();
        self.start_cron();
    }

    pub fn kill_engine(&mut self) {
        kill(&mut self.engine);
    }

    pub fn kill_state(&mut self) {
        kill(&mut self.state);
    }

    pub fn kill_cron(&mut self) {
        kill(&mut self.cron);
    }

    /// The machine loses its power, as far as a process can tell.
    pub fn kill_everything(&mut self) {
        self.kill_engine();
        self.kill_state();
        self.kill_cron();
    }

    pub async fn connect(&self, name: &str) -> Arc<IIIClient> {
        self.connect_in(name, None).await
    }

    pub async fn connect_in(&self, name: &str, namespace: Option<&str>) -> Arc<IIIClient> {
        let iii = Arc::new(register_worker(
            &self.url(),
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: name.to_string(),
                    ..WorkerMetadata::default()
                }),
                namespace: namespace.map(str::to_string),
                ..InitOptions::default()
            },
        ));
        self.until(&format!("{name} is connected"), || async {
            call(&iii, "engine::workers::list", json!({})).await.is_ok()
        })
        .await;
        iii
    }

    /// Waits up to 40 seconds, and shows the worker's log if it was not
    /// enough.
    pub async fn until<F: Future<Output = bool>>(&self, what: &str, done: impl Fn() -> F) {
        let deadline = Instant::now() + Duration::from_secs(40);
        while !done().await {
            if Instant::now() > deadline {
                let log = std::fs::read_to_string(self.dir.join("cron.log")).unwrap_or_default();
                let tail: Vec<&str> = log.lines().rev().take(40).collect();
                let tail: Vec<&str> = tail.into_iter().rev().collect();
                panic!("never happened: {what}\n{}", tail.join("\n"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.kill_everything();
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(function_id, payload)
    })
    .await
}

/// A call with metadata of its own, as the harness makes an agent's.
pub async fn call_stamped(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    metadata: Value,
) -> Result<Value, Error> {
    let call = CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(function_id, payload)
    };
    iii.call(call.metadata(metadata)).await
}
