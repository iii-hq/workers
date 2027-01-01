//! Choosing who listens and who reads, against a loopback engine that plays
//! the configuration, the router, the secrets and a speech server.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use common::Bus;
use iii_sdk::protocol::Caller;
use iii_sdk::{InitOptions, InvocationCtx, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{RwLock, mpsc, oneshot};
use voice::agreed::Agreed;
use voice::call::driver::Calls;
use voice::cleanup::{Leave, polish};
use voice::compose::{Daemon, Project};
use voice::config::WorkerConfig;
use voice::engine::Engine;
use voice::events::{Emitter, EventDeliverer};
use voice::functions::{
    self, AppState, catalog, choices, cleanup, dictation, setup, speak, speech_summarize,
    transcribe, voices,
};
use voice::problem::{Problem, Service, Side, WayOut};
use voice::session::{Output, Sessions};
use voice::steps::Steps;
use voice::store::Store;
use voice::tts::Speaker;

const KEY: &str = "sk-demo-key-of-nobody-0000000000000000";
const SOUND: &[u8] = b"RIFF of a sound that costs";

#[derive(Default)]
struct Heard(Mutex<Vec<Value>>, Mutex<Option<Began>>);

/// Hears of a dictation that began: its id, and what `voice::dictation::start`
/// waits for until it is dropped.
type Began = mpsc::UnboundedSender<(String, oneshot::Sender<()>)>;

#[async_trait]
impl EventDeliverer for Heard {
    fn is_observed(&self, _: &str) -> bool {
        true
    }

    async fn call(&self, function_id: &str, payload: Value) {
        // The engine takes a moment, in which others go on.
        tokio::time::sleep(Duration::from_millis(5)).await;
        if function_id == "voice::on-choice" {
            self.0.lock().unwrap().push(payload);
        } else if function_id == "voice::on-session-started" {
            let (goes_on, ended) = oneshot::channel();
            let id = payload["session_id"].as_str().unwrap().to_string();
            let began = self.1.lock().unwrap().clone();
            if began.is_some_and(|began| began.send((id, goes_on)).is_ok()) {
                let _ = ended.await;
            }
        }
    }
}

struct World {
    bus: Arc<Bus>,
    state: AppState,
    heard: Arc<Heard>,
    _models: tempfile::TempDir,
}

/// The downloads of a test: none ends before it is told to.
#[derive(Default)]
struct Downloads {
    begun: Mutex<Vec<&'static str>>,
    stopped: Mutex<Vec<&'static str>>,
    ends: tokio::sync::watch::Sender<Option<Result<(), String>>>,
}

/// One that goes on; dropped before its end, it was stopped.
struct GoesOn(Option<Arc<Downloads>>, &'static str);

impl Drop for GoesOn {
    fn drop(&mut self) {
        if let Some(downloads) = &self.0 {
            downloads.stopped.lock().unwrap().push(self.1);
        }
    }
}

impl Downloads {
    fn carrier(self: &Arc<Self>) -> choices::Carrier {
        let downloads = self.clone();
        Arc::new(move |spec| {
            let mut goes_on = GoesOn(Some(downloads.clone()), spec.id);
            Box::pin(async move {
                let downloads = goes_on.0.clone().unwrap();
                downloads.begun.lock().unwrap().push(spec.id);
                let mut ends = downloads.ends.subscribe();
                let end = ends.wait_for(Option::is_some).await.unwrap().clone();
                drop(goes_on.0.take());
                end.unwrap()
            })
        })
    }

    fn end(&self, how: Result<(), String>) {
        self.ends.send_replace(Some(how));
    }

    fn begun(&self) -> Vec<&'static str> {
        self.begun.lock().unwrap().clone()
    }

    fn stopped(&self) -> Vec<&'static str> {
        self.stopped.lock().unwrap().clone()
    }
}

/// How the connections begin that have no name when they call.
const NAMELESS: &str = "nameless";

/// Runs a handler as the engine does for a call of the worker `who`.
async fn called_by<T>(who: Option<&str>, handler: impl Future<Output = T>) -> T {
    let caller = who.map(|name| Caller {
        worker_id: Some(format!("c-{name}")),
        worker_name: (!name.starts_with(NAMELESS)).then(|| name.to_string()),
        ..Caller::default()
    });
    let invocation = InvocationCtx {
        function_id: "voice::test".into(),
        invocation_id: "i-1".into(),
        caller,
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    iii_sdk::scope(invocation, handler).await
}

const ELEVEN: &str = "service:elevenlabs";

/// Who is not one of the person's screens: an agent of the harness, `iii call`,
/// a machine over the mesh, a call the engine doesn't say whose it is.
const OTHERS: [Option<&str>; 4] = [Some("harness"), Some("iii-cli:call"), Some("mesh"), None];

/// Waits for `it` for two seconds at most.
async fn soon(what: &str, it: impl Fn() -> bool) {
    for _ in 0..200 {
        if it() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what} did not happen");
}

impl World {
    async fn downloading(settings: Value) -> (Self, Arc<Downloads>) {
        let downloads = Arc::new(Downloads::default());
        let mut world = Self::new(settings).await;
        let desk = choices::Desk::with_store(Store::at("http://127.0.0.1:9"));
        world.state.desk = Arc::new(desk.with_carrier(downloads.carrier()));
        (world, downloads)
    }

    async fn new(settings: Value) -> Self {
        let models = tempfile::tempdir().unwrap();
        let mut configuration = settings;
        configuration["models_dir"] = json!(models.path());
        let (bus, url) = Bus::start(configuration.clone()).await;
        let iii = Arc::new(register_worker(&url, InitOptions::default()));
        let cfg = WorkerConfig::from_json(&configuration).unwrap();
        let cfg = Arc::new(RwLock::new(Arc::new(cfg)));
        let heard = Arc::new(Heard::default());
        let emitter = Arc::new(Emitter::new(heard.clone()));
        let engine = Arc::new(Engine::new());
        let sessions = Sessions::new(iii.clone(), engine.clone(), emitter.clone(), cfg.clone());
        let state = AppState {
            sessions: Arc::new(sessions),
            settings: Arc::default(),
            steps: Steps::new(iii.clone()),
            calls: Arc::new(Calls::default()),
            talks: Arc::default(),
            speaker: Arc::new(Speaker::new(emitter.clone())),
            iii,
            cfg,
            engine,
            emitter,
            // Nobody there: what this worker knows stands in.
            desk: Arc::new(choices::Desk::with_store(Store::at("http://127.0.0.1:9"))),
        };
        Self {
            bus,
            state,
            heard,
            _models: models,
        }
    }

    /// On an engine that Compose started, with these workers in its project and
    /// their states.
    async fn composed(settings: Value, project: &[(&str, &str)]) -> Self {
        let world = Self::on(Project::of(Some(stack_daemon())), settings).await;
        world.project(project);
        world
    }

    async fn on(project: Project, settings: Value) -> Self {
        let mut world = Self::new(settings).await;
        let desk = choices::Desk::with_store(Store::at("http://127.0.0.1:9"));
        world.state.desk = Arc::new(desk.with_project(project));
        world
    }

    fn project(&self, workers: &[(&str, &str)]) {
        let row = |(name, state): &(&str, &str)| json!({ "container": name, "state": state });
        let rows: Vec<Value> = workers.iter().map(row).collect();
        let status = json!({ "containers": rows });
        self.bus.answer("compose::status", status);
    }

    /// Its worker stops. The router remembers it, and its key.
    fn eleven_stops(&self) {
        let bus = &self.bus;
        bus.answer("engine::functions::list", json!({ "functions": [] }));
        bus.answer("router::models::list", json!({ "models": [] }));
        let left = json!({ "workers": [{ "name": "llm-router" }] });
        bus.answer("engine::workers::list", left);
    }

    /// What `id` needs to read aloud.
    async fn needs(&self, id: &str) -> Value {
        option(&self.list().await["reading"], id)["needs"].clone()
    }

    fn eleven_key(&self, configured: bool) {
        self.bus.answer(
            "router::provider::list",
            json!({ "providers": [{
                "id": "elevenlabs", "display_name": "ElevenLabs", "configured": configured,
                "available": true, "locality": "remote", "credential_env_var": "ELEVENLABS_API_KEY" }] }),
        );
    }

    fn eleven(&self, configured: bool) {
        self.eleven_key(configured);
        self.bus.answer(
            "engine::functions::list",
            json!({ "functions": [
                { "function_id": "provider::elevenlabs::transcribe" },
                { "function_id": "provider::elevenlabs::speak" },
                { "function_id": "provider::elevenlabs::voices" } ] }),
        );
        self.bus.answer(
            "router::models::list",
            json!({ "models": if configured { json!([
                { "id": "eleven_flash_v2_5", "provider": "elevenlabs", "display_name": "Eleven Flash v2.5",
                  "speech": { "modality": "tts", "trait": "faster" } },
                { "id": "eleven_multilingual_v2", "provider": "elevenlabs",
                  "speech": { "modality": "tts", "trait": "better" } } ]) } else { json!([]) } }),
        );
        self.bus.answer(
            "engine::workers::list",
            json!({ "workers": [{ "name": "llm-router" }, { "name": "provider-elevenlabs" }] }),
        );
        self.bus.answer(
            "router::voices::list",
            json!({ "voices": [
                { "provider": "elevenlabs", "id": "Demo0Voice0Id0000002", "name": "Milo", "languages": ["en"],
                  "preview_url": "https://example.com/milo.mp3", "own": false },
                { "provider": "elevenlabs", "id": "Demo0Voice0Id0000001", "name": "Mira", "languages": ["pt"],
                  "own": true, "category": "cloned" } ] }),
        );
    }

    async fn list(&self) -> Value {
        let listed = choices::list(&self.state, Default::default()).await;
        serde_json::to_value(listed.unwrap()).unwrap()
    }

    /// As a page of the ADE, where the size is on the button.
    async fn set(&self, request: Value) -> Result<Value, Problem> {
        self.set_as(Some("browser:387093df"), request).await
    }

    async fn set_as(&self, who: Option<&str>, request: Value) -> Result<Value, Problem> {
        let request = serde_json::from_value(request).unwrap();
        match called_by(who, choices::set(&self.state, request)).await {
            Ok(answer) => Ok(serde_json::to_value(answer).unwrap()),
            Err(error) => Err(Problem::of(&error).unwrap_or_else(|| panic!("{error}"))),
        }
    }

    fn kept(&self) -> Value {
        self.bus.configuration.lock().unwrap().clone()
    }

    /// ElevenLabs with its key, on a router and with a provider that write
    /// while words are said.
    fn eleven_live(&self) {
        self.eleven(true);
        self.bus.answer(
            "engine::functions::list",
            json!({ "functions": [
                { "function_id": "provider::elevenlabs::transcribe" },
                { "function_id": "provider::elevenlabs::transcribe_live" } ] }),
        );
        self.bus.answer(
            "router::models::list",
            json!({ "models": [{ "id": "scribe_v3", "provider": "elevenlabs",
                                 "speech": { "modality": "stt", "streaming": true } }] }),
        );
    }

    /// Listens with ElevenLabs, whose live words the person said yes to.
    async fn said_yes() -> Self {
        let world = Self::new(json!({ "max_sessions": 3 })).await;
        world.eleven_live();
        world.say_yes().await;
        world
    }

    async fn say_yes(&self) {
        self.set(json!({ "for": "listening", "option": ELEVEN, "live_words": true, "live_words_from": ELEVEN }))
            .await
            .unwrap();
        assert!(self.live().await);
    }

    /// Whether what is said now goes live to ElevenLabs.
    async fn live(&self) -> bool {
        let live = self.list().await["listening"]["live_words"].clone();
        let on = (&live["on"], &live["from"]) == (&json!(true), &json!(ELEVEN));
        let kept = &self.kept()["stt"]["live_words_from"];
        assert_eq!(on, kept == ELEVEN, "the settings say {kept}");
        on
    }

    /// Another screen writes the settings, and this worker reads them.
    async fn form(&self, change: impl FnOnce(&mut Value)) {
        let mut settings = self.kept();
        change(&mut settings["stt"]);
        self.wrote(settings).await;
    }

    async fn wrote(&self, settings: Value) {
        *self.bus.configuration.lock().unwrap() = settings.clone();
        *self.state.cfg.write().await = Arc::new(WorkerConfig::from_json(&settings).unwrap());
        choices::look_at_the_yes(&self.state, false).await.unwrap();
    }

    fn events(&self) -> Vec<(String, String)> {
        let word = |event: &Value, name: &str| event[name].as_str().unwrap_or_default().to_string();
        let heard = self.heard.0.lock().unwrap();
        heard
            .iter()
            .map(|e| (word(e, "state"), word(e, "option")))
            .collect()
    }
}

fn option<'a>(side: &'a Value, id: &str) -> &'a Value {
    let mut options = side["options"].as_array().unwrap().iter();
    options
        .find(|option| option["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {side}"))
}

#[tokio::test]
async fn removing_a_service_reports_routes_that_can_still_use_it() {
    let world = World::new(json!({
        "stt": {"backend": "router", "router": {"model": "openai::whisper"}}
    }))
    .await;
    world.eleven(true);
    for (speech, warn) in [
        (
            json!({"languages":{"de":{"transcribe":{"final":"elevenlabs::scribe"}}}}),
            true,
        ),
        (
            json!({"presets":{"en":{"chain":[{"model":"openai::tts"},{"model":"elevenlabs::voice"}]}}}),
            true,
        ),
        (json!({"presets":{"en":{"chain":[{"model":"bare"}]}}}), true),
        (
            json!({"presets":{"en":{"chain":[{"model":"openai::tts"},{"model":"elevenlabs::voice","where":"device"}]}}}),
            false,
        ),
    ] {
        let settings = serde_json::from_value(speech).unwrap();
        Arc::make_mut(&mut *world.state.cfg.write().await).speech = settings;
        let before = world.state.cfg.read().await.speech.clone();
        for apply in [false, true] {
            let req = choices::RemoveRequest {
                option: ELEVEN.into(),
                apply,
            };
            let removal = choices::remove(&world.state, req).await.unwrap();
            assert_eq!(removal.applied, apply);
            let stays = serde_json::to_value(removal.stays).unwrap();
            let rows = stays.as_array().unwrap();
            assert_eq!(
                rows.iter().any(|row| row["kind"] == "speech_settings"),
                warn
            );
            assert!(!stays.to_string().contains("Only Voice stops"));
            assert_eq!(world.state.cfg.read().await.speech, before);
            assert_eq!(world.kept()["stt"]["router"]["model"], "openai::whisper");
        }
    }
}

