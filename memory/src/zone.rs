//! The clock of a person's timezone, for a page whose script has no timezone
//! data (the iii app's VM): the days of [`crate::journal`] are that zone's,
//! and a response carries the zone's offsets, so its reader writes local
//! dates by adding a number.
//!
//! `cron/src/zone.rs` has the same clock for its schedules.

use chrono::{DateTime, Duration, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// An IANA name's zone; UTC for none or one the tz database does not have
/// ([`Clock::timezone`] then says so).
pub fn parse(name: Option<&str>) -> Tz {
    name.and_then(|name| name.trim().parse().ok())
        .unwrap_or(Tz::UTC)
}

/// Seconds to add to UTC to read `tz`'s clock at `at`.
fn offset_at(tz: Tz, at: DateTime<Utc>) -> i64 {
    i64::from(
        tz.offset_from_utc_datetime(&at.naive_utc())
            .fix()
            .local_minus_utc(),
    )
}

/// `ms` as an instant; the epoch when it is out of chrono's range.
fn instant(ms: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms).unwrap_or_default()
}

/// A stretch during which a zone's clock keeps one offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClockOffset {
    /// Where it starts, epoch ms. It ends where the next one starts.
    pub from: i64,
    /// Seconds to add to UTC to read the clock.
    pub seconds: i64,
}

/// A timezone's clock over the instants of a response: local time = instant +
/// the offset of the last entry that starts at or before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Clock {
    /// The IANA name; `UTC` when the one asked for is unknown.
    pub timezone: String,
    /// The worker's time when it answered, epoch ms.
    pub now: i64,
    /// In order; the first covers the earliest instant of the response.
    pub offsets: Vec<ClockOffset>,
}

impl Clock {
    /// `tz`'s clock from `from` to `until`, epoch ms.
    pub fn over(tz: Tz, now: i64, from: i64, until: i64) -> Self {
        let mut same = instant(from);
        let until = instant(until);
        let mut offsets = vec![ClockOffset {
            from,
            seconds: offset_at(tz, same),
        }];
        while same < until {
            // No zone changes its clock twice within a day.
            let probe = (same + Duration::days(1)).min(until);
            let (old, new) = (offset_at(tz, same), offset_at(tz, probe));
            if new != old {
                // The change is in (same, probe]: halve until it is one second wide.
                let (mut low, mut high) = (same.timestamp(), probe.timestamp());
                while high - low > 1 {
                    let middle = low + (high - low) / 2;
                    if offset_at(tz, instant(middle * 1_000)) == old {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                offsets.push(ClockOffset {
                    from: high * 1_000,
                    seconds: new,
                });
            }
            same = probe;
        }
        Self {
            timezone: tz.name().to_string(),
            now,
            offsets,
        }
    }

    /// The calendar day of `at`: its number since 1970-01-01, on this clock.
    pub fn day(&self, at: i64) -> i64 {
        let seconds = self
            .offsets
            .iter()
            .rev()
            .find(|o| o.from <= at)
            .or(self.offsets.first())
            .map_or(0, |o| o.seconds);
        (at + seconds * 1_000).div_euclid(DAY_MS)
    }

    /// The instant day number `day` begins: its midnight, or the first
    /// instant after it where the clock jumps over midnight.
    pub fn day_start(&self, day: i64) -> i64 {
        let shown = day * DAY_MS;
        let mut start = shown - self.offsets.first().map_or(0, |o| o.seconds) * 1_000;
        for pair in self.offsets.windows(2) {
            let at = shown - pair[1].seconds * 1_000;
            if self.day(pair[1].from - 1) >= day {
                break;
            }
            start = at.max(pair[1].from);
        }
        start
    }
}

pub const DAY_MS: i64 = 86_400_000;

/// `YYYY-MM-DD` of a day number.
pub fn date_of(day: i64) -> String {
    instant(day * DAY_MS).format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn at(iso: &str) -> i64 {
        DateTime::parse_from_rfc3339(iso)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn days_are_the_zones_and_not_utcs() {
        let now = at("2026-12-18T14:26:00-03:00");
        let tz = parse(Some("America/Sao_Paulo"));
        let clock = Clock::over(tz, now, now - 30 * DAY_MS, now);
        assert_eq!(clock.timezone, "America/Sao_Paulo");
        assert_eq!(clock.offsets.len(), 1, "{:?}", clock.offsets);
        // 22:30 in São Paulo is already the next day in UTC.
        let late = at("2026-12-17T22:30:00-03:00");
        assert_eq!(date_of(clock.day(late)), "2026-12-17");
        assert_eq!(
            clock.day_start(clock.day(late)),
            at("2026-12-17T00:00:00-03:00")
        );
    }

    #[test]
    fn a_day_the_clock_changes_in_starts_at_its_own_midnight() {
        let tz = parse(Some("Europe/Lisbon"));
        let now = at("2026-11-10T12:00:00Z");
        let clock = Clock::over(tz, now, now - 60 * DAY_MS, now);
        assert_eq!(clock.offsets.len(), 2, "{:?}", clock.offsets);
        let changed = clock.day(at("2026-10-25T12:00:00Z"));
        let start = clock.day_start(changed);
        assert_eq!(start, at("2026-10-25T00:00:00+01:00"));
        // 25 hours: the clock goes back.
        assert_eq!(clock.day_start(changed + 1) - start, 25 * HOUR);
        for day in changed - 40..changed + 15 {
            assert_eq!(clock.day(clock.day_start(day)), day);
            assert_eq!(clock.day(clock.day_start(day) - 1), day - 1);
        }
    }

    /// Santiago's clock jumps from 24:00 to 01:00: that day has no midnight.
    #[test]
    fn a_midnight_the_clock_jumps_over_is_the_jump() {
        let tz = parse(Some("America/Santiago"));
        let now = at("2026-09-20T12:00:00Z");
        let clock = Clock::over(tz, now, now - 30 * DAY_MS, now);
        let day = clock.day(at("2026-09-06T12:00:00-03:00"));
        assert_eq!(clock.day_start(day), at("2026-09-06T01:00:00-03:00"));
        assert_eq!(clock.day(clock.day_start(day) - 1), day - 1);
    }

    #[test]
    fn an_unknown_zone_is_utc_and_says_so() {
        for name in [None, Some("Mars/Base"), Some("")] {
            assert_eq!(parse(name), Tz::UTC);
        }
        assert_eq!(Clock::over(Tz::UTC, 0, 0, DAY_MS).timezone, "UTC");
    }
}
