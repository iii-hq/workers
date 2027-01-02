//! Set III_DIRECTORY_BIN and LLM_ROUTER_BIN to the workers built with phrases
//! and terms. The shared fixture finds iii and State.
#[path = "../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;

use std::ffi::OsStr;
use std::fs::{self, File};
use std::process::{Child, Command};
use std::time::Duration;

use base64::Engine as _;
use engine_fixture::{Engine, test_init_options};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

const EXCLUDED: &str = "Velvet Comet";
const FILE: &str = "unfold the moonchart";
const FIRST: &str = "weave the starloom";
const NEXT: &str = "turn the cloudwheel";
const REPLACED: &str = "lift the cloudbell";
const MUTED: &str = "stow the rainboat";
const REFUSED: &str = "catch the windfish!";

struct Worker(Child);

impl Worker {
    fn start(binary: &OsStr, engine: &Engine, name: &str, seed: Value) -> Self {
        let config = engine.dir.join(format!("{name}.yaml"));
        fs::write(&config, seed.to_string()).unwrap();
        let log = File::create(engine.dir.join(format!("{name}.log"))).unwrap();
        Self(
            Command::new(binary)
                .args(["--url", &engine.url, "--config"])
                .arg(config)
                .current_dir(&engine.dir)
                .env("HOME", &engine.dir)
                .env("III_URL", &engine.url)
                .env("III_ENGINE_WS_URL", &engine.url)
                .env("OTEL_ENABLED", "false")
                .env("RUST_LOG", "info")
                .env_remove("III_CONFIG_NAME")
                .env_remove("III_COMPOSE_DIR")
                .env_remove("III_COMPOSE_NAMESPACE")
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap_or_else(|e| panic!("starting {binary:?}: {e}")),
        )
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        timeout_ms: Some(20_000),
        ..CallRequest::new(id, payload)
    })
    .await
    .unwrap_or_else(|e| panic!("{id}: {e}"))
}

