//! Permission-mode writes, serialized per session. At most one
//! `approval::set-mode` per session is on the wire; a choice made while one
//! is in flight waits behind it (the newest choice wins) and goes out when
//! its outcome arrives. Writes therefore reach the engine in the order they
//! were chosen, and the mode picked before a conversation's first send can
//! never land after a newer choice.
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
    /// The newest choice waiting for that write, per session.
    queued: HashMap<String, String>,
}

impl ModeWrites {
    /// Whether a write of the session is on the wire.
    pub(crate) fn busy(&self, session_id: &str) -> bool {
        self.in_flight.contains(session_id)
    }

    /// Number a write going on the wire now and mark it in flight. Returns
    /// its number and the session's previous latest, which a first-send
    /// write that ends up not issued gives back.
    pub(crate) fn issue(&mut self, session_id: &str) -> (u64, Option<u64>) {
        self.seq += 1;
        let previous = self.latest.insert(session_id.to_string(), self.seq);
        self.in_flight.insert(session_id.to_string());
        (self.seq, previous)
    }

    /// An explicit choice of `mode`. `Some(number)`: issue it now. `None`:
    /// a write is in flight, so it waits behind that one; a later choice
    /// replaces it.
    pub(crate) fn choose(&mut self, session_id: &str, mode: &str) -> Option<u64> {
        if self.busy(session_id) {
            self.queued.insert(session_id.to_string(), mode.to_string());
            return None;
        }
        Some(self.issue(session_id).0)
    }

    /// The first-send write numbered `seq` was never issued (a skill did not
    /// load first): its number stops being the session's latest.
    pub(crate) fn not_issued(&mut self, session_id: &str, seq: u64, previous: Option<u64>) {
        if self.latest.get(session_id) != Some(&seq) {
            return;
        }
        match previous {
            Some(previous) => {
                self.latest.insert(session_id.to_string(), previous);
            }
            None => {
                self.latest.remove(session_id);
            }
        }
    }

    /// The session's write in flight settled (answered, or not issued).
    /// Returns the queued choice now issued, with its number.
    pub(crate) fn settle(&mut self, session_id: &str) -> Option<(String, u64)> {
        self.in_flight.remove(session_id);
        let mode = self.queued.remove(session_id)?;
        let (seq, _) = self.issue(session_id);
        Some((mode, seq))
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
    fn a_skill_failure_does_not_supersede_a_pending_explicit_write() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        // The first send numbers its write; meanwhile the person picks full.
        let (preflight, previous) = writes.issue("s");
        assert_eq!(writes.choose("s", "full"), None);
        // A skill did not load: the first-send write never went out.
        writes.not_issued("s", preflight, previous);
        let next = writes.settle("s");
        let Some((mode, seq)) = next.clone() else {
            panic!("the explicit choice was dropped");
        };
        confirm(&writes, &mut shown, seq, &mode);
        assert_eq!(
            (next.map(|(mode, _)| mode), shown),
            (Some("full".to_string()), Some("full".to_string()))
        );
    }

    #[test]
    fn a_choice_made_during_the_first_send_write_goes_out_after_it() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        let (preflight, _) = writes.issue("s");
        // Two choices while it is in flight: the newest one waits.
        assert_eq!(writes.choose("s", "manual"), None);
        assert_eq!(writes.choose("s", "full"), None);
        confirm(&writes, &mut shown, preflight, "auto");
        let Some((mode, seq)) = writes.settle("s") else {
            panic!("the queued choice was not issued");
        };
        confirm(&writes, &mut shown, seq, &mode);
        assert_eq!(
            (mode.as_str(), seq > preflight, shown.as_deref()),
            ("full", true, Some("full"))
        );
    }

    #[test]
    fn a_write_that_was_not_issued_gives_back_the_previous_number() {
        let mut writes = ModeWrites::default();
        let (explicit, _) = writes.issue("s");
        writes.settle("s");
        let (preflight, previous) = writes.issue("s");
        writes.not_issued("s", preflight, previous);
        assert!(writes.is_latest("s", explicit));
    }
}
