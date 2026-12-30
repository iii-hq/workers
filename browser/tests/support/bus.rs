//! An `iii` engine and the worker binary of one test, on a port and a data
//! dir of their own, with the worker restartable in between.

#![allow(dead_code)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::{private_home, required};

pub struct Bus {
    iii: Child,
    worker: Child,
    engine_ws: String,
    config_path: PathBuf,
    pub data_dir: PathBuf,
    env: Vec<(String, String)>,
    pub client: IIIClient,
}

impl Bus {
    /// Boot with `seed` (YAML under `browser:`) and `env` on the worker.
    /// None when `iii` or a Chromium is missing, or in the parent of the
    /// private-HOME child.
    pub async fn boot(seed: &str, env: &[(&str, &str)]) -> Option<Self> {
        let iii_bin = required::required(which::which("iii").ok(), "`iii` on PATH")?;
        required::required(
            browser::chromium::resolve_executable(&browser::config::WorkerConfig::default()),
            "a Chromium",
        )?;
        if !private_home::in_child() {
            return None;
        }
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind loopback")
            .local_addr()
            .expect("local addr")
            .port();
        let nonce = uuid::Uuid::new_v4().simple();
        let config_path = std::env::temp_dir().join(format!("browser-bus-{nonce}.yaml"));
        std::fs::write(
            &config_path,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .expect("engine config");
        let data_dir = std::env::temp_dir().join(format!("browser-bus-data-{nonce}"));
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::write(seed_path(&data_dir), format!("browser:\n{seed}")).expect("seed");
        let iii = Command::new(&iii_bin)
            .args(["--config", config_path.to_str()?, "--no-update-check"])
            .current_dir(&data_dir)
            // The engine writes an `iii ps` marker under $HOME/.iii/run.
            .env("HOME", &data_dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start iii");
        sleep(Duration::from_millis(800)).await;
        let engine_ws = format!("ws://127.0.0.1:{port}");
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let worker = start_worker(&engine_ws, &data_dir, &env);
        let client = register_worker(&engine_ws, InitOptions::default());
        let bus = Self {
            iii,
            worker,
            engine_ws,
            config_path,
            data_dir,
            env,
            client,
        };
        bus.await_worker().await;
        Some(bus)
    }

    /// End the worker the way a service manager does, and start it again.
    pub async fn restart_worker(&mut self) {
        end(&mut self.worker, Duration::from_secs(20));
        self.worker = start_worker(&self.engine_ws, &self.data_dir, &self.env);
        self.await_worker().await;
    }

    async fn await_worker(&self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            sleep(Duration::from_millis(300)).await;
            match self.try_call("browser::sessions::list", json!({})).await {
                Ok(_) => return,
                Err(e) => assert!(Instant::now() < deadline, "the worker did not come up: {e}"),
            }
        }
    }

    pub async fn try_call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        timeout(
            Duration::from_secs(70),
            self.client.call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(60_000),
            }),
        )
        .await
        .map_err(|_| format!("{function_id} timed out"))?
        .map_err(|e| format!("{function_id} failed: {e}"))
    }

    pub async fn call(&self, function_id: &str, payload: Value) -> Value {
        self.try_call(function_id, payload)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// Open a tab with `input` and return its id.
    pub async fn open(&self, input: Value) -> String {
        self.call("browser::sessions::start", input).await["session_id"]
            .as_str()
            .expect("session_id")
            .to_string()
    }

    pub async fn evaluate(&self, session_id: &str, expression: &str) -> Value {
        let out = self
            .call(
                "browser::evaluate",
                json!({ "session_id": session_id, "expression": expression }),
            )
            .await;
        assert_eq!(out["ok"], true, "{expression}: {out}");
        out["value"].clone()
    }

    /// The tab as `browser::sessions::list` shows it.
    pub async fn listed(&self, session_id: &str) -> Value {
        let list = self.call("browser::sessions::list", json!({})).await;
        list["sessions"]
            .as_array()
            .expect("sessions")
            .iter()
            .find(|tab| tab["session_id"] == session_id)
            .unwrap_or_else(|| panic!("{session_id} is not listed: {list}"))
            .clone()
    }

    /// Poll the listed tab until `until` holds for it.
    pub async fn wait_listed(&self, session_id: &str, until: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let tab = self.listed(session_id).await;
            if until(&tab) {
                return tab;
            }
            assert!(Instant::now() < deadline, "it never came to that: {tab}");
            sleep(Duration::from_millis(200)).await;
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        // SIGTERM first, so the worker closes its Chromium.
        end(&mut self.worker, Duration::from_secs(8));
        let _ = self.iii.kill();
        let _ = self.iii.wait();
        let _ = std::fs::remove_file(&self.config_path);
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

fn seed_path(data_dir: &Path) -> PathBuf {
    data_dir.join("browser-seed.yaml")
}

fn start_worker(engine_ws: &str, data_dir: &Path, env: &[(String, String)]) -> Child {
    let log = std::env::var_os("BROWSER_TEST_WORKER_LOG").and_then(|path| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_browser"));
    command
        .args(["--url", engine_ws, "--config"])
        .arg(seed_path(data_dir))
        .env("III_COMPOSE_DIR", data_dir)
        // The worker writes its `iii ps` marker under $HOME/.iii/run.
        .env("HOME", data_dir)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stderr(Stdio::null());
    match log {
        Some(file) => command.env("RUST_LOG", "debug").stdout(file),
        None => command.stdout(Stdio::null()),
    };
    command.spawn().expect("start the worker")
}

fn end(child: &mut Child, patience: Duration) {
    // SAFETY: plain libc call on the child pid we spawned.
    unsafe {
        libc::kill(child.id() as i32, libc::SIGTERM);
    }
    let deadline = Instant::now() + patience;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// A loopback HTTP server answering every request with `html`; lives as long
/// as the test process.
pub fn serve_html(html: &'static str) -> String {
    use std::io::{Read, Write};

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                html.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://{addr}/")
}
