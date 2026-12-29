//! The worker against an engine and State of its own, each a process that the
//! test can stop.
//!
//! The engine is `III_ENGINE_BIN`, else an `iii` on PATH; State is
//! `III_STATE_BIN`, else this repository's own build
//! (`cargo build --manifest-path state/Cargo.toml --bin state`). Without one
//! of them the test skips; `III_E2E_REQUIRE` turns the skip into a failure.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

/// A process that ends with the test.
struct Running(Child);

impl Running {
    /// As Compose stops a worker.
    fn stop(mut self) {
        let pid = self.0.id().to_string();
        let asked = Command::new("kill").args(["-TERM", &pid]).status();
        assert!(asked.expect("run kill").success());
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.0.try_wait().expect("wait").is_none() {
            assert!(Instant::now() < deadline, "it did not stop");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct World {
    dir: PathBuf,
    port: u16,
    engine: PathBuf,
    state: PathBuf,
}

impl World {
    fn new() -> Option<Self> {
        let found = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from);
        let on_path = || {
            let ran = Command::new("iii").arg("--version").output().ok()?;
            ran.status.success().then(|| "iii".into())
        };
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../state/target/debug/state");
        let state = std::env::var_os("III_STATE_BIN").map(PathBuf::from);
        let state = state.or_else(|| built.is_file().then_some(built));
        let (Some(engine), Some(state)) = (found.or_else(on_path), state) else {
            let required = std::env::var_os("III_E2E_REQUIRE").is_some();
            assert!(!required, "needs III_ENGINE_BIN and III_STATE_BIN");
            eprintln!("[skip] no iii engine (III_ENGINE_BIN) or no state worker (III_STATE_BIN)");
            return None;
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = listener.local_addr().expect("its address").port();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let dir = dir.join(format!("usage-e2e-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("home")).expect("create the test's directory");
        let config = format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        );
        std::fs::write(dir.join("engine.yaml"), config).expect("write the engine's config");
        let kept = json!({ "store_method": "file_based", "file_path": dir.join("state") });
        let config = json!({ "adapter": { "name": "kv", "config": kept } });
        std::fs::write(dir.join("state.yaml"), config.to_string()).expect("write State's config");
        Some(Self {
            dir,
            port,
            engine,
            state,
        })
    }

    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    /// With none of this session's settings: it reaches no other engine.
    fn run(&self, name: &str, program: &Path, args: &[&str]) -> Running {
        let mut log = OpenOptions::new();
        let log = log.create(true).append(true);
        let log = log.open(self.dir.join(format!("{name}.log")));
        let log = log.expect("open a log");
        let child = Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.dir.join("home"))
            .env("III_TELEMETRY_ENABLED", "false")
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("share the log"))
            .stderr(log)
            .spawn();
        Running(child.unwrap_or_else(|error| panic!("start {name}: {error}")))
    }

    /// An engine with State.
    async fn engine(&self) -> [Running; 2] {
        let args = ["--config", "engine.yaml", "--no-update-check"];
        let mut engine = self.run("engine", &self.engine, &args);
        let deadline = Instant::now() + Duration::from_secs(30);
        while std::net::TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(Instant::now() < deadline, "the engine never listened");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(engine.0.try_wait().expect("wait").is_none());
        let log = std::fs::read_to_string(self.dir.join("engine.log")).expect("its log");
        assert!(!log.contains("already in use"), "somebody else's engine");
        let args = ["--config", "state.yaml", "--url", &self.url()];
        [self.run("state", &self.state, &args), engine]
    }

    fn worker(&self) -> Running {
        let program = Path::new(env!("CARGO_BIN_EXE_usage"));
        self.run("usage", program, &["--url", &self.url()])
    }

    fn client(&self) -> Arc<IIIClient> {
        Arc::new(register_worker(&self.url(), InitOptions::default()))
    }

    /// A report, once the worker and State are there.
    async fn report(&self, iii: &IIIClient) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match call(iii, "usage::report", json!({})).await {
                Ok(report) => return report,
                Err(error) if Instant::now() > deadline => {
                    let log = std::fs::read_to_string(self.dir.join("usage.log"));
                    panic!("no report: {error}\n{}", log.unwrap_or_default());
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    }
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    let request = CallRequest {
        timeout_ms: Some(5_000),
        ..CallRequest::new(function_id, payload)
    };
    iii.call(request).await
}

/// Calls of a function that only the test calls.
async fn ping(iii: &IIIClient, times: usize) {
    for _ in 0..times {
        let there = call(iii, "state::list_groups", json!({})).await;
        there.expect("State answers");
    }
}

fn pings(report: &Value) -> u64 {
    let functions = report["calls"]["functions"].as_array().unwrap();
    let ours = |row: &&Value| row["function"] == "state::list_groups";
    let row = functions.iter().find(ours);
    row.map_or(0, |row| row["calls"].as_u64().unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_are_kept_over_a_stop_of_the_worker_and_of_the_engine() {
    let Some(world) = World::new() else {
        return;
    };
    let running = world.engine().await;
    let worker = world.worker();
    let iii = world.client();
    assert_eq!(pings(&world.report(&iii).await), 0);
    ping(&iii, 3).await;
    let report = world.report(&iii).await;
    assert_eq!(pings(&report), 3);
    assert_eq!(report["models"], Value::Null);
    let missing = report["models_missing"].as_str().unwrap();
    assert!(missing.contains("isn't on this engine"), "{missing}");

    // The engine counts on while the worker is away.
    ping(&iii, 2).await;
    worker.stop();
    ping(&iii, 4).await;
    let worker = world.worker();
    assert_eq!(pings(&world.report(&iii).await), 9);

    // The engine forgets, the worker doesn't.
    worker.stop();
    iii.shutdown_async().await;
    drop(running);
    let _running = world.engine().await;
    let iii = world.client();
    let _worker = world.worker();
    world.report(&iii).await;
    ping(&iii, 5).await;
    let report = world.report(&iii).await;
    assert_eq!(pings(&report), 14);
    assert_eq!(report["calls"]["days"][0]["complete"], false);

    let refused = |answer: Result<Value, Error>| match answer {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused: {other:?}"),
    };
    // Without a harness there is nothing to hand over. The engine adds who
    // calls to what an internal function is asked, and that is no wrong field.
    for (asked, code) in [
        (json!({ "weeks": 4 }), "USAGE_UNAVAILABLE"),
        (json!({ "week": 4 }), "USAGE_BAD_REQUEST"),
    ] {
        assert_eq!(refused(call(&iii, "usage::export", asked).await), code);
    }

    // An export is an answer to whoever asked for it, not an event to follow.
    let every = json!({ "include_internal": true });
    let listed = call(&iii, "engine::functions::list", every).await.unwrap();
    let listed = listed["functions"].as_array().unwrap();
    let export = listed.iter().find(|f| f["function_id"] == "usage::export");
    assert_eq!(export.unwrap()["observable"], false);

    let all = call(&iii, "usage::forget", json!({ "all": true })).await;
    assert_eq!(all.unwrap()["days"], 1);
    assert_eq!(pings(&world.report(&iii).await), 0);
    std::fs::remove_dir_all(&world.dir).expect("remove the test's directory");
}
