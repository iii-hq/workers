//! Messages and threads: reading, writing, search.

use std::sync::Arc;
use std::time::Duration;

use iii_chat_protocol::entry::{self, App, Content, Text};
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    DONE, IdInput, MessageInput, add, by_agent, conversation, missing, person, shown, the_message,
    yes,
};
use crate::chat::{self, Chat};
use crate::forward;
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
    /// A new uuid for the message. With it the same call can be made again and the message is sent once.
    #[serde(default)]
    id: Option<String>,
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
struct SearchInput {
    /// Words that are all in the message, in any order; accents do not matter.
    query: String,
    #[serde(default)]
    conversation: Option<String>,
    /// Only what this person wrote.
    #[serde(default)]
    person: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Hit {
    message: MessageView,
    /// The conversation it is in.
    title: String,
    kind: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Hits {
    /// Newest first, from this machine's copy.
    hits: Vec<Hit>,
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

async fn send(chat: Arc<Chat>, input: SendInput) -> Res<Sent> {
    let agent = by_agent();
    let session = chat.session()?;
    let id = conversation(&session, &input.conversation, true).await?;
    if let Some(known) = &input.id
        && session.knows(known)?
    {
        return sent(&session, &id, known).await;
    }
    let files = session.uploaded(&id, &input.files)?;
    let thread = match input.thread {
        // An answer to a reply goes to the same thread.
        Some(root) => {
            let root = the_message(&session, &root)?;
            Some(root.thread.unwrap_or(root.id))
        }
        None => None,
    };
    let app = input.app.map(|app| App {
        name: entry::line(&app.name, app.name.len()),
        icon: app.icon.trim().to_owned(),
    });
    let content = Content::Text(Text {
        mentions: view::mentions(&session.core(), &input.text),
        text: input.text.trim_end().to_owned(),
        also: input.also,
        thread,
        files,
        agent,
        app,
        ..Text::default()
    });
    let item = Item::Content { content };
    let message = match input.id {
        Some(own) => session.queue_as(own, &id, item)?,
        None => session.queue(&id, item)?,
    };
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
    if matches!(content, Content::Edit { .. }) && target.person != session.core().me {
        return Err(ChatError::new(
            "NOT_ALLOWED",
            "Only who wrote a message edits it.",
        ));
    }
    session.queue(&target.conversation, Item::Content { content })?;
    sent(&session, &target.conversation, &target.id).await
}

/// What an edit makes of a message.
fn edited(session: &Session, message: &Message, input: EditInput) -> Content {
    let passed_on = message.more.forward.is_some();
    let (text, mentions) = match input.text {
        None => (message.text.clone(), message.mentions.clone()),
        Some(new) => {
            let mentions = view::mentions(&session.core(), &new);
            let text = match passed_on {
                // The words of another stay as they are.
                true => forward::compose(&new, &forward::split(&message.text).1),
                false => new.trim_end().to_owned(),
            };
            (text, mentions)
        }
    };
    let previews = input.previews.map(|stay| {
        let previews = message.previews.iter();
        previews
            .filter(|p| stay.contains(&p.url))
            .cloned()
            .collect()
    });
    Content::Edit {
        target: message.id.clone(),
        text,
        mentions,
        previews,
    }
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

fn search(session: &Session, input: SearchInput, conversation: Option<String>) -> Res<Hits> {
    let person = input
        .person
        .as_deref()
        .map(|name| person(session, name))
        .transpose()?;
    let core = session.core();
    let found = core.store.search(
        &input.query,
        conversation.as_deref(),
        person.as_deref(),
        input.limit.unwrap_or(30).clamp(1, 100),
    )?;
    let mut hits = Vec::new();
    for message in found {
        let talk = core.store.talk(&message.conversation)?.unwrap_or_default();
        let Some(conversation) = view::conversation(&core, &talk)? else {
            continue;
        };
        if let Some(message) = view::one(&core, &message.conversation, &message.id)? {
            hits.push(Hit {
                message,
                title: conversation.title,
                kind: conversation.kind,
            });
        }
    }
    Ok(Hits { hits })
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
        "Send a message as this person, to a channel or to a person, or as an answer in a thread. A program that posts for them says its name in `app`; what an agent sends is marked as such. Without the server it waits and goes out later.",
        send,
    );
    add(
        chat,
        "chat-client::message::edit",
        Some("Edit a message"),
        "Change the text of a message this person wrote, or take link previews off it.",
        async |chat: Arc<Chat>, input: EditInput| {
            let message = input.message.clone();
            change(chat, &message, |session, target| {
                edited(session, target, input)
            })
            .await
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
    add(
        chat,
        "chat-client::message::search",
        Some("Search messages"),
        "Search every message this person can read, private ones too, in this machine's copy.",
        async |chat: Arc<Chat>, input: SearchInput| {
            let session = chat.session()?;
            let id = match &input.conversation {
                Some(reference) => Some(conversation(&session, reference, false).await?),
                None => None,
            };
            search(&session, input, id)
        },
    );
}
