//! Phase 1 against a live engine: a provider is found by its metadata, its
//! events are observed before the snapshot is asked, events and snapshots
//! merge, and the read functions answer from the stored inventory.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use iii_activity::testing::FakeProvider;
use iii_activity::{
    ActivityRecord, Handlers, KindManifest, ObservedState, ProviderManifest, ProviderRuntime,
    SnapshotPage,
};
use serde_json::json;

#[tokio::test]
async fn a_provider_is_found_followed_and_explained() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let provider_client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&provider_client, "fake", 3);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;

    // Found by its metadata; what existed before the control plane is there.
    assert_eq!(list(&caller, "fake", "active").await.len(), 3);
    let providers = call(&caller, "control-plane::providers::list", json!({}))
        .await
        .unwrap();
    let names: Vec<(&str, &str)> = providers["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["provider"].as_str().unwrap(),
                p["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(
        names.contains(&("fake", "connected")),
        "{names:?} {providers}"
    );
    assert!(names.contains(&("engine", "connected")), "{names:?}");

    // The engine provider lists the workers, this one included.
    let workers = list(&caller, "engine", "active").await;
    assert!(
        workers
            .iter()
            .any(|w| w["name"] == "fake-worker" && w["kind"] == "worker.instance"),
        "{workers:?}"
    );

    // An event becomes visible well under the target.
    let began = Instant::now();
    let added = fake.add(1).await;
    let id = id_of("fake", &added[0]);
    let seen = until(5, || async {
        call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": id }),
        )
        .await
        .ok()
    })
    .await
    .expect("the new activity shows up");
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "event to get took {:?}",
        began.elapsed()
    );
    assert_eq!(seen["activity"]["owner_type"], "user");
    assert_eq!(seen["activity"]["observed_state"], "running");

    // Finish: it leaves the active list, history keeps the transitions.
    fake.finish(&added[0]).await;
    let done = until(5, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": id }),
        )
        .await
        .ok()?;
        (got["activity"]["observed_state"] == "completed").then_some(got)
    })
    .await
    .expect("it completes");
    assert!(done["activity"]["finished_at"].is_number());
    assert_eq!(list(&caller, "fake", "active").await.len(), 3);
    let history = call(
        &caller,
        "control-plane::activities::history",
        json!({ "activity_id": id }),
    )
    .await
    .unwrap();
    let types: Vec<&str> = history["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        vec!["state", "created"],
        "newest first, transitions only"
    );

    // Explain and graph answer from the store.
    let explained = call(
        &caller,
        "control-plane::activities::explain",
        json!({ "activity_id": id }),
    )
    .await
    .unwrap();
    assert_eq!(explained["reason"]["code"], "started_by_user");
    let graph = call(
        &caller,
        "control-plane::activities::graph",
        json!({ "activity_id": id }),
    )
    .await
    .unwrap();
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 1);

    // A relation declared by hand shows in explain.
    let other = id_of("fake", &fake.external_ids()[0]);
    call(
        &caller,
        "control-plane::relations::add",
        json!({ "source_id": other, "target_id": seen["activity"]["id"], "relation": "uses" }),
    )
    .await
    .unwrap();
    let with_use = call(
        &caller,
        "control-plane::activities::explain",
        json!({ "activity_id": other }),
    )
    .await
    .unwrap();
    assert_eq!(with_use["depends_on"][0]["relation"], "uses");

    // A provider that appears later is found without a restart.
    let late_client = connect(&engine.url, "late-worker").await;
    let _late = FakeProvider::start(&late_client, "late", 2);
    let found = until(10, || async {
        (list(&caller, "late", "active").await.len() == 2).then_some(())
    })
    .await;
    assert!(
        found.is_some(),
        "a provider that registers later is discovered"
    );

    // A provider that goes away is `disconnected` and its activities `unknown`.
    late_client.shutdown_async().await;
    let gone = until(10, || async {
        let rows = list(&caller, "late", "active").await;
        (rows.len() == 2
            && rows.iter().all(|r| {
                r["observed_state"] == "unknown" && r["reason"] == "provider_disconnected"
            }))
        .then_some(())
    })
    .await;
    assert!(gone.is_some(), "its activities are unknown, not finished");
    let providers = call(&caller, "control-plane::providers::list", json!({}))
        .await
        .unwrap();
    assert!(
        providers["providers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["provider"] == "late" && p["status"] == "disconnected")
    );
}

/// The events of the provider are observed before the snapshot is asked: a
/// change made while the snapshot is being built is not lost, and the older
/// snapshot record does not undo it.
#[tokio::test]
async fn an_event_during_the_snapshot_wins_over_the_older_record() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "slow-worker").await;
    let manifest =
        ProviderManifest::new("slow", "1.0.0").kind(KindManifest::new("slow.job", "Slow job"));
    let record = |state: ObservedState| {
        let mut r = ActivityRecord::new("default", "slow", "slow.job", "j1", "Job");
        r.observed_state = state;
        r
    };
    let slot: Arc<std::sync::OnceLock<ProviderRuntime>> = Arc::default();
    let inner = slot.clone();
    let handlers = Handlers::new(move |_req| {
        let inner = inner.clone();
        async move {
            // The snapshot is built from the state of this moment...
            let mut old = ActivityRecord::new("default", "slow", "slow.job", "j1", "Job");
            old.observed_state = ObservedState::Running;
            old.revision = 0;
            // ...and takes a while; meanwhile the job finishes.
            tokio::time::sleep(Duration::from_millis(600)).await;
            let _ = &inner;
            Ok(SnapshotPage {
                activities: vec![old],
                attention: vec![],
                cursor: None,
            })
        }
    });
    let runtime = ProviderRuntime::register(&client, manifest, handlers);
    let _ = slot.set(runtime.clone());
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    // Wait for the control plane to observe the events, then finish the job
    // while its snapshot request is still sleeping.
    let observed = until(20, || async {
        client
            .is_observed("slow::activities::on-changed")
            .then_some(())
    })
    .await;
    assert!(observed.is_some());
    runtime.emit_upsert(record(ObservedState::Completed)).await;
    wait_ready(&caller).await;
    let id = iii_activity::activity_id("default", "slow", "slow.job", "j1");
    // The event may still be on its way, but what it says is the last word.
    let done = until(10, || async {
        let got = call(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": id }),
        )
        .await
        .ok()?;
        (got["activity"]["observed_state"] == "completed").then_some(())
    })
    .await;
    assert!(
        done.is_some(),
        "the newer event survived the older snapshot"
    );
}