#[tokio::test]
async fn a_service_goes_from_a_missing_key_to_a_voice_that_reads() {
    let world = World::new(json!({ "max_sessions": 3 })).await;
    // Nothing on the engine but this worker.
    let list = world.list().await;
    assert_eq!(list["listening"]["chosen"], Value::Null);
    // Each service says who it is, as a yes to it is kept.
    for option in list["reading"]["options"].as_array().unwrap() {
        let id = option["id"].as_str().unwrap();
        let provider = id.strip_prefix("service:").map_or(Value::Null, Value::from);
        assert_eq!(option["provider"], provider, "{id}");
    }
    let first = option(&list["reading"], "service:elevenlabs");
    assert_eq!(first["needs"][0]["kind"], "worker");
    let refused = world
        .set(json!({ "for": "reading", "option": "service:elevenlabs" }))
        .await;
    // No Compose says whether it was ever added.
    assert_eq!(refused.unwrap_err().code, "worker_away");

    // The worker came, and says what it needs by itself.
    world.eleven(false);
    let list = world.list().await;
    let service = option(&list["reading"], "service:elevenlabs");
    assert_eq!(
        service["needs"],
        json!([{ "kind": "key", "provider": "elevenlabs",
        "key_name": "ELEVENLABS_API_KEY", "says": "Add your ElevenLabs key.",
        "url": "https://elevenlabs.io/app/developers/api-keys",
        "allow": ["Text to Speech", "Speech to Text", "Voices", "Models", "User"] }])
    );
    let refused = world
        .set(json!({ "for": "reading", "option": "service:elevenlabs" }))
        .await;
    assert_eq!(refused.unwrap_err().code, "key_missing");
    assert_eq!(world.events(), []);
    assert_eq!(world.kept()["tts"], Value::Null, "nothing was written");

    // The key is there. The voice is kept by its id and shown by its name.
    world.eleven(true);
    let request = voices::ListRequest {
        option: "service:elevenlabs".into(),
        ..Default::default()
    };
    let listed = voices::list(&world.state, request).await.unwrap();
    let names: Vec<_> = listed
        .voices
        .iter()
        .map(|voice| voice.name.as_str())
        .collect();
    assert_eq!(names, ["Mira", "Milo"], "the person's own first");
    let set = world
        .set(json!({ "for": "reading", "option": "service:elevenlabs", "voice": "Demo0Voice0Id0000001" }))
        .await
        .unwrap();
    assert_eq!(set["applied"], true);
    assert_eq!(set["reading"]["chosen"], "service:elevenlabs");
    let service = option(&set["reading"], "service:elevenlabs");
    assert_eq!(
        service["voice"],
        json!({ "id": "Demo0Voice0Id0000001", "name": "Mira" })
    );
    assert_eq!(service["models"][0]["trait"], "faster");
    assert_eq!(
        world.events(),
        [("chosen".to_string(), "service:elevenlabs".to_string())]
    );
    let kept = world.kept();
    assert_eq!(
        kept["tts"]["router"]["model"],
        "elevenlabs::eleven_multilingual_v2"
    );
    assert_eq!(kept["max_sessions"], 3);
    assert_eq!(kept["stt"], Value::Null, "the other side is not touched");

    // Voice's screens put it there, so it goes with them.
    let added =
        json!({ "added": { "worker": "provider-elevenlabs", "key_name": "ELEVENLABS_API_KEY" } });
    world.set(added).await.unwrap();
    world
        .bus
        .answer("router::models::list", json!({ "models": [] }));
    let ask = |apply| choices::RemoveRequest {
        option: "service:elevenlabs".into(),
        apply,
    };
    let told = choices::remove(&world.state, ask(false)).await.unwrap();
    assert!(!told.applied);
    assert_eq!(world.kept()["tts"]["backend"], "router");
    let gone =
        serde_json::to_value(choices::remove(&world.state, ask(true)).await.unwrap()).unwrap();
    assert_eq!(gone["applied"], true);
    let kinds: Vec<_> = gone["goes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|it| &it["kind"])
        .collect();
    assert_eq!(kinds, ["choice", "key", "worker"]);
    assert_eq!(world.kept()["tts"]["backend"], "off");
    assert_eq!(world.kept()["added"], json!({ "workers": [], "keys": [] }));
    assert_eq!(
        world.events().last().unwrap(),
        &("chosen".to_string(), "off".to_string())
    );
}

#[tokio::test]
async fn a_download_waits_for_a_yes_to_its_whole_size() {
    let world = World::new(json!({})).await;
    let live =
        json!({ "for": "listening", "option": "engine:parakeet-tdt-0.6b-v3", "live_words": true });
    let refused = world.set(live).await.unwrap_err();
    assert_eq!(refused.code, "model_missing");
    assert_eq!(
        refused.size_bytes,
        Some(670_576_784 + 43_649_301),
        "with the live words"
    );
    assert!(refused.message.contains("715 MB"), "{}", refused.message);
    assert_eq!(world.bus.asked("configuration::set"), [] as [Value; 0]);
    let off = world
        .set(json!({ "for": "listening", "option": "off" }))
        .await
        .unwrap();
    assert_eq!(
        (&off["applied"], &off["listening"]["ready"]),
        (&json!(true), &json!(true))
    );
}

#[tokio::test]
async fn a_service_s_own_live_words_are_chosen_with_nothing_to_download() {
    let world = World::new(json!({})).await;
    world.eleven(true);
    let service = "service:elevenlabs";
    let ask = json!({ "for": "listening", "option": service, "live_words": true, "live_words_from": service });
    // Its worker is of before there were any.
    let sent = serde_json::from_value(ask.clone()).unwrap();
    let error = choices::set(&world.state, sent).await.unwrap_err();
    assert!(error.contains("live_from"), "{error}");
    assert_eq!(world.bus.asked("configuration::set"), [] as [Value; 0]);

    world.eleven_live();
    let set = world.set(ask).await.unwrap();
    assert_eq!(set["applied"], true);
    let live = &set["listening"]["live_words"];
    assert_eq!(
        (&live["on"], &live["from"]),
        (&json!(true), &json!(service))
    );
    let stt = &world.kept()["stt"];
    assert_eq!(stt["live_words_from"], service);
    assert_eq!(stt["router"]["model"], "elevenlabs::scribe_v3");
    // Without a word about them, a service has none.
    let quiet = json!({ "for": "listening", "option": service });
    let set = world.set(quiet).await.unwrap();
    assert_eq!(set["listening"]["live_words"]["on"], false);
    assert_eq!(world.kept()["stt"]["live_words_from"], "");
}

/// What a form does to the settings of who listens.
type Change = fn(&mut Value);

/// The service charges for them, so each road by which it goes and comes back
/// ends without them, until the person says yes again.
#[tokio::test]
async fn the_yes_to_live_words_goes_away_with_what_it_was_given_to() {
    let back = |stt: &mut Value| {
        stt["backend"] = json!("router");
        stt["router"]["model"] = json!("elevenlabs::scribe_v3");
        stt["live_words"] = json!(true);
    };

    // Removed on Voice's page, or off; then chosen again by a settings form.
    let world = World::said_yes().await;
    let remove = serde_json::from_value(json!({ "option": ELEVEN, "apply": true })).unwrap();
    called_by(Some("browser:1"), choices::remove(&world.state, remove))
        .await
        .unwrap();
    assert!(!world.live().await);
    world.form(back).await;
    assert!(!world.live().await, "removed");
    world.say_yes().await;
    world
        .set(json!({ "for": "listening", "option": "off" }))
        .await
        .unwrap();
    world.form(back).await;
    assert!(!world.live().await, "off");

    // A form alone: live words off and on, off and on, another provider and
    // back, as the router's page does it too.
    let aways: [(&str, Change); 4] = [
        ("live words off", |stt| stt["live_words"] = json!(false)),
        ("off", |stt| stt["backend"] = json!("off")),
        ("of this engine", |stt| stt["backend"] = json!("local")),
        ("another provider", |stt| {
            stt["router"]["model"] = json!("acme::one")
        }),
    ];
    for (which, away) in aways {
        world.say_yes().await;
        world.form(away).await;
        assert!(!world.live().await, "{which}");
        world.form(back).await;
        assert!(!world.live().await, "{which} and back");
        assert_eq!(world.kept()["max_sessions"], 3, "and nothing else");
    }

    // An old copy of the settings, with the yes in it.
    world.say_yes().await;
    let copy = world.kept();
    world.form(|stt| stt["live_words"] = json!(false)).await;
    world.wrote(copy).await;
    assert!(!world.live().await, "an old copy");
}

#[tokio::test]
async fn the_yes_to_live_words_holds_while_the_service_listens() {
    let world = World::said_yes().await;
    let writes = world.bus.asked("configuration::set").len();
    world
        .form(|stt| stt["silence_after_speech_secs"] = json!(1.2))
        .await;
    world
        .form(|stt| stt["router"]["model"] = json!("elevenlabs::scribe_v3"))
        .await;
    choices::look_at_the_yes(&world.state, true).await.unwrap();
    assert!(world.live().await);
    assert_eq!(world.bus.asked("configuration::set").len(), writes);

    // The worker begins again: with a yes, and with what is left of one.
    let mut settings = world.kept();
    for (model, holds) in [("elevenlabs::scribe_v3", true), ("acme::one", false)] {
        settings["stt"]["router"]["model"] = json!(model);
        let again = World::new(settings.clone()).await;
        again.eleven_live();
        choices::look_at_the_yes(&again.state, true).await.unwrap();
        assert_eq!(again.live().await, holds, "{model}");
    }
}

/// Starts a dictation, throws it away, and answers whether words were to come
/// while it went on.
async fn starts_live(world: &World) -> bool {
    let start = json!({ "output_function_id": "app::words", "language": "pt-BR" });
    let start = serde_json::from_value(start).unwrap();
    let started = dictation::start(&world.state, start).await.unwrap();
    world
        .state
        .sessions
        .stop(&started.session_id, true, "discarded")
        .await
        .unwrap();
    started.live_words
}

#[tokio::test]
async fn a_dictation_says_that_words_come_live_only_when_they_can() {
    let world = World::said_yes().await;
    let says_who = async || {
        let doctor = serde_json::from_value(json!({})).unwrap();
        let report = voice::functions::doctor::handle(&world.state, doctor).await;
        report.unwrap().stt.live_service
    };
    assert!(starts_live(&world).await);
    assert_eq!(says_who().await.as_deref(), Some("ElevenLabs"));

    // A provider of before, a router of before, no key, nobody.
    let functions = |names: &[&str]| {
        let ids = names
            .iter()
            .map(|name| json!({ "function_id": format!("provider::elevenlabs::{name}") }));
        json!({ "functions": ids.collect::<Vec<_>>() })
    };
    let whole = functions(&["transcribe"]);
    let live = functions(&["transcribe", "transcribe_live"]);
    let model = |speech: Value| json!({ "models": [{ "id": "scribe_v3", "provider": "elevenlabs", "speech": speech }] });
    let streams = model(json!({ "modality": "stt", "streaming": true }));
    let cases = [
        ("a provider of before", whole, streams.clone(), true),
        (
            "a router of before",
            live.clone(),
            model(json!({ "modality": "stt" })),
            true,
        ),
        ("no key", live, streams, false),
    ];
    for (which, functions, models, key) in cases {
        world.bus.answer("engine::functions::list", functions);
        world.bus.answer("router::models::list", models);
        world.eleven_key(key);
        assert!(!starts_live(&world).await, "{which}");
        let live = &world.list().await["listening"]["live_words"]["on"];
        assert_eq!(live, &json!(false), "{which}");
        assert_eq!(says_who().await, None, "{which}");
        assert_eq!(
            world.kept()["stt"]["live_words_from"],
            ELEVEN,
            "the yes stays"
        );
    }
    world.eleven_live();
    assert!(starts_live(&world).await, "it is back");
}

/// A call goes on in one session after another. The service of this one breaks
/// at its first sentence.
#[tokio::test]
async fn live_words_that_stopped_stay_so_in_the_same_call_alone() {
    let world = World::said_yes().await;
    let sessions = &world.state.sessions;
    let open = async || {
        let (words, _) = tokio::sync::mpsc::unbounded_channel();
        let language = Some("pt-BR".to_string());
        sessions
            .open(Output::Reader(words), language)
            .await
            .unwrap()
    };
    let first = open().await;
    assert!(first.lock().await.live_words());
    let looks = world.bus.asked("router::provider::list").len();
    let second = sessions.open_next(&first).await.unwrap();
    assert!(second.lock().await.live_words());
    let again = world.bus.asked("router::provider::list").len();
    assert_eq!(again, looks, "asked once a call");
    let tone = |i: usize| 0.1 * (i as f32 * 0.09).sin();
    for seq in 1..=20 {
        let sound = (0..1600).map(tone).collect();
        sessions.feed(&first, seq, sound).await.unwrap();
    }
    for _ in 0..200 {
        if !first.lock().await.live_words() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!first.lock().await.live_words());
    assert!(!second.lock().await.live_words());
    let third = sessions.open_next(&second).await.unwrap();
    assert!(!third.lock().await.live_words());
    assert!(open().await.lock().await.live_words(), "another dictation");
}

#[tokio::test]
async fn the_service_hears_which_language_is_spoken() {
    let world = World::said_yes().await;
    let end =
        |direction: &str| json!({ "channel_id": "c", "access_key": "k", "direction": direction });
    world.bus.answer(
        "engine::channels::create",
        json!({ "reader": end("read"), "writer": end("write") }),
    );
    let sound: Vec<u8> = (0..32_000)
        .map(|i| 0.1 * (i as f32 * 0.09).sin())
        .flat_map(|s| ((s * 32_767.0) as i16).to_le_bytes())
        .collect();
    let sound = base64::engine::general_purpose::STANDARD.encode(sound);
    let asked = |function_id: &str| world.bus.asked(function_id);
    // Without a yes in the call the router gets what it always did.
    for (times, agreed, provider) in [
        (1, Value::Null, Value::Null),
        (2, json!(["elevenlabs"]), json!("elevenlabs")),
    ] {
        let start =
            json!({ "output_function_id": "app::words", "language": "pt-BR", "agreed": agreed });
        let start = serde_json::from_value(start).unwrap();
        let id = dictation::start(&world.state, start)
            .await
            .unwrap()
            .session_id;
        let push = json!({ "session_id": id, "seq": 1, "pcm16_base64": sound });
        let push = serde_json::from_value(push).unwrap();
        dictation::push(&world.state, push).await.unwrap();
        soon("a live sentence", || {
            asked("router::transcribe_live").len() == times
        })
        .await;
        let live = asked("router::transcribe_live").pop().unwrap();
        assert_eq!(live["language"], "pt");
        assert_eq!(live["model"], "elevenlabs::scribe_v3");
        assert_eq!(live["provider"], provider);
        let _ = world.state.sessions.stop(&id, false, "stopped").await;
    }
}

#[tokio::test]
async fn a_check_says_what_the_router_says_and_an_old_router_has_none() {
    let world = World::new(json!({})).await;
    world.eleven(true);
    let ask = |spend| choices::CheckRequest {
        side: voice::problem::Side::Reading,
        option: "service:elevenlabs".into(),
        spend: Some(spend),
        address: None,
        key_ref: None,
    };
    let old = choices::check(&world.state, ask(false)).await.unwrap();
    assert!(!old.supported && old.checks.is_empty());

    let line = json!({ "id": "reads_aloud", "name": "Reads aloud", "state": "yes", "says": "This key may read aloud." });
    let sample = json!({ "audio_base64": "SGk=", "mime": "audio/mpeg" });
    world.bus.answer(
        "router::provider::check",
        json!({ "provider": "elevenlabs", "supported": true, "checks": [line], "sample": sample,
                "credits": { "left": 5, "limit": 10 }, "manage_url": "https://example.com/keys" }),
    );
    let answer = choices::check(&world.state, ask(true)).await.unwrap();
    let answer = serde_json::to_value(answer).unwrap();
    assert_eq!(answer["option"], "service:elevenlabs");
    assert_eq!((&answer["checks"][0], &answer["sample"]), (&line, &sample));
    let asked = world.bus.asked("router::provider::check");
    assert_eq!(
        asked.last().unwrap(),
        &json!({ "provider": "elevenlabs", "spend": true })
    );
}

/// A server of somebody's own: it lists its models to who has the key.
async fn own_server() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut request = Vec::new();
            loop {
                let mut part = [0; 4096];
                let read = tcp.read(&mut part).await.unwrap_or_default();
                request.extend_from_slice(&part[..read]);
                let whole = !request.starts_with(b"POST") || request.ends_with(b"}");
                if read == 0 || (request.windows(4).any(|w| w == b"\r\n\r\n") && whole) {
                    break;
                }
            }
            let request = String::from_utf8_lossy(&request).to_string();
            let known = request.contains(&format!("Bearer {KEY}"));
            let (status, body) = match (known, request.starts_with("GET /v1/models ")) {
                (false, _) => ("401 Unauthorized", b"{}".to_vec()),
                (true, true) => {
                    let models = json!({ "data": [
                        { "id": "whisper-large-v3" }, { "id": "kokoro-82m" }, { "id": "chat-7b" },
                        { "id": "acme/one", "task": "text-to-speech" } ] });
                    ("200 OK", models.to_string().into_bytes())
                }
                (true, false) => ("200 OK", SOUND.to_vec()),
            };
            log.lock().unwrap().push(request);
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-type: audio/wav\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = tcp.write_all(head.as_bytes()).await;
            let _ = tcp.write_all(&body).await;
        }
    });
    (address, asked)
}

