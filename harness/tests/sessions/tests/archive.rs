//! `session::archive` and `session::unarchive` against a real engine
//! (`III_ENGINE_BIN`, or `iii` on PATH; skipped without one, except in CI)
//! and the real session-manager: what a conversation's observers bring while
//! it is archived, and after. The state worker and the turn queue are stood
//! in for, and no model runs: a turn that starts is a new `turn_id`.
//!
//! No test waits for the 60 seconds in which an archive can be undone:
//! `session::archive { at }` records an earlier archive.

#[path = "../../support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine, worker_options};

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use session_manager::config::WorkerConfig as SessionConfig;
use session_manager::runtime::{SessionBuildContext, build_runtime};
use tokio::sync::RwLock;

const TICK: &str = "demo::on-tick";
/// Longer than a pass that failed waits for its first retry.
const WAIT: Duration = Duration::from_secs(60);

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_millis() as i64
}

/// The state worker's functions over a map, the turn queue's, which runs
/// nothing, and the observed event.
fn register_stand_ins(iii: &IIIClient) {
    type State = Arc<Mutex<BTreeMap<(String, String), Value>>>;
    fn respond(state: &State, function: &str, data: &Value) -> Value {
        let mut state = state.lock().unwrap();
        let scope = data["scope"].as_str().unwrap_or_default().to_string();
        let at = (
            scope.clone(),
            data["key"].as_str().unwrap_or_default().to_string(),
        );
        let current = state.get(&at).cloned().unwrap_or(Value::Null);
        let mut put = |value: &Value| match value {
            Value::Null => drop(state.remove(&at)),
            value => drop(state.insert(at.clone(), value.clone())),
        };
        match function.trim_start_matches("harness::") {
            "state::get" => current,
            "state::set" => {
                put(&data["value"]);
                json!({})
            }
            "state::delete" => {
                put(&Value::Null);
                json!({})
            }
            "state::compare-and-set" => {
                let swapped = current == data["expected"];
                if swapped {
                    put(&data["value"]);
                }
                json!({ "swapped": swapped, "current": current })
            }
            "state::list" => state
                .iter()
                .filter(|((of, _), _)| *of == scope)
                .map(|(_, value)| value.clone())
                .collect(),
            "state::list_keys" => json!({ "keys": state
                .keys()
                .filter(|(of, _)| *of == scope)
                .map(|(_, key)| key)
                .collect::<Vec<_>>() }),
            "state::claim-namespace" => json!({ "claimed": true }),
            _ => json!({}),
        }
    }
    let state = State::default();
    for id in [
        "state::get",
        "state::set",
        "state::delete",
        "state::list",
        "state::list_keys",
        "state::claim-namespace",
        "harness::state::get",
        "harness::state::set",
        "harness::state::delete",
        "harness::state::list",
        "harness::state::compare-and-set",
        "queue::enqueue",
    ] {
        let state = state.clone();
        iii.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                Ok::<_, iii_sdk::Error>(respond(&state, id, &data))
            }),
        );
    }
    iii.register_function(
        TICK,
        RegisterFunction::new(|event: Value| Ok::<Value, iii_sdk::Error>(event)).private(),
    );
}

/// session-manager as its `main` wires it, over a directory of its own.
fn register_sessions(iii: &Arc<IIIClient>, url: &str, dir: &std::path::Path) {
    let config: SessionConfig = serde_json::from_value(json!({
        "adapter": { "name": "fs", "config": { "data_dir": dir } }
    }))
    .unwrap();
    session_manager::events::register_event_functions(iii);
    let context = Arc::new(SessionBuildContext {
        iii: iii.clone(),
        local_url: url.to_string(),
        config_cell: Arc::new(RwLock::new(Arc::new(config.clone()))),
    });
    let runtime = build_runtime(&config, &context).expect("session store");
    let state = session_manager::configuration::AppState::new(runtime, context);
    session_manager::functions::register_all(iii, &state);
}

struct Stack {
    deps: Arc<Deps>,
    workers: Vec<Arc<IIIClient>>,
    pass: tokio::task::JoinHandle<()>,
    _meta: harness::observers::Kept,
    _sessions: tempfile::TempDir,
    _engine: Engine,
}

impl Stack {
    /// The conversation `s1` with a finished turn, on a stack of its own.
    async fn start() -> Option<Self> {
        let engine = isolated_engine().await?;
        let dir = tempfile::tempdir().unwrap();
        let connect = |name| Arc::new(register_worker(&engine.url, worker_options(name)));
        let (stand_ins, sessions) = (connect("stand-ins"), connect("session-manager"));
        register_stand_ins(&stand_ins);
        register_sessions(&sessions, &engine.url, dir.path());
        let iii = connect("harness");
        let deps = Arc::new(Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(WorkerConfig {
                session_timeout_ms: 10_000,
                dispatch_timeout_ms: 10_000,
                ..WorkerConfig::default()
            }))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        ));
        harness::functions::register_all(&iii, &deps);
        let workers = vec![stand_ins, sessions, iii];
        for worker in &workers {
            worker
                .wait_until_registered(WAIT)
                .await
                .expect("registered");
        }
        let meta = harness::configuration::observe_session_meta(&deps.iii);
        let pass = tokio::spawn(harness::bindings::expiry::run(deps.clone()));
        let stack = Self {
            deps,
            workers,
            pass,
            _meta: meta,
            _sessions: dir,
            _engine: engine,
        };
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

    async fn call(&self, function_id: &str, payload: Value) -> Value {
        self.workers[0]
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

    /// The ticks `s1` was told of, in order: the first starts a turn and is in
    /// the transcript, those after it wait in that turn's queue.
    async fn told(&self) -> Vec<u64> {
        let page = self.transcript().await;
        let queued = harness::state::list_queued(&self.deps.iii, "s1", 10_000)
            .await
            .unwrap();
        let text = format!("{page}{}", json!(queued)).replace('\\', "");
        text.split("[notification] tick: {\"n\":")
            .skip(1)
            .map(|rest| rest.split('}').next().unwrap().parse().unwrap())
            .collect()
    }

    async fn wait_told(&self, ticks: &[u64]) {
        until("the ticks", || async {
            self.told().await.len() >= ticks.len()
        })
        .await;
        assert_eq!(self.told().await, ticks);
    }

    async fn stop(self) {
        self.pass.abort();
        for worker in &self.workers {
            worker.shutdown_async().await;
        }
    }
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
        eprintln!("skipping: iii engine is unavailable");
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
        eprintln!("skipping: iii engine is unavailable");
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

// The passes run while the sessions already say something else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quick_archives_and_unarchives_end_where_the_last_one_says() {
    let Some(stack) = Stack::start().await else {
        eprintln!("skipping: iii engine is unavailable");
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
