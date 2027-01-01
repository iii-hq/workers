//! A message beyond its place: pinned, linked, quoted, passed on.

use std::sync::Arc;

use iii_chat_protocol::entry::Content;
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::message::change;
use super::{MessageInput, add, by_agent, conversation, the_message, yes};
use crate::chat::{self, Chat};
use crate::forward;
use crate::links::{self, Linked};
use crate::now_ms;
use crate::session::{Session, new_id};
use crate::view::{self, MessageView};
use crate::when::Clock;

/// To how many conversations a message is passed on at a time.
const PLACES: usize = 5;

#[derive(Debug, Deserialize, JsonSchema)]
struct PinInput {
    message: String,
    /// False takes it down.
    #[serde(default = "yes")]
    on: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct PinsInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// 1 to 200; 100 when left out.
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Pins {
    /// The last one pinned first. Each says who pinned it, in `pinned`.
    messages: Vec<MessageView>,
}

/// `message` or `conversation`.
#[derive(Debug, Deserialize, JsonSchema)]
struct LinkInput {
    /// A message, by its id.
    #[serde(default)]
    message: Option<String>,
    /// A conversation: its id, `#channel` or `@person`.
    #[serde(default)]
    conversation: Option<String>,
    /// Such as `America/Sao_Paulo`: to be told when it was written as one reads it there.
    #[serde(default)]
    zone: Option<String>,
    /// Times are written as 9:00 AM.
    #[serde(default)]
    hour12: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Quote {
    /// The first words as a quote in Markdown, the link to the message, and an empty line to write in.
    text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ForwardInput {
    /// The message to pass on, by its id.
    message: String,
    /// 1 to 5 conversations: ids, `#channel`, or `@person` for a direct message.
    to: Vec<String>,
    /// What to say about it.
    #[serde(default)]
    note: String,
    /// Pass it on out of a private conversation into an open channel, too, where everyone on the team can read it.
    #[serde(default)]
    anyway: bool,
    /// A new uuid. With it the same call can be made again: what was sent is not sent twice.
    #[serde(default)]
    id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Forwarded {
    /// Where it stands now.
    sent: Vec<MessageView>,
    failed: Vec<NotForwarded>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct NotForwarded {
    /// As it was asked for.
    to: String,
    error: String,
}

/// The id of a message in one of the places it goes to, the same when it is asked again.
fn id_there(id: &str, conversation: &str) -> String {
    let hash = Sha256::digest(format!("{id} {conversation}"));
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_custom_bytes(bytes)
        .into_uuid()
        .to_string()
}

async fn pass_on(chat: Arc<Chat>, input: ForwardInput) -> Res<Forwarded> {
    let agent = by_agent();
    let session = chat.session()?;
    let message = the_message(&session, &input.message)?;
    if input.to.is_empty() {
        return Err(ChatError::invalid("Choose where to send it."));
    }
    if input.to.len() > PLACES {
        return Err(ChatError::invalid("Up to 5 at a time."));
    }
    let mut failed = Vec::new();
    let mut places: Vec<(String, String)> = Vec::new();
    let mut last_error = None;
    let mut fails = |to: &str, error: ChatError| {
        failed.push(NotForwarded {
            to: to.to_owned(),
            error: error.message.clone(),
        });
        last_error = Some(error);
    };
    for to in &input.to {
        match conversation(&session, to, true).await {
            Ok(id) if places.iter().any(|(_, known)| *known == id) => {}
            Ok(id) => places.push((to.clone(), id)),
            Err(error) => fails(to, error),
        }
    }
    if !input.anyway && tells_everyone(&session, &message.conversation, &places) {
        return Err(ChatError::new(
            "EVERYONE_READS",
            "Everyone on the team will be able to read this message. Pass `anyway: true` to send it all the same.",
        ));
    }
    let base = input.id.unwrap_or_else(new_id);
    let max = chat.max_file_bytes();
    let mut queued = Vec::new();
    for (to, id) in places {
        let there = id_there(&base, &id);
        let passed = session.forward(&message, &id, there, &input.note, agent, max);
        match passed.await {
            Ok(there) => queued.push((id, there)),
            Err(error) => fails(&to, error),
        }
    }
    if let Some(error) = last_error.filter(|_| queued.is_empty()) {
        return Err(error);
    }
    chat::send(&session).await?;
    let core = session.core();
    let mut sent = Vec::new();
    for (conversation, id) in &queued {
        sent.extend(view::one(&core, conversation, id)?);
    }
    Ok(Forwarded { sent, failed })
}

fn tells_everyone(session: &Session, from: &str, places: &[(String, String)]) -> bool {
    let open = |id: &str| session.conversation(id).is_ok_and(|c| !c.kind.sealed());
    // One the person left is not known to be open.
    !open(from) && places.iter().any(|(_, id)| open(id))
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::message::pin",
        Some("Pin a message"),
        "Pin a message for everyone in its conversation, or take it down with `on: false`. Whoever writes there may do both.",
        async |chat: Arc<Chat>, input: PinInput| {
            change(chat, &input.message, |_, target| Content::Pin {
                target: target.id.clone(),
                on: input.on,
            })
            .await
        },
    );
    add(
        chat,
        "chat-client::conversation::pins",
        Some("List pinned messages"),
        "What is pinned in a conversation, the last one first.",
        async |chat: Arc<Chat>, input: PinsInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let limit = input.limit.unwrap_or(100).clamp(1, 200) as usize;
            let messages = view::pins(&session.core(), &id, limit)?;
            Ok(Pins { messages })
        },
    );
    add(
        chat,
        "chat-client::message::link",
        Some("Link to a message"),
        "The link to a message or a conversation, and what it leads to. It has ids in it and no words, and opens only for who can read the conversation.",
        async |chat: Arc<Chat>, input: LinkInput| -> Res<Linked> {
            let session = chat.session()?;
            let mut to = match (&input.message, &input.conversation) {
                (Some(message), _) => session.core().link_to_message(message)?,
                (None, Some(reference)) => {
                    let id = conversation(&session, reference, false).await?;
                    session.core().link_to_conversation(&id)?
                }
                (None, None) => {
                    return Err(ChatError::invalid(
                        "Say which `message`, or `conversation`.",
                    ));
                }
            };
            if let (Some(zone), Some(at)) = (&input.zone, to.at) {
                to.when = Some(Clock::new(now_ms(), zone, input.hour12)?.brief(at));
            }
            Ok(to)
        },
    );
    add(
        chat,
        "chat-client::message::quote",
        Some("Quote a message"),
        "The first words of a message as a quote, with the link to it, to begin an answer with. It sends nothing.",
        async |chat: Arc<Chat>, input: MessageInput| {
            let session = chat.session()?;
            let message = the_message(&session, &input.message)?;
            Ok(Quote {
                text: forward::quoted(&message, &links::short(&message.id)),
            })
        },
    );
    add(
        chat,
        "chat-client::message::forward",
        Some("Forward a message"),
        "Pass a message on to other conversations, with its files and who wrote it, and a note if there is one. Out of a private conversation into an open channel only with `anyway: true`: everyone on the team can read it there.",
        pass_on,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_again_it_has_the_same_id_in_each_place() {
        let (one, other) = (id_there("a", "x"), id_there("a", "y"));
        assert_eq!(one, id_there("a", "x"));
        assert_ne!(one, other);
        assert!(iii_chat_protocol::check_id(&one).is_ok());
    }
}
