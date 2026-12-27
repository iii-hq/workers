//! What an expression says, as data an app can write a sentence from.
//!
//! A [`Description`] is read off the sets of values each field matches, as
//! the `cron` crate parsed them, never off the text: `0 0 9 * * Mon-Fri`,
//! `0 0 9 ? * 2-6` and `0 0 9 * * Fri,Mon,Tue,Wed,Thu` are one schedule and
//! get one description. Whatever it cannot say exactly is
//! [`Description::Custom`], and the reader shows the expression itself.

use chrono::{DateTime, Duration, NaiveTime, Utc};
use chrono_tz::Tz;
use cron::TimeUnitSpec;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::cadence::Cadence;
use crate::scheduler::next_match;
use crate::zone::{changes, offset_at};

const DAY_SECONDS: i64 = 86_400;
/// More times a day than this are not listed: the expression is `custom`.
pub const MAX_TIMES: u64 = 24;
/// A zone that changes its clock does so every year, so two years show
/// whether it does.
const ZONE_HORIZON: Duration = Duration::days(731);

/// A day of the week, named as in an expression (numbers count from Sunday =
/// 1 there).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    const ALL: [Weekday; 7] = [
        Weekday::Mon,
        Weekday::Tue,
        Weekday::Wed,
        Weekday::Thu,
        Weekday::Fri,
        Weekday::Sat,
        Weekday::Sun,
    ];

    /// From the crate's number: Sunday = 1 to Saturday = 7.
    fn from_ordinal(ordinal: u32) -> Self {
        Self::ALL[(ordinal as usize + 5) % 7]
    }

    /// The day `days` after it (before, when negative).
    fn plus(self, days: i64) -> Self {
        Self::ALL[(self as i64 + days).rem_euclid(7) as usize]
    }
}

/// What an expression says. Times of day are `HH:MM`, or `HH:MM:SS` when not
/// on a whole minute, on the clock of `timezone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Description {
    /// At a constant interval, always: its fires are the instants `t` (epoch
    /// ms) with `t % every_ms == phase_ms`, in any timezone.
    Every { every_ms: i64, phase_ms: i64 },
    /// Every day, at each of `times`.
    Daily {
        times: Vec<String>,
        timezone: String,
    },
    /// Monday to Friday, at each of `times`.
    Weekdays {
        times: Vec<String>,
        timezone: String,
    },
    /// On some days of the week (Monday first), at each of `times`.
    Weekly {
        days: Vec<Weekday>,
        times: Vec<String>,
        timezone: String,
    },
    /// A single time, ever: epoch ms.
    Once { at: i64 },
    /// Something none of the others says exactly: show the expression.
    Custom,
}

/// What `cadence` says, on its own timezone's clock.
pub fn describe(cadence: &Cadence, now: DateTime<Utc>) -> Description {
    describe_for(cadence, &Viewer::new(cadence.timezone(), now))
}

/// The person who reads a description: the clock it is written on, when that
/// loses nothing.
pub struct Viewer {
    tz: Tz,
    now: DateTime<Utc>,
}

impl Viewer {
    pub fn new(tz: Tz, now: DateTime<Utc>) -> Self {
        Self { tz, now }
    }

    fn until(&self) -> DateTime<Utc> {
        self.now + ZONE_HORIZON
    }

    /// Whether `tz` changes its clock.
    fn changes(&self, tz: Tz) -> bool {
        !changes(tz, self.now, self.until()).is_empty()
    }

    /// Seconds from `tz`'s clock to the viewer's, when they change together or
    /// not at all. `None` when the difference depends on the date: a time on
    /// one clock is then two times on the other.
    fn ahead_of(&self, tz: Tz) -> Option<i64> {
        if tz == self.tz {
            return Some(0);
        }
        let ahead = offset_at(self.tz, self.now) - offset_at(tz, self.now);
        let theirs = changes(tz, self.now, self.until());
        let ours = changes(self.tz, self.now, self.until());
        let together = theirs.len() == ours.len()
            && theirs
                .iter()
                .zip(&ours)
                .all(|((a, theirs), (b, ours))| a == b && ours - theirs == ahead);
        together.then_some(ahead)
    }
}

