//! `router::speech::target` reports where a speech request would go.
//! `router::transcribe` and `router::speak` — the speech front doors, shaped
//! like `router::embed`: the router resolves a provider, forwards to
//! `provider::<id>::transcribe` or `provider::<id>::speak`, and stamps the
//! provider on the reply. `router::transcribe_live` does the same for sound
//! that is still being said: it passes the caller's two streams on, unread. Providers declare speech models with a `speech`
//! block on the model record, so a caller can name a model and the router
//! finds its owner, consoles can list them, and a chat picker never sees
//! them. A provider named explicitly is called even when its catalog slice
//! is cold; one without the surface answers function-not-found, which
//! becomes a typed `router/no_speech_provider` error.

use std::future::Future;
use std::sync::Arc;

use base64::Engine as _;
use iii_sdk::errors::Error;
use iii_sdk::protocol::StreamChannelRef;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use crate::audio_duration::measure as measure_audio_duration;
use crate::catalog::queries::effective_model_ref;
use crate::catalog::store::CatalogStore;
use crate::registry::store::RegistryStore;
use crate::types::errors::{RouterCode, RouterError, is_function_not_found};
use crate::types::model::{Model, SpeechModality};

/// Recordings can run long and providers decode at a fraction of real time.
const TRANSCRIBE_TIMEOUT_MS: u64 = 300_000;
/// Synthesis of a few paragraphs; providers stream nothing back here.
const SPEAK_TIMEOUT_MS: u64 = 120_000;
/// Somebody talks for as long as this; the caller's own timeout is what ends
/// a call sooner.
pub const LIVE_TIMEOUT_MS: u64 = 1_800_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SpeechTargetRequest {
    pub modality: SpeechModality,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SpeechTarget {
    pub provider: String,
    /// Omitted when the provider chooses its own default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouterTranscribeRequest {
    /// Speech-to-text model id (an `stt` model from `router::models::list`);
    /// the provider's default when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// Provider id; resolved from the model's catalog owner when omitted.
    #[serde(default)]
    pub provider: Option<String>,
    /// The audio, base64. WAV unless `mime` says otherwise.
    pub audio_base64: String,
    /// MIME type of the audio: `audio/wav` (default), `audio/mpeg`,
    /// `audio/webm`, `audio/ogg`, `audio/flac`.
    #[serde(default)]
    pub mime: Option<String>,
    /// BCP-47 language hint; the model detects the language when omitted.
    #[serde(default)]
    pub language: Option<String>,
    /// Vocabulary or context hint for the recognizer, when the provider
    /// takes one.
    #[serde(default)]
    pub prompt: Option<String>,
}

/// (No `PartialEq`: `iii_sdk::StreamChannelRef` doesn't implement it.)
#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouterTranscribeLiveRequest {
    /// Speech-to-text model id (an `stt` model with `speech.streaming`); the
    /// provider's default when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// Provider id; resolved from the model's catalog owner when omitted.
    #[serde(default)]
    pub provider: Option<String>,
    /// The sound while it is said: the `read` end of a stream of 16-bit
    /// little-endian mono PCM. Its end is the end of the speech; aborted,
    /// nothing is written.
    pub audio: StreamChannelRef,
    /// Samples a second of `audio`; 16000 when omitted.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// The `write` end of a stream that gets the text so far as messages,
    /// `{text}`, each in place of the one before. The reply holds the final
    /// text.
    pub partials: StreamChannelRef,
    /// BCP-47 language hint; the model detects the language when omitted.
    #[serde(default)]
    pub language: Option<String>,
}

