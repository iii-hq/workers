//! `compaction.idle: "before_cache_expires"`: a long conversation that goes
//! quiet has its summary written while its provider still has it cached.
//!
//! Nothing is compacted then. The summary waits as any other written ahead:
//! who returns after the cache ended compacts with it at once
//! (`options.compact_first`) or keeps the conversation whole, and who returns
//! before finds it as it was. Started only with the conversation's own
//! request, to be read from the cache. When the model doesn't keep to it, or
//! an older context-manager doesn't know it, the summary costs what one
//! written on the return would.

use super::slots::Slot;
use super::{Start, write};
use crate::config::IdleCompaction;
use crate::context_snapshot::ContextSnapshotV1;
use crate::deps::Deps;
use crate::types::message::AgentMessage;

/// Started this long before the cache ends: the request has to be with the
/// provider by then.
const LEAD_MS: i64 = 2 * 60_000;
/// Conversations that wait for it at once, each with its last request in
/// memory; further ones do without.
const CAPACITY: usize = 32;
/// Larger requests (many pictures) don't wait in memory.
const MAX_WAITING_BYTES: usize = 4 * 1024 * 1024;

/// The conversation's last reply is stored: write the summary when nobody
/// went on by then. In memory only, as the summary is.
pub(super) fn arm(deps: &Deps, snapshot: &ContextSnapshotV1, mut start: Start) {
    // Absent below 200,000 tokens, and where nobody knows how long it lasts.
    let Some(ends) = snapshot.cache_expires_at_ms else {
        return;
    };
    let session_id = snapshot.session_id.clone();
    let timers = &deps.ahead.cache_ends;
    let full = timers.len() >= CAPACITY && !timers.is_armed(&session_id);
    start.chat_request = start
        .chat_request
        .take()
        .filter(|request| request.bytes() <= MAX_WAITING_BYTES);
    if start.chat_request.is_none() || full {
        timers.cancel(&session_id);
        return;
    }
    start.only_inside = true;
    let deps = deps.clone();
    timers.arm(session_id.clone(), ends - LEAD_MS, async move {
        if AgentMessage::now_ms() < ends && is_quiet(&deps, &session_id, &start.turn_id).await {
            write_now(&deps, &session_id, start).await;
        }
    });
}

/// The setting is still on, and `turn_id` is over and was the last one.
async fn is_quiet(deps: &Deps, session_id: &str, turn_id: &str) -> bool {
    let cfg = deps.cfg().await;
    if cfg.compaction.idle != IdleCompaction::BeforeCacheExpires
        || deps.compactions.is_running(session_id)
    {
        return false;
    }
    let timeout = cfg.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    matches!(turn, Ok(Some(turn)) if turn.turn_id == turn_id && turn.status.is_terminal())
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
    let Some(claim) = deps.ahead.claim(session_id, start.size, &model) else {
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
fn still_does(then: u64, size: u64) -> bool {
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
