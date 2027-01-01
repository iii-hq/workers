//! What is kept of the summaries written ahead: one slot per conversation.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::watch;

use super::idle::{Quiet, still_does};
use crate::autocompact;
use crate::clients::session::LoadedEntry;
use crate::compaction::{RECORD, Summary};
use crate::config::{CompactionConfig, IdleCompaction};
use crate::ids;
use crate::types::message::AgentMessage;
use crate::window::{MESSAGE_ORDER, MessageOrder};

/// Conversations with a slot; the oldest one goes first.
const CAPACITY: usize = 256;

/// The summaries written ahead in this process, by session id.
#[derive(Clone, Default)]
pub struct Ahead {
    slots: Arc<Mutex<Slots>>,
    /// The conversations whose summary may be written before their
    /// provider's cache ends.
    pub(super) quiet: Quiet,
}

#[derive(Default)]
struct Slots {
    by_session: HashMap<String, Kept>,
    /// Counts up with every stored slot, to tell the oldest.
    age: u64,
}

struct Kept {
    age: u64,
    slot: Slot,
    /// Closes with a summary being written, when the slot changes or goes:
    /// what its waiters watch.
    _open: Option<watch::Sender<()>>,
}

#[derive(Clone)]
pub(super) enum Slot {
    /// Being written; the channel closes when it ended, either way.
    Writing {
        id: String,
        model: String,
        /// As [`Prepared::quiet`].
        quiet: bool,
        ended: watch::Receiver<()>,
    },
    Ready(Arc<Prepared>),
    /// The last one failed or gained little: none is started below this size.
    Resting {
        until: u64,
    },
}

impl Slot {
    /// The settings still want it: one for a quiet conversation until they
    /// say `never`, for `on_return` has it written after a schedule's turn.
    pub(super) fn is_wanted(&self, compaction: &CompactionConfig) -> bool {
        let quiet = match self {
            Self::Writing { quiet, .. } => *quiet,
            Self::Ready(prepared) => prepared.quiet,
            Self::Resting { .. } => false,
        };
        compaction.writes_ahead() || (quiet && compaction.idle != IdleCompaction::Never)
    }
}

/// A summary waiting to be used.
pub(super) struct Prepared {
    /// Its compaction's id, chosen when it was started.
    pub(super) id: String,
    pub(super) summary: Summary,
    /// The model that wrote it.
    pub(super) model: String,
    /// The `compaction` record it updates.
    pub(super) record: Option<String>,
    /// The entries it covers, and the one its verbatim tail opens at.
    pub(super) covers: Vec<String>,
    /// What was in them ([`contents_of`]): an update keeps an entry's id.
    pub(super) contents: u64,
    /// The last entry there was when it was started.
    pub(super) read_to: Option<String>,
    /// The context's size when it was started.
    pub(super) size: u64,
    /// Written for a quiet conversation ([`super::idle`]), which may have gone
    /// on for long since.
    pub(super) quiet: bool,
    /// The guidance it was written with.
    pub(super) instructions: Option<String>,
}

impl Ahead {
    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn get(&self, session_id: &str) -> Option<Slot> {
        let slots = self.lock();
        slots
            .by_session
            .get(session_id)
            .map(|kept| kept.slot.clone())
    }

    pub(super) fn put(&self, session_id: &str, slot: Slot) {
        self.store(session_id, slot, None);
    }

    fn store(&self, session_id: &str, slot: Slot, open: Option<watch::Sender<()>>) {
        let mut slots = self.lock();
        slots.age += 1;
        let kept = Kept {
            age: slots.age,
            slot,
            _open: open,
        };
        slots.by_session.insert(session_id.to_string(), kept);
        if slots.by_session.len() > CAPACITY
            && let Some(oldest) = slots
                .by_session
                .iter()
                .min_by_key(|(_, kept)| kept.age)
                .map(|(id, _)| id.clone())
        {
            slots.by_session.remove(&oldest);
        }
    }

    /// A summary of the conversation waits to be used.
    pub fn is_ready(&self, session_id: &str) -> bool {
        matches!(self.get(session_id), Some(Slot::Ready(_)))
    }

    /// One is being written or waits, so that no other one is started.
    pub fn is_taken(&self, session_id: &str) -> bool {
        matches!(
            self.get(session_id),
            Some(Slot::Writing { .. } | Slot::Ready(_))
        )
    }

    /// Drop what is kept for a conversation; one still being written is
    /// thrown away when it ends.
    pub fn forget(&self, session_id: &str) {
        self.goes_on(session_id);
        self.drop_kept(session_id);
    }

    /// The conversation isn't quiet, or its last turn didn't complete: no
    /// summary for the end of its cache. What is kept stays.
    pub fn goes_on(&self, session_id: &str) {
        self.quiet.cancel(session_id);
    }

    pub(super) fn drop_kept(&self, session_id: &str) {
        self.lock().by_session.remove(session_id);
    }

    /// Claim the conversation for a new summary at a context of `size`;
    /// `None` while one is written, waits, or rests.
    pub(super) fn claim(
        &self,
        session_id: &str,
        size: u64,
        model: &str,
        quiet: bool,
    ) -> Option<Claim> {
        match self.get(session_id) {
            None => {}
            Some(Slot::Resting { until }) if size >= until => {}
            Some(_) => return None,
        }
        let id = ids::new_compaction_id();
        let (open, ended) = watch::channel(());
        let slot = Slot::Writing {
            id: id.clone(),
            model: model.to_string(),
            quiet,
            ended,
        };
        self.store(session_id, slot, Some(open));
        Some(Claim {
            ahead: self.clone(),
            session_id: session_id.to_string(),
            id,
        })
    }