/// What `cadence` says, on `viewer`'s clock when the two clocks always differ
/// by the same amount, else on its own (`timezone` says which).
pub fn describe_for(cadence: &Cadence, viewer: &Viewer) -> Description {
    if let Some(at) = only_fire(cadence) {
        return Description::Once {
            at: at.timestamp_millis(),
        };
    }
    let schedule = cadence.schedule();
    if !(schedule.years().is_all()
        && schedule.months().is_all()
        && schedule.days_of_month().is_all())
    {
        return Description::Custom;
    }
    let every_day = schedule.days_of_week().is_all();
    if every_day && let Some(every) = interval(cadence, viewer) {
        return every;
    }
    if cadence.per_day() > MAX_TIMES {
        return Description::Custom;
    }
    // What runs in every hour follows elapsed time: where the clock changes,
    // a day can run one of its times twice, or not at all.
    if schedule.hours().is_all() && viewer.changes(cadence.timezone()) {
        return Description::Custom;
    }
    let days: Vec<Weekday> = schedule
        .days_of_week()
        .iter()
        .map(Weekday::from_ordinal)
        .collect();
    let times = times_of_day(cadence);
    if let Some(ahead) = viewer.ahead_of(cadence.timezone())
        && let Some((days, times)) = shifted(&days, &times, ahead)
    {
        return on_days(days, &times, viewer.tz);
    }
    on_days(days, &times, cadence.timezone())
}

/// The only instant the expression ever matches, when there is one.
fn only_fire(cadence: &Cadence) -> Option<DateTime<Utc>> {
    let before_all = DateTime::UNIX_EPOCH - Duration::days(2);
    let only = next_match(cadence.schedule(), before_all)?;
    if next_match(cadence.schedule(), only).is_some() {
        return None;
    }
    cadence.next(before_all)
}

/// [`Description::Every`], for an expression that names every day and fires
/// at one interval across midnight and across a clock change.
fn interval(cadence: &Cadence, viewer: &Viewer) -> Option<Description> {
    let schedule = cadence.schedule();
    let (hours, minutes, seconds) = (
        schedule.hours().iter().collect::<Vec<_>>(),
        schedule.minutes().iter().collect::<Vec<_>>(),
        schedule.seconds().iter().collect::<Vec<_>>(),
    );
    let every = if seconds.len() > 1 {
        if !(schedule.minutes().is_all() && schedule.hours().is_all()) {
            return None;
        }
        step(&seconds, 60)?
    } else if minutes.len() > 1 {
        if !schedule.hours().is_all() {
            return None;
        }
        step(&minutes, 60)? * 60
    } else if hours.len() > 1 {
        step(&hours, 24)? * 3600
    } else {
        return None;
    };
    // Where the clock changes, only what runs in every hour keeps its
    // rhythm, and only when the change is a whole number of intervals.
    let tz = cadence.timezone();
    let mut before = offset_at(tz, viewer.now);
    for (_, after) in changes(tz, viewer.now, viewer.until()) {
        if !schedule.hours().is_all() || (after - before) % every != 0 {
            return None;
        }
        before = after;
    }
    let first = i64::from(hours[0] * 3600 + minutes[0] * 60 + seconds[0]);
    Some(Description::Every {
        every_ms: every * 1000,
        phase_ms: (first - before).rem_euclid(every) * 1000,
    })
}

/// The step of `values` around a cycle of `period`, when it is the same
/// everywhere, the turn included.
fn step(values: &[u32], period: u32) -> Option<i64> {
    let step = values[1] - values[0];
    let turn = values[0] + period - values[values.len() - 1];
    (turn == step && values.windows(2).all(|pair| pair[1] - pair[0] == step))
        .then_some(i64::from(step))
}

/// Seconds since midnight of each time it fires at, in order.
fn times_of_day(cadence: &Cadence) -> Vec<i64> {
    let schedule = cadence.schedule();
    let mut times = Vec::new();
    for hour in schedule.hours().iter() {
        for minute in schedule.minutes().iter() {
            for second in schedule.seconds().iter() {
                times.push(i64::from(hour * 3600 + minute * 60 + second));
            }
        }
    }
    times
}

