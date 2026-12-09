//! Messages held back from a new conversation until the permission mode
//! the person chose for it is set.
//!
//! The first message of a conversation this TUI created sets the chosen mode
//! before it is sent; any message submitted meanwhile, or while a mode write
//! of a conversation that has not had its first message yet is pending,
//! waits here, in order, instead of reaching `harness::send`. Held messages
//! go out one by one once the mode is set and the first message went out;
//! when the mode could not be set they stay, editable, until the person
//! acts.

use std::collections::{HashMap, HashSet};

/// Ids of held messages start with it, so they never mix with the engine's
/// queued entries.
pub(crate) const HELD_PREFIX: &str = "held-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub id: String,
    pub text: String,
    /// The `msg-` id (the `idempotency_key`) of an earlier try of this very
    /// text: a retry reuses it, so the engine can tell it is the same message.
    pub message_id: Option<String>,
}

/// The key a submission of `text` sends with: the one `saved` with the same
/// text after a failed send, else `None` (a new one is minted). Text the
/// person changed is a new message.
pub(crate) fn retry_key(saved: Option<(String, String)>, text: &str) -> Option<String> {
    saved
        .filter(|(saved_text, _)| saved_text == text)
        .map(|(_, message_id)| message_id)
}

#[derive(Debug, Default)]
pub(crate) struct Outbox {
    held: HashMap<String, Vec<Held>>,
    /// Per session, the send on the wire that later messages wait for (a
    /// first message setting the chosen mode, or a held message going out),
    /// by message id: another send's answer never releases it.
    gating: HashMap<String, String>,
    /// Sessions this TUI created whose first message has not gone out.
    unsent: HashSet<String>,
    /// Sessions whose held messages wait for the person: the mode could not
    /// be set, or a held message failed to go out.
    stalled: HashSet<String>,
    /// The held message being rewritten in the composer: it does not go
    /// out, nor anything behind it, until the edit ends.
    editing: Option<String>,
    next_id: u64,
}

impl Outbox {
    /// This TUI created the session; its first message has not gone out.
    pub(crate) fn created(&mut self, session_id: &str) {
        self.unsent.insert(session_id.to_string());
    }

    pub(crate) fn is_unsent(&self, session_id: &str) -> bool {
        self.unsent.contains(session_id)
    }

    /// Whether a message submitted to the session must wait. `mode_busy`:
    /// a permission-mode write of the session is on the wire.
    pub(crate) fn must_hold(&self, session_id: &str, mode_busy: bool) -> bool {
        self.gating.contains_key(session_id)
            || !self.held(session_id).is_empty()
            || (self.unsent.contains(session_id) && mode_busy)
    }

    /// Hold a message at the end of the session's queue; returns how many
    /// wait.
    pub(crate) fn hold(
        &mut self,
        session_id: &str,
        text: String,
        message_id: Option<String>,
    ) -> usize {
        self.next_id += 1;
        let id = format!("{HELD_PREFIX}{}", self.next_id);
        let queue = self.held.entry(session_id.to_string()).or_default();
        queue.push(Held {
            id,
            text,
            message_id,
        });
        queue.len()
    }

    /// Message `message_id` went out to the session; later ones wait for it.
    pub(crate) fn sending(&mut self, session_id: &str, message_id: &str) {
        self.gating
            .insert(session_id.to_string(), message_id.to_string());
    }

    /// The send of `message_id` to the session answered.
    pub(crate) fn sent(&mut self, session_id: &str, message_id: &str, ok: bool) {
        if self.gating.get(session_id).map(String::as_str) == Some(message_id) {
            self.gating.remove(session_id);
        }
        if ok {
            self.unsent.remove(session_id);
        }
    }

    /// Put a message that did not go out back at the head of the queue, so
    /// the order holds.
    pub(crate) fn requeue_front(
        &mut self,
        session_id: &str,
        text: String,
        message_id: Option<String>,
    ) {
        self.next_id += 1;
        let id = format!("{HELD_PREFIX}{}", self.next_id);
        self.held.entry(session_id.to_string()).or_default().insert(
            0,
            Held {
                id,
                text,
                message_id,
            },
        );
    }

