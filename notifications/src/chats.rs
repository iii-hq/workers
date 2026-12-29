//! What the settings need to know of a chat: the main chat it belongs to, its
//! project, and who runs it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};

/// It is known quickly or not at all: nobody waits long for a notification.
const ASK: Duration = Duration::from_secs(2);
/// Sub-agents under sub-agents.
const DEEPEST: usize = 8;

/// Chats that were looked up, kept for when nobody answers.
const MOST_KNOWN: usize = 1_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chat {
    /// The chat a person has in their list; itself, if it is one.
    pub main: String,
    pub project: Option<String>,
    /// iii's own agent answers in it. `false` too when nobody could say.
    pub is_iii: bool,
    /// An agent started it, and no person speaks in it.
    pub is_sub_agent: bool,
}

pub struct Chats {
    bus: Arc<dyn Bus>,
    known: Mutex<HashMap<String, Chat>>,
}

impl Chats {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            bus,
            known: Mutex::default(),
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<String, Chat>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Of a chat nobody can say anything of, only its id is known: its own
    /// settings hold, and those for everything. When session-manager does not
    /// answer, it is as it was the last time.
    pub async fn look_up(&self, id: &str) -> Chat {
        match self.ask(id).await {
            Ok(chat) => {
                let mut known = self.known();
                if known.len() >= MOST_KNOWN {
                    known.clear();
                }
                known.insert(id.to_string(), chat.clone());
                chat
            }
            Err(error) => {
                tracing::debug!(%error, "a chat could not be looked up");
                let known = self.known().get(id).cloned();
                known.unwrap_or_else(|| Chat {
                    main: id.to_string(),
                    ..Chat::default()
                })
            }
        }
    }

    pub fn forget(&self, id: &str) {
        self.known().remove(id);
    }

    async fn ask(&self, id: &str) -> Result<Chat, Error> {
        let mut chat = Chat {
            main: id.to_string(),
            ..Chat::default()
        };
        for depth in 0..DEEPEST {
            let ask = Outgoing::new("session::get", json!({ "session_id": chat.main }), ASK);
            let answer = self.bus.call(ask).await;
            let meta = match answer {
                Ok(answer) => answer["meta"].clone(),
                // The one above was deleted.
                Err(Error::Remote { .. }) if depth > 0 => break,
                Err(error) => return Err(error),
            };
            let text = |value: &Value| {
                let text = value.as_str().filter(|text| !text.is_empty());
                text.map(str::to_string)
            };
            let of = &meta["metadata"];
            let parent = text(&of["parent_session_id"]);
            if depth == 0 {
                // Chats of before there was a `harness` say it here.
                let harness = text(&meta["harness"]).or_else(|| text(&of["agent"]));
                let is_iii = harness.is_none_or(|harness| harness == "iii");
                chat.is_iii = meta.is_object() && is_iii;
                chat.is_sub_agent = parent.is_some();
            }
            // "none" is the person's choice of no project.
            chat.project = text(&of["project_id"]).filter(|project| project != "none");
            match text(&of["side_chat_of"]).or(parent) {
                Some(parent) if parent != chat.main => chat.main = parent,
                _ => break,
            }
        }
        Ok(chat)
    }
}
