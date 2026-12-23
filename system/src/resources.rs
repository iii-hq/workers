//! What the local control plane asks of this worker (ARCHITECTURE §6.1): the
//! usage of the processes behind its activities, the listening ports, what
//! the machine can guarantee, and the one signal it sends to a process.
//!
//! | Function | Request | Response |
//! |---|---|---|
//! | `system::processes::usage` | `{targets: [{key, pid, start_time}], ports?, top?}` | `{sampled_at, machine, samples, listeners?, top?}` |
//! | `system::ports::list` | `{}` | `{supported, listeners}` |
//! | `system::capabilities` | `{}` | what this machine can measure and enforce |
//! | `system::processes::stop` | `{pid, start_time, signal?}` | `{stopped, reason?}` |
//!
//! A process is always identified by `(pid, start_time)`, never by the PID
//! alone: a target whose start time differs is another process (`same_process:
//! false`) and nothing of it is counted. `start_time` is seconds since the
//! epoch, the value `sysinfo` reports and the activity providers record; the
//! two readings of the boot time can differ by one second, so one second of
//! difference is still the same process.
//!
//! `system::processes::stop` answers only the worker that registers
//! `control-plane::status`; the identity is checked right before the signal.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use iii_activity::{CallerCheck, ProcessIdentity};
use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::platform::ProcScanner;
use crate::procs::Table;
use crate::sampler::{Shared, now_ms};

pub const USAGE_FN: &str = "system::processes::usage";
pub const PORTS_FN: &str = "system::ports::list";
pub const CAPABILITIES_FN: &str = "system::capabilities";
pub const STOP_FN: &str = "system::processes::stop";

pub const USAGE_DESCRIPTION: &str = "Usage of the processes behind the control plane's activities, \
     in one sample. Request: { targets: [{ key, pid, start_time }], ports?: bool, top?: number }. Each target's \
     tree (the process and every descendant) is summed: { key, alive, same_process (the start \
     time still matches; a reused PID is not the process), cpu_percent (of one core, null on the \
     first reading), rss_bytes, process_count, pids }. machine: { cpu_percent (of all cores), \
     cpu_count (logical CPUs), memory_used, memory_total (bytes), pressure: normal | warning | critical | unknown }. With \
     ports, listeners: [{ protocol, address, port, pid, start_time, name?, cwd? }] (omitted where \
     the machine cannot list them). With top: N, top: [{ pid, start_time, ppid, name, cpu_percent, \
     rss_bytes, cwd?, container?, user?, command? }]: the machine's N heaviest processes by CPU, then memory, \
     leaving out the targets' processes and their descendants (container is the id of the \
     container the process runs in; user is who started it; command is its command line, short \
     and without what may be a secret).";

pub const PORTS_DESCRIPTION: &str = "The TCP ports something listens on, with the owning \
     process: { supported, listeners: [{ protocol, address, port, pid, start_time, name?, cwd? }] }. \
     supported is false where the machine cannot list them.";

pub const CAPABILITIES_DESCRIPTION: &str = "What this machine can measure and guarantee for the \
     control plane: monitoring of CPU, memory and processes, how completely descendants and \
     process groups are followed (full | partial), ports, GPU, and hard limits (none are applied).";

pub const STOP_DESCRIPTION: &str = "Sends term (default) or kill to the process pid whose start \
     time is start_time: to its process group when it leads one, else to the process. The \
     identity is checked right before the signal; another process refuses with identity_changed. \
     Only the control plane may call it.";

// --- Requests and responses ------------------------------------------------

