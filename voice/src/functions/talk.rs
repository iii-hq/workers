//! `voice::talk::*`: a side chat that consults another program's conversation,
//! or a conversation of the person's own, spoken in real time. The loop is in
//! [`crate::talk`]; here is its surface.

use std::sync::Arc;

use base64::Engine as _;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::AppState;
use crate::call::driver::{READ_TIMEOUT_MS, ask};
use crate::config::TalkConfig;
use crate::language_choice;
use crate::problem::{Part, Problem, Service, WayOut};
use crate::screens;
use crate::session::{MAX_PUSH_BYTES, validate_output_function_id};
use crate::talk::driver::BEFORE;
use crate::talk::driver::{Over, Refused, Start};
use crate::talk::machine::{NEWS_SECS, NO_AUDIO_SECS};
use crate::talk::trouble::{self, Why};
use crate::talk::{Bill, Conversation, TalkOver, TalkState};

pub const OPTIONS_ID: &str = "voice::talk::options";
pub const OPTIONS_DESC: &str = "Whether a real-time talk can start now, for free: who talks, its \
                                voices and its price by the minute, or what is missing and the way \
                                out. With the side chat, also who looks things up in it, and the \
                                question the person answers before the first talk. With \
                                conversation, that question for a talk in it.";

pub const START_ID: &str = "voice::talk::start";
pub const START_DESC: &str = "Start a real-time talk in a side chat that consults another \
                              program's conversation (harness::side-chat::open on a conversation \
                              of Claude Code), or, with conversation, in one of the person's own \
                              chats itself (cockpit::dashboard::chat::talk gives it), which \
                              only the person's own screens may: a speech model of a service listens and speaks at \
                              once, charged by the minute from here on, and the chat's own agent \
                              looks up what it asks. Every step goes to output_function_id, \
                              with the sound. What waits for the person is answered by touch, \
                              never by voice. It ends by itself after a minute with nobody \
                              speaking and nothing looked up, at the limit of the settings \
                              (half an hour), or 15 seconds without a push. Refuses not_agreed \
                              without the person's yes.";

pub const PUSH_ID: &str = "voice::talk::push";
pub const PUSH_DESC: &str = "Feed one chunk of the microphone to a talk: mono 16-bit PCM at its \
                             sample rate, base64, at most 64 KiB. Chunks carry a rising seq; ~100 \
                             ms a chunk is right, silence included. A muted microphone pushes an \
                             empty chunk at least every 5 seconds, or the talk ends. more=true \
                             gives a talk that said it ends (ends_in_secs) as long again, and \
                             does nothing before that.";

pub const HUSH_ID: &str = "voice::talk::hush";
pub const HUSH_DESC: &str = "Silence the voice in a talk. Empty the speaker first, then drop the \
                             sound of every event up to through_seq. The answer it was telling \
                             ends there, and is on the screen; what is being looked up goes on.";

pub const STOP_ID: &str = "voice::talk::stop";
pub const STOP_DESC: &str = "End a talk: the link closes and nothing more is charged. What was \
                             said is in the side chat, and what is being looked up goes on there. \
                             Asked again within ten minutes, it answers the same, with the \
                             service's last count.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct OptionsRequest {
    /// The side chat the talk would be in.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The conversation it would be in, when that is no side chat.
    #[serde(default)]
    pub conversation: Option<Conversation>,
    /// The person's language, to pick a voice by.
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TalkVoice {
    pub id: String,
    pub name: String,
    /// BCP-47.
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
}

/// Who looks things up in the side chat, as `harness::side-chat::consult`
/// answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Consult {
    pub model: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Nobody chose it.
    #[serde(default)]
    pub is_default: bool,
    /// The router has it now.
    pub available: bool,
    /// Its provider does not have the conversation, and has no yes yet.
    #[serde(default)]
    pub needs_yes: bool,
    /// Who has the conversation: `claude-code`, `Claude Code`.
    pub harness: String,
    pub harness_name: String,
}

/// What to ask before the first talk on a device. The app keeps the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Question {
    pub title: String,
    pub text: String,
    /// What a yes to it puts in `agreed`.
    pub agreed: AgreedTo,
}

