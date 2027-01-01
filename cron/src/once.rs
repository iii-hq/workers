//! One time, as a person says it (`2026-12-31T16:00`), as the expression that
//! fires at it and never again.
//!
//! It is written as an expression before anything is saved: the record, the
//! timer and every reader know expressions only, and an older worker on the
//! same store runs it too.

use std::ops::RangeInclusive;

use chrono::{DateTime, Datelike, NaiveDateTime, SubsecRound, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use iii_sdk::errors::Error;

use crate::cadence::Cadence;
use crate::definition::codes::INVALID_SCHEDULE;
use crate::schedules::refused;
use crate::zone;

/// On the clock of the schedule's timezone.
const LOCAL: [&str; 2] = ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S"];

/// The ones an expression can name.
const YEARS: RangeInclusive<i32> = 1970..=2100;
const OTHER_YEAR: &str = "the year must be from 1970 to 2100";

/// A time, written for a schedule.
#[derive(Debug, PartialEq, Eq)]
pub struct Once {
    pub expression: String,
    /// The one that was asked for, or UTC for a time that says its offset.
    pub timezone: Option<String>,
}

/// `at` as an expression, to read in `timezone`: a time without an offset is
/// one on that timezone's clock, whichever it is.
pub fn once(at: &str, timezone: Option<String>) -> Result<Once, Error> {
    let refuse = |why: &str| Err(refused(INVALID_SCHEDULE, format!("at: {why}")));
    if let Ok(instant) = DateTime::parse_from_rfc3339(at) {
        let instant = instant.with_timezone(&Utc).trunc_subsecs(0);
        // One that is no timezone is refused with the schedule.
        let tz = timezone.as_deref().and_then(zone::parse).unwrap_or(Tz::UTC);
        let local = instant.with_timezone(&tz).naive_local();
        if !YEARS.contains(&local.year()) {
            return refuse(OTHER_YEAR);
        }
        let expression = written(local);
        let fires = Cadence::parse(&expression, tz)
            .ok()
            .and_then(|cadence| cadence.next(instant - TimeDelta::seconds(1)));
        if fires != Some(instant) {
            // An expression has only the first of the two times that a clock
            // which is put back reads the same.
            return refuse(
                "the clock of that timezone reads this time twice, and it is the second one: \
                 write it in another timezone, such as UTC",
            );
        }
        return Ok(Once {
            expression,
            timezone: timezone.or_else(|| Some("UTC".to_string())),
        });
    }
    let local = LOCAL
        .iter()
        .find_map(|format| NaiveDateTime::parse_from_str(at, format).ok());
    match local {
        Some(local) if YEARS.contains(&local.year()) => Ok(Once {
            expression: written(local),
            timezone,
        }),
        Some(_) => refuse(OTHER_YEAR),
        None => refuse(
            "write it as 2026-12-31T16:00, on the clock of timezone, or with its offset, as \
             2026-12-31T16:00:00-03:00",
        ),
    }
}

fn written(local: NaiveDateTime) -> String {
    format!(
        "{} {} {} {} {} * {}",
        local.second(),
        local.minute(),
        local.hour(),
        local.day(),
        local.month(),
        local.year()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cadence::tests::utc;

    /// Every fire of `at` in `timezone`.
    fn fires(at: &str, timezone: Option<&str>) -> Vec<DateTime<Utc>> {
        let once = once(at, timezone.map(str::to_string)).unwrap();
        let tz = zone::parse(once.timezone.as_deref().unwrap_or("UTC")).unwrap();
        let cadence = Cadence::parse(&once.expression, tz).unwrap();
        let first = cadence.next(utc(2020, 1, 1, 0, 0, 0));
        std::iter::successors(first, |last| cadence.next(*last)).collect()
    }

    #[test]
    fn it_fires_at_that_time_on_the_timezones_clock_and_never_again() {
        let sao_paulo = Some("America/Sao_Paulo");
        let at = vec![utc(2026, 12, 31, 19, 0, 0)];
        assert_eq!(fires("2026-12-31T16:00", sao_paulo), at);
        assert_eq!(fires("2026-12-31T16:00:00", sao_paulo), at);
        assert_eq!(fires("2026-12-31T19:00", None), at);
        // The same moment, said with its offset.
        assert_eq!(fires("2026-12-31T16:00:00-03:00", None), at);
        assert_eq!(fires("2026-12-31T19:00:00.250Z", sao_paulo), at);
        assert_eq!(fires("2028-02-29T00:00", None), [utc(2028, 2, 29, 0, 0, 0)]);
    }

    #[test]
    fn a_time_without_an_offset_leaves_the_timezone_to_the_schedule() {
        let local = once("2026-12-31T16:00", None).unwrap();
        assert_eq!(local.expression, "0 0 16 31 12 * 2026");
        assert_eq!(local.timezone, None);
        let with_offset = once("2026-12-31T16:00:00-03:00", None).unwrap();
        assert_eq!(with_offset.expression, "0 0 19 31 12 * 2026");
        assert_eq!(with_offset.timezone.as_deref(), Some("UTC"));
    }

    /// Berlin puts its clock forward on 29 March 2026 at 02:00, and back on
    /// 25 October at 03:00.
    #[test]
    fn a_clock_change_makes_it_neither_two_nor_none() {
        let berlin = Some("Europe/Berlin");
        let jump = [utc(2026, 3, 29, 1, 0, 0)];
        assert_eq!(fires("2026-03-29T02:30", berlin), jump);
        let first = [utc(2026, 10, 25, 0, 30, 0)];
        assert_eq!(fires("2026-10-25T02:30", berlin), first);
        assert_eq!(fires("2026-10-25T02:30:00+02:00", berlin), first);
        // The second 02:30 has no name on that clock.
        let second = "2026-10-25T02:30:00+01:00";
        let refused = once(second, berlin.map(str::to_string)).unwrap_err();
        assert!(refused.to_string().contains("twice"), "{refused}");
        assert_eq!(fires(second, None), [utc(2026, 10, 25, 1, 30, 0)]);
    }

    #[test]
    fn what_is_no_time_is_refused() {
        for (at, why) in [
            ("tomorrow at 16:00", "write it as"),
            ("2026-12-31", "write it as"),
            ("2026-02-30T16:00", "write it as"),
            ("2026-12-31T25:00", "write it as"),
            ("", "write it as"),
            ("2126-12-31T16:00", "the year"),
            ("2126-12-31T16:00:00Z", "the year"),
        ] {
            let refused = once(at, None).unwrap_err().to_string();
            assert!(refused.contains(why), "{at}: {refused}");
        }
    }
}