#[tokio::test]
async fn a_server_of_one_s_own_is_tried_and_heard_before_it_is_chosen() {
    let world = World::new(json!({})).await;
    let (address, asked) = own_server().await;
    let check = |key_ref: Option<&str>| choices::CheckRequest {
        side: voice::problem::Side::Reading,
        option: "address".into(),
        spend: None,
        address: Some(address.clone()),
        key_ref: key_ref.map(str::to_string),
    };
    let without = choices::check(&world.state, check(None)).await.unwrap();
    let without = serde_json::to_value(without).unwrap();
    assert_eq!(without["checks"][0]["state"], "no");
    assert_eq!(without.get("models"), None);

    world.bus.answer(
        "secrets::resolve",
        json!({ "name": "VOICE_READING_KEY", "value": KEY }),
    );
    let reference = "secret://VOICE_READING_KEY";
    let with = choices::check(&world.state, check(Some(reference)))
        .await
        .unwrap();
    let with = serde_json::to_value(with).unwrap();
    assert_eq!(with["checks"][0]["state"], "yes");
    let ids = |list: &str| {
        let rows = with["models"][list].as_array().unwrap().iter();
        rows.map(|row| row["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (ids("listening"), ids("reading")),
        (vec!["whisper-large-v3"], vec!["kokoro-82m", "acme/one"])
    );

    // Heard with what was typed, and kept nowhere.
    let sound = base64::engine::general_purpose::STANDARD.encode(SOUND);
    for (language, begins) in [(Some("pt-BR"), "Olá!"), (None, "Hello!")] {
        let request = voices::SampleRequest {
            option: "address".into(),
            voice: "mira".into(),
            model: Some("kokoro-82m".into()),
            language: language.map(str::to_string),
            address: Some(address.clone()),
            key_ref: Some(reference.into()),
        };
        let heard = voices::sample(&world.state, request).await.unwrap();
        let heard = serde_json::to_value(heard).unwrap();
        assert_eq!(heard["audio_base64"], sound);
        assert_eq!(heard["mime"], "audio/wav");
        assert!(heard["text"].as_str().unwrap().starts_with(begins));
        // The words the server got are the ones the answer has.
        let spoken = asked.lock().unwrap().last().unwrap().clone();
        let input = format!("\"input\":{}", heard["text"]);
        for part in ["\"voice\":\"mira\"", "\"model\":\"kokoro-82m\"", &input] {
            assert!(spoken.contains(part), "{spoken}");
        }
    }
    assert_eq!(world.bus.asked("configuration::set"), [] as [Value; 0]);

    // Chosen: the settings and the answers hold the reference, never the key.
    let set = world
        .set(
            json!({ "for": "reading", "option": "address", "address": address, "key_ref": reference,
                     "model": "kokoro-82m", "voice": "mira" }),
        )
        .await
        .unwrap();
    assert_eq!(option(&set["reading"], "address")["key_ref"], reference);
    assert_eq!(world.kept()["tts"]["openai"]["api_key"], reference);
    let all = [set, world.kept(), world.list().await, with];
    assert!(all.iter().all(|it| !it.to_string().contains(KEY)));
    // A new address does not take the key of the one before.
    let (other, asked) = own_server().await;
    let request = choices::CheckRequest {
        address: Some(other),
        ..check(None)
    };
    choices::check(&world.state, request).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!asked.lock().unwrap()[0].contains(KEY));
}

#[tokio::test]
async fn what_is_not_an_option_or_not_a_reference_is_refused_without_repeating_it() {
    let world = World::new(json!({})).await;
    for request in [
        json!({ "for": "reading", "option": "service:nobody" }),
        json!({ "for": "reading", "option": KEY }),
        json!({ "for": "reading" }),
        json!({}),
        json!({ "added": {} }),
        json!({ "added": { "key_name": format!("{KEY} {KEY}") } }),
        json!({ "unload_after_minutes": 100_000 }),
        json!({ "for": "reading", "option": "off", "address": "https://example.com/v1" }),
        json!({ "for": "reading", "option": "address", "address": "https://example.com/v1" }),
        json!({ "for": "reading", "option": "address", "model": "m", "key_ref": KEY,
                "address": "https://example.com/v1" }),
        json!({ "for": "listening", "option": "off", "live_words": true, "live_words_from": KEY }),
    ] {
        let sent = serde_json::from_value(request.clone()).unwrap();
        let error = choices::set(&world.state, sent).await.expect_err("refused");
        assert!(!error.contains(KEY), "{request}: {error}");
    }
    assert_eq!(world.bus.asked("configuration::set"), [] as [Value; 0]);
    let kept = world
        .set(json!({ "unload_after_minutes": 0 }))
        .await
        .unwrap();
    assert_eq!(kept["memory"]["unload_after_minutes"], 0);
}

#[tokio::test]
async fn the_key_of_a_server_goes_to_no_other_address() {
    for (side, section) in [("listening", "stt"), ("reading", "tts")] {
        let server =
            json!({ "base_url": "https://a.example.com/v1/", "model": "m", "api_key": KEY });
        let mut settings = json!({});
        settings[section] = json!({ "backend": "openai", "chosen": true, "openai": server });
        let world = World::new(settings).await;
        let set = async |more: Value| {
            let mut request = json!({ "for": side, "option": "address", "model": "m" });
            let fields = more.as_object().unwrap().clone();
            request.as_object_mut().unwrap().extend(fields);
            world.set(request).await.unwrap();
            let kept = world.kept()[section]["openai"].clone();
            (kept["base_url"].clone(), kept["api_key"].clone())
        };
        let (a, b) = ("https://a.example.com/v1", "https://b.example.com/v1");
        // The same address, however it is written, keeps its key.
        assert_eq!(set(json!({})).await.1, KEY);
        assert_eq!(set(json!({ "address": a })).await, (a.into(), KEY.into()));
        assert_eq!(set(json!({ "address": b })).await, (b.into(), "".into()));
        let named = json!({ "address": a, "key_ref": "secret://A" });
        assert_eq!(set(named).await, (a.into(), "secret://A".into()));
        assert_eq!(set(json!({ "key_ref": "" })).await, (a.into(), "".into()));
    }
}

#[tokio::test]
async fn a_key_that_is_not_shown_is_told_of_and_stays() {
    let server = json!({ "base_url": "https://a.example.com/v1", "model": "m", "api_key": KEY });
    let stt = json!({ "backend": "openai", "chosen": true, "openai": server });
    let world = World::new(json!({ "stt": stt })).await;
    let list = world.list().await;
    assert!(!list.to_string().contains(KEY));
    let own = option(&list["listening"], "address");
    assert_eq!(
        (&own["key_kept"], &own["key_ref"]),
        (&json!(true), &Value::Null)
    );
    assert_eq!(option(&list["reading"], "address")["key_kept"], Value::Null);
    // Something else of it changes.
    let request = json!({ "for": "listening", "option": "address", "live_words": false });
    let set = world.set(request).await.unwrap();
    assert_eq!(option(&set["listening"], "address")["key_kept"], true);
    assert_eq!(world.kept()["stt"]["openai"]["api_key"], KEY);
}

const LIGHT: &str = "engine:whisper-tiny";
const ACCURATE: &str = "engine:parakeet-tdt-0.6b-v3";

fn yes_to(option: &str, live_words: bool) -> Value {
    json!({ "for": "listening", "option": option, "live_words": live_words, "download": true })
}

fn cancel() -> choices::CancelRequest {
    choices::CancelRequest {
        side: voice::problem::Side::Listening,
    }
}

#[tokio::test]
async fn a_cancelled_download_stops_and_its_choice_is_never_made() {
    let (world, downloads) = World::downloading(json!({ "stt": { "backend": "off" } })).await;
    let nothing = choices::cancel(&world.state, cancel()).await.unwrap();
    assert!(!nothing.cancelled);
    let set = world.set(yes_to(ACCURATE, false)).await.unwrap();
    assert_eq!(set["applied"], false);
    assert_eq!(set["listening"]["getting"]["option"], ACCURATE);
    soon("the download", || !downloads.begun().is_empty()).await;
    assert!(
        choices::cancel(&world.state, cancel())
            .await
            .unwrap()
            .cancelled
    );
    soon("its end", || !downloads.stopped().is_empty()).await;
    downloads.end(Ok(()));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let ended = [("cancelled".to_string(), ACCURATE.to_string())];
    assert_eq!(world.events(), ended);
    assert_eq!(world.kept()["stt"]["backend"], "off");
    assert_eq!(world.list().await["listening"]["getting"], Value::Null);
}

#[tokio::test]
async fn a_download_that_fails_says_so_and_changes_nothing() {
    let (world, downloads) = World::downloading(json!({ "stt": { "backend": "off" } })).await;
    world.set(yes_to(LIGHT, false)).await.unwrap();
    downloads.end(Err("the disk is full".into()));
    soon("the news", || !world.events().is_empty()).await;
    assert_eq!(world.events(), [("failed".to_string(), LIGHT.to_string())]);
    let told = world.heard.0.lock().unwrap()[0].clone();
    assert_eq!(told["problem"]["code"], "download_failed");
    assert_eq!(world.kept()["stt"]["backend"], "off");
}

#[tokio::test]
async fn of_two_choices_at_the_same_instant_one_comes() {
    let (world, downloads) = World::downloading(json!({ "stt": { "backend": "off" } })).await;
    // One is on its way. The other stops it; the same one stops it too when it
    // comes second, and joins it when it comes first.
    world.set(yes_to(ACCURATE, false)).await.unwrap();
    soon("the download", || !downloads.begun().is_empty()).await;
    let (first, second) = tokio::join!(
        world.set(yes_to(LIGHT, false)),
        world.set(yes_to(ACCURATE, false))
    );
    assert_eq!(
        (&first.unwrap()["applied"], &second.unwrap()["applied"]),
        (&json!(false), &json!(false))
    );
    let coming = world.list().await["listening"]["getting"]["option"].clone();
    downloads.end(Ok(()));
    soon("the choice", || {
        world.events().iter().any(|(state, _)| state == "chosen")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let events = world.events();
    let of = |state: &str| events.iter().filter(|(s, _)| s == state).count();
    assert_eq!(of("chosen"), 1, "{events:?}");
    assert!((1..=2).contains(&of("cancelled")), "{events:?}");
    let ends = downloads.begun().len() - downloads.stopped().len();
    assert_eq!(ends, 1, "the other goes on by itself");
    assert_eq!(world.list().await["listening"]["chosen"], coming);
}

#[tokio::test]
async fn asked_for_again_it_is_one_download_and_the_last_wish() {
    let (world, downloads) = World::downloading(json!({ "stt": { "backend": "off" } })).await;
    world.set(yes_to(ACCURATE, true)).await.unwrap();
    soon("the download", || !downloads.begun().is_empty()).await;
    let again = world.set(yes_to(ACCURATE, false)).await.unwrap();
    assert_eq!(again["applied"], false);
    downloads.end(Ok(()));
    soon("the choice", || {
        world.events().iter().any(|(state, _)| state == "chosen")
    })
    .await;
    assert_eq!(
        downloads.begun(),
        ["parakeet-tdt-0.6b-v3", "zipformer-en-20m"]
    );
    assert_eq!(downloads.stopped(), [] as [&str; 0]);
    assert_eq!(
        world.kept()["stt"]["live_words"],
        false,
        "the first wish was kept"
    );
}

#[tokio::test]
async fn a_service_that_is_taken_out_takes_its_download_along() {
    let (world, downloads) = World::downloading(json!({})).await;
    world.eleven(true);
    // Its live words come from a model of the engine.
    world.set(yes_to("service:elevenlabs", true)).await.unwrap();
    soon("the download", || !downloads.begun().is_empty()).await;
    let request = choices::RemoveRequest {
        option: "service:elevenlabs".into(),
        apply: true,
    };
    choices::remove(&world.state, request).await.unwrap();
    soon("its end", || !downloads.stopped().is_empty()).await;
    assert_eq!(world.list().await["listening"]["getting"], Value::Null);
}

#[tokio::test]
async fn a_choice_that_needs_a_download_names_no_language() {
    let world = World::new(json!({})).await;
    for option in [ACCURATE, LIGHT] {
        let request = json!({ "for": "listening", "option": option });
        let refused = world.set(request).await.unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.language.as_str()),
            ("model_missing", "")
        );
    }
}

#[tokio::test]
async fn a_language_is_not_found_out_with_a_download_nobody_said_yes_to() {
    // Nothing can be written here, so that a download would fail at once.
    let file = tempfile::NamedTempFile::new().unwrap();
    let world = World::new(json!({})).await;
    let models = file.path().join("models");
    let cfg = WorkerConfig {
        models_dir: models.to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    *world.state.cfg.write().await = Arc::new(cfg);
    let loud = (0..3 * 16_000).flat_map(|at| (at as i16 % 400 * 20).to_le_bytes());
    let loud: Vec<u8> = loud.collect();
    let sound = base64::engine::general_purpose::STANDARD.encode(loud);
    let detect = |who, download| {
        let pcm16_base64 = sound.clone();
        let request = setup::Request {
            pcm16_base64,
            download,
        };
        called_by(who, setup::detect_language(&world.state, request))
    };
    let page = Some("browser:387093df");
    let mut refusals = vec![detect(page, false).await];
    // Nor by who has no button with the size on it.
    for who in OTHERS {
        refusals.push(detect(who, true).await);
    }
    for refused in refusals {
        let refused = refused.expect_err("it has no model");
        let problem = Problem::of(&refused).unwrap_or_else(|| panic!("{refused}"));
        assert_eq!(problem.code, "model_missing");
        assert_eq!(
            problem.message,
            "Finding out your language takes Whisper tiny (multilingual), a download of 78 MB."
        );
    }
    let has = |functions: Value| {
        let count = functions.as_array().map(Vec::len);
        let worker = json!({ "id": "c-browser:387093df", "function_count": count });
        let answer = json!({ "worker": worker, "functions": functions });
        world.bus.answer("engine::workers::info", answer);
    };
    let as_a_step = "voice::setup::detect_language is not supported as a step";
    has(json!([]));
    let tried = detect(page, true)
        .await
        .expect_err("nothing can be written");
    assert!(Problem::of(&tried).is_none(), "{tried}");
    assert!(!tried.contains("step"), "{tried}");
    // Nor by a step that gave fp the name of a page.
    has(json!([{ "function_id": "fp::batch" }]));
    let refused = detect(page, true).await.expect_err("it is a step");
    assert!(refused.starts_with(as_a_step), "{refused}");
}

#[tokio::test]
async fn whoever_has_no_button_says_the_size_of_a_download() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let (world, downloads) = World::downloading(json!({ "stt": { "backend": "off" } })).await;
    let download = |who, request: Value| {
        let request = serde_json::from_value(request).unwrap();
        called_by(who, catalog::download(&world.state, request))
    };
    let listed = catalog::list(&world.state, Default::default()).await;
    let listed = serde_json::to_value(listed.unwrap()).unwrap();
    let mut models = listed["models"].as_array().unwrap().iter();
    let tiny = models.find(|model| model["id"] == "whisper-tiny").unwrap();
    assert_eq!(tiny["download_size"], "78 MB");
    let mut models = listed["models"].as_array().unwrap().iter();
    let active = models
        .find(|model| model["id"] == listed["active"])
        .unwrap();

    // A download fails at once here: what is not refused gets that far.
    let cfg = WorkerConfig {
        models_dir: file.path().join("models").to_string_lossy().into_owned(),
        ..WorkerConfig::default()
    };
    let before = std::mem::replace(&mut *world.state.cfg.write().await, Arc::new(cfg));
    for who in OTHERS {
        for (request, model) in [
            (json!({}), "zipformer-en-20m"),
            // Its own size, and the question would not say of what.
            (
                json!({ "size": active["download_size"] }),
                "zipformer-en-20m",
            ),
            (json!({ "id": "whisper-tiny" }), "whisper-tiny"),
            (
                json!({ "id": "whisper-tiny", "size": "7 MB" }),
                "whisper-tiny",
            ),
        ] {
            let refused = download(who, request.clone()).await.expect_err("refused");
            let problem = Problem::of(&refused).unwrap_or_else(|| panic!("{refused}"));
            assert_eq!(problem.code, "size_not_said", "{who:?}: {request}");
            let id = problem.model.unwrap().id;
            assert!(problem.message.contains(&id), "{}", problem.message);
            assert!(problem.message.contains("size \""), "{}", problem.message);
            assert_eq!(id, model);
        }
        let said = json!({ "id": "whisper-tiny", "size": "78 MB" });
        let tried = download(who, said)
            .await
            .expect_err("nothing can be written");
        assert!(Problem::of(&tried).is_none(), "{who:?}: {tried}");
    }
    // Its own screens go on as they did, and so do older ones.
    for screen in [
        "browser:387093df",
        "ide-android-1a2b-3c4d5e6f",
        "iii-desktop-1a2b3c4d",
    ] {
        for request in [json!({}), json!({ "id": "whisper-tiny" })] {
            let tried = download(Some(screen), request).await.expect_err("as above");
            assert!(Problem::of(&tried).is_none(), "{screen}: {tried}");
        }
    }

    // A choice that brings its model is a download too.
    *world.state.cfg.write().await = before;
    for who in OTHERS {
        let refused = world.set_as(who, yes_to(ACCURATE, false)).await;
        let refused = refused.unwrap_err();
        assert_eq!(refused.code, "size_not_said", "{who:?}");
        assert!(refused.message.contains("671 MB"), "{}", refused.message);
        let mut wrong = yes_to(ACCURATE, false);
        wrong["size"] = json!("67 MB");
        let refused = world.set_as(who, wrong).await.unwrap_err();
        assert_eq!(refused.code, "size_not_said", "{who:?}");
    }
    assert!(downloads.begun().is_empty() && world.events().is_empty());
    let mut said = yes_to(ACCURATE, false);
    said["size"] = json!("671 MB");
    let set = world.set_as(Some("harness"), said).await.unwrap();
    assert_eq!(set["applied"], false);
    soon("the download", || !downloads.begun().is_empty()).await;
}

/// Speaks, transcribes and starts a dictation as `who`: what each answered.
async fn three_calls(world: &World, who: Option<&str>) -> [Option<String>; 3] {
    let text = json!({ "text": "The order is on its way." });
    let text = serde_json::from_value(text).unwrap();
    let file = json!({ "path": "/nowhere/order.wav" });
    let file = serde_json::from_value(file).unwrap();
    let start = json!({ "output_function_id": "app::heard" });
    let start = serde_json::from_value(start).unwrap();
    [
        called_by(who, speak::handle(&world.state, text))
            .await
            .err(),
        called_by(who, transcribe::handle(&world.state, file))
            .await
            .err(),
        called_by(who, dictation::start(&world.state, start))
            .await
            .err(),
    ]
}

#[tokio::test]
async fn a_step_spends_nothing_at_a_service() {
    let refused = |answer: &Option<String>| {
        let error = answer.as_deref().unwrap_or_default();
        error.contains("may charge") && error.contains("as a step") && error.contains("directly")
    };
    let elsewhere = [
        json!({ "stt": { "backend": "router" }, "tts": { "backend": "router" } }),
        json!({ "stt": { "backend": "openai" }, "tts": { "backend": "openai" } }),
    ];
    let here = [
        json!({ "stt": { "backend": "local" }, "tts": { "backend": "piper" } }),
        json!({ "stt": { "backend": "whisper_cpp" }, "tts": { "backend": "host" } }),
        json!({ "stt": { "backend": "off" }, "tts": { "backend": "off" } }),
    ];
    // fp by its name, and under another that a step gave it.
    let steps = [Some("fp"), Some("helper")];
    let answers = |world: &World| {
        world.bus.answer(
            "engine::workers::info",
            json!({ "worker": { "id": "c-helper" }, "functions": [{ "function_id": "fp::batch" }] }),
        );
    };
    for settings in elsewhere {
        let world = World::new(settings.clone()).await;
        answers(&world);
        for who in steps {
            let said = three_calls(&world, who).await;
            assert!(said.iter().all(refused), "{who:?} {settings}: {said:?}");
        }
        // By itself each goes on, and fails only for want of the service.
        for who in [Some("harness"), Some("iii-cli:call"), None] {
            world.bus.answer(
                "engine::workers::info",
                json!({
                    "worker": { "id": format!("c-{}", who.unwrap_or("")), "function_count": 0 },
                    "functions": [],
                }),
            );
            let said = three_calls(&world, who).await;
            assert!(!said.iter().any(refused), "{who:?} {settings}: {said:?}");
            let unknown = |answer: &Option<String>| {
                let error = answer.as_deref().unwrap_or_default();
                error.contains("didn't say who calls")
            };
            assert!(!said.iter().any(unknown), "{who:?} {settings}: {said:?}");
        }
    }
    for settings in here {
        let world = World::new(settings.clone()).await;
        answers(&world);
        for who in steps {
            let said = three_calls(&world, who).await;
            assert!(!said.iter().any(refused), "{who:?} {settings}: {said:?}");
        }
    }
    // The engine doesn't say who calls: nothing about money, and try again.
    let world =
        World::new(json!({ "stt": { "backend": "router" }, "tts": { "backend": "router" } })).await;
    for said in three_calls(&world, Some("ide-android-1a2b-3c4d5e6f")).await {
        let said = said.expect("nobody said who calls");
        assert!(said.ends_with("Try again"), "{said}");
        assert!(!said.contains("charge") && !said.contains("step"), "{said}");
    }
    // One side elsewhere says nothing of the other.
    let world =
        World::new(json!({ "stt": { "backend": "local" }, "tts": { "backend": "router" } })).await;
    let said = three_calls(&world, Some("fp")).await;
    assert_eq!(said.map(|answer| refused(&answer)), [true, false, false]);
}

#[tokio::test]
async fn a_choice_made_while_a_dictation_starts_is_for_the_next_one() {
    let world = World::new(json!({ "stt": { "backend": "router" } })).await;
    let local = json!({ "stt": { "backend": "off" } });
    let local = Arc::new(WorkerConfig::from_json(&local).unwrap());
    let start =
        world
            .state
            .sessions
            .start_with(local, "app::heard".into(), None, Agreed::default(), None);
    let refused = start
        .await
        .err()
        .expect("nobody listens in what it was given");
    assert_eq!(Problem::of(&refused).unwrap().code, "listening_off");
}

/// Reads, transcribes and starts a dictation with these yeses: what refused
/// each.
async fn with_yes(world: &World, agreed: Option<&[&str]>) -> [Option<Problem>; 3] {
    let ask = |mut request: Value| {
        if let Some(agreed) = agreed {
            request["agreed"] = json!(agreed);
        }
        request
    };
    let text = serde_json::from_value(ask(json!({ "text": "Two runs passed." }))).unwrap();
    let wav = voice::audio::encode_wav(&[0.1; 16_000], 16_000).unwrap();
    let wav = base64::engine::general_purpose::STANDARD.encode(wav);
    let file = serde_json::from_value(ask(json!({ "audio_base64": wav }))).unwrap();
    let start = ask(json!({ "output_function_id": "app::words" }));
    let start = serde_json::from_value(start).unwrap();
    let started = match dictation::start(&world.state, start).await {
        Ok(started) => {
            let sessions = &world.state.sessions;
            let end = sessions.stop(&started.session_id, true, "discarded");
            end.await.unwrap();
            None
        }
        Err(error) => Some(error),
    };
    [
        speak::handle(&world.state, text).await.err(),
        transcribe::handle(&world.state, file).await.err(),
        started,
    ]
    .map(|error| Problem::of(&error?))
}

const SENDS: [&str; 2] = ["router::speak", "router::transcribe"];

#[tokio::test]
async fn the_language_override_and_every_possible_reader_need_a_yes() {
    let world = World::new(json!({
        "stt": { "backend": "router", "live_words": false,
            "router": { "language": "de-CH", "model": "openai::whisper" } },
        "tts": { "backend": "host" }
    }))
    .await;
    {
        let mut cfg = world.state.cfg.write().await;
        Arc::make_mut(&mut cfg).speech = serde_json::from_value(json!({
            "languages": { "de-CH": { "transcribe": {"final": "elevenlabs::scribe"}, "speak": "reader" } },
            "presets": { "reader": { "chain": [{"model":"openai::tts"}, {"model":"elevenlabs::voice"}] } }
        })).unwrap();
    }
    let refused = with_yes(&world, Some(&["openai"])).await;
    for problem in refused {
        let problem = problem.expect("the selected route needs another yes");
        assert_eq!(problem.code, "not_agreed");
        assert_eq!(problem.service.unwrap().id, "elevenlabs");
    }
    for id in SENDS {
        assert!(world.bus.asked(id).is_empty());
    }
    let _ = with_yes(&world, Some(&["openai", "elevenlabs"])).await;
    let audio = world.bus.asked("router::transcribe");
    assert_eq!(audio.len(), 1);
    assert_eq!(audio[0]["model"], "elevenlabs::scribe");
    assert_eq!(audio[0]["provider"], "elevenlabs");
    // No provider answers, so both attempts reach the loopback router.
    let text = world.bus.asked("router::speak");
    assert_eq!(text.len(), 2);
    assert_eq!(text[0]["provider"], "openai");
    assert_eq!(text[1]["provider"], "elevenlabs");
}

#[tokio::test]
async fn queued_default_reading_pins_the_provider_on_the_wire() {
    let world = World::new(json!({
        "tts": { "backend": "router", "router": { "model": "openai::tts" } }
    }))
    .await;
    let request = speak::Request {
        text: "Example".to_string(),
        require_provider: true,
        ..Default::default()
    };
    let _ = speak::handle(&world.state, request).await;
    assert_eq!(world.bus.asked("router::speak")[0]["provider"], "openai");
}

#[tokio::test]
async fn nothing_goes_to_a_service_the_person_did_not_say_yes_to() {
    let router = |model: &str| json!({ "backend": "router", "router": { "model": model } });
    let world = World::new(json!({
        "stt": router("acme::hears"), "tts": router("elevenlabs::eleven_multilingual_v2"),
    }))
    .await;
    world.bus.answer(
        "router::provider::list",
        json!({ "providers": [{ "id": "acme", "display_name": "Acme Voices" }] }),
    );
    let sent = || SENDS.map(|function_id| world.bus.asked(function_id).len());
    let who = |refused: [Option<Problem>; 3]| {
        refused.map(|problem| {
            let problem = problem.filter(|problem| problem.code == "not_agreed")?;
            Some(problem.service.unwrap().id)
        })
    };
    let (acme, eleven) = (Some("acme".to_string()), Some("elevenlabs".to_string()));
    let refused = with_yes(&world, Some(&[])).await;
    let reads = refused[0].as_ref().unwrap();
    assert_eq!(
        serde_json::to_value(reads).unwrap(),
        json!({
            "code": "not_agreed", "for": "reading",
            "message": "ElevenLabs reads aloud now, and you have not said yes to it yet.",
            "service": { "id": "elevenlabs", "name": "ElevenLabs",
                         "url": "https://elevenlabs.io/app/developers/api-keys" },
            "ways_out": ["agree", "choose"],
        })
    );
    let listens = refused[2].as_ref().unwrap();
    assert!(
        listens.message.starts_with("Acme Voices listens now"),
        "{listens}"
    );
    assert_eq!(who(refused), [eleven.clone(), acme.clone(), acme.clone()]);
    assert_eq!(
        who(with_yes(&world, Some(&["elevenlabs"])).await),
        [None, acme.clone(), acme]
    );
    assert_eq!(sent(), [1, 0], "only what there was a yes to");
    assert_eq!(
        who(with_yes(&world, Some(&["acme"])).await),
        [eleven, None, None]
    );
    assert_eq!(sent(), [1, 1]);
    // Whoever does not know the field is served as before.
    assert_eq!(who(with_yes(&world, None).await), [None, None, None]);
    assert_eq!(sent(), [2, 2]);
    // The router serves a model whose provider it does not know from anybody
    // who has one of that name: the yes goes along.
    let named = SENDS.map(|function_id| {
        let asked = world.bus.asked(function_id);
        asked
            .iter()
            .map(|it| it["provider"].clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        named,
        [
            [json!("elevenlabs"), Value::Null],
            [json!("acme"), Value::Null]
        ]
    );

    // One at an address of the engine's own machine may send it on.
    world.bus.answer(
        "router::provider::list",
        json!({ "providers": [{ "id": "acme", "display_name": "Acme Voices", "locality": "local" }] }),
    );
    assert_eq!(
        who(with_yes(&world, Some(&["elevenlabs"])).await),
        [None, Some("acme".to_string()), Some("acme".to_string())]
    );
    assert_eq!(sent(), [3, 2]);

    // For the engine itself there is no yes to ask for.
    let world =
        World::new(json!({ "stt": { "backend": "local" }, "tts": { "backend": "piper" } })).await;
    assert_eq!(who(with_yes(&world, Some(&[])).await), [None, None, None]);
}

/// The router finds a model without a provider by itself. A yes is to one
/// provider, so it is the one that is named.
#[tokio::test]
async fn a_model_without_a_provider_goes_to_the_one_there_was_a_yes_to() {
    let world =
        World::new(json!({ "stt": { "backend": "router", "router": { "model": "scribe_v3" } } }))
            .await;
    world.eleven_live();
    let of = async |agreed: &[&str]| with_yes(&world, Some(agreed)).await[1].clone();
    assert_eq!(
        of(&["acme"]).await.unwrap().service.unwrap().id,
        "elevenlabs"
    );
    assert_ne!(of(&["elevenlabs"]).await.unwrap().code, "not_agreed");
    let asked = world.bus.asked("router::transcribe");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["model"], "elevenlabs::scribe_v3");
    // The sound, and nothing of the conversation.
    let given: Vec<_> = asked[0].as_object().unwrap().keys().collect();
    assert_eq!(
        given,
        ["audio_base64", "language", "mime", "model", "provider"]
    );
    assert_eq!(asked[0]["provider"], "elevenlabs");
    // Nobody has it: no yes can be to that.
    world
        .bus
        .answer("router::models::list", json!({ "models": [] }));
    let nobody = of(&["elevenlabs", "router"]).await.unwrap();
    assert_eq!(nobody.code, "not_agreed");
    assert_eq!(nobody.service, None);
    assert_eq!(json!(nobody.ways_out), json!(["choose"]));
    assert_eq!(world.bus.asked("router::transcribe").len(), 1);
}

#[tokio::test]
async fn a_yes_to_a_server_is_to_its_host() {
    let (address, asked) = own_server().await;
    let world = World::new(json!({ "tts": { "backend": "openai", "chosen": true,
        "openai": { "base_url": address, "api_key": KEY, "model": "kokoro-82m", "voice": "ana" } } }))
    .await;
    let own = option(&world.list().await["reading"], "address").clone();
    assert_eq!(own["provider"], "address:127.0.0.1");
    for agreed in [&["address"][..], &["address:127.0.0.2"], &["elevenlabs"]] {
        let refused = with_yes(&world, Some(agreed)).await[0].clone().unwrap();
        assert_eq!(refused.code, "not_agreed", "{agreed:?}");
        assert_eq!(refused.service.unwrap().id, "address:127.0.0.1");
    }
    assert!(asked.lock().unwrap().is_empty(), "nobody was called");
    assert_eq!(
        with_yes(&world, Some(&["address:127.0.0.1"])).await[0],
        None
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// Somebody chooses another service while a dictation or a call goes on.
#[tokio::test]
async fn what_goes_on_never_passes_to_somebody_there_was_no_yes_to() {
    let world = World::said_yes().await;
    let began = world.state.cfg.read().await.clone();
    let yes = |ids: &[&str]| -> Agreed {
        Some(ids.iter().map(|id| id.to_string()).collect::<Vec<_>>()).into()
    };
    let sessions = &world.state.sessions;
    let open = async |agreed| {
        let cfg = world.state.cfg.read().await.clone();
        let started = sessions.start_with(cfg, "app::words".into(), None, agreed, None);
        started.await.unwrap()
    };
    let (one, both) = (yes(&["elevenlabs"]), yes(&["elevenlabs", "acme"]));
    let before = [
        open(one.clone()).await,
        open(both.clone()).await,
        open(Agreed::default()).await,
    ];
    let to = |backend: &str| {
        json!({ "max_sessions": 9, "models_dir": began.models_dir,
                "stt": { "backend": backend, "router": { "model": "acme::hears" } },
                "tts": { "backend": backend, "router": { "model": "acme::reads" } } })
    };
    world.wrote(to("router")).await;
    let mut next = Vec::new();
    for session in &before {
        let session = sessions.open_next(session).await.unwrap();
        next.push(session.lock().await.model.clone());
    }
    assert_eq!(
        next,
        ["elevenlabs::scribe_v3", "acme::hears", "acme::hears"]
    );
    // Again, from the one it stayed with.
    let kept = sessions.open_next(&before[0]).await.unwrap();
    let kept = sessions.open_next(&kept).await.unwrap();
    assert_eq!(kept.lock().await.model, "elevenlabs::scribe_v3");

    // The same for who reads, sentence by sentence.
    let reads = async |agreed: &Agreed| {
        let now = world.state.cfg.read().await.clone();
        let side = voice::problem::Side::Reading;
        let cfg = voice::agreed::held_or(&world.state.iii, now, side, agreed, &began).await;
        cfg.tts.router.model.clone()
    };
    assert_eq!(reads(&one).await, began.tts.router.model);
    assert_eq!(reads(&both).await, "acme::reads");
    // From the engine's model to a service: the engine goes on.
    let here =
        Arc::new(WorkerConfig::from_json(&json!({ "stt": { "backend": "local" } })).unwrap());
    let now = world.state.cfg.read().await.clone();
    let side = voice::problem::Side::Listening;
    let cfg = voice::agreed::held_or(&world.state.iii, now, side, &one, &here).await;
    assert!(!cfg.goes_elsewhere(side));
    // Turned off, it is off for everybody.
    world.wrote(to("off")).await;
    let off = sessions.open_next(&before[0]).await.err().unwrap();
    assert_eq!(Problem::of(&off).unwrap().code, "listening_off");
}

/// Dictates one sentence with a Whisper of the engine: who opens it, and who
/// ends it.
#[cfg(unix)]
async fn dictates(
    world: &World,
    [opens, ends]: [Option<&str>; 2],
    start: Value,
    stop: Value,
) -> Value {
    let session = opened_by(world, opens, start).await;
    ended_by(world, ends, session, stop).await
}

/// The session `who` opens.
#[cfg(unix)]
async fn opened_by(world: &World, who: Option<&str>, start: Value) -> String {
    let mut request = json!({ "output_function_id": "app::words" });
    request
        .as_object_mut()
        .unwrap()
        .extend(start.as_object().unwrap().clone());
    let request = serde_json::from_value(request).unwrap();
    let started = called_by(who, dictation::start(&world.state, request)).await;
    started.unwrap().session_id
}

/// What `who` gets for one sentence said in `session`.
#[cfg(unix)]
async fn ended_by(world: &World, who: Option<&str>, session: String, stop: Value) -> Value {
    let tone = (0..16_000).map(|i| 0.1 * (i as f32 * 0.09).sin());
    let pcm: Vec<u8> = tone
        .flat_map(|s| ((s * 32_767.0) as i16).to_le_bytes())
        .collect();
    let push = json!({ "session_id": session, "seq": 1,
                       "pcm16_base64": base64::engine::general_purpose::STANDARD.encode(pcm) });
    let push = serde_json::from_value(push).unwrap();
    dictation::push(&world.state, push).await.unwrap();
    let mut request = json!({ "session_id": session });
    request
        .as_object_mut()
        .unwrap()
        .extend(stop.as_object().unwrap().clone());
    let request = serde_json::from_value(request).unwrap();
    let stopped = called_by(who, dictation::stop(&world.state, request)).await;
    serde_json::to_value(stopped.unwrap()).unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn the_words_stay_as_they_were_said_without_a_yes_to_who_tidies() {
    const SAID: &str = "The order goes out today at nine.";
    const TIDY: &str = "The order goes out today, at nine.";
    let weights = tempfile::tempdir().unwrap();
    let model = weights.path().join("order.bin");
    std::fs::write(&model, b"custom weights").unwrap();
    let cli = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/whisper-cli.sh");
    let world = World::new(json!({ "stt": { "backend": "whisper_cpp", "chosen": true,
        "whisper_cpp": { "model": model, "command": cli } } }))
    .await;
    let provider = |locality: &str| {
        world.bus.answer(
            "router::provider::list",
            json!({ "providers": [{ "id": "demoai", "display_name": "Demo AI", "configured": true,
                "available": true, "default_model": "small-1", "locality": locality }] }),
        );
    };
    world.bus.answer(
        "router::complete",
        json!({ "message": { "stop_reason": "end", "provider": "demoai", "model": "small-1",
                             "content": [{ "type": "text", "text": TIDY }] } }),
    );
    // fp under its name; the phone has none of its functions.
    world.bus.answer(
        "engine::workers::info",
        json!({ "worker": { "id": "c-ide-1", "function_count": 0 }, "functions": [] }),
    );
    let (phone, step) = ([Some("ide-1"); 2], [Some("fp"); 2]);
    let (opened, ended) = ([step[0], phone[0]], [phone[0], step[0]]);
    // It left before its first call, so nobody can tell what it was.
    world.state.steps.left("c-gone");
    let (gone_opened, gone_ended) = ([Some("gone"), phone[0]], [phone[0], Some("gone")]);
    let sent = || world.bus.asked("router::complete").len();
    // Whom the last call named, and whether only one of the engine will do.
    let named = || {
        let asked = world.bus.asked("router::complete").pop().unwrap();
        (asked["provider"].clone(), asked["local_only"].clone())
    };

    provider("remote");
    let list = world.list().await;
    assert_eq!(
        list["listening"]["cleanup"]["provider"],
        json!({ "id": "demoai", "name": "Demo AI" })
    );
    let nobody = json!({});
    for (start, stop) in [
        (
            &nobody,
            json!({ "agreed": [], "hints": ["Inventory-Sync"] }),
        ),
        (&nobody, json!({ "agreed": ["anthropic"], "cleanup": true })),
        // Only the start said who, and it counts to the end.
        (&json!({ "agreed": ["elevenlabs"] }), json!({})),
    ] {
        let wrote = dictates(&world, phone, start.clone(), stop.clone()).await;
        assert_eq!(wrote["text"], SAID, "{stop}");
        assert_eq!(wrote["raw_text"], Value::Null);
        assert_eq!(wrote["problem"], Value::Null, "the dictation went well");
        let problem = &wrote["cleanup_problem"];
        assert_eq!(problem["code"], "not_agreed");
        assert_eq!(
            problem["service"],
            json!({ "id": "demoai", "name": "Demo AI" })
        );
        assert_eq!(problem["ways_out"], json!(["agree"]));
        assert_eq!(problem["for"], Value::Null);
        assert_eq!(wrote["cleanup_error"], problem["message"]);
    }
    assert_eq!(sent(), 0);
    // Nor do the names of the conversation go to anybody.
    let names = || world.bus.given("Inventory-Sync");
    assert_eq!(names(), Vec::<String>::new());
    // A yes, and somebody who does not know the field.
    for (stop, to) in [
        (
            json!({ "agreed": ["demoai"], "hints": ["Inventory-Sync"] }),
            json!("demoai"),
        ),
        (json!({}), Value::Null),
    ] {
        let wrote = dictates(&world, phone, json!({}), stop).await;
        assert_eq!(
            (&wrote["text"], &wrote["raw_text"]),
            (&json!(TIDY), &json!(SAID))
        );
        assert_eq!(wrote["cleanup_problem"], Value::Null);
        assert_eq!(named(), (to, Value::Null));
    }
    assert_eq!(sent(), 2);
    assert_eq!(names(), ["router::complete"]);

    // Who opened it leaves with the answer, as every `iii call` does. It was
    // told while it was there: by the name it came with, or by one that came a
    // little later. For that one there is a quarter of a second, which a busy
    // machine may need, so it tries again.
    let shell = ["iii-cli:call", "iii-cli:slow"];
    let scripts = [1, 2, 3, 4, 5].map(|n| format!("{NAMELESS}-{n}"));
    let there = shell.iter().copied().chain(scripts.iter().map(|id| &**id));
    let there =
        there.map(|id| json!({ "id": format!("c-{id}"), "name": "a name", "function_count": 0 }));
    let mut there: Vec<_> = there.collect();
    let late_fp = format!("{NAMELESS}-fp");
    there.push(json!({ "id": format!("c-{late_fp}"), "name": "fp", "function_count": 2 }));
    world
        .bus
        .answer("engine::workers::list", json!({ "workers": there }));
    let leaves = async |who: &str| {
        let named = async { world.state.steps.came(&format!("c-{who}")) };
        let opened = opened_by(&world, Some(who), json!({}));
        let (session, ()) = tokio::join!(opened, named);
        world.state.steps.left(&format!("c-{who}"));
        let yes = json!({ "agreed": ["demoai"] });
        ended_by(&world, phone[1], session, yes).await
    };
    let wrote = leaves(shell[0]).await;
    assert_eq!(wrote["text"], TIDY, "{}", wrote["cleanup_error"]);
    // With a name it is waited for, however long the engine takes.
    *world.bus.takes.lock().unwrap() = Duration::from_millis(20);
    let wrote = leaves(shell[1]).await;
    *world.bus.takes.lock().unwrap() = Duration::ZERO;
    assert_eq!(wrote["text"], TIDY, "{}", wrote["cleanup_error"]);
    let mut tidied = false;
    for script in &scripts {
        tidied = tidied || leaves(script).await["text"] == TIDY;
    }
    assert!(tidied, "a script whose name came after its call");
    assert_eq!(sent(), 5);

    // A step has a yes to the pipe alone, whatever it says.
    let yes = json!({ "cleanup": true, "agreed": ["demoai"] });
    let stays = |wrote: Value| {
        assert_eq!(wrote["text"], SAID);
        // No yes to ask for: it would change nothing.
        let problem = wrote["cleanup_problem"].as_object().unwrap();
        assert_eq!(problem.keys().collect::<Vec<_>>(), ["code", "message"]);
        assert_eq!(problem["code"], "stays_on_engine");
        assert_eq!(wrote["cleanup_error"], problem["message"]);
    };
    for (who, stop) in [
        (step, json!({})),
        (step, yes.clone()),
        (step, json!({ "agreed": [] })),
        (opened, json!({ "agreed": ["anthropic"] })),
        (ended, json!({ "agreed": [] })),
        (gone_opened, json!({ "agreed": [] })),
        (opened, yes.clone()),
        (ended, yes.clone()),
        (gone_opened, yes.clone()),
        (gone_ended, yes),
        (gone_opened, json!({})),
        (gone_ended, json!({})),
    ] {
        stays(dictates(&world, who, json!({}), stop).await);
    }
    // Also when the phone ends it as it hears that it began, ahead of the
    // answer to an fp that hasn't said its name yet.
    let (began, mut hears) = mpsc::unbounded_channel();
    *world.heard.1.lock().unwrap() = Some(began);
    let hasty = async {
        let (session, start_goes_on) = hears.recv().await.unwrap();
        let yes = json!({ "agreed": ["demoai"] });
        let wrote = ended_by(&world, phone[1], session, yes).await;
        drop(start_goes_on);
        wrote
    };
    let opened = opened_by(&world, Some(&late_fp), json!({}));
    let (_, wrote) = tokio::join!(opened, hasty);
    *world.heard.1.lock().unwrap() = None;
    stays(wrote);
    assert_eq!(sent(), 5);
    // A model on the engine's own machine: nothing leaves.
    provider("local");
    for (who, stop) in [(step, json!({})), (phone, json!({ "agreed": [] }))] {
        let wrote = dictates(&world, who, json!({}), stop).await;
        assert_eq!(wrote["text"], TIDY);
        // Its address may change before the router calls it.
        assert_eq!(named(), (json!("demoai"), json!(true)));
    }
    let yes = json!({ "agreed": ["demoai"] });
    dictates(&world, phone, json!({}), yes).await;
    assert_eq!(named(), (json!("demoai"), json!(true)));
    // Who calls changes nothing here, so nobody waits to be told.
    let began = std::time::Instant::now();
    let wrote = dictates(&world, [Some(NAMELESS); 2], json!({}), json!({})).await;
    assert_eq!(wrote["text"], TIDY);
    assert_eq!(sent(), 9);
    let nobody_tidies = json!({ "providers": [] });
    world.bus.answer("router::provider::list", nobody_tidies);
    let wrote = dictates(&world, [Some(NAMELESS); 2], json!({}), json!({})).await;
    assert_eq!(wrote["text"], SAID);
    let error = wrote["cleanup_error"].as_str().unwrap();
    assert!(error.contains("no llm-router provider"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(4), "it waited");
    provider("local");
    let list = world.list().await;
    assert_eq!(list["listening"]["cleanup"]["provider"]["local"], true);

    // A setting whose provider the router does not know, by a wrong letter or
    // because it is gone: it would find somebody else by the model alone.
    provider("remote");
    for (setting, of) in [
        ("DemoAI::small-1", "DemoAI"),
        ("carol::tidy-9", "carol"),
        ("demoai::", "demoai"),
    ] {
        let mut settings = world.state.cfg.read().await.to_json();
        settings["stt"]["cleanup"]["model"] = json!(setting);
        world.wrote(settings).await;
        let list = world.list().await;
        assert_eq!(list["listening"]["cleanup"]["provider"]["id"], of);
        let yes = json!({ "agreed": [of] });
        dictates(&world, phone, json!({}), yes).await;
        assert_eq!(named(), (json!(of), Value::Null), "{setting}");
    }
}

const SARVAM: &str = "service:sarvam";
/// The project of a Compose that says this of the worker of ElevenLabs.
fn stack(state: &str) -> [(&str, &str); 3] {
    [
        ("state", "ready"),
        ("llm-router", "ready"),
        ("provider-elevenlabs", state),
    ]
}

fn reads_with_eleven() -> Value {
    json!({ "tts": { "backend": "router", "router": { "model": "elevenlabs::eleven_v3" } } })
}

/// What ElevenLabs needs while its worker is not there and comes by itself, or
/// after it stopped.
fn eleven_waits(comes: bool) -> Value {
    let mut need = json!({ "kind": "worker", "worker": "provider-elevenlabs",
        "name": "ElevenLabs", "brings": [] });
    need[if comes { "installed" } else { "stopped" }] = json!(true);
    need["says"] = json!(match comes {
        true => "ElevenLabs is starting on the engine.",
        false => "ElevenLabs stopped on the engine. Adding it again starts it.",
    });
    json!([need])
}

fn stack_daemon() -> Daemon {
    Daemon {
        namespace: "stack".into(),
        file: None,
    }
}

const COMES: [WayOut; 2] = [WayOut::Again, WayOut::Choose];
const ADDS: [WayOut; 2] = [WayOut::Install, WayOut::Choose];
const EITHER: [WayOut; 3] = [WayOut::Again, WayOut::Install, WayOut::Choose];

impl World {
    /// The code and the ways out, when `id` is chosen and cannot be.
    async fn refused(&self, id: &str) -> (String, Vec<WayOut>) {
        let refused = self.set(json!({ "for": "reading", "option": id })).await;
        let refused = refused.unwrap_err();
        (refused.code.to_string(), refused.ways_out)
    }
}

/// Its worker goes and comes, and every screen reads the list each time. One
/// that Compose leaves where it is would never come back by waiting.
#[tokio::test]
async fn a_worker_that_is_not_there_is_as_compose_says() {
    let away = |ways_out: &[WayOut]| ("worker_away".to_string(), ways_out.to_vec());
    for (state, comes) in [
        ("ready", true),
        ("starting", true),
        ("restarting", true),
        ("failed", false),
        ("stopped", false),
        ("of a later Compose", false),
    ] {
        let world = World::composed(reads_with_eleven(), &stack(state)).await;
        world.eleven(true);
        assert_eq!(world.needs(ELEVEN).await, json!([]), "{state}");
        world.eleven_stops();
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(comes), "{state}");
        let ways_out: &[WayOut] = if comes { &COMES } else { &ADDS };
        assert_eq!(world.refused(ELEVEN).await, away(ways_out), "{state}");
        // One that was never added.
        let sarvam = world.needs(SARVAM).await;
        assert_eq!(sarvam[0]["installed"], Value::Null, "{sarvam}");
        assert!(sarvam[0]["says"].as_str().unwrap().starts_with("Adds "));
        let missing = ("worker_missing".to_string(), ADDS.to_vec());
        assert_eq!(world.refused(SARVAM).await, missing);

        // Compose answers nothing any more: what it said last.
        world.bus.fail("compose::status", "stopping");
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(comes), "{state}");
        assert_eq!(world.refused(SARVAM).await, away(&EITHER));
        // It was back since: the whole engine starts again.
        world.eleven(true);
        assert_eq!(world.needs(ELEVEN).await, json!([]));
        world.eleven_stops();
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(true), "{state}");

        // It was taken out.
        world.project(&stack(state)[..2]);
        let gone = world.needs(ELEVEN).await;
        assert_eq!(gone[0]["installed"], Value::Null, "{gone}");
        assert!(gone[0]["says"].as_str().unwrap().starts_with("Adds "));
        assert_eq!(world.refused(ELEVEN).await, away(&EITHER));
    }

    // Seen on the engine, before Compose ever answered.
    let world = World::composed(reads_with_eleven(), &stack("ready")).await;
    world.bus.fail("compose::status", "starting");
    world.eleven(true);
    world.list().await;
    world.eleven_stops();
    let needs = world.needs(ELEVEN).await;
    assert_eq!(needs[0]["installed"], true, "{needs}");

    // Compose did not start this one: nobody can tell.
    let world = World::new(reads_with_eleven()).await;
    world.eleven(true);
    world.list().await;
    world.eleven_stops();
    let unknown = world.needs(ELEVEN).await;
    assert_eq!(unknown[0]["installed"], Value::Null, "{unknown}");
    assert_eq!(world.refused(ELEVEN).await, away(&EITHER));
    assert!(world.bus.asked("compose::status").is_empty());
}

/// The second one is told how it is now, and the first still says "starting".
#[tokio::test]
async fn a_screen_hears_of_what_another_one_was_told() {
    let world = World::composed(reads_with_eleven(), &stack("starting")).await;
    world.eleven_key(true);
    world.eleven_stops();
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(true));
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(true));
    assert_eq!(world.events(), []);
    world.project(&stack("failed"));
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(false));
    soon("the word to the first", || !world.events().is_empty()).await;
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(false));
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(world.events().len(), 1, "once");
}

