//! When an expression fires, read in a timezone.
//!
//! The expression is matched against the wall clock of its timezone by the
//! same `cron` crate the [scheduler](crate::scheduler) runs on, one stretch
//! between two clock changes at a time. Twice a year, where there is daylight
//! saving, a wall clock skips some times and reads others twice; the crate
//! drops both. [`Cadence`] follows one rule instead:
//!
//! - An expression that runs in **every hour** of the day (`*` hours: every 10
//!   seconds, every 15 minutes, every hour) follows elapsed time. A skipped
//!   hour adds nothing, and a repeated hour runs both times, so the rhythm
//!   never breaks.
//! - Any **other** expression (every day at 02:30) runs once per time it
//!   names. A time that does not exist runs at the moment the clock jumps
//!   over it, and a time that happens twice runs the first time. Several
//!   skipped times make one fire, not one each.

use chrono::{DateTime, Datelike, Duration, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use cron::{Schedule, TimeUnitSpec};

use crate::scheduler::{next_match, parse_fields};
use crate::zone::{next_change, offset_at};

const SECOND: Duration = Duration::seconds(1);
/// Past the last match of an expression, a repeated hour can still bring some
/// of its times back: how far to look for one.
const REPEAT_HORIZON: Duration = Duration::days(2);
/// As far as a fire is counted to.
const FARTHEST: Duration = Duration::days(100 * 366);
/// Further than this, a fire is reached in one leap.
const LEAP: Duration = Duration::days(5);

/// An expression in a timezone.
pub struct Cadence {
    schedule: Schedule,
    tz: Tz,
    /// `*` hours: the expression follows elapsed time across a clock change.
    every_hour: bool,
}

/// The fires of a window: each one, or the stretches they fill when there
/// are too many to list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fires {
    Each(Vec<DateTime<Utc>>),
    Band(Band),
}

/// A window with more fires than asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    /// How many there are.
    pub count: u64,
    /// The first and the last fire of each stretch without a gap wider than
    /// the window divided by the number of fires asked for.
    pub spans: Vec<(DateTime<Utc>, DateTime<Utc>)>,
}

impl Fires {
    /// Parts of one window, in order, as one: each fire if there are at most
    /// `max` in all, else the stretches they fill.
    pub fn join(parts: Vec<Self>, widest: Duration, max: usize) -> Self {
        let count: u64 = parts
            .iter()
            .map(|part| match part {
                Self::Each(each) => each.len() as u64,
                Self::Band(band) => band.count,
            })
            .sum();
        let listed = parts.iter().all(|part| matches!(part, Self::Each(_)));
        if listed && count <= max as u64 {
            return Self::Each(
                parts
                    .into_iter()
                    .flat_map(|part| match part {
                        Self::Each(each) => each,
                        Self::Band(_) => Vec::new(),
                    })
                    .collect(),
            );
        }
        let mut spans: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
        for part in parts {
            let more = match part {
                Self::Each(each) => each.into_iter().map(|fire| (fire, fire)).collect(),
                Self::Band(band) => band.spans,
            };
            for (first, last) in more {
                match spans.last_mut() {
                    Some((_, end)) if first - *end <= widest => *end = last.max(*end),
                    _ => spans.push((first, last)),
                }
            }
        }
        Self::Band(Band { count, spans })
    }
}

/// The widest gap inside a stretch of a window with more than `max` fires.
pub fn widest_gap(from: DateTime<Utc>, to: DateTime<Utc>, max: usize) -> Duration {
    let pieces = i64::try_from(max).unwrap_or(i64::MAX).max(1);
    Duration::seconds(((to - from).num_seconds() / pieces).max(1))
}

impl Band {
    /// The time between two fires inside the spans, on average: exact for a
    /// regular expression.
    pub fn every(&self) -> Duration {
        let filled: i64 = self
            .spans
            .iter()
            .map(|(first, last)| (*last - *first).num_milliseconds())
            .sum();
        let gaps = self.count.saturating_sub(self.spans.len() as u64).max(1);
        Duration::milliseconds(filled / i64::try_from(gaps).unwrap_or(i64::MAX))
    }
}

