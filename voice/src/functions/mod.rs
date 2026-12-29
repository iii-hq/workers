//! The worker's public surface: functions over one engine, one session
//! registry and one speaker.
//!
//! Every handler reads the live config snapshot per call so a configuration
//! change takes effect on the next invocation with no restart; the one thing
//! that does reload is the recognizer itself, when the model or endpointing
//! rules change.

pub mod call;
pub mod catalog;
pub mod choices;
pub mod cleanup;
pub mod dictation;
pub mod doctor;
pub mod setup;
pub mod speak;
pub mod speech_prepare;
pub mod speech_summarize;
pub mod talk;
pub mod transcribe;
pub mod voices;

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agreed::{self, Agreed};
use crate::call::EndReason;
use crate::call::driver::Calls;
use crate::config::WorkerConfig;
use crate::configuration::ConfigCell;
use crate::engine::Engine;
use crate::events::Emitter;
use crate::problem::{Part, Problem, Side};
use crate::refusal::Checked;
use crate::session::Sessions;
use crate::steps::Steps;
use crate::talk::TalkOver;
use crate::talk::driver::Talks;
use crate::tts::Speaker;

/// The settings for one call, once its person said yes to who gets the sound
/// or the text; the refusal says who that is.
async fn agreed_to(
    state: &AppState,
    cfg: Arc<WorkerConfig>,
    side: Side,
    agreed: &Agreed,
) -> Result<Arc<WorkerConfig>, String> {
    let held = agreed::held(&state.iii, cfg, side, agreed).await;
    held.map_err(String::from)
}

/// Everything a handler can reach.
#[derive(Clone)]
pub struct AppState {
    pub iii: Arc<IIIClient>,
    pub cfg: ConfigCell,
    pub engine: Arc<Engine>,
    pub sessions: Arc<Sessions>,
    pub calls: Arc<Calls>,
    pub talks: Arc<Talks>,
    pub speaker: Arc<Speaker>,
    pub emitter: Arc<Emitter>,
    pub desk: Arc<choices::Desk>,
    /// Tells a step of a pipe from the other calls.
    pub steps: Steps,
}

/// How long the screens have to bring a dictation to its end once dictation is
/// switched off, so what was said arrives where it was said for.
pub const LAST_WORDS: std::time::Duration = std::time::Duration::from_secs(5);

impl AppState {
    /// The settings changed: ends what runs of a part that is off. Nothing said
    /// is lost: a call keeps its talk so far, and a dictation closes as by its own
    /// stop, once `last_words` is over ([`LAST_WORDS`]).
    pub async fn end_what_is_off<W>(&self, last_words: impl Fn() -> W)
    where
        W: Future<Output = ()>,
    {
        let ends = {
            // Whoever switches it on waits for this look: what begins then is
            // none of these.
            let cfg = self.cfg.read().await;
            (!cfg.parts.voice_chat).then(|| {
                (
                    self.calls.stop_all(EndReason::Stopped),
                    self.talks.stop_all(TalkOver::Stopped),
                )
            })
        };
        if let Some((calls, talks)) = ends {
            tokio::join!(calls, talks);
        }
        self.end_dictations(last_words).await;
        if !self.cfg.read().await.parts.listens() {
            self.engine.unload_idle(std::time::Duration::ZERO).await;
        }
    }