/// Nothing else says that a worker gave up starting: nobody left.
#[tokio::test]
async fn a_worker_on_its_way_is_looked_at_until_it_stands() {
    let world = World::composed(reads_with_eleven(), &stack("restarting")).await;
    world.eleven_key(true);
    world.eleven_stops();
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(true));
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(true));
    // Two lists, and a look between two of them at least.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let asked = world.bus.asked("compose::status").len();
    assert!(asked >= 3, "{asked}");
    assert_eq!(world.events(), [], "it is as it was drawn");

    world.project(&stack("failed"));
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let options = [("options".to_string(), String::new())];
    assert_eq!(world.events(), options);
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(false));
    // There is nothing to wait for any more.
    let asked = world.bus.asked("compose::status").len();
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(world.bus.asked("compose::status").len(), asked);
    assert_eq!(world.events(), options);
}

/// One that Compose still says is coming may never come: the screens that say
/// "starting" are told, and it can be added again.
#[tokio::test]
async fn a_worker_is_not_waited_for_for_ever() {
    let options = |times| vec![("options".to_string(), String::new()); times];
    let look = || tokio::time::sleep(Duration::from_millis(2_500));
    let file = json!({ "start_order": ["state", "llm-router", "provider-elevenlabs"] });
    // Whether Compose says how it is, or only the file of its project is read.
    for says in [true, false] {
        let project = Project::with_patience(Some(stack_daemon()), Duration::from_secs(1));
        let world = World::on(project, reads_with_eleven()).await;
        world.bus.answer("compose::validate", file.clone());
        match says {
            true => world.project(&stack("starting")),
            false => world.bus.fail("compose::status", "in a change"),
        }
        world.eleven_key(true);
        world.eleven_stops();
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(true), "{says}");
        assert_eq!(world.events(), []);
        look().await;
        assert_eq!(world.events(), options(1), "{says}");
        let needs = world.needs(ELEVEN).await;
        let need = &needs[0];
        assert_eq!(need["installed"], Value::Null, "{needs}");
        assert_eq!(need["stopped"], Value::Null, "{needs}");
        let words = "ElevenLabs does not answer on the engine. Adding it again may start it.";
        assert_eq!(need["says"], words);
        let away = ("worker_away".to_string(), EITHER.to_vec());
        assert_eq!(world.refused(ELEVEN).await, away, "{says}");
        // It stays said, and Compose is left alone, also one that is silent.
        look().await;
        let asked = world.bus.asked("compose::status").len();
        look().await;
        assert_eq!(world.events(), options(1), "{says}");
        assert_eq!(world.bus.asked("compose::status").len(), asked, "{says}");

        // What Compose says of it since counts, and so does its return.
        world.project(&stack("failed"));
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(false), "{says}");
        world.project(&stack("starting"));
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(true), "{says}");
        look().await;
        assert_eq!(world.needs(ELEVEN).await, needs, "{says}");
        world.eleven(true);
        assert_eq!(world.needs(ELEVEN).await, json!([]), "{says}");
        world.eleven_stops();
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(true), "{says}");
    }
}