impl Cadence {
    /// Fails on an expression the scheduler refuses for its syntax, with the
    /// same message.
    pub fn parse(expression: &str, tz: Tz) -> anyhow::Result<Self> {
        Ok(Self::new(parse_fields(expression)?, tz))
    }

    pub fn new(schedule: Schedule, tz: Tz) -> Self {
        let every_hour = schedule.hours().is_all();
        Self {
            schedule,
            tz,
            every_hour,
        }
    }

    pub fn schedule(&self) -> &Schedule {
        &self.schedule
    }

    pub fn timezone(&self) -> Tz {
        self.tz
    }

    /// How many times it fires on a day it fires on.
    pub fn per_day(&self) -> u64 {
        u64::from(self.schedule.hours().count())
            * u64::from(self.schedule.minutes().count())
            * u64::from(self.schedule.seconds().count())
    }

    /// And in an hour it fires in.
    pub fn per_hour(&self) -> u64 {
        u64::from(self.schedule.minutes().count()) * u64::from(self.schedule.seconds().count())
    }

    /// The first fire after `after`.
    pub fn next(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        // One stretch between two clock changes at a time: from `stretch`, the
        // clock reads `offset`, and the fire is later than `wall` on it.
        let mut stretch = after;
        let mut offset = Duration::seconds(offset_at(self.tz, after));
        let mut wall = after.naive_utc() + offset;
        loop {
            let matched = self.next_on_the_clock(wall);
            let found = matched.map(|matched| (matched - offset).and_utc());
            // Far away, the changes of the clock on the way cannot bring a
            // fire: nothing matches until then at either offset. Only the last
            // ones before it are looked at.
            if let Some(found) = found
                && found - stretch > LEAP
                && next_change(self.tz, stretch, stretch + REPEAT_HORIZON).is_none()
            {
                stretch = found - REPEAT_HORIZON;
                offset = Duration::seconds(offset_at(self.tz, stretch));
                wall = stretch.naive_utc() + offset;
                continue;
            }
            let until = found.unwrap_or(stretch + REPEAT_HORIZON);
            if let Some(change) = next_change(self.tz, stretch, until) {
                let before = change.naive_utc() + offset;
                offset = Duration::seconds(offset_at(self.tz, change));
                let after = change.naive_utc() + offset;
                if after > before && !self.every_hour && matched.is_some_and(|m| m < after) {
                    return Some(change);
                }
                wall = self.reads_from(before, after) - SECOND;
                stretch = change;
                continue;
            }
            let (matched, found) = (matched?, found?);
            if !self.every_hour && self.is_second_reading(matched, found) {
                wall = matched;
                continue;
            }
            return Some(found);
        }
    }

    /// Where matching resumes after the clock went from `before` to `after`:
    /// at the new reading, except past the times it reads a second time for
    /// an expression that runs once per time it names.
    fn reads_from(&self, before: NaiveDateTime, after: NaiveDateTime) -> NaiveDateTime {
        if self.every_hour {
            after
        } else {
            after.max(before)
        }
    }

    /// Whether `instant` is the second time its zone's clock reads `wall`.
    fn is_second_reading(&self, wall: NaiveDateTime, instant: DateTime<Utc>) -> bool {
        self.tz
            .from_local_datetime(&wall)
            .earliest()
            .is_some_and(|first| first < instant)
    }

    /// The first match after `wall`, on a clock that never changes.
    fn next_on_the_clock(&self, wall: NaiveDateTime) -> Option<NaiveDateTime> {
        next_match(&self.schedule, wall.and_utc()).map(|matched| matched.naive_utc())
    }