/// Unknown fields are ignored: the engine adds its own to every payload.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct UsageRequest {
    #[serde(default)]
    pub targets: Vec<Target>,
    /// Also list the listening ports in this call.
    #[serde(default)]
    pub ports: bool,
    /// Also list this many of the machine's heaviest processes (by CPU, then
    /// memory), leaving out the targets' trees. 0 or absent: not asked.
    #[serde(default)]
    pub top: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct Target {
    /// Echoed in the sample, so the caller matches it to its activity.
    pub key: String,
    pub pid: u32,
    /// Seconds since the epoch.
    pub start_time: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PressureLevel {
    Normal,
    Warning,
    Critical,
    /// The machine reports no named level (Linux's PSI has none).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MachineNow {
    /// Percent of all cores busy; null before the sampler has two readings.
    pub cpu_percent: Option<f64>,
    /// The logical CPUs behind `cpu_percent`: a process's `cpu_percent` is of
    /// one core, so this is the scale a bar of all of them needs.
    #[serde(default)]
    pub cpu_count: u32,
    /// Bytes in use (total minus available).
    pub memory_used: u64,
    pub memory_total: u64,
    /// The system's own level: macOS's memory pressure. Linux gives
    /// `unknown`: its PSI is a stall time, not a level, and none is invented.
    pub pressure: PressureLevel,
    /// Linux only: percent of the time some task stalled on memory (PSI),
    /// for a caller that wants its own threshold. Absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_stall_percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sample {
    pub key: String,
    /// A process with this PID exists.
    pub alive: bool,
    /// It is the target: the start time matches.
    pub same_process: bool,
    /// Percent of one core over the time since the previous call (can pass
    /// 100); null when the previous call did not see this process.
    pub cpu_percent: Option<f64>,
    /// Resident bytes of the whole tree.
    pub rss_bytes: u64,
    pub process_count: u32,
    /// The root first, then its descendants. Empty unless `same_process`.
    pub pids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Listener {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub pid: u32,
    /// Seconds since the epoch.
    pub start_time: u64,
    /// What the kernel calls the process (`comm`); absent when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where the process works (`/proc/<pid>/cwd`); absent when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// One of the machine's heaviest processes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TopProcess {
    pub pid: u32,
    /// Seconds since the epoch.
    pub start_time: u64,
    pub ppid: u32,
    pub name: String,
    /// Percent of one core since the previous call; 0 before a call has seen
    /// the process twice.
    pub cpu_percent: f64,
    pub rss_bytes: u64,
    /// Absent when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The container the process runs in, by the id the container list gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Who started it: the user's name, or `user <uid>` without one. Absent
    /// when unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Its command line, short and without what may be a secret. Absent when
    /// unreadable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The app it belongs to: its highest ancestor of the same name, itself
    /// when its parent has another name (Chrome's renderers belong to the
    /// browser, which may not be among the heaviest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_pid: Option<u32>,
    /// Seconds since the epoch, as `start_time`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_start_time: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    /// Ms since the epoch.
    pub sampled_at: i64,
    pub machine: MachineNow,
    pub samples: Vec<Sample>,
    /// Present when `ports` was asked and this machine can list them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listeners: Option<Vec<Listener>>,
    /// Present when `top` was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<Vec<TopProcess>>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct PortsRequest {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ports {
    pub supported: bool,
    pub listeners: Vec<Listener>,
}

/// How completely a thing is followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    Full,
    Partial,
}

/// What this machine can guarantee (ARCHITECTURE §6.1). `admission_control`
/// belongs to the control plane, which overwrites it; this worker says false.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    pub cpu_monitoring: bool,
    pub memory_monitoring: bool,
    pub per_process: bool,
    pub descendants: Coverage,
    pub ports: bool,
    pub gpu: bool,
    pub cpu_hard_limit: bool,
    pub memory_hard_limit: bool,
    pub process_grouping: Coverage,
    pub admission_control: bool,
}

