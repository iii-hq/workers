//! `secret_env` with the real `secrets` worker over a real engine: who may read
//! a value, for which call, and how often. What those two don't produce on
//! demand is in `secret_env.rs`. Every value here is made up.
//!
//! The engine is `III_ENGINE_BIN`, the worker `III_SECRETS_BIN`, else this
//! repository's own build (`cargo build --manifest-path secrets/Cargo.toml`).
//! Without one of them the test skips; `III_E2E_REQUIRE` makes that a failure.
#![cfg(unix)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

const VALUE: &str = "mk_Zq7/Rt+42xLw?ub&Kd=9";
const MANAGER: &str = "made-up-manager-token-0123456789abcdef";

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct World {
    /// Another worker, which also saves the values, with the manager token.
    other: IIIClient,
    // Stopped in this order, before their folder goes.
    _ide: Process,
    _secrets: Process,
    _engine: Process,
    folder: tempfile::TempDir,
}

fn binaries() -> Option<(PathBuf, PathBuf)> {
    let engine = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from);
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../secrets/target/debug/secrets");
    let secrets = std::env::var_os("III_SECRETS_BIN")
        .map(PathBuf::from)
        .or_else(|| built.is_file().then_some(built));
    let both = engine.zip(secrets);
    if both.is_none() {
        let what = "an iii engine (III_ENGINE_BIN) and a secrets worker (III_SECRETS_BIN)";
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "this test needs {what}"
        );
        eprintln!("[skip] this test needs {what}");
    }
    both
}

/// Starts a process with a home and a project of its own, and nothing of the
/// session's settings.
fn spawn(folder: &Path, name: &str, command: &mut Command, env: &[(&str, &str)]) -> Process {
    let log = File::create(folder.join(format!("{name}.log"))).unwrap();
    for (setting, _) in std::env::vars_os() {
        let text = setting.to_string_lossy().to_uppercase();
        if text.starts_with("III_") || text.starts_with("XDG_") || text.ends_with("_PROXY") {
            command.env_remove(setting);
        }
    }
    let child = command
        .env("HOME", folder.join("home"))
        .env("III_TELEMETRY_ENABLED", "false")
        .env("OTEL_ENABLED", "false")
        .envs(env.iter().copied())
        .current_dir(folder.join("project"))
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap_or_else(|error| panic!("{name} did not start: {error}"));
    Process(child)
}

