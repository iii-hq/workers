//! An isolated stack: one `iii` engine and the workers of the branch, each a
//! process of its own, started from prebuilt binaries (`E2E_BIN_DIR`, see
//! `build.sh`). Nothing here touches a port, a folder or a process that the
//! test did not start.

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

use super::client::{connect, wait_function, wait_ready};

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .expect("a free port")
}

/// The folder of the prebuilt worker binaries; `None` skips the suite unless
/// `III_E2E_REQUIRE` is set (CI sets it).
pub fn bin_dir() -> Option<PathBuf> {
    match std::env::var("E2E_BIN_DIR") {
        Ok(dir) => Some(PathBuf::from(dir)),
        Err(_) => {
            assert!(
                std::env::var("III_E2E_REQUIRE").is_err(),
                "E2E_BIN_DIR is not set: run control-plane/tests/e2e/build.sh and point it at the output"
            );
            eprintln!("[skip] E2E_BIN_DIR is not set");
            None
        }
    }
}

/// What a test wants running next to the engine.
#[derive(Clone, Copy, Default)]
pub struct Parts {
    /// queue, state, session-manager, context-manager, harness, workflow.
    pub agents: bool,
    /// The ide: `shell::*` jobs.
    pub ide: bool,
    /// The `system` worker (resource samples).
    pub system: bool,
}

impl Parts {
    pub fn all() -> Self {
        Self {
            agents: true,
            ide: true,
            system: true,
        }
    }
}

pub struct Stack {
    pub url: String,
    pub root: PathBuf,
    _tmp: Option<tempfile::TempDir>,
    bins: PathBuf,
    port: u16,
    engine: Option<Child>,
    procs: BTreeMap<String, Child>,
    /// Pids of processes a job started on the stack's behalf (they outlive
    /// the worker that started them): killed on drop.
    leaked: Vec<u32>,
}

