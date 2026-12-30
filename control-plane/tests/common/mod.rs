//! Shared by the engine-backed suites: an engine on a free port, the
//! control-plane binary (killable and restartable on the same data), a
//! connected client and bounded waits. Nothing here uses a port or a
//! process that is not started by the test.

#![allow(dead_code)]

use std::net::{TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod schedules;

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, Error, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

/// A port no other test of this machine gets while this process lives: the clients a test leaves
/// behind connect again on their own, and would join the engine of the next one. Whoever takes a
/// port keeps the UDP port of the same number, and the others pass over it. They are below the ones
/// the system hands out, since an engine whose port is taken does not exit: its test would talk to
/// whoever has it.
fn free_port() -> u16 {
    let first = std::process::id() as u16;
    (0..20_000)
        .map(|n: u16| 10_000 + first.wrapping_add(n) % 20_000)
        .find(|port| {
            let Ok(kept) = UdpSocket::bind(("127.0.0.1", *port)) else {
                return false;
            };
            std::mem::forget(kept);
            TcpListener::bind(("127.0.0.1", *port)).is_ok()
        })
        .expect("a free port")
}

/// An `iii` engine with only the worker manager, killed on drop.
pub struct Engine {
    child: Child,
    pub url: String,
    _dir: tempfile::TempDir,
}

impl Engine {
    /// `None` (a skip) when there is no `iii` binary, unless `III_E2E_REQUIRE`
    /// is set. `III_BIN` names the binary.
    pub fn start() -> Option<Self> {
        Self::start_with("")
    }

    /// With the builtin `configuration` worker (files in a temp directory), so
    /// a test can set the control plane's policy.
    pub fn start_configured() -> Option<Self> {
        Self::start_with(
            "  - name: configuration\n    config:\n      adapter:\n        name: fs\n        config:\n          directory: ./configuration\n",
        )
    }

    fn start_with(extra: &str) -> Option<Self> {
        let binary = std::env::var("III_BIN").unwrap_or_else(|_| "iii".into());
        let dir = tempfile::tempdir().expect("a temp dir");
        let port = free_port();
        let config = dir.path().join("config.yaml");
        std::fs::write(
            &config,
            format!("workers:\n  - name: iii-worker-manager\n    config:\n      port: {port}\n      host: 127.0.0.1\n{extra}"),
        )
        .unwrap();
        let child = Command::new(&binary)
            .arg("--config")
            .arg(&config)
            .current_dir(dir.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let child = match child {
            Ok(child) => child,
            Err(error) => {
                assert!(
                    std::env::var("III_E2E_REQUIRE").is_err(),
                    "cannot start {binary}: {error}"
                );
                eprintln!("[skip] cannot start {binary}: {error}");
                return None;
            }
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Some(Self {
                    child,
                    url: format!("ws://127.0.0.1:{port}"),
                    _dir: dir,
                });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the engine did not listen on {port}");
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The control-plane binary on `data_dir`.
pub struct ControlPlane {
    child: Option<Child>,
    url: String,
    data_dir: PathBuf,
    namespace: Option<String>,
}

impl ControlPlane {
    pub fn start(url: &str, data_dir: &Path) -> Self {
        Self::start_with(url, data_dir, None)
    }

    /// In an engine namespace of its own, as `iii compose` runs it on a machine.
    pub fn start_in(url: &str, data_dir: &Path, namespace: &str) -> Self {
        Self::start_with(url, data_dir, Some(namespace.into()))
    }

    fn start_with(url: &str, data_dir: &Path, namespace: Option<String>) -> Self {
        let mut plane = Self {
            child: None,
            url: url.into(),
            data_dir: data_dir.into(),
            namespace,
        };
        plane.spawn();
        plane
    }

    fn spawn(&mut self) {
        let config = self.data_dir.with_extension("config.yaml");
        std::fs::write(&config, format!("data_dir: {}\n", self.data_dir.display())).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_control-plane"));
        command
            .arg("--config")
            .arg(&config)
            .arg("--url")
            .arg(&self.url)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(namespace) = &self.namespace {
            command.env("III_NAMESPACE", namespace);
        }
        self.child = Some(command.spawn().expect("the control-plane binary starts"));
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Kills the process (no clean shutdown): the crash case.
    pub fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn restart(&mut self) {
        self.kill();
        self.spawn();
    }
}

impl Drop for ControlPlane {
    fn drop(&mut self) {
        self.kill();
    }
}

pub async fn connect(url: &str, name: &str) -> Arc<IIIClient> {
    connect_in(url, name, None).await
}

/// A worker in its own namespace, as on a machine whose compose names one.
pub async fn connect_in(url: &str, name: &str, namespace: Option<&str>) -> Arc<IIIClient> {
    let iii = Arc::new(register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.into(),
                namespace: namespace.map(str::to_owned),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if call(&iii, "engine::workers::list", json!({})).await.is_ok() {
            return iii;
        }
    }
    panic!("could not connect {name} to {url}");
}

pub async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

/// Waits (bounded) until `check` returns `Some`.
pub async fn until<T, F, Fut>(seconds: u64, mut check: F) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(found) = check().await {
            return Some(found);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits until `control-plane::status` answers `ready`.
pub async fn wait_ready(caller: &IIIClient) {
    let ready = until(30, || async {
        let status = call(caller, "control-plane::status", json!({}))
            .await
            .ok()?;
        (status["state"] == "ready").then_some(())
    })
    .await;
    assert!(ready.is_some(), "the control plane did not become ready");
}

/// The active-or-not activities of a provider, as `activities::list` shows them.
pub async fn list(caller: &IIIClient, provider: &str, state: &str) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let page = call(
            caller,
            "control-plane::activities::list",
            json!({ "filter": { "provider": provider, "state": state }, "limit": 500, "cursor": cursor }),
        )
        .await
        .unwrap();
        all.extend(page["activities"].as_array().cloned().unwrap_or_default());
        if page["cursor"].is_null() {
            return all;
        }
        cursor = page["cursor"].clone();
    }
}

pub fn id_of(provider: &str, external_id: &str) -> String {
    iii_activity::activity_id(
        "default",
        provider,
        iii_activity::testing::KIND,
        external_id,
    )
}
