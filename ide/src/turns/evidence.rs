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

impl Age {
    /// Of what has the time `at`, in a turn that began at `since`. What is stamped as
    /// from shortly before can be the turn's, or be what somebody just saved.
    pub(super) fn of(at: u64, since: u64) -> Self {
        if at > since {
            Self::Turn
        } else if at.saturating_add(BEHIND) >= since {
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
        Some(Self {
            born: meta.created().ok().and_then(system_time_ms),
            written: meta.modified().ok().and_then(system_time_ms),
        })
    }

    /// Whose text it holds.
    pub(super) fn text(self, since: u64) -> Age {
        self.written.map_or(Age::Unsure, |at| Age::of(at, since))
    }

    /// Whose file it is: one that was moved here and then written into is older than its
    /// text. Where no birth is known, the text alone says it.
    pub(super) fn file(self, since: u64) -> Age {
        let text = self.text(since);
        self.born.map_or(text, |at| text.min(Age::of(at, since)))
    }

    /// Whether it is known to be the turn's.
    pub(super) fn is_new(self, since: u64) -> bool {
        self.born.is_some() && self.file(since) == Age::Turn
    }
}

impl TurnRecord {
    /// From when on something is the turn's: when the snapshot before it was begun,
    /// else when the turn began.
    pub(super) fn since(&self) -> u64 {
        let before_at = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.before_at);
        before_at.unwrap_or(self.started_at)
    }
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
        let since = 10_000;
        for (at, age) in [
            (since + 1, Age::Turn),
            (since, Age::Unsure),
            (since - 10, Age::Unsure),
            (since - BEHIND, Age::Unsure),
            (since - BEHIND - 1, Age::Before),
        ] {
            assert_eq!(Age::of(at, since), age, "{at}");
        }
    }

    #[test]
    fn a_file_is_as_old_as_the_older_of_its_times() {
        let since = 10_000;
        let of = |born, written| Times { born, written };
        let (old, close, new) = (Some(1), Some(since - 10), Some(since + 1));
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
