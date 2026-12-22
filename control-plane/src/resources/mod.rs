//! The Resource Manager (ARCHITECTURE §6.1, §6.2). The `system` worker is the
//! specialist that reads the machine; this module asks it, once per tick, for
//! every active activity with a process, keeps what it measured on the rows,
//! in the metric series and in memory, and answers what the Console and the
//! admission rules need to know.
//!
//! * [`sample`]: the cadence, the tick, the pressure episodes.
//! * [`metrics`]: raw, minute and hour series.
//! * [`ports`]: which activity owns a listening port, and the internal
//!   provider of the listeners nobody owns.
//! * [`outside`]: the heavy processes outside iii; [`containers`]: the
//!   containers outside iii. Both are internal providers too.
//! * [`usage`]: the tokens and cost agents spent, per day and project.
//! * [`summary`]: `resources::summary` and `resources::usage`.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{Value, json};
use tokio::sync::Notify;

pub mod containers;
pub mod feed;
pub mod heavy;
pub mod metrics;
pub mod outside;
pub mod ports;
pub mod sample;
pub mod summary;
pub mod usage;

/// What the machine can enforce and measure: `system::capabilities` with the
/// control plane's own `admission_control: true` (the `system` worker cannot
/// know it). A plain JSON object, so a newer `system` worker's extra fields
/// pass through.
pub type ResourceCapabilities = Value;

/// What `resources::summary` says when the `system` worker is not there.
pub fn missing_capabilities() -> ResourceCapabilities {
    json!({
        "cpu_monitoring": false, "memory_monitoring": false, "per_process": false,
        "descendants": "none", "ports": false, "gpu": false,
        "cpu_hard_limit": false, "memory_hard_limit": false,
        "process_grouping": "none", "admission_control": true,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SystemWorker {
    /// Not asked yet.
    #[default]
    Unknown,
    Present,
    Missing,
}

impl SystemWorker {
    pub fn as_str(self) -> &'static str {
        match self {
            SystemWorker::Present => "present",
            _ => "missing",
        }
    }
}

/// The machine, as of the last sample.
#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    pub cpu_percent: Option<f64>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    /// `normal`, `warning`, `critical` or `unknown` (Linux reports none of the
    /// first three: this worker never invents a threshold).
    pub pressure: String,
    /// Linux only: the share of time tasks stalled on memory.
    pub memory_stall_percent: Option<f64>,
    /// Logical CPUs, so bars of several processes share one scale.
    pub cpu_count: Option<u32>,
    pub sampled_at: i64,
}

impl Machine {
    /// Memory nobody uses, when both numbers are known.
    pub fn available(&self) -> Option<u64> {
        Some(self.memory_total?.saturating_sub(self.memory_used?))
    }

    pub fn to_json(&self) -> Value {
        json!({
            "cpu_percent": self.cpu_percent, "memory_used": self.memory_used,
            "memory_total": self.memory_total, "pressure": self.pressure,
            "memory_stall_percent": self.memory_stall_percent, "cpu_count": self.cpu_count,
            "sampled_at": self.sampled_at,
        })
    }
}

/// A TCP listener, and the activity whose processes own it, when one does.
#[derive(Debug, Clone, PartialEq)]
pub struct Listener {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub pid: u32,
    pub start_time: u64,
    /// What the kernel calls the process, when the system could read it.
    pub name: Option<String>,
    /// Where the process works.
    pub cwd: Option<String>,
    pub activity_id: Option<String>,
}

impl Listener {
    pub fn to_json(&self) -> Value {
        json!({
            "protocol": self.protocol, "address": self.address, "port": self.port,
            "pid": self.pid, "activity_id": self.activity_id,
        })
    }
}

#[derive(Default)]
struct State {
    system: SystemWorker,
    capabilities: Option<Value>,
    machine: Option<Machine>,
    /// The last of `normal|warning|critical` the machine reported.
    level: Option<String>,
    listeners: Vec<Listener>,
    project_rss: HashMap<String, u64>,
    project_cpu: HashMap<String, f64>,
    error: Option<String>,
}

/// What the last sample said, shared by the sampler, the admission rules and
/// the functions that report it.
#[derive(Default)]
pub struct Resources {
    state: Mutex<State>,
    /// The internal provider of the listeners nobody owns.
    pub ports: ports::PortsProvider,
    /// The internal provider of the heavy processes outside iii.
    pub processes: outside::ProcessesProvider,
    /// The internal provider of the containers outside iii.
    pub containers: containers::ContainersProvider,
    /// Which trees are heavy, of iii or not.
    pub heavy: heavy::State,
    /// Wakes the sampler (a setting changed).
    pub kick: Notify,
}

impl Resources {
    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn system(&self) -> SystemWorker {
        self.with(|s| s.system)
    }

    pub fn machine(&self) -> Option<Machine> {
        self.with(|s| s.machine.clone())
    }

    pub fn listeners(&self) -> Vec<Listener> {
        self.with(|s| s.listeners.clone())
    }

    pub fn error(&self) -> Option<String> {
        self.with(|s| s.error.clone())
    }

    /// Memory the project's activities hold, as of the last sample.
    pub fn project_rss(&self, project_id: &str) -> Option<u64> {
        self.with(|s| s.project_rss.get(project_id).copied())
    }

    pub fn project_cpu(&self, project_id: &str) -> Option<f64> {
        self.with(|s| s.project_cpu.get(project_id).copied())
    }

    pub fn capabilities(&self) -> ResourceCapabilities {
        self.with(|s| match (&s.capabilities, s.system) {
            (Some(found), SystemWorker::Present) => {
                let mut found = found.clone();
                found["admission_control"] = json!(true);
                found
            }
            _ => missing_capabilities(),
        })
    }

    fn needs_capabilities(&self) -> bool {
        self.with(|s| s.capabilities.is_none())
    }

    fn set_capabilities(&self, capabilities: Value) {
        self.with(|s| s.capabilities = Some(capabilities));
    }

    fn set_missing(&self, why: String) {
        self.with(|s| {
            s.system = SystemWorker::Missing;
            s.error = Some(why);
            s.machine = None;
            s.listeners.clear();
            s.capabilities = None;
            s.project_rss.clear();
            s.project_cpu.clear();
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn set_sample(
        &self,
        machine: Machine,
        listeners: Option<Vec<Listener>>,
        project_rss: HashMap<String, u64>,
        project_cpu: HashMap<String, f64>,
    ) -> Option<String> {
        self.with(|s| {
            s.system = SystemWorker::Present;
            s.error = None;
            s.machine = Some(machine);
            if let Some(listeners) = listeners {
                s.listeners = listeners;
            }
            s.project_rss = project_rss;
            s.project_cpu = project_cpu;
            s.level.clone()
        })
    }

    fn set_level(&self, level: &str) {
        self.with(|s| s.level = Some(level.to_owned()));
    }
}
