//! The `router` engines: speech to text and text to speech through
//! llm-router's `router::transcribe` and `router::speak`, so any speech
//! provider registered with the router (ElevenLabs, OpenAI, a self-hosted
//! server) serves the voice worker without the worker knowing its API.
//! Model ids are the router's `provider::model` form or a bare id the
//! router resolves; an empty id lets the router pick.
//!
//! What a service answers when it fails becomes a [`Problem`]: its code picks
//! the sentence, and its own words stay out of it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use futures::StreamExt;
use futures::future::BoxFuture;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, InputStream};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::audio;
use crate::audio::TARGET_SAMPLE_RATE;
use crate::compose::{Added, Project, Standing};
use crate::config::WorkerConfig;
use crate::engine::{Segment, Transcript};
use crate::live;
use crate::problem::{Fault, Problem, Service, Side};

const PROVIDERS: &str = "router::provider::list";
const TRANSCRIBE_TIMEOUT_MS: u64 = 300_000;
/// Longer than any sentence: who follows it has shorter limits of its own.
const LIVE_TIMEOUT_MS: u64 = 1_800_000;
const SPEAK_TIMEOUT_MS: u64 = 120_000;
const LIST_TIMEOUT_MS: u64 = 10_000;
/// A dictation starts without live words rather than later than this.
const LIVE_LOOK: Duration = Duration::from_millis(700);
/// What a chooser asks the router for, all at once: it draws without the late.
const LOOK_TIMEOUT_MS: u64 = 5_000;
/// The router gives a provider 10 seconds to list its voices.
const VOICES_TIMEOUT_MS: u64 = 15_000;
/// The router gives a provider 25 seconds to check a key.
const CHECK_TIMEOUT_MS: u64 = 28_000;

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
    #[serde(default)]
    pub speech: RouterSpeech,
}

/// What a speech model says of itself.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RouterSpeech {
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default, deserialize_with = "known_trait")]
    pub r#trait: Option<ModelTrait>,
    /// Its provider writes with it while words are said.
    #[serde(default)]
    pub streaming: bool,
}

/// What a provider says a model is best at, among its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelTrait {
    /// It sounds, or writes, better.
    Better,
    /// It answers sooner.
    Faster,
}

/// A word of a newer router is no word.
fn known_trait<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<ModelTrait>, D::Error> {
    let said = Value::deserialize(d)?;
    Ok(serde_json::from_value(said).unwrap_or_default())
}

/// One provider of `router::provider::list`, speech or not.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RouterProvider {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub available: bool,
    /// `local` when it runs on the engine's machine.
    #[serde(default)]
    pub locality: Option<String>,
    /// The name its key is kept by; none: it needs no key.
    #[serde(default)]
    pub credential_env_var: Option<String>,
    #[serde(default)]
    pub icon_svg: Option<String>,
    /// The chat model the router begins with there.
    #[serde(default)]
    pub default_model: Option<String>,
}

impl RouterProvider {
    pub fn is_local(&self) -> bool {
        self.locality.as_deref() == Some("local")
    }
}

#[derive(Debug, Deserialize)]
struct WireProviders {
    providers: Vec<RouterProvider>,
}

/// One voice of `router::voices::list`. An older router leaves out what it
/// does not know.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RouterVoice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub own: Option<bool>,
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireVoices {
    #[serde(default)]
    voices: Vec<RouterVoice>,
    #[serde(default)]
    more: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct WireModels {
    models: Vec<RouterSpeechModel>,
}

/// The SDK wraps handler errors in `invocation_failed`. As in the router's
/// voice listing, recover a leading code only. Providers may follow it with
/// an HTTP status and then a response body that quotes the request, so this is
/// all of a failure that may be logged.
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
        Error::Remote { code, message, .. } => format!("{function_id}: {code}: {message}"),
        other => format!("{function_id}: {other}"),
    }
}

async fn invoke(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    })
    .await
}

async fn call(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    invoke(iii, function_id, payload, timeout_ms)
        .await
        .map_err(|e| describe(&e, function_id))
}

/// The service a `provider::model` goes to.
pub fn service_of(model: &str) -> Service {
    match model.trim().split_once("::") {
        Some((provider, _)) if !provider.is_empty() => Service::of(provider),
        _ => Service {
            id: "router".into(),
            name: "The speech service".into(),
            url: None,
        },
    }
}

/// The first `provider/<code>` or `router/<code>` of an error. What follows it
/// is the service's own text.
pub(crate) fn code_in(error: &str) -> Option<&str> {
    let start = ["provider/", "router/"]
        .iter()
        .filter_map(|prefix| error.find(prefix))
        .min()?;
    let code = &error[start..];
    let end = code
        .find(|c: char| !(c.is_ascii_lowercase() || c == '_' || c == '/'))
        .unwrap_or(code.len());
    Some(&code[..end])
}

