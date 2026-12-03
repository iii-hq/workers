//! Permission-mode writes, serialized per session. At most one
//! `approval::set-mode` per session is on the wire; a choice made while one
//! is pending waits behind it (the newest choice wins) and goes out when
//! its outcome arrives. Writes therefore reach the engine in the order they
//! were chosen.
//!
//! The first message of a new conversation reserves a write when it is
//! submitted, before its `/skill` tokens resolve; the write itself starts
//! only then, with the newest choice at that moment, and the message goes
//! out only once no write of the session is pending and the last one
//! succeeded (`ready`). So the first turn always runs under the latest mode
//! the person chose.
//!
//! Every issued write is numbered from one counter, and the latest number
//! per session decides which confirmation the status line shows.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub(crate) struct ModeWrites {
    seq: u64,
    /// Each session's latest issued write.
    latest: HashMap<String, u64>,
    /// Sessions with a write on the wire, its outcome not in yet.
    in_flight: HashSet<String>,
    /// Sessions whose first message resolves its skills: their write is
    /// reserved but not issued, so it can still take a newer choice.
    reserved: HashSet<String>,
    /// The newest choice waiting for the pending write, per session.
    queued: HashMap<String, String>,
    /// Whether each session's last settled write succeeded.
    last_ok: HashMap<String, bool>,
}

impl ModeWrites {
    /// Whether a write of the session is pending: reserved or on the wire.
    pub(crate) fn busy(&self, session_id: &str) -> bool {
        self.reserved.contains(session_id) || self.in_flight.contains(session_id)
    }

    pub(crate) fn is_reserved(&self, session_id: &str) -> bool {
        self.reserved.contains(session_id)
    }

    pub(crate) fn has_queued(&self, session_id: &str) -> bool {
        self.queued.contains_key(session_id)
    }

    /// Number a write going on the wire now and mark it in flight.
    fn issue(&mut self, session_id: &str) -> u64 {
        self.seq += 1;
        self.latest.insert(session_id.to_string(), self.seq);
        self.in_flight.insert(session_id.to_string());
        self.seq
    }

    /// The first message of the session was submitted: its write is pending
    /// from now on, so a choice made meanwhile waits for it.
    pub(crate) fn reserve(&mut self, session_id: &str) {
        self.reserved.insert(session_id.to_string());
    }

    /// The reserved write starts now, with the newest choice made since the
    /// reservation, else `chosen`. Returns the mode to write and its number.
    pub(crate) fn begin(&mut self, session_id: &str, chosen: &str) -> (String, u64) {
        self.reserved.remove(session_id);
        let mode = self
            .queued
            .remove(session_id)
            .unwrap_or_else(|| chosen.to_string());
        (mode, self.issue(session_id))
    }

    /// The reservation ends without a write (a skill did not load). A choice
    /// made meanwhile is the person's own request: it goes out now, numbered.
    pub(crate) fn cancel(&mut self, session_id: &str) -> Option<(String, u64)> {
        self.reserved.remove(session_id);
        if self.in_flight.contains(session_id) {
            return None;
        }
        let mode = self.queued.remove(session_id)?;
        Some((mode, self.issue(session_id)))
    }

    /// An explicit choice of `mode`. `Some(number)`: issue it now. `None`:
    /// a write is pending, so it waits behind that one; a later choice
    /// replaces it.
    pub(crate) fn choose(&mut self, session_id: &str, mode: &str) -> Option<u64> {
        if self.busy(session_id) {
            self.queued.insert(session_id.to_string(), mode.to_string());
            return None;
        }
        Some(self.issue(session_id))
    }

    /// The session's write on the wire settled with `ok`. Returns the queued
    /// choice now issued, with its number.
    pub(crate) fn settle(&mut self, session_id: &str, ok: bool) -> Option<(String, u64)> {
        self.in_flight.remove(session_id);
        self.last_ok.insert(session_id.to_string(), ok);
        if self.reserved.contains(session_id) {
            // A reserved write takes the queued choice when it begins.
            return None;
        }
        let mode = self.queued.remove(session_id)?;
        Some((mode, self.issue(session_id)))
    }

