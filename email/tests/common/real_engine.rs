//! An isolated real engine (`III_ENGINE_BIN`) on an ephemeral 127.0.0.1 port,
//! and this repository's `state` worker (`III_STATE_BIN`) on it.

#![allow(dead_code)]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

/// The program `variable` names. `None` (the test skips) without it, except
/// under `CI=true`, where CI provides it and a missing one must fail.
pub fn supplied(variable: &str) -> Option<PathBuf> {
    let binary = std::env::var_os(variable).map(PathBuf::from);
    assert!(
        binary.is_some() || std::env::var("CI").as_deref() != Ok("true"),
        "{variable} is unset under CI=true: CI provides it for these tests"
    );
    binary
}

pub struct RealEngine {
    child: Child,
    url: String,
    root: tempfile::TempDir,
}

impl RealEngine {
    pub async fn start() -> Option<Self> {
        let binary = supplied("III_ENGINE_BIN")?;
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
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let engine = Self {
            child,
            url: format!("ws://127.0.0.1:{port}"),
            root,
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

    pub async fn client(&self, name: &str) -> Arc<IIIClient> {
        let iii = register_worker(
            &self.url,
            InitOptions {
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
}

impl Drop for RealEngine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// This repository's `state` worker (`III_STATE_BIN`), on the engine, with its default store:
/// files, here in the engine's directory.
pub struct RealState {
    child: Child,
}

impl RealState {
    pub async fn start(binary: &Path, engine: &RealEngine) -> Self {
        let root = engine.root.path();
        let config = root.join("state.yaml");
        let store = json!({ "adapter": { "name": "kv", "config": {
            "store_method": "file_based", "file_path": root.join("state"),
        } } });
        std::fs::write(&config, store.to_string()).unwrap();
        let child = Command::new(std::path::absolute(binary).unwrap())
            .arg("--config")
            .arg(&config)
            .args(["--url", &engine.url])
            .current_dir(root)
            .env("HOME", root)
            .env_remove("III_COMPOSE_DIR")
            .env("III_TELEMETRY_ENABLED", "false")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let state = Self { child };
        // `state::get` comes after the claim and the namespaces it restores.
        let probe = engine.client("state-probe").await;
        until_answers(&probe, "state::get").await;
        probe.shutdown_async().await;
        state
    }

    /// Stops it as `compose` does, with SIGTERM: it saves what it holds.
    pub async fn stop(mut self) {
        let pid = self.child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status();
        assert!(sent.unwrap().success(), "SIGTERM reaches state");
        until("state stops", || self.child.try_wait().unwrap().is_some()).await;
    }
}

impl Drop for RealState {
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

pub async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

pub async fn until_answers(iii: &IIIClient, function_id: &str) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while call(
            iii,
            function_id,
            json!({ "scope": "probe", "key": "probe" }),
        )
        .await
        .is_err()
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the state worker answers");
}
