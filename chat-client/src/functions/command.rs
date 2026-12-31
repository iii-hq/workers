//! What a person types after a `/`.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{add, conversation, thread};
use crate::chat::{self, Chat};
use crate::commands::{self, CommandView, Line, Ran};
use crate::when::Clock;

#[derive(Debug, Deserialize, JsonSchema)]
struct ListInput {
    /// Where the person writes: its id, `#channel` or `@person`.
    conversation: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Commands {
    /// In the order they are shown.
    commands: Vec<CommandView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RunInput {
    conversation: String,
    /// The message whose thread it was written in.
    #[serde(default)]
    thread: Option<String>,
    /// The whole line: `/remind me call Bia tomorrow at 9`.
    text: String,
    /// Where the person is, such as `America/Sao_Paulo`.
    zone: String,
    /// Times are written as 9:00 AM.
    #[serde(default)]
    hour12: bool,
    /// A new uuid for the message it makes, if it makes one.
    #[serde(default)]
    id: Option<String>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::command::list",
        Some("List commands"),
        "The commands that can be typed in a conversation, each with its use in a line.",
        async |chat: Arc<Chat>, input: ListInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let commands = commands::list(&session, &id)?;
            Ok(Commands { commands })
        },
    );
    add(
        chat,
        "chat-client::command::run",
        Some("Run a command"),
        "Do what a line with a command says, such as `/topic The launch` or `/remind me call Bia tomorrow at 9`.",
        async |chat: Arc<Chat>, input: RunInput| {
            let session = chat.session()?;
            let clock = Clock::new(session.now(), &input.zone, input.hour12)?;
            let id = conversation(&session, &input.conversation, false).await?;
            let thread = thread(&session, input.thread.as_ref())?;
            let line = Line {
                conversation: &id,
                thread: thread.clone(),
                text: &input.text,
                id: input.id,
            };
            let ran: Ran = session.run_command(line, &clock).await?;
            // To leave is asked first, and the line stays until then.
            if !ran.leave {
                session.draft_went(&id, thread.as_deref(), &input.text)?;
            }
            if ran.message.is_some() {
                chat::send(&session).await?;
            }
            Ok(ran)
        },
    );
}
