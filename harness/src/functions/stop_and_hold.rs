//! `harness::stop_and_hold` — a person's Stop that leaves their queue where it
//! is: what waits is held ([`crate::held_queue`]), then the turn is stopped.
//! In one call, so no lost answer in between can take a message out of the
//! queue, and a function of its own, so a client sees whether it is there: a
//! plain `harness::stop` holds the same, but it cannot name what is still on its
//! way, and does not say whether the queue is held.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::stop::{StopRequest, handle_by as stop};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct StopAndHoldRequest {
    pub session_id: String,
    /// The transcript entry ids of messages sent before the Stop whose send
    /// has not answered yet: they arrive after it, and are held too.
    #[serde(default)]
    pub on_their_way: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StopAndHoldResponse {
    /// False when no turn was running any more: the queue is held all the
    /// same.
    pub stopping: bool,
    /// False when not all of the queue could be held. The turn is stopped all the
    /// same. What was held still waits, and the rest may stand in the transcript,
    /// unanswered: read both, and say so.
    pub held: bool,
}

/// Safe to repeat. Holds only what was sent with `options.hold_on_restart`,
/// the client's word that it shows held messages. A call that fails may have stopped the
/// turn all the same, and what was held stays held until the person resumes it.
pub async fn handle(
    deps: &Deps,
    req: StopAndHoldRequest,
) -> Result<StopAndHoldResponse, HarnessError> {
    // Before the queue is held: a message from here on came after the Stop.
    let asked_at = deps.cancels.tick(None);
    deps.expected_held
        .note(&req.session_id, &req.on_their_way, asked_at);
    // Before the turn hears of the stop: it reads the queue once more as it
    // ends. The person wants it to stop, whatever becomes of the queue.
    // Noted first, for a send that is about to release what is held.
    deps.cancels.note_stop(&req.session_id, asked_at, None);
    let hold = async || {
        let held = crate::held_queue::hold_session(deps, &req.session_id, asked_at).await;
        if let Err(error) = &held {
            tracing::warn!(session_id = %req.session_id, %error, "could not hold the queue of a stopped session");
        }
        held.is_ok()
    };
    // Another harness's agent hears of the stop first, however long the queue takes: the
    // stop itself holds that one before its turn can end.
    let runs_elsewhere = matches!(
        super::ext_turn::get_record(deps, &req.session_id).await,
        Ok(Some(record)) if record.status == TurnStatus::Running
    );
    let held_first = if runs_elsewhere {
        None
    } else {
        Some(hold().await)
    };
    let request = StopRequest {
        session_id: req.session_id.clone(),
        turn_id: None,
        quiet_deadlines: true,
    };
    let stopped = Box::pin(stop(deps, request, asked_at, None)).await?;
    // Again for one whose turn was over by then.
    let held = match held_first {
        Some(held) => held,
        None => hold().await,
    };
    // In a chat another harness runs, the stop itself holds the rest.
    let rest_held = match super::ext_turn::get_record(deps, &req.session_id).await {
        Ok(record) => record.is_none_or(|record| record.unheld_since.is_none()),
        Err(_) => false,
    };
    Ok(StopAndHoldResponse {
        stopping: stopped.stopping,
        held: held && rest_held,
    })
}

/// How long a message that never came is waited for.
const EXPECTED_MS: i64 = 600_000;

/// What a [`handle`] expects to arrive after it.
#[derive(Clone, Default)]
pub struct ExpectedHeld(Arc<Mutex<Expected>>);

#[derive(Default)]
struct Expected {
    /// When a message was named, by session and entry id.
    named: HashMap<(String, String), i64>,
    /// When the last one was asked for ([`crate::locks::TurnCancels::tick`]),
    /// by session.
    asked: HashMap<String, i64>,
}

impl ExpectedHeld {
    /// `asked_at` is when the Stop came, in the order of stops and messages.
    pub(crate) fn note(&self, session_id: &str, entry_ids: &[String], asked_at: i64) {
        let mut guard = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let expected = &mut *guard;
        let fresh = |noted: &i64| asked_at - *noted < EXPECTED_MS;
        expected.named.retain(|_, noted| fresh(noted));
        expected.asked.retain(|_, noted| fresh(noted));
        for entry_id in entry_ids {
            let message = (session_id.to_string(), entry_id.clone());
            expected.named.insert(message, asked_at);
        }
        let last = expected.asked.entry(session_id.to_string()).or_default();
        *last = asked_at.max(*last);
    }

    /// A message with the stamp `written_at` had reached the harness before the
    /// Stop: whoever pressed it need not know of it, on another device or in
    /// another tab.
    pub fn came_before(&self, session_id: &str, written_at: Option<i64>) -> bool {
        let expected = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let asked_at = expected.asked.get(session_id);
        asked_at.is_some_and(|asked_at| written_at.is_some_and(|at| at < *asked_at))
    }

    pub fn has(&self, session_id: &str, entry_id: &str) -> bool {
        let expected = self.0.lock().unwrap_or_else(|p| p.into_inner());
        expected
            .named
            .get(&(session_id.to_string(), entry_id.to_string()))
            .is_some_and(|noted| AgentMessage::now_ms() - noted < EXPECTED_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A send that never arrives must not hold a later one for ever.
    #[test]
    fn an_expected_message_is_forgotten_after_a_while() {
        let expected = ExpectedHeld::default();
        let now = AgentMessage::now_ms();
        expected.note("s", &["old".into()], now - EXPECTED_MS);
        expected.note("s", &["new".into()], now);
        assert!(!expected.has("s", "old"));
        assert!(expected.has("s", "new"));
        assert!(!expected.has("other", "new"));
        assert_eq!(expected.0.lock().unwrap().named.len(), 1);
    }

    #[test]
    fn a_stop_tells_what_came_before_it() {
        let expected = ExpectedHeld::default();
        assert!(!expected.came_before("s", Some(1)));
        expected.note("s", &[], 10);
        assert!(expected.came_before("s", Some(9)));
        assert!(!expected.came_before("s", Some(11)));
        assert!(!expected.came_before("s", None));
        assert!(!expected.came_before("other", Some(9)));
    }
}
