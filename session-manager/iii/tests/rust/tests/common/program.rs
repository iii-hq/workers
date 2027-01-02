//! One running worker: the program in iii with a folder, settings and a namespace of its own.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use session_manager::config::{FsBackendConfig, StorageAdapter, WorkerConfig};
use tokio::sync::OnceCell;

/// The connection of the tests.
pub async fn client() -> Arc<IIIClient> {
    static CLIENT: OnceCell<Arc<IIIClient>> = OnceCell::const_new();
    let connect = || async {
        Arc::new(register_worker(
            &super::engine::ws_url(),
            InitOptions::default(),
        ))
    };
    CLIENT.get_or_init(connect).await.clone()
}

pub async fn call(namespace: &str, function: &str, payload: Value) -> Result<Value, String> {
    let request = CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    };
    client()
        .await
        .call(request.namespace(namespace))
        .await
        .map_err(|e| e.to_string())
}

pub struct Program {
    process: Child,
    _seed: tempfile::NamedTempFile,
}

impl Program {
    pub async fn start(
        namespace: &str,
        data_dir: &Path,
        cfg: &WorkerConfig,
        clock: Option<&PathBuf>,
    ) -> Self {
        let data_dir = data_dir.display().to_string();
        let adapter = StorageAdapter::Fs(FsBackendConfig {
            data_dir,
            ..Default::default()
        });
        let settings = json!(WorkerConfig {
            adapter,
            ..cfg.clone()
        });
        let seed = tempfile::NamedTempFile::new().expect("a file");
        std::fs::write(seed.path(), settings.to_string()).expect("the settings"); // JSON is YAML too
        let mut command = Command::new(env!("CARGO_BIN_EXE_session-manager"));
        command
            .arg("--config")
            .arg(seed.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        command
            .env("III_URL", super::engine::ws_url())
            .env("III_NAMESPACE", namespace);
        command.env(
            "III_CONFIG_NAME",
            format!("session-{}", uuid::Uuid::new_v4()),
        );
        if let Some(clock) = clock {
            command
                .env("TEST_CLOCK", clock)
                .env("LD_PRELOAD", concat!(env!("OUT_DIR"), "/clock.so"));
        }
        // SAFETY: between fork and exec it makes only this one system call. The program ends with the tests.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            })
        };
        let program = Self {
            process: command.spawn().expect("the program"),
            _seed: seed,
        };
        let until = Instant::now() + Duration::from_secs(10);
        while let Err(e) = call(namespace, "session::list", json!({ "limit": 1 })).await {
            assert!(Instant::now() < until, "the worker does not answer: {e}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        program
    }
}
impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