/// The person's yeses, by provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgreedTo {
    /// Who may hear them and get what is told of the conversation.
    #[serde(default)]
    pub talk: Vec<String>,
    /// Whose model may read the conversation to look things up.
    #[serde(default)]
    pub consult: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OptionsResponse {
    /// `voice::talk::start` can go on, once the person said yes.
    pub ready: bool,
    /// Why not: `talk_no_provider`, `talk_no_key`, `talk_key_refused`,
    /// `talk_no_model`, `talk_unknown` or `side_chat_no_model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// Who talks. Nobody takes its place.
    pub service: Service,
    /// Empty when its worker does not say.
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_name: Option<String>,
    /// Of a minute that a talk is open, silence included, in US dollars. What
    /// is looked up is billed apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd_per_minute: Option<f64>,
    /// The one a talk in this language gets.
    pub voice: String,
    pub voices: Vec<TalkVoice>,
    pub pause_after_secs: u64,
    pub limit_minutes: u64,
    /// With a `session_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consult: Option<Consult>,
    /// With a `session_id` or a `conversation`. The app asks it when it has no
    /// yes to all of `agreed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
}

/// A refusal the app can act on: one JSON object, as the harness's are.
fn refusal(code: &str, message: impl Into<String>) -> String {
    json!({ "code": code, "message": message.into() }).to_string()
}

/// What `router::talk::options` says of the one that talks.
#[derive(Debug, Deserialize)]
struct Talker {
    #[serde(default)]
    name: String,
    state: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    models: Vec<TalkerModel>,
    #[serde(default)]
    voice: String,
    #[serde(default)]
    voices: Vec<TalkVoice>,
}

#[derive(Debug, Deserialize)]
struct TalkerModel {
    id: String,
    name: String,
    #[serde(default)]
    usd_per_minute: Option<f64>,
}

impl Talker {
    fn model(&self) -> Option<&TalkerModel> {
        self.models.iter().find(|model| model.id == self.model)
    }
}

/// Longer than a provider may take to ask its service.
const OPTIONS_TIMEOUT_MS: u64 = 17_000;

async fn talker(state: &AppState, cfg: &TalkConfig) -> Result<Talker, Why> {
    let mut payload = json!({ "provider": cfg.provider.trim() });
    if !cfg.model.trim().is_empty() {
        payload["model"] = json!(cfg.model.trim());
    }
    let options = ask(
        &state.iii,
        "router::talk::options",
        payload,
        OPTIONS_TIMEOUT_MS,
    )
    .await;
    let options = options.map_err(|error| trouble::why(&error))?;
    let one = options["providers"].get(0).ok_or(Why::NoProvider)?;
    serde_json::from_value(one.clone()).map_err(|_| Why::Failed)
}

async fn consult(state: &AppState, session_id: &str) -> Result<Consult, String> {
    let payload = json!({ "session_id": session_id });
    let told = ask(
        &state.iii,
        "harness::side-chat::consult",
        payload,
        READ_TIMEOUT_MS,
    )
    .await
    .map_err(|error| consult_refused(&error))?;
    serde_json::from_value(told).map_err(|_| too_old())
}

fn too_old() -> String {
    refusal(
        "harness_missing",
        "a talk needs the harness and session-manager workers, up to date",
    )
}

fn consult_refused(error: &str) -> String {
    let has = |sign: &str| error.contains(sign);
    if has("not_a_consulting_side_chat") {
        refusal(
            "not_a_consulting_side_chat",
            "this session is not a side chat of another program's conversation; open one with \
             harness::side-chat::open",
        )
    } else if has("function_not_found") || has("is not registered") {
        too_old()
    } else {
        error.to_string()
    }
}

/// The voice for a language: the one of the settings or the provider's own
/// where it fits, else the first that speaks it.
fn voice_for(cfg: &TalkConfig, talker: &Talker, language: Option<&str>) -> String {
    let has = |id: &str| talker.voices.iter().any(|voice| voice.id == id);
    let chosen = cfg.voice.trim();
    if !chosen.is_empty() && (talker.voices.is_empty() || has(chosen)) {
        return chosen.to_string();
    }
    let primary = |tag: &str| {
        let first = tag.split('-').next().unwrap_or_default();
        first.to_ascii_lowercase()
    };
    let own = &talker.voice;
    let Some(language) = language else {
        return own.clone();
    };
    let speaks = |voice: &&TalkVoice| primary(&voice.language) == primary(language);
    let mut fit = talker.voices.iter().filter(speaks);
    let exact = |voice: &&TalkVoice| voice.language.eq_ignore_ascii_case(language);
    let fits = |id: &str| fit.clone().any(|voice| voice.id == id);
    if fits(own) {
        return own.clone();
    }
    let first = fit.clone().find(exact).or_else(|| fit.next());
    first.map_or(own, |voice| &voice.id).clone()
}

