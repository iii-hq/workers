//! Shared test plumbing: a one-connection fake engine for bus-contract tests
//! and an isolated real engine for `--ignored` end-to-end tests.
#![allow(dead_code)]

use std::fs::File;
use std::net::TcpListener as StdListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_tungstenite::{accept_async, tungstenite::Message};

pub struct FakeEngine {
    pub url: String,
    task: JoinHandle<()>,
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Accept one worker, acknowledge it as an `observe.v2` engine with local
/// dispatch, hand every text frame to `handle` and send back the frames it
/// returns.
pub async fn fake_engine(
    mut handle: impl FnMut(Value) -> Vec<Value> + Send + 'static,
) -> FakeEngine {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(stream).await.unwrap();
        let registered = json!({
            "type": "workerregistered",
            "worker_id": "fake-secrets-worker",
            "features": ["observe.v1", "observe.v2", "local-dispatch.v1"],
        });
        socket
            .send(Message::Text(registered.to_string().into()))
            .await
            .unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Message::Text(text) = frame else {
                continue;
            };
            for reply in handle(serde_json::from_str(&text).unwrap()) {
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }
    });
    FakeEngine { url, task }
}

pub struct Engine {
    child: Child,
    _root: TempDir,
    pub url: String,
}

impl Engine {
    pub async fn start(case: &str) -> Self {
        let binary = std::env::var("III_ENGINE_BIN").expect("set III_ENGINE_BIN");
        assert!(
            PathBuf::from(&binary).is_absolute(),
            "III_ENGINE_BIN must be absolute"
        );
        // A free port, or the one the machine sets aside for tests: then
        // with `--test-threads=1`.
        let port = match std::env::var("III_ENGINE_PORT") {
            Ok(port) => port.parse().expect("III_ENGINE_PORT must be a port"),
            Err(_) => StdListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port(),
        };
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("engine.yaml");
        std::fs::write(
            &config,
            format!("workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"),
        )
        .unwrap();
        let reports = std::env::temp_dir().join(format!("secrets-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&reports).unwrap();
        let log_path = reports.join(format!("{case}.engine.log"));
        let log = File::create(&log_path).unwrap();
        eprintln!("Engine log: {}", log_path.display());
        let child = Command::new(binary)
            .args(["--no-update-check", "--config"])
            .arg(config)
            .current_dir(root.path())
            // The engine writes an `iii ps` marker under $HOME/.iii/run.
            .env("HOME", root.path())
            .env("RUST_LOG", "info")
            .env("OTEL_ENABLED", "false")
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap();
        let engine = Self {
            child,
            _root: root,
            url: format!("ws://127.0.0.1:{port}"),
        };
        let probe = connect(&engine.url, "secrets-engine-probe").await;
        wait_for(&probe, "engine::functions::list").await;
        probe.shutdown_async().await;
        engine
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn connect(url: &str, name: &str) -> IIIClient {
    let iii = register_worker(
        url,
        InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                name: name.into(),
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    tokio::time::timeout(Duration::from_secs(15), async {
        while iii.get_connection_state() != iii_sdk::runtime::IIIConnectionState::Connected {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("engine connection; inspect the preserved engine log");
    iii
}

pub async fn invoke(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
) -> Result<Value, iii_sdk::errors::Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

pub async fn wait_for(iii: &IIIClient, function_id: &str) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(value) = invoke(
                iii,
                "engine::functions::list",
                json!({"include_internal": true}),
            )
            .await
                && value.to_string().contains(&format!("\"{function_id}\""))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("registered function became discoverable");
}