/// What went wrong, by its code alone.
fn fault(error: &str) -> Fault {
    match code_in(error) {
        Some("provider/not_configured" | "provider/config" | "router/not_configured") => {
            Fault::KeyMissing
        }
        Some("provider/auth_expired" | "router/provider_auth_expired") => Fault::KeyRefused,
        Some("provider/permission_denied") => Fault::KeyPermission,
        Some("provider/plan_denied") => Fault::PlanDenied,
        Some("provider/quota_exceeded") => Fault::CreditsOver,
        Some("provider/rate_limited" | "router/provider_rate_limited") => Fault::RateLimited,
        Some("provider/upstream") => Fault::Offline,
        Some("provider/voice_not_found") => Fault::VoiceGone,
        Some("router/unknown_provider" | "router/provider_unavailable") => Fault::WorkerMissing,
        // Its provider resolves a voice by name, and there is none by it.
        Some("provider/invalid_input") if error.contains("no voice named") => Fault::VoiceGone,
        _ => Fault::Failed,
    }
}

/// No worker on the engine has the function.
fn is_not_found(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code.eq_ignore_ascii_case("function_not_found"))
}

/// What an error says, its code first.
fn text_of(error: &Error) -> String {
    match error {
        Error::Remote { code, message, .. } => format!("{code}: {message}"),
        Error::Handler(message) => message.clone(),
        _ => String::new(),
    }
}

/// A failed call to a service, for the person. The code goes to the log.
fn problem_of(side: Side, model: &str, function_id: &str, error: &Error) -> Problem {
    if is_not_found(error) {
        tracing::warn!(function_id, "llm-router is not there, or too old");
        return Problem::not_here(side, None, Some(Standing::NeverAdded));
    }
    failed(side, service_of(model), function_id, error)
}

fn failed(side: Side, service: Service, function_id: &str, error: &Error) -> Problem {
    let text = text_of(error);
    let code = match error {
        Error::Remote { code, message, .. } => speech_failure(code, message),
        Error::Handler(message) => speech_failure("invocation_failed", message),
        _ => "no code".to_string(),
    };
    tracing::warn!(function_id, code = %code, "a speech service failed");
    Problem::service(side, service, fault(&text))
}

/// Who a call was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked<'a> {
    Provider(&'a str),
    /// The settings name neither a provider nor a model.
    Anybody,
    /// They name a model alone, or the router took somebody and does not say
    /// whom.
    Unknown,
}

impl<'a> Asked<'a> {
    /// `only`: the one provider that a call with a yes may go to.
    pub fn by(model: &'a str, only: &'a Option<String>) -> Self {
        let provider = model.split_once("::").and_then(|(id, _)| non_empty(id));
        match (provider.or(only.as_deref()), non_empty(model)) {
            (Some(provider), _) => Self::Provider(provider),
            (None, None) => Self::Anybody,
            (None, Some(_)) => Self::Unknown,
        }
    }

    /// The one that the router took by itself, in its own sentence.
    fn taken(self, error: &'a str) -> Self {
        let id = error
            .split_once("provider \"")
            .and_then(|(_, it)| it.split_once('"'));
        match (id, self) {
            (Some((id, _)), _) if !id.is_empty() => Self::Provider(id),
            (_, Self::Provider(id)) => Self::Provider(id),
            _ => Self::Unknown,
        }
    }
}

/// [`problem_of`] for sound or text that nobody took. Where it is the worker of
/// the service that is not there, or llm-router, it says what became of it, if
/// that is known by the `deadline` of the caller.
async fn untaken(
    iii: &IIIClient,
    side: Side,
    (model, only): (&str, &Option<String>),
    function_id: &str,
    error: &Error,
    deadline: Instant,
) -> Problem {
    let problem = problem_of(side, model, function_id, error);
    let (text, asked) = (text_of(error), Asked::by(model, only));
    let asked = match code_in(&text) {
        Some("router/no_speech_provider") => asked.taken(&text),
        Some("router/no_provider_for_model" | "router/unknown_provider") => asked,
        _ if problem.code == "worker_missing" => asked,
        _ => return problem,
    };
    let why = tokio::time::timeout_at(deadline, nobody(iii, side, asked)).await;
    why.unwrap_or_else(|_| match asked {
        _ if is_not_found(error) => Problem::not_here(side, None, None),
        Asked::Provider(id) => Problem::not_here(side, Some(Service::of(id)), None),
        Asked::Anybody | Asked::Unknown => Problem::nobody(side),
    })
}

/// Why the router has nobody for `side`.
pub async fn nobody(iii: &IIIClient, side: Side, asked: Asked<'_>) -> Problem {
    let project = Project::default();
    let (listed, serves, added) = tokio::join!(
        invoke(iii, PROVIDERS, json!({}), LOOK_TIMEOUT_MS),
        speech_functions(iii),
        project.look(iii),
    );
    let listed = match listed {
        Ok(reply) => {
            serde_json::from_value(reply).map_or_else(|_| vec![], |it: WireProviders| it.providers)
        }
        Err(e) if is_not_found(&e) => {
            return Problem::not_here(side, None, added.standing("llm-router"));
        }
        Err(e) => {
            let service = match asked {
                Asked::Provider(id) => Service::of(id),
                _ => service_of(""),
            };
            return failed(side, service, PROVIDERS, &e);
        }
    };
    why_nobody(side, asked, &listed, &serves, &added)
}

