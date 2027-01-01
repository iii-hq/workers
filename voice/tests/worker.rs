//! What the worker does by itself while it runs: the real `voice` binary
//! against a loopback engine.

#![cfg(unix)]

mod common;

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use common::Bus;
use serde_json::{Value, json};

/// A connection has said its name.
const CAME: &str = "worker_metadata_updated";
const LEFT: &str = "worker_disconnected";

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
    async fn start(settings: Value) -> Self {
        Self::start_by(None, settings, None).await
    }

    /// `stack`: the namespace of the Compose that starts it.
    async fn start_by(stack: Option<&str>, mut settings: Value, edit: Option<Value>) -> Self {
        let models = tempfile::tempdir().unwrap();
        settings["models_dir"] = json!(models.path());
        let (bus, url) = Bus::start(settings).await;
        *bus.speech_at_activation.lock().unwrap() = edit;
        bus.answer("engine::workers::list", json!({ "workers": [] }));
        bus.answer("engine::functions::list", json!({ "functions": [] }));
        let process = Command::new(env!("CARGO_BIN_EXE_voice"))
            .env("III_URL", url)
            .env_remove("III_CONFIG_NAME")
            .env("OTEL_ENABLED", "false")
            .env("NO_PROXY", "127.0.0.1")
            .env_remove("III_COMPOSE_NAMESPACE")
            .envs(stack.map(|stack| ("III_COMPOSE_NAMESPACE", stack)))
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

    /// The engine says that `connection` came or left.
    async fn hears(&self, event: &str, connection: &str) {
        let change = json!({ "event": event, "worker_id": connection });
        let heard = self.bus.happened("engine::on-workers-changed", change);
        assert_eq!(heard.await, 1, "who comes and leaves is heard once");
    }

    /// How often whoever draws the choices was told to read them again.
    fn told_of_options(&self) -> usize {
        let told = self.bus.asked("voice::on-choice");
        told.iter()
            .filter(|event| event["state"] == "options")
            .count()
    }

    /// Turns reading off, from a connection that has said its name since, as a
    /// page does.
    async fn turn_reading_off(&self, connection: &str) -> Value {
        let caller = json!({ "worker_id": connection });
        let off = json!({ "for": "reading", "option": "off" });
        self.bus.call_as(caller, "voice::choices::set", off).await
    }
}

