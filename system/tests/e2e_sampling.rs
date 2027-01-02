//! The sampler against a live engine: the cadence without an observer,
//! with one (the first sample at once, to that observer), and after it
//! leaves; then the functions a page calls.
//!
//! The intervals are shortened through the config (400 ms observed, 2 s
//! idle) so the test takes seconds; the loop is the one the worker runs.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, Error, IIIClient, ObserverOptions, RegisterFunction, Source};
use iii_system::boot;
use iii_system::config::Config;
use iii_system::trouble::{Figures, VolumeLeft};
use serde_json::{Value, json};
use serial_test::serial;

use common::engine;

const OBSERVED_MS: u64 = 400;
const IDLE_MS: u64 = 2_000;

fn config() -> Config {
    Config::from_yaml(&format!(
        "observed_interval_ms: {OBSERVED_MS}\nidle_interval_ms: {IDLE_MS}\n"
    ))
    .unwrap()
}

/// Every sample a target received, with when it arrived.
type Received = Arc<Mutex<Vec<(Instant, Value)>>>;

fn recorder(iii: &IIIClient, id: &str) -> Received {
    let received: Received = Arc::default();
    let sink = received.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |payload: Value| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push((Instant::now(), payload));
                Ok::<_, Error>(json!({ "ok": true }))
            }
        }),
    );
    received
}

/// The sample an observed payload carries (the call's input).
fn sample(payload: &Value) -> &Value {
    if payload.get("values").is_some() {
        payload
    } else {
        &payload["input"]
    }
}

