//! The requests that iii cloud counted since a change. It reads two ingresses every 5 minutes. What came between two
//! readings is spread over the 5 minutes they touch, in whole numbers; it is told a little after its time; and one of the
//! two may be missing until the next reading. So a number is told for less than was read: it begins one part after the
//! first reading since the change, and ends one reading before the last.
//!
//! Nothing is read here: `verify.rs` reads.

use chrono::{DateTime, Duration, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::moment::{Counted, Part, stamp, sum, time};

type At = DateTime<Utc>;
/// So many failed, of so many.
pub(crate) type Share = (u64, u64);

/// iii cloud tells a day in parts of this long, and what is added up here ends with one.
const PART_SECONDS: i64 = 900;

/// What was counted by the look before: later iii cloud tells the same time in longer parts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Tally {
    /// When iii cloud first counted after the change.
    first: Option<String>,
    /// From when on it is told, and until when all is in the two numbers.
    from: Option<String>,
    until: Option<String>,
    failed: u64,
    counted: u64,
    last_failed_at: Option<String>,
}

impl Tally {
    /// It is seen for the first time after `from`, the change. The worker may have been away: then it was some other.
    pub(crate) fn begins(&mut self, as_of: Option<At>, from: At, every: Duration) {
        let first = as_of.filter(|at| *at >= from && *at - from < every * 2);
        if self.first.is_none() {
            self.first = first.map(stamp);
        }
    }

    pub(crate) fn first(&self) -> Option<At> {
        time(self.first.as_deref()?)
    }

    /// Where the next look goes on.
    pub(crate) fn until(&self) -> Option<At> {
        time(self.until.as_deref()?)
    }
}

/// When a look reads, and what it takes for granted of iii cloud.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Times {
    pub now: At,
    /// The change, and from when on nothing from before it is told any more; and when something else took its place.
    pub since: At,
    pub from: At,
    pub end: Option<At>,
    /// It counts this often, and tells it this much later at most.
    pub every: Duration,
    pub near: Duration,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Counts {
    pub as_of: Option<At>,
    /// Surely after the change, and surely counted: from when to when, and how many.
    pub since: Option<(At, At, Share)>,
    pub last_failed_at: Option<At>,
    /// Those of them that the look before did not have, and when one first failed.
    pub new: (Share, Option<At>),
    /// Those that may be from before the change or after, and how long that is.
    pub around: (Share, Duration),
    /// Before the version that had the problem went live. None: nobody came, or iii cloud has it no more, when it was
    /// `asked`.
    pub before: Option<Share>,
    pub asked: bool,
    pub tally: Tally,
}

