//! What waits in the queue of a chat that stands at its usage limit, or waits for a
//! provider that is away or a sign-in ([`HeldFor::Limit`] too).
//!
//! While the chat waits, its queue is held for the limit ([`HeldFor::Limit`]),
//! so nothing of it is started into the same limit. An answer that gets
//! through lets it go. When the wait ends any other way, it stays held as
//! after a Stop, and the person says when it goes on.
//!
//! The record is always written first and the queue follows. Whoever holds a
//! message looks at the record once more afterwards, so of a press and a
//! message that come together, one sees the other.
//!
//! What a send calls here hands out its own box, as in [`crate::held_queue`].

use std::collections::HashSet;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::{AskedBy, Wait, WaitState, control, store};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::held_queue::{self, HeldFor};
use crate::state::QueuedMessage;
use crate::types::turn::TurnStatus;

/// A turn ended and left the chat's record as `wait`. `waited`: the chat waited
/// until then. `got_through`: the turn has an answer. Says whether it waits now.
pub(super) async fn after_turn(
    deps: &Deps,
    session_id: &str,
    wait: Option<&Wait>,
    waited: bool,
    got_through: bool,
) -> bool {
    match wait.map(|wait| wait.shown.state) {
        None if got_through => {
            let released = held_queue::release_after_limit(deps, session_id).await;
            if released.is_err() {
                // Held for a limit that is over, nothing would start them: they get a Resume.
                pause(deps, session_id).await;
            }
            warn(session_id, released);
            false
        }
        // What came during the last try is paused with the rest, not started
        // ahead of it.
        state if waited || state == Some(WaitState::Waiting) => {
            let waits = hold(deps, session_id).await;
            if !waits {
                give_up(deps, session_id).await;
            }
            waits
        }
        _ => {
            pause(deps, session_id).await;
            false
        }
    }
}

/// Hold what waits behind the limit. Says whether the chat still waits; else
/// what is held stays paused.
pub(crate) fn hold<'a>(deps: &'a Deps, session_id: &'a str) -> BoxFuture<'a, bool> {
    Box::pin(async move {
        warn(
            session_id,
            held_queue::hold_for_limit(deps, session_id).await,
        );
        let waits = still_waits(deps, session_id).await;
        if waits {
            wait_for_sends(deps, session_id).await;
        } else {
            pause(deps, session_id).await;
        }
        waits
    })
}

/// The send of something that is held asked to be carried on (`options.carry_on`): the chat
/// waits for that send too then, and tries as long as it does for one. Else what it wrote
/// would stay paused once the chat gives up, and nobody would know. Not for news, which
/// nobody sent: it leaves the wait as it was, and the setting still ends it. Nor for a send
/// that came before the person ended the wait.
async fn wait_for_sends(deps: &Deps, session_id: &str) {
    let marked = async {
        let timeout = deps.cfg().await.session_timeout_ms;
        let rows = crate::state::list_queued(&deps.iii, session_id, timeout).await?;
        let held = (rows.iter()).filter(|row| row.held_for == Some(HeldFor::Limit));
        let asked_at = held.filter_map(QueuedMessage::carry_on_asked_at).max();
        if asked_at.is_none() {
            return Ok(());
        }
        let by_send = |wait: Option<&Wait>| {
            Ok(wait.cloned().map(|mut wait| {
                if wait.shown.state == WaitState::Waiting && !wait.ended_since(asked_at, false) {
                    wait.shown.by = AskedBy::Send;
                }
                wait
            }))
        };
        store::update(deps, session_id, by_send).await.map(|_| ())
    };
    warn(session_id, marked.await);
}

/// The wait is over and the chat did not carry on: what waited for it goes on
/// only when the person says so.
pub(crate) fn pause<'a>(deps: &'a Deps, session_id: &'a str) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        warn(
            session_id,
            held_queue::keep_after_limit(deps, session_id).await,
        );
    })
}

/// The wait is over for good, by the person, the setting or a last try that failed:
/// [`pause`], and what the person has open to edit stays paused as well once they are done.
pub(super) async fn give_up(deps: &Deps, session_id: &str) {
    let paused = held_queue::keep_after_wait(deps, session_id).await;
    warn(session_id, paused);
}

