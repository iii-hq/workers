//! Permission-mode writes, serialized per session. At most one
//! `approval::set-mode` per session is on the wire; a choice made while one
//! is pending waits behind it (the newest choice wins) and goes out when
//! its outcome arrives. Writes therefore reach the engine in the order they
//! were chosen.
//!
//! A new conversation keeps its chosen-but-unconfirmed mode here, keyed by
//! its own id, until its latest write is confirmed: nothing another
//! conversation does touches it. Its first message needs that mode: it
//! reserves a write when it is submitted, before its `/skill` tokens
//! resolve; the write starts only then, with the session's newest choice,
//! and the message goes out only once the session's latest write was
//! confirmed (`ready`). When no write can be made, it fails closed.
//!
//! Every issued write is numbered from one counter, and the latest number
//! per session decides which confirmation the status line shows.

use std::collections::{HashMap, HashSet};

/// Whether approval-gate runs on the engine, as far as the app knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Gate {
    /// Discovery has not answered yet.
    #[default]
    Pending,
    Present,
    /// Not installed, or discovery failed.
    Absent,
}

/// Approval-gate discovery: what is known so far, and which request may
/// still change it.
#[derive(Debug, Default)]
pub(crate) struct GateDiscovery {
    gate: Gate,
    generation: u64,
}

impl GateDiscovery {
    pub(crate) fn gate(&self) -> Gate {
        self.gate
    }

    /// A discovery request goes out: only its answer applies from now on.
    pub(crate) fn request(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// A discovery answer: `Ok(true)` the gate runs, `Ok(false)` it does
    /// not. A superseded request's answer, success or failure, changes
    /// nothing. A failure of the latest one changes nothing either: an
    /// unknown gate stays unknown (a recorded choice keeps holding), a known
    /// one stays known.
    pub(crate) fn answer(&mut self, generation: u64, result: Result<bool, ()>) -> Discovery {
        if generation != self.generation {
            return Discovery::Ignored;
        }
        match result {
            Ok(true) => self.gate = Gate::Present,
            Ok(false) => self.gate = Gate::Absent,
            Err(()) if self.gate == Gate::Pending => return Discovery::StillPending,
            Err(()) => return Discovery::Ignored,
        }
        Discovery::Applied
    }
}

/// What follows a mode write's answer for the session's held messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterWrite {
    /// They may go out.
    Release,
    /// They stay, editable, and nothing goes out on its own: the chosen
    /// mode could not be set and no newer choice waits.
    Stall,
    /// Nothing waits on it: the failure is only reported.
    Report,
}

/// What a discovery answer did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Discovery {
    /// The latest request answered: the gate is known now.
    Applied,
    /// The latest request failed while the gate is still unknown: the only
    /// answer worth a notice.
    StillPending,
    /// Superseded, or a failure that leaves a known gate as it was.
    Ignored,
}

/// What a message to a session does about the session's recorded choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModeGate {
    /// No recorded choice: it goes out at once.
    Send,
    /// The gate runs: the choice is written first and the message waits
    /// for its confirmation.
    Write,
    /// The choice cannot be applied yet (discovery pending) or at all (no
    /// gate): the message stays held, never sent under another mode.
    Hold,
    /// A conversation opened with no message in it and no choice made in
    /// this run: its first message stays held until one is (or the gate is
    /// known to be absent), so it never goes out under a weaker mode by
    /// default.
    Pick,
}

/// The notice for a message held in the `Pick` state.
pub(crate) const PICK_NOTICE: &str = "Pick a permission mode (Shift-Tab or :perm <mode>) before the first message of this conversation";

