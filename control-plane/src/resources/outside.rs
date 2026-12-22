//! Heavy processes outside iii (ARCHITECTURE-empresa 4.1.3, D78). The `system`
//! worker answers, in the same `usage` call as every tick, its heaviest
//! processes without the trees of the activities (so iii's own workers and
//! agents never show). This module groups them into apps, decides which are
//! heavy, and the internal provider `processes` shows them as observed
//! activities that can be stopped. The criterion is for showing only: the
//! control plane never acts on it.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, Health, KindManifest, Management, ObservedState, ProcessIdentity,
    ProviderManifest, now_ms,
};

use super::feed::{self, Feed};
use crate::config::OutsideSettings;
use crate::ctx::Ctx;

pub const PROVIDER: &str = "processes";
pub const KIND: &str = "process.outside";
/// How many processes the tick asks the system for: more than the rows shown,
/// because an app (Chrome) is several of them.
pub const ASKED: u32 = 50;
/// Samples above the threshold before a row appears, and below it before it
/// goes: a process at the edge does not blink.
const ENTER_AFTER: u32 = 2;
const LEAVE_AFTER: u32 = 3;

/// One process of the system's `top`.
#[derive(Debug, Clone, PartialEq)]
pub struct TopProc {
    pub pid: u32,
    pub start_time: u64,
    pub ppid: u32,
    pub name: String,
    /// Percent of one core.
    pub cpu_percent: f64,
    pub rss_bytes: u64,
    pub cwd: Option<String>,
    /// It runs in a container: its weight belongs to the container's row.
    pub in_container: bool,
    /// The app the system says it belongs to, `(pid, start_time)`: its highest
    /// ancestor of the same name, listed or not. Absent from an older system.
    pub app: Option<(u32, u64)>,
}

/// An app: the top process of a name and the processes of the same name below
/// it, summed.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    pub cwd: Option<String>,
    pub cpu_percent: f64,
    pub rss_bytes: u64,
    pub process_count: u32,
}

type Key = (u32, u64);

impl App {
    fn key(&self) -> Key {
        (self.pid, self.start_time)
    }
}

/// The processes outside containers, grouped by app: each one joins the app
/// the system names (its highest ancestor of the same name, D-49), else the
/// highest ancestor of the same name that the list holds.
pub fn apps(procs: &[TopProc]) -> Vec<App> {
    let by_pid: HashMap<u32, &TopProc> = procs
        .iter()
        .filter(|p| !p.in_container)
        .map(|p| (p.pid, p))
        .collect();
    let mut grouped: HashMap<u32, App> = HashMap::new();
    for process in by_pid.values() {
        let (pid, start_time) = match process.app {
            Some(app) => app,
            None => {
                let mut top = *process;
                // The bound stops a loop in a list the system got wrong.
                for _ in 0..procs.len() {
                    match by_pid.get(&top.ppid) {
                        Some(parent) if parent.name == process.name && parent.pid != top.pid => {
                            top = parent;
                        }
                        _ => break,
                    }
                }
                (top.pid, top.start_time)
            }
        };
        let app = grouped.entry(pid).or_insert_with(|| App {
            pid,
            start_time,
            name: process.name.clone(),
            cwd: by_pid
                .get(&pid)
                .map_or(process.cwd.clone(), |root| root.cwd.clone()),
            cpu_percent: 0.0,
            rss_bytes: 0,
            process_count: 0,
        });
        app.cpu_percent += process.cpu_percent;
        app.rss_bytes += process.rss_bytes;
        app.process_count += 1;
    }
    grouped.into_values().collect()
}

#[derive(Default)]
struct Streak {
    above: u32,
    below: u32,
}

/// Which apps are heavy now, with the hysteresis.
#[derive(Default)]
pub struct Tracker {
    /// The last sample's numbers, so a threshold reads the average of two.
    previous: Option<HashMap<Key, (f64, u64)>>,
    streaks: HashMap<Key, Streak>,
    shown: HashMap<Key, App>,
}

