//! Messages and threads: reading and writing.

use std::sync::Arc;
use std::time::Duration;

use iii_chat_protocol::entry::{self, App, Content, Text};
use iii_chat_protocol::parts::{Ask, Mark, Row, Thing, Tone, Voice};
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    DONE, IdInput, MessageInput, add, by_agent, conversation, missing, shown, the_message, thread,
    yes,
};
use crate::chat::{self, Chat};
use crate::forward;
use crate::parts::Parts;
use crate::search::{self, Hit};
use crate::session::Session;
use crate::store::{Item, Message};
use crate::view::{self, ConversationView, MessageView, ThreadItem};

#[derive(Debug, Deserialize, JsonSchema)]
struct ListInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// Messages before this `seq`.
    #[serde(default)]
    before: Option<u64>,
    /// Messages after this `seq`.
    #[serde(default)]
    after: Option<u64>,
    /// Messages on both sides of this message, by its id.
    #[serde(default)]
    around: Option<String>,
    /// Messages on both sides of this time, in milliseconds since 1970. The first one from then on is among them.
    #[serde(default)]
    at: Option<i64>,
    /// 1 to 200; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Page {
    conversation: ConversationView,
    /// Oldest first. Replies are in their threads, but for those that were also sent to the conversation.
    messages: Vec<MessageView>,
    more_before: bool,
    more_after: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ThreadView {
    message: Option<MessageView>,
    replies: Vec<MessageView>,
    /// The `seq` of the last reply this person read; the ones after it are new.
    seen: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ThreadsInput {
    /// 1 to 100; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Threads {
    /// The last ones answered first.
    threads: Vec<ThreadItem>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SendInput {
    /// Its id, `#channel`, or `@person` for a direct message.
    conversation: String,
    /// Markdown. `@name` mentions a person, `@channel` everyone.
    #[serde(default)]
    text: String,
    /// The message to answer in a thread.
    #[serde(default)]
    thread: Option<String>,
    /// With `thread`: the answer stands in the conversation, too.
    #[serde(default)]
    also: bool,
    /// For a program that posts for this person: its name stands in place of theirs, and theirs beside it.
    #[serde(default)]
    app: Option<AppInput>,
    /// Ids that `chat-client::file::add` gave for this conversation.
    #[serde(default)]
    files: Vec<String>,
    /// A question that the others answer by pressing.
    #[serde(default)]
    ask: Option<AskInput>,
    /// Up to 5 cards, as `chat-client::thing::get` gives them.
    #[serde(default)]
    things: Vec<ThingInput>,
    /// What `chat-client::voice::end` gave.
    #[serde(default)]
    voice: Option<VoiceInput>,
    /// A new uuid for the message. With it the same call can be made again and the message is sent once.
    #[serde(default)]
    id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AskInput {
    /// One line of up to 300 characters. `@name` asks a person.
    question: String,
    /// 2 to 5 answers to choose from, each up to 60 characters.
    options: Vec<String>,
    /// A person may choose more than one.
    #[serde(default)]
    several: bool,
    /// An answer says how many, 1 to 999.
    #[serde(default)]
    count: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ThingInput {
    /// `ticket`, `pull` or `rows`.
    kind: String,
    #[serde(default)]
    id: String,
    /// Such as `WEB-31`.
    #[serde(default)]
    key: String,
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    state: String,
    /// `neutral`, `info`, `success`, `warning` or `danger`.
    #[serde(default)]
    tone: Tone,
    /// Opens it: https, http or iii.
    #[serde(default)]
    url: String,
    /// The columns a ticket goes through, up to 6.
    #[serde(default)]
    lanes: Vec<String>,
    /// The checks of a pull request, up to 12.
    #[serde(default)]
    marks: Vec<MarkInput>,
    /// Up to 12.
    #[serde(default)]
    rows: Vec<RowInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MarkInput {
    name: String,
    #[serde(default)]
    tone: Tone,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RowInput {
    name: String,
    #[serde(default)]
    value: f64,
    /// The value as it is read.
    #[serde(default)]
    shown: String,
}

impl From<ThingInput> for Thing {
    fn from(input: ThingInput) -> Self {
        let mark = |mark: MarkInput| Mark {
            name: mark.name,
            tone: mark.tone,
        };
        let row = |row: RowInput| Row {
            name: row.name,
            value: row.value,
            shown: row.shown,
        };
        Self {
            kind: input.kind,
            id: input.id,
            key: input.key,
            title: entry::line(&input.title, usize::MAX),
            text: entry::line(&input.text, usize::MAX),
            state: input.state,
            tone: input.tone,
            url: input.url,
            lanes: input.lanes,
            marks: input.marks.into_iter().map(mark).collect(),
            rows: input.rows.into_iter().map(row).collect(),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct VoiceInput {
    /// The sound: a file of this conversation, by its id.
    file: String,
    seconds: u32,
    /// How loud it is from its beginning to its end: up to 96 numbers, 0 to 100.
    #[serde(default)]
    peaks: Vec<u8>,
    /// What was said.
    #[serde(default)]
    words: String,
}

/// What a message carries, as it was asked for.
fn parts(ask: Option<AskInput>, things: Vec<ThingInput>, voice: Option<VoiceInput>) -> Parts {
    Parts {
        ask: ask.map(|ask| Ask {
            question: ask.question,
            options: ask.options,
            several: ask.several,
            count: ask.count,
        }),
        things: things.into_iter().map(Thing::from).collect(),
        voice: voice.map(|voice| Voice {
            file: voice.file,
            seconds: voice.seconds,
            peaks: voice.peaks,
            words: voice.words.trim().to_owned(),
        }),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AnswerInput {
    /// The message that asks, by its id.
    message: String,
    /// Which answer, counted from 0.
    option: usize,
    /// False takes it back.
    #[serde(default = "yes")]
    on: bool,
    /// How many, 1 to 999. Needed when the question asks that (`ask.count`), and refused when it does not.
    #[serde(default)]
    number: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AppInput {
    /// Such as `Deploys`; up to 60 characters.
    name: String,
    /// One emoji. A robot when left out.
    #[serde(default = "robot")]
    icon: String,
}

fn robot() -> String {
    "🤖".into()
}

#[derive(Debug, Serialize, JsonSchema)]
pub(super) struct Sent {
    /// With `sending: waiting` it goes out once the server can be reached.
    message: Option<MessageView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EditInput {
    message: String,
    /// The new words. Left out: they stay. Of a message that was passed on: what is said about it.
    #[serde(default)]
    text: Option<String>,
    /// The addresses of the link previews that stay. Left out: all of them.
    #[serde(default)]
    previews: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReactInput {
    message: String,
    emoji: String,
    /// False takes it back.
    #[serde(default = "yes")]
    on: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct WrittenInput {
    /// Only what was sent before this time, in milliseconds: the `at` of the last one on the page before.
    #[serde(default)]
    before: Option<i64>,
    /// 1 to 100; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Written {
    /// Newest first.
    hits: Vec<Hit>,
    more: bool,
}

/// How far back the list of what one sent goes.
const WRITTEN: i64 = 30 * 24 * 60 * 60 * 1000;

fn written(session: &Session, input: &WrittenInput) -> Res<Written> {
    let limit = input.limit.unwrap_or(50).clamp(1, 100);
    let now = session.now();
    let core = session.core();
    // One more than asked for tells whether there are others.
    let before = input.before.unwrap_or(i64::MAX);
    let mut found = core
        .store
        .written_by(&core.me, now - WRITTEN, before, limit + 1)?;
    let more = found.len() > limit as usize;
    found.truncate(limit as usize);
    Ok(Written {
        hits: search::hits(&core, found)?,
        more,
    })
}

/// Sends what waits and answers the message as it is then.
pub(super) async fn sent(session: &Session, conversation: &str, id: &str) -> Res<Sent> {
    // The page shows it as waiting already; this only bounds how long the caller waits.
    if let Ok(result) = tokio::time::timeout(Duration::from_secs(20), chat::send(session)).await {
        result?;
    }
    let message = view::one(&session.core(), conversation, id)?;
    Ok(Sent { message })
}

async fn send(chat: Arc<Chat>, mut input: SendInput) -> Res<Sent> {
    let agent = by_agent();
    let session = chat.session()?;
    let id = conversation(&session, &input.conversation, true).await?;
    if let Some(known) = &input.id
        && session.knows(known)?
    {
        return sent(&session, &id, known).await;
    }
    let parts = parts(input.ask, input.things, input.voice);
    if let Some(voice) = &parts.voice
        && !input.files.contains(&voice.file)
    {
        input.files.push(voice.file.clone());
    }
    let files = session.uploaded(&id, &input.files)?;
    let thread = thread(&session, input.thread.as_ref())?;
    let text = Text {
        also: input.also,
        app: input.app.map(|app| App {
            name: entry::line(&app.name, app.name.len()),
            icon: app.icon.trim().to_owned(),
        }),
        ..session.content(&input.text, thread.clone(), files, agent)
    };
    let text = session.with_parts(text, parts);
    let own = !agent && text.app.is_none();
    let saying = session.begin(input.id, &id, Content::Text(text))?;
    if own {
        // What was begun there is sent now, whichever page or machine it was begun on. Not after the links were read:
        // by then the next may be begun.
        session.draft_went(&id, thread.as_deref(), &input.text)?;
    }
    let message = saying.end().await?;
    for file in &input.files {
        session.core().store.drop_upload(file)?;
    }
    sent(&session, &id, &message).await
}

pub(super) async fn change(
    chat: Arc<Chat>,
    message: &str,
    content: impl FnOnce(&Session, &Message) -> Content,
) -> Res<Sent> {
    let session = chat.session()?;
    let target = the_message(&session, message)?;
    let content = content(&session, &target);
    session.queue(&target.conversation, Item::Content { content })?;
    sent(&session, &target.conversation, &target.id).await
}

fn list(session: &Session, id: &str, input: &ListInput) -> Res<Page> {
    let limit = input.limit.unwrap_or(50).clamp(1, 200);
    let conversation = shown(session, id)?;
    let core = session.core();
    // One more than asked for tells whether there are others.
    let before = |seq: Option<u64>, limit: u32| {
        core.store.page(id, seq, limit + 1).map(|mut found| {
            let more = found.len() > limit as usize;
            if more {
                found.remove(0);
            }
            (found, more)
        })
    };
    let after = |seq: u64, limit: u32| {
        core.store.page_after(id, seq, limit + 1).map(|mut found| {
            let more = found.len() > limit as usize;
            found.truncate(limit as usize);
            (found, more)
        })
    };
    let middle = match (&input.around, input.at) {
        (Some(around), _) => {
            let target = core.store.message(around)?;
            let target = target.ok_or_else(|| missing("such message"))?;
            Some(match &target.thread {
                // A reply that only its thread has is found where that begins.
                Some(root) if !target.also => {
                    core.store.message(root)?.map_or(target.seq, |m| m.seq)
                }
                _ => target.seq,
            })
        }
        (None, Some(at)) => Some(core.store.before(id, at)?),
        (None, None) => None,
    };
    let (found, more_before, more_after) = if let Some(seq) = middle {
        let (mut found, more_before) = before(Some(seq + 1), limit / 2 + 1)?;
        let (rest, more_after) = after(seq, limit / 2 + 1)?;
        found.extend(rest);
        (found, more_before, more_after)
    } else if let Some(seq) = input.after {
        let (found, more) = after(seq, limit)?;
        (found, seq > 0, more)
    } else {
        let (found, more) = before(input.before, limit)?;
        (found, more, input.before.is_some())
    };
    Ok(Page {
        messages: view::page(&core, id, found, !more_after)?,
        conversation,
        more_before,
        more_after,
    })
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::message::list",
        Some("Read a conversation"),
        "The messages of a conversation, oldest first: the last ones, those before, after or around one, or those around a time. Direct messages are private to the people in them.",
        async |chat: Arc<Chat>, input: ListInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            list(&session, &id, &input)
        },
    );
    add(
        chat,
        "chat-client::thread::get",
        Some("Read a thread"),
        "A message with every reply to it.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            let core = session.core();
            let root = core.store.message(&input.message)?;
            let root = match root.as_ref().and_then(|m| m.thread.as_deref()) {
                Some(id) => core.store.message(id)?,
                None => root,
            };
            let root = root.ok_or_else(|| missing("such message"))?;
            let (message, replies) = view::thread(&core, &root)?;
            let seen = core
                .store
                .replies(&root.id, &core.me)?
                .map_or(0, |r| r.seen);
            Ok(ThreadView {
                message,
                replies,
                seen,
            })
        },
    );
    add(
        chat,
        "chat-client::thread::list",
        Some("List your threads"),
        "The threads this person began, answered in or is named in, with the last answer and how many are not read.",
        async |chat: Arc<Chat>, input: ThreadsInput| {
            let session = chat.session()?;
            let limit = input.limit.unwrap_or(50).clamp(1, 100);
            let threads = view::threads(&session.core(), limit)?;
            Ok(Threads { threads })
        },
    );
    add(
        chat,
        "chat-client::thread::read",
        Some("Mark a thread as read"),
        "Mark every reply of a thread as read, on every machine of this person. Reading its conversation does not.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            if session.mark_thread_read(&input.message)? {
                chat::told(&session).await;
            }
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::send",
        Some("Send a message"),
        "Send a message as this person, to a channel or to a person, or as an answer in a thread. A program that posts for them says its name in `app`; what an agent sends is marked as such. `ask` puts a question to be answered by pressing, `things` shows cards of other workers. Without the server it waits and goes out later.",
        send,
    );
    add(
        chat,
        "chat-client::message::sent",
        Some("List what you sent"),
        "What this person sent in the last 30 days, anywhere, newest first.",
        async |chat: Arc<Chat>, input: WrittenInput| written(&*chat.session()?, &input),
    );
    add(
        chat,
        "chat-client::message::edit",
        Some("Edit a message"),
        "Change the text of a message this person wrote, or take link previews off it.",
        async |chat: Arc<Chat>, input: EditInput| {
            let session = chat.session()?;
            let target = the_message(&session, &input.message)?;
            if target.person != session.core().me {
                return Err(ChatError::new(
                    "NOT_ALLOWED",
                    "Only who wrote a message edits it.",
                ));
            }
            let text = match &input.text {
                None => target.text.clone(),
                // The words of another stay as they are.
                Some(new) if target.more.forward.is_some() => {
                    forward::compose(new, &forward::split(&target.text).1)
                }
                Some(new) => new.clone(),
            };
            session.say_again(&target, &text, input.previews.as_deref())?;
            sent(&session, &target.conversation, &target.id).await
        },
    );
    add(
        chat,
        "chat-client::message::react",
        Some("React to a message"),
        "Add an emoji to a message, or take it back with `on: false`.",
        async |chat: Arc<Chat>, input: ReactInput| {
            change(chat, &input.message, |_, target| Content::React {
                target: target.id.clone(),
                emoji: input.emoji.trim().to_owned(),
                on: input.on,
            })
            .await
        },
    );
    add(
        chat,
        "chat-client::message::answer",
        Some("Answer a question"),
        "Answer a question that a message asks (its `ask`), by the place of the answer: the first one is 0. A new answer takes the place of the one before, or of the one to the same choice where several can be chosen. `on: false` takes it back.",
        async |chat: Arc<Chat>, input: AnswerInput| {
            let session = chat.session()?;
            let target = the_message(&session, &input.message)?;
            session.answer(&target, input.option, input.on, input.number)?;
            sent(&session, &target.conversation, &target.id).await
        },
    );
    add(
        chat,
        "chat-client::message::delete",
        Some("Delete a message"),
        "Delete a message this person wrote, with its files, for everyone. It can not be brought back.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            session.delete(&input.message)?;
            chat::send(&session).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::retry",
        Some("Send a failed message again"),
        "Send again what failed, by its `outbox_id`.",
        async |chat: Arc<Chat>, input: IdInput| {
            let session = chat.session()?;
            session.retry(&input.id)?;
            chat::send(&session).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::message::discard",
        Some("Discard an unsent message"),
        "Give up what failed or still waits to be sent, by its `outbox_id`.",
        async |chat: Arc<Chat>, input: IdInput| {
            chat.session()?.discard(&input.id)?;
            Ok(DONE)
        },
    );
}
