//! What the functions take and answer, with the JSON schemas the engine
//! shows (`--manifest`, `engine::functions::list`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

use crate::ring::Window;

/// No parameters. Anything is accepted (`null`, `{}`), as a caller with
/// nothing to say may send either.
#[derive(Debug, Default, Clone, Serialize, JsonSchema)]
pub struct Empty {}

impl<'de> Deserialize<'de> for Empty {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer)?;
        Ok(Empty {})
    }
}

/// The window `system::history` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum WindowName {
    /// The last minute, a point a second (only while observed).
    #[serde(rename = "1m")]
    M1,
    /// The last 15 minutes, a point every 10 seconds.
    #[serde(rename = "15m")]
    M15,
    /// The last hour, a point a minute.
    #[serde(rename = "1h")]
    H1,
    /// The last 24 hours, a point every 15 minutes.
    #[serde(rename = "24h")]
    H24,
}

impl From<WindowName> for Window {
    fn from(name: WindowName) -> Self {
        match name {
            WindowName::M1 => Window::M1,
            WindowName::M15 => Window::M15,
            WindowName::H1 => Window::H1,
            WindowName::H24 => Window::H24,
        }
    }
}

/// Unknown fields are ignored: the engine adds its own
/// (`_caller_worker_id`) to every call's payload.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct HistoryRequest {
    /// Series keys (`cpu`, `ram`, `gpu:card1`, `net.rx`, `space:/`...).
    /// Empty or missing: every series. Unknown keys are left out of the
    /// answer.
    #[serde(default)]
    pub series: Vec<String>,
    pub window: WindowName,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct HistoryResponse {
    pub window: WindowName,
    /// Seconds between points.
    pub step_s: u32,
    /// The start of the newest point's slot, ms since the epoch; each
    /// earlier point is `step_s` before the next.
    pub end_at: i64,
    /// Each asked series that exists: its points, oldest first, `null` for
    /// a gap (nothing sampled then). Every array has the window's length
    /// (60, 90, 60 or 96).
    pub series: BTreeMap<String, Vec<Option<f64>>>,
}

/// One sample: what `system::on-sample` observers receive.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct SampleEvent {
    /// When it was taken, ms since the epoch.
    pub at: i64,
    /// Every series known this time: `cpu`, `ram`, `swap`, `gpu`, `vram`,
    /// `space`, `psi.cpu`, `psi.mem`, `psi.io`, `battery` (%), `load`,
    /// `temp` (°C), `power.gpu` (every GPU), `power.cpu` (W), `disk.read`,
    /// `disk.write`, `net.rx`, `net.tx` (bytes a second), and
    /// `<key>:<device>` per device (`cpu:3`, `temp:nvme0`, `temp:gpu:card1`,
    /// `fan:gpu:card1` in RPM, `power.gpu:card1`). A series with no value
    /// this time is absent.
    pub values: BTreeMap<String, f64>,
}

/// A device list for a picker: the `param.from` contract.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Options {
    pub options: Vec<OptionItem>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct OptionItem {
    /// What the series keys use after the colon (`gpu:<value>`); `""` for
    /// the choice that stands for them all (`gpu`, `net.rx`, `disk.read`).
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// `system::on-processes`: the busiest processes.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ProcessesEvent {
    /// When the scan was taken, ms since the epoch.
    pub at: i64,
    /// The ten using the most CPU and the ten using the most memory (one
    /// row each), by CPU, the busiest first.
    pub processes: Vec<ProcessRow>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ProcessRow {
    pub pid: u32,
    pub name: String,
    /// Percent of one core since the previous scan (top-style: a process
    /// busy on four cores is 400).
    pub cpu: f64,
    /// Resident memory, bytes.
    pub mem: u64,
}

/// What the machine runs out of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TroubleKind {
    Memory,
    Disk,
    Cpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UserKind {
    /// A chat's agent and what it started (`session_id`).
    Chat,
    /// An iii worker and what it started.
    Worker,
    Engine,
    /// A program that is neither, every process of that name together.
    Process,
}

/// Something that uses much of what is short.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct User {
    pub kind: UserKind,
    /// The worker's or the program's name; empty for a chat.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// How many processes.
    pub processes: u32,
    /// Percent of one core (can pass 100).
    pub cpu: f64,
    /// Resident bytes.
    pub mem: u64,
}

/// What changed, in order of precedence.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TroublePhase {
    Began,
    Over,
    #[default]
    Ongoing,
    Calm,
}

