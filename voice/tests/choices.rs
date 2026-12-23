//! Choosing who listens and who reads, against a loopback engine that plays
//! the configuration, the router, the secrets and a speech server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use futures::{SinkExt, StreamExt};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use voice::call::driver::Calls;
use voice::config::WorkerConfig;
use voice::engine::Engine;
use voice::events::{Emitter, EventDeliverer};
use voice::functions::{AppState, choices, voices};
use voice::problem::Problem;
use voice::session::Sessions;
use voice::store::Store;
use voice::tts::Speaker;

const KEY: &str = "sk-demo-key-of-nobody-0000000000000000";
const SOUND: &[u8] = b"RIFF of a sound that costs";

/// What the engine answers, and what it was asked.
struct Bus {
    configuration: Mutex<Value>,
    /// Answers by function; a function that is not here does not exist.
    answers: Mutex<HashMap<String, Value>>,
    asked: Mutex<Vec<(String, Value)>>,
}

impl Bus {
    fn answer(&self, function_id: &str, answer: Value) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(function_id.to_string(), answer);
    }

    fn asked(&self, function_id: &str) -> Vec<Value> {
        let asked = self.asked.lock().unwrap();
        let of = asked.iter().filter(|(id, _)| id == function_id);
        of.map(|(_, payload)| payload.clone()).collect()
    }

    fn reply(&self, function_id: &str, data: &Value) -> Result<Value, Value> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((function_id.to_string(), data.clone()));
        let mut configuration = self.configuration.lock().unwrap();
        match function_id {
            "configuration::get" => Ok(json!({ "value": *configuration })),
            "configuration::set" => {
                *configuration = data["value"].clone();
                Ok(json!({ "ok": true }))
            }
            _ => {
                let answers = self.answers.lock().unwrap();
                let answer = answers.get(function_id).cloned();
                answer.ok_or_else(|| json!({ "code": "function_not_found", "message": "nobody" }))
            }
        }
    }

    async fn serve(self: Arc<Self>, listener: TcpListener) {
        while let Ok((tcp, _)) = listener.accept().await {
            let bus = self.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                let hello = json!({ "type": "workerregistered", "worker_id": "voice-test" });
                let _ = ws.send(WsMessage::Text(hello.to_string().into())).await;
                while let Some(Ok(message)) = ws.next().await {
                    let WsMessage::Text(text) = message else {
                        continue;
                    };
                    let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                    if frame["type"] != "invokefunction" || !frame["invocation_id"].is_string() {
                        continue;
                    }
                    let function_id = frame["function_id"].as_str().unwrap_or_default();
                    let mut answer = json!({
                        "type": "invocationresult",
                        "invocation_id": frame["invocation_id"],
                        "function_id": function_id,
                    });
                    match bus.reply(function_id, &frame["data"]) {
                        Ok(result) => answer["result"] = result,
                        Err(error) => answer["error"] = error,
                    }
                    let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                }
            });
        }
    }
}

#[derive(Default)]
struct Heard(Mutex<Vec<Value>>);

#[async_trait]
impl EventDeliverer for Heard {
    fn is_observed(&self, _: &str) -> bool {
        true
    }

    async fn call(&self, function_id: &str, payload: Value) {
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

impl World {
    async fn new(settings: Value) -> Self {
        let models = tempfile::tempdir().unwrap();
        let mut configuration = settings;
        configuration["models_dir"] = json!(models.path());
        let bus = Arc::new(Bus {
            configuration: Mutex::new(configuration.clone()),
            answers: Mutex::default(),
            asked: Mutex::default(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(bus.clone().serve(listener));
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