impl Stack {
    /// A stack with `parts`, without the control plane (see `start_control_plane`).
    /// `None` is a skip.
    pub async fn start(name: &str, parts: Parts) -> Option<Self> {
        let bins = bin_dir()?;
        let (tmp, root) = match std::env::var("E2E_WORK_DIR") {
            Ok(dir) => {
                let root = PathBuf::from(dir).join(name);
                let _ = std::fs::remove_dir_all(&root);
                std::fs::create_dir_all(&root).unwrap();
                (None, root)
            }
            Err(_) => {
                let tmp = tempfile::tempdir().expect("a temp dir");
                let root = tmp.path().to_path_buf();
                (Some(tmp), root)
            }
        };
        for dir in ["logs", "engine", "seeds", "home", "data", "data/work"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let port = free_port();
        let mut stack = Stack {
            url: format!("ws://127.0.0.1:{port}"),
            root,
            _tmp: tmp,
            bins,
            port,
            engine: None,
            procs: BTreeMap::new(),
            leaked: Vec::new(),
        };
        stack.start_engine().await;
        let probe = connect(&stack.url, "e2e-boot").await;

        if parts.agents {
            for (worker, ready) in [
                ("queue", "queue::define"),
                ("state", "state::get"),
                ("session-manager", "session::create"),
                ("context-manager", "context::assemble"),
            ] {
                stack.spawn_worker(worker);
                wait_function(&probe, ready, 60).await;
            }
        }
        if parts.ide {
            stack.spawn_worker("ide");
            wait_function(&probe, "shell::exec_bg", 60).await;
        }
        if parts.system {
            stack.spawn_worker("system");
            wait_function(&probe, "system::processes::usage", 60).await;
        }
        if parts.agents {
            stack.spawn_worker("harness");
            wait_function(&probe, "harness::send", 60).await;
            stack.spawn_worker("workflow");
            wait_function(&probe, "workflow::start", 60).await;
        }
        probe.shutdown_async().await;
        Some(stack)
    }

    async fn start_engine(&mut self) {
        let dir = self.root.join("engine");
        let config = dir.join("engine.yaml");
        std::fs::write(
            &config,
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n  - name: configuration\n    config:\n      adapter:\n        name: fs\n        config:\n          directory: {config_dir}\n",
                port = self.port,
                config_dir = dir.join("configuration").display(),
            ),
        )
        .unwrap();
        let binary = std::env::var("III_BIN").unwrap_or_else(|_| "iii".into());
        let child = Command::new(&binary)
            .arg("--config")
            .arg(&config)
            .arg("--no-update-check")
            .current_dir(&dir)
            .env_clear()
            .envs(self.base_env())
            .env("III_TELEMETRY_ENABLED", "false")
            .stdout(self.log("engine", "out"))
            .stderr(self.log("engine", "err"))
            .spawn()
            .unwrap_or_else(|e| panic!("cannot start {binary}: {e}"));
        self.engine = Some(child);
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if std::net::TcpStream::connect(("127.0.0.1", self.port)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the engine did not listen on {}", self.port);
    }

    fn base_env(&self) -> Vec<(String, String)> {
        let mut env = vec![(
            "HOME".to_owned(),
            self.root.join("home").display().to_string(),
        )];
        for key in ["PATH", "LANG", "RUST_LOG"] {
            if let Ok(value) = std::env::var(key) {
                env.push((key.to_owned(), value));
            }
        }
        env
    }

    fn log(&self, name: &str, ext: &str) -> Stdio {
        let path = self.root.join("logs").join(format!("{name}.{ext}"));
        Stdio::from(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .expect("a log file"),
        )
    }

    /// The seed (`--config`) a worker starts with, written to the stack's folder.
    fn seed(&self, worker: &str) -> Option<PathBuf> {
        let root = &self.root;
        let value = match worker {
            "session-manager" => json!({ "adapter": { "name": "fs",
                "config": { "data_dir": root.join("data/session").display().to_string() } } }),
            "context-manager" => {
                json!({ "lease_dir": root.join("data/leases").display().to_string() })
            }
            "queue" => json!({ "adapter": { "name": "builtin", "config": {
                "store_method": "file_based",
                "file_path": root.join("data/queue").display().to_string(),
                "save_interval_ms": 1000 } } }),
            "harness" => json!({ "default_filesystem_root": "off" }),
            "ide" => json!({
                "max_bg_timeout_ms": 0,
                "job_retention_secs": 3600,
                "working_dir": root.join("data/work").display().to_string(),
                "env": { "inherit": true },
                "fs": { "allow_unjailed": true },
            }),
            "control-plane" => {
                json!({ "data_dir": root.join("data/control-plane").display().to_string() })
            }
            _ => return None,
        };
        let path = root.join("seeds").join(format!("{worker}.yaml"));
        std::fs::write(&path, serde_yaml_ng::to_string(&value).unwrap()).unwrap();
        Some(path)
    }

    fn command(&self, worker: &str, bin: &Path) -> Command {
        let mut command = Command::new(bin);
        command.arg("--url").arg(&self.url);
        if let Some(seed) = self.seed(worker) {
            command.arg("--config").arg(seed);
        }
        command
            .current_dir(&self.root)
            .env_clear()
            .envs(self.base_env())
            .stdout(self.log(worker, "out"))
            .stderr(self.log(worker, "err"));
        command
    }

    /// Starts `worker` (a binary of `E2E_BIN_DIR`).
    pub fn spawn_worker(&mut self, worker: &str) {
        let bin = self.bins.join(worker);
        assert!(bin.exists(), "{} is missing: run build.sh", bin.display());
        let child = self
            .command(worker, &bin)
            .spawn()
            .unwrap_or_else(|e| panic!("cannot start {worker}: {e}"));
        self.procs.insert(worker.to_owned(), child);
    }

    /// Starts the control plane (the binary the test target was built with)
    /// on the stack's engine and data folder.
    pub fn spawn_control_plane(&mut self) -> u32 {
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_control-plane"));
        let child = self
            .command("control-plane", &bin)
            .spawn()
            .expect("the control-plane binary starts");
        let pid = child.id();
        self.procs.insert("control-plane".to_owned(), child);
        pid
    }

    /// SIGKILL: no clean shutdown.
    pub fn kill(&mut self, worker: &str) {
        if let Some(mut child) = self.procs.remove(worker) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn pid(&self, worker: &str) -> Option<u32> {
        self.procs.get(worker).map(Child::id)
    }

    /// The control plane, started and ready.
    pub async fn start_control_plane(&mut self) -> std::sync::Arc<iii_sdk::IIIClient> {
        self.spawn_control_plane();
        let caller = connect(&self.url, "e2e-caller").await;
        wait_ready(&caller, 60).await;
        caller
    }

    /// Remember a process a job started, to kill it when the stack goes away.
    pub fn track_pid(&mut self, pid: u32) {
        self.leaked.push(pid);
    }

    pub fn log_text(&self, name: &str) -> String {
        let mut text = String::new();
        for ext in ["out", "err"] {
            text += &std::fs::read_to_string(self.root.join("logs").join(format!("{name}.{ext}")))
                .unwrap_or_default();
        }
        text
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        for pid in self.leaked.drain(..) {
            let _ = Command::new("kill")
                .arg("-KILL")
                .arg(pid.to_string())
                .stderr(Stdio::null())
                .status();
        }
        for (_, mut child) in std::mem::take(&mut self.procs) {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(mut engine) = self.engine.take() {
            let _ = engine.kill();
            let _ = engine.wait();
        }
    }
}

/// `/proc/<pid>/stat` field 22: the start time in clock ticks, the second half
/// of a process identity (a reused pid has another).
pub fn start_ticks(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name (field 2) may hold spaces and parentheses: count after its `)`.
    let after = stat.rsplit_once(')')?.1;
    after.split_whitespace().nth(19)?.parse().ok()
}

/// Alive and the same process (not a reused pid).
pub fn is_same_process(pid: u32, ticks: u64) -> bool {
    start_ticks(pid) == Some(ticks)
        && std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| {
                !s.rsplit_once(')')
                    .is_some_and(|(_, r)| r.trim_start().starts_with('Z'))
            })
            .unwrap_or(false)
}

/// Cumulative `utime + stime` of a process in clock ticks.
pub fn cpu_ticks(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

/// `VmRSS` in bytes.
pub fn rss_bytes(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
}

pub fn clk_tck() -> f64 {
    Command::new("getconf")
        .arg("CLK_TCK")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(100.0)
}
