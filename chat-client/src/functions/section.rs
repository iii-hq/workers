//! The sections a person makes of their own list. Nobody else sees them.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, IdInput, add, conversation};
use crate::chat::Chat;
use crate::sections::Change;
use crate::session::Session;
use crate::view::{self, SectionView};
use iii_chat_protocol::Res;

#[derive(Debug, Deserialize, JsonSchema)]
struct SectionInput {
    /// The section to change, by its id. Left out, a new one is made and needs a `name`.
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// How many sections stand before it: 0 makes it the first.
    #[serde(default)]
    place: Option<usize>,
    /// Conversations to put in it. Each leaves the section it was in, or the starred ones.
    #[serde(default)]
    add: Vec<String>,
    /// Conversations to take out of whatever section they are in, or of the starred ones: they stand under Channels or
    /// Direct messages again. Needs no section.
    #[serde(default)]
    take: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Sections {
    /// The section that was made or changed.
    id: Option<String>,
    /// All of them now, in their order.
    sections: Vec<SectionView>,
}

async fn all(session: &Session, references: &[String]) -> Res<Vec<String>> {
    let mut ids = Vec::new();
    for reference in references {
        ids.push(conversation(session, reference, false).await?);
    }
    Ok(ids)
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::section::set",
        Some("Make or change a section of the list"),
        "Make a section in this person's own list of conversations, or change one: its name, its place, what is in it. A conversation is in one section at most. Only this person sees it, on every machine of theirs.",
        async |chat: Arc<Chat>, input: SectionInput| {
            let session = chat.session()?;
            let change = Change {
                section: input.id,
                name: input.name,
                place: input.place,
                add: all(&session, &input.add).await?,
                take: all(&session, &input.take).await?,
            };
            let id = session.set_section(&change)?;
            let sections = view::sections(&session.core())?;
            Ok(Sections { id, sections })
        },
    );
    add(
        chat,
        "chat-client::section::remove",
        Some("Remove a section of the list"),
        "Take a section out of this person's list. Its conversations stay, under Channels or Direct messages again.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.remove_section(&input.id)?;
            Ok(DONE)
        },
    );
}
