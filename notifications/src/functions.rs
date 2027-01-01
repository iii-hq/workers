//! `notifications::*`, as they are called.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, mpsc};

use crate::bus::Bus;
use crate::caller::Caller;
use crate::chats::{Chat, Chats};
use crate::console::{Console, Presented};
use crate::decide::{Event, Outcome, Presence, Sending, ToWay};
use crate::desk::{Clock, Desk, now_ms};
use crate::refusal::{PERSON_ONLY, Refusal, bad};
use crate::settings::{Entry, How, Kept, Level, Said, SetBy, check_topic};
use crate::titles;
use crate::ways::Catalogue;
use crate::wire::{Notification, OWN_TOPICS, Shows, Urgency};
use crate::words::{self, MAX_TEXT, MAX_TITLE};

mod ways;

pub use ways::*;

pub const SEND_FN: &str = "notifications::send";
pub const WITHDRAW_FN: &str = "notifications::withdraw";
pub const LIST_FN: &str = "notifications::list";
pub const SETTINGS_GET_FN: &str = "notifications::settings::get";
pub const SETTINGS_SET_FN: &str = "notifications::settings::set";
pub const SETTINGS_QUESTIONS_FN: &str = "notifications::settings::questions";
pub const CHAT_SET_FN: &str = "notifications::chat::set";
pub const PRESENT_FN: &str = "notifications::present";
pub const SHOWN_FN: &str = "notifications::shown";
pub const CLOSE_FN: &str = "notifications::close";
pub const ON_CHANGED_FN: &str = "notifications::on-changed";
pub const ON_SETTINGS_CHANGED_FN: &str = "notifications::on-settings-changed";

const SEND_DESCRIPTION: &str = "Tells the person something, on the device they are at: { title: \"The build failed\", \
     topic: \"build-red\" }. It reaches the person and nobody else; which device rings is not yours to know. Use it when \
     they asked to be told, not for what your answer in the chat says anyway. Give a `topic` whenever the person named \
     what they want to hear of: with notifications off \"unless …\", only that topic gets through; needs-you, failed, limit and done are iii's own. As the target of an \
     observer it tells them each time something happens; put `session_id`, `topic` and the words into its payload, and \
     no `id`. Answers `state`: `off` means that the person switched it off, so leave it at that. Never put a key, a \
     password or a program's output into the words.";
const WITHDRAW_DESCRIPTION: &str = "Takes a notification off every device because what it was about is over: { id }, \
     the one you sent it with or the one notifications::list gives. Only your own. Sent again later, it rings again.";
const LIST_DESCRIPTION: &str = "The notifications that are open, the last changed one last: an agent sees those of its \
     own chat, and any other caller sees them without their words.";
const SETTINGS_GET_DESCRIPTION: &str = "Whether the person is told of things, for a chat (`session_id`), a project \
     (`project_id`) or, with neither, everything: the entry of each level, and in `holds` what comes of them for \
     `topic`. The chat decides before its project, and the project before everything.";
const CHAT_SET_DESCRIPTION: &str = "Switches notifications of your own chat, when the person says so. \"No notifications \
     here\": { mode: \"off\" }. \"Not here, unless the build fails\": { mode: \"off\", except: [{ topic: \"build-red\", \
     says: \"unless the build fails\" }] }, and then harness::observe what they named, with notifications::send and that \
     topic as its target. If nothing you may call can watch it, set no exception for it and say that nothing would tell \
     them of it. \"Everything but finished turns\": { mode: \"on\", except: [{ topic: \"done\" }] }. iii's own \
     topics are needs-you, failed, limit and done. `inherit` goes back to what holds for the project. It replaces the \
     whole entry: read it with notifications::settings::get first. `mode` is \
     always given. With `off`, finished turns are silent. Questions, approvals and failures are \
     not: the console asks the person itself whether those are meant too, also when they say so in the chat. Tell them \
     that in one sentence. What the person set or took back themselves only they \
     change. A sub-agent switches nothing.";