/// Neither a look nor another screen begins the wait again.
#[tokio::test]
async fn a_worker_is_waited_for_once_however_often_it_is_drawn() {
    let project = Project::with_patience(Some(stack_daemon()), Duration::from_secs(3));
    let world = World::on(project, reads_with_eleven()).await;
    world.project(&stack("starting"));
    world.eleven_key(true);
    world.eleven_stops();
    for _ in 0..2 {
        assert_eq!(world.needs(ELEVEN).await, eleven_waits(true));
        assert_eq!(world.events(), []);
        tokio::time::sleep(Duration::from_millis(2_500)).await;
    }
    assert_eq!(world.events().len(), 1);
}

/// The screen is told and does not read the list again: closed, or on a phone
/// that sleeps.
#[tokio::test]
async fn compose_is_not_asked_for_ever_when_nobody_draws_the_list() {
    let project = Project::with_patience(Some(stack_daemon()), Duration::from_secs(1));
    let world = World::on(project, reads_with_eleven()).await;
    world.bus.fail("compose::status", "in a change");
    world.eleven_key(true);
    world.eleven_stops();
    let needs = world.needs(ELEVEN).await;
    assert_eq!(needs[0]["installed"], Value::Null, "{needs}");
    world.project(&stack("starting"));
    tokio::time::sleep(Duration::from_millis(5_000)).await;
    assert_eq!(world.events().len(), 2, "it comes, and it did not");
    let asked = world.bus.asked("compose::status").len();
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(world.bus.asked("compose::status").len(), asked);

    // One that came is not late.
    let project = Project::with_patience(Some(stack_daemon()), Duration::from_secs(1));
    let world = World::on(project, reads_with_eleven()).await;
    world.project(&stack("starting"));
    world.eleven_key(true);
    world.eleven_stops();
    assert_eq!(world.needs(ELEVEN).await, eleven_waits(true));
    world.eleven(true);
    tokio::time::sleep(Duration::from_millis(4_500)).await;
    assert_eq!(world.events(), []);
}

#[tokio::test]
async fn compose_is_asked_once_and_only_when_a_worker_is_not_there() {
    let world = World::composed(json!({}), &[]).await;
    let list = world.list().await;
    assert_eq!(world.bus.asked("compose::status").len(), 1);
    let sides = [&list["listening"], &list["reading"]];
    let options = sides.map(|side| side["options"].as_array().unwrap());
    let needs = options.into_iter().flatten().map(|it| &it["needs"][0]);
    let mut names = vec!["llm-router".to_string()];
    for need in needs.filter(|need| need["kind"] == "worker") {
        names.push(need["worker"].as_str().unwrap().into());
        let brings = need["brings"].as_array().unwrap().iter();
        names.extend(brings.map(|name| name.as_str().unwrap().to_string()));
    }
    // All of them run.
    world.eleven_key(true);
    let rows: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
    world
        .bus
        .answer("engine::workers::list", json!({ "workers": rows }));
    world.list().await;
    assert_eq!(world.bus.asked("compose::status").len(), 1);
}

/// It answers what it knows. When Compose then says something else, whoever
/// draws the list hears of it once.
#[tokio::test]
async fn the_list_does_not_wait_for_a_compose_that_takes_long() {
    let slow = Duration::from_millis(1_500);
    let options = [("options".to_string(), String::new())];
    // How its worker is, and whether the file of the project could be read.
    for (state, file, first, then) in [
        ("ready", true, eleven_waits(true), 0),
        ("ready", false, Value::Null, 1),
        ("failed", true, eleven_waits(true), 1),
    ] {
        let world = World::composed(json!({}), &stack(state)).await;
        world.eleven_key(true);
        world.eleven_stops();
        world.bus.slows("compose::status", slow);
        if file {
            let file = json!({ "start_order": ["state", "llm-router", "provider-elevenlabs"] });
            world.bus.answer("compose::validate", file);
        }
        let asked = std::time::Instant::now();
        let needs = world.needs(ELEVEN).await;
        assert!(asked.elapsed() < Duration::from_millis(1_200));
        match first {
            Value::Null => assert_eq!(needs[0]["installed"], Value::Null, "{needs}"),
            first => assert_eq!(needs, first),
        }
        assert_eq!(world.events(), []);
        tokio::time::sleep(slow).await;
        assert_eq!(world.events(), options[..then], "{state}, {file}");
        world.bus.slows("compose::status", Duration::ZERO);
        let needs = world.needs(ELEVEN).await;
        assert_eq!(needs, eleven_waits(state == "ready"));
        tokio::time::sleep(slow + Duration::from_millis(300)).await;
        assert_eq!(world.events(), options[..then], "it said nothing new");
    }
}

/// How its workers are and what the file of its project says are one wait.
#[tokio::test]
async fn the_list_waits_once_for_a_compose_that_says_nothing() {
    let world = World::composed(json!({}), &stack("ready")).await;
    for asked in ["compose::status", "compose::validate"] {
        world.bus.slows(asked, Duration::from_secs(20));
    }
    let mut waits = Vec::new();
    for _ in 0..3 {
        let asked = std::time::Instant::now();
        world.list().await;
        waits.push(asked.elapsed());
    }
    // The shortest: this machine may be busy.
    let shortest = waits.iter().min().unwrap();
    assert!(*shortest < Duration::from_millis(700), "{waits:?}");
    assert_eq!(world.bus.asked("compose::validate").len(), 3);
}

/// With nothing named, llm-router picks one itself. Whoever has a key to add is
/// not the one that failed.
#[tokio::test]
async fn the_service_that_failed_is_the_one_that_is_named() {
    let world = World::new(json!({
        "stt": { "backend": "router" }, "tts": { "backend": "router" },
    }))
    .await;
    world.eleven(false);
    let sides = [Side::Reading, Side::Listening];
    let fails = async |why: &str| {
        world.bus.fail("router::speak", why);
        world.bus.fail("router::transcribe", why);
        let [speak, transcribe, _] = with_yes(&world, None).await;
        let problems = [speak.unwrap(), transcribe.unwrap()];
        assert_eq!(problems.clone().map(|it| it.side), sides.map(Some));
        problems
    };
    for problem in fails("router/no_speech_provider: provider \"sarvam\" has no such surface").await
    {
        assert_eq!(problem.code, "worker_away", "{problem}");
        assert_eq!(problem.service, Some(Service::of("sarvam")));
        assert_eq!(problem.ways_out, EITHER);
    }
    for problem in fails("router/no_speech_provider: nobody has such a surface").await {
        assert_eq!(problem.service, None, "{problem}");
        assert_eq!(problem.ways_out, [WayOut::Choose]);
    }
    // Nobody was picked: the only one there is waits for its key.
    for problem in fails("router/no_provider_for_model: nobody has declared a model").await {
        assert_eq!(problem.code, "key_missing", "{problem}");
        assert_eq!(problem.service, Some(Service::of("elevenlabs")));
    }
}

#[tokio::test]
async fn missing_services_are_reported_for_the_preset_and_language_override() {
    let world = World::new(json!({
        "stt": { "backend": "router", "live_words": false,
            "router": { "language": "de-CH", "model": "openai::whisper" } },
        "tts": { "backend": "router", "router": { "model": "openai::tts" } }
    }))
    .await;
    Arc::make_mut(&mut *world.state.cfg.write().await).speech = serde_json::from_value(json!({
        "languages": { "de-CH": { "transcribe": {"final": "elevenlabs::scribe"}, "speak": "reader" } },
        "presets": { "reader": { "chain": [{"model":"sarvam::voice"}] } }
    })).unwrap();
    world
        .bus
        .answer("router::provider::list", json!({"providers":[]}));
    world
        .bus
        .answer("engine::functions::list", json!({"functions":[]}));
    for id in SENDS {
        world
            .bus
            .fail(id, "router/no_provider_for_model: no matching model");
    }
    let [read, heard, _] = with_yes(&world, None).await;
    for (failure, id) in [(read, "sarvam"), (heard, "elevenlabs")] {
        let problem = failure.unwrap();
        assert_eq!(problem.code, "worker_away", "{problem}");
        assert_eq!(problem.service, Some(Service::of(id)));
    }
}

