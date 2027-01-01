//! What was begun and not sent.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Empty, add, conversation};
use crate::chat::Chat;
use crate::drafts::{self, DraftView};

#[derive(Debug, Deserialize, JsonSchema)]
struct SetInput {
    /// Its id, `#channel` or `@person`.
    conversation: String,
    /// The message whose thread it is for.
    #[serde(default)]
    thread: Option<String>,
    /// The whole text; empty takes the draft away.
    text: String,
    /// For taking it away: the draft as it was last read. When other words are there by now, those stay.
    #[serde(default)]
    was: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Kept {
    /// The draft that is there now, empty for none.
    text: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Drafts {
    /// The last written first, at most 100.
    drafts: Vec<DraftView>,
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::draft::set",
        Some("Keep a draft"),
        "Keep a text in the field of a conversation or a thread, on every machine of this person, without sending it. It takes the place of the draft there; an empty text takes it away. Sending those words there does, too.",
        async |chat: Arc<Chat>, input: SetInput| {
            let session = chat.session()?;
            // What one began in a conversation one is out of now can be taken away, too.
            let known = session.core().store.talk(&input.conversation)?;
            let id = match known {
                Some(_) => input.conversation,
                None => conversation(&session, &input.conversation, true).await?,
            };
            let thread = input.thread.as_deref();
            let now = session.draft(&id, thread)?;
            let others = input.text.trim().is_empty() && input.was.is_some_and(|was| was != now);
            if !others {
                session.set_draft(&id, thread, &input.text)?;
            }
            Ok(Kept {
                text: session.draft(&id, thread)?,
            })
        },
    );
    add(
        chat,
        "chat-client::draft::list",
        Some("List drafts"),
        "What this person began to write and did not send, on any of their machines.",
        async |chat: Arc<Chat>, _: Empty| {
            let session = chat.session()?;
            let drafts = drafts::list(&session.core())?;
            Ok(Drafts { drafts })
        },
    );
}