    /// The fires in `[from, to)`: each one, or a band when there are more
    /// than `max`.
    pub fn fires(&self, from: DateTime<Utc>, to: DateTime<Utc>, max: usize) -> Fires {
        let mut each = Vec::new();
        let mut at = from - Duration::milliseconds(1);
        while let Some(fire) = self.next(at).filter(|fire| *fire < to) {
            if each.len() == max {
                return Fires::Band(self.band(
                    each.first().copied().unwrap_or(fire),
                    from,
                    to,
                    max,
                ));
            }
            each.push(fire);
            at = fire;
        }
        Fires::Each(each)
    }

    /// The stretches of `[from, to)` its fires fill, found without computing
    /// each one: from a fire, the last one within the widest gap allowed is a
    /// search, not a walk.
    fn band(
        &self,
        first: DateTime<Utc>,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        max: usize,
    ) -> Band {
        let widest = widest_gap(from, to, max);
        let end = to - Duration::milliseconds(1);
        let mut spans = Vec::new();
        let mut start = Some(first);
        while let Some(first) = start.filter(|start| *start < to) {
            let mut last = first;
            while let Some(later) = self.last_in(last, (last + widest).min(end)) {
                last = later;
            }
            spans.push((first, last));
            start = self.next(last);
        }
        Band {
            count: self.count(from, to),
            spans,
        }
    }

    /// The last fire in `(after, until]`.
    pub fn last_in(&self, after: DateTime<Utc>, until: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let within = |at: DateTime<Utc>| self.next(at).filter(|fire| *fire <= until);
        let mut last = within(after)?;
        // Nothing fires in (beyond, until].
        let mut beyond = until.timestamp();
        while beyond - last.timestamp() > 1 {
            let middle = last.timestamp() + (beyond - last.timestamp()) / 2;
            match DateTime::from_timestamp(middle, 0).and_then(within) {
                Some(later) => last = later,
                None => beyond = middle,
            }
        }
        Some(within(last).unwrap_or(last))
    }

    /// The `nth` fire after `after`, counting from 1, by counting days and not
    /// fires. `None` when it is a century away.
    pub fn nth(&self, nth: u64, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let mut from = whole_second(after + Duration::nanoseconds(1));
        let mut left = nth;
        let mut step = 86_400;
        // Past longer and longer stretches that hold fewer than are left, and
        // then into the half of the last one that holds it, down to a second.
        loop {
            let held = self.count(from, from + Duration::seconds(step));
            if held >= left {
                break;
            }
            left -= held;
            from += Duration::seconds(step);
            if from - after > FARTHEST {
                return None;
            }
            step *= 2;
        }
        while step > 1 {
            let half = step / 2;
            let held = self.count(from, from + Duration::seconds(half));
            if held >= left {
                step = half;
            } else {
                left -= held;
                from += Duration::seconds(half);
                step -= half;
            }
        }
        Some(from)
    }