    /// Nothing goes out on its own until the person acts.
    pub(crate) fn stall(&mut self, session_id: &str) {
        self.stalled.insert(session_id.to_string());
    }

    pub(crate) fn resume(&mut self, session_id: &str) {
        self.stalled.remove(session_id);
    }

    /// The next held message to send now: none while a send of the session
    /// is on the wire, while it is stalled, or while a mode write of a
    /// session still waiting for its first message is pending. The message
    /// leaves the queue; the caller sends it with `sending`, so the ones
    /// after it wait.
    pub(crate) fn next(&mut self, session_id: &str, mode_busy: bool) -> Option<Held> {
        if self.gating.contains_key(session_id)
            || self.stalled.contains(session_id)
            || (self.unsent.contains(session_id) && mode_busy)
        {
            return None;
        }
        let queue = self.held.get_mut(session_id)?;
        let head = queue.first()?;
        if self.editing.as_deref() == Some(head.id.as_str()) {
            return None;
        }
        Some(queue.remove(0))
    }

    /// Held message `id` is being rewritten: it waits, and so does every
    /// message behind it.
    pub(crate) fn begin_edit(&mut self, id: &str) {
        self.editing = Some(id.to_string());
    }

    /// The edit ended, saved or not: the message may go out again.
    pub(crate) fn end_edit(&mut self) {
        self.editing = None;
    }

    /// Sessions with messages held.
    pub(crate) fn sessions(&self) -> Vec<String> {
        self.held
            .iter()
            .filter(|(_, queue)| !queue.is_empty())
            .map(|(session_id, _)| session_id.clone())
            .collect()
    }

    pub(crate) fn held(&self, session_id: &str) -> &[Held] {
        self.held.get(session_id).map_or(&[], Vec::as_slice)
    }

    /// The session a held message waits in.
    pub(crate) fn session_of(&self, id: &str) -> Option<&str> {
        self.held
            .iter()
            .find(|(_, queue)| queue.iter().any(|h| h.id == id))
            .map(|(session_id, _)| session_id.as_str())
    }

    pub(crate) fn edit(&mut self, id: &str, text: String) -> bool {
        let held = self
            .held
            .values_mut()
            .flat_map(|queue| queue.iter_mut())
            .find(|h| h.id == id);
        match held {
            Some(held) => {
                // Changed text is a new message: it gets a new key.
                if held.text != text {
                    held.message_id = None;
                }
                held.text = text;
                true
            }
            None => false,
        }
    }

    pub(crate) fn remove(&mut self, id: &str) -> bool {
        for queue in self.held.values_mut() {
            if let Some(i) = queue.iter().position(|h| h.id == id) {
                queue.remove(i);
                return true;
            }
        }
        false
    }

    /// The session is gone: nothing of it can be sent any more.
    pub(crate) fn forget(&mut self, session_id: &str) {
        self.held.remove(session_id);
        self.gating.remove(session_id);
        self.unsent.remove(session_id);
        self.stalled.remove(session_id);
    }
}

/// A message handed to a send and not confirmed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Submission {
    message_id: String,
    session_id: String,
    text: String,
    /// It failed while quitting: settled, and kept as a draft.
    failed: bool,
    /// `harness::send` was issued for it: the engine may have it.
    on_wire: bool,
}

/// Messages handed to a send (skills resolving, a permission-mode write,
/// `harness::send` on the wire) and not confirmed yet, in the order they
/// were submitted. Quitting waits for them a moment, and whatever did not
/// go out is kept as its conversation's draft.
#[derive(Debug, Default)]
pub(crate) struct Submissions {
    list: Vec<Submission>,
    quitting: bool,
}

impl Submissions {
    pub(crate) fn submitted(&mut self, session_id: &str, message_id: &str, text: &str) {
        self.settled(message_id);
        self.list.push(Submission {
            message_id: message_id.to_string(),
            session_id: session_id.to_string(),
            text: text.to_string(),
            failed: false,
            on_wire: false,
        });
    }

    /// `harness::send` was issued for it: whatever the answer, or none, the
    /// engine may have it.
    pub(crate) fn on_wire(&mut self, message_id: &str) {
        for submission in &mut self.list {
            if submission.message_id == message_id {
                submission.on_wire = true;
            }
        }
    }

