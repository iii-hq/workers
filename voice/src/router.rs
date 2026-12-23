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
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    duration_secs: Option<f64>,
    #[serde(default)]
    words: Option<Value>,
    #[serde(default)]
    characters_billed: Option<u64>,
}

/// What `router::speak` produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Speech {
    pub audio: Vec<u8>,
    pub mime: String,
    pub provider: String,
    pub model: String,
    pub voice: Option<String>,
    pub duration_secs: Option<f64>,
    pub words: Option<Value>,
    pub characters_billed: Option<u64>,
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

/// The SDK wraps handler errors in `invocation_failed`. As in the router's
/// voice listing, recover a leading code only. Providers may follow it with
/// an HTTP status and then a response body that quotes the request.
fn speech_failure(code: &str, message: &str) -> String {
    let mut reason = code;
    let mut detail = message;
    if code.eq_ignore_ascii_case("invocation_failed")
        && let Some((prefix, rest)) = message
            .strip_prefix("handler error: ")
            .unwrap_or(message)
            .split_once(':')
        && let Some(name) = prefix
            .strip_prefix("provider/")
            .or_else(|| prefix.strip_prefix("router/"))
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        reason = prefix;
        detail = rest.trim_start();
    }
    if let Some(status) = detail.strip_prefix("HTTP ")
        && let Some(status) = status.split(':').next()
        && matches!(status.as_bytes(), [b'1'..=b'5', b'0'..=b'9', b'0'..=b'9'])
    {
        return format!("{reason}: HTTP {status}");
    }
    reason.to_string()
}

fn describe(err: &Error, function_id: &str) -> String {
    match err {
        Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found") => {
            format!("llm-router is not running, or is too old to offer {function_id}")
        }
        Error::Remote { code, message, .. } if function_id == "router::models::list" => {
            format!("{function_id}: {code}: {message}")
        }
        Error::Remote { code, message, .. } => {
            format!("{function_id}: {}", speech_failure(code, message))
        }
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

/// The model and language hint for one `router::transcribe` call: the
/// caller's language, else `stt.router.language`; that language's final
/// model from the speech settings, else `stt.router.model`.
fn transcribe_target<'a>(
    cfg: &'a WorkerConfig,
    language: Option<&'a str>,
) -> (Option<&'a str>, Option<&'a str>) {
    let language = language
        .and_then(non_empty)
        .or_else(|| non_empty(&cfg.stt.router.language));
    let model = language
        .and_then(|l| cfg.speech.transcribe_model(l))
        .or_else(|| non_empty(&cfg.stt.router.model));
    (model, language)
}

/// The model dictation asks for: its second pass names no language, so
/// `stt.router.language` decides whether a language's own final model
/// replaces `stt.router.model`. `None` lets the router pick.
pub fn dictation_model(cfg: &WorkerConfig) -> Option<&str> {
    transcribe_target(cfg, None).0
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
    let (model, language) = transcribe_target(cfg, language);
    let reply = call(
        iii,
        "router::transcribe",
        json!({
            "model": model,
            "audio_base64": base64::engine::general_purpose::STANDARD.encode(wav),
            "mime": "audio/wav",
            "language": language,
        }),
        timeout_ms,
    )
    .await?;
    let wire: WireTranscript = serde_json::from_value(reply)
        .map_err(|_| "router::transcribe answered an unexpected shape")?;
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
    /// Model in place of `tts.router.model` (a preset's chain entry).
    pub model: Option<&'a str>,
    /// Voice id or name as the provider knows it.
    pub voice: Option<&'a str>,
    /// BCP-47 language hint for multilingual voices.
    pub language: Option<&'a str>,
    /// Speaking-rate multiplier; 1.0 is the voice's own pace.
    pub speed: Option<f64>,
    /// Provider-specific voice settings.
    pub settings: Option<&'a serde_json::Map<String, Value>>,
    /// Ask for per-word timings.
    pub words: bool,
}

