//! `voice::speak` and `voice::speak::stop` — read text aloud.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use base64::Engine as _;

use super::AppState;
use crate::config::{TtsBackend, WorkerConfig};
use crate::preset_speech::{self, Ask, Resolved};
use crate::router::Speech;
use crate::speech_settings::check_speed;
use crate::tts::Spoken;

pub const ID: &str = "voice::speak";
pub const DESC: &str = "Synthesize text and return audio_base64 plus mime to the requesting caller. \
                        Every backend (host, piper, openai, router) returns audio for client-side playback; \
                        nothing plays on the worker machine. Markdown formatting is omitted by default; \
                        set text_format=plain for literal text. With presets in the speech settings, \
                        the preset (given, else the language's, detected when not given) is read \
                        through router::speak, falling back along its chain; the reply names the \
                        preset and whether it fell back.";

pub const STOP_ID: &str = "voice::speak::stop";
pub const STOP_DESC: &str = "Legacy server-playback stop (returns stopped=0). Audio is now returned \
                            to the caller; stop its local audio element to stop browser playback.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Request {
    /// What to say. Markdown is converted to prose before tts.max_speak_chars is applied.
    pub text: String,
    /// `markdown` (default) removes presentation syntax; `plain` keeps literal symbols.
    #[serde(default)]
    pub text_format: crate::speech_text::TextFormat,
    /// Preset id from the speech settings (`voice::presets::list`). Without
    /// one, the language's preset reads the text when presets are set.
    #[serde(default)]
    pub preset: Option<String>,
    /// Voice name for the configured backend, bypassing presets; empty uses
    /// the configured default. Not together with `preset`.
    #[serde(default)]
    pub voice: Option<String>,
    /// Speaking rate in words per minute (host backend).
    #[serde(default)]
    pub rate_wpm: Option<u32>,
    /// BCP-47 language of the text: picks the language's preset and reaches
    /// multilingual voices as a hint. Detected among the configured
    /// languages when absent.
    #[serde(default)]
    pub language: Option<String>,
    /// Speaking-rate multiplier from 0.25 to 4.0; 1.0 is the voice's own
    /// pace (router backend and presets). The speech settings' `speed` when
    /// absent.
    #[serde(default)]
    pub speed: Option<f64>,
    /// Ask the router for per-word timings (router backend and presets).
    #[serde(default)]
    pub words: bool,
    /// Refuse a change since the caller inspected voice::doctor or settings.
    #[serde(default)]
    pub if_speech_version: Option<u64>,
    /// The worker_instance from voice::doctor or voice::settings::get.
    #[serde(default)]
    pub if_instance: Option<String>,
    /// Never send this text to a provider, even if a language preset matches.
    #[serde(default)]
    pub local_only: bool,
    /// Refuse a preset whose possible router calls exceed the caller's budget.
    #[serde(default)]
    pub max_attempts: Option<usize>,
}

pub type Response = Spoken;

/// The speed to send: the caller's, else the record's when it is not the
/// voices' own pace.
fn speed_for(req: &Request, cfg: &WorkerConfig) -> Option<f64> {
    req.speed
        .or_else(|| (cfg.speech.speed != 1.0).then_some(cfg.speech.speed))
}

fn spoken(speech: Speech) -> Spoken {
    Spoken {
        backend: "router".into(),
        speech_id: format!("s_{}", uuid::Uuid::new_v4().simple()),
        played: false,
        audio_base64: Some(base64::engine::general_purpose::STANDARD.encode(&speech.audio)),
        mime: Some(speech.mime),
        provider: Some(speech.provider),
        model: Some(speech.model),
        voice: speech.voice,
        duration_secs: speech.duration_secs,
        words: speech.words,
        characters_billed: speech.characters_billed,
        ..Spoken::default()
    }
}

/// Check the same snapshot used for synthesis, before any provider call.
/// The version alone cannot guard a deployment backend change or a restart.
fn check_route(
    req: &Request,
    cfg: &WorkerConfig,
    resolved: Option<&Resolved>,
) -> Result<(), String> {
    super::settings::check_instance(req.if_instance.as_deref())?;
    if req
        .if_speech_version
        .is_some_and(|v| v != cfg.speech.version)
    {
        return Err("Speech settings changed. Refresh and review the voice before reading.".into());
    }
    if req.local_only
        && (resolved.is_some()
            || matches!(cfg.tts.backend, TtsBackend::Router | TtsBackend::Openai))
    {
        return Err(
            "The route now requires a provider. Refresh and review it before reading.".into(),
        );
    }
    if let (Some(route), Some(limit)) = (resolved, req.max_attempts)
        && preset_speech::engine_attempts(&cfg.speech.presets[&route.preset]) > limit
    {
        return Err("The voice needs more attempts than requested. Refresh before reading.".into());
    }
    Ok(())
}

pub async fn handle(state: &AppState, mut req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    if let Some(speed) = req.speed {
        check_speed("speed", speed)?;
    }
    let format = std::mem::take(&mut req.text_format);
    let text = crate::speech_text::prepare(&req.text, format, cfg.tts.max_speak_chars)?;
    let ask = Ask {
        preset: req.preset.as_deref(),
        voice: req.voice.as_deref(),
        language: req.language.as_deref(),
    };
    let resolved = preset_speech::resolve(&cfg.speech, ask, &text)?;
    check_route(&req, &cfg, resolved.as_ref())?;
    if let Some(resolved) = resolved {
        if cfg.tts.backend == TtsBackend::Off {
            return Err("read-aloud is disabled (tts.backend is off)".to_string());
        }
        return speak_preset(state, &cfg, &req, &text, resolved).await;
    }
    if cfg.tts.backend == TtsBackend::Router {
        let opts = crate::router::SpeakOptions {
            voice: req.voice.as_deref(),
            language: req.language.as_deref(),
            speed: speed_for(&req, &cfg),
            words: req.words,
            ..crate::router::SpeakOptions::default()
        };
        let speech = crate::router::speak(&state.iii, &cfg, &text, opts).await?;
        return Ok(spoken(speech));
    }
    state
        .speaker
        .speak(&cfg, &text, req.voice.as_deref(), req.rate_wpm)
        .await
}

