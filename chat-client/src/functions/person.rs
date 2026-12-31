//! The people on the team and their keys.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Empty, add, person, yes};
use crate::chat::{self, Chat};
use crate::session;
use crate::view::{self, PersonView};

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
        "Everyone on the team: whether they opened the chat already and whether their key was checked.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let people = view::people(&session.core());
            Ok(People { people })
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
            session.core().trust(&name)?;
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
