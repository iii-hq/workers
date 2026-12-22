//! `voice::call::*`: the live side chat of the Chat, spoken. The loop is in
//! [`crate::call`]; here is its surface.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::AppState;
use crate::audio::TARGET_SAMPLE_RATE;
use crate::call::driver::{Refused, Start, ask, waiting};
use crate::call::machine::{LONGEST_SECS, NO_AUDIO_SECS, SILENCE_SECS};
use crate::call::{CallState, CallTurn, EndReason, Playing, tap};
use crate::config::{TtsBackend, WorkerConfig};
use crate::language_choice;
use crate::session::validate_output_function_id;

pub const START_ID: &str = "voice::call::start";
pub const START_DESC: &str = "Start a spoken call in a side chat of the harness \
                              (harness::side-chat::open): what the person says is sent to it, and \
                              the reply is read aloud sentence by sentence while it is written. Every \
                              step goes to output_function_id, with the sound, and to voice::on-call, \
                              without it. Approvals are never given by voice: they come in the event \
                              and are answered by touch. The call ends by itself after two minutes of \
                              silence, five while something waits for a tap, 15 seconds without \
                              audio, or an hour.";

pub const PUSH_ID: &str = "voice::call::push";
pub const PUSH_DESC: &str = "Feed one chunk of 16 kHz mono 16-bit PCM (base64, at most 64 KiB) to a \
                             call, and say what the speaker is at. Chunks carry a rising seq; ~100 ms \
                             a chunk is right. A muted microphone pushes an empty chunk at least \
                             every 5 seconds, or the call ends.";

pub const CUT_ID: &str = "voice::call::cut";
pub const CUT_DESC: &str = "Cut the agent short in a call: the speech and the running turn stop, and \
                            the next thing said tells the agent how far it was heard. A turn that \
                            waits for an approval is left waiting.";

pub const STOP_ID: &str = "voice::call::stop";
pub const STOP_DESC: &str = "End a call and return what was said and done in it. The turn that runs \
                             is stopped first; one that waits for an approval is left waiting, so the \
                             approval stays answerable in the side chat. Asked again within ten \
                             minutes, it answers the same.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartRequest {
    /// The side chat of the harness the call runs in.
    pub session_id: String,
    /// Function that receives every event of the call, with the sound.
    /// Deliveries may arrive out of order: order them by `seq`.
    pub output_function_id: String,
    /// BCP-47 language of both sides, such as `en` or `pt-BR`. Refused, with
    /// the model to download, when nothing installed writes or speaks it.
    #[serde(default)]
    pub language: Option<String>,
    /// The voice that reads, as in `voice::speak`.
    #[serde(default)]
    pub voice: Option<String>,
    /// Sample rate of the audio the caller will push. Only 16000 is accepted.
    #[serde(default)]
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartResponse {
    pub call_id: String,
    pub session_id: String,
    /// The models that write what the person says.
    pub model: String,
    pub sample_rate: u32,
    /// `false`: words come one sentence at a time, once its silence closes it.
    pub live_words: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// The Piper voice that reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// The call ends after this long with nobody speaking and the agent idle;
    /// after five minutes while something waits for a tap.
    pub ends_after_silence_secs: u32,
    /// The call ends after this long without a push.
    pub ends_without_audio_secs: u32,
    /// The longest a call may take.
    pub ends_after_secs: u32,
}

/// A refusal the app can act on: one JSON object, as the harness's are.
fn refusal(code: &str, message: impl Into<String>) -> String {
    json!({ "code": code, "message": message.into() }).to_string()
}

fn refused(call_id: &str, refused: Refused) -> String {
    match refused {
        Refused::NotFound => refusal(
            "call_not_found",
            format!("no call `{call_id}`; start one with voice::call::start"),
        ),
        Refused::Ended(reason, duration_secs) => json!({
            "code": "call_ended",
            "message": "the call has ended; voice::call::stop returns its turns",
            "reason": reason,
            "duration_secs": (duration_secs * 10.0).round() / 10.0,
        })
        .to_string(),
        Refused::Other(message) => message,
    }
}

/// The side chat exists and is one, and this harness can say what waits for
/// the person: without that, words would go to the agent over an approval.
async fn check_side_chat(state: &AppState, session_id: &str) -> Result<(), String> {
    let missing = |error: &str| {
        // iii has no such function: the worker is not there, or is too old.
        error
            .to_lowercase()
            .contains("function_not_found")
            .then(|| {
                refusal(
                    "harness_missing",
                    "a call needs the harness and session-manager workers, up to date",
                )
            })
    };
    let session = ask(
        &state.iii,
        "session::get",
        json!({ "session_id": session_id }),
        5_000,
    )
    .await
    .map_err(|error| missing(&error).unwrap_or(error))?;
    let metadata = &session["meta"]["metadata"];
    let of = |key: &str| metadata[key].as_str().is_some_and(|id| !id.is_empty());
    // The question kind is a one-shot of the harness, not a conversation.
    if !of("side_chat_of") || of("side_chat_question") {
        return Err(refusal(
            "not_a_side_chat",
            format!("`{session_id}` is not a side chat; open one with harness::side-chat::open"),
        ));
    }
    waiting(&state.iii, session_id)
        .await
        .map(|_| ())
        .map_err(|error| missing(&error).unwrap_or(error))
}

