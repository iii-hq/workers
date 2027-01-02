//! When the machine runs out of memory, disk or processor: judged on each
//! sample the sampler takes anyway, so nothing is measured for it.
//!
//! Busy is not trouble. A figure counts once work is held up by it, or once
//! next to nothing is left:
//!
//! - `memory`: under 10 % available while tasks stalled on memory for a
//!   tenth of the last 30 seconds, or under 3 % and 2 GB available over a
//!   minute. Available memory includes the file cache the kernel gives back.
//!   On macOS only the kernel's own critical level counts.
//! - `disk`: under 5 GB, or 5 % of a smaller volume, left where iii works
//!   (the listed volumes that hold the home folder, the working folder or the
//!   temporary folder; none for one that lies in memory). Another full volume,
//!   such as a mounted image, holds nothing up.
//! - `cpu`: over a minute, the CPUs 90 % busy while tasks waited for one 60 %
//!   of the time (without PSI: a load of 3 for each CPU). A capped job waits
//!   on idle CPUs too, so waiting alone does not count.
//!
//! Each is left well below where it is entered, so one trouble is told once.
//! `since` names the episode. After the machine slept, memory and CPU start
//! over; a machine so short of memory that a sample comes late did not sleep,
//! and what that sample measured counts for the whole time.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::model::{Trouble, TroubleKind, TroublePhase};

const MINUTE_MS: i64 = 60_000;
const STALL_MS: i64 = 30_000;
/// The CPU's own count moves every 10 ms at best.
const TOO_SHORT_MS: i64 = 500;
const GB: u64 = 1_000_000_000;

/// What one sample says, as the judge needs it. `None`: not known.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Figures {
    pub at: i64,
    /// How long the sample measured, ms; 0 for the first.
    pub elapsed_ms: i64,
    /// The machine slept since the last one.
    pub slept: bool,
    /// Percent of all CPUs busy.
    pub cpu: Option<f64>,
    /// Percent of the time some task waited for a CPU.
    pub cpu_stalled: Option<f64>,
    /// The 1-minute load for each CPU.
    pub load_per_cpu: Option<f64>,
    /// Memory available and in total, bytes.
    pub memory: Option<(u64, u64)>,
    /// Percent of the time some task waited for memory.
    pub memory_stalled: Option<f64>,
    /// macOS's memory pressure: 0 normal, 50 warning, 100 critical.
    pub memory_level: Option<f64>,
    pub volumes: Vec<VolumeLeft>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeLeft {
    pub mount: String,
    pub available: u64,
    pub total: u64,
}

/// A figure's mean over the last `window` ms, each value weighted by the
/// time it stands for (the cadence changes with the observers).
#[derive(Debug)]
struct Mean {
    window: i64,
    /// `(value, ms it stands for)`.
    points: VecDeque<(f64, i64)>,
    covered: i64,
}

impl Mean {
    fn new(window: i64) -> Self {
        Self {
            window,
            points: VecDeque::new(),
            covered: 0,
        }
    }

    fn clear(&mut self) {
        self.points.clear();
        self.covered = 0;
    }

    /// Takes the value of the last `ms` and answers the mean, once the
    /// values cover most of the window.
    fn push(&mut self, ms: i64, value: Option<f64>) -> Option<f64> {
        match value.filter(|v| v.is_finite()) {
            Some(value) if ms > 0 => {
                self.points.push_back((value, ms));
                self.covered += ms;
                while let Some(&(_, first)) = self.points.front()
                    && self.covered - first >= self.window
                {
                    self.points.pop_front();
                    self.covered -= first;
                }
            }
            // Nothing could be measured in so short a time.
            None if ms >= TOO_SHORT_MS => self.clear(),
            _ => {}
        }
        if self.points.is_empty() || self.covered * 10 < self.window * 8 {
            return None;
        }
        let sum: f64 = self.points.iter().map(|(v, ms)| v * *ms as f64).sum();
        Some(sum / self.covered as f64)
    }
}

/// `value` reached `enter`, or stays at `stay` once it has.
fn reaches(value: Option<f64>, held: bool, enter: f64, stay: f64) -> bool {
    value.is_some_and(|v| v >= if held { stay } else { enter })
}

/// The judge: the means it needs and the troubles there are now.
#[derive(Debug)]
pub struct Judge {
    cpu: Mean,
    cpu_stalled: Mean,
    memory_stalled: Mean,
    memory_used: Mean,
    /// Which of the rules for memory holds: each is left by its own limit, or
    /// a short stall would keep a machine in trouble that is merely well used.
    stalling: bool,
    used_up: bool,
    critical: bool,
    troubles: Vec<Trouble>,
}

