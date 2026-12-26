//! The control plane's resource functions against a live engine: the
//! answers a caller gets through `iii.call`, and who may signal a process.

mod common;

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use iii_activity::ProcessIdentity;
use iii_sdk::{CallRequest, Error, IIIClient, RegisterFunction};
use iii_system::boot;
use iii_system::config::Config;
use serde_json::{Value, json};
use serial_test::serial;

use common::engine;

async fn call(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function.to_string(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
}

#[tokio::test]
#[serial]
async fn usage_and_capabilities_answer_through_the_engine_and_stop_obeys_the_control_plane() {
    let Some(owner) = engine::connect_fresh_named("system-e2e-resources-owner").await else {
        return;
    };
    let Some(cp) = engine::connect_fresh_named("system-e2e-control-plane").await else {
        return;
    };
    let Some(other) = engine::connect_fresh_named("system-e2e-other").await else {
        return;
    };
    let worker = boot::start(owner.clone(), Config::default(), &engine::ws_url());
    // The stand-in control plane registers the reference function.
    cp.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "ok": true }))),
    );

    // A job that leads its own group, with two children.
    let mut child = Command::new("sh")
        .args(["-c", "sleep 60 & sleep 60 & wait"])
        .process_group(0)
        .spawn()
        .unwrap();
    let identity = ProcessIdentity::of(child.id()).unwrap();
    let target = json!({ "key": "job-1", "pid": identity.pid, "start_time": identity.start_time });

    let capabilities = call(&other, "system::capabilities", json!({}))
        .await
        .unwrap();
    eprintln!("capabilities = {capabilities}");
    assert_eq!(capabilities["cpu_hard_limit"], false);
    assert_eq!(capabilities["per_process"], true);

    let mut usage = Value::Null;
    for _ in 0..40 {
        usage = call(
            &other,
            "system::processes::usage",
            json!({ "targets": [target], "ports": true }),
        )
        .await
        .unwrap();
        if usage["samples"][0]["process_count"] == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    eprintln!("usage = {usage}");
    let sample = &usage["samples"][0];
    assert_eq!(sample["key"], "job-1");
    assert_eq!(sample["alive"], true);
    assert_eq!(sample["same_process"], true);
    assert_eq!(sample["process_count"], 3);
    assert!(sample["rss_bytes"].as_u64().unwrap() > 0);
    assert_eq!(sample["pids"][0], identity.pid);
    assert!(usage["machine"]["memory_total"].as_u64().unwrap() > 0);
    assert!(usage["machine"]["cpu_count"].as_u64().unwrap() >= 1);
    assert!(usage["sampled_at"].as_i64().unwrap() > 0);
    assert!(usage["listeners"].is_array() || !cfg!(target_os = "linux"));

    // A second call has the previous one to measure against.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let again = call(
        &other,
        "system::processes::usage",
        json!({ "targets": [target] }),
    )
    .await
    .unwrap();
    eprintln!("usage (second call) = {again}");
    assert!(again["samples"][0]["cpu_percent"].is_number());
    assert!(again["machine"]["cpu_percent"].is_number());

    let ports = call(&other, "system::ports::list", json!({}))
        .await
        .unwrap();
    assert_eq!(ports["supported"], cfg!(target_os = "linux"));

    // Not the control plane: refused before anything is checked or sent.
    let stop = json!({ "pid": identity.pid, "start_time": identity.start_time });
    let denied = call(&other, "system::processes::stop", stop.clone()).await;
    assert!(
        matches!(&denied, Err(Error::Remote { code, .. }) if code == "FORBIDDEN"),
        "{denied:?}"
    );
    assert!(child.try_wait().unwrap().is_none());

    // The control plane, with the identity of another process: refused.
    let changed = call(
        &cp,
        "system::processes::stop",
        json!({ "pid": identity.pid, "start_time": identity.start_time + 9 }),
    )
    .await
    .unwrap();
    assert_eq!(
        changed,
        json!({ "stopped": false, "reason": "identity_changed" })
    );
    assert!(child.try_wait().unwrap().is_none());

    // The control plane, with the right identity: the group goes.
    let stopped = call(&cp, "system::processes::stop", stop).await.unwrap();
    assert_eq!(stopped, json!({ "stopped": true }));
    child.wait().unwrap();
    let mut gone = Value::Null;
    for _ in 0..40 {
        gone = call(
            &other,
            "system::processes::usage",
            json!({ "targets": [target] }),
        )
        .await
        .unwrap();
        if gone["samples"][0]["alive"] == false {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(gone["samples"][0]["alive"], false);

    worker.shutdown().await;
    for iii in [owner, cp, other] {
        iii.shutdown_async().await;
    }
}
