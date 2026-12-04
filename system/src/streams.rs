//! The observed-only streams: `system::on-processes`, `system::on-workers`
//! and `system::on-containers`. Each counts its own observers (the SDK's
//! hooks, as `system::on-sample`); nothing is scanned while none of them
//! has one, and a scan reads only what an observed stream needs (the
//! process table for processes and workers, the cgroups for containers).
//!
//! - Every 3 seconds while observed ([`SCAN_EVERY`]). A stream that starts
//!   scans at once and again a second later ([`FIRST_DELTA`]): a share of
//!   CPU needs two scans. That second scan reaches every observer of the
//!   stream, which are all new.
//! - A new observer of a stream already running gets the latest event at
//!   once, sent to it alone (`for_observer`, as `system::on-sample`).
//! - Once a stream has no observer left, its scanner forgets everything:
//!   the next observer starts over.

#[cfg(target_os = "linux")]
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallAction, CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::model::{
    ContainerRow, ContainersEvent, ProcessRow, ProcessesEvent, WorkerRow, WorkersEvent,
};
use crate::platform::{Containers, ProcScanner};
use crate::procs::{Table, trees};
use crate::roster::Roster;
use crate::sampler::now_ms;

pub const ON_PROCESSES_FN: &str = "system::on-processes";
pub const ON_WORKERS_FN: &str = "system::on-workers";
pub const ON_CONTAINERS_FN: &str = "system::on-containers";

/// The cadence of a stream while observed.
pub const SCAN_EVERY: Duration = Duration::from_secs(3);
/// The wait between a stream's first scan and the one that measures.
pub const FIRST_DELTA: Duration = Duration::from_secs(1);
/// How many of the busiest, and of the largest, processes are reported.
pub const TOP: usize = 10;
/// How long Docker's names are kept.
#[cfg(target_os = "linux")]
const NAMES_EVERY: Duration = Duration::from_secs(30);

/// One of the streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Processes,
    Workers,
    Containers,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Processes, Kind::Workers, Kind::Containers];

    pub fn function_id(self) -> &'static str {
        match self {
            Kind::Processes => ON_PROCESSES_FN,
            Kind::Workers => ON_WORKERS_FN,
            Kind::Containers => ON_CONTAINERS_FN,
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    /// Whether it reads the process table (else the cgroups).
    fn uses_procs(self) -> bool {
        matches!(self, Kind::Processes | Kind::Workers)
    }
}

#[derive(Debug, Default)]
struct Stream {
    observers: HashSet<String>,
    /// Accepted observers still waiting for their first event.
    pending: Vec<String>,
    /// The latest event and when it was sent.
    last: Option<(Instant, Value)>,
}

