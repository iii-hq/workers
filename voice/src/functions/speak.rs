//! `voice::speak` and `voice::speak::stop` — read text aloud.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use base64::Engine as _;

use super::{AppState, agreed_to};
use crate::config::{TtsBackend, WorkerConfig};
use crate::problem::{Part, Problem, Side};
use crate::tts::Spoken;
use crate::{language_choice, router};

pub const ID: &str = "voice::speak";
pub const DESC: &str = "Synthesize text and return audio_base64 plus mime to the requesting caller. \
                        Every backend (host, piper, openai, router) returns audio for client-side playback; \
                        nothing plays on the worker machine. Markdown formatting is omitted by default; \
                        set text_format=plain for literal text. host uses say/espeak; piper uses a local neural voice, \
                        the one in voice or an installed one of language. duration_secs is the length of the audio; \
                        words=true also asks when each word is said, which some router voices know.";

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
    /// Voice name for the backend; empty uses the configured default. On
    /// Piper, the id of a voice in `voice::models::list`, refused with that
    /// voice to download when it is not installed.
    #[serde(default)]
    pub voice: Option<String>,
    /// Speaking rate in words per minute (host backend).
    #[serde(default)]
    pub rate_wpm: Option<u32>,
    /// BCP-47 language of the text. Piper keeps the configured voice when it
    /// speaks the language, else reads with an installed one that does, and
    /// refuses with the voice to download when there is none. On the router
    /// backend it reaches the provider, for multilingual voices. The country
    /// chosen for the language (voice::choices::set, `accents`) takes the place
    /// of its region; without one, a region asks for no accent.
    #[serde(default)]
    pub language: Option<String>,
    /// Speaking-rate multiplier from 0.25 to 4.0; 1.0 is the voice's own
    /// pace (router backend).
    #[serde(default)]
    pub speed: Option<f64>,
    /// Ask when each word is said, for a reader that shows the words (router
    /// backend). A voice that doesn't know answers without `words`.
    #[serde(default)]
    pub words: bool,
    /// Who the person said yes to: the text goes to no other service, and is
    /// refused with `not_agreed` and that service. As in
    /// `voice::dictation::start`; absent, nothing is refused.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
    /// The text is an answer in a voice chat: then the switch of voice chat
    /// (`parts` of the configuration) counts, and not the one of reading aloud.
    #[serde(default)]
    pub voice_chat: bool,
}

/// The slowest and fastest speaking rates a caller may ask for.
pub const SPEED_RANGE: std::ops::RangeInclusive<f64> = 0.25..=4.0;

/// Refuse a speed no provider can mean.
pub fn check_speed(speed: Option<f64>) -> Result<(), String> {
    match speed {
        Some(speed) if !(speed.is_finite() && SPEED_RANGE.contains(&speed)) => Err(format!(
            "speed must be between {} and {}, got {speed}",
            SPEED_RANGE.start(),
            SPEED_RANGE.end()
        )),
        _ => Ok(()),
    }
}

pub type Response = Spoken;

pub async fn handle(state: &AppState, req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    let (is_on, part) = if req.voice_chat {
        (cfg.parts.voice_chat, Part::VoiceChat)
    } else {
        (cfg.parts.read_aloud, Part::ReadAloud)
    };
    if !is_on {
        return Err(Problem::switched_off(part).into());
    }
    state.refuse_paid_step(ID, &cfg, Side::Reading).await?;
    check_speed(req.speed)?;
    let agreed = req.agreed.clone().into();
    let cfg = agreed_to(state, cfg, Side::Reading, &agreed).await?;
    read(state, &cfg, req).await
}

/// Read it with what `cfg` names.
pub(crate) async fn read(
    state: &AppState,
    cfg: &WorkerConfig,
    req: Request,
) -> Result<Response, String> {
    let text = crate::speech_text::prepare(&req.text, req.text_format, cfg.tts.max_speak_chars)?;
    // The country that was chosen for the language of the text; one that merely
    // came with the call asks for nothing that is paid for.
    let accent = language_choice::accent_for(&cfg.tts.accents, req.language.as_deref());
    let say = Say {
        text: &text,
        voice: req.voice.as_deref(),
        language: accent.as_deref().or(req.language.as_deref()),
        accent: accent.as_deref(),
        speed: req.speed,
        rate_wpm: req.rate_wpm,
        words: req.words,
    };
    say_with(state, cfg, say).await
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
    /// Ask when each word is said.
    pub words: bool,
}

/// Read it with the voice that `cfg` names.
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
        };
        let speech = router::speak(&state.iii, cfg, text, opts).await?;
        return Ok(Spoken {
            duration_secs: crate::audio::encoded_secs(&speech.audio),
            backend: "router".into(),
            speech_id: format!("s_{}", uuid::Uuid::new_v4().simple()),
            played: false,
            audio_base64: Some(base64::engine::general_purpose::STANDARD.encode(speech.audio)),
            mime: Some(speech.mime),
            // A reader goes by the length of the audio without them.
            words: speech
                .words
                .and_then(|words| serde_json::from_value(words).ok()),
            ..Spoken::default()
        });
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
        assert!(check_speed(None).is_ok());
        assert!(check_speed(Some(1.0)).is_ok());
        assert!(check_speed(Some(0.25)).is_ok());
        assert!(check_speed(Some(4.0)).is_ok());
        for bad in [0.0, -1.0, 0.2, 4.5, f64::NAN, f64::INFINITY] {
            assert!(check_speed(Some(bad)).is_err(), "{bad}");
        }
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