#[tokio::test]
async fn a_speech_edit_before_observer_activation_is_read_without_an_event() {
    let edit = json!({"version": 2, "speed": 1.5});
    let worker = Worker::start_by(None, json!({}), Some(edit)).await;
    for _ in 0..50 {
        let reply = worker
            .bus
            .call_as(Value::Null, "voice::settings::get", json!({}))
            .await;
        assert!(reply["error"].is_null(), "{reply}");
        if reply["result"]["version"] == 2 {
            assert_eq!(reply["result"]["speed"], 1.5);
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the edit made before observation never reached Voice");
}

/// An engine keeps the settings and not their schema, and refuses every change
/// until the worker brings it again.
#[tokio::test]
async fn the_settings_can_be_saved_after_the_engine_alone_started_again() {
    let worker = Worker::start(json!({ "max_sessions": 3 })).await;
    worker.hears(CAME, "c-1").await;
    let saved = worker.turn_reading_off("c-1").await;
    assert!(saved["error"].is_null(), "{saved}");

    // Edited while the worker was not there to hear of it.
    worker.bus.draws("voice::on-choice");
    worker.bus.start_again();
    worker.bus.configuration.lock().unwrap()["stt"] = json!({ "backend": "off" });
    soon("both schemas", || {
        worker.bus.asked("configuration::ensure").len() == 4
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
    // Who draws the choices hears of it, as of an edit made in front of it.
    soon("the word of the edit", || {
        let told = worker.bus.asked("voice::on-choice");
        told.iter().any(|event| event["state"] == "options")
    })
    .await;
    worker.hears(CAME, "c-2").await;
    let saved = worker.turn_reading_off("c-2").await;
    assert!(saved["error"].is_null(), "{saved}");
    // Once for each return.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let schemas = worker.bus.asked("configuration::ensure");
    assert_eq!(schemas.len(), 4);
    assert_eq!(schemas[0]["id"], "voice");
    assert!(
        schemas[1]["id"]
            .as_str()
            .unwrap()
            .starts_with("voice-speech-")
    );
    assert_eq!(schemas[0]["id"], schemas[2]["id"]);
    assert_eq!(schemas[1]["id"], schemas[3]["id"]);
}

/// A step of fp may not spend or change anything here, and its connection may
/// come and leave around its calls. A page may have called as it opened.
#[tokio::test]
async fn who_comes_and_who_leaves_is_told_to_the_steps() {
    let worker = Worker::start(json!({})).await;
    worker.hears(CAME, "c-page").await;
    let there = worker.turn_reading_off("c-page").await;
    assert!(there["error"].is_null(), "{there}");
    worker.hears(CAME, "c-gone").await;
    worker.hears("worker_disconnected", "c-gone").await;
    let gone = worker.turn_reading_off("c-gone").await;
    let says = gone["error"].to_string();
    assert!(says.contains("didn't say who calls"), "{gone}");
    // One for who left, which the names of a crowd don't fill.
    assert_eq!(worker.bus.observers_of("engine::on-workers-changed"), 2);
}

/// Another screen turned live words off, and on again: nobody was asked there
/// for what the service charges.
#[tokio::test]
async fn the_yes_to_live_words_goes_away_when_a_form_turns_them_off() {
    let yes = "service:elevenlabs";
    let worker = Worker::start(json!({ "stt": {
        "backend": "router",
        "router": { "model": "elevenlabs::scribe_v3" },
        "live_words": true,
        "live_words_from": yes,
    } }))
    .await;
    let form = async |live_words: bool, sessions: u32| {
        {
            let mut settings = worker.bus.configuration.lock().unwrap();
            settings["stt"]["live_words"] = json!(live_words);
            settings["max_sessions"] = json!(sessions);
        }
        let event = json!({ "id": "voice", "event_type": "configuration:updated" });
        let heard = worker.bus.happened("configuration::on-updated", event);
        assert_eq!(heard.await, 1);
    };
    let kept = || worker.bus.configuration.lock().unwrap()["stt"]["live_words_from"].clone();

    form(true, 5).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(kept(), yes, "another setting changed");
    form(false, 5).await;
    soon("the end of the yes", || kept() != yes).await;
    form(true, 5).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_ne!(kept(), yes, "a form brought it back");
}

/// The worker of a service restarts. The router knew it before and says nothing.
#[tokio::test]
async fn who_draws_the_choices_hears_that_a_speech_worker_left_and_came_back() {
    a_speech_worker_restarts(Some("ready")).await;
}

/// Somebody adds it again, here or on another screen.
#[tokio::test]
async fn who_draws_the_choices_hears_of_a_speech_worker_that_failed_and_came_back() {
    a_speech_worker_restarts(Some("failed")).await;
}

/// Nobody can tell then whether it is to be added: the list is not read again
/// while it says so.
#[tokio::test]
async fn a_restart_passes_in_silence_without_compose() {
    a_speech_worker_restarts(None).await;
}

/// The list of one screen ends while that of another is being read: a worker
/// that comes then may be in neither.
#[tokio::test]
async fn a_worker_that_comes_while_a_list_is_read_is_told_of() {
    let worker = Worker::start(json!({})).await;
    let bus = &worker.bus;
    bus.draws("voice::on-choice");
    bus.start_again();
    soon("the end of the connections", || {
        !bus.is_registered("voice::choices::list")
    })
    .await;
    worker.is_up().await;
    let list = || bus.call_as(Value::Null, "voice::choices::list", json!({}));
    list().await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let before = worker.told_of_options();
    bus.slows("router::provider::list", Duration::from_millis(500));
    let second = async {
        tokio::time::sleep(Duration::from_millis(250)).await;
        bus.slows("router::provider::list", Duration::from_millis(2_000));
        list().await;
    };
    let comes = async {
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        worker.hears(CAME, "c-eleven").await;
    };
    tokio::join!(list(), second, comes);
    soon("the word of who came", || worker.told_of_options() > before).await;

    // Nobody reads it, and nobody is awaited.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let before = worker.told_of_options();
    worker.hears(CAME, "c-phone").await;
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    assert_eq!(worker.told_of_options(), before);
}

/// `state`: how Compose says it is when it is not there.
async fn a_speech_worker_restarts(state: Option<&str>) {
    let reads = json!({ "backend": "router", "router": { "model": "elevenlabs::eleven_v3" } });
    let stack = state.map(|_| "stack");
    let worker = Worker::start_by(stack, json!({ "tts": reads }), None).await;
    let bus = &worker.bus;
    let known = json!({ "id": "elevenlabs", "display_name": "ElevenLabs", "configured": true });
    bus.answer("router::provider::list", json!({ "providers": [known] }));
    let rows = ["provider-elevenlabs", "llm-router"];
    let rows = rows.map(|name| json!({ "container": name, "state": state }));
    bus.answer("compose::status", json!({ "containers": rows }));
    let runs = |connection: &str| {
        let speak = json!({ "function_id": "provider::elevenlabs::speak" });
        bus.answer("engine::functions::list", json!({ "functions": [speak] }));
        let router = json!({ "id": "c-router", "name": "llm-router" });
        let eleven = json!({ "id": connection, "name": "provider-elevenlabs" });
        bus.answer(
            "engine::workers::list",
            json!({ "workers": [router, eleven] }),
        );
    };
    let needs = async || {
        let list = bus.call_as(Value::Null, "voice::choices::list", json!({}));
        let options = list.await["result"]["reading"]["options"].take();
        let mut options = options.as_array().unwrap().iter();
        let eleven = options.find(|it| it["id"] == "service:elevenlabs");
        eleven.unwrap()["needs"].clone()
    };
    let quiet = || tokio::time::sleep(Duration::from_millis(1_200));
    runs("c-eleven");
    bus.draws("voice::on-choice");
    bus.start_again();
    soon("the end of the connections", || {
        !bus.is_registered("voice::choices::list")
    })
    .await;
    worker.is_up().await;
    quiet().await;
    assert_eq!(needs().await, json!([]));

    // A phone comes and goes: nothing of this.
    let before = worker.told_of_options();
    worker.hears(CAME, "c-phone").await;
    worker.hears(LEFT, "c-phone").await;
    quiet().await;
    assert_eq!(worker.told_of_options(), before);

    bus.answer("engine::functions::list", json!({ "functions": [] }));
    bus.answer("engine::workers::list", json!({ "workers": [] }));
    worker.hears(LEFT, "c-eleven").await;
    let Some(state) = state else {
        runs("c-eleven-2");
        worker.hears(CAME, "c-eleven-2").await;
        quiet().await;
        assert_eq!(worker.told_of_options(), before);
        return;
    };
    soon("the word of who left", || {
        worker.told_of_options() == before + 1
    })
    .await;
    let away = needs().await;
    assert_eq!(away[0]["installed"] == true, state == "ready", "{away}");
    assert_eq!(away[0]["stopped"] == true, state == "failed", "{away}");

    runs("c-eleven-2");
    worker.hears(CAME, "c-eleven-2").await;
    soon("the word of who is back", || {
        worker.told_of_options() == before + 2
    })
    .await;
    assert_eq!(needs().await, json!([]));
    worker.hears(CAME, "c-phone").await;
    quiet().await;
    assert_eq!(worker.told_of_options(), before + 2);
}
