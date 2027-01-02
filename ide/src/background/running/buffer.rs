use std::{
    collections::VecDeque,
    sync::{Mutex, Weak},
};

pub(super) const TAIL_CHARS: usize = 2_000;
pub(super) const KEEP_BYTES: usize = 32 * 1024;

pub(super) struct Buffer {
    pub(super) id: String,
    output: Mutex<Output>,
}

#[derive(Default)]
struct Output {
    bytes: VecDeque<u8>,
    next: u64,
}

impl Buffer {
    pub(super) fn new(run: &str) -> Self {
        Self {
            id: run.to_owned(),
            output: Mutex::default(),
        }
    }

    pub(super) fn snapshot(&self, after: Option<u64>) -> (u64, Vec<u8>) {
        let output = self.output.lock().unwrap_or_else(|e| e.into_inner());
        (
            output.next,
            if after == Some(output.next) {
                Vec::new()
            } else {
                let (first, second) = output.bytes.as_slices();
                let mut bytes = Vec::with_capacity(output.bytes.len());
                bytes.extend_from_slice(first);
                bytes.extend_from_slice(second);
                bytes
            },
        )
    }
}

#[derive(Default)]
pub(crate) struct StreamWriter {
    job: Weak<Buffer>,
    held: Vec<u8>,
}

impl StreamWriter {
    pub(super) fn new(job: Weak<Buffer>) -> Self {
        Self {
            job,
            held: Vec::new(),
        }
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        let Some(job) = self.job.upgrade() else {
            return;
        };
        // Keep a partial character with its stream while the other stream writes.
        self.held.extend_from_slice(bytes);
        let whole = self.held.len() - unfinished(&self.held);
        let fresh = &self.held[whole.saturating_sub(KEEP_BYTES)..whole];
        {
            let mut output = job.output.lock().unwrap_or_else(|e| e.into_inner());
            output.next = output.next.saturating_add(bytes.len() as u64);
            let remove = (output.bytes.len() + fresh.len()).saturating_sub(KEEP_BYTES);
            output.bytes.drain(..remove);
            output.bytes.extend(fresh);
        }
        self.held.drain(..whole);
    }
}

pub(super) fn plain_tail(bytes: &[u8]) -> String {
    let (_, _, text) = whole_chars(bytes);
    let mut text = strip_escapes(&text);
    text.retain(|c| matches!(c, '\n' | '\t') || !c.is_control());
    if let Some((start, _)) = text.char_indices().rev().nth(TAIL_CHARS - 1) {
        text.drain(..start);
    }
    text
}

/// `text` without ANSI/VT escape sequences, as provider-claude-code's
/// `strip_escapes`: CSI, OSC and the other string sequences up to their BEL or
/// ST, two- and three-character escapes, a lone ESC.
fn strip_escapes(text: &str) -> String {
    if !text.contains([
        '\x1b', '\u{90}', '\u{98}', '\u{9b}', '\u{9d}', '\u{9e}', '\u{9f}',
    ]) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    skip_csi(&mut chars);
                }
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    skip_string(&mut chars);
                }
                Some('\x20'..='\x2f') => {
                    while chars.next_if(|c| ('\x20'..='\x2f').contains(c)).is_some() {}
                    chars.next_if(|c| ('\x30'..='\x7e').contains(c));
                }
                Some('\x30'..='\x7e') => {
                    chars.next();
                }
                _ => {}
            },
            '\u{9b}' => skip_csi(&mut chars),
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => skip_string(&mut chars),
            c => out.push(c),
        }
    }
    out
}

fn skip_csi(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while chars.next_if(|c| ('\x20'..='\x3f').contains(c)).is_some() {}
    chars.next_if(|c| ('\x40'..='\x7e').contains(c));
}

fn skip_string(chars: &mut std::iter::Peekable<std::str::Chars>) {
    while let Some(c) = chars.next() {
        match c {
            '\x07' | '\u{9c}' => return,
            '\x1b' => {
                chars.next_if_eq(&'\\');
                return;
            }
            _ => {}
        }
    }
}

/// `data` without a broken character at either end: the bytes dropped at the
/// start, the bytes the text comes from, and the text.
fn whole_chars(data: &[u8]) -> (usize, usize, String) {
    let skip = data
        .iter()
        .take(3)
        .take_while(|b| (**b & 0xC0) == 0x80)
        .count();
    let body = &data[skip..];
    let body = &body[..body.len() - unfinished(body)];
    (skip, body.len(), String::from_utf8_lossy(body).into_owned())
}

/// The bytes at the end that begin a character and don't finish it.
fn unfinished(data: &[u8]) -> usize {
    for back in 1..=data.len().min(3) {
        let b = data[data.len() - back];
        if (b & 0xC0) == 0x80 {
            continue;
        }
        let needs = match b {
            0xF0..=0xF7 => 4,
            0xE0..=0xEF => 3,
            0xC0..=0xDF => 2,
            _ => 1,
        };
        return if needs > back { back } else { 0 };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_edges_and_control_sequences_are_left_out() {
        let bytes = "🦊ok€".as_bytes();
        assert_eq!(whole_chars(&bytes[1..8]), (3, 2, "ok".into()));
        assert_eq!(
            plain_tail("\x1b[32m✓\x1b[0m\n\x1b]0;title\x07ready\x1b[2K".as_bytes()),
            "✓\nready"
        );
        assert_eq!(strip_escapes("a\u{9d}title\u{9c}b\x1b"), "ab");
    }
}
