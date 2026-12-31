//! The calls of the days, and how a reading of the engine's counts adds to
//! them.
//!
//! The engine counts the calls of each function since it started and forgets
//! them when it stops. This worker reads the counts every few minutes and adds
//! what each grew by to the day. The counts it read last are written together
//! with the sums they led to, so no call is counted twice, wherever it stops.
//!
//! A day says too little at worst, and then it isn't `complete`: calls of
//! which nobody knows the day are on none.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::days::day_of;

/// Calls by the name of the function.
pub type Counts = BTreeMap<String, u64>;

/// Two readings further apart than this, one before midnight and one after,
/// leave open which day a call was made on.
const GAP_MS: i64 = 10 * 60_000;
/// Functions a day names; the calls of the rest are under [`OTHER`].
pub const MAX_FUNCTIONS: usize = 2_000;
pub const OTHER: &str = "other";

/// What was called on one UTC day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub calls: Counts,
    /// Every call of the day is in `calls`.
    pub complete: bool,
}

/// The day that is still counted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Open {
    /// As days since 1970-01-01.
    pub day: i64,
    #[serde(flatten)]
    pub so_far: Day,
    /// When the engine's counts were read last, ms since epoch.
    pub at: i64,
    /// The counts then.
    pub seen: Counts,
    /// When the engine they are of started, as it says itself.
    pub started: i64,
    /// The days before it that are kept, in order.
    pub closed: Vec<i64>,
    /// The day that was over with the last reading. It gets its own row after
    /// this is on disk: a row never has calls that this hasn't seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<(i64, Day)>,
}

/// What the engine says at `at`.
#[derive(Debug, Clone)]
pub struct Reading {
    pub counts: Counts,
    pub at: i64,
    /// When the engine started, as it says itself.
    pub started: i64,
}

impl Open {
    /// The first reading there is: what was called before it is of days nobody
    /// knows.
    pub fn begin(first: Reading) -> Self {
        Self {
            day: day_of(first.at),
            so_far: Day::default(),
            at: first.at,
            seen: first.counts,
            started: first.started,
            closed: Vec::new(),
            over: None,
        }
    }

    /// Adds what the engine's counts grew by. `there` is what is kept of a new
    /// day already, when the clock was changed.
    pub fn read(mut self, now: Reading, there: Option<Day>) -> Self {
        self.over = None;
        // Counts only grow while an engine runs. A new one that has come past
        // the counts of the one before looks as if they grew: that is too
        // little then, never too much. Counts that shrank in the same engine
        // are another version's names: nobody knows by how much they grew.
        let of = |counts: &Counts, name: &str| counts.get(name).copied().unwrap_or(0);
        let shrank = self.seen.iter().any(|(name, n)| of(&now.counts, name) < *n);
        let another = now.started != self.started;
        let base = match (shrank, another) {
            (true, true) => Counts::new(),
            (true, false) => now.counts.clone(),
            (false, _) => std::mem::take(&mut self.seen),
        };
        let grown = now
            .counts
            .iter()
            .map(|(name, n)| (name, n - of(&base, name)));
        let broken = shrank || another;

        let today = day_of(now.at);
        if today == self.day {
            grown.for_each(|(name, calls)| self.so_far.add(name, calls));
            self.so_far.complete &= !broken;
            (self.at, self.seen, self.started) = (now.at, now.counts, now.started);
            return self;
        }
        let known = (0..=GAP_MS).contains(&(now.at - self.at));
        let mut next = there.unwrap_or(Day {
            complete: true,
            ..Day::default()
        });
        if known {
            // They are of the day that has most of the time between the two.
            let before = day_of(self.at + (now.at - self.at) / 2) == self.day;
            let day = if before { &mut self.so_far } else { &mut next };
            grown.for_each(|(name, calls)| day.add(name, calls));
        }
        self.so_far.complete &= known && !broken;
        next.complete &= known && !broken;
        let over = std::mem::replace(&mut self.so_far, next);
        let day = std::mem::replace(&mut self.day, today);
        if let Err(place) = self.closed.binary_search(&day) {
            self.closed.insert(place, day);
        }
        self.over = Some((day, over));
        (self.at, self.seen, self.started) = (now.at, now.counts, now.started);
        self
    }
}

