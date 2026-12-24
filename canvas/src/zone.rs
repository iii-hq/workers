//! The clock of whoever looks. An answer carries the offsets of a timezone
//! over its times, so that its reader writes local ones by adding a number:
//! the iii app's script has no timezones of its own. As `cron` does it.

use chrono::{DateTime, Duration, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Res, codes, refuse};

/// How far apart two looks at an offset are when searching for its next
/// change. No zone changes its clock twice within a day.
const STEP: Duration = Duration::days(1);

/// A stretch during which a zone's clock keeps one offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClockOffset {
    /// Where it starts, epoch ms. It ends where the next one starts.
    pub from: i64,
    /// Seconds to add to UTC to read the clock.
    pub seconds: i64,
}

/// A timezone's clock over the times of an answer: local time = the time +
/// the offset of the last entry that starts at or before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Clock {
    /// The IANA name.
    pub timezone: String,
    /// The worker's time when it answered, epoch ms.
    pub now: i64,
    /// In order; the first covers the earliest time of the answer.
    pub offsets: Vec<ClockOffset>,
}

/// The zone somebody reads times in: asked for before anything else.
pub fn viewer(name: Option<&str>) -> Res<Option<Tz>> {
    let Some(name) = name else { return Ok(None) };
    name.parse().map(Some).map_err(|_| {
        let name: String = name.chars().take(60).collect();
        refuse(
            codes::TIMEZONE,
            format!("'{name}' is not an IANA timezone name, such as America/Sao_Paulo"),
        )
    })
}

fn offset_at(tz: Tz, at: DateTime<Utc>) -> i64 {
    let offset = tz.offset_from_utc_datetime(&at.naive_utc());
    i64::from(offset.fix().local_minus_utc())
}

/// The first instant in `(after, until]` with a new offset.
fn next_change(tz: Tz, after: DateTime<Utc>, until: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let start = offset_at(tz, after);
    let mut same = after;
    while same < until {
        let probe = (same + STEP).min(until);
        if offset_at(tz, probe) == start {
            same = probe;
            continue;
        }
        // It is in (same, probe]: halve until it is one second wide.
        let (mut low, mut high) = (same.timestamp(), probe.timestamp());
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            let old = DateTime::from_timestamp(middle, 0)
                .is_some_and(|middle| offset_at(tz, middle) == start);
            if old {
                low = middle;
            } else {
                high = middle;
            }
        }
        return DateTime::from_timestamp(high, 0);
    }
    None
}

impl Clock {
    /// From the oldest of the times of an answer until now.
    pub fn over(tz: Tz, times: impl IntoIterator<Item = i64>) -> Self {
        let now = crate::folder::now();
        // A file that says 1970, or worse, isn't searched day by day.
        let floor = now - 50 * 366 * 24 * 3_600_000;
        let oldest = times.into_iter().fold(now, i64::min).max(floor);
        let at = |ms: i64| DateTime::from_timestamp_millis(ms).unwrap_or_default();
        let entry = |at: DateTime<Utc>| ClockOffset {
            from: at.timestamp_millis(),
            seconds: offset_at(tz, at),
        };
        let mut offsets = vec![entry(at(oldest))];
        let mut from = at(oldest);
        while let Some(change) = next_change(tz, from, at(now)) {
            offsets.push(entry(change));
            from = change;
        }
        Self {
            timezone: tz.name().to_string(),
            now,
            offsets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_an_iana_one() {
        assert_eq!(viewer(None), Ok(None));
        assert_eq!(
            viewer(Some("America/Sao_Paulo")),
            Ok(Some(Tz::America__Sao_Paulo))
        );
        for bad in ["", "Sao Paulo", "UTC-3", "Mars/Olympus"] {
            let refused = viewer(Some(bad)).unwrap_err();
            assert_eq!(refused.code, "INVALID_TIMEZONE", "{bad:?}");
        }
    }

    #[test]
    fn a_clock_covers_every_time_with_the_changes_in_between() {
        let year = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let clock = Clock::over(
            Tz::America__New_York,
            [crate::folder::now(), year.timestamp_millis()],
        );
        let of_2026: Vec<_> = clock.offsets.iter().take(3).collect();
        assert_eq!(of_2026[0].from, year.timestamp_millis());
        assert_eq!(of_2026[0].seconds, -5 * 3_600);
        let spring = Utc.with_ymd_and_hms(2026, 3, 8, 7, 0, 0).unwrap();
        assert_eq!(of_2026[1].from, spring.timestamp_millis());
        assert_eq!(of_2026[1].seconds, -4 * 3_600);
        assert!(clock.offsets.is_sorted_by_key(|offset| offset.from));

        let none = Clock::over(Tz::America__Sao_Paulo, []);
        assert_eq!(none.offsets.len(), 1);
        assert_eq!(none.offsets[0].from, none.now);
        let begun = std::time::Instant::now();
        Clock::over(Tz::Europe__Lisbon, [i64::MIN]);
        assert!(begun.elapsed().as_secs() < 2);
    }
}