/// `days` and `times` on a clock `ahead` seconds ahead. `None` when some
/// times fall on another day and others do not, and the days differ.
fn shifted(days: &[Weekday], times: &[i64], ahead: i64) -> Option<(Vec<Weekday>, Vec<i64>)> {
    let moved = |time: &i64| (time + ahead).div_euclid(DAY_SECONDS);
    let by = times.first().map(moved)?;
    if days.len() < 7 && times.iter().any(|time| moved(time) != by) {
        return None;
    }
    let mut days: Vec<Weekday> = days.iter().map(|day| day.plus(by)).collect();
    days.sort();
    let mut times: Vec<i64> = times
        .iter()
        .map(|time| (time + ahead).rem_euclid(DAY_SECONDS))
        .collect();
    times.sort_unstable();
    Some((days, times))
}

fn on_days(mut days: Vec<Weekday>, times: &[i64], tz: Tz) -> Description {
    days.sort();
    let times = times.iter().map(|time| clock_time(*time)).collect();
    let timezone = tz.name().to_string();
    if days.len() == 7 {
        Description::Daily { times, timezone }
    } else if days == Weekday::ALL[..5] {
        Description::Weekdays { times, timezone }
    } else {
        Description::Weekly {
            days,
            times,
            timezone,
        }
    }
}