async fn ready(iii: &IIIClient, id: &str) {
    timeout(Duration::from_secs(30), async {
        loop {
            let reply = call(iii, "engine::functions::info", json!({"function_ids":[id]})).await;
            let found = &reply["functions"][0];
            if found["function_id"] == id && found.get("error").is_none() {
                return;
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{id} never registered"));
}

fn skills(engine: &Engine) -> Value {
    let root = engine.dir.join("made-up");
    fs::create_dir_all(root.join("skylab")).unwrap();
    for (id, triggers) in [
        ("atlas", json!([FILE, REFUSED])),
        ("bell", json!([REPLACED])),
        ("boat", json!([MUTED])),
    ] {
        fs::write(
            root.join(format!("skylab/{id}.md")),
            format!("---\ntitle: {id}\ntriggers: {triggers}\n---\n# {id}\n\nA sky skill.\n"),
        )
        .unwrap();
    }
    json!({
        "skills_folder": root, "filter_unregistered": false, "auto_download": false,
        "registry_search": false, "function_search_mode": "lexical", "function_search_model_download": false,
        "skill_phrases": {"skylab/bell": [FIRST], "skylab/boat": []}
    })
}

fn voice_config(listen: bool, provider: &str) -> Value {
    json!({"stt": {"backend": "router", "router": {"model": format!("{provider}::drizzle")},
        "listen_for_names": listen, "names_leave_out":["/sky/hidden"]}})
}

struct Speech {
    id: &'static str,
    audio: String,
    requests: mpsc::UnboundedReceiver<Value>,
}

impl Speech {
    async fn register(iii: &IIIClient, id: &'static str, place: Value) -> Self {
        let function = format!("provider::{id}::transcribe");
        let (sent, requests) = mpsc::unbounded_channel();
        iii.register_function(
            &function,
            RegisterFunction::new_async(move |input: Value| {
                let reply = json!({"model": input["model"], "text": "a pale sky"});
                sent.send(input).unwrap();
                async move { Ok::<Value, Error>(reply) }
            }),
        );
        ready(iii, &function).await;
        let mut declaration = json!({
            "id":id, "credential_optional":true,
            "models":[{"id":"drizzle","provider":id,"context_window":0,"max_output_tokens":0,
                "speech":{"modality":"stt","languages":["en"],"streaming":false}}]
        });
        for (key, value) in place.as_object().unwrap() {
            declaration[key] = value.clone();
        }
        let declared = call(iii, "router::provider::register", declaration).await;
        assert_eq!(declared["ok"], true, "{declared}");
        let wav = voice::audio::encode_wav(&[0.0; 1600], 16000).unwrap();
        Self {
            id,
            audio: base64::engine::general_purpose::STANDARD.encode(wav),
            requests,
        }
    }

    async fn dictate(&mut self, iii: &IIIClient) -> Value {
        let heard = call(
            iii,
            "voice::transcribe",
            json!({"audio_base64": self.audio, "agreed":[self.id]}),
        )
        .await;
        assert_eq!(heard["text"], "a pale sky", "{heard}");
        let request = self.requests.try_recv().unwrap();
        assert!(
            !request.to_string().contains(EXCLUDED),
            "a provider got an excluded project"
        );
        assert!(
            request["audio_base64"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        request
    }

    async fn expect_terms(&mut self, iii: &IIIClient, phrase: &str, previous: Option<Value>) {
        let expected = terms(phrase);
        timeout(Duration::from_secs(5), async {
            loop {
                let request = self.dictate(iii).await;
                if request["terms"] == expected {
                    return;
                }
                // During a refresh, only the old phrases may still be available.
                if let Some(sent) = request.get("terms") {
                    let refreshing = previous.is_some() && *sent == json!([FIRST, FILE]);
                    assert!(refreshing || Some(sent) == previous.as_ref());
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("provider never got {expected}"));
    }
}

fn terms(phrase: &str) -> Value {
    json!(["Lake Ember", "Kite Hollow", phrase, FILE])
}

#[tokio::test(flavor = "multi_thread")]
async fn skill_phrases_reach_the_speech_provider() {
    let (Some(directory), Some(router)) = (
        std::env::var_os("III_DIRECTORY_BIN"),
        std::env::var_os("LLM_ROUTER_BIN"),
    ) else {
        eprintln!("skipping: set III_DIRECTORY_BIN and LLM_ROUTER_BIN");
        return;
    };
    let Some(engine) = engine_fixture::spawn_engine_with_state(|port, dir| {
        assert!(!matches!(port, 49134 | 3113));
        engine_fixture::bare_config(port, dir)
    })
    .await
    else {
        return;
    };
    let _router = Worker::start(&router, &engine, "router", json!({}));
    let _directory = Worker::start(&directory, &engine, "directory", skills(&engine));
    let voice = Worker::start(
        OsStr::new(env!("CARGO_BIN_EXE_voice")),
        &engine,
        "voice",
        voice_config(false, "sherpa"),
    );
    let iii = register_worker(&engine.url, test_init_options());
    iii.register_function(
        "harness::projects::list",
        RegisterFunction::new_async(|input: Value| async move {
            assert_eq!(input["version"], 2);
            Ok::<Value, Error>(json!({"version":2,"revision":1,
            "projects":[
                {"name":"Lake Ember","folders":["/sky/lake"]},
                {"name":EXCLUDED,"folders":["/sky/comet","/sky/hidden/velvet"]},
                {"name":"Kite Hollow","folders":["/sky/hidden-beside"]}
            ]}))
        }),
    );
    for id in [
        "router::provider::register",
        "router::transcribe",
        "directory::skills::list",
        "directory::on-config-change",
        "voice::transcribe",
        "voice::on-config-change",
        "harness::projects::list",
    ] {
        ready(&iii, id).await;
    }
    let mut speech = Speech::register(&iii, "sherpa", json!({"locality":"local"})).await;
    let mut remote = Speech::register(&iii, "rainwire", json!({"locality":"remote"})).await;
    // It has an address on this machine and passes what it gets on to a service.
    let address = json!({"defaults":{"api_url":"http://127.0.0.1:9/v1"}});
    let mut relay = Speech::register(&iii, "relay", address).await;
    let providers = call(&iii, "router::provider::list", json!({})).await;
    for (id, place) in [
        (speech.id, "local"),
        (remote.id, "remote"),
        (relay.id, "local"),
    ] {
        assert!(
            providers["providers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|provider| provider["id"] == id && provider["locality"] == place)
        );
    }
    let list = call(&iii, "directory::skills::list", json!({})).await;
    let rows = list["skills"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{list}");
    assert_eq!(rows[0]["phrases_by"], "skill");
    assert_eq!(rows[0]["phrases_refused"][0]["phrase"], REFUSED);
    assert_eq!(rows[1]["phrases_by"], "person");
    assert_eq!(rows[1]["phrases"], json!([FIRST]));
    assert!(rows[2].get("phrases").is_none());

    assert!(speech.dictate(&iii).await.get("terms").is_none());
    call(
        &iii,
        "configuration::set",
        json!({"id":"voice","value":voice_config(true, "sherpa")}),
    )
    .await;
    speech.expect_terms(&iii, FIRST, None).await;

    // Change the actual destination while both name lists are warm.
    for provider in [remote.id, relay.id, speech.id] {
        call(
            &iii,
            "configuration::set",
            json!({"id":"voice","value":voice_config(true, provider)}),
        )
        .await;
        call(&iii, "voice::on-config-change", json!({})).await;
        if provider == remote.id {
            assert!(remote.dictate(&iii).await.get("terms").is_none());
        } else if provider == relay.id {
            assert!(relay.dictate(&iii).await.get("terms").is_none());
        } else {
            speech.expect_terms(&iii, FIRST, None).await;
        }
    }

    let entry = call(
        &iii,
        "configuration::get",
        json!({"id":"iii-directory","raw":true}),
    )
    .await;
    let mut value = entry["value"].clone();
    value["skill_phrases"]["skylab/bell"] = json!([NEXT]);
    // Voice uses its own process clock. The first request after expiry starts a read.
    let expiry = tokio::time::Instant::now() + Duration::from_secs(60);
    call(
        &iii,
        "configuration::set",
        json!({"id":"iii-directory","value":value}),
    )
    .await;
    timeout(Duration::from_secs(5), async {
        while call(&iii, "directory::skills::list", json!({})).await["skills"][1]["phrases"]
            != json!([NEXT])
        {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("directory did not reload the setting");
    tokio::time::sleep_until(expiry).await;
    speech.expect_terms(&iii, NEXT, Some(terms(FIRST))).await;

    call(
        &iii,
        "configuration::set",
        json!({"id":"voice","value":voice_config(false, "sherpa")}),
    )
    .await;
    call(&iii, "voice::on-config-change", json!({})).await;
    assert!(speech.dictate(&iii).await.get("terms").is_none());
    drop(voice);
    let log = fs::read_to_string(engine.dir.join("voice.log")).unwrap();
    assert!(log.contains("voice worker ready"));
    for phrase in [
        FILE,
        FIRST,
        NEXT,
        REPLACED,
        MUTED,
        REFUSED,
        EXCLUDED,
        "Lake Ember",
        "Kite Hollow",
    ] {
        assert!(!log.contains(phrase), "Voice logged a name or phrase");
    }
    iii.shutdown_async().await;
}