/// One timed span of a transcript; times are absent when the provider
/// gives none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptSegment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_secs: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RouterTranscribeResponse {
    pub provider: String,
    pub model: String,
    /// The whole transcript.
    pub text: String,
    /// Timed spans when the provider produces them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<TranscriptSegment>,
    /// Language the provider detected or was told (BCP-47).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RouterSpeakRequest {
    /// Text-to-speech model id (a `tts` model from `router::models::list`);
    /// the provider's default when omitted.
    #[serde(default)]
    pub model: Option<String>,
    /// Provider id; resolved from the model's catalog owner when omitted.
    #[serde(default)]
    pub provider: Option<String>,
    /// Text to speak.
    pub text: String,
    /// Voice id or name as the provider knows it; the provider's default
    /// when omitted.
    #[serde(default)]
    pub voice: Option<String>,
    /// Audio container wanted: `mp3` (default), `wav`, `pcm16`, `opus`
    /// (Ogg Opus). Providers answer with what they can and say so in `mime`.
    #[serde(default)]
    pub format: Option<String>,
    /// BCP-47 language hint for multilingual voices.
    #[serde(default)]
    pub language: Option<String>,
    /// Speaking-rate multiplier; 1.0 is the voice's own pace.
    #[serde(default)]
    pub speed: Option<f64>,
    /// Ask for word timings; returned as `words` when the provider has them.
    #[serde(default)]
    pub words: Option<bool>,
    /// Provider-specific voice settings, forwarded as a nested `voice_settings` object.
    #[serde(default)]
    pub settings: Option<serde_json::Map<String, Value>>,
}

/// When one word of the input text is spoken, in seconds from the start of
/// the returned audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpokenWord {
    /// The word as it appears in the input text.
    pub text: String,
    /// Seconds from the start of the audio to where the word begins.
    pub start: f64,
    /// Seconds from the start of the audio to where the word ends.
    pub end: f64,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct RouterSpeakResponse {
    pub provider: String,
    pub model: String,
    /// The audio, base64.
    pub audio_base64: String,
    /// MIME type of the audio, e.g. `audio/mpeg`.
    pub mime: String,
    /// Voice the provider used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Playback length: the provider's figure, else measured from the audio
    /// (PCM or float WAV, single-track Ogg Opus, MP3, PCM with a `rate` in `mime`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    /// Word timings, when asked for with `words` and the provider has them:
    /// the input text split on whitespace, markup tags left out, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<SpokenWord>>,
    /// Characters the provider billed for this call, when it reports them.
    /// Absent means unknown, not zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub characters_billed: Option<u64>,
}

/// What `provider::<id>::transcribe` answers; `provider` is stamped on by
/// the router.
#[derive(Debug, Deserialize)]
struct ProviderTranscribeReply {
    model: String,
    text: String,
    #[serde(default)]
    segments: Vec<TranscriptSegment>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    duration_secs: Option<f64>,
}

/// What `provider::<id>::speak` answers; `provider` is stamped on by the
/// router.
#[derive(Debug, Deserialize)]
struct ProviderSpeakReply {
    model: String,
    audio_base64: String,
    #[serde(default)]
    mime: Option<String>,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    duration_secs: Option<Value>,
    /// Read loosely: a provider that already sent fields by these names in
    /// another shape keeps working; what does not parse is dropped.
    #[serde(default)]
    words: Option<Value>,
    #[serde(default)]
    characters_billed: Option<Value>,
}

const TRANSCRIBE: &str = "transcribe";
const TRANSCRIBE_LIVE: &str = "transcribe_live";
const SPEAK: &str = "speak";

fn surface_name(modality: SpeechModality) -> &'static str {
    match modality {
        SpeechModality::Stt => TRANSCRIBE,
        SpeechModality::Tts => SPEAK,
    }
}