async fn call(iii: &IIIClient, function: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        function_id: function.to_string(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
    .unwrap_or_else(|e| panic!("{function}: {e}"))
}

#[tokio::test]
#[serial]
async fn an_observer_turns_the_idle_cadence_into_the_observed_one_and_back() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-cadence-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-cadence-client").await else {
        return;
    };
    let worker = boot::start(owner.clone(), config(), &engine::ws_url());
    let sampler = worker.sampler.clone();

    // No observer: a sample every 2 s, none published.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = sampler.samples();
    tokio::time::sleep(Duration::from_millis(4 * IDLE_MS)).await;
    let idle = sampler.samples() - before;
    assert!((3..=5).contains(&idle), "{idle} samples in 8 s idle");
    assert_eq!(sampler.published(), 0);

    // One observer: the current sample at once, then every 400 ms.
    let received = recorder(&client, "system-e2e::sink");
    let handle = client.observe(Source::function("system::on-sample"), "system-e2e::sink");
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("the observer did not settle in 10 s")
        .expect("the observer was refused");
    let ready = Instant::now();
    tokio::time::sleep(Duration::from_millis(10 * OBSERVED_MS + 200)).await;
    {
        let got = received.lock().unwrap();
        assert!(!got.is_empty(), "no sample reached the observer");
        let first = got[0].0.duration_since(ready);
        assert!(
            first < Duration::from_millis(OBSERVED_MS / 2 + 150),
            "the first sample took {first:?}"
        );
        // About ten more in four seconds, each about 400 ms after the last.
        assert!(
            (9..=13).contains(&got.len()),
            "{} samples in 4.2 s",
            got.len()
        );
        for pair in got[1..].windows(2) {
            let gap = pair[1].0.duration_since(pair[0].0).as_millis() as u64;
            assert!(
                (OBSERVED_MS - 150..=OBSERVED_MS + 150).contains(&gap),
                "{gap} ms between samples"
            );
        }
        let s = sample(&got[0].1);
        assert!(s["at"].as_i64().is_some_and(|at| at > 0), "{s}");
        assert!(s["values"]["ram"].as_f64().is_some(), "{s}");
        // The samples' times are increasing and distinct.
        let ats: Vec<i64> = got
            .iter()
            .map(|(_, p)| sample(p)["at"].as_i64().unwrap())
            .collect();
        assert!(ats.windows(2).all(|w| w[1] > w[0]), "{ats:?}");
    }
    assert!(sampler.observed());

    // The observer leaves: back to the idle cadence, nothing published.
    handle.dispose().await.expect("dispose");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!sampler.observed());
    let delivered = received.lock().unwrap().len();
    let before = sampler.samples();
    tokio::time::sleep(Duration::from_millis(4 * IDLE_MS)).await;
    let idle = sampler.samples() - before;
    assert!(
        (3..=5).contains(&idle),
        "{idle} samples in 8 s after the observer left"
    );
    assert_eq!(received.lock().unwrap().len(), delivered);

    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn a_second_observer_gets_its_own_first_sample_and_the_first_no_extra() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-second-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-second-client").await else {
        return;
    };
    // A long observed interval, so a first sample stands out.
    let config =
        Config::from_yaml("observed_interval_ms: 3000\nidle_interval_ms: 10000\n").unwrap();
    let worker = boot::start(owner.clone(), config, &engine::ws_url());

    let a = recorder(&client, "system-e2e::a");
    let b = recorder(&client, "system-e2e::b");
    let first = client.observe(Source::function("system::on-sample"), "system-e2e::a");
    first.ready().await.expect("a");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let a_before = a.lock().unwrap().len();
    assert!(a_before >= 1, "a got no first sample");

    let second = client.observe(Source::function("system::on-sample"), "system-e2e::b");
    second.ready().await.expect("b");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!b.lock().unwrap().is_empty(), "b got no first sample");
    // b's first sample went to b alone (unless a regular tick fell in).
    let a_after = a.lock().unwrap().len();
    assert!(a_after - a_before <= 1, "a got {} more", a_after - a_before);

    first.dispose().await.ok();
    second.dispose().await.ok();
    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn snapshot_history_and_volumes_answer_as_the_page_reads_them() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-fns-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-fns-client").await else {
        return;
    };
    let worker = boot::start(owner.clone(), config(), &engine::ws_url());
    tokio::time::sleep(Duration::from_millis(300)).await;

    let s = call(&client, "system::snapshot", json!({})).await;
    assert!(s["at"].as_i64().is_some_and(|at| at > 0), "{s}");
    assert!(s["cpu"]["threads"].as_u64().is_some_and(|n| n > 0), "{s}");
    assert!(s["memory"]["total"].as_u64().is_some_and(|n| n > 0), "{s}");
    assert_eq!(s["volumes"][0]["mount"], "/", "{s}");
    for key in ["host", "temps", "gpus", "disks", "net", "net_virtual"] {
        assert!(!s[key].is_null(), "{key} in {s}");
    }

    let h = call(
        &client,
        "system::history",
        json!({ "series": ["cpu", "ram", "nope"], "window": "15m" }),
    )
    .await;
    assert_eq!(h["window"], "15m");
    assert_eq!(h["step_s"], 10);
    assert_eq!(h["series"]["ram"].as_array().map(Vec::len), Some(90));
    assert!(h["series"].get("nope").is_none(), "{h}");
    // The newest point holds the samples taken so far.
    assert!(h["series"]["ram"][89].as_f64().is_some(), "{h}");

    let all = call(&client, "system::history", json!({ "window": "24h" })).await;
    assert_eq!(all["step_s"], 900);
    assert!(
        all["series"]
            .as_object()
            .is_some_and(|m| m.contains_key("space"))
    );

    let bad = client
        .call(CallRequest {
            function_id: "system::history".into(),
            payload: json!({ "window": "2h" }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await;
    assert!(bad.is_err(), "a window that does not exist: {bad:?}");

    let v = call(&client, "system::volumes", json!({})).await;
    let first = &v["options"][0];
    assert_eq!(first["value"], "/");
    assert!(first["label"].as_str().is_some(), "{v}");
    assert!(
        first["detail"].as_str().is_some_and(|d| d.contains(" of ")),
        "{v}"
    );

    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}

/// The latest event a recorder holds, waiting up to `secs` for one.
async fn first_event(received: &Received, secs: u64) -> Option<Value> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        if let Some((_, payload)) = received.lock().unwrap().last() {
            return Some(sample_or_input(payload).clone());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

/// The `n`th event a recorder holds, once it is there. The deadline is only
/// for one that never comes.
async fn nth_event(received: &Received, n: usize) -> Value {
    let start = Instant::now();
    loop {
        if let Some((_, payload)) = received.lock().unwrap().get(n - 1) {
            return sample_or_input(payload).clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "no event number {n}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The event an observed payload carries (the call's input).
fn sample_or_input(payload: &Value) -> &Value {
    if payload.get("at").is_some() {
        payload
    } else {
        &payload["input"]
    }
}

#[tokio::test]
#[serial]
async fn the_observed_streams_report_processes_workers_and_containers() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-streams-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-streams-client").await else {
        return;
    };
    let worker = boot::start(owner.clone(), config(), &engine::ws_url());

    let processes = recorder(&client, "system-e2e::processes");
    let workers = recorder(&client, "system-e2e::workers");
    let containers = recorder(&client, "system-e2e::containers");
    let handles = [
        client.observe(
            Source::function("system::on-processes"),
            "system-e2e::processes",
        ),
        client.observe(
            Source::function("system::on-workers"),
            "system-e2e::workers",
        ),
        client.observe(
            Source::function("system::on-containers"),
            "system-e2e::containers",
        ),
    ];
    for handle in &handles {
        handle.ready().await.expect("observer");
    }

    // The first event as soon as a second scan measured something.
    let p = first_event(&processes, 4)
        .await
        .expect("no processes event");
    let rows = p["processes"].as_array().expect("processes");
    assert!(!rows.is_empty() && rows.len() <= 20, "{p}");
    for row in rows {
        assert!(row["pid"].as_u64().is_some(), "{row}");
        assert!(row["name"].as_str().is_some_and(|n| !n.is_empty()), "{row}");
        assert!(row["mem"].as_u64().is_some(), "{row}");
    }

    let w = first_event(&workers, 6).await.expect("no workers event");
    let rows = w["workers"].as_array().expect("workers");
    // This test's two connections are one process: one row.
    let me = std::process::id();
    let own = rows
        .iter()
        .find(|r| r["pids"][0].as_u64() == Some(u64::from(me)))
        .unwrap_or_else(|| panic!("this process in {w}"));
    let name = own["name"].as_str().unwrap();
    assert!(name.contains("system-e2e-streams-owner"), "{name}");
    assert!(name.contains("system-e2e-streams-client"), "{name}");

    let c = first_event(&containers, 4)
        .await
        .expect("no containers event");
    assert!(c["containers"].is_array(), "{c}");
    if cfg!(target_os = "macos") {
        assert_eq!(c["unsupported"], true, "{c}");
    }

    for handle in handles {
        handle.dispose().await.ok();
    }
    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn the_listers_name_gpus_interfaces_disks_and_sensors() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-lists-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-lists-client").await else {
        return;
    };
    let worker = boot::start(owner.clone(), config(), &engine::ws_url());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let snapshot = call(&client, "system::snapshot", json!({})).await;
    // The first option of three stands for them all (`""`).
    for (function, key, all) in [
        ("system::gpus", "gpus", Some("Automatic")),
        ("system::interfaces", "net", Some("All interfaces")),
        ("system::disks", "disks", Some("All disks")),
        ("system::sensors", "temps", None),
    ] {
        let list = call(&client, function, json!({})).await;
        let options = list["options"].as_array().expect("options");
        let mut ids: Vec<&str> = snapshot[key]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        if let Some(all) = all
            && !ids.is_empty()
        {
            ids.insert(0, "");
            assert_eq!(options[0]["label"], all, "{function}: {list}");
        }
        let values: Vec<&str> = options.iter().filter_map(|o| o["value"].as_str()).collect();
        assert_eq!(values, ids, "{function}: {list}");
        for option in options {
            assert!(option["label"].as_str().is_some(), "{option}");
        }
    }
    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn a_full_disk_is_told_at_once_to_a_new_observer_and_once() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-trouble-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-trouble-client").await else {
        return;
    };
    let worker = boot::start(owner.clone(), config(), &engine::ws_url());
    let full = |at: i64, available: u64| Figures {
        at,
        volumes: vec![VolumeLeft {
            mount: "/made-up".into(),
            available,
            total: 1_000_000_000_000,
        }],
        ..Figures::default()
    };
    // The sampler's own samples would end a made-up trouble: stop them.
    let watch = worker.watch.clone();
    worker.pause_sampling();
    watch.judge(&full(1_000, 2_000_000_000));

    let now = call(&client, "system::trouble", json!({})).await;
    assert_eq!(now["phase"], "ongoing");
    assert_eq!(now["troubles"][0]["phase"], "ongoing");
    assert_eq!(now["troubles"][0]["kind"], "disk", "{now}");
    assert_eq!(now["troubles"][0]["mount"], "/made-up");
    assert_eq!(now["troubles"][0]["users"], json!([]));

    let received = recorder(&client, "system-e2e::trouble");
    let handle = client.observe(
        Source::function("system::on-trouble"),
        "system-e2e::trouble",
    );
    handle.ready().await.expect("observer");
    let first = nth_event(&received, 1).await;
    assert_eq!(first["phase"], "ongoing");
    assert_eq!(first["event_id"], now["event_id"]);
    assert_eq!(first["troubles"], now["troubles"]);
    assert_eq!(first["troubles"][0]["since"], 1_000, "{first}");

    // More samples of the same trouble say nothing; its end does.
    for i in 2..20 {
        watch.judge(&full(i * 1_000, 2_000_000_000));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(received.lock().unwrap().len(), 1);
    watch.judge(&full(21_000, 500_000_000_000));
    let end = nth_event(&received, 2).await;
    assert_eq!(end["phase"], "over");
    assert_eq!(end["troubles"], json!([]));
    assert_eq!(end["over"][0]["phase"], "over");
    assert_eq!(end["over"][0]["since"], 1_000);
    assert!(end["over"][0].get("users").is_none());
    assert_ne!(end["event_id"], first["event_id"]);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(received.lock().unwrap().len(), 2, "its end is told once");

    handle.dispose().await.ok();
    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn an_overload_is_told_at_once_and_again_after_the_scan() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-overload-owner").await else {
        return;
    };
    let Some(client) = engine::connect_fresh_named("system-e2e-overload-client").await else {
        return;
    };
    let worker = boot::start(owner.clone(), config(), &engine::ws_url());
    worker.pause_sampling();
    let beginnings = recorder(&client, "system-e2e::began");
    let once = client.observe_with(
        Source::function("system::on-trouble").filters(json!({"input.phase": {"$eq": "began"}})),
        "system-e2e::began",
        ObserverOptions::default().max_fires(1),
    );
    once.ready().await.expect("one beginning");
    let received = recorder(&client, "system-e2e::overload");
    let handle = client.observe(
        Source::function("system::on-trouble"),
        "system-e2e::overload",
    );
    handle.ready().await.expect("observer");
    let calm = nth_event(&received, 1).await;
    assert_eq!(calm["phase"], "calm");
    assert!(beginnings.lock().unwrap().is_empty());
    let now = call(&client, "system::trouble", json!({})).await;
    assert_eq!(now["phase"], "calm");
    assert_eq!(now["event_id"], calm["event_id"]);
    assert_eq!(calm["troubles"], json!([]), "{calm}");

    let watch = worker.watch.clone();
    let held = watch.hold_scans().await;
    for i in 1..=12 {
        watch.judge(&Figures {
            at: i * 10_000,
            elapsed_ms: 10_000,
            cpu: Some(99.0),
            cpu_stalled: Some(90.0),
            ..Figures::default()
        });
    }
    // The verdict does not wait for the scan: it comes without users.
    let began = nth_event(&received, 2).await;
    assert_eq!(began["phase"], "began");
    assert!(began["event_id"].is_string());
    let item = &began["troubles"][0];
    assert_eq!(item["phase"], "began");
    assert_eq!(item["kind"], "cpu", "{began}");
    assert_eq!(item["users"], json!([]));

    drop(held);
    let told = nth_event(&received, 3).await;
    assert_eq!(told["phase"], "ongoing");
    assert_eq!(told["event_id"], began["event_id"]);
    assert_eq!(told["troubles"][0]["event_id"], item["event_id"]);
    assert_eq!(told["troubles"][0]["since"], 50_000, "{told}");

    let only = nth_event(&beginnings, 1).await;
    assert_eq!(only["phase"], "began");
    assert_eq!(only["event_id"], began["event_id"]);

    // Then quiet.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(received.lock().unwrap().len(), 3);
    assert_eq!(beginnings.lock().unwrap().len(), 1);

    handle.dispose().await.ok();
    worker.shutdown().await;
    client.shutdown_async().await;
    owner.shutdown_async().await;
}
