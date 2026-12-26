//! Heavy processes outside iii (ARCHITECTURE-empresa 4.1.3, D78). The `system`
//! worker answers, in the same `usage` call as every tick, its heaviest
//! processes without the trees of the activities (so iii's own workers and
//! agents never show). This module groups them into apps, decides which are
//! heavy, and the internal provider `processes` shows them as observed
//! activities, with a stop when they are of the control plane's own user
//! (the system refuses the others). The criterion is for showing only: the
//! control plane never acts on it.

use std::collections::HashMap;
use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, Health, KindManifest, Management, ObservedState, ProcessIdentity,
    ProviderManifest, now_ms,
};

use super::feed::{self, Feed};
use super::heavy::{self, ENTER_AFTER};
use crate::config::HeavySettings;
use crate::ctx::Ctx;

pub const PROVIDER: &str = "processes";
pub const KIND: &str = "process.outside";
/// How many processes the tick asks the system for: more than the rows shown,
/// because an app (Chrome) is several of them.
pub const ASKED: u32 = 50;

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
    /// Who started it, and with which command (without what may be a secret).
    /// Absent from an older system and off Linux.
    pub user: Option<String>,
    pub command: Option<String>,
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
    pub user: Option<String>,
    pub command: Option<String>,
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
        let root = by_pid.get(&pid).unwrap_or(process);
        let app = grouped.entry(pid).or_insert_with(|| App {
            pid,
            start_time,
            name: process.name.clone(),
            cwd: root.cwd.clone(),
            user: root.user.clone(),
            command: root.command.clone(),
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

/// Which apps are heavy now, by the machine's one rule ([`heavy`]).
#[derive(Default)]
pub struct Tracker {
    heavy: heavy::Tracker<Key>,
    /// Each heavy app as last listed.
    shown: HashMap<Key, App>,
}

impl Tracker {
    /// Takes one sample; returns the heavy apps, heaviest first.
    pub fn update(
        &mut self,
        procs: &[TopProc],
        memory_total: Option<u64>,
        settings: &HeavySettings,
        max_rows: u32,
    ) -> Vec<App> {
        let listed = apps(procs);
        let used = listed
            .iter()
            .map(|app| (app.key(), (app.cpu_percent, app.rss_bytes)))
            .collect();
        self.shown
            .extend(listed.into_iter().map(|app| (app.key(), app)));
        let heavy = self.heavy.update(used, memory_total, settings);
        let mut shown = HashMap::new();
        for (key, (cpu_percent, rss_bytes)) in &heavy {
            if let Some(app) = self.shown.remove(key) {
                shown.insert(
                    *key,
                    App {
                        cpu_percent: *cpu_percent,
                        rss_bytes: *rss_bytes,
                        ..app
                    },
                );
            }
        }
        self.shown = shown;
        heavy
            .iter()
            .filter_map(|(key, _)| self.shown.get(key).cloned())
            .take(max_rows as usize)
            .collect()
    }
}

/// Whether the control plane's user may signal process `pid`: its own, or any
/// when it runs as root. `true` when the machine does not say (off Linux, or
/// the process has just ended), where a stop still answers by itself.
fn may_stop(pid: u32) -> bool {
    match (uid_of("self"), uid_of(&pid.to_string())) {
        (Some(me), Some(owner)) => me == 0 || me == owner,
        _ => true,
    }
}

/// The user a process was started by.
fn uid_of(pid: &str) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let ids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
    ids.split_whitespace().next()?.parse().ok()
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
                .attributes([
                    "name",
                    "cwd",
                    "user",
                    "command",
                    "cpu_percent",
                    "rss_bytes",
                    "process_count",
                ]),
        )
    }

    fn record(app: &App, project: Option<String>) -> ActivityRecord {
        let mut record =
            ActivityRecord::new("default", PROVIDER, KIND, &external_id(app), &app.name);
        record.label = "Process".into();
        record.management = Management::Observed;
        if may_stop(app.pid) {
            record.capabilities = vec!["stop".into()];
        }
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
        for (key, value) in [
            ("cwd", &app.cwd),
            ("user", &app.user),
            ("command", &app.command),
        ] {
            if let Some(value) = value {
                attributes.insert(key.into(), value.clone().into());
            }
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
        settings: &HeavySettings,
        max_rows: u32,
    ) -> usize {
        let (heavy, before, settled) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.samples = inner.samples.saturating_add(1);
            (
                inner
                    .tracker
                    .update(procs, memory_total, settings, max_rows),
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
                record.capabilities = old.capabilities.clone();
                // The command it was found with: some programs (PostgreSQL)
                // write what they are doing in it, and would never rest.
                if let Some(command) = old.attributes.get("command") {
                    record.attributes.insert("command".into(), command.clone());
                }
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
            user: None,
            command: None,
            in_container: false,
            app: None,
        }
    }

    const GIB: u64 = 1 << 30;

    impl Tracker {
        fn take(&mut self, procs: &[TopProc], memory_total: Option<u64>) -> Vec<App> {
            self.update(procs, memory_total, &HeavySettings::default(), 10)
        }
    }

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
        assert!(tracker.take(&hot, total).is_empty(), "one is not enough");
        assert_eq!(tracker.take(&hot, total).len(), 1, "two enter");
        // One below stays: no blinking.
        assert_eq!(tracker.take(&cold, total).len(), 1);
        assert_eq!(tracker.take(&cold, total).len(), 1, "two below stay");
        assert_eq!(tracker.take(&cold, total).len(), 0, "three leave");
        assert!(
            tracker.take(&hot, total).is_empty(),
            "the average with the cold sample is below, and it counts again from one"
        );
    }

    #[test]
    fn a_dip_shorter_than_three_samples_does_not_remove_the_row() {
        let mut tracker = Tracker::default();
        let hot = [proc(1, 0, "build", 200.0, 100)];
        let cold = [proc(1, 0, "build", 0.0, 100)];
        let total = Some(16 * GIB);
        tracker.take(&hot, total);
        tracker.take(&hot, total);
        for sample in [&cold, &cold, &hot, &cold, &cold, &hot] {
            assert_eq!(tracker.take(sample, total).len(), 1);
        }
    }

    #[test]
    fn memory_counts_too_and_the_rows_are_capped_heaviest_first() {
        let mut tracker = Tracker::default();
        let total = Some(10 * GIB);
        let list = [
            proc(1, 0, "big", 1.0, 2048),
            proc(2, 0, "busy", 90.0, 10),
            proc(3, 0, "busier", 120.0, 10),
        ];
        tracker.take(&list, total);
        let shown = tracker.take(&list, total);
        assert_eq!(
            shown.iter().map(|a| a.pid).collect::<Vec<_>>(),
            vec![1, 3, 2],
            "twice the memory limit, then 1.5 and 1.1 times the CPU one"
        );
        let settings = HeavySettings::default();
        assert_eq!(tracker.update(&list, total, &settings, 2).len(), 2);
    }

    #[test]
    fn an_app_the_system_stops_listing_leaves_after_three_samples() {
        let mut tracker = Tracker::default();
        let hot = [proc(1, 0, "build", 80.0, 100)];
        tracker.take(&hot, None);
        tracker.take(&hot, None);
        assert_eq!(tracker.take(&[], None).len(), 1);
        assert_eq!(tracker.take(&[], None).len(), 1);
        assert_eq!(tracker.take(&[], None).len(), 0);
    }

    #[test]
    fn a_program_of_another_user_has_no_stop() {
        let app = |pid: u32| App {
            pid,
            start_time: 9,
            name: "sh".into(),
            cwd: None,
            user: None,
            command: None,
            cpu_percent: 100.0,
            rss_bytes: 0,
            process_count: 1,
        };
        let can = |pid: u32| ProcessesProvider::record(&app(pid), None).capabilities;
        assert_eq!(can(std::process::id()), vec!["stop"]);
        assert_eq!(can(u32::MAX), vec!["stop"], "it ended: nobody says whose");
        // The first process of the machine is root's, and root stops any.
        let root = uid_of("self") == Some(0) || uid_of("1") != Some(0);
        assert_eq!(can(1).is_empty(), !root);
    }

    #[test]
    fn the_row_is_an_observed_process_with_the_attributes_the_console_reads() {
        let app = App {
            pid: std::process::id(),
            start_time: 9,
            name: "ffmpeg".into(),
            cwd: Some("/work/video".into()),
            user: Some("ana".into()),
            command: Some("ffmpeg -i in.mov out.mp4".into()),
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
        assert_eq!(record.attributes["user"], "ana");
        assert_eq!(record.attributes["command"], "ffmpeg -i in.mov out.mp4");
    }
}