/// The provider a speech request goes to and the model id it carries
/// (`None` = the provider's default). Pure so the rules are pinned in tests:
///
/// 1. A composite `provider::model` id splits when its prefix names a
///    registered or catalog provider, as everywhere else in the router.
/// 2. An explicit provider must be registered; it gets the caller's model
///    or, with none named, its own default (`None` on the wire).
/// 3. A model without a provider resolves through the catalog: exactly one
///    owner with this modality wins, a model of the other modality is a
///    caller error, several owners are ambiguous, none is unserved.
/// 4. Neither: the first provider (by id) that declared a model of this
///    modality, which then uses its own default.
pub fn resolve_speech_target(
    modality: SpeechModality,
    model: Option<&str>,
    provider: Option<&str>,
    registered: &[String],
    catalog: &[Model],
) -> Result<(String, Option<String>), RouterError> {
    let provider = provider.map(str::trim).filter(|p| !p.is_empty());
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let registered_has = |id: &str| registered.iter().any(|p| p == id);
    let (provider, model) = match model {
        Some(model) => {
            let (p, m) = effective_model_ref(provider, model, |p| {
                registered_has(p) || catalog.iter().any(|c| c.provider == p)
            });
            (p, Some(m))
        }
        None => (provider, None),
    };
    let of_modality = |m: &Model| m.speech_modality() == Some(modality);
    let surface = surface_name(modality);

    if let Some(provider) = provider {
        if !registered_has(provider) {
            return Err(RouterError::new(
                RouterCode::UnknownProvider,
                format!(
                    "Provider \"{provider}\" is not registered. Choose a configured provider and try again."
                ),
            ));
        }
        return Ok((provider.to_string(), model.map(str::to_string)));
    }

    if let Some(model) = model {
        let mut owners: Vec<&str> = catalog
            .iter()
            .filter(|m| m.id == model && of_modality(m))
            .map(|m| m.provider.as_str())
            .collect();
        owners.sort_unstable();
        owners.dedup();
        return match owners.as_slice() {
            [owner] => Ok((owner.to_string(), Some(model.to_string()))),
            [] => {
                if let Some(other) = catalog
                    .iter()
                    .find(|m| m.id == model && m.speech.is_some() && !of_modality(m))
                {
                    let kind = other.speech_modality().map(surface_name).unwrap_or("chat");
                    return Err(RouterError::new(
                        RouterCode::InvalidRequest,
                        format!(
                            "Model \"{model}\" is a {kind} model; router::{surface} needs a {surface} model."
                        ),
                    ));
                }
                Err(RouterError::new(
                    RouterCode::NoProviderForModel,
                    format!(
                        "No registered provider serves the {surface} model \"{model}\". \
                         router::models::list with modality \"{}\" names the choices.",
                        match modality {
                            SpeechModality::Stt => "stt",
                            SpeechModality::Tts => "tts",
                        }
                    ),
                ))
            }
            many => Err(RouterError::new(
                RouterCode::AmbiguousModel,
                format!(
                    "Model \"{model}\" is served by {}; pass provider to choose one.",
                    many.join(", ")
                ),
            )),
        };
    }

    let mut candidates: Vec<&str> = catalog
        .iter()
        .filter(|m| of_modality(m) && registered_has(&m.provider))
        .map(|m| m.provider.as_str())
        .collect();
    candidates.sort_unstable();
    match candidates.first() {
        Some(provider) => Ok((provider.to_string(), None)),
        None => Err(RouterError::new(
            RouterCode::NoProviderForModel,
            format!(
                "No registered provider has declared a {surface} model. Add a speech provider \
                 worker or pass provider explicitly."
            ),
        )),
    }
}

/// [`resolve_speech_target`] for speech that is still being said: with
/// nothing named, the first provider that writes it live comes before one
/// that does not.
fn resolve_live_target(
    model: Option<&str>,
    provider: Option<&str>,
    registered: &[String],
    catalog: &[Model],
) -> Result<(String, Option<String>), RouterError> {
    let named = [model, provider]
        .into_iter()
        .flatten()
        .any(|name| !name.trim().is_empty());
    if !named {
        let live: Vec<Model> = catalog
            .iter()
            .filter(|m| m.speech.as_ref().is_some_and(|s| s.streaming))
            .cloned()
            .collect();
        let target = resolve_speech_target(SpeechModality::Stt, None, None, registered, &live);
        if target.is_ok() {
            return target;
        }
    }
    resolve_speech_target(SpeechModality::Stt, model, provider, registered, catalog)
}

