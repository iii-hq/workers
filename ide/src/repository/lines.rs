//! What git prints while it works: its counters, and the words it ends with.

use super::progress::{Progress, progress_of};

/// So much of what git prints is kept for the reason it failed.
const PRINTED: usize = 16 * 1024;
/// So much of an address a server names.
pub const ADDRESS: usize = 200;

/// Git draws a counter again and again in one line, with `\r` in between.
#[derive(Default)]
pub struct Lines {
    line: Vec<u8>,
    pub printed: String,
}

impl Lines {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Progress> {
        let mut heard = Vec::new();
        for byte in bytes {
            if matches!(byte, b'\r' | b'\n') {
                heard.extend(self.line_ends());
            } else if self.line.len() < PRINTED {
                self.line.push(*byte);
            }
        }
        heard
    }

    pub fn line_ends(&mut self) -> Option<Progress> {
        let line = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&line);
        let progress = progress_of(&line);
        if progress.is_none() {
            self.printed.push_str(&line);
            self.printed.push('\n');
            // The reason comes last, and a server can say a lot before it.
            while self.printed.len() > PRINTED {
                let end = self.printed.find('\n').map(|end| end + 1);
                self.printed.drain(..end.unwrap_or(self.printed.len()));
            }
        }
        progress
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_heard_and_the_last_words_are_kept() {
        let mut lines = Lines::default();
        assert!(lines.feed(b"Receiving objects:  10% (1/1").is_empty());
        let heard = lines.feed(b"0)\rReceiving objects:  20% (2/10)\rremote: hi\n");
        let percent: Vec<_> = heard.iter().map(|p| p.percent).collect();
        assert_eq!(percent, [Some(10), Some(20)]);
        for _ in 0..2000 {
            lines.feed(b"remote: a server can say a lot\n");
        }
        lines.feed(b"fatal: the reason\n");
        assert!(lines.printed.len() <= PRINTED);
        assert!(lines.printed.ends_with("fatal: the reason\n"));
    }
}
