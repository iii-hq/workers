//! The setting `queue.go_on_after_restart` ([`crate::config::QueueConfig`]): what a person
//! queued goes on by itself after a restart, instead of waiting for them.
//!
//! It goes on as if there had been no restart. Behind a turn that still runs nothing is
//! held. What waited in an idle chat, or behind a turn that the restart of its agent's
//! worker cut, is held for a moment ([`HeldFor::GoesOn`]): the worker may not be back yet.
//! Then the cut turn goes on, and the messages after it, as with the person's Resume
//! ([`crate::functions::resume`]).
//!
//! It is tried once. What does not work, and a turn that is cut again right after it went
//! on, waits for the person as without the setting. So does what stood still before the
//! restart, and what they had open to edit.

use std::collections::HashMap;
use std::sync::Arc;

use super::{HeldFor, hold, hold_those};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::resume::{self, End, Tried};
use crate::side_chat::voice;
use crate::stack::boxed;
use crate::state::{QueuedMessage, list_all_queued, list_queued};
use crate::types::message::AgentMessage;

/// A turn that is cut again this soon after its queue went on may be what brings the worker
/// down.
const AGAIN_WITHIN_MS: i64 = 10 * 60 * 1000;

async fn is_on(deps: &Deps) -> bool {
    deps.cfg().await.queue.go_on_after_restart
}

/// Hold `rows`, all that asked for it, when the harness starts.
pub(super) async fn hold_at_boot(
    deps: &Deps,
    rows: Vec<QueuedMessage>,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    if !is_on(deps).await {
        return hold(deps, rows, HeldFor::Restart).await;
    }
    let mut ends: HashMap<String, Option<End>> = HashMap::new();
    let mut held = Vec::new();
    for row in rows {
        let end = match ends.get(&row.session_id) {
            Some(end) => *end,
            None => {
                let end = resume::last_end(deps, &row.session_id).await;
                ends.insert(row.session_id.clone(), end);
                end
            }
        };
        match at_boot(&row, end) {
            Some(reason) => held.extend(hold(deps, vec![row], reason).await?),
            None if row.held => held.push(row),
            None => {}
        }
    }
    Ok(held)
}

/// What `row` is held for when the harness starts, in a chat whose last turn stands at
/// `end`. `None` leaves it as it is.
fn at_boot(row: &QueuedMessage, end: Option<End>) -> Option<HeldFor> {
    // Whoever had it open is gone, and it may be half changed.
    if row.held {
        return (row.held_for == Some(HeldFor::Edit)).then_some(HeldFor::Restart);
    }
    // Those are given back.
    if voice::returnable(row.voice.as_ref()) {
        return Some(HeldFor::Restart);
    }
    match end {
        Some(End::Running) => None,
        Some(End::Done) => Some(HeldFor::GoesOn),
        Some(End::Cut) | None => Some(HeldFor::Restart),
    }
}

/// The restart of its agent's worker cut the turn of `session_id` that began at
/// `started_at`: hold what waits behind it. The caller holds the session lock, and ends the
/// turn next.
pub(crate) async fn hold_behind_cut(
    deps: &Deps,
    session_id: &str,
    started_at: i64,
) -> Result<(), HarnessError> {
    let goes_on = is_on(deps).await && !cut_again(deps, session_id, started_at).await?;
    let reason = match goes_on {
        true => HeldFor::GoesOn,
        false => HeldFor::Restart,
    };
    let asked_at = deps.cancels.tick(None);
    hold_those(deps, session_id, reason, |row, now| {
        row.hold_on_restart && super::came_before(row, asked_at, now)
    })
    .await?;
    if goes_on {
        let (deps, session_id) = (deps.clone(), session_id.to_string());
        tokio::spawn(async move {
            // The turn has ended then.
            drop(deps.locks.guard(&session_id).await);
            deps.kicks.held.notify_one();
        });
    }
    Ok(())
}

async fn cut_again(deps: &Deps, session_id: &str, started_at: i64) -> Result<bool, HarnessError> {
    if AgentMessage::now_ms().saturating_sub(started_at) > AGAIN_WITHIN_MS {
        return Ok(false);
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    // A free message keeps what it was held for.
    let went_on = |row: &QueuedMessage| !row.held && row.held_for == Some(HeldFor::GoesOn);
    Ok(rows.iter().any(went_on))
}

/// For the life of the worker: once at the start, and whenever a worker's functions are
/// there or a turn was cut.
pub async fn run(deps: Arc<Deps>) {
    loop {
        pass(&deps).await;
        deps.kicks.held.notified().await;
    }
}

/// Every chat goes on whose agent is there.
pub(crate) async fn pass(deps: &Deps) {
    if !is_on(deps).await {
        return;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut rows = match list_all_queued(&deps.iii, timeout).await {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, "could not look for messages that go on after a restart");
            return;
        }
    };
    rows.retain(|row| row.held && row.held_for == Some(HeldFor::GoesOn));
    let mut sessions: Vec<String> = rows.into_iter().map(|row| row.session_id).collect();
    sessions.sort();
    sessions.dedup();
    for session_id in sessions {
        let refused = match boxed(|| resume::after_restart(deps, &session_id)).await {
            Tried::NotYet | Tried::WentOn => continue,
            Tried::Refused(error) => error,
        };
        tracing::warn!(session_id, error = ?refused, "a chat did not go on after a restart; its queue waits for the person");
        let waits = hold_those(deps, &session_id, HeldFor::Restart, |row, _| {
            row.held && row.held_for == Some(HeldFor::GoesOn)
        });
        if let Err(error) = waits.await {
            tracing::warn!(session_id, %error, "could not keep a queue for the person");
        }
    }
}