impl Tracker {
    /// Takes one sample; returns the heavy apps, heaviest first.
    pub fn update(
        &mut self,
        procs: &[TopProc],
        memory_total: Option<u64>,
        settings: &OutsideSettings,
    ) -> Vec<App> {
        let mut seen = HashSet::new();
        let mut numbers = HashMap::new();
        for mut app in apps(procs) {
            let key = app.key();
            numbers.insert(key, (app.cpu_percent, app.rss_bytes));
            // The first sample has nothing before it; an app the last one
            // did not list was below its cut, which counts as nothing.
            if let Some(previous) = &self.previous {
                let (cpu, rss) = previous.get(&key).copied().unwrap_or_default();
                app.cpu_percent = (app.cpu_percent + cpu) / 2.0;
                app.rss_bytes = (app.rss_bytes + rss) / 2;
            }
            let heavy = app.cpu_percent >= settings.cpu_percent
                || memory_total.is_some_and(|total| {
                    total > 0
                        && app.rss_bytes as f64 * 100.0 >= settings.memory_percent * total as f64
                });
            let streak = self.streaks.entry(key).or_default();
            if heavy {
                streak.above += 1;
                streak.below = 0;
            } else {
                streak.below += 1;
                streak.above = 0;
            }
            if streak.above >= ENTER_AFTER {
                self.shown.insert(key, app.clone());
            } else if streak.below >= LEAVE_AFTER {
                self.shown.remove(&key);
            } else if let Some(shown) = self.shown.get_mut(&key) {
                *shown = app.clone();
            }
            seen.insert(key);
        }
        // What the sample no longer lists counts as below.
        for key in self.shown.keys().cloned().collect::<Vec<_>>() {
            if !seen.contains(&key) {
                let streak = self.streaks.entry(key).or_default();
                streak.below += 1;
                if streak.below >= LEAVE_AFTER {
                    self.shown.remove(&key);
                }
            }
        }
        self.streaks
            .retain(|key, _| seen.contains(key) || self.shown.contains_key(key));
        self.previous = Some(numbers);
        let mut heavy: Vec<App> = self.shown.values().cloned().collect();
        heavy.sort_by(|a, b| {
            b.cpu_percent
                .total_cmp(&a.cpu_percent)
                .then(b.rss_bytes.cmp(&a.rss_bytes))
                .then(a.pid.cmp(&b.pid))
        });
        heavy.truncate(settings.max_rows as usize);
        heavy
    }
}

fn external_id(app: &App) -> String {
    format!("{}:{}", app.pid, app.start_time)
}

/// The internal provider of the heavy processes outside iii.
pub struct ProcessesProvider {
    feed: Feed,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    tracker: Tracker,
    /// External id to the record last written as running.
    live: HashMap<String, ActivityRecord>,
    /// Samples taken in this run.
    samples: u32,
}

impl Default for ProcessesProvider {
    fn default() -> Self {
        Self {
            feed: Feed::new(PROVIDER, Self::manifest()),
            inner: Mutex::new(Inner::default()),
        }
    }
}

