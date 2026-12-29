//! What a saved schedule did: the cursor that keeps a scheduled time from
//! running twice, the totals and the last runs.
//!
//! Every change is a pure function from one [`Log`] to the next. The
//! [keeper](crate::keeper) writes the result with a compare-and-set, so what
//! is decided here is decided over what is really stored.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Runs kept, the newest first.
pub const KEPT_RUNS: usize = 200;
/// Hours kept, for a schedule that counts by the hour: a week.
pub const KEPT_HOURS: usize = 7 * 24;
/// A schedule that fires more often than once a minute counts its runs by the
/// hour, and keeps one by one only those that did not go well.
pub const MAX_PER_DAY_ONE_BY_ONE: u64 = 24 * 60;
const MAX_ERROR: usize = 300;
const HOUR_MS: i64 = 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Started, with no answer yet.
    Running,
    Ok,
    Failed,
    /// The harness refused it: whoever made the schedule may not make that
    /// call any more. Nothing was called.
    Blocked,
    /// The worker, or the engine, stopped before the answer. The target may
    /// have done its work or not; it is not called again for this fire.
    Interrupted,
    /// The fire came while the run before it was still in progress, or
    /// somebody asked for it not to run ([`Run::skipped_by`]).
    Skipped,
    /// Nothing could run it: the computer, the engine or this worker was off,
    /// or State did not answer.
    Missed,
    /// A tick sent to the observers of `cron::on-tick`, which do not say how
    /// it went.
    Sent,
}

impl RunStatus {
    /// Whether a run started, even if the harness then refused the call.
    pub fn started(self) -> bool {
        !matches!(self, Self::Skipped | Self::Missed)
    }

    pub fn went_wrong(self) -> bool {
        matches!(self, Self::Failed | Self::Blocked | Self::Interrupted)
    }
}

/// Who asked for a fire not to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Asker {
    /// The calling worker's name, or `agent`. Absent for an agent when
    /// somebody outside its chat asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The chat of the agent that asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// A fire to come that somebody asked to skip. It is kept with the runs, not
/// with the schedule: the compare-and-set that takes a fire to run it and the
/// one that skips it are over the same record, so only one of them is made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skip {
    pub at: i64,
    /// Of the run that will say it was skipped.
    pub id: String,
    /// The schedule's `times_revision`: a fire of other times is another.
    pub times_revision: u64,
    pub by: Asker,
}

/// One fire, or a stretch of fires nothing ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// Also the id of the run's trace: 32 hexadecimal digits.
    pub id: String,
    pub status: RunStatus,
    /// The time it was scheduled for, epoch ms. Absent for a run asked for by
    /// hand. The first of them, when there is a `count`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<i64>,
    /// Epoch ms. Absent when it did not start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// Why it did not go well, cut at 300 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The chat it went to, for a schedule that starts an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The one run made on return for the fires that were missed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub late: bool,
    /// How many fires this stands for, when more than one was missed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The last of them, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// Who asked for it not to run. Absent for one skipped because the run
    /// before it was still in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_by: Option<Asker>,
}

/// A run as its event tells it, to whoever observes: when it was, and how it
/// ended. Why it did not go well, and the chat it went to, are for who reads
/// `cron::runs::list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunNews {
    /// Also the id of the run's trace.
    pub id: String,
    pub status: RunStatus,
    /// Epoch ms. Absent for a run asked for by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_at: Option<i64>,
    /// Epoch ms. Absent when it did not start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    /// From its start to its end. Absent while it is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// The one run made on return for the fires that were missed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub late: bool,
    /// How many fires this stands for, when more than one was missed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The last of them, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// Somebody asked for it not to run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_request: bool,
}

impl From<&Run> for RunNews {
    fn from(run: &Run) -> Self {
        Self {
            id: run.id.clone(),
            status: run.status,
            scheduled_at: run.scheduled_at,
            started_at: run.started_at,
            took_ms: run.took_ms,
            late: run.late,
            count: run.count,
            until: run.until,
            on_request: run.skipped_by.is_some(),
        }
    }
}

impl Run {
    pub fn new(id: String, status: RunStatus, scheduled_at: Option<i64>) -> Self {
        Self {
            id,
            status,
            scheduled_at,
            started_at: None,
            took_ms: None,
            error: None,
            session_id: None,
            late: false,
            count: None,
            until: None,
            skipped_by: None,
        }
    }

