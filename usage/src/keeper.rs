//! Reads the engine's counts into the days.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Mutex;

use crate::days::{DAY_MS, day_of};
use crate::engine::Engine;
use crate::ledger::{Counts, Day, Open, Reading};
use crate::names::counted;
use crate::records::{Records, failed, read};

/// Days kept, the open one with them.
pub const KEPT_DAYS: usize = 400;
/// Between two readings: the most that is lost when the engine stops. The
/// engine has no event for its counts, and an observer on every function would
/// add a call to each call it counts.
const EVERY_MS: i64 = 5 * 60_000;
const RETRY: Duration = Duration::from_secs(10);
/// Failures in a row that somebody should hear of.
const TOO_MANY: u32 = 6;

const METRICS_FN: &str = "engine::metrics::list";
/// No metric has this name, so the answer leaves out the workers' metrics,
/// which can be many.
const NO_METRIC: &str = "usage::none";
const WORKERS_FN: &str = "engine::workers::list";
/// The `runtime` of the workers that are part of the engine.
const BUILT_IN: &str = "engine";

pub struct Keeper {
    engine: Arc<dyn Engine>,
    records: Records,
    /// One thing at a time.
    turn: Mutex<()>,
}

#[derive(Deserialize)]
struct Metrics {
    engine_metrics: EngineMetrics,
}

#[derive(Deserialize)]
struct EngineMetrics {
    invocations: Invocations,
}

#[derive(Deserialize)]
struct Invocations {
    by_function: BTreeMap<String, u64>,
}

#[derive(Deserialize)]
struct Workers {
    workers: Vec<Worker>,
}

#[derive(Deserialize)]
struct Worker {
    runtime: Option<String>,
    connected_at_ms: i64,
}

impl Keeper {
    pub fn new(engine: Arc<dyn Engine>) -> Arc<Self> {
        Arc::new(Self {
            records: Records(engine.clone()),
            engine,
            turn: Mutex::new(()),
        })
    }

    /// Reads the counts for as long as the worker runs, and right after each
    /// midnight.
    pub async fn tend(&self) {
        let mut failures = 0;
        loop {
            let now = now_ms();
            let wait = match self.read(now).await {
                Ok(()) => {
                    failures = 0;
                    let midnight = DAY_MS - now.rem_euclid(DAY_MS) + 1;
                    Duration::from_millis(EVERY_MS.min(midnight) as u64)
                }
                Err(error) => {
                    failures += 1;
                    if failures == TOO_MANY {
                        tracing::warn!(%error, "calls are not counted now");
                    }
                    RETRY
                }
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Adds what was called since the last reading.
    pub async fn read(&self, now: i64) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.reading(now).await.map(drop)
    }

    /// The days of `from` to `to` that were counted, up to now.
    pub async fn rows(&self, from: i64, to: i64, now: i64) -> Result<BTreeMap<i64, Day>, Error> {
        let _turn = self.turn.lock().await;
        let mut rows = BTreeMap::new();
        let open = match self.reading(now).await {
            Ok(open) => open,
            Err(error) => {
                tracing::warn!(%error, "the engine's counts are not read");
                let Some(mut open) = self.records.open().await?.0 else {
                    return Ok(rows);
                };
                // It may have had more since the last reading.
                open.so_far.complete = false;
                open
            }
        };
        for day in within(&open.closed, from, to) {
            if let Some(row) = self.records.closed(day).await? {
                rows.insert(day, row);
            }
        }
        let open_day = (open.day, open.so_far);
        for (day, row) in open.over.into_iter().chain([open_day]) {
            if (from..=to).contains(&day) {
                rows.insert(day, row);
            }
        }
        Ok(rows)
    }

    /// Throws away what was counted from `from` to `to`; answers the number of
    /// days.
    pub async fn throw_away(&self, from: i64, to: i64, now: i64) -> Result<usize, Error> {
        let _turn = self.turn.lock().await;
        // What was called until now goes too.
        let mut open = self.reading(now).await?;
        let stored = json!(open);
        let days = within(&open.closed, from, to);
        for day in &days {
            self.records.set_closed(*day, None).await?;
        }
        open.closed.retain(|day| !days.contains(day));
        open.over = open.over.filter(|(day, _)| !days.contains(day));
        let today = (from..=to).contains(&open.day);
        if today {
            open.so_far = Day::default();
        }
        self.records.set_open(&stored, &open).await?;
        // After a clock that went back the open day may be a kept one too.
        Ok(days.len() + usize::from(today && !days.contains(&open.day)))
    }

    /// Reads the counts into the open day and closes it when it is over. Every
    /// step starts from what is stored, so it goes on wherever the one before
    /// stopped, its answer lost or not: also when State has forgotten what was
    /// not on disk yet.
    async fn reading(&self, now: i64) -> Result<Open, Error> {
        let (open, stored) = self.records.open().await?;
        let reading = self.ask(now).await?;
        let mut next = match open {
            None => Open::begin(reading),
            Some(open) => {
                if let Some((day, row)) = &open.over {
                    // First on disk, then the row: State may only have it in
                    // memory yet.
                    self.records.set_open(&stored, &open).await?;
                    self.records.set_closed(*day, Some(row)).await?;
                }
                let today = day_of(now);
                let there = open.closed.contains(&today) && today != open.day;
                let there = match there {
                    true => self.records.closed(today).await?,
                    false => None,
                };
                open.read(reading, there)
            }
        };
        // Counted, not measured from today: a clock that is wrong once takes
        // one day at most. The open day may be a kept one too, when the clock
        // went back: its row stays, the open one is not on disk yet.
        let there = usize::from(!next.closed.contains(&next.day));
        while next.closed.len() + there > KEPT_DAYS {
            let oldest = next.closed.remove(0);
            self.records.set_closed(oldest, None).await?;
            next.over = next.over.filter(|(day, _)| *day != oldest);
        }
        self.records.set_open(&stored, &next).await?;
        if let Some((day, row)) = &next.over {
            self.records.set_closed(*day, Some(row)).await?;
        }
        Ok(next)
    }

    async fn ask(&self, now: i64) -> Result<Reading, Error> {
        let metrics = json!({ "metric_name": NO_METRIC });
        let metrics: Metrics = read(self.engine.call(METRICS_FN, metrics).await?)?;
        let workers: Workers = read(self.engine.call(WORKERS_FN, json!({})).await?)?;
        let mut counts = Counts::new();
        for (function_id, calls) in metrics.engine_metrics.invocations.by_function {
            *counts.entry(counted(&function_id)).or_default() += calls;
        }
        // The engine is there since the first of its own workers is.
        let own = workers.workers.iter();
        let own = own.filter(|worker| worker.runtime.as_deref() == Some(BUILT_IN));
        let started = own.map(|worker| worker.connected_at_ms).min();
        // Without it a new engine could pass for the one before.
        let started = started.ok_or_else(|| failed("the engine doesn't say when it started"))?;
        Ok(Reading {
            counts,
            at: now,
            started,
        })
    }
}

fn within(days: &[i64], from: i64, to: i64) -> Vec<i64> {
    let days = days.iter().copied();
    days.filter(|day| (from..=to).contains(day)).collect()
}

pub fn now_ms() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}
