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
    /// `space` (%), `load`, `temp` (°C), `disk.read`, `disk.write`,
    /// `net.rx`, `net.tx` (bytes a second), and `<key>:<device>` per
    /// device. A series with no value this time is absent.
    pub values: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct VolumeOptions {
    /// One per volume, `/` first: `value` is the mount point.
    pub options: Vec<VolumeOption>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct VolumeOption {
    pub value: String,
    pub label: String,
    /// The filesystem and how full it is (`ext4 · 1.2 TB of 2.0 TB`).
    pub detail: String,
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
    pub gpus: Vec<Gpu>,
    pub disks: Vec<Disk>,
    pub volumes: Vec<Volume>,
    /// Physical interfaces (what the `net` series count).
    pub net: Vec<Net>,
    /// Interfaces left out of `net`: bridges, veths, tunnels, loopback.
    pub net_virtual: Vec<String>,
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
