//! An engine, State and the `cockpit` worker as processes of their own, each of
//! which a test can kill as a crash would.
//!
//! The engine is `III_ENGINE_BIN`, else an `iii` on PATH; State is
//! `III_STATE_BIN`, else this repository's own build
//! (`cargo build --manifest-path state/Cargo.toml --bin state`). Without one
//! of them the test skips; `III_E2E_REQUIRE` turns the skip into a failure.
//! Each test's engine listens on a free port, or from `III_E2E_PORT` on.

use std::fs::OpenOptions;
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
    home: Option<Child>,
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

/// Of the `nth` engine: a client left by the test before would connect to an
/// engine on the same one.
fn port(nth: usize) -> u16 {
    if let Ok(first) = std::env::var("III_E2E_PORT") {
        let first: usize = first.parse().expect("III_E2E_PORT is a port");
        return u16::try_from(first + nth).expect("a port");
    }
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
        let nth = WORLDS.fetch_add(1, Ordering::SeqCst);
        let port = port(nth);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("home-e2e-{}-{nth}", std::process::id()));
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
            home: None,
        })
    }

    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    /// A process in the test's directory, with none of the session's proxies
    /// and engine settings.
    fn spawn(&self, name: &str, command: &mut Command) -> Option<Child> {
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(format!("{name}.log")))
            .expect("open a log");
        for proxy in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
            command.env_remove(proxy).env_remove(proxy.to_lowercase());
        }
        let child = command
            .env_remove("III_URL")
            .env_remove("III_ENGINE_WS_URL")
            .env_remove("III_COMPOSE_DIR")
            .env("HOME", self.dir.join("home"))
            .env("III_TELEMETRY_ENABLED", "false")
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("share the log"))
            .stderr(log)
            .spawn();
        Some(child.unwrap_or_else(|error| panic!("spawn {name}: {error}")))
    }

    pub async fn start_engine(&mut self) {
        let mut command = Command::new(&self.engine_bin);
        command.arg("--config").arg(self.dir.join("engine.yaml"));
        self.engine = self.spawn("engine", command.arg("--no-update-check"));
        let deadline = Instant::now() + Duration::from_secs(60);
        while std::net::TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(Instant::now() < deadline, "the engine never listened");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// `store` is `file_based` or `in_memory`.
    pub fn start_state(&mut self, store: &str) {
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
        self.state = self.spawn("state", &mut command);
    }

    pub fn start_home(&mut self) {
        self.start_home_as("");
    }

    /// As Compose starts the container `name`; it has none by itself.
    pub fn start_home_as(&mut self, name: &str) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_cockpit"));
        command.arg("--url").arg(self.url());
        command.env("III_WORKER_NAME", name);
        self.home = self.spawn("home", &mut command);
    }

    /// Everything, in the order a machine would.
    pub async fn start() -> Option<Self> {
        let mut live = Self::new()?;
        live.start_engine().await;
        live.start_state("file_based");
        live.start_home();
        Some(live)
    }

    pub fn kill_engine(&mut self) {
        kill(&mut self.engine);
    }

    pub fn kill_state(&mut self) {
        kill(&mut self.state);
    }

    pub fn kill_home(&mut self) {
        kill(&mut self.home);
    }

    /// What the engine's own CLI answers to `iii call`, or its refusal. The CLI
    /// says that it is one only with `telemetry`, which counts its uses.
    pub fn cli(&self, telemetry: bool, function_id: &str, payload: &Value) -> Result<Value, Value> {
        self.cli_with(None, telemetry, function_id, payload)
    }

    /// As [`Live::cli`], with what the harness of the shell puts in
    /// `III_CALL_DEFAULTS`.
    pub fn cli_with(
        &self,
        defaults: Option<&Value>,
        telemetry: bool,
        function_id: &str,
        payload: &Value,
    ) -> Result<Value, Value> {
        let mut command = Command::new(&self.engine_bin);
        command.args(["call", "--engine", &self.url(), function_id, "--json"]);
        // Nothing of this process: on CI there is no telemetry.
        command.arg(payload.to_string()).env_clear();
        command
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.dir.join("home"))
            .env("III_TELEMETRY_ENABLED", telemetry.to_string());
        if let Some(defaults) = defaults {
            command.env("III_CALL_DEFAULTS", defaults.to_string());
        }
        let ran = tokio::task::block_in_place(|| command.output()).expect("run the CLI");
        let read = |said: &[u8]| {
            let said = String::from_utf8_lossy(said);
            let start = said
                .find('{')
                .unwrap_or_else(|| panic!("no answer: {said}"));
            serde_json::from_str(&said[start..]).unwrap_or_else(|why| panic!("{why}: {said}"))
        };
        match ran.status.success() {
            true => Ok(read(&ran.stdout)),
            false => Err(read(&ran.stderr)),
        }
    }

    /// A client that has not said its name yet.
    pub fn client(&self, name: &str) -> Arc<IIIClient> {
        self.client_as(WorkerMetadata {
            name: name.to_string(),
            ..WorkerMetadata::default()
        })
    }

    pub fn client_as(&self, metadata: WorkerMetadata) -> Arc<IIIClient> {
        let options = InitOptions {
            metadata: Some(metadata),
            ..InitOptions::default()
        };
        Arc::new(register_worker(&self.url(), options))
    }

    pub async fn connect(&self, name: &str) -> Arc<IIIClient> {
        let iii = self.client(name);
        self.until(&format!("{name} is connected"), async || {
            call(&iii, "engine::workers::list", json!({})).await.is_ok()
        })
        .await;
        iii
    }

    /// Connects once the Dashboard can be read.
    pub async fn connect_to_home(&self, name: &str) -> Arc<IIIClient> {
        let iii = self.connect(name).await;
        self.home_is_there(&iii).await;
        iii
    }

    pub async fn home_is_there(&self, iii: &IIIClient) {
        self.until("The Dashboard can be read", async || {
            call(iii, "cockpit::dashboard::get", json!({}))
                .await
                .is_ok()
        })
        .await;
    }

    /// What a process wrote, all the times it ran.
    pub fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(format!("{name}.log"))).unwrap_or_default()
    }

    /// Waits up to 40 seconds, and shows the worker's log if it was not
    /// enough.
    pub async fn until(&self, what: &str, done: impl AsyncFn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(40);
        while !done().await {
            if Instant::now() > deadline {
                let log = self.log("home");
                let lines: Vec<&str> = log.lines().collect();
                let tail = &lines[lines.len().saturating_sub(40)..];
                panic!("never happened: {what}\n{}", tail.join("\n"));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.kill_home();
        self.kill_state();
        self.kill_engine();
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(request(function_id, payload)).await
}

/// What the harness of an agent's shell puts in `III_CALL_DEFAULTS` for the
/// conversation `session_id`: the field that each function says is the caller's.
pub async fn defaults_of(iii: &IIIClient, session_id: &str) -> Value {
    let ask = json!({ "include_internal": true });
    let list = call(iii, "engine::functions::list", ask).await.unwrap();
    let rows = list["functions"].as_array().unwrap().iter();
    let fields = rows.filter_map(|row| {
        let field = row["metadata"]["caller_session_field"].as_str()?;
        let id = row["function_id"].as_str()?;
        Some((id.to_string(), json!({ field: session_id })))
    });
    json!({ "default": fields.collect::<serde_json::Map<_, _>>() })
}

/// As the harness makes an agent's call.
pub async fn call_as_agent(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, Error> {
    let mark = json!({ "__harness_session": "s-1" });
    iii.call(request(function_id, payload).metadata(mark)).await
}

fn request(function_id: &str, payload: Value) -> CallRequest {
    CallRequest {
        timeout_ms: Some(20_000),
        ..CallRequest::new(function_id, payload)
    }
}