impl ProcessesProvider {
    pub fn manifest() -> ProviderManifest {
        ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION")).kind(
            KindManifest::new(KIND, "Process")
                .with_process()
                .capabilities(["stop"])
                .attributes(["name", "cwd", "cpu_percent", "rss_bytes", "process_count"]),
        )
    }

    fn record(app: &App, project: Option<String>) -> ActivityRecord {
        let mut record =
            ActivityRecord::new("default", PROVIDER, KIND, &external_id(app), &app.name);
        record.label = "Process".into();
        record.management = Management::Observed;
        record.capabilities = vec!["stop".into()];
        record.process = Some(ProcessIdentity {
            pid: app.pid,
            start_time: app.start_time,
            pgid: None,
        });
        record.context.project_id = project;
        record.observed_state = ObservedState::Running;
        record.health = Health::Healthy;
        record.started_at = Some(now_ms());
        let attributes = &mut record.attributes;
        attributes.insert("name".into(), app.name.clone().into());
        if let Some(cwd) = &app.cwd {
            attributes.insert("cwd".into(), cwd.clone().into());
        }
        // Whole percents and MiB: a row that moves with every tick would
        // announce itself every tick.
        attributes.insert("cpu_percent".into(), app.cpu_percent.round().into());
        attributes.insert(
            "rss_bytes".into(),
            (app.rss_bytes / (1 << 20) * (1 << 20)).into(),
        );
        attributes.insert("process_count".into(), app.process_count.into());
        record
    }

    /// Takes one sample and writes what changed. Returns how many records
    /// were written.
    pub async fn refresh(
        &self,
        ctx: &Ctx,
        procs: &[TopProc],
        memory_total: Option<u64>,
        settings: &OutsideSettings,
    ) -> usize {
        let (heavy, before, settled) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.samples = inner.samples.saturating_add(1);
            (
                inner.tracker.update(procs, memory_total, settings),
                inner.live.clone(),
                inner.samples >= ENTER_AFTER,
            )
        };
        // Once a program still heavy since the last run could be back.
        let left = if settled {
            self.feed.left_open(ctx, KIND, "Process", "no_longer_heavy")
        } else {
            Vec::new()
        };
        let mut live = HashMap::new();
        let mut records = Vec::new();
        for app in &heavy {
            let id = external_id(app);
            let project = feed::project_of(ctx, app.cwd.as_deref()).await;
            let mut record = Self::record(app, project);
            if let Some(old) = before.get(&id) {
                record.created_at = old.created_at;
                record.last_seen_at = old.last_seen_at;
                record.started_at = old.started_at;
            }
            if before.get(&id) != Some(&record) {
                records.push(record.clone());
            }
            live.insert(id, record);
        }
        for (id, old) in &before {
            if !live.contains_key(id) {
                let mut gone = old.clone();
                gone.observed_state = ObservedState::Stopped;
                gone.reason = Some("no_longer_heavy".into());
                gone.finished_at = Some(now_ms());
                gone.capabilities.clear();
                records.push(gone);
            }
        }
        records.extend(left.into_iter().filter(|gone| {
            !live.contains_key(&gone.external_id) && !before.contains_key(&gone.external_id)
        }));
        let written = self.feed.publish(ctx, records).await;
        for app in &heavy {
            let id = live[&external_id(app)].id.clone();
            feed::measured(ctx, &id, Some(app.cpu_percent), Some(app.rss_bytes));
        }
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).live = live;
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, ppid: u32, name: &str, cpu: f64, rss_mib: u64) -> TopProc {
        TopProc {
            pid,
            start_time: 100,
            ppid,
            name: name.into(),
            cpu_percent: cpu,
            rss_bytes: rss_mib << 20,
            cwd: None,
            in_container: false,
            app: None,
        }
    }

    fn settings() -> OutsideSettings {
        OutsideSettings::default()
    }

    const GIB: u64 = 1 << 30;

    #[test]
    fn an_app_sums_the_children_of_its_own_name_only() {
        let list = [
            proc(10, 1, "chrome", 5.0, 100),
            proc(11, 10, "chrome", 30.0, 200),
            proc(12, 11, "chrome", 20.0, 300),
            proc(13, 10, "node", 40.0, 50),
            proc(20, 1, "chrome", 1.0, 10),
        ];
        let mut found = apps(&list);
        found.sort_by_key(|a| a.pid);
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].pid, found[0].process_count), (10, 3));
        assert_eq!(found[0].cpu_percent, 55.0);
        assert_eq!(found[0].rss_bytes, 600 << 20);
        assert_eq!(found[1].pid, 13, "another name is its own row");
        assert_eq!(found[2].pid, 20, "another tree of the same name too");
    }

    #[test]
    fn a_child_whose_parent_is_not_listed_is_its_own_app_and_a_container_is_left_out() {
        let mut inside = proc(30, 1, "postgres", 90.0, 10);
        inside.in_container = true;
        let list = [proc(11, 10, "chrome", 60.0, 1), inside];
        let found = apps(&list);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pid, 11);
    }

    #[test]
    fn a_process_enters_after_two_samples_above_and_leaves_after_three_below() {
        let mut tracker = Tracker::default();
        let hot = [proc(1, 0, "build", 80.0, 100)];
        let cold = [proc(1, 0, "build", 0.0, 100)];
        let total = Some(16 * GIB);
        assert!(
            tracker.update(&hot, total, &settings()).is_empty(),
            "one is not enough"
        );
        assert_eq!(
            tracker.update(&hot, total, &settings()).len(),
            1,
            "two enter"
        );
        // The average of 80 and 0 is still above 50 once: no blinking.
        assert_eq!(tracker.update(&cold, total, &settings()).len(), 1);
        assert_eq!(
            tracker.update(&cold, total, &settings()).len(),
            1,
            "two below stay"
        );
        assert_eq!(
            tracker.update(&cold, total, &settings()).len(),
            0,
            "three leave"
        );
        assert!(
            tracker.update(&hot, total, &settings()).is_empty(),
            "the average with the cold sample is below, and it counts again from one"
        );
    }

    #[test]
    fn a_dip_shorter_than_three_samples_does_not_remove_the_row() {
        let mut tracker = Tracker::default();
        let hot = [proc(1, 0, "build", 200.0, 100)];
        let cold = [proc(1, 0, "build", 0.0, 100)];
        let total = Some(16 * GIB);
        tracker.update(&hot, total, &settings());
        tracker.update(&hot, total, &settings());
        for sample in [&cold, &cold, &hot, &cold, &cold, &hot] {
            assert_eq!(tracker.update(sample, total, &settings()).len(), 1);
        }
    }

    #[test]
    fn memory_counts_too_and_the_rows_are_capped_heaviest_first() {
        let mut tracker = Tracker::default();
        let total = Some(10 * GIB);
        let list = [
            proc(1, 0, "big", 1.0, 2048),
            proc(2, 0, "busy", 70.0, 10),
            proc(3, 0, "busier", 120.0, 10),
        ];
        tracker.update(&list, total, &settings());
        let shown = tracker.update(&list, total, &settings());
        assert_eq!(
            shown.iter().map(|a| a.pid).collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
        let capped = OutsideSettings {
            max_rows: 2,
            ..settings()
        };
        assert_eq!(tracker.update(&list, total, &capped).len(), 2);
    }

    #[test]
    fn an_app_the_system_stops_listing_leaves_after_three_samples() {
        let mut tracker = Tracker::default();
        let hot = [proc(1, 0, "build", 80.0, 100)];
        tracker.update(&hot, None, &settings());
        tracker.update(&hot, None, &settings());
        assert_eq!(tracker.update(&[], None, &settings()).len(), 1);
        assert_eq!(tracker.update(&[], None, &settings()).len(), 1);
        assert_eq!(tracker.update(&[], None, &settings()).len(), 0);
    }

    #[test]
    fn the_row_is_an_observed_stoppable_process_with_the_attributes_the_console_reads() {
        let app = App {
            pid: 5,
            start_time: 9,
            name: "ffmpeg".into(),
            cwd: Some("/work/video".into()),
            cpu_percent: 187.4,
            rss_bytes: (300 << 20) + 5,
            process_count: 3,
        };
        let record = ProcessesProvider::record(&app, Some("p".into()));
        assert_eq!(record.kind, KIND);
        assert_eq!(record.name, "ffmpeg");
        assert_eq!(record.label, "Process");
        assert_eq!(record.management, Management::Observed);
        assert_eq!(record.capabilities, vec!["stop"]);
        assert_eq!(record.process.unwrap().start_time, 9);
        assert_eq!(record.context.project_id.as_deref(), Some("p"));
        assert_eq!(record.attributes["cpu_percent"], 187.0);
        assert_eq!(record.attributes["rss_bytes"], 300u64 << 20);
        assert_eq!(record.attributes["process_count"], 3);
        assert_eq!(record.attributes["cwd"], "/work/video");
    }
}