/// A sentence that is tidied has a limit, and the end of its dictation waits
/// for it.
#[tokio::test]
async fn why_nobody_listens_is_found_out_within_the_limit_of_the_call() {
    let gone = "router/no_speech_provider: provider \"elevenlabs\" has no such surface";
    for (fails, service) in [(true, Some(Service::of("elevenlabs"))), (false, None)] {
        let router = json!({ "model": "elevenlabs::scribe_v2" });
        let world = World::new(json!({ "stt": { "backend": "router", "router": router } })).await;
        // Without an answer there is no llm-router.
        if fails {
            world.bus.fail("router::transcribe", gone);
        }
        world
            .bus
            .slows("router::provider::list", Duration::from_secs(20));
        world
            .bus
            .slows("engine::functions::list", Duration::from_secs(20));
        let cfg = world.state.cfg.read().await.clone();
        let asked = std::time::Instant::now();
        let refused =
            voice::router::transcribe_within(&world.state.iii, &cfg, &[0.1; 16_000], None, 700);
        let refused = refused.await.unwrap_err();
        assert!(asked.elapsed() < Duration::from_millis(2_500), "{refused}");
        let problem = Problem::of(&refused).unwrap();
        // Nobody can tell what became of it.
        assert_eq!(problem.code, "worker_away", "{problem}");
        assert_eq!(problem.service, service);
        assert_eq!(problem.ways_out, EITHER);
    }
}

/// The worker of who listens or reads was here and does not answer. No Compose
/// can tell here whether it was taken out, so to try again comes first.
#[tokio::test]
async fn a_worker_that_does_not_answer_is_first_one_to_wait_for() {
    let world = World::new(json!({
        "stt": { "backend": "router", "router": { "model": "elevenlabs::scribe_v2" } },
        "tts": { "backend": "router", "router": { "model": "elevenlabs::eleven_v3" } },
    }))
    .await;
    world.eleven(true);
    let nobody = json!({ "functions": [] });
    world.bus.answer("engine::functions::list", nobody);
    let gone = "router/no_speech_provider: provider \"elevenlabs\" has no such surface";
    world.bus.fail("router::speak", gone);
    world.bus.fail("router::transcribe", gone);
    let [speak, transcribe, _] = with_yes(&world, None).await;
    for (problem, side) in [(speak, Side::Reading), (transcribe, Side::Listening)] {
        let problem = problem.unwrap();
        assert_eq!(problem.code, "worker_away", "{problem}");
        assert_eq!(problem.side, Some(side));
        assert_eq!(problem.service, Some(Service::of("elevenlabs")));
        let ways_out = [WayOut::Again, WayOut::Install, WayOut::Choose];
        assert_eq!(problem.ways_out, ways_out);
    }
}

/// A text an app brings, and one that a careful editor makes of it.
const BROUGHT: &str = "um the order goes out today at nine";
const TIDIED: &str = "The order goes out today at nine.";

/// What `who` gets for a text of its own.
async fn cleans(world: &World, who: Option<&str>, request: Value) -> Value {
    let request = serde_json::from_value(request).unwrap();
    let answer = called_by(who, cleanup::handle(&world.state, request)).await;
    serde_json::to_value(answer.unwrap()).unwrap()
}

/// A chat provider on the router, on this machine or not.
fn chat_provider(world: &World, locality: &str) {
    world.bus.answer(
        "router::provider::list",
        json!({ "providers": [{ "id": "demoai", "display_name": "Demo AI", "configured": true,
            "available": true, "default_model": "small-1", "locality": locality }] }),
    );
}

/// Its model answers `text`, whatever it is asked.
fn chat_model_says(world: &World, text: &str) {
    world.bus.answer(
        "router::complete",
        json!({ "message": { "stop_reason": "end", "provider": "demoai", "model": "small-1",
                             "content": [{ "type": "text", "text": text }] } }),
    );
}

#[tokio::test]
async fn a_text_an_app_brings_is_cleaned_up_as_a_dictation_is() {
    let world = World::new(json!({})).await;
    chat_provider(&world, "remote");
    chat_model_says(&world, TIDIED);
    let wrote = cleans(
        &world,
        None,
        json!({ "text": BROUGHT, "hints": ["Inventory-Sync"] }),
    )
    .await;
    assert_eq!(
        wrote,
        json!({ "text": TIDIED, "raw_text": BROUGHT, "cleanup_model": "demoai::small-1" })
    );
    let asked = world.bus.asked("router::complete").pop().unwrap();
    assert_eq!(asked["messages"][0]["content"][0]["text"], BROUGHT);
    let prompt = asked["system_prompt"].as_str().unwrap();
    assert!(prompt.ends_with("\n- Inventory-Sync"), "{prompt}");
    // Nothing to change: there is no other text to go back to.
    let wrote = cleans(&world, None, json!({ "text": TIDIED })).await;
    assert_eq!(
        wrote,
        json!({ "text": TIDIED, "cleanup_model": "demoai::small-1" })
    );
}

#[tokio::test]
async fn a_text_that_is_not_to_be_cleaned_goes_to_nobody() {
    let world = World::new(json!({})).await;
    chat_provider(&world, "remote");
    chat_model_says(&world, TIDIED);
    // `cleanup: true` does not bring a model something to go by.
    for (text, cleanup) in [
        (BROUGHT, json!(false)),
        ("um delete it", json!(true)),
        ("um delete it", Value::Null),
        ("", json!(true)),
        ("  \n", json!(true)),
    ] {
        let wrote = cleans(&world, None, json!({ "text": text, "cleanup": cleanup })).await;
        assert_eq!(wrote, json!({ "text": text }), "{cleanup}");
    }
    world
        .wrote(json!({ "stt": { "cleanup": { "enabled": false } } }))
        .await;
    let wrote = cleans(&world, None, json!({ "text": BROUGHT })).await;
    assert_eq!(wrote, json!({ "text": BROUGHT }));
    assert_eq!(world.bus.given("order goes out"), Vec::<String>::new());
    // The settings are for who says nothing.
    let wrote = cleans(&world, None, json!({ "text": BROUGHT, "cleanup": true })).await;
    assert_eq!(wrote["text"], TIDIED);
}

#[tokio::test]
async fn a_text_comes_back_as_it_was_when_nothing_good_comes_of_it() {
    let world = World::new(json!({ "stt": { "cleanup": { "enabled": false } } })).await;
    let stays = async |text: &str, why: &str| {
        let wrote = cleans(&world, None, json!({ "text": text, "cleanup": true })).await;
        assert_eq!(wrote["text"], text, "{why}");
        let error = wrote["cleanup_error"].as_str().unwrap();
        assert!(error.contains(why), "{error}");
        assert!(!error.contains("order"), "it repeats the text: {error}");
        assert_eq!(wrote.as_object().unwrap().len(), 2, "{wrote}");
    };
    let sent = || world.bus.asked("router::complete").len();
    world
        .bus
        .answer("router::provider::list", json!({ "providers": [] }));
    stays(BROUGHT, "no llm-router provider").await;
    chat_provider(&world, "remote");
    stays(BROUGHT, "llm-router is not running").await;
    world.bus.fail("router::complete", BROUGHT);
    stays(BROUGHT, "router::complete: invocation_failed").await;
    // It answers the text, or says another day.
    for reply in [
        "Sure, where should it go?",
        "The order goes out tomorrow at nine.",
    ] {
        chat_model_says(&world, reply);
        stays(BROUGHT, "does not look like a clean-up").await;
    }
    chat_model_says(&world, TIDIED);
    let before = sent();
    // 5951 characters, and 5999: that rewrite could be cut.
    let (fits, long) = ("ab ".repeat(1_984), "abc ".repeat(1_500));
    stays(&fits, "does not look like a clean-up").await;
    assert_eq!(sent(), before + 1);
    stays(&long, "too long").await;
    assert_eq!(sent(), before + 1, "it went to the model");
    let wrote = cleans(&world, None, json!({ "text": long })).await;
    assert_eq!(
        wrote,
        json!({ "text": long }),
        "nobody asked for a clean-up"
    );
    // The model has the text and takes longer than a clean-up may.
    let hasty = json!({ "stt": { "cleanup": { "enabled": false, "timeout_ms": 1_000 } } });
    world.wrote(hasty).await;
    let slow = Duration::from_secs(20);
    world.bus.slows("router::complete", slow);
    let began = std::time::Instant::now();
    stays(BROUGHT, "timed out").await;
    assert_eq!(sent(), before + 2);
    assert!(began.elapsed() < slow, "it waited for the model");
}

#[tokio::test]
async fn a_text_goes_to_who_the_person_said_yes_to_and_from_a_step_to_no_service() {
    let world = World::new(json!({})).await;
    chat_model_says(&world, TIDIED);
    chat_provider(&world, "remote");
    let sent = || world.bus.asked("router::complete").len();
    for agreed in [json!([]), json!(["anthropic"])] {
        let request = json!({ "text": BROUGHT, "agreed": agreed, "cleanup": true });
        let wrote = cleans(&world, None, request).await;
        assert_eq!(wrote["text"], BROUGHT);
        let problem = &wrote["cleanup_problem"];
        assert_eq!(problem["code"], "not_agreed");
        assert_eq!(
            problem["service"],
            json!({ "id": "demoai", "name": "Demo AI" })
        );
        assert_eq!(problem["ways_out"], json!(["agree"]));
        assert_eq!(wrote["cleanup_error"], problem["message"]);
    }
    // The yes to a pipe is none to a service, whatever the step says.
    let yes = json!({ "text": BROUGHT, "agreed": ["demoai"], "cleanup": true });
    for request in [yes.clone(), json!({ "text": BROUGHT })] {
        let wrote = cleans(&world, Some("fp"), request).await;
        assert_eq!(wrote["text"], BROUGHT);
        assert_eq!(wrote["cleanup_problem"]["code"], "stays_on_engine");
        assert_eq!(wrote["cleanup_problem"]["ways_out"], Value::Null);
    }
    assert_eq!(world.bus.given("order goes out"), Vec::<String>::new());
    assert_eq!(cleans(&world, None, yes).await["text"], TIDIED);
    assert_eq!(sent(), 1);
    // Nothing leaves the engine: no yes to ask for, and a step may.
    chat_provider(&world, "local");
    for (who, request) in [
        (None, json!({ "text": BROUGHT, "agreed": [] })),
        (Some("fp"), json!({ "text": BROUGHT })),
    ] {
        assert_eq!(cleans(&world, who, request).await["text"], TIDIED);
        let asked = world.bus.asked("router::complete").pop().unwrap();
        assert_eq!(asked["local_only"], true);
    }
    assert_eq!(sent(), 3);
}

#[tokio::test]
async fn a_key_that_may_not_list_says_so_and_not_that_it_may_not_read() {
    let world = World::new(json!({})).await;
    world.eleven(true);
    world.bus.fail(
        "router::voices::list",
        "provider/permission_denied: HTTP 401: missing_permissions",
    );
    let request = voices::ListRequest {
        option: ELEVEN.into(),
        ..Default::default()
    };
    let refused = voices::list(&world.state, request).await.unwrap_err();
    let refused = Problem::of(&refused).unwrap();
    assert_eq!(refused.code, "key_permission");
    assert_eq!(
        refused.message,
        "Your ElevenLabs key may not list your voices. Allow it in your account, or type the id of one."
    );
    // A voice of the engine says what it takes.
    let request = voices::ListRequest {
        option: "engine:piper".into(),
        search: Some("amy".into()),
        ..Default::default()
    };
    let listed = voices::list(&world.state, request).await.unwrap().voices;
    let medium = listed.iter().find(|it| it.id == "piper-en-us-amy-medium");
    assert_eq!(medium.unwrap().memory_bytes, Some(200_000_000));
}

#[tokio::test]
async fn a_model_that_is_removed_is_told_to_every_screen() {
    let world = World::new(json!({})).await;
    let remove = async |id: &str| {
        let request = serde_json::from_value(json!({ "id": id })).unwrap();
        let removed = catalog::remove(&world.state, request).await.unwrap();
        removed.removed
    };
    assert!(!remove("whisper-tiny").await);
    assert_eq!(world.events(), [], "nothing changed");
    let spec = voice::models::find("whisper-tiny").unwrap();
    let dir = spec.dir(&world.state.cfg.read().await.models_path());
    std::fs::create_dir_all(&dir).unwrap();
    for file in spec.files {
        let sparse = std::fs::File::create(dir.join(file.name)).unwrap();
        sparse.set_len(file.size_bytes).unwrap();
    }
    assert!(remove("whisper-tiny").await);
    assert_eq!(world.events(), [("options".to_string(), String::new())]);
}

// A missing router::speak triggers a provider lookup to explain the failure.
// These tests follow successful chunks on a pinned route.
fn answer_chat_speech(bus: &Bus) {
    bus.answer(
        "router::speak",
        json!({"provider": "first", "model": "voice", "audio_base64": "AAEC"}),
    );
}

const SPEECH_TARGET: &str = "router::speech::target";

#[tokio::test]
async fn voice_chat_uses_the_router_answer_even_when_the_catalog_disagrees() {
    for model in ["", "voice"] {
        let world = World::new(json!({
            "tts": { "backend": "router", "router": { "model": model } }
        }))
        .await;
        let report = async || {
            voice::functions::doctor::handle(&world.state, Default::default())
                .await
                .unwrap()
        };
        world.bus.answer(
            "router::models::list",
            json!({
                "models": [{"provider":"other", "id":"voice"}]
            }),
        );
        world.bus.answer(
            "router::provider::list",
            json!({"providers":[{"id":"other"}]}),
        );
        world.bus.answer(SPEECH_TARGET, json!({"provider":"first"}));
        let first = report().await;
        assert_eq!(first.chat_router_provider.as_deref(), Some("first"));
        assert_eq!(
            world.bus.asked(SPEECH_TARGET),
            [json!({"modality":"tts", "model":model})]
        );
        answer_chat_speech(&world.bus);
        let request = || speak::Request {
            text: "Example".into(),
            require_provider: true,
            if_router_provider: first.chat_router_provider.clone(),
            if_instance: Some(first.worker_instance.clone()),
            if_tts_revision: Some(first.tts_revision),
            ..Default::default()
        };
        speak::handle(&world.state, request()).await.unwrap();
        assert_eq!(world.bus.asked(SPEECH_TARGET).len(), 1);
        assert_eq!(world.bus.asked("router::speak")[0]["provider"], "first");

        // A message mentioning a missing function must not select the legacy route.
        world.bus.fail(SPEECH_TARGET, "function_not_found");
        assert_eq!(report().await.tts_revision, first.tts_revision);
        world.bus.answer(SPEECH_TARGET, json!({}));
        assert_eq!(
            report().await.chat_router_provider,
            first.chat_router_provider
        );
        world.bus.fail_with_code(SPEECH_TARGET, "timeout", "late");
        assert_eq!(
            report().await.chat_router_provider,
            first.chat_router_provider
        );
        for code in [
            "router/unknown_provider",
            "router/no_provider_for_model",
            "router/ambiguous_model",
            "router/invalid_request",
        ] {
            world.bus.fail_with_code(SPEECH_TARGET, code, "no target");
            let lost = report().await;
            assert!(lost.chat_router_provider.is_none(), "{code}");
            assert!(lost.chat_problem.is_some());
            assert!(speak::handle(&world.state, request()).await.is_err());
            world.bus.answer(SPEECH_TARGET, json!({"provider":"first"}));
            let restored = report().await;
            assert_eq!(restored.chat_router_provider, first.chat_router_provider);
            assert_ne!(restored.tts_revision, first.tts_revision);
        }
        world
            .bus
            .answer(SPEECH_TARGET, json!({"provider":"bad::id"}));
        assert!(report().await.chat_router_provider.is_none());
        assert_eq!(world.bus.asked("router::speak").len(), 1);
    }
}

// With no answer registered for the lookup, the bus returns function_not_found.
#[tokio::test]
async fn voice_chat_pins_the_reported_default_without_resolving_each_chunk() {
    for model in ["", "voice"] {
        let world = World::new(json!({
            "tts": { "backend": "router", "router": { "model": model } }
        }))
        .await;
        world.bus.answer(
            "router::provider::list",
            json!({
                "providers":[{"id":"second"}, {"id":"first"}]
            }),
        );
        let catalog = |provider: &str| {
            world.bus.answer(
                "router::models::list",
                json!({
                    "models":[{"provider":"second", "id":"non-default"},
                              {"provider":"absent", "id":"offline"},
                              {"provider":provider, "id":"voice"}]
                }),
            )
        };
        let report = async || {
            voice::functions::doctor::handle(&world.state, Default::default())
                .await
                .unwrap()
        };
        catalog("first");
        let first = report().await;
        assert_eq!(world.bus.asked(SPEECH_TARGET).len(), 1);
        assert_eq!(first.chat_router_provider.as_deref(), Some("first"));
        assert!(first.chat_problem.is_none());
        answer_chat_speech(&world.bus);
        let request = || speak::Request {
            text: "Example".into(),
            require_provider: true,
            if_router_provider: first.chat_router_provider.clone(),
            if_instance: Some(first.worker_instance.clone()),
            if_tts_revision: Some(first.tts_revision),
            ..Default::default()
        };
        let refused = speak::Request {
            agreed: Some(vec!["second".into()]),
            ..request()
        };
        assert!(speak::handle(&world.state, refused).await.is_err());
        let looks = world.bus.asked("router::provider::list").len();
        let before = world.bus.asked("router::models::list").len();
        for provider in ["first", "second"] {
            catalog(provider);
            speak::handle(&world.state, request()).await.unwrap();
        }
        assert_eq!(world.bus.asked("router::models::list").len(), before);
        assert_eq!(world.bus.asked(SPEECH_TARGET).len(), 1);
        let sent = world.bus.asked("router::speak");
        assert_eq!(sent.len(), 2);
        assert_eq!(world.bus.asked("router::provider::list").len(), looks);
        for payload in sent {
            assert_eq!(payload["provider"], "first");
            if model.is_empty() {
                assert!(payload["model"].is_null());
            } else {
                assert_eq!(payload["model"], "voice");
            }
        }
        assert_eq!(
            report().await.chat_router_provider.as_deref(),
            Some("second")
        );
        assert!(speak::handle(&world.state, request()).await.is_err());
        world
            .bus
            .answer("router::models::list", json!({"models":[]}));
        assert!(report().await.chat_problem.is_some());
        catalog("first");
        let again = report().await;
        assert_eq!(again.chat_router_provider, first.chat_router_provider);
        assert_ne!(again.tts_revision, first.tts_revision);
        assert!(speak::handle(&world.state, request()).await.is_err());
        assert_eq!(world.bus.asked("router::speak").len(), 2);
    }
}

