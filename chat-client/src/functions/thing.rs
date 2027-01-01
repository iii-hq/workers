//! What of other workers a message can show, and a ticket made of a message.

use std::sync::Arc;

use iii_chat_protocol::Res;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Empty, add, conversation, leaves, the_message};
use crate::chat::Chat;
use crate::things::{Found, KindView, Made};
use crate::view::ThingView;

#[derive(Debug, Serialize, JsonSchema)]
struct Kinds {
    kinds: Vec<KindView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SearchInput {
    /// One of `chat-client::thing::kinds`.
    kind: String,
    #[serde(default)]
    text: String,
    /// The id of an item that `opens`: what is in it.
    #[serde(default)]
    inside: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GetInput {
    /// One of `chat-client::thing::kinds`, but for `file`.
    kind: String,
    /// The id of an item. For a ticket its key, too, and for a pull request `owner/name#212` or its address.
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct FileInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// The id of an item of the kind `file`.
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TicketInput {
    /// A message, by its id.
    message: String,
    /// The first words of the message when left out.
    #[serde(default)]
    title: Option<String>,
    /// The person knows that the words of a private conversation will stand on a board of Kanban.
    #[serde(default)]
    sure: bool,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::thing::kinds",
        Some("See what can be added to a message"),
        "What of the other workers on this engine a message can show as a card: tickets, pull requests, files of Storage, rows of a database.",
        async |chat: Arc<Chat>, _: Empty| {
            Ok(Kinds {
                kinds: chat.thing_kinds().await,
            })
        },
    );
    add(
        chat,
        "chat-client::thing::search",
        Some("Find something to add to a message"),
        "Tickets, pull requests, files of Storage or rows of a database by their words. What `opens` is searched with `inside`.",
        async |chat: Arc<Chat>, input: SearchInput| -> Res<Found> {
            let inside = input.inside.unwrap_or_default();
            chat.thing_search(&input.kind, &input.text, inside.trim())
                .await
        },
    );
    add(
        chat,
        "chat-client::thing::get",
        Some("Look at a card before it is added"),
        "A ticket, a pull request or rows of a database as the card that `chat-client::message::send` takes in `things`. At most 12 rows of a database are read.",
        async |chat: Arc<Chat>, input: GetInput| -> Res<ThingView> {
            let thing = chat.thing_get(&input.kind, &input.id).await?;
            Ok((&thing).into())
        },
    );
    add(
        chat,
        "chat-client::thing::file",
        Some("Add a file from Storage"),
        "Give an object of Storage to a conversation as a file of its own, encrypted when it is private. `chat-client::message::send` with its id shows it there.",
        async |chat: Arc<Chat>, input: FileInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, true).await?;
            chat.thing_file(&session, &id, &input.id).await
        },
    );
    add(
        chat,
        "chat-client::ticket::make",
        Some("Make a ticket of a message"),
        "A new ticket in Kanban with the words of a message, who wrote it and its link. Whoever sees the board reads them. From an open channel it goes to the team's board when this machine is on one, else to this machine's own. From a private conversation it goes to this machine's own board, and only the person can make it, with `sure: true`: without it the call is refused with the code `LEAVES_PRIVATE`, and an agent's with `PERSON_ONLY`.",
        async |chat: Arc<Chat>, input: TicketInput| -> Res<Made> {
            let session = chat.session()?;
            let message = the_message(&session, &input.message)?;
            leaves(
                &session,
                &message,
                input.sure,
                "This conversation is private. The ticket will have the words of this message, and whoever sees your board in Kanban reads them.",
            )?;
            chat.ticket_of(&session, &message, input.title.as_deref())
                .await
        },
    );
}
