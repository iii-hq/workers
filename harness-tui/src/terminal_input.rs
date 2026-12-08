//! Route the graphics query's framed reply before keys reach the editor.
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::event::AppEvent;

const HEADER: &[u8] = b"\x1b_Gi=31;";
const END: &[u8] = b"\x1b\\";
/// A lone Esc can also be a real shortcut, and any header prefix can be
/// typed: give a split introducer a short lookahead, then hand it over.
const PREFIX_WAIT: Duration = Duration::from_millis(30);
/// A reply whose terminator never comes would swallow every later key: it
/// goes to the app this long after its last byte.
const REPLY_WAIT: Duration = Duration::from_millis(500);
/// How often the reader wakes with nothing held.
const IDLE_WAIT: Duration = Duration::from_millis(200);

#[derive(Default)]
pub(crate) struct Input {
    matched: usize,
    /// The keys held back: a header prefix, then the whole reply.
    keys: Vec<KeyEvent>,
    reply: Option<Reply>,
    /// When the held keys stop waiting for the rest of a reply.
    deadline: Option<Instant>,
}

#[derive(Default)]
struct Reply {
    // Three bytes suffice to distinguish "OK" from any error message.
    status: Vec<u8>,
    escape: bool,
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

    /// The reader's poll timed out: held keys whose wait ended go to the app.
    pub(crate) fn idle(&mut self, emit: impl FnMut(AppEvent)) {
        self.idle_at(Instant::now(), emit);
    }

    fn idle_at(&mut self, now: Instant, emit: impl FnMut(AppEvent)) {
        if self.deadline.is_some_and(|deadline| deadline <= now) {
            self.replay(emit);
        }
    }

    /// Give the held keys to the app, and stop waiting for a reply.
    fn replay(&mut self, mut emit: impl FnMut(AppEvent)) {
        self.matched = 0;
        self.reply = None;
        self.deadline = None;
        for key in self.keys.drain(..) {
            emit(AppEvent::Input(Event::Key(key)));
        }
    }

    pub(crate) fn route(&mut self, event: Event, emit: impl FnMut(AppEvent)) {
        self.route_at(event, Instant::now(), emit);
    }

    fn route_at(&mut self, event: Event, now: Instant, mut emit: impl FnMut(AppEvent)) {
        // A busy reader may not have idled since the wait ended: what was
        // held goes first, and this event goes straight to the app.
        self.idle_at(now, &mut emit);
        let Event::Key(key) = event else {
            // Paste already has its own terminal framing.
            if matches!(event, Event::Paste(_) | Event::Mouse(_)) && self.reply.is_none() {
                self.replay(&mut emit);
            }
            emit(AppEvent::Input(event));
            return;
        };
        // Crossterm decodes ESC _ and ESC \ as Alt chords when both bytes
        // arrive in one read. A split delivery produces separate key events.
        if key.kind == KeyEventKind::Release {
            emit(AppEvent::Input(event));
            return;
        }
        let modifiers = key.modifiers - KeyModifiers::SHIFT;
        let alt = modifiers == KeyModifiers::ALT;
        let byte = match key.code {
            KeyCode::Esc if modifiers.is_empty() => Some(0x1b),
            KeyCode::Char(c) if (' '..='~').contains(&c) && (alt || modifiers.is_empty()) => {
                Some(c as u8)
            }
            _ => None,
        };
        let Some(byte) = byte else {
            if self.reply.is_none() {
                self.replay(&mut emit);
            }
            emit(AppEvent::Input(event));
            return;
        };
        let chord = [0x1b, byte];
        let bytes = if alt { &chord[..] } else { &chord[1..] };
        if let Some(reply) = &mut self.reply {
            if bytes == END || (reply.escape && bytes == b"\\") {
                if reply.status == b"OK" {
                    emit(AppEvent::KittyGraphics);
                }
                self.reply = None;
                self.keys.clear();
                self.deadline = None;
            } else {
                reply.escape = bytes == b"\x1b";
                if !reply.escape && reply.status.len() < 3 {
                    reply.status.push(byte);
                }
                self.keys.push(key);
                self.deadline = Some(now + REPLY_WAIT);
            }
            return;
        }

        if !HEADER[self.matched..].starts_with(bytes) {
            self.replay(&mut emit);
        }
        if HEADER[self.matched..].starts_with(bytes) {
            self.keys.push(key);
            self.matched += bytes.len();
            if self.matched == HEADER.len() {
                self.matched = 0;
                self.reply = Some(Reply::default());
                self.deadline = Some(now + REPLY_WAIT);
            } else {
                self.deadline = Some(now + PREFIX_WAIT);
            }
        } else {
            emit(AppEvent::Input(event));
        }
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
    fn an_unterminated_reply_goes_to_the_app_after_its_wait() {
        let t = Instant::now();
        let mut input = Input::default();
        let mut early = Vec::new();
        let mut sent = vec![esc()];
        sent.extend("_Gi=31;O".chars().map(|c| key(c, false)));
        for event in sent.iter().cloned() {
            input.route_at(event, t, |e| early.push(e));
        }
        // Each byte of the reply restarts its wait.
        input.route_at(key('K', false), t + ms(400), |e| early.push(e));
        sent.push(key('K', false));
        input.idle_at(t + ms(600), |e| early.push(e));
        let mut late = Vec::new();
        input.idle_at(t + ms(900), |e| late.push(e));
        input.route_at(key('a', false), t + ms(950), |e| late.push(e));
        sent.push(key('a', false));
        assert_eq!((early.len(), inputs(late)), (0, sent));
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
}