    /// How many fires `[from, to)` holds, by counting days and not fires.
    pub fn count(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> u64 {
        let (from, to) = (whole_second(from), whole_second(to));
        if to <= from {
            return 0;
        }
        let mut total = 0;
        let mut start = from;
        let mut offset = Duration::seconds(offset_at(self.tz, from));
        let mut wall = from.naive_utc() + offset;
        if next_change(self.tz, from - SECOND, from).is_some() {
            // The window opens as the clock changes: start on the old
            // reading, and let the loop make the change.
            start = from - SECOND;
            offset = Duration::seconds(offset_at(self.tz, start));
            wall = from.naive_utc() + offset;
        } else if !self.every_hour
            && let Some(first) = self.tz.from_local_datetime(&wall).earliest()
            && first < from
            && let Some(change) = next_change(self.tz, first.with_timezone(&Utc), from)
        {
            // It opens while the clock reads an hour again.
            wall = change.naive_utc() + Duration::seconds(offset_at(self.tz, change - SECOND));
        }
        loop {
            let change = next_change(self.tz, start, to - SECOND);
            total += self.count_on_the_clock(wall, change.unwrap_or(to).naive_utc() + offset);
            let Some(change) = change else {
                return total;
            };
            let before = change.naive_utc() + offset;
            offset = Duration::seconds(offset_at(self.tz, change));
            let after = change.naive_utc() + offset;
            if !self.every_hour
                && self.count_on_the_clock(before, after) > 0
                && self.count_on_the_clock(after, after + SECOND) == 0
            {
                total += 1;
            }
            wall = self.reads_from(before, after);
            start = change;
        }
    }

    /// How many matches `[from, to)` holds, on a clock that never changes.
    fn count_on_the_clock(&self, from: NaiveDateTime, to: NaiveDateTime) -> u64 {
        if to <= from {
            return 0;
        }
        let mut total = 0;
        let mut day = from.date();
        while day <= to.date() {
            let runs = self.schedule.years().includes(day.year() as u32)
                && self.schedule.months().includes(day.month())
                && self.schedule.days_of_month().includes(day.day())
                && self
                    .schedule
                    .days_of_week()
                    .includes(day.weekday().number_from_sunday());
            if runs {
                let until = if day == to.date() {
                    self.matches_before(to)
                } else {
                    self.per_day()
                };
                let already = if day == from.date() {
                    self.matches_before(from)
                } else {
                    0
                };
                total += until - already;
            }
            let Some(next) = day.succ_opt() else {
                break;
            };
            day = next;
        }
        total
    }

    /// How many times of day match before `at`'s.
    fn matches_before(&self, at: NaiveDateTime) -> u64 {
        let below = |count: usize| count as u64;
        let (hours, minutes, seconds) = (
            self.schedule.hours(),
            self.schedule.minutes(),
            self.schedule.seconds(),
        );
        let (per_minute, per_hour) = (
            u64::from(seconds.count()),
            u64::from(seconds.count()) * u64::from(minutes.count()),
        );
        let mut total = below(hours.range(..at.hour()).count()) * per_hour;
        if hours.includes(at.hour()) {
            total += below(minutes.range(..at.minute()).count()) * per_minute;
            if minutes.includes(at.minute()) {
                total += below(seconds.range(..at.second()).count());
            }
        }
        total
    }
}

/// `at`, or the next whole second: fires are on whole seconds.
fn whole_second(at: DateTime<Utc>) -> DateTime<Utc> {
    let floor = at - Duration::nanoseconds(i64::from(at.timestamp_subsec_nanos()));
    if floor == at { at } else { floor + SECOND }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A repeatable source of numbers: the generated expressions are the same
    /// on every run.
    pub(crate) struct Numbers(u64);

    impl Numbers {
        pub(crate) fn new(seed: u64) -> Self {
            Self(seed)
        }

        pub(crate) fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }

        pub(crate) fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
            from[self.below(from.len() as u64) as usize]
        }

        /// A field whose values are `min..=max`: a star, a step, a point, a
        /// list, a range, or a range with a step.
        fn field(&mut self, min: u64, max: u64) -> String {
            let span = max - min + 1;
            let value = |numbers: &mut Self| min + numbers.below(span);
            match self.below(8) {
                0 | 1 => "*".to_string(),
                2 => format!("*/{}", 1 + self.below(span)),
                3 | 4 => value(self).to_string(),
                5 => {
                    let count = 2 + self.below(3);
                    let values: Vec<String> = (0..count).map(|_| value(self).to_string()).collect();
                    values.join(",")
                }
                6 => {
                    let (a, b) = (value(self), value(self));
                    format!("{}-{}", a.min(b), a.max(b))
                }
                _ => format!("{}/{}", value(self), 1 + self.below(span)),
            }
        }

