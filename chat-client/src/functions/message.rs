//! Messages and threads: reading, writing, search.

use std::sync::Arc;
use std::time::Duration;

use iii_chat_protocol::entry::Content;
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    DONE, IdInput, MessageInput, add, by_agent, conversation, missing, person, shown, the_message,
    thread, yes,
};
use crate::chat::{self, Chat};
use crate::core::Core;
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
    /// 1 to 200; 50 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Page {
    conversation: ConversationView,
    /// Oldest first. Replies are in their threads.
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
    /// Ids that `chat-client::file::add` gave for this conversation.
    #[serde(default)]
    files: Vec<String>,
    /// A new uuid for the message. With it the same call can be made again and the message is sent once.
    #[serde(default)]
    id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Sent {
    /// With `sending: waiting` it goes out once the server can be reached.
    message: Option<MessageView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EditInput {
    message: String,
    /// The new words. Left out: they stay.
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

fn hits(core: &Core, found: Vec<Message>) -> Res<Vec<Hit>> {
    let mut hits = Vec::new();
    for message in found {
        let talk = core.store.talk(&message.conversation)?.unwrap_or_default();
        let Some(conversation) = view::conversation(core, &talk)? else {
            continue;
        };
        if let Some(message) = view::one(core, &message.conversation, &message.id)? {
            hits.push(Hit {
                message,
                title: conversation.title,
                kind: conversation.kind,
            });
        }
    }
    Ok(hits)
}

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
        hits: hits(&core, found)?,
        more,
    })
}

/// Sends what waits and answers the message as it is then.
async fn sent(session: &Session, conversation: &str, id: &str) -> Res<Sent> {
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
    let thread = thread(&session, input.thread.as_ref())?;
    let content = session.content(&input.text, thread.clone(), files, agent);
    let saying = session.begin(input.id, &id, content)?;
    if !agent {
        // What was begun there is sent now, whichever page or machine it was begun on. Not after the links were read:
        // by then the next may be begun.
        session.set_draft(&id, thread.as_deref(), "")?;
    }
    let message = saying.end().await?;
    for file in &input.files {
        session.core().store.drop_upload(file)?;
    }
    sent(&session, &id, &message).await
}

async fn change(
    chat: Arc<Chat>,
    message: &str,
    content: impl FnOnce(&Session, String) -> Content,
) -> Res<Sent> {
    let session = chat.session()?;
    let target = the_message(&session, message)?;
    let content = content(&session, target.id.clone());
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
    let (found, more_before, more_after) = if let Some(around) = &input.around {
        let target = core
            .store
            .message(around)?
            .ok_or_else(|| missing("such message"))?;
        // A reply is found where its thread begins.
        let seq = match &target.thread {
            Some(root) => core.store.message(root)?.map_or(target.seq, |m| m.seq),
            None => target.seq,
        };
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
    Ok(Hits {
        hits: hits(&core, found)?,
    })
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::message::list",
        Some("Read a conversation"),
        "The messages of a conversation, oldest first: the last ones, or those before, after or around one. Direct messages are private to the people in them.",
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
        "Send a message as this person, to a channel or to a person, or as an answer in a thread. What an agent sends is marked as such. Without the server it waits and goes out later.",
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
            let text = input.text.as_deref().unwrap_or(&target.text);
            session.say_again(&target, text, input.previews.as_deref())?;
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
                target,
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
