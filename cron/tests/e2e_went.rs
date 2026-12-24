//! How a run of a schedule in code went, against a live engine.
//!
//! In a file, so in a process, of its own: a worker that an earlier test left
//! connected would take its commands (`cron::activities::*` stays served until
//! the process ends), and to close that connection ends the telemetry of the
//! whole process, which is where the answer is read.
//!
//! It runs once more in a process whose traces keep nothing of what calls got
//! and answered.

mod common;

use std::process::Command;
use std::time::Duration;

use iii_sdk::{Error, RegisterFunction, Source};
use serde_json::{Value, json};

use common::engine::{self, observe};
use common::live::call;

/// Keeps what calls get and answer out of the traces of the SDK.
const NO_PAYLOADS: &str = "III_DISABLE_TRACE_PAYLOADS";

/// How a run in code went, from the engine's traces, which need an engine that
/// keeps them (`iii-observability` with the `memory` exporter); and a run asked
/// for by hand, which is made at once and for that schedule alone.
#[tokio::test]
async fn a_schedule_in_code_says_how_its_runs_went_and_runs_by_hand() {
    if std::env::var_os(NO_PAYLOADS).is_none() {
        let again = Command::new(std::env::current_exe().expect("this test"))
            .env(NO_PAYLOADS, "1")
            .arg("--nocapture")
            .status();
        assert!(again.expect("run it again").success(), "with {NO_PAYLOADS}");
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
