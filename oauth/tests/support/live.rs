//! An engine and the real workers, as programs of their own on a free port.
//!
//! The engine is `III_ENGINE_BIN`. The workers are this repository's, in the directory `III_WORKERS_BIN`:
//! `cargo build --manifest-path <worker>/Cargo.toml --target-dir <directory>` puts them in `<directory>/debug`. Without
//! one of them a test skips, and with `III_E2E_REQUIRE` it fails.
use std::fs::File;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, Error, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

pub struct Live {
    url: String,
    workers: PathBuf,
    running: Vec<Child>,
    root: tempfile::TempDir,
}

impl Live {
    pub async fn start() -> Option<Self> {
        Self::start_with(&[]).await
    }

    /// With these files in the project before the engine starts.
    pub async fn start_with(files: &[(&str, &str)]) -> Option<Self> {
        let path = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let (Some(engine), Some(workers)) = (path("III_ENGINE_BIN"), path("III_WORKERS_BIN"))
        else {
            assert!(
                std::env::var_os("III_E2E_REQUIRE").is_none(),
                "set III_ENGINE_BIN and III_WORKERS_BIN"
            );
            eprintln!("SKIPPED: set III_ENGINE_BIN and III_WORKERS_BIN to run it");
            return None;
        };
        let free = TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr());
        let port = free.expect("a free port").port();
        let mut live = Self {
            url: format!("ws://127.0.0.1:{port}"),
            workers,
            running: Vec::new(),
            root: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(live.home()).unwrap();
        std::fs::create_dir_all(live.project().join("config")).unwrap();
        for (name, text) in files {
            live.write(name, text);
        }
        let config = format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        );
        live.write("engine.yaml", &config);
        live.run(&engine, &["--no-update-check", "--config", "engine.yaml"]);
        Some(live)
    }

    /// Where the programs run.
    pub fn project(&self) -> PathBuf {
        self.root.path().join("project")
    }

    pub fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// What all the programs wrote.
    pub fn log(&self) -> PathBuf {
        self.root.path().join("programs.log")
    }

    /// A file for a program to start with.
    pub fn write(&self, name: &str, text: &str) {
        std::fs::write(self.project().join(name), text).unwrap();
    }

    /// One of this repository's workers.
    pub fn worker(&mut self, name: &str, args: &[&str]) {
        let program = self.workers.join(name);
        self.run(&program, args);
    }

    pub fn run(&mut self, program: &Path, args: &[&str]) {
        self.run_with(program, args, &self.log());
    }

    /// The engine goes away and comes back at the same address, with nothing registered.
    pub fn restart_engine(&mut self) {
        let mut engine = self.running.remove(0);
        engine.kill().unwrap();
        engine.wait().unwrap();
        let engine = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from);
        self.run(
            &engine.unwrap(),
            &["--no-update-check", "--config", "engine.yaml"],
        );
        // The first is the engine, for the next time and for the end.
        let engine = self.running.pop().unwrap();
        self.running.insert(0, engine);
    }

    /// With a log of its own.
    pub fn run_with(&mut self, program: &Path, args: &[&str], log: &Path) {
        let log = File::options().create(true).append(true).open(log).unwrap();
        let mut command = Command::new(program);
        // Only what it needs: no proxy, and no address of another engine.
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home())
            .env("III_URL", &self.url)
            .env("III_TELEMETRY_ENABLED", "false")
            // The engine keeps its traces, for a test to read.
            .env("OTEL_ENABLED", "true")
            .env("OTEL_EXPORTER_TYPE", "memory")
            .current_dir(self.project())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        let started = command.spawn();
        let started = started.unwrap_or_else(|error| panic!("{}: {error}", program.display()));
        self.running.push(started);
    }

    /// A caller with this worker's name.
    pub fn client(&self, name: &str) -> Arc<IIIClient> {
        Arc::new(register_worker(
            &self.url,
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: name.to_owned(),
                    ..WorkerMetadata::default()
                }),
                ..InitOptions::default()
            },
        ))
    }

    /// For a wait of another kind: shows what the programs wrote when it takes too long.
    pub async fn wait_on(&self, since: Instant, what: &str) {
        if since.elapsed() > Duration::from_secs(60) {
            let log = std::fs::read_to_string(self.log()).unwrap_or_default();
            panic!("never happened: {what}\n{log}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    /// Asks until the answer is a good one. Shows what the programs wrote when it never is.
    pub async fn until(
        &self,
        iii: &IIIClient,
        function: &str,
        is_good: impl Fn(&Value) -> bool,
    ) -> Value {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let answer = call(iii, function, json!({})).await;
            if let Some(answer) = answer.as_ref().ok().filter(|answer| is_good(answer)) {
                return answer.clone();
            }
            if Instant::now() > end {
                let log = std::fs::read_to_string(self.log()).unwrap_or_default();
                panic!("{function} answered {answer:?}\n{log}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        // The engine last.
        for program in self.running.iter_mut().rev() {
            let _ = program.kill();
            let _ = program.wait();
        }
    }
}

pub async fn call(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(40_000),
        ..CallRequest::new(function, payload)
    })
    .await
}
