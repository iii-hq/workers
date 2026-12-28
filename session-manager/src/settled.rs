//! Settled conversations: the rules behind `session::settle` /
//! `session::reopen` and the `settled` filter of `session::list`.
//!
//! A conversation is settled while its root session has
//! `metadata.settled = { at, by? }`: done, and still there. It is only a
//! mark, and what goes on outranks it: while anything in its tree works it
//! counts as open ([`settled_ids`]), so an agent can settle its own
//! conversation before its turn is over. The mark goes when somebody writes in
//! the conversation, a new turn begins or one fails
//! ([`says_somebody`], [`opens`]). Sub-agents and side chats are never marked:
//! they count with their root, as in the archive ([`crate::archive::Forest`]).

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::archive::Forest;
use crate::types::{AgentMessage, JsonMap, SessionEntry, SessionMeta, SessionStatus};

/// The metadata key that marks a root conversation settled. Written by
/// `session::settle` and `session::reopen`, and removed where the conversation
/// opens again by itself ([`crate::reserved`]); `session::fork` drops it.
pub const SETTLED_KEY: &str = "settled";

/// Who settled a conversation, as the caller says it: this worker cannot tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettledBy {
    Person,
    /// The conversation's own agent.
    Agent,
    /// The agent of another conversation.
    OtherAgent,
    /// A rule or an observer, without a turn.
    Rule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    /// When it was settled (epoch ms).
    pub at: i64,
    /// Absent: the caller did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<SettledBy>,
}

/// The mark a metadata map records.
pub fn settled_in(metadata: &JsonMap) -> Option<Settled> {
    serde_json::from_value(metadata.get(SETTLED_KEY)?.clone()).ok()
}

/// [`settled_in`] of a session's own metadata.
pub fn settled_of(meta: &SessionMeta) -> Option<Settled> {
    settled_in(meta.metadata.as_ref()?)
}

/// Take the mark off, in memory. Whether there was one.
pub fn clear(meta: &mut SessionMeta) -> bool {
    meta.metadata
        .as_mut()
        .is_some_and(|metadata| metadata.remove(SETTLED_KEY).is_some())
}

/// The ids of every session that counts as settled: marked itself or below a
/// marked one, and nothing in that conversation works.
pub fn settled_ids<'a>(forest: &Forest<'a>) -> HashSet<&'a str> {
    let at_work = forest.ids_with(|session| session.status == SessionStatus::Working);
    forest.ids_marked(|session| {
        settled_of(session).is_some() && !at_work.contains(session.session_id.as_str())
    })
}

/// Whether a change of status opens the conversation: a turn begins in it, or
/// one fails. A turn that goes on with another reason is neither.
pub fn opens(previous: SessionStatus, next: SessionStatus) -> bool {
    previous != next && matches!(next, SessionStatus::Working | SessionStatus::Error)
}

/// Whether the entry is a message somebody wrote into the conversation. What
/// carries an `origin` is news a turn takes in: when it starts one, that opens
/// the conversation, and one that runs already may have settled it knowingly.
pub fn says_somebody(entry: &SessionEntry) -> bool {
    matches!(
        entry,
        SessionEntry::Message { origin: None, message, .. }
            if matches!(**message, AgentMessage::User { .. })
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn anything_else_under_the_key_is_no_mark() {
        let read = |value| settled_in(json!({ "settled": value }).as_object().unwrap());
        let by = |by| Some(Settled { at: 5, by });
        assert_eq!(read(json!({ "at": 5 })), by(None));
        let agent = json!({ "at": 5, "by": "other_agent" });
        assert_eq!(read(agent), by(Some(SettledBy::OtherAgent)));
        for value in [json!(null), json!(true), json!(10), json!({ "by": "rule" })] {
            assert_eq!(read(value), None);
        }
    }

    #[test]
    fn a_turn_that_begins_or_fails_opens_it_and_nothing_else() {
        use SessionStatus::*;
        let all = [Idle, Working, Done, Error];
        for previous in all {
            for next in all {
                let wanted = previous != next && (next == Working || next == Error);
                assert_eq!(opens(previous, next), wanted, "{previous:?} -> {next:?}");
            }
        }
    }
}
