//! Route the graphics query's framed reply before keys reach the editor.
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::event::AppEvent;

/// Every graphics reply opens with this APC introducer.
const INTRO: &[u8] = b"\x1b_G";
/// The control data of the reply to our own query.
const QUERY_ID: &[u8] = b"i=31";
const END: &[u8] = b"\x1b\\";
/// Control data kept per reply: enough to compare it with `QUERY_ID`.
const CONTROL_CAP: usize = 8;
/// A lone Esc can also be a real shortcut, and any introducer prefix can be
/// typed: give a split prefix a short lookahead, then hand it over.
const PREFIX_WAIT: Duration = Duration::from_millis(30);
/// A reply whose terminator never comes would swallow every later key: it
/// is dropped this long after its last byte, and its late rest is swallowed
/// for this long again.
const REPLY_WAIT: Duration = Duration::from_millis(500);
/// How often the reader wakes with nothing held.
const IDLE_WAIT: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(crate) struct Input {
    /// Introducer bytes matched so far.
    matched: usize,
    /// What is held back, in arrival order: an introducer prefix, then the
    /// whole reply, and the events that came behind them.
    held: Vec<Held>,
    reply: Option<Reply>,
    /// A recognized reply stalled: its late rest is swallowed up to `ESC \`
    /// until the deadline. Holds whether the last byte was an Esc.
    tail: Option<bool>,
    /// When the current wait ends: the held input's, or the tail's.
    deadline: Option<Instant>,
}

/// One held input event.
enum Held {
    /// A key whose byte may belong to a reply.
    Byte(KeyEvent),
    /// An event that cannot: it must not overtake the keys before it.
    Later(Event),
}

/// The bytes after the introducer.
#[derive(Default)]
struct Reply {
    /// The control data before `;`, capped at `CONTROL_CAP` bytes.
    control: Vec<u8>,
    /// The message after `;`: three bytes tell "OK" from any error.
    status: Option<Vec<u8>>,
    escape: bool,
}

impl Reply {
    /// A key and its `=` follow the introducer: from here on the bytes are a
    /// graphics reply, and they never become keys.
    fn recognized(&self) -> bool {
        self.status.is_some() || self.control.len() >= 2
    }

    /// Whether `bytes` go on with a reply not recognized yet: a key letter,
    /// then its `=`. Anything else means the held keys were typed.
    fn continues(&self, bytes: &[u8]) -> bool {
        match (self.control.as_slice(), bytes) {
            ([], [byte]) => byte.is_ascii_alphabetic(),
            ([_], [byte]) => *byte == b'=',
            _ => false,
        }
    }

    fn push(&mut self, byte: u8) {
        self.escape = byte == 0x1b;
        if self.escape {
            return;
        }
        if let Some(status) = &mut self.status {
            if status.len() < 3 {
                status.push(byte);
            }
        } else if byte == b';' {
            self.status = Some(Vec::new());
        } else if self.control.len() < CONTROL_CAP {
            self.control.push(byte);
        }
    }

    /// The terminal accepted our own query.
    fn confirms_query(&self) -> bool {
        self.control == QUERY_ID && self.status.as_deref() == Some(&b"OK"[..])
    }
}

/// Whether `bytes` end an APC string, given whether an Esc came just before.
fn terminates(escape: bool, bytes: &[u8]) -> bool {
    bytes == END || (escape && bytes == b"\\")
}

/// The byte a key adds to a reply, and whether it came as an Alt chord:
/// crossterm decodes `ESC _` and `ESC \` as Alt chords when both bytes arrive
/// in one read, and a split delivery produces separate keys.
fn reply_byte(key: &KeyEvent) -> Option<(u8, bool)> {
    if key.kind == KeyEventKind::Release {
        return None;
    }
    let modifiers = key.modifiers - KeyModifiers::SHIFT;
    let alt = modifiers == KeyModifiers::ALT;
    match key.code {
        KeyCode::Esc if modifiers.is_empty() => Some((0x1b, false)),
        KeyCode::Char(c) if (' '..='~').contains(&c) && (alt || modifiers.is_empty()) => {
            Some((c as u8, alt))
        }
        _ => None,
    }
}

impl Input {
    pub(crate) fn poll_timeout(&self) -> Duration {
        self.timeout_at(Instant::now())
    }

    fn timeout_at(&self, now: Instant) -> Duration {
        self.deadline.map_or(IDLE_WAIT, |deadline| {
            deadline.saturating_duration_since(now)
        })
    }

    /// The reader's poll timed out: settle every wait that ended.
    pub(crate) fn idle(&mut self, emit: impl FnMut(AppEvent)) {
        self.idle_at(Instant::now(), emit);
    }

