//! E6: what the control plane costs, measured as ARCHITECTURE §9.3 says, on a
//! real engine with a `FakeProvider` process of 100 and of 1,000 activities.
//!
//! | target | measure |
//! | --- | --- |
//! | idle CPU < 1 % of a core | `utime + stime` of `/proc/<pid>/stat` over 60 s, nobody observing |
//! | RSS < 100 MB with 100 activities | `VmRSS` after the ingest and 1,000 queries |
//! | list p95 < 100 ms | 1,000 sequential `activities::list {state: active}` at the client |
//! | update p95 < 500 ms | 1,000 state changes: the provider's `emitted_at_ms` to the end of `activities::get`, after the event (`on-activity-finished`, see the note in the test) |
//! | recovery < 5 s with 1,000 | SIGKILL, spawn, until `status = ready` |
//!
//! The numbers go to `overhead.json` (`E2E_OVERHEAD_JSON`, else
//! `$E2E_WORK_DIR/overhead.json`). `E2E_OVERHEAD_SOFT=1` records a missed
//! target without failing the test (a noisy runner is then investigated from
//! the artifact, ARCHITECTURE §11).

use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::{Capture, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::support::fake::FakeProcess;
use crate::support::stack::{clk_tck, cpu_ticks, rss_bytes};
use crate::support::*;

const IDLE_SECONDS: u64 = 60;
const QUERIES: usize = 1_000;
const UPDATES: usize = 1_000;

struct Measured {
    activities: usize,
    idle_cpu_percent: f64,
    rss_mb: f64,
    list_p50_ms: f64,
    list_p95_ms: f64,
    list_500_p95_ms: f64,
    update_p50_ms: f64,
    update_p95_ms: f64,
    update_max_ms: f64,
    recovery_s: f64,
    reconcile_ms: u64,
}

fn percentile(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = ((samples.len() as f64) * p).ceil() as usize;
    samples[rank.saturating_sub(1).min(samples.len() - 1)]
}

async fn measure(activities: usize) -> Option<Measured> {
    let bins = stack::bin_dir()?;
    let mut stack = Stack::start(&format!("e6-{activities}"), Parts::default()).await?;
    let mut fake = FakeProcess::start(&bins, &stack.url, "fake", activities).await;

    let plane = stack.spawn_control_plane();
    let caller = connect(&stack.url, "e2e-caller").await;
    wait_ready(&caller, 60).await;
    let holds_all = until(60, || async {
        let status = call(&caller, "control-plane::status", json!({}))
            .await
            .ok()?;
        let active = list_all(&caller, json!({ "provider": "fake", "state": "active" })).await;
        (active.len() == activities).then_some(status)
    })
    .await;
    assert!(
        holds_all.is_some(),
        "the control plane never showed {activities} activities"
    );

    // Idle: nobody observes, nothing has a process, nothing changes.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let ticks_before = cpu_ticks(plane).expect("control-plane stat");
    let began = Instant::now();
    tokio::time::sleep(Duration::from_secs(IDLE_SECONDS)).await;
    let ticks_after = cpu_ticks(plane).expect("control-plane stat");
    let idle_cpu_percent =
        (ticks_after - ticks_before) as f64 / (began.elapsed().as_secs_f64() * clk_tck()) * 100.0;

    // list p95: the page a screen asks for, then the largest page.
    let mut list_ms = Vec::with_capacity(QUERIES);
    for _ in 0..QUERIES {
        let began = Instant::now();
        ok(
            &caller,
            "control-plane::activities::list",
            json!({ "filter": { "state": "active" } }),
        )
        .await;
        list_ms.push(began.elapsed().as_secs_f64() * 1000.0);
    }
    let mut list_500_ms = Vec::with_capacity(200);
    for _ in 0..200 {
        let began = Instant::now();
        ok(
            &caller,
            "control-plane::activities::list",
            json!({ "filter": { "state": "active" }, "limit": 500 }),
        )
        .await;
        list_500_ms.push(began.elapsed().as_secs_f64() * 1000.0);
    }
    let rss_mb = rss_bytes(plane).expect("control-plane status") as f64 / 1_048_576.0;

    // Updates: observe the event, then read the activity.
    let observer_client = connect(&stack.url, "e2e-observer").await;
    let (events_tx, mut events) = mpsc::unbounded_channel::<(String, i64)>();
    let events_tx = Arc::new(events_tx);
    observer_client.register_function(
        "e2e::on-changed",
        RegisterFunction::new_async(move |payload: Value| {
            let events_tx = events_tx.clone();
            async move {
                let input = if payload["input"].is_object() {
                    &payload["input"]
                } else {
                    &payload
                };
                if std::env::var("E2E_DEBUG_EVENTS").is_ok() {
                    eprintln!("event payload: {payload}");
                }
                if let (Some(id), Some(rev)) =
                    (input["activity_id"].as_str(), input["cp_rev"].as_i64())
                {
                    let _ = events_tx.send((id.to_owned(), rev));
                }
                Ok::<Value, iii_sdk::Error>(Value::Null)
            }
        }),
    );
    let observer = observer_client.observe(
        Source::function("control-plane::on-activity-finished").capture([Capture::Input]),
        "e2e::on-changed",
    );
    observer.ready().await.expect("the event can be observed");

    // `FakeProvider::update` only touches an attribute and the time seen, which
    // is not something a person sees, so it makes no `on-activity-changed`.
    // What a person sees and the provider can repeat 1,000 times is a state
    // change: an activity is added (not measured) and then finished, stamped
    // with `emitted_at_ms`; the control plane says `on-activity-finished`.
    // The control plane learns that its event is observed a moment after the
    // observer is ready: change until an event comes (not measured).
    let mut warm = false;
    for _ in 0..40 {
        let id = fake.add(1).await.remove(0);
        fake.finish(&id).await;
        if tokio::time::timeout(Duration::from_millis(500), events.recv())
            .await
            .is_ok()
        {
            warm = true;
            break;
        }
    }
    assert!(warm, "no on-activity-finished ever reached the observer");
    let mut update_ms = Vec::with_capacity(UPDATES);
    for k in 0..UPDATES {
        let external_id = fake.add(1).await.remove(0);
        let id = activity_id("fake", "fake.item", &external_id);
        wait_activity(&caller, &id, 10).await;
        while events.try_recv().is_ok() {}
        let reply = fake.command(&format!("finish {external_id}")).await;
        let emitted_at: i64 = reply[2].parse().unwrap();
        let event_rev = loop {
            let (event_id, rev) = tokio::time::timeout(Duration::from_secs(10), events.recv())
                .await
                .unwrap_or_else(|_| panic!("no on-activity-finished for {id} (change {k})"))
                .expect("the observer is alive");
            if event_id == id {
                break rev;
            }
        };
        let got = ok(
            &caller,
            "control-plane::activities::get",
            json!({ "activity_id": id }),
        )
        .await;
        let done = now_ms();
        assert!(
            got["activity"]["cp_rev"].as_i64().unwrap_or(0) >= event_rev
                && got["activity"]["observed_state"] == "completed",
            "get is older than the event for {id}: {got}"
        );
        update_ms.push((done - emitted_at) as f64);
    }
    let _ = observer.dispose().await;

    // Recovery: kill without warning, start again, wait for `ready`.
    stack.kill("control-plane");
    let began = Instant::now();
    stack.spawn_control_plane();
    let status = loop {
        if let Ok(status) = call(&caller, "control-plane::status", json!({})).await
            && status["state"] == "ready"
        {
            break status;
        }
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "no ready after recovery"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let recovery_s = began.elapsed().as_secs_f64();
    let after = list_all(&caller, json!({ "provider": "fake", "state": "active" })).await;
    assert_eq!(after.len(), activities, "the inventory after recovery");

    fake.stop().await;
    Some(Measured {
        activities,
        idle_cpu_percent,
        rss_mb,
        list_p50_ms: percentile(&mut list_ms.clone(), 0.5),
        list_p95_ms: percentile(&mut list_ms, 0.95),
        list_500_p95_ms: percentile(&mut list_500_ms, 0.95),
        update_p50_ms: percentile(&mut update_ms.clone(), 0.5),
        update_p95_ms: percentile(&mut update_ms.clone(), 0.95),
        update_max_ms: update_ms.iter().cloned().fold(0.0, f64::max),
        recovery_s,
        reconcile_ms: status["last_reconcile_ms"].as_u64().unwrap_or(0),
    })
}

fn machine() -> Value {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let cpu = read("/proc/cpuinfo");
    let model = cpu
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_owned())
        .unwrap_or_default();
    let mem_kb = read("/proc/meminfo")
        .lines()
        .find(|l| l.starts_with("MemTotal"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0);
    let uname = std::process::Command::new("uname")
        .arg("-sr")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let load = read("/proc/loadavg");
    json!({
        "cpu_model": model,
        "logical_cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "memory_total_mb": mem_kb / 1024,
        "kernel": uname,
        "load_at_end": load.split_whitespace().take(3).collect::<Vec<_>>(),
        "ci": std::env::var("GITHUB_ACTIONS").is_ok(),
        "iii": std::process::Command::new(std::env::var("III_BIN").unwrap_or_else(|_| "iii".into()))
            .arg("--version").output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default(),
    })
}

fn target(name: &str, unit: &str, limit: f64, measured: f64, at: usize) -> Value {
    json!({ "name": name, "unit": unit, "limit": limit, "measured": measured,
            "activities": at, "pass": measured < limit })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_control_plane_stays_inside_its_overhead_targets() {
    let Some(small) = measure(100).await else {
        return;
    };
    let large = measure(1_000).await.expect("the stack is available");

    let targets = vec![
        target(
            "idle_cpu",
            "percent of a core",
            1.0,
            small.idle_cpu_percent,
            100,
        ),
        target(
            "idle_cpu",
            "percent of a core",
            1.0,
            large.idle_cpu_percent,
            1_000,
        ),
        target("rss", "MB", 100.0, small.rss_mb, 100),
        target("list_p95", "ms", 100.0, small.list_p95_ms, 100),
        target("list_p95", "ms", 100.0, large.list_p95_ms, 1_000),
        target("update_p95", "ms", 500.0, small.update_p95_ms, 100),
        target("update_p95", "ms", 500.0, large.update_p95_ms, 1_000),
        target("recovery", "s", 5.0, large.recovery_s, 1_000),
    ];
    let runs: Vec<Value> = [&small, &large]
        .iter()
        .map(|m| {
            json!({
                "activities": m.activities,
                "idle_cpu_percent": m.idle_cpu_percent,
                "idle_window_s": IDLE_SECONDS,
                "rss_mb": m.rss_mb,
                "list_p50_ms": m.list_p50_ms,
                "list_p95_ms": m.list_p95_ms,
                "list_limit_500_p95_ms": m.list_500_p95_ms,
                "update_p50_ms": m.update_p50_ms,
                "update_p95_ms": m.update_p95_ms,
                "update_max_ms": m.update_max_ms,
                "recovery_s": m.recovery_s,
                "recovery_reconcile_ms": m.reconcile_ms,
            })
        })
        .collect();
    let all_pass = targets.iter().all(|t| t["pass"] == true);
    let report = json!({
        "version": 1,
        "samples": { "queries": QUERIES, "updates": UPDATES, "idle_window_s": IDLE_SECONDS },
        "machine": machine(),
        "runs": runs,
        "targets": targets,
        "pass": all_pass,
    });
    let path = std::env::var("E2E_OVERHEAD_JSON")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::env::var("E2E_WORK_DIR")
                .map(|d| std::path::PathBuf::from(d).join("overhead.json"))
                .unwrap_or_else(|_| std::env::temp_dir().join("overhead.json"))
        });
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    println!(
        "overhead.json: {}\n{}",
        path.display(),
        serde_json::to_string_pretty(&report).unwrap()
    );

    if std::env::var("E2E_OVERHEAD_SOFT").is_err() {
        assert!(
            all_pass,
            "a target is missed: {}",
            serde_json::to_string_pretty(&report["targets"]).unwrap()
        );
    }
}
