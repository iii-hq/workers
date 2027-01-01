//! The Dashboard's own chat: one conversation per engine, the same on every
//! device. It is an ordinary one of the harness. This worker keeps which it is,
//! who runs it and what it may do, and hands the iii app all that a message of
//! it needs ([`Chat::send`]).
//!
//! The choice is one record, written as the board is: if it is what it was,
//! and on disk before anybody hears of it. Only the person's apps change it.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, OnceCell};

use crate::dashboard::bus::{Bus, Event, Outgoing};
use crate::dashboard::functions::{Home, event, serve};
use crate::dashboard::ideas::Idea;
use crate::dashboard::keeper::now_ms;
use crate::dashboard::records::{Records, Unavailable};
use crate::dashboard::refusal::{
    BAD_CHOICE, HARNESS_UNAVAILABLE, Refusal, STALE, STATE_UNAVAILABLE, TALK_MISSING, TALK_OLD,
};
use crate::dashboard::words::line;

pub mod harnesses;
pub mod lines;
pub mod told;

use harnesses::Harness;
use lines::{Lines, May};

pub const GET_FN: &str = "cockpit::dashboard::chat::get";
pub const SET_FN: &str = "cockpit::dashboard::chat::set";
pub const FRESH_FN: &str = "cockpit::dashboard::chat::fresh";
pub const HARNESSES_FN: &str = "cockpit::dashboard::chat::harnesses";
pub const TALK_FN: &str = "cockpit::dashboard::chat::talk";
pub const ON_CHANGED_FN: &str = "cockpit::dashboard::chat::on-changed";

const GET_DESCRIPTION: &str = "For the iii app: the Dashboard's own chat, one on every device. Answers which \
     conversation it is, who runs it, what it may do, and `send`: all that a harness::send of it takes besides the \
     message, its key and options.metadata. With `check` it also says what stands in the way of the next message.";
const SET_DESCRIPTION: &str = "For the iii app: the person chooses who runs the Dashboard's chat, what it may do by \
     itself, what it asks about and what it never does, and how a call hangs up. What is left out stays. Another \
     harness begins a new conversation, and the one before stays in Chats.";
const FRESH_DESCRIPTION: &str = "For the iii app: begins a new conversation on Home, with the same choices. The one \
     before stays in Chats.";
const HARNESSES_DESCRIPTION: &str = "For the iii app: who can run the Dashboard's chat, with whether each is told how \
     the Dashboard works and how far what the chat may do holds it.";
const TALK_DESCRIPTION: &str = "For the iii app: what a call with the Dashboard's chat needs. The answer goes as it is \
     into voice::talk::start, and its `session_id` and `conversation` into voice::talk::options, which has the price \
     and the question to the person. This starts no call.";
const ON_CHANGED_DESCRIPTION: &str = "The Dashboard's chat is another conversation, or who runs it, what it may do or \
     its call changed: observe it, then ask cockpit::dashboard::chat::get. Only the cockpit worker calls it.";
/// What whoever is no app of the person is told to do instead.
const PERSONS: &str = "Who runs the Dashboard's chat and what it may do is the person's to choose, in the chat itself";

const PERSONS_CALL: &str = "A call is the person's to begin, on their own screen: it costs money and opens \
     their microphone";

/// The harness that is the harness worker's own loop, chosen until another is.
pub const III: &str = "iii";
/// The approval worker's function that keeps "by itself" true where it runs,
/// and one that it had before.
const LET_THROUGH_FN: &str = "approval::let-through";
const GATE_FN: &str = "approval::get-settings";
/// What a call goes through: the worker, the function, the field by which it
/// takes a chat that is no side chat, and a function that the worker had before.
const CALLS: [(&str, &str, &str, &str); 2] = [
    (
        "voice",
        "voice::talk::start",
        "conversation",
        "voice::transcribe",
    ),
    (
        "harness",
        "harness::side-chat::said",
        "own",
        "harness::send",
    ),
];
/// What the voice is told before the first word, as the person is asked about
/// it: the text of `cockpit::dashboard::look`.
const TOLD: &str = "what the Dashboard shows and the titles of the chats that work or wait for you";

/// Of the stored record.
const VERSION: u32 = 1;
/// How often a change is made again on what somebody else wrote meanwhile, or
/// on an answer that was lost.
const TRIES: usize = 5;
/// For what other workers say of the chat.
const ASK: Duration = Duration::from_secs(3);
/// For what a check asks, all of it at once: the screen waits for it. The
/// harness gives each of its own 3 seconds.
const CHECK: Duration = Duration::from_millis(3_500);
/// For the models, when nobody asked for a check.
const SOON: Duration = Duration::from_secs(1);
const LIST: Duration = Duration::from_secs(8);
/// Seconds of silence after which a call hangs up: 1, 3 or 10 minutes.
const SILENCES: [u32; 3] = [60, 180, 600];
/// Characters of a harness's id, a provider's and a voice's, and of a model's.
const MAX_ID: usize = 64;
const MAX_MODEL: usize = 200;
/// What the app's effort picker sets on a message, and its size as JSON.
/// Nothing else of `options` is the picker's: a policy is not.
const EFFORT: [&str; 3] = ["thinking_level", "provider_options", "reasoning"];
const MAX_EFFORT: usize = 4 * 1024;

