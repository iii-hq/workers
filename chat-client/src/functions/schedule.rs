//! Messages that go out by themselves at a time.

use std::sync::Arc;

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Done, IdInput, add, by_agent, conversation, thread};
use crate::chat::Chat;
use crate::schedule::{self, NewLater, Scheduled};
use crate::when::Clock;

/// Where the person is, for how a time is said.
#[derive(Debug, Deserialize, JsonSchema)]
struct Here {
    /// Such as `America/Sao_Paulo`.
    zone: String,
    /// Times are written as 9:00 AM.
    #[serde(default)]
    hour12: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AddInput {
    /// Its id, `#channel`, or `@person` for a direct message.
    conversation: String,
    /// The message to answer in a thread.
    #[serde(default)]
    thread: Option<String>,
    /// As in `chat-client::message::send`. Files can not be sent later.
    text: String,
    /// When, in milliseconds since 1970: at most a year from now.
    at: i64,
    #[serde(flatten)]
    here: Here,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ChangeInput {
    id: String,
    /// Left out, it stays.
    #[serde(default)]
    text: Option<String>,
    /// Another time, in milliseconds. Left out, it stays.
    #[serde(default)]
    at: Option<i64>,
    /// Send it now, whatever its time is.
    #[serde(default)]
    now: bool,
    #[serde(flatten)]
    here: Here,
}

#[derive(Debug, Serialize, JsonSchema)]
struct One {
    /// Null once it was sent.
    scheduled: Option<Scheduled>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct All {
    /// What did not go first, with the reason in `problem`; then the next to go.
    scheduled: Vec<Scheduled>,
}

async fn add_one(chat: Arc<Chat>, input: AddInput) -> Res<One> {
    let session = chat.session()?;
    let clock = Clock::new(session.now(), &input.here.zone, input.here.hour12)?;
    let conversation = conversation(&session, &input.conversation, true).await?;
    let agent = by_agent();
    let thread = thread(&session, input.thread.as_ref())?;
    let id = session.send_at(NewLater {
        conversation: conversation.clone(),
        thread: thread.clone(),
        text: input.text.clone(),
        at: input.at,
        agent,
    })?;
    if !agent {
        session.draft_went(&conversation, thread.as_deref(), &input.text)?;
    }
    Ok(One {
        scheduled: Some(session.scheduled(&id, &clock)?),
    })
}

async fn change(chat: Arc<Chat>, input: ChangeInput) -> Res<One> {
    let session = chat.session()?;
    let clock = Clock::new(session.now(), &input.here.zone, input.here.hour12)?;
    if input.now && input.at.is_some() {
        return Err(ChatError::invalid("send it now, or at another time"));
    }
    if input.text.is_some() || input.at.is_some() {
        session.change_later(&input.id, input.text.as_deref(), input.at, by_agent())?;
    }
    if input.now {
        session.send_later_now(&input.id).await?;
        return Ok(One { scheduled: None });
    }
    Ok(One {
        scheduled: Some(session.scheduled(&input.id, &clock)?),
    })
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::schedule::add",
        Some("Send a message later"),
        "Let a message go out by itself at a time, as this person. One of their machines has to be on then, or within a day after; otherwise it stays and says so.",
        add_one,
    );
    add(
        chat,
        "chat-client::schedule::list",
        Some("List scheduled messages"),
        "The messages of this person that wait for their time, and those that did not go, with the reason.",
        async |chat: Arc<Chat>, input: Here| {
            let session = chat.session()?;
            let clock = Clock::new(session.now(), &input.zone, input.hour12)?;
            let scheduled = schedule::list(&session.core(), &clock)?;
            Ok(All { scheduled })
        },
    );
    add(
        chat,
        "chat-client::schedule::change",
        Some("Change a scheduled message"),
        "Another text or another time for a message that waits, or, with `now: true`, send it now.",
        change,
    );
    add(
        chat,
        "chat-client::schedule::remove",
        Some("Delete a scheduled message"),
        "Take back a message before it goes out.",
        async |chat: Arc<Chat>, input: IdInput| -> Res<Done> {
            chat.session()?.drop_later(&input.id)?;
            Ok(DONE)
        },
    );
}
