//! `session::archive` and `session::unarchive` end to end: what a
//! conversation's observers bring while it is archived, and after. The engine
//! (`III_ENGINE_BIN`, or `iii` on PATH) and the state, queue and
//! session-manager workers are the real ones, each a process of its own; the
//! workers' binaries are in `III_WORKER_BIN_DIR`. Without them the tests skip,
//! except in CI, where they fail.
//!
//! No model runs: there is no router, so a turn that starts fails. That it
//! started shows in its new `turn_id`.
//!
//! No test waits for the 60 seconds in which an archive can be undone:
//! `session::archive { at }` records an earlier archive.
//!
//! To run them, from the repository's root and with an absolute `<dir>`:
//! `.github/scripts/harness_stack_build.sh --profile ci --bin-dir <dir> state
//! queue session-manager`, then `III_WORKER_BIN_DIR=<dir> cargo test
//! --manifest-path harness/Cargo.toml --test archive_engine`.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine, worker_options};

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const TICK: &str = "demo::on-tick";
/// Longer than a pass that failed waits for its first retry.
const WAIT: Duration = Duration::from_secs(60);

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_millis() as i64
}

/// Where the workers' binaries are. `None` without them, and the test skips.
fn worker_binaries() -> Option<PathBuf> {
    let Some(dir) = std::env::var_os("III_WORKER_BIN_DIR") else {
        assert!(
            std::env::var("CI").as_deref() != Ok("true"),
            "CI=true and no III_WORKER_BIN_DIR: it names the state, queue and session-manager binaries"
        );
        return None;
    };
    // Each worker starts in a directory of its own.
    Some(std::path::absolute(dir).unwrap())
}

/// A worker's process, killed when it is dropped.
struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Worker {
    /// Start `name` in `dir`, where a worker that starts again finds what it
    /// kept, with nothing of this process's environment.
    fn start(binaries: &Path, dir: &Path, url: &str, name: &str, config: &Value) -> Self {
        let home = dir.join(name);
        std::fs::create_dir_all(&home).unwrap();
        // JSON is YAML.
        std::fs::write(home.join("config.yaml"), config.to_string()).unwrap();
        let binary = binaries.join(name);
        let child = Command::new(&binary)
            .args(["--url", url, "--config", "config.yaml"])
            .current_dir(&home)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("III_TELEMETRY_ENABLED", "false")
            .env("RUST_LOG", "warn")
            .spawn();
        Self(child.unwrap_or_else(|error| panic!("{}: {error}", binary.display())))
    }
}

struct Stack {
    deps: Arc<Deps>,
    /// Calls the workers, and hosts the observed event.
    client: Arc<IIIClient>,
    pass: tokio::task::JoinHandle<()>,
    _meta: harness::observers::Kept,
    session_manager: Option<Worker>,
    _workers: [Worker; 2],
    binaries: PathBuf,
    // Last, so the engine outlives the workers and the directory both.
    engine: Engine,
    dir: tempfile::TempDir,
}

