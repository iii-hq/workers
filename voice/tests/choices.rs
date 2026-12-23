//! Choosing who listens and who reads, against a loopback engine that plays
//! the configuration, the router, the secrets and a speech server.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use common::Bus;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use voice::call::driver::Calls;
use voice::config::WorkerConfig;
use voice::engine::Engine;
use voice::events::{Emitter, EventDeliverer};
use voice::functions::{AppState, choices, setup, voices};
use voice::problem::Problem;
use voice::session::Sessions;
use voice::store::Store;
use voice::tts::Speaker;

const KEY: &str = "sk-demo-key-of-nobody-0000000000000000";
const SOUND: &[u8] = b"RIFF of a sound that costs";

#[derive(Default)]
struct Heard(Mutex<Vec<Value>>);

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
            calls: Arc::new(Calls::default()),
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

    fn eleven(&self, configured: bool) {
        self.bus.answer(
            "router::provider::list",
            json!({ "providers": [{
                "id": "elevenlabs", "display_name": "ElevenLabs", "configured": configured,
                "available": true, "locality": "remote", "credential_env_var": "ELEVENLABS_API_KEY" }] }),
        );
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

    async fn set(&self, request: Value) -> Result<Value, Problem> {
        let request = serde_json::from_value(request).unwrap();
        match choices::set(&self.state, request).await {
            Ok(answer) => Ok(serde_json::to_value(answer).unwrap()),
            Err(error) => Err(Problem::of(&error).unwrap_or_else(|| panic!("{error}"))),
        }
    }

    fn kept(&self) -> Value {
        self.bus.configuration.lock().unwrap().clone()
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
async fn a_service_goes_from_a_missing_key_to_a_voice_that_reads() {
    let world = World::new(json!({ "max_sessions": 3 })).await;
    // Nothing on the engine but this worker.
    let list = world.list().await;
    assert_eq!(list["listening"]["chosen"], Value::Null);
    let first = option(&list["reading"], "service:elevenlabs");
    assert_eq!(first["needs"][0]["kind"], "worker");
    let refused = world
        .set(json!({ "for": "reading", "option": "service:elevenlabs" }))
        .await;
    assert_eq!(refused.unwrap_err().code, "worker_missing");

    // The worker came, and says what it needs by itself.
    world.eleven(false);
    let list = world.list().await;
    let service = option(&list["reading"], "service:elevenlabs");
    assert_eq!(
        service["needs"],
        json!([{ "kind": "key", "provider": "elevenlabs",
        "key_name": "ELEVENLABS_API_KEY", "says": "Add your ElevenLabs key." }])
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

    world.bus.answer(
        "engine::functions::list",
        json!({ "functions": [
            { "function_id": "provider::elevenlabs::transcribe" },
            { "function_id": "provider::elevenlabs::transcribe_live" } ] }),
    );
    world.bus.answer(
        "router::models::list",
        json!({ "models": [{ "id": "scribe_v3", "provider": "elevenlabs",
                             "speech": { "modality": "stt", "streaming": true } }] }),
    );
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
    let request = voices::SampleRequest {
        option: "address".into(),
        voice: "mira".into(),
        model: Some("kokoro-82m".into()),
        language: Some("pt-BR".into()),
        address: Some(address.clone()),
        key_ref: Some(reference.into()),
    };
    let heard = voices::sample(&world.state, request).await.unwrap();
    let sound = base64::engine::general_purpose::STANDARD.encode(SOUND);
    assert_eq!(heard.audio_base64, sound);
    let spoken = asked.lock().unwrap().last().unwrap().clone();
    for part in ["\"voice\":\"mira\"", "\"model\":\"kokoro-82m\"", "Olá!"] {
        assert!(spoken.contains(part), "{spoken}");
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
    let request = setup::Request {
        pcm16_base64: base64::engine::general_purpose::STANDARD.encode(loud),
        download: false,
    };
    let refused = setup::detect_language(&world.state, request).await;
    let refused = refused.expect_err("it has no model");
    let problem = Problem::of(&refused).unwrap_or_else(|| panic!("{refused}"));
    assert_eq!(problem.code, "model_missing");
    assert_eq!(
        problem.message,
        "Finding out your language takes Whisper tiny (multilingual), a download of 78 MB."
    );
}