const SETTINGS_SET_DESCRIPTION: &str = "For the person's own screens: switches notifications for any chat \
     (`session_id`), a project (`project_id`) or everything (`all: true`): one of the three. An agent has notifications::chat::set for its own \
     chat; for the rest, ask the person to do it in the settings.";
const SETTINGS_QUESTIONS_DESCRIPTION: &str = "Internal: the console says that what was switched for the chat { session_id } at \
     { at_ms } means its questions and approvals too. Answers its settings; when something else was \
     switched since, nothing changes.";
const PRESENT_DESCRIPTION: &str = "Internal: a console says that it is there, when it starts, when it begins or stops \
     being in use, when the chats on screen change, every 30 seconds while in use, and with gone: true when it closes. \
     device_id is one per browser. used_at_ms_ago is how long ago it was used, never a time of day. Answers the ones \
     that are open there: whatever a console still shows besides them has to go.";
const SHOWN_DESCRIPTION: &str = "Internal: a console showed { id, revision } on { device_id }. Without this within 10 \
     seconds of notifications::on-changed with the device in `ring`, the next device is asked.";
const CLOSE_DESCRIPTION: &str =
    "Internal: the person closed { id } on a console, so it goes from all of them.";
const ON_SETTINGS_CHANGED_DESCRIPTION: &str = "What the person is told of was switched, for a chat, a project or \
     everything: what stood there before, what does now, and who did it. For consoles: agents cannot observe it.";
const ON_CHANGED_DESCRIPTION: &str = "One has to be shown (op show) or to go (op take-back). `ring` is the one device \
     that shows it and makes the sound; with all: true every open console shows it. For consoles: agents cannot observe \
     it.";

// ---- what they take and answer ----------------------------------------------

