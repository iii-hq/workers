//! Reading with a preset against a loopback engine: what may leave the
//! machine, for whom, and what a failure says.

mod common;

use std::sync::Arc;

use common::Bus;
use iii_sdk::protocol::Caller;
use iii_sdk::{InitOptions, InvocationCtx, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;
use voice::call::driver::Calls;
use voice::config::WorkerConfig;
use voice::engine::Engine;
use voice::events::{Emitter, IiiDeliverer};
use voice::functions::{AppState, speak};
use voice::problem::Problem;
use voice::session::Sessions;
use voice::steps::Steps;
use voice::tts::{Speaker, Spoken};

/// A worker whose own backend is Piper, which is free, with a preset for
/// English that is not.
async fn world() -> (Arc<Bus>, AppState) {
    let configuration = json!({
        "tts": { "backend": "piper", "piper": { "command": "/missing/piper" } }
    });
    let (bus, url) = Bus::start(configuration.clone()).await;
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    let mut cfg = WorkerConfig::from_json(&configuration).unwrap();
    cfg.speech = serde_json::from_value(json!({
        "languages": { "en": { "speak": "reader" } },
        "presets": { "reader": { "chain": [
            { "model": "elevenlabs::eleven_v3", "voice": "Mira", "settings": { "stability": 1.0 } },
            { "model": "edge::edge" }
        ] } }
    }))
    .unwrap();
    let cfg = Arc::new(RwLock::new(Arc::new(cfg)));
    let emitter = Arc::new(Emitter::new(Arc::new(IiiDeliverer::new(iii.clone()))));
    let engine = Arc::new(Engine::new());
    let sessions = Sessions::new(iii.clone(), engine.clone(), emitter.clone(), cfg.clone());
    let state = AppState {
        sessions: Arc::new(sessions),
        steps: Steps::new(iii.clone()),
        calls: Arc::new(Calls::default()),
        talks: Arc::default(),
        speaker: Arc::new(Speaker::new(emitter.clone())),
        settings: Arc::default(),
        desk: Arc::default(),
        iii,
        cfg,
        engine,
        emitter,
    };
    (bus, state)
}

/// `voice::speak` as the engine runs it for a call of the worker `who`.
async fn speak_as(who: Option<&str>, state: &AppState, request: Value) -> Result<Spoken, String> {
    let caller = who.map(|name| Caller {
        worker_id: Some(format!("c-{name}")),
        worker_name: Some(name.to_string()),
        ..Caller::default()
    });
    let invocation = InvocationCtx {
        function_id: speak::ID.into(),
        invocation_id: "i-1".into(),
        caller,
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    let request = serde_json::from_value(request).unwrap();
    iii_sdk::scope(invocation, speak::handle(state, request)).await
}

fn sound() -> Value {
    json!({ "provider": "elevenlabs", "model": "eleven_v3", "audio_base64": "AAEC",
        "voice": "Mira", "duration_secs": 1.5 })
}

#[tokio::test]
async fn a_step_does_not_pay_for_a_preset_on_a_local_backend() {
    let (bus, state) = world().await;
    bus.answer("router::speak", sound());
    for request in [
        json!({ "text": "The order is on its way." }),
        json!({ "text": "The order is on its way.", "preset": "reader" }),
    ] {
        let refused = speak_as(Some("fp"), &state, request).await.unwrap_err();
        assert!(refused.contains("may charge"), "{refused}");
    }
    // A voice of the backend bypasses the presets, and costs nothing.
    let request = json!({ "text": "The order is on its way.", "voice": "any" });
    let failed = speak_as(Some("fp"), &state, request).await.unwrap_err();
    assert!(!failed.contains("may charge"), "{failed}");
    assert!(bus.asked("router::speak").is_empty());
}

#[tokio::test]
async fn a_direct_call_reads_with_the_preset_unless_it_must_stay_here() {
    let (bus, state) = world().await;
    bus.answer("router::speak", sound());
    let request = json!({ "text": "The order is on its way.", "local_only": true });
    assert!(speak_as(None, &state, request).await.is_err());
    assert!(bus.asked("router::speak").is_empty());

    let request = json!({ "text": "The order is on its way.", "words": true });
    let spoken = speak_as(None, &state, request).await.unwrap();
    assert_eq!(spoken.preset.as_deref(), Some("reader"));
    assert_eq!(spoken.fell_back, Some(false));
    assert_eq!(spoken.duration_secs, Some(1.5));
    let asked = bus.asked("router::speak");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["provider"], "elevenlabs");
    assert_eq!(asked[0]["voice"], "Mira");
    assert_eq!(asked[0]["words"], true);
}

#[tokio::test]
async fn a_preset_that_fails_answers_one_problem() {
    // Nobody answers router::speak, and Compose cannot say whether it was installed.
    let (bus, state) = world().await;
    let request = json!({ "text": "The order is on its way." });
    let failed = speak_as(None, &state, request).await.unwrap_err();
    let problem = Problem::of(&failed).unwrap_or_else(|| panic!("{failed}"));
    assert_eq!(problem.code, "worker_away");
    assert!(problem.service.is_none());
    for entry in ["chain entry 1: ", "chain entry 2: "] {
        assert!(problem.message.contains(entry), "{}", problem.message);
    }
    assert_eq!(bus.asked("router::speak").len(), 2);
}