impl Counts {
    pub fn of(now: &Counted, tally: &Tally, t: Times) -> Self {
        let none = Self {
            as_of: now.as_of,
            tally: tally.clone(),
            ..Self::default()
        };
        let Some(as_of) = now.as_of.filter(|at| *at >= t.from) else {
            return none;
        };
        let (every, step) = (t.every, now.step);
        let readings = |d: Duration| d.num_milliseconds() / every.num_milliseconds();
        let back = |at: At, n: i64| at - every * i32::try_from(n).unwrap_or(i32::MAX);
        // The last reading that is told whole, before something took its place.
        let mut last = back(as_of, i64::from(t.now - as_of < t.near));
        let ended = t.end.filter(|end| *end < as_of);
        if let Some(end) = ended.filter(|end| *end < last) {
            last = back(last, readings(last - end - Duration::milliseconds(1)) + 1);
        }
        let to = back(last, 1);
        // A part that goes on after the last reading before that has some from after it.
        let own = |p: &&Part| p.at < to && (ended.is_none() || p.at + step <= last);
        let first = tally
            .first()
            .unwrap_or_else(|| back(as_of, readings(as_of - t.from)));
        let mut out = none;
        let (from, all): (At, Vec<&Part>) =
            match tally.from.as_deref().and_then(time).zip(tally.until()) {
                Some((from, until)) => {
                    // Without a gap to what was counted, or not at all.
                    if !now.parts.iter().any(|p| p.at == until) {
                        return out;
                    }
                    let all = now.parts.iter().filter(own).filter(|p| p.at >= until);
                    (from, all.collect())
                }
                None => {
                    // One ingress may have missed the first reading: until the next one, some may be from before the change.
                    let mut after = now.parts.iter().filter(|p| p.at >= first);
                    let next = after.next().map_or(first, |p| p.at + step);
                    let begin = back(
                        first,
                        readings(first - t.since - Duration::milliseconds(1)) + 1,
                    );
                    let around = |p: &&Part| p.at < next && p.at + step > begin;
                    let around: Vec<_> = now.parts.iter().filter(around).collect();
                    let long = step * i32::try_from(around.len()).unwrap_or(1);
                    out.around = (sum(around.iter().copied()), long);
                    // One that is told there may have failed a little later.
                    let doubt = around.last().is_some_and(|p| p.at >= first && p.errors > 0);
                    let from = if doubt { next + every } else { next };
                    (
                        from,
                        now.parts
                            .iter()
                            .filter(own)
                            .filter(|p| p.at >= next)
                            .collect(),
                    )
                }
            };
        let failed = |p: &&&Part| p.errors > 0;
        out.new = (
            sum(all.iter().copied()),
            all.iter().find(failed).map(|p| p.at),
        );
        out.last_failed_at = all.iter().rev().find(failed).map(|p| p.at);
        let known = tally.last_failed_at.as_deref().and_then(time);
        out.last_failed_at = out.last_failed_at.or(known);
        let add = |a: Share| (a.0 + tally.failed, a.1 + tally.counted);
        let Some(end) = all.last().map(|p| p.at + step) else {
            return out;
        };
        // One that failed in the last 5 minutes of that may be told in the part after it.
        let to = if end <= to { end - every } else { to };
        if from >= to {
            return out;
        }
        out.since = Some((from, to, add(out.new.0)));
        let whole = |p: &&&Part| p.at.timestamp() % PART_SECONDS == 0;
        if let Some(until) = all.iter().rev().find(whole).or(all.first()).map(|p| p.at) {
            let before = all.iter().take_while(|p| p.at < until).copied();
            let (failed, counted) = add(sum(before.clone()));
            let last = before.filter(|p| p.errors > 0).last().map(|p| stamp(p.at));
            out.tally = Tally {
                first: tally.first.clone(),
                from: Some(stamp(from)),
                until: Some(stamp(until)),
                failed,
                counted,
                last_failed_at: last.or(tally.last_failed_at.clone()),
            };
        }
        out
    }
}

/// How many failed before the version that had the problem went live: in the hour before it, or in the last part that
/// ended by then. None: none came, or iii cloud doesn't say.
pub(crate) fn before(then: &Counted, live: At, every: Duration) -> Option<Share> {
    let end = |p: &Part| p.at + then.step;
    let whole = then.parts.iter().filter(|p| end(p) + every <= live);
    let last = whole.clone().next_back()?.at;
    let own = whole.filter(|p| end(p) > live - Duration::hours(1) || p.at == last);
    Some(sum(own)).filter(|(_, came)| *came > 0)
}

/// Failed requests are the problem again: they are nearer to as often as they failed with it than to as often as before
/// it, and more than chance makes of the latter. One alone may be any other.
pub(crate) fn fails_again(then: Share, before: Share, now: Share) -> bool {
    let share = |(failed, came): Share| failed as f64 / came.max(1) as f64;
    // When it was not counted with the problem, one in five.
    let with = if then.0 == 0 { 0.2 } else { share(then) };
    // Few came before it: one more may have failed.
    let chance = (before.0 + 1) as f64 / before.1.max(1) as f64 * now.1 as f64;
    now.0 > 1
        && share(now) >= (with + share(before)) / 2.0
        && now.0 as f64 > chance + 3.0 * chance.sqrt()
}

