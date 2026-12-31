//! Finding messages, files and links.

use std::sync::Arc;

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::Deserialize;

use super::{Whereabouts, add, conversation, person};
use crate::chat::Chat;
use crate::query;
use crate::search::{self, FileKind, FilterView, Hits, Place, Sent, Wanted};
use crate::session::Session;

#[derive(Debug, Deserialize, JsonSchema)]
struct SearchInput {
    /// Words that are all in the message, in any order; accents do not matter. `"two words"` stand as they are, `-word`
    /// is not in it. Filters: `from:@bia`, `in:#general` or `in:@bia`, `has:link`, `has:file`, `has:pin`, `is:saved`,
    /// `before:2026-12-01`, `after:`, `on:` (also `today`, `yesterday` and `7d` for seven days ago).
    query: String,
    /// Only in this one: its id, `#channel` or `@person`.
    #[serde(default)]
    conversation: Option<String>,
    /// Only what this person wrote.
    #[serde(default)]
    person: Option<String>,
    /// The `next` of the answer before, for the ones after it.
    #[serde(default)]
    before: Option<String>,
    /// 1 to 100; 30 when left out.
    #[serde(default)]
    limit: Option<u32>,
    #[serde(flatten)]
    here: Whereabouts,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct FilesInput {
    /// Only in this one: its id, `#channel` or `@person`.
    #[serde(default)]
    conversation: Option<String>,
    /// Left out: all of them.
    #[serde(default)]
    kind: Option<FileKind>,
    /// Words in the name, and the filters of `chat-client::message::search`.
    #[serde(default)]
    query: String,
    /// The `next` of the answer before, for the ones after it.
    #[serde(default)]
    before: Option<String>,
    /// 1 to 100; 30 when left out.
    #[serde(default)]
    limit: Option<u32>,
    #[serde(flatten)]
    here: Whereabouts,
}

fn place(before: Option<&str>) -> Res<Option<Place>> {
    before
        .map(|text| {
            Place::read(text).ok_or_else(|| ChatError::invalid("before is what `next` was"))
        })
        .transpose()
}

/// What was typed, in the one conversation if it is about one.
async fn asked(
    session: &Session,
    query: &str,
    of: Option<&str>,
    here: &Whereabouts,
) -> Res<(Option<Wanted>, Vec<FilterView>)> {
    let within = match of {
        Some(reference) => Some(conversation(session, reference, false).await?),
        None => None,
    };
    let core = session.core();
    let (mut wanted, filters) = search::understand(&core, query::parse(query), &here.clock()?)?;
    if let (Some(wanted), Some(id)) = (&mut wanted, within) {
        // Two places at once are none, unless they are the same.
        let elsewhere = !wanted.conversations.is_empty() && !wanted.conversations.contains(&id);
        wanted.conversations = vec![if elsewhere { String::new() } else { id }];
    }
    Ok((wanted, filters))
}

async fn search(chat: Arc<Chat>, input: SearchInput) -> Res<Hits> {
    let session = chat.session()?;
    let before = place(input.before.as_deref())?;
    let of = input.conversation.as_deref();
    let (mut wanted, filters) = asked(&session, &input.query, of, &input.here).await?;
    if let (Some(name), Some(wanted)) = (&input.person, &mut wanted) {
        wanted.people = vec![person(&session, name)?];
    }
    let limit = input.limit.unwrap_or(30).clamp(1, 100);
    search::messages(&session.core(), (wanted, filters), before, limit)
}

async fn files(chat: Arc<Chat>, input: FilesInput) -> Res<Sent> {
    let session = chat.session()?;
    let before = place(input.before.as_deref())?;
    let of = input.conversation.as_deref();
    let (wanted, _) = asked(&session, &input.query, of, &input.here).await?;
    let limit = input.limit.unwrap_or(30).clamp(1, 100);
    search::files(&session.core(), wanted, input.kind, before, limit)
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::message::search",
        Some("Search messages"),
        "Search every message this person can read, private ones too, in this machine's copy: words, and filters such as `from:@bia in:#general has:file after:2026-12-01`.",
        search,
    );
    add(
        chat,
        "chat-client::file::list",
        Some("List files and links"),
        "The files and links that were sent, newest first: of one conversation or of all, by kind and by words in the name. From this machine's copy.",
        files,
    );
}
