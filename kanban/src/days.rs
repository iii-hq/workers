//! Days as a person counts them: an instant falls on a day of the caller's
//! zone, a due date is over when that day is. The time is an argument.

use chrono::{DateTime, Days, Duration, Months, NaiveDate, NaiveTime, Offset as _, TimeZone, Utc};
use chrono_tz::Tz;
use serde::Serialize;
use serde_json::Value;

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

/// From an instant on (epoch ms), how many minutes ahead of UTC the clocks of a zone are.
pub type Offset = (i64, i32);

/// Epoch ms of 1973. No count in an answer is as large, so a number from here on is an instant.
const FIRST_INSTANT: i64 = 100_000_000_000;
/// Epoch ms of 2100. No zone says how its clock changes from there on.
const LAST_CHANGE: i64 = 4_102_444_800_000;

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
        // Only a day without a midnight looks at a second minute.
        (0..=24 * 60)
            .find_map(|minutes| {
                self.zone
                    .from_local_datetime(&(midnight + Duration::minutes(minutes)))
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

    /// The clock of the zone a request names, over every instant of its answer and a year on. `None` when it names none.
    pub fn offsets(&self, named: Option<&str>, answer: &impl Serialize) -> Option<Vec<Offset>> {
        trimmed(named)?;
        let now = self.now.timestamp_millis();
        let (mut oldest, mut newest) = (now, now);
        let answer = serde_json::to_value(answer).unwrap_or_default();
        self.instants(&answer, &mut |at| {
            // The Unix epoch stands for "never".
            if at > 0 {
                (oldest, newest) = (oldest.min(at), newest.max(at));
            }
        });
        let newest = DateTime::from_timestamp_millis(newest.min(LAST_CHANGE)).unwrap_or(self.now);
        let until = newest.checked_add_months(Months::new(12)).unwrap_or(newest);
        Some(self.offset_changes(oldest, until.timestamp_millis()))
    }

    /// Every instant in an answer, and both ends of every day in it.
    fn instants(&self, value: &Value, see: &mut impl FnMut(i64)) {
        match value {
            Value::Array(items) => items.iter().for_each(|item| self.instants(item, see)),
            Value::Object(items) => items.values().for_each(|item| self.instants(item, see)),
            Value::Number(number) => {
                if let Some(at) = number.as_i64().filter(|at| *at >= FIRST_INSTANT) {
                    see(at);
                }
            }
            Value::String(text) if text.starts_with(|first: char| first.is_ascii_digit()) => {
                if let Some(at) = instant(text) {
                    see(at.timestamp_millis());
                } else if let Some(day) = date(text) {
                    see(self.start(day));
                    see(self.end(day));
                }
            }
            _ => {}
        }
    }

    /// The offset at `from`, then each other one up to `until`, both included.
    fn offset_changes(&self, from: i64, until: i64) -> Vec<Offset> {
        const DAY: i64 = 24 * 3_600_000;
        let minutes = |at: i64| {
            let at = DateTime::from_timestamp_millis(at).unwrap_or_default();
            let offset = self.zone.offset_from_utc_datetime(&at.naive_utc());
            offset.fix().local_minus_utc() / 60
        };
        let (mut at, mut now) = (from, minutes(from));
        let mut found = vec![(at, now)];
        // A clock that changed stays so for days: looking once a day misses no change.
        while at < until {
            let next = (at + DAY).min(until);
            if minutes(next) != now {
                let (mut before, mut after) = (at, next);
                while after - before > 1 {
                    let middle = before + (after - before) / 2;
                    if minutes(middle) == now {
                        before = middle;
                    } else {
                        after = middle;
                    }
                }
                now = minutes(after);
                found.push((after, now));
            }
            at = next;
        }
        found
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
    use serde_json::json;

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
        // Kathmandu's clock went from 00:00 to 00:15.
        let kathmandu = calendar("1986-01-01T12:00:00Z", "Asia/Kathmandu");
        let quarter = date("1986-01-01").unwrap();
        assert_eq!(kathmandu.start(quarter), ms("1985-12-31T18:30:00Z"));
        assert_eq!(
            kathmandu.end(date("1985-12-31").unwrap()),
            kathmandu.start(quarter) - 1
        );
        let apia = calendar("2011-12-30T12:00:00Z", "Pacific/Apia");
        let gone = date("2011-12-30").unwrap();
        assert!(apia.start(gone) <= apia.start(date("2011-12-31").unwrap()));
        // The last day there is does not break it.
        assert!(utc.end(NaiveDate::MAX) < utc.start(NaiveDate::MAX) + 1);
    }

    fn ms(at: &str) -> i64 {
        instant(at).unwrap().timestamp_millis()
    }

    /// The offsets an answer about these instants has, at 14:26 UTC of 2026-12-15.
    fn offsets(zone: &str, answer: Value) -> Vec<Offset> {
        let calendar = calendar("2026-12-15T14:26:00Z", zone);
        calendar.offsets(Some(zone), &answer).unwrap()
    }

    #[test]
    fn an_answer_says_the_clock_of_its_zone_and_when_it_changes() {
        let now = ms("2026-12-15T14:26:00Z");
        for (zone, expected) in [
            ("UTC", vec![(now, 0)]),
            ("America/Sao_Paulo", vec![(now, -180)]),
            ("Asia/Kathmandu", vec![(now, 345)]),
            (
                "America/New_York",
                vec![
                    (now, -300),
                    (ms("2027-03-14T07:00:00Z"), -240),
                    (ms("2027-11-07T06:00:00Z"), -300),
                ],
            ),
            (
                "Pacific/Auckland",
                vec![
                    (now, 780),
                    (ms("2027-04-03T14:00:00Z"), 720),
                    (ms("2027-09-25T14:00:00Z"), 780),
                ],
            ),
            // The clock changes at midnight: that day begins at 01:00, and another has 25 hours.
            (
                "Asia/Beirut",
                vec![
                    (now, 120),
                    (ms("2027-03-27T22:00:00Z"), 180),
                    (ms("2027-10-30T21:00:00Z"), 120),
                ],
            ),
        ] {
            assert_eq!(offsets(zone, Value::Null), expected, "{zone}");
        }
        let beirut = calendar("2026-12-15T14:26:00Z", "Asia/Beirut");
        let day = date("2027-03-28").unwrap();
        assert_eq!(beirut.start(day), ms("2027-03-27T22:00:00Z"));
    }

    #[test]
    fn the_offsets_go_from_the_oldest_instant_to_a_year_after_the_newest() {
        let zone = "America/Sao_Paulo";
        let old = ms("2018-10-01T12:00:00Z");
        let summer = [
            (ms("2018-11-04T03:00:00Z"), -120),
            (ms("2019-02-17T02:00:00Z"), -180),
        ];
        let expected = [&[(old, -180)], summer.as_slice()].concat();
        // As a number, as a stored timestamp, wherever it is.
        assert_eq!(
            offsets(zone, json!({ "rows": [{ "at": old, "count": 3 }] })),
            expected
        );
        assert_eq!(
            offsets(zone, json!([["2018-10-01T12:00:00.000Z"], 2.5])),
            expected
        );
        // A day begins at its first instant.
        let day = offsets(zone, json!({ "due_at": "2018-10-01" }));
        assert_eq!(day[0], (ms("2018-10-01T03:00:00Z"), -180));

        let last = |answer: Value| *offsets("America/New_York", answer).last().unwrap();
        assert_eq!(
            last(json!({ "due_at": "2028-06-30" })),
            (ms("2029-03-11T07:00:00Z"), -240)
        );
        assert_eq!(
            last(json!(ms("2028-06-30T12:00:00Z"))),
            (ms("2029-03-11T07:00:00Z"), -240)
        );
        // Exactly a year after: the change counts; a moment less and it does not.
        assert_eq!(
            last(json!("2028-03-11T07:00:00Z")),
            (ms("2029-03-11T07:00:00Z"), -240)
        );
        assert_eq!(
            last(json!("2028-03-11T06:59:59Z")),
            (ms("2028-11-05T06:00:00Z"), -300)
        );
        // From the very instant of a change on, only what it changed to.
        let from = offsets("America/New_York", json!("2026-11-01T06:00:00Z"));
        assert_eq!(from[0], (ms("2026-11-01T06:00:00Z"), -300));
        assert_eq!(from[1].0, ms("2027-03-14T07:00:00Z"));
    }

    #[test]
    fn nothing_that_is_no_instant_moves_the_offsets() {
        let now = ms("2026-12-15T14:26:00Z");
        for other in [
            json!(["1970-01-01T00:00:00.000Z", 0, -5, 99_999_999_999_i64, 1e15]),
            json!([
                "KAN-7",
                "2026",
                "2026-13-45",
                "12 tests pass",
                "",
                null,
                true
            ]),
        ] {
            assert_eq!(
                offsets("Asia/Tokyo", other.clone()),
                [(now, 540)],
                "{other}"
            );
        }
        // The furthest days there can be cost what the zone knows and no more.
        let all = offsets(
            "Asia/Gaza",
            json!(["0001-01-01", "1973-03-04", "9999-12-31"]),
        );
        assert!(all.len() < 320, "{}", all.len());
        assert!(all.is_sorted_by(|a, b| a.0 < b.0 && a.1 != b.1));
        let calendar = calendar("2026-12-15T14:26:00Z", "Asia/Gaza");
        assert_eq!(calendar.offsets(None, &json!(now)), None);
        assert_eq!(calendar.offsets(Some("  "), &json!(now)), None);
    }

    /// What a reader does with them, against the zones themselves.
    #[test]
    fn the_offsets_say_the_same_clock_as_every_zone_there_is() {
        let (from, until) = ("2024-01-01T00:00:00Z", "2028-01-01T00:00:00Z");
        for zone in chrono_tz::TZ_VARIANTS {
            let calendar = Calendar::new(instant(from).unwrap(), zone);
            let offsets = calendar.offsets(Some(zone.name()), &json!(until)).unwrap();
            let changes = offsets.iter().flat_map(|(at, _)| [at - 1, *at]);
            for at in (ms(from)..ms(until)).step_by(6 * 3_600_000).chain(changes) {
                let said = offsets.iter().rfind(|(from, _)| *from <= at);
                let Some((_, minutes)) = said else { continue };
                let local = DateTime::from_timestamp_millis(at)
                    .unwrap()
                    .with_timezone(&zone);
                let seconds = local.offset().fix().local_minus_utc();
                assert_eq!(minutes * 60, seconds, "{zone} at {local}");
            }
        }
    }

    #[test]
    fn a_date_is_only_a_whole_one() {
        assert!(date("2026-02-30").is_none() && date("").is_none() && date("soon").is_none());
    }
}