/// The service that was asked, or the only one there is when it could be any,
/// has no key, or its worker is not here.
fn why_nobody(
    side: Side,
    asked: Asked,
    listed: &[RouterProvider],
    serves: &[(String, String)],
    added: &Added,
) -> Problem {
    let does = match side {
        Side::Listening => "transcribe",
        Side::Reading => "speak",
    };
    let mut able = serves.iter().filter(|(_, name)| name == does);
    let alone = match (able.next(), able.next()) {
        (Some((id, _)), None) => Some(id.as_str()),
        _ => None,
    };
    let id = match asked {
        Asked::Provider(id) => id,
        Asked::Anybody if alone.is_some() => alone.unwrap_or_default(),
        _ => return Problem::nobody(side),
    };
    let here = serves.iter().any(|(it, name)| it == id && name == does);
    let known = listed.iter().find(|provider| provider.id == id);
    let mut service = Service::of(id);
    if let Some(it) = known.filter(|it| !it.display_name.is_empty()) {
        service.name = it.display_name.clone();
    }
    match known {
        Some(it) if here && it.configured => Problem::service(side, service, Fault::Failed),
        Some(_) if here => Problem::service(side, service, Fault::KeyMissing),
        // It runs, and the router has not heard of it yet.
        None if here => Problem::not_here(side, Some(service), Some(Standing::Coming)),
        _ => {
            let standing = added.standing(&format!("provider-{id}"));
            // One that the router remembers was here: somebody runs it without
            // Compose or under another name, or took it out.
            let standing = standing.filter(|at| *at != Standing::NeverAdded || known.is_none());
            Problem::not_here(side, Some(service), standing)
        }
    }
}

/// `payload`, for `only` when the call has one: the router then serves it from
/// there or refuses, and never looks for somebody else.
fn for_one(mut payload: Value, only: &Option<String>) -> Value {
    if let Some(provider) = only {
        payload["provider"] = json!(provider);
    }
    payload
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
    language: Option<&str>,
) -> (Option<&'a str>, Option<String>) {
    let language = crate::language_choice::normalized(language)
        .or_else(|| crate::language_choice::normalized(Some(&cfg.stt.router.language)));
    let model = language
        .as_deref()
        .and_then(|l| cfg.speech.transcribe_model(l))
        .or_else(|| non_empty(&cfg.stt.router.model));
    (model, language)
}

/// The session sets its requested language before picking its final
/// model. Without a request, the deployment language applies. `None`
/// lets the router pick.
pub fn dictation_model(cfg: &WorkerConfig) -> Option<&str> {
    transcribe_target(cfg, None).0
}

/// `router::transcribe_live`, one call a sentence.
pub struct LiveSpeech {
    iii: Arc<IIIClient>,
    model: String,
    only: Option<String>,
    language: Option<String>,
}

/// The text so far.
#[derive(Deserialize)]
struct WirePartial {
    text: String,
}

impl LiveSpeech {
    pub fn new(iii: Arc<IIIClient>, cfg: &WorkerConfig, language: Option<String>) -> Self {
        Self {
            iii,
            model: cfg.stt.router.model.trim().to_string(),
            only: cfg.stt.router.only.clone(),
            language: language
                .or_else(|| crate::language_choice::normalized(Some(&cfg.stt.router.language))),
        }
    }
}

