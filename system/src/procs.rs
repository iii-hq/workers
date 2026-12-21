//! The process table the observed-only streams share: `system::on-processes`
//! (the busiest processes) and `system::on-workers` (each iii worker's
//! process tree). A platform scanner fills one [`Proc`] per process; the
//! table turns two scans into each process's CPU share over the time
//! between them, top-style (percent of one core).
//!
//! A pid seen again with another start time is another process: it starts
//! with no share until the next scan.

use std::collections::HashMap;
use std::time::Instant;

/// A process name kept inline: a scan allocates nothing per process.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    len: u8,
    bytes: [u8; 32],
}

impl Name {
    pub fn new(text: &[u8]) -> Self {
        let mut bytes = [0u8; 32];
        let len = text.len().min(32);
        bytes[..len].copy_from_slice(&text[..len]);
        Self {
            len: len as u8,
            bytes,
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }

    pub fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn to_text(&self) -> String {
        String::from_utf8_lossy(self.as_bytes()).into_owned()
    }
}

impl Default for Name {
    fn default() -> Self {
        Self::new(b"")
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.to_text())
    }
}

/// One process as a scan read it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// When it started, ms since the epoch.
    pub start_ms: u64,
    /// CPU time so far, user and system, ns.
    pub cpu_ns: u64,
    /// Resident memory, bytes.
    pub rss: u64,
    /// What the kernel calls it (Linux `comm`, 15 characters at most).
    pub name: Name,
}

/// The latest scan and each process's CPU share since the one before.
#[derive(Debug, Default)]
pub struct Table {
    pub procs: Vec<Proc>,
    /// Percent of one core, aligned with `procs`; `NaN` for a process the
    /// previous scan did not see.
    pub cpu: Vec<f32>,
    prev: HashMap<u32, (u64, u64)>,
    next: HashMap<u32, (u64, u64)>,
    at: Option<Instant>,
    /// Whether the latest scan had one before it to measure against.
    delta: bool,
}

impl Table {
    /// Takes the processes a scanner just put in `self.procs` (at `now`)
    /// and measures each against the previous scan.
    pub fn measure(&mut self, now: Instant) {
        let secs = self
            .at
            .map(|at| now.duration_since(at).as_secs_f64())
            .unwrap_or(0.0);
        self.delta = self.at.is_some() && secs > 0.0;
        self.at = Some(now);
        self.cpu.clear();
        self.next.clear();
        for p in &self.procs {
            let share = match self.prev.get(&p.pid) {
                Some(&(start, cpu_ns)) if start == p.start_ms && secs > 0.0 => {
                    p.cpu_ns.saturating_sub(cpu_ns) as f64 / (secs * 1e9) * 100.0
                }
                _ => f64::NAN,
            };
            self.cpu.push(share as f32);
            self.next.insert(p.pid, (p.start_ms, p.cpu_ns));
        }
        std::mem::swap(&mut self.prev, &mut self.next);
    }

    /// Whether the latest scan measured shares (it had one before it).
    pub fn has_delta(&self) -> bool {
        self.delta
    }

    /// When the latest scan was taken.
    pub fn at(&self) -> Option<Instant> {
        self.at
    }

    /// Forgets every scan: the next one starts over.
    pub fn reset(&mut self) {
        self.procs = Vec::new();
        self.cpu = Vec::new();
        self.prev = HashMap::new();
        self.next = HashMap::new();
        self.at = None;
        self.delta = false;
    }

    /// The share of process `i`, 0 when unknown.
    pub fn share(&self, i: usize) -> f32 {
        self.cpu
            .get(i)
            .copied()
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    }

    /// The `n` using the most CPU and the `n` using the most memory, each
    /// once, the busiest first.
    pub fn top(&self, n: usize) -> Vec<usize> {
        let mut by_cpu: Vec<usize> = (0..self.procs.len()).collect();
        by_cpu.sort_by(|&a, &b| {
            self.share(b)
                .total_cmp(&self.share(a))
                .then(self.procs[b].rss.cmp(&self.procs[a].rss))
        });
        let mut by_mem: Vec<usize> = (0..self.procs.len()).collect();
        by_mem.sort_by(|&a, &b| self.procs[b].rss.cmp(&self.procs[a].rss));
        let mut chosen: Vec<usize> = by_cpu.iter().take(n).copied().collect();
        for i in by_mem.into_iter().take(n) {
            if !chosen.contains(&i) {
                chosen.push(i);
            }
        }
        chosen.sort_by(|&a, &b| {
            self.share(b)
                .total_cmp(&self.share(a))
                .then(self.procs[b].rss.cmp(&self.procs[a].rss))
        });
        chosen
    }

    /// The index of `pid` in the latest scan.
    pub fn find(&self, pid: u32) -> Option<usize> {
        self.procs.iter().position(|p| p.pid == pid)
    }
}