async fn forward(
    iii: &IIIClient,
    provider: &str,
    surface: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    let function_id = format!("provider::{provider}::{surface}");
    match iii
        .call(CallRequest {
            function_id: function_id.clone(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
    {
        Ok(reply) => Ok(reply),
        Err(e) if is_function_not_found(&e) => Err(Error::Handler(format!(
            "router/no_speech_provider: provider \"{provider}\" has no {surface} surface \
             ({function_id}); choose a speech provider or install one"
        ))),
        Err(e) => Err(e),
    }
}

fn bad_reply(provider: &str, surface: &str, what: &str) -> Error {
    Error::Handler(format!(
        "router/bad_provider_response: provider::{provider}::{surface} {what}"
    ))
}

/// The caller's reply from a provider's.
fn transcript(
    provider: String,
    surface: &str,
    reply: Value,
) -> Result<RouterTranscribeResponse, Error> {
    let reply: ProviderTranscribeReply = serde_json::from_value(reply).map_err(|e| {
        bad_reply(
            &provider,
            surface,
            &format!("returned no usable transcript: {e}"),
        )
    })?;
    if reply.model.is_empty() {
        return Err(bad_reply(&provider, surface, "returned no model"));
    }
    Ok(RouterTranscribeResponse {
        provider,
        model: reply.model,
        text: reply.text,
        segments: reply.segments,
        language: reply.language,
        duration_secs: reply.duration_secs,
    })
}

async fn speech_target(
    registry: &RegistryStore,
    catalog: &CatalogStore,
    req: SpeechTargetRequest,
) -> Result<SpeechTarget, Error> {
    let registered = registry.ids().await;
    let models = catalog.all().await;
    let (provider, model) = resolve_speech_target(
        req.modality,
        req.model.as_deref(),
        req.provider.as_deref(),
        &registered,
        &models,
    )?;
    Ok(SpeechTarget { provider, model })
}

pub fn make_speech_target(
    registry: Arc<RegistryStore>,
    catalog: Arc<CatalogStore>,
) -> impl Fn(SpeechTargetRequest) -> BoxedTargetFuture + Send + Sync + 'static {
    move |req| {
        let (registry, catalog) = (registry.clone(), catalog.clone());
        Box::pin(async move { speech_target(&registry, &catalog, req).await })
    }
}

pub fn make_transcribe(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    catalog: Arc<CatalogStore>,
) -> impl Fn(RouterTranscribeRequest) -> BoxedTranscribeFuture + Send + Sync + 'static {
    move |req: RouterTranscribeRequest| {
        let (iii, registry, catalog) = (iii.clone(), registry.clone(), catalog.clone());
        Box::pin(async move {
            if req.audio_base64.trim().is_empty() {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    "audio_base64 must not be empty",
                )
                .into());
            }
            let SpeechTarget { provider, model } = speech_target(
                &registry,
                &catalog,
                SpeechTargetRequest {
                    modality: SpeechModality::Stt,
                    model: req.model,
                    provider: req.provider,
                },
            )
            .await?;
            let reply = forward(
                &iii,
                &provider,
                TRANSCRIBE,
                json!({
                    "model": model,
                    "audio_base64": req.audio_base64,
                    "mime": req.mime.unwrap_or_else(|| "audio/wav".to_string()),
                    "language": req.language,
                    "prompt": req.prompt,
                }),
                TRANSCRIBE_TIMEOUT_MS,
            )
            .await?;
            transcript(provider, TRANSCRIBE, reply)
        })
    }
}

/// Sound that is still being said. No byte of it, nor of the text on its way
/// back, passes through this worker: both streams go on as they came.
pub fn make_transcribe_live(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    catalog: Arc<CatalogStore>,
) -> impl Fn(RouterTranscribeLiveRequest) -> BoxedTranscribeFuture + Send + Sync + 'static {
    move |req: RouterTranscribeLiveRequest| {
        let (iii, registry, catalog) = (iii.clone(), registry.clone(), catalog.clone());
        Box::pin(async move {
            let registered = registry.ids().await;
            let models = catalog.all().await;
            let (provider, model) = resolve_live_target(
                req.model.as_deref(),
                req.provider.as_deref(),
                &registered,
                &models,
            )?;
            let payload = json!({
                "model": model,
                "audio": req.audio,
                "sample_rate": req.sample_rate.unwrap_or(16_000),
                "partials": req.partials,
                "language": req.language,
            });
            let reply = forward(&iii, &provider, TRANSCRIBE_LIVE, payload, LIVE_TIMEOUT_MS).await?;
            transcript(provider, TRANSCRIBE_LIVE, reply)
        })
    }
}

