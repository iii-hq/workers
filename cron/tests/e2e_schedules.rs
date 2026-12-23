//! The functions that read the schedules, against a live engine.
//!
//! Each test boots the worker in-process on its own connection, and calls it
//! from another.

mod common;

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use iii_sdk::{CallRequest, Error, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

use common::engine;

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(function_id, payload)
    })
    .await
}

/// The refusal's code, however the engine wraps it.
fn refused_with(result: Result<Value, Error>, code: &str) {
    let error = result.expect_err(code);
    assert!(error.to_string().contains(code), "{error}");
}

async fn observe(iii: &Arc<IIIClient>, target: &str, expression: &str) -> ObserverHandle {
    iii.register_function(
        target,
        RegisterFunction::new_async(|_: Value| async { Ok::<_, Error>(json!({})) }),
    );
    let handle = iii.observe(
        Source::function("cron::on-tick").args(json!({ "expression": expression })),
        target,
    );
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer neither became active nor failed within 10 s")
        .expect("the schedule is accepted");
    handle
}

#[tokio::test]
#[serial]
async fn schedules_in_code_are_listed_with_their_fires() {
    let Some(owner) = engine::connect_fresh_named("cron-e2e-read-owner").await else {
        return;
    };
    let boot = iii_cron::boot::start(owner.clone());
    let Some(acme) = engine::connect_fresh_named("acme-read-jobs").await else {
        return;
    };
    let daily = observe(&acme, "e2e-read::daily", "0 0 12 * * *").await;
    let poll = observe(&acme, "e2e-read::poll", "* * * * * *").await;

    let listed = call(
        &acme,
        "cron::schedules::list",
        json!({ "viewer_timezone": "America/Sao_Paulo" }),
    )
    .await
    .expect("list");
    // This engine has no State: what is in code does not wait for it.
    assert_eq!(listed["store"], "starting");
    assert_eq!(listed["clock"]["timezone"], "America/Sao_Paulo");
    let schedules = listed["schedules"].as_array().unwrap();
    let row = |name: &str| {
        schedules
            .iter()
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {listed}"))
            .clone()
    };
    let row_daily = row("e2e-read::daily");
    assert_eq!(row_daily["origin"], "code");
    assert_eq!(
        row_daily["owner"],
        json!({ "kind": "worker", "name": "acme-read-jobs" })
    );
    assert_eq!(
        row_daily["description"],
        json!({ "kind": "daily", "times": ["09:00"], "timezone": "America/Sao_Paulo" })
    );
    assert_eq!(row_daily["enabled"], true);
    let next = row_daily["next_at"].as_i64().unwrap();
    assert!(next > Utc::now().timestamp_millis() && next % 86_400_000 == 43_200_000);
    assert_eq!(
        row("e2e-read::poll")["description"],
        json!({ "kind": "every", "every_ms": 1000, "phase_ms": 0 })
    );

    // Ticks that ran are counted, and only those are listed behind now.
    tokio::time::sleep(Duration::from_millis(3200)).await;
    let now = Utc::now().timestamp_millis();
    let window = json!({ "from": now - 600_000, "to": now, "max_per_schedule": 100 });
    let fired = call(&acme, "cron::schedules::fires", window)
        .await
        .expect("fires");
    let id = row("e2e-read::poll")["id"].clone();
    let fires = fired["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .expect("poll")["fires"]
        .as_array()
        .unwrap()
        .len();
    assert!((3..=8).contains(&fires), "{fires} fires since it was made");
    let again = call(&acme, "cron::schedules::list", json!({}))
        .await
        .expect("list");
    let counted = again["schedules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .expect("poll")["fires"]
        .as_u64()
        .unwrap();
    assert!((3..=8).contains(&counted), "{counted} counted");

    let ahead = json!({
        "from": now, "to": now + 86_400_000, "ids": [id], "max_per_schedule": 50,
    });
    let ahead = call(&acme, "cron::schedules::fires", ahead)
        .await
        .expect("fires ahead");
    assert_eq!(ahead["schedules"].as_array().unwrap().len(), 1);
    let band = &ahead["schedules"][0]["band"];
    assert_eq!(band["every_ms"], 1000);
    assert_eq!(band["count"], 86_400);

    daily.dispose().await.expect("dispose");
    poll.dispose().await.expect("dispose");
    for _ in 0..50 {
        let listed = call(&acme, "cron::schedules::list", json!({}))
            .await
            .expect("list");
        if listed["schedules"] == json!([]) {
            boot.shutdown().await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("a disposed observer is still listed as a schedule");
}

/// How a run in code went, from the engine's traces, which need an engine that
/// keeps them (`iii-observability` with the `memory` exporter); and a run asked
/// for by hand, which is made at once and for that schedule alone.
#[tokio::test]
#[serial]
async fn a_schedule_in_code_says_how_its_runs_went_and_runs_by_hand() {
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
    // The provider takes commands from the control plane alone.
    acme.register_function(
        "control-plane::status",
        RegisterFunction::new_async(|_: Value| async { Ok::<_, Error>(json!({})) }),
    );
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
    let runs = async |id: &str| {
        let listed = call(&acme, "cron::runs::list", json!({ "id": id })).await;
        listed.expect("runs")["runs"].as_array().unwrap().clone()
    };
    for (id, status, why) in [
        (good.id(), "ok", Value::Null),
        (bad.id(), "failed", json!("no such table: orders")),
    ] {
        assert_eq!(runs(id).await, Vec::<Value>::new());
        let asked = json!({
            "command_id": format!("c-{id}"),
            "activity_id": format!("default:cron:schedule:{id}"),
            "external_id": id,
            "kind": "schedule",
            "action": "run",
            "authority": iii_activity::Authority::local_user(),
        });
        let ran = call(&acme, "cron::activities::command", asked).await;
        assert_eq!(ran.expect("run")["status"], "completed");
        let mut seen = runs(id).await;
        for _ in 0..100 {
            if seen[0]["status"] != "sent" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            seen = runs(id).await;
        }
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

#[tokio::test]
#[serial]
async fn an_expression_is_previewed_without_creating_anything() {
    let Some(owner) = engine::connect_fresh_named("cron-e2e-preview-owner").await else {
        return;
    };
    let boot = iii_cron::boot::start(owner.clone());
    let Some(acme) = engine::connect_fresh_named("acme-preview-jobs").await else {
        return;
    };
    let noon = observe(&acme, "e2e-preview::noon", "0 0 12 * * *").await;
    let previewed = call(
        &acme,
        "cron::schedules::preview",
        json!({ "expression": "0 0 9 * * *", "timezone": "America/Sao_Paulo", "count": 2 }),
    )
    .await
    .expect("preview");
    let fires = previewed["fires"].as_array().unwrap();
    assert_eq!(fires.len(), 2);
    assert_eq!(previewed["clashes"][0]["name"], "e2e-preview::noon");
    assert_eq!(previewed["clashes"][0]["at"], fires[0]);
    assert_eq!(boot.scheduler.job_count().await, 1);

    refused_with(
        call(
            &acme,
            "cron::schedules::preview",
            json!({ "expression": "0 9 * * *" }),
        )
        .await,
        "INVALID_CRON_EXPRESSION",
    );
    refused_with(
        call(
            &acme,
            "cron::schedules::preview",
            json!({ "expression": "0 0 9 * * *", "timezone": "Mars/Olympus" }),
        )
        .await,
        "INVALID_TIMEZONE",
    );
    refused_with(
        call(
            &acme,
            "cron::schedules::fires",
            json!({ "from": 10, "to": 10 }),
        )
        .await,
        "INVALID_WINDOW",
    );
    noon.dispose().await.expect("dispose");
    boot.shutdown().await;
}