impl Capabilities {
    pub fn here() -> Self {
        let linux = cfg!(target_os = "linux");
        let coverage = if linux {
            Coverage::Full
        } else {
            Coverage::Partial
        };
        Self {
            cpu_monitoring: true,
            memory_monitoring: true,
            per_process: true,
            descendants: coverage,
            ports: crate::ports::SUPPORTED,
            // `system::snapshot` reads GPUs, but the control plane does not
            // attribute them to activities.
            gpu: false,
            cpu_hard_limit: false,
            memory_hard_limit: false,
            process_grouping: coverage,
            admission_control: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    #[default]
    Term,
    Kill,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct StopRequest {
    pub pid: u32,
    /// Seconds since the epoch.
    pub start_time: u64,
    #[serde(default)]
    pub signal: Signal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StopResponse {
    /// The signal was delivered.
    pub stopped: bool,
    /// Why not: `identity_changed` (the PID is another process now),
    /// `not_running`, `refused` (this worker's own process group, or init),
    /// `permission_denied`, `signal_failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl StopResponse {
    fn done() -> Self {
        Self {
            stopped: true,
            reason: None,
        }
    }

    fn not(reason: &str) -> Self {
        Self {
            stopped: false,
            reason: Some(reason.to_owned()),
        }
    }
}

// --- Identity --------------------------------------------------------------

/// Whether two readings of a start time are the same process's. The boot time
/// they are counted from can move by a second between readings.
pub fn same_start(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= 1
}

// --- The collector ---------------------------------------------------------

/// The process table and the CPU shares between two calls.
struct Scan {
    scanner: ProcScanner,
    table: Table,
    /// The users' names, by uid.
    users: HashMap<u32, String>,
}

impl Scan {
    fn refresh(&mut self) {
        self.scanner.scan(&mut self.table.procs);
        self.table.measure(Instant::now());
    }

    /// The tree of `root` (the process and every descendant), root first.
    fn tree(&self, root: usize) -> Vec<usize> {
        let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, p) in self.table.procs.iter().enumerate() {
            if p.ppid != p.pid {
                children.entry(p.ppid).or_default().push(i);
            }
        }
        let mut seen = HashSet::from([root]);
        let mut order = vec![root];
        let mut next = 0;
        while let Some(&i) = order.get(next) {
            next += 1;
            for &k in children.get(&self.table.procs[i].pid).into_iter().flatten() {
                if seen.insert(k) {
                    order.push(k);
                }
            }
        }
        order
    }

    /// The `n` heaviest processes by CPU, then memory, leaving out every pid
    /// in the targets' trees (the control plane already reports those).
    fn top(&mut self, n: usize, samples: &[Sample]) -> Vec<TopProcess> {
        let skip: HashSet<u32> = samples
            .iter()
            .flat_map(|s| s.pids.iter().copied())
            .collect();
        let mut order: Vec<usize> = (0..self.table.procs.len())
            .filter(|&i| !skip.contains(&self.table.procs[i].pid))
            .collect();
        order.sort_by(|&a, &b| {
            self.table
                .share(b)
                .total_cmp(&self.table.share(a))
                .then(self.table.procs[b].rss.cmp(&self.table.procs[a].rss))
        });
        order.truncate(n);
        let mut names = HashMap::new();
        order
            .into_iter()
            .map(|i| {
                let p = self.table.procs[i];
                let root = self.app_of(i, &mut names);
                let app = self.table.procs[root];
                TopProcess {
                    pid: p.pid,
                    start_time: p.start_ms / 1_000,
                    ppid: p.ppid,
                    name: self.name_of(i, &mut names),
                    cpu_percent: (f64::from(self.table.share(i)) * 10.0).round() / 10.0,
                    rss_bytes: p.rss,
                    cwd: crate::procs::cwd_of(p.pid),
                    container: crate::procs::container_of(p.pid),
                    user: self.user_of(p.pid),
                    command: crate::command::command_of(p.pid),
                    app_pid: Some(app.pid),
                    app_start_time: Some(app.start_ms / 1_000),
                }
            })
            .collect()
    }

    /// Who started process `pid`; each user's name is asked for once.
    fn user_of(&mut self, pid: u32) -> Option<String> {
        let uid = crate::command::uid_of(pid)?;
        let name = self
            .users
            .entry(uid)
            .or_insert_with(|| crate::command::user_name(uid));
        Some(name.clone())
    }

    /// The name of process `i`, read once per call.
    fn name_of(&mut self, i: usize, names: &mut HashMap<u32, String>) -> String {
        let p = self.table.procs[i];
        if let Some(name) = names.get(&p.pid) {
            return name.clone();
        }
        let name = self.scanner.name(&p);
        names.insert(p.pid, name.clone());
        name
    }

    /// The highest ancestor of process `i` with its name: the app it is part of.
    fn app_of(&mut self, i: usize, names: &mut HashMap<u32, String>) -> usize {
        let name = self.name_of(i, names);
        let mut top = i;
        // The bound stops a loop in a table read while it changed.
        for _ in 0..self.table.procs.len() {
            let parent = self.table.procs[top].ppid;
            match self.table.find(parent) {
                Some(up) if up != top && self.name_of(up, names) == name => top = up,
                _ => break,
            }
        }
        top
    }

    fn sample(&self, target: &Target) -> Sample {
        let mut sample = Sample {
            key: target.key.clone(),
            alive: false,
            same_process: false,
            cpu_percent: None,
            rss_bytes: 0,
            process_count: 0,
            pids: Vec::new(),
        };
        let Some(root) = self.table.find(target.pid) else {
            return sample;
        };
        sample.alive = true;
        let started = self.table.procs[root].start_ms / 1_000;
        if !same_start(started, target.start_time) {
            return sample;
        }
        sample.same_process = true;
        let tree = self.tree(root);
        let mut cpu = 0.0;
        let mut measured = false;
        for &i in &tree {
            let share = self.table.cpu.get(i).copied().unwrap_or(f32::NAN);
            if share.is_finite() {
                cpu += f64::from(share);
                measured = true;
            }
            sample.rss_bytes = sample.rss_bytes.saturating_add(self.table.procs[i].rss);
        }
        // A tree whose processes were all unseen by the previous call has no
        // share yet; one with some measured processes reports their sum.
        sample.cpu_percent = measured.then(|| (cpu * 10.0).round() / 10.0);
        sample.process_count = tree.len() as u32;
        sample.pids = tree.iter().map(|&i| self.table.procs[i].pid).collect();
        sample
    }
}

pub struct Resources {
    shared: Arc<Shared>,
    scan: Mutex<Scan>,
}

impl Resources {
    pub fn new(shared: Arc<Shared>) -> Arc<Self> {
        Arc::new(Self {
            shared,
            scan: Mutex::new(Scan {
                scanner: ProcScanner::default(),
                table: Table::default(),
                users: HashMap::new(),
            }),
        })
    }

    fn scan(&self) -> std::sync::MutexGuard<'_, Scan> {
        self.scan.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One sample of the machine and of every target's tree.
    pub fn usage(&self, request: &UsageRequest) -> Usage {
        let machine = {
            let observed = self.shared.observed();
            self.shared.state().machine(observed)
        };
        let mut scan = self.scan();
        scan.refresh();
        let samples: Vec<Sample> = request.targets.iter().map(|t| scan.sample(t)).collect();
        let listeners = request
            .ports
            .then(|| crate::ports::listeners(&scan.table.procs))
            .flatten();
        let top = (request.top > 0).then(|| scan.top(request.top as usize, &samples));
        Usage {
            sampled_at: now_ms(),
            machine,
            samples,
            listeners,
            top,
        }
    }

    pub fn ports(&self) -> Ports {
        let mut scan = self.scan();
        scan.refresh();
        match crate::ports::listeners(&scan.table.procs) {
            Some(listeners) => Ports {
                supported: true,
                listeners,
            },
            None => Ports {
                supported: false,
                listeners: Vec::new(),
            },
        }
    }
}

// --- Stop ------------------------------------------------------------------

/// Signals `pid` after checking it is still the process with `start_time`.
pub fn stop_process(pid: u32, start_time: u64, signal: Signal) -> StopResponse {
    // SAFETY: plain queries of this process's identity.
    let (own_pid, own_group) = unsafe { (libc::getpid() as u32, libc::getpgrp() as u32) };
    if pid <= 1 || pid == own_pid {
        return StopResponse::not("refused");
    }
    let Some(now) = ProcessIdentity::of(pid) else {
        return StopResponse::not("not_running");
    };
    if !same_start(now.start_time, start_time) {
        return StopResponse::not("identity_changed");
    }
    // SAFETY: `getpgid` only reads.
    let group = unsafe { libc::getpgid(pid as libc::pid_t) };
    // The group when the process leads one (a job started with setsid), else
    // only the process. Never a group this worker belongs to.
    let leads = group > 0 && group as u32 == pid && pid != own_group;
    let target = if leads {
        -(pid as libc::pid_t)
    } else {
        pid as libc::pid_t
    };
    let signo = match signal {
        Signal::Term => libc::SIGTERM,
        Signal::Kill => libc::SIGKILL,
    };
    // SAFETY: `kill` takes a pid and a signal number; no memory involved.
    if unsafe { libc::kill(target, signo) } == 0 {
        return StopResponse::done();
    }
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => StopResponse::not("not_running"),
        Some(libc::EPERM) => StopResponse::not("permission_denied"),
        _ => StopResponse::not("signal_failed"),
    }
}

// --- Registration ----------------------------------------------------------

fn internal(message: String) -> Error {
    Error::Remote {
        code: "INTERNAL".into(),
        message,
        stacktrace: None,
    }
}

/// Registers the four functions. `shared` is the sampler the machine figures
/// come from.
pub fn register(iii: &IIIClient, shared: Arc<Shared>) -> Vec<FunctionRef> {
    let resources = Resources::new(shared);
    let mut functions = Vec::new();
    {
        let resources = resources.clone();
        functions.push(
            iii.register_function(
                USAGE_FN,
                RegisterFunction::new_async(move |request: UsageRequest| {
                    let resources = resources.clone();
                    async move {
                        tokio::task::spawn_blocking(move || resources.usage(&request))
                            .await
                            .map_err(|e| internal(e.to_string()))
                    }
                })
                .description(USAGE_DESCRIPTION),
            ),
        );
    }
    {
        let resources = resources.clone();
        functions.push(
            iii.register_function(
                PORTS_FN,
                RegisterFunction::new_async(move |_: PortsRequest| {
                    let resources = resources.clone();
                    async move {
                        tokio::task::spawn_blocking(move || resources.ports())
                            .await
                            .map_err(|e| internal(e.to_string()))
                    }
                })
                .description(PORTS_DESCRIPTION),
            ),
        );
    }
    functions.push(
        iii.register_function(
            CAPABILITIES_FN,
            RegisterFunction::new(|_: PortsRequest| Ok::<_, Error>(Capabilities::here()))
                .description(CAPABILITIES_DESCRIPTION),
        ),
    );
    {
        let iii = iii.clone();
        let check = Arc::new(CallerCheck::control_plane());
        functions.push(
            iii.clone().register_function(
                STOP_FN,
                RegisterFunction::new_async(move |request: StopRequest| {
                    let (iii, check) = (iii.clone(), check.clone());
                    async move {
                        check.require(&iii).await?;
                        Ok::<_, Error>(stop_process(
                            request.pid,
                            request.start_time,
                            request.signal,
                        ))
                    }
                })
                .description(STOP_DESCRIPTION),
            ),
        );
    }
    functions
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    fn resources() -> Arc<Resources> {
        use crate::config::Config;
        use crate::platform::Probe;
        use crate::sampler::State;
        let mut state = State::new(Config::default(), Probe::new());
        state.sample(false, now_ms(), Instant::now());
        Resources::new(Shared::new(state))
    }

    fn target(key: &str, pid: u32) -> Target {
        Target {
            key: key.into(),
            pid,
            start_time: ProcessIdentity::of(pid).expect("running").start_time,
        }
    }

    /// A shell that starts two `sleep` children and waits: a tree of three.
    fn tree_of_three() -> Child {
        Command::new("sh")
            .args(["-c", "sleep 60 & sleep 60 & wait"])
            .stdin(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
        for _ in 0..100 {
            if ready() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{what}");
    }

    #[test]
    fn a_tree_is_summed_with_its_descendants() {
        let mut child = tree_of_three();
        let t = target("job", child.id());
        let r = resources();
        let request = UsageRequest {
            targets: vec![t.clone()],
            ports: false,
            top: 0,
        };
        wait_for("the shell's two children", || {
            r.usage(&request).samples[0].process_count == 3
        });
        let usage = r.usage(&request);
        let s = &usage.samples[0];
        assert_eq!(s.key, "job");
        assert!(s.alive && s.same_process);
        assert_eq!(s.pids[0], t.pid, "the root first");
        assert_eq!(s.process_count, 3);
        assert!(s.rss_bytes > 0);
        assert!(usage.machine.memory_total > 0 && usage.machine.memory_used > 0);
        assert!(usage.sampled_at > 0);
        // The scale of a bar of all cores, next to a process's percent of one.
        assert!(usage.machine.cpu_count >= 1, "{:?}", usage.machine);
        let wire = serde_json::to_value(&usage.machine).unwrap();
        assert_eq!(wire["cpu_count"], usage.machine.cpu_count);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_busy_process_shows_its_cpu_on_the_second_call() {
        let mut child = Command::new("sh")
            .args(["-c", "while :; do :; done"])
            .spawn()
            .unwrap();
        let r = resources();
        let request = UsageRequest {
            targets: vec![target("busy", child.id())],
            ports: false,
            top: 0,
        };
        assert_eq!(
            r.usage(&request).samples[0].cpu_percent,
            None,
            "no share before a second reading"
        );
        std::thread::sleep(Duration::from_millis(500));
        let cpu = r.usage(&request).samples[0].cpu_percent;
        assert!(cpu.is_some_and(|c| c > 20.0), "{cpu:?}");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn another_start_time_is_not_the_process_and_counts_nothing() {
        let mut child = tree_of_three();
        let mut t = target("reused", child.id());
        t.start_time += 5;
        let usage = resources().usage(&UsageRequest {
            targets: vec![t],
            ports: false,
            top: 0,
        });
        let s = &usage.samples[0];
        assert!(s.alive, "a process has that PID");
        assert!(!s.same_process);
        assert_eq!((s.rss_bytes, s.process_count), (0, 0));
        assert!(s.pids.is_empty() && s.cpu_percent.is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_process_that_ended_is_not_alive() {
        let mut child = Command::new("true").spawn().unwrap();
        let t = Target {
            key: "gone".into(),
            pid: child.id(),
            start_time: 1,
        };
        child.wait().unwrap();
        let s = resources()
            .usage(&UsageRequest {
                targets: vec![t],
                ports: false,
                top: 0,
            })
            .samples
            .remove(0);
        assert!(!s.alive && !s.same_process);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_listener_of_this_process_shows_with_its_pid() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        let me = std::process::id();
        let r = resources();
        let usage = r.usage(&UsageRequest {
            targets: vec![target("me", me)],
            ports: true,
            top: 0,
        });
        let listeners = usage.listeners.expect("ports are listed on Linux");
        let found = listeners
            .iter()
            .find(|l| l.port == port)
            .unwrap_or_else(|| panic!("{port} not in {listeners:?}"));
        assert_eq!(found.pid, me);
        assert_eq!(found.protocol, "tcp");
        assert_eq!(found.address, "127.0.0.1");
        // The owner's name and working directory, as /proc says them.
        let comm = std::fs::read_to_string("/proc/self/comm").unwrap();
        assert_eq!(found.name.as_deref(), Some(comm.trim()));
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(found.cwd.as_deref(), cwd.to_str());
        let wire = serde_json::to_value(found).unwrap();
        assert_eq!(wire["name"], comm.trim());
        assert_eq!(wire["cwd"], cwd.to_str().unwrap());
        assert!(same_start(
            found.start_time,
            ProcessIdentity::of(me).unwrap().start_time
        ));
        let ports = r.ports();
        assert!(ports.supported && ports.listeners.iter().any(|l| l.port == port));
        // Without `ports`, no listeners.
        assert!(
            r.usage(&UsageRequest::default()).listeners.is_none(),
            "listeners only when asked"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn top_lists_the_heaviest_processes_without_the_targets_trees() {
        let mut child = tree_of_three();
        let t = target("job", child.id());
        let r = resources();
        let with_target = UsageRequest {
            targets: vec![t.clone()],
            ports: false,
            top: 100_000,
        };
        wait_for("the shell's two children", || {
            r.usage(&with_target).samples[0].process_count == 3
        });
        let usage = r.usage(&with_target);
        let tree = usage.samples[0].pids.clone();
        assert_eq!(tree.len(), 3);
        let top = usage.top.expect("top was asked");
        assert!(!top.is_empty());
        assert!(
            top.iter().all(|p| !tree.contains(&p.pid)),
            "the target and its children are left out"
        );
        // Everything else is there, this process among them, with its facts.
        let me = std::process::id();
        let own = top.iter().find(|p| p.pid == me).expect("this process");
        let comm = std::fs::read_to_string("/proc/self/comm").unwrap();
        // `comm` is cut at 15 bytes; the name is the command it is the start of.
        assert!(own.name.starts_with(comm.trim()), "{} / {}", own.name, comm);
        assert_eq!(own.ppid, std::os::unix::process::parent_id());
        assert!(own.rss_bytes > 0);
        assert!(same_start(
            own.start_time,
            ProcessIdentity::of(me).unwrap().start_time
        ));
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(own.cwd.as_deref(), cwd.to_str());
        // SAFETY: a plain query.
        let user = crate::command::user_name(unsafe { libc::getuid() });
        assert_eq!(own.user.as_deref(), Some(user.as_str()));
        assert!(own.command.as_deref().is_some_and(|c| c.contains("iii_")));
        // Heaviest first: CPU, then memory.
        assert!(top.windows(2).all(|w| {
            (w[0].cpu_percent, w[0].rss_bytes) >= (w[1].cpu_percent, w[1].rss_bytes)
                || w[0].cpu_percent > w[1].cpu_percent
        }));

        // Without the target, its tree is back among the processes.
        let all = r
            .usage(&UsageRequest {
                targets: vec![],
                ports: false,
                top: 100_000,
            })
            .top
            .unwrap();
        assert!(tree.iter().all(|pid| all.iter().any(|p| p.pid == *pid)));
        let child_row = all.iter().find(|p| p.pid == t.pid).unwrap();
        assert_eq!(child_row.ppid, me);

        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn top_is_capped_and_only_there_when_asked() {
        let r = resources();
        let mut request = UsageRequest {
            top: 3,
            ..UsageRequest::default()
        };
        let top = r.usage(&request).top.expect("asked");
        assert!(top.len() <= 3 && !top.is_empty());
        let wire = serde_json::to_value(&top[0]).unwrap();
        assert!(wire["pid"].is_u64() && wire["name"].is_string() && wire["rss_bytes"].is_u64());
        request.top = 0;
        let usage = r.usage(&request);
        assert!(usage.top.is_none());
        assert!(serde_json::to_value(&usage).unwrap().get("top").is_none());
    }

    #[test]
    fn stop_refuses_another_process_and_leaves_it_running() {
        let mut child = tree_of_three();
        let t = target("job", child.id());
        let wrong = stop_process(t.pid, t.start_time + 5, Signal::Kill);
        assert_eq!(wrong, StopResponse::not("identity_changed"));
        assert!(child.try_wait().unwrap().is_none(), "still running");
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(
            stop_process(t.pid, t.start_time, Signal::Term),
            StopResponse::not("not_running")
        );
    }

    #[test]
    fn stop_never_signals_init_or_itself() {
        assert_eq!(
            stop_process(1, 0, Signal::Kill),
            StopResponse::not("refused")
        );
        assert_eq!(
            stop_process(std::process::id(), 0, Signal::Kill),
            StopResponse::not("refused")
        );
    }

    #[test]
    fn stop_signals_the_whole_group_of_a_leader() {
        // `process_group(0)`: the shell leads a group of its own, as a job
        // started with setsid does.
        let mut child = Command::new("sh")
            .args(["-c", "sleep 60 & sleep 60 & wait"])
            .process_group(0)
            .spawn()
            .unwrap();
        let r = resources();
        let t = target("job", child.id());
        let request = UsageRequest {
            targets: vec![t.clone()],
            ports: false,
            top: 0,
        };
        wait_for("two children", || {
            r.usage(&request).samples[0].process_count == 3
        });
        let pids = r.usage(&request).samples[0].pids.clone();
        assert_eq!(
            stop_process(t.pid, t.start_time, Signal::Term),
            StopResponse::done()
        );
        child.wait().unwrap();
        wait_for("the children to follow the group", || {
            r.usage(&request).samples[0].process_count == 0
                && pids.iter().all(|&p| ProcessIdentity::of(p).is_none())
        });
    }

    #[test]
    fn stop_alone_leaves_the_children_of_a_non_leader() {
        // Without its own group the shell shares ours: only it is signalled.
        let mut child = tree_of_three();
        let r = resources();
        let t = target("job", child.id());
        let request = UsageRequest {
            targets: vec![t.clone()],
            ports: false,
            top: 0,
        };
        wait_for("two children", || {
            r.usage(&request).samples[0].process_count == 3
        });
        let kids: Vec<u32> = r.usage(&request).samples[0].pids[1..].to_vec();
        assert_eq!(
            stop_process(t.pid, t.start_time, Signal::Kill),
            StopResponse::done()
        );
        child.wait().unwrap();
        assert!(kids.iter().all(|&p| ProcessIdentity::of(p).is_some()));
        for kid in kids {
            stop_process(
                kid,
                ProcessIdentity::of(kid).unwrap().start_time,
                Signal::Kill,
            );
        }
    }

    #[test]
    fn one_second_of_difference_is_the_same_process_and_five_is_not() {
        assert!(same_start(100, 100) && same_start(100, 101) && same_start(101, 100));
        assert!(!same_start(100, 105));
    }

    #[test]
    fn capabilities_follow_the_platform_and_promise_no_hard_limit() {
        let c = serde_json::to_value(Capabilities::here()).unwrap();
        assert_eq!(c["cpu_hard_limit"], false);
        assert_eq!(c["memory_hard_limit"], false);
        assert_eq!(c["gpu"], false);
        assert_eq!(c["admission_control"], false);
        let platform = if cfg!(target_os = "linux") {
            "full"
        } else {
            "partial"
        };
        assert_eq!(c["descendants"], platform);
        assert_eq!(c["process_grouping"], platform);
    }

    /// D-49: a process belongs to the app of its highest ancestor of the same
    /// name (Chrome's renderers to the browser), even when that ancestor is
    /// not among the heaviest; a parent of another name starts its own app.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_belongs_to_its_highest_ancestor_of_the_same_name() {
        let mut child = Command::new("sh")
            .args(["-c", "sh -c 'sleep 60; true' & wait"])
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let outer = child.id();
        let r = resources();
        let ask = UsageRequest {
            targets: vec![],
            ports: false,
            top: 100_000,
        };
        let mut inner = None;
        wait_for("the inner shell", || {
            let top = r.usage(&ask).top.unwrap_or_default();
            inner = top.into_iter().find(|p| p.ppid == outer && p.name == "sh");
            inner.is_some()
        });
        let inner = inner.unwrap();
        assert_eq!(inner.app_pid, Some(outer), "{inner:?}");
        let top = r.usage(&ask).top.unwrap_or_default();
        let shell = top.iter().find(|p| p.pid == outer).unwrap();
        assert_eq!(shell.app_pid, Some(outer), "its parent has another name");
        let me = top.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert_eq!(me.app_pid, Some(me.pid));
        let _ = child.kill();
        let _ = child.wait();
    }
}