/// One thing the machine runs out of.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Trouble {
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub phase: TroublePhase,
    pub kind: TroubleKind,
    /// When it began, ms since the epoch: another time is another trouble.
    pub since: i64,
    /// The volume, for `disk`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
    /// Bytes left and in total, for `memory` and `disk`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// What uses the most of it now, at most three, the largest first. Not
    /// the cause, which the worker cannot know. Empty for `disk`.
    pub users: Vec<User>,
}

/// A shortage that ended. Its figures and users no longer apply.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Ended {
    pub event_id: String,
    pub phase: TroublePhase,
    pub kind: TroubleKind,
    pub since: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mount: Option<String>,
}

/// `system::trouble` and `system::on-trouble`: troubles is empty while all is well.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct TroubleEvent {
    pub at: i64,
    #[serde(default)]
    pub phase: TroublePhase,
    #[serde(default)]
    pub event_id: String,
    pub troubles: Vec<Trouble>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub over: Vec<Ended>,
}

/// `system::on-workers`: what each iii worker's process tree uses.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct WorkersEvent {
    pub at: i64,
    /// Each worker connected to the engine whose process runs on this
    /// machine, and the engine itself when its process is known; by CPU,
    /// the busiest first.
    pub workers: Vec<WorkerRow>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct WorkerRow {
    /// The worker's name (`engine` for the engine's own process).
    pub name: String,
    /// `worker` or `engine`.
    pub kind: String,
    /// The worker's process first, then every process it started that is
    /// not itself a worker.
    pub pids: Vec<u32>,
    /// Percent of one core, the whole tree.
    pub cpu: f64,
    /// Resident memory of the whole tree, bytes (shared pages count once
    /// per process).
    pub mem: u64,
}

/// `system::on-containers`: the containers' cgroups.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ContainersEvent {
    pub at: i64,
    /// By CPU, the busiest first.
    pub containers: Vec<ContainerRow>,
    /// No cgroup v2 or no container runtime here (macOS, whose containers
    /// run in a VM, an old Linux, a machine without Docker, Podman, LXC or
    /// machined): `containers` is always empty.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsupported: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ContainerRow {
    /// Docker's and Podman's short id (12 hex digits), else the machine's
    /// or LXC container's name.
    pub id: String,
    /// Docker's name for it when its socket answers, else `id`.
    pub name: String,
    /// Percent of one core since the previous scan.
    pub cpu: f64,
    /// The cgroup's `memory.current`, bytes (page cache included).
    pub mem: u64,
}