/// Where process `pid` works (`/proc/<pid>/cwd`); `None` when the link cannot
/// be read (another user's process, one that ended) or off Linux.
pub fn cwd_of(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let dir = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
        Some(dir.to_string_lossy().into_owned())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// The container process `pid` runs in, by its cgroup; `None` outside one.
pub fn container_of(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
        crate::linux::cgroups::container_of(&text)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// A process tree the workers stream reports: a root and what it started.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    /// The root first, then its descendants that are not roots themselves.
    pub pids: Vec<u32>,
    /// Percent of one core.
    pub cpu: f32,
    /// Resident bytes, summed.
    pub rss: u64,
}

/// The tree of each of `roots` (pids): each process counts once, for the
/// nearest root above it, so a worker started by another worker (or by the
/// engine) is not counted in its parent's tree too. A root not in the table
/// has no tree (`None`).
pub fn trees(table: &Table, roots: &[u32]) -> Vec<Option<Tree>> {
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, p) in table.procs.iter().enumerate() {
        if p.ppid != p.pid {
            children.entry(p.ppid).or_default().push(i);
        }
    }
    roots
        .iter()
        .map(|&root| {
            let i = table.find(root)?;
            let mut tree = Tree {
                pids: Vec::new(),
                cpu: 0.0,
                rss: 0,
            };
            let mut stack = vec![i];
            while let Some(i) = stack.pop() {
                let p = &table.procs[i];
                tree.pids.push(p.pid);
                tree.cpu += table.share(i);
                tree.rss = tree.rss.saturating_add(p.rss);
                if let Some(kids) = children.get(&p.pid) {
                    for &k in kids.iter().rev() {
                        if !roots.contains(&table.procs[k].pid) {
                            stack.push(k);
                        }
                    }
                }
            }
            Some(tree)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn proc(pid: u32, ppid: u32, cpu_ms: u64, rss: u64, name: &str) -> Proc {
        Proc {
            pid,
            ppid,
            start_ms: 1_000 + u64::from(pid),
            cpu_ns: cpu_ms * 1_000_000,
            rss,
            name: Name::new(name.as_bytes()),
        }
    }

    #[test]
    fn shares_are_cpu_time_over_wall_time_and_a_reused_pid_starts_over() {
        let mut t = Table::default();
        let t0 = Instant::now();
        t.procs = vec![proc(1, 0, 100, 10, "init"), proc(7, 1, 0, 50, "busy")];
        t.measure(t0);
        assert!(!t.has_delta());
        assert!(t.cpu.iter().all(|c| c.is_nan()));
        let mut reused = proc(1, 0, 100, 10, "other");
        reused.start_ms += 5;
        t.procs = vec![
            reused,
            proc(7, 1, 3_000, 50, "busy"),
            proc(9, 7, 5, 1, "new"),
        ];
        t.measure(t0 + Duration::from_secs(2));
        assert!(t.has_delta());
        assert!(t.cpu[0].is_nan(), "pid 1 is another process now");
        assert_eq!(t.cpu[1], 150.0, "3 s of CPU in 2 s: one and a half cores");
        assert!(t.cpu[2].is_nan());
    }

    #[test]
    fn the_top_is_the_busiest_and_the_largest_each_once() {
        let mut t = Table {
            procs: (1..=30)
                .map(|pid| proc(pid, 1, 0, u64::from(pid), "p"))
                .collect(),
            ..Table::default()
        };
        t.measure(Instant::now());
        t.procs = (1..=30)
            .map(|pid| proc(pid, 1, u64::from(31 - pid) * 10, u64::from(pid), "p"))
            .collect();
        t.measure(Instant::now() + Duration::from_secs(1));
        let top = t.top(10);
        assert_eq!(top.len(), 20);
        let pids: Vec<u32> = top.iter().map(|&i| t.procs[i].pid).collect();
        // The busiest (pid 1 used the most CPU) first; the largest by
        // memory (pids 21 to 30) after, as they used the least CPU.
        assert_eq!(pids[0], 1);
        assert!(pids.contains(&30) && pids.contains(&10));
        assert!(!pids.contains(&15));
    }

    #[test]
    fn a_tree_counts_each_process_once_for_its_nearest_root() {
        let mut t = Table::default();
        let scan = |ms: u64| {
            vec![
                proc(1, 0, 0, 1, "init"),
                proc(10, 1, 0, 100, "compose"),
                proc(11, 10, 0, 1_000, "engine"),
                proc(12, 10, ms, 200, "worker-a"),
                proc(13, 12, ms, 50, "child-of-a"),
                proc(14, 13, 0, 5, "grandchild-of-a"),
                proc(15, 10, 0, 300, "worker-b"),
            ]
        };
        t.procs = scan(0);
        let t0 = Instant::now();
        t.measure(t0);
        t.procs = scan(500);
        t.measure(t0 + Duration::from_secs(1));
        let roots = [12, 15, 11, 10, 99];
        let trees = trees(&t, &roots);
        let a = trees[0].as_ref().unwrap();
        assert_eq!(a.pids, [12, 13, 14]);
        assert_eq!(a.cpu, 100.0);
        assert_eq!(a.rss, 255);
        assert_eq!(trees[1].as_ref().unwrap().pids, [15]);
        // compose started the engine and both workers: none is its.
        assert_eq!(trees[3].as_ref().unwrap().pids, [10]);
        assert!(trees[4].is_none(), "a root that is not running");
    }

    #[test]
    fn names_keep_32_bytes_inline() {
        assert_eq!(Name::new(b"kworker/u64:2").to_text(), "kworker/u64:2");
        assert_eq!(Name::new(&[b'a'; 40]).len(), 32);
        assert!(Name::default().is_empty());
    }
}