// ---- the choice -------------------------------------------------------------

/// Who runs the chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Who {
    /// An `id` of `cockpit::dashboard::chat::harnesses`.
    pub harness: String,
    /// The `id` of one of the harness's models. Left out: the harness's own
    /// choice, or for `iii` the model new chats start with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The `provider` of that model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The effort, as a message says it: `thinking_level`, `provider_options`
    /// and `reasoning`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Map<String, Value>>,
}

impl Default for Who {
    fn default() -> Self {
        Self {
            harness: III.to_string(),
            model: None,
            provider: None,
            options: None,
        }
    }
}

/// How a call is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Talk {
    /// It hangs up after this long with nobody speaking: 60, 180 or 600.
    pub pause_after_secs: u32,
    /// A voice of `voice::talk::options`. Left out: the one for the language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
}

impl Default for Talk {
    fn default() -> Self {
        Self {
            pause_after_secs: SILENCES[0],
            voice: None,
        }
    }
}

/// What is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    v: u32,
    pub rev: u64,
    pub session_id: String,
    pub who: Who,
    pub may: Lines,
    pub talk: Talk,
    pub began_at: u64,
    /// The person chose `who` while its screen said that nothing holds it to
    /// the lines. It is their word, never a reading of today: a harness that
    /// stops holding them gets no message until they choose it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unheld: bool,
    /// Keys of a newer version, kept as they came.
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Choice {
    fn new(rev: u64) -> Self {
        Self {
            v: VERSION,
            rev,
            session_id: new_session(),
            who: Who::default(),
            may: Lines::default(),
            talk: Talk::default(),
            began_at: now_ms(),
            unheld: false,
            extra: Map::new(),
        }
    }

    /// Another conversation. Nothing is made until its first message, and the
    /// one before stays in Chats.
    fn begin(&mut self) {
        self.session_id = new_session();
        self.began_at = now_ms();
    }

    /// `None`: there is none, or it cannot be read.
    fn read(raw: &Value) -> Result<Option<Self>, Unavailable> {
        if raw.is_null() {
            return Ok(None);
        }
        if raw["v"].as_u64().is_some_and(|v| v > VERSION.into()) {
            let why = "a newer cockpit worker wrote it: update this one";
            return Err(Unavailable::nothing_done(why));
        }
        let read = Self::deserialize(raw);
        if let Err(why) = &read {
            tracing::error!(%why, "the chat's record cannot be read: it starts again");
        }
        Ok(read.ok())
    }
}

fn new_session() -> String {
    format!("home-{}", uuid::Uuid::new_v4())
}

// ---- what they take and answer ----------------------------------------------

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct GetRequest {
    /// Looks also at whether the harness and the model are there, for
    /// `problem`: when the chat opens.
    pub check: Option<bool>,
    /// The `id` that this device says in `cockpit::dashboard::here`: `ideas`
    /// are about the view it shows. Left out: the one looking last.
    pub device: Option<String>,
}

/// Lines to change; the others stay.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SomeLines {
    /// Arrange the Dashboard.
    pub arrange: Option<May>,
    /// Read the engine.
    pub read: Option<May>,
    /// Act on the engine.
    pub act: Option<May>,
    /// Spend, delete, send out, and run what it writes: `ask` or `never`.
    pub spend: Option<May>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct SetRequest {
    /// Who runs it, whole. Another harness begins a new chat; another model or
    /// effort does not.
    pub who: Option<Who>,
    pub may: Option<SomeLines>,
    pub talk: Option<Talk>,
    /// Takes away what the person always allows in this chat.
    pub forget_always: Option<bool>,
    /// Refuses the change when the choice is at another revision.
    pub if_rev: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct FreshRequest {
    /// The chat to leave. When another has begun already, that one is answered:
    /// two devices that ask at once get one new chat.
    pub if_session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HarnessesRequest {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TalkRequest {
    /// The `id` that this device says in `cockpit::dashboard::here`: the voice
    /// is told what it shows. Left out: the one looking last.
    pub device: Option<String>,
}

/// What a `harness::send` of this chat has besides the message, its key and
/// `options.metadata`. All of it goes with every message, and nothing of the
/// app's own policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Send {
    pub session_id: String,
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Counts when the message creates the session.
    pub session: Value,
    /// What it is told, what it may do, and the effort.
    pub options: Value,
}

/// The chat as the voice worker takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Conversation {
    pub send: Send,
    /// What the voice knows when the call begins.
    pub brief: String,
    /// What `brief` tells, for the question to the person.
    pub about: String,
    pub name: String,
    /// Who does what is asked for.
    pub harness_name: String,
    /// It acts on the engine without asking: the voice's question says that
    /// whoever is near the microphone can ask it to.
    pub acts_alone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Call {
    pub session_id: String,
    pub conversation: Conversation,
    #[serde(flatten)]
    pub talk: Talk,
}

/// The call that the app makes before the first message of a `session_id`, on an
/// engine with approval-gate: by it the four lines do the asking, on a card with
/// "Always allow this here", and not the approval-gate's mode before them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Gate {
    Call {
        function_id: String,
        payload: Value,
    },
    /// Its approval-gate is older and asks before every call.
    Old {
        old: bool,
    },
}

/// Why the next message would fail, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    /// `harness_gone`, `sign_in`, `install`, `not_held`, `model_gone` or
    /// `no_model`.
    pub code: String,
    pub message: String,
    /// `who`: choose another. `sign_in` and `install`: what the app has for the
    /// harness.
    pub way_out: String,
}

