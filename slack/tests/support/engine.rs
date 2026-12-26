//! A real engine for one test: `III_ENGINE_BIN`, or `iii` on PATH, with an
//! engine-only config on a free port. Without either the test skips;
//! `III_E2E_REQUIRE=1` makes that a failure, and so does `CI=true`, where a
//! green run must have run it (`ci.yml` installs one for slack).

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

pub struct Engine {
    url: String,
    child: Child,
    dir: PathBuf,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn skip(reason: &str) {
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    let required = is("III_E2E_REQUIRE", "1") || is("CI", "true");
    assert!(!required, "{reason}");
    eprintln!("skipping: {reason}");
}

pub async fn spawn() -> Result<Engine, String> {
    let bin = std::env::var("III_ENGINE_BIN").unwrap_or_else(|_| "iii".into());
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map_err(|e| e.to_string())?
        .port();
    let dir = std::env::temp_dir().join(format!("slack-engine-{}-{port}", std::process::id()));
    std::fs::create_dir_all(dir.join("config")).map_err(|e| e.to_string())?;
    let config = format!(
        "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n  - name: configuration\n    config:\n      adapter:\n        name: fs\n        config:\n          directory: \"{}\"\n",
        dir.join("config").display(),
    );
    std::fs::write(dir.join("config.yaml"), config).map_err(|e| e.to_string())?;
    let child = Command::new(&bin)
        .arg("--no-update-check")
        .arg("--config")
        .arg(dir.join("config.yaml"))
        .current_dir(&dir)
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("no engine ({bin}: {e}); set III_ENGINE_BIN"))?;
    let engine = Engine {
        url: format!("ws://127.0.0.1:{port}"),
        child,
        dir,
    };
    let probe = engine.client("probe");
    let deadline = Instant::now() + Duration::from_secs(30);
    while engine
        .call(&probe, "engine::workers::list", json!({}))
        .await
        .is_err()
    {
        if Instant::now() > deadline {
            return Err(format!("the engine {bin} did not start"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    probe.shutdown_async().await;
    Ok(engine)
}

impl Engine {
    /// A worker of its own on this engine; names are unique per engine.
    pub fn client(&self, name: &str) -> Arc<IIIClient> {
        let options = InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        };
        Arc::new(register_worker(&self.url, options))
    }

    pub async fn call(&self, client: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
        client
            .call(CallRequest {
                function_id: id.into(),
                payload,
                action: None,
                timeout_ms: Some(5000),
            })
            .await
    }
}

pub async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "not in 20 seconds: {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
