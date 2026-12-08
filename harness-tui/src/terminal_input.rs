//! Route the graphics query's framed reply before keys reach the editor.
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::event::AppEvent;

const HEADER: &[u8] = b"\x1b_Gi=31;";
const END: &[u8] = b"\x1b\\";

#[derive(Default)]
pub(crate) struct Input {
    matched: usize,
    keys: Vec<KeyEvent>,
    reply: Option<Reply>,
}

#[derive(Default)]
struct Reply {
    // Three bytes suffice to distinguish "OK" from any error message.
    status: Vec<u8>,
    escape: bool,
}

impl Input {
    pub(crate) fn poll_timeout(&self) -> Duration {
        // A lone Esc can also be a real shortcut. Give a split introducer
        // a short lookahead without delaying ordinary keys or a full reply.
        if self.matched == 1 {
            Duration::from_millis(30)
        } else {
            Duration::from_millis(200)
        }
    }

    pub(crate) fn idle(&mut self, emit: impl FnMut(AppEvent)) {
        if self.matched == 1 {
            self.replay(emit);
        }
    }

    fn replay(&mut self, mut emit: impl FnMut(AppEvent)) {
        self.matched = 0;
        for key in self.keys.drain(..) {
            emit(AppEvent::Input(Event::Key(key)));
        }
    }

    pub(crate) fn route(&mut self, event: Event, mut emit: impl FnMut(AppEvent)) {
        let Event::Key(key) = event else {
            // Paste already has its own terminal framing.
            if matches!(event, Event::Paste(_) | Event::Mouse(_)) {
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
            self.replay(&mut emit);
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
            } else {
                reply.escape = bytes == b"\x1b";
                if !reply.escape && reply.status.len() < 3 {
                    reply.status.push(byte);
                }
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
                self.keys.clear();
                self.matched = 0;
                self.reply = Some(Reply::default());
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

    #[test]
    fn graphics_reply_arriving_after_typing_and_across_reads_stays_out_of_input() {
        let mut input = Input::default();
        let mut events = Vec::new();
        let mut emit = |event| events.push(event);
        let paste = Event::Paste("literal Gi=31;OK".into());
        input.route(paste.clone(), &mut emit);
        input.idle(&mut emit);
        input.route(esc(), &mut emit);
        for c in "_Gi=31;O".chars() {
            input.route(key(c, false), &mut emit);
        }
        input.idle(&mut emit);
        input.route(Event::Resize(80, 24), &mut emit);
        input.route(key('K', false), &mut emit);
        input.route(esc(), &mut emit);
        input.idle(&mut emit);
        input.route(key('\\', false), &mut emit);
        input.route(key('!', false), &mut emit);
        assert!(
            matches!(&events[..], [AppEvent::Input(p), AppEvent::Input(Event::Resize(80, 24)), AppEvent::KittyGraphics, AppEvent::Input(k)]
            if p == &paste && k == &key('!', false))
        );
    }

    #[test]
    fn error_reply_is_consumed_and_similar_user_input_is_preserved() {
        let mut input = Input::default();
        let mut forwarded = Vec::new();
        let mut emit = |event| match event {
            AppEvent::Input(event) => forwarded.push(event),
            _ => panic!("unexpected graphics confirmation"),
        };
        input.route(key('_', true), &mut emit);
        for c in "Gi=31;EINVAL: invalid data".chars() {
            input.route(key(c, false), &mut emit);
        }
        input.route(key('\\', true), &mut emit);
        // Ordinary text, an unrelated Alt chord and a lone Esc are user input.
        let mut user: Vec<_> = "Gi=31;OK".chars().map(|c| key(c, false)).collect();
        user.extend([key('_', true), key('x', false), esc()]);
        for event in user.iter().cloned() {
            input.route(event, &mut emit);
        }
        input.idle(&mut emit);
        assert_eq!(forwarded, user);
    }
}
