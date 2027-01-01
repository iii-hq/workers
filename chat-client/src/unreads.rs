//! Everything a person did not read, by conversation, and the marks of how far they did.

use iii_chat_protocol::Res;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::session::Session;
use crate::view::{self, ConversationView, MessageView};

/// More conversations than this are only counted.
const CONVERSATIONS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UnreadView {
    pub conversation: ConversationView,
    /// The first ones that are new, oldest first.
    pub messages: Vec<MessageView>,
    /// How many there are after these.
    pub more: u64,
    /// The last message there is: `chat-client::unread::mark` with it marks as read what is shown here, and nothing
    /// that comes meanwhile.
    pub last: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Unreads {
    /// Where something was said last first. Of a muted one only what names the person.
    pub conversations: Vec<UnreadView>,
    /// How many conversations there are beside these.
    pub more: u32,
    /// New messages in all of them.
    pub messages: u64,
}

/// How far a person has read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Mark {
    /// By its id.
    pub conversation: String,
    /// The last message that was read, by its `seq`.
    pub seq: u64,
}

/// `only`: this conversation alone. `limit`: messages of each.
pub fn list(core: &Core, only: Option<&str>, limit: usize) -> Res<Unreads> {
    let mut all = view::conversations(core)?;
    let calls = |c: &ConversationView| if c.muted { c.mentions } else { c.unread };
    all.retain(|c| calls(c) > 0 && only.is_none_or(|id| id == c.id));
    all.sort_by_key(|c| std::cmp::Reverse(c.at));
    let mut answer = Unreads {
        messages: all.iter().map(calls).sum(),
        more: all.len().saturating_sub(CONVERSATIONS) as u32,
        ..Unreads::default()
    };
    for conversation in all.into_iter().take(CONVERSATIONS) {
        let id = conversation.id.as_str();
        let last = core.store.talk(id)?.map_or(0, |t| t.cursor);
        let (mut found, mut after) = (Vec::new(), conversation.seen);
        while found.len() < limit {
            let page = core.store.page_after(id, after, 100)?;
            let Some(end) = page.last() else {
                break;
            };
            after = end.seq;
            // What counts as new, and nothing between it.
            let new = |m: &crate::store::Message| {
                let called = !conversation.muted || view::names_me(core, &m.mentions);
                m.person != core.me && m.change.is_none() && !m.deleted && called
            };
            found.extend(page.into_iter().filter(new));
        }
        found.truncate(limit);
        answer.conversations.push(UnreadView {
            messages: view::page(core, id, found, false)?,
            more: 0,
            last,
            conversation,
        });
    }
    for it in &mut answer.conversations {
        it.more = calls(&it.conversation).saturating_sub(it.messages.len() as u64);
    }
    Ok(answer)
}

impl Session {
    /// Moves the marks, forward or back. Answers where they were, which brings them back.
    pub fn mark_all(&self, marks: &[Mark]) -> Res<Vec<Mark>> {
        let mut before = Vec::new();
        for mark in marks {
            let Some(talk) = self.core().store.talk(&mark.conversation)? else {
                continue;
            };
            let seq = mark.seq.min(talk.cursor);
            if self.mark_read(&talk.id, seq)? {
                before.push(Mark {
                    conversation: talk.id,
                    seq: talk.seen,
                });
            }
        }
        Ok(before)
    }
}
