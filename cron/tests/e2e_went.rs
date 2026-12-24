//! How a run of a schedule went, against a live engine.
//!
//! Each test runs in processes of its own: a worker that an earlier test left
//! connected would take its commands (`cron::activities::*` stays served until
//! the process ends), and to close that connection ends the telemetry of the
//! whole process, which is where the answer is read. Two processes: with what
//! calls got and answered in the traces, and with none of it.

mod common;

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};

use common::engine::{self, observe};
use common::live::{Live, call};

/// Keeps what calls get and answer out of the traces of the SDK.
const NO_PAYLOADS: &str = "III_DISABLE_TRACE_PAYLOADS";
const ALONE: &str = "CRON_E2E_ALONE";

/// True in a process for `test` alone. Elsewhere it runs it in the two.
fn alone(test: &str) -> bool {
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    for payloads in [true, false] {
        let mut again = Command::new(std::env::current_exe().expect("this test"));
        again.args([test, "--exact", "--nocapture"]).env(ALONE, "1");
        match payloads {
            true => again.env_remove(NO_PAYLOADS),
            false => again.env(NO_PAYLOADS, "1"),
        };
        let ran = again.status().expect("run it again");
        assert!(ran.success(), "{test}, with payloads: {payloads}");
    }
    false
}

/// The provider takes commands from the control plane alone.
fn be_the_control_plane(iii: &IIIClient) {
    iii.register_function(
        "control-plane::status",
        RegisterFunction::new_async(|_: Value| async { Ok::<_, Error>(json!({})) }),
    );
}

/// "Run now" of the schedule `id`, for the `nth` time.
async fn run_now(iii: &IIIClient, id: &str, nth: usize) {
    let asked = json!({
        "command_id": format!("c-{id}-{nth}"),
        "activity_id": format!("default:cron:schedule:{id}"),
        "external_id": id,
        "kind": "schedule",
        "action": "run",
        "authority": iii_activity::Authority::local_user(),
    });
    let ran = call(iii, "cron::activities::command", asked).await;
    assert_eq!(ran.expect("run")["status"], "completed");
}