    async fn end_dictations<W>(&self, last_words: impl Fn() -> W)
    where
        W: Future<Output = ()>,
    {
        'look: loop {
            let now = self.cfg.read().await.clone();
            if now.parts.dictation {
                return;
            }
            let running = self.sessions.ids().await;
            last_words().await;
            for id in running {
                // Before each: the one before may have waited long for its text.
                // Dictation may have been on and off again since, and then the
                // last words have their time from there.
                if !Arc::ptr_eq(&now, &*self.cfg.read().await) {
                    continue 'look;
                }
                let _ = self.sessions.stop(&id, false, "switched_off").await;
            }
            return;
        }
    }

    /// The refusal of `part` when it is off by now. For whoever has just made
    /// something of it known to [`Self::end_what_is_off`]: that one may have
    /// looked while it was still getting ready.
    async fn off_by_now(&self, part: Part) -> Option<String> {
        let cfg = self.cfg.read().await.clone();
        let parts = &cfg.parts;
        let is_on = match part {
            Part::Dictation => parts.dictation,
            Part::ReadAloud => parts.read_aloud,
            Part::VoiceChat => parts.voice_chat,
        };
        (!is_on).then(|| Problem::switched_off(part).into())
    }

    /// An error when the call being answered is a step and `cfg` gives this
    /// side to a service or to another server: the sound or the text would
    /// leave, and be paid, with the yes to the pipe. `cfg` is what the call
    /// then works with, so a choice made meanwhile changes nothing here.
    async fn refuse_paid_step(
        &self,
        id: &str,
        cfg: &WorkerConfig,
        side: Side,
    ) -> Result<(), String> {
        if !cfg.goes_elsewhere(side) {
            return Ok(());
        }
        let what = match side {
            Side::Listening => "sound",
            Side::Reading => "text",
        };
        match self.steps.is_step().await {
            Some(false) => Ok(()),
            Some(true) => Err(format!(
                "The {what} would go to a service or another server, which may charge: {id} is \
                 not supported as a step then. Call it directly"
            )),
            // Seldom a step, and whoever pressed a button only has to press it
            // again.
            None => {
                tracing::warn!(function_id = id, "refused: the engine didn't say who calls");
                Err(format!("The engine didn't say who calls {id}. Try again"))
            }
        }
    }
}

/// One entry of the wire surface: what a caller sees for one function.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Build a schema the same way iii-sdk does at registration, so the snapshot
/// equals what actually ships.
pub(crate) fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// The full wire-surface catalog, in registration order. Keep in lockstep
/// with [`register_all`].
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<dictation::StartRequest, dictation::StartResponse>(
            dictation::START_ID,
            dictation::START_DESC,
        ),
        spec::<dictation::PushRequest, dictation::PushResponse>(
            dictation::PUSH_ID,
            dictation::PUSH_DESC,
        ),
        spec::<dictation::StopRequest, dictation::StopResponse>(
            dictation::STOP_ID,
            dictation::STOP_DESC,
        ),
        spec::<dictation::ListRequest, dictation::ListResponse>(
            dictation::LIST_ID,
            dictation::LIST_DESC,
        ),
        spec::<call::StartRequest, call::StartResponse>(call::START_ID, call::START_DESC),
        spec::<call::PushRequest, call::PushResponse>(call::PUSH_ID, call::PUSH_DESC),
        spec::<call::CutRequest, call::CutResponse>(call::CUT_ID, call::CUT_DESC),
        spec::<call::StopRequest, call::StopResponse>(call::STOP_ID, call::STOP_DESC),
        spec::<talk::OptionsRequest, talk::OptionsResponse>(talk::OPTIONS_ID, talk::OPTIONS_DESC),
        spec::<talk::StartRequest, talk::StartResponse>(talk::START_ID, talk::START_DESC),
        spec::<talk::PushRequest, talk::PushResponse>(talk::PUSH_ID, talk::PUSH_DESC),
        spec::<talk::HushRequest, talk::HushResponse>(talk::HUSH_ID, talk::HUSH_DESC),
        spec::<talk::StopRequest, talk::StopResponse>(talk::STOP_ID, talk::STOP_DESC),
        spec::<transcribe::Request, transcribe::Response>(transcribe::ID, transcribe::DESC),
        spec::<cleanup::Request, cleanup::Response>(cleanup::ID, cleanup::DESC),
        spec::<setup::Request, setup::Response>(setup::ID, setup::DESC),
        spec::<speak::Request, speak::Response>(speak::ID, speak::DESC),
        spec::<speech_prepare::Request, speech_prepare::Response>(
            speech_prepare::ID,
            speech_prepare::DESC,
        ),
        spec::<speech_summarize::Request, speech_summarize::Response>(
            speech_summarize::ID,
            speech_summarize::DESC,
        ),
        spec::<speak::StopRequest, speak::StopResponse>(speak::STOP_ID, speak::STOP_DESC),
        spec::<catalog::ListRequest, catalog::ListResponse>(catalog::LIST_ID, catalog::LIST_DESC),
        spec::<catalog::InspectCustomRequest, catalog::CustomModelEntry>(
            catalog::INSPECT_CUSTOM_ID,
            catalog::INSPECT_CUSTOM_DESC,
        ),
        spec::<catalog::DownloadRequest, catalog::DownloadResponse>(
            catalog::DOWNLOAD_ID,
            catalog::DOWNLOAD_DESC,
        ),
        spec::<catalog::RemoveRequest, catalog::RemoveResponse>(
            catalog::REMOVE_ID,
            catalog::REMOVE_DESC,
        ),
        spec::<doctor::Request, doctor::Response>(doctor::ID, doctor::DESC),
        spec::<choices::ListRequest, choices::ListResponse>(choices::LIST_ID, choices::LIST_DESC),
        spec::<choices::SetRequest, choices::SetResponse>(choices::SET_ID, choices::SET_DESC),
        spec::<choices::CheckRequest, choices::CheckResponse>(
            choices::CHECK_ID,
            choices::CHECK_DESC,
        ),
        spec::<choices::CancelRequest, choices::CancelResponse>(
            choices::CANCEL_ID,
            choices::CANCEL_DESC,
        ),
        spec::<choices::RemoveRequest, choices::RemoveResponse>(
            choices::REMOVE_ID,
            choices::REMOVE_DESC,
        ),
        spec::<voices::ListRequest, voices::ListResponse>(voices::LIST_ID, voices::LIST_DESC),
        spec::<voices::SampleRequest, voices::SampleResponse>(
            voices::SAMPLE_ID,
            voices::SAMPLE_DESC,
        ),
    ]
}