    fn idle_at(&mut self, now: Instant, mut emit: impl FnMut(AppEvent)) {
        while let Some(deadline) = self.deadline.filter(|deadline| *deadline <= now) {
            self.expire(deadline, &mut emit);
        }
    }

    /// The wait that ended at `deadline` is over. Held keys that may be
    /// typing go to the app; a recognized reply is dropped instead, and its
    /// late rest is expected for one more wait, an Esc the read ended with
    /// still pending so that a late `\` closes it.
    fn expire(&mut self, deadline: Instant, emit: impl FnMut(AppEvent)) {
        if self.tail.take().is_some() {
            self.deadline = None;
        } else if let Some(reply) = self.reply.as_ref().filter(|reply| reply.recognized()) {
            let escape = reply.escape;
            self.release(emit);
            self.tail = Some(escape);
            self.deadline = Some(deadline + REPLY_WAIT);
        } else {
            self.replay(emit);
        }
    }

    /// Drop the held reply, whose keys were the terminal's, and give the
    /// events that waited behind it to the app, in arrival order.
    fn release(&mut self, mut emit: impl FnMut(AppEvent)) {
        self.matched = 0;
        self.reply = None;
        self.deadline = None;
        for held in self.held.drain(..) {
            if let Held::Later(event) = held {
                emit(AppEvent::Input(event));
            }
        }
    }

    /// Give everything held to the app, in arrival order, and stop waiting
    /// for a reply.
    fn replay(&mut self, mut emit: impl FnMut(AppEvent)) {
        self.matched = 0;
        self.reply = None;
        self.deadline = None;
        for held in self.held.drain(..) {
            emit(AppEvent::Input(match held {
                Held::Byte(key) => Event::Key(key),
                Held::Later(event) => event,
            }));
        }
    }

    pub(crate) fn route(&mut self, event: Event, emit: impl FnMut(AppEvent)) {
        self.route_at(event, Instant::now(), emit);
    }

    fn route_at(&mut self, event: Event, now: Instant, mut emit: impl FnMut(AppEvent)) {
        // A busy reader may not have idled since a wait ended: settle it
        // before this event.
        self.idle_at(now, &mut emit);
        let byte = match &event {
            Event::Key(key) => reply_byte(key).map(|(byte, alt)| (*key, byte, alt)),
            _ => None,
        };
        let Some((key, byte, alt)) = byte else {
            self.pass(event, emit);
            return;
        };
        let chord = [0x1b, byte];
        let bytes = if alt { &chord[..] } else { &chord[1..] };
        if let Some(escape) = self.tail {
            // The late rest of a dropped reply, up to its terminator.
            if terminates(escape, bytes) {
                self.tail = None;
                self.deadline = None;
            } else {
                self.tail = Some(bytes == b"\x1b");
            }
            return;
        }
        if let Some(reply) = &mut self.reply {
            let recognized = reply.recognized();
            if recognized && terminates(reply.escape, bytes) {
                let confirmed = reply.confirms_query();
                // What waited behind the reply arrived before its end.
                self.release(&mut emit);
                if confirmed {
                    emit(AppEvent::KittyGraphics);
                }
                return;
            }
            if recognized || reply.continues(bytes) {
                for &byte in bytes {
                    reply.push(byte);
                }
                let wait = if reply.recognized() {
                    REPLY_WAIT
                } else {
                    PREFIX_WAIT
                };
                self.held.push(Held::Byte(key));
                self.deadline = Some(now + wait);
                return;
            }
            // Not a reply after all: the held keys were typed.
            self.replay(&mut emit);
        } else if !INTRO[self.matched..].starts_with(bytes) {
            self.replay(&mut emit);
        }
        if INTRO[self.matched..].starts_with(bytes) {
            self.held.push(Held::Byte(key));
            self.matched += bytes.len();
            if self.matched == INTRO.len() {
                self.matched = 0;
                self.reply = Some(Reply::default());
            }
            self.deadline = Some(now + PREFIX_WAIT);
        } else {
            emit(AppEvent::Input(event));
        }
    }

    /// An event that cannot belong to a reply. Behind held reply input it
    /// waits its turn, so it never overtakes the keys held before it; typed
    /// input after an ambiguous prefix ends the hold, the prefix first.
    fn pass(&mut self, event: Event, mut emit: impl FnMut(AppEvent)) {
        // Paste already has its own terminal framing.
        let typed = match &event {
            Event::Key(key) => key.kind != KeyEventKind::Release,
            Event::Paste(_) | Event::Mouse(_) => true,
            _ => false,
        };
        if typed && self.reply.is_some() {
            self.held.push(Held::Later(event));
            return;
        }
        if typed && !self.held.is_empty() {
            self.replay(&mut emit);
        }
        emit(AppEvent::Input(event));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: char, alt: bool) -> Event {
        let modifiers = if alt {
            KeyModifiers::ALT
        } else {
            KeyModifiers::NONE
        };
        Event::Key(KeyEvent::new(KeyCode::Char(c), modifiers))
    }