/// So many failed that it can only be the problem, whatever it was like before: 9 in 10 of 10 or more.
pub(crate) fn nearly_all((failed, came): Share) -> bool {
    failed >= 10 && failed * 10 >= came * 9
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minutes after the change, made at 12:00.
    fn at(minutes: i64) -> At {
        time("2026-12-01T12:00:00Z").unwrap() + Duration::minutes(minutes)
    }

    fn counted(step: i64, as_of: i64, all: &[(i64, u64, u64)]) -> Counted {
        let part = |(minute, errors, requests): &(i64, u64, u64)| Part {
            at: at(*minute),
            requests: *requests,
            errors: *errors,
        };
        Counted {
            as_of: Some(at(as_of)),
            step: Duration::minutes(step),
            parts: all.iter().map(part).collect(),
        }
    }

    fn times(now: i64, end: Option<i64>) -> Times {
        Times {
            now: at(now),
            since: at(0),
            from: at(0) + Duration::seconds(30),
            end: end.map(at),
            every: Duration::minutes(5),
            near: Duration::minutes(1),
        }
    }

    /// iii cloud counted at 12:03 first, and every 5 minutes after that.
    const DAY: [(i64, u64, u64); 7] = [
        (-5, 9, 90),
        (0, 3, 40),
        (5, 0, 60),
        (10, 0, 30),
        (15, 1, 30),
        (20, 0, 30),
        (25, 0, 30),
    ];

    /// The number begins one part after the first count since the change, and ends one count before the last.
    #[test]
    fn it_is_of_the_time_that_was_surely_counted() {
        let c = Counts::of(&counted(5, 28, &DAY), &Tally::default(), times(30, None));
        assert_eq!(c.since, Some((at(10), at(23), (1, 90))));
        assert_eq!(c.around, ((12, 190), Duration::minutes(15)));
        assert_eq!((c.new.1, c.last_failed_at), (Some(at(15)), Some(at(15))));
        // What was counted less than a minute ago may not be told yet.
        let c = Counts::of(&counted(5, 28, &DAY), &Tally::default(), times(28, None));
        assert_eq!(c.since, Some((at(10), at(18), (1, 60))));
        // One that failed in the part before may have failed a little later.
        let mut day = DAY;
        day[2].1 = 1;
        let c = Counts::of(&counted(5, 28, &day), &Tally::default(), times(30, None));
        assert_eq!(c.since, Some((at(15), at(23), (1, 90))));
        // iii cloud missed 12:03, and the worker saw that.
        let mut late = Tally::default();
        late.begins(Some(at(-2)), times(1, None).from, Duration::minutes(5));
        assert_eq!(late.first(), None, "it is from before the change");
        late.begins(Some(at(8)), times(8, None).from, Duration::minutes(5));
        late.begins(Some(at(13)), times(13, None).from, Duration::minutes(5));
        assert_eq!(late.first(), Some(at(8)));
        let c = Counts::of(&counted(5, 28, &DAY), &late, times(30, None));
        assert_eq!(c.since, Some((at(15), at(23), (1, 60))));
        // Not counted since the change, or not for long enough.
        for as_of in [0, 3, 8, 13] {
            let c = Counts::of(&counted(5, as_of, &DAY), &Tally::default(), times(16, None));
            assert_eq!((c.since, c.as_of), (None, Some(at(as_of))));
        }
    }

    #[test]
    fn nothing_from_after_another_took_its_place_is_in_it() {
        let of = |end| {
            Counts::of(
                &counted(5, 28, &DAY),
                &Tally::default(),
                times(30, Some(end)),
            )
        };
        // It counted at 12:18 last before that, and what it spreads until then begins at 12:15.
        assert_eq!(of(19).since, Some((at(10), at(13), (0, 30))));
        assert_eq!(of(18).since, Some((at(10), at(13), (0, 30))));
        assert_eq!(of(17).since, None);
        assert_eq!(of(29).since, Some((at(10), at(23), (1, 90))));
    }

    /// A day later iii cloud tells it in longer parts: what was counted stays, and what came after it is added.
    #[test]
    fn what_was_counted_is_not_forgotten() {
        let first = Counts::of(&counted(5, 33, &DAY), &Tally::default(), times(35, None));
        assert_eq!(first.since, Some((at(10), at(28), (1, 120))));
        assert_eq!(first.tally.until(), Some(at(15)));
        let later = counted(
            15,
            63,
            &[(15, 1, 90), (30, 0, 80), (45, 2, 80), (60, 0, 20)],
        );
        let next = Counts::of(&later, &first.tally, times(65, None));
        assert_eq!(next.since, Some((at(10), at(58), (3, 280))));
        assert_eq!(
            (next.new, next.last_failed_at),
            (((3, 250), Some(at(15))), Some(at(45)))
        );
        assert_eq!(next.tally.until(), Some(at(45)));
        // In parts of two hours the time from then on has no beginning.
        let long = counted(120, 1500, &[(0, 3, 300), (120, 0, 300)]);
        assert_eq!(
            Counts::of(&long, &next.tally, times(1501, None)).since,
            None
        );
        // Nothing failed since: when the last one did is still known.
        let calm = counted(
            15,
            123,
            &[
                (45, 0, 80),
                (60, 0, 80),
                (75, 0, 80),
                (90, 0, 80),
                (105, 0, 80),
            ],
        );
        let calm = Counts::of(&calm, &next.tally, times(125, None));
        assert_eq!(
            (calm.since.unwrap().2, calm.last_failed_at),
            ((1, 600), Some(at(15)))
        );
    }

    /// The hour before the version, or the last whole part of a day that is told in longer ones.
    #[test]
    fn how_many_failed_before_the_version_with_the_problem() {
        let every = Duration::minutes(5);
        let hour = [
            (-90, 9, 90),
            (-60, 1, 50),
            (-10, 1, 40),
            (-5, 30, 30),
            (0, 30, 90),
        ];
        assert_eq!(before(&counted(5, 60, &hour), at(2), every), Some((2, 90)));
        let day = [(-240, 9, 90), (-120, 5, 100), (0, 30, 90)];
        assert_eq!(
            before(&counted(120, 60, &day), at(100), every),
            Some((5, 100))
        );
        assert_eq!(before(&counted(120, 60, &day), at(-120), every), None);
        // None came: how many of them fail is not known.
        assert_eq!(before(&counted(5, 60, &[(-30, 0, 0)]), at(0), every), None);
    }

    #[test]
    fn nearly_all_of_them_is_nine_in_ten() {
        for (share, all) in [
            ((10, 10), true),
            ((9, 9), false),
            ((10, 11), true),
            ((10, 12), false),
            ((450, 500), true),
            ((449, 500), false),
            ((0, 0), false),
        ] {
            assert_eq!(nearly_all(share), all, "{share:?}");
        }
    }

    #[test]
    fn requests_that_fail_as_often_as_then() {
        let most = u64::MAX;
        for (then, calm, now, back) in [
            ((30, 90), (0, 900), (0, 0), false),
            ((30, 90), (0, 900), (1, 90), false),
            ((30, 90), (0, 900), (15, 90), true),
            ((30, 90), (0, 900), (14, 90), false),
            ((0, 0), (0, 900), (2, 4), true),
            // One alone may be any other.
            ((0, 0), (0, 900), (1, 2), false),
            ((most, most), (0, most), (most / 5, most / 5), true),
            // One in twenty failed before it, and one in eleven with it. One in twenty is as before.
            ((90, 1000), (45, 900), (50, 1000), false),
            ((90, 1000), (45, 900), (95, 1000), true),
            // As often as with it, but too few to tell.
            ((90, 1000), (45, 900), (5, 50), false),
            // And few came before it.
            ((30, 90), (0, 5), (4, 12), false),
        ] {
            assert_eq!(
                fails_again(then, calm, now),
                back,
                "{then:?} {calm:?} {now:?}"
            );
        }
    }
}
