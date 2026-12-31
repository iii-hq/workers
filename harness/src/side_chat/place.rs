//! What the agent of a side chat is told about where it is.
//!
//! It has the whole conversation it was forked from, so it can take that
//! conversation's task for its own. Like [`super::voice`] this goes into a notice at
//! the end, never into the system prompt: a side chat reads the prompt cache of its
//! conversation. The side chat of a conversation another harness runs reads it in its
//! own system prompt instead ([`super::consult`]).

use crate::clients::session::LoadedEntry;
use crate::types::turn::TurnRecord;
use crate::window::{Window, latest_notice_text};

pub const PLACE_NOTICE_KIND: &str = "side-chat";

pub const PLACE_NOTICE: &str = "You are in a side chat that the person opened from another \
     conversation, which may still be running in the same folder. What was said before the side \
     chat was opened is there for you to know, not to go on with: leave that conversation's task \
     alone unless the person asks you to work on it. Whatever they have asked for in this side \
     chat is your task: do it, and carry on with it if you had already started.";
/// Told once when the person kept the side chat as a conversation of its own.
pub const KEPT_NOTICE: &str = "This is no longer a side chat: the person kept it as a \
     conversation of its own, so go on with whatever they ask here.";

/// Told while it isn't in the window, so again after a compaction. `consults`: a side
/// chat of another harness's conversation.
pub fn notice(
    record: &TurnRecord,
    consults: bool,
    entries: &[LoadedEntry],
    window: &Window,
) -> Option<&'static str> {
    let told = latest_notice_text(entries, window, PLACE_NOTICE_KIND);
    // `None` says nothing either way ([`TurnRecord::side_chat`]).
    let text = match record.side_chat? {
        true if consults => return None,
        true => PLACE_NOTICE,
        // A summary may still say it when the notice itself is gone.
        false if record.told_side_chat || told == Some(PLACE_NOTICE) => KEPT_NOTICE,
        false => return None,
    };
    (told != Some(text)).then_some(text)
}

/// [`TurnRecord::told_side_chat`] once `now` is stored: what the last notice says, and
/// without one in the window what was true before.
pub fn is_told(
    record: &TurnRecord,
    now: Option<&'static str>,
    entries: &[LoadedEntry],
    window: &Window,
) -> bool {
    match now.or_else(|| latest_notice_text(entries, window, PLACE_NOTICE_KIND)) {
        Some(text) => text == PLACE_NOTICE,
        None => record.told_side_chat,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn turn(side_chat: Option<bool>, told_side_chat: bool) -> TurnRecord {
        TurnRecord {
            side_chat,
            told_side_chat,
            ..super::super::tests::main_record()
        }
    }

    fn log(notices: &[&str]) -> Vec<LoadedEntry> {
        let entry = |(at, text): (usize, &&str)| {
            serde_json::from_value(json!({ "entry_id": format!("n_{at}"), "custom": {
                "custom_type": crate::window::MODEL_NOTICE,
                "data": { "kind": PLACE_NOTICE_KIND, "text": text } } }))
            .unwrap()
        };
        notices.iter().enumerate().map(entry).collect()
    }

    /// The last `kept` entries.
    fn window(entries: &[LoadedEntry], kept: usize) -> Window {
        let message = json!({ "role": "user", "content": [], "timestamp": 1 });
        let candidate = entries[entries.len() - kept..]
            .iter()
            .map(|entry| {
                let message = serde_json::from_value(message.clone()).unwrap();
                (entry.entry_id.clone(), message)
            })
            .collect();
        Window {
            candidate,
            new_order: None,
        }
    }

    /// What it is told when the whole log is in the window.
    fn told(record: &TurnRecord, notices: &[&str]) -> Option<&'static str> {
        told_in(record, notices, notices.len())
    }

    /// The same with only the last `kept` notices in the window.
    fn told_in(record: &TurnRecord, notices: &[&str], kept: usize) -> Option<&'static str> {
        let entries = log(notices);
        notice(record, false, &entries, &window(&entries, kept))
    }

    #[test]
    fn a_side_chat_is_told_once_and_again_after_a_compaction() {
        let side_chat = turn(Some(true), false);
        assert_eq!(told(&side_chat, &[]), Some(PLACE_NOTICE));
        assert_eq!(told(&side_chat, &[PLACE_NOTICE]), None);
        assert_eq!(told_in(&side_chat, &[PLACE_NOTICE], 0), Some(PLACE_NOTICE));
    }

    #[test]
    fn one_that_was_kept_is_told_so_once() {
        let kept = turn(Some(false), true);
        assert_eq!(told(&kept, &[PLACE_NOTICE]), Some(KEPT_NOTICE));
        // Its notice was summarized away: the summary may still say it.
        assert_eq!(told_in(&kept, &[PLACE_NOTICE], 0), Some(KEPT_NOTICE));
        assert_eq!(told(&kept, &[PLACE_NOTICE, KEPT_NOTICE]), None);
        let after = turn(Some(false), false);
        assert_eq!(told(&after, &[PLACE_NOTICE, KEPT_NOTICE]), None);
        assert_eq!(told_in(&after, &[PLACE_NOTICE, KEPT_NOTICE], 0), None);
    }

    #[test]
    fn a_copy_of_a_side_chat_is_none() {
        // Made before the side chat was kept, so its log says nothing of that.
        let copy = turn(Some(false), false);
        assert_eq!(told(&copy, &[PLACE_NOTICE]), Some(KEPT_NOTICE));
        assert_eq!(told(&copy, &[PLACE_NOTICE, KEPT_NOTICE]), None);
    }

    #[test]
    fn nothing_is_told_elsewhere_or_when_nobody_knows() {
        assert_eq!(told(&turn(Some(false), false), &[]), None);
        assert_eq!(told(&turn(None, false), &[]), None);
        assert_eq!(told(&turn(None, true), &[PLACE_NOTICE]), None);
        let empty = window(&[], 0);
        assert_eq!(notice(&turn(Some(true), false), true, &[], &empty), None);
    }

    #[test]
    fn what_was_told_is_kept_until_the_other_is_told() {
        let is = |before: bool, now, notices: &[&str], kept| {
            let entries = log(notices);
            is_told(
                &turn(Some(true), before),
                now,
                &entries,
                &window(&entries, kept),
            )
        };
        assert!(!is(false, None, &[], 0));
        assert!(is(false, Some(PLACE_NOTICE), &[], 0));
        // Summarized away, and nothing told since.
        assert!(is(true, None, &[PLACE_NOTICE], 0));
        // Stored by an attempt of the step that got no further.
        assert!(is(false, None, &[PLACE_NOTICE], 1));
        assert!(!is(true, Some(KEPT_NOTICE), &[PLACE_NOTICE], 1));
        assert!(!is(true, None, &[PLACE_NOTICE, KEPT_NOTICE], 2));
    }
}