fn problem(code: &str, message: impl Into<String>, way_out: &str) -> Problem {
    Problem {
        code: code.to_string(),
        message: message.into(),
        way_out: way_out.to_string(),
    }
}

/// The Dashboard's chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Chat {
    pub rev: u64,
    /// The conversation. Its session is there from the first message on.
    pub session_id: String,
    /// Who runs it, with the model that the next message goes to.
    pub who: Who,
    pub may: Lines,
    pub talk: Talk,
    pub send: Send,
    /// How many functions the person always allows in this chat.
    pub always: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<Gate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    pub began_at: u64,
    /// For the empty chat, of the view in front of the person: three, the last
    /// of which changes the Dashboard.
    #[serde(default)]
    pub ideas: Vec<Idea>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Who runs it. With another harness the `session_id` is another.
    Who,
    May,
    Talk,
    Always,
    /// Another chat began.
    Fresh,
}

/// `cockpit::dashboard::chat::on-changed`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Changed {
    pub rev: u64,
    pub session_id: String,
    pub reason: Reason,
}

/// The models of the harness that runs a chat, asked once: by the first to need
/// them.
struct Models<'a> {
    chats: &'a Chats,
    harness: String,
    /// Another harness chooses by itself when the person chose none.
    looked_at: bool,
    within: Duration,
    rows: OnceCell<Vec<Value>>,
}

impl<'a> Models<'a> {
    fn of(chats: &'a Chats, who: &Who, within: Duration) -> Self {
        Self {
            chats,
            harness: who.harness.clone(),
            looked_at: who.harness == III || who.model.is_some(),
            within,
            rows: OnceCell::new(),
        }
    }

    /// Asks now, for who will need them.
    async fn ask(&self) {
        if self.looked_at {
            self.rows().await;
        }
    }

    async fn rows(&self) -> &[Value] {
        let ask = async || {
            let ask = json!({ "harness": self.harness });
            let list = self
                .chats
                .ask("harness::harnesses::models", ask, self.within);
            let list = list.await.unwrap_or_default();
            list["models"].as_array().cloned().unwrap_or_default()
        };
        self.rows.get_or_init(ask).await
    }

    /// Whether the harness has the model that a message would name. `None`:
    /// nobody could be asked. That is also what it says when the model's own
    /// provider lists nothing, whatever the others list.
    async fn has(&self, model: &str, provider: Option<&str>) -> Option<bool> {
        let rows = self.rows().await.iter();
        let own = rows.filter(|row| provider.is_none_or(|own| row["provider"] == *own));
        let mut own = own.peekable();
        own.peek()?;
        Some(own.any(|row| row["id"] == *model))
    }
}

// ---- what they do -----------------------------------------------------------

pub struct Chats {
    bus: Arc<dyn Bus>,
    records: Records,
    /// One change at a time.
    changing: Mutex<()>,
    /// As read or written last: what is answered while State is away.
    last: RwLock<Option<Choice>>,
}

fn unavailable(error: Unavailable) -> Refusal {
    let message = match error.perhaps_done {
        true => format!(
            "nobody knows whether the Dashboard's chat was changed: {}. Open it again to see",
            error.why
        ),
        false => format!(
            "The Dashboard's chat cannot be read or changed now: {}. Nothing was changed",
            error.why
        ),
    };
    Refusal::new(STATE_UNAVAILABLE, message)
}

fn bad_choice(message: impl Into<String>) -> Refusal {
    Refusal::new(BAD_CHOICE, message)
}

