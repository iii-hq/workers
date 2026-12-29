//! What a file on the disk says about a turn: whether it was there before.
//!
//! A file keeps when it was born and when it was last written. One that a command
//! only moved has both from before, one it wrote into was born before. What it
//! replaces by a new one of the same name has neither, so whoever sees a change
//! looks at once ([`super::TurnLog::fold_observed`], [`super::read_pre_image`]):
//! at the end of the turn it can be too late.

use super::{PreImage, TurnRecord, system_time_ms};

/// A file may have been there before the turn, and what was in it isn't known.
pub(super) const UNKNOWN: PreImage = PreImage {
    revision: None,
    content: None,
    truncated: true,
    stored: false,
    missing: false,
    binary: false,
};

/// There was no file.
pub(super) const MISSING: PreImage = PreImage {
    revision: None,
    content: None,
    truncated: false,
    stored: false,
    missing: true,
    binary: false,
};

/// The two times of a file, unix ms. Not every file system knows a birth.
#[derive(Debug, Clone, Copy)]
pub(super) struct Times {
    born: Option<u64>,
    written: Option<u64>,
}

/// Whose something is, by its time. The order counts: of two answers the more careful
/// one is the smaller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Age {
    /// From before the turn.
    Before,
    /// The time can't tell. It is treated as from before, but never as proof of it.
    Unsure,
    /// From the turn. Only that may be removed.
    Turn,
}

/// By how much the time on a disk can be behind, ms: some know only every other second.
const BEHIND: u64 = 2_000;

/// When a turn began, unix ms. Its first snapshot can take seconds, and somebody can save
/// a file meanwhile.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Start {
    /// The snapshot was begun, or without one the turn.
    pub begun: u64,
    /// The agent could take its first step.
    pub ready: u64,
}

impl Age {
    /// Of what has the time `at`. What is stamped as from shortly before the turn can be
    /// the turn's, or be what somebody just saved.
    pub(super) fn of(at: u64, start: Start) -> Self {
        if at > start.ready {
            Self::Turn
        } else if at.saturating_add(BEHIND) >= start.begun {
            Self::Unsure
        } else {
            Self::Before
        }
    }
}

/// When a tool looked at a file, unix ms, and the times of what was there.
pub(super) type Look = (u64, Option<Times>);

impl Times {
    /// Of what is at `path` itself, also of a link. `None` when there is nothing.
    pub(super) fn of(path: &str) -> Option<Self> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        let born = meta.created().ok().and_then(system_time_ms);
        // As on a disk that keeps none.
        #[cfg(test)]
        let born = born.filter(|_| !path.contains(super::undo_tests::NO_BIRTH));
        Some(Self {
            born,
            written: meta.modified().ok().and_then(system_time_ms),
        })
    }

    /// Whose text it holds.
    pub(super) fn text(self, start: Start) -> Age {
        self.written.map_or(Age::Unsure, |at| Age::of(at, start))
    }

    /// Whose file it is: one that was moved here and then written into is older than its
    /// text. Where no birth is known ([`Self::knows_birth`]), only the text says it.
    pub(super) fn file(self, start: Start) -> Age {
        let text = self.text(start);
        self.born.map_or(text, |at| text.min(Age::of(at, start)))
    }

    pub(super) fn knows_birth(self) -> bool {
        self.born.is_some()
    }

    /// Whether it is known to be the turn's.
    pub(super) fn is_new(self, start: Start) -> bool {
        self.knows_birth() && self.file(start) == Age::Turn
    }
}

impl TurnRecord {
    pub(super) fn start(&self) -> Start {
        let snapshot = self.snapshot.as_ref();
        let begun = snapshot.and_then(|snapshot| snapshot.before_at);
        let begun = begun.unwrap_or(self.started_at);
        // An older version didn't note when the agent could begin.
        let ready = self.ready_at.map_or(begun, |at| at.max(begun));
        Start { begun, ready }
    }
}

/// What stands for a text that is too much to read, or can't be read.
const UNREAD: &str = "unread";
const MAX_READ: u64 = 64 * 1024 * 1024;

/// The text at `path`, by its hash, when it is from before the turn or may be. `None`
/// when it is the turn's, or nothing is there.
pub(super) fn older_text(path: &str, start: Start) -> Option<String> {
    if Times::of(path)?.text(start) == Age::Turn {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.is_dir() {
        return None;
    }
    let is_small = meta.is_symlink() || (meta.is_file() && meta.len() <= MAX_READ);
    let held = is_small.then(|| super::disk::held_now(path)).flatten();
    Some(held.map_or_else(|| UNREAD.to_string(), |(_, revision)| revision))
}

/// Whether nothing of `image` can be put back.
pub(super) fn has_no_text(image: Option<&PreImage>) -> bool {
    image.is_none_or(|image| !image.stored && !image.missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: an allowance for the clock that makes a file the turn's.
    #[test]
    fn close_to_the_start_a_time_tells_nothing() {
        let (begun, ready) = (10_000, 14_000);
        for (at, age) in [
            (ready + 1, Age::Turn),
            (ready, Age::Unsure),
            (begun + 1, Age::Unsure),
            (begun - 10, Age::Unsure),
            (begun - BEHIND, Age::Unsure),
            (begun - BEHIND - 1, Age::Before),
        ] {
            assert_eq!(Age::of(at, Start { begun, ready }), age, "{at}");
        }
    }

    #[test]
    fn a_file_is_as_old_as_the_older_of_its_times() {
        let since = Start {
            begun: 10_000,
            ready: 10_000,
        };
        let of = |born, written| Times { born, written };
        let (old, close, new) = (Some(1), Some(9_990), Some(10_001));
        assert_eq!(of(old, new).file(since), Age::Before);
        assert_eq!(of(close, new).file(since), Age::Unsure);
        assert_eq!(of(new, old).file(since), Age::Before);
        assert_eq!(of(new, None).file(since), Age::Unsure);
        assert!(of(new, new).is_new(since));
        for times in [of(close, new), of(new, close), of(None, new)] {
            assert!(!times.is_new(since), "{times:?}");
        }
    }
}