impl Day {
    fn add(&mut self, function: &str, calls: u64) {
        if calls == 0 {
            return;
        }
        let known = self.calls.contains_key(function) || self.calls.len() < MAX_FUNCTIONS;
        let name = if known { function } else { OTHER };
        *self.calls.entry(name.to_string()).or_default() += calls;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::days::DAY_MS;

    const MIN: i64 = 60_000;
    /// A midnight.
    const NIGHT: i64 = 20_000 * DAY_MS;

    fn counts(of: &[(&str, u64)]) -> Counts {
        of.iter().map(|(name, n)| (name.to_string(), *n)).collect()
    }

    fn reading(of: &[(&str, u64)], at: i64) -> Reading {
        Reading {
            counts: counts(of),
            at,
            started: 0,
        }
    }

    /// A complete day with no call, read at `at`.
    fn open(seen: &[(&str, u64)], at: i64) -> Open {
        let mut open = Open::begin(reading(seen, at));
        open.so_far.complete = true;
        open
    }

    #[test]
    fn what_was_called_before_the_first_reading_is_not_counted() {
        let first = Open::begin(reading(&[("a::b", 7)], NIGHT));
        assert!(!first.so_far.complete && first.so_far.calls.is_empty());
        let next = first.read(reading(&[("a::b", 9), ("c", 1)], NIGHT + MIN), None);
        assert_eq!(next.so_far.calls, counts(&[("a::b", 2), ("c", 1)]));
        assert!(!next.so_far.complete && next.over.is_none());
    }

    #[test]
    fn a_new_engine_takes_nothing_away_and_is_said() {
        // Its counts are smaller, or past those of the one before.
        for (now, started, calls) in [(3, 7, 3), (60, 7, 10)] {
            let before = open(&[("a", 50)], NIGHT);
            let now = Reading {
                started,
                ..reading(&[("a", now)], NIGHT + 2 * MIN)
            };
            let next = before.read(now, None);
            assert_eq!(next.so_far.calls, counts(&[("a", calls)]));
            assert!(!next.so_far.complete);
        }
    }

    /// Prevents: every call since the engine started counted once more, when a
    /// new version of this worker names functions in another way.
    #[test]
    fn counts_under_other_names_add_nothing() {
        let before = open(&[("a::x9", 50), ("a::b", 1)], NIGHT);
        let next = before.read(reading(&[("a::*", 60), ("a::b", 1)], NIGHT + MIN), None);
        assert!(next.so_far.calls.is_empty() && !next.so_far.complete);
        let next = next.read(reading(&[("a::*", 62), ("a::b", 1)], NIGHT + 2 * MIN), None);
        assert_eq!(next.so_far.calls, counts(&[("a::*", 2)]));
    }

    #[test]
    fn calls_around_midnight_are_of_the_day_they_are_most_likely_of() {
        for (before, after, old, new) in [(4, 1, 5, 0), (1, 4, 0, 5)] {
            let day = open(&[("a", 1)], NIGHT - before * MIN);
            let next = day.read(reading(&[("a", 6)], NIGHT + after * MIN), None);
            let (day, over) = next.over.unwrap();
            assert_eq!(
                (day, next.day, &next.closed[..]),
                (19_999, 20_000, &[19_999][..])
            );
            assert_eq!(over.calls.values().sum::<u64>(), old);
            assert_eq!(next.so_far.calls.values().sum::<u64>(), new);
            assert!(over.complete && next.so_far.complete);
        }
    }

    /// Prevents: a day with more calls than it had, said to be "at least".
    #[test]
    fn calls_of_which_nobody_knows_the_day_are_on_none() {
        for now in [NIGHT + GAP_MS, NIGHT + 3 * DAY_MS, NIGHT - 2 * DAY_MS] {
            let day = open(&[("a", 1)], NIGHT - MIN);
            let next = day.read(reading(&[("a", 6)], now), None);
            let (_, over) = next.over.unwrap();
            assert!(over.calls.is_empty() && next.so_far.calls.is_empty());
            assert!(!over.complete && !next.so_far.complete);
        }
    }

    #[test]
    fn a_day_the_clock_goes_back_to_goes_on() {
        let there = Day {
            calls: counts(&[("a", 3)]),
            complete: true,
        };
        let later = open(&[("a", 5)], NIGHT + MIN);
        let back = later.read(reading(&[("a", 6)], NIGHT - MIN), Some(there));
        assert_eq!(back.so_far.calls, counts(&[("a", 3)]));
        assert!(!back.so_far.complete);
    }

    #[test]
    fn names_without_end_become_one() {
        let many = (0..MAX_FUNCTIONS as u64 + 5).map(|n| (format!("f{n:05}"), 2));
        let now = Reading {
            counts: many.collect(),
            ..reading(&[], NIGHT + MIN)
        };
        let next = open(&[], NIGHT).read(now, None);
        assert_eq!(next.so_far.calls.len(), MAX_FUNCTIONS + 1);
        assert_eq!(next.so_far.calls[OTHER], 10);
    }
}