    /// Its scheduled time, or when it started if it was asked for by hand.
    pub fn at(&self) -> i64 {
        self.scheduled_at.or(self.started_at).unwrap_or_default()
    }
}

/// Every run since the schedule was made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Totals {
    pub ok: u64,
    pub failed: u64,
    pub blocked: u64,
    pub interrupted: u64,
    pub skipped: u64,
    pub missed: u64,
}

impl Totals {
    fn all(&self) -> u64 {
        let Self {
            ok,
            failed,
            blocked,
            interrupted,
            skipped,
            missed,
        } = self;
        ok + failed + blocked + interrupted + skipped + missed
    }

    fn add(&mut self, status: RunStatus, count: u64) {
        match status {
            RunStatus::Ok => self.ok += count,
            RunStatus::Failed => self.failed += count,
            RunStatus::Blocked => self.blocked += count,
            RunStatus::Interrupted => self.interrupted += count,
            RunStatus::Skipped => self.skipped += count,
            RunStatus::Missed => self.missed += count,
            RunStatus::Running | RunStatus::Sent => {}
        }
    }
}

/// The runs that started in one hour.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hour {
    /// Epoch ms.
    pub from: i64,
    #[serde(default)]
    pub ok: u64,
    /// Failed, blocked and interrupted.
    #[serde(default)]
    pub failed: u64,
    #[serde(default)]
    pub skipped: u64,
    /// The time the runs took, together.
    #[serde(default)]
    pub took_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Log {
    /// The schedule's.
    pub id: String,
    /// The latest scheduled time dealt with: run, skipped or written off.
    /// Nothing scheduled at it or before it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scheduled_at: Option<i64>,
    /// A fire after it that will not run. Whatever moves the cursor past it
    /// writes it down as skipped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<Skip>,
    /// Scheduled fires that ran, against the schedule's `max_fires`.
    #[serde(default)]
    pub fired: u64,
    #[serde(default)]
    pub totals: Totals,
    /// Runs claimed and not answered.
    #[serde(default)]
    pub active: Vec<Run>,
    /// The latest run that ended: an hourly count does not keep it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<Run>,
    /// The latest one that went wrong, however many went well since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_wrong: Option<Run>,
    #[serde(default)]
    pub runs: Vec<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hours: Vec<Hour>,
    /// The run that made the schedule's own chat anew, since the one before
    /// was deleted: no chat gets the id of a deleted one again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_from: Option<String>,
}

/// Fires nothing ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub first: i64,
    pub last: i64,
    pub count: u64,
}

impl Log {
    pub fn of(id: &str) -> Self {
        Self {
            id: id.to_string(),
            ..Self::default()
        }
    }

    /// Whether more was dealt with, or ended, here than in `other`.
    pub fn is_ahead_of(&self, other: &Self) -> bool {
        let reach = |log: &Self| (log.last_scheduled_at, log.totals.all());
        reach(self) > reach(other)
    }

    /// With its cursor at `now`, when it is after `latest`: the clock that
    /// wrote it was ahead, and what it passed over is still to come.
    pub fn put_right(&self, now: i64, latest: i64) -> Option<Self> {
        self.last_scheduled_at.filter(|at| *at > latest)?;
        Some(Self {
            last_scheduled_at: Some(now),
            ..self.clone()
        })
    }

    /// Moves the cursor to `at`.
    fn pass(&mut self, at: i64) {
        self.last_scheduled_at = Some(at);
        if let Some(skip) = self.skip.take_if(|skip| skip.at <= at) {
            self.totals.skipped += 1;
            self.push(Run {
                skipped_by: Some(skip.by),
                ..Run::new(skip.id, RunStatus::Skipped, Some(skip.at))
            });
        }
    }

    /// Whether the fire at `at` is one somebody asked to skip.
    pub fn skips(&self, at: i64) -> bool {
        self.skip.as_ref().is_some_and(|skip| skip.at == at)
    }

    /// Passes over the fire somebody asked to skip, with the fires missed
    /// before it.
    pub fn passed_over(&self, missed: Option<(Gap, &str)>) -> Option<Self> {
        let at = self.skip.as_ref()?.at;
        let mut next = self.clone();
        if let Some((gap, gap_id)) = missed {
            next.write_off(gap, gap_id);
        }
        next.pass(at);
        Some(next)
    }

