//! When a saved schedule ran, from what its [`Log`] keeps.
//!
//! The log has the latest runs one by one. One that fires more often than
//! once a minute counts them by the hour, and keeps one by one only those that
//! did not go well: its expression says when the others were, between the
//! oldest of these and the last time dealt with. An hour in which it passed
//! over fires, because a run was still going, says how many and not which: up
//! to its end only the count of each hour is told. Before what is kept nothing
//! is known, and nothing is told.

use chrono::{DateTime, Duration, TimeZone, Utc};

use crate::cadence::{Band, Cadence, Fires, widest_gap};
use crate::log::{Hour, KEPT_HOURS, Log, MAX_PER_DAY_ONE_BY_ONE, Run, RunStatus};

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
    let times = |runs: &[Run]| {
        let started = runs.iter().filter(|run| run.status.started());
        let mut times: Vec<_> = started.filter_map(|run| instant(run.at())).collect();
        times.sort_unstable();
        times.dedup();
        times
    };
    let mut ran = times(&log.runs);
    // No hour counts these yet.
    let mut in_progress = times(&log.active);
    let oldest_run = log.runs.last().and_then(|run| instant(run.at()));
    let oldest_run = oldest_run.filter(|_| log.is_full());

    let mut parts: Vec<(DateTime<Utc>, Fires)> = Vec::new();
    let known_from;
    let dealt_with = log.last_scheduled_at.and_then(instant).unwrap_or(armed);
    let end = dealt_with + MOMENT;
    if cadence.per_day() <= MAX_PER_DAY_ONE_BY_ONE {
        known_from = oldest_run;
        // It may have counted by the hour once, with other times.
        for hour in log
            .hours
            .iter()
            .filter_map(|hour| Counted::of(hour, 1, end))
        {
            ran.retain(|at| !hour.has(*at));
            parts.extend(hour.in_window(from, to));
        }
    } else {
        let oldest_hour = log.hours.last().and_then(|hour| instant(hour.from));
        known_from = oldest_hour.filter(|_| log.hours.len() >= KEPT_HOURS);
        // From here on every fire without a run of its own went well.
        let exact = oldest_run.map_or(armed, |oldest| oldest.max(armed));
        let exact = known_from.map_or(exact, |known| known.max(exact));
        let passed_over = log.hours.iter().filter(|hour| hour.skipped > 0);
        let passed_over = passed_over.filter_map(|hour| instant(hour.from)).max();
        let exact = passed_over.map_or(exact, |hour| exact.max(hour + HOUR));
        let window = (from.max(exact), to.min(end));
        parts.extend(
            went_by(cadence, log, window, max)
                .into_iter()
                .map(|part| (window.0, part)),
        );
        ran.retain(|at| *at < exact);
        in_progress.retain(|at| *at < exact);
        for hour in &log.hours {
            let Some(mut hour) = Counted::of(hour, cadence.per_hour(), end) else {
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
    ran.append(&mut in_progress);
    ran.retain(|at| from <= *at && *at < to && known_from.is_none_or(|known| known <= *at));
    parts.extend(ran.into_iter().map(|at| (at, Fires::Each(vec![at]))));
    parts.sort_by_key(|(at, _)| *at);
    Past {
        parts: parts.into_iter().map(|(_, part)| part).collect(),
        known_from: known_from.filter(|known| from < *known),
    }
}

/// An hour a dense schedule ran in, and how many times: as if from its start,
/// one after the other, or all over it when it passed over some.
struct Counted {
    from: DateTime<Utc>,
    ran: u64,
    apart: Duration,
}

impl Counted {
    /// `None` when it did not run in it. Nothing ran from `end` on.
    fn of(hour: &Hour, per_hour: u64, end: DateTime<Utc>) -> Option<Self> {
        let from = instant(hour.from)?;
        let ran = hour.ok + hour.failed;
        if ran == 0 {
            return None;
        }
        let (length, times) = if hour.skipped > 0 {
            ((end - from).clamp(MOMENT, HOUR), ran)
        } else {
            (HOUR, ran.max(per_hour))
        };
        Some(Self {
            from,
            ran,
            apart: length / i32::try_from(times).unwrap_or(i32::MAX),
        })
    }

    fn has(&self, at: DateTime<Utc>) -> bool {
        (self.from..self.from + HOUR).contains(&at)
    }

    fn in_window(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Option<(DateTime<Utc>, Fires)> {
        let at = |nth: u64| self.from + self.apart * i32::try_from(nth).unwrap_or(i32::MAX);
        let each = (0..self.ran).map(at).filter(|at| from <= *at && *at < to);
        let each: Vec<_> = each.collect();
        let (first, last) = (*each.first()?, *each.last()?);
        let band = Band {
            count: each.len() as u64,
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
        .collect();
    // These wait for a run that is still to be made.
    let waiting = log.waiting.iter();
    stopped.extend(waiting.filter_map(|wait| Some((instant(wait.since)?, instant(wait.at)?))));
    stopped.retain(|(first, last)| *first < to && *last >= from);
    stopped.sort_unstable();
    // One that was skipped may lie in a stretch that waits: it counts once.
    stopped.dedup_by(|next, before| {
        let overlaps = next.0 <= before.1;
        if overlaps {
            before.1 = before.1.max(next.1);
        }
        overlaps
    });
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
