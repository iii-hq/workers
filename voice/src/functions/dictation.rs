//! `voice::dictation::*` — a live microphone session: start, push audio,
//! stop, list.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{AppState, agreed_to};
use crate::agreed::Agreed;
use crate::audio::TARGET_SAMPLE_RATE;
use crate::cleanup::{by_a_step, told_before_it_leaves};
use crate::engine::Segment;
use crate::problem::{Problem, Side};
use crate::rewrite::FEW_WORDS;
use crate::session::{SessionSummary, Written};

pub const START_ID: &str = "voice::dictation::start";
pub const START_DESC: &str = "Open a dictation session. Transcript events (partial, final, closed) are \
                              delivered to output_function_id as audio arrives through \
                              voice::dictation::push; stop with voice::dictation::stop. Audio must be \
                              16 kHz mono 16-bit PCM. With language, live_words says whether partial \
                              events come: a language the live model does not write gets whole \
                              sentences only, closed by silence.";

pub const PUSH_ID: &str = "voice::dictation::push";
pub const PUSH_DESC: &str = "Feed one chunk of 16 kHz mono 16-bit PCM (base64, at most 64 KiB) to an \
                             open dictation session. Chunks carry a rising seq; ~100 ms per chunk keeps \
                             partial text prompt.";

pub const STOP_ID: &str = "voice::dictation::stop";
pub const STOP_DESC: &str = "Close a dictation session, flush the recognizer and return the whole \
                             transcript, cleaned up by the configured language model when \
                             stt.cleanup is on (raw_text keeps the recognizer's words). hints and \
                             cleanup apply to this dictation alone. The text of a dictation that a \
                             step of a pipe opened or ends goes to no model outside the engine. \
                             discard=true throws the text away instead.";

pub const LIST_ID: &str = "voice::dictation::list";
pub const LIST_DESC: &str = "List the dictation sessions this worker currently holds open, with their \
                             age, audio duration and idle time.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartRequest {
    /// Function that receives every transcript event of this session.
    pub output_function_id: String,
    /// Sample rate of the audio the caller will push. Only 16000 is accepted.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// BCP-47 language of the speech, such as `en` or `pt-BR`. Refused, with
    /// the model to download and its size, when no installed model writes it;
    /// nothing is downloaded by itself. Absent, the configured models write
    /// whatever they hear, as English.
    #[serde(default)]
    pub language: Option<String>,
    /// Who the person said yes to: each service as `provider` of
    /// voice::choices::list has it, such as `elevenlabs` or
    /// `address:speech.example.com`. The sound of this dictation goes to no
    /// other: it is refused with `not_agreed` and the `service` that listens.
    /// A model on the engine (`engine:…`) needs none. Absent, nothing is
    /// refused.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartResponse {
    pub session_id: String,
    /// The live model and, after `+`, the second-pass model this session
    /// asks for (`router` when the router picks). `stop` returns what the
    /// router answered with.
    pub model: String,
    pub sample_rate: u32,
    /// `false`: no partial events, only a final one per sentence, once its
    /// silence closes it.
    pub live_words: bool,
    /// The language asked for, as a BCP-47 tag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