    /// It went out, or its conversation is gone: nothing to keep.
    pub(crate) fn settled(&mut self, message_id: &str) {
        self.list.retain(|s| s.message_id != message_id);
    }

    /// The conversation was deleted: none of its messages can go out.
    pub(crate) fn forget(&mut self, session_id: &str) {
        self.list.retain(|s| s.session_id != session_id);
    }

    /// It did not go out. Before quitting the failure is handled as usual
    /// (the text goes back to the field, the held queue or the history):
    /// false. While quitting nobody sees that, so it stays here to be kept
    /// as a draft: true.
    pub(crate) fn failed(&mut self, message_id: &str) -> bool {
        if !self.quitting {
            self.settled(message_id);
            return false;
        }
        for submission in &mut self.list {
            if submission.message_id == message_id {
                submission.failed = true;
            }
        }
        true
    }

    pub(crate) fn quit(&mut self) {
        self.quitting = true;
    }

    /// Some message is still on its way.
    pub(crate) fn in_flight(&self) -> bool {
        self.list.iter().any(|s| !s.failed)
    }

    /// The conversation and text of every message that did not go out, and
    /// its key when `harness::send` was issued: a resend must keep it, so
    /// the engine can tell it is the same message if it had it.
    pub(crate) fn left(&self) -> impl Iterator<Item = (&str, &str, Option<&str>)> {
        self.list.iter().map(|s| {
            (
                s.session_id.as_str(),
                s.text.as_str(),
                s.on_wire.then_some(s.message_id.as_str()),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Outbox, Submissions, retry_key};

    #[test]
    fn a_message_left_after_its_send_was_issued_keeps_its_key() {
        let mut sends = Submissions::default();
        sends.submitted("a", "m1", "resolving its skills");
        sends.submitted("a", "m2", "sent, no answer yet");
        sends.on_wire("m2");
        sends.quit();
        let keys: Vec<_> = sends.left().map(|(_, _, key)| key).collect();
        assert_eq!(keys, vec![None, Some("m2")]);
    }

    #[test]
    fn quitting_keeps_what_did_not_go_out_and_drops_what_did() {
        let mut sends = Submissions::default();
        sends.submitted("a", "m1", "failed before quitting");
        sends.submitted("a", "m2", "confirmed");
        sends.submitted("b", "m3", "failed while quitting");
        sends.submitted("a", "m4", "never answered");
        // Handled as usual: back to the field, the held queue or history.
        let usual = sends.failed("m1");
        sends.quit();
        sends.settled("m2");
        let kept = sends.failed("m3");
        let waiting = sends.in_flight();
        sends.failed("m4");
        let left: Vec<_> = sends.left().collect();
        assert_eq!(
            (usual, kept, waiting, sends.in_flight(), left),
            (
                false,
                true,
                true,
                false,
                vec![
                    ("b", "failed while quitting", None),
                    ("a", "never answered", None)
                ]
            )
        );
    }

    fn texts(outbox: &Outbox) -> Vec<&str> {
        outbox.held("s").iter().map(|h| h.text.as_str()).collect()
    }

    #[test]
    fn a_second_message_sent_while_the_first_resolves_a_skill_waits_for_it() {
        let mut outbox = Outbox::default();
        outbox.created("s");
        // The first message goes out: its task resolves a skill, then sets
        // the chosen mode (a write on the wire), then sends.
        assert!(!outbox.must_hold("s", false));
        outbox.sending("s", "one");
        assert!(outbox.must_hold("s", true));
        outbox.hold("s", "two".to_string(), None);
        assert_eq!(outbox.next("s", true), None);
        // The mode is set and the first message went out.
        outbox.sent("s", "one", true);
        let next = outbox.next("s", false).map(|h| h.text);
        assert_eq!((next.as_deref(), outbox.held("s").len()), (Some("two"), 0));
    }

    #[test]
    fn a_failed_mode_write_leaves_both_messages_unsent_and_editable() {
        let mut outbox = Outbox::default();
        outbox.created("s");
        outbox.sending("s", "one");
        outbox.hold("s", "two".to_string(), None);
        // The mode could not be set and no newer choice waits: the first
        // message goes back to the head and nothing goes out on its own.
        outbox.sent("s", "one", false);
        outbox.requeue_front("s", "one".to_string(), None);
        outbox.stall("s");
        assert_eq!(outbox.next("s", false), None);
        let first = outbox.held("s")[0].id.clone();
        assert!(outbox.edit(&first, "one, edited".to_string()));
        assert_eq!(
            (texts(&outbox), outbox.is_unsent("s")),
            (vec!["one, edited", "two"], true)
        );
    }

    #[test]
    fn a_held_message_being_edited_waits_and_so_does_what_follows_it() {
        let mut outbox = Outbox::default();
        outbox.hold("s", "one".to_string(), None);
        outbox.hold("s", "two".to_string(), None);
        let first = outbox.held("s")[0].id.clone();
        outbox.begin_edit(&first);
        let while_editing = outbox.next("s", false);
        // Saved with the new text: it goes out first, still in order.
        outbox.edit(&first, "one, edited".to_string());
        outbox.end_edit();
        let after = outbox.next("s", false).map(|h| h.text);
        assert_eq!(
            (while_editing, after.as_deref(), texts(&outbox)),
            (None, Some("one, edited"), vec!["two"])
        );
    }

    #[test]
    fn messages_before_the_edited_one_still_go_out() {
        let mut outbox = Outbox::default();
        outbox.hold("s", "one".to_string(), None);
        outbox.hold("s", "two".to_string(), None);
        let second = outbox.held("s")[1].id.clone();
        outbox.begin_edit(&second);
        let first = outbox.next("s", false).map(|h| h.text);
        outbox.sending("s", "one");
        outbox.sent("s", "one", true);
        assert_eq!(
            (first.as_deref(), outbox.next("s", false)),
            (Some("one"), None)
        );
    }

    #[test]
    fn an_abandoned_edit_leaves_the_held_text_and_resumes() {
        let mut outbox = Outbox::default();
        outbox.hold("s", "one".to_string(), None);
        let id = outbox.held("s")[0].id.clone();
        outbox.begin_edit(&id);
        // The person leaves the conversation without saving.
        outbox.end_edit();
        let next = outbox.next("s", false).map(|h| h.text);
        assert_eq!(next.as_deref(), Some("one"));
    }

    #[test]
    fn a_retry_of_the_same_text_reuses_its_key_and_an_edited_one_does_not() {
        // A send of "hi" as msg-1 failed and "hi" came back as the draft.
        let saved = || Some(("hi".to_string(), "msg-1".to_string()));
        assert_eq!(
            (retry_key(saved(), "hi"), retry_key(saved(), "hi!")),
            (Some("msg-1".to_string()), None)
        );
    }

    #[test]
    fn a_held_message_keeps_its_key_until_its_text_changes() {
        let mut outbox = Outbox::default();
        // A failed send went back to the head of the held messages.
        outbox.requeue_front("s", "one".to_string(), Some("msg-1".to_string()));
        outbox.hold("s", "two".to_string(), Some("msg-2".to_string()));
        let (first, second) = (
            outbox.held("s")[0].id.clone(),
            outbox.held("s")[1].id.clone(),
        );
        outbox.edit(&first, "one".to_string());
        outbox.edit(&second, "two, edited".to_string());
        let keys: Vec<Option<&str>> = outbox
            .held("s")
            .iter()
            .map(|h| h.message_id.as_deref())
            .collect();
        assert_eq!(keys, vec![Some("msg-1"), None]);
    }

    #[test]
    fn held_messages_go_out_one_at_a_time_in_order() {
        let mut outbox = Outbox::default();
        outbox.created("s");
        outbox.sending("s", "one");
        outbox.hold("s", "two".to_string(), None);
        outbox.hold("s", "three".to_string(), None);
        outbox.sent("s", "one", true);
        let second = outbox.next("s", false).map(|h| h.text);
        outbox.sending("s", "two");
        let blocked = outbox.next("s", false);
        // Another send's answer does not release the queue.
        outbox.sent("s", "other", true);
        let still_blocked = outbox.next("s", false);
        outbox.sent("s", "two", true);
        let third = outbox.next("s", false).map(|h| h.text);
        assert_eq!(
            (second.as_deref(), blocked, still_blocked, third.as_deref()),
            (Some("two"), None, None, Some("three"))
        );
    }
}