pub fn make_speak(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    catalog: Arc<CatalogStore>,
) -> impl Fn(RouterSpeakRequest) -> BoxedSpeakFuture + Send + Sync + 'static {
    move |req: RouterSpeakRequest| {
        let (iii, registry, catalog) = (iii.clone(), registry.clone(), catalog.clone());
        Box::pin(async move {
            if req.text.trim().is_empty() {
                return Err(
                    RouterError::new(RouterCode::InvalidRequest, "text must not be empty").into(),
                );
            }
            let SpeechTarget { provider, model } = speech_target(
                &registry,
                &catalog,
                SpeechTargetRequest {
                    modality: SpeechModality::Tts,
                    model: req.model,
                    provider: req.provider,
                },
            )
            .await?;
            let format = req.format.unwrap_or_else(|| "mp3".to_string());
            let mut payload = json!({
                "model": model,
                "text": req.text,
                "voice": req.voice,
                "format": format,
                "language": req.language,
                "speed": req.speed,
            });
            // Sent only when asked, so a provider that rejects unknown
            // fields keeps working for every caller that does not ask.
            let words = req.words.unwrap_or(false);
            if words {
                payload["words"] = json!(true);
            }
            if let Some(settings) = req.settings.filter(|s| !s.is_empty()) {
                payload["voice_settings"] = Value::Object(settings);
            }
            let reply = forward(&iii, &provider, SPEAK, payload, SPEAK_TIMEOUT_MS).await?;
            speak_response(provider, &format, words, reply)
        })
    }
}

/// The caller's reply from a provider's: validated, with the MIME type
/// defaulted from the requested `format`, the duration measured from the
/// audio when the provider gave none, and word timings only when asked for.
fn speak_response(
    provider: String,
    format: &str,
    words: bool,
    reply: Value,
) -> Result<RouterSpeakResponse, Error> {
    let reply: ProviderSpeakReply = serde_json::from_value(reply)
        .map_err(|e| bad_reply(&provider, SPEAK, &format!("returned no usable audio: {e}")))?;
    if reply.model.is_empty() {
        return Err(bad_reply(&provider, SPEAK, "returned no model"));
    }
    if reply.audio_base64.is_empty() {
        return Err(bad_reply(&provider, SPEAK, "returned empty audio_base64"));
    }
    let mime = reply
        .mime
        .unwrap_or_else(|| mime_for_format(format).to_string());
    let duration_secs = reply
        .duration_secs
        .as_ref()
        .and_then(Value::as_f64)
        // Audio is never empty here, so 0 is a placeholder, not a length.
        .filter(|d| d.is_finite() && *d > 0.0)
        .or_else(|| measured_duration(&reply.audio_base64, &mime));
    Ok(RouterSpeakResponse {
        provider,
        model: reply.model,
        audio_base64: reply.audio_base64,
        mime,
        voice: reply.voice,
        duration_secs,
        words: reply
            .words
            .filter(|_| words)
            .and_then(|w| serde_json::from_value(w).ok()),
        characters_billed: reply.characters_billed.as_ref().and_then(whole_count),
    })
}

/// A non-negative whole number, written as an integer or as a float.
fn whole_count(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| *f >= 0.0 && f.fract() == 0.0 && *f < u64::MAX as f64)
            .map(|f| f as u64)
    })
}

/// `None` for audio that is not valid base64 or whose container the router
/// cannot read; the reply then carries no duration.
fn measured_duration(audio_base64: &str, mime: &str) -> Option<f64> {
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
    // Providers pass upstream base64 through as they got it: padded or not,
    // sometimes wrapped into lines.
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let compact: String = audio_base64.split_ascii_whitespace().collect();
    let audio = LENIENT.decode(compact).ok()?;
    measure_audio_duration(&audio, mime)
}

/// The MIME type a requested `format` implies when a provider answers
/// without naming one.
fn mime_for_format(format: &str) -> &'static str {
    match format {
        "wav" => "audio/wav",
        "pcm16" => "audio/pcm",
        "opus" => "audio/ogg",
        _ => "audio/mpeg",
    }
}

type BoxedTargetFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<SpeechTarget, Error>> + Send>>;
type BoxedTranscribeFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<RouterTranscribeResponse, Error>> + Send>>;
type BoxedSpeakFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<RouterSpeakResponse, Error>> + Send>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::model::SpeechModel;

    #[test]
    fn mime_fallback_follows_the_requested_format() {
        assert_eq!(mime_for_format("mp3"), "audio/mpeg");
        assert_eq!(mime_for_format("wav"), "audio/wav");
        assert_eq!(mime_for_format("pcm16"), "audio/pcm");
        assert_eq!(mime_for_format("opus"), "audio/ogg");
    }

    /// A mono 16-bit WAV of `secs` at 16 kHz, base64.
    fn wav_base64(secs: f64) -> String {
        let pcm_len = (secs * 32_000.0) as u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + pcm_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        for (v, n) in [
            (16u32, 4),
            (1, 2),
            (1, 2),
            (16_000, 4),
            (32_000, 4),
            (2, 2),
            (16, 2),
        ] {
            wav.extend_from_slice(&v.to_le_bytes()[..n]);
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&pcm_len.to_le_bytes());
        wav.resize(wav.len() + pcm_len as usize, 0);
        base64::engine::general_purpose::STANDARD.encode(wav)
    }

    #[test]
    fn speak_measures_the_duration_when_the_provider_gives_none() {
        let said = speak_response(
            "p".into(),
            "wav",
            true,
            json!({ "model": "m", "audio_base64": wav_base64(1.25) }),
        )
        .unwrap();
        assert_eq!(said.mime, "audio/wav");
        assert_eq!(said.duration_secs, Some(1.25));
    }

    #[test]
    fn unpadded_or_wrapped_base64_is_still_measured() {
        let padded = wav_base64(0.5);
        let unpadded = padded.trim_end_matches('=').to_string();
        let wrapped: String = padded
            .as_bytes()
            .chunks(76)
            .map(|line| format!("{}\r\n", std::str::from_utf8(line).unwrap()))
            .collect();
        for audio in [unpadded, wrapped] {
            let said = speak_response(
                "p".into(),
                "wav",
                true,
                json!({ "model": "m", "audio_base64": audio }),
            )
            .unwrap();
            assert_eq!(said.duration_secs, Some(0.5));
        }
    }

    #[test]
    fn the_providers_duration_wins_unless_it_is_unusable() {
        let audio = wav_base64(1.25);
        let reply = |d: Value| json!({ "model": "m", "audio_base64": audio, "duration_secs": d });
        let said = speak_response("p".into(), "wav", true, reply(json!(2.0))).unwrap();
        assert_eq!(said.duration_secs, Some(2.0));
        for unusable in [
            json!(-1.0),
            json!(0.0),
            json!(null),
            json!("unknown"),
            json!({"seconds": 3}),
        ] {
            let said = speak_response("p".into(), "wav", true, reply(unusable)).unwrap();
            assert_eq!(said.duration_secs, Some(1.25));
            assert_eq!(said.audio_base64, audio);
        }
    }

    #[test]
    fn word_timings_and_billed_characters_pass_through() {
        let said = speak_response(
            "p".into(),
            "mp3",
            true,
            json!({
                "model": "m",
                "audio_base64": wav_base64(1.0),
                "words": [
                    { "text": "Hello,", "start": 0.0, "end": 0.4 },
                    { "text": "world.", "start": 0.45, "end": 0.9 }
                ],
                "characters_billed": 13
            }),
        )
        .unwrap();
        let words = said.words.as_deref().unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[1].text, "world.");
        assert_eq!(words[1].start, 0.45);
        assert_eq!(said.characters_billed, Some(13));

        // Words nobody asked for are not passed on.
        let unasked = speak_response(
            "p".into(),
            "mp3",
            false,
            json!({ "model": "m", "audio_base64": "AAAA", "words": [] }),
        )
        .unwrap();
        assert_eq!(unasked.words, None);

        // Neither is invented when the provider leaves them out.
        let said = speak_response(
            "p".into(),
            "wav",
            true,
            json!({ "model": "m", "audio_base64": wav_base64(1.0) }),
        )
        .unwrap();
        let wire = serde_json::to_value(&said).unwrap();
        assert!(wire.get("words").is_none());
        assert!(wire.get("characters_billed").is_none());
    }

    #[test]
    fn fields_in_another_shape_are_dropped_not_fatal() {
        let said = speak_response(
            "p".into(),
            "mp3",
            true,
            json!({
                "model": "m", "audio_base64": "AAAA",
                "words": [{ "text": "hi", "start_secs": 0.0, "end_secs": 0.3 }],
                "characters_billed": "13"
            }),
        )
        .unwrap();
        assert_eq!(said.words, None);
        assert_eq!(said.characters_billed, None);
        let said = speak_response(
            "p".into(),
            "mp3",
            false,
            json!({ "model": "m", "audio_base64": "AAAA", "words": ["hi"], "characters_billed": 12.0 }),
        )
        .unwrap();
        assert_eq!(said.words, None);
        assert_eq!(said.characters_billed, Some(12));
    }

    #[test]
    fn audio_the_router_cannot_read_has_no_duration_and_is_still_returned() {
        let said = speak_response(
            "p".into(),
            "mp3",
            true,
            json!({ "model": "m", "audio_base64": "not base64!" }),
        )
        .unwrap();
        assert_eq!(said.audio_base64, "not base64!");
        assert_eq!(said.duration_secs, None);
        let err = speak_response(
            "p".into(),
            "mp3",
            true,
            json!({ "model": "m", "audio_base64": "" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("router/bad_provider_response"));
    }

    fn speech(id: &str, provider: &str, modality: SpeechModality) -> Model {
        Model {
            id: id.into(),
            provider: provider.into(),
            display_name: None,
            context_window: 0,
            max_output_tokens: 0,
            input_limit: None,
            supports_thinking: None,
            supports_xhigh: None,
            supports_thinking_off: None,
            reasoning_efforts: None,
            supports_tools: None,
            supports_vision: None,
            supports_cache: None,
            supports_structured_output: None,
            thinking_budgets: None,
            pricing: None,
            speeds: None,
            inputs: None,
            speech: Some(SpeechModel {
                modality,
                languages: vec!["en".into()],
                streaming: false,
                r#trait: None,
            }),
        }
    }

    fn chat(id: &str, provider: &str) -> Model {
        Model {
            inputs: None,
            speech: None,
            context_window: 128_000,
            max_output_tokens: 8_192,
            ..speech(id, provider, SpeechModality::Stt)
        }
    }

    fn registered(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[tokio::test]
    async fn speech_target_matches_the_speak_resolver() {
        let registry = Arc::new(RegistryStore::in_memory());
        let catalog = Arc::new(CatalogStore::in_memory());
        let lookup = make_speech_target(registry.clone(), catalog.clone());
        let modality = SpeechModality::Tts;
        let check = async |model: Option<&str>, provider: Option<&str>| {
            let registered = registry.ids().await;
            let models = catalog.all().await;
            let expected = resolve_speech_target(modality, model, provider, &registered, &models);
            let actual = lookup(SpeechTargetRequest {
                modality,
                model: model.map(str::to_owned),
                provider: provider.map(str::to_owned),
            })
            .await;
            match (expected, actual) {
                (Ok(pair), Ok(target)) => assert_eq!((target.provider, target.model), pair),
                (Err(err), Err(Error::Remote { code, message, .. })) => {
                    assert_eq!(code, err.code.as_str());
                    assert_eq!(message, err.message);
                }
                other => panic!("speech target disagrees for {model:?}, {provider:?}: {other:?}"),
            }
        };
        check(None, None).await;
        for id in ["second", "first"] {
            let declaration = serde_json::from_value(json!({ "id": id })).unwrap();
            registry.upsert(declaration, None, None).await.unwrap();
            let mut models = vec![speech("shared", id, modality)];
            if id == "second" {
                models.push(speech("read", id, modality));
                models.push(speech("listen", id, SpeechModality::Stt));
            }
            catalog.set_slice(id, models).await.unwrap();
        }
        check(None, None).await;
        check(None, Some("second")).await;
        check(None, Some("missing")).await;
        check(Some("second::shared"), None).await;
        check(Some("read"), None).await;
        check(Some("shared"), None).await;
        check(Some("listen"), None).await;
        check(Some("missing"), None).await;
    }

    #[test]
    fn a_model_id_resolves_to_its_single_owner() {
        let catalog = vec![
            speech("scribe", "elevenlabs", SpeechModality::Stt),
            speech("eleven-v3", "elevenlabs", SpeechModality::Tts),
            chat("gpt-x", "openai"),
        ];
        let reg = registered(&["elevenlabs", "openai"]);
        assert_eq!(
            resolve_speech_target(SpeechModality::Stt, Some("scribe"), None, &reg, &catalog),
            Ok(("elevenlabs".into(), Some("scribe".into())))
        );
        assert_eq!(
            resolve_speech_target(SpeechModality::Tts, Some("eleven-v3"), None, &reg, &catalog),
            Ok(("elevenlabs".into(), Some("eleven-v3".into())))
        );
    }

    #[test]
    fn the_wrong_modality_is_a_caller_error_and_unknown_ids_are_unserved() {
        let catalog = vec![speech("eleven-v3", "elevenlabs", SpeechModality::Tts)];
        let reg = registered(&["elevenlabs"]);
        let err =
            resolve_speech_target(SpeechModality::Stt, Some("eleven-v3"), None, &reg, &catalog)
                .unwrap_err();
        assert_eq!(err.code, RouterCode::InvalidRequest);
        let err = resolve_speech_target(SpeechModality::Stt, Some("nope"), None, &reg, &catalog)
            .unwrap_err();
        assert_eq!(err.code, RouterCode::NoProviderForModel);
    }

    #[test]
    fn two_owners_are_ambiguous_until_a_provider_is_named() {
        let catalog = vec![
            speech("whisper-1", "openai", SpeechModality::Stt),
            speech("whisper-1", "groq", SpeechModality::Stt),
        ];
        let reg = registered(&["groq", "openai"]);
        let err =
            resolve_speech_target(SpeechModality::Stt, Some("whisper-1"), None, &reg, &catalog)
                .unwrap_err();
        assert_eq!(err.code, RouterCode::AmbiguousModel);
        assert_eq!(
            resolve_speech_target(
                SpeechModality::Stt,
                Some("whisper-1"),
                Some("groq"),
                &reg,
                &catalog
            ),
            Ok(("groq".into(), Some("whisper-1".into())))
        );
        assert_eq!(
            resolve_speech_target(
                SpeechModality::Stt,
                Some("groq::whisper-1"),
                None,
                &reg,
                &catalog
            ),
            Ok(("groq".into(), Some("whisper-1".into())))
        );
    }

    #[test]
    fn an_explicit_provider_is_called_even_with_a_cold_catalog() {
        let reg = registered(&["sarvam"]);
        assert_eq!(
            resolve_speech_target(SpeechModality::Stt, None, Some("sarvam"), &reg, &[]),
            Ok(("sarvam".into(), None))
        );
        let catalog = vec![
            speech("saarika-v2", "sarvam", SpeechModality::Stt),
            speech("saarika-v1", "sarvam", SpeechModality::Stt),
            speech("bulbul-v2", "sarvam", SpeechModality::Tts),
        ];
        assert_eq!(
            resolve_speech_target(SpeechModality::Stt, None, Some("sarvam"), &reg, &catalog),
            Ok(("sarvam".into(), None))
        );
        let err = resolve_speech_target(SpeechModality::Stt, None, Some("ghost"), &reg, &catalog)
            .unwrap_err();
        assert_eq!(err.code, RouterCode::UnknownProvider);
    }

    #[test]
    fn with_nothing_named_the_first_declaring_provider_wins() {
        let catalog = vec![
            speech("chirp-3", "google-speech", SpeechModality::Stt),
            speech("scribe", "elevenlabs", SpeechModality::Stt),
            speech("eleven-v3", "elevenlabs", SpeechModality::Tts),
        ];
        let reg = registered(&["elevenlabs", "google-speech"]);
        assert_eq!(
            resolve_speech_target(SpeechModality::Stt, None, None, &reg, &catalog),
            Ok(("elevenlabs".into(), None))
        );
        let err = resolve_speech_target(
            SpeechModality::Tts,
            None,
            None,
            &registered(&["openai"]),
            &catalog,
        )
        .unwrap_err();
        assert_eq!(err.code, RouterCode::NoProviderForModel);
    }

    #[test]
    fn with_nothing_named_speech_goes_to_a_provider_that_writes_it_live() {
        let reg = registered(&["assembly", "elevenlabs"]);
        let mut catalog = vec![
            speech("universal", "assembly", SpeechModality::Stt),
            speech("scribe", "elevenlabs", SpeechModality::Stt),
        ];
        let live = |model, provider, catalog: &[Model]| {
            resolve_live_target(model, provider, &reg, catalog).unwrap()
        };
        // Nobody says that it does: the first, as everywhere else.
        assert_eq!(live(None, None, &catalog), ("assembly".into(), None));
        catalog[1].speech.as_mut().unwrap().streaming = true;
        assert_eq!(live(None, None, &catalog), ("elevenlabs".into(), None));
        // What the caller names stands.
        assert_eq!(live(None, Some("assembly"), &catalog).0, "assembly");
        assert_eq!(live(Some("universal"), None, &catalog).0, "assembly");
    }
}
