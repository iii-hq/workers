//! `voice::speak` and `voice::speak::stop` — read text aloud.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use base64::Engine as _;

use super::{AppState, agreed_to};
use crate::config::{TtsBackend, WorkerConfig};
use crate::preset_speech::{self, Ask, Resolved};
use crate::problem::{self, Problem, Side};
use crate::router::Speech;
use crate::speech_settings::check_speed;
use crate::tts::Spoken;
use crate::{language_choice, router};

pub const ID: &str = "voice::speak";
pub const DESC: &str = "Synthesize text and return audio_base64 plus mime to the requesting caller. \
                        Every backend (host, piper, openai, router) returns audio for client-side playback; \
                        nothing plays on the worker machine. Markdown formatting is omitted by default; \
                        set text_format=plain for literal text. host uses say/espeak; piper uses a local neural voice, \
                        the one in voice or an installed one of language. With presets in the speech settings, \
                        the preset (given, else the language's, detected when not given) is read \
                        through router::speak, falling back along its chain; the reply names the \
                        preset and whether it fell back. duration_secs is the length of the audio.";

pub const STOP_ID: &str = "voice::speak::stop";
pub const STOP_DESC: &str = "Legacy server-playback stop (returns stopped=0). Audio is now returned \
                            to the caller; stop its local audio element to stop browser playback.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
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
    /// the configured default. Not together with `preset`. On Piper, the id
    /// of a voice in `voice::models::list`, refused with that voice to
    /// download when it is not installed.
    #[serde(default)]
    pub voice: Option<String>,
    /// Speaking rate in words per minute (host backend).
    #[serde(default)]
    pub rate_wpm: Option<u32>,
    /// BCP-47 language of the text: picks the language's preset, and reaches
    /// the provider as a hint for multilingual voices. Detected among the
    /// configured languages when absent. Without a preset for it, Piper keeps
    /// the configured voice when it speaks the language, else reads with an
    /// installed one that does, and refuses with the voice to download when
    /// there is none. The country chosen for the language
    /// (voice::choices::set, `accents`) then takes the place of its region;
    /// without one, a region asks for no accent.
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
    /// The reading configuration revision from voice::doctor.
    #[serde(default)]
    pub if_tts_revision: Option<u64>,
    /// For queued speech, the router default provider shown by voice::doctor.
    /// Only an exact match for that report can be used.
    #[serde(default)]
    pub if_router_provider: Option<String>,
    /// Require an explicit provider on every possible router attempt.
    #[serde(default)]
    pub require_provider: bool,
    /// Never send this text to a provider, even if a language preset matches.
    #[serde(default)]
    pub local_only: bool,
    /// Refuse a preset whose possible router calls exceed the caller's budget.
    #[serde(default)]
    pub max_attempts: Option<usize>,
    /// Who the person said yes to: the text goes to no other service, and is
    /// refused with `not_agreed` and that service. As in
    /// `voice::dictation::start`; absent, nothing is refused.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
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
        duration_secs: speech
            .duration_secs
            .or_else(|| crate::audio::encoded_secs(&speech.audio)),
        backend: "router".into(),
        speech_id: format!("s_{}", uuid::Uuid::new_v4().simple()),
        played: false,
        audio_base64: Some(base64::engine::general_purpose::STANDARD.encode(&speech.audio)),
        mime: Some(speech.mime),
        provider: Some(speech.provider),
        model: Some(speech.model),
        voice: speech.voice,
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
    if req.if_tts_revision.is_some_and(|v| v != cfg.tts_revision) {
        return Err("The reading configuration changed. Refresh before reading.".into());
    }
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
    if req.require_provider {
        let unbound = match resolved {
            Some(route) => preset_speech::engine_entries(&cfg.speech.presets[&route.preset])
                .any(|entry| crate::router::speech_provider(&entry.model).is_none()),
            None => {
                cfg.tts.backend == TtsBackend::Router
                    && cfg.tts.router.only.is_none()
                    && crate::router::speech_provider(&cfg.tts.router.model).is_none()
            }
        };
        if unbound {
            return Err("Automatic reading needs provider::model for every router attempt. Choose a provider or read manually.".into());
        }
    }
    if let (Some(route), Some(limit)) = (resolved, req.max_attempts)
        && preset_speech::engine_attempts(&cfg.speech.presets[&route.preset]) > limit
    {
        return Err("The voice needs more attempts than requested. Refresh before reading.".into());
    }
    Ok(())
}