/// Read `text` with the resolved preset, entry by entry through the router.
async fn speak_preset(
    state: &AppState,
    cfg: &WorkerConfig,
    req: &Request,
    text: &str,
    resolved: Resolved,
) -> Result<Spoken, String> {
    let preset = &cfg.speech.presets[&resolved.preset];
    // Tags are directions for the preset's own voice; a fallback reads the
    // text as it is.
    let first = preset_speech::first_engine_entry(preset);
    let tagged = match &preset.tags {
        Some(tags) => preset_speech::apply_tags(text, tags),
        None => text.to_string(),
    };
    let speed = speed_for(req, cfg);
    let language = resolved.language.as_deref();
    let words = req.words;
    let walked = preset_speech::walk(preset, |entry| {
        let text = if first.is_some_and(|f| std::ptr::eq(f, entry)) {
            tagged.as_str()
        } else {
            text
        };
        let entry = entry.clone();
        async move {
            let opts = crate::router::SpeakOptions {
                model: Some(entry.model.as_str()),
                voice: entry.voice.as_deref(),
                language,
                speed,
                settings: entry.settings.as_ref(),
                words,
            };
            crate::router::speak(&state.iii, cfg, text, opts).await
        }
    })
    .await?;
    let voice = walked
        .output
        .voice
        .clone()
        .or_else(|| preset.chain[walked.index].voice.clone());
    Ok(Spoken {
        voice,
        preset: Some(resolved.preset.clone()),
        fell_back: Some(walked.fell_back),
        language: resolved.language.clone(),
        ..spoken(walked.output)
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct StopRequest {
    /// Legacy playback id; no effect on client-side audio.
    #[serde(default)]
    pub speech_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopResponse {
    /// Always zero: playback is now owned by each client.
    pub stopped: usize,
}

pub async fn stop(state: &AppState, req: StopRequest) -> Result<StopResponse, String> {
    Ok(StopResponse {
        stopped: state.speaker.stop(req.speech_id.as_deref()).await,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_report_cannot_silently_switch_to_a_provider() {
        let mut cfg = WorkerConfig::default();
        let req: Request = serde_json::from_value(serde_json::json!({
            "text": "hello", "local_only": true, "if_speech_version": 0
        }))
        .unwrap();
        assert!(check_route(&req, &cfg, None).is_ok());
        for backend in [TtsBackend::Router, TtsBackend::Openai] {
            cfg.tts.backend = backend;
            assert!(check_route(&req, &cfg, None).is_err());
        }
        cfg.tts.backend = TtsBackend::Piper;
        cfg.speech = serde_json::from_value(serde_json::json!({
            "languages":{"en":{"speak":"reader"}},
            "presets":{"reader":{"chain":[{"model":"first"},{"model":"second"}]}}
        }))
        .unwrap();
        let route = preset_speech::resolve(&cfg.speech, Ask::default(), &req.text).unwrap();
        assert!(route.is_some());
        assert!(check_route(&req, &cfg, route.as_ref()).is_err());
        let mut allowed = Request {
            local_only: false,
            max_attempts: Some(1),
            ..req
        };
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_err());
        allowed.max_attempts = Some(2);
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_ok());
        allowed.if_instance = Some("previous".into());
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_err());
        allowed.if_instance = Some(crate::functions::settings::instance().to_owned());
        cfg.speech.version += 1;
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_err());
    }

    #[test]
    fn a_speed_outside_the_range_is_refused() {
        assert!(check_speed("speed", 1.0).is_ok());
        assert!(check_speed("speed", 0.25).is_ok());
        assert!(check_speed("speed", 4.0).is_ok());
        for bad in [0.0, -1.0, 0.2, 4.5, f64::NAN, f64::INFINITY] {
            assert!(check_speed("speed", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_record_speed_applies_only_when_the_call_names_none() {
        let mut cfg = WorkerConfig::default();
        let req: Request = serde_json::from_value(serde_json::json!({ "text": "hi" })).unwrap();
        assert_eq!(speed_for(&req, &cfg), None);
        cfg.speech.speed = 1.2;
        assert_eq!(speed_for(&req, &cfg), Some(1.2));
        let req: Request =
            serde_json::from_value(serde_json::json!({ "text": "hi", "speed": 0.9 })).unwrap();
        assert_eq!(speed_for(&req, &cfg), Some(0.9));
    }

    #[test]
    fn language_and_speed_are_optional() {
        let req: Request = serde_json::from_value(serde_json::json!({ "text": "hi" })).unwrap();
        assert!(req.language.is_none() && req.speed.is_none());
        let req: Request = serde_json::from_value(
            serde_json::json!({ "text": "hi", "language": "de", "speed": 1.5 }),
        )
        .unwrap();
        assert_eq!(req.language.as_deref(), Some("de"));
        assert_eq!(req.speed, Some(1.5));
    }
}