pub(crate) fn mode_gate(chosen: bool, gate: Gate) -> ModeGate {
    match (chosen, gate) {
        (false, _) => ModeGate::Send,
        (true, Gate::Present) => ModeGate::Write,
        (true, _) => ModeGate::Hold,
    }
}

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
    /// New conversations' chosen modes not confirmed yet, by session.
    chosen: HashMap<String, String>,
    /// Sessions whose first message needs its chosen mode set first.
    needed: HashSet<String>,
    /// Sessions whose latest issued write was confirmed.
    confirmed: HashSet<String>,
    /// Deleted sessions: a late answer for one changes nothing.
    forgotten: HashSet<String>,
    /// Conversations opened with no message in them (see `await_pick`),
    /// whose first message waits for an explicit choice.
    awaiting: HashSet<String>,
    /// Sessions whose choice was cleared with `:perm off`, and no new one
    /// made since: their messages go out without a write.
    cleared: HashSet<String>,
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

    /// The mode chosen for a new conversation that is not confirmed yet.
    pub(crate) fn chosen(&self, session_id: &str) -> Option<&str> {
        self.chosen.get(session_id).map(String::as_str)
    }

    /// Whether the session's next message must wait for its chosen mode.
    pub(crate) fn needs_mode(&self, session_id: &str) -> bool {
        self.chosen.contains_key(session_id) || self.needed.contains(session_id)
    }

    /// Whether the session's first message waits for an explicit choice.
    pub(crate) fn awaits_pick(&self, session_id: &str) -> bool {
        self.awaiting.contains(session_id)
    }

    /// A conversation was opened that this run did not create, and it may
    /// have no message yet: its first message waits for a mode chosen in
    /// this run (Shift-Tab, `:perm <mode>`) or for `:perm off`. A session
    /// that already had a choice or a write in this run keeps it.
    pub(crate) fn await_pick(&mut self, session_id: &str) {
        if !self.needs_mode(session_id)
            && !self.cleared.contains(session_id)
            && !self.latest.contains_key(session_id)
        {
            self.awaiting.insert(session_id.to_string());
        }
    }

    /// The conversation turned out to have messages: nothing waits.
    pub(crate) fn release_pick(&mut self, session_id: &str) {
        self.awaiting.remove(session_id);
    }

    /// What a message to the session does about its mode, given what is
    /// known of the gate: `mode_gate`, plus the wait for a first choice.
    pub(crate) fn gate_for(&self, session_id: &str, gate: Gate) -> ModeGate {
        if self.awaits_pick(session_id) && !self.needs_mode(session_id) && gate != Gate::Absent {
            return ModeGate::Pick;
        }
        mode_gate(self.needs_mode(session_id), gate)
    }

    /// The mode picked before the conversation had an id is now its own.
    pub(crate) fn pick(&mut self, session_id: &str, mode: &str) {
        self.chosen.insert(session_id.to_string(), mode.to_string());
    }

    /// Number a write going on the wire now and mark it in flight.
    fn issue(&mut self, session_id: &str) -> u64 {
        self.seq += 1;
        self.latest.insert(session_id.to_string(), self.seq);
        self.in_flight.insert(session_id.to_string());
        self.confirmed.remove(session_id);
        self.seq
    }

    /// The session's first message waits for its chosen mode. With
    /// `reserve`, its write is pending from now on (no write is on the wire
    /// yet), so a choice made meanwhile waits for it.
    pub(crate) fn need(&mut self, session_id: &str, reserve: bool) {
        self.needed.insert(session_id.to_string());
        if reserve {
            self.reserved.insert(session_id.to_string());
        }
    }

    /// The reserved write starts now, with the session's newest choice: the
    /// one queued since the reservation, else its chosen mode. `None` when
    /// the session has neither: nothing is written, and its first message
    /// must not go out (`ready` says so).
    pub(crate) fn begin(&mut self, session_id: &str) -> Option<(String, u64)> {
        self.reserved.remove(session_id);
        let mode = self
            .queued
            .remove(session_id)
            .or_else(|| self.chosen.get(session_id).cloned())?;
        Some((mode, self.issue(session_id)))
    }

    /// The reservation ends without a write (a skill did not load), and
    /// nothing waits for the mode now. A choice made meanwhile is the
    /// person's own request: it goes out now, numbered.
    pub(crate) fn cancel(&mut self, session_id: &str) -> Option<(String, u64)> {
        self.reserved.remove(session_id);
        self.needed.remove(session_id);
        if self.in_flight.contains(session_id) {
            return None;
        }
        let mode = self.queued.remove(session_id)?;
        Some((mode, self.issue(session_id)))
    }

    /// An explicit choice of `mode` for the session. It becomes the chosen
    /// mode of a conversation still waiting for one, and of one whose first
    /// message has not gone out (`unsent`): its next send then needs this
    /// choice confirmed. `Some(number)`: issue it now. `None`: a write is
    /// pending, so it waits behind that one; a later choice replaces it.
    pub(crate) fn choose(&mut self, session_id: &str, mode: &str, unsent: bool) -> Option<u64> {
        // A new choice after `:perm off` needs its own confirmation.
        self.cleared.remove(session_id);
        // The first choice of a reopened conversation is the one its first
        // message waits for: it is confirmed like a new conversation's.
        let waited = self.awaiting.remove(session_id);
        if unsent || waited || self.needs_mode(session_id) {
            self.pick(session_id, mode);
        }
        if self.busy(session_id) {
            self.queued.insert(session_id.to_string(), mode.to_string());
            return None;
        }
        Some(self.issue(session_id))
    }

    /// The session's write on the wire settled with `ok`. When it was the
    /// session's latest choice and it succeeded, that choice is confirmed.
    /// Returns the queued choice now issued, with its number.
    pub(crate) fn settle(&mut self, session_id: &str, ok: bool) -> Option<(String, u64)> {
        if self.forgotten.contains(session_id) {
            return None;
        }
        self.in_flight.remove(session_id);
        self.last_ok.insert(session_id.to_string(), ok);
        if self.reserved.contains(session_id) {
            // A reserved write takes the queued choice when it begins.
            return None;
        }
        match self.queued.remove(session_id) {
            Some(mode) => Some((mode, self.issue(session_id))),
            None => {
                if ok {
                    self.confirmed.insert(session_id.to_string());
                    self.chosen.remove(session_id);
                }
                None
            }
        }
    }

    /// Whether a message waiting for the session's mode may go out: `None`
    /// while a write is pending. For a session whose first message needs its
    /// chosen mode, only a confirmed latest write is success; "no write
    /// happened" is not. Other sessions send unless the last write failed.
    pub(crate) fn ready(&self, session_id: &str) -> Option<bool> {
        // A deleted conversation takes nothing any more.
        if self.forgotten.contains(session_id) {
            return Some(false);
        }
        // `:perm off`: no write to wait for, and none of the cleared
        // choice's failures counts, until a new choice is made.
        if self.cleared.contains(session_id) {
            return Some(true);
        }
        if self.busy(session_id) || self.has_queued(session_id) {
            return None;
        }
        if self.needed.contains(session_id) {
            return Some(self.confirmed.contains(session_id));
        }
        Some(self.last_ok.get(session_id).copied().unwrap_or(true))
    }

    /// The first message went out under the confirmed mode: later ones do
    /// not wait any more.
    pub(crate) fn released(&mut self, session_id: &str) {
        self.needed.remove(session_id);
    }

    /// Whether `seq` is the session's latest issued write: only its
    /// confirmation may set the mode the status line shows.
    pub(crate) fn is_latest(&self, session_id: &str, seq: u64) -> bool {
        self.latest.get(session_id) == Some(&seq)
    }

    /// What a mode write's answer means for the session's held messages,
    /// once any newer choice it was holding back went out. `ok`: the write
    /// succeeded; `held`: messages wait.
    pub(crate) fn after_write(&self, session_id: &str, ok: bool, held: bool) -> AfterWrite {
        // A failed write of a choice cleared with `:perm off` no longer
        // applies: it releases them like a success, without a word.
        if ok || self.cleared.contains(session_id) {
            return AfterWrite::Release;
        }
        if held && !self.busy(session_id) {
            AfterWrite::Stall
        } else {
            AfterWrite::Report
        }
    }

    /// `:perm off`: the session's recorded choice is dropped, so its
    /// messages no longer wait for a mode.
    pub(crate) fn clear_choice(&mut self, session_id: &str) {
        self.chosen.remove(session_id);
        self.awaiting.remove(session_id);
        self.needed.remove(session_id);
        self.queued.remove(session_id);
        // The release decision knows it: what was prepared or held goes out
        // without a write, and a failure of the cleared choice is not one.
        self.last_ok.remove(session_id);
        self.cleared.insert(session_id.to_string());
    }

    /// The session is gone.
    pub(crate) fn forget(&mut self, session_id: &str) {
        self.latest.remove(session_id);
        self.in_flight.remove(session_id);
        self.reserved.remove(session_id);
        self.queued.remove(session_id);
        self.last_ok.remove(session_id);
        self.chosen.remove(session_id);
        self.needed.remove(session_id);
        self.confirmed.remove(session_id);
        self.cleared.remove(session_id);
        self.awaiting.remove(session_id);
        self.forgotten.insert(session_id.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::{AfterWrite, Discovery, Gate, GateDiscovery, ModeGate, ModeWrites, mode_gate};

    #[test]
    fn a_failed_write_of_a_cleared_choice_releases_like_a_success() {
        let mut writes = ModeWrites::default();
        // `full` is being written when the person runs `:perm off`.
        assert!(writes.choose("s", "full", true).is_some());
        writes.clear_choice("s");
        writes.settle("s", false);
        let cleared = writes.after_write("s", false, true);
        // Without `:perm off`, the same failure stalls held messages.
        let mut other = ModeWrites::default();
        assert!(other.choose("s", "full", true).is_some());
        other.settle("s", false);
        assert_eq!(
            (
                cleared,
                other.after_write("s", false, true),
                other.after_write("s", false, false),
                other.after_write("s", true, true)
            ),
            (
                AfterWrite::Release,
                AfterWrite::Stall,
                AfterWrite::Report,
                AfterWrite::Release
            )
        );
    }

    #[test]
    fn perm_off_releases_even_after_its_choice_failed_until_a_new_choice() {
        let mut writes = ModeWrites::default();
        // The first message's write for `full` failed: nothing went out.
        writes.pick("s", "full");
        writes.need("s", true);
        writes.begin("s");
        writes.settle("s", false);
        let failed = writes.ready("s");
        // The message is retried, and `:perm off` comes while its skills
        // resolve: no write, and it goes out.
        writes.need("s", true);
        writes.clear_choice("s");
        let write = writes.begin("s");
        let cleared = writes.ready("s");
        // A new choice before the release needs its own confirmation.
        let issued = writes.choose("s", "auto", true).is_some();
        let pending = writes.ready("s");
        writes.settle("s", false);
        assert_eq!(
            (failed, write, cleared, issued, pending, writes.ready("s")),
            (Some(false), None, Some(true), true, None, Some(false))
        );
    }

    #[test]
    fn only_the_latest_discovery_answer_applies_and_a_failure_keeps_holding() {
        let mut discovery = GateDiscovery::default();
        let first = discovery.request();
        let second = discovery.request();
        // The first request answers late, success or failure: ignored.
        let stale = (
            discovery.answer(first, Ok(true)),
            discovery.answer(first, Err(())),
        );
        // The latest one fails: the gate stays unknown.
        let failed = discovery.answer(second, Err(()));
        let gate = discovery.gate();
        assert_eq!(
            (
                stale,
                failed,
                gate,
                mode_gate(true, gate),
                mode_gate(false, gate)
            ),
            (
                (Discovery::Ignored, Discovery::Ignored),
                Discovery::StillPending,
                Gate::Pending,
                ModeGate::Hold,
                ModeGate::Send
            )
        );
    }

    #[test]
    fn a_failed_rediscovery_leaves_a_known_gate_alone() {
        let mut discovery = GateDiscovery::default();
        let first = discovery.request();
        let found = discovery.answer(first, Ok(true));
        // :reload asks again, and that request fails.
        let again = discovery.request();
        let failed = discovery.answer(again, Err(()));
        assert_eq!(
            (found, failed, discovery.gate()),
            (Discovery::Applied, Discovery::Ignored, Gate::Present)
        );
    }

    #[test]
    fn a_recorded_choice_holds_its_send_until_the_gate_is_known() {
        let gates = [Gate::Pending, Gate::Present, Gate::Absent];
        assert_eq!(
            (
                gates.map(|gate| mode_gate(true, gate)),
                gates.map(|gate| mode_gate(false, gate))
            ),
            (
                [ModeGate::Hold, ModeGate::Write, ModeGate::Hold],
                [ModeGate::Send, ModeGate::Send, ModeGate::Send]
            )
        );
    }

    #[test]
    fn a_reopened_empty_conversation_waits_for_its_first_choice() {
        let mut writes = ModeWrites::default();
        writes.await_pick("s");
        let waiting = [Gate::Pending, Gate::Present, Gate::Absent].map(|g| writes.gate_for("s", g));
        // The first choice is recorded, so its write is confirmed first.
        let seq = writes.choose("s", "manual", false);
        let chosen = writes.gate_for("s", Gate::Present);
        writes.settle("s", true);
        assert_eq!(
            (waiting, seq, chosen, writes.gate_for("s", Gate::Present)),
            (
                [ModeGate::Pick, ModeGate::Pick, ModeGate::Send],
                Some(1),
                ModeGate::Write,
                ModeGate::Send
            )
        );
    }

    #[test]
    fn a_session_that_chose_or_cleared_or_has_messages_does_not_wait() {
        let mut writes = ModeWrites::default();
        writes.choose("chose", "auto", false);
        writes.await_pick("chose");
        writes.pick("picked", "auto");
        writes.await_pick("picked");
        writes.clear_choice("cleared");
        writes.await_pick("cleared");
        writes.await_pick("full");
        writes.release_pick("full");
        let waits = ["chose", "picked", "cleared", "full"].map(|id| writes.awaits_pick(id));
        assert_eq!(waits, [false; 4]);
    }

    #[test]
    fn perm_off_releases_a_reopened_conversation() {
        let mut writes = ModeWrites::default();
        writes.await_pick("s");
        let before = writes.gate_for("s", Gate::Present);
        writes.clear_choice("s");
        assert_eq!(
            (
                before,
                writes.gate_for("s", Gate::Present),
                writes.ready("s")
            ),
            (ModeGate::Pick, ModeGate::Send, Some(true))
        );
    }

    #[test]
    fn perm_off_releases_a_session_held_for_a_mode_without_a_gate() {
        let mut writes = ModeWrites::default();
        writes.pick("s", "auto");
        let before = mode_gate(writes.needs_mode("s"), Gate::Absent);
        writes.clear_choice("s");
        assert_eq!(
            (
                before,
                mode_gate(writes.needs_mode("s"), Gate::Absent),
                writes.ready("s")
            ),
            (ModeGate::Hold, ModeGate::Send, Some(true))
        );
    }

    /// What the status line shows after a confirmation, as `App` decides it.
    fn confirm(writes: &ModeWrites, shown: &mut Option<String>, seq: u64, mode: &str) {
        if writes.is_latest("s", seq) {
            *shown = Some(mode.to_string());
        }
    }

    /// A new conversation with `mode` chosen submits its first message.
    fn first_message(writes: &mut ModeWrites, session_id: &str, mode: &str) {
        writes.pick(session_id, mode);
        writes.need(session_id, true);
    }

    #[test]
    fn a_first_send_waits_for_its_own_mode_while_another_conversation_picks_one() {
        let mut writes = ModeWrites::default();
        // A's first message resolves a skill, with `full` chosen for A.
        first_message(&mut writes, "a", "full");
        // The person starts conversation B and picks `manual` there.
        writes.pick("b", "manual");
        // A's skills resolved: A's write is A's choice.
        let Some((mode, _)) = writes.begin("a") else {
            panic!("A lost its chosen mode");
        };
        assert_eq!((mode.as_str(), writes.ready("a")), ("full", None));
        writes.settle("a", true);
        assert_eq!(
            (writes.ready("a"), writes.chosen("a"), writes.chosen("b")),
            (Some(true), None, Some("manual"))
        );
    }

    #[test]
    fn a_session_that_reserved_a_write_and_has_no_confirmed_write_never_sends() {
        // No mode can be found for it: nothing is written, nothing sent.
        let mut lost = ModeWrites::default();
        lost.need("a", true);
        assert_eq!(lost.begin("a"), None);
        // Its write failed: nothing sent, and the mode stays retryable.
        let mut failed = ModeWrites::default();
        first_message(&mut failed, "a", "full");
        failed.begin("a");
        failed.settle("a", false);
        assert_eq!(
            (lost.ready("a"), failed.ready("a"), failed.chosen("a")),
            (Some(false), Some(false), Some("full"))
        );
    }

    #[test]
    fn an_explicit_choice_before_the_first_send_needs_its_confirmation() {
        let mut writes = ModeWrites::default();
        // A new conversation with no mode chosen; its first message failed
        // (a skill did not load), so it has not gone out. The person picks
        // `auto`, and that write fails.
        assert!(writes.choose("s", "auto", true).is_some());
        writes.settle("s", false);
        let after_failure = (
            writes.needs_mode("s"),
            writes.chosen("s").map(str::to_string),
        );
        // Picked again, and confirmed: no second write is forced.
        assert!(writes.choose("s", "auto", true).is_some());
        writes.settle("s", true);
        assert_eq!(
            (after_failure, writes.needs_mode("s")),
            ((true, Some("auto".to_string())), false)
        );
    }

    #[test]
    fn a_deleted_session_is_never_ready_even_when_its_write_lands() {
        let mut writes = ModeWrites::default();
        first_message(&mut writes, "s", "full");
        writes.begin("s");
        // The conversation is deleted while its write is on the wire.
        writes.forget("s");
        let issued = writes.settle("s", true);
        assert_eq!((issued, writes.ready("s")), (None, Some(false)));
    }

    #[test]
    fn a_retry_after_a_confirmed_explicit_choice_sends_without_another_write() {
        let mut writes = ModeWrites::default();
        first_message(&mut writes, "s", "full");
        writes.begin("s");
        writes.settle("s", false);
        // The person picks `auto` for this conversation, and it is set.
        assert!(writes.choose("s", "auto", false).is_some());
        writes.settle("s", true);
        // The retried first message finds the mode already confirmed.
        writes.need("s", true);
        assert_eq!((writes.begin("s"), writes.ready("s")), (None, Some(true)));
    }

    #[test]
    fn the_first_send_waits_for_a_choice_made_while_its_skills_load() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        first_message(&mut writes, "s", "full");
        assert_eq!(writes.choose("s", "manual", false), None);
        assert_eq!(writes.ready("s"), None);
        // Skills resolved: the write takes the newest choice, not `full`.
        let Some((mode, seq)) = writes.begin("s") else {
            panic!("no write began");
        };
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
        first_message(&mut writes, "s", "full");
        let Some((full, first)) = writes.begin("s") else {
            panic!("no write began");
        };
        assert_eq!(writes.choose("s", "manual", false), None);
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
        first_message(&mut writes, "s", "full");
        assert_eq!(writes.ready("s"), None);
        let mode = writes.begin("s").map(|(mode, _)| mode);
        assert_eq!((mode.as_deref(), writes.ready("s")), (Some("full"), None));
        writes.settle("s", true);
        assert_eq!(writes.ready("s"), Some(true));
    }

    #[test]
    fn a_skill_failure_does_not_supersede_a_pending_explicit_choice() {
        let mut writes = ModeWrites::default();
        let mut shown = None;
        first_message(&mut writes, "s", "auto");
        assert_eq!(writes.choose("s", "full", false), None);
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
        let Some(explicit) = writes.choose("s", "auto", false) else {
            panic!("an idle session issues a choice at once");
        };
        writes.settle("s", true);
        writes.need("s", true);
        assert_eq!(writes.cancel("s"), None);
        assert!(writes.is_latest("s", explicit));
    }
}
