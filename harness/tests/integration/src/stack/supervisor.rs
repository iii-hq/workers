use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::process::{DEFAULT_TEARDOWN_BUDGET, ProcessSpec, ProcessSupervisor, TeardownReport};

use super::config::{ENV_ALLOWLIST, WORKER_START_ORDER, write_engine_config, write_seed};
use super::manifest::write_stack_manifest;
use super::{EarlyExit, RunLayout, StackBins};

const ENGINE_STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const ENGINE_CONNECT_INTERVAL: Duration = Duration::from_millis(25);
const INTEGRATION_TELEMETRY_ENV: (&str, &str) = ("III_TELEMETRY_ENABLED", "false");
/// Not in `WORKER_START_ORDER`: a scenario asks for it with its rules.
const APPROVAL_GATE: &str = "approval-gate";

pub struct Stack {
    pub ws_url: String,
    pub paths: RunLayout,
    processes: ProcessSupervisor,
    /// Engine spawn recipe retained for deterministic fault-injection
    /// restarts: binary, arguments, and working directory.
    engine_recipe: Option<(PathBuf, Vec<String>, PathBuf)>,
    engine_restarts: u32,
}

#[derive(Debug)]
pub struct StackBootFailure {
    pub error: anyhow::Error,
    pub teardown: TeardownReport,
}

impl Stack {
    /// Spawn the engine and every pre-harness worker in declared order.
    pub async fn boot(bins: &StackBins, paths: RunLayout) -> Result<Stack, StackBootFailure> {
        match Self::boot_once(bins, &paths).await {
            Ok(stack) => Ok(stack),
            Err(BootError::BindRace(teardown)) if teardown.complete() => {
                tracing::warn!(
                    target: "harness_integration::stack",
                    "engine bind race; retrying with a fresh port set"
                );
                Self::boot_once(bins, &paths)
                    .await
                    .map_err(BootError::into_failure)
            }
            Err(BootError::BindRace(teardown)) => Err(StackBootFailure {
                error: anyhow::anyhow!("engine bind race cleanup was incomplete"),
                teardown,
            }),
            Err(error) => Err(error.into_failure()),
        }
    }

    async fn boot_once(bins: &StackBins, paths: &RunLayout) -> Result<Stack, BootError> {
        let missing = bins.missing_workers();
        if !missing.is_empty() {
            return Err(BootError::without_processes(anyhow::anyhow!(
                "missing --worker-bin for: {}",
                missing.join(", ")
            )));
        }

        let port = free_loopback_port().map_err(BootError::without_processes)?;
        let ws_url = format!("ws://127.0.0.1:{port}");
        let engine_yaml_path =
            write_engine_config(paths, port).map_err(BootError::without_processes)?;
        write_stack_manifest(bins, paths, port).map_err(BootError::without_processes)?;

        let engine_args = vec![
            "--config".to_string(),
            engine_yaml_path.to_string_lossy().into_owned(),
            "--no-update-check".to_string(),
        ];
        let mut stack = Stack {
            ws_url,
            paths: paths.clone(),
            processes: ProcessSupervisor::default(),
            engine_recipe: Some((
                bins.engine.clone(),
                engine_args.clone(),
                paths.engine_dir.clone(),
            )),
            engine_restarts: 0,
        };

        if let Err(error) = stack.spawn_engine(&bins.engine, &engine_args, &paths.engine_dir) {
            let teardown = stack.teardown().await;
            return Err(BootError::Other { error, teardown });
        }

        // Wait for the listener instead of guessing a fixed boot delay. Retry
        // only an explicit address-in-use exit; other failures are surfaced.
        let startup_deadline = tokio::time::Instant::now() + ENGINE_STARTUP_TIMEOUT;
        let early_exit = loop {
            if tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
            {
                break None;
            }
            if let Some(exit) = stack.early_exit() {
                break Some(exit);
            }
            if tokio::time::Instant::now() >= startup_deadline {
                let teardown = stack.teardown().await;
                return Err(BootError::Other {
                    error: anyhow::anyhow!("engine listener did not become ready"),
                    teardown,
                });
            }
            tokio::time::sleep(ENGINE_CONNECT_INTERVAL).await;
        };
        if let Some(exit) = early_exit {
            let retryable_bind_race =
                exit.name == "engine" && stderr_indicates_bind_race(&exit.stderr_log);
            let teardown = stack.teardown().await;
            if retryable_bind_race {
                return Err(BootError::BindRace(teardown));
            }
            return Err(BootError::Other {
                error: anyhow::anyhow!("{} exited during boot: {}", exit.name, exit.status),
                teardown,
            });
        }

        for worker in WORKER_START_ORDER {
            if let Err(error) = stack.spawn_worker(bins, worker) {
                let teardown = stack.teardown().await;
                return Err(BootError::Other { error, teardown });
            }
        }

        Ok(stack)
    }

