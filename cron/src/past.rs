//! When a saved schedule ran, from what its [`Log`] keeps.
//!
//! The log has the latest runs one by one. One that fires more often than
//! once a minute counts them by the hour, and keeps one by one only those that
//! did not go well: its expression says when the others were, between the
//! oldest of these and the last time dealt with. Before what is kept nothing
//! is known, and nothing is told.

use chrono::{DateTime, Duration, TimeZone, Utc};

use crate::cadence::{Band, Cadence, Fires, widest_gap};
use crate::log::{Hour, KEPT_HOURS, Log, MAX_PER_DAY_ONE_BY_ONE, RunStatus};

const HOUR: Duration = Duration::hours(1);
const MOMENT: Duration = Duration::milliseconds(1);

/// When it ran in a window.
pub struct Past {
    /// In order.
    pub parts: Vec<Fires>,
    /// What came before it is not known any more. Absent when all of the
    /// window is.
    pub known_from: Option<DateTime<Utc>>,
}

fn instant(ms: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(ms).single()
}

/// When the schedule of `cadence`, whose fires count since `armed`, ran in
/// `[from, to)`.
pub fn past(
    cadence: &Cadence,
    armed: DateTime<Utc>,
    log: &Log,
    (from, to): (DateTime<Utc>, DateTime<Utc>),
    max: usize,
) -> Past {
    let mut ran: Vec<_> = log.active.iter().chain(&log.runs).collect();
    ran.retain(|run| run.status.started());
    let mut ran: Vec<_> = ran.iter().filter_map(|run| instant(run.at())).collect();
    ran.sort_unstable();
    ran.dedup();
    let oldest_run = log.runs.last().and_then(|run| instant(run.at()));
    let oldest_run = oldest_run.filter(|_| log.is_full());

    let mut parts: Vec<(DateTime<Utc>, Fires)> = Vec::new();
    let known_from;
    if cadence.per_day() <= MAX_PER_DAY_ONE_BY_ONE {
        known_from = oldest_run;
        // It may have counted by the hour once, with other times.
        for hour in log.hours.iter().filter_map(|hour| Counted::of(hour, 1)) {
            ran.retain(|at| !hour.has(*at));
            parts.extend(hour.in_window(from, to));
        }
    } else {
        let oldest_hour = log.hours.last().and_then(|hour| instant(hour.from));
        known_from = oldest_hour.filter(|_| log.hours.len() >= KEPT_HOURS);
        // From here on every fire without a run of its own went well.
        let exact = oldest_run.map_or(armed, |oldest| oldest.max(armed));
        let exact = known_from.map_or(exact, |known| known.max(exact));
        let dealt_with = log.last_scheduled_at.and_then(instant).unwrap_or(armed);
        let window = (from.max(exact), to.min(dealt_with + MOMENT));
        parts.extend(
            went_by(cadence, log, window, max)
                .into_iter()
                .map(|part| (window.0, part)),
        );
        ran.retain(|at| *at < exact);
        for hour in &log.hours {
            let Some(mut hour) = Counted::of(hour, cadence.per_hour()) else {
                continue;
            };
            if hour.from + HOUR > exact {
                let since = cadence.count(hour.from.max(exact), hour.from + HOUR);
                hour.ran = hour.ran.saturating_sub(since);
            }
            ran.retain(|at| !hour.has(*at));
            parts.extend(hour.in_window(from, to.min(exact)));
        }
    }
    ran.retain(|at| from <= *at && *at < to && known_from.is_none_or(|known| known <= *at));
    parts.extend(ran.into_iter().map(|at| (at, Fires::Each(vec![at]))));
    parts.sort_by_key(|(at, _)| *at);
    Past {
        parts: parts.into_iter().map(|(_, part)| part).collect(),
        known_from: known_from.filter(|known| from < *known),
    }
}

/// An hour a dense schedule ran in, and how many times: as if from its start,
/// one after the other.
struct Counted {
    from: DateTime<Utc>,
    ran: u64,
    apart: Duration,
}

impl Counted {
    /// `None` when it did not run in it.
    fn of(hour: &Hour, per_hour: u64) -> Option<Self> {
        let ran = hour.ok + hour.failed;
        let apart = i64::try_from(ran.max(per_hour)).ok().filter(|_| ran > 0)?;
        Some(Self {
            from: instant(hour.from)?,
            ran,
            apart: HOUR / i32::try_from(apart).unwrap_or(i32::MAX),
        })
    }

    fn has(&self, at: DateTime<Utc>) -> bool {
        (self.from..self.from + HOUR).contains(&at)
    }

    fn in_window(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Option<(DateTime<Utc>, Fires)> {
        let at = |nth: u64| self.from + self.apart * i32::try_from(nth).unwrap_or(i32::MAX);
        let mut each = (0..self.ran).map(at).filter(|at| from <= *at && *at < to);
        let first = each.next()?;
        let last = each.next_back().unwrap_or(first);
        let count = ((last - first).num_milliseconds() / self.apart.num_milliseconds().max(1)) + 1;
        let band = Band {
            count: count.unsigned_abs(),
            spans: vec![(first, last)],
        };
        Some((first, Fires::Band(band)))
    }
}

/// The times of `cadence` in `[from, to)` but the ones the log says did not
/// run.
fn went_by(
    cadence: &Cadence,
    log: &Log,
    (from, to): (DateTime<Utc>, DateTime<Utc>),
    max: usize,
) -> Vec<Fires> {
    if to <= from {
        return Vec::new();
    }
    let widest = widest_gap(from, to, max);
    let mut stopped: Vec<(DateTime<Utc>, DateTime<Utc>)> = log
        .runs
        .iter()
        .filter(|run| matches!(run.status, RunStatus::Missed | RunStatus::Skipped))
        .filter_map(|run| Some((instant(run.at())?, instant(run.until.unwrap_or(run.at()))?)))
        .filter(|(first, last)| *first < to && *last >= from)
        .collect();
    stopped.sort_unstable();
    let mut parts = Vec::new();
    let mut at = from;
    let mut short = Vec::new();
    for (first, last) in stopped {
        // A short one would not show in the band: it is only not counted.
        if last - first < widest {
            short.push((first, last));
            continue;
        }
        if at < first {
            parts.push(cadence.fires(at, first, max));
        }
        at = at.max(last + MOMENT);
    }
    if at < to {
        parts.push(cadence.fires(at, to, max));
    }
    for part in &mut parts {
        match part {
            Fires::Each(each) => {
                each.retain(|at| !short.iter().any(|(first, last)| first <= at && at <= last));
            }
            Fires::Band(band) => {
                let (Some((start, _)), Some((_, end))) = (band.spans.first(), band.spans.last())
                else {
                    continue;
                };
                for (first, last) in &short {
                    let (first, last) = (first.max(start), last.min(end));
                    let did_not = cadence.count(*first, *last + MOMENT);
                    band.count = band.count.saturating_sub(did_not);
                }
            }
        }
    }
    parts.retain(|part| !matches!(part, Fires::Each(each) if each.is_empty()));
    parts
}