#[tokio::test]
async fn a_failed_doctor_lookup_keeps_the_chat_provider_only_for_the_same_route() {
    for model in ["", "voice"] {
        let world = World::new(json!({
            "tts": { "backend": "router", "router": { "model": model } }
        }))
        .await;
        let report = async || {
            voice::functions::doctor::handle(&world.state, Default::default())
                .await
                .unwrap()
        };
        let models = "router::models::list";
        let providers = "router::provider::list";
        world.bus.fail(models, "unavailable");
        assert!(report().await.chat_router_provider.is_none());

        let catalog = json!({"models":[{"provider":"first","id":"voice"}]});
        world.bus.answer(models, catalog.clone());
        world
            .bus
            .answer(providers, json!({"providers":[{"id":"first"}]}));
        let first = report().await;
        assert_eq!(first.chat_router_provider.as_deref(), Some("first"));
        answer_chat_speech(&world.bus);
        let request = || speak::Request {
            text: "Example".into(),
            require_provider: true,
            if_router_provider: first.chat_router_provider.clone(),
            if_instance: Some(first.worker_instance.clone()),
            if_tts_revision: Some(first.tts_revision),
            ..Default::default()
        };
        let unchanged = async || {
            let next = report().await;
            assert_eq!(next.tts_revision, first.tts_revision);
            assert_eq!(next.chat_router_provider, first.chat_router_provider);
            assert!(next.chat_problem.is_none());
        };
        world.bus.fail(models, "unavailable");
        unchanged().await;
        world.bus.answer(models, json!({}));
        unchanged().await;
        if model.is_empty() {
            world.bus.answer(models, catalog);
            world.bus.fail(providers, "unavailable");
            unchanged().await;
            world.bus.answer(providers, json!({}));
            unchanged().await;
        }
        speak::handle(&world.state, request()).await.unwrap();
        let sent = world.bus.asked("router::speak");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["provider"], "first");

        if model.is_empty() {
            world.bus.answer(providers, json!({"providers":[]}));
            let removed = report().await;
            assert!(removed.chat_router_provider.is_none());
            assert_ne!(removed.tts_revision, first.tts_revision);
        } else {
            // A failed lookup after a settings change cannot authorize the old provider.
            let next = WorkerConfig::from_json(&json!({
                "tts": { "backend": "router", "router": { "model": "other" } }
            }))
            .unwrap();
            voice::configuration::apply_config(&world.state.cfg, next).await;
        }
        world.bus.fail(models, "still unavailable");
        assert!(report().await.chat_router_provider.is_none());
        assert!(speak::handle(&world.state, request()).await.is_err());
        assert_eq!(world.bus.asked("router::speak").len(), 1);
    }
}

#[tokio::test]
async fn voice_chat_never_guesses_between_owners_of_a_bare_model() {
    let world = World::new(json!({
        "tts": { "backend": "router", "router": { "model": "shared" } }
    }))
    .await;
    world.bus.answer(
        "router::models::list",
        json!({
            "models":[{"provider":"second","id":"shared"},{"provider":"first","id":"shared"}]
        }),
    );
    let report = voice::functions::doctor::handle(&world.state, Default::default())
        .await
        .unwrap();
    assert!(report.chat_router_provider.is_none());
    assert!(report.chat_problem.is_some());
    let guessed = speak::Request {
        text: "Example".into(),
        require_provider: true,
        if_router_provider: Some("first".into()),
        ..Default::default()
    };
    assert!(speak::handle(&world.state, guessed).await.is_err());
    assert!(world.bus.asked("router::speak").is_empty());
}

#[tokio::test]
async fn voice_chat_reports_the_explicit_provider_only_when_the_default_can_read() {
    let world = World::new(json!({
        "tts": {"backend": "router", "router": {"model": "explicit::voice"}}
    }))
    .await;
    let report = async || {
        voice::functions::doctor::handle(&world.state, Default::default())
            .await
            .unwrap()
    };
    for models in [json!([]), json!([{"provider":"other","id":"voice"}])] {
        world
            .bus
            .answer("router::models::list", json!({"models":models}));
        let choice = report().await;
        assert_eq!(choice.chat_router_provider.as_deref(), Some("explicit"));
        assert!(choice.chat_problem.is_none());
        let _ = speak::handle(
            &world.state,
            speak::Request {
                text: "Example".into(),
                require_provider: true,
                if_router_provider: choice.chat_router_provider,
                if_instance: Some(choice.worker_instance),
                if_tts_revision: Some(choice.tts_revision),
                ..Default::default()
            },
        )
        .await;
    }
    let sent = world.bus.asked("router::speak");
    assert_eq!(sent.len(), 2);
    for call in sent {
        assert_eq!(call["provider"], "explicit");
        assert_eq!(call["model"], "explicit::voice");
    }
    Arc::make_mut(&mut *world.state.cfg.write().await).speech = serde_json::from_value(json!({
        "languages": {"en":{"speak":"only"}},
        "presets": {"only":{"chain":[{"model":"preset::voice"}]}}
    }))
    .unwrap();
    assert!(report().await.chat_router_provider.is_none());
    assert!(world.bus.asked(SPEECH_TARGET).is_empty());
}

const MIRA: &str = "Demo0Voice0Id0000001";

/// Reads with ElevenLabs, whose worker knows two countries.
async fn reads_with_accents() -> World {
    let world = World::new(
        json!({ "max_sessions": 3, "tts": { "backend": "router", "chosen": true,
        "router": { "model": "elevenlabs::eleven_v3", "voice": MIRA } } }),
    )
    .await;
    world.eleven(true);
    let functions = ["speak", "voices", "accents"]
        .map(|name| json!({ "function_id": format!("provider::elevenlabs::{name}") }));
    let models = ["eleven_multilingual_v2", "eleven_v3"]
        .map(|id| json!({ "id": id, "provider": "elevenlabs", "speech": { "modality": "tts" } }));
    let bus = &world.bus;
    bus.answer("engine::functions::list", json!({ "functions": functions }));
    bus.answer("router::models::list", json!({ "models": models }));
    bus.answer(ACCENTS, accents());
    let sound = base64::engine::general_purpose::STANDARD.encode(SOUND);
    bus.answer(
        "router::speak",
        json!({ "audio_base64": sound, "mime": "audio/mpeg", "model": "eleven_v3",
                "provider": "elevenlabs" }),
    );
    world
}

const ACCENTS: &str = "provider::elevenlabs::accents";
const WORKERS: &str = "engine::on-workers-changed";

fn accents() -> Value {
    json!({ "told": ["eleven_v3"], "accents": [
        { "tag": "pt-BR", "words": "Brazilian Portuguese" },
        { "tag": "pt-PT", "words": "European Portuguese" } ] })
}

impl World {
    /// The settings are what this worker goes by, as when the engine tells it.
    async fn takes_them_up(&self) {
        *self.state.cfg.write().await = Arc::new(WorkerConfig::from_json(&self.kept()).unwrap());
    }

    /// Reads, and answers which language and which country the router got.
    async fn reads(&self, language: Option<&str>) -> (Value, Value) {
        let text = json!({ "text": "O pedido saiu.", "language": language });
        let text = serde_json::from_value(text).unwrap();
        speak::handle(&self.state, text).await.expect("read");
        let asked = self.bus.asked("router::speak").pop().unwrap();
        (asked["language"].clone(), asked["settings"].clone())
    }
}

#[tokio::test]
async fn a_country_is_chosen_alone_or_with_who_reads() {
    let world = reads_with_accents().await;
    let reading = world.list().await["reading"].clone();
    assert_eq!(reading["accents"], json!([]));
    let service = option(&reading, ELEVEN);
    assert_eq!(service["accents"], true);
    assert_eq!(service["countries"], json!(["pt-BR", "pt-PT"]));
    let models = service["models"].as_array().unwrap();
    let who: Vec<_> = models.iter().map(|m| (&m["id"], &m["accent"])).collect();
    assert_eq!(
        json!(who),
        json!([["eleven_multilingual_v2", "voice"], ["eleven_v3", "asked"]])
    );
    // Nothing is read there, so a country would do nothing.
    assert_eq!(option(&reading, "off").get("accents"), None);

    let before = world.kept();
    let set = world.set(json!({ "for": "reading", "accents": ["pt_br"] }));
    let set = set.await.unwrap();
    assert_eq!(set["applied"], true);
    assert_eq!(set["reading"]["accents"], json!(["pt-BR"]));
    assert_eq!(set["reading"]["chosen"], ELEVEN);
    let mut wanted = before.clone();
    wanted["tts"]["accents"] = json!(["pt-BR"]);
    assert_eq!(world.kept(), wanted, "nothing else was written");
    assert_eq!(world.events().len(), 1, "another screen hears of it");
    assert_eq!(world.events()[0].0, "options");

    // Refused, and nothing is written.
    for request in [
        json!({ "for": "reading", "accents": ["pt"] }),
        json!({ "for": "reading", "accents": ["pt-BR", "pt-PT"] }),
        json!({ "for": "listening", "accents": ["pt-PT"] }),
        json!({ "for": "reading", "accents": ["pt-PT"], "model": "eleven_v3" }),
        json!({ "for": "reading", "summary": { "model": "small-1" } }),
        json!({ "for": "reading", "summary": { "model": "demoai::${SECRET}" } }),
        json!({ "for": "reading", "option": ELEVEN, "voice": "${SECRET}" }),
        json!({ "for": "reading", "option": ELEVEN, "model": "${SECRET}" }),
        json!({ "for": "reading", "summary": { "instructions": "Say ${SECRET}" } }),
    ] {
        let read = serde_json::from_value(request.clone()).unwrap();
        let refused = choices::set(&world.state, read).await;
        assert!(refused.is_err(), "{request}");
        assert_eq!(world.kept(), wanted, "{request}");
    }

    // With a choice, both or none.
    let both = json!({ "for": "reading", "option": ELEVEN, "model": "eleven_multilingual_v2",
                       "voice": MIRA, "accents": ["pt-PT"], "summary": { "on": true } });
    world.set(both).await.unwrap();
    let kept = world.kept();
    assert_eq!(kept["tts"]["accents"], json!(["pt-PT"]));
    assert_eq!(kept["tts"]["summary"]["enabled"], true);
    assert_eq!(
        kept["tts"]["router"]["model"],
        "elevenlabs::eleven_multilingual_v2"
    );
    let gone = json!({ "for": "reading", "option": "service:nobody", "accents": ["pt-BR"] });
    let gone = serde_json::from_value(gone).unwrap();
    assert!(choices::set(&world.state, gone).await.is_err());
    assert_eq!(world.kept(), kept);

    // Emptied, no trace of it stays: an older worker refuses the names.
    let none = json!({ "for": "reading", "accents": [], "summary": { "on": false } });
    world.set(none).await.unwrap();
    let tts = world.kept()["tts"].clone();
    assert_eq!((tts.get("accents"), tts.get("summary")), (None, None));
}

#[tokio::test]
async fn only_a_country_that_was_chosen_is_asked_for() {
    let world = reads_with_accents().await;
    let brazil = json!({ "accent": "pt-BR" });
    let bus = &world.bus;
    // The older apps always say `pt-BR`, and nobody chose it.
    assert_eq!(
        world.reads(Some("pt-BR")).await,
        (json!("pt-BR"), Value::Null)
    );
    assert_eq!(bus.asked(ACCENTS).len(), 0);

    let choice = json!({ "for": "reading", "accents": ["pt-BR"] });
    world.set(choice).await.unwrap();
    world.takes_them_up().await;
    let drawn = bus.asked(ACCENTS).len();
    for language in ["pt", "pt-PT", "pt-BR", "PT_pt"] {
        let read = world.reads(Some(language)).await;
        assert_eq!(read, (json!("pt-BR"), brazil.clone()), "{language}");
    }
    assert_eq!(bus.asked(ACCENTS).len(), drawn + 1, "asked once for all");
    for language in [Some("en"), Some("en-GB"), Some("ptx"), None] {
        let (said, settings) = world.reads(language).await;
        assert_eq!((said, settings), (json!(language), Value::Null));
    }

    // An older provider takes its place. It refuses a setting it doesn't know.
    let (steps, desk) = (world.state.steps.clone(), world.state.desk.clone());
    functions::follow_who_comes_and_leaves(&world.state.iii, steps, desk);
    soon("the watch", || bus.observers_of(WORKERS) == 2).await;
    let changes = |event: &str| json!({ "event": event, "worker_id": "c-elevenlabs" });
    bus.is_gone(ACCENTS);
    bus.happened(WORKERS, changes("worker_disconnected")).await;
    let read = world.reads(Some("pt")).await;
    assert_eq!(read, (json!("pt-BR"), Value::Null));
    // And the new one comes back.
    bus.answer(ACCENTS, accents());
    bus.happened(WORKERS, changes("worker_metadata_updated"))
        .await;
    assert_eq!(world.reads(Some("pt")).await, (json!("pt-BR"), brazil));
    // A model that would read the tag aloud.
    let mut settings = world.kept();
    settings["tts"]["router"]["model"] = json!("elevenlabs::eleven_multilingual_v2");
    world.wrote(settings).await;
    let read = world.reads(Some("pt")).await;
    assert_eq!(read, (json!("pt-BR"), Value::Null));
}

#[tokio::test]
async fn a_sample_is_of_the_country_it_was_asked_for() {
    let world = reads_with_accents().await;
    let heard = async |language: Option<&str>| {
        let request = json!({ "option": ELEVEN, "voice": MIRA, "model": "eleven_v3",
                              "language": language });
        let request = serde_json::from_value(request).unwrap();
        voices::sample(&world.state, request).await.unwrap();
        world.bus.asked("router::speak").pop().unwrap()["settings"]["accent"].clone()
    };
    assert_eq!(heard(Some("pt")).await, Value::Null);
    assert_eq!(heard(Some("pt-PT")).await, "pt-PT");
    let choice = json!({ "for": "reading", "accents": ["pt-BR"] });
    world.set(choice).await.unwrap();
    world.takes_them_up().await;
    assert_eq!(heard(Some("pt")).await, "pt-BR");
    assert_eq!(
        heard(Some("pt-PT")).await,
        "pt-PT",
        "the word is the caller's"
    );
}

#[tokio::test]
async fn the_voices_from_the_country_come_first_and_say_so() {
    let world = reads_with_accents().await;
    let voice = |name: &str, own: bool, languages: Value| {
        json!({ "provider": "elevenlabs", "id": format!("Demo0Voice0Id{name}"), "name": name,
                "languages": languages, "own": own })
    };
    // As the provider sends them, where a voice is from first.
    let voices = json!({ "voices": [
        voice("Milo", false, json!(["en-US", "pt-BR"])),
        voice("Lia", false, json!(["pt-PT"])),
        voice("Bento", false, json!(["pt-BR", "en-US"])),
        voice("Mira", true, json!(["pt"])),
    ] });
    world.bus.answer("router::voices::list", voices);
    let listed = async |language: &str| {
        let request = json!({ "option": ELEVEN, "language": language });
        let request = serde_json::from_value(request).unwrap();
        let listed = voices::list(&world.state, request).await.unwrap().voices;
        json!(
            listed
                .iter()
                .map(|it| (&it.name, &it.from))
                .collect::<Vec<_>>()
        )
    };
    let (bento, mira) = (json!(["Bento", "pt-BR"]), json!(["Mira", null]));
    let (milo, lia) = (json!(["Milo", "en-US"]), json!(["Lia", "pt-PT"]));
    assert_eq!(listed("pt-BR").await, json!([bento, mira, milo, lia]));
    assert_eq!(listed("pt-PT").await, json!([lia, mira, milo, bento]));
    assert_eq!(listed("pt").await, json!([mira, milo, lia, bento]));

    // An older provider lists the languages in no order: two countries say
    // nothing of where the voice is from.
    world.bus.fail(ACCENTS, "nobody");
    let (bento, milo) = (json!(["Bento", null]), json!(["Milo", null]));
    assert_eq!(listed("pt-PT").await, json!([lia, mira, milo, bento]));
}

/// The country that was chosen doesn't go for ten minutes because a provider was
/// slow once.
#[tokio::test]
async fn a_provider_that_did_not_answer_is_asked_again() {
    let world = reads_with_accents().await;
    let choice = json!({ "for": "reading", "accents": ["pt-BR"] });
    world.set(choice).await.unwrap();
    world.takes_them_up().await;
    let bus = &world.bus;

    bus.slows(ACCENTS, Duration::from_secs(3));
    let read = world.reads(Some("pt")).await;
    assert_eq!(read, (json!("pt-BR"), Value::Null), "nobody knows yet");
    bus.slows(ACCENTS, Duration::ZERO);
    bus.fail(ACCENTS, "busy");
    let read = world.reads(Some("pt")).await;
    assert_eq!(read, (json!("pt-BR"), Value::Null));
    bus.answer(ACCENTS, accents());
    let read = world.reads(Some("pt")).await;
    assert_eq!(read, (json!("pt-BR"), json!({ "accent": "pt-BR" })));
}

/// It was on its way when the provider gave its place to an older one.
#[tokio::test]
async fn what_a_provider_said_before_it_left_is_not_kept() {
    let world = reads_with_accents().await;
    let choice = json!({ "for": "reading", "accents": ["pt-BR"] });
    world.set(choice).await.unwrap();
    world.takes_them_up().await;
    let (steps, desk) = (world.state.steps.clone(), world.state.desk.clone());
    functions::follow_who_comes_and_leaves(&world.state.iii, steps, desk);
    let bus = &world.bus;
    soon("the watch", || bus.observers_of(WORKERS) == 2).await;

    let before = bus.asked(ACCENTS).len();
    bus.slows(ACCENTS, Duration::from_millis(800));
    let replaced = async {
        soon("the question", || bus.asked(ACCENTS).len() > before).await;
        bus.is_gone(ACCENTS);
        let left = json!({ "event": "worker_disconnected", "worker_id": "c-elevenlabs" });
        bus.happened(WORKERS, left).await;
    };
    // Neither that sentence nor the next one goes by it.
    let (read, ()) = tokio::join!(world.reads(Some("pt")), replaced);
    assert_eq!(read, (json!("pt-BR"), Value::Null));
    bus.slows(ACCENTS, Duration::ZERO);
    let read = world.reads(Some("pt")).await;
    assert_eq!(read, (json!("pt-BR"), Value::Null));
}

const REPORT: &str = "I changed `src/sync/retry.ts`: six tries became **five**, and the order waits \
    for a person after that. All the tests of the shop passed, in https://ci.example.com/runs/998877. \
    The notes are in ~/notes/retry.md, with the numbers of both weeks beside each other. Shall I \
    publish it now, or wait until Mira has read it?";

async fn summarizes(settings: Value) -> World {
    let world = World::new(json!({ "tts": { "summary": settings } })).await;
    world.bus.answer(
        "router::provider::list",
        json!({ "providers": [{ "id": "demoai", "display_name": "Demo AI", "configured": true,
            "available": true, "default_model": "small-1", "locality": "remote" }] }),
    );
    world.says("demoai", "Six tries became five. Shall I publish it now?");
    world
}

impl World {
    fn says(&self, provider: &str, text: &str) {
        self.bus.answer(
            "router::complete",
            json!({ "message": { "stop_reason": "end", "provider": provider, "model": "small-1",
                                 "content": [{ "type": "text", "text": text }] } }),
        );
    }

    async fn summary(&self, who: Option<&str>, text: &str, agreed: Value) -> Value {
        let mut request = json!({ "text": text, "language": "en", "agreed": agreed });
        if agreed.is_null() {
            request.as_object_mut().unwrap().remove("agreed");
        }
        let request = serde_json::from_value(request).unwrap();
        let answer = called_by(who, speech_summarize::handle(&self.state, request)).await;
        serde_json::to_value(answer.expect("never an error")).unwrap()
    }
}