    /// Spawn the harness after Observe so its first registry snapshot includes
    /// the run-scoped target. `extra_env` carries fixture-declared knobs
    /// (e.g. a shrunken fire-rate window) into the process under test.
    pub fn spawn_harness(
        &mut self,
        bins: &StackBins,
        extra_env: &[(String, String)],
    ) -> anyhow::Result<()> {
        self.spawn_worker_with_env("harness", &bins.harness, extra_env)
    }

    /// Spawn the approval gate with `rules` in its `--config` seed, the way
    /// the stack configures its other workers.
    pub fn spawn_approval_gate(
        &mut self,
        bins: &StackBins,
        rules: &serde_json::Value,
    ) -> anyhow::Result<()> {
        let seed = self.paths.seed_path(APPROVAL_GATE)?;
        std::fs::write(
            &seed,
            serde_yaml_ng::to_string(&serde_json::json!({ "rules": rules }))?,
        )?;
        let bin = bins
            .resolve(APPROVAL_GATE)
            .ok_or_else(|| anyhow::anyhow!("missing --worker-bin for: {APPROVAL_GATE}"))?;
        let args = [
            "--url".to_string(),
            self.ws_url.clone(),
            "--config".to_string(),
            seed.to_string_lossy().into_owned(),
        ];
        let root = self.paths.root.clone();
        self.spawn_child(APPROVAL_GATE, bin, &args, &root)
    }

    /// Spawn the production ADE worker on a run-scoped loopback port.
    pub fn spawn_console(&mut self, bin: &Path) -> anyhow::Result<String> {
        let port = free_loopback_port()?;
        let args = vec![
            "--url".to_string(),
            self.ws_url.clone(),
            "--http-port".to_string(),
            port.to_string(),
        ];
        let root = self.paths.root.clone();
        self.spawn_child("console", bin, &args, &root)?;
        Ok(format!("http://127.0.0.1:{port}"))
    }

    pub async fn kill_engine(&mut self) -> anyhow::Result<()> {
        let mut engine = self
            .processes
            .remove("engine")
            .ok_or_else(|| anyhow::anyhow!("no live engine child to kill"))?;
        engine.kill_now().await?;
        tracing::info!(
            target: "harness_integration::stack",
            "engine SIGKILLed for fault injection"
        );
        Ok(())
    }

    pub async fn kill_worker(&mut self, worker: &str) -> anyhow::Result<()> {
        let mut child = self
            .processes
            .remove(worker)
            .ok_or_else(|| anyhow::anyhow!("no live {worker} child to kill"))?;
        child.kill_now().await?;
        tracing::info!(
            target: "harness_integration::stack",
            worker,
            "worker stopped for fault injection"
        );
        Ok(())
    }

    pub fn respawn_engine(&mut self) -> anyhow::Result<()> {
        let (bin, args, cwd) = self
            .engine_recipe
            .clone()
            .ok_or_else(|| anyhow::anyhow!("stack has no engine recipe"))?;
        self.engine_restarts += 1;
        let log_name = format!("engine.restart{}", self.engine_restarts);
        self.spawn_engine_logged(&log_name, &bin, &args, &cwd)
    }

    pub fn respawn_worker(&mut self, bins: &StackBins, worker: &str) -> anyhow::Result<()> {
        self.spawn_worker(bins, worker)
    }

    /// Start a worker that only one scenario has, with that scenario's own
    /// programs first on its PATH.
    pub fn spawn_extra_worker(&mut self, bins: &StackBins, worker: &str) -> anyhow::Result<()> {
        let bin = bins
            .resolve(worker)
            .ok_or_else(|| anyhow::anyhow!("no binary configured for {worker}"))?;
        let path = std::env::var("PATH").unwrap_or_default();
        let path = format!("{}:{path}", self.paths.programs_dir().display());
        self.spawn_worker_with_env(worker, bin, &[("PATH".into(), path)])
    }

    fn spawn_worker(&mut self, bins: &StackBins, worker: &str) -> anyhow::Result<()> {
        let bin = bins
            .resolve(worker)
            .ok_or_else(|| anyhow::anyhow!("no binary configured for {worker}"))?;
        // Exercise the Console's identity lookup even when the worker's
        // configuration name differs from its form name, as it can in Compose.
        if bins.console.is_some() && worker == "iii-directory" {
            return self.spawn_worker_with_env(
                worker,
                bin,
                &[("III_CONFIG_NAME".into(), "playground-directory".into())],
            );
        }
        self.spawn_worker_with_env(worker, bin, &[])
    }

