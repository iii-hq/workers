//! Phase 3 against a live engine: the control plane is killed, the world
//! changes, it comes back, and the inventory is the providers' truth.

mod common;

use std::collections::BTreeSet;

use common::*;
use iii_activity::testing::FakeProvider;
use iii_activity::{AttentionRecord, AttentionSeverity, AttentionState};
use serde_json::json;

/// An agent's wait, as a terminal agent's provider raises it.
fn wait_of(activity_id: &str) -> AttentionRecord {
    AttentionRecord {
        id: format!("fake:waiting:{activity_id}"),
        activity_id: Some(activity_id.to_owned()),
        project_id: None,
        source: "fake".into(),
        kind: "action_required".into(),
        severity: AttentionSeverity::Warning,
        title: "The agent waits for you".into(),
        description: String::new(),
        subject: None,
        actions: vec![],
        state: AttentionState::Open,
        created_at: 1,
        resolved_at: None,
        resolved_by: None,
    }
}

async fn item_state(caller: &iii_sdk::IIIClient, id: &str) -> String {
    call(
        caller,
        "control-plane::attention::get",
        json!({ "item_id": id }),
    )
    .await
    .map(|item| item["state"].as_str().unwrap_or_default().to_owned())
    .unwrap_or_default()
}

fn active_ids(rows: &[serde_json::Value]) -> BTreeSet<String> {
    rows.iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_restart_after_changes_made_while_it_was_down_ends_with_the_providers_truth() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&client, "fake", 5);
    let data = tempfile::tempdir().unwrap();
    let mut plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    assert_eq!(list(&caller, "fake", "active").await.len(), 5);
    // One of them waits for the person.
    let ids = fake.external_ids();
    let waits = wait_of(&id_of("fake", &ids[1]));
    fake.ask(waits.clone()).await;
    until(10, || async {
        (item_state(&caller, &waits.id).await == "open").then_some(())
    })
    .await
    .expect("the wait is in Needs you");

    // The control plane goes down hard; the provider keeps living.
    plane.kill();
    let added = fake.add(2).await; // events nobody observes: a gap
    fake.finish(&ids[0]).await; // ended while it was down
    fake.remove(&ids[1]).await; // gone from the provider altogether
    fake.update(&ids[2]).await;

    plane.restart();
    wait_ready(&caller).await;
    let truth: BTreeSet<String> = fake
        .external_ids()
        .into_iter()
        .filter(|id| *id != ids[0])
        .map(|id| id_of("fake", &id))
        .collect();
    let active = list(&caller, "fake", "active").await;
    assert_eq!(
        active_ids(&active),
        truth,
        "the active inventory is what the provider has"
    );
    assert_eq!(
        active.len(),
        5,
        "5 - finished - removed + 2 added; no duplicates"
    );
    assert!(added.iter().all(|id| truth.contains(&id_of("fake", id))));

    let all = list(&caller, "fake", "all").await;
    let by_id = |external: &str| {
        all.iter()
            .find(|r| r["id"] == id_of("fake", external).as_str())
            .unwrap()
            .clone()
    };
    assert_eq!(by_id(&ids[0])["observed_state"], "completed");
    assert_eq!(by_id(&ids[1])["observed_state"], "stopped");
    let removed = call(
        &caller,
        "control-plane::activities::get",
        json!({ "activity_id": id_of("fake", &ids[1]) }),
    )
    .await
    .unwrap();
    assert_eq!(removed["activity"]["reason"], "removed_while_unobserved");
    // Its wait went with it: nobody can answer an agent that is gone, though
    // its provider never cleared the item.
    assert_eq!(item_state(&caller, &waits.id).await, "resolved");
    assert_eq!(all.len(), 7, "one row per activity id, none twice");

    // The status says it reconciled, and how long it took.
    let status = call(&caller, "control-plane::status", json!({}))
        .await
        .unwrap();
    assert!(status["last_reconcile_ms"].is_number());
}