impl Default for Judge {
    fn default() -> Self {
        Self {
            cpu: Mean::new(MINUTE_MS),
            cpu_stalled: Mean::new(MINUTE_MS),
            memory_stalled: Mean::new(STALL_MS),
            memory_used: Mean::new(MINUTE_MS),
            stalling: false,
            used_up: false,
            critical: false,
            troubles: Vec::new(),
        }
    }
}

impl Judge {
    /// The troubles now, the ones that end work first.
    pub fn troubles(&self) -> &[Trouble] {
        &self.troubles
    }

    /// Judges a sample. Whether a trouble began or ended with it.
    pub fn judge(&mut self, f: &Figures) -> bool {
        if f.slept {
            for mean in [
                &mut self.cpu,
                &mut self.cpu_stalled,
                &mut self.memory_stalled,
                &mut self.memory_used,
            ] {
                mean.clear();
            }
        }
        let ms = if f.slept { 0 } else { f.elapsed_ms };
        let cpu = self.cpu.push(ms, f.cpu);
        let cpu_stalled = self.cpu_stalled.push(ms, f.cpu_stalled);
        let memory_stalled = self.memory_stalled.push(ms, f.memory_stalled);
        let used = f
            .memory
            .filter(|(_, total)| *total > 0)
            .map(|(available, total)| 100.0 - available as f64 / total as f64 * 100.0);
        let memory_used = self.memory_used.push(ms, used);

        let mut now = Vec::new();
        self.stalling = reaches(used, self.stalling, 90.0, 85.0)
            && reaches(memory_stalled, self.stalling, 10.0, 4.0);
        let little = if self.used_up { 4 * GB } else { 2 * GB };
        self.used_up = f.memory_level.is_none()
            && f.memory.is_some_and(|(available, _)| available < little)
            && reaches(memory_used, self.used_up, 97.0, 94.0);
        self.critical = reaches(f.memory_level, self.critical, 100.0, 50.0);
        if self.stalling || self.used_up || self.critical {
            // macOS counts memory in use as available: no figure for the person.
            let (available, total) = f.memory.filter(|_| f.memory_level.is_none()).unzip();
            now.push(self.trouble(TroubleKind::Memory, f.at, None, available, total));
        }
        for v in &f.volumes {
            // Health shows levels at 90 % and 98 % used. Warn only when
            // work is about to fail: even 98 % can leave plenty of room.
            let limit = (5 * GB).min(v.total / 20);
            let held = self.held(TroubleKind::Disk, Some(&v.mount)).is_some();
            let enough = if held { limit + limit / 4 } else { limit };
            if v.total > 0 && v.available < enough {
                now.push(self.trouble(
                    TroubleKind::Disk,
                    f.at,
                    Some(&v.mount),
                    Some(v.available),
                    Some(v.total),
                ));
            }
        }
        let held = self.held(TroubleKind::Cpu, None).is_some();
        let waiting = match cpu_stalled.or(f.cpu_stalled) {
            Some(_) => reaches(cpu_stalled, held, 60.0, 25.0),
            None => reaches(f.load_per_cpu, held, 3.0, 1.5),
        };
        if waiting && reaches(cpu, held, 90.0, 75.0) {
            now.push(self.trouble(TroubleKind::Cpu, f.at, None, None, None));
        }

        let changed = now.len() != self.troubles.len()
            || now
                .iter()
                .any(|t| self.held(t.kind, t.mount.as_deref()) != Some(t.since));
        self.troubles = now;
        changed
    }

    /// Since when this trouble is there, when it is.
    fn held(&self, kind: TroubleKind, mount: Option<&str>) -> Option<i64> {
        self.troubles
            .iter()
            .find(|t| t.kind == kind && t.mount.as_deref() == mount)
            .map(|t| t.since)
    }

    fn trouble(
        &self,
        kind: TroubleKind,
        at: i64,
        mount: Option<&str>,
        available: Option<u64>,
        total: Option<u64>,
    ) -> Trouble {
        let since = self.held(kind, mount).unwrap_or(at);
        let name = match kind {
            TroubleKind::Memory => "memory",
            TroubleKind::Disk => "disk",
            TroubleKind::Cpu => "cpu",
        };
        let mut event_id = format!("began:{name}:{since}");
        if let Some(mount) = mount {
            // A '+' separates item ids in the event.
            event_id.push(':');
            event_id.push_str(&mount.replace('%', "%25").replace('+', "%2B"));
        }
        Trouble {
            event_id,
            phase: TroublePhase::Ongoing,
            kind,
            since,
            mount: mount.map(str::to_string),
            available,
            total,
            users: Vec::new(),
        }
    }
}

/// The folders iii works in: home, the working folder, the temporary one.
pub fn work_folders() -> &'static [PathBuf] {
    static FOLDERS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    FOLDERS.get_or_init(|| {
        [
            std::env::var_os("HOME").map(PathBuf::from),
            std::env::current_dir().ok(),
            Some(std::env::temp_dir()),
        ]
        .into_iter()
        .flatten()
        .map(|p| p.canonicalize().unwrap_or(p))
        .collect()
    })
}