impl Stack {
    /// The conversation `s1` with a finished turn, on a stack of its own.
    async fn start() -> Option<Self> {
        let binaries = worker_binaries()?;
        let engine = isolated_engine().await?;
        let dir = tempfile::tempdir().unwrap();
        let start =
            |name, config: Value| Worker::start(&binaries, dir.path(), &engine.url, name, &config);
        let state = start(
            "state",
            json!({ "adapter": { "name": "kv", "config": { "store_method": "in_memory" } } }),
        );
        let queue = start(
            "queue",
            json!({ "adapter": { "name": "builtin",
                "config": { "store_method": "file_based", "file_path": "jobs" } } }),
        );
        let connect = |name| Arc::new(register_worker(&engine.url, worker_options(name)));
        let client = connect("demo");
        client.register_function(
            TICK,
            RegisterFunction::new(|event: Value| Ok::<Value, iii_sdk::Error>(event)).private(),
        );
        answers(
            &client,
            "state::get",
            json!({ "scope": "demo", "key": "k" }),
        )
        .await;
        // As the harness's `main` wires it, without what no test here needs.
        let iii = connect("harness");
        let functions = harness::discovery::new_cell();
        harness::discovery::observe_function_changes(&iii, functions.clone(), 10_000);
        let deps = Arc::new(Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(WorkerConfig {
                session_timeout_ms: 10_000,
                dispatch_timeout_ms: 10_000,
                ..WorkerConfig::default()
            }))),
            functions,
            harness::skills::new_cell(),
            TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        ));
        harness::functions::register_all(&iii, &deps);
        iii.wait_until_registered(WAIT).await.expect("registered");
        client
            .wait_until_registered(WAIT)
            .await
            .expect("registered");
        until("the turn queue", || async {
            harness::queue::ensure_turn_queue(&iii, 4).await.is_ok()
        })
        .await;
        harness::state::claim_private_namespace_at_boot(&iii, 10_000).await;
        harness::engine_events::register(&deps);
        let meta = harness::configuration::observe_session_meta(&deps.iii);
        let pass = tokio::spawn(harness::bindings::expiry::run(deps.clone()));
        let mut stack = Self {
            deps,
            client,
            pass,
            _meta: meta,
            session_manager: None,
            _workers: [state, queue],
            binaries,
            engine,
            dir,
        };
        stack.start_session_manager().await;
        stack
            .call("session::ensure", json!({ "session_id": "s1" }))
            .await;
        stack
            .call(
                "state::set",
                json!({ "scope": "harness_turn", "key": "s1", "value": {
                    "session_id": "s1", "turn_id": "t_last", "status": "completed",
                    "step": 1, "turn_count": 1, "depth": 0,
                    "options": { "model": "fake", "max_turns": 16, "functions": { "allow": ["*"] } },
                    "created_at": 1, "updated_at": 1
                }}),
            )
            .await;
        until("the harness hears of meta updates", || async {
            let listed = stack.call("engine::observers::list", json!({})).await;
            listed["observers"].as_array().unwrap().iter().any(|row| {
                row["target"]["function_id"] == "harness::on-session-meta-updated"
                    && row["state"] == "active"
            })
        })
        .await;
        Some(stack)
    }

    async fn start_session_manager(&mut self) {
        self.session_manager = Some(Worker::start(
            &self.binaries,
            self.dir.path(),
            &self.engine.url,
            "session-manager",
            &json!({ "adapter": { "name": "fs", "config": { "data_dir": "sessions" } } }),
        ));
        answers(&self.client, "session::list", json!({})).await;
    }

    async fn call(&self, function_id: &str, payload: Value) -> Value {
        self.client
            .call(CallRequest::new(function_id, payload))
            .await
            .unwrap_or_else(|error| panic!("{function_id}: {error}"))
    }

    /// A standing observer of the tick, created as an agent does.
    async fn observe(&self) -> String {
        let observer = self
            .call(
                "harness::observe",
                json!({ "session_id": "s1", "function_id": TICK, "label": "tick",
                    "once": false }),
            )
            .await;
        observer["observer_id"].as_str().unwrap().to_string()
    }

    async fn tick(&self, n: u64) {
        self.call(TICK, json!({ "n": n })).await;
    }

    /// The states of the observers of the tick in the engine: none, once the
    /// observer is gone.
    async fn observed(&self) -> Vec<Value> {
        let listed = self.call("engine::observers::list", json!({})).await;
        let rows = listed["observers"].as_array().unwrap().iter();
        rows.filter(|row| row["target"]["function_id"] == "harness::observer::deliver")
            .map(|row| json!([row["id"], row["state"]]))
            .collect()
    }

    /// The conversation's observers, each with whether it is paused.
    async fn observers(&self) -> Vec<Value> {
        let listed = self
            .call("harness::observers::list", json!({ "session_id": "s1" }))
            .await;
        let rows = listed["observers"].as_array().unwrap().iter();
        rows.map(|row| json!([row["observer_id"], row["paused_at"].is_i64()]))
            .collect()
    }

    /// Paused, and nothing left in the engine.
    async fn wait_paused(&self, id: &str) {
        until("the observer is paused", || async {
            self.observers().await == [json!([id, true])] && self.observed().await.is_empty()
        })
        .await;
    }

    /// Back, once.
    async fn wait_back(&self, id: &str) {
        until("the observer is back", || async {
            self.observers().await == [json!([id, false])]
                && self.observed().await == [json!([id, "active"])]
        })
        .await;
    }

    async fn archive(&self, ago_ms: i64) {
        let request = json!({ "session_id": "s1", "at": now_ms() - ago_ms });
        self.call("session::archive", request).await;
    }

    async fn unarchive(&self) {
        self.call("session::unarchive", json!({ "session_id": "s1" }))
            .await;
    }

    async fn transcript(&self) -> String {
        self.call("session::messages", json!({ "session_id": "s1" }))
            .await
            .to_string()
    }

    async fn turn_id(&self) -> Value {
        let at = json!({ "scope": "harness_turn", "key": "s1" });
        self.call("state::get", at).await["turn_id"].clone()
    }

    /// The ticks `s1` was told of, in order: those in the transcript, then those
    /// that wait in the queue of a turn that runs. One on its way from there
    /// into the transcript is in both.
    async fn told(&self) -> Vec<u64> {
        let request = json!({ "session_id": "s1" });
        let page = self.call("session::messages", request).await;
        let queued = harness::state::list_queued(&self.deps.iii, "s1", 10_000)
            .await
            .unwrap();
        let mut told: Vec<(String, u64)> = Vec::new();
        let queued = json!(queued);
        for entry in [&page["messages"], &queued]
            .into_iter()
            .flat_map(|list| list.as_array().unwrap())
        {
            let id = entry["entry_id"].as_str().unwrap();
            let text = entry["message"]["content"][0]["text"].as_str();
            let tick = text.and_then(|text| text.strip_prefix("[notification] tick: "));
            if let Some(tick) = tick
                && told.iter().all(|(known, _)| known != id)
            {
                let event: Value = serde_json::from_str(tick).unwrap();
                told.push((id.to_string(), event["n"].as_u64().unwrap()));
            }
        }
        told.into_iter().map(|(_, n)| n).collect()
    }

    async fn wait_told(&self, ticks: &[u64]) {
        let what = format!("exactly the ticks {ticks:?} are told");
        until(&what, || async { self.told().await == ticks }).await;
    }

    async fn stop(self) {
        self.pass.abort();
        self.deps.iii.shutdown_async().await;
        self.client.shutdown_async().await;
    }
}

