//! The worker starts again while somebody watches a computer. The engine tells
//! it of everybody who observes a function the moment it registers it: the
//! computers of before have to be open by then, or their viewers are refused
//! and stay on an old picture.

#![cfg(unix)]

use std::time::Duration;

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, desktop};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_watched_before_the_worker_started_again_goes_on_watching() {
    let engine = Engine::start().await;
    let (port, _) = desktop().await;
    *engine.records.lock().unwrap() = json!([{
        "session_id": "c34",
        "endpoint": format!("ws://127.0.0.1:{port}/ws"),
        "os": "linux",
        "width": 640,
        "height": 400,
        "created_ms": 1_797_900_000_000_i64,
        "name": "Packing desk",
    }]);
    let live = "computer::on-frame-event";
    let phone = engine.observed(live, json!({ "session_id": "c34" }), "phone::frame");
    let nobody = engine.observed(live, json!({ "session_id": "c35" }), "phone::frame");
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let at = |what: &str| folder.join(format!("restart-{}.{what}", std::process::id()));
    let (log, project) = (at("log"), at("project"));
    let _worker = engine.worker(&log, &project).await;

    let ack = engine.answer(&phone, live).await;
    assert!(ack["error"].is_null(), "{ack}");
    let ack = engine.answer(&nobody, live).await;
    assert_eq!(ack["error"]["code"], "UNKNOWN_SESSION", "{ack}");

    let started = engine
        .call(
            "computer::screencast::start",
            json!({ "session_id": "c34", "viewer_id": "phone", "lease_ms": 20_000 }),
        )
        .await;
    assert!(started["error"].is_null(), "{started}");
    // Somebody follows it: the worker calls the function for its first picture.
    // (The engine would hand that call back to its deliver hook.)
    let told = || {
        let wire = engine.wire.lock().unwrap();
        wire.iter()
            .filter_map(|(_, bytes)| serde_json::from_slice::<Value>(bytes).ok())
            .any(|frame| {
                frame["type"] == "invokefunction"
                    && frame["function_id"] == live
                    && frame["data"]["session_id"] == "c34"
            })
    };
    for _ in 0..200 {
        if told() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(told(), "no picture came");
    std::fs::remove_file(&log).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
}
