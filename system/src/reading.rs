//! What a platform reader hands the sampler: the device lists it found
//! ([`Devices`], rebuilt at discovery) and one reading of every gauge and
//! counter ([`Reading`], aligned with those lists and overwritten in place
//! on every sample), plus what only the snapshot needs ([`Details`]).
//!
//! Counters are cumulative; the sampler turns two readings into rates over
//! the time that actually passed between them ([`rate`]).

/// The devices a reader found, in the order its readings use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Devices {
    /// The GPUs, the one with the most memory first.
    pub gpus: Vec<GpuInfo>,
    /// Whole physical disks (or what `disks.include` names).
    pub disks: Vec<String>,
    /// Physical interfaces (or what `net.include` names).
    pub nets: Vec<String>,
    /// Interfaces left out of `nets`: bridges, veths, tunnels, loopback.
    pub net_virtual: Vec<String>,
    /// Real filesystems, one per device.
    pub volumes: Vec<VolumeInfo>,
    /// Whether a CPU temperature sensor was found.
    pub cpu_temp: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeInfo {
    pub mount: String,
    pub fs: String,
}

/// Memory in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GpuNow {
    /// Percent busy.
    pub busy: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

/// A disk's cumulative counters: bytes read and written, and milliseconds
/// spent with I/O in flight (`None` where the platform has no such count).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskIo {
    pub read: Option<u64>,
    pub write: Option<u64>,
    pub busy_ms: Option<u64>,
}

/// An interface's cumulative byte counters.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NetIo {
    pub rx: Option<u64>,
    pub tx: Option<u64>,
}

/// A volume's space in bytes. `used + avail` is what the person can fill:
/// on Linux the blocks reserved for root are in neither (as `df` counts),
/// on macOS `used` is the whole APFS container's.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Space {
    pub total: u64,
    pub used: u64,
    pub avail: u64,
}

impl Space {
    pub fn percent(&self) -> f32 {
        let room = self.used.saturating_add(self.avail);
        if room == 0 {
            return f32::NAN;
        }
        (self.used as f64 / room as f64 * 100.0) as f32
    }
}

/// One reading. Vectors are aligned with [`Devices`]; `NaN` and `None` say
/// "not known this time".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    /// Percent of all cores busy since the previous reading.
    pub cpu: f32,
    pub memory: Option<Memory>,
    /// 1, 5 and 15 minute load averages.
    pub load: [f32; 3],
    /// °C.
    pub cpu_temp: f32,
    pub gpus: Vec<GpuNow>,
    pub disks: Vec<DiskIo>,
    pub nets: Vec<NetIo>,
    pub volumes: Vec<Option<Space>>,
}

impl Reading {
    /// An empty reading sized for `devices`.
    pub fn sized(devices: &Devices) -> Self {
        Self {
            cpu: f32::NAN,
            memory: None,
            load: [f32::NAN; 3],
            cpu_temp: f32::NAN,
            gpus: vec![GpuNow::default(); devices.gpus.len()],
            disks: vec![DiskIo::default(); devices.disks.len()],
            nets: vec![NetIo::default(); devices.nets.len()],
            volumes: vec![None; devices.volumes.len()],
        }
    }
}

/// What only the snapshot reads: the host, the CPU's model and clock, and
/// every temperature sensor.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub host: HostInfo,
    pub cpu_model: String,
    pub threads: u32,
    /// The fastest core now, MHz.
    pub mhz: Option<u32>,
    pub temps: Vec<TempInfo>,
    /// Aligned with [`Devices::gpus`]: each GPU's temperature, °C.
    pub gpu_temps: Vec<Option<f32>>,
    /// Aligned with [`Devices::gpus`]: each GPU's memory, bytes.
    pub gpu_vram_total: Vec<Option<u64>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostInfo {
    pub name: String,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub uptime_s: u64,
    /// `container` or `vm` when the worker can tell it runs in one.
    pub virtualized: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TempInfo {
    pub id: String,
    pub label: String,
    pub c: f32,
}

/// The change of a cumulative counter that may be 32 bits wide (interface
/// bytes on older drivers and 32-bit kernels, a disk's `io_ticks`). One
/// below its previous value either wrapped at 32 bits (when the previous
/// value fit in 32 bits) or was reset (an interface re-created, a driver
/// reloaded): then there is no delta this time.
pub fn delta(prev: Option<u64>, cur: Option<u64>) -> Option<u64> {
    let (prev, cur) = (prev?, cur?);
    if cur >= prev {
        Some(cur - prev)
    } else if prev <= u64::from(u32::MAX) {
        Some(u64::from(u32::MAX) - prev + cur + 1)
    } else {
        None
    }
}

/// The change of a 64-bit counter (a disk's bytes): one that goes down was
/// reset (a disk replaced under the same name), never wrapped.
pub fn delta64(prev: Option<u64>, cur: Option<u64>) -> Option<u64> {
    cur?.checked_sub(prev?)
}

fn per_second(delta: Option<u64>, secs: f64) -> f64 {
    match delta {
        Some(d) if secs > 0.0 => d as f64 / secs,
        _ => f64::NAN,
    }
}

/// The rate per second over `secs` of a counter that may wrap ([`delta`]).
pub fn rate(prev: Option<u64>, cur: Option<u64>, secs: f64) -> f64 {
    per_second(delta(prev, cur), secs)
}

/// The rate per second over `secs` of a 64-bit counter ([`delta64`]).
pub fn rate64(prev: Option<u64>, cur: Option<u64>, secs: f64) -> f64 {
    per_second(delta64(prev, cur), secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_that_wraps_at_32_bits_keeps_counting() {
        assert_eq!(delta(Some(10), Some(25)), Some(15));
        assert_eq!(delta(Some(u64::from(u32::MAX) - 5), Some(4)), Some(10));
        assert_eq!(rate(Some(u64::from(u32::MAX)), Some(99), 2.0), 50.0);
    }

    #[test]
    fn a_counter_that_resets_has_no_rate_this_time() {
        assert_eq!(delta(Some(10_000_000_000), Some(5)), None);
        assert!(rate(Some(10_000_000_000), Some(5), 1.0).is_nan());
        assert!(rate(None, Some(5), 1.0).is_nan());
        assert!(rate(Some(5), None, 1.0).is_nan());
        assert!(rate(Some(5), Some(6), 0.0).is_nan());
        // 64-bit counters never wrap: going down below 2^32 is a reset too.
        assert_eq!(delta64(Some(204_800_000), Some(4_096)), None);
        assert_eq!(rate64(Some(1_000), Some(3_000), 2.0), 1_000.0);
    }

    #[test]
    fn space_percent_is_what_the_person_can_fill() {
        let space = Space {
            total: 100,
            used: 45,
            avail: 50,
        };
        assert!((space.percent() - 47.368).abs() < 0.01);
        assert!(Space::default().percent().is_nan());
    }
}