#[tokio::test]
async fn the_one_who_was_chosen_summarizes_and_nobody_in_its_place() {
    let on =
        json!({ "enabled": true, "model": "demoai::small-1", "instructions": "One sentence." });
    let world = summarizes(on).await;
    let phone = Some("ide-1");
    world.bus.answer(
        "engine::workers::info",
        json!({ "worker": { "id": "c-ide-1", "function_count": 0 }, "functions": [] }),
    );
    let sent = || world.bus.asked("router::complete");
    // Not without a yes, and the message is there to be read.
    let no_yes = [Value::Null, json!([]), json!(["elevenlabs"])];
    for agreed in no_yes.clone() {
        let answer = world.summary(phone, REPORT, agreed).await;
        assert_eq!(
            (&answer["text"], &answer["why"]),
            (&json!(REPORT), &json!("not_agreed"))
        );
        assert_eq!(answer["problem"]["code"], "not_agreed");
        assert_eq!(answer["problem"]["service"]["id"], "demoai");
        assert_eq!(answer["problem"]["ways_out"], json!(["agree"]));
    }
    assert_eq!(sent().len(), 0);

    let answer = world.summary(phone, REPORT, json!(["demoai"])).await;
    assert_eq!(
        answer,
        json!({ "text": "Six tries became five. Shall I publish it now?",
        "summarized": true, "model": "demoai::small-1",
        "provider": { "id": "demoai", "name": "Demo AI" } })
    );
    let asked = sent().pop().unwrap();
    assert_eq!(
        (&asked["provider"], &asked["model"]),
        (&json!("demoai"), &json!("demoai::small-1"))
    );
    assert_eq!(asked["system_prompt"], "One sentence.", "theirs, whole");
    assert!(
        asked["messages"].to_string().contains("998877"),
        "the whole message"
    );
    assert_eq!(
        asked.get("tools").filter(|tools| **tools != json!([])),
        None
    );
    // Asked again, it costs nothing.
    assert_eq!(
        world.summary(phone, REPORT, json!(["demoai"])).await,
        answer
    );
    // And it goes to nobody who could not have asked for it.
    for agreed in no_yes {
        let answer = world.summary(phone, REPORT, agreed).await;
        assert_eq!(
            (&answer["text"], &answer["why"]),
            (&json!(REPORT), &json!("not_agreed"))
        );
    }
    world.state.steps.left("c-fp");
    let answer = world.summary(Some("fp"), REPORT, json!(["demoai"])).await;
    assert_eq!(
        (&answer["text"], &answer["why"]),
        (&json!(REPORT), &json!("stays_on_engine"))
    );
    assert_eq!(sent().len(), 1);

    // What fails leaves the message as it came. Each is another message, as the
    // summary of the first is kept.
    let bus = &world.bus;
    let mut tried = 0;
    for (why, answers) in [
        ("failed", ("someone-else", "Shorter.")),
        ("empty", ("demoai", " \n")),
        ("longer", ("demoai", &*REPORT.repeat(2))),
    ] {
        tried += 1;
        world.says(answers.0, answers.1);
        let text = format!("{REPORT} {tried}");
        let answer = world.summary(phone, &text, json!(["demoai"])).await;
        assert_eq!(
            (&answer["text"], &answer["why"]),
            (&json!(text), &json!(why))
        );
        assert_eq!(answer["summarized"], false);
        assert_eq!(sent().len(), 1 + tried, "tried once");
    }
    bus.fail("router::complete", "provider error: six tries became five");
    let text = format!("{REPORT} again");
    let answer = world.summary(phone, &text, json!(["demoai"])).await;
    assert_eq!(
        (&answer["text"], &answer["why"]),
        (&json!(text), &json!("failed"))
    );
    // Another one is there with the same name of a model, and gets nothing.
    let gone = json!({ "tts": { "summary": { "enabled": true, "model": "gone::small-1" } } });
    world.wrote(gone).await;
    let answer = world
        .summary(phone, REPORT, json!(["demoai", "gone"]))
        .await;
    assert_eq!(
        (&answer["text"], &answer["why"]),
        (&json!(REPORT), &json!("failed"))
    );
    for asked in sent().iter().skip(5) {
        assert_eq!(asked["provider"], "gone");
    }
}

#[tokio::test]
async fn a_model_that_takes_long_does_not_hold_the_message() {
    let settings = json!({ "enabled": true, "model": "demoai::small-1", "timeout_ms": 1_000 });
    // The model itself, and a router that does not even say who there is.
    for slow in ["router::complete", "router::provider::list"] {
        let world = summarizes(settings.clone()).await;
        world.bus.slows(slow, Duration::from_secs(20));
        let began = std::time::Instant::now();
        let answer = world.summary(None, REPORT, json!(["demoai"])).await;
        assert_eq!(
            (&answer["text"], &answer["why"]),
            (&json!(REPORT), &json!("timed_out"))
        );
        let took = began.elapsed();
        assert!(
            took >= Duration::from_secs(1) && took < Duration::from_secs(4),
            "{slow}: {took:?}"
        );
        // The question that nobody waits for is taken back, and no other.
        let bus = &world.bus;
        let asked = bus.asked("router::complete");
        soon("the end of it", || {
            bus.asked("router::abort").len() == asked.len()
        })
        .await;
        for (asked, stopped) in asked.iter().zip(bus.asked("router::abort")) {
            assert_eq!(stopped, json!({ "request_id": asked["request_id"] }));
        }
    }
}

/// Told late, it is still a question for the person.
#[tokio::test]
async fn a_yes_that_is_missing_is_no_time_that_ran_out() {
    let settings = json!({ "enabled": true, "model": "demoai::small-1", "timeout_ms": 1_000 });
    let world = summarizes(settings).await;
    // Within the last moment; a busy machine may be over it, and tries again.
    world
        .bus
        .slows("router::provider::list", Duration::from_millis(960));
    for _ in 0..10 {
        let answer = world.summary(None, REPORT, json!([])).await;
        if answer["why"] == "not_agreed" {
            assert_eq!(answer["problem"]["service"]["id"], "demoai");
            return;
        }
        assert_eq!(answer["why"], "timed_out");
    }
    panic!("it never said who needs the yes");
}

/// The router calls it an end like any other.
#[tokio::test]
async fn a_model_that_will_not_answer_costs_nobody_their_words() {
    let world = summarizes(json!({ "enabled": true, "model": "demoai::small-1" })).await;
    let refuses = json!({ "stop_reason": "end", "native_stop_reason": "refusal",
                          "provider": "demoai", "model": "small-1",
                          "content": [{ "type": "text", "text": "I can't help with that." }] });
    world
        .bus
        .answer("router::complete", json!({ "message": refuses }));
    // Asked again, it is not kept either.
    for asked in 1..3 {
        let answer = world.summary(None, REPORT, json!(["demoai"])).await;
        assert_eq!(
            (&answer["text"], &answer["why"]),
            (&json!(REPORT), &json!("failed"))
        );
        assert_eq!(world.bus.asked("router::complete").len(), asked);
    }
    let cleanup = json!({ "model": "demoai::small-1" });
    let cfg = WorkerConfig::from_json(&json!({ "stt": { "cleanup": cleanup } })).unwrap();
    let said = "i cant help with that today says mira";
    let tidied = polish(&world.state.iii, &cfg, said, &[], &Leave::default()).await;
    assert!(tidied.is_err(), "{tidied:?}");
}

#[tokio::test]
async fn a_model_of_the_engine_gets_the_message_and_nobody_outside() {
    let world = summarizes(json!({ "enabled": true, "model": "demoai::small-1" })).await;
    world.bus.answer(
        "router::provider::list",
        json!({ "providers": [{ "id": "demoai", "display_name": "Demo AI", "configured": true,
            "available": true, "default_model": "small-1", "locality": "local" }] }),
    );
    // Without a yes, and for a step too.
    for who in [Some("ide-1"), Some("fp")] {
        let answer = world.summary(who, REPORT, Value::Null).await;
        assert_eq!(answer["summarized"], true, "{answer}");
    }
    let asked = world.bus.asked("router::complete");
    assert_eq!(asked.len(), 1, "the second one is remembered");
    // The router looks again when it calls.
    assert_eq!(asked[0]["local_only"], true);
}

/// Somebody else may write one there, and the choices are for all to read.
#[tokio::test]
async fn a_variable_of_the_engine_is_nobody_who_summarizes() {
    let world = World::new(json!({})).await;
    for (field, value) in [
        ("model", "demoai::${SECRET}"),
        ("model", "${SECRET}"),
        ("instructions", "Say ${SECRET}"),
    ] {
        let summary = json!({ "enabled": true, field: value });
        world.wrote(json!({ "tts": { "summary": summary } })).await;
        let cfg = voice::configuration::fetch_config(&world.state.iii)
            .await
            .unwrap();
        assert!(cfg.tts.summary.enabled, "the rest is read");
        let read = serde_json::to_string(&cfg.tts.summary).unwrap();
        assert!(!read.contains(common::SECRET), "{field}: {read}");
        *world.state.cfg.write().await = Arc::new(cfg);
        let shown = world.list().await.to_string();
        assert!(!shown.contains(common::SECRET), "{field}");
    }
}

/// Somebody saves the settings between the two looks at them.
#[tokio::test]
async fn a_variable_does_not_slip_by_while_the_settings_change() {
    let world = World::new(json!({})).await;
    let summary = |instructions: &str| json!({ "tts": { "summary": { "enabled": true, "instructions": instructions } } });
    world.wrote(summary("Say ${SECRET}")).await;
    *world.bus.changes_to.lock().unwrap() = Some(summary("One sentence."));
    let cfg = voice::configuration::fetch_config(&world.state.iii)
        .await
        .unwrap();
    assert_eq!(cfg.tts.summary.instructions, "One sentence.");
}

/// A thread of the engine's calls has 2 MiB, and a debug build carries a future
/// on the stack at each step to where it is awaited.
#[tokio::test]
async fn what_is_awaited_is_small() {
    let world = World::new(json!({})).await;
    let state = &world.state;
    fn small<T>(name: &str, future: T) {
        let size = std::mem::size_of_val(&future);
        assert!(size < 16_384, "{name}: {size} bytes");
    }
    let set = json!({ "for": "reading", "accents": ["pt-BR"] });
    let remove = json!({ "option": ELEVEN });
    small("list", choices::list(state, Default::default()));
    small(
        "set",
        choices::set(state, serde_json::from_value(set).unwrap()),
    );
    small(
        "remove",
        choices::remove(state, serde_json::from_value(remove).unwrap()),
    );
    small("voices", voices::list(state, Default::default()));
    let text = || json!({ "text": "Done." });
    let speak = serde_json::from_value(text()).unwrap();
    small("speak", speak::handle(state, speak));
    let summarize = serde_json::from_value(text()).unwrap();
    small("summarize", speech_summarize::handle(state, summarize));
}

/// Turned off while a voice comes, it doesn't come back on with it.
#[tokio::test]
async fn what_was_said_last_of_how_messages_are_read_holds() {
    let settings = json!({ "tts": { "piper": { "command": "sh" } } });
    let (world, downloads) = World::downloading(settings).await;
    let option = json!({ "for": "reading", "option": "engine:piper", "download": true,
                         "voice": "piper-en-us-amy-medium", "accents": ["en-US"],
                         "summary": { "on": true, "model": "demoai::small-1",
                                      "instructions": "One sentence." } });
    let set = world.set(option).await.unwrap();
    assert_eq!(set["applied"], false);
    soon("the download", || !downloads.begun().is_empty()).await;
    // On and off again: nothing in the settings tells it from before.
    for on in [true, false] {
        let set = json!({ "for": "reading", "summary": { "on": on } });
        world.set(set).await.unwrap();
    }
    world
        .set(json!({ "for": "reading", "accents": ["en-GB"] }))
        .await
        .unwrap();
    // The settings page is another way to say it.
    let mut settings = world.kept();
    settings["tts"]["summary"]["instructions"] = json!("Two sentences.");
    world.wrote(settings).await;
    downloads.end(Ok(()));
    soon("the choice", || {
        let events = world.events();
        events.iter().any(|(state, _)| state == "chosen")
    })
    .await;
    let tts = &world.kept()["tts"];
    assert_eq!(tts["backend"], "piper");
    assert_eq!(tts["accents"], json!(["en-GB"]));
    let summary = &tts["summary"];
    assert_ne!(summary["enabled"], true);
    assert_eq!(summary["instructions"], "Two sentences.");
    assert_eq!(summary["model"], "demoai::small-1", "nobody changed it");
}

/// By when they came, whichever of them takes longer.
#[tokio::test]
async fn of_two_calls_at_once_the_later_one_holds() {
    let world = reads_with_accents().await;
    let look = Duration::from_millis(200);
    world.bus.slows("router::provider::list", look);
    let said = |country: &str, on: bool, model: &str| json!({ "for": "reading", "accents": [country], "summary": { "on": on, "model": model } });
    let with_who_reads = |mut set: Value| {
        set["option"] = json!(ELEVEN);
        set
    };
    let (first, last) = (
        said("pt-PT", true, "demoai::small-1"),
        said("pt-BR", false, "demoai::small-2"),
    );
    for (first, last) in [
        (with_who_reads(first.clone()), with_who_reads(last.clone())),
        (first.clone(), with_who_reads(last.clone())),
        (with_who_reads(first), last),
    ] {
        world.wrote(world.kept()).await;
        let (one, two) = tokio::join!(world.set(first.clone()), world.set(last.clone()));
        one.unwrap();
        let tts = world.kept()["tts"].clone();
        assert_eq!(tts["accents"], json!(["pt-BR"]), "{first} {last}");
        assert_ne!(tts["summary"]["enabled"], true, "{first} {last}");
        assert_eq!(tts["summary"]["model"], "demoai::small-2");
        let told = &two.unwrap()["reading"];
        assert_eq!(told["summary"]["model"], "demoai::small-2");
    }
}

#[tokio::test]
async fn a_choice_says_who_summarizes_from_now_on() {
    let world = reads_with_accents().await;
    let summary = json!({ "on": true, "model": "elevenlabs::small-1" });
    let set = json!({ "for": "reading", "option": ELEVEN, "summary": summary });
    let set = world.set(set).await.unwrap();
    let summary = &set["reading"]["summary"];
    assert_eq!(summary["model"], "elevenlabs::small-1");
    assert_eq!(summary["provider"]["id"], "elevenlabs");
    assert_eq!(&world.list().await["reading"]["summary"], summary);
}

#[tokio::test]
async fn nobody_is_asked_when_the_message_is_read_as_it_is() {
    let on = json!({ "enabled": true, "model": "demoai::small-1" });
    for (settings, text, why) in [
        (json!({ "model": "demoai::small-1" }), REPORT, "off"),
        (json!({ "enabled": true }), REPORT, "nobody"),
        (on.clone(), "All the tests passed.", "short"),
        // Long to write and short to say.
        (on, &*format!("Done.\n```\n{REPORT}\n```"), "short"),
    ] {
        let world = summarizes(settings).await;
        let answer = world.summary(None, text, Value::Null).await;
        assert_eq!(
            answer,
            json!({ "text": text, "summarized": false, "why": why })
        );
        assert_eq!(world.bus.asked("router::complete").len(), 0);
    }
}

#[tokio::test]
async fn a_step_sends_no_message_to_a_service() {
    let world = summarizes(json!({ "enabled": true, "model": "demoai::small-1" })).await;
    let answer = world.summary(Some("fp"), REPORT, Value::Null).await;
    assert_eq!(
        (&answer["text"], &answer["why"]),
        (&json!(REPORT), &json!("stays_on_engine"))
    );
    let mut asked = world.bus.asked("router::complete").into_iter();
    assert!(asked.all(|asked| asked["local_only"] == true));
}

/// As Sonnet 5.6 answers, whose catalogue says that it can do without.
#[tokio::test]
async fn a_model_that_must_think_is_asked_again_and_then_at_once() {
    const NO: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"\"thinking.type.disabled\" is not supported for this model."}}"#;
    let on = json!({ "enabled": true, "model": "demoai::thinker-1" });
    let world = summarizes(on).await;
    let refuses = |error: &str| {
        let message = json!({ "stop_reason": "error", "error_kind": "permanent", "content": [],
                              "error_message": error, "provider": "demoai", "model": "thinker-1" });
        world
            .bus
            .answer("router::complete", json!({ "message": message }));
    };
    let levels = || -> Vec<Value> {
        let asked = world.bus.asked("router::complete");
        asked
            .iter()
            .map(|asked| asked["thinking_level"].clone())
            .collect()
    };
    let yes = || json!(["demoai"]);
    // Another error is not asked again.
    refuses("Overloaded");
    let answer = world.summary(None, REPORT, yes()).await;
    assert_eq!(
        (&answer["why"], levels()),
        (&json!("failed"), vec![json!("off")])
    );
    // Refused both times: twice, and no more.
    refuses(NO);
    let answer = world.summary(None, REPORT, yes()).await;
    assert_eq!(
        (&answer["text"], &answer["why"]),
        (&json!(REPORT), &json!("failed"))
    );
    assert_eq!(levels()[1..], ["off", "low"]);

    let text = "Six tries became five.";
    let done = json!({ "stop_reason": "end", "provider": "demoai", "model": "thinker-1",
                       "content": [{ "type": "text", "text": text }] });
    world.bus.answer_when(
        "router::complete",
        ("thinking_level", "low"),
        json!({ "message": done }),
    );
    for (message, wanted) in [("one", vec!["off", "low"]), ("two", vec!["low"])] {
        let before = levels().len();
        let answer = world
            .summary(None, &format!("{REPORT} {message}"), yes())
            .await;
        assert_eq!(
            (&answer["text"], &answer["summarized"]),
            (&json!(text), &json!(true))
        );
        assert_eq!(levels()[before..], wanted, "{message}");
    }
    let asked = world.bus.asked("router::complete");
    let room = |at: usize| asked[at]["max_output_tokens"].as_u64().unwrap();
    assert!(room(asked.len() - 1) > room(0), "thinking counts in it");

    // The tidying of a dictation knows it too.
    let tidies = async |model: &str| {
        let cleanup = json!({ "model": model, "timeout_ms": 1_000 });
        let cfg = WorkerConfig::from_json(&json!({ "stt": { "cleanup": cleanup } })).unwrap();
        let (said, leave) = ("six tries became five", Leave::default());
        polish(&world.state.iii, &cfg, said, &[], &leave).await
    };
    let before = levels().len();
    assert_eq!(tidies("demoai::thinker-1").await.unwrap().text, text);
    assert_eq!(levels()[before..], ["low"]);
    // Both questions have the time of one.
    world
        .bus
        .slows("router::complete", Duration::from_millis(700));
    let late = tidies("demoai::thinker-2").await;
    assert!(late.is_err(), "{:?}", late.map(|it| it.text));
    assert_eq!(levels()[before + 1..], ["off", "low"]);
}
