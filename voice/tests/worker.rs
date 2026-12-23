//! What the worker does by itself while it runs: the real `voice` binary
//! against a loopback engine.

#![cfg(unix)]

mod common;

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use common::Bus;
use serde_json::{Value, json};

/// The worker under test, which never outlives it, passed or failed.
struct Worker {
    bus: Arc<Bus>,
    process: Child,
    _models: tempfile::TempDir,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Waits for `it`, for as long as a worker may take to connect again on a busy
/// machine.
async fn soon(what: &str, it: impl Fn() -> bool) {
    for _ in 0..1_500 {
        if it() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{what} did not happen");
}

impl Worker {
    async fn start(mut settings: Value) -> Self {
        let models = tempfile::tempdir().unwrap();
        settings["models_dir"] = json!(models.path());
        let (bus, url) = Bus::start(settings).await;
        bus.answer("engine::workers::list", json!({ "workers": [] }));
        let process = Command::new(env!("CARGO_BIN_EXE_voice"))
            .env("III_URL", url)
            .env("OTEL_ENABLED", "false")
            .env("NO_PROXY", "127.0.0.1")
            .env("HOME", models.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn voice");
        let worker = Self {
            bus,
            process,
            _models: models,
        };
        worker.is_up().await;
        worker
    }

    /// The last of what it registers and observes is there.
    async fn is_up(&self) {
        soon("the worker's start", || {
            self.bus.is_registered("voice::on-config-change")
                && self.bus.observes("configuration::on-updated")
        })
        .await;
    }

    /// Turns reading off, from a connection without a name.
    async fn turn_reading_off(&self, connection: &str) -> Value {
        let caller = json!({ "worker_id": connection });
        let off = json!({ "for": "reading", "option": "off" });
        self.bus.call_as(caller, "voice::choices::set", off).await
    }
}

/// An engine keeps the settings and not their schema, and refuses every change
/// until the worker brings it again.
#[tokio::test]
async fn the_settings_can_be_saved_after_the_engine_alone_started_again() {
    let worker = Worker::start(json!({ "max_sessions": 3 })).await;
    let saved = worker.turn_reading_off("c-1").await;
    assert!(saved["error"].is_null(), "{saved}");

    // Edited while the worker was not there to hear of it.
    worker.bus.start_again();
    worker.bus.configuration.lock().unwrap()["stt"] = json!({ "backend": "off" });
    soon("the schema", || {
        worker.bus.asked("configuration::ensure").len() == 2
    })
    .await;
    worker.is_up().await;
    let mut backend = Value::Null;
    for _ in 0..100 {
        let doctor = worker.bus.call_as(Value::Null, "voice::doctor", json!({}));
        backend = doctor.await["result"]["stt"]["backend"].clone();
        if backend == "off" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(backend, "off", "the edit was not read");
    let saved = worker.turn_reading_off("c-2").await;
    assert!(saved["error"].is_null(), "{saved}");
    // Once for each return.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(worker.bus.asked("configuration::ensure").len(), 2);
}

/// A connection that called and left may have been fp, whose steps may not
/// spend or change anything here.
#[tokio::test]
async fn who_leaves_the_engine_is_told_to_the_steps() {
    let worker = Worker::start(json!({})).await;
    let change = json!({ "event": "worker_disconnected", "worker_id": "c-gone" });
    let heard = worker.bus.happened("engine::on-workers-changed", change);
    assert!(heard.await >= 1, "nobody observes who leaves");
    let gone = worker.turn_reading_off("c-gone").await;
    let says = gone["error"].to_string();
    assert!(says.contains("didn't say who calls"), "{gone}");
    let there = worker.turn_reading_off("c-there").await;
    assert!(there["error"].is_null(), "{there}");
}