    fn spawn_worker_with_env(
        &mut self,
        worker: &str,
        bin: &Path,
        extra_env: &[(String, String)],
    ) -> anyhow::Result<()> {
        let paths = self.paths.clone();
        let mut args = vec!["--url".to_string(), self.ws_url.clone()];
        if let Some(seed_path) = write_seed(worker, &paths)? {
            args.push("--config".to_string());
            args.push(seed_path.to_string_lossy().into_owned());
        }
        self.spawn_child_with_env(worker, bin, &args, &paths.root, extra_env)
    }

    fn spawn_engine(&mut self, bin: &Path, args: &[String], cwd: &Path) -> anyhow::Result<()> {
        self.spawn_engine_logged("engine", bin, args, cwd)
    }

    pub(super) fn spawn_engine_logged(
        &mut self,
        log_name: &str,
        bin: &Path,
        args: &[String],
        cwd: &Path,
    ) -> anyhow::Result<()> {
        // Integration engines are test processes. Their inherited environment
        // is intentionally cleared below, so disable product telemetry
        // explicitly instead of relying on CI detection in the child.
        let extra_env = [(
            INTEGRATION_TELEMETRY_ENV.0.to_string(),
            INTEGRATION_TELEMETRY_ENV.1.to_string(),
        )];
        self.spawn_child_logged_with_env("engine", log_name, bin, args, cwd, &extra_env)
    }

    #[doc(hidden)]
    pub fn for_tests(paths: RunLayout) -> Stack {
        Stack {
            ws_url: "ws://127.0.0.1:0".to_string(),
            paths,
            processes: ProcessSupervisor::new(DEFAULT_TEARDOWN_BUDGET),
            engine_recipe: None,
            engine_restarts: 0,
        }
    }

    #[doc(hidden)]
    pub fn for_tests_with_teardown_budget(paths: RunLayout, teardown_budget: Duration) -> Stack {
        let mut stack = Self::for_tests(paths);
        stack.set_teardown_budget(teardown_budget);
        stack
    }

    pub fn set_teardown_budget(&mut self, teardown_budget: Duration) {
        self.processes.set_teardown_budget(teardown_budget);
    }

    #[doc(hidden)]
    pub fn spawn_child(
        &mut self,
        name: &str,
        bin: &Path,
        args: &[String],
        cwd: &Path,
    ) -> anyhow::Result<()> {
        self.spawn_child_with_env(name, bin, args, cwd, &[])
    }

    fn spawn_child_with_env(
        &mut self,
        name: &str,
        bin: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
    ) -> anyhow::Result<()> {
        self.spawn_child_logged_with_env(name, name, bin, args, cwd, extra_env)
    }

    fn spawn_child_logged_with_env(
        &mut self,
        name: &str,
        log_name: &str,
        bin: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
    ) -> anyhow::Result<()> {
        let stdout_log = self.paths.log_path(log_name, "out")?;
        let stderr_log = self.paths.log_path(log_name, "err")?;
        let mut spec =
            ProcessSpec::new(name, bin, cwd, stdout_log, stderr_log).args(args.iter().cloned());
        for key in ENV_ALLOWLIST {
            if let Ok(value) = std::env::var(key) {
                spec = spec.env(key, value);
            }
        }
        for (key, value) in extra_env {
            spec = spec.env(key, value);
        }
        self.processes.spawn(spec).map(|_| ())
    }

    pub fn early_exit(&mut self) -> Option<EarlyExit> {
        self.processes.early_exit()
    }

    pub async fn wait_for_early_exit(&mut self) -> std::io::Result<EarlyExit> {
        self.processes.wait_for_exit().await
    }

    pub async fn teardown(&mut self) -> TeardownReport {
        self.processes.teardown().await
    }
}

/// A free loopback port, found by bind-and-release. The boot path retries
/// once if another process takes it before the engine binds.
pub fn free_loopback_port() -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

enum BootError {
    BindRace(TeardownReport),
    Other {
        error: anyhow::Error,
        teardown: TeardownReport,
    },
}

impl BootError {
    fn without_processes(error: anyhow::Error) -> Self {
        Self::Other {
            error,
            teardown: TeardownReport::default(),
        }
    }

    fn into_failure(self) -> StackBootFailure {
        match self {
            BootError::BindRace(teardown) => StackBootFailure {
                error: anyhow::anyhow!("engine failed to bind twice in a row"),
                teardown,
            },
            BootError::Other { error, teardown } => StackBootFailure { error, teardown },
        }
    }
}

fn stderr_indicates_bind_race(path: &Path) -> bool {
    let Ok(stderr) = std::fs::read_to_string(path) else {
        return false;
    };
    let stderr = stderr.to_ascii_lowercase();
    [
        "address already in use",
        "addrinuse",
        "os error 48",
        "os error 98",
        "failed to bind",
    ]
    .iter()
    .any(|needle| stderr.contains(needle))
}