/// The most of the conversation that a talk begins with, in KB
/// (`harness::side-chat::digest`).
const OPENING_KB: u32 = 18;

/// The question before the first talk: what goes to whom, all of it, in the
/// words of what is sent. Nobody asks for the opening, the news, or what was
/// said and typed in the side chat itself: they go by themselves, whoever looks
/// things up. That secrets with a known shape are
/// masked on the way is a help and no promise, so it is not said here.
fn question(
    service: &Service,
    model: Option<&TalkerModel>,
    usd_per_minute: Option<f64>,
    consult: &Consult,
) -> Question {
    let name = &service.name;
    let same = consult.provider == service.id;
    let talks = match model {
        Some(model) => format!("{}, by {name},", model.name),
        None => name.clone(),
    };
    let mut text = format!(
        "Your voice goes to {talks} while the microphone is on. It also gets this conversation, \
         without you asking: its title, how it began and its last messages, word for word and with \
         their commands (up to {OPENING_KB} KB), and then what is new in it, about every {NEWS_SECS:.0} \
         seconds until the talk ends. And of this side chat it gets the last {BEFORE} messages, \
         every answer that is looked up, to be spoken, and the answers to what you type here."
    );
    let mut agreed = AgreedTo {
        talk: vec![service.id.clone()],
        consult: Vec::new(),
    };
    if consult.needs_yes {
        agreed.consult.push(consult.provider.clone());
    }
    if consult.needs_yes || same {
        let who = consult.display_name.as_ref().unwrap_or(&consult.model);
        let company = trouble::service(&consult.provider, None).name;
        let also = if same { "also by" } else { "by" };
        text += &format!(
            " {who}, {also} {company}, looks things up: this conversation goes to it word for \
             word, with the path of its folder and what it reads of files, of commands and of the web."
        );
    }
    text += &match usd_per_minute {
        Some(usd) => format!(
            " It costs about US$ {usd:.2} a minute on your {name} key, silence included. What is \
             looked up is billed apart."
        ),
        None => format!(" {name} charges your key by the minute, silence included."),
    };
    Question {
        title: format!("Talk through {name}?"),
        text,
        agreed,
    }
}

/// The question before the first talk in `own`: nobody but the one that talks
/// gets anything that the conversation's agent doesn't have already.
fn question_of_own(
    service: &Service,
    model: Option<&TalkerModel>,
    usd_per_minute: Option<f64>,
    own: &Conversation,
) -> Question {
    let name = &service.name;
    let talks = match model {
        Some(model) => format!("{}, by {name},", model.name),
        None => name.clone(),
    };
    let Conversation {
        about,
        harness_name,
        acts_alone,
        ..
    } = own;
    let anybody = match acts_alone {
        true => " Whoever is near the microphone can ask for things.",
        false => "",
    };
    let price = match usd_per_minute {
        Some(usd) => format!(
            "It costs about US$ {usd:.2} a minute on your {name} key, silence included. What \
             {harness_name} does is billed apart."
        ),
        None => format!("{name} charges your key by the minute, silence included."),
    };
    Question {
        title: format!("Talk through {name}?"),
        text: format!(
            "Your voice goes to {talks} while the microphone is on. It also gets, without you \
             asking: {about}, the last {BEFORE} messages of this chat, and every answer, even to \
             what you type here. {harness_name} does what you ask for, as when you type \
             it.{anybody} {price}"
        ),
        agreed: AgreedTo {
            talk: vec![service.id.clone()],
            consult: Vec::new(),
        },
    }
}

/// Bytes of what the voice may be told as a talk begins.
const BRIEF_BYTES: usize = 8 * 1024;
/// Characters in a name that is spoken and shown.
const NAME_CHARS: usize = 120;

/// Refuse a conversation that is not whole, or is not `session_id`.
fn check_own(own: &Conversation, session_id: Option<&str>) -> Result<(), String> {
    let bad = |what: &str| Err(refusal("bad_conversation", format!("conversation.{what}")));
    let of = own.send.get("session_id").and_then(|id| id.as_str());
    if of.is_none_or(|of| of.trim().is_empty() || session_id.is_some_and(|id| id != of)) {
        return bad("send.session_id is not the conversation the talk is in");
    }
    // The words are the talk's to put in, and each has a key of its own.
    if ["message", "idempotency_key"]
        .iter()
        .any(|key| own.send.contains_key(*key))
    {
        return bad("send has a message or its key: the talk writes those");
    }
    if own
        .send
        .get("options")
        .is_some_and(|options| !options.is_object())
    {
        return bad("send.options is not an object");
    }
    if own.brief.len() > BRIEF_BYTES {
        return bad(&format!("brief is over {BRIEF_BYTES} bytes"));
    }
    let names = [
        ("name", &own.name),
        ("about", &own.about),
        ("harness_name", &own.harness_name),
    ];
    for (key, text) in names {
        let long = text.chars().count() > NAME_CHARS;
        if text.trim().is_empty() || long || text.contains(char::is_control) {
            return bad(&format!(
                "{key} is not one line of 1 to {NAME_CHARS} characters"
            ));
        }
    }
    Ok(())
}