    fn esc() -> Event {
        Event::Key(KeyCode::Esc.into())
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn graphics_reply_arriving_after_typing_and_across_reads_stays_out_of_input() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        let paste = Event::Paste("literal Gi=31;OK".into());
        input.route_at(paste.clone(), t, &mut emit);
        input.idle_at(t + ms(200), &mut emit);
        input.route_at(esc(), t, &mut emit);
        for c in "_Gi=31;O".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        input.idle_at(t + ms(100), &mut emit);
        input.route_at(Event::Resize(80, 24), t + ms(100), &mut emit);
        input.route_at(key('K', false), t + ms(100), &mut emit);
        input.route_at(esc(), t + ms(100), &mut emit);
        input.idle_at(t + ms(200), &mut emit);
        input.route_at(key('\\', false), t + ms(200), &mut emit);
        input.route_at(key('!', false), t + ms(200), &mut emit);
        assert!(
            matches!(&events[..], [AppEvent::Input(p), AppEvent::Input(Event::Resize(80, 24)), AppEvent::KittyGraphics, AppEvent::Input(k)]
            if p == &paste && k == &key('!', false))
        );
    }

    #[test]
    fn error_reply_is_consumed_and_similar_user_input_is_preserved() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut forwarded = Vec::new();
        let mut emit = |event| match event {
            AppEvent::Input(event) => forwarded.push(event),
            _ => panic!("unexpected graphics confirmation"),
        };
        input.route_at(key('_', true), t, &mut emit);
        for c in "Gi=31;EINVAL: invalid data".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        input.route_at(key('\\', true), t, &mut emit);
        // Ordinary text, an unrelated Alt chord and a lone Esc are user input.
        let mut user: Vec<_> = "Gi=31;OK".chars().map(|c| key(c, false)).collect();
        user.extend([key('_', true), key('x', false), esc()]);
        for event in user.iter().cloned() {
            input.route_at(event, t, &mut emit);
        }
        input.idle_at(t + PREFIX_WAIT, &mut emit);
        assert_eq!(forwarded, user);
    }

    /// The input events among `events`; a graphics confirmation fails.
    fn inputs(events: Vec<AppEvent>) -> Vec<Event> {
        events
            .into_iter()
            .map(|event| match event {
                AppEvent::Input(event) => event,
                _ => panic!("unexpected graphics confirmation"),
            })
            .collect()
    }

    #[test]
    fn a_header_prefix_goes_to_the_app_after_the_short_wait() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut early = Vec::new();
        input.route_at(key('_', true), t, |e| early.push(e));
        input.route_at(key('G', false), t + ms(10), |e| early.push(e));
        let left = input.timeout_at(t + ms(20));
        input.idle_at(t + ms(20), |e| early.push(e));
        let mut late = Vec::new();
        input.idle_at(t + ms(40), |e| late.push(e));
        input.route_at(key('i', false), t + ms(50), |e| late.push(e));
        assert_eq!(
            (left, early.len(), inputs(late)),
            (
                ms(20),
                0,
                vec![key('_', true), key('G', false), key('i', false)]
            )
        );
    }

    #[test]
    fn a_late_terminator_after_a_stalled_reply_ending_in_esc_closes_the_tail() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        input.route_at(esc(), t, &mut emit);
        for c in "_Gi=31;OK".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        // The read ended with the Esc of the terminator.
        input.route_at(esc(), t, &mut emit);
        input.idle_at(t + REPLY_WAIT, &mut emit);
        input.route_at(key('\\', false), t + ms(600), &mut emit);
        input.route_at(key('a', false), t + ms(650), &mut emit);
        assert_eq!(inputs(events), vec![key('a', false)]);
    }

    #[test]
    fn a_stalled_reply_is_dropped_and_its_late_rest_swallowed() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        input.route_at(esc(), t, &mut emit);
        for c in "_Gi=31;O".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        // Each byte of the reply restarts its wait.
        input.route_at(key('K', false), t + ms(400), &mut emit);
        input.idle_at(t + ms(600), &mut emit);
        input.idle_at(t + ms(900), &mut emit);
        input.route_at(esc(), t + ms(1000), &mut emit);
        input.route_at(key('\\', false), t + ms(1000), &mut emit);
        input.route_at(key('a', false), t + ms(1050), &mut emit);
        assert_eq!(inputs(events), vec![key('a', false)]);
    }

    #[test]
    fn the_late_rest_of_a_stalled_reply_is_expected_for_one_more_wait() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        input.route_at(key('_', true), t, &mut emit);
        for c in "Gi=31;O".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        input.idle_at(t + REPLY_WAIT, &mut emit);
        input.route_at(key('K', false), t + ms(600), &mut emit);
        let left = input.timeout_at(t + ms(600));
        input.route_at(key('b', false), t + ms(1000), &mut emit);
        assert_eq!((left, inputs(events)), (ms(400), vec![key('b', false)]));
    }

    #[test]
    fn a_reply_to_another_image_is_consumed_without_confirming() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        input.route_at(key('_', true), t, &mut emit);
        for c in "Gi=7;OK".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        input.route_at(key('\\', true), t, &mut emit);
        input.idle_at(t + ms(2000), &mut emit);
        assert!(events.is_empty());
    }

    #[test]
    fn an_introducer_with_a_key_letter_but_no_equals_is_typing() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let sent = [key('_', true), key('G', false), key('x', false)];
        for event in sent.iter().cloned() {
            input.route_at(event, t, |e| events.push(e));
        }
        input.idle_at(t + PREFIX_WAIT, |e| events.push(e));
        assert_eq!(inputs(events), sent);
    }

    #[test]
    fn input_after_an_expired_wait_goes_straight_to_the_app() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        input.route_at(esc(), t, |e| events.push(e));
        // No idle in between: the reader was busy with other events.
        for c in "_Gi=31;OK".chars() {
            input.route_at(key(c, false), t + ms(100), |e| events.push(e));
        }
        let mut sent = vec![esc()];
        sent.extend("_Gi=31;OK".chars().map(|c| key(c, false)));
        assert_eq!(inputs(events), sent);
    }

    #[test]
    fn a_reply_split_across_reads_within_its_wait_is_accepted() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        input.route_at(key('_', true), t, &mut emit);
        for c in "Gi=31;".chars() {
            input.route_at(key(c, false), t + ms(20), &mut emit);
        }
        input.idle_at(t + ms(300), &mut emit);
        input.route_at(key('O', false), t + ms(450), &mut emit);
        input.route_at(key('K', false), t + ms(450), &mut emit);
        input.idle_at(t + ms(900), &mut emit);
        input.route_at(esc(), t + ms(900), &mut emit);
        input.route_at(key('\\', false), t + ms(1300), &mut emit);
        assert!(matches!(&events[..], [AppEvent::KittyGraphics]));
    }

    #[test]
    fn typing_behind_held_reply_input_keeps_its_order() {
        let t = Instant::now();
        let mut input = Input::default();
        let sent = [
            key('_', true),
            key('G', false),
            key('x', false),
            Event::Key(KeyCode::Backspace.into()),
            Event::Paste("p".into()),
        ];
        let mut early = Vec::new();
        for event in sent.iter().cloned() {
            input.route_at(event, t, |e| early.push(e));
        }
        let mut late = Vec::new();
        input.idle_at(t + PREFIX_WAIT, |e| late.push(e));
        assert_eq!((early.len(), inputs(late)), (0, sent.to_vec()));
    }

    #[test]
    fn events_behind_a_reply_reach_the_app_when_it_ends() {
        let t = Instant::now();
        let mut input = Input::default();
        let backspace = Event::Key(KeyCode::Backspace.into());
        let paste = Event::Paste("p".into());
        let mut early = Vec::new();
        input.route_at(key('_', true), t, |e| early.push(e));
        for c in "Gi=31;O".chars() {
            input.route_at(key(c, false), t, |e| early.push(e));
        }
        input.route_at(backspace.clone(), t, |e| early.push(e));
        input.route_at(paste.clone(), t, |e| early.push(e));
        input.route_at(key('K', false), t, |e| early.push(e));
        let mut late = Vec::new();
        input.route_at(key('\\', true), t, |e| late.push(e));
        assert!(
            early.is_empty()
                && matches!(&late[..], [AppEvent::Input(b), AppEvent::Input(p), AppEvent::KittyGraphics]
                if b == &backspace && p == &paste)
        );
    }

    #[test]
    fn events_behind_a_stalled_reply_outlive_it() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        let backspace = Event::Key(KeyCode::Backspace.into());
        input.route_at(key('_', true), t, &mut emit);
        for c in "Gi=31;O".chars() {
            input.route_at(key(c, false), t, &mut emit);
        }
        input.route_at(backspace.clone(), t, &mut emit);
        input.idle_at(t + REPLY_WAIT, &mut emit);
        input.route_at(key('K', false), t + ms(600), &mut emit);
        assert_eq!(inputs(events), vec![backspace]);
    }
}