/// Reading aloud works, in this language and voice. Answers the Piper voice.
async fn check_voice(
    state: &AppState,
    cfg: &WorkerConfig,
    voice: Option<&str>,
    language: Option<&str>,
) -> Result<Option<String>, String> {
    let (reader, problem) = match cfg.tts.backend {
        TtsBackend::Piper => {
            let cfg = language_choice::reader(cfg, voice, language)?;
            let problem = crate::tts::piper_paths(&cfg).err();
            (Some(cfg.tts.piper.model), problem)
        }
        TtsBackend::Off => (
            None,
            Some("Reading aloud is off; choose a voice in Voice → Setup".to_string()),
        ),
        TtsBackend::Host => (
            None,
            crate::tts::host_command()
                .is_none()
                .then(|| "The engine's machine has no say or espeak".to_string()),
        ),
        TtsBackend::Openai => (
            None,
            cfg.tts
                .openai
                .base_url
                .trim()
                .is_empty()
                .then(|| "tts.openai.base_url is empty".to_string()),
        ),
        TtsBackend::Router => (None, crate::router::problem(&state.iii, "tts").await),
    };
    match problem {
        Some(problem) => Err(refusal("voice_unavailable", problem)),
        None => Ok(reader),
    }
}

pub async fn start(state: &Arc<AppState>, req: StartRequest) -> Result<StartResponse, String> {
    if let Some(rate) = req.sample_rate
        && rate != TARGET_SAMPLE_RATE
    {
        return Err(format!(
            "sample_rate {rate} is not supported; resample to {TARGET_SAMPLE_RATE} Hz before pushing"
        ));
    }
    validate_output_function_id(&req.output_function_id)?;
    let language = language_choice::tag(req.language.as_deref())?;
    let voice = req.voice.filter(|voice| !voice.trim().is_empty());
    let cfg = state.cfg.read().await.clone();
    // What costs nothing first: the speech model loads last.
    check_side_chat(state, &req.session_id).await?;
    let reader = check_voice(state, &cfg, voice.as_deref(), language.as_deref()).await?;
    // Without a language the live model hears English, unless the voice that
    // reads is known to speak another.
    let spoken = language.as_deref().or_else(|| {
        let voice = reader.as_deref().and_then(crate::models::find)?;
        voice.languages.first().copied()
    });
    let tap = tap::sentence(spoken.unwrap_or("en"));
    let (call, session) = state
        .calls
        .start(
            state,
            Start {
                session_id: req.session_id,
                output_function_id: req.output_function_id,
                language: language.clone(),
                voice: voice.clone(),
                tap,
                most: cfg.max_sessions,
            },
        )
        .await?;
    let session = session.lock().await;
    Ok(StartResponse {
        call_id: call.id.clone(),
        session_id: call.session_id.clone(),
        model: session.model.clone(),
        sample_rate: TARGET_SAMPLE_RATE,
        live_words: session.live_words(),
        language,
        voice: reader.or(voice),
        ends_after_silence_secs: SILENCE_SECS as u32,
        ends_without_audio_secs: NO_AUDIO_SECS as u32,
        ends_after_secs: LONGEST_SECS as u32,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PushRequest {
    pub call_id: String,
    /// Rising per-call counter; a chunk not after the last accepted one is
    /// rejected.
    pub seq: u64,
    /// Little-endian signed 16-bit PCM, 16 kHz mono, base64. Empty while the
    /// microphone is muted.
    pub pcm16_base64: String,
    /// The sentence that plays and how far into it: it is how the agent
    /// knows how far it was heard. Absent while nothing plays.
    #[serde(default)]
    pub playing: Option<Playing>,
    /// "That's all": close the person's sentence now, without waiting for
    /// their silence.
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PushResponse {
    pub accepted: bool,
    pub seq: u64,
    /// Milliseconds of audio this chunk held.
    pub queued_ms: u32,
    /// Who has the floor.
    pub state: CallState,
}

pub async fn push(state: &AppState, req: PushRequest) -> Result<PushResponse, String> {
    let refused = |error| refused(&req.call_id, error);
    let call = state.calls.get(&req.call_id).map_err(refused)?;
    let pushed = call
        .push(state, req.seq, &req.pcm16_base64, req.playing, req.done)
        .await
        .map_err(refused)?;
    Ok(PushResponse {
        accepted: true,
        seq: req.seq,
        queued_ms: pushed.queued_ms,
        state: pushed.state,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CutRequest {
    pub call_id: String,
    /// The sentence that was playing and how far into it.
    #[serde(default)]
    pub playing: Option<Playing>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CutResponse {
    pub state: CallState,
    /// The end of what was heard of the reply. Absent when nothing was, or
    /// when there was nothing to cut.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heard: Option<String>,
}

pub async fn cut(state: &AppState, req: CutRequest) -> Result<CutResponse, String> {
    let refused = |error| refused(&req.call_id, error);
    let call = state.calls.get(&req.call_id).map_err(refused)?;
    let (state, heard) = call.cut(req.playing).await.map_err(refused)?;
    Ok(CutResponse { state, heard })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub call_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopResponse {
    pub call_id: String,
    pub session_id: String,
    /// Why it ended: `stopped`, unless it had ended before.
    pub reason: EndReason,
    pub duration_secs: f64,
    /// What was said and done, in order. The agent's words are what was
    /// heard of them.
    pub turns: Vec<CallTurn>,
}

pub async fn stop(state: &AppState, req: StopRequest) -> Result<StopResponse, String> {
    let call = state
        .calls
        .get(&req.call_id)
        .map_err(|error| refused(&req.call_id, error))?;
    let summary = call.end(EndReason::Stopped).await;
    Ok(StopResponse {
        call_id: call.id.clone(),
        session_id: call.session_id.clone(),
        reason: summary.reason,
        duration_secs: (summary.duration_secs * 10.0).round() / 10.0,
        turns: summary.turns,
    })
}
