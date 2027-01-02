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
use crate::problem::{Fault, Problem, Service, Side, known};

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

/// A missing or contradictory entry does not establish locality.
pub(crate) fn is_local(listed: &[RouterProvider], id: &str) -> bool {
    let mut matching = listed.iter().filter(|it| it.id == id);
    matching.next().is_some_and(RouterProvider::is_local) && matching.next().is_none()
}

#[derive(Debug, Deserialize)]
struct WireProviders {
    #[serde(default)]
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
    // Even a code-shaped token can repeat the recognizer prompt.
    let problem = Problem::service(side, service, fault(&text));
    tracing::warn!(function_id, code = %problem.code, "a speech service failed");
    problem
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

    /// The one that the router took by itself, in its own sentence. It hands on
    /// what a provider says as it is, so the sentence may be a provider's, with
    /// words of the person in it: only a name that `is_one` counts.
    fn taken(self, error: &'a str, is_one: impl Fn(&str) -> bool) -> Self {
        let id = error
            .split_once("provider \"")
            .and_then(|(_, it)| it.split_once('"'))
            .map(|(id, _)| id);
        match (id.filter(|id| is_one(id)), self) {
            (Some(id), _) | (None, Self::Provider(id)) => Self::Provider(id),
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
    let took = match code_in(&text) {
        Some("router/no_speech_provider") => Some(text.as_str()),
        Some("router/no_provider_for_model" | "router/unknown_provider") => None,
        _ if problem.code == "worker_missing" => None,
        _ => return problem,
    };
    let why = tokio::time::timeout_at(deadline, nobody_took(iii, side, asked, took)).await;
    // Without the engine only the providers that Voice knows by itself count.
    let by_itself = || took.map_or(asked, |it| asked.taken(it, |id| known(id).is_some()));
    why.unwrap_or_else(|_| match by_itself() {
        _ if is_not_found(error) => Problem::not_here(side, None, None),
        Asked::Provider(id) => Problem::not_here(side, Some(Service::of(id)), None),
        Asked::Anybody | Asked::Unknown => Problem::nobody(side),
    })
}

/// Why the router has nobody for `side`.
pub async fn nobody(iii: &IIIClient, side: Side, asked: Asked<'_>) -> Problem {
    nobody_took(iii, side, asked, None).await
}

/// [`nobody`], with what the router says when it `took` somebody by itself.
async fn nobody_took(iii: &IIIClient, side: Side, asked: Asked<'_>, took: Option<&str>) -> Problem {
    let project = Project::default();
    let (listed, serves, added) = tokio::join!(
        invoke(iii, PROVIDERS, json!({}), LOOK_TIMEOUT_MS),
        speech_functions(iii),
        project.look(iii),
    );
    let listed = listed.map(|reply| {
        serde_json::from_value(reply).map_or_else(|_| vec![], |it: WireProviders| it.providers)
    });
    let is_one = |id: &str| {
        known(id).is_some()
            || serves.iter().any(|(it, _)| it == id)
            || added.has(&format!("provider-{id}"))
            || listed.iter().flatten().any(|it| it.id == id)
    };
    let asked = took.map_or(asked, |it| asked.taken(it, is_one));
    let listed = match listed {
        Ok(listed) => listed,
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
fn for_one(mut payload: Value, only: Option<&str>) -> Value {
    if let Some(provider) = only {
        payload["provider"] = json!(provider);
    }
    payload
}

/// Without words to listen for the request is the one of before: a service may
/// charge more for a recording with them.
fn put_terms(payload: &mut Value, terms: &[String]) {
    if !terms.is_empty() {
        payload["terms"] = json!(terms);
    }
}

fn non_empty(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// `router::transcribe_live`, one call a sentence.
pub struct LiveSpeech {
    iii: Arc<IIIClient>,
    cfg: Arc<WorkerConfig>,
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
    pub fn new(iii: Arc<IIIClient>, cfg: Arc<WorkerConfig>, language: Option<String>) -> Self {
        Self {
            iii,
            model: cfg.stt.router.model.trim().to_string(),
            only: cfg.stt.router.only.clone(),
            language: language.or_else(|| non_empty(&cfg.stt.router.language).map(str::to_string)),
            cfg,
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
        let (only, cfg) = (self.only.clone(), self.cfg.clone());
        Box::pin(async move {
            let pipe = json!({ "buffer_size": null });
            let (pipe, terms) =
                tokio::try_join!(call(&iii, CREATE, pipe, LOOK_TIMEOUT_MS), async {
                    Ok(crate::names::for_live_words(&iii, &cfg, language.as_deref()).await)
                },)?;
            let read = serde_json::from_value(pipe["reader"].clone())
                .map_err(|e| format!("{CREATE} answered an unexpected shape: {e}"))?;
            let mut partials = InputStream::from_ref(read, &iii)
                .map_err(|e| e.to_string())?
                .messages::<WirePartial>();
            let mut payload = json!({
                "model": model,
                "audio": InputStream::from_stream(sound),
                "sample_rate": TARGET_SAMPLE_RATE,
                "partials": pipe["writer"],
                "language": language,
            });
            put_terms(&mut payload, &terms.words);
            let payload = for_one(payload, only.as_deref().or(terms.pin.as_deref()));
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
                .map_err(|_| format!("{FUNCTION} answered an unexpected shape"))?;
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
    let language = language
        .and_then(non_empty)
        .or_else(|| non_empty(&cfg.stt.router.language));
    // The dictionary's words, as hints for providers that take a prompt, and
    // with the person's names for those that listen for words.
    let ((terms, dictionary), audio) = tokio::join!(
        biased;
        crate::names::for_request(iii, cfg, language),
        async { base64::engine::general_purpose::STANDARD.encode(wav) },
    );
    let prompt = dictionary.hints(language);
    let router = &cfg.stt.router;
    let mut payload = json!({
        "model": non_empty(&router.model),
        "audio_base64": audio,
        "mime": "audio/wav",
        "language": language,
    });
    if let Some(prompt) = prompt {
        payload["prompt"] = json!(prompt);
    }
    put_terms(&mut payload, &terms.words);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let reply = invoke(
        iii,
        "router::transcribe",
        for_one(payload, router.only.as_deref().or(terms.pin.as_deref())),
        timeout_ms,
    )
    .await;
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) => {
            let asked = (router.model.as_str(), &router.only);
            let function_id = "router::transcribe";
            let why = untaken(iii, Side::Listening, asked, function_id, &e, deadline);
            return Err(why.await.into());
        }
    };
    let wire: WireTranscript = serde_json::from_value(reply)
        .map_err(|_| "router::transcribe answered an unexpected shape".to_string())?;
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
    /// The country to read with, for a provider and a model that are told it
    /// ([`takes_accent`]).
    pub accent: Option<&'a str>,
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
    if let Some(accent) = opts.accent {
        // What the router hands to the provider as it came.
        payload["settings"] = json!({ "accent": accent });
    }
    if let Some(speed) = opts.speed {
        payload["speed"] = json!(speed);
    }
    for_one(payload, cfg.tts.router.only.as_deref())
}

/// Speak `text` through `router::speak`. Returns the audio bytes, their
/// MIME type and the `provider::model` that produced them.
pub async fn speak(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    text: &str,
    opts: SpeakOptions<'_>,
) -> Result<(Vec<u8>, String, String), String> {
    let deadline = Instant::now() + Duration::from_millis(SPEAK_TIMEOUT_MS);
    let reply = invoke(
        iii,
        "router::speak",
        speak_payload(cfg, text, opts),
        SPEAK_TIMEOUT_MS,
    )
    .await;
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) => {
            let asked = (cfg.tts.router.model.as_str(), &cfg.tts.router.only);
            let why = untaken(iii, Side::Reading, asked, "router::speak", &e, deadline);
            return Err(why.await.into());
        }
    };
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

/// Every provider the router knows, speech or not. `None`: no router.
pub async fn providers(iii: &IIIClient) -> Option<Vec<RouterProvider>> {
    let reply = invoke(iii, PROVIDERS, json!({}), LOOK_TIMEOUT_MS)
        .await
        .ok()?;
    providers_in(reply)
}

pub(crate) fn providers_in(reply: Value) -> Option<Vec<RouterProvider>> {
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
    use crate::problem::WayOut::{self, Again, Choose, Install, Key};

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

    fn remote(message: &str) -> Error {
        Error::Remote {
            code: "invocation_failed".into(),
            message: format!("handler error: {message}"),
            stacktrace: None,
        }
    }

    #[test]
    fn a_request_without_words_to_listen_for_is_the_one_of_before() {
        let mut payload = json!({ "language": "en" });
        put_terms(&mut payload, &[]);
        assert_eq!(payload, json!({ "language": "en" }));
        put_terms(&mut payload, &["Acme Web".to_owned()]);
        assert_eq!(payload["terms"], json!(["Acme Web"]));
    }

    #[test]
    fn service_errors_keep_known_codes_and_omit_private_text_from_replies_and_logs() {
        struct LogWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for LogWriter {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let buffer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || LogWriter(buffer.clone()))
            .finish();
        // Exercise the shared warning callsite under one scoped subscriber.
        let _guard = tracing::subscriber::set_default(subscriber);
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
            ("provider/private_name", "service_failed"),
            ("router/private_name", "service_failed"),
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
            assert!(!problem.to_string().contains("private_name"), "{problem}");
        }
        let unknown = Error::Remote {
            code: "router/unknown_provider".into(),
            message: "Provider \"elevenlabs\" is not registered.".into(),
            stacktrace: None,
        };
        let of = |e: &Error| problem_of(Side::Listening, "elevenlabs::scribe_v3", "f", e).code;
        assert_eq!(of(&unknown), "worker_missing");
        assert_eq!(of(&Error::Timeout), "service_failed");

        let output = String::from_utf8(log.lock().unwrap().clone()).unwrap();
        assert!(output.contains("service_failed") && output.contains("offline"));
        assert!(!output.contains("private_name"));
        assert!(!output.contains("secret-tail"));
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
            assert_eq!(asked.taken(named, |id| id == "sarvam"), taken, "{model}");
            assert_eq!(asked.taken(nameless, |_| true), untold, "{model}");
            // No provider has that name.
            assert_eq!(asked.taken(named, |_| false), untold, "{model}");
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