/// D-59: a wait its provider raised again under another id, and one it cleared
/// while nobody listened, stayed open beside the real one.
#[tokio::test]
async fn a_restart_closes_the_items_a_provider_no_longer_lists() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&client, "fake", 3);
    let data = tempfile::tempdir().unwrap();
    let mut plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let ids = fake.external_ids();
    let wait = |external: &str, opened: i64| {
        let mut item = wait_of(&id_of("fake", external));
        item.id = format!("{}:{opened}", item.id);
        item.created_at = opened;
        item
    };
    let (first, again) = (wait(&ids[0], 1), wait(&ids[0], 9));
    let (cleared, kept) = (wait(&ids[1], 1), wait(&ids[2], 1));
    for item in [&first, &cleared, &kept] {
        fake.ask(item.clone()).await;
        until(10, || async {
            (item_state(&caller, &item.id).await == "open").then_some(())
        })
        .await
        .expect("the wait is in Needs you");
    }

    plane.kill();
    fake.withdraw(&first.id).await;
    fake.ask(again.clone()).await;
    fake.withdraw(&cleared.id).await;
    plane.restart();
    wait_ready(&caller).await;
    let states = until(10, || async {
        let mut states = Vec::new();
        for item in [&first, &again, &cleared, &kept] {
            states.push(item_state(&caller, &item.id).await);
        }
        (states[0] != "open").then_some(states)
    })
    .await
    .expect("the repeated one closes by itself");
    assert_eq!(states, ["resolved", "open", "resolved", "open"]);

    // What closed only because it was not listed is back when its provider says so.
    fake.ask(cleared.clone()).await;
    until(10, || async {
        (item_state(&caller, &cleared.id).await == "open").then_some(())
    })
    .await
    .expect("it waits again");
}

#[tokio::test]
async fn a_provider_that_comes_back_as_a_new_instance_replaces_what_it_had() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let first = connect(&engine.url, "fake-worker").await;
    let _old = FakeProvider::start(&first, "fake", 3);
    let data = tempfile::tempdir().unwrap();
    let _plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    assert_eq!(list(&caller, "fake", "active").await.len(), 3);

    // The worker dies and a new one registers the same provider with 2 items.
    first.shutdown_async().await;
    until(10, || async {
        let rows = list(&caller, "fake", "active").await;
        rows.iter()
            .all(|r| r["observed_state"] == "unknown")
            .then_some(())
    })
    .await
    .expect("while it is away they are unknown, not ended");
    let second = connect(&engine.url, "fake-worker").await;
    let reborn = FakeProvider::start(&second, "fake", 2);
    let settled = until(15, || async {
        let rows = list(&caller, "fake", "active").await;
        (rows.len() == 2 && rows.iter().all(|r| r["observed_state"] == "running")).then_some(rows)
    })
    .await;
    let rows = settled.expect("the new instance's activities are the active ones");
    // The new instance restarts its numbering, so the ids coincide with the old ones: the rows are updated, not duplicated.
    let truth: BTreeSet<String> = reborn
        .external_ids()
        .into_iter()
        .map(|id| id_of("fake", &id))
        .collect();
    assert_eq!(active_ids(&rows), truth);
    let providers = call(&caller, "control-plane::providers::list", json!({}))
        .await
        .unwrap();
    assert!(
        providers["providers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["provider"] == "fake" && p["status"] == "connected")
    );
    // The third item of the old instance was not in the new one.
    let all = list(&caller, "fake", "all").await;
    assert_eq!(all.len(), 3);
    assert_eq!(
        all.iter()
            .filter(|r| r["observed_state"] == "stopped")
            .count(),
        1
    );
}