impl Chats {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            records: Records::new(bus.clone()),
            bus,
            changing: Mutex::default(),
            last: RwLock::default(),
        }
    }

    async fn ask(
        &self,
        function_id: &str,
        payload: Value,
        within: Duration,
    ) -> Result<Value, Error> {
        self.bus
            .call(Outgoing::new(function_id, payload, within))
            .await
    }

    fn remember(&self, choice: &Choice) {
        let mut last = self.last.write().unwrap_or_else(PoisonError::into_inner);
        *last = Some(choice.clone());
    }

    /// The choice there is; the first to ask makes it, for every device.
    pub async fn choice(&self) -> Result<Choice, Refusal> {
        let raw = match self.records.chat().await {
            Ok(raw) => raw,
            Err(away) => {
                let last = self.last.read().unwrap_or_else(PoisonError::into_inner);
                return last.clone().ok_or_else(|| unavailable(away));
            }
        };
        if let Some(choice) = Choice::read(&raw).map_err(unavailable)? {
            self.remember(&choice);
            return Ok(choice);
        }
        self.change(|_| Ok(None)).await
    }

    /// The id of the chat, for who only wants to leave it out, and waits no
    /// longer than `within` for it.
    pub async fn known(&self, within: Duration) -> Option<String> {
        let last = |last: &Option<Choice>| last.as_ref().map(|own| own.session_id.clone());
        let known = last(&self.last.read().unwrap_or_else(PoisonError::into_inner));
        if known.is_some() {
            return known;
        }
        let choice = tokio::time::timeout(within, self.choice()).await;
        choice.ok()?.ok().map(|own| own.session_id)
    }

    /// Changes what is stored, one change at a time, and tells who observes.
    /// `make` says what it is after: `None` leaves it as it is.
    async fn change(
        &self,
        make: impl Fn(&Choice) -> Result<Option<(Choice, Reason)>, Refusal>,
    ) -> Result<Choice, Refusal> {
        let _one = self.changing.lock().await;
        for _ in 0..TRIES {
            let raw = self.records.chat().await.map_err(unavailable)?;
            let there = Choice::read(&raw).map_err(unavailable)?;
            let own = there.clone().unwrap_or_else(|| {
                // Devices that knew one that cannot be read ask again.
                Choice::new(raw["rev"].as_u64().map_or(1, |rev| rev.saturating_add(1)))
            });
            let (next, reason) = match make(&own)? {
                Some((mut next, reason)) => {
                    next.rev = own.rev.saturating_add(1);
                    (next, Some(reason))
                }
                None if there.is_some() => return Ok(own),
                None => (own, None),
            };
            let value = json!(next);
            if !self.write(&raw, &value).await? {
                continue;
            }
            self.remember(&next);
            if let Some(reason) = reason {
                let changed = Changed {
                    rev: next.rev,
                    session_id: next.session_id.clone(),
                    reason,
                };
                self.bus.emit(Event {
                    function_id: ON_CHANGED_FN,
                    event: json!(changed),
                    waits: true,
                });
            }
            return Ok(next);
        }
        let busy = "other devices change it all the time";
        Err(unavailable(Unavailable::nothing_done(busy)))
    }

    /// `false`: somebody else wrote meanwhile. A write whose answer was lost is
    /// made again: once there, it is there.
    async fn write(&self, there: &Value, value: &Value) -> Result<bool, Refusal> {
        let mut lost = None;
        for _ in 0..TRIES {
            match self.records.swap_chat(there, value).await {
                Ok(swap) => return Ok(swap.stored(value)),
                Err(error) if error.perhaps_done => lost = Some(error),
                Err(error) => return Err(unavailable(lost.unwrap_or(error))),
            }
        }
        Err(unavailable(lost.expect("it was lost each time")))
    }

    pub async fn get(&self, request: GetRequest) -> Result<Chat, Refusal> {
        let choice = self.choice().await?;
        Ok(self.said(choice, request.check.unwrap_or_default()).await)
    }

    /// The harness holds the lines again: the person's word was for before.
    async fn held(&self, choice: Choice) -> Choice {
        let held = self.change(|own| {
            let mut next = own.clone();
            next.unheld = false;
            let still = own.unheld && own.who.harness == choice.who.harness;
            Ok(still.then_some((next, Reason::Who)))
        });
        match held.await {
            Ok(own) if own.session_id == choice.session_id && own.who == choice.who => own,
            // Whoever changed more of it has told everybody to ask again.
            _ => choice,
        }
    }

    /// Whether the screen says of `harness` that nothing holds it to the lines.
    /// `None`: nobody can say, for its worker is away or starting.
    async fn unheld(&self, harness: &str) -> Option<bool> {
        let all = self.harnesses().await.ok()?;
        all.iter().find(|one| one.id == harness)?.unheld()
    }

    pub async fn set(&self, request: SetRequest) -> Result<Chat, Refusal> {
        let who = request.who.map(checked).transpose()?;
        if let Some(talk) = &request.talk {
            if !SILENCES.contains(&talk.pause_after_secs) {
                return Err(bad_choice(
                    "a call hangs up after 60, 180 or 600 seconds of silence",
                ));
            }
            if let Some(voice) = &talk.voice {
                id("a voice", voice, MAX_ID)?;
            }
        }
        let unheld = match &who {
            Some(who) => self.unheld(&who.harness).await,
            None => None,
        };
        let may = request.may.unwrap_or_default();
        if may.spend == Some(May::Itself) {
            return Err(bad_choice(
                "spending, deleting and sending out are never done without asking: `spend` is \
                 \"ask\" or \"never\"",
            ));
        }
        let choice = self
            .change(|own| {
                stale(request.if_rev, own)?;
                let mut next = own.clone();
                let mut reason = None;
                if let Some(talk) = request.talk.as_ref().filter(|talk| **talk != own.talk) {
                    next.talk = talk.clone();
                    reason = Some(Reason::Talk);
                }
                let lines = Lines {
                    arrange: may.arrange.unwrap_or(own.may.arrange),
                    read: may.read.unwrap_or(own.may.read),
                    act: may.act.unwrap_or(own.may.act),
                    spend: may.spend.unwrap_or(own.may.spend),
                };
                if lines != own.may {
                    next.may = lines;
                    reason = Some(Reason::May);
                }
                if let Some(who) = &who {
                    let same = who.harness == own.who.harness;
                    if !same {
                        next.begin();
                    }
                    next.who = who.clone();
                    next.unheld = unheld.unwrap_or(same && own.unheld);
                    if next.who != own.who || next.unheld != own.unheld {
                        reason = Some(Reason::Who);
                    }
                }
                Ok(reason.map(|reason| (next, reason)))
            })
            .await?;
        let choice = match request.forget_always {
            Some(true) => self.forget(choice).await?,
            _ => choice,
        };
        Ok(self.said(choice, false).await)
    }

    /// Takes away what the person always allows in this chat. The harness keeps
    /// it, so it does it before anybody is told; and it comes after the rest,
    /// which can be refused.
    async fn forget(&self, choice: Choice) -> Result<Choice, Refusal> {
        let ask = json!({ "session_id": choice.session_id });
        let forgotten = self.ask("harness::limits::forget", ask, LIST).await;
        if let Err(error) = forgotten {
            let message = format!(
                "the harness did not say that it forgot what is always allowed in this chat ({error}). \
                 Try again; whatever else was asked for is done"
            );
            return Err(Refusal::new(HARNESS_UNAVAILABLE, message));
        }
        let told = self.change(|own| Ok(Some((own.clone(), Reason::Always))));
        Ok(told.await.unwrap_or_else(|refusal| {
            tracing::warn!(
                refusal.message,
                "nobody is told that what was always allowed is forgotten"
            );
            choice
        }))
    }

    pub async fn fresh(&self, request: FreshRequest) -> Result<Chat, Refusal> {
        let choice = self
            .change(|own| {
                let left = request.if_session_id.as_ref();
                if left.is_some_and(|left| *left != own.session_id) {
                    return Ok(None);
                }
                let mut next = own.clone();
                next.begin();
                Ok(Some((next, Reason::Fresh)))
            })
            .await?;
        Ok(self.said(choice, false).await)
    }

    /// A session was deleted: when it was the Dashboard's, another begins. A
    /// deleted id is never used again. Anybody can say so, and it is looked at.
    pub async fn deleted(&self, session_id: &str) -> Result<(), Refusal> {
        if self.choice().await?.session_id != session_id {
            return Ok(());
        }
        let ask = json!({ "session_id": session_id });
        // It answers null of a session that is not there.
        let gone = matches!(self.ask("session::get", ask, LIST).await, Ok(Value::Null));
        if gone {
            let left = Some(session_id.to_string());
            self.fresh(FreshRequest {
                if_session_id: left,
            })
            .await?;
        }
        Ok(())
    }

    /// The harnesses there are, as the "Who" screen says them.
    pub async fn harnesses(&self) -> Result<Vec<Harness>, Refusal> {
        self.list(LIST).await.map_err(|error| {
            let message = format!("the harness worker does not answer: {error}");
            Refusal::new(HARNESS_UNAVAILABLE, message)
        })
    }

    async fn list(&self, within: Duration) -> Result<Vec<Harness>, Error> {
        let list = self.ask("harness::harnesses::list", json!({}), within);
        Ok(harnesses::of(&list.await?))
    }

    /// What a call needs, with `brief` for the voice. Refused before the person
    /// is asked for a yes: nothing would be done of what they say.
    pub async fn call(&self, brief: String) -> Result<Call, Refusal> {
        for call in CALLS {
            self.takes(call).await?;
        }
        let choice = self.choice().await?;
        let (chat, all) = tokio::join!(self.said(choice, true), self.list(CHECK));
        if let Some(problem) = chat.problem {
            let mut refusal = Refusal::new(HARNESS_UNAVAILABLE, problem.message.clone());
            refusal.data = Some(json!({ "problem": problem }));
            return Err(refusal);
        }
        // One that nothing holds asks by its own rules, or not at all.
        let unheld = chat.send.options["functions"]["unheld"] == true;
        let acts_alone = chat.may.act == May::Itself || unheld;
        let own = all.unwrap_or_default().into_iter();
        let own = own.filter(|harness| harness.id == chat.who.harness);
        let name = own.map(|harness| harness.name).next();
        Ok(Call {
            session_id: chat.session_id,
            conversation: Conversation {
                send: chat.send,
                brief,
                about: TOLD.to_string(),
                name: "the Dashboard".to_string(),
                harness_name: name.unwrap_or_else(|| harnesses::name_of(&chat.who.harness)),
                acts_alone,
            },
            talk: chat.talk,
        })
    }

    /// Whether the function is there and takes the field. An engine that does
    /// not say stops nobody: the call says it then.
    async fn takes(
        &self,
        (worker, function_id, field, before): (&str, &str, &str, &str),
    ) -> Result<(), Refusal> {
        let info = |function_id: &str| {
            let ask = json!({ "function_id": function_id });
            self.ask("engine::functions::info", ask, ASK)
        };
        // As the engine says it of a function that nobody registered.
        let absent = |answer: &Result<Value, Error>| matches!(answer, Err(Error::Remote { code, .. }) if code == "NOT_FOUND");
        let there = info(function_id).await;
        let old = match &there {
            Ok(info) => info["request_schema"]["properties"][field].is_null(),
            Err(_) if !absent(&there) => false,
            Err(_) if absent(&info(before).await) => {
                return Err(refused(
                    TALK_MISSING,
                    worker,
                    format!(
                        "Talking with the Dashboard needs the {worker} worker, and it is not running on this engine"
                    ),
                ));
            }
            Err(_) => true,
        };
        match old {
            false => Ok(()),
            true => Err(refused(
                TALK_OLD,
                worker,
                format!(
                    "Update the {worker} worker to talk with the Dashboard: this one is older than that"
                ),
            )),
        }
    }

    /// The choice with all that others know of it. What does not answer is left
    /// out, and stops nobody from writing.
    async fn said(&self, mut choice: Choice, check: bool) -> Chat {
        let models = Models::of(self, &choice.who, if check { CHECK } else { SOON });
        let ((who, none), list, always, gate) = tokio::join!(
            self.who(&choice, &models),
            async {
                match check {
                    true => Some(tokio::join!(self.list(CHECK), models.ask()).0),
                    false => None,
                }
            },
            self.always(&choice.session_id),
            async {
                match choice.who.harness == III {
                    true => self.gate(&choice).await,
                    false => None,
                }
            },
        );
        let mut problem = none;
        if let Some(list) = list {
            let own = |all: &Vec<Harness>| all.iter().find(|one| one.id == who.harness)?.unheld();
            if choice.unheld && list.as_ref().ok().and_then(own) == Some(false) {
                choice = self.held(choice).await;
            }
            let wrong = Self::wrong(list, &who, choice.unheld, &models).await;
            problem = wrong.or(problem);
        }
        Chat {
            rev: choice.rev,
            send: send(&choice, &who),
            session_id: choice.session_id,
            who,
            may: choice.may,
            talk: choice.talk,
            always,
            gate,
            problem,
            began_at: choice.began_at,
            // `Home` knows the views.
            ideas: Vec::new(),
        }
    }

    /// Who runs it, with the model that the next message goes to, or why there is
    /// none.
    async fn who(&self, choice: &Choice, models: &Models<'_>) -> (Who, Option<Problem>) {
        let mut who = choice.who.clone();
        if who.harness != III || who.model.is_some() {
            return (who, None);
        }
        let none = match self.model_of(&choice.session_id, models).await {
            Ok(Some(default)) => {
                who.model = Some(default.model);
                who.provider = Some(default.provider);
                who.options = who.options.or(default.options);
                None
            }
            Ok(None) => Some(problem(
                "no_model",
                "Choose a model for the Dashboard's chat: this engine has none for new chats.",
                "who",
            )),
            Err(gone) => gone,
        };
        (who, none)
    }

    /// The model of a chat of iii for which the person chose none: the one it
    /// began with, and for one that has not begun the one new chats start with.
    /// Where nobody can say whether it has, no message goes through either.
    ///
    /// While that model is gone, it goes on with today's when that one is there:
    /// the person chose it too, and nothing would go through until another chat.
    async fn model_of(
        &self,
        session_id: &str,
        models: &Models<'_>,
    ) -> Result<Option<DefaultModel>, Option<Problem>> {
        let ask = json!({ "session_id": session_id });
        let (chat, default) =
            tokio::join!(self.ask("session::get", ask, ASK), self.default_model());
        let chat = chat.unwrap_or_default();
        let Some(began) = DefaultModel::began(&chat["meta"]["metadata"]["home"]) else {
            return default;
        };
        let Some(today) = default.ok().flatten().filter(|today| *today != began) else {
            return Ok(Some(began));
        };
        let there = async |one: &DefaultModel| models.has(&one.model, Some(&one.provider)).await;
        let gone = there(&began).await == Some(false) && there(&today).await == Some(true);
        Ok(Some(if gone { today } else { began }))
    }

    /// The model new chats of iii start with. `Err`: the harness does not say,
    /// and why, when it is not there at all.
    async fn default_model(&self) -> Result<Option<DefaultModel>, Option<Problem>> {
        let settings = self
            .ask("harness::chat-settings::get", json!({}), ASK)
            .await;
        let settings = settings.map_err(|error| missing(&error).then(no_harness))?;
        Ok(DefaultModel::of(&settings["default_model"]))
    }

    async fn always(&self, session_id: &str) -> usize {
        let ask = json!({ "session_id": session_id });
        let limits = self.ask("harness::limits::get", ask, ASK).await;
        let limits = limits.unwrap_or_default();
        limits["always"].as_array().map_or(0, Vec::len)
    }

    /// Only iii's own calls pass approval-gate.
    async fn gate(&self, choice: &Choice) -> Option<Gate> {
        let there = async |function_id| {
            let ask = json!({ "function_id": function_id });
            self.ask("engine::functions::info", ask, ASK).await.is_ok()
        };
        let (new, any) = tokio::join!(there(LET_THROUGH_FN), there(GATE_FN));
        if new {
            return Some(Gate::Call {
                function_id: LET_THROUGH_FN.to_string(),
                payload: json!({ "session_id": choice.session_id, "limits": true }),
            });
        }
        any.then_some(Gate::Old { old: true })
    }

    /// What stands in the way of the next message to `who`, whose model may be one
    /// that nobody chose: it fails just the same.
    async fn wrong(
        list: Result<Vec<Harness>, Error>,
        who: &Who,
        unheld: bool,
        models: &Models<'_>,
    ) -> Option<Problem> {
        let all = match list {
            Ok(all) => all,
            Err(error) => return missing(&error).then(no_harness),
        };
        let Some(own) = all.iter().find(|harness| harness.id == who.harness) else {
            let message = format!(
                "{} is not on this engine now. Its worker may be stopped; or choose who runs the Dashboard's chat.",
                harnesses::name_of(&who.harness)
            );
            return Some(problem("harness_gone", message, "who"));
        };
        let named = |what: &str| match &own.detail {
            Some(detail) => format!("{} {what}: {detail}", own.name),
            None => format!("{} {what}.", own.name),
        };
        match own.state.as_str() {
            "ready" => {}
            "sign_in" => return Some(problem("sign_in", named("needs you to sign in"), "sign_in")),
            "install" => return Some(problem("install", named("is not installed"), "install")),
            _ => return Some(problem("harness_gone", named("cannot start yet"), "who")),
        }
        if own.unheld() == Some(true) && !unheld {
            let what = match &own.lifted {
                Some(why) => format!("{why} Change that"),
                None => "Update its worker".to_string(),
            };
            let message = format!(
                "Nothing holds {} to what this chat may do: what has to wait for your yes would not wait. \
                 {what}, or choose it again if that is fine with you.",
                own.name
            );
            return Some(problem("not_held", message, "who"));
        }
        let model = who.model.as_ref()?;
        let has = models.has(model, who.provider.as_deref()).await?;
        (!has).then(|| {
            let message = format!(
                "{} does not have the model {model} now. Choose another.",
                own.name
            );
            problem("model_gone", message, "who")
        })
    }
}

