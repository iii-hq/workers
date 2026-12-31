//! What is this person's alone: what they saved and are reminded of, what happened around them, what they did not read.

use std::sync::Arc;

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Done, Whereabouts, add, conversation, yes};
use crate::chat::Chat;
use crate::now_ms;
use crate::personal::Reminder;
use crate::saved::{self, Later, LaterView};

#[derive(Debug, Deserialize, JsonSchema)]
struct SaveInput {
    /// A message, by its id.
    message: String,
    /// False takes it out of Later, with its reminder.
    #[serde(default = "yes")]
    on: bool,
    /// Done with it, and its reminder; false puts it back to do. Left out: that stays.
    #[serde(default)]
    done: Option<bool>,
    /// When it was saved, for one that is brought back.
    #[serde(default)]
    at: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct LaterInput {
    /// Those the person is done with, not those to do.
    #[serde(default)]
    done: bool,
    /// The `next` of the answer before, for the ones after it.
    #[serde(default)]
    before: Option<String>,
    /// 1 to 100; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
    #[serde(flatten)]
    here: Whereabouts,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RemindInput {
    /// What to be reminded of: a message, by its id. It has one reminder; another time takes the place of the first.
    #[serde(default)]
    message: Option<String>,
    /// Or words.
    #[serde(default)]
    text: Option<String>,
    /// With words: the conversation they are about.
    #[serde(default)]
    conversation: Option<String>,
    /// When, in milliseconds since 1970.
    at: i64,
    /// Of a reminder with words, to change it or bring it back.
    #[serde(default)]
    id: Option<String>,
    /// It is brought back as it was, also when its time is over.
    #[serde(default)]
    back: bool,
    #[serde(flatten)]
    here: Whereabouts,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Reminded {
    id: String,
    at: i64,
    /// As in a sentence: "tomorrow at 9:00".
    words: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Reminders {
    /// What is due first, then by time.
    reminders: Vec<LaterView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReminderInput {
    /// Of the reminder; that of a message has the message's.
    id: String,
    /// False puts it back to do.
    #[serde(default = "yes")]
    done: bool,
    /// Take the reminder away. A message that was saved stays so.
    #[serde(default)]
    remove: bool,
}

async fn save(chat: Arc<Chat>, input: SaveInput) -> Res<Done> {
    let session = chat.session()?;
    match input.done {
        Some(done) => session.done_with(&input.message, done)?,
        None if input.on => session.save(&input.message, input.at)?,
        None => session.no_longer_later(&input.message)?,
    }
    Ok(DONE)
}

async fn later(chat: Arc<Chat>, input: LaterInput) -> Res<Later> {
    let session = chat.session()?;
    let limit = input.limit.unwrap_or(50).clamp(1, 100) as usize;
    let clock = input.here.clock()?;
    let after = input.before.as_deref();
    saved::list(&session.core(), &clock, input.done, after, limit)
}

async fn remind(chat: Arc<Chat>, input: RemindInput) -> Res<Reminded> {
    let session = chat.session()?;
    let clock = input.here.clock()?;
    if input.at <= now_ms() && !input.back {
        return Err(ChatError::invalid("that time has passed"));
    }
    let of = match &input.conversation {
        Some(reference) => Some(conversation(&session, reference, false).await?),
        None => None,
    };
    let reminder = Reminder {
        text: input.text.filter(|_| input.message.is_none()),
        conversation: of,
        message: input.message,
        at: input.at,
        done: false,
    };
    Ok(Reminded {
        id: session.remind(reminder, input.id)?,
        at: input.at,
        words: clock.words(input.at),
    })
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::saved::set",
        Some("Save a message for later"),
        "Keep a message for later, mark it as done, or take it out. Only this person sees it, on all of their machines.",
        save,
    );
    add(
        chat,
        "chat-client::saved::list",
        Some("List what is kept for later"),
        "The messages this person saved and their reminders, to do or done: what is due first, then by time, then the last ones saved.",
        later,
    );
    add(
        chat,
        "chat-client::reminder::add",
        Some("Set a reminder"),
        "Remind this person at a time, of a message or of some words. It is told on every machine of theirs that is on, and stands in Later until they are done with it.",
        remind,
    );
    add(
        chat,
        "chat-client::reminder::list",
        Some("List reminders"),
        "The reminders this person is not done with, those that are due first.",
        async |chat: Arc<Chat>, here: Whereabouts| {
            let session = chat.session()?;
            let later = saved::list(&session.core(), &here.clock()?, false, None, 200)?;
            let mut reminders = later.items;
            reminders.retain(|it| it.reminder.is_some());
            Ok(Reminders { reminders })
        },
    );
    add(
        chat,
        "chat-client::reminder::done",
        Some("Finish a reminder"),
        "Mark a reminder as done, put it back to do, or take it away.",
        async |chat: Arc<Chat>, input: ReminderInput| {
            let session = chat.session()?;
            if input.remove {
                session.forget_reminder(&input.id)?;
            } else {
                session.done_with(&input.id, input.done)?;
            }
            Ok(DONE)
        },
    );
}
