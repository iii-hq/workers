//! A timezone's clock, for a reader with no timezone data of its own: the iii
//! app's script writes "clear at 14:38" by adding a number to an instant.
//! The same shape as cron's `clock`.

use chrono::{DateTime, Duration, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How far back a clock goes, for messages that gave up long ago, and how far
/// ahead, for when a queue is clear.
const BACK: Duration = Duration::days(370);
const AHEAD: Duration = Duration::days(30);

/// A stretch during which a timezone's clock keeps one offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClockOffset {
    /// Where it starts, epoch ms. It ends where the next one starts.
    pub from: i64,
    /// Seconds to add to UTC to read the clock.
    pub seconds: i64,
}

/// A timezone's clock from a year ago to a month ahead: local time = instant
/// + the offset of the last entry that starts at or before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Clock {
    /// The IANA name. `UTC` when the one asked for is not known.
    pub timezone: String,
    /// The worker's time when it answered, epoch ms.
    pub now: i64,
    /// In order; the first covers everything before it too.
    pub offsets: Vec<ClockOffset>,
}

impl Clock {
    pub fn around(now: DateTime<Utc>, timezone: Option<&str>) -> Self {
        let tz = timezone
            .and_then(|name| name.parse().ok())
            .unwrap_or(Tz::UTC);
        let (from, until) = (now - BACK, now + AHEAD);
        let mut offsets = vec![ClockOffset {
            from: from.timestamp_millis(),
            seconds: offset_at(tz, from),
        }];
        // No zone changes its clock twice within a day.
        let mut day = from;
        while tz != Tz::UTC && day < until {
            let next = day + Duration::days(1);
            let (before, after) = (offset_at(tz, day), offset_at(tz, next));
            if before != after {
                offsets.push(ClockOffset {
                    from: change_between(tz, day, next, before),
                    seconds: after,
                });
            }
            day = next;
        }
        Self {
            timezone: tz.name().to_string(),
            now: now.timestamp_millis(),
            offsets,
        }
    }
}

/// The second in `(day, next]` at which the clock stops reading `before`,
/// epoch ms.
fn change_between(tz: Tz, day: DateTime<Utc>, next: DateTime<Utc>, before: i64) -> i64 {
    let (mut low, mut high) = (day.timestamp(), next.timestamp());
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        let same =
            DateTime::from_timestamp(middle, 0).is_some_and(|at| offset_at(tz, at) == before);
        if same {
            low = middle;
        } else {
            high = middle;
        }
    }
    high * 1000
}

fn offset_at(tz: Tz, at: DateTime<Utc>) -> i64 {
    i64::from(
        tz.offset_from_utc_datetime(&at.naive_utc())
            .fix()
            .local_minus_utc(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, 26, 48).unwrap()
    }

    #[test]
    fn a_zone_without_daylight_saving_has_one_offset() {
        let clock = Clock::around(at(18, 17), Some("America/Sao_Paulo"));
        assert_eq!(clock.timezone, "America/Sao_Paulo");
        assert_eq!(clock.now, at(18, 17).timestamp_millis());
        assert_eq!(clock.offsets.len(), 1);
        assert_eq!(clock.offsets[0].seconds, -3 * 3600);
    }

    #[test]
    fn daylight_saving_begins_and_ends_at_its_second() {
        let clock = Clock::around(at(18, 17), Some("America/New_York"));
        let read = |month, day, hour| {
            Utc.with_ymd_and_hms(2026, month, day, hour, 0, 0)
                .unwrap()
                .timestamp_millis()
        };
        let changes: Vec<_> = clock.offsets[1..]
            .iter()
            .map(|offset| (offset.from, offset.seconds / 3600))
            .collect();
        assert_eq!(changes, [(read(3, 8, 7), -4), (read(11, 1, 6), -5)]);
    }

    #[test]
    fn a_name_nobody_knows_reads_in_utc() {
        for name in [None, Some("Acme/Nowhere")] {
            let clock = Clock::around(at(18, 17), name);
            assert_eq!((clock.timezone.as_str(), clock.offsets.len()), ("UTC", 1));
            assert_eq!(clock.offsets[0].seconds, 0);
        }
    }
}
