//! The end of a turn when the next message in the queue has a turn of its own
//! ([`crate::stands_alone`]). The turn is stored with [`TurnRecord::queue_next`], so the
//! queue goes on after a crash as well.

use super::*;
use crate::stands_alone::Began;

/// Whether the ending turn `record` is followed by a message with a turn of its own. An
/// unreadable queue answers no: it waits for the end of the next turn.
pub(super) async fn follows(deps: &Deps, record: &TurnRecord) -> bool {
    match crate::stands_alone::is_next(deps, &record.session_id).await {
        Ok(next) => next,
        Err(error) => {
            tracing::warn!(session_id = %record.session_id, %error, "could not read the queue behind an ended turn");
            false
        }
    }
}

/// Goes on with the queue behind the finished turn `record`: each message that stands
/// alone does its part, and the first ordinary one gets a turn with what follows it. The
/// caller holds the session lock and has stored `record`, hydrated here. While the
/// conversation is being compacted it waits, and is called again after that.
pub(super) fn go_on<'a>(
    deps: &'a Deps,
    record: &'a mut TurnRecord,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let session = deps.session().await;
        let mut tried: Option<crate::state::QueuedMessage> = None;
        if record.queue_next && deps.compactions.holds_the_queue(&record.session_id) {
            return wait_for_compaction(deps, record, timeout).await;
        }
        record.compacting = None;
        loop {
            let rows = crate::stands_alone::list_due(deps, &record.session_id).await?;
            let next = rows.into_iter().next();
            // The same row again: it can't be delivered, and stays for the next turn.
            let Some(row) = next.filter(|row| tried.as_ref() != Some(row)) else {
                if !record.queue_next {
                    return over(deps, record, timeout).await;
                }
                // Stored first, then looked at once more: a send that came meanwhile left its
                // message to this turn while the mark stood. A crash from here on only
                // leaves its end to tell.
                record.queue_next = false;
                record.continues = false;
                record.owes_completion = !record.exchange_finished;
                crate::state::put_turn(&deps.iii, record, timeout).await?;
                continue;
            };
            if crate::stands_alone::has_own_turn(&row) {
                let began = crate::stands_alone::begin(deps, None, &row).await?;
                // The fresh session changed the stored turn.
                match crate::state::get_turn(&deps.iii, &record.session_id, timeout).await? {
                    Some(stored) if stored.turn_id == record.turn_id => {
                        *record = stored;
                        record.compacting = None;
                    }
                    _ => return Ok(()),
                }
                // Let go after a Stop: so is what follows, and that Stop is not about it.
                let written = row
                    .written_at
                    .filter(|_| began != Began::Held)
                    .max(record.written_at);
                if !record.queue_next || written > record.written_at {
                    record.written_at = written;
                    record.queue_next = true;
                    record.continues = true;
                    record.owes_completion = false;
                    crate::state::put_turn(&deps.iii, record, timeout).await?;
                }
                if began == Began::Compacting {
                    return wait_for_compaction(deps, record, timeout).await;
                }
            } else {
                // Before anything is written: from here on a crash leaves an ordinary turn to
                // seed, which reads the queue itself.
                record.queue_next = false;
                record.continues = true;
                record.owes_completion = false;
                record.exchange_finished = false;
                record.options.carry_on = row.carry_on;
                record.options.news = false;
                if let Some(picks) = &row.picks {
                    picks.apply(&mut record.options);
                }
                crate::state::put_turn(&deps.iii, record, timeout).await?;
                if drain_queued_best_effort(deps, &session, record, None, Sweep::OwnTurn).await {
                    return reseed_after_finalize_drain(deps, record).await;
                }
            }
            tried = Some(row);
        }
    })
}

/// The queue goes on when the compaction that runs is over: that calls
/// [`go_on_after_compaction`].
fn wait_for_compaction<'a>(
    deps: &'a Deps,
    record: &'a mut TurnRecord,
    timeout_ms: u64,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        // Whatever keeps that call from coming, or makes it fail, the orphan redrive looks again.
        crate::inflight::suspect_unenqueued(&record.session_id, &record.turn_id, record.step);
        record.compacting = Some(crate::compaction::STATUS_REASON.to_string());
        crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
        // One that began beside the turn left the status to it.
        crate::session_status::write_phase(deps, record, crate::compaction::STATUS_REASON).await;
        Ok(())
    })
}

/// The compaction the queue of `session_id` waited for is over. The caller holds the
/// session lock. Nothing happens when a Stop took back what was to follow.
pub(crate) fn go_on_after_compaction<'a>(
    deps: &'a Deps,
    session_id: &'a str,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        let timeout = deps.cfg().await.session_timeout_ms;
        let Some(mut last) = crate::state::get_turn(&deps.iii, session_id, timeout).await? else {
            return Ok(());
        };
        if !(last.status.is_terminal() && last.continues && last.queue_next) {
            return Ok(());
        }
        // The size the conversation has now, for the end that is told and for the next turn.
        match crate::context_snapshot::get(&deps.iii, session_id, timeout).await {
            Ok(stored) => {
                let known = last.context_snapshot.take();
                last.context_snapshot = crate::context_snapshot::newest(known, stored);
            }
            Err(error) => {
                tracing::warn!(session_id, %error, "the compacted size could not be read back");
            }
        }
        let gone_on = go_on(deps, &mut last).await;
        if gone_on.is_err() {
            crate::inflight::suspect_unenqueued(session_id, &last.turn_id, last.step);
        }
        gone_on
    })
}

/// Nothing follows after all. A turn whose end was told already keeps it.
async fn over(deps: &Deps, record: &mut TurnRecord, timeout_ms: u64) -> Result<(), HarnessError> {
    if record.exchange_finished {
        record.continues = false;
        crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
    } else {
        settle_unreseeded(deps, record, timeout_ms).await?;
    }
    // A compaction may have shown the chat at work.
    crate::session_status::project(&deps.session().await, record).await;
    Ok(())
}

/// The queue of an idle session goes on, with whatever is next. `asked_now`: a person asked
/// for that, so whose message ever is next, somebody is there for its answer. The caller
/// holds the session lock. Nothing happens when a turn runs or nothing is due.
pub(crate) async fn start_waiting(
    deps: &Deps,
    session_id: &str,
    asked_now: bool,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(mut last) = crate::state::get_turn(&deps.iii, session_id, timeout).await? else {
        return Ok(());
    };
    // Not a mark that a restart left of an automatic one: `go_on` drops that.
    if last.compacting.is_some() && last.continues && last.queue_next {
        // The harness that compacted died before it went on. While it lives, this waits.
        return go_on_after_compaction(deps, session_id).await;
    }
    let over = last.status.is_terminal() && !last.continues;
    if !over
        || crate::stands_alone::list_due(deps, session_id)
            .await?
            .is_empty()
    {
        return Ok(());
    }
    last.continues = true;
    last.queue_next = true;
    last.asked_now = asked_now;
    last.updated_at = AgentMessage::now_ms();
    crate::state::put_turn(&deps.iii, &last, timeout).await?;
    crate::inflight::suspect_unenqueued(session_id, &last.turn_id, last.step);
    go_on(deps, &mut last).await
}
