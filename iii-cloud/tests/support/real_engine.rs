//! An isolated real engine (`III_ENGINE_BIN`) on an ephemeral port, for the
//! tests that need iii's own delivery. Tests skip when it is not set.
#![allow(dead_code)]

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

pub struct RealEngine {
    child: Child,
    pub url: String,
    _root: tempfile::TempDir,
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
        let binary = Self::binary()?;
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("engine.yaml");
        std::fs::write(
            &config,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        let child = Command::new(binary)
            .args(["--no-update-check", "--config"])
            .arg(&config)
            .current_dir(root.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .envs(extra.iter().copied())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let engine = Self {
            child,
            url: format!("ws://127.0.0.1:{port}"),
            _root: root,
        };
        let probe = engine.client("engine-probe").await;
        tokio::time::timeout(Duration::from_secs(30), async {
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
        Some(engine)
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
        tokio::time::timeout(Duration::from_secs(30), async {
            while iii.get_connection_state() != IIIConnectionState::Connected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("connected to the engine");
        Arc::new(iii)
    }

    /// Waits until the engine lists `function_id`, and returns its row.
    pub async fn function(&self, iii: &IIIClient, function_id: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(15), async {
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
