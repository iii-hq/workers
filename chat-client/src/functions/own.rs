//! What is this person's alone: what they saved and are reminded of, what happened around them, what they did not read.

use std::sync::Arc;

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Done, Whereabouts, add, conversation, yes};
use crate::activity::{self, Which};
use crate::chat::{self, Chat};
use crate::now_ms;
use crate::personal::Reminder;
use crate::saved::{self, Later, LaterView};
use crate::unreads::{self, Mark};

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

#[derive(Debug, Deserialize, JsonSchema)]
struct ActivityInput {
    /// `mentions`: whatever calls this person by their name or one of their words. Left out: all of it.
    #[serde(default)]
    which: Option<Which>,
    /// The `next` of the answer before, for the ones after it.
    #[serde(default)]
    before: Option<i64>,
    /// 1 to 100; 30 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SeenInput {
    /// The `at` of the newest one that was seen.
    at: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UnreadInput {
    /// Only of this one: its id, `#channel` or `@person`.
    #[serde(default)]
    conversation: Option<String>,
    /// Messages of each conversation, 1 to 200; 20 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MarkInput {
    /// How far each conversation is read from now on. A mark can go back, too.
    marks: Vec<Mark>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Marked {
    /// Where the marks were that moved: the same call with them undoes this one.
    before: Vec<Mark>,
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
    add(
        chat,
        "chat-client::activity::list",
        Some("See your activity"),
        "What happened around this person in the last 30 days, newest first: who named them, answered in their threads, reacted to their messages or wrote one of their words.",
        async |chat: Arc<Chat>, input: ActivityInput| {
            let session = chat.session()?;
            let limit = input.limit.unwrap_or(30).clamp(1, 100) as usize;
            let which = input.which.unwrap_or(Which::All);
            activity::list(&session.core(), now_ms(), which, input.before, limit)
        },
    );
    add(
        chat,
        "chat-client::activity::seen",
        Some("Mark your activity as seen"),
        "What happened up to a moment is not new any more, on every machine of this person.",
        async |chat: Arc<Chat>, input: SeenInput| {
            let session = chat.session()?;
            session.saw_activity(input.at)?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::unread::list",
        Some("Read what is new"),
        "Every conversation with something new for this person, with its first new messages. Nothing is marked as read by it.",
        async |chat: Arc<Chat>, input: UnreadInput| {
            let session = chat.session()?;
            let only = match &input.conversation {
                Some(reference) => Some(conversation(&session, reference, false).await?),
                None => None,
            };
            let limit = input.limit.unwrap_or(20).clamp(1, 200) as usize;
            unreads::list(&session.core(), only.as_deref(), limit)
        },
    );
    add(
        chat,
        "chat-client::unread::mark",
        Some("Mark conversations as read"),
        "Move the read marks of several conversations at once, on every machine of this person. The answer brings them back.",
        async |chat: Arc<Chat>, input: MarkInput| {
            let session = chat.session()?;
            let before = session.mark_all(&input.marks)?;
            if !before.is_empty() {
                chat::told(&session).await;
            }
            Ok(Marked { before })
        },
    );
}