fn refused(code: &'static str, worker: &str, message: String) -> Refusal {
    let mut refusal = Refusal::new(code, message);
    refusal.data = Some(json!({ "worker": worker }));
    refusal
}

fn no_harness() -> Problem {
    problem(
        "harness_gone",
        "The harness worker is not running on this engine, and the Dashboard's chat needs it.",
        "who",
    )
}

fn missing(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}

fn stale(if_rev: Option<u64>, own: &Choice) -> Result<(), Refusal> {
    match if_rev.filter(|rev| *rev != own.rev) {
        None => Ok(()),
        Some(rev) => {
            let message = format!(
                "The Dashboard's chat is at revision {}, not {rev}: somebody changed it. Read it again",
                own.rev
            );
            Err(Refusal::new(STALE, message))
        }
    }
}

/// An id as a message names it. What cannot be one is not kept.
fn id(what: &str, id: &str, most: usize) -> Result<(), Refusal> {
    let fits = !id.is_empty() && id.chars().count() <= most && line(id, most) == *id;
    fits.then_some(())
        .ok_or_else(|| bad_choice(format!("{what} is a text of 1 to {most} characters")))
}

/// `who` as it is kept.
fn checked(mut who: Who) -> Result<Who, Refusal> {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    id("a harness", &who.harness, MAX_ID)?;
    if !who.harness.chars().all(letters) {
        return Err(bad_choice(
            "a harness is an id of cockpit::dashboard::chat::harnesses",
        ));
    }
    if let Some(model) = &who.model {
        id("a model", model, MAX_MODEL)?;
    }
    if let Some(provider) = &who.provider {
        id("a provider", provider, MAX_ID)?;
        if who.model.is_none() {
            return Err(bad_choice("a provider goes with a model"));
        }
    }
    // Empty is left out, so that the same choice is the same record.
    who.options = who.options.filter(|options| !options.is_empty());
    if let Some(options) = &who.options {
        if let Some(other) = options.keys().find(|key| !EFFORT.contains(&key.as_str())) {
            let message = format!(
                "`options` is the effort, {} and nothing else: not {other}",
                crate::dashboard::refusal::joined(EFFORT.map(str::to_string))
            );
            return Err(bad_choice(message));
        }
        if json!(options).to_string().len() > MAX_EFFORT {
            return Err(bad_choice("`options` is longer than any effort is"));
        }
    }
    Ok(who)
}

