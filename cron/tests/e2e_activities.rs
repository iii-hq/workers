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
    assert_eq!(waiting["name"], "e2e::nightly");
    assert_eq!(waiting["attributes"]["expression"], EXPRESSION);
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
    leave([owner, client]).await;
}

/// Ends the connections of a test: the next one has a cron worker of its own.
async fn leave(clients: [Arc<iii_sdk::IIIClient>; 2]) {
    for client in clients {
        client.shutdown_async().await;
    }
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

/// D-77: the harness says whose the schedule of a chat is, a moment after the engine took its
/// observer; and the schedule is removed as the chat would remove it.
#[tokio::test]
#[serial]
async fn a_chats_schedule_says_whose_it_is_and_can_be_removed() {
    const POLL: &str = "0 */5 * * * *";
    const OTHER: &str = "0 0 7 * * *";
    let Some(owner) = engine::connect_fresh_named("cron-e2e-chat-owner").await else {
        return;
    };
    let Some(harness) = engine::connect_fresh_named("cron-e2e-chat-harness").await else {
        return;
    };
    let boot = iii_cron::boot::start(owner.clone());
    harness.register_function(
        "harness::observer::deliver",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({}))),
    );
    // Only the control plane may send a command: this connection is it too.
    harness.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({ "status": "ready" }))),
    );
    // What the harness keeps of its observers, and what it was asked to remove.
    let kept = Arc::new(Mutex::new(Vec::<Value>::new()));
    let removed = Arc::new(Mutex::new(Vec::<Value>::new()));
    let listed = kept.clone();
    harness.register_function(
        "harness::observers::list",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, iii_sdk::Error>(json!({ "observers": *listed.lock().unwrap() }))
        }),
    );
    let observe = |expression: &str| {
        harness.observe(
            Source::function("cron::on-tick").args(json!({ "expression": expression })),
            "harness::observer::deliver",
        )
    };
    let poll = Arc::new(observe(POLL));
    let other = observe(OTHER);
    for observer in [&*poll, &other] {
        let ready = tokio::time::timeout(Duration::from_secs(10), observer.ready()).await;
        ready.expect("observer settled").expect("observer accepted");
    }
    let (asked, disposed) = (removed.clone(), poll.clone());
    harness.register_function(
        "harness::observers::dispose",
        RegisterFunction::new_async(move |request: Value| {
            let (asked, disposed) = (asked.clone(), disposed.clone());
            async move {
                asked.lock().unwrap().push(request);
                disposed.dispose().await?;
                Ok::<_, iii_sdk::Error>(json!({ "removed": true }))
            }
        }),
    );
    // The schedule of an expression, once it is `accepts`.
    let until = async |expression: &str, accepts: fn(&Value) -> bool| {
        let mut last = Value::Null;
        for _ in 0..100 {
            let snapshot = call(
                &harness,
                "cron::activities::snapshot",
                json!({ "since_ms": 0 }),
            )
            .await;
            let all = snapshot["activities"].as_array().unwrap();
            if let Some(found) = all
                .iter()
                .find(|a| a["attributes"]["expression"] == expression)
            {
                if accepts(found) {
                    return found.clone();
                }
                last = found.clone();
            } else {
                last = snapshot.clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{expression} is still {last}");
    };
    let id_of = |schedule: &Value| schedule["external_id"].as_str().unwrap().to_owned();
    let known = until(POLL, |_| true).await;
    assert_eq!(
        known["capabilities"],
        json!([]),
        "whose it is not known yet"
    );
    let (poll_id, other_id) = (id_of(&known), id_of(&until(OTHER, |_| true).await));
    kept.lock().unwrap().push(json!({
        "observer_id": "obs_1", "engine_observer_id": poll_id, "session_id": "s_build",
        "title": "Build orchestrator", "label": "Backup every 5 minutes",
    }));
    let known = until(POLL, |a| a["context"]["session_id"] == "s_build").await;
    assert_eq!(known["name"], "Backup every 5 minutes", "{known}");
    assert_eq!(known["capabilities"], json!(["run", "stop"]), "{known}");
    assert_eq!(
        known["parent_id"], "default:harness:agent.session:s_build",
        "stopping its session takes it along"
    );
    // One the harness says nothing of stays as it was, and is not removed by a guess.
    let unknown = until(OTHER, |_| true).await;
    assert_eq!(unknown["capabilities"], json!([]), "{unknown}");
    assert_eq!(unknown["parent_id"], Value::Null, "{unknown}");
    let command = async |id: &str, action: &str| {
        let request = json!({
            "command_id": "c1", "activity_id": format!("default:cron:schedule:{id}"),
            "external_id": id, "kind": "schedule", "action": action,
            "authority": iii_activity::Authority::local_user(),
        });
        call(&harness, "cron::activities::command", request).await
    };
    let refused = command(&other_id, "stop").await;
    assert_eq!(refused["status"], "failed", "{refused}");
    assert_eq!(command(&poll_id, "pause").await["status"], "refused");
    assert!(removed.lock().unwrap().is_empty());

    let done = command(&poll_id, "stop").await;
    assert_eq!(done["status"], "completed", "{done}");
    {
        let removed = removed.lock().unwrap();
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert_eq!(removed[0]["session_id"], "s_build");
        assert_eq!(removed[0]["observer_id"], "obs_1");
    }
    let gone = until(POLL, |a| a["observed_state"] == "stopped").await;
    assert_eq!(
        (&gone["reason"], &gone["capabilities"]),
        (&json!("removed"), &json!([]))
    );
    assert_eq!(
        gone["context"]["session_id"], "s_build",
        "it still says whose"
    );

    other.dispose().await.unwrap();
    boot.shutdown().await;
    leave([owner, harness]).await;
}