/// Everything now, and what does not change.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Snapshot {
    /// When the sample it reports was taken, ms since the epoch.
    pub at: i64,
    pub host: Host,
    pub cpu: Cpu,
    pub memory: MemoryNow,
    /// Every temperature sensor; `id: "cpu"` is the one the `temp` series
    /// follows.
    pub temps: Vec<Temp>,
    /// Every fan that reports its speed.
    pub fans: Vec<Fan>,
    /// Every power reading: `gpu:<id>` and `cpu`.
    pub power: Vec<Power>,
    /// Percent of the time some task stalled; null where the machine says
    /// nothing of it.
    pub pressure: Option<Pressure>,
    pub battery: Option<Battery>,
    /// Each NVMe drive's health, read at most once an hour.
    pub ssd: Vec<Ssd>,
    pub gpus: Vec<Gpu>,
    pub disks: Vec<Disk>,
    pub volumes: Vec<Volume>,
    /// Physical interfaces (what the `net` series count).
    pub net: Vec<Net>,
    /// Interfaces left out of `net`: bridges, veths, tunnels, loopback.
    pub net_virtual: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Fan {
    pub id: String,
    pub label: String,
    pub rpm: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Power {
    /// `gpu:<id>` or `cpu`.
    pub id: String,
    pub label: String,
    /// Watts.
    pub w: f64,
}

/// Percent of the time some task stalled (Linux PSI `some`), each null when
/// unknown. On macOS `mem` is the memory pressure level: 0 normal, 50
/// warning, 100 critical.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Pressure {
    pub cpu: Option<f64>,
    pub mem: Option<f64>,
    pub io: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Battery {
    /// Percent charged.
    pub pct: f64,
    /// `charging`, `discharging`, `full` or `unknown`.
    pub state: String,
    /// Seconds to full while charging, to empty while discharging.
    pub time_s: Option<u64>,
    /// The full capacity now over the design capacity, percent.
    pub health_pct: Option<f64>,
    pub cycles: Option<u32>,
}

/// An NVMe drive: its health, or why it cannot be read.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Ssd {
    Health {
        id: String,
        model: String,
        /// The drive's estimate of its life used, percent (may pass 100).
        wear_pct: u8,
        written_bytes: u64,
        /// Media and data integrity errors.
        errors: u64,
        power_on_h: u64,
        /// °C.
        c: Option<f64>,
    },
    Unavailable {
        id: String,
        model: String,
        /// `permission` (the health log needs root) or `unsupported`.
        error: String,
        /// °C, from the controller's own sensor when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        c: Option<f64>,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Host {
    pub name: String,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub uptime_s: u64,
    /// `container` or `vm` when the worker runs in one (it then reports the
    /// sandbox, not the machine around it).
    #[serde(rename = "virtual", default, skip_serializing_if = "Option::is_none")]
    pub virtualized: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Cpu {
    pub model: String,
    pub threads: u32,
    /// Percent of all cores busy; null before the second sample.
    pub usage: Option<f64>,
    /// Percent busy of each logical CPU (`cpu:<n>`, in order); null before
    /// the second sample.
    pub cores: Vec<Option<f64>>,
    /// The fastest core now, MHz.
    pub mhz: Option<u32>,
    /// 1, 5 and 15 minute load averages.
    pub load: Vec<f64>,
}

/// Bytes.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct MemoryNow {
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Temp {
    pub id: String,
    pub label: String,
    /// °C.
    pub c: f64,
    /// The sensor's own limit, °C (hwmon `crit`, else `max`); null when it
    /// gives none.
    pub max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Gpu {
    pub id: String,
    pub name: String,
    /// Percent busy.
    pub busy: Option<f64>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    /// °C.
    pub c: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Disk {
    pub id: String,
    pub read_bps: Option<u64>,
    pub write_bps: Option<u64>,
    /// Percent of the time with I/O in flight (Linux).
    pub busy: Option<f64>,
}

/// Bytes. `used` is what `df` calls used (on macOS, the whole APFS
/// container's).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Volume {
    pub mount: String,
    pub fs: String,
    pub total: u64,
    pub used: u64,
    /// What is left for the person to fill.
    pub available: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Net {
    pub id: String,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
}

/// A link speed in Mb/s for a person: `100 Mb/s`, `1 Gb/s`, `2.5 Gb/s`.
pub fn link_speed(mbps: u64) -> String {
    if mbps < 1_000 {
        format!("{mbps} Mb/s")
    } else if mbps.is_multiple_of(1_000) {
        format!("{} Gb/s", mbps / 1_000)
    } else {
        format!("{:.1} Gb/s", mbps as f64 / 1_000.0)
    }
}

/// `bytes` for a person: `1.2 TB`, `512 MB`, `0 B` (decimal units).
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_takes_null_and_objects() {
        assert!(serde_json::from_value::<Empty>(json!(null)).is_ok());
        assert!(serde_json::from_value::<Empty>(json!({})).is_ok());
    }

    #[test]
    fn a_verdict_without_phases_or_ids_still_reads() {
        let old = json!({"at": 20, "troubles": [{"kind": "cpu", "since": 10, "users": []}]});
        let event: TroubleEvent = serde_json::from_value(old).unwrap();
        assert_eq!(event.troubles[0].phase, TroublePhase::Ongoing);
        assert!(event.over.is_empty());
    }

    #[test]
    fn history_request_names_its_window() {
        let r: HistoryRequest =
            serde_json::from_value(json!({ "series": ["cpu"], "window": "15m" })).unwrap();
        assert_eq!(r.window, WindowName::M15);
        let r: HistoryRequest = serde_json::from_value(json!({ "window": "24h" })).unwrap();
        assert!(r.series.is_empty());
        assert!(serde_json::from_value::<HistoryRequest>(json!({ "window": "2h" })).is_err());
        let schema = serde_json::to_value(schemars::schema_for!(HistoryRequest)).unwrap();
        assert_eq!(schema["required"], json!(["window"]));
    }

    #[test]
    fn link_speeds_read_like_a_person_says_them() {
        assert_eq!(link_speed(100), "100 Mb/s");
        assert_eq!(link_speed(1_000), "1 Gb/s");
        assert_eq!(link_speed(2_500), "2.5 Gb/s");
    }

    #[test]
    fn bytes_read_like_a_person_writes_them() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1_203_982_336_000), "1.2 TB");
        assert_eq!(human_bytes(67_108_864_000), "67 GB");
        assert_eq!(human_bytes(81_920), "82 kB");
    }

    #[test]
    fn the_snapshot_says_virtual_only_when_it_is() {
        let host = Host {
            name: "h".into(),
            os: "o".into(),
            kernel: "k".into(),
            arch: "a".into(),
            uptime_s: 1,
            virtualized: None,
        };
        assert!(
            serde_json::to_value(&host)
                .unwrap()
                .get("virtual")
                .is_none()
        );
        let host = Host {
            virtualized: Some("container".into()),
            ..host
        };
        assert_eq!(serde_json::to_value(&host).unwrap()["virtual"], "container");
    }
}
