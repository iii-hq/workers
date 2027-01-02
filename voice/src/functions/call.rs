//! `voice::call::*`: the live side chat of the Chat, spoken. The loop is in
//! [`crate::call`]; here is its surface.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{AppState, agreed_to};
use crate::address::program_missing;
use crate::agreed::{AgreedFor, BySide};
use crate::audio::TARGET_SAMPLE_RATE;
use crate::call::driver::{Refused, Start, ask, waiting};
use crate::call::machine::{LONGEST_SECS, NO_AUDIO_SECS, SILENCE_SECS};
use crate::call::{CallState, CallTurn, EndReason, Playing, tap};
use crate::config::{TtsBackend, WorkerConfig};
use crate::language_choice;
use crate::problem::{Part, Problem, Side};
use crate::router::{self, Asked};
use crate::session::validate_output_function_id;
use crate::tts::{self, HOST_MISSING};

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
                             approval stays answerable in the side chat. What the person was \
                             saying is still written, for turns, and not sent; discard=true drops \
                             it instead, and its sound goes to nobody. Asked again within ten \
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
    /// Who the person said yes to, as in `voice::dictation::start`. A yes in
    /// this one list is for both sides, who listens and who reads: `agreed_for`
    /// tells them apart. When another is chosen for the engine meanwhile, one
    /// that is not here gets nothing: the call goes on with who had it. Absent,
    /// nothing is refused.
    #[serde(default)]
    pub agreed: Option<Vec<String>>,
    /// The same with a list for each side, through the whole call. With it
    /// `agreed` is not looked at; send both all the same, a worker of before
    /// knows only that one.
    #[serde(default)]
    pub agreed_for: Option<AgreedFor>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartResponse {
    pub call_id: String,
    /// What `push`, `cut` and `stop` ask for. Everybody who observes
    /// `voice::on-call` learns the id, nobody but the caller learns this.
    pub call_token: String,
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

fn refused(refused: Refused) -> String {
    match refused {
        Refused::NotFound => refusal(
            "call_not_found",
            "no call with this call_id; start one with voice::call::start",
        ),
        Refused::Stranger => refusal(
            "wrong_call_token",
            "call_token is the one voice::call::start answered, and only its app has it",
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

/// Whether the request schema of `harness::send` knows `options.voice`, and
/// can give a message back. A harness without it takes spoken words for typed
/// ones, which answer a question of the agent and go past an approval.
fn takes_voice(send: &Value) -> bool {
    fn within<'a>(schema: &'a Value, root: &'a Value) -> Vec<&'a Value> {
        let named = schema["$ref"]
            .as_str()
            .and_then(|path| root.pointer(path.strip_prefix('#')?));
        let one_of = ["anyOf", "oneOf", "allOf"]
            .iter()
            .filter_map(|key| schema[*key].as_array())
            .flatten();
        let mut all = vec![schema];
        all.extend(
            named
                .into_iter()
                .chain(one_of)
                .flat_map(|s| within(s, root)),
        );
        all
    }
    within(&send["properties"]["options"], send)
        .iter()
        .flat_map(|options| within(&options["properties"]["voice"], send))
        .any(|voice| voice["properties"]["returnable"].is_object())
}

/// The side chat exists and is one, and this harness can say what waits for
/// the person and tell spoken words from typed ones: without that, words
/// would go to the agent over an approval.
async fn check_side_chat(state: &AppState, session_id: &str) -> Result<(), String> {
    let too_old = || {
        refusal(
            "harness_missing",
            "a call needs the harness and session-manager workers, up to date",
        )
    };
    let missing = |error: &str| {
        // iii has no such function: the worker is not there, or is too old.
        let error = error.to_lowercase();
        ["function_not_found", "is not registered"]
            .iter()
            .any(|sign| error.contains(sign))
            .then(too_old)
    };
    let send = ask(
        &state.iii,
        "engine::functions::info",
        json!({ "function_id": "harness::send" }),
        5_000,
    )
    .await
    .map_err(|error| missing(&error).unwrap_or(error))?;
    if !takes_voice(&send["request_schema"]) {
        return Err(too_old());
    }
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
            "this session is not a side chat; open one with harness::side-chat::open",
        ));
    }
    waiting(&state.iii, session_id)
        .await
        .map(|_| ())
        .map_err(|error| missing(&error).unwrap_or(error))
}

/// Nothing would be read aloud. `code` and `message` are the ones of before
/// there was a `problem`: an app that knows no more goes by them.
fn unread(message: &str, problem: Problem) -> String {
    let problem = Problem {
        side: Some(Side::Reading),
        ..problem
    };
    json!({ "code": "voice_unavailable", "message": message, "problem": problem }).to_string()
}

/// Reading aloud works, in this language and voice. Answers the Piper voice.
async fn check_voice(
    state: &AppState,
    cfg: &WorkerConfig,
    voice: Option<&str>,
    language: Option<&str>,
) -> Result<Option<String>, String> {
    match cfg.tts.backend {
        TtsBackend::Piper => {
            let cfg = language_choice::reader(cfg, voice, language)?;
            if let Err(problem) = tts::piper_paths(&cfg) {
                let message = problem.message.clone();
                return Err(unread(&message, problem));
            }
            return Ok(Some(cfg.tts.piper.model));
        }
        TtsBackend::Off => {
            return Err(unread(
                "Reading aloud is off; choose a voice in Voice → Setup",
                Problem::off(Side::Reading),
            ));
        }
        TtsBackend::Host if tts::host_command().is_none() => {
            return Err(unread(
                "The engine's machine has no say or espeak",
                program_missing(Side::Reading, HOST_MISSING),
            ));
        }
        TtsBackend::Openai if cfg.tts.openai.base_url.trim().is_empty() => {
            return Err(unread(
                "tts.openai.base_url is empty",
                Problem::nobody(Side::Reading),
            ));
        }
        TtsBackend::Router => {
            if let Some(message) = router::problem(&state.iii, "tts").await {
                let asked = Asked::by(&cfg.tts.router.model, &cfg.tts.router.only);
                let problem = router::nobody(&state.iii, Side::Reading, asked).await;
                return Err(unread(&message, problem));
            }
        }
        TtsBackend::Host | TtsBackend::Openai => {}
    }
    Ok(None)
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
    if !cfg.parts.voice_chat {
        return Err(Problem::switched_off(Part::VoiceChat).into());
    }
    let agreed = BySide::of(req.agreed, req.agreed_for);
    let cfg = agreed_to(state, cfg, Side::Listening, &agreed.listening).await?;
    let cfg = agreed_to(state, cfg, Side::Reading, &agreed.reading).await?;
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
                cfg,
                agreed,
            },
        )
        .await?;
    if let Some(refusal) = state.off_by_now(Part::VoiceChat).await {
        call.end(EndReason::Stopped).await;
        return Err(refusal);
    }
    let session = session.lock().await;
    Ok(StartResponse {
        call_id: call.id.clone(),
        call_token: call.token.clone(),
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
    /// The one `voice::call::start` answered.
    #[serde(default)]
    pub call_token: String,
    /// Counts the chunks, one by one: those that overtake each other are put
    /// back in order, and one that comes more than 250 ms late is rejected.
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
    let call = state
        .calls
        .get(&req.call_id, &req.call_token)
        .map_err(refused)?;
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
    /// The one `voice::call::start` answered.
    #[serde(default)]
    pub call_token: String,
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
    /// Nothing of the agent goes on in the side chat: a message sent now
    /// starts a turn of its own. `false`: its turn did not stop in time, or
    /// something in it waits for a tap; a message joins it, and is never
    /// stopped by this cut.
    pub stopped: bool,
}

pub async fn cut(state: &AppState, req: CutRequest) -> Result<CutResponse, String> {
    let call = state
        .calls
        .get(&req.call_id, &req.call_token)
        .map_err(refused)?;
    let cut = call.cut(req.playing).await.map_err(refused)?;
    Ok(CutResponse {
        state: cut.state,
        heard: cut.heard,
        stopped: cut.stopped,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub call_id: String,
    /// The one `voice::call::start` answered.
    #[serde(default)]
    pub call_token: String,
    /// Drop what the person says and nobody has written yet: from here on none
    /// of its sound goes to who listens, and it is not in `turns`. For a person
    /// who takes back their yes to who listens. A sentence that ended before may
    /// be on its way already: it can't be called back, and its text is dropped.
    /// `false` has the last words written, by who listened, and not sent.
    #[serde(default)]
    pub discard: bool,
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
    /// `turns` has every message that was sent, so words that are not there did
    /// not reach the agent. It is `true` also when the last words were said and
    /// never written, or dropped with `discard`: they are not in `turns`, and
    /// were not sent. Whether a message arrived is in its turn. `false`: a
    /// message may be missing. The call broke, or it has not told its end within
    /// 12 seconds; then ask again.
    pub complete: bool,
}

pub async fn stop(state: &AppState, req: StopRequest) -> Result<StopResponse, String> {
    let call = state
        .calls
        .get(&req.call_id, &req.call_token)
        .map_err(refused)?;
    if req.discard {
        call.take_back();
    }
    let summary = call.end(EndReason::Stopped).await;
    Ok(StopResponse {
        call_id: call.id.clone(),
        session_id: call.session_id.clone(),
        reason: summary.reason,
        duration_secs: (summary.duration_secs * 10.0).round() / 10.0,
        turns: summary.turns,
        complete: summary.complete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_harness_that_takes_spoken_words_for_typed_ones_is_too_old() {
        let schema = |options: Value| {
            json!({
                "properties": {
                    "message": { "description": "not options.voice" },
                    "options": {
                        "anyOf": [{ "$ref": "#/definitions/SendOptions" }, { "type": "null" }],
                    },
                },
                "definitions": {
                    "SendOptions": { "properties": options },
                    "SpokenMessage": { "properties": { "returnable": { "type": "boolean" } } },
                },
            })
        };
        let spoken = json!([{ "$ref": "#/definitions/SpokenMessage" }, { "type": "null" }]);
        assert!(takes_voice(&schema(
            json!({ "voice": { "anyOf": spoken }, "metadata": {} })
        )));
        let heard = json!({ "properties": { "heard": { "type": "string" } } });
        assert!(
            !takes_voice(&schema(json!({ "voice": heard }))),
            "it cannot give words back"
        );
        assert!(!takes_voice(&schema(
            json!({ "metadata": { "description": "voice" } })
        )));
        assert!(!takes_voice(&Value::Null));
        let inline = json!({ "properties": { "options": { "properties": { "voice": {
            "properties": { "returnable": {} } } } } } });
        assert!(takes_voice(&inline));
    }

    #[test]
    fn who_only_heard_of_a_call_is_refused() {
        let refusal: Value = serde_json::from_str(&refused(Refused::Stranger)).unwrap();
        assert_eq!(refusal["code"], "wrong_call_token");
        // An app from before the token learns the same.
        let old: PushRequest =
            serde_json::from_value(json!({ "call_id": "c_1", "seq": 1, "pcm16_base64": "" }))
                .unwrap();
        assert_eq!(old.call_token, "");
    }
}