        /// An expression, most often of a shape people write.
        pub(crate) fn expression(&mut self) -> String {
            let seconds = if self.below(3) == 0 {
                self.field(0, 59)
            } else {
                "0".to_string()
            };
            let minutes = self.field(0, 59);
            let hours = self.field(0, 23);
            let days = if self.below(4) == 0 {
                self.field(1, 31)
            } else {
                self.pick(&["*", "?", "1-31"]).to_string()
            };
            let months = if self.below(6) == 0 {
                self.field(1, 12)
            } else {
                "*".to_string()
            };
            let weekdays = match self.below(4) {
                0 => self.field(1, 7),
                1 => self
                    .pick(&["Mon-Fri", "2-6", "Sat,Sun", "Mon,Wed", "Tue", "Sun-Sat"])
                    .to_string(),
                _ => self.pick(&["*", "?"]).to_string(),
            };
            let year = match self.below(12) {
                0 => " 2027",
                1 => " 2026-2028",
                2 => " *",
                _ => "",
            };
            format!("{seconds} {minutes} {hours} {days} {months} {weekdays}{year}")
        }
    }

    pub(crate) fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    fn cadence(expression: &str, tz: Tz) -> Cadence {
        Cadence::parse(expression, tz).unwrap()
    }

    /// The fires of `cadence` in `[from, to)`, one by one.
    fn each(cadence: &Cadence, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<DateTime<Utc>> {
        match cadence.fires(from, to, usize::MAX) {
            Fires::Each(each) => each,
            Fires::Band(band) => panic!("{band:?}"),
        }
    }

    /// The times a zone's clock shows at each fire.
    fn local(cadence: &Cadence, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<String> {
        each(cadence, from, to)
            .iter()
            .map(|fire| {
                fire.with_timezone(&cadence.timezone())
                    .format("%d %H:%M %z")
                    .to_string()
            })
            .collect()
    }

    /// Zones whose clock changes by an hour at night, by half an hour, at
    /// midnight either way, at another hour each year, and never.
    const ZONES: [Tz; 8] = [
        Tz::America__New_York,
        Tz::Europe__Lisbon,
        Tz::Australia__Lord_Howe,
        Tz::America__Santiago,
        Tz::Africa__Cairo,
        Tz::Africa__Casablanca,
        Tz::Atlantic__Azores,
        Tz::America__Sao_Paulo,
    ];

    #[test]
    fn in_utc_it_is_the_schedulers_own_search() {
        let mut numbers = Numbers::new(11);
        let mut fired = 0;
        for _ in 0..1500 {
            let expression = numbers.expression();
            let schedule = parse_fields(&expression).unwrap();
            let cadence = Cadence::new(schedule.clone(), Tz::UTC);
            let mut at = utc(2026, 12, 20, 14, 26, 48);
            for _ in 0..20 {
                let expected = next_match(&schedule, at);
                assert_eq!(cadence.next(at), expected, "{expression} after {at}");
                let Some(fire) = expected else { break };
                fired += 1;
                at = fire;
            }
        }
        assert!(fired > 20_000, "{fired}");
    }

    #[test]
    fn a_time_that_does_not_exist_runs_when_the_clock_jumps() {
        // New York, 8 March 2026: 02:00 becomes 03:00.
        let night = (utc(2026, 3, 7, 12, 0, 0), utc(2026, 3, 9, 12, 0, 0));
        let daily = cadence("0 30 2 * * *", Tz::America__New_York);
        assert_eq!(
            local(&daily, night.0, night.1),
            ["08 03:00 -0400", "09 02:30 -0400"]
        );
        // Several skipped times make one fire, also when the first time after
        // them is named too.
        let often = cadence("0 */15 2-3 * * *", Tz::America__New_York);
        assert_eq!(
            local(&often, night.0, utc(2026, 3, 8, 12, 0, 0)),
            [
                "08 03:00 -0400",
                "08 03:15 -0400",
                "08 03:30 -0400",
                "08 03:45 -0400"
            ]
        );
        // A weekday that does not name the day is not moved to it.
        let mondays = cadence("0 30 2 * * Mon", Tz::America__New_York);
        assert_eq!(local(&mondays, night.0, night.1), ["09 02:30 -0400"]);
    }

    #[test]
    fn a_time_that_happens_twice_runs_the_first_time() {
        // New York, 1 November 2026: 02:00 becomes 01:00.
        let night = (utc(2026, 10, 31, 12, 0, 0), utc(2026, 11, 2, 12, 0, 0));
        let daily = cadence("0 30 1 * * *", Tz::America__New_York);
        assert_eq!(
            local(&daily, night.0, night.1),
            ["01 01:30 -0400", "02 01:30 -0500"]
        );
        // Asked from inside the repeated hour, it does not run again.
        assert_eq!(
            daily.next(utc(2026, 11, 1, 6, 10, 0)),
            Some(utc(2026, 11, 2, 6, 30, 0))
        );
    }

    #[test]
    fn what_runs_every_hour_keeps_its_rhythm() {
        let spring = (utc(2026, 3, 8, 5, 0, 0), utc(2026, 3, 8, 9, 0, 0));
        let autumn = (utc(2026, 11, 1, 4, 0, 0), utc(2026, 11, 1, 8, 0, 0));
        for (from, to) in [spring, autumn] {
            let half_hours = each(&cadence("0 */30 * * * *", Tz::America__New_York), from, to);
            assert_eq!(half_hours.len(), 8);
            for pair in half_hours.windows(2) {
                assert_eq!(pair[1] - pair[0], Duration::minutes(30));
            }
        }
        assert_eq!(
            local(
                &cadence("0 0 * * * *", Tz::America__New_York),
                utc(2026, 11, 1, 4, 0, 0),
                utc(2026, 11, 1, 8, 0, 0)
            ),
            [
                "01 00:00 -0400",
                "01 01:00 -0400",
                "01 01:00 -0500",
                "01 02:00 -0500"
            ]
        );
    }

    #[test]
    fn a_day_whose_midnight_does_not_exist_still_runs() {
        // Santiago, 6 September 2026: 00:00 becomes 01:00.
        let midnight = cadence("0 0 0 * * *", Tz::America__Santiago);
        assert_eq!(
            local(
                &midnight,
                utc(2026, 9, 5, 0, 0, 0),
                utc(2026, 9, 8, 0, 0, 0)
            ),
            ["05 00:00 -0400", "06 01:00 -0300", "07 00:00 -0300"]
        );
    }

    /// The rule, read off every minute of a stretch of time: what `next`,
    /// `count` and `fires` must agree with.
    fn by_the_rule(
        expression: &str,
        tz: Tz,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Vec<DateTime<Utc>> {
        let schedule = parse_fields(expression).unwrap();
        let every_hour = schedule.hours().is_all();
        let names = |wall: NaiveDateTime| schedule.includes(wall.and_utc());
        let mut fires = Vec::new();
        let mut minute = from;
        while minute < to {
            let wall = minute.naive_utc() + Duration::seconds(offset_at(tz, minute));
            let before = minute - Duration::minutes(1);
            let wall_before = before.naive_utc() + Duration::seconds(offset_at(tz, before));
            let mut skipped = wall_before + Duration::minutes(1);
            let mut named_a_skipped_one = false;
            while skipped < wall {
                named_a_skipped_one |= names(skipped);
                skipped += Duration::minutes(1);
            }
            let seen_before = tz.from_local_datetime(&wall).earliest().unwrap() < minute;
            if every_hour && names(wall)
                || !every_hour && (names(wall) && !seen_before || named_a_skipped_one)
            {
                fires.push(minute);
            }
            minute += Duration::minutes(1);
        }
        fires
    }

    #[test]
    fn around_every_change_of_the_clock_it_follows_the_rule() {
        let mut numbers = Numbers::new(23);
        let mut fired = 0;
        for tz in ZONES {
            let mut around: Vec<DateTime<Utc>> =
                crate::zone::changes(tz, utc(2026, 1, 1, 0, 0, 0), utc(2027, 1, 1, 0, 0, 0))
                    .into_iter()
                    .map(|(at, _)| at)
                    .collect();
            around.push(utc(2026, 6, 15, 12, 0, 0));
            for change in around {
                for _ in 0..40 {
                    // Whole minutes: the rule is read minute by minute.
                    let expression = format!(
                        "0 {} {} * * {}",
                        numbers.field(0, 59),
                        numbers.field(0, 23),
                        numbers.pick(&["*", "*", "Mon-Fri", "Sat,Sun"])
                    );
                    let minutes = |numbers: &mut Numbers| {
                        Duration::minutes(i64::try_from(numbers.below(1500)).unwrap())
                    };
                    let from = change - minutes(&mut numbers);
                    let to = change + minutes(&mut numbers);
                    let cadence = cadence(&expression, tz);
                    let expected = by_the_rule(&expression, tz, from, to);
                    let context = format!("{expression} in {tz} from {from} to {to}");
                    assert_eq!(each(&cadence, from, to), expected, "{context}");
                    assert_eq!(cadence.count(from, to), expected.len() as u64, "{context}");
                    fired += expected.len();
                }
            }
        }
        assert!(fired > 20_000, "{fired}");
    }

    #[test]
    fn counting_agrees_with_listing() {
        let mut numbers = Numbers::new(31);
        for round in 0..1200 {
            let expression = numbers.expression();
            let tz = ZONES[round % ZONES.len()];
            let cadence = cadence(&expression, if round % 3 == 0 { Tz::UTC } else { tz });
            let from = utc(2026, 10, 24, 0, 0, 0)
                + Duration::milliseconds(numbers.below(20 * 86_400_000) as i64);
            let to = from + Duration::milliseconds(numbers.below(4 * 3_600_000) as i64);
            assert_eq!(
                cadence.count(from, to),
                each(&cadence, from, to).len() as u64,
                "{expression} in {} from {from} to {to}",
                cadence.timezone()
            );
        }
    }

    #[test]
    fn the_nth_fire_is_the_one_that_counting_reaches() {
        let mut numbers = Numbers::new(53);
        for round in 0..600 {
            let expression = numbers.expression();
            let cadence = cadence(&expression, ZONES[round % ZONES.len()]);
            let after = utc(2026, 10, 24, 0, 0, 0)
                + Duration::milliseconds(numbers.below(300 * 86_400_000) as i64);
            let nth = 1 + numbers.below(40);
            let walked = (0..nth).try_fold(after, |at, _| cadence.next(at));
            let far = walked.is_none_or(|at| at - after > Duration::days(4000));
            let counted = cadence.nth(nth, after);
            assert!(
                far || counted == walked,
                "{expression} in {}: {nth} after {after} is {walked:?}, not {counted:?}",
                cadence.timezone()
            );
        }
    }

    #[test]
    fn the_first_fire_after_an_instant_is_not_passed_over() {
        let cadence = cadence("* * * * * *", Tz::UTC);
        let second = utc(2026, 12, 21, 0, 0, 1);
        for (before, first) in [
            (Duration::microseconds(500), second),
            (Duration::nanoseconds(1), second),
            (Duration::zero(), second + SECOND),
        ] {
            assert_eq!(cadence.nth(1, second - before), Some(first), "{before}");
        }
    }

    #[test]
    fn a_band_is_the_stretches_its_fires_fill() {
        let mut numbers = Numbers::new(47);
        let mut bands = 0;
        for round in 0..1500 {
            let expression = numbers.expression();
            let cadence = cadence(&expression, ZONES[round % ZONES.len()]);
            let from = utc(2026, 10, 24, 0, 0, 0) + Duration::hours(numbers.below(400) as i64);
            let to = from + Duration::minutes(30 + numbers.below(900) as i64);
            let max = 1 + numbers.below(60) as usize;
            let Fires::Band(band) = cadence.fires(from, to, max) else {
                continue;
            };
            bands += 1;
            let all = each(&cadence, from, to);
            let widest = Duration::seconds(((to - from).num_seconds() / max as i64).max(1));
            let mut spans: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
            for fire in &all {
                match spans.last_mut() {
                    Some((_, last)) if *fire - *last <= widest => *last = *fire,
                    _ => spans.push((*fire, *fire)),
                }
            }
            assert_eq!(
                band.spans, spans,
                "{expression} from {from} to {to} by {max}"
            );
            assert_eq!(band.count, all.len() as u64);
        }
        assert!(bands > 150, "{bands}");
    }

    #[test]
    fn a_regular_band_says_its_interval() {
        let Fires::Band(band) = cadence("*/10 * * * * *", Tz::UTC).fires(
            utc(2026, 12, 20, 0, 0, 0),
            utc(2026, 12, 21, 0, 0, 0),
            200,
        ) else {
            panic!("8640 fires are a band");
        };
        assert_eq!(band.count, 8640);
        assert_eq!(band.every(), Duration::seconds(10));
        assert_eq!(
            band.spans,
            [(utc(2026, 12, 20, 0, 0, 0), utc(2026, 12, 20, 23, 59, 50))]
        );
    }

    #[test]
    fn a_band_keeps_its_silences() {
        // Every minute of office hours: the nights stay empty.
        let Fires::Band(band) = cadence("0 * 9-17 * * Mon-Fri", Tz::UTC).fires(
            utc(2026, 12, 18, 0, 0, 0),
            utc(2026, 12, 22, 0, 0, 0),
            200,
        ) else {
            panic!("1080 fires are a band");
        };
        assert_eq!(band.count, 1080);
        assert_eq!(band.every(), Duration::minutes(1));
        assert_eq!(
            band.spans,
            [
                (utc(2026, 12, 18, 9, 0, 0), utc(2026, 12, 18, 17, 59, 0)),
                (utc(2026, 12, 21, 9, 0, 0), utc(2026, 12, 21, 17, 59, 0)),
            ]
        );
    }

    /// Listing these would take minutes: 34 million fires.
    #[test]
    fn a_dense_schedule_is_not_listed_to_make_its_band() {
        let from = utc(2026, 1, 1, 0, 0, 0);
        let to = from + Duration::days(400);
        for tz in [Tz::UTC, Tz::America__New_York] {
            let Fires::Band(band) = cadence("* * * * * *", tz).fires(from, to, 200) else {
                panic!("a band");
            };
            assert_eq!(band.count, 400 * 86_400, "{tz}");
            assert_eq!(band.spans, [(from, to - SECOND)], "{tz}");
        }
    }

    /// A fire years away is the first: none before it, one at it, on the
    /// clock the expression names.
    #[test]
    fn a_fire_years_away_is_reached_at_once() {
        let now = utc(2026, 12, 20, 14, 0, 0);
        for expression in [
            "0 0 9 1 1 * 2099",
            "0 0 0 31 12 * 2098",
            "0 30 2 29 2 *",
            "0 0 9 29 2 Mon",
            "0 30 2 * 3 Sun",
            "0 15 1 * 10 Sun 2031",
        ] {
            for tz in [
                Tz::America__New_York,
                Tz::Europe__London,
                Tz::Australia__Lord_Howe,
                Tz::America__Sao_Paulo,
                Tz::UTC,
            ] {
                let cadence = cadence(expression, tz);
                let started = std::time::Instant::now();
                let fire = cadence.next(now).expect("a fire");
                let took = started.elapsed();
                let context = format!("{expression} in {tz}: {fire} after {took:?}");
                assert_eq!(cadence.count(now, fire), 0, "{context}");
                assert_eq!(cadence.count(now, fire + SECOND), 1, "{context}");
                assert_eq!(
                    cadence.next(fire - Duration::days(9)),
                    Some(fire),
                    "{context}"
                );
            }
        }
    }
}