/// `HH:MM`, or `HH:MM:SS` when not on a whole minute.
fn clock_time(seconds: i64) -> String {
    let time = u32::try_from(seconds)
        .ok()
        .and_then(|seconds| NaiveTime::from_num_seconds_from_midnight_opt(seconds, 0))
        .unwrap_or_default();
    let format = if seconds % 60 == 0 {
        "%H:%M"
    } else {
        "%H:%M:%S"
    };
    time.format(format).to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use chrono::{Datelike, TimeZone, Timelike};

    use super::*;
    use crate::cadence::tests::{Numbers, utc};
    use crate::zone::parse;

    const NOW: (i32, u32, u32) = (2026, 12, 20);

    fn now() -> DateTime<Utc> {
        utc(NOW.0, NOW.1, NOW.2, 14, 26, 48)
    }

    fn says(expression: &str, tz: Tz, viewer: Tz) -> Description {
        describe_for(
            &Cadence::parse(expression, tz).unwrap(),
            &Viewer::new(viewer, now()),
        )
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    /// The instants a description names in `[from, to)`, worked out from what
    /// it says and nothing else. `None` for `custom`, which says nothing.
    fn named_by(
        description: &Description,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Option<BTreeSet<i64>> {
        let (days, times, timezone) = match description {
            Description::Custom => return None,
            Description::Once { at } => {
                return Some(
                    [*at]
                        .into_iter()
                        .filter(|at| (from.timestamp_millis()..to.timestamp_millis()).contains(at))
                        .collect(),
                );
            }
            Description::Every { every_ms, phase_ms } => {
                let first = from.timestamp_millis() - 1;
                let start = first + 1 + (phase_ms - (first + 1)).rem_euclid(*every_ms);
                return Some(
                    (start..to.timestamp_millis())
                        .step_by(usize::try_from(*every_ms).unwrap())
                        .collect(),
                );
            }
            Description::Daily { times, timezone } => (Weekday::ALL.to_vec(), times, timezone),
            Description::Weekdays { times, timezone } => {
                (Weekday::ALL[..5].to_vec(), times, timezone)
            }
            Description::Weekly {
                days,
                times,
                timezone,
            } => (days.clone(), times, timezone),
        };
        let tz = parse(timezone).unwrap();
        let mut named = BTreeSet::new();
        let mut day = from.with_timezone(&tz).date_naive() - Duration::days(1);
        while day <= to.with_timezone(&tz).date_naive() + Duration::days(1) {
            if days.contains(&Weekday::ALL[day.weekday().num_days_from_monday() as usize]) {
                for time in times {
                    let time =
                        NaiveTime::parse_from_str(&format!("{time}:00")[..8], "%H:%M:%S").unwrap();
                    // A time that happens twice is its first; one that does
                    // not exist is the moment the clock jumps.
                    let wall = day.and_time(time);
                    let at = tz.from_local_datetime(&wall).earliest().unwrap_or_else(|| {
                        let mut after = wall;
                        while tz.from_local_datetime(&after).earliest().is_none() {
                            after += Duration::seconds(1);
                        }
                        tz.from_local_datetime(&after).earliest().unwrap()
                    });
                    if (from..to).contains(&at.with_timezone(&Utc)) {
                        named.insert(at.timestamp_millis());
                    }
                }
            }
            day += Duration::days(1);
        }
        Some(named)
    }

    /// The zones an expression is read in and a reader lives in: UTC, the
    /// ones that never change, the ones that do, by an hour or by half of one,
    /// together or apart.
    const ZONES: [Tz; 10] = [
        Tz::UTC,
        Tz::America__Sao_Paulo,
        Tz::Asia__Kolkata,
        Tz::Asia__Kathmandu,
        Tz::Pacific__Kiritimati,
        Tz::America__New_York,
        Tz::America__Toronto,
        Tz::Europe__Lisbon,
        Tz::Australia__Lord_Howe,
        Tz::America__Santiago,
    ];

    #[test]
    fn a_description_names_exactly_the_fires() {
        let mut numbers = Numbers::new(7);
        let mut kinds = std::collections::BTreeMap::new();
        for round in 0..6_000 {
            // Plain shapes as well: a random field seldom makes a sentence.
            let expression = if round % 2 == 0 {
                numbers.expression()
            } else if round % 10 == 1 {
                format!(
                    "{} {} {} {} {} {} {}",
                    numbers.pick(&["0", "15", "0,30"]),
                    numbers.below(60),
                    numbers.below(24),
                    1 + numbers.below(31),
                    1 + numbers.below(12),
                    numbers.pick(&["*", "*", "Mon-Fri", "Sun"]),
                    numbers.pick(&["2026", "2027", "2027", "2027,2028"]),
                )
            } else {
                let second = numbers.pick(&["0", "0", "0", "30", "*", "*/10", "*/7", "5/15"]);
                let minute =
                    numbers.pick(&["0", "30", "15", "*", "*/15", "*/7", "0,30", "10-12", "7/30"]);
                let hour =
                    numbers.pick(&["9", "0", "23", "3,9,15,21", "*", "*/6", "*/5", "1/8", "2"]);
                let day = numbers.pick(&["*", "*", "*", "?", "1", "24", "1-31", "29"]);
                let month = numbers.pick(&["*", "*", "*", "1-12", "2", "12"]);
                let weekday =
                    numbers.pick(&["*", "?", "Mon-Fri", "2-6", "Mon", "Sat,Sun", "1-7", "Fri"]);
                let year = numbers.pick(&["", "", "", " 2026", " 2027", " *"]);
                format!("{second} {minute} {hour} {day} {month} {weekday}{year}")
            };
            let tz = ZONES[numbers.below(ZONES.len() as u64) as usize];
            let viewer = ZONES[numbers.below(ZONES.len() as u64) as usize];
            let cadence = Cadence::parse(&expression, tz).unwrap();
            let description = describe_for(&cadence, &Viewer::new(viewer, now()));
            let kind = serde_json::to_value(&description).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string();
            *kinds.entry(kind.clone()).or_insert(0) += 1;
            // Windows over both of next year's changes, in either hemisphere.
            let mut windows = vec![
                (utc(2027, 3, 12, 0, 0, 0), 5),
                (utc(2027, 4, 2, 0, 0, 0), 4),
                (utc(2027, 10, 30, 0, 0, 0), 9),
                (now(), 3),
            ];
            if cadence.per_day() <= 2 {
                windows.push((utc(2026, 12, 1, 0, 0, 0), 400));
            }
            for (from, days) in windows {
                let days = if cadence.per_day() > 1000 { 1 } else { days };
                let to = from + Duration::days(days);
                let Some(named) = named_by(&description, from, to) else {
                    break;
                };
                let mut fires = BTreeSet::new();
                let mut at = from - Duration::milliseconds(1);
                while let Some(fire) = cadence.next(at).filter(|fire| *fire < to) {
                    fires.insert(fire.timestamp_millis());
                    at = fire;
                }
                assert_eq!(
                    named, fires,
                    "{expression} in {tz}, for {viewer}, from {from}: {description:?}"
                );
            }
        }
        // Every kind was put to the test, many times.
        for (kind, least) in [
            ("every", 100),
            ("daily", 300),
            ("weekdays", 100),
            ("weekly", 300),
            ("once", 200),
            ("custom", 500),
        ] {
            assert!(kinds.get(kind).is_some_and(|n| *n >= least), "{kinds:?}");
        }
    }

    #[test]
    fn a_constant_interval_is_every() {
        for (expression, every_ms, phase_ms) in [
            ("* * * * * *", 1_000, 0),
            ("*/10 * * * * *", 10_000, 0),
            ("5/15 * * * * *", 15_000, 5_000),
            ("0 * * * * *", 60_000, 0),
            ("0 */15 * * * *", 900_000, 0),
            ("30 7/30 * * * *", 1_800_000, 450_000),
            ("0 0 * * * *", 3_600_000, 0),
            ("0 0 */6 * * *", 21_600_000, 0),
            ("0 0 3,9,15,21 * * *", 21_600_000, 10_800_000),
            ("@hourly", 3_600_000, 0),
        ] {
            assert_eq!(
                says(expression, Tz::UTC, Tz::America__New_York),
                Description::Every { every_ms, phase_ms },
                "{expression}"
            );
        }
    }

    #[test]
    fn a_step_that_starts_over_is_not_an_interval() {
        // 49 minutes past, 56, then 0: four minutes and not seven.
        assert_eq!(says("0 */7 * * * *", Tz::UTC, Tz::UTC), Description::Custom);
        assert_eq!(says("*/7 * * * * *", Tz::UTC, Tz::UTC), Description::Custom);
        assert_eq!(
            says("0 0 */5 * * *", Tz::UTC, Tz::UTC),
            Description::Daily {
                times: strings(&["00:00", "05:00", "10:00", "15:00", "20:00"]),
                timezone: "UTC".into()
            }
        );
        // Every minute of one hour of the day.
        assert_eq!(says("0 * 9 * * *", Tz::UTC, Tz::UTC), Description::Custom);
        // Every 15 minutes, but on weekdays.
        assert_eq!(
            says("0 */15 * * * Mon-Fri", Tz::UTC, Tz::UTC),
            Description::Custom
        );
    }

    #[test]
    fn where_the_clock_changes_hours_apart_are_times_and_not_an_interval() {
        let every_six = says(
            "0 0 */6 * * *",
            Tz::America__New_York,
            Tz::America__New_York,
        );
        assert_eq!(
            every_six,
            Description::Daily {
                times: strings(&["00:00", "06:00", "12:00", "18:00"]),
                timezone: "America/New_York".into()
            }
        );
        assert_eq!(
            says("0 0 */6 * * *", Tz::America__Sao_Paulo, Tz::UTC),
            Description::Every {
                every_ms: 21_600_000,
                phase_ms: 10_800_000
            }
        );
        // An hourly one keeps its rhythm through a change of an hour, and
        // loses it where the change is of half an hour.
        assert_eq!(
            says("0 0 * * * *", Tz::America__New_York, Tz::UTC),
            Description::Every {
                every_ms: 3_600_000,
                phase_ms: 0
            }
        );
        assert_eq!(
            says("0 0 * * * *", Tz::Australia__Lord_Howe, Tz::UTC),
            Description::Custom
        );
        // Sunday has 23 or 25 hours twice a year.
        assert_eq!(
            says("0 0 * * * Sun", Tz::America__New_York, Tz::UTC),
            Description::Custom
        );
    }

    #[test]
    fn days_and_times_are_read_off_the_sets() {
        for expression in [
            "0 0 9 * * Mon-Fri",
            "0 0 9 ? * 2-6",
            "0 0 9 1-31 1-12 Fri,Mon,Tue,Wed,Thu *",
        ] {
            assert_eq!(
                says(expression, Tz::UTC, Tz::UTC),
                Description::Weekdays {
                    times: strings(&["09:00"]),
                    timezone: "UTC".into()
                },
                "{expression}"
            );
        }
        assert_eq!(
            says("30 0 9,18 * * 1,7", Tz::UTC, Tz::UTC),
            Description::Weekly {
                days: vec![Weekday::Sat, Weekday::Sun],
                times: strings(&["09:00:30", "18:00:30"]),
                timezone: "UTC".into()
            }
        );
        for expression in ["0 0 12 1 * *", "0 0 12 * 6 *", "0 0 12 * * * 2026-2028"] {
            assert_eq!(
                says(expression, Tz::UTC, Tz::UTC),
                Description::Custom,
                "{expression}"
            );
        }
    }

    #[test]
    fn a_reader_gets_their_own_clock_when_it_changes_nothing() {
        // Sao Paulo is always three hours behind UTC.
        assert_eq!(
            says("0 0 12 * * Mon-Fri", Tz::UTC, Tz::America__Sao_Paulo),
            Description::Weekdays {
                times: strings(&["09:00"]),
                timezone: "America/Sao_Paulo".into()
            }
        );
        // 01:00 on weekdays in UTC is 22:00 the evening before.
        assert_eq!(
            says("0 0 1 * * Mon-Fri", Tz::UTC, Tz::America__Sao_Paulo),
            Description::Weekly {
                days: vec![
                    Weekday::Mon,
                    Weekday::Tue,
                    Weekday::Wed,
                    Weekday::Thu,
                    Weekday::Sun
                ],
                times: strings(&["22:00"]),
                timezone: "America/Sao_Paulo".into()
            }
        );
        // Midnight and noon on weekdays are not the same days there.
        assert_eq!(
            says("0 0 0,12 * * Mon-Fri", Tz::UTC, Tz::America__Sao_Paulo),
            Description::Weekdays {
                times: strings(&["00:00", "12:00"]),
                timezone: "UTC".into()
            }
        );
        // New York is four or five hours behind: it stays in UTC.
        assert_eq!(
            says("0 0 12 * * *", Tz::UTC, Tz::America__New_York),
            Description::Daily {
                times: strings(&["12:00"]),
                timezone: "UTC".into()
            }
        );
        // Toronto changes with it.
        assert_eq!(
            says("0 0 12 * * *", Tz::America__Toronto, Tz::America__New_York),
            Description::Daily {
                times: strings(&["12:00"]),
                timezone: "America/New_York".into()
            }
        );
    }

    #[test]
    fn a_single_fire_is_once() {
        let at = Tz::America__Sao_Paulo
            .with_ymd_and_hms(2026, 12, 24, 16, 0, 0)
            .unwrap();
        assert_eq!(at.hour(), 16);
        assert_eq!(
            says("0 0 16 24 12 * 2026", Tz::America__Sao_Paulo, Tz::UTC),
            Description::Once {
                at: at.timestamp_millis()
            }
        );
        // The 24th of December 2026 is a Thursday: one more year, one more
        // fire.
        assert_eq!(
            says("0 0 16 24 12 * 2026,2027", Tz::UTC, Tz::UTC),
            Description::Custom
        );
        assert_eq!(
            says("0 0 16 * * Thu 2026", Tz::UTC, Tz::UTC),
            Description::Custom
        );
    }

    /// The app writes these expressions from a sentence and reads a sentence
    /// back from what this says of them (native-ui/test/sentence.test.ts has
    /// the same table).
    #[test]
    fn the_sentences_of_the_app_are_read_as_they_were_meant() {
        let table: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/sentences.json")).unwrap();
        let now = DateTime::from_timestamp_millis(table["now"].as_i64().unwrap()).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(cases.len() > 20);
        for case in cases {
            let expression = case["expression"].as_str().unwrap();
            let tz = parse(case["timezone"].as_str().unwrap()).unwrap();
            let says = describe(&Cadence::parse(expression, tz).unwrap(), now);
            assert_eq!(
                serde_json::to_value(says).unwrap(),
                case["description"],
                "{expression} in {tz}"
            );
        }
    }

    #[test]
    fn it_is_tagged_by_its_kind() {
        assert_eq!(
            serde_json::to_value(says("0 30 9 * * Mon,Wed", Tz::UTC, Tz::UTC)).unwrap(),
            serde_json::json!({
                "kind": "weekly",
                "days": ["Mon", "Wed"],
                "times": ["09:30"],
                "timezone": "UTC",
            })
        );
        assert_eq!(
            serde_json::to_value(Description::Custom).unwrap(),
            serde_json::json!({ "kind": "custom" })
        );
    }
}
