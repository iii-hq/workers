//! Words that wait for the person: what an agent wrote for them to send.
//!
//! An agent sends nothing here. It puts its words down with `chat-client::held::offer`, and they stay on this machine
//! until the person sends them, changes them or drops them. They go too when the message they answer is deleted.

use std::sync::Arc;

use iii_chat_protocol::entry::{Content, MAX_TEXT};
use iii_chat_protocol::{ChatError, Res};
use rusqlite::params;
use schemars::JsonSchema;
use serde::Serialize;

use crate::entries::Touched;
use crate::previews::Saying;
use crate::session::{Note, Session, new_id};
use crate::store::Store;

/// Who wrote them, when no agent was chosen by name.
pub const YOUR_AGENT: &str = "Your agent";
/// So many may wait in one place. An agent that goes on and on does not bury what the person has to read.
const WAITING: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Held {
    pub id: String,
    pub conversation: String,
    /// The message it answers in a thread.
    pub thread: Option<String>,
    pub text: String,
    /// "Your agent", or the name of the agent.
    pub by: String,
    /// When it was written, in milliseconds.
    pub at: i64,
}

/// The message that a chat of the harness was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    pub conversation: String,
    pub message: String,
    /// The name of the agent.
    pub agent: String,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Held> {
    Ok(Held {
        id: r.get(0)?,
        conversation: r.get(1)?,
        thread: r.get(2)?,
        text: r.get(3)?,
        by: r.get(4)?,
        at: r.get(5)?,
    })
}

impl Store {
    /// What waits in a conversation, or in one of its threads. The first one written is first.
    pub fn offers(&self, conversation: &str, thread: Option<&str>) -> Res<Vec<Held>> {
        self.rows(
            "SELECT id, conversation, thread, text, by, at FROM offers
             WHERE conversation = ?1 AND thread IS ?2 ORDER BY at, id",
            params![conversation, thread],
            row,
        )
    }

    pub fn offer(&self, id: &str) -> Res<Option<Held>> {
        let mut found = self.rows(
            "SELECT id, conversation, thread, text, by, at FROM offers WHERE id = ?1",
            [id],
            row,
        )?;
        Ok(found.pop())
    }

