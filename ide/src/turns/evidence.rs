//! What a file on the disk says about a turn: whether it was there before.
//!
//! A file keeps when it was born and when it was last written. One that a command
//! only moved has both from before, one it wrote into was born before. What it
//! replaces by a new one of the same name has neither, so whoever sees a change
//! looks at once ([`super::TurnLog::fold_observed`], [`super::read_pre_image`]):
//! at the end of the turn it can be too late.

use super::{PreImage, TurnRecord, recent_enough, system_time_ms};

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

/// By how much the clock that stamps files can be behind, ms.
const TICK: u64 = 20;

/// Whether `at` is known and not from before `since`. No more is allowed for than the
/// clock: a file somebody saved a second before the turn is theirs.
fn is_from(at: Option<u64>, since: u64) -> bool {
    at.is_some_and(|at| at.saturating_add(TICK) >= since)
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

    /// Whether it holds what it held before `since`.
    pub(super) fn is_as_before(self, since: u64) -> bool {
        self.written
            .is_some_and(|at| !recent_enough(Some(at), since))
    }

    /// Whether it was there before `since`.
    pub(super) fn was_there(self, since: u64) -> bool {
        let born_before = self.born.is_some_and(|at| !recent_enough(Some(at), since));
        born_before || self.is_as_before(since)
    }

    /// Whether it is known to be from after `since`.
    pub(super) fn is_new(self, since: u64) -> bool {
        is_from(self.born, since) && is_from(self.written, since)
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