    /// Whether a message waiting for the session's mode may go out: `None`
    /// while a write is pending, else whether the last one succeeded.
    pub(crate) fn ready(&self, session_id: &str) -> Option<bool> {
        if self.busy(session_id) || self.has_queued(session_id) {
            return None;
        }
        Some(self.last_ok.get(session_id).copied().unwrap_or(true))
    }

    /// Whether `seq` is the session's latest issued write: only its
    /// confirmation may set the mode the status line shows.
    pub(crate) fn is_latest(&self, session_id: &str, seq: u64) -> bool {
        self.latest.get(session_id) == Some(&seq)
    }
}

#[cfg(test)]
mod tests {
    use super::ModeWrites;

    /// What the status line shows after a confirmation, as `App` decides it.
    fn confirm(writes: &ModeWrites, shown: &mut Option<String>, seq: u64, mode: &str) {
        if writes.is_latest("s", seq) {
            *shown = Some(mode.to_string());
        }
    }

    #[test]
    fn the_first_send_waits_for_a_choice_made_while_its_skills_load() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        // Enter with `full` chosen: the first message resolves its skills.
        writes.reserve("s");
        assert_eq!(writes.choose("s", "manual"), None);
        assert_eq!(writes.ready("s"), None);
        // Skills resolved: the write takes the newest choice, not `full`.
        let (mode, seq) = writes.begin("s", "full");
        assert_eq!((mode.as_str(), writes.ready("s")), ("manual", None));
        confirm(&writes, &mut shown, seq, &mode);
        assert_eq!(writes.settle("s", true), None);
        // Only now may harness::send go out.
        assert_eq!(
            (writes.ready("s"), shown.as_deref()),
            (Some(true), Some("manual"))
        );
    }

    #[test]
    fn a_choice_made_while_the_first_write_is_on_the_wire_is_written_before_the_send() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        writes.reserve("s");
        let (full, first) = writes.begin("s", "full");
        assert_eq!(writes.choose("s", "manual"), None);
        confirm(&writes, &mut shown, first, &full);
        let Some((manual, second)) = writes.settle("s", true) else {
            panic!("the newer choice was not issued");
        };
        // `full` is set, but `manual` is pending: the send still waits.
        assert_eq!(writes.ready("s"), None);
        confirm(&writes, &mut shown, second, &manual);
        assert_eq!(writes.settle("s", true), None);
        assert_eq!(
            (writes.ready("s"), shown.as_deref()),
            (Some(true), Some("manual"))
        );
    }

    #[test]
    fn with_no_newer_choice_the_first_write_completes_before_the_send() {
        let mut writes = ModeWrites::default();
        writes.reserve("s");
        assert_eq!(writes.ready("s"), None);
        let (mode, _) = writes.begin("s", "full");
        assert_eq!((mode.as_str(), writes.ready("s")), ("full", None));
        writes.settle("s", true);
        assert_eq!(writes.ready("s"), Some(true));
    }

    #[test]
    fn a_failed_last_write_with_no_newer_choice_sends_nothing() {
        let mut writes = ModeWrites::default();
        writes.reserve("s");
        writes.begin("s", "full");
        writes.settle("s", false);
        assert_eq!(writes.ready("s"), Some(false));
    }

    #[test]
    fn a_skill_failure_does_not_supersede_a_pending_explicit_choice() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        writes.reserve("s");
        assert_eq!(writes.choose("s", "full"), None);
        // A skill did not load: no first-send write, but the choice stands.
        let Some((mode, seq)) = writes.cancel("s") else {
            panic!("the explicit choice was dropped");
        };
        confirm(&writes, &mut shown, seq, &mode);
        assert_eq!(shown.as_deref(), Some("full"));
    }

    #[test]
    fn a_skill_failure_numbers_nothing() {
        let mut writes = ModeWrites::default();
        let Some(explicit) = writes.choose("s", "auto") else {
            panic!("an idle session issues a choice at once");
        };
        writes.settle("s", true);
        writes.reserve("s");
        assert_eq!(writes.cancel("s"), None);
        assert!(writes.is_latest("s", explicit));
    }
}
