//! What each failed delivery of a message was: when it began, how long it
//! took and why it failed. Kept with the message, so a dead letter says what
//! happened to it.
//!
//! An error can hold what the message holds (a customer's address, say). It
//! lives where the payload lives, is read by the same functions, and is in no
//! log and no event: [`Try`]'s `Debug` leaves the text out.

use std::fmt;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// An error is cut here: it says what went wrong, not everything about it.
pub const ERROR_CHARS: usize = 500;

/// A message keeps its last tries: a queue may allow any number of them, and
/// the message is journaled whole at each.
pub const KEPT: usize = 20;

/// One delivery that failed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Try {
    /// When it began, epoch ms.
    pub at: u64,
    pub took_ms: u64,
    /// What the function answered, cut at 500 characters.
    pub error: String,
}

impl Try {
    /// When it failed, epoch ms.
    pub fn failed_at(&self) -> u64 {
        self.at.saturating_add(self.took_ms)
    }
}

impl fmt::Debug for Try {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Try")
            .field("at", &self.at)
            .field("took_ms", &self.took_ms)
            .field("error_chars", &self.error.chars().count())
            .finish()
    }
}

/// A delivery that is going on.
#[derive(Debug, Clone, Copy)]
pub struct Delivery {
    at: u64,
    began: Instant,
}

impl Delivery {
    pub fn begin() -> Self {
        Self {
            at: now_ms(),
            began: Instant::now(),
        }
    }

    pub fn failed(self, error: &str) -> Try {
        Try {
            at: self.at,
            took_ms: self.began.elapsed().as_millis() as u64,
            error: cut(error),
        }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Adds failed deliveries to the ones a message has, keeping the last.
pub fn note(kept: &mut Vec<Try>, failed: impl IntoIterator<Item = Try>) {
    kept.extend(failed);
    if kept.len() > KEPT {
        kept.drain(..kept.len() - KEPT);
    }
}

fn cut(error: &str) -> String {
    let error = error.trim();
    match error.char_indices().nth(ERROR_CHARS) {
        None => error.to_string(),
        // The ellipsis takes the last character's place.
        Some(_) => {
            let mut short: String = error.chars().take(ERROR_CHARS - 1).collect();
            short.push('…');
            short
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(at: u64) -> Try {
        Try {
            at,
            took_ms: 5,
            error: format!("no reply {at}"),
        }
    }

    #[test]
    fn an_error_is_cut_at_500_characters_wherever_they_fall() {
        assert_eq!(Delivery::begin().failed("  no reply\n").error, "no reply");
        let exact = "é".repeat(ERROR_CHARS);
        assert_eq!(Delivery::begin().failed(&exact).error, exact);
        let long = Delivery::begin().failed(&"é".repeat(ERROR_CHARS + 1)).error;
        assert_eq!(long.chars().count(), ERROR_CHARS);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn debug_never_prints_the_error() {
        let text = format!("{:?}", failed(7));
        assert!(!text.contains("no reply"), "{text}");
        assert!(text.contains("error_chars"), "{text}");
    }

    #[test]
    fn only_the_last_tries_are_kept() {
        let mut kept = vec![];
        note(&mut kept, (0..KEPT as u64 + 5).map(failed));
        assert_eq!(kept.len(), KEPT);
        assert_eq!((kept[0].at, kept[KEPT - 1].at), (5, KEPT as u64 + 4));
    }
}
