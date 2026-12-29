//! A step's own request, kept for the summary of its conversation: asked for
//! inside it, the provider reads the conversation from its cache.

use serde_json::{Value, json};

use super::limits::limits;
use crate::autocompact::IDLE_MIN_TOKENS;
use crate::clients::router::ChatParams;
use crate::clients::session::LoadedEntry;
use crate::contract::OutputStrategy;
use crate::deps::Deps;
use crate::types::message::AssistantMessage;
use crate::types::turn::TurnRecord;

/// One message to a worker holds 64 MiB, and `context::compact` gets the
/// conversation's messages as well.
const MAX_BYTES: usize = 24 * 1024 * 1024;

pub struct StepRequest {
    pub(super) request: Value,
    /// The last entry it was built from.
    read_to: Option<String>,
    /// The entry of the reply that was added to it.
    reply: Option<String>,
}

impl StepRequest {
    pub fn new(request: Value, read_to: Option<String>) -> Self {
        Self {
            request,
            read_to,
            reply: None,
        }
    }

    /// Before a step's request goes out. `None` when no summary can start
    /// after this step (judged generously: the size is still an estimate),
    /// and for an output contract, whose format or `submit_result` would get
    /// in the way of a summary.
    pub async fn keep(
        deps: &Deps,
        record: &TurnRecord,
        strategy: &OutputStrategy,
        params: &ChatParams,
        read_to: Option<&str>,
    ) -> Option<Self> {
        let compaction = &deps.cfg().await.compaction;
        let scheduled = deps
            .before_expiry
            .by_a_schedule(&record.session_id, &record.turn_id);
        let idle = compaction.before_cache_ends(scheduled);
        // A conversation that goes quiet may need a newer one than it has.
        if !(compaction.background || idle)
            || !matches!(strategy, OutputStrategy::Text)
            || (!idle && deps.ahead.is_taken(&record.session_id))
        {
            return None;
        }
        let snapshot = record.context_snapshot.as_ref()?;
        let setting = record.autocompact.as_ref().and_then(|s| s.setting_tokens);
        let due = limits(setting, snapshot.usable).due;
        let from = match idle {
            true => due.min(IDLE_MIN_TOKENS),
            false => due,
        };
        (snapshot.total >= from / 3)
            .then(|| Self::new(params.cached_part(), read_to.map(str::to_string)))
    }

    /// `None` when it is too large to go along with the messages.
    pub(super) fn fitting(self) -> Option<Self> {
        (self.bytes() <= MAX_BYTES).then_some(self)
    }

    pub(super) fn bytes(&self) -> usize {
        serde_json::to_vec(&self.request).map_or(usize::MAX, |json| json.len())
    }

    pub(super) fn into_request(self) -> Value {
        self.request
    }

    /// With its reply, stored as `entry`. Not for a reply that calls
    /// functions: it waits for their results.
    pub fn answered(mut self, entry: String, reply: &AssistantMessage) -> Self {
        if let Some(messages) = self.request["messages"].as_array_mut() {
            messages.push(json!(reply));
            self.reply = Some(entry);
        }
        self
    }

    /// Cut `entries` after the last one the request holds: what came since
    /// (a message, the results of the reply's calls) must stay word for word,
    /// since the summary asked for in it says nothing about them. False when
    /// the conversation no longer has what the request was built from.
    pub(super) fn cut(&self, entries: &mut Vec<LoadedEntry>) -> bool {
        let at = |id: &Option<String>| {
            let id = id.as_ref()?;
            entries.iter().position(|entry| entry.entry_id == *id)
        };
        let Some(read_to) = at(&self.read_to) else {
            return false;
        };
        let reply = at(&self.reply).filter(|reply| {
            let between = entries.get(read_to + 1..*reply).unwrap_or_default();
            between.iter().all(|entry| entry.message.is_none())
        });
        // What the step itself noted before its reply is in the request: a new
        // order of the messages, notices, a compaction while assembling.
        let own = || {
            let after = entries[read_to + 1..].iter();
            read_to + after.take_while(|entry| entry.message.is_none()).count()
        };
        let end = reply.unwrap_or_else(own);
        entries.truncate(end + 1);
        true
    }
}
