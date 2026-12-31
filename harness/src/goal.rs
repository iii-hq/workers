//! `/goal`: the agent goes on by itself, turn after turn, until what the
//! person asked for is reached, they stop it, or a limit is.
//!
//! One record per chat ([`record::Goal`], `harness_goal/<session_id>`) says
//! where the goal stands. Every change of it is a compare-and-set, and the
//! chat's metadata key [`METADATA_KEY`] is only a copy for clients.
//!
//! After a turn that nothing continues, a job of its own ([`turns`]) has
//! `router::goal-check` read the end of the agent's last reply, and starts the
//! next turn when something is missing. The turn itself never waits for it.
//!
//! In doubt a goal pauses: after a restart, when nobody can check it, and
//! when a turn fails. Only a person sets one or lets it go on again.

mod check;
mod command;
mod ends;
mod record;
mod store;
mod turns;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::json;

use crate::error::HarnessError;

pub(crate) use command::{after_retry, handle};
pub use ends::recover_at_boot;
pub(crate) use ends::{end_with_session, message_withdrawn, say, stop};
pub use record::{GoalCheck, GoalStatus, GoalView, GoalWhy};
pub(crate) use store::purge;
pub(crate) use turns::{after_turn, goes_on, parked, person_wrote, unanswered};

/// The state scope of the records. Private to the harness: an agent's own
/// state call must not start a goal.
pub const SCOPE: &str = "harness_goal";
/// The session metadata key with the copy for clients ([`GoalView`]).
pub const METADATA_KEY: &str = "goal";
/// The key of a message's origin when a goal wrote it, not the person.
pub const ORIGIN_KEY: &str = "goal";

/// The command, first in a message. What follows it says what to do.
const COMMAND: &str = "/goal";

/// What a `/goal` message asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Show,
    Clear,
    Pause,
    Resume,
    /// Reach this, in the person's words.
    Set(String),
}

/// The command `text` is, in any case, because a phone writes a capital by
/// itself. `/goals`, and `/goal` behind other words, are sentences.
pub fn parse(text: &str) -> Option<Command> {
    let text = text.trim();
    let (word, rest) = match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim()),
        None => (text, ""),
    };
    if !word.eq_ignore_ascii_case(COMMAND) {
        return None;
    }
    Some(match rest.to_ascii_lowercase().as_str() {
        "" => Command::Show,
        "clear" => Command::Clear,
        "pause" => Command::Pause,
        "resume" => Command::Resume,
        _ => Command::Set(rest.to_string()),
    })
}

/// A `/goal` that is not carried out: `goal_refused` with a `reason` a
/// program can read. Nothing was written.
pub(crate) fn refused(
    session_id: Option<&str>,
    reason: &str,
    message: impl Into<String>,
) -> HarnessError {
    HarnessError::rejected(
        "goal_refused",
        message,
        json!({ "reason": reason, "session_id": session_id }),
    )
}

/// What this process knows about goals.
#[derive(Clone)]
pub struct Goals {
    /// This run of the harness. A goal another one drove is paused at boot.
    process: Arc<str>,
    /// The goals from before this run were looked through.
    recovered: Arc<AtomicBool>,
    /// Chats whose goal a job of this process looks after right now.
    working: crate::inflight::InflightSteps,
}

impl Default for Goals {
    fn default() -> Self {
        Self {
            process: uuid::Uuid::new_v4().simple().to_string().into(),
            recovered: Arc::default(),
            working: crate::inflight::InflightSteps::new(),
        }
    }
}

#[cfg(test)]
#[path = "goal_tests.rs"]
mod tests;
