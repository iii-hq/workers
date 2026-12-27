//! Days as a person counts them: an instant falls on a day of the caller's
//! zone, a due date is over when that day is. The time is an argument.

use chrono::{DateTime, Days, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::board::trimmed;

/// The zone an input names, UTC when it names none.
pub fn zone(name: Option<&str>) -> Result<Tz, String> {
    let Some(name) = trimmed(name) else {
        return Ok(Tz::UTC);
    };
    name.parse().map_err(|_| {
        format!("zone must be the name of a timezone, as America/Sao_Paulo or UTC, got {name}")
    })
}

/// Now, in a zone.
#[derive(Debug, Clone, Copy)]
pub struct Calendar {
    pub now: DateTime<Utc>,
    pub zone: Tz,
}

impl Calendar {
    pub fn new(now: DateTime<Utc>, zone: Tz) -> Self {
        Self { now, zone }
    }

    pub fn today(&self) -> NaiveDate {
        self.day(self.now)
    }

    /// The day an instant falls on.
    pub fn day(&self, at: DateTime<Utc>) -> NaiveDate {
        at.with_timezone(&self.zone).date_naive()
    }

    /// The day of a stored timestamp; `None` when it is not one. What is stored
    /// has happened: a day after today is a clock that was wrong, and is today.
    pub fn day_of(&self, at: &str) -> Option<NaiveDate> {
        instant(at).map(|at| self.day(at).min(self.today()))
    }

    /// When a day begins, epoch ms. A day whose midnight the clock skips begins
    /// at its first instant.
    pub fn start(&self, day: NaiveDate) -> i64 {
        let midnight = day.and_time(NaiveTime::MIN);
        (0..=48)
            .find_map(|half_hours| {
                self.zone
                    .from_local_datetime(&(midnight + Duration::minutes(30 * half_hours)))
                    .earliest()
            })
            .map_or_else(
                || midnight.and_utc().timestamp_millis(),
                |at| at.timestamp_millis(),
            )
    }

    /// The last millisecond of a day: something due that day is late after it.
    pub fn end(&self, day: NaiveDate) -> i64 {
        self.start(day.checked_add_days(Days::new(1)).unwrap_or(day)) - 1
    }
}

/// A stored timestamp as an instant.
pub fn instant(at: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(at)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// A stored `YYYY-MM-DD`.
pub fn date(day: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calendar(now: &str, name: &str) -> Calendar {
        Calendar::new(instant(now).unwrap(), zone(Some(name)).unwrap())
    }

    #[test]
    fn a_zone_is_an_iana_name_and_utc_when_there_is_none() {
        assert_eq!(zone(None), Ok(Tz::UTC));
        assert_eq!(zone(Some("  ")), Ok(Tz::UTC));
        assert_eq!(zone(Some(" Asia/Tokyo ")), Ok(Tz::Asia__Tokyo));
        for wrong in ["Tokyo", "UTC-3", "-03:00"] {
            let error = zone(Some(wrong)).unwrap_err();
            assert!(
                error.contains("America/Sao_Paulo") && error.contains(wrong),
                "{error}"
            );
        }
    }

    #[test]
    fn an_instant_falls_on_the_day_of_the_zone() {
        // 01:30 UTC is still yesterday in São Paulo and today in Tokyo.
        let now = "2026-12-15T01:30:00.000Z";
        let day = |name: &str| calendar(now, name).today().to_string();
        assert_eq!(day("UTC"), "2026-12-15");
        assert_eq!(day("America/Sao_Paulo"), "2026-12-14");
        assert_eq!(day("Asia/Tokyo"), "2026-12-15");
        assert_eq!(day("Pacific/Kiritimati"), "2026-12-15");
        assert_eq!(calendar(now, "UTC").day_of("not a date"), None);
        // Written by a clock ahead of this one.
        let ahead = calendar(now, "UTC").day_of("2026-12-17T09:00:00.000Z");
        assert_eq!(ahead.unwrap().to_string(), "2026-12-15");
    }

    #[test]
    fn a_day_begins_and_ends_by_the_zones_clock() {
        let day = date("2026-12-20").unwrap();
        let utc = calendar("2026-12-15T14:26:00Z", "UTC");
        assert_eq!(utc.start(day), 1_797_724_800_000);
        assert_eq!(utc.end(day), 1_797_811_199_999);
        let tokyo = calendar("2026-12-15T14:26:00Z", "Asia/Tokyo");
        assert_eq!(tokyo.start(day), utc.start(day) - 9 * 3_600_000);

        // The clock skips midnight in Beirut on 2026-03-29, and Samoa had no 2011-12-30.
        let beirut = calendar("2026-03-29T12:00:00Z", "Asia/Beirut");
        let skipped = date("2026-03-29").unwrap();
        assert_eq!(
            beirut.start(skipped),
            instant("2026-03-28T22:00:00Z").unwrap().timestamp_millis()
        );
        assert_eq!(
            beirut.end(skipped) - beirut.start(skipped),
            23 * 3_600_000 - 1
        );
        let apia = calendar("2011-12-30T12:00:00Z", "Pacific/Apia");
        let gone = date("2011-12-30").unwrap();
        assert!(apia.start(gone) <= apia.start(date("2011-12-31").unwrap()));
        // The last day there is does not break it.
        assert!(utc.end(NaiveDate::MAX) < utc.start(NaiveDate::MAX) + 1);
    }

    #[test]
    fn a_date_is_only_a_whole_one() {
        assert!(date("2026-02-30").is_none() && date("").is_none() && date("soon").is_none());
    }
}
