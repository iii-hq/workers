//! What was begun and not sent, on every machine of the person.
//!
//! Only the text: files stay where they were chosen. Each change is an entry on the server, so whoever calls this does
//! it when the person pauses, and not with every key.

use iii_chat_protocol::Res;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::personal::{DRAFT, Draft};
use crate::session::Session;
use crate::view::{self, Place};

/// So many are listed, the last written first. Nobody has that many; whoever does sees the others once these are gone.
const LISTED: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DraftView {
    #[serde(flatten)]
    pub place: Place,
    pub text: String,
    /// When it was written, in milliseconds.
    pub at: i64,
    /// The person is not in this conversation any more: the words are theirs still, to copy or to delete.
    #[serde(default)]
    pub gone: bool,
}

fn key(conversation: &str, thread: Option<&str>) -> String {
    match thread {
        Some(thread) => format!("{DRAFT}{conversation}:{thread}"),
        None => format!("{DRAFT}{conversation}"),
    }
}

/// The last written first, also those of a conversation that this person was taken out of.
pub fn list(core: &Core) -> Res<Vec<DraftView>> {
    let mut drafts = Vec::new();
    for (key, draft) in core.store.personals_as::<Draft>(DRAFT)? {
        let (conversation, thread) = match key.split_once(':') {
            Some((conversation, thread)) => (conversation, Some(thread)),
            None => (key.as_str(), None),
        };
        let gone = core.store.talk(conversation)?.is_none_or(|talk| talk.gone);
        if let Some(place) = view::place(core, conversation, thread)? {
            drafts.push(DraftView {
                place,
                text: draft.text,
                at: draft.at,
                gone,
            });
        }
    }
    drafts.sort_by_key(|draft| std::cmp::Reverse(draft.at));
    drafts.truncate(LISTED);
    Ok(drafts)
}

impl Session {
    /// Takes away what was begun, as far as it is `text`, which goes out now: what was kept while it was written may be
    /// only its beginning. Other words are of another page or machine, which has them in its field.
    pub fn draft_went(&self, conversation: &str, thread: Option<&str>, text: &str) -> Res<()> {
        let key = key(conversation, thread);
        let kept: Option<Draft> = self.core().store.personal_as(&key)?;
        match kept {
            Some(draft) if text.trim().starts_with(draft.text.trim()) => {
                self.personal().set(&key, None)
            }
            _ => Ok(()),
        }
    }

    /// What is kept there.
    pub fn draft(&self, conversation: &str, thread: Option<&str>) -> Res<String> {
        let kept: Option<Draft> = self.core().store.personal_as(&key(conversation, thread))?;
        Ok(kept.map(|draft| draft.text).unwrap_or_default())
    }

    /// Keeps what was begun; nothing written, nothing kept.
    pub fn set_draft(&self, conversation: &str, thread: Option<&str>, text: &str) -> Res<()> {
        let key = key(conversation, thread);
        if text.trim().is_empty() {
            return self.personal().set(&key, None);
        }
        let before: Option<Draft> = self.core().store.personal_as(&key)?;
        if before.is_some_and(|draft| draft.text == text) {
            return Ok(());
        }
        let draft = Draft {
            text: text.to_owned(),
            at: self.now(),
        };
        self.personal().put(&key, &draft)
    }
}
