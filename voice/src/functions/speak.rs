//! `voice::speak` and `voice::speak::stop` — read text aloud.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use base64::Engine as _;

use super::AppState;
use crate::config::TtsBackend;
use crate::tts::Spoken;

pub const ID: &str = "voice::speak";
pub const DESC: &str = "Synthesize text and return audio_base64 plus mime to the requesting caller. \
                        Every backend (host, piper, openai, router) returns audio for client-side playback; \
                        nothing plays on the worker machine. Markdown formatting is omitted by default; \
                        set text_format=plain for literal text. host uses say/espeak; piper uses a local neural voice, \
                        the one in voice or an installed one of language. duration_secs is the length of the audio.";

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
    /// refuses with the voice to download when there is none.
    #[serde(default)]
    pub language: Option<String>,
}

pub type Response = Spoken;

pub async fn handle(state: &AppState, req: Request) -> Result<Response, String> {
    let cfg = state.cfg.read().await.clone();
    let text = crate::speech_text::prepare(&req.text, req.text_format, cfg.tts.max_speak_chars)?;
    if cfg.tts.backend == TtsBackend::Router {
        let (audio, mime, _model) =
            crate::router::speak(&state.iii, &cfg, &text, req.voice.as_deref()).await?;
        return Ok(Spoken {
            duration_secs: crate::audio::encoded_secs(&audio),
            backend: "router".into(),
            speech_id: format!("s_{}", uuid::Uuid::new_v4().simple()),
            played: false,
            audio_base64: Some(base64::engine::general_purpose::STANDARD.encode(audio)),
            mime: Some(mime),
            ..Spoken::default()
        });
    }
    let cfg = match cfg.tts.backend {
        TtsBackend::Piper => {
            let language = crate::language_choice::tag(req.language.as_deref())?;
            crate::language_choice::reader(&cfg, req.voice.as_deref(), language.as_deref())?
        }
        _ => cfg.as_ref().clone(),
    };
    state
        .speaker
        .speak(&cfg, &text, req.voice.as_deref(), req.rate_wpm)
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
