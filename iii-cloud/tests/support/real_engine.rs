//! An isolated real engine (`III_ENGINE_BIN`) on an ephemeral port, for the
//! tests that need iii's own delivery. Tests skip when it is not set.
#![allow(dead_code)]

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

/// A port nobody has, and that no connection gets before the engine takes it: the system numbers those from 32768 on.
fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let next = NEXT.fetch_add(1, Ordering::Relaxed) + std::process::id() * 31;
        let port = 20_000 + (next % 12_000) as u16;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

pub struct RealEngine {
    child: Child,
    pub url: String,
    root: tempfile::TempDir,
    env: Vec<(String, String)>,
}

impl RealEngine {
    /// The engine binary, or `None` when the test may skip. Under `CI=true` an
    /// unset `III_ENGINE_BIN` fails the test unless `III_CLOUD_SKIP_REAL_ENGINE`
    /// is set to a non-empty value, so a CI run never passes green by not running.
    pub fn binary() -> Option<PathBuf> {
        if let Some(binary) = std::env::var_os("III_ENGINE_BIN") {
            return Some(PathBuf::from(binary));
        }
        if std::env::var("CI").is_ok_and(|v| v == "true")
            && std::env::var("III_CLOUD_SKIP_REAL_ENGINE")
                .unwrap_or_default()
                .is_empty()
        {
            panic!(
                "III_ENGINE_BIN is unset under CI=true: install the engine, or set III_CLOUD_SKIP_REAL_ENGINE=1 to skip the real-engine tests"
            );
        }
        None
    }

    /// Starts `III_ENGINE_BIN` with only its worker manager listening, on
    /// 127.0.0.1. `None` when the test may skip (see `binary`).
    pub async fn start() -> Option<Self> {
        Self::start_with_env(&[]).await
    }

    /// Like `start`, with extra environment for the engine process.
    pub async fn start_with_env(extra: &[(&str, &str)]) -> Option<Self> {
        Self::binary()?;
        let port = free_port();
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("engine.yaml"),
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        let env: Vec<(String, String)> = extra
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut engine = Self {
            child: Self::run(&root, &env),
            url: format!("ws://127.0.0.1:{port}"),
            root,
            env,
        };
        engine.answers().await;
        Some(engine)
    }

    fn run(root: &tempfile::TempDir, env: &[(String, String)]) -> Child {
        let log = std::fs::File::create(root.path().join("engine.log")).unwrap();
        Command::new(Self::binary().unwrap())
            .args(["--no-update-check", "--config"])
            .arg(root.path().join("engine.yaml"))
            .current_dir(root.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap()
    }

    /// It goes, and comes back at the same address: who was connected connects again by itself.
    pub async fn restart(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.child = Self::run(&self.root, &self.env);
        self.answers().await;
    }

    async fn answers(&mut self) {
        // One that ended as it started is started once more.
        tokio::time::sleep(Duration::from_millis(100)).await;
        for _ in 0..50 {
            if std::net::TcpStream::connect(&self.url["ws://".len()..]).is_ok() {
                break;
            }
            if self.child.try_wait().unwrap().is_some() {
                eprintln!("the engine ended: {}", self.log());
                self.child = Self::run(&self.root, &self.env);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let probe = self.client("engine-probe").await;
        tokio::time::timeout(Duration::from_secs(120), async {
            while call(&probe, "engine::functions::list", json!({}))
                .await
                .is_err()
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the engine answers");
        probe.shutdown_async().await;
    }

    /// The end of what the engine wrote.
    fn log(&self) -> String {
        let all = std::fs::read(self.root.path().join("engine.log")).unwrap_or_default();
        String::from_utf8_lossy(&all[all.len().saturating_sub(2_000)..]).into_owned()
    }

    /// A worker connection named `name`, once it is connected.
    pub async fn client(&self, name: &str) -> Arc<IIIClient> {
        self.client_in(None, name).await
    }

    /// The same, in a namespace.
    pub async fn client_in(&self, namespace: Option<&str>, name: &str) -> Arc<IIIClient> {
        let iii = register_worker(
            &self.url,
            InitOptions {
                namespace: namespace.map(str::to_owned),
                metadata: Some(WorkerMetadata {
                    name: name.into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        // The SDK gives up on a connection that hangs after 10 s, and tries again 2 s later.
        tokio::time::timeout(Duration::from_secs(120), async {
            while iii.get_connection_state() != IIIConnectionState::Connected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("connected to the engine: {}", self.log()));
        Arc::new(iii)
    }

    /// Waits until the engine lists `function_id`, and returns its row.
    pub async fn function(&self, iii: &IIIClient, function_id: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if let Ok(info) = call(
                    iii,
                    "engine::functions::info",
                    json!({ "function_id": function_id }),
                )
                .await
                {
                    return info;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the function is registered")
    }
}

impl Drop for RealEngine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, iii_sdk::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}
