//! An isolated engine (`III_ENGINE_BIN`) on a port of its own, for the tests that need the engine's word.
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

pub struct Engine {
    child: Child,
    url: String,
    root: tempfile::TempDir,
}

impl Engine {
    /// `None` without `III_ENGINE_BIN`: the test may skip.
    pub async fn start() -> Option<Self> {
        let binary = std::env::var_os("III_ENGINE_BIN")?;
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
        let log = std::fs::File::create(root.path().join("engine.log")).unwrap();
        let child = Command::new(binary)
            .args(["--no-update-check", "--config"])
            .arg(&config)
            .current_dir(root.path())
            // The engine keeps a marker under $HOME.
            .env("HOME", root.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "true")
            .env("OTEL_EXPORTER_TYPE", "memory")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let engine = Self {
            child,
            url: format!("ws://127.0.0.1:{port}"),
            root,
        };
        let probe = engine.client("probe", None).await;
        wait_for(&probe, "engine::functions::list").await;
        probe.shutdown_async().await;
        Some(engine)
    }

    /// What the real `iii call` answers with telemetry off, when it has no name of its own.
    pub async fn nameless_cli(&self, function: &str) -> String {
        let binary = std::env::var_os("III_ENGINE_BIN").unwrap();
        let mut command = tokio::process::Command::new(binary);
        command
            .args(["call", "--engine", &self.url, function, "--json", "{}"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self._root.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .stdin(Stdio::null());
        let ran = command.output().await.expect("the CLI runs");
        let said = [ran.stdout, ran.stderr].concat();
        String::from_utf8_lossy(&said).into_owned()
    }

    pub async fn client(&self, name: &str, namespace: Option<&str>) -> Arc<IIIClient> {
        let iii = register_worker(
            &self.url,
            InitOptions {
                namespace: namespace.map(str::to_owned),
                metadata: Some(WorkerMetadata {
                    name: name.to_owned(),
                    ..WorkerMetadata::default()
                }),
                ..InitOptions::default()
            },
        );
        let connected = tokio::time::timeout(Duration::from_secs(60), async {
            while iii.get_connection_state() != IIIConnectionState::Connected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        if connected.await.is_err() {
            let log = std::fs::read_to_string(self.root.path().join("engine.log"));
            panic!(
                "{name} never reached the engine at {}\n{}",
                self.url,
                log.unwrap_or_default()
            );
        }
        Arc::new(iii)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn call(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(function, payload)
    })
    .await
}

pub fn code(result: Result<Value, Error>) -> String {
    match result {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

pub async fn wait_for(iii: &IIIClient, function: &str) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while call(
            iii,
            "engine::functions::info",
            json!({ "function_id": function }),
        )
        .await
        .is_err()
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the function is registered");
}