impl World {
    async fn start() -> Option<Self> {
        let (engine_bin, secrets_bin) = binaries()?;
        let folder = tempfile::tempdir().unwrap();
        let at = folder.path();
        for part in ["home", "project"] {
            std::fs::create_dir(at.join(part)).unwrap();
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("ws://127.0.0.1:{port}");
        let manager = json!({
            "name": "iii-worker-manager",
            "config": { "host": "127.0.0.1", "port": port },
        });
        std::fs::write(
            at.join("engine.yaml"),
            json!({ "workers": [manager] }).to_string(),
        )
        .unwrap();
        std::fs::write(at.join("ide.yaml"), "{}").unwrap();

        let mut engine = Command::new(engine_bin);
        engine
            .args(["--no-update-check", "--config"])
            .arg(at.join("engine.yaml"));
        let mut secrets = Command::new(secrets_bin);
        secrets.args(["--url", &url]);
        let mut ide = Command::new(env!("CARGO_BIN_EXE_ide"));
        ide.args(["--url", &url, "--config"])
            .arg(at.join("ide.yaml"));
        // Only this one gets it.
        let token = [("III_SECRETS_MANAGER_TOKEN", MANAGER)];
        let world = Self {
            _engine: spawn(at, "engine", &mut engine, &[]),
            _secrets: spawn(at, "secrets", &mut secrets, &token),
            _ide: spawn(at, "ide", &mut ide, &[]),
            other: register_worker(
                &url,
                InitOptions {
                    metadata: Some(WorkerMetadata {
                        name: "other".to_string(),
                        ..WorkerMetadata::default()
                    }),
                    ..InitOptions::default()
                },
            ),
            folder,
        };
        world.until("secrets", "secrets::status", json!({})).await;
        let nothing = json!({ "command": "true", "args": [] });
        world.until("ide", "shell::exec", nothing).await;
        Some(world)
    }

    /// Calls until `worker` answers.
    async fn until(&self, worker: &str, function_id: &str, payload: Value) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while let Err(error) = self.call(function_id, payload.clone()).await {
            if Instant::now() > deadline {
                for name in ["engine", "secrets", "ide"] {
                    let log = std::fs::read_to_string(
                        self.folder.path().join(name).with_extension("log"),
                    );
                    eprintln!("--- {name}\n{}", log.unwrap_or_default());
                }
                panic!("{worker} never answered: {error}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        let request = CallRequest {
            timeout_ms: Some(30_000),
            ..CallRequest::new(function_id, payload)
        };
        self.other.call(request).await.map_err(|error| match error {
            Error::Remote { code, message, .. } => format!("{code}: {message}"),
            error => error.to_string(),
        })
    }

    /// Saves the value for `reader` and the variable `TOKEN` of exactly `call`,
    /// and gives `call` with its reference.
    async fn save_for(&self, request_id: &str, reader: &str, mut call: Value) -> Value {
        let mut bound = call.clone();
        bound["var"] = json!("TOKEN");
        let request = json!({
            "request_id": request_id,
            "reader": reader,
            "manager_token": MANAGER,
            "fields": [{ "name": "TOKEN", "value": VALUE, "for": bound }],
        });
        let saved = self.call("secrets::once::set", request).await.unwrap();
        assert!(!saved.to_string().contains(VALUE));
        call["secret_env"] = json!({ "TOKEN": saved["refs"]["TOKEN"] });
        call
    }

    async fn state(&self, request_id: &str) -> Value {
        let request = json!({ "request_id": request_id });
        let status = self.call("secrets::once::status", request).await.unwrap();
        status["state"].clone()
    }

    /// `sh` writes the variable into the file `name` and prints it.
    fn writes(&self, name: &str) -> (PathBuf, Value) {
        let project = self.folder.path().join("project");
        let script = format!("printf %s \"$TOKEN\" > {name}; echo \"it is $TOKEN\"");
        let call = json!({ "command": "sh", "args": ["-c", script], "cwd": project });
        (project.join(name), call)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_secret_of_the_real_worker_goes_to_its_command_once() {
    let Some(world) = World::start().await else {
        return;
    };
    let refused = |error: &str, code: &str| {
        assert!(error.contains("S223") && error.contains(code), "{error}");
        assert!(!error.contains(VALUE), "{error}");
    };

    let (seen, call) = world.writes("seen");
    let call = world.save_for("made-up-request-1", "ide", call).await;
    // Another command, folder or variable gets nothing and doesn't use it up.
    for (field, other) in [
        ("args", json!(["-c", "printf %s \"$TOKEN\" > seen"])),
        ("cwd", json!(world.folder.path())),
        (
            "secret_env",
            json!({ "OTHER": call["secret_env"]["TOKEN"] }),
        ),
    ] {
        let mut changed = call.clone();
        changed[field] = other;
        let error = world.call("shell::exec", changed).await.unwrap_err();
        refused(&error, "SECRET_FORBIDDEN");
    }
    // Neither does another worker that asks for exactly this command.
    let mut bound = call.clone();
    bound.as_object_mut().unwrap().remove("secret_env");
    bound["var"] = json!("TOKEN");
    let asks = json!({ "ref": call["secret_env"]["TOKEN"], "for": bound });
    let error = world.call("secrets::resolve", asks).await.unwrap_err();
    assert!(error.contains("SECRET_FORBIDDEN"), "{error}");
    assert!(!seen.exists());
    assert_eq!(world.state("made-up-request-1").await, "saved");

    let out = world.call("shell::exec", call.clone()).await.unwrap();
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), VALUE);
    assert_eq!(out["stdout"], "it is [TOKEN]\n");
    assert!(!out.to_string().contains(VALUE), "{out}");
    assert_eq!(world.state("made-up-request-1").await, "used");

    std::fs::remove_file(&seen).unwrap();
    let error = world.call("shell::exec", call).await.unwrap_err();
    refused(&error, "SECRET_USED");
    assert!(!seen.exists());

    // Saved for another worker, `ide` can't read it either.
    let (seen, call) = world.writes("not-mine");
    let call = world.save_for("made-up-request-2", "other", call).await;
    let error = world.call("shell::exec", call).await.unwrap_err();
    refused(&error, "SECRET_FORBIDDEN");
    assert!(!seen.exists());

    // A background job gets it the same way.
    let (seen, call) = world.writes("job");
    let call = world.save_for("made-up-request-3", "ide", call).await;
    let started = world.call("shell::exec_bg", call.clone()).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let ended = loop {
        let job = json!({ "job_id": started["job_id"] });
        let status = world.call("shell::status", job).await.unwrap();
        if status["job"]["status"] != "running" {
            break status;
        }
        assert!(Instant::now() < deadline, "{status}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), VALUE);
    assert_eq!(ended["job"]["stdout"], "it is [TOKEN]\n");
    assert!(!ended.to_string().contains(VALUE), "{ended}");
    let error = world.call("shell::exec_bg", call).await.unwrap_err();
    refused(&error, "SECRET_USED");
}