/// The configuration as the text leaves by it: a preset reads through the
/// router whatever `tts.backend` is, so it may cost where the backend does not.
fn as_routed<'a>(cfg: &'a WorkerConfig, resolved: Option<&Resolved>) -> Cow<'a, WorkerConfig> {
    if resolved.is_none() {
        return Cow::Borrowed(cfg);
    }
    let mut routed = cfg.clone();
    routed.tts.backend = TtsBackend::Router;
    Cow::Owned(routed)
}

pub async fn handle(state: &AppState, req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    read(state, cfg, req, Reader::Speech).await
}

/// The call driver has already checked the destination for this sentence.
/// Keep its snapshot. A language preset could send the text elsewhere.
pub(crate) async fn for_call(
    state: &AppState,
    cfg: Arc<WorkerConfig>,
    req: Request,
) -> Result<Response, String> {
    read(state, cfg, req, Reader::Call).await
}

enum Reader {
    Speech,
    Call,
}

impl Reader {
    fn preset(
        &self,
        cfg: &WorkerConfig,
        req: &Request,
        text: &str,
    ) -> Result<Option<Resolved>, String> {
        if matches!(self, Self::Call) {
            return Ok(None);
        }
        let ask = Ask {
            preset: req.preset.as_deref(),
            voice: req.voice.as_deref(),
            language: req.language.as_deref(),
        };
        preset_speech::resolve(&cfg.speech, ask, text)
    }
}

async fn read(
    state: &AppState,
    cfg: Arc<WorkerConfig>,
    mut req: Request,
    reader: Reader,
) -> Result<Response, String> {
    if let Some(speed) = req.speed {
        check_speed("speed", speed)?;
    }
    let format = std::mem::take(&mut req.text_format);
    let text = crate::speech_text::prepare(&req.text, format, cfg.tts.max_speak_chars)?;
    let resolved = reader.preset(&cfg, &req, &text)?;
    let mut cfg = cfg;
    if resolved.is_none()
        && req.require_provider
        && cfg.tts.backend == TtsBackend::Router
        && let Some(expected) = &req.if_router_provider
    {
        // Only pin a provider the worker reported. Keep the configured model,
        // including an empty one so the provider uses its own default.
        let provider = state.settings.chat.pinned(cfg.tts_revision, expected)?;
        Arc::make_mut(&mut cfg).tts.router.only = Some(provider);
    }
    check_route(&req, &cfg, resolved.as_ref())?;
    if cfg.tts.backend == TtsBackend::Off {
        return Err(Problem::off(Side::Reading).into());
    }
    if matches!(reader, Reader::Speech) {
        let routed = as_routed(&cfg, resolved.as_ref());
        state.refuse_paid_step(ID, &routed, Side::Reading).await?;
    }
    let agreed = crate::agreed::Agreed::from(req.agreed.take());
    if let Some(resolved) = resolved {
        // Check the whole reachable chain before sending text anywhere.
        // Each qualified id also pins its provider on the router request.
        if agreed.is_told() {
            let preset = &cfg.speech.presets[&resolved.preset];
            for entry in preset_speech::engine_entries(preset) {
                let provider = crate::router::speech_provider(&entry.model)
                    .ok_or_else(|| Problem::nobody_can_tell(Side::Reading))?;
                crate::agreed::may_have(&state.iii, Side::Reading, &agreed, provider).await?;
            }
        }
        return speak_preset(state, &cfg, &req, &text, resolved).await;
    }
    if req.require_provider && cfg.tts.backend == TtsBackend::Router {
        let provider = cfg
            .tts
            .router
            .only
            .as_deref()
            .or_else(|| crate::router::speech_provider(&cfg.tts.router.model))
            .ok_or_else(|| Problem::nobody_can_tell(Side::Reading))?;
        crate::agreed::may_have(&state.iii, Side::Reading, &agreed, provider).await?;
        let provider = provider.to_owned();
        Arc::make_mut(&mut cfg).tts.router.only = Some(provider);
    } else {
        cfg = agreed_to(state, cfg, Side::Reading, &agreed).await?;
    }
    // The country that was chosen for the language of the text; one that merely
    // came with the call asks for nothing that is paid for. A preset has its
    // own voice and settings, and never gets here.
    let accent = language_choice::accent_for(&cfg.tts.accents, req.language.as_deref());
    let say = Say {
        text: &text,
        voice: req.voice.as_deref(),
        language: accent.as_deref().or(req.language.as_deref()),
        accent: accent.as_deref(),
        speed: speed_for(&req, &cfg),
        rate_wpm: req.rate_wpm,
        words: req.words,
    };
    say_with(state, &cfg, say).await
}

