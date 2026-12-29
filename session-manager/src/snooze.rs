//! Snoozed conversations: the rules behind `session::snooze` /
//! `session::unsnooze` and the `snoozed` filter of `session::list`.
//!
//! A conversation is asleep while its root session has
//! `metadata.snoozed = { at, until? }` (epoch ms) and `until` lies ahead;
//! without `until` it sleeps until something ends it. Whoever reads compares
//! it with now, so a time that passed while the worker was down is not
//! missed; [`crate::wakes`] also tells of it, and notes that as `woke_at`.
//! Sub-agents and side chats are never marked: they count as asleep with
//! their root, as in the archive
//! ([`crate::archive::Forest`]).

use serde::{Deserialize, Serialize};

use crate::types::{JsonMap, SessionMeta};

/// The metadata key that marks a root conversation snoozed. No function but
/// `session::snooze` and `session::unsnooze` writes it ([`crate::reserved`]);
/// `session::fork` drops it.
pub const SNOOZED_KEY: &str = "snoozed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    /// When it was put to sleep (epoch ms).
    pub at: i64,
    /// When it wakes (epoch ms); absent: not by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// When it was told that `until` had come (epoch ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub woke_at: Option<i64>,
}

impl Snooze {
    pub fn holds(&self, now: i64) -> bool {
        self.until.is_none_or(|until| until > now)
    }

    /// The time that is still to be told of. A `woke_at` ahead of now is from
    /// a clock that was wrong, and doesn't count.
    pub fn wakes_at(&self, now: i64) -> Option<i64> {
        self.until
            .filter(|_| self.woke_at.is_none_or(|woke_at| woke_at > now))
    }
}

/// The snooze a metadata map records, over or not.
pub fn snooze_in(metadata: &JsonMap) -> Option<Snooze> {
    serde_json::from_value(metadata.get(SNOOZED_KEY)?.clone()).ok()
}

/// [`snooze_in`] of a session's own metadata.
pub fn snooze_of(meta: &SessionMeta) -> Option<Snooze> {
    snooze_in(meta.metadata.as_ref()?)
}

/// Whether the session itself is marked and its time has not come.
pub fn is_asleep(meta: &SessionMeta, now: i64) -> bool {
    snooze_of(meta).is_some_and(|snooze| snooze.holds(now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: serde_json::Value) -> Option<Snooze> {
        snooze_in(json!({ "snoozed": value }).as_object().unwrap())
    }

    #[test]
    fn it_holds_until_its_time_and_without_one_for_good() {
        let timed = read(json!({ "at": 5, "until": 10 })).unwrap();
        assert!(timed.holds(9));
        assert!(!timed.holds(10));
        assert!(read(json!({ "at": 5 })).unwrap().holds(i64::MAX));
    }

    #[test]
    fn an_end_is_told_of_once_unless_the_clock_was_wrong() {
        let told = read(json!({ "at": 5, "until": 10, "woke_at": 50 })).unwrap();
        assert_eq!(told.wakes_at(50), None);
        assert_eq!(told.wakes_at(8), Some(10));
        assert_eq!(read(json!({ "at": 5 })).unwrap().wakes_at(8), None);
    }

    #[test]
    fn anything_else_under_the_key_is_no_snooze() {
        for value in [json!(null), json!(true), json!(10), json!({ "until": 10 })] {
            assert_eq!(read(value), None);
        }
    }
}