macro_rules! register {
    ($iii:expr, $state:expr, $id:expr, $desc:expr, $handler:path, $metadata:expr) => {{
        let state = $state.clone();
        $iii.register_function(
            $id,
            RegisterFunction::new_async(move |Checked { request, sent }| {
                let state = state.clone();
                async move {
                    if NOT_AS_A_STEP.contains(&$id) {
                        state.steps.refuse($id).await?;
                    }
                    let answer = $handler(&state, request).await;
                    answer.map_err(|error| Error::Handler(sent.hide(error)))
                }
            })
            .description($desc)
            .observable(!SEALED.contains(&$id))
            .metadata($metadata),
        );
    }};
}

const WORKER_CHANGE_ID: &str = "voice::on-worker-change";
/// The engine's event for a connection that has left.
const WORKER_LEFT: &str = "worker_disconnected";

/// An engine change as its observer gets it.
#[derive(Debug, Default, Deserialize, JsonSchema)]
struct WorkerChange {
    #[serde(default)]
    output: Value,
}

#[derive(Debug, Serialize, JsonSchema)]
struct WorkerChangeAck {
    ok: bool,
}

impl WorkerChange {
    /// Passes on who has said its name, and has its functions by then, and who
    /// left.
    fn tell(&self, came: impl FnOnce(&str), left: impl FnOnce(&str)) {
        let connection = self.output["worker_id"].as_str();
        match (self.output["event"].as_str(), connection) {
            (Some("worker_metadata_updated"), Some(connection)) => came(connection),
            (Some(WORKER_LEFT), Some(connection)) => left(connection),
            _ => {}
        }
    }
}