/// The streams' observers, as the hooks report them, and the loop's
/// wake-up.
#[derive(Default)]
pub struct Streams {
    streams: Mutex<[Stream; 3]>,
    wake: Notify,
    scans: AtomicU64,
    published: [AtomicU64; 3],
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Streams {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn observer_added(&self, kind: Kind, id: &str) {
        lock(&self.streams)[kind.index()]
            .observers
            .insert(id.to_string());
    }

    pub fn observer_accepted(&self, kind: Kind, id: &str) {
        let mut streams = lock(&self.streams);
        let stream = &mut streams[kind.index()];
        if stream.observers.contains(id) {
            stream.pending.push(id.to_string());
            drop(streams);
            self.wake.notify_one();
        }
    }

    pub fn observer_removed(&self, kind: Kind, id: &str) {
        let mut streams = lock(&self.streams);
        let stream = &mut streams[kind.index()];
        stream.observers.remove(id);
        stream.pending.retain(|p| p != id);
        if stream.observers.is_empty() {
            stream.last = None;
        }
        drop(streams);
        self.wake.notify_one();
    }

    pub fn observers(&self, kind: Kind) -> usize {
        lock(&self.streams)[kind.index()].observers.len()
    }

    /// Scans taken since the start (any stream).
    pub fn scans(&self) -> u64 {
        self.scans.load(Ordering::SeqCst)
    }

    /// Events published on `kind` since the start.
    pub fn published(&self, kind: Kind) -> u64 {
        self.published[kind.index()].load(Ordering::SeqCst)
    }

    fn observed(&self) -> [bool; 3] {
        let streams = lock(&self.streams);
        Kind::ALL.map(|k| !streams[k.index()].observers.is_empty())
    }

    fn take_pending(&self) -> [Vec<String>; 3] {
        let mut streams = lock(&self.streams);
        Kind::ALL.map(|k| std::mem::take(&mut streams[k.index()].pending))
    }

    fn give_back(&self, kind: Kind, ids: Vec<String>) {
        let mut streams = lock(&self.streams);
        let stream = &mut streams[kind.index()];
        for id in ids {
            if stream.observers.contains(&id) && !stream.pending.contains(&id) {
                stream.pending.push(id);
            }
        }
    }

    /// The latest event of `kind`, when one was sent less than a scan ago.
    fn fresh(&self, kind: Kind) -> Option<Value> {
        let streams = lock(&self.streams);
        let (at, event) = streams[kind.index()].last.as_ref()?;
        (at.elapsed() < SCAN_EVERY + Duration::from_secs(1)).then(|| event.clone())
    }

    fn remember(&self, kind: Kind, event: &Value) {
        let mut streams = lock(&self.streams);
        let stream = &mut streams[kind.index()];
        if !stream.observers.is_empty() {
            stream.last = Some((Instant::now(), event.clone()));
        }
    }

    /// The loop. Runs until the task is aborted.
    pub async fn run(self: Arc<Self>, iii: IIIClient, mut scanning: Scanning) {
        let mut next: Option<Instant> = None;
        loop {
            let wake = self.wake.notified();
            let observed = self.observed();
            if !observed.iter().any(|o| *o) {
                scanning.forget(observed);
                next = None;
                wake.await;
                continue;
            }
            scanning.forget(observed);
            let now = Instant::now();
            let due = next.is_none_or(|t| now >= t);
            let pending = self.take_pending();
            if due {
                self.scans.fetch_add(1, Ordering::SeqCst);
                let measured = scanning.scan(observed, now);
                let mut waiting = false;
                for kind in Kind::ALL {
                    if !observed[kind.index()] {
                        continue;
                    }
                    if !measured[kind.index()] {
                        waiting = true;
                        self.give_back(kind, pending[kind.index()].clone());
                        continue;
                    }
                    if let Some(event) = scanning.event(kind, &iii).await {
                        self.remember(kind, &event);
                        self.publish(&iii, kind, event, None).await;
                    }
                }
                next = Some(Instant::now() + if waiting { FIRST_DELTA } else { SCAN_EVERY });
            } else {
                for kind in Kind::ALL {
                    let ids = pending[kind.index()].clone();
                    if ids.is_empty() {
                        continue;
                    }
                    if let Some(event) = self.fresh(kind) {
                        for id in &ids {
                            self.publish(&iii, kind, event.clone(), Some(id)).await;
                        }
                    } else if scanning.measured(kind) {
                        // The source runs for another stream: this one's
                        // event can be built from the latest scan.
                        if let Some(event) = scanning.event(kind, &iii).await {
                            self.remember(kind, &event);
                            self.publish(&iii, kind, event, None).await;
                        }
                    } else if !scanning.started(kind) {
                        // Nothing scans for it yet: start now.
                        self.give_back(kind, ids);
                        next = Some(Instant::now());
                    } else {
                        // Its first measuring scan is due shortly.
                        self.give_back(kind, ids);
                    }
                }
            }
            let sleep = next.map_or(SCAN_EVERY, |t| t.saturating_duration_since(Instant::now()));
            tokio::select! {
                _ = tokio::time::sleep(sleep) => {}
                _ = wake => {}
            }
        }
    }

    async fn publish(
        &self,
        iii: &IIIClient,
        kind: Kind,
        payload: Value,
        for_observer: Option<&str>,
    ) {
        if iii.get_connection_state() != IIIConnectionState::Connected {
            return;
        }
        if publish(iii, kind.function_id(), payload, for_observer).await {
            self.published[kind.index()].fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// A fire-and-forget call of one of the worker's own observable functions:
/// to every observer, or (`for_observer`) to one, through the match hook.
pub async fn publish(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    for_observer: Option<&str>,
) -> bool {
    let result = match for_observer {
        None => {
            iii.call(CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(function_id, payload)
            })
            .await
        }
        Some(id) => {
            iii.call(
                CallRequest::new(function_id, payload)
                    .metadata(json!({ "for_observer": id }))
                    .action(CallAction::Void),
            )
            .await
        }
    };
    match result {
        Ok(_) => true,
        Err(error) => {
            tracing::debug!(function_id, %error, "publish failed");
            false
        }
    }
}

/// A container's cgroup in one scan.
#[derive(Debug, Clone, PartialEq)]
pub struct ContainerUsage {
    /// What a row shows (a short id, or a machine's name).
    pub id: String,
    /// The full id or name (Docker's names are keyed by it).
    pub key: String,
    pub docker: bool,
    /// Percent of one core since the previous scan; `NaN` before.
    pub cpu: f64,
    pub mem: u64,
}

/// The scanners the loop owns: the process table, the cgroups, the
/// engine's roster and Docker's names.
pub struct Scanning {
    procs: ProcScanner,
    table: Table,
    containers: Containers,
    container_rows: Vec<ContainerUsage>,
    containers_measured: bool,
    roster: Roster,
    #[cfg(target_os = "linux")]
    names: (HashMap<String, String>, Option<Instant>),
}

impl Scanning {
    /// The machine's scanners, for a worker connected to `url`.
    pub fn new(url: &str) -> Self {
        Self::with(
            ProcScanner::default(),
            Containers::default(),
            Roster::new(url),
        )
    }

    pub fn with(procs: ProcScanner, containers: Containers, roster: Roster) -> Self {
        Self {
            procs,
            table: Table::default(),
            containers,
            container_rows: Vec::new(),
            containers_measured: false,
            roster,
            #[cfg(target_os = "linux")]
            names: (HashMap::new(), None),
        }
    }

    /// Whether this machine's containers can be measured (cgroup v2).
    pub fn containers_supported(&self) -> bool {
        self.containers.supported()
    }

    /// Forgets what no observed stream needs.
    fn forget(&mut self, observed: [bool; 3]) {
        let procs = observed[Kind::Processes.index()] || observed[Kind::Workers.index()];
        if !procs && self.table.at().is_some() {
            self.table.reset();
        }
        if !observed[Kind::Workers.index()] {
            self.roster.reset();
        }
        if !observed[Kind::Containers.index()] && self.containers.has_baseline() {
            self.containers.reset();
            self.container_rows = Vec::new();
            self.containers_measured = false;
        }
    }

    /// Whether `kind`'s source was scanned at all yet.
    fn started(&self, kind: Kind) -> bool {
        if kind.uses_procs() {
            self.table.at().is_some()
        } else {
            self.containers.has_baseline() || !self.containers.supported()
        }
    }

    /// Whether `kind`'s source has a measuring scan less than a scan old.
    fn measured(&self, kind: Kind) -> bool {
        if kind.uses_procs() {
            self.table.has_delta()
                && self
                    .table
                    .at()
                    .is_some_and(|at| at.elapsed() < SCAN_EVERY + Duration::from_secs(1))
        } else {
            self.containers_measured || !self.containers.supported()
        }
    }

    /// Scans what the observed streams need; which of them can report.
    pub fn scan(&mut self, observed: [bool; 3], now: Instant) -> [bool; 3] {
        let mut measured = [false; 3];
        if observed[Kind::Processes.index()] || observed[Kind::Workers.index()] {
            self.procs.scan(&mut self.table.procs);
            self.table.measure(now);
            for kind in [Kind::Processes, Kind::Workers] {
                measured[kind.index()] = observed[kind.index()] && self.table.has_delta();
            }
        }
        if observed[Kind::Containers.index()] {
            if self.containers.supported() {
                let had = self.containers.has_baseline();
                self.container_rows = self.containers.scan(now);
                self.containers_measured = had;
            }
            measured[Kind::Containers.index()] = self.measured(Kind::Containers);
        }
        measured
    }

    /// `kind`'s event from the latest scan.
    pub async fn event(&mut self, kind: Kind, iii: &IIIClient) -> Option<Value> {
        let event = match kind {
            Kind::Processes => serde_json::to_value(self.processes()),
            Kind::Workers => serde_json::to_value(self.workers(iii).await?),
            Kind::Containers => serde_json::to_value(self.containers_event().await),
        };
        event.ok()
    }

    /// The busiest and the largest processes.
    pub fn processes(&mut self) -> ProcessesEvent {
        let top = self.table.top(TOP);
        let processes = top
            .into_iter()
            .map(|i| {
                let p = self.table.procs[i];
                ProcessRow {
                    pid: p.pid,
                    name: self.procs.name(&p),
                    cpu: round1(f64::from(self.table.share(i))),
                    mem: p.rss,
                }
            })
            .collect();
        ProcessesEvent {
            at: now_ms(),
            processes,
        }
    }

    /// Each worker's tree, and the engine's.
    pub async fn workers(&mut self, iii: &IIIClient) -> Option<WorkersEvent> {
        let table = &self.table;
        let alive = |pid: u32| table.find(pid).is_some();
        let members = self.roster.members(iii, alive).await?;
        Some(workers_event(&self.table, &members))
    }

    /// The containers, named.
    pub async fn containers_event(&mut self) -> ContainersEvent {
        if !self.containers.supported() {
            return ContainersEvent {
                at: now_ms(),
                containers: Vec::new(),
                unsupported: true,
            };
        }
        #[cfg(target_os = "linux")]
        self.refresh_names().await;
        let mut containers: Vec<ContainerRow> = self
            .container_rows
            .iter()
            .map(|u| ContainerRow {
                id: u.id.clone(),
                name: self.container_name(u),
                cpu: round1(u.cpu),
                mem: u.mem,
            })
            .collect();
        containers.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
        ContainersEvent {
            at: now_ms(),
            containers,
            unsupported: false,
        }
    }

    /// Docker's name for a container, else its id.
    #[cfg(target_os = "linux")]
    fn container_name(&self, u: &ContainerUsage) -> String {
        u.docker
            .then(|| self.names.0.get(&u.key))
            .flatten()
            .cloned()
            .unwrap_or_else(|| u.id.clone())
    }

    #[cfg(not(target_os = "linux"))]
    fn container_name(&self, u: &ContainerUsage) -> String {
        u.id.clone()
    }

    /// Docker's names, asked again every 30 seconds, or after 5 when a
    /// container they do not name appeared.
    #[cfg(target_os = "linux")]
    async fn refresh_names(&mut self) {
        if !self.container_rows.iter().any(|u| u.docker) {
            return;
        }
        let unknown = self
            .container_rows
            .iter()
            .any(|u| u.docker && !self.names.0.contains_key(&u.key));
        let due = match self.names.1 {
            None => true,
            Some(at) => {
                at.elapsed() >= NAMES_EVERY || (unknown && at.elapsed() >= Duration::from_secs(5))
            }
        };
        if !due {
            return;
        }
        self.names.1 = Some(Instant::now());
        for socket in self.containers.docker_sockets() {
            if let Some(names) = crate::linux::docker::names(&socket).await {
                self.names.0 = names;
                return;
            }
        }
    }
}

/// The rows of `system::on-workers` from a scan and the engine's roster:
/// a member whose pid is not running here, or started after it connected,
/// is not this machine's process; two members of one process are one row.
pub fn workers_event(table: &Table, members: &[crate::roster::Member]) -> WorkersEvent {
    let mut roots: Vec<u32> = Vec::new();
    let mut names: Vec<(Vec<String>, bool)> = Vec::new();
    for m in members {
        let Some(i) = table.find(m.pid) else {
            continue;
        };
        if m.since_ms > 0 && table.procs[i].start_ms > m.since_ms + 2_000 {
            continue;
        }
        match roots.iter().position(|r| *r == m.pid) {
            Some(k) => {
                if !names[k].0.contains(&m.name) {
                    names[k].0.push(m.name.clone());
                }
                names[k].1 |= m.engine;
            }
            None => {
                roots.push(m.pid);
                names.push((vec![m.name.clone()], m.engine));
            }
        }
    }
    let mut workers: Vec<WorkerRow> = trees(table, &roots)
        .into_iter()
        .zip(names)
        .filter_map(|(tree, (names, engine))| {
            let tree = tree?;
            Some(WorkerRow {
                name: names.join(", "),
                kind: if engine { "engine" } else { "worker" }.into(),
                pids: tree.pids,
                cpu: round1(f64::from(tree.cpu)),
                mem: tree.rss,
            })
        })
        .collect();
    workers.sort_by(|a, b| {
        b.cpu
            .total_cmp(&a.cpu)
            .then(b.mem.cmp(&a.mem))
            .then(a.name.cmp(&b.name))
    });
    WorkersEvent {
        at: now_ms(),
        workers,
    }
}

fn round1(v: f64) -> f64 {
    if v.is_finite() {
        (v * 10.0).round() / 10.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::{Name, Proc};
    use crate::roster::Member;

    fn proc(pid: u32, ppid: u32, start_ms: u64, cpu_ms: u64, rss: u64) -> Proc {
        Proc {
            pid,
            ppid,
            start_ms,
            cpu_ns: cpu_ms * 1_000_000,
            rss,
            name: Name::new(b"p"),
        }
    }

    fn member(name: &str, pid: u32, since_ms: u64, engine: bool) -> Member {
        Member {
            name: name.into(),
            pid,
            engine,
            since_ms,
        }
    }

    #[test]
    fn workers_are_trees_of_this_machine_s_processes() {
        let mut table = Table::default();
        let scan = |ms: u64| {
            vec![
                proc(10, 1, 1_000, 0, 100),
                proc(11, 10, 1_000, ms, 1_000),
                proc(12, 10, 1_000, ms * 2, 200),
                proc(13, 12, 1_500, ms, 50),
                proc(14, 10, 9_000, 0, 7),
            ]
        };
        let t0 = Instant::now();
        table.procs = scan(0);
        table.measure(t0);
        table.procs = scan(100);
        table.measure(t0 + Duration::from_secs(1));
        let members = [
            member("engine", 11, 0, true),
            member("ade", 12, 2_000, false),
            member("ade-ui", 12, 2_000, false),
            // Its pid belongs to a process that started after it connected.
            member("remote", 14, 3_000, false),
            member("gone", 99, 2_000, false),
        ];
        let event = workers_event(&table, &members);
        let rows: Vec<(&str, &str, Vec<u32>, f64, u64)> = event
            .workers
            .iter()
            .map(|w| {
                (
                    w.name.as_str(),
                    w.kind.as_str(),
                    w.pids.clone(),
                    w.cpu,
                    w.mem,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("ade, ade-ui", "worker", vec![12, 13], 30.0, 250),
                ("engine", "engine", vec![11], 10.0, 1_000),
            ]
        );
    }

    #[test]
    fn a_kind_names_its_function() {
        assert_eq!(Kind::Processes.function_id(), "system::on-processes");
        assert_eq!(Kind::Workers.function_id(), "system::on-workers");
        assert_eq!(Kind::Containers.function_id(), "system::on-containers");
        assert_eq!(round1(f64::NAN), 0.0);
        assert_eq!(round1(12.345), 12.3);
    }

    #[test]
    fn observers_are_counted_per_stream() {
        let streams = Streams::new();
        streams.observer_added(Kind::Processes, "a");
        streams.observer_added(Kind::Workers, "b");
        streams.observer_accepted(Kind::Processes, "a");
        // Not added first: ignored.
        streams.observer_accepted(Kind::Containers, "c");
        assert_eq!(streams.observed(), [true, true, false]);
        let pending = streams.take_pending();
        assert_eq!(pending[0], ["a".to_string()]);
        assert!(pending[2].is_empty());
        streams.observer_removed(Kind::Processes, "a");
        assert_eq!(streams.observers(Kind::Processes), 0);
        assert_eq!(streams.observed(), [false, true, false]);
    }
}
