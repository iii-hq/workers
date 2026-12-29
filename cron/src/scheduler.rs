//! Scheduling loop: one tokio task per distinct cron expression, retained by
//! the `cron::on-tick` observers of that expression. Port of the builtin's
//! structs.rs: UTC only; no catch-up (always the NEXT upcoming fire from now
//! -- missed runs while down are skipped, never replayed).
//!
//! Each fire hands one [`CronTick`] to the scheduler's [`Ticker`]: the worker
//! calls `cron::on-tick` with it once, and the function's match hook gives it
//! to the observers of that expression. The job stops when its last observer
//! releases it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};
use cron::{Schedule, TimeUnitSpec};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::keeper::{Woke, sleep_until};
use crate::on_tick::CronTick;

/// Where each fire goes: the worker calls `cron::on-tick` with it
/// ([`crate::on_tick::OnTickCaller`]), tests record it. Called on the job's
/// task, so it returns at once. Answers whether the tick went out.
pub trait Ticker: Send + Sync + 'static {
    fn tick(&self, tick: CronTick) -> bool;
}

/// Ticks remembered for each expression, since this worker started.
const REMEMBERED_TICKS: usize = 200;

/// One tick sent: its scheduled time and when it went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    pub scheduled: DateTime<Utc>,
    pub at: DateTime<Utc>,
}

/// The latest ticks of an expression, the newest first, each with when it went
/// on the clock that is never put back.
type SentTicks = Arc<std::sync::Mutex<VecDeque<(Instant, Sent)>>>;

/// One running job and the observers that retain it.
struct Job {
    observers: HashSet<String>,
    handle: JoinHandle<()>,
    sent: SentTicks,
}

#[derive(Default)]
struct Jobs {
    by_expression: HashMap<String, Job>,
    /// What each observer retains, by observer id.
    held: HashMap<String, Held>,
}

struct Held {
    expression: String,
    /// When this worker began to run it for the observer.
    since: DateTime<Utc>,
    /// The same, on the clock that is never put back.
    began: Instant,
}

pub struct Scheduler {
    ticker: Arc<dyn Ticker>,
    jobs: Mutex<Jobs>,
}

/// Parses the fields of an expression, whether or not it still has a fire to
/// come.
pub fn parse_fields(expression: &str) -> anyhow::Result<Schedule> {
    if expression.trim().is_empty() {
        anyhow::bail!("Cron expression is required");
    }
    Schedule::from_str(expression)
        .map_err(|e| anyhow::anyhow!("invalid cron expression '{expression}': {e}"))
}

/// Parses an observer's expression; the message is the rejection's.
pub fn parse_expression(expression: &str) -> anyhow::Result<Schedule> {
    let schedule = parse_fields(expression)?;
    if next_match(&schedule, Utc::now()).is_none() {
        anyhow::bail!("cron expression '{expression}' has no future fire");
    }
    Ok(schedule)
}

/// The first time `schedule` matches after `after`.
///
/// The crate searches the first year it tries from `after`'s month and day,
/// also when that year is a later one: asked in December 2026,
/// `0 0 9 5 1 * 2027` has no match for it. So from a year the expression
/// leaves out, the search starts with the next year it names.
pub fn next_match(schedule: &Schedule, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let year = u32::try_from((after + Duration::seconds(1)).year()).unwrap_or(0);
    if schedule.years().includes(year) {
        return schedule.after(&after).next();
    }
    let named = i32::try_from(schedule.years().range(year..).next()?).ok()?;
    let start = Utc.with_ymd_and_hms(named, 1, 1, 0, 0, 0).single()?;
    schedule.after(&(start - Duration::seconds(1))).next()
}

impl Scheduler {
    pub fn new(ticker: Arc<dyn Ticker>) -> Self {
        Self {
            ticker,
            jobs: Mutex::new(Jobs::default()),
        }
    }