impl live::Writer for LiveSpeech {
    fn write(
        &self,
        sound: live::Sound,
        words: mpsc::UnboundedSender<String>,
    ) -> BoxFuture<'static, Result<String, String>> {
        const FUNCTION: &str = "router::transcribe_live";
        const CREATE: &str = "engine::channels::create";
        let (iii, model, language) = (self.iii.clone(), self.model.clone(), self.language.clone());
        let only = self.only.clone();
        Box::pin(async move {
            let pipe = json!({ "buffer_size": null });
            let pipe = call(&iii, CREATE, pipe, LOOK_TIMEOUT_MS).await?;
            let read = serde_json::from_value(pipe["reader"].clone())
                .map_err(|e| format!("{CREATE} answered an unexpected shape: {e}"))?;
            let mut partials = InputStream::from_ref(read, &iii)
                .map_err(|e| e.to_string())?
                .messages::<WirePartial>();
            let payload = json!({
                "model": model,
                "audio": InputStream::from_stream(sound),
                "sample_rate": TARGET_SAMPLE_RATE,
                "partials": pipe["writer"],
                "language": language,
            });
            let payload = for_one(payload, &only);
            let writing = invoke(&iii, FUNCTION, payload, LIVE_TIMEOUT_MS);
            tokio::pin!(writing);
            let reply = loop {
                tokio::select! {
                    Some(Ok(partial)) = partials.next() => {
                        let _ = words.send(partial.text);
                    }
                    reply = &mut writing => break reply,
                }
            };
            let reply = reply.map_err(|e| problem_of(Side::Listening, &model, FUNCTION, &e))?;
            let wire: WireTranscript = serde_json::from_value(reply)
                .map_err(|e| format!("{FUNCTION} answered an unexpected shape: {e}"))?;
            Ok(wire.text)
        })
    }

    fn service(&self) -> Service {
        service_of(&self.model)
    }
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
    let router = &cfg.stt.router;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let reply = invoke(
        iii,
        "router::transcribe",
        for_one(
            json!({
                "model": model,
                "audio_base64": base64::engine::general_purpose::STANDARD.encode(wav),
                "mime": "audio/wav",
                "language": language,
            }),
            &router.only,
        ),
        timeout_ms,
    )
    .await;
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) => {
            let asked = (model.unwrap_or_default(), &router.only);
            let function_id = "router::transcribe";
            let why = untaken(iii, Side::Listening, asked, function_id, &e, deadline);
            return Err(why.await.into());
        }
    };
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
    /// The country to read with, for a provider and a model that are told it
    /// ([`takes_accent`]).
    pub accent: Option<&'a str>,
    /// Speaking-rate multiplier; 1.0 is the voice's own pace.
    pub speed: Option<f64>,
    /// Provider-specific voice settings.
    pub settings: Option<&'a serde_json::Map<String, Value>>,
    /// Ask for per-word timings.
    pub words: bool,
}

/// Explicitly name the provider even when the catalog no longer lists it.
/// Otherwise the router may interpret the whole id as another provider's model.
pub(crate) fn speech_provider(model: &str) -> Option<&str> {
    let (provider, id) = model.trim().split_once("::")?;
    (!provider.is_empty() && provider == provider.trim() && !id.trim().is_empty())
        .then_some(provider)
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
    if let Some(language) = crate::language_choice::normalized(opts.language) {
        payload["language"] = json!(language);
    }
    if let Some(accent) = opts.accent {
        // What the router hands to the provider as it came.
        payload["settings"] = json!({ "accent": accent });
    }
    if let Some(speed) = opts.speed {
        payload["speed"] = json!(speed);
    }
    let provider = opts.model.and_then(speech_provider);
    if let Some(provider) = provider {
        payload["provider"] = json!(provider);
    }
    if let Some(settings) = opts.settings.filter(|s| !s.is_empty()) {
        provider.ok_or("voice settings require a provider::model id")?;
        payload["settings"] = Value::Object(settings.clone());
    }
    if opts.words {
        payload["words"] = json!(true);
    }
    Ok(for_one(payload, &cfg.tts.router.only))
}

/// Speak `text` through `router::speak`.
pub async fn speak(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    text: &str,
    opts: SpeakOptions<'_>,
) -> Result<Speech, String> {
    // The service that is asked, which a chain entry names by itself.
    let model = opts.model.unwrap_or(&cfg.tts.router.model);
    let deadline = Instant::now() + Duration::from_millis(SPEAK_TIMEOUT_MS);
    let reply = invoke(
        iii,
        "router::speak",
        speak_payload(cfg, text, opts)?,
        SPEAK_TIMEOUT_MS,
    )
    .await;
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) => {
            let asked = (model, &cfg.tts.router.only);
            let why = untaken(iii, Side::Reading, asked, "router::speak", &e, deadline);
            return Err(why.await.into());
        }
    };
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

/// The answer of a function that only looks; null when there is none.
pub async fn ask(iii: &IIIClient, function_id: &str, payload: Value) -> Value {
    let reply = invoke(iii, function_id, payload, LOOK_TIMEOUT_MS).await;
    reply.unwrap_or_default()
}

/// What the key of `provider` may do, as the router answers it. `None`: a
/// router from before there was a check.
pub async fn check(
    iii: &IIIClient,
    side: Side,
    provider: &str,
    spend: bool,
) -> Result<Option<Value>, Problem> {
    const FUNCTION: &str = "router::provider::check";
    let payload = json!({ "provider": provider, "spend": spend });
    match invoke(iii, FUNCTION, payload, CHECK_TIMEOUT_MS).await {
        Ok(answer) => Ok(Some(answer)),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(problem_of(side, &format!("{provider}::"), FUNCTION, &e)),
    }
}

/// Whether `model` of `provider` writes while words are said.
pub fn is_live(models: &[RouterSpeechModel], provider: &str, model: &str) -> bool {
    let mut its = models.iter().filter(|model| model.provider == provider);
    its.any(|it| it.speech.streaming && crate::choices::bare(provider, &it.id) == model)
}