/// Which of `mounts`, every mount point there is, `folder` lies on: the
/// longest it starts with, and of two at one place the later.
pub fn mount_of(folder: &Path, mounts: &[&str]) -> Option<usize> {
    (0..mounts.len())
        .filter(|&i| folder.starts_with(mounts[i]))
        .max_by_key(|&i| mounts[i].len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALM: (u64, u64) = (8 * GB, 16 * GB);

    fn calm(at_s: i64) -> Figures {
        Figures {
            at: at_s * 1_000,
            elapsed_ms: 10_000,
            slept: false,
            cpu: Some(20.0),
            cpu_stalled: Some(1.0),
            load_per_cpu: Some(0.2),
            memory: Some(CALM),
            memory_stalled: Some(0.0),
            memory_level: None,
            volumes: Vec::new(),
        }
    }

    /// Samples every 10 s from `from` to `to` (seconds); how many times a
    /// trouble began or ended.
    fn run(judge: &mut Judge, from: i64, to: i64, change: impl Fn(&mut Figures)) -> usize {
        (from..=to)
            .step_by(10)
            .filter(|s| {
                let mut f = calm(*s);
                change(&mut f);
                judge.judge(&f)
            })
            .count()
    }

    fn kinds(judge: &Judge) -> Vec<TroubleKind> {
        judge.troubles().iter().map(|t| t.kind).collect()
    }

    fn disk(available: u64, total: u64) -> impl Fn(&mut Figures) {
        move |f| {
            f.volumes = vec![VolumeLeft {
                mount: "/".into(),
                available,
                total,
            }]
        }
    }

    #[test]
    fn a_disk_is_told_once_and_ends_with_room_to_spare() {
        let mut j = Judge::default();
        assert_eq!(run(&mut j, 0, 60, disk(6 * GB, 900 * GB)), 0);
        assert_eq!(run(&mut j, 70, 600, disk(4 * GB, 900 * GB)), 1);
        assert_eq!(j.troubles()[0].since, 70_000);
        assert_eq!(j.troubles()[0].available, Some(4 * GB));
        // Around the limit it stays the same trouble.
        assert_eq!(run(&mut j, 610, 700, disk(5 * GB + 1, 900 * GB)), 0);
        assert_eq!(run(&mut j, 710, 720, disk(7 * GB, 900 * GB)), 1);
        assert!(j.troubles().is_empty());
        // Full again: a new one.
        run(&mut j, 730, 730, disk(GB, 900 * GB));
        assert_eq!(j.troubles()[0].since, 730_000);
    }

    #[test]
    fn a_small_disk_counts_by_its_share() {
        let mut j = Judge::default();
        run(&mut j, 0, 60, disk(2 * GB, 20 * GB));
        assert!(j.troubles().is_empty());
        run(&mut j, 70, 70, disk(GB / 2, 20 * GB));
        assert_eq!(kinds(&j), [TroubleKind::Disk]);
    }

    #[test]
    fn busy_cpus_count_only_while_work_waits_and_waiting_only_while_they_are_busy() {
        for (cpu, stalled, trouble) in [
            (100.0, 10.0, false),
            (30.0, 95.0, false),
            (98.0, 80.0, true),
        ] {
            let mut j = Judge::default();
            run(&mut j, 0, 300, |f| {
                f.cpu = Some(cpu);
                f.cpu_stalled = Some(stalled);
            });
            assert_eq!(!j.troubles().is_empty(), trouble, "{cpu} {stalled}");
        }
    }

    #[test]
    fn a_short_burst_is_no_trouble() {
        let mut j = Judge::default();
        run(&mut j, 0, 100, |_| {});
        let burst = |f: &mut Figures| {
            f.cpu = Some(100.0);
            f.cpu_stalled = Some(95.0);
        };
        assert_eq!(run(&mut j, 110, 130, burst), 0);
        assert_eq!(run(&mut j, 140, 300, |_| {}), 0);
    }

    #[test]
    fn without_psi_the_load_says_whether_work_waits() {
        let mut j = Judge::default();
        run(&mut j, 0, 120, |f| {
            f.cpu = Some(99.0);
            f.cpu_stalled = None;
            f.load_per_cpu = Some(4.0);
        });
        assert_eq!(kinds(&j), [TroubleKind::Cpu]);
    }

    #[test]
    fn little_memory_is_trouble_once_work_stalls_or_almost_none_is_left() {
        let memory = |available_pct: u64, stalled: f64| {
            let mut j = Judge::default();
            run(&mut j, 0, 120, |f| {
                f.memory = Some((available_pct * GB / 10, 10 * GB));
                f.memory_stalled = Some(stalled);
            });
            kinds(&j)
        };
        // 8 % left and nothing waits; plenty left and one capped job waits.
        assert!(memory(8, 0.0).is_empty());
        assert!(memory(50, 60.0).is_empty());
        assert_eq!(memory(8, 25.0), [TroubleKind::Memory]);
        assert_eq!(memory(2, 0.0), [TroubleKind::Memory]);
    }

    #[test]
    fn macos_says_itself_when_memory_is_critical() {
        let mut j = Judge::default();
        run(&mut j, 0, 0, |f| f.memory_level = Some(50.0));
        assert!(j.troubles().is_empty());
        run(&mut j, 10, 10, |f| f.memory_level = Some(100.0));
        assert_eq!(kinds(&j), [TroubleKind::Memory]);
        run(&mut j, 20, 20, |f| f.memory_level = Some(50.0));
        assert_eq!(kinds(&j), [TroubleKind::Memory]);
        run(&mut j, 30, 30, |f| f.memory_level = Some(0.0));
        assert!(j.troubles().is_empty());
    }

    #[test]
    fn after_a_sleep_a_busy_machine_is_judged_anew() {
        let busy = |f: &mut Figures| {
            f.cpu = Some(100.0);
            f.cpu_stalled = Some(95.0);
        };
        let mut j = Judge::default();
        run(&mut j, 0, 120, busy);
        let first = j.troubles()[0].since;
        run(&mut j, 7_200, 7_200, |f| {
            busy(f);
            f.slept = true;
        });
        assert!(j.troubles().is_empty());
        run(&mut j, 7_210, 7_300, busy);
        assert!(j.troubles()[0].since > first);
    }

    #[test]
    fn a_sample_that_comes_late_under_load_keeps_the_trouble() {
        let thrash = |f: &mut Figures| {
            f.memory = Some((6 * GB / 10, 10 * GB));
            f.memory_stalled = Some(60.0);
        };
        let mut j = Judge::default();
        assert_eq!(run(&mut j, 0, 120, thrash), 1);
        let since = j.troubles()[0].since;
        run(&mut j, 170, 170, |f| {
            thrash(f);
            f.elapsed_ms = 50_000;
        });
        assert_eq!(j.troubles()[0].since, since);
    }

    #[test]
    fn a_short_stall_leaves_no_lasting_trouble() {
        let mut j = Judge::default();
        let used = |f: &mut Figures| f.memory = Some((3 * GB + GB / 2, 64 * GB));
        run(&mut j, 0, 120, used);
        assert!(j.troubles().is_empty());
        run(&mut j, 130, 150, |f| {
            used(f);
            f.memory_stalled = Some(40.0);
        });
        assert_eq!(kinds(&j), [TroubleKind::Memory]);
        run(&mut j, 160, 240, used);
        assert!(j.troubles().is_empty());
    }

    #[test]
    fn a_large_machine_with_gigabytes_left_is_not_used_up() {
        let mut j = Judge::default();
        run(&mut j, 0, 300, |f| f.memory = Some((12 * GB, 512 * GB)));
        assert!(j.troubles().is_empty());
    }

    #[test]
    fn the_cadence_does_not_change_the_verdict() {
        let mut j = Judge::default();
        for s in 0..120 {
            let mut f = calm(s);
            f.elapsed_ms = 1_000;
            f.cpu = Some(98.0);
            f.cpu_stalled = Some(80.0);
            j.judge(&f);
        }
        assert_eq!(kinds(&j), [TroubleKind::Cpu]);
    }

    #[test]
    fn a_folder_lies_on_the_longest_mount_it_starts_with() {
        let mounts = ["/", "/home", "/homes", "/tmp", "/tmp"];
        let on = |folder: &str| mount_of(Path::new(folder), &mounts);
        assert_eq!(on("/home/ada/shop"), Some(1));
        assert_eq!(on("/var/lib"), Some(0));
        assert_eq!(on("/tmp/x"), Some(4), "the one mounted over the other");
        assert_eq!(mount_of(Path::new("/x"), &["/home"]), None);
    }

    /// Two samples a millisecond apart have no CPU tick between them.
    #[test]
    fn a_sample_too_short_to_measure_ends_nothing() {
        let busy = |f: &mut Figures| {
            f.cpu = Some(98.0);
            f.cpu_stalled = Some(80.0);
        };
        let mut j = Judge::default();
        assert_eq!(run(&mut j, 0, 120, busy), 1);
        let changed = run(&mut j, 121, 121, |f| {
            f.elapsed_ms = 1;
            f.cpu = None;
            f.cpu_stalled = None;
        });
        assert_eq!(changed, 0);
        assert_eq!(kinds(&j), [TroubleKind::Cpu]);
    }
}
