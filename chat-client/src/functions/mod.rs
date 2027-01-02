//! The functions of `chat-client`: what the pages, the app and agents call.
//!
//! Everything about keys and machines is a person's decision, so an agent's call
//! is refused here, whatever its session may do ([`persons_own`]); reading and
//! writing messages asks the person first.
//!
//! One file per group, each with its `register`. Here is what they share.

mod agent;
mod command;
mod conversation;
mod draft;
mod emoji;
mod file;
mod machine;
mod message;
mod own;
mod person;
mod prefs;
mod preview;
mod schedule;
mod search;
mod section;
mod share;
mod team;
mod thing;
mod voice;
mod when;

use std::future::Future;
use std::sync::Arc;

use iii_chat_protocol::api::Member;
use iii_chat_protocol::conversation::Kind;
use iii_chat_protocol::{ChatError, Res};
use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::chat::Chat;
use crate::query::bare;
use crate::session::Session;
use crate::view::{self, ConversationView};
use crate::when::Clock;

fn coded(error: ChatError) -> Error {
    Error::Remote {
        code: error.code,
        message: error.message,
        stacktrace: None,
    }
}

/// Registers one function. `title` is what a person calls it; none makes it internal.
fn add<I, O, Fut>(
    chat: &Arc<Chat>,
    id: &str,
    title: Option<&str>,
    description: &str,
    run: impl Fn(Arc<Chat>, I) -> Fut + Clone + Send + Sync + 'static,
) where
    I: DeserializeOwned + JsonSchema + Send + 'static,
    O: Serialize + JsonSchema + Send + 'static,
    Fut: Future<Output = Res<O>> + Send + 'static,
{
    let state = chat.clone();
    let own = persons_own(id);
    let metadata = match title {
        Some(title) => json!({ "title": title }),
        None => json!({ "internal": true }),
    };
    chat.iii.register_function(
        id,
        RegisterFunction::new_async(move |input: I| {
            let (run, state) = (run.clone(), state.clone());
            async move {
                if own && by_agent() {
                    return Err(coded(person_only()));
                }
                run(state, input).await.map_err(coded)
            }
        })
        .description(description)
        .metadata(metadata)
        // What it answers was decrypted on this machine.
        .observable(false),
    );
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Empty {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

const DONE: Done = Done { ok: true };

#[derive(Debug, Deserialize, JsonSchema)]
struct IdInput {
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MessageInput {
    /// A message, by its id.
    message: String,
}

fn yes() -> bool {
    true
}

fn person_only() -> ChatError {
    ChatError::new(
        "PERSON_ONLY",
        "Only the person can do this, on their own screen. Ask them to open Team chat.",
    )
}

/// Who may read this person's private messages, and which team this is: never an agent's to decide. A line with a
/// command is what the person typed; an agent has a function for each of them. Nor may one listen to the person, or say
/// who may.
fn persons_own(id: &str) -> bool {
    let name = id.strip_prefix("chat-client::").unwrap_or(id);
    let groups = [
        "setup::",
        "machine::",
        "recovery::",
        "team::",
        "command::",
        "voice::",
    ];
    groups.iter().any(|group| name.starts_with(group))
        || matches!(
            name,
            // Nor whether the person is at their machine.
            "person::verify" | "person::trust" | "presence::set"
                // What an agent wrote waits for the person, and which words an agent gets is theirs to say.
                | "held::send" | "held::drop" | "agent::give"
        )
}

/// Whether an agent's turn is behind this call: the harness says so in the call's baggage, which goes along through
/// other workers, and in the metadata of the calls it makes itself.
fn by_agent() -> bool {
    iii_sdk::current_invocation().is_some_and(|call| {
        call.baggage.is_some_and(|baggage| from_a_session(&baggage))
            || call.metadata.is_some_and(|m| from_the_harness(&m))
    })
}

fn from_the_harness(metadata: &Value) -> bool {
    !metadata["__harness_session"].is_null()
}

fn from_a_session(baggage: &str) -> bool {
    session_in(baggage).is_some()
}

/// The chat of the harness that the baggage of a call names.
fn session_in(baggage: &str) -> Option<String> {
    baggage.split(',').find_map(|member| {
        let entry = member.split(';').next().unwrap_or_default();
        let (key, value) = entry.split_once('=')?;
        let value = percent_encoding::percent_decode_str(value.trim()).decode_utf8_lossy();
        (key.trim() == "iii.session.id" && !value.is_empty()).then(|| value.into_owned())
    })
}

/// The chat of the harness that this call comes from. What the harness says itself counts first.
fn session_of_call() -> Option<String> {
    let call = iii_sdk::current_invocation()?;
    let stamp = call.metadata.as_ref();
    let stamp = stamp.and_then(|m| m["__harness_session"].as_str().map(str::to_owned));
    stamp.or_else(|| call.baggage.as_deref().and_then(session_in))
}

/// Where the person who asks is, so that a day begins when theirs does.
#[derive(Debug, Default, Deserialize, JsonSchema)]
struct Whereabouts {
    /// Such as `America/Sao_Paulo`. Left out: where this machine is.
    #[serde(default)]
    zone: Option<String>,
    /// Times are written as 9:00 AM.
    #[serde(default)]
    hour12: bool,
}

impl Whereabouts {
    fn clock(&self) -> Res<Clock> {
        let here = || iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
        let zone = self.zone.clone().unwrap_or_else(here);
        Clock::new(crate::now_ms(), &zone, self.hour12)
    }
}

fn missing(what: &str) -> ChatError {
    ChatError::new("NOT_FOUND", format!("There is no {what} here."))
}

/// A person by their name, however it is written.
pub(crate) fn person(session: &Session, name: &str) -> Res<String> {
    let typed = name.trim().trim_start_matches('@');
    let (exact, wanted) = (typed.to_lowercase(), bare(typed));
    let core = session.core();
    // Two people of one name can not be told apart by it.
    let only = |is: &dyn Fn(&Member) -> bool| {
        let mut named = core.team.iter().filter(|m| is(m));
        named.next().filter(|_| named.next().is_none())
    };
    only(&|m| m.name.to_lowercase() == exact)
        .or_else(|| only(&|m| m.display_name.to_lowercase() == exact))
        // Without its accents, as one types in a hurry.
        .or_else(|| only(&|m| bare(&m.display_name) == wanted))
        .map(|m| m.name.clone())
        .ok_or_else(|| missing(&format!("{name} on the team")))
}

fn persons(session: &Session, names: &[String]) -> Res<Vec<String>> {
    names.iter().map(|name| person(session, name)).collect()
}

/// A conversation by its id, `#channel` or `@person`. `open`: the direct message is made when there is none.
pub(crate) async fn conversation(session: &Session, reference: &str, open: bool) -> Res<String> {
    let reference = reference.trim();
    if session.conversation(reference).is_ok() {
        return Ok(reference.to_owned());
    }
    if let Some(name) = reference.strip_prefix('@') {
        let name = person(session, name)?;
        let mut both = vec![session.core().me.clone(), name.clone()];
        both.dedup();
        let id = iii_chat_protocol::conversation::direct_id(both.iter().map(String::as_str));
        if session.conversation(&id).is_ok() {
            return Ok(id);
        }
        return if open {
            session.open_direct(&[name]).await
        } else {
            Err(missing("direct message with them"))
        };
    }
    let name = reference.trim_start_matches('#').to_lowercase();
    let talks = session.core().store.talks()?;
    let known = talks
        .into_iter()
        .filter(|t| !t.gone)
        .filter_map(|t| t.conversation);
    let mut named = known.filter(|c| c.kind != Kind::Direct && c.name == name);
    match (named.next(), named.next()) {
        (Some(one), None) => Ok(one.id),
        // What is meant for a private channel must not go to an open one that somebody called the same.
        (Some(_), Some(_)) => Err(ChatError::new(
            "WHICH_CHANNEL",
            format!("There is more than one channel named {name}. Name it by its id."),
        )),
        (None, _) => Err(missing(&format!("conversation named {reference}"))),
    }
}

fn shown(session: &Session, id: &str) -> Res<ConversationView> {
    let core = session.core();
    let talk = core.store.talk(id)?.unwrap_or_default();
    view::conversation(&core, &talk)?.ok_or_else(|| missing("such conversation"))
}

fn the_message(session: &Session, id: &str) -> Res<crate::store::Message> {
    let found = session.core().store.message(id)?;
    found
        .filter(|m| !m.deleted && m.change.is_none())
        .ok_or_else(|| missing("such message"))
}

/// The words of a private conversation go to another worker only when the person knows it. `what` says to them where
/// they go. An agent can not say it for them.
fn leaves(session: &Session, message: &crate::store::Message, sure: bool, what: &str) -> Res<()> {
    if session.conversation(&message.conversation)?.kind == Kind::Open {
        return Ok(());
    }
    if by_agent() {
        return Err(person_only());
    }
    if sure {
        return Ok(());
    }
    Err(ChatError::new("LEAVES_PRIVATE", what))
}

/// The thread something is written in, by any message of it: an answer to a reply goes to the same thread.
fn thread(session: &Session, message: Option<&String>) -> Res<Option<String>> {
    message
        .map(|id| the_message(session, id).map(|m| m.thread.unwrap_or(m.id)))
        .transpose()
}

pub fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::status",
        Some("See where the chat stands"),
        "Whether this machine is on a team's chat, connected and set up, and what is missing. `stage: ready` means messages can be read and written.",
        async |chat: Arc<Chat>, _: Empty| Ok(chat.status()),
    );
    team::register(chat);
    machine::register(chat);
    person::register(chat);
    prefs::register(chat);
    conversation::register(chat);
    section::register(chat);
    message::register(chat);
    share::register(chat);
    file::register(chat);
    search::register(chat);
    own::register(chat);
    emoji::register(chat);
    draft::register(chat);
    schedule::register(chat);
    preview::register(chat);
    thing::register(chat);
    voice::register(chat);
    agent::register(chat);
    command::register(chat);
    when::register(chat);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_machines_are_the_persons_own() {
        for id in [
            "setup::create",
            "machine::approve",
            "recovery::pending",
            "recovery::renew",
            "team::join",
            "person::trust",
            "presence::set",
            "command::run",
            "voice::begin",
            "voice::agree",
            "held::send",
            "held::drop",
            "agent::give",
        ] {
            assert!(persons_own(&format!("chat-client::{id}")), "{id}");
        }
        for id in [
            "status",
            "person::list",
            "person::set-status",
            "prefs::set",
            "message::send",
            "thread::get",
            "held::offer",
            "held::list",
            "agent::list",
        ] {
            assert!(!persons_own(&format!("chat-client::{id}")), "{id}");
        }
    }

    #[test]
    fn an_agent_is_known_by_its_session() {
        assert!(from_a_session("a=b, iii.session.id=s_1;x=y"));
        assert!(!from_a_session("iii.session.id="));
        assert!(!from_a_session("iii.message.id=m"));
        let id = session_in("iii.session.id=chat%2D1;p=1,a=b");
        assert_eq!(id.as_deref(), Some("chat-1"));
        assert!(from_the_harness(&json!({ "__harness_session": "s_1" })));
        assert!(!from_the_harness(&json!({ "other": 1 })));
        assert!(!from_the_harness(&json!("text")));
    }
}