pub async fn start(state: &AppState, req: StartRequest) -> Result<StartResponse, String> {
    if let Some(rate) = req.sample_rate
        && rate != TARGET_SAMPLE_RATE
    {
        return Err(format!(
            "sample_rate {rate} is not supported; resample to {TARGET_SAMPLE_RATE} Hz before pushing"
        ));
    }
    let language = crate::language_choice::tag(req.language.as_deref())?;
    let cfg = state.sessions.config().await;
    state
        .refuse_paid_step(START_ID, &cfg, Side::Listening)
        .await?;
    let agreed = Agreed::from(req.agreed);
    let cfg = crate::session::listening_route(cfg, language.as_deref(), &agreed);
    let cfg = agreed_to(state, cfg, Side::Listening, &agreed).await?;
    let step = by_a_step(&state.steps);
    let output = req.output_function_id;
    let opened = state
        .sessions
        .start_with(cfg, output, language, agreed, Some(step.clone()));
    let told = async {
        told_before_it_leaves(step).await;
        Ok(())
    };
    let (handle, ()) = tokio::try_join!(opened, told)?;
    let session = handle.lock().await;
    Ok(StartResponse {
        session_id: session.id.clone(),
        model: session.model.clone(),
        sample_rate: TARGET_SAMPLE_RATE,
        live_words: session.live_words(),
        language: session.language.clone(),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PushRequest {
    pub session_id: String,
    /// Rising per-session counter; a chunk not after the last accepted one
    /// is rejected.
    pub seq: u64,
    /// Little-endian signed 16-bit PCM, 16 kHz mono, base64.
    pub pcm16_base64: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PushResponse {
    pub accepted: bool,
    pub seq: u64,
    /// Milliseconds of audio this chunk held.
    pub queued_ms: u32,
}

pub async fn push(state: &AppState, req: PushRequest) -> Result<PushResponse, String> {
    let queued_ms = state
        .sessions
        .push(&req.session_id, req.seq, &req.pcm16_base64)
        .await?;
    Ok(PushResponse {
        accepted: true,
        seq: req.seq,
        queued_ms,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub session_id: String,
    /// Drop the transcript instead of returning it.
    #[serde(default)]
    pub discard: bool,
    /// Names and terms the speaker may have said (people, files, issue
    /// numbers), so that the clean-up writes them right. At most 40 of at
    /// most 80 characters are used. They go to the clean-up's model with the
    /// text; without a clean-up they are not used.
    #[serde(default)]
    pub hints: Vec<String>,
    /// Clean this dictation up, or do not, whatever stt.cleanup says.
    #[serde(default)]
    pub cleanup: Option<bool>,
    /// Who the person said yes to for the text: the id of the chat provider
    /// that cleans it up, as `cleanup.provider` of voice::choices::list has it.
    /// Another one gets nothing: the text stays as it was said, and
    /// cleanup_problem says why. A model on the engine needs none. Absent, the
    /// `agreed` of the start counts, and without that nothing is refused.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopResponse {
    pub session_id: String,
    pub text: String,
    pub segments: Vec<Segment>,
    pub duration_secs: f32,
    /// On the `router` backend, each `provider::model` the router reported
    /// for this session's second passes. Absent when none answered with text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub final_models: Vec<String>,
    /// The recognizer's text before the clean-up pass; absent when the pass
    /// did not run or did not change anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    /// The `provider::model` that cleaned the text up, when one did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_model: Option<String>,
    /// Why the clean-up did not run, when it was wanted; the text is the
    /// recognizer's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
    /// What a person can do about it: with the code `not_agreed`, say yes to
    /// the `service` that would clean the text up. With `stays_on_engine`,
    /// nothing: a step had a part in the dictation, and no yes changes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_problem: Option<Problem>,
    /// Why part of the speech has no text, in a dictation without live words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What a person can do about it. Without `error`: the service that writes
    /// failed, and `text` has the live words in its place; or, with the code
    /// `no_words`, there was sound and no word in it, and `text` is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
}

pub async fn stop(state: &AppState, req: StopRequest) -> Result<StopResponse, String> {
    let reason = if req.discard { "discarded" } else { "stopped" };
    let Written {
        transcript,
        final_models,
        error,
        problem,
        mut leave,
    } = state
        .sessions
        .stop(&req.session_id, req.discard, reason)
        .await?;
    let cfg = state.cfg.read().await.clone();
    let mut text = transcript.text;
    let mut raw_text = None;
    let mut cleanup_model = None;
    let mut cleanup_error = None;
    let mut cleanup_problem = None;
    let cleanup = req.cleanup.unwrap_or(cfg.stt.cleanup.enabled);
    // A few words are written as they were heard: a model has too little to go
    // by, and one word more or less is another sentence.
    if !req.discard && cleanup && crate::rewrite::words(&text).len() >= FEW_WORDS {
        let hints = crate::cleanup::hints(&req.hints);
        if req.agreed.is_some() {
            leave.agreed = req.agreed.into();
        }
        leave.by_a_step.push(by_a_step(&state.steps));
        let started = std::time::Instant::now();
        match crate::cleanup::polish(&state.iii, &cfg, &text, &hints, &leave).await {
            Ok(polished) => {
                tracing::info!(
                    session_id = %req.session_id,
                    model = %polished.model,
                    ms = started.elapsed().as_millis() as u64,
                    raw_chars = text.len(),
                    chars = polished.text.len(),
                    "dictation cleaned up"
                );
                if polished.text != text {
                    raw_text = Some(std::mem::replace(&mut text, polished.text));
                }
                cleanup_model = Some(polished.model);
            }
            Err(error) => {
                let (error, problem) = crate::problem::told(&error);
                tracing::warn!(
                    session_id = %req.session_id,
                    ms = started.elapsed().as_millis() as u64,
                    %error,
                    "dictation clean-up skipped; keeping the recognizer's text"
                );
                cleanup_error = Some(error);
                cleanup_problem = problem;
            }
        }
    }
    Ok(StopResponse {
        session_id: req.session_id,
        text,
        segments: transcript.segments,
        duration_secs: transcript.duration_secs,
        final_models,
        raw_text,
        cleanup_model,
        cleanup_error,
        cleanup_problem,
        error,
        problem,
    })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    pub sessions: Vec<SessionSummary>,
}

pub async fn list(state: &AppState, _req: ListRequest) -> Result<ListResponse, String> {
    Ok(ListResponse {
        sessions: state.sessions.list().await,
    })
}