/// What a talk in this side chat would be, all of it looked up.
struct Look {
    service: Service,
    talker: Result<Talker, Why>,
    consult: Option<Consult>,
}

async fn look(
    state: &AppState,
    cfg: &TalkConfig,
    session_id: Option<&str>,
) -> Result<Look, String> {
    let consulting = async {
        match session_id {
            Some(session_id) => consult(state, session_id).await.map(Some),
            None => Ok(None),
        }
    };
    let (talker, consult) = tokio::join!(talker(state, cfg), consulting);
    let name = talker.as_ref().ok().map(|talker| talker.name.as_str());
    Ok(Look {
        service: trouble::service(cfg.provider.trim(), name),
        talker,
        consult: consult?,
    })
}

impl Look {
    fn problem(&self) -> Option<Problem> {
        let why = match &self.talker {
            Err(why) => Some(*why),
            Ok(talker) => match talker.state.as_str() {
                "ready" => None,
                "no_key" => Some(Why::NoKey),
                "key_refused" => Some(Why::KeyRefused),
                "no_model" => Some(Why::NoModel),
                _ => Some(Why::Unknown),
            },
        };
        if let Some(why) = why {
            return Some(trouble::problem(self.service.clone(), why));
        }
        let consult = self.consult.as_ref().filter(|it| !it.available)?;
        let model = consult.display_name.as_ref().unwrap_or(&consult.model);
        Some(Problem {
            service: Some(trouble::service(&consult.provider, None)),
            ..Problem::new(
                "side_chat_no_model",
                format!(
                    "{model}, which looks things up in this side chat, is not available. Set up its provider, or choose another model."
                ),
                &[WayOut::Choose, WayOut::Key],
            )
        })
    }

    fn price(&self) -> Option<f64> {
        self.model()?.usd_per_minute
    }

    fn model(&self) -> Option<&TalkerModel> {
        self.talker.as_ref().ok()?.model()
    }
}

