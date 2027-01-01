//! The people on the team and their keys.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Empty, add, person, yes};
use crate::chat::{self, Chat};
use crate::now_ms;
use crate::people;
use crate::session;
use crate::view::{self, PersonStatus, PersonView};
use crate::when::Clock;

#[derive(Debug, Deserialize, JsonSchema)]
struct PersonInput {
    /// What the team calls them.
    person: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct VerifyInput {
    person: String,
    /// The two people compared their safety numbers and they are the same.
    #[serde(default = "yes")]
    verified: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct LookInput {
    /// What the team calls them.
    person: String,
    /// Where who asks is, such as `America/Sao_Paulo`: when a status ends is said there.
    #[serde(default)]
    zone: Option<String>,
    /// Times are written as 9:00 AM.
    #[serde(default)]
    hour12: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Look {
    person: PersonView,
    /// The time where they are, such as `14:20`. Null when that is not known.
    there: Option<String>,
    /// Until when their status stands, where who asks is: "15:20", "midnight", "tomorrow at 9:00".
    status_until: Option<String>,
    /// Until when they take no notices, said the same way.
    paused_until: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct StatusInput {
    /// One emoji. Left out with a text: a speech bubble.
    #[serde(default)]
    emoji: String,
    /// At most 100 characters. Without a text and an emoji the status is cleared.
    #[serde(default)]
    text: String,
    /// When it goes away by itself, in milliseconds. Left out: when it is cleared.
    #[serde(default)]
    until: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ProfileInput {
    /// What this person does on the team, at most 100 characters. Empty takes it away.
    title: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Safety {
    /// Thirty digits in groups of five. The other person sees the same, unless somebody is in between.
    number: String,
    verified: bool,
    key_changed: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct People {
    people: Vec<PersonView>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::person::list",
        Some("List the people on the team"),
        "Everyone on the team: whether they opened the chat already, whether their key was checked, who is active now, and what they say of themselves: a status, a title.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let people = view::people(&session.core());
            Ok(People { people })
        },
    );
    add(
        chat,
        "chat-client::person::get",
        Some("See somebody on the team"),
        "One person of the team: whether they are active, their status and title, the time where they are, and until when they paused their notices.",
        async |chat: Arc<Chat>, input: LookInput| {
            let session = chat.session()?;
            let name = person(&session, &input.person)?;
            let found = view::person(&session.core(), &name);
            let person = found.ok_or_else(|| super::missing("such person"))?;
            let clock = |zone: &str| Clock::new(now_ms(), zone, input.hour12);
            let here = clock(input.zone.as_deref().unwrap_or("UTC"))?;
            let there = person.zone.as_deref().map(clock).transpose()?;
            let until = person.status.as_ref().and_then(|status| status.until);
            Ok(Look {
                there: there.map(|clock| clock.time(clock.now)),
                status_until: until.map(|until| here.until(until)),
                paused_until: person.paused_until.map(|until| here.until(until)),
                person,
            })
        },
    );
    add(
        chat,
        "chat-client::person::set-status",
        Some("Set your status"),
        "Say what this person is doing: an emoji and a few words, which everybody on the team sees beside their name until it is over. Without both the status is cleared. The team's server keeps it, not encrypted.",
        async |chat: Arc<Chat>, input: StatusInput| {
            let session = chat.session()?;
            let some = !input.emoji.trim().is_empty() || !input.text.trim().is_empty();
            let status = some.then_some(PersonStatus {
                emoji: input.emoji,
                text: input.text,
                until: input.until,
            });
            people::set_status(&session, status).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::person::set-profile",
        Some("Set your title"),
        "Say what this person does on the team, such as Product designer. The team's server keeps it, not encrypted.",
        async |chat: Arc<Chat>, input: ProfileInput| {
            people::set_title(&*chat.session()?, &input.title).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::person::safety",
        Some("Show a safety number"),
        "The number this person and another compare, by voice or face to face, to know that nobody is in between.",
        async |chat: Arc<Chat>, input: PersonInput| {
            let session = chat.session()?;
            session.need_ready()?;
            let name = person(&session, &input.person)?;
            let core = session.core();
            let known = core.people.get(&name);
            Ok(Safety {
                number: core.safety(&name)?,
                verified: known.is_some_and(|p| p.verified),
                key_changed: known.is_some_and(|p| p.changed),
            })
        },
    );
    add(
        chat,
        "chat-client::person::verify",
        Some("Mark a person as checked"),
        "Remember that the safety numbers were compared and are the same, or, with `verified: false`, forget it.",
        async |chat: Arc<Chat>, input: VerifyInput| {
            let session = chat.session()?;
            session.need_ready()?;
            let name = person(&session, &input.person)?;
            session.core().set_verified(&name, input.verified)?;
            session.note(session::Note::Lists);
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::person::trust",
        Some("Accept a person's new key"),
        "Accept that a person's security key is another now, because they started over. Private messages to them can be sent again.",
        async |chat: Arc<Chat>, input: PersonInput| {
            let session = chat.session()?;
            session.need_ready()?;
            let name = person(&session, &input.person)?;
            let shown = session.core().trust(&name)?;
            session.tell_touched(shown);
            session.note(session::Note::Lists);
            // What failed for that reason goes out now.
            let waiting = session.core().store.outbox()?;
            for out in waiting.iter().filter(|out| out.error.is_some()) {
                session.retry(&out.id)?;
            }
            chat::send(&session).await?;
            Ok(DONE)
        },
    );
}
