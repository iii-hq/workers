//! A long conversation that goes quiet has its summary written while its
//! provider still has it cached, when [`super::super::before_expiry`] says so.
//!
//! Nothing is compacted then. The summary waits as any other written ahead:
//! who returns after the cache ended compacts with it at once
//! (`options.compact_first`) or keeps the conversation whole, and who returns
//! before goes on with all of it. Started only with the conversation's own
//! request, to be read from the cache. When the model doesn't keep to it, or
//! an older context-manager doesn't know it, the summary costs what one
//! written on the return would.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::slots::Slot;
use super::{Start, write};
use crate::compaction::before_expiry::is_due;
use crate::context_snapshot::ContextSnapshotV1;
use crate::deps::Deps;
use crate::timer::OneShots;
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnRecord, TurnStatus};

/// Started this long before the cache ends: the request has to be with the
/// provider by then.
pub(in crate::compaction) const LEAD_MS: i64 = 2 * 60_000;
/// Conversations at once, each with its last request in memory; further ones
/// do without.
const CAPACITY: usize = 32;
/// Larger requests (many pictures) don't wait in memory.
const MAX_WAITING_BYTES: usize = 4 * 1024 * 1024;

/// The last requests of long conversations: kept while their turn runs, then
/// by the timer that is set when it ends.
#[derive(Clone, Default)]
pub(super) struct Quiet {
    last: Arc<Mutex<HashMap<String, Last>>>,
    timers: OneShots,
}

struct Last {
    start: Start,
    /// When the provider's cache of the request ends.
    ends: i64,
}

impl Quiet {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Last>> {
        self.last.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Somebody goes on, or the conversation is no longer what it was.
    pub(super) fn cancel(&self, session_id: &str) {
        self.timers.cancel(session_id);
        self.lock().remove(session_id);
    }

    /// A step's reply is stored: its request is the conversation's last one
    /// until the next step.
    pub(super) fn keep(&self, snapshot: &ContextSnapshotV1, start: Start) {
        let session_id = &snapshot.session_id;
        self.cancel(session_id);
        // Absent below 200,000 tokens, and where nobody knows how long it lasts.
        let Some(ends) = snapshot.cache_expires_at_ms else {
            return;
        };
        let request = start.chat_request.as_ref();
        if request.is_none_or(|request| request.bytes() > MAX_WAITING_BYTES) {
            return;
        }
        let start = Start {
            quiet: true,
            ..start
        };
        let mut last = self.lock();
        if last.len() + self.timers.len() < CAPACITY {
            last.insert(session_id.clone(), Last { start, ends });
        }
    }
}

/// `record`'s turn completed and nothing follows it: write the summary when
/// nobody went on by then. In memory only, as the summary is.
pub fn turn_ended(deps: &Deps, record: &TurnRecord) {
    let quiet = &deps.ahead.quiet;
    let session_id = record.session_id.clone();
    let Some(Last { start, ends }) = quiet.lock().remove(&session_id) else {
        return;
    };
    if start.turn_id != record.turn_id {
        return;
    }
    let answered = AgentMessage::now_ms();
    let deps = deps.clone();
    quiet
        .timers
        .arm(session_id.clone(), ends - LEAD_MS, async move {
            if AgentMessage::now_ms() < ends
                && is_quiet(&deps, &session_id, &start.turn_id, answered, ends).await
            {
                write_now(&deps, &session_id, start).await;
            }
        });
}

/// It is due ([`is_due`]), and `turn_id` completed and was the last one.
async fn is_quiet(deps: &Deps, session_id: &str, turn_id: &str, answered: i64, ends: i64) -> bool {
    if deps.compactions.is_running(session_id)
        || !is_due(deps, session_id, turn_id, answered, ends).await
    {
        return false;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    matches!(turn, Ok(Some(turn))
        if turn.turn_id == turn_id && turn.status == TurnStatus::Completed)
}

async fn write_now(deps: &Deps, session_id: &str, start: Start) {
    let model = start.request.model.clone();
    if let Some(Slot::Ready(kept)) = deps.ahead.get(session_id) {
        let entries = deps.session().await.messages(session_id, true).await;
        if kept.model == model
            && still_does(kept.size, start.size)
            && entries.is_ok_and(|entries| kept.still_holds(&entries))
        {
            return;
        }
        deps.ahead.drop_kept(session_id);
    }
    let Some(claim) = deps.ahead.claim(session_id, start.size, &model, true) else {
        return;
    };
    tracing::info!(
        session_id,
        size = start.size,
        "a summary is written before the cache ends"
    );
    write(deps, claim, start).await;
}

/// A summary written at a context of `then` tokens still does for one of
/// `size`: a new one would shorten it by little more.
pub(super) fn still_does(then: u64, size: u64) -> bool {
    then >= size / 10 * 8
}

#[cfg(test)]
mod tests {
    use super::still_does;

    #[test]
    fn a_summary_is_written_again_once_a_fifth_is_not_in_it() {
        assert!(still_does(200_000, 210_000));
        assert!(still_does(200_000, 250_000));
        assert!(!still_does(200_000, 260_000));
    }
}