    /// Takes a scheduled time for `run`, with the fires missed before it.
    /// `None` when that time was already dealt with, or is to be skipped.
    pub fn claimed(&self, run: &Run, missed: Option<Gap>, gap_id: &str) -> Option<Self> {
        if self.holds(&run.id) {
            // The answer to an earlier try was lost: it is ours.
            return Some(self.clone());
        }
        let mut next = self.clone();
        if let Some(at) = run.scheduled_at {
            if self.last_scheduled_at.is_some_and(|last| at <= last) || self.skips(at) {
                return None;
            }
            next.pass(at);
            next.fired += 1;
        }
        if let Some(gap) = missed {
            next.write_off(gap, gap_id);
        }
        next.active.push(run.clone());
        Some(next)
    }

    /// Whether older runs may have been dropped to keep the history short.
    pub fn is_full(&self) -> bool {
        self.runs.len() >= KEPT_RUNS
    }

    /// Whether a run it still knows of went to the chat `session_id`.
    pub fn went_to(&self, session_id: &str) -> bool {
        let runs = self.active.iter().chain(&self.latest).chain(&self.runs);
        runs.filter_map(|run| run.session_id.as_deref())
            .any(|chat| chat == session_id)
    }

    /// Whether the run `id` is in it, answered or not.
    pub fn holds(&self, id: &str) -> bool {
        self.active.iter().chain(&self.runs).any(|run| run.id == id)
    }

    /// Passes over a fire that came while a run was in progress, with the
    /// fires missed before it.
    pub fn skipped(
        &self,
        at: i64,
        id: &str,
        missed: Option<(Gap, &str)>,
        one_by_one: bool,
    ) -> Option<Self> {
        if self.last_scheduled_at.is_some_and(|last| at <= last) {
            return None;
        }
        if self.skips(at) {
            return self.passed_over(missed);
        }
        let mut next = self.clone();
        next.pass(at);
        if let Some((gap, gap_id)) = missed {
            next.write_off(gap, gap_id);
        }
        next.totals.skipped += 1;
        if one_by_one {
            next.push(Run::new(id.to_string(), RunStatus::Skipped, Some(at)));
        } else {
            next.hour(at).skipped += 1;
        }
        Some(next)
    }

    /// Writes off fires that passed with nothing to run them.
    pub fn missed(&self, gap: Gap, id: &str) -> Option<Self> {
        if self.last_scheduled_at.is_some_and(|last| gap.last <= last) {
            return None;
        }
        let mut next = self.clone();
        next.pass(gap.last);
        next.write_off(gap, id);
        Some(next)
    }

    fn write_off(&mut self, gap: Gap, id: &str) {
        self.totals.missed += gap.count;
        let mut run = Run::new(id.to_string(), RunStatus::Missed, Some(gap.first));
        if gap.count > 1 {
            run.count = Some(gap.count);
            run.until = Some(gap.last);
        }
        self.push(run);
    }

    /// Puts `ended`, a run that was in progress, among the ones that ended.
    /// `None` when it already is, or was never in progress.
    pub fn settled(&self, ended: &Run, one_by_one: bool) -> Option<Self> {
        let at = self.active.iter().position(|run| run.id == ended.id)?;
        let mut next = self.clone();
        next.active.remove(at);
        next.end(ended.clone(), one_by_one);
        Some(next)
    }

    /// Marks the runs in progress that `alive` does not know: whoever ran
    /// them stopped before the answer.
    pub fn interrupted(&self, alive: impl Fn(&str) -> bool, one_by_one: bool) -> Option<Self> {
        if self.active.iter().all(|run| alive(&run.id)) {
            return None;
        }
        let mut next = self.clone();
        let (kept, lost): (Vec<Run>, Vec<Run>) =
            next.active.drain(..).partition(|run| alive(&run.id));
        next.active = kept;
        for mut run in lost {
            run.status = RunStatus::Interrupted;
            run.error = Some("the cron worker stopped before the answer".to_string());
            next.end(run, one_by_one);
        }
        Some(next)
    }

    fn end(&mut self, mut run: Run, one_by_one: bool) {
        self.totals.add(run.status, 1);
        run.error = run.error.map(|error| cut(&error));
        self.latest = Some(run.clone());
        if run.status.went_wrong() {
            self.latest_wrong = Some(run.clone());
        }
        if !one_by_one {
            let took = run.took_ms.unwrap_or(0);
            let failed = run.status.went_wrong();
            let hour = self.hour(run.started_at.or(run.scheduled_at).unwrap_or(0));
            hour.took_ms += took;
            if failed {
                hour.failed += 1;
            } else {
                hour.ok += 1;
                return;
            }
        }
        self.push(run);
    }