/// One text, ready to be read.
pub(super) struct Say<'a> {
    pub text: &'a str,
    pub voice: Option<&'a str>,
    pub language: Option<&'a str>,
    /// The country to read with, in the language of the text. Of a voice that
    /// was not named, it picks the voice; a model that can be told it is.
    pub accent: Option<&'a str>,
    pub speed: Option<f64>,
    pub rate_wpm: Option<u32>,
    /// Ask the router for per-word timings.
    pub words: bool,
}

/// Read it with the voice that `cfg` names, whatever presets there are.
pub(super) async fn say_with(
    state: &AppState,
    cfg: &WorkerConfig,
    req: Say<'_>,
) -> Result<Spoken, String> {
    let text = req.text;
    if cfg.tts.backend == TtsBackend::Router {
        let told = match req.accent {
            Some(accent) => state.desk.told.takes(&state.iii, cfg, accent).await,
            None => false,
        };
        let opts = router::SpeakOptions {
            voice: req.voice,
            language: req.language,
            accent: req.accent.filter(|_| told),
            speed: req.speed,
            words: req.words,
            ..crate::router::SpeakOptions::default()
        };
        let speech = router::speak(&state.iii, cfg, text, opts).await?;
        return Ok(spoken(speech));
    }
    let unnamed = req.voice.is_none_or(|voice| voice.trim().is_empty());
    let accent = req.accent.filter(|_| unnamed);
    let mut voice = req.voice.map(str::to_string);
    let cfg = match cfg.tts.backend {
        TtsBackend::Piper => {
            let language = language_choice::tag(req.language)?;
            match accent.and_then(|accent| language_choice::from_there(cfg, accent)) {
                Some(cfg) => cfg,
                None => language_choice::reader(cfg, req.voice, language.as_deref())?,
            }
        }
        TtsBackend::Host if accent.is_some() => {
            let voices = state.desk.host_voices().await;
            let accent = accent.unwrap_or_default();
            voice = language_choice::computers_voice(&voices, &cfg.tts.voice, accent).or(voice);
            cfg.clone()
        }
        _ => crate::address::with_key(&state.iii, cfg, Side::Reading).await?,
    };
    state
        .speaker
        .speak(&cfg, text, voice.as_deref(), req.rate_wpm)
        .await
}