/// Tells [`Steps`] who comes and who leaves. Without the first, a page that
/// calls before it has said its name waits, and may be refused; without the
/// second, a step whose fp came and went is taken for a call of nobody. The
/// list of who can listen and read changes with some of them: the router says
/// nothing of a provider that it knew already.
pub fn follow_who_comes_and_leaves(iii: &IIIClient, steps: Steps, desk: Arc<choices::Desk>) {
    iii.register_function(
        WORKER_CHANGE_ID,
        RegisterFunction::new(move |change: WorkerChange| {
            change.tell(
                |who| {
                    steps.came(who);
                    desk.came();
                },
                |who| {
                    steps.left(who);
                    desk.left(who);
                },
            );
            Ok::<_, Error>(WorkerChangeAck { ok: true })
        })
        .description("Internal: who came to the engine and who left, to tell a step's call.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
    // Who left comes through an observer of its own: the engine drops what one
    // can't hold, and when many connections come and go at once their names would
    // leave no room for it.
    for event in [json!({ "$ne": WORKER_LEFT }), json!({ "$eq": WORKER_LEFT })] {
        let changes = Source::function("engine::on-workers-changed").capture([Capture::Output]);
        iii.observe(
            changes.filters(json!({ "input.event": event })),
            WORKER_CHANGE_ID,
        );
    }
}

/// Who hears the person, what may spend from their account, and what brings or
/// deletes a model, is theirs to allow one call at a time. A step of a pipe
/// runs with the yes to the pipe. What only spends when a service listens or
/// reads asks [`AppState::refuse_paid_step`] by itself.
const NOT_AS_A_STEP: [&str; 8] = [
    choices::SET_ID,
    choices::REMOVE_ID,
    choices::CHECK_ID,
    voices::SAMPLE_ID,
    catalog::DOWNLOAD_ID,
    catalog::REMOVE_ID,
    // For a microphone and a speaker, which a pipe has not.
    call::START_ID,
    talk::START_ID,
];

/// Functions no worker may observe: they get or answer sound, the token that
/// lets its holder speak in a call, or the words of a person in another app.
const SEALED: [&str; 14] = [
    dictation::PUSH_ID,
    transcribe::ID,
    cleanup::ID,
    speak::ID,
    call::START_ID,
    call::PUSH_ID,
    call::CUT_ID,
    call::STOP_ID,
    talk::START_ID,
    talk::PUSH_ID,
    talk::HUSH_ID,
    talk::STOP_ID,
    choices::CHECK_ID,
    voices::SAMPLE_ID,
];

/// Metadata of a function: what a person calls it (`docs/sops/new-worker.md`).
fn title(title: &str) -> serde_json::Value {
    serde_json::json!({ "title": title })
}

/// Metadata of a function called for every chunk of sound: a trace page starts
/// without its spans (`docs/sops/trace-hidden-functions.md`).
fn ten_a_second(title: &str) -> serde_json::Value {
    serde_json::json!({ "title": title, "trace_hidden": true })
}

/// Register every public function.
pub fn register_all(iii: &Arc<IIIClient>, state: &Arc<AppState>) {
    register!(
        iii,
        state,
        dictation::START_ID,
        dictation::START_DESC,
        dictation::start,
        title("Start dictating")
    );
    register!(
        iii,
        state,
        dictation::PUSH_ID,
        dictation::PUSH_DESC,
        dictation::push,
        ten_a_second("Send sound to a dictation")
    );
    register!(
        iii,
        state,
        dictation::STOP_ID,
        dictation::STOP_DESC,
        dictation::stop,
        title("End a dictation and get its text")
    );
    register!(
        iii,
        state,
        dictation::LIST_ID,
        dictation::LIST_DESC,
        dictation::list,
        title("List the dictations still open")
    );
    register!(
        iii,
        state,
        call::START_ID,
        call::START_DESC,
        call::start,
        title("Talk with an agent in a side chat")
    );
    register!(
        iii,
        state,
        call::PUSH_ID,
        call::PUSH_DESC,
        call::push,
        ten_a_second("Send sound to a call")
    );
    register!(
        iii,
        state,
        call::CUT_ID,
        call::CUT_DESC,
        call::cut,
        title("Cut the agent short in a call")
    );
    register!(
        iii,
        state,
        call::STOP_ID,
        call::STOP_DESC,
        call::stop,
        title("End a call and get what was said")
    );
    register!(
        iii,
        state,
        talk::OPTIONS_ID,
        talk::OPTIONS_DESC,
        talk::options,
        title("See whether a real-time talk can start")
    );
    register!(
        iii,
        state,
        talk::START_ID,
        talk::START_DESC,
        talk::start,
        title("Talk in real time about a conversation")
    );
    register!(
        iii,
        state,
        talk::PUSH_ID,
        talk::PUSH_DESC,
        talk::push,
        ten_a_second("Send sound to a talk")
    );
    register!(
        iii,
        state,
        talk::HUSH_ID,
        talk::HUSH_DESC,
        talk::hush,
        title("Silence the voice in a talk")
    );
    register!(
        iii,
        state,
        talk::STOP_ID,
        talk::STOP_DESC,
        talk::stop,
        title("End a talk and see what it cost")
    );
    register!(
        iii,
        state,
        transcribe::ID,
        transcribe::DESC,
        transcribe::handle,
        title("Turn a recording into text")
    );
    register!(
        iii,
        state,
        cleanup::ID,
        cleanup::DESC,
        cleanup::handle,
        title("Clean up a dictated text")
    );
    register!(
        iii,
        state,
        setup::ID,
        setup::DESC,
        setup::detect_language,
        title("Find out which language you speak")
    );
    register!(
        iii,
        state,
        speak::ID,
        speak::DESC,
        speak::handle,
        title("Read a text aloud")
    );
    register!(
        iii,
        state,
        speech_prepare::ID,
        speech_prepare::DESC,
        speech_prepare::handle,
        title("Get a text ready to read aloud")
    );
    register!(
        iii,
        state,
        speech_summarize::ID,
        speech_summarize::DESC,
        speech_summarize::handle,
        title("Summarize a message to read it aloud")
    );
    register!(
        iii,
        state,
        speak::STOP_ID,
        speak::STOP_DESC,
        speak::stop,
        title("Stop reading aloud (does nothing now)")
    );
    register!(
        iii,
        state,
        catalog::LIST_ID,
        catalog::LIST_DESC,
        catalog::list,
        title("List the speech models and voices")
    );
    register!(
        iii,
        state,
        catalog::INSPECT_CUSTOM_ID,
        catalog::INSPECT_CUSTOM_DESC,
        catalog::inspect_custom,
        title("Check a Whisper model file of your own")
    );
    register!(
        iii,
        state,
        catalog::DOWNLOAD_ID,
        catalog::DOWNLOAD_DESC,
        catalog::download,
        title("Download a speech model or voice")
    );
    register!(
        iii,
        state,
        catalog::REMOVE_ID,
        catalog::REMOVE_DESC,
        catalog::remove,
        title("Remove a downloaded model")
    );
    register!(
        iii,
        state,
        doctor::ID,
        doctor::DESC,
        doctor::handle,
        title("See if it can listen and read aloud")
    );
    register!(
        iii,
        state,
        choices::LIST_ID,
        choices::LIST_DESC,
        choices::list,
        title("List who can listen and read aloud")
    );
    register!(
        iii,
        state,
        choices::SET_ID,
        choices::SET_DESC,
        choices::set,
        title("Choose who listens or reads aloud")
    );
    register!(
        iii,
        state,
        choices::CHECK_ID,
        choices::CHECK_DESC,
        choices::check,
        title("See what a speech key may do")
    );
    register!(
        iii,
        state,
        choices::CANCEL_ID,
        choices::CANCEL_DESC,
        choices::cancel,
        title("Stop the download of a choice")
    );
    register!(
        iii,
        state,
        choices::REMOVE_ID,
        choices::REMOVE_DESC,
        choices::remove,
        title("Take a speech service out")
    );
    register!(
        iii,
        state,
        voices::LIST_ID,
        voices::LIST_DESC,
        voices::list,
        title("List the voices of a speech service")
    );
    register!(
        iii,
        state,
        voices::SAMPLE_ID,
        voices::SAMPLE_DESC,
        voices::sample,
        title("Hear how a voice sounds")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_said_its_name_and_who_left_are_told_to_the_steps() {
        for (output, told) in [
            // Before it says its name: it may still get its functions.
            (
                json!({ "event": "worker_connected", "worker_id": "c" }),
                None,
            ),
            (
                json!({ "event": "worker_metadata_updated", "worker_id": "c" }),
                Some("c came"),
            ),
            (
                json!({ "event": "worker_disconnected", "worker_id": "c" }),
                Some("c left"),
            ),
            (json!({ "event": "worker_disconnected" }), None),
            (Value::Null, None),
        ] {
            let heard = std::cell::RefCell::new(None);
            let hear = |who: &str, what| *heard.borrow_mut() = Some(format!("{who} {what}"));
            let change = WorkerChange { output };
            change.tell(|who| hear(who, "came"), |who| hear(who, "left"));
            assert_eq!(heard.into_inner().as_deref(), told, "{:?}", change.output);
        }
    }

    #[test]
    fn every_function_id_is_namespaced_and_unique() {
        let ids: Vec<&str> = catalog().iter().map(|s| s.function_id).collect();
        assert_eq!(ids.len(), 32);
        for id in &ids {
            assert!(id.starts_with("voice::"), "{id}");
        }
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
    }

    #[test]
    fn descriptions_are_prose() {
        for s in catalog() {
            assert!(
                s.description.len() > 40,
                "{} description too short",
                s.function_id
            );
            assert!(
                s.request_schema.schema.object.is_some()
                    || s.request_schema.schema.instance_type.is_some()
            );
        }
    }
}