    fn push(&mut self, run: Run) {
        self.runs.insert(0, run);
        self.runs.truncate(KEPT_RUNS);
    }

    /// The hour `at` is in, the newest first.
    fn hour(&mut self, at: i64) -> &mut Hour {
        let from = at - at.rem_euclid(HOUR_MS);
        let place = self.hours.partition_point(|hour| hour.from > from);
        if self.hours.get(place).is_none_or(|hour| hour.from != from) {
            self.hours.insert(
                place,
                Hour {
                    from,
                    ..Hour::default()
                },
            );
            self.hours.truncate(KEPT_HOURS.max(place + 1));
        }
        &mut self.hours[place]
    }
}

/// The first 300 characters of `error`.
pub fn cut(error: &str) -> String {
    if error.chars().count() <= MAX_ERROR {
        return error.to_string();
    }
    let mut short: String = error.chars().take(MAX_ERROR - 1).collect();
    short.push('…');
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = HOUR_MS;

    fn run(id: &str, at: i64) -> Run {
        Run {
            started_at: Some(at + 3),
            ..Run::new(id.to_string(), RunStatus::Running, Some(at))
        }
    }

    fn ended(id: &str, at: i64, status: RunStatus) -> Run {
        Run {
            status,
            took_ms: Some(40),
            error: status.went_wrong().then(|| "broken".to_string()),
            ..run(id, at)
        }
    }

    #[test]
    fn a_time_is_claimed_once() {
        let log = Log::of("s1");
        let first = log.claimed(&run("a", 1000), None, "gap").unwrap();
        assert_eq!((first.last_scheduled_at, first.fired), (Some(1000), 1));
        for at in [1000, 999] {
            assert_eq!(first.claimed(&run("b", at), None, "gap"), None, "{at}");
            assert_eq!(first.skipped(at, "b", None, true), None);
        }
        // Asked again after its answer was lost, it is the same claim.
        assert_eq!(
            first.claimed(&run("a", 1000), None, "gap"),
            Some(first.clone())
        );
        let settled = first
            .settled(&ended("a", 1000, RunStatus::Ok), true)
            .unwrap();
        assert_eq!(settled.claimed(&run("c", 1000), None, "gap"), None);
        assert_eq!(
            settled.settled(&ended("a", 1000, RunStatus::Ok), true),
            None
        );
        // By hand it takes no time.
        let by_hand = Run {
            scheduled_at: None,
            ..run("d", 1500)
        };
        let asked = settled.claimed(&by_hand, None, "gap").unwrap();
        assert_eq!((asked.last_scheduled_at, asked.fired), (Some(1000), 1));
        assert!(asked.claimed(&run("e", 2000), None, "gap").is_some());
    }

    #[test]
    fn a_skipped_time_is_written_down_by_whatever_goes_past_it() {
        let by = Asker {
            name: Some("laptop".to_string()),
            session_id: None,
        };
        let log = Log {
            skip: Some(Skip {
                at: 2000,
                id: "s".to_string(),
                times_revision: 1,
                by: by.clone(),
            }),
            ..Log::of("s1")
        };
        let gap = Gap {
            first: 3000,
            last: 5000,
            count: 3,
        };
        assert_eq!(log.claimed(&run("a", 2000), None, "g"), None);
        let before = log.claimed(&run("a", 1000), None, "g").unwrap();
        assert!(before.skips(2000) && before.totals.skipped == 0);
        for (what, next, others) in [
            ("itself", log.passed_over(None), 0),
            ("a busy one", log.skipped(2000, "x", None, true), 0),
            ("a later claim", log.claimed(&run("a", 3000), None, "g"), 0),
            ("a later skip", log.skipped(3000, "x", None, true), 1),
            ("what was missed", log.missed(gap, "g"), 0),
        ] {
            let next = next.unwrap();
            let rows: Vec<_> = next.runs.iter().filter(|run| run.id == "s").collect();
            assert_eq!(rows.len(), 1, "{what}");
            assert_eq!(rows[0].skipped_by.as_ref(), Some(&by), "{what}");
            assert_eq!(next.totals.skipped, 1 + others, "{what}");
            assert_eq!(next.skip, None, "{what}");
            assert!(next.last_scheduled_at >= Some(2000), "{what}");
        }
    }

    #[test]
    fn what_was_missed_is_one_row() {
        let gap = Gap {
            first: 1000,
            last: 5000,
            count: 5,
        };
        let log = Log::of("s1").missed(gap, "m").unwrap();
        assert_eq!(log.totals.missed, 5);
        assert_eq!(
            serde_json::to_value(&log.runs).unwrap(),
            serde_json::json!([{
                "id": "m", "status": "missed", "scheduled_at": 1000, "count": 5, "until": 5000,
            }])
        );
        assert_eq!(log.missed(gap, "m2"), None, "written off once");
        let one = Gap {
            first: 6000,
            last: 6000,
            count: 1,
        };
        let claimed = log.claimed(&run("a", 7000), Some(one), "g").unwrap();
        assert_eq!(
            (claimed.totals.missed, claimed.last_scheduled_at),
            (6, Some(7000))
        );
        assert_eq!(
            (claimed.runs[0].id.as_str(), claimed.runs[0].count),
            ("g", None)
        );
        let skipped = log.skipped(7000, "s", Some((one, "g")), true).unwrap();
        assert_eq!((skipped.totals.missed, skipped.totals.skipped), (6, 1));
        let ids: Vec<_> = skipped.runs.iter().map(|run| run.id.as_str()).collect();
        assert_eq!(ids, ["s", "g", "m"]);
    }

    #[test]
    fn a_dense_one_counts_by_the_hour_and_keeps_what_went_wrong() {
        let mut log = Log::of("s1");
        for n in 0..720 {
            let (id, at) = (format!("r{n}"), n * 10_000);
            let status = if n % 100 == 7 {
                RunStatus::Failed
            } else {
                RunStatus::Ok
            };
            log = log.claimed(&run(&id, at), None, "g").unwrap();
            log = log.settled(&ended(&id, at, status), false).unwrap();
        }
        log = log.skipped(7_200_000, "s", None, false).unwrap();
        assert_eq!(log.hours.len(), 3);
        assert_eq!(log.hours[0].from, 2 * HOUR);
        assert_eq!((log.hours[0].ok, log.hours[0].skipped), (0, 1));
        assert_eq!((log.hours[2].ok, log.hours[2].failed), (356, 4));
        assert_eq!(log.hours[2].took_ms, 360 * 40);
        assert_eq!(log.runs.len(), 8);
        assert_eq!(
            (log.totals.ok, log.totals.failed, log.totals.skipped),
            (712, 8, 1)
        );
        assert_eq!(log.latest.as_ref().unwrap().id, "r719");
    }

    #[test]
    fn the_history_stops_growing() {
        let mut log = Log::of("s1");
        for n in 0..400 {
            let at = n * 2 * HOUR;
            let id = format!("r{n}");
            log = log.claimed(&run(&id, at), None, "g").unwrap();
            let failed = Run {
                error: Some("é".repeat(5000)),
                ..ended(&id, at, RunStatus::Failed)
            };
            log = log.settled(&failed, n % 2 == 0).unwrap();
        }
        assert_eq!((log.runs.len(), log.hours.len()), (KEPT_RUNS, KEPT_HOURS));
        assert!(log.is_full());
        assert_eq!(log.runs[0].id, "r399");
        assert_eq!(log.hours[0].from, 399 * 2 * HOUR);
        assert_eq!(
            log.runs[0].error.as_ref().unwrap().chars().count(),
            MAX_ERROR
        );
        assert_eq!(log.totals.failed, 400);
        let bytes = serde_json::to_vec(&log).unwrap().len();
        assert!(bytes < 200_000, "{bytes} bytes");
    }

    #[test]
    fn a_run_nobody_waits_for_was_interrupted() {
        let log = Log::of("s1").claimed(&run("a", 1000), None, "g").unwrap();
        let log = log.claimed(&run("b", 2000), None, "g").unwrap();
        assert_eq!(log.interrupted(|_| true, true), None);
        let after = log.interrupted(|id| id == "b", true).unwrap();
        assert_eq!(after.active, [run("b", 2000)]);
        assert_eq!(after.totals.interrupted, 1);
        assert_eq!(after.runs[0].status, RunStatus::Interrupted);
        // Its answer, if it came after all, changes nothing.
        assert_eq!(after.settled(&ended("a", 1000, RunStatus::Ok), true), None);
    }
}