/// D-23: a wait left open by an activity that had already ended (from before
/// an end closed what it asked) closes when the control plane comes back,
/// while a live activity's wait stays.
#[tokio::test]
async fn a_restart_closes_what_an_activity_that_already_ended_still_asks() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&client, "fake", 2);
    let data = tempfile::tempdir().unwrap();
    let mut plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;
    let ids = fake.external_ids();
    fake.finish(&ids[0]).await;
    until(10, || async {
        let all = list(&caller, "fake", "all").await;
        all.iter()
            .any(|r| {
                r["id"] == id_of("fake", &ids[0]).as_str() && r["observed_state"] == "completed"
            })
            .then_some(())
    })
    .await
    .expect("the first one ended");
    let left = wait_of(&id_of("fake", &ids[0]));
    let live = wait_of(&id_of("fake", &ids[1]));
    fake.ask(left.clone()).await;
    fake.ask(live.clone()).await;
    until(10, || async {
        (item_state(&caller, &left.id).await == "open"
            && item_state(&caller, &live.id).await == "open")
            .then_some(())
    })
    .await
    .expect("both waits are in Needs you");

    plane.kill();
    plane.restart();
    wait_ready(&caller).await;
    until(10, || async {
        (item_state(&caller, &left.id).await == "resolved").then_some(())
    })
    .await
    .expect("nobody can answer an activity that ended: its wait closed");
    assert_eq!(item_state(&caller, &live.id).await, "open");
}

/// Overhead targets (§9.3): idle CPU < 1 %, RSS < 100 MB with 100 activities,
/// list p95 < 100 ms, event to get p95 < 500 ms, recovery of 1000 < 5 s.
/// Slow to run; `cargo test --test recovery -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn overhead_targets() {
    let Some(engine) = Engine::start() else {
        return;
    };
    let client = connect(&engine.url, "fake-worker").await;
    let fake = FakeProvider::start(&client, "fake", 100);
    let data = tempfile::tempdir().unwrap();
    let mut plane = ControlPlane::start(&engine.url, data.path());
    let caller = connect(&engine.url, "test-caller").await;
    wait_ready(&caller).await;

    // Idle CPU and RSS with 100 activities.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let pid = plane.pid().unwrap();
    let ticks = |pid: u32| -> f64 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let after = stat
            .rsplit(')')
            .next()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>();
        after[11].parse::<f64>().unwrap() + after[12].parse::<f64>().unwrap()
    };
    let (before, began) = (ticks(pid), std::time::Instant::now());
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    let cpu = (ticks(pid) - before) / 100.0 / began.elapsed().as_secs_f64() * 100.0;
    let rss_kb: u64 = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap()
        .lines()
        .find(|l| l.starts_with("VmRSS"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    println!("idle cpu {cpu:.2} %, rss {} MB", rss_kb / 1024);

    // List p95.
    let mut times = Vec::new();
    for _ in 0..200 {
        let t = std::time::Instant::now();
        call(
            &caller,
            "control-plane::activities::list",
            json!({ "filter": { "provider": "fake" } }),
        )
        .await
        .unwrap();
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("list p95 {:.1} ms", times[times.len() * 95 / 100]);

    // Event to get p95.
    let ids = fake.external_ids();
    let mut lat = Vec::new();
    for id in ids.iter().take(50) {
        let t = std::time::Instant::now();
        let at = fake.update(id).await.unwrap();
        until(5, || async {
            let got = call(
                &caller,
                "control-plane::activities::get",
                json!({ "activity_id": id_of("fake", id) }),
            )
            .await
            .ok()?;
            (got["activity"]["attributes"]["emitted_at_ms"].as_i64() == Some(at)).then_some(())
        })
        .await
        .expect("seen");
        lat.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("event to get p95 {:.1} ms", lat[lat.len() * 95 / 100]);

    // Recovery of 1000 activities.
    fake.add(900).await;
    until(30, || async {
        (list(&caller, "fake", "active").await.len() == 1000).then_some(())
    })
    .await
    .expect("1000 indexed");
    plane.kill();
    let t = std::time::Instant::now();
    plane.restart();
    wait_ready(&caller).await;
    println!(
        "recovery of 1000 activities {:.2} s",
        t.elapsed().as_secs_f64()
    );
    assert_eq!(list(&caller, "fake", "active").await.len(), 1000);
}
