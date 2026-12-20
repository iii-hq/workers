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
    if let Some(resolved) = preset_speech::resolve(&cfg.speech, ask, &text)? {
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
    let walked = preset_speech::walk(&resolved.preset, preset, |entry| {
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