    fn add_offer(&self, held: &Held, message: Option<&str>) -> Res<()> {
        self.run(
            "INSERT INTO offers (id, conversation, thread, message, text, by, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                held.id,
                held.conversation,
                held.thread,
                message,
                held.text,
                held.by,
                held.at
            ],
        )
        .map(drop)
    }

    fn drop_offer(&self, id: &str) -> Res<bool> {
        self.run("DELETE FROM offers WHERE id = ?1", [id])
            .map(|n| n > 0)
    }

    /// Takes away what answers a message that is gone. Answers where that was. The chat that was given it stays known: it
    /// has read the message, and offers nothing any more.
    pub(crate) fn drop_answers(&self, message: &str) -> Res<Vec<(String, Option<String>)>> {
        self.rows(
            "DELETE FROM offers WHERE thread = ?1 OR message = ?1 RETURNING conversation, thread",
            [message],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    pub fn given_to(&self, session: &str) -> Res<Option<Given>> {
        let mut found = self.rows(
            "SELECT conversation, message, agent FROM given WHERE session = ?1",
            [session],
            |r| {
                Ok(Given {
                    conversation: r.get(0)?,
                    message: r.get(1)?,
                    agent: r.get(2)?,
                })
            },
        )?;
        Ok(found.pop())
    }
}

impl Session {
    /// Remembers which message a chat of the harness is given, before it is, and for good: the chat may go on whenever
    /// somebody writes in it, and could offer its words anywhere if this was forgotten.
    pub fn gives(&self, session: &str, given: &Given) -> Res<()> {
        self.core()
            .store
            .run(
                "INSERT OR REPLACE INTO given (session, conversation, message, agent, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    session,
                    given.conversation,
                    given.message,
                    given.agent,
                    self.now()
                ],
            )
            .map(drop)
    }

    /// The chat did not begin.
    pub fn did_not_give(&self, session: &str) -> Res<()> {
        self.core()
            .store
            .run("DELETE FROM given WHERE session = ?1", [session])
            .map(drop)
    }

    /// Puts words before the person. `session`: the chat of the harness they come from, if any.
    pub fn offer(
        &self,
        conversation: &str,
        thread: Option<String>,
        text: &str,
        session: Option<&str>,
    ) -> Res<Held> {
        self.may_write(conversation)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(ChatError::invalid("Write what the person may send."));
        }
        if text.chars().count() > MAX_TEXT {
            return Err(ChatError::invalid(
                "A message has at most 12000 characters.",
            ));
        }
        let held = {
            let core = self.core();
            let given = session
                .map(|session| core.store.given_to(session))
                .transpose()?;
            let given = given.flatten();
            // It has read this conversation, and its words are for nobody else.
            if given
                .as_ref()
                .is_some_and(|g| g.conversation != conversation)
            {
                return Err(ChatError::new(
                    "NOT_ALLOWED",
                    "This chat was given a message of another conversation. Offer the answer there.",
                ));
            }
            if let Some(given) = &given
                && core
                    .store
                    .message(&given.message)?
                    .is_none_or(|m| m.deleted)
            {
                return Err(ChatError::new(
                    "NOT_FOUND",
                    "The message this chat was given was deleted. Nothing answers it any more.",
                ));
            }
            if let Some(root) = &thread {
                let there = core.store.message(root)?;
                if there.is_none_or(|m| m.deleted || m.conversation != conversation) {
                    return Err(ChatError::new(
                        "NOT_FOUND",
                        "There is no such message in this conversation.",
                    ));
                }
            }
            if core.store.offers(conversation, thread.as_deref())?.len() >= WAITING {
                return Err(ChatError::new(
                    "TOO_MANY",
                    "The person has not read what waits here yet.",
                ));
            }
            let held = Held {
                id: new_id(),
                conversation: conversation.to_owned(),
                thread,
                text: text.to_owned(),
                by: given
                    .as_ref()
                    .map_or_else(|| YOUR_AGENT.into(), |g| g.agent.clone()),
                at: self.now(),
            };
            core.store
                .add_offer(&held, given.as_ref().map(|g| g.message.as_str()))?;
            held
        };
        self.say_held(&held);
        Ok(held)
    }

    /// Queues what waited as the person's own message, with other words when there are some. The message has the id of
    /// what waited, so it is one however often this is called.
    pub fn send_offer(self: &Arc<Self>, held: &Held, words: Option<&str>) -> Res<Saying<'_>> {
        let words = words.unwrap_or(&held.text);
        let text = self.content(words, held.thread.clone(), Vec::new(), false);
        let content = Content::Text(text);
        let saying = self.begin(Some(held.id.clone()), &held.conversation, content)?;
        self.drop_offer(held)?;
        Ok(saying)
    }

    /// The conversation of what was sent before under this id, on its way or there.
    pub fn sent_to(&self, id: &str) -> Res<Option<String>> {
        let core = self.core();
        if let Some(message) = core.store.message(id)? {
            return Ok(Some(message.conversation));
        }
        let waits = core.store.outbox()?.into_iter().find(|out| out.id == id);
        Ok(waits.map(|out| out.conversation))
    }

    /// The words are sent, or not wanted.
    pub fn drop_offer(&self, held: &Held) -> Res<()> {
        if self.core().store.drop_offer(&held.id)? {
            self.say_held(held);
        }
        Ok(())
    }

    fn say_held(&self, held: &Held) {
        self.note(Note::Held {
            conversation: held.conversation.clone(),
            thread: held.thread.clone(),
        });
    }

    pub(crate) fn say_answers_gone(&self, touched: &mut [Touched]) {
        for (conversation, thread) in touched.iter_mut().flat_map(|t| std::mem::take(&mut t.held)) {
            self.note(Note::Held {
                conversation,
                thread,
            });
        }
    }
}