/// Whether the live words that the settings ask of a service can come: a router
/// or a provider of before has none, and one without a key writes nothing.
/// `false` too when the router takes longer than a person waits to speak.
pub async fn writes_live(iii: &IIIClient, cfg: &WorkerConfig) -> bool {
    let model = cfg.stt.router.model.trim();
    let (Some(id), Some((_, model))) = (cfg.live_service(), model.split_once("::")) else {
        return false;
    };
    let look = async { tokio::join!(providers(iii), speech_functions(iii), models(iii, "stt")) };
    let Ok((listed, serves, models)) = tokio::time::timeout(LIVE_LOOK, look).await else {
        return false;
    };
    let serves = serves
        .iter()
        .any(|(it, name)| it == id && name == "transcribe_live");
    let mut listed = listed.iter().flatten();
    serves
        && listed.any(|provider| provider.id == id && provider.configured)
        && models.is_ok_and(|models| is_live(&models, id, model))
}

/// Only a missing function means we need the older router's catalog rules.
pub(crate) enum SpeechTarget {
    Provider(String),
    NoTarget,
    Unavailable,
    OlderRouter,
}

pub(crate) async fn tts_target(iii: &IIIClient, model: &str) -> SpeechTarget {
    let payload = json!({ "modality": "tts", "model": model });
    match invoke(iii, "router::speech::target", payload, LOOK_TIMEOUT_MS).await {
        Ok(reply) => match reply["provider"].as_str() {
            Some(id) => SpeechTarget::Provider(id.to_owned()),
            None => SpeechTarget::Unavailable,
        },
        Err(e) if is_not_found(&e) => SpeechTarget::OlderRouter,
        Err(Error::Remote { code, .. })
            if matches!(
                code.as_str(),
                "router/unknown_provider"
                    | "router/no_provider_for_model"
                    | "router/ambiguous_model"
                    | "router/invalid_request"
            ) =>
        {
            SpeechTarget::NoTarget
        }
        Err(_) => SpeechTarget::Unavailable,
    }
}

/// Every provider the router knows, speech or not. `None`: no router.
pub async fn providers(iii: &IIIClient) -> Option<Vec<RouterProvider>> {
    let reply = invoke(iii, PROVIDERS, json!({}), LOOK_TIMEOUT_MS)
        .await
        .ok()?;
    serde_json::from_value::<WireProviders>(reply)
        .ok()
        .map(|wire| wire.providers)
}

/// `(provider, "transcribe" | "speak" | "voices")` of every speech function a
/// provider serves now. A provider without a key lists no models, and this
/// still tells that it speaks.
pub async fn speech_functions(iii: &IIIClient) -> Vec<(String, String)> {
    let listed = invoke(
        iii,
        "engine::functions::list",
        json!({ "prefix": "provider::", "include_internal": true }),
        LOOK_TIMEOUT_MS,
    )
    .await
    .unwrap_or_default();
    speech_functions_in(&listed)
}