    /// Retains the job of `expression` for `observer_id`, starting it when it
    /// is the first. An observer retained again under the same expression
    /// keeps one place; under another expression it leaves its old one.
    pub async fn retain(&self, observer_id: &str, expression: &str) -> anyhow::Result<()> {
        let schedule = parse_expression(expression)?;
        let mut jobs = self.jobs.lock().await;
        if let Some(held) = jobs.held.get(observer_id) {
            if held.expression == expression {
                return Ok(());
            }
            Self::take(&mut jobs, observer_id);
        }
        jobs.held.insert(
            observer_id.to_string(),
            Held {
                expression: expression.to_string(),
                since: Utc::now(),
                began: Instant::now(),
            },
        );
        if let Some(job) = jobs.by_expression.get_mut(expression) {
            job.observers.insert(observer_id.to_string());
            return Ok(());
        }
        let sent = SentTicks::default();
        let handle = spawn_job(
            schedule,
            expression.to_string(),
            self.ticker.clone(),
            sent.clone(),
            Utc::now,
        );
        jobs.by_expression.insert(
            expression.to_string(),
            Job {
                observers: HashSet::from([observer_id.to_string()]),
                handle,
                sent,
            },
        );
        Ok(())
    }

    /// Releases the job `observer_id` retains; the job stops with its last
    /// observer. `false` when the observer retained nothing.
    pub async fn release(&self, observer_id: &str) -> bool {
        let mut jobs = self.jobs.lock().await;
        if !jobs.held.contains_key(observer_id) {
            return false;
        }
        Self::take(&mut jobs, observer_id);
        true
    }

    /// Takes `observer_id` out of its job, and stops the job when it was the
    /// last.
    fn take(jobs: &mut Jobs, observer_id: &str) {
        let Some(Held { expression, .. }) = jobs.held.remove(observer_id) else {
            return;
        };
        let now_empty = jobs.by_expression.get_mut(&expression).is_some_and(|job| {
            job.observers.remove(observer_id);
            job.observers.is_empty()
        });
        if now_empty && let Some(job) = jobs.by_expression.remove(&expression) {
            job.handle.abort();
        }
    }

    /// Number of running jobs: one per distinct expression.
    pub async fn job_count(&self) -> usize {
        self.jobs.lock().await.by_expression.len()
    }

    /// Whether `observer_id` retains a job.
    pub async fn retains(&self, observer_id: &str) -> bool {
        self.jobs.lock().await.held.contains_key(observer_id)
    }

    /// Every observer that retains a job, with when it began to.
    pub async fn running(&self) -> HashMap<String, DateTime<Utc>> {
        let jobs = self.jobs.lock().await;
        jobs.held
            .iter()
            .map(|(observer_id, held)| (observer_id.clone(), held.since))
            .collect()
    }

    /// The latest ticks sent to `observer_id`, the newest first. `None` when
    /// it retains nothing.
    pub async fn sent(&self, observer_id: &str) -> Option<Vec<Sent>> {
        let jobs = self.jobs.lock().await;
        let held = jobs.held.get(observer_id)?;
        let sent = &jobs.by_expression.get(&held.expression)?.sent;
        let sent = sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(
            sent.iter()
                .take_while(|(went, _)| *went >= held.began)
                .map(|(_, tick)| *tick)
                .collect(),
        )
    }

    /// Stops every job and forgets every observer.
    pub async fn shutdown(&self) {
        let mut jobs = self.jobs.lock().await;
        for (_, job) in jobs.by_expression.drain() {
            job.handle.abort();
        }
        jobs.held.clear();
    }
}

/// The fire a job waits for: the first one after the current time and after
/// the job's previous fire. Counting from the previous fire keeps it from firing
/// that time twice when the clock is put back; counting from the current time
/// skips the fires missed while the job was not running (no catch-up).
fn next_fire(
    schedule: &Schedule,
    current: DateTime<Utc>,
    previous: Option<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    let from = previous.map_or(current, |previous| previous.max(current));
    next_match(schedule, from)
}