/// Wait until the worker that has `function_id` answers.
async fn answers(client: &IIIClient, function_id: &str, payload: Value) {
    until(function_id, || async {
        let call = CallRequest::new(function_id, payload.clone());
        client.call(call).await.is_ok()
    })
    .await;
}

async fn until<F: Future<Output = bool>>(what: &str, done: impl Fn() -> F) {
    let reached = async {
        while !done().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(WAIT, reached)
        .await
        .unwrap_or_else(|_| panic!("timed out: {what}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_archive_undone_in_time_loses_nothing() {
    let Some(stack) = Stack::start().await else {
        eprintln!("skipping: no iii engine or no worker binaries");
        return;
    };
    let id = stack.observe().await;

    stack.archive(0).await;
    for n in 1..=5 {
        stack.tick(n).await;
        // The engine stamps calls by the millisecond.
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    until("all five wait", || async {
        stack.deps.archive.waiting(&id) == 5
    })
    .await;
    assert!(stack.told().await.is_empty());
    assert_eq!(stack.turn_id().await, "t_last");

    stack.unarchive().await;
    stack.wait_told(&[1, 2, 3, 4, 5]).await;
    assert_ne!(stack.turn_id().await, "t_last");
    stack.wait_back(&id).await;
    stack.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_unarchive_brings_the_observer_back() {
    let Some(stack) = Stack::start().await else {
        eprintln!("skipping: no iii engine or no worker binaries");
        return;
    };
    let id = stack.observe().await;

    // Three seconds of the undo time are left: its end is the pass's timer.
    stack.archive(57_000).await;
    stack.tick(1).await;
    stack.wait_paused(&id).await;
    stack.tick(2).await;
    assert!(stack.told().await.is_empty());
    assert_eq!(stack.turn_id().await, "t_last", "nothing starts a turn");

    stack.unarchive().await;
    stack.wait_back(&id).await;
    until("the message", || async {
        let transcript = stack.transcript().await;
        transcript.contains("which paused its observers")
    })
    .await;
    assert_eq!(stack.turn_id().await, "t_last", "nor does the return");
    stack.tick(3).await;
    stack.wait_told(&[3]).await;
    stack.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_wait_while_session_manager_is_away() {
    let Some(mut stack) = Stack::start().await else {
        eprintln!("skipping: no iii engine or no worker binaries");
        return;
    };
    let id = stack.observe().await;

    stack.session_manager = None;
    for n in 1..=3 {
        stack.tick(n).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    until("all three wait", || async {
        stack.deps.archive.waiting(&id) == 3
    })
    .await;
    assert_eq!(stack.turn_id().await, "t_last");

    stack.start_session_manager().await;
    // It registers its functions one after another, this one later.
    answers(
        &stack.client,
        "session::messages",
        json!({ "session_id": "s1" }),
    )
    .await;
    stack.wait_told(&[1, 2, 3]).await;
    assert_ne!(stack.turn_id().await, "t_last");
    stack.stop().await;
}

// The passes run while the sessions already say something else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quick_archives_and_unarchives_end_where_the_last_one_says() {
    let Some(stack) = Stack::start().await else {
        eprintln!("skipping: no iii engine or no worker binaries");
        return;
    };
    let id = stack.observe().await;

    for _ in 0..3 {
        stack.archive(60_000).await;
        stack.unarchive().await;
        stack.archive(60_000).await;
        stack.wait_paused(&id).await;
        stack.tick(1).await;
        assert_eq!(stack.turn_id().await, "t_last");

        stack.unarchive().await;
        stack.archive(60_000).await;
        stack.unarchive().await;
        stack.wait_back(&id).await;
    }

    stack.tick(2).await;
    stack.wait_told(&[2]).await;
    stack.tick(3).await;
    stack.wait_told(&[2, 3]).await;
    stack.stop().await;
}