fn speech_functions_in(listed: &Value) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = listed["functions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["function_id"].as_str()?.strip_prefix("provider::")?;
            let (provider, name) = id.split_once("::")?;
            [
                "transcribe",
                "transcribe_live",
                "speak",
                "voices",
                "accents",
            ]
            .contains(&name)
            .then(|| (provider.to_string(), name.to_string()))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The countries a provider can read with, as its `accents` function tells
/// them. One that has the function also puts where a voice is from first among
/// its languages, and takes `accent` among the settings of a voice.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Accents {
    #[serde(default)]
    pub accents: Vec<AccentTag>,
    /// Of the models it was asked about, those that are told the accent; with
    /// the others the voice alone decides.
    #[serde(default)]
    pub told: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct AccentTag {
    pub tag: String,
}

/// It calls nobody, so it answers at once or not at all.
const ACCENTS_TIMEOUT_MS: u64 = 1_500;

/// What `provider` says of `models`; `None` when it has no such function, as
/// those of before. An error is no answer.
async fn told_accents(
    iii: &IIIClient,
    provider: &str,
    models: &[String],
) -> Result<Option<Accents>, String> {
    let function = format!("provider::{provider}::accents");
    let reply = invoke(
        iii,
        &function,
        json!({ "models": models }),
        ACCENTS_TIMEOUT_MS,
    )
    .await;
    match reply {
        Ok(reply) => serde_json::from_value(reply)
            .map(Some)
            .map_err(|error| error.to_string()),
        Err(error) if is_not_found(&error) => Ok(None),
        Err(error) => Err(describe(&error, &function)),
    }
}

/// The same, for a list of who reads: nothing when nobody answered.
pub async fn accents(iii: &IIIClient, provider: &str, models: &[String]) -> Option<Accents> {
    let told = told_accents(iii, provider, models).await;
    told.unwrap_or_default()
}

/// What providers said of the models that read, for a while: twenty sentences
/// ask once. A provider of before it refuses a setting it does not know, and
/// may take the place of this one, so it is forgotten whenever somebody comes
/// or leaves. Only an answer is kept: who took too long is asked again by the
/// next sentence, and what it said before holds meanwhile.
#[derive(Debug, Default)]
pub struct Told(Mutex<Kept>);

#[derive(Debug, Default)]
struct Kept {
    /// Counts what was forgotten: an answer asked for before it says nothing.
    turn: u64,
    /// By `provider::model`; `None`, it has no such function.
    known: HashMap<String, (Instant, Option<Accents>)>,
}

const TOLD_FRESH: Duration = Duration::from_secs(600);
/// That it has no such function: a provider that just came may still be telling
/// the engine of its functions.
const NOTHING_FRESH: Duration = Duration::from_secs(30);
/// How often it is asked when somebody comes or leaves meanwhile.
const TRIES: usize = 3;

impl Told {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn forget(&self) {
        let mut kept = self.kept();
        kept.turn += 1;
        kept.known.clear();
    }

    /// Whether the provider and the model that `cfg` reads with are told
    /// `accent`.
    pub async fn takes(&self, iii: &IIIClient, cfg: &WorkerConfig, accent: &str) -> bool {
        let asked = cfg.tts.router.model.trim();
        let Some((provider, model)) = asked.split_once("::").filter(|(id, _)| !id.is_empty())
        else {
            return false;
        };
        let said = self.said(iii, asked, (provider, model)).await;
        said.is_some_and(|it| {
            it.told.iter().any(|told| told == model) && it.accents.iter().any(|to| to.tag == accent)
        })
    }

    async fn said(
        &self,
        iii: &IIIClient,
        asked: &str,
        (provider, model): (&str, &str),
    ) -> Option<Accents> {
        for _ in 0..TRIES {
            let (turn, before) = {
                let kept = self.kept();
                (kept.turn, kept.known.get(asked).cloned())
            };
            if let Some((at, said)) = before {
                let fresh = said.as_ref().map_or(NOTHING_FRESH, |_| TOLD_FRESH);
                if at.elapsed() < fresh {
                    return said;
                }
            }
            let answer = told_accents(iii, provider, &[model.to_string()]).await;
            if let Some(said) = self.hears(asked, turn, answer) {
                return said;
            }
        }
        None
    }

    /// What holds after the `answer` to a question of `turn`; `None` when it may
    /// be of who was there before.
    fn hears(
        &self,
        asked: &str,
        turn: u64,
        answer: Result<Option<Accents>, String>,
    ) -> Option<Option<Accents>> {
        let mut kept = self.kept();
        if kept.turn != turn {
            return None;
        }
        Some(match answer {
            Ok(said) => {
                let now = Instant::now();
                kept.known.insert(asked.to_string(), (now, said.clone()));
                said
            }
            Err(error) => {
                tracing::warn!(model = asked, %error, "nobody said which countries it reads with");
                kept.known.get(asked).and_then(|(_, said)| said.clone())
            }
        })
    }
}

/// The voices of one provider, and whether it has more than these.
pub async fn voices(
    iii: &IIIClient,
    provider: &str,
    model: Option<&str>,
    search: Option<&str>,
) -> Result<(Vec<RouterVoice>, bool), Problem> {
    const FUNCTION: &str = "router::voices::list";
    let composite = format!("{provider}::{}", model.unwrap_or_default());
    let failed = |e: &Error| {
        let problem = problem_of(Side::Reading, &composite, FUNCTION, e);
        match problem.code == "key_permission" {
            true => problem.about_the_list(),
            false => problem,
        }
    };
    let mut payload = json!({ "provider": provider, "model": model });
    if let Some(search) = search {
        payload["search"] = json!(search);
    }
    let reply = invoke(iii, FUNCTION, payload, VOICES_TIMEOUT_MS)
        .await
        .map_err(|e| failed(&e))?;
    let wire: WireVoices = serde_json::from_value(reply).map_err(|e| {
        failed(&Error::Handler(format!(
            "router/bad_provider_response: {e}"
        )))
    })?;
    let more = wire.more.iter().any(|named| named == provider);
    Ok((wire.voices, more))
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
    model_problem(&models(iii, modality).await, modality)
}

pub(crate) fn model_problem(
    models: &Result<Vec<RouterSpeechModel>, String>,
    modality: &str,
) -> Option<String> {
    match models {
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
        Err(e) => Some(e.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::problem::WayOut::{self, Again, Choose, Install, Key};

    #[test]
    fn a_router_refusal_leaves_out_the_spoken_text() {
        let error = Error::Remote {
            code: "INVALID_REQUEST".into(),
            message: "Cannot read private words".into(),
            stacktrace: None,
        };
        for (side, function) in [
            (Side::Reading, "router::speak"),
            (Side::Listening, "router::transcribe"),
        ] {
            let problem = problem_of(side, "edge::voice", function, &error);
            assert_eq!(problem.code, "service_failed");
            assert!(!problem.to_string().contains("private"), "{problem}");
        }
        assert_eq!(
            speech_failure("INVALID_REQUEST", "Cannot read private words"),
            "INVALID_REQUEST"
        );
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
            assert_eq!(speech_failure("invocation_failed", message), expected);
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
            transcribe_target(&cfg, Some("de_CH")),
            (Some("elevenlabs::scribe_v2"), Some("de-CH".into()))
        );
        assert_eq!(
            transcribe_target(&cfg, Some("en")),
            (Some("openai::whisper-1"), Some("en".into()))
        );
        assert_eq!(
            transcribe_target(&cfg, None),
            (Some("openai::whisper-1"), None)
        );
        cfg.stt.router.language = "auto".into();
        assert_eq!(
            transcribe_target(&cfg, Some("auto")),
            (Some("openai::whisper-1"), None)
        );
        cfg.stt.router.language = "de_DE".into();
        assert_eq!(
            transcribe_target(&cfg, None),
            (Some("elevenlabs::scribe_v2"), Some("de-DE".into()))
        );
    }

    #[test]
    fn a_provider_that_fails_once_keeps_its_countries() {
        let (told, model) = (Told::default(), "demoai::reader-3");
        let countries = Accents {
            accents: vec![AccentTag {
                tag: "pt-BR".into(),
            }],
            told: vec!["reader-3".into()],
        };
        let late = || Err("it took too long".to_string());
        assert_eq!(told.hears(model, 0, late()), Some(None));
        assert!(told.kept().known.is_empty(), "no answer is none");
        let answer = Ok(Some(countries.clone()));
        let known = Some(Some(countries));
        assert_eq!(told.hears(model, 0, answer.clone()), known);
        assert_eq!(told.hears(model, 0, late()), known);

        // Another may be in its place.
        told.forget();
        assert_eq!(told.hears(model, 0, answer.clone()), None);
        assert_eq!(told.hears(model, 1, late()), Some(None));
        assert_eq!(told.hears(model, 1, Ok(None)), Some(None));
        assert_eq!(told.kept().known.len(), 1, "it has no such function");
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
                accent: None,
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

    fn remote(message: &str) -> Error {
        Error::Remote {
            code: "invocation_failed".into(),
            message: format!("handler error: {message}"),
            stacktrace: None,
        }
    }

    #[test]
    fn a_service_that_fails_says_why_and_what_to_do_never_what_it_answered() {
        for (error, code) in [
            (
                "provider/not_configured: no api_key in the llm-router entry",
                "key_missing",
            ),
            (
                "provider/auth_expired: HTTP 401: Invalid API key secret-tail",
                "key_refused",
            ),
            (
                "provider/permission_denied: HTTP 401: missing_permissions secret-tail",
                "key_permission",
            ),
            (
                "provider/plan_denied: HTTP 403: A paid subscription, secret-tail",
                "plan_denied",
            ),
            (
                "provider/quota_exceeded: HTTP 402: You have 3 credits, secret-tail",
                "credits_over",
            ),
            (
                "provider/rate_limited: HTTP 429: secret-tail",
                "rate_limited",
            ),
            (
                "provider/upstream: error sending request secret-tail",
                "offline",
            ),
            (
                "provider/voice_not_found: HTTP 404: secret-tail",
                "voice_gone",
            ),
            (
                "provider/invalid_input: no voice named \"secret-tail\" on this account",
                "voice_gone",
            ),
            (
                "provider/upstream_transient: HTTP 503: secret-tail",
                "service_failed",
            ),
            (
                "provider/invalid_input: HTTP 422: secret-tail provider/quota_exceeded",
                "service_failed",
            ),
            ("secret-tail", "service_failed"),
        ] {
            let problem = problem_of(
                Side::Reading,
                "elevenlabs::eleven_v3",
                "router::speak",
                &remote(error),
            );
            assert_eq!(problem.code, code, "{error}");
            assert_eq!(problem.service, Some(Service::of("elevenlabs")));
            assert!(problem.message.contains("ElevenLabs"), "{problem}");
            assert!(!problem.to_string().contains("secret-tail"), "{problem}");
        }
        let unknown = Error::Remote {
            code: "router/unknown_provider".into(),
            message: "Provider \"elevenlabs\" is not registered.".into(),
            stacktrace: None,
        };
        let of = |e: &Error| problem_of(Side::Listening, "elevenlabs::scribe_v3", "f", e).code;
        assert_eq!(of(&unknown), "worker_missing");
        assert_eq!(of(&Error::Timeout), "service_failed");
    }

    #[test]
    fn a_worker_is_offered_only_where_it_was_never_added() {
        let eleven = |configured| RouterProvider {
            id: "elevenlabs".into(),
            display_name: "ElevenLabs".into(),
            configured,
            ..RouterProvider::default()
        };
        let speaks = [("elevenlabs".to_string(), "speak".to_string())];
        let two = [
            speaks[0].clone(),
            ("sarvam".to_string(), "speak".to_string()),
        ];
        let of = |standing| Added::of(&[("provider-elevenlabs", standing)], true);
        let (coming, stopped) = (of(Standing::Coming), of(Standing::Stopped));
        let other = Added::of(&[("voice", Standing::Coming)], true);
        let unknown = Added::default();
        let named = Asked::Provider("elevenlabs");
        type Case<'a> = (
            Asked<'a>,
            &'a [RouterProvider],
            &'a [(String, String)],
            &'a Added,
            &'a str,
            &'a [WayOut],
        );
        let cases: [Case; 14] = [
            // Never added.
            (
                named,
                &[],
                &[],
                &other,
                "worker_missing",
                &[Install, Choose],
            ),
            // Not back from a restart yet.
            (named, &[], &[], &coming, "worker_away", &[Again, Choose]),
            (
                named,
                &[eleven(true)],
                &[],
                &coming,
                "worker_away",
                &[Again, Choose],
            ),
            // Failed, or somebody stopped it.
            (named, &[], &[], &stopped, "worker_away", &[Install, Choose]),
            (
                named,
                &[eleven(true)],
                &[],
                &stopped,
                "worker_away",
                &[Install, Choose],
            ),
            // It runs, and the router has not heard of it yet.
            (named, &[], &speaks, &other, "worker_away", &[Again, Choose]),
            // Without Compose, or with a router that knows it from before.
            (
                named,
                &[],
                &[],
                &unknown,
                "worker_away",
                &[Again, Install, Choose],
            ),
            (
                named,
                &[eleven(true)],
                &[],
                &other,
                "worker_away",
                &[Again, Install, Choose],
            ),
            (
                named,
                &[eleven(false)],
                &speaks,
                &unknown,
                "key_missing",
                &[Key, Choose],
            ),
            (
                named,
                &[eleven(true)],
                &speaks,
                &unknown,
                "service_failed",
                &[Again, Choose],
            ),
            // No name in the settings: the only one there is, or nobody.
            (
                Asked::Anybody,
                &[eleven(false)],
                &speaks,
                &unknown,
                "key_missing",
                &[Key, Choose],
            ),
            // The one that failed has no name: it may be another.
            (
                Asked::Unknown,
                &[eleven(false)],
                &speaks,
                &unknown,
                "reading_off",
                &[Choose],
            ),
            (
                Asked::Anybody,
                &[eleven(false)],
                &two,
                &unknown,
                "reading_off",
                &[Choose],
            ),
            (Asked::Anybody, &[], &[], &other, "reading_off", &[Choose]),
        ];
        for (at, (asked, listed, serves, added, code, ways_out)) in cases.iter().enumerate() {
            let problem = why_nobody(Side::Reading, *asked, listed, serves, added);
            assert_eq!(problem.code, *code, "{at}: {problem}");
            assert_eq!(problem.ways_out, *ways_out, "{at}: {problem}");
            assert_eq!(problem.side, Some(Side::Reading));
            let service = problem.service.map(|it| it.name);
            let nobody = *code == "reading_off";
            assert_eq!(service, (!nobody).then(|| "ElevenLabs".into()), "{at}");
            assert_eq!(
                problem.message.contains("stopped"),
                std::ptr::eq(*added, &stopped),
                "{at}"
            );
        }
    }

    #[test]
    fn who_failed_is_who_the_router_says() {
        use Asked::{Anybody, Provider, Unknown};
        let nobody = None;
        let sarvam = Some("sarvam".to_string());
        let named = "router/no_speech_provider: provider \"sarvam\" has no speak surface \
                     (provider::sarvam::speak); choose a speech provider or install one";
        let nameless = "router/no_speech_provider: nobody speaks";
        for (model, only, asked, taken, untold) in [
            ("", &nobody, Anybody, Provider("sarvam"), Unknown),
            ("bulbul", &nobody, Unknown, Provider("sarvam"), Unknown),
            ("::bulbul", &nobody, Unknown, Provider("sarvam"), Unknown),
            (
                "bulbul",
                &sarvam,
                Provider("sarvam"),
                Provider("sarvam"),
                Provider("sarvam"),
            ),
            (
                "elevenlabs::eleven_v3",
                &nobody,
                Provider("elevenlabs"),
                Provider("sarvam"),
                Provider("elevenlabs"),
            ),
        ] {
            assert_eq!(Asked::by(model, only), asked, "{model}");
            assert_eq!(asked.taken(named), taken, "{model}");
            assert_eq!(asked.taken(nameless), untold, "{model}");
        }
    }

    #[test]
    fn a_provider_without_a_key_is_known_by_its_functions() {
        let listed = json!({ "functions": [
            { "function_id": "provider::elevenlabs::speak" },
            { "function_id": "provider::elevenlabs::transcribe" },
            { "function_id": "provider::elevenlabs::speak", "namespace": "other" },
            { "function_id": "provider::anthropic::stream" },
            { "function_id": "provider::odd" }
        ] });
        assert_eq!(
            speech_functions_in(&listed),
            [
                ("elevenlabs".to_string(), "speak".to_string()),
                ("elevenlabs".to_string(), "transcribe".to_string())
            ]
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
        assert_eq!(payload["provider"], "elevenlabs");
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
