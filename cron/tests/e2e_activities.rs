//! The schedules as activities against a live engine: an observer of
//! `cron::on-tick` is a `waiting` schedule in the snapshot and in the events,
//! and `stopped` once it is removed.

#[allow(dead_code)]
mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{CallRequest, Capture, RegisterFunction, Source};
use serde_json::{Value, json};
use serial_test::serial;

use common::engine;

const EXPRESSION: &str = "0 0 9 * * Mon-Fri";

#[tokio::test]
#[serial]
async fn an_observer_is_a_schedule_until_it_is_removed() {
    let Some(owner) = engine::connect_fresh_named("cron-e2e-activities-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("cron-e2e-activities-client").await else {
        return;
    };
    let boot = iii_cron::boot::start(owner.clone());

    let events = Arc::new(Mutex::new(Vec::<Value>::new()));
    {
        let events = events.clone();
        client.register_function(
            "e2e::activity-sink",
            RegisterFunction::new(move |event: Value| {
                events.lock().unwrap().push(event.clone());
                Ok::<_, iii_sdk::Error>(json!({ "ok": true }))
            }),
        );
    }
    client.register_function(
        "e2e::nightly",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({ "ok": true }))),
    );
    let changes = client.observe(
        Source::function("cron::activities::on-changed").capture([Capture::Input]),
        "e2e::activity-sink",
    );
    tokio::time::timeout(Duration::from_secs(10), changes.ready())
        .await
        .expect("the events observer settled")
        .expect("the events observer was accepted");

    let observer = client.observe(
        Source::function("cron::on-tick").args(json!({ "expression": EXPRESSION })),
        "e2e::nightly",
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("observer settled")
        .expect("observer accepted");

    let waiting = wait_for(&events, |a| a["observed_state"] == "waiting").await;
    eprintln!("schedule record = {waiting}");
    assert_eq!(waiting["kind"], "schedule");
    assert_eq!(waiting["label"], "Scheduled task");
    assert_eq!(waiting["provider"], "cron");
    assert_eq!(waiting["name"], EXPRESSION);
    assert_eq!(waiting["attributes"]["target"], "e2e::nightly");
    assert_eq!(waiting["revision"], 1);
    let external_id = waiting["external_id"].as_str().unwrap().to_string();
    assert_eq!(
        waiting["id"],
        format!("default:cron:schedule:{external_id}").as_str()
    );

    let snapshot = call(&client, "cron::activities::snapshot", json!({})).await;
    let listed = snapshot["activities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["external_id"] == external_id.as_str())
        .unwrap_or_else(|| panic!("not in the snapshot: {snapshot}"));
    assert_eq!(listed["observed_state"], "waiting");
    assert_eq!(listed["instance_id"], snapshot["instance_id"]);
    assert!(snapshot["as_of_seq"].as_u64().unwrap() >= 1);

    observer.dispose().await.unwrap();
    let stopped = wait_for(&events, |a| a["observed_state"] == "stopped").await;
    assert_eq!(stopped["external_id"], external_id.as_str());
    assert_eq!(stopped["reason"], "removed");
    assert_eq!(stopped["revision"], 2);

    // Gone from the active list; the stopped one shows for a caller that
    // asks what ended since a time.
    let active = call(&client, "cron::activities::snapshot", json!({})).await;
    assert!(active["activities"].as_array().unwrap().is_empty());
    let ended = call(
        &client,
        "cron::activities::snapshot",
        json!({ "since_ms": 0 }),
    )
    .await;
    assert_eq!(ended["activities"][0]["observed_state"], "stopped");

    changes.dispose().await.unwrap();
    boot.shutdown().await;
}

async fn call(iii: &iii_sdk::IIIClient, function_id: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
    .unwrap_or_else(|e| panic!("{function_id}: {e}"))
}

/// The activity of the first event the test accepts, waiting for it.
async fn wait_for(events: &Arc<Mutex<Vec<Value>>>, accepts: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        let found = events
            .lock()
            .unwrap()
            .iter()
            .map(|event| event["input"]["activity"].clone())
            .find(|activity| activity.is_object() && accepts(activity));
        if let Some(found) = found {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no such event in {:?}", events.lock().unwrap());
}
