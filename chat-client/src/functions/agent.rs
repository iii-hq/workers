//! A message for an agent, and what agents wrote for the person to send.

use std::sync::Arc;

use iii_chat_protocol::Res;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::message::{Sent, sent};
use super::{
    DONE, Empty, IdInput, add, conversation, leaves, missing, session_of_call, the_message, thread,
};
use crate::chat::Chat;
use crate::offers::Held;
use crate::session::Session;

#[derive(Debug, Deserialize, JsonSchema)]
struct OfferInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// The words for the person to send. Markdown, up to 12000 characters.
    text: String,
    /// The message to answer in a thread.
    #[serde(default)]
    thread: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Offered {
    held: Held,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ListInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// What waits in this thread. Left out: what waits in the conversation itself.
    #[serde(default)]
    thread: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Waiting {
    /// The first one written first.
    held: Vec<Held>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SendInput {
    id: String,
    /// Other words in place of them.
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GiveInput {
    /// A message, by its id.
    message: String,
    /// One of `chat-client::agent::list`. Left out: the harness as it is by itself, which can answer and call nothing else.
    #[serde(default)]
    agent: Option<String>,
    /// What to do with it. Left out: write the answer.
    #[serde(default)]
    say: Option<String>,
    /// The person knows that the words of a private conversation go to the agent's model.
    #[serde(default)]
    sure: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
struct GivenTo {
    /// The chat of the harness.
    session: String,
}

fn the_offer(session: &Session, id: &str) -> Res<Held> {
    let found = session.core().store.offer(id)?;
    found.ok_or_else(|| missing("such message to send"))
}

async fn send(chat: Arc<Chat>, input: SendInput) -> Res<Sent> {
    let session = chat.session()?;
    let held = match the_offer(&session, &input.id) {
        Ok(held) => held,
        // The answer to the first call was lost.
        Err(error) => {
            let there = session.sent_to(&input.id)?.ok_or(error)?;
            return sent(&session, &there, &input.id).await;
        }
    };
    let message = session.send_offer(&held, input.text.as_deref())?;
    let message = message.end().await?;
    sent(&session, &held.conversation, &message).await
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::held::offer",
        Some("Write something for the person to send"),
        "For an agent: put words before the person, who reads them where they write and sends, changes or drops them. It sends nothing. At most 5 wait in one place.",
        async |chat: Arc<Chat>, input: OfferInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            let thread = thread(&session, input.thread.as_ref())?;
            let from = session_of_call();
            let held = session.offer(&id, thread, &input.text, from.as_deref())?;
            Ok(Offered { held })
        },
    );
    add(
        chat,
        "chat-client::held::list",
        Some("List what agents wrote for you"),
        "What agents wrote for the person to send in a conversation or in a thread, and that waits for them on this machine.",
        async |chat: Arc<Chat>, input: ListInput| {
            let session = chat.session()?;
            let id = conversation(&session, &input.conversation, false).await?;
            // Of one that was just deleted nothing waits, and whoever looks again hears no error.
            let thread = input.thread.map(|id| match the_message(&session, &id) {
                Ok(message) => message.thread.unwrap_or(message.id),
                Err(_) => id,
            });
            let held = session.core().store.offers(&id, thread.as_deref())?;
            Ok(Waiting { held })
        },
    );
    add(
        chat,
        "chat-client::held::send",
        Some("Send what an agent wrote for you"),
        "Send what an agent wrote as the person's own message, with other words when `text` has them.",
        send,
    );
    add(
        chat,
        "chat-client::held::drop",
        Some("Drop what an agent wrote for you"),
        "Throw away what an agent wrote for the person to send.",
        async |chat: Arc<Chat>, input: IdInput| {
            let session = chat.session()?;
            let held = the_offer(&session, &input.id)?;
            session.drop_offer(&held)?;
            Ok(DONE)
        },
    );
    add(
        chat,
        "chat-client::agent::list",
        Some("List the agents"),
        "The agents of this machine that a message can be given to, or why none can run.",
        async |chat: Arc<Chat>, _: Empty| Ok(chat.agent_list().await),
    );
    add(
        chat,
        "chat-client::agent::give",
        Some("Give a message to an agent"),
        "Begin a chat with an agent on this machine that gets a message, with its thread or the 10 messages before it, and is asked to leave its answer for the person to send. The words go to the agent's model. From a private conversation only with `sure: true`: without it the call is refused with the code `LEAVES_PRIVATE`.",
        async |chat: Arc<Chat>, input: GiveInput| {
            let session = chat.session()?;
            let message = the_message(&session, &input.message)?;
            leaves(
                &session,
                &message,
                input.sure,
                "This conversation is private. The agent, and the model it runs on, will read this message and those around it.",
            )?;
            let say = input.say.unwrap_or_default();
            let given = chat.agent_give(&session, &message, input.agent.as_deref(), &say);
            Ok(GivenTo {
                session: given.await?,
            })
        },
    );
}