// None of these refuses a field it does not know: the engine adds
// `_caller_worker_id`, and an observer the event it was called for.

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SendRequest {
    /// What happened, in a few words; up to 80 characters are shown.
    pub title: String,
    /// A sentence more; up to 240 characters are shown.
    #[serde(default)]
    pub text: Option<String>,
    /// Your name for this notification. Sent again with the same words it does
    /// not ring twice; with other words it replaces them silently. Left out:
    /// each call is a new one.
    #[serde(default)]
    pub id: Option<String>,
    /// What it is about, like `build-red`: the settings switch by it.
    #[serde(default)]
    pub topic: Option<String>,
    /// The chat it is about, which a click opens. An agent's own is known.
    #[serde(default)]
    pub session_id: Option<String>,
    /// `low`: without a sound. `urgent`: it stays until it is closed or
    /// withdrawn.
    #[serde(default)]
    pub urgency: Urgency,
    /// An https address, shown beside it in a console.
    #[serde(default)]
    pub link: Option<String>,
    /// Ring once more for the same `id`.
    #[serde(default)]
    pub again: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Told {
    /// A device was asked to show it.
    Told,
    /// Nobody is there now: it rings on the first device that is.
    Waiting,
    /// It stands in the chat, which the person has before them.
    Seen,
    /// The person closed or saw the same one already, today.
    Over,
    /// The person switched it off.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SendAnswer {
    /// For notifications::withdraw.
    pub id: String,
    pub state: Told,
    /// With `off`: the level that says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Said>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct IdRequest {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct WithdrawAnswer {
    /// False when it was not there any more. That is no error.
    pub withdrawn: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListRequest {}

/// One that is open; without its words for whoever isn't known.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Listed {
    pub id: String,
    pub urgency: Urgency,
    pub at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListAnswer {
    pub notifications: Vec<Listed>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PresentAnswer {
    pub notifications: Vec<Notification>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SettingsGetRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    /// For `holds`: whether this one is told.
    #[serde(default)]
    pub topic: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Holds {
    pub on: bool,
    pub by: Said,
    /// How `topic` is told. A question is only silent where that came through the
    /// console.
    pub how: How,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SettingsAnswer {
    /// The chat whose entry it is: of a side chat or a sub-agent, its main chat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<Kept>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Kept>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub all: Option<Kept>,
    pub holds: Holds,
    /// How its questions, approvals and failures are told.
    pub questions: How,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SettingsSetRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    /// For everything: neither a chat nor a project is named.
    #[serde(default)]
    pub all: bool,
    /// With `inherit` alone: an agent may decide here again.
    #[serde(default)]
    pub agent_may: bool,
    /// Questions and approvals are meant too. Counts only from the console.
    #[serde(default)]
    pub questions: bool,
    /// The console's server adds it.
    #[serde(default)]
    pub console_token: Presented,
    #[serde(flatten)]
    pub entry: Entry,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SettingsQuestionsRequest {
    pub session_id: String,
    /// `set_by.at_ms` of the switch the person was asked about.
    pub at_ms: i64,
    /// The console's server adds it.
    #[serde(default)]
    pub console_token: Presented,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PresentRequest {
    /// One per browser, not per tab.
    pub device_id: String,
    /// How long ago a key, a click or a touch came last, in milliseconds.
    /// Absent: not since it was opened.
    #[serde(default)]
    pub used_at_ms_ago: Option<u32>,
    /// The chats on screen in a window that is in front.
    #[serde(default)]
    pub chats: Vec<String>,
    #[serde(default)]
    pub shows: Shows,
    /// The console is closing.
    #[serde(default)]
    pub gone: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ShownRequest {
    pub device_id: String,
    pub id: String,
    pub revision: u64,
}

/// `notifications::on-changed`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Changed {
    Show {
        notification: Notification,
        /// The one device that shows it and makes the sound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ring: Option<String>,
        /// Every open console shows it.
        #[serde(default)]
        all: bool,
    },
    TakeBack {
        id: String,
        revision: u64,
    },
}

/// `notifications::on-settings-changed`: an entry was changed. Consoles say so
/// when something above a single chat goes off, with who did it and a way back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsChanged {
    /// With neither this nor `project_id`: the entry for everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// What stood there, to set it again. Absent: nothing did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Kept>,
    pub now: Entry,
    /// Its questions and approvals are silent too.
    pub questions: bool,
    pub set_by: SetBy,
}

// ---- what they do -----------------------------------------------------------

/// Characters in an id, of a chat, a project, a device or a caller's own.
const MAX_ID: usize = 200;

/// What goes with a switch besides the entry.
#[derive(Debug, Clone, Copy, Default)]
struct Switching {
    agent_may: bool,
    /// It came through the console.
    console: bool,
    questions: bool,
}

pub struct Notifications {
    bus: Arc<dyn Bus>,
    console: Console,
    /// Questions keep their sound until the console says that they are meant.
    stay_loud: bool,
    pub desk: Desk,
    chats: Chats,
    catalogue: Catalogue,
    /// Held while a way says that it is on.
    hello: Mutex<()>,
    /// Taken by [`Self::tell_ways`].
    to_way: Mutex<Option<mpsc::UnboundedReceiver<ToWay>>>,
}

fn checked_id(name: &str, id: &str) -> Result<String, Refusal> {
    let id = id.trim();
    if id.is_empty() || id.chars().count() > MAX_ID || id.chars().any(char::is_control) {
        return Err(bad(format!("{name} has 1 to {MAX_ID} characters")));
    }
    Ok(id.to_string())
}

fn checked_link(link: &str) -> Result<String, Refusal> {
    let refused = || bad("link is an https address without a name or password in it");
    let url = url::Url::parse(link.trim()).map_err(|_| refused())?;
    let plain = url.username().is_empty() && url.password().is_none();
    if url.scheme() != "https" || !plain || url.host_str().is_none() {
        return Err(refused());
    }
    // As it was read, so that what is shown is where it goes: a host in letters
    // that look like others is in ASCII there.
    let link = url.to_string();
    if link.len() > 2_000 {
        return Err(refused());
    }
    if words::holds_a_key(&link) {
        return Err(bad("there is a key in that link; leave it out"));
    }
    Ok(link)
}

/// Senders and their names for things are kept as prints: they may be anything.
fn print(of: &[&str]) -> String {
    let name = serde_json::json!(of).to_string();
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, name.as_bytes())
        .simple()
        .to_string()
}

impl Notifications {
    /// `namespace` is this worker's.
    pub fn new(
        bus: Arc<dyn Bus>,
        namespace: String,
        console: Console,
        stay_loud: bool,
    ) -> Arc<Self> {
        Self::with_clock(bus, namespace, console, stay_loud, Arc::new(now_ms))
    }

    pub fn with_clock(
        bus: Arc<dyn Bus>,
        namespace: String,
        console: Console,
        stay_loud: bool,
        clock: Clock,
    ) -> Arc<Self> {
        let (to_way, calls) = mpsc::unbounded_channel();
        Arc::new(Self {
            stay_loud,
            console,
            desk: Desk::new(bus.clone(), to_way, clock),
            chats: Chats::new(bus.clone()),
            catalogue: Catalogue::new(bus.clone(), namespace),
            hello: Mutex::default(),
            to_way: Mutex::new(Some(calls)),
            bus,
        })
    }

    /// The only things told quietly are those an agent took the sound from.
    fn told_as(&self, how: How) -> How {
        match how {
            How::Quiet if self.stay_loud => How::Loud,
            how => how,
        }
    }

    /// The chat a call is about: an agent's own, else the one it names.
    async fn chat(&self, caller: &Caller, said: Option<&str>) -> Result<Option<Chat>, Refusal> {
        let said = said.map(|id| checked_id("session_id", id)).transpose()?;
        let id = match caller {
            Caller::Agent(Some(own)) => Some(own.clone()),
            _ => said,
        };
        Ok(match id {
            Some(id) => Some(self.chats.look_up(&id).await),
            None => None,
        })
    }

    pub async fn send(&self, caller: Caller, request: SendRequest) -> Result<SendAnswer, Refusal> {
        let title = words::told(&request.title, MAX_TITLE);
        if title.is_empty() {
            return Err(bad("title says what happened, in a few words"));
        }
        let text = request.text.as_deref();
        let text = text.map(|text| words::told(text, MAX_TEXT));
        let link = request.link.as_deref().map(checked_link).transpose()?;
        if let Some(topic) = &request.topic {
            check_topic(topic).map_err(bad)?;
            if caller.is_agent() && OWN_TOPICS.contains(&topic.as_str()) {
                return Err(bad(format!(
                    "{topic} is what iii itself tells of; name your own topic, like build-red"
                )));
            }
        }
        let own_id = match &request.id {
            Some(id) => checked_id("id", id)?,
            None => uuid::Uuid::new_v4().simple().to_string(),
        };
        let chat = self.chat(&caller, request.session_id.as_deref()).await?;
        let main = chat.as_ref().map(|chat| chat.main.clone());
        let project = chat.and_then(|chat| chat.project);
        let topic = request.topic;
        let settings = self.desk.settings().await?;
        let verdict = settings.verdict(main.as_deref(), project.as_deref(), topic.as_deref());
        if !verdict.on {
            return Ok(SendAnswer {
                id: own_id,
                state: Told::Off,
                by: Some(verdict.by),
            });
        }
        let sender = caller.sender();
        let send = Sending {
            key: print(&[&sender, &own_id]),
            sender: print(&[&sender]),
            named: request.id.is_some(),
            // Nobody can guess it: whoever knows it can take it off a device.
            id: uuid::Uuid::new_v4().simple().to_string(),
            by_agent: caller.is_agent() && main.is_some(),
            title,
            text: text.filter(|text| !text.is_empty()),
            session_id: main,
            topic,
            urgency: request.urgency,
            link,
            again: request.again,
        };
        let state = match self.desk.step(Event::Send(send)).await? {
            Some(Outcome::Told) => Told::Told,
            Some(Outcome::Seen) => Told::Seen,
            Some(Outcome::Over) => Told::Over,
            _ => Told::Waiting,
        };
        Ok(SendAnswer {
            id: own_id,
            state,
            by: None,
        })
    }

    pub async fn withdraw(
        &self,
        caller: Caller,
        request: IdRequest,
    ) -> Result<WithdrawAnswer, Refusal> {
        let id = checked_id("id", &request.id)?;
        let sender = caller.sender();
        let withdraw = Event::Withdraw {
            key: print(&[&sender, &id]),
            sender: print(&[&sender]),
            id,
        };
        let outcome = self.desk.step(withdraw).await?;
        Ok(WithdrawAnswer {
            withdrawn: outcome == Some(Outcome::Withdrawn),
        })
    }

    pub async fn list(&self, caller: Caller, _: ListRequest) -> Result<ListAnswer, Refusal> {
        let mut open = self.desk.open().await?;
        let knows = caller.is_agent();
        if knows {
            let own = self.chat(&caller, None).await?.map(|chat| chat.main);
            open.retain(|it| own.is_some() && it.session_id == own);
        }
        let listed = open.into_iter().map(|it| Listed {
            id: it.id,
            urgency: it.urgency,
            at_ms: it.at_ms,
            title: knows.then_some(it.title),
            text: it.text.filter(|_| knows),
            topic: it.topic.filter(|_| knows),
        });
        Ok(ListAnswer {
            notifications: listed.collect(),
        })
    }

    pub async fn settings_get(
        &self,
        caller: Caller,
        request: SettingsGetRequest,
    ) -> Result<SettingsAnswer, Refusal> {
        let named = request.session_id.is_some() || request.project_id.is_some();
        let chat = match request.session_id.as_deref() {
            Some(id) => Some(self.chats.look_up(&checked_id("session_id", id)?).await),
            // An agent that names nothing means its own chat.
            None if !named => self.chat(&caller, None).await?,
            None => None,
        };
        let main = chat.as_ref().map(|chat| chat.main.as_str());
        let of_chat = chat.as_ref().and_then(|chat| chat.project.as_deref());
        let project = request.project_id.as_deref().or(of_chat);
        let settings = self.desk.settings().await?;
        let verdict = settings.verdict(main, project, request.topic.as_deref());
        let questions = settings.verdict(main, project, Some(OWN_TOPICS[0]));
        // An agent reads the sentences of its own chat and no other's.
        let own = match caller.is_agent() {
            true => self.chat(&caller, None).await?.map(|own| own.main),
            false => None,
        };
        let shown = |mut kept: Kept, its_own: bool| {
            if caller.is_agent() && !its_own {
                kept.entry
                    .except
                    .iter_mut()
                    .for_each(|except| except.says = None);
                kept.before = None;
            }
            kept
        };
        let of_chat = main.and_then(|id| settings.chats.get(id).cloned());
        let of_project = project.and_then(|id| settings.projects.get(id).cloned());
        Ok(SettingsAnswer {
            session_id: main.map(str::to_string),
            chat: of_chat.map(|kept| shown(kept, own.as_deref() == main)),
            project: of_project.map(|kept| shown(kept, false)),
            all: settings.all.map(|kept| shown(kept, false)),
            holds: Holds {
                on: verdict.on,
                by: verdict.by,
                how: self.told_as(verdict.how),
            },
            questions: self.told_as(questions.how),
        })
    }

    pub async fn chat_set(&self, caller: Caller, entry: Entry) -> Result<SettingsAnswer, Refusal> {
        let ask = "ask the person to switch it in the chat's menu";
        let Caller::Agent(Some(own)) = &caller else {
            return Err(Refusal::new(
                PERSON_ONLY,
                format!("this is for an agent in its own chat; {ask}"),
            ));
        };
        let chat = self.chats.look_up(own).await;
        if !chat.is_iii {
            return Err(Refusal::new(
                PERSON_ONLY,
                format!("an agent of this harness cannot switch notifications; {ask}"),
            ));
        }
        if chat.is_sub_agent {
            return Err(Refusal::new(
                PERSON_ONLY,
                "a sub-agent switches nothing: the agent does that in the chat the person speaks \
                 in",
            ));
        }
        let level = Level::Chat(chat.main.clone());
        self.set(
            &caller,
            level,
            chat.project.as_deref(),
            entry,
            Switching::default(),
        )
        .await?;
        let of = SettingsGetRequest {
            session_id: Some(chat.main),
            ..SettingsGetRequest::default()
        };
        self.settings_get(caller, of).await
    }

    pub async fn settings_set(
        &self,
        caller: Caller,
        request: SettingsSetRequest,
    ) -> Result<SettingsAnswer, Refusal> {
        if caller.is_agent() {
            return Err(Refusal::new(
                PERSON_ONLY,
                "the person does that in the settings; for your own chat there is \
                 notifications::chat::set",
            ));
        }
        let SettingsSetRequest {
            session_id,
            project_id,
            all,
            agent_may,
            questions,
            console_token,
            entry,
        } = request;
        let console = self.console.sent(console_token);
        if agent_may && !entry.says_nothing() {
            return Err(bad("agent_may goes with mode inherit and no exceptions"));
        }
        let level = match (&session_id, &project_id) {
            _ if u8::from(session_id.is_some())
                + u8::from(project_id.is_some())
                + u8::from(all)
                != 1 =>
            {
                return Err(bad("name one of session_id, project_id and all: true"));
            }
            (Some(id), _) => {
                let id = checked_id("session_id", id)?;
                Level::Chat(self.chats.look_up(&id).await.main)
            }
            (None, Some(id)) => Level::Project(checked_id("project_id", id)?),
            (None, None) => Level::All,
        };
        let how = Switching {
            agent_may,
            console,
            questions: questions && console,
        };
        self.set(&caller, level, None, entry, how).await?;
        let of = SettingsGetRequest {
            session_id,
            project_id,
            topic: None,
        };
        self.settings_get(caller, of).await
    }

    async fn set(
        &self,
        caller: &Caller,
        level: Level,
        project: Option<&str>,
        entry: Entry,
        how: Switching,
    ) -> Result<(), Refusal> {
        let Switching {
            agent_may,
            console,
            questions,
        } = how;
        let entry = entry.checked().map_err(bad)?;
        let set_by = SetBy {
            agent: caller.is_agent(),
            console,
            at_ms: now_ms(),
        };
        let ((before, now), doubt) = self
            .desk
            .change_settings(|settings| {
                if caller.is_agent() && !settings.agent_may(&level, project, &entry) {
                    return Err(Refusal::new(
                        PERSON_ONLY,
                        "the person set this or took it back themselves; tell them that they can \
                         switch it in the chat's menu under Notifications, or choose there to let \
                         the agent decide again",
                    ));
                }
                let before = settings.at(&level).cloned();
                match agent_may {
                    true => settings.forget(&level),
                    false => settings.set(level.clone(), entry.clone(), set_by.clone()),
                }
                if questions {
                    settings.mean_questions(&level, set_by.at_ms);
                }
                Ok((before, settings.at(&level).cloned()))
            })
            .await?;
        // Who switched it counts too: how loud a question is depends on that.
        let said = |kept: &Option<Kept>| {
            let kept = kept.as_ref()?;
            let by = (kept.set_by.agent, kept.set_by.console);
            Some((kept.entry.clone(), kept.questions, by))
        };
        // A yes is for one switch of an agent, so consoles hear of each.
        if agent_may || caller.is_agent() || said(&before) != said(&now) {
            self.tell_switched(level, before, now, set_by);
        }
        doubt.map_or(Ok(()), Err)
    }

    fn tell_switched(&self, level: Level, before: Option<Kept>, now: Option<Kept>, set_by: SetBy) {
        let (session_id, project_id) = match level {
            Level::All => (None, None),
            Level::Project(id) => (None, Some(id)),
            Level::Chat(id) => (Some(id), None),
        };
        let changed = SettingsChanged {
            session_id,
            project_id,
            before,
            questions: now.as_ref().is_some_and(|kept| kept.questions),
            now: now.map(|kept| kept.entry).unwrap_or_default(),
            set_by,
        };
        self.bus.emit(crate::bus::Event {
            function_id: ON_SETTINGS_CHANGED_FN,
            event: serde_json::json!(changed),
            waits: true,
        });
    }

    /// A yes in the console, on the line that says what an agent switched.
    pub async fn settings_questions(
        &self,
        caller: Caller,
        request: SettingsQuestionsRequest,
    ) -> Result<SettingsAnswer, Refusal> {
        let SettingsQuestionsRequest {
            session_id,
            at_ms,
            console_token,
        } = request;
        if caller.is_agent() || !self.console.sent(console_token) {
            return Err(Refusal::new(
                PERSON_ONLY,
                "the person says that in the console, on the line over the message box",
            ));
        }
        let id = checked_id("session_id", &session_id)?;
        let level = Level::Chat(self.chats.look_up(&id).await.main);
        let ((before, now), doubt) = self
            .desk
            .change_settings(|settings| {
                let before = settings.at(&level).cloned();
                settings.mean_questions(&level, at_ms);
                Ok((before, settings.at(&level).cloned()))
            })
            .await?;
        if before != now
            && let Some(set_by) = now.as_ref().map(|kept| kept.set_by.clone())
        {
            self.tell_switched(level, before, now, set_by);
        }
        if let Some(doubt) = doubt {
            return Err(doubt);
        }
        let of = SettingsGetRequest {
            session_id: Some(id),
            ..SettingsGetRequest::default()
        };
        self.settings_get(caller, of).await
    }

    /// The settings of a chat go with it, and what is open about it.
    pub async fn chat_is_gone(&self, id: &str) -> Result<(), Refusal> {
        // Of one that is gone, its project is known from before.
        let chat = self.chats.look_up(id).await;
        let settings = self.desk.settings().await?;
        let off = !settings.verdict(Some(id), chat.project.as_deref(), None).on;
        self.chats.forget(id);
        let gone = Level::Chat(id.to_string());
        self.desk
            .change_settings(|settings| {
                settings.forget(&gone);
                Ok(())
            })
            .await?;
        let gone = Event::ChatGone {
            session_id: id.to_string(),
            off,
        };
        self.desk.step(gone).await.map(|_| ())
    }

    pub async fn present(
        &self,
        caller: Caller,
        said: PresentRequest,
    ) -> Result<PresentAnswer, Refusal> {
        devices_only(&caller)?;
        let presence = Presence {
            device: checked_id("device_id", &said.device_id)?,
            used_ago: said.used_at_ms_ago.map(i64::from),
            chats: said.chats,
            shows: said.shows,
            gone: said.gone,
        };
        let device = presence.device.clone();
        self.desk.step(Event::Present(presence)).await?;
        let notifications = self.desk.open_on(&device).await?;
        Ok(PresentAnswer { notifications })
    }

    pub async fn shown(&self, caller: Caller, said: ShownRequest) -> Result<Done, Refusal> {
        devices_only(&caller)?;
        let shown = Event::Shown {
            device: checked_id("device_id", &said.device_id)?,
            id: said.id,
            revision: said.revision,
        };
        self.desk.step(shown).await?;
        Ok(Done { ok: true })
    }

    pub async fn close(&self, caller: Caller, request: IdRequest) -> Result<Done, Refusal> {
        devices_only(&caller)?;
        self.desk.step(Event::Close { id: request.id }).await?;
        Ok(Done { ok: true })
    }
}

fn devices_only(caller: &Caller) -> Result<(), Refusal> {
    match caller {
        Caller::Agent(_) => Err(Refusal::new(
            PERSON_ONLY,
            "only the person's devices say that",
        )),
        Caller::Program(_) => Ok(()),
    }
}

// ---- registering ------------------------------------------------------------

fn serve<Request, Reply, Work>(
    iii: &IIIClient,
    all: &Arc<Notifications>,
    function_id: &'static str,
    description: &'static str,
    work: impl Fn(Arc<Notifications>, Caller, Request) -> Work + Send + Sync + Clone + 'static,
) -> FunctionRef
where
    Request: DeserializeOwned + JsonSchema + Send + 'static,
    Reply: Serialize + JsonSchema + Send + 'static,
    Work: Future<Output = Result<Reply, Refusal>> + Send + 'static,
{
    let all = all.clone();
    iii.register_function(
        function_id,
        RegisterFunction::new_async(move |request: Request| {
            let (all, work) = (all.clone(), work.clone());
            async move { Ok::<_, Error>(work(all, Caller::now(), request).await?) }
        })
        .description(description)
        .metadata(titles::metadata(function_id))
        // Their answers and what they are called with hold the words of a chat.
        .observable(false),
    )
}

pub fn register(iii: &IIIClient, all: &Arc<Notifications>) -> Vec<FunctionRef> {
    macro_rules! serve {
        ($id:expr, $description:expr, $kind:ty, $work:ident) => {
            serve(
                iii,
                all,
                $id,
                $description,
                |all, caller, request: $kind| async move { all.$work(caller, request).await },
            )
        };
    }
    vec![
        serve!(SEND_FN, SEND_DESCRIPTION, SendRequest, send),
        serve!(WITHDRAW_FN, WITHDRAW_DESCRIPTION, IdRequest, withdraw),
        serve!(LIST_FN, LIST_DESCRIPTION, ListRequest, list),
        serve!(
            SETTINGS_GET_FN,
            SETTINGS_GET_DESCRIPTION,
            SettingsGetRequest,
            settings_get
        ),
        serve!(
            SETTINGS_SET_FN,
            SETTINGS_SET_DESCRIPTION,
            SettingsSetRequest,
            settings_set
        ),
        serve!(
            SETTINGS_QUESTIONS_FN,
            SETTINGS_QUESTIONS_DESCRIPTION,
            SettingsQuestionsRequest,
            settings_questions
        ),
        serve!(CHAT_SET_FN, CHAT_SET_DESCRIPTION, Entry, chat_set),
        serve!(PRESENT_FN, PRESENT_DESCRIPTION, PresentRequest, present),
        serve!(SHOWN_FN, SHOWN_DESCRIPTION, ShownRequest, shown),
        serve!(CLOSE_FN, CLOSE_DESCRIPTION, IdRequest, close),
        serve!(
            WAYS_LIST_FN,
            ways::WAYS_LIST_DESCRIPTION,
            WaysListRequest,
            ways_list
        ),
        serve!(
            WAYS_SET_FN,
            ways::WAYS_SET_DESCRIPTION,
            WaysSetRequest,
            ways_set
        ),
        serve!(
            WAYS_QUIET_FN,
            ways::WAYS_QUIET_DESCRIPTION,
            WaysQuietRequest,
            ways_quiet
        ),
        serve!(
            WAYS_TEST_FN,
            ways::WAYS_TEST_DESCRIPTION,
            WaysListRequest,
            ways_test
        ),
        event::<WaysChanged>(iii, ON_WAYS_CHANGED_FN, ways::ON_WAYS_CHANGED_DESCRIPTION),
        event::<Changed>(iii, ON_CHANGED_FN, ON_CHANGED_DESCRIPTION),
        event::<SettingsChanged>(iii, ON_SETTINGS_CHANGED_FN, ON_SETTINGS_CHANGED_DESCRIPTION),
    ]
}

/// One of this worker's events: a private function whose handler returns what
/// it is called with, which is what its observers observe.
fn event<Told>(iii: &IIIClient, id: &'static str, description: &'static str) -> FunctionRef
where
    Told: DeserializeOwned + Serialize + JsonSchema + Send + 'static,
{
    iii.register_function(
        id,
        RegisterFunction::new(|event: Told| Ok::<_, Error>(event))
            .description(description)
            .metadata(titles::metadata(id))
            .private(),
    )
}
