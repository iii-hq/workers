//! An agent's schedule against a real engine, with a stub of the cron worker:
//! the call goes from the turn's dispatch to cron with a grant and the stamp
//! that says it was checked, cron fires through `harness::schedules::fire`, and
//! the harness calls the target. The engine stamps who calls, so only cron's
//! own connection fires a grant.
//!
//! Any engine the harness runs on will do (iii 0.26 stamps the caller too): the
//! one of `III_ENGINE_BIN`, or `iii` on PATH. Skipped without one.
//! `III_TEST_ENGINE_PORT` picks its port.

#[path = "support/engine.rs"]
mod engine;

use engine::{isolated_engine, worker_options};

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness::call::ResultData;
use harness::clients::EngineClient;
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use harness::functions::observe::{CallerModel, invoke};
use harness::policy::CompiledPolicy;
use harness::types::turn::TurnRecord;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

#[derive(Default)]
struct World {
    state: BTreeMap<(String, String), Value>,
    /// cron's schedules.
    schedules: BTreeMap<String, Value>,
    /// Every call of the target, as it arrived.
    jobs: Vec<Value>,
    /// The approval gate asks about every call.
    asks: bool,
}

type Shared = Arc<Mutex<World>>;

fn state(world: &mut World, function: &str, data: &Value) -> Value {
    let text = |field: &str| data[field].as_str().unwrap_or_default().to_owned();
    let key = (text("scope"), text("key"));
    let stored = world.state.get(&key).cloned().unwrap_or(Value::Null);
    match function {
        "get" => stored,
        "list" => world
            .state
            .iter()
            .filter(|((scope, _), _)| *scope == key.0)
            .map(|(_, value)| value.clone())
            .collect(),
        "compare-and-set" if stored != data["expected"] => {
            json!({ "swapped": false, "current": stored })
        }
        _ => {
            match &data["value"] {
                Value::Null => world.state.remove(&key),
                value => world.state.insert(key, value.clone()),
            };
            json!({ "swapped": true })
        }
    }
}

/// The state worker, session-manager, the approval gate and the target.
async fn backends(url: &str, world: &Shared) -> IIIClient {
    let worker = register_worker(url, worker_options("schedules-test-backends"));
    for id in [
        "state::get",
        "state::set",
        "state::list",
        "harness::state::get",
        "harness::state::list",
        "harness::state::compare-and-set",
        "session::get",
        "approval::evaluate",
        "jobs::sync",
        "jobs::wipe",
    ] {
        let world = world.clone();
        worker.register_function(
            id,
            RegisterFunction::new(move |mut data: Value| {
                // The engine's stamp on every call.
                data.as_object_mut().unwrap().remove("_caller_worker_id");
                let mut world = world.lock().unwrap();
                Ok::<_, iii_sdk::Error>(match id {
                    "session::get" => json!({ "meta": { "session_id": data["session_id"] } }),
                    "approval::evaluate" if world.asks => {
                        json!({ "verdict": "needs_approval", "reason": "asks" })
                    }
                    "approval::evaluate" => json!({ "verdict": "allow" }),
                    "jobs::sync" | "jobs::wipe" => {
                        world.jobs.push(json!({ "function": id, "input": data }));
                        json!({ "synced": 3 })
                    }
                    _ => state(&mut world, id.rsplit("::").next().unwrap(), &data),
                })
            }),
        );
    }
    worker
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("backends registered");
    worker
}