/// For who just held a message for the limit. Unreadable counts as yes: the
/// message stays where it is.
pub(crate) fn still_waits<'a>(deps: &'a Deps, session_id: &'a str) -> BoxFuture<'a, bool> {
    Box::pin(async move {
        match store::get(deps, session_id).await {
            Ok(wait) => wait.is_some_and(|wait| wait.shown.state == WaitState::Waiting),
            Err(error) => {
                tracing::warn!(session_id, %error, "could not read whether a chat still waits for its usage limit");
                true
            }
        }
    })
}

/// Whether the chat has waited since its failed turn `turn_id`: what no person
/// sent waits along then.
pub(crate) fn waits_since<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
) -> BoxFuture<'a, Result<bool, HarnessError>> {
    Box::pin(async move {
        let waiting = control::waiting(deps, session_id, turn_id, TurnStatus::Failed).await?;
        Ok(waiting.is_some())
    })
}

/// A message was held for the limit when its send found the chat waiting. False
/// when the chat no longer does: that message alone goes as if it came now, and
/// whoever ended the wait sees to the others.
pub(crate) fn keeps<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_id: &'a str,
) -> BoxFuture<'a, Result<bool, HarnessError>> {
    Box::pin(async move {
        if still_waits(deps, session_id).await {
            wait_for_sends(deps, session_id).await;
            return Ok(true);
        }
        Ok(!held_queue::let_go(deps, session_id, entry_id).await?)
    })
}

/// A message went into the queue of a turn that ended meanwhile: whether a turn
/// is to start for it. Not in a chat that waits now, unless a `persons`. The
/// caller holds the session lock.
pub(crate) fn may_start<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    entry_id: &'a str,
    persons: bool,
) -> BoxFuture<'a, Result<bool, HarnessError>> {
    Box::pin(async move {
        // While a try runs, that turn takes the message.
        let waits =
            |wait: Wait| wait.shown.state == WaitState::Waiting && wait.shown.trying.is_none();
        if !persons && store::get(deps, session_id).await?.is_some_and(waits) {
            held_queue::hold_for_limit(deps, session_id).await?;
            if still_waits(deps, session_id).await {
                wait_for_sends(deps, session_id).await;
                return Ok(false);
            }
        }
        held_queue::let_go(deps, session_id, entry_id).await
    })
}

/// Pause what a harness that went down left held for a limit nobody waits for.
/// Answers those messages: clients can't ask for the queue yet.
pub(super) async fn recover(deps: &Deps) -> Result<Vec<QueuedMessage>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut rows = crate::state::list_all_queued(&deps.iii, timeout).await?;
    rows.retain(|row| row.held && row.held_for == Some(HeldFor::Limit));
    if rows.is_empty() {
        return Ok(rows);
    }
    let mut waits = store::all(deps).await?;
    waits.retain(|wait| wait.shown.state == WaitState::Waiting);
    let waits: HashSet<String> = waits
        .into_iter()
        .map(|wait| wait.shown.session_id)
        .collect();
    rows.retain(|row| !waits.contains(&row.session_id));
    held_queue::hold(deps, rows, HeldFor::Stop).await
}

/// A sub-agent that waits takes no new task: its parent is told of the end of
/// the one it has, and would not hear when the wait ends without an answer.
pub(crate) fn refuse_task(session_id: &str) -> HarnessError {
    HarnessError::rejected(
        "child_waits_for_limit",
        format!(
            "The sub-agent in session {session_id} waits for its provider (a usage limit, an \
             outage or a sign-in) and carries on by itself. Its end notifies you: spawn into it \
             again after that. A message sent with harness::send waits there too."
        ),
        json!({ "session_id": session_id }),
    )
}

fn warn(session_id: &str, done: Result<(), HarnessError>) {
    if let Err(error) = done {
        tracing::warn!(session_id, %error, "could not hold or release what waits for a usage limit");
    }
}

#[cfg(test)]
#[path = "queue_tests.rs"]
mod tests;
