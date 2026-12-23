//! The `router` engines: speech to text and text to speech through
//! llm-router's `router::transcribe` and `router::speak`, so any speech
//! provider registered with the router (ElevenLabs, OpenAI, a self-hosted
//! server) serves the voice worker without the worker knowing its API.
//! Model ids are the router's `provider::model` form or a bare id the
//! router resolves; an empty id lets the router pick.

use base64::Engine as _;
use iii_sdk::CallRequest;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audio;
use crate::audio::TARGET_SAMPLE_RATE;
use crate::config::WorkerConfig;
use crate::engine::{Segment, Transcript};

const TRANSCRIBE_TIMEOUT_MS: u64 = 300_000;
const SPEAK_TIMEOUT_MS: u64 = 120_000;
const LIST_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Deserialize)]
struct WireSegment {
    text: String,
    #[serde(default)]
    start_secs: Option<f64>,
    #[serde(default)]
    end_secs: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct WireTranscript {
    provider: String,
    model: String,
    text: String,
    #[serde(default)]
    segments: Vec<WireSegment>,
    #[serde(default)]
    duration_secs: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct WireSpeech {
    provider: String,
    model: String,
    audio_base64: String,
    #[serde(default)]
    mime: Option<String>,
}

/// One speech model the router lists.
#[derive(Debug, Clone, Deserialize)]
pub struct RouterSpeechModel {
    pub id: String,
    pub provider: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireModels {
    #[serde(default)]
    models: Vec<RouterSpeechModel>,
}

fn describe(err: &Error, function_id: &str) -> String {
    match err {
        Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found") => {
            format!("llm-router is not running, or is too old to offer {function_id}")
        }
        Error::Remote { code, message, .. } => format!("{function_id}: {code}: {message}"),
        other => format!("{function_id}: {other}"),
    }
}

async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
    .map_err(|e| describe(&e, function_id))
}

fn non_empty(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Transcribe a whole buffer through `router::transcribe`. Returns the
/// transcript and the `provider::model` that produced it.
pub async fn transcribe(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    samples: &[f32],
    language: Option<&str>,
) -> Result<(Transcript, String), String> {
    transcribe_within(iii, cfg, samples, language, TRANSCRIBE_TIMEOUT_MS).await
}

/// [`transcribe`] with the caller's deadline: dictation gives a sentence a
/// short one and keeps its streaming text past it.
pub async fn transcribe_within(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    samples: &[f32],
    language: Option<&str>,
    timeout_ms: u64,
) -> Result<(Transcript, String), String> {
    let wav = audio::encode_wav(samples, TARGET_SAMPLE_RATE)?;
    let language = language
        .and_then(non_empty)
        .or_else(|| non_empty(&cfg.stt.router.language));
    // The dictionary's words, as hints for providers that take a prompt.
    let prompt = crate::dictionary::current().await.hints(language);
    let reply = call(
        iii,
        "router::transcribe",
        json!({
            "model": non_empty(&cfg.stt.router.model),
            "audio_base64": base64::engine::general_purpose::STANDARD.encode(wav),
            "mime": "audio/wav",
            "language": language,
            "prompt": prompt,
        }),
        timeout_ms,
    )
    .await?;
    let wire: WireTranscript = serde_json::from_value(reply)
        .map_err(|e| format!("router::transcribe answered an unexpected shape: {e}"))?;
    let duration_secs = wire
        .duration_secs
        .map(|d| d as f32)
        .unwrap_or(samples.len() as f32 / TARGET_SAMPLE_RATE as f32);
    let segments: Vec<Segment> = if wire.segments.is_empty() {
        vec![Segment {
            segment: 0,
            text: wire.text.clone(),
            start_secs: None,
            end_secs: None,
        }]
    } else {
        wire.segments
            .into_iter()
            .enumerate()
            .map(|(i, s)| Segment {
                segment: i as u32,
                text: s.text,
                start_secs: s.start_secs.map(|v| v as f32),
                end_secs: s.end_secs.map(|v| v as f32),
            })
            .collect()
    };
    Ok((
        Transcript {
            text: wire.text,
            segments,
            duration_secs,
            detected_language: None,
        },
        format!("{}::{}", wire.provider, wire.model),
    ))
}

/// What a caller may ask of one `router::speak` call beyond the text; empty
/// fields fall back to the `tts.router` configuration or the provider.
#[derive(Debug, Default, Clone, Copy)]
pub struct SpeakOptions<'a> {
    /// Voice id or name as the provider knows it.
    pub voice: Option<&'a str>,
    /// BCP-47 language hint for multilingual voices.
    pub language: Option<&'a str>,
    /// Speaking-rate multiplier; 1.0 is the voice's own pace.
    pub speed: Option<f64>,
}

/// The `router::speak` payload for `text` under `cfg` and `opts`. Absent
/// hints stay off the wire, so a provider that ignores them sees the same
/// request as before.
fn speak_payload(cfg: &WorkerConfig, text: &str, opts: SpeakOptions<'_>) -> Value {
    let voice = opts
        .voice
        .and_then(non_empty)
        .or_else(|| non_empty(&cfg.tts.router.voice));
    let mut payload = json!({
        "model": non_empty(&cfg.tts.router.model),
        "text": text,
        "voice": voice,
        "format": non_empty(&cfg.tts.router.format).unwrap_or("mp3"),
    });
    if let Some(language) = opts.language.and_then(non_empty) {
        payload["language"] = json!(language);
    }
    if let Some(speed) = opts.speed {
        payload["speed"] = json!(speed);
    }
    payload
}

/// Speak `text` through `router::speak`. Returns the audio bytes, their
/// MIME type and the `provider::model` that produced them.
pub async fn speak(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    text: &str,
    opts: SpeakOptions<'_>,
) -> Result<(Vec<u8>, String, String), String> {
    let reply = call(
        iii,
        "router::speak",
        speak_payload(cfg, text, opts),
        SPEAK_TIMEOUT_MS,
    )
    .await?;
    let wire: WireSpeech = serde_json::from_value(reply)
        .map_err(|e| format!("router::speak answered an unexpected shape: {e}"))?;
    let audio = base64::engine::general_purpose::STANDARD
        .decode(wire.audio_base64.trim())
        .map_err(|e| format!("router::speak returned audio that is not base64: {e}"))?;
    Ok((
        audio,
        wire.mime.unwrap_or_else(|| "audio/mpeg".to_string()),
        format!("{}::{}", wire.provider, wire.model),
    ))
}

/// The speech models the router knows for one family (`stt` or `tts`).
pub async fn models(iii: &IIIClient, modality: &str) -> Result<Vec<RouterSpeechModel>, String> {
    let reply = call(
        iii,
        "router::models::list",
        json!({ "modality": modality }),
        LIST_TIMEOUT_MS,
    )
    .await?;
    let wire: WireModels = serde_json::from_value(reply)
        .map_err(|e| format!("router::models::list answered an unexpected shape: {e}"))?;
    Ok(wire.models)
}

/// What stands in the way of the router engine, in one sentence, or `None`.
pub async fn problem(iii: &IIIClient, modality: &str) -> Option<String> {
    match models(iii, modality).await {
        Ok(list) if list.is_empty() => Some(format!(
            "llm-router lists no {} models; install a speech provider (for example \
             provider-elevenlabs) and add its key in Settings",
            if modality == "stt" {
                "speech-to-text"
            } else {
                "text-to-speech"
            }
        )),
        Ok(_) => None,
        Err(e) => Some(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speak_sends_language_and_speed_when_asked() {
        let mut cfg = WorkerConfig::default();
        cfg.tts.router.model = "elevenlabs::eleven_v3".into();
        let payload = speak_payload(
            &cfg,
            "Hallo",
            SpeakOptions {
                voice: Some("v1"),
                language: Some(" de "),
                speed: Some(1.25),
            },
        );
        assert_eq!(
            payload,
            json!({
                "model": "elevenlabs::eleven_v3",
                "text": "Hallo",
                "voice": "v1",
                "format": "mp3",
                "language": "de",
                "speed": 1.25,
            })
        );
    }

    #[test]
    fn speak_leaves_absent_hints_off_the_wire() {
        let mut cfg = WorkerConfig::default();
        cfg.tts.router.voice = "configured".into();
        let payload = speak_payload(
            &cfg,
            "Hi",
            SpeakOptions {
                language: Some("  "),
                ..SpeakOptions::default()
            },
        );
        assert_eq!(payload["voice"], "configured");
        assert!(payload.get("language").is_none());
        assert!(payload.get("speed").is_none());
    }
}
