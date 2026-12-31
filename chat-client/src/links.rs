//! Links to a message or a conversation.
//!
//! A link opens Team chat on the machine it is clicked on, and says which
//! message by its id alone: no words, no names, and nothing of who is in a
//! private conversation. Whoever has one and is not in the conversation
//! learns nothing from it.

use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use crate::core::Core;
use crate::view::{self, PersonRef};

/// Where a link leads, as this person may see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Linked {
    /// Opens it in Team chat on the machine it is clicked on.
    pub link: String,
    pub conversation: String,
    /// `#general`, or the other people of a direct message.
    pub title: String,
    /// `open`, `private` or `direct`.
    pub kind: String,
    /// The four that follow are null when it leads to a conversation.
    pub message: Option<String>,
    /// The message it answers, when only its thread has it.
    pub thread: Option<String>,
    /// Who wrote it.
    pub person: Option<PersonRef>,
    pub at: Option<i64>,
    /// The same in words, "9:41" or "yesterday at 9:41", where a `zone` was given.
    pub when: Option<String>,
}

/// The page of the ADE with something to open. The pages read it (ui/src/links.ts).
pub fn page(context: &Value) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    let context = context.to_string();
    let context = utf8_percent_encode(&context, NON_ALPHANUMERIC);
    format!("http://localhost:3113/#/worker/chat-client/chat-client?context={context}")
}

/// The same for a message, where only the chat reads it: in a field, and in the text it becomes.
pub fn short(message: &str) -> String {
    format!("iii://chat/{message}")
}

fn elsewhere() -> ChatError {
    ChatError::new("NOT_FOUND", "This message is not in your chat.")
}

impl Core {
    pub fn link_to_conversation(&self, id: &str) -> Res<Linked> {
        let talk = self.store.talk(id)?.filter(|t| !t.gone);
        let conversation = talk
            .and_then(|t| t.conversation)
            .ok_or_else(|| ChatError::new("NOT_FOUND", "This conversation is not in your chat."))?;
        Ok(Linked {
            link: page(&json!({ "conversation": conversation.id })),
            title: view::named(self, &conversation),
            kind: view::kind(&conversation).into(),
            conversation: conversation.id,
            message: None,
            thread: None,
            person: None,
            at: None,
            when: None,
        })
    }

    pub fn link_to_message(&self, id: &str) -> Res<Linked> {
        let message = self.store.message(id)?.filter(|m| m.change.is_none());
        let message = message.ok_or_else(elsewhere)?;
        // One that was taken back stands there only for its answers.
        if message.deleted && self.store.replies(id, &self.me)?.is_none() {
            return Err(elsewhere());
        }
        let to = self.link_to_conversation(&message.conversation);
        let to = to.map_err(|_| elsewhere())?;
        let mut context = json!({ "message": message.id });
        // The id of a direct message says who is in it to whoever tries the names.
        if to.kind != "direct" {
            context["conversation"] = json!(message.conversation);
        }
        let thread = message.thread.filter(|_| !message.also);
        if let Some(root) = &thread {
            context["thread"] = json!(root);
        }
        Ok(Linked {
            link: page(&context),
            person: Some(view::person_ref(self, &message.person)),
            at: Some(message.at),
            message: Some(message.id),
            thread,
            ..to
        })
    }
}