/// The `router::speak` payload for `text` under `cfg` and `opts`. Absent
/// hints stay off the wire, so a provider that ignores them sees the same
/// request as before.
fn speak_payload(cfg: &WorkerConfig, text: &str, opts: SpeakOptions<'_>) -> Result<Value, String> {
    // A chain entry names its own model, so the configured voice (chosen for
    // the configured model) does not apply to it.
    let (model, voice) = match opts.model {
        Some(model) => (non_empty(model), opts.voice.and_then(non_empty)),
        None => (
            non_empty(&cfg.tts.router.model),
            opts.voice
                .and_then(non_empty)
                .or_else(|| non_empty(&cfg.tts.router.voice)),
        ),
    };
    let mut payload = json!({
        "model": model,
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
    if let Some(settings) = opts.settings.filter(|s| !s.is_empty()) {
        // A bare model can change owners when the catalog changes. Keep
        // the provider explicit even when it disappears from the registry.
        let (provider, _) = model
            .and_then(|id| id.split_once("::"))
            .filter(|(provider, id)| {
                !provider.trim().is_empty() && *provider == provider.trim() && !id.trim().is_empty()
            })
            .ok_or("voice settings require a provider::model id")?;
        payload["provider"] = json!(provider);
        payload["settings"] = Value::Object(settings.clone());
    }
    if opts.words {
        payload["words"] = json!(true);
    }
    Ok(payload)
}

/// Speak `text` through `router::speak`.
pub async fn speak(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    text: &str,
    opts: SpeakOptions<'_>,
) -> Result<Speech, String> {
    let reply = call(
        iii,
        "router::speak",
        speak_payload(cfg, text, opts)?,
        SPEAK_TIMEOUT_MS,
    )
    .await?;
    parse_speech(reply)
}

fn parse_speech(reply: Value) -> Result<Speech, String> {
    let wire: WireSpeech =
        serde_json::from_value(reply).map_err(|_| "router::speak answered an unexpected shape")?;
    let audio = base64::engine::general_purpose::STANDARD
        .decode(wire.audio_base64.trim())
        .map_err(|e| format!("router::speak returned audio that is not base64: {e}"))?;
    Ok(Speech {
        audio,
        mime: wire.mime.unwrap_or_else(|| "audio/mpeg".to_string()),
        provider: wire.provider,
        model: wire.model,
        voice: wire.voice,
        duration_secs: wire.duration_secs,
        words: wire.words,
        characters_billed: wire.characters_billed,
    })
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
    fn a_router_refusal_keeps_the_code_without_the_spoken_text() {
        let error = Error::Remote {
            code: "INVALID_REQUEST".into(),
            message: "Cannot read private words".into(),
            stacktrace: None,
        };
        for function in ["router::speak", "router::transcribe"] {
            assert_eq!(
                describe(&error, function),
                format!("{function}: INVALID_REQUEST")
            );
        }
        let invalid = parse_speech(json!({"provider": ["private words"]})).unwrap_err();
        assert_eq!(invalid, "router::speak answered an unexpected shape");
    }

    #[test]
    fn handler_refusals_keep_only_a_leading_reason_and_status() {
        for (message, expected) in [
            (
                "handler error: provider/auth_expired: HTTP 401: private words",
                "provider/auth_expired: HTTP 401",
            ),
            (
                "provider/not_configured: private words",
                "provider/not_configured",
            ),
            (
                "handler error: router/no_speech_provider: private words",
                "router/no_speech_provider",
            ),
            (
                "provider/upstream: HTTP 5000: private words",
                "provider/upstream",
            ),
            ("provider/private words: HTTP 401", "invocation_failed"),
            (
                "private words: provider/auth_expired: HTTP 401",
                "invocation_failed",
            ),
        ] {
            let error = Error::Remote {
                code: "invocation_failed".into(),
                message: message.into(),
                stacktrace: Some("private words".into()),
            };
            assert_eq!(
                describe(&error, "router::speak"),
                format!("router::speak: {expected}")
            );
        }
        assert_eq!(
            speech_failure("provider/rate_limited", "HTTP 429: private words"),
            "provider/rate_limited: HTTP 429"
        );
    }

    #[test]
    fn a_language_with_its_own_final_model_transcribes_with_it() {
        let mut cfg = WorkerConfig::default();
        cfg.stt.router.model = "openai::whisper-1".into();
        cfg.speech = serde_json::from_value(json!({
            "languages": { "de": { "transcribe": { "final": "elevenlabs::scribe_v2" } } }
        }))
        .unwrap();
        assert_eq!(
            transcribe_target(&cfg, Some("de-CH")),
            (Some("elevenlabs::scribe_v2"), Some("de-CH"))
        );
        assert_eq!(
            transcribe_target(&cfg, Some("en")),
            (Some("openai::whisper-1"), Some("en"))
        );
        assert_eq!(
            transcribe_target(&cfg, None),
            (Some("openai::whisper-1"), None)
        );
        cfg.stt.router.language = "de".into();
        assert_eq!(
            transcribe_target(&cfg, None),
            (Some("elevenlabs::scribe_v2"), Some("de"))
        );
    }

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
                ..SpeakOptions::default()
            },
        )
        .unwrap();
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
    fn a_chain_entry_names_its_own_model_settings_and_words() {
        let mut cfg = WorkerConfig::default();
        cfg.tts.router.model = "configured".into();
        let settings = json!({ "stability": 1.0 });
        let payload = speak_payload(
            &cfg,
            "Hi",
            SpeakOptions {
                model: Some("elevenlabs::eleven_v3"),
                voice: Some("abc"),
                settings: settings.as_object(),
                words: true,
                ..SpeakOptions::default()
            },
        )
        .unwrap();
        assert_eq!(payload["model"], "elevenlabs::eleven_v3");
        assert_eq!(payload["settings"], settings);
        assert_eq!(payload["provider"], "elevenlabs");
        for model in ["bare", "::id", "provider::"] {
            assert!(
                speak_payload(
                    &cfg,
                    "Hi",
                    SpeakOptions {
                        model: Some(model),
                        settings: settings.as_object(),
                        ..SpeakOptions::default()
                    }
                )
                .is_err()
            );
        }
        assert_eq!(payload["words"], true);
    }

    #[test]
    fn a_chain_entry_without_a_voice_gets_the_provider_default() {
        let mut cfg = WorkerConfig::default();
        cfg.tts.router.voice = "configured".into();
        let payload = speak_payload(
            &cfg,
            "Hi",
            SpeakOptions {
                model: Some("elevenlabs::eleven_v3"),
                ..SpeakOptions::default()
            },
        )
        .unwrap();
        assert!(payload["voice"].is_null());
    }

    #[test]
    fn the_whole_speech_reply_is_kept() {
        let speech = parse_speech(json!({
            "provider": "edge", "model": "edge", "audio_base64": "AAEC", "mime": "audio/mpeg",
            "voice": "en-US-AndrewNeural", "duration_secs": 1.5,
            "words": [ { "text": "Hi", "start": 0.0, "end": 0.4 } ], "characters_billed": 2
        }))
        .unwrap();
        assert_eq!(speech.audio, vec![0, 1, 2]);
        assert_eq!(
            (speech.provider.as_str(), speech.model.as_str()),
            ("edge", "edge")
        );
        assert_eq!(speech.voice.as_deref(), Some("en-US-AndrewNeural"));
        assert_eq!(speech.duration_secs, Some(1.5));
        assert_eq!(speech.words.unwrap()[0]["text"], "Hi");
        assert_eq!(speech.characters_billed, Some(2));
        let bare =
            parse_speech(json!({ "provider": "p", "model": "m", "audio_base64": "" })).unwrap();
        assert_eq!(bare.mime, "audio/mpeg");
        assert!(bare.words.is_none());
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
        )
        .unwrap();
        assert_eq!(payload["voice"], "configured");
        assert!(payload.get("language").is_none());
        assert!(payload.get("speed").is_none());
        assert!(payload.get("settings").is_none());
        assert!(payload.get("words").is_none());
    }
}