/// The runs of `id`, the newest first, once none waits for its answer.
async fn ended(iii: &IIIClient, id: &str) -> Vec<Value> {
    let mut seen = Vec::new();
    for _ in 0..100 {
        let listed = call(iii, "cron::runs::list", json!({ "id": id })).await;
        seen = listed.expect("runs")["runs"].as_array().unwrap().clone();
        let waits = |run: &Value| run["status"] == "sent" || run["status"] == "running";
        if !seen.is_empty() && !seen.iter().any(waits) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    seen
}

/// How a run in code went, from the engine's traces, which need an engine that
/// keeps them (`iii-observability` with the `memory` exporter); and a run asked
/// for by hand, which is made at once and for that schedule alone.
#[tokio::test]
async fn a_schedule_in_code_says_how_its_runs_went_and_runs_by_hand() {
    if !alone("a_schedule_in_code_says_how_its_runs_went_and_runs_by_hand") {
        return;
    }
    let Some(owner) = engine::connect_fresh_named("cron-e2e-went-owner").await else {
        return;
    };
    let boot = iii_cron::boot::start(owner.clone());
    let Some(acme) = engine::connect_fresh_named("acme-went-jobs").await else {
        return;
    };
    if let Err(error) = call(&acme, "engine::traces::list", json!({ "limit": 1 })).await {
        eprintln!("[skip] this engine keeps no traces: {error}");
        boot.shutdown().await;
        return;
    }
    be_the_control_plane(&acme);
    // Both on New Year's midnight: only a run by hand calls them here.
    let rare = "0 0 0 1 1 *";
    let good = observe(&acme, "e2e-went::good", rare).await;
    acme.register_function(
        "e2e-went::bad",
        RegisterFunction::new_async(|_: Value| async {
            Err::<Value, _>(Error::Handler("no such table: orders".into()))
        }),
    );
    let bad = acme.observe(
        Source::function("cron::on-tick").args(json!({ "expression": rare })),
        "e2e-went::bad",
    );
    bad.ready().await.expect("the schedule is accepted");
    for (id, status, why) in [
        (good.id(), "ok", Value::Null),
        (bad.id(), "failed", json!("no such table: orders")),
    ] {
        let before = call(&acme, "cron::runs::list", json!({ "id": id })).await;
        assert_eq!(before.expect("runs")["runs"], json!([]));
        run_now(&acme, id, 1).await;
        let seen = ended(&acme, id).await;
        assert_eq!(seen.len(), 1, "the other's run is not its own: {seen:?}");
        assert_eq!(seen[0]["status"], status, "{seen:?}");
        assert!(seen[0].get("scheduled_at").is_none() && seen[0]["took_ms"].is_u64());
        let said = seen[0]["error"].as_str().unwrap_or_default();
        assert!(said.contains(why.as_str().unwrap_or_default()), "{said}");
    }
    for handle in [good, bad] {
        handle.dispose().await.expect("dispose");
    }
    boot.shutdown().await;
}

/// A chat's schedule, and one that a person saved, that call a function of the
/// platform: the engine has a span of its own around that call, between the one
/// that made it and State's (D-185).
#[tokio::test(flavor = "multi_thread")]
async fn a_chats_schedule_and_a_persons_say_how_their_runs_went() {
    if !alone("a_chats_schedule_and_a_persons_say_how_their_runs_went") {
        return;
    }
    let Some(mut live) = Live::new() else { return };
    live.start().await;
    let harness = live.connect("harness").await;
    be_the_control_plane(&harness);
    live.until("State and the schedules are read", || async {
        let listed = call(&harness, "cron::schedules::list", json!({})).await;
        listed.is_ok_and(|listed| listed["store"] == "ready")
    })
    .await;

    // What the harness does with an event: it reads what it keeps, makes the call, and answers well
    // whatever came of it.
    let good = json!({ "scope": "app", "key": "backup", "value": 1 });
    let bad = json!({ "scope": "app" });
    let payload = Arc::new(Mutex::new(good.clone()));
    let (iii, asked) = (harness.clone(), payload.clone());
    harness.register_function(
        "harness::observer::deliver",
        RegisterFunction::new_async(move |_: Value| {
            let (iii, asked) = (iii.clone(), asked.lock().unwrap().clone());
            async move {
                let kept = json!({ "scope": "harness_turn", "key": "s_build" });
                call(&iii, "state::get", kept).await?;
                Ok::<_, Error>(match call(&iii, "state::set", asked).await {
                    Ok(_) => json!({ "delivered": true }),
                    Err(error) => json!({
                        "delivered": false, "gate": "dispatch", "note": error.to_string(),
                    }),
                })
            }
        }),
    );
    let every = |expression: &str| {
        harness.observe(
            Source::function("cron::on-tick").args(json!({ "expression": expression })),
            "harness::observer::deliver",
        )
    };
    // One on New Year's midnight, run by hand here; one that fires by itself.
    let (rare, often) = (every("0 0 0 1 1 *"), every("*/2 * * * * *"));
    for observer in [&rare, &often] {
        observer.ready().await.expect("the schedule is accepted");
    }
    let kept: Vec<Value> = [&rare, &often]
        .iter()
        .map(|observer| {
            json!({
                "observer_id": format!("obs-{}", observer.id()), "engine_observer_id": observer.id(),
                "session_id": "s_build", "label": "Backup", "target": "state::set",
            })
        })
        .collect();
    harness.register_function(
        "harness::observers::list",
        RegisterFunction::new(move |_: Value| Ok::<_, Error>(json!({ "observers": kept }))),
    );

    let own = json!({
        "name": "Backup", "expression": "0 0 0 1 1 *",
        "target": { "function_id": "state::set", "input": good.clone() },
    });
    let saved = call(&harness, "cron::schedules::create", own).await;
    let saved = saved.expect("create")["schedule"].clone();
    let saved_id = saved["id"].as_str().expect("an id");

    for id in [rare.id(), saved_id] {
        run_now(&harness, id, 1).await;
        let seen = ended(&harness, id).await;
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0]["status"], "ok", "{seen:?}");
        assert!(seen[0]["took_ms"].is_u64(), "{seen:?}");
    }
    // The ones on time say it too.
    let mut on_time = Vec::new();
    for _ in 0..100 {
        on_time = ended(&harness, often.id()).await;
        if on_time.len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(on_time.len() > 1, "{on_time:?}");
    for run in &on_time {
        assert_eq!(run["status"], "ok", "{run}");
        assert!(run["scheduled_at"].is_i64(), "{run}");
    }
    often.dispose().await.expect("dispose");

    // State refuses this one: it has no key.
    *payload.lock().unwrap() = bad.clone();
    let update = json!({
        "id": saved_id, "revision": saved["revision"],
        "target": { "function_id": "state::set", "input": bad },
    });
    let updated = call(&harness, "cron::schedules::update", update).await;
    updated.expect("update");
    for id in [rare.id(), saved_id] {
        run_now(&harness, id, 2).await;
        let mut seen = Vec::new();
        for _ in 0..100 {
            seen = ended(&harness, id).await;
            if seen.len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(seen[0]["status"], "failed", "{seen:?}");
        let why = seen[0]["error"].as_str().unwrap_or_default();
        assert!(why.contains("key"), "{seen:?}");
        assert_eq!(seen[1]["status"], "ok", "{seen:?}");
    }
}