/// What a preset that did not read answers: every failure in words, in one
/// object a client can act on. The preset's own voice comes first, so what to
/// do is about the first service that failed.
fn preset_failure(error: String, first: Option<Problem>) -> String {
    match first {
        Some(problem) => String::from(Problem {
            message: error,
            ..problem
        }),
        None => error,
    }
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
    let first_problem = Mutex::new(None);
    let problems = &first_problem;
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
                accent: None,
                speed,
                settings: entry.settings.as_ref(),
                words,
            };
            let spoken = crate::router::speak(&state.iii, cfg, text, opts).await;
            spoken.map_err(|error| {
                let (words, problem) = problem::told(&error);
                if let Some(problem) = problem {
                    let mut first = problems.lock().unwrap_or_else(PoisonError::into_inner);
                    first.get_or_insert(problem);
                }
                words
            })
        }
    })
    .await;
    let first_problem = first_problem
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let walked = walked.map_err(|error| preset_failure(error, first_problem))?;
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
        let route = Reader::Speech.preset(&cfg, &req, &req.text).unwrap();
        assert!(
            Reader::Call
                .preset(&cfg, &req, &req.text)
                .unwrap()
                .is_none()
        );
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
        allowed.if_tts_revision = Some(cfg.tts_revision + 1);
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_err());
        allowed.if_tts_revision = Some(cfg.tts_revision);
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_ok());
        cfg.speech.version += 1;
        assert!(check_route(&allowed, &cfg, route.as_ref()).is_err());
    }

    #[test]
    fn queued_reading_checks_all_reachable_providers_before_the_first_attempt() {
        let mut cfg = WorkerConfig::default();
        cfg.tts.backend = TtsBackend::Piper;
        cfg.speech = serde_json::from_value(serde_json::json!({
            "presets":{"reader":{"chain":[
                {"model":"device","where":"device"}, {"model":"a::one"}, {"model":"bare"}
            ]}}
        }))
        .unwrap();
        let route = Resolved {
            preset: "reader".into(),
            language: None,
        };
        let queued = Request {
            require_provider: true,
            ..Request::default()
        };
        assert!(check_route(&Request::default(), &cfg, Some(&route)).is_ok());
        assert!(check_route(&queued, &cfg, Some(&route)).is_err());
        cfg.speech.presets.get_mut("reader").unwrap().fallback =
            crate::speech_settings::Fallback::Fail;
        assert!(check_route(&queued, &cfg, Some(&route)).is_ok());
        assert!(check_route(&queued, &cfg, None).is_ok());
        cfg.tts.backend = TtsBackend::Router;
        cfg.tts.router.model = "bare".into();
        assert!(check_route(&queued, &cfg, None).is_err());
        cfg.tts.router.model = "a::one".into();
        assert!(check_route(&queued, &cfg, None).is_ok());
    }

    #[test]
    fn a_preset_leaves_through_the_router_on_any_backend() {
        let resolved = Resolved {
            preset: "reader".into(),
            language: None,
        };
        for backend in [TtsBackend::Host, TtsBackend::Piper, TtsBackend::Openai] {
            let mut cfg = WorkerConfig::default();
            cfg.tts.backend = backend;
            assert_eq!(as_routed(&cfg, None).tts.backend, backend);
            let routed = as_routed(&cfg, Some(&resolved));
            assert_eq!(routed.tts.backend, TtsBackend::Router);
            assert!(routed.tts.backend.is_elsewhere());
        }
    }

    #[test]
    fn the_length_is_what_the_router_says_else_measured() {
        let speech = Speech {
            audio: crate::audio::encode_wav(&[0.0; 16_000], 16_000).unwrap(),
            mime: "audio/wav".into(),
            provider: "edge".into(),
            model: "edge".into(),
            voice: None,
            duration_secs: Some(1.5),
            words: Some(serde_json::json!([{ "text": "Hi" }])),
            characters_billed: Some(2),
        };
        let told = spoken(speech.clone());
        assert_eq!(told.duration_secs, Some(1.5));
        assert_eq!(told.words.unwrap()[0]["text"], "Hi");
        assert_eq!(told.characters_billed, Some(2));
        let measured = spoken(Speech {
            duration_secs: None,
            ..speech
        });
        assert_eq!(measured.duration_secs, Some(1.0));
    }

    #[test]
    fn a_failed_preset_is_one_object_with_every_failure_in_words() {
        use crate::problem::{Fault, Service};
        let first = Problem::service(Side::Reading, Service::of("elevenlabs"), Fault::KeyMissing);
        let words = "every preset attempt failed: chain entry 1: no key; chain entry 2: offline";
        let error = preset_failure(words.into(), Some(first.clone()));
        let problem = Problem::of(&error).expect("one object");
        assert_eq!(problem.message, words);
        assert_eq!(problem.code, first.code);
        assert_eq!(problem.ways_out, first.ways_out);
        assert_eq!(preset_failure("plain".into(), None), "plain");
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