/// What cron asks of the harness for a fire of `schedule` under `authority`.
async fn fire(cron: &IIIClient, schedule: &Value, authority: &Value) -> Result<Value, String> {
    let target = &schedule["target"];
    cron.call(CallRequest {
        function_id: "harness::schedules::fire".into(),
        payload: json!({
            "grant": authority["grant"],
            "schedule_id": schedule["id"],
            "scheduled_at": 1_800_000_000_000_i64,
            "function_id": target["function_id"],
            "namespace": target.get("namespace"),
            "input": target["input"],
            "timeout_ms": 5_000,
        }),
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .map_err(|error| error.to_string())
}

/// What cron asks of the call of one of the four: an agent's says it was
/// checked.
fn checked() -> Result<(), iii_sdk::Error> {
    let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
    let expected = json!({ "__harness_session": "s", "__harness_schedule_checked": true });
    if metadata == Some(expected) {
        return Ok(());
    }
    Err(iii_sdk::Error::Handler(format!(
        "HARNESS_OUTDATED: {metadata:?}"
    )))
}

/// A cron worker that saves schedules, and fires a `run` before it answers.
async fn cron(url: &str, world: &Shared) -> IIIClient {
    let worker = register_worker(url, worker_options("cron"));
    let saved = world.clone();
    worker.register_function(
        "cron::schedules::create",
        RegisterFunction::new(move |mut schedule: Value| {
            checked()?;
            let mut world = saved.lock().unwrap();
            let id = format!("sch_{}", world.schedules.len() + 1);
            schedule["id"] = json!(id);
            world.schedules.insert(id, schedule.clone());
            schedule["authority"] = json!({ "via": "harness" });
            Ok::<_, iii_sdk::Error>(json!({ "schedule": schedule, "durable": true }))
        }),
    );
    let saved = world.clone();
    worker.register_function(
        "cron::schedules::get",
        RegisterFunction::new(move |data: Value| {
            let mut schedule =
                saved.lock().unwrap().schedules[data["id"].as_str().unwrap()].clone();
            schedule.as_object_mut().unwrap().remove("authority");
            Ok::<_, iii_sdk::Error>(json!({ "schedule": schedule, "durable": true }))
        }),
    );
    let (saved, client) = (world.clone(), worker.clone());
    worker.register_function(
        "cron::schedules::run",
        RegisterFunction::new_async(move |data: Value| {
            let (saved, client) = (saved.clone(), client.clone());
            async move {
                checked()?;
                let schedule =
                    saved.lock().unwrap().schedules[data["id"].as_str().unwrap()].clone();
                let run = fire(&client, &schedule, &data["authority"])
                    .await
                    .unwrap_or_else(|error| json!({ "status": "failed", "error": error }));
                Ok::<_, iii_sdk::Error>(json!({ "run": run, "authority": data["authority"] }))
            }
        }),
    );
    worker
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("cron registered");
    worker
}

async fn harness(url: &str) -> Arc<Deps> {
    let iii = Arc::new(register_worker(
        url,
        worker_options("schedules-test-harness"),
    ));
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        dispatch_timeout_ms: 10_000,
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    harness::functions::register_all(&iii, &deps);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("harness registered");
    deps
}

/// Session `s`'s turn, whose agent may call `jobs::sync` and cron.
fn turn() -> Value {
    json!({
        "session_id": "s", "turn_id": "t", "status": "running",
        "step": 0, "turn_count": 1, "depth": 0,
        "options": {
            "model": "fake", "max_turns": 16,
            "functions": { "allow": ["jobs::sync", "cron::schedules::*"], "deny": [] }
        },
        "created_at": 1, "updated_at": 1
    })
}

async fn agent(deps: &Deps, function_id: &str, arguments: Value) -> ResultData {
    let record: TurnRecord = serde_json::from_value(turn()).unwrap();
    // A step holds its session's lock through the calls it makes.
    let _step = deps.locks.guard("s").await;
    invoke(
        deps,
        &EngineClient::new(deps.iii.clone(), 10_000),
        &CompiledPolicy::from(record.options.functions.as_ref()),
        function_id,
        None,
        &arguments,
        "s",
        true,
        Some(CallerModel::from_options(&record.options)),
    )
    .await
}

fn create(function_id: &str) -> Value {
    json!({
        "name": "Nightly", "expression": "0 0 3 * * *",
        "target": { "function_id": function_id, "input": { "path": "/demo", "rate": 0.1 } },
        "authority": { "via": "harness", "grant": "grt_forged" }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agents_schedule_fires_through_the_harness_and_nobody_else_fires_it() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipped: no iii engine binary");
        return;
    };
    let world = Shared::default();
    world
        .lock()
        .unwrap()
        .state
        .insert(("harness_turn".into(), "s".into()), turn());
    let _backends = backends(&engine.url, &world).await;
    let cron = cron(&engine.url, &world).await;
    let deps = harness(&engine.url).await;

    // What its policy refuses never reaches cron.
    let refused = agent(&deps, "cron::schedules::create", create("jobs::wipe")).await;
    assert!(refused.is_error, "{:?}", refused.details);
    assert!(world.lock().unwrap().schedules.is_empty());

    let made = agent(&deps, "cron::schedules::create", create("jobs::sync")).await;
    assert!(!made.is_error, "{:?}", made.details);
    let schedule = world.lock().unwrap().schedules["sch_1"].clone();
    let authority = schedule["authority"].clone();
    assert_ne!(authority["grant"], "grt_forged");

    let run = fire(&cron, &schedule, &authority).await.unwrap();
    assert_eq!(run, json!({ "status": "ok", "result": { "synced": 3 } }));
    assert_eq!(
        world.lock().unwrap().jobs,
        [json!({ "function": "jobs::sync", "input": { "path": "/demo", "rate": 0.1 } })]
    );

    // Nobody but cron's own connection: neither a worker that takes its name
    // in another namespace, nor another one, the target's included.
    let namesake = register_worker(
        &engine.url,
        InitOptions {
            namespace: Some("elsewhere".into()),
            ..worker_options("cron")
        },
    );
    let stranger = register_worker(&engine.url, worker_options("stranger"));
    for (who, worker, namespace) in [
        ("namesake", &namesake, "default"),
        ("stranger", &stranger, "default"),
    ] {
        worker
            .wait_until_registered(Duration::from_secs(5))
            .await
            .expect("connected");
        for (function_id, payload) in [
            (
                "harness::schedules::fire",
                json!({
                    "grant": authority["grant"], "schedule_id": "sch_1", "scheduled_at": 1,
                    "function_id": "jobs::sync", "input": schedule["target"]["input"],
                    "timeout_ms": 5_000
                }),
            ),
            (
                "harness::schedules::release",
                json!({ "grant": authority["grant"] }),
            ),
        ] {
            let request = CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(10_000),
            };
            let error = worker.call(request.namespace(namespace)).await.unwrap_err();
            assert!(
                error.to_string().contains("only the worker that serves"),
                "{who}: {error}"
            );
        }
    }

    // The schedule changed under its grant; then the gate asks.
    let mut swapped = schedule.clone();
    swapped["target"]["function_id"] = json!("jobs::wipe");
    let run = fire(&cron, &swapped, &authority).await.unwrap();
    assert_eq!(run["status"], "blocked", "{run}");
    world.lock().unwrap().asks = true;
    let run = fire(&cron, &schedule, &authority).await.unwrap();
    assert_eq!(run["status"], "blocked", "{run}");
    world.lock().unwrap().asks = false;
    assert_eq!(world.lock().unwrap().jobs.len(), 1);

    // A run fires inside the agent's own call, once.
    let ran = agent(&deps, "cron::schedules::run", json!({ "id": "sch_1" })).await;
    assert_eq!(ran.details["run"]["status"], "ok", "{:?}", ran.details);
    assert_eq!(world.lock().unwrap().jobs.len(), 2);
    let again = fire(&cron, &schedule, &ran.details["authority"])
        .await
        .unwrap();
    assert_eq!(again["status"], "blocked", "{again}");

    // Deleted: cron drops the grant.
    for released in [true, false] {
        let answer = cron
            .call(CallRequest {
                function_id: "harness::schedules::release".into(),
                payload: json!({ "grant": authority["grant"] }),
                action: None,
                timeout_ms: Some(10_000),
            })
            .await
            .unwrap();
        assert_eq!(answer, json!({ "released": released }));
    }
    let run = fire(&cron, &schedule, &authority).await.unwrap();
    assert_eq!(run["status"], "blocked", "{run}");
    assert_eq!(world.lock().unwrap().jobs.len(), 2);

    for worker in [namesake, stranger, cron] {
        worker.shutdown_async().await;
    }
    deps.iii.shutdown_async().await;
}