pub async fn options(state: &AppState, req: OptionsRequest) -> Result<OptionsResponse, String> {
    let cfg = state.cfg.read().await.clone();
    let on = cfg.parts.voice_chat;
    let cfg = cfg.talk.clone();
    let language = language_choice::tag(req.language.as_deref())?;
    if let Some(own) = &req.conversation {
        check_own(own, req.session_id.as_deref())?;
    }
    let side_chat = req.session_id.as_deref();
    let look = look(
        state,
        &cfg,
        side_chat.filter(|_| req.conversation.is_none()),
    )
    .await?;
    let problem = if on {
        look.problem()
    } else {
        Some(Problem::switched_off(Part::VoiceChat))
    };
    let (service, model, price) = (&look.service, look.model(), look.price());
    let question = match (&req.conversation, &look.consult) {
        (Some(own), _) => Some(question_of_own(service, model, price, own)),
        (None, Some(consult)) => Some(question(service, model, price, consult)),
        (None, None) => None,
    };
    let (model_name, usd_per_minute) = (look.model().map(|it| it.name.clone()), look.price());
    let talker = look.talker.ok();
    Ok(OptionsResponse {
        ready: problem.is_none(),
        problem,
        service: look.service,
        model_name,
        usd_per_minute,
        voice: talker
            .as_ref()
            .map(|talker| voice_for(&cfg, talker, language.as_deref()))
            .unwrap_or_default(),
        model: talker.as_ref().map_or(cfg.model, |it| it.model.clone()),
        voices: talker.map(|talker| talker.voices).unwrap_or_default(),
        pause_after_secs: cfg.pause_after_secs,
        limit_minutes: cfg.limit_minutes,
        consult: look.consult,
        question,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StartRequest {
    /// The side chat, or the conversation of `conversation`.
    pub session_id: String,
    /// The conversation the talk is in, when that is no side chat: its agent
    /// gets what the person asks for as messages of theirs.
    #[serde(default)]
    pub conversation: Option<Conversation>,
    /// Function that receives every event of the talk, with the sound.
    /// Deliveries may arrive out of order: order them by `seq`.
    pub output_function_id: String,
    /// BCP-47 language to begin in, such as `en` or `pt-BR`. Absent, it speaks
    /// the person's.
    #[serde(default)]
    pub language: Option<String>,
    /// One of the `voices` of `voice::talk::options`.
    #[serde(default)]
    pub voice: Option<String>,
    /// Samples a second of the sound, both ways: 16000 (default) or 24000.
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Who the person said yes to. Without the one that talks, and the one
    /// that looks things up where it needs a yes, it refuses `not_agreed`.
    #[serde(default)]
    pub agreed: AgreedTo,
    /// The ended talk of this side chat that it goes on from: its time and its
    /// price go on adding up.
    #[serde(default)]
    pub continues: Option<String>,
    /// End it after this long with nobody speaking and nothing looked up, 10
    /// to 600. Absent: `talk.pause_after_secs` of the settings.
    #[serde(default)]
    #[schemars(range(min = 10, max = 600))]
    pub pause_after_secs: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StartResponse {
    pub talk_id: String,
    /// What `push`, `hush` and `stop` ask for.
    pub talk_token: String,
    pub session_id: String,
    pub service: Service,
    pub model: String,
    pub voice: String,
    pub sample_rate: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd_per_minute: Option<f64>,
    /// The talk ends after this long with nobody speaking and nothing looked
    /// up.
    pub ends_after_silence_secs: u32,
    /// It ends after this long without a push.
    pub ends_without_audio_secs: u32,
    /// It ends after this long, unless a push asks for more.
    pub ends_after_secs: u32,
}

/// The person did not say yes to `service`, for `what`.
fn not_agreed(what: &str, service: &Service, question: Question) -> String {
    json!({
        "code": "not_agreed",
        "for": what,
        "message": question.text,
        "title": question.title,
        "agreed": question.agreed,
        "service": service,
        "ways_out": [WayOut::Agree],
    })
    .to_string()
}

pub async fn start(state: &Arc<AppState>, req: StartRequest) -> Result<StartResponse, String> {
    validate_output_function_id(&req.output_function_id)?;
    let language = language_choice::tag(req.language.as_deref())?;
    let sample_rate = req.sample_rate.unwrap_or(16_000);
    if ![16_000, 24_000].contains(&sample_rate) {
        return Err(format!("sample_rate {sample_rate} is not 16000 or 24000"));
    }
    let cfg = state.cfg.read().await.clone();
    if !cfg.parts.voice_chat {
        return Err(Problem::switched_off(Part::VoiceChat).into());
    }
    let cfg = cfg.talk.clone();
    let own = req.conversation;
    if let Some(own) = &own {
        check_own(own, Some(&req.session_id))?;
        // It costs money and opens their microphone in a chat that acts.
        if !screens::is_calling(&state.iii).await {
            return Err(refusal(
                "only_the_person",
                "a talk in the person's own chat is theirs to start, on their own screen",
            ));
        }
    }
    let idle_secs = req.pause_after_secs.unwrap_or(cfg.pause_after_secs);
    if req
        .pause_after_secs
        .is_some_and(|secs| !(10..=600).contains(&secs))
    {
        return Err(format!(
            "pause_after_secs {idle_secs} is not between 10 and 600"
        ));
    }
    let side_chat = own.is_none().then_some(req.session_id.as_str());
    let look = look(state, &cfg, side_chat).await?;
    if let Some(problem) = look.problem() {
        return Err(problem.into());
    }
    let usd_per_minute = look.price();
    let Look {
        service,
        talker,
        consult,
    } = look;
    let Ok(talker) = talker else {
        return Err(too_old());
    };
    // All looked at before anything leaves: the talk begins with the
    // conversation's last messages.
    let yes = |to: &[String], id: &str| to.iter().any(|it| it.trim() == id);
    let model = talker.model();
    let (question, harness) = match (&own, &consult) {
        (Some(own), _) => (
            question_of_own(&service, model, usd_per_minute, own),
            own.harness_name.clone(),
        ),
        (None, Some(consult)) => (
            question(&service, model, usd_per_minute, consult),
            consult.harness_name.clone(),
        ),
        (None, None) => return Err(too_old()),
    };
    if !yes(&req.agreed.talk, &service.id) {
        return Err(not_agreed("talk", &service, question));
    }
    let consults = consult
        .as_ref()
        .filter(|it| yes(&req.agreed.consult, &it.provider));
    if let Some(consult) = consult
        .as_ref()
        .filter(|it| it.needs_yes && consults.is_none())
    {
        let who = trouble::service(&consult.provider, None);
        return Err(not_agreed("consult", &who, question));
    }
    let voice = req.voice.filter(|voice| !voice.trim().is_empty());
    let voice = voice.unwrap_or_else(|| voice_for(&cfg, &talker, language.as_deref()));
    let start = Start {
        session_id: req.session_id,
        output_function_id: req.output_function_id,
        language,
        sample_rate,
        service: service.clone(),
        model: talker.model.clone(),
        voice: voice.clone(),
        usd_per_minute,
        consult: consults.map(|it| it.provider.clone()),
        harness,
        idle_secs: idle_secs as f64,
        limit_secs: cfg.limit_minutes as f64 * 60.0,
        continues: req.continues,
        own,
    };
    // Looking all of it up took a while, and from here on it is paid for.
    if let Some(refusal) = state.off_by_now(Part::VoiceChat).await {
        return Err(refusal);
    }
    let talk = state.talks.start(state, start).await?;
    if let Some(refusal) = state.off_by_now(Part::VoiceChat).await {
        talk.end(TalkOver::Stopped).await;
        return Err(refusal);
    }
    Ok(StartResponse {
        talk_id: talk.id.clone(),
        talk_token: talk.token.clone(),
        session_id: talk.session_id.clone(),
        service,
        model: talker.model,
        voice,
        sample_rate,
        usd_per_minute,
        ends_after_silence_secs: idle_secs as u32,
        ends_without_audio_secs: NO_AUDIO_SECS as u32,
        ends_after_secs: cfg.limit_minutes as u32 * 60,
    })
}

fn refused(refused: Refused) -> String {
    match refused {
        Refused::NotFound => refusal(
            "talk_not_found",
            "no talk with this talk_id; start one with voice::talk::start",
        ),
        Refused::Stranger => refusal(
            "wrong_talk_token",
            "talk_token is the one voice::talk::start answered, and only its app has it",
        ),
        Refused::Ended(Over { reason, bill, .. }) => json!({
            "code": "talk_ended",
            "message": "the talk has ended; voice::talk::start with continues goes on from it",
            "reason": reason,
            "bill": bill,
        })
        .to_string(),
        Refused::Other(message) => message,
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PushRequest {
    pub talk_id: String,
    /// The one `voice::talk::start` answered.
    pub talk_token: String,
    /// Counts the chunks, one by one: those that overtake each other are put
    /// back in order, and one that comes more than 250 ms late is rejected.
    pub seq: u64,
    /// Little-endian signed 16-bit mono PCM at the talk's sample rate, base64.
    /// Empty while the microphone is muted.
    pub pcm16_base64: String,
    /// The person tapped to go on past the limit. It counts once the talk said
    /// that it ends.
    #[serde(default)]
    pub more: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PushResponse {
    pub accepted: bool,
    pub seq: u64,
    pub state: TalkState,
}

fn pcm(pcm16_base64: &str) -> Result<Vec<u8>, String> {
    let pcm = base64::engine::general_purpose::STANDARD
        .decode(pcm16_base64.trim())
        .map_err(|_| "audio chunk is not valid base64".to_string())?;
    match pcm.len() {
        len if len > MAX_PUSH_BYTES => Err(format!(
            "audio chunk is {len} bytes, over the {MAX_PUSH_BYTES}-byte cap"
        )),
        len if len % 2 != 0 => Err("audio chunk has an odd byte count".into()),
        _ => Ok(pcm),
    }
}

pub async fn push(state: &AppState, req: PushRequest) -> Result<PushResponse, String> {
    let talk = state
        .talks
        .get(&req.talk_id, &req.talk_token)
        .map_err(refused)?;
    let pcm = pcm(&req.pcm16_base64)?;
    let state = talk.push(req.seq, pcm, req.more).await.map_err(refused)?;
    Ok(PushResponse {
        accepted: true,
        seq: req.seq,
        state,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HushRequest {
    pub talk_id: String,
    /// The one `voice::talk::start` answered.
    pub talk_token: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HushResponse {
    /// The sound of events up to this `seq` is of what was cut.
    pub through_seq: u64,
}

pub async fn hush(state: &AppState, req: HushRequest) -> Result<HushResponse, String> {
    let talk = state
        .talks
        .get(&req.talk_id, &req.talk_token)
        .map_err(refused)?;
    let through_seq = talk.hush().await.map_err(refused)?;
    Ok(HushResponse { through_seq })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub talk_id: String,
    /// The one `voice::talk::start` answered.
    pub talk_token: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StopResponse {
    pub talk_id: String,
    pub session_id: String,
    /// `stopped`, unless it had ended before.
    pub reason: TalkOver,
    pub bill: Bill,
}

pub async fn stop(state: &AppState, req: StopRequest) -> Result<StopResponse, String> {
    let talk = state
        .talks
        .get(&req.talk_id, &req.talk_token)
        .map_err(refused)?;
    let over = talk.end(TalkOver::Stopped).await;
    Ok(StopResponse {
        talk_id: talk.id.clone(),
        session_id: talk.session_id.clone(),
        reason: over.reason,
        bill: over.bill,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn consult(provider: &str, model: &str, needs_yes: bool) -> Consult {
        Consult {
            model: model.into(),
            provider: provider.into(),
            display_name: None,
            is_default: true,
            available: true,
            needs_yes,
            harness: "claude-code".into(),
            harness_name: "Claude Code".into(),
        }
    }

    fn talker(state: &str) -> Talker {
        let voice =
            |id: &str, language: &str| json!({ "id": id, "name": id, "language": language });
        serde_json::from_value(json!({
            "provider": "openai", "name": "OpenAI", "state": state, "model": "gpt-live-1.2",
            "models": [{ "id": "gpt-live-1.2", "name": "GPT-Live 1.2", "usd_per_minute": 0.05 }],
            "voice": "marin",
            "voices": [voice("marin", "en"), voice("cedar", "en"), voice("bossa", "pt-BR"),
                voice("tempo", "pt-BR")],
        }))
        .unwrap()
    }

    // Prevents: a yes to "a summary", when the last messages go as they are.
    #[test]
    fn the_question_says_what_goes_to_whom_and_what_it_costs() {
        let openai = trouble::service("openai", None);
        let talker = talker("ready");
        let ask = |price, consult| question(&openai, talker.model(), price, &consult);
        let always = [
            "Your voice goes to GPT-Live 1.2, by OpenAI,",
            "It also gets this conversation, without you asking: its title, how it began",
            "its last messages, word for word and with their commands (up to 18 KB)",
            "what is new in it, about every 20 seconds until the talk ends",
            "of this side chat it gets the last 12 messages",
            "every answer that is looked up, to be spoken",
            "the answers to what you type here",
        ];
        // One company hears and reads: it is told of both all the same.
        let same = ask(Some(0.05), consult("openai", "gpt-6-luna", true));
        assert_eq!(same.title, "Talk through OpenAI?");
        assert_eq!(same.agreed.talk, ["openai"]);
        assert_eq!(same.agreed.consult, ["openai"]);
        for part in [
            "gpt-6-luna, also by OpenAI, looks things up: this conversation goes to it word for word",
            "with the path of its folder and what it reads of files, of commands and of the web",
            "US$ 0.05 a minute",
            "silence included",
        ] {
            assert!(same.text.contains(part), "{}", same.text);
        }
        // Agreed to before, in this side chat: it is said again.
        let again = ask(None, consult("openai", "gpt-6-luna", false));
        assert!(again.text.contains("gpt-6-luna, also by OpenAI"));
        assert!(again.agreed.consult.is_empty());

        // Claude has the conversation; the answers still go to be spoken.
        let claude = ask(
            Some(0.05),
            consult("claude-code", "claude-haiku-5-5", false),
        );
        assert!(!claude.text.contains("files"), "{}", claude.text);
        assert!(claude.agreed.consult.is_empty());

        // A third one is named, with what it gets.
        let third = ask(None, consult("mistral", "large", true));
        assert!(third.text.contains("large, by mistral, looks things up"));
        assert_eq!(third.agreed.consult, ["mistral"]);

        for asked in [same, again, claude, third] {
            for part in always {
                assert!(asked.text.contains(part), "{part}: {}", asked.text);
            }
            for not in ["summary", "mask", "secret"] {
                assert!(!asked.text.contains(not), "{not}: {}", asked.text);
            }
        }
    }

    // Prevents: a yes to the voice for something else than what it gets.
    #[test]
    fn the_question_of_an_own_conversation_names_who_gets_what() {
        let openai = trouble::service("openai", None);
        let own = Conversation {
            send: Default::default(),
            brief: "Four cards.".into(),
            about: "what Home shows".into(),
            name: "Home".into(),
            harness_name: "Codex".into(),
            acts_alone: false,
        };
        let talker = talker("ready");
        let asked = question_of_own(&openai, talker.model(), Some(0.05), &own);
        assert_eq!(
            asked.text,
            "Your voice goes to GPT-Live 1.2, by OpenAI, while the microphone is on. It also \
             gets, without you asking: what Home shows, the last 12 messages of this chat, and \
             every answer, even to what you type here. Codex does what you ask for, as when \
             you type it. It costs about US$ 0.05 a minute on your OpenAI key, silence included. \
             What Codex does is billed apart."
        );
        assert_eq!(asked.agreed.talk, ["openai"]);
        assert!(asked.agreed.consult.is_empty());
        // A yes to it is one to whoever is in the room.
        let alone = Conversation {
            acts_alone: true,
            ..own.clone()
        };
        let alone = question_of_own(&openai, talker.model(), Some(0.05), &alone);
        assert!(alone.text.contains(
            "as when you type it. Whoever is near the microphone can ask for things. It costs"
        ));
        let unknown = question_of_own(&openai, None, None, &own);
        assert!(
            unknown
                .text
                .ends_with("OpenAI charges your key by the minute, silence included.")
        );
    }

    // The question's number is the harness's.
    #[test]
    fn the_opening_is_as_long_as_the_question_says() {
        let harness = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/src/side_chat/consult/source.rs"
        ));
        let bytes = format!("DIGEST_BYTES: usize = {OPENING_KB}_000;");
        assert!(harness.contains(&bytes), "{bytes}");
    }

    #[test]
    fn a_voice_speaks_the_persons_language_unless_another_was_chosen() {
        let (cfg, talker) = (TalkConfig::default(), talker("ready"));
        for (language, voice) in [
            (None, "marin"),
            (Some("en-GB"), "marin"),
            (Some("pt-BR"), "bossa"),
            (Some("pt"), "bossa"),
            (Some("fi"), "marin"),
        ] {
            assert_eq!(voice_for(&cfg, &talker, language), voice, "{language:?}");
        }
        let chosen = |voice: &str| TalkConfig {
            voice: voice.into(),
            ..TalkConfig::default()
        };
        assert_eq!(voice_for(&chosen("tempo"), &talker, Some("en")), "tempo");
        // One that is not there any more would refuse the talk.
        assert_eq!(voice_for(&chosen("gone"), &talker, Some("pt-BR")), "bossa");
    }

    #[test]
    fn each_state_names_what_is_missing() {
        let look = |talker, available| Look {
            service: trouble::service("openai", None),
            talker,
            consult: Some(Consult {
                available,
                ..consult("openai", "gpt-6-luna", true)
            }),
        };
        for (state, code) in [
            ("no_key", "talk_no_key"),
            ("key_refused", "talk_key_refused"),
            ("no_model", "talk_no_model"),
            ("unknown", "talk_unknown"),
            ("new", "talk_unknown"),
        ] {
            let problem = look(Ok(talker(state)), true).problem().unwrap();
            assert_eq!(problem.code, code, "{state}");
        }
        assert_eq!(look(Ok(talker("ready")), true).problem(), None);
        let problem = look(Err(Why::NoProvider), true).problem().unwrap();
        assert_eq!(problem.code, "talk_no_provider");
        // It would talk, and could look nothing up: nothing is paid for that.
        let problem = look(Ok(talker("ready")), false).problem().unwrap();
        assert_eq!(problem.code, "side_chat_no_model");
        assert!(problem.message.contains("gpt-6-luna"));
    }

    #[test]
    fn a_chunk_is_whole_samples_and_not_too_long() {
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        assert_eq!(pcm(&encode(&[1, 2])), Ok(vec![1, 2]));
        assert_eq!(pcm(""), Ok(vec![]));
        for bad in [
            encode(&[1]),
            encode(&vec![0; MAX_PUSH_BYTES + 2]),
            "%".into(),
        ] {
            assert!(pcm(&bad).is_err());
        }
    }

    #[test]
    fn a_harness_from_before_and_another_kind_of_session_are_told_apart() {
        for (error, code) in [
            (
                "function_not_found: harness::side-chat::consult",
                "harness_missing",
            ),
            (
                "x not_a_consulting_side_chat y",
                "not_a_consulting_side_chat",
            ),
        ] {
            let refusal: Value = serde_json::from_str(&consult_refused(error)).unwrap();
            assert_eq!(refusal["code"], code);
        }
        assert_eq!(consult_refused("boom"), "boom");
    }
}