    /// Take a ready summary out, so that only one caller swaps it in.
    pub(super) fn take(&self, session_id: &str, id: &str) -> bool {
        let mut slots = self.lock();
        let same = matches!(slots.by_session.get(session_id),
            Some(Kept { slot: Slot::Ready(prepared), .. }) if prepared.id == id);
        if same {
            slots.by_session.remove(session_id);
        }
        same
    }
}

/// A summary being written. Dropped without an answer (the task panicked),
/// it frees the conversation.
pub(super) struct Claim {
    ahead: Ahead,
    pub(super) session_id: String,
    pub(super) id: String,
}

impl Claim {
    fn is_current(&self) -> bool {
        matches!(self.ahead.get(&self.session_id),
            Some(Slot::Writing { id, .. }) if id == self.id)
    }

    /// Store what came of it, unless the conversation dropped it meanwhile.
    pub(super) fn end(self, slot: Slot) -> bool {
        let current = self.is_current();
        if current {
            self.ahead.put(&self.session_id, slot);
        }
        current
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if self.is_current() {
            self.ahead.drop_kept(&self.session_id);
        }
    }
}

impl Prepared {
    /// Enough of a context of `size` tokens is in it.
    pub(super) fn does_for(&self, size: u64) -> bool {
        !self.quiet || still_does(self.size, size)
    }

    /// The conversation still holds what the summary covers, and nothing
    /// compacted it since.
    pub(super) fn still_holds(&self, entries: &[LoadedEntry]) -> bool {
        let latest = latest_record(entries);
        if latest != self.record.as_deref() {
            return false;
        }
        let Some(first) = self.covers.first() else {
            return false;
        };
        let Some(start) = entries.iter().position(|entry| entry.entry_id == *first) else {
            return false;
        };
        let held = &entries[start..entries.len().min(start + self.covers.len())];
        let same = held
            .iter()
            .map(|entry| &entry.entry_id)
            .eq(self.covers.iter());
        if !same || contents_of(held) != self.contents {
            return false;
        }
        // The window is cut in the order the model saw. A message this one
        // covers, its tail's first one included, that moved behind a reply
        // meanwhile would take that reply out of the window.
        let read_to = self.read_to.as_deref();
        let later = entries
            .iter()
            .position(|entry| Some(entry.entry_id.as_str()) == read_to)
            .map_or(start, |at| at + 1);
        let later = &entries[later..];
        // Without a tail the window opens at the first one that came after.
        let opens_at = match self.summary.tail_start_entry_id {
            Some(_) => None,
            None => later.iter().find(|entry| entry.message.is_some()),
        };
        let moved = |order: MessageOrder| {
            let mut moved = order.moved.iter();
            moved.any(|id| {
                self.covers.contains(id) || opens_at.is_some_and(|entry| entry.entry_id == *id)
            })
        };
        !later.iter().filter_map(order_of).any(moved)
    }

    /// Swapped in, it brings a context of `next` tokens below `due`, by at
    /// least the 10 % an automatic compaction has to gain.
    pub(super) fn makes_room(&self, next: u64, due: u64) -> bool {
        let after = next
            .saturating_sub(self.summary.tokens_before)
            .saturating_add(self.summary.text.len() as u64 / 4);
        after < due && autocompact::gained_enough(next, after)
    }
}

/// A hash of what `entries` say to the model.
pub(super) fn contents_of(entries: &[LoadedEntry]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for message in entries.iter().filter_map(|entry| entry.message.as_ref()) {
        let content = match message {
            AgentMessage::User(message) => &message.content,
            AgentMessage::Assistant(message) => &message.content,
            AgentMessage::FunctionResult(message) => &message.content,
            AgentMessage::Custom(_) => continue,
        };
        serde_json::to_string(content)
            .unwrap_or_default()
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// The messages an entry moved behind a reply, if it is such an entry.
pub(super) fn order_of(entry: &LoadedEntry) -> Option<MessageOrder> {
    let custom = entry.custom.as_ref()?;
    (custom.custom_type == MESSAGE_ORDER).then(|| MessageOrder::from_data(&custom.data))?
}

pub(super) fn latest_record(entries: &[LoadedEntry]) -> Option<&str> {
    let is_record = |entry: &&LoadedEntry| {
        let custom = entry.custom.as_ref();
        custom.is_some_and(|custom| custom.custom_type == RECORD)
    };
    entries
        .iter()
        .rfind(is_record)
        .map(|entry| entry.entry_id.as_str())
}

/// No new summary before the context grew by another 10 %.
pub(super) fn rest_after(size: u64, due: u64) -> Slot {
    Slot::Resting {
        until: size + due / 10,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_conversation_goes_when_there_are_too_many() {
        let ahead = Ahead::default();
        for n in 0..=CAPACITY {
            ahead.put(&format!("s{n}"), Slot::Resting { until: 0 });
        }
        assert!(ahead.get("s0").is_none());
        assert!(ahead.get("s1").is_some());
        assert_eq!(ahead.lock().by_session.len(), CAPACITY);
    }
}