/// `default_model` of the Chat settings, as a message says it. The first message
/// writes it in its session, under `home`.
#[derive(Debug, PartialEq, Deserialize)]
struct DefaultModel {
    model: String,
    provider: String,
    options: Option<Map<String, Value>>,
}

impl DefaultModel {
    fn began(home: &Value) -> Option<Self> {
        Self::deserialize(&home["began"]).ok()
    }

    /// `{ model: "<provider>::<id>", thinking_level }`.
    fn of(value: &Value) -> Option<Self> {
        let (provider, model) = value["model"].as_str()?.split_once("::")?;
        let effort = value["thinking_level"].as_str();
        Some(Self {
            model: model.to_string(),
            provider: provider.to_string(),
            options: effort.map(|effort| options_of(provider, effort)),
        })
    }
}

/// An effort by its name, as the iii app's composer says it on a message.
fn options_of(provider: &str, effort: &str) -> Map<String, Value> {
    const LEVELS: [&str; 6] = ["off", "minimal", "low", "medium", "high", "xhigh"];
    let mut options = BTreeMap::new();
    if LEVELS.contains(&effort) {
        options.insert("thinking_level", json!(effort));
    }
    match effort {
        "off" => {}
        "lowest" => {
            options.insert("reasoning", json!("lowest"));
        }
        "default" => {
            options.insert("provider_options", json!({}));
        }
        _ => {
            let own = json!({ provider: { "reasoning_effort": effort } });
            options.insert("provider_options", own);
        }
    }
    let options = options.into_iter();
    options
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

/// What goes with every message of the chat, to the model of `who`.
fn send(choice: &Choice, who: &Who) -> Send {
    let mut options = who.options.clone().unwrap_or_default();
    if options.is_empty() {
        // A message that says no effort keeps the one of the message before.
        options.insert("provider_options".into(), json!({}));
    }
    // The effort first: nothing of it takes the place of these two.
    options.insert(
        "system_prompt".into(),
        json!(told::text(&who.harness, &choice.session_id)),
    );
    let mut functions = lines::policy(&choice.may, choice.rev);
    if choice.unheld {
        functions["unheld"] = json!(true);
    }
    options.insert("functions".into(), functions);
    let mut metadata = json!({
        "home": { "v": 1 },
        // It is "Dashboard" whoever runs it: neither the harness nor an agent
        // (Codex by the first message, Claude Code by the task) gives it
        // another name.
        "title_manual": true,
        "surface": "home",
    });
    if let (Some(provider), Some(model)) = (&who.provider, &who.model) {
        // What the composer of Chats opens the conversation with.
        metadata["model"] = json!(format!("{provider}::{model}"));
        metadata["home"]["began"] =
            json!({ "provider": provider, "model": model, "options": who.options });
    }
    if let Some(level) = options.get("thinking_level") {
        metadata["thinking_level"] = level.clone();
    }
    Send {
        session_id: choice.session_id.clone(),
        harness: who.harness.clone(),
        model: who.model.clone(),
        provider: who.provider.clone(),
        session: json!({ "title": "Dashboard", "kind": "user", "metadata": metadata }),
        options: Value::Object(options),
    }
}

/// Registers the chat's functions and its event.
pub fn register(iii: &IIIClient, home: &Arc<Home>) -> Vec<FunctionRef> {
    vec![
        serve(
            iii,
            home,
            GET_FN,
            GET_DESCRIPTION,
            |home, request: GetRequest| async move {
                let device = request.device.clone();
                let chat = home.chats.get(request).await?;
                Ok(home.with_ideas(chat, device.as_deref()).await)
            },
        ),
        serve(
            iii,
            home,
            SET_FN,
            SET_DESCRIPTION,
            |home, request| async move {
                home.person(SET_FN, PERSONS).await?;
                let chat = home.chats.set(request).await?;
                Ok(home.with_ideas(chat, None).await)
            },
        ),
        serve(
            iii,
            home,
            FRESH_FN,
            FRESH_DESCRIPTION,
            |home, request| async move {
                home.person(FRESH_FN, PERSONS).await?;
                let chat = home.chats.fresh(request).await?;
                Ok(home.with_ideas(chat, None).await)
            },
        ),
        serve(
            iii,
            home,
            HARNESSES_FN,
            HARNESSES_DESCRIPTION,
            |home, _request: HarnessesRequest| async move { home.chats.harnesses().await },
        ),
        serve(
            iii,
            home,
            TALK_FN,
            TALK_DESCRIPTION,
            |home, request: TalkRequest| async move {
                home.person(TALK_FN, PERSONS_CALL).await?;
                let brief = home.brief(request.device.as_deref()).await?;
                home.chats.call(brief).await
            },
        ),
        event::<Changed>(iii, ON_CHANGED_FN, ON_CHANGED_DESCRIPTION),
    ]
}
