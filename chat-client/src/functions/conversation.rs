//! Channels and direct messages.

use std::sync::Arc;

use iii_chat_protocol::conversation::Op;
use iii_chat_protocol::entry::Bookmark;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{DONE, Empty, add, conversation, person, persons, shown, yes};
use crate::browse::{self, ChannelView};
use crate::chat::{self, Chat};
use crate::personal::{LEVEL, Level};
use crate::view::{self, ConversationView, SectionView};
use crate::{activity, now_ms, saved};

#[derive(Debug, Serialize, JsonSchema)]
struct Conversations {
    conversations: Vec<ConversationView>,
    /// The sections this person made for their list. A conversation says in which it is.
    sections: Vec<SectionView>,
    /// Of what this person is told where they chose nothing else: what a conversation without a `level` does.
    level: Level,
    /// How much of `chat-client::activity::list` is new, counted up to 100.
    activity: u32,
    /// How many reminders are due.
    due: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ConversationInput {
    /// Its id, `#channel`, or `@person` for the direct message with them.
    conversation: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct CreateChannelInput {
    name: String,
    #[serde(default)]
    topic: String,
    /// Only who is added sees it, and what is said is encrypted. It can not be changed later.
    #[serde(default)]
    private: bool,
    /// Whom to add, by name.
    #[serde(default)]
    people: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct DirectInput {
    /// One or more people, by name.
    people: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AddPeopleInput {
    conversation: String,
    people: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct RemovePersonInput {
    conversation: String,
    person: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UpdateInput {
    conversation: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    archived: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MuteInput {
    conversation: String,
    muted: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct StarInput {
    conversation: String,
    #[serde(default = "yes")]
    starred: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct BookmarksInput {
    conversation: String,
    /// The whole list in its order, 20 at most. A link begins with `https://`, `http://` or `iii://`; without a title it
    /// is called by its address.
    bookmarks: Vec<Bookmark>,
    /// The list as the caller last saw it. When somebody changed it since, nothing is done and the error is
    /// `CHANGED_MEANWHILE`.
    #[serde(default)]
    before: Option<Vec<Bookmark>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct BrowseInput {
    /// Words of the name or of what the channel is for.
    #[serde(default)]
    query: Option<String>,
    /// At most 500; 100 when it is left out.
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Channels {
    /// The last ones written in first, the archived ones at the end.
    channels: Vec<ChannelView>,
    /// There are others that fit.
    more: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct NotifyInput {
    /// Its id, `#channel`, or `@person` for the direct message with them.
    conversation: String,
    /// Null, or left out: as the preferences say.
    #[serde(default)]
    level: Option<Level>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadInput {
    conversation: String,
    /// The last message read, by its `seq`; a lower one than before makes the later ones unread again. Left out:
    /// everything.
    #[serde(default)]
    seq: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TypingInput {
    conversation: String,
    #[serde(default)]
    thread: Option<String>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::conversation::list",
        Some("List channels and direct messages"),
        "Every channel and direct message this person can read, with what is unread and the last message.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let core = session.core();
            Ok(Conversations {
                conversations: view::conversations(&core)?,
                sections: view::sections(&core)?,
                level: view::usual_level(&core)?,
                activity: activity::count(&core, now_ms())?,
                due: saved::due(&core, now_ms())?,
            })
        },
    );
    add(
        chat,
        "chat-client::conversation::create",
        Some("Create a channel"),
        "Create a channel. An open one can be read by everyone on the team; a private one only by who is added, and is encrypted.",
        async |chat: Arc<Chat>, input: CreateChannelInput| {
            let session = chat.session()?;
            let people = persons(&session, &input.people)?;
            if input.private {
                session.need_in_chat(&people)?;
            }
            let id = session
                .create_channel(&input.name, &input.topic, input.private, &people)
                .await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::open-direct",
        Some("Open a direct message"),
        "The encrypted direct message with one or more people, made when there is none yet. Each of them must have opened the chat once.",
        async |chat: Arc<Chat>, input: DirectInput| {
            let session = chat.session()?;
            let people = persons(&session, &input.people)?;
            session.need_in_chat(&people)?;
            let id = session.open_direct(&people).await?;
            session.note_opened(&id)?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::join",
        Some("Join a channel"),
        "Join an open channel.",
        async |chat: Arc<Chat>, input: ConversationInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.change_conversation(&id, Op::Join).await?;
            // What was said before is there to read, not news. (Asked on a line of its own: in the `if let` the
            // core would stay locked, and `mark_read` waits for it.)
            let last = session.core().store.last(&id)?;
            if let Some(last) = last {
                session.mark_read(&id, last.seq)?;
            }
            chat::told(&session).await;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::leave",
        Some("Leave a channel"),
        "Leave a channel. Only somebody in it brings a person back to a private one.",
        async |chat: Arc<Chat>, input: ConversationInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.change_conversation(&id, Op::Leave).await?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::conversation::add",
        Some("Add people to a channel"),
        "Add people to a channel. In a private one they can read what was said before.",
        async |chat: Arc<Chat>, input: AddPeopleInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let people = persons(&session, &input.people)?;
            session.add_people(&id, &people).await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::remove",
        Some("Remove somebody from a channel"),
        "Take a person out of a channel. In a private one they can not open anything written from then on.",
        async |chat: Arc<Chat>, input: RemovePersonInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let person = person(&session, &input.person)?;
            session
                .change_conversation(&id, Op::Remove { person })
                .await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::update",
        Some("Change a channel"),
        "Change a channel's name or topic, archive it or bring it back. What is left out stays.",
        async |chat: Arc<Chat>, input: UpdateInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let now = session.conversation(&id)?;
            let mut changes = Vec::new();
            if let Some(name) = input.name {
                let name = iii_chat_protocol::conversation::channel_name(&name)?;
                if name != now.name {
                    changes.push(Op::Rename { name });
                }
            }
            if let Some(topic) = input.topic.map(|t| t.trim().to_owned())
                && topic != now.topic
            {
                changes.push(Op::Topic { topic });
            }
            match input.archived {
                Some(true) if !now.archived => changes.push(Op::Archive),
                Some(false) if now.archived => changes.insert(0, Op::Restore),
                _ => {}
            }
            for change in changes {
                session.change_conversation(&id, change).await?;
            }
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::mute",
        Some("Mute a conversation"),
        "Mute a conversation on every machine of this person, or, with `muted: false`, stop. A mention still counts.",
        async |chat: Arc<Chat>, input: MuteInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.mute(&id, input.muted).await?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::star",
        Some("Star a conversation"),
        "Keep a conversation on top of this person's own list, or, with `starred: false`, no longer. Only they see it, on every machine of theirs.",
        async |chat: Arc<Chat>, input: StarInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            session.star(&id, input.starred)?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::notify",
        Some("Choose what to be told of"),
        "Choose of which new messages of a conversation this person is told, on every machine of theirs: `all`, `mentions` or `nothing`, not even a mention. Without a level their preferences count.",
        async |chat: Arc<Chat>, input: NotifyInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let level = input.level.map(|level| serde_json::json!(level));
            session.personal().set(&format!("{LEVEL}{id}"), level)?;
            shown(&session, &id)
        },
    );
    add(
        chat,
        "chat-client::conversation::bookmarks",
        Some("Set the bookmarks of a conversation"),
        "Set the links that stand over a conversation for everyone in it: the whole list, as it is from now on. `chat-client::conversation::list` tells the ones of now.",
        async |chat: Arc<Chat>, input: BookmarksInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let sent = session.set_bookmarks(&id, &input.bookmarks, input.before.as_deref())?;
            chat::send(&session).await?;
            match sent.map_or(Ok(None), |sent| session.bookmarks_refused(&sent))? {
                Some(refused) => Err(refused),
                None => shown(&session, &id),
            }
        },
    );
    add(
        chat,
        "chat-client::conversation::browse",
        Some("Browse channels"),
        "The channels this person is in and the open ones they can join: what each is for, how many are in it and when somebody last wrote. Searched by name and topic.",
        async |chat: Arc<Chat>, input: BrowseInput| {
            let session = chat.session()?;
            let limit = input.limit.unwrap_or(100).clamp(1, 500);
            let query = input.query.unwrap_or_default();
            let (channels, more) = browse::channels(&session.core(), &query, limit)?;
            Ok(Channels { channels, more })
        },
    );
    add(
        chat,
        "chat-client::conversation::read",
        Some("Mark as read"),
        "Mark a conversation as read up to a message, on every machine of this person.",
        async |chat: Arc<Chat>, input: ReadInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let cursor = session.core().store.talk(&id)?.map_or(0, |t| t.cursor);
            let seq = input.seq.unwrap_or(cursor).min(cursor);
            if session.mark_read(&id, seq)? {
                chat::told(&session).await;
            }
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::typing",
        None,
        "Internal: this person is writing. The page calls it every few seconds.",
        async |chat: Arc<Chat>, input: TypingInput| {
            // Nobody misses it when it can not go.
            let _ = chat
                .session()?
                .typing(&input.conversation, input.thread)
                .await;
            Ok(DONE)
        },
    );
}
