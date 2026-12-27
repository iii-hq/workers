//! Timezones: an IANA name to its rules, the instants a zone's clock changes,
//! and the [`Clock`] a response carries so that its reader can write local
//! times by adding a number, without timezone data of its own (the iii app's
//! script has none).

use chrono::{DateTime, Duration, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How far apart two looks at a zone's offset are when searching for the next
/// change. No zone changes its clock twice within a day.
const SCAN_STEP: Duration = Duration::days(1);

/// An IANA name (`America/Sao_Paulo`, `UTC`), as the tz database writes it.
pub fn parse(name: &str) -> Option<Tz> {
    name.parse().ok()
}

/// Seconds to add to UTC to read `tz`'s clock at `at`.
pub fn offset_at(tz: Tz, at: DateTime<Utc>) -> i64 {
    if tz == Tz::UTC {
        return 0;
    }
    i64::from(
        tz.offset_from_utc_datetime(&at.naive_utc())
            .fix()
            .local_minus_utc(),
    )
}

/// The first instant in `(after, until]` at which `tz`'s clock reads a new
/// offset.
pub fn next_change(tz: Tz, after: DateTime<Utc>, until: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if tz == Tz::UTC {
        return None;
    }
    let start = offset_at(tz, after);
    let mut same = after;
    while same < until {
        let probe = (same + SCAN_STEP).min(until);
        if offset_at(tz, probe) == start {
            same = probe;
            continue;
        }
        // The change is in (same, probe]: halve until it is one second wide.
        let (mut low, mut high) = (same.timestamp(), probe.timestamp());
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            let reads_old = DateTime::from_timestamp(middle, 0)
                .is_some_and(|middle| offset_at(tz, middle) == start);
            if reads_old {
                low = middle;
            } else {
                high = middle;
            }
        }
        return DateTime::from_timestamp(high, 0);
    }
    None
}

/// Every change of `tz`'s clock in `(after, until]`, with the offset it
/// starts.
pub fn changes(tz: Tz, after: DateTime<Utc>, until: DateTime<Utc>) -> Vec<(DateTime<Utc>, i64)> {
    let mut found = Vec::new();
    let mut from = after;
    while let Some(change) = next_change(tz, from, until) {
        found.push((change, offset_at(tz, change)));
        from = change;
    }
    found
}

/// A stretch during which a zone's clock keeps one offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClockOffset {
    /// Where it starts, epoch ms. It ends where the next one starts.
    pub from: i64,
    /// Seconds to add to UTC to read the clock.
    pub seconds: i64,
}

/// A timezone's clock over the instants of a response: local time =
/// instant + the offset of the last entry that starts at or before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Clock {
    /// The IANA name.
    pub timezone: String,
    /// The worker's time when it answered, epoch ms.
    pub now: i64,
    /// In order; the first covers the earliest instant of the response.
    pub offsets: Vec<ClockOffset>,
}

impl Clock {
    /// `tz`'s clock from `from` to `until`.
    pub fn over(tz: Tz, now: DateTime<Utc>, from: DateTime<Utc>, until: DateTime<Utc>) -> Self {
        let mut offsets = vec![ClockOffset {
            from: from.timestamp_millis(),
            seconds: offset_at(tz, from),
        }];
        offsets.extend(
            changes(tz, from, until)
                .into_iter()
                .map(|(at, seconds)| ClockOffset {
                    from: at.timestamp_millis(),
                    seconds,
                }),
        );
        Self {
            timezone: tz.name().to_string(),
            now: now.timestamp_millis(),
            offsets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    #[test]
    fn a_name_is_an_iana_one() {
        assert_eq!(parse("America/Sao_Paulo"), Some(Tz::America__Sao_Paulo));
        assert_eq!(parse("UTC"), Some(Tz::UTC));
        for bad in [
            "",
            "Sao Paulo",
            "america/sao_paulo",
            "UTC-3",
            "Mars/Olympus",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_changes_of_a_year_are_found_to_the_second() {
        let year = (utc(2026, 1, 1, 0, 0, 0), utc(2027, 1, 1, 0, 0, 0));
        assert_eq!(
            changes(Tz::America__New_York, year.0, year.1),
            vec![
                (utc(2026, 3, 8, 7, 0, 0), -4 * 3600),
                (utc(2026, 11, 1, 6, 0, 0), -5 * 3600),
            ]
        );
        // Half an hour of daylight saving.
        assert_eq!(
            changes(Tz::Australia__Lord_Howe, year.0, year.1),
            vec![
                (utc(2026, 4, 4, 15, 0, 0), 10 * 3600 + 1800),
                (utc(2026, 10, 3, 15, 30, 0), 11 * 3600),
            ]
        );
        assert_eq!(changes(Tz::America__Sao_Paulo, year.0, year.1), vec![]);
        assert_eq!(changes(Tz::UTC, year.0, year.1), vec![]);
    }

    #[test]
    fn a_change_is_after_the_start_and_not_after_the_end() {
        let change = utc(2026, 3, 8, 7, 0, 0);
        let second = Duration::seconds(1);
        let tz = Tz::America__New_York;
        assert_eq!(next_change(tz, change - second, change), Some(change));
        assert_eq!(next_change(tz, change, change + Duration::days(30)), None);
        assert_eq!(next_change(tz, change - second, change - second), None);
    }

    #[test]
    fn a_clock_lists_the_offset_of_every_instant() {
        let clock = Clock::over(
            Tz::America__New_York,
            utc(2026, 3, 1, 0, 0, 0),
            utc(2026, 3, 1, 0, 0, 0),
            utc(2026, 12, 1, 0, 0, 0),
        );
        assert_eq!(clock.timezone, "America/New_York");
        assert_eq!(
            clock
                .offsets
                .iter()
                .map(|o| o.seconds / 3600)
                .collect::<Vec<_>>(),
            [-5, -4, -5]
        );
        assert_eq!(
            clock.offsets[1].from,
            utc(2026, 3, 8, 7, 0, 0).timestamp_millis()
        );
    }
}