fn spawn_job(
    schedule: Schedule,
    expression: String,
    ticker: Arc<dyn Ticker>,
    sent: SentTicks,
    now: impl Fn() -> DateTime<Utc> + Send + Sync + 'static,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut previous = None;
        loop {
            let current = now();
            let Some(next) = next_fire(&schedule, current, previous) else {
                tracing::info!(expression = %expression, "schedule exhausted; stopping job");
                break;
            };
            // By the wall clock: one sleep for the whole time would be late by
            // as long as the computer slept meanwhile.
            if sleep_until(&now, next).await == Woke::PutBack && now() < next {
                continue;
            }
            previous = Some(next);

            let at = now();
            let went = ticker.tick(CronTick {
                expression: expression.clone(),
                scheduled_time: next.to_rfc3339(),
                actual_time: at.to_rfc3339(),
            });
            if went {
                let mut sent = sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let tick = Sent {
                    scheduled: next,
                    at,
                };
                sent.push_front((Instant::now(), tick));
                sent.truncate(REMEMBERED_TICKS);
            }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Records every tick it is handed.
    #[derive(Default)]
    pub(crate) struct RecordingTicker {
        pub(crate) ticks: std::sync::Mutex<Vec<CronTick>>,
    }

    impl RecordingTicker {
        pub(crate) fn count(&self, expression: &str) -> usize {
            self.ticks
                .lock()
                .unwrap()
                .iter()
                .filter(|tick| tick.expression == expression)
                .count()
        }

        fn of(&self, expression: &str) -> Vec<CronTick> {
            self.ticks
                .lock()
                .unwrap()
                .iter()
                .filter(|tick| tick.expression == expression)
                .cloned()
                .collect()
        }
    }

    impl Ticker for RecordingTicker {
        fn tick(&self, tick: CronTick) -> bool {
            self.ticks.lock().unwrap().push(tick);
            true
        }
    }

    pub(crate) fn recording_scheduler() -> (Scheduler, Arc<RecordingTicker>) {
        let ticker = Arc::new(RecordingTicker::default());
        (Scheduler::new(ticker.clone()), ticker)
    }

    const EVERY_SECOND: &str = "*/1 * * * * *";
    const EVEN_SECONDS: &str = "*/2 * * * * *";

    async fn wait_until(what: &str, cond: impl Fn() -> bool) {
        for _ in 0..60 {
            if cond() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("timed out waiting for {what}");
    }

    async fn settle() {
        // Past any fire already in progress, then one more period.
        tokio::time::sleep(std::time::Duration::from_millis(1300)).await;
    }

    #[test]
    fn a_job_that_wakes_before_its_fire_on_the_wall_clock_fires_the_next_one() {
        let schedule = Schedule::from_str(EVERY_SECOND).unwrap();
        let fire = Utc.with_ymd_and_hms(2026, 10, 30, 14, 1, 14).unwrap();
        let early = fire - chrono::Duration::microseconds(500);
        assert_eq!(next_fire(&schedule, early, None), Some(fire));
        assert_eq!(
            next_fire(&schedule, early, Some(fire)),
            Some(fire + chrono::Duration::seconds(1)),
            "the fire it slept for is not fired twice"
        );
    }

    #[test]
    fn a_job_skips_the_fires_it_missed() {
        let schedule = Schedule::from_str(EVERY_SECOND).unwrap();
        let previous = Utc.with_ymd_and_hms(2026, 10, 30, 14, 1, 14).unwrap();
        let late = previous + chrono::Duration::milliseconds(5_300);
        assert_eq!(
            next_fire(&schedule, late, Some(previous)),
            Some(previous + chrono::Duration::seconds(6)),
            "the next fire after the current time, with no catch-up"
        );
    }

    /// One tick of a daily job, on a clock that reads 14:00 at first and is
    /// moved by `moved` right after the job's first look at it, and how long
    /// the job waited for it on tokio's clock, which such a move leaves alone.
    async fn tick_at_three(moved: Duration) -> (CronTick, Duration) {
        let base = Utc.with_ymd_and_hms(2026, 10, 30, 14, 0, 0).unwrap();
        let started = tokio::time::Instant::now();
        let clock = move || {
            let passed = Duration::from_std(started.elapsed()).unwrap();
            base + passed + if passed.is_zero() { passed } else { moved }
        };
        let ticker = Arc::new(RecordingTicker::default());
        let daily = "0 0 15 * * *";
        let job = spawn_job(
            Schedule::from_str(daily).unwrap(),
            daily.to_string(),
            ticker.clone(),
            SentTicks::default(),
            clock,
        );
        while ticker.count(daily) == 0 {
            assert!(started.elapsed().as_secs() < 86_400, "no tick in a day");
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let waited = Duration::from_std(started.elapsed()).unwrap();
        tokio::time::sleep(std::time::Duration::from_secs(3_600)).await;
        job.abort();
        assert_eq!(ticker.count(daily), 1, "the fire comes once");
        (ticker.of(daily)[0].clone(), waited)
    }

    #[tokio::test(start_paused = true)]
    async fn a_job_is_not_late_by_the_time_the_computer_slept() {
        let (tick, waited) = tick_at_three(Duration::hours(8)).await;
        assert_eq!(tick.scheduled_time, "2026-10-30T15:00:00+00:00");
        assert!(waited <= Duration::seconds(31), "{waited}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_job_waits_for_its_time_on_a_clock_that_was_put_back() {
        let (tick, waited) = tick_at_three(Duration::hours(-2)).await;
        assert_eq!(tick.scheduled_time, "2026-10-30T15:00:00+00:00");
        assert!(tick.actual_time >= tick.scheduled_time, "{tick:?}");
        assert!(waited >= Duration::hours(3), "{waited}");
    }

    #[test]
    fn a_year_still_to_come_has_its_fires() {
        let after = Utc.with_ymd_and_hms(2026, 12, 20, 14, 0, 0).unwrap();
        for (expression, fires) in [
            ("0 0 9 5 1 * 2027", vec!["2027-01-05T09:00:00+00:00"]),
            ("0 0 9 10 12 * 2027", vec!["2027-12-10T09:00:00+00:00"]),
            (
                "0 0 9 5 1 * 2028,2030",
                vec!["2028-01-05T09:00:00+00:00", "2030-01-05T09:00:00+00:00"],
            ),
            ("0 0 9 5 1 * 2025", vec![]),
            (
                "30 59 23 31 12 * 2026-2027",
                vec!["2026-12-31T23:59:30+00:00", "2027-12-31T23:59:30+00:00"],
            ),
        ] {
            let schedule = Schedule::from_str(expression).unwrap();
            let mut at = after;
            let mut found = Vec::new();
            while let Some(fire) = next_match(&schedule, at) {
                found.push(fire.to_rfc3339());
                at = fire;
            }
            assert_eq!(found, fires, "{expression}");
        }
    }

    #[tokio::test]
    async fn retain_rejects_an_empty_or_invalid_expression() {
        let (s, _ticker) = recording_scheduler();
        for (expression, message) in [
            ("", "Cron expression is required"),
            ("   ", "Cron expression is required"),
            ("not a cron", "invalid cron expression 'not a cron'"),
            ("* * * * *", "invalid cron expression '* * * * *'"),
            ("0 0 0 1 1 * 2020", "has no future fire"),
        ] {
            let err = s.retain("o1", expression).await.unwrap_err();
            assert!(err.to_string().contains(message), "{expression:?}: {err}");
        }
        assert_eq!(s.job_count().await, 0);
        assert!(!s.release("o1").await, "a refused observer retains nothing");
    }

    #[tokio::test]
    async fn a_job_ticks_with_its_expression_and_both_times() {
        let (s, ticker) = recording_scheduler();
        s.retain("o1", EVERY_SECOND).await.unwrap();
        wait_until("a tick", || ticker.count(EVERY_SECOND) >= 1).await;
        s.shutdown().await;
        let tick = ticker.of(EVERY_SECOND)[0].clone();
        assert_eq!(tick.expression, EVERY_SECOND);
        let scheduled = chrono::DateTime::parse_from_rfc3339(&tick.scheduled_time).unwrap();
        let actual = chrono::DateTime::parse_from_rfc3339(&tick.actual_time).unwrap();
        assert!(actual >= scheduled, "{tick:?}");
    }

    /// Filters compare strings by code point, so a time bound orders ticks
    /// only when it is written in the form the worker emits.
    #[tokio::test]
    async fn tick_times_are_rfc3339_with_a_plus_zero_offset() {
        let (s, ticker) = recording_scheduler();
        s.retain("o1", EVERY_SECOND).await.unwrap();
        wait_until("a tick", || ticker.count(EVERY_SECOND) >= 1).await;
        s.shutdown().await;
        let tick = ticker.of(EVERY_SECOND)[0].clone();
        for time in [&tick.scheduled_time, &tick.actual_time] {
            assert!(time.ends_with("+00:00"), "{time}");
        }
        // Whole seconds: `YYYY-MM-DDTHH:MM:SS+00:00`.
        assert_eq!(
            tick.scheduled_time.len(),
            "2026-11-01T00:00:00+00:00".len(),
            "{}",
            tick.scheduled_time
        );
        // A `$gte` bound at the fire's own time, in the emitted form, keeps
        // it; the same instant written with `Z` sorts after it.
        let at = tick.scheduled_time.as_str();
        assert!(at >= at.to_string().as_str());
        assert!(at < at.replace("+00:00", "Z").as_str());
    }

    /// Each filter example on `input.scheduled_time` or `input.actual_time`
    /// in the README and SKILL.md bounds it with a time in the emitted form.
    #[test]
    fn the_docs_write_time_bounds_in_the_emitted_form() {
        for (doc, text) in [
            ("README.md", include_str!("../README.md")),
            ("skills/SKILL.md", include_str!("../skills/SKILL.md")),
        ] {
            let mut bounds = 0;
            let examples = text.lines().filter(|line| {
                line.contains("'input.scheduled_time'") || line.contains("'input.actual_time'")
            });
            for line in examples {
                let quoted = line.split('\'').skip(1).step_by(2);
                for time in quoted.filter(|q| q.starts_with(|c: char| c.is_ascii_digit())) {
                    let parsed = chrono::DateTime::parse_from_rfc3339(time)
                        .unwrap_or_else(|e| panic!("{doc}: {time}: {e}"));
                    assert_eq!(
                        parsed.with_timezone(&Utc).to_rfc3339(),
                        time,
                        "{doc}: {time} is not in the form the worker emits"
                    );
                    bounds += 1;
                }
            }
            assert!(bounds > 0, "{doc} shows a time filter");
        }
    }

    #[tokio::test]
    async fn observers_of_one_expression_share_one_job_that_ticks_once_per_fire() {
        let (s, ticker) = recording_scheduler();
        for id in ["o1", "o2", "o3"] {
            s.retain(id, EVERY_SECOND).await.unwrap();
        }
        assert_eq!(s.job_count().await, 1, "one job per distinct expression");
        wait_until("three fires", || ticker.count(EVERY_SECOND) >= 3).await;
        s.shutdown().await;
        let ticks = ticker.of(EVERY_SECOND);
        let fires: std::collections::BTreeSet<_> =
            ticks.iter().map(|t| t.scheduled_time.clone()).collect();
        assert_eq!(fires.len(), ticks.len(), "one tick per fire: {ticks:?}");
    }

    #[tokio::test]
    async fn an_observer_has_its_ticks_also_when_the_clock_is_put_back() {
        let (s, _) = recording_scheduler();
        s.retain("before", EVERY_SECOND).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        s.retain("after", EVERY_SECOND).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        // It began while the clock was an hour ahead.
        let ahead = Utc::now() + Duration::hours(1);
        s.jobs.lock().await.held.get_mut("after").unwrap().since = ahead;
        let (all, own) = (
            s.sent("before").await.unwrap(),
            s.sent("after").await.unwrap(),
        );
        assert!(
            !own.is_empty() && own.len() < all.len(),
            "{own:?} of {all:?}"
        );
        s.shutdown().await;
    }

    #[tokio::test]
    async fn each_expression_ticks_on_its_own_schedule() {
        let (s, ticker) = recording_scheduler();
        s.retain("every", EVERY_SECOND).await.unwrap();
        s.retain("even", EVEN_SECONDS).await.unwrap();
        assert_eq!(s.job_count().await, 2);
        wait_until("both ticked", || {
            ticker.count(EVERY_SECOND) >= 3 && ticker.count(EVEN_SECONDS) >= 1
        })
        .await;
        s.shutdown().await;
        for tick in ticker.of(EVEN_SECONDS) {
            let at = chrono::DateTime::parse_from_rfc3339(&tick.scheduled_time).unwrap();
            assert_eq!(chrono::Timelike::second(&at) % 2, 0, "{tick:?}");
        }
    }

    #[tokio::test]
    async fn the_job_stops_with_its_last_observer() {
        let (s, ticker) = recording_scheduler();
        s.retain("o1", EVERY_SECOND).await.unwrap();
        s.retain("o2", EVERY_SECOND).await.unwrap();
        wait_until("a tick", || ticker.count(EVERY_SECOND) >= 1).await;

        assert!(s.release("o1").await);
        assert_eq!(s.job_count().await, 1, "o2 keeps the job");
        let seen = ticker.count(EVERY_SECOND);
        settle().await;
        assert!(ticker.count(EVERY_SECOND) > seen, "the job keeps ticking");

        assert!(s.release("o2").await);
        assert_eq!(s.job_count().await, 0, "the last observer stops the job");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let seen = ticker.count(EVERY_SECOND);
        settle().await;
        assert_eq!(
            ticker.count(EVERY_SECOND),
            seen,
            "a stopped job ticks no more"
        );
    }

    #[tokio::test]
    async fn releasing_an_unknown_observer_changes_nothing() {
        let (s, _ticker) = recording_scheduler();
        s.retain("o1", EVERY_SECOND).await.unwrap();
        assert!(!s.release("ghost").await);
        assert_eq!(s.job_count().await, 1);
        s.shutdown().await;
    }

    #[tokio::test]
    async fn an_observer_retained_again_keeps_one_place() {
        let (s, ticker) = recording_scheduler();
        assert!(!s.retains("o1").await);
        s.retain("o1", "0 0 9 * * Mon-Fri").await.unwrap();
        s.retain("o1", "0 0 9 * * Mon-Fri").await.unwrap();
        assert_eq!(s.job_count().await, 1);
        assert!(s.retains("o1").await);

        s.retain("o1", EVERY_SECOND).await.unwrap();
        assert_eq!(s.job_count().await, 1, "it left its old expression");
        wait_until("a tick", || ticker.count(EVERY_SECOND) >= 1).await;

        assert!(s.release("o1").await);
        assert_eq!(s.job_count().await, 0);
        assert!(!s.retains("o1").await);
        assert!(!s.release("o1").await, "released once");
    }

    #[tokio::test]
    async fn shutdown_stops_every_job() {
        let (s, ticker) = recording_scheduler();
        s.retain("o1", EVERY_SECOND).await.unwrap();
        s.retain("o2", EVEN_SECONDS).await.unwrap();
        s.shutdown().await;
        assert_eq!(s.job_count().await, 0);
        assert!(!s.release("o1").await, "observers are forgotten");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let seen = ticker.ticks.lock().unwrap().len();
        settle().await;
        assert_eq!(ticker.ticks.lock().unwrap().len(), seen);
    }
}
