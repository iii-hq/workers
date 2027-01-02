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
    /// Whether a CPU temperature sensor was found: then it is `temps[0]`.
    pub cpu_temp: bool,
    /// The logical CPUs, by number (`cpu:<n>`).
    pub cores: Vec<u32>,
    /// The temperature sensors that read (`temp:<id>`), the CPU's first
    /// when there is one.
    pub temps: Vec<SensorInfo>,
    /// The fans that report their speed (`fan:<id>`).
    pub fans: Vec<SensorInfo>,
    /// Whether the CPU package's energy counter can be read (RAPL).
    pub cpu_power: bool,
    /// Which stall figures the kernel gives: CPU, memory, I/O.
    pub pressure: [bool; 3],
    /// Whether the machine has a battery.
    pub battery: bool,
    /// Whether it has an NVMe drive, whose health the snapshot reports.
    pub ssd: bool,
}

impl Devices {
    /// Whether any power figure exists (a GPU's or the CPU's).
    pub fn has_power(&self) -> bool {
        self.cpu_power || self.gpus.iter().any(|g| g.power)
    }

    pub fn has_pressure(&self) -> bool {
        self.pressure.iter().any(|p| *p)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GpuInfo {
    pub id: String,
    pub name: String,
    /// Its own memory, bytes; `None` when it shares the machine's (Apple
    /// Silicon, integrated graphics).
    pub vram_total: Option<u64>,
    /// Whether it reports its power draw.
    pub power: bool,
}

/// A temperature sensor or a fan.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorInfo {
    pub id: String,
    pub label: String,
    /// The sensor's own limit, °C, when the kernel or firmware gives one
    /// (hwmon `temp*_crit`, else `temp*_max`).
    pub max: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeInfo {
    pub mount: String,
    pub fs: String,
    /// One of the folders iii works in lies on it.
    pub work: bool,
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
    /// Watts drawn now.
    pub power: Option<f32>,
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
    /// Percent of each logical CPU busy since the previous reading.
    pub cores: Vec<f32>,
    /// °C of each sensor of [`Devices::temps`].
    pub temps: Vec<f32>,
    /// RPM of each fan of [`Devices::fans`].
    pub fans: Vec<f32>,
    pub gpus: Vec<GpuNow>,
    pub disks: Vec<DiskIo>,
    pub nets: Vec<NetIo>,
    pub volumes: Vec<Option<Space>>,
    /// The CPU package's cumulative energy, µJ (RAPL), and where it wraps.
    pub cpu_energy: Option<(u64, u64)>,
    /// Cumulative µs some task stalled on CPU, memory and I/O (PSI
    /// `some total=`). On macOS memory is a level instead: see
    /// [`PressureNow`].
    pub pressure: [PressureNow; 3],
    /// Percent charged.
    pub battery: f32,
}

/// One stall figure as a reader gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum PressureNow {
    #[default]
    Unknown,
    /// A cumulative count of µs stalled (Linux PSI): the percent is its
    /// rate over the time between two readings.
    Stalled(u64),
    /// A percent already (macOS's memory pressure level, mapped).
    Percent(f32),
}

impl Reading {
    /// The CPU's temperature, °C: the first sensor when it is the CPU's.
    pub fn cpu_temp(&self, devices: &Devices) -> f32 {
        if devices.cpu_temp {
            self.temps.first().copied().unwrap_or(f32::NAN)
        } else {
            f32::NAN
        }
    }
}

impl Reading {
    /// An empty reading sized for `devices`.
    pub fn sized(devices: &Devices) -> Self {
        Self {
            cpu: f32::NAN,
            memory: None,
            load: [f32::NAN; 3],
            cores: vec![f32::NAN; devices.cores.len()],
            temps: vec![f32::NAN; devices.temps.len()],
            fans: vec![f32::NAN; devices.fans.len()],
            gpus: vec![GpuNow::default(); devices.gpus.len()],
            disks: vec![DiskIo::default(); devices.disks.len()],
            nets: vec![NetIo::default(); devices.nets.len()],
            volumes: vec![None; devices.volumes.len()],
            cpu_energy: None,
            pressure: [PressureNow::Unknown; 3],
            battery: f32::NAN,
        }
    }
}

/// What only the snapshot reads: the host, the CPU's model and clock, and
/// every temperature sensor, fan and battery, read now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub host: HostInfo,
    pub cpu_model: String,
    pub threads: u32,
    /// The fastest core now, MHz.
    pub mhz: Option<u32>,
    pub temps: Vec<TempInfo>,
    pub fans: Vec<FanInfo>,
    pub battery: Option<BatteryInfo>,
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
    /// The sensor's limit, °C.
    pub max: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FanInfo {
    pub id: String,
    pub label: String,
    pub rpm: f32,
}

/// The battery now.
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryInfo {
    pub pct: f32,
    /// `charging`, `discharging`, `full` or `unknown`.
    pub state: &'static str,
    /// Seconds to full while charging, to empty while discharging.
    pub time_s: Option<u64>,
    /// Full capacity now over the design capacity, percent.
    pub health_pct: Option<f32>,
    pub cycles: Option<u32>,
}

/// An NVMe drive's health, read at most once an hour.
#[derive(Debug, Clone, PartialEq)]
pub struct SsdInfo {
    /// The controller (`nvme0`; `disk0` on macOS).
    pub id: String,
    pub model: String,
    /// °C, from the health log or the controller's sensor.
    pub c: Option<f32>,
    pub health: Result<SsdHealth, SsdError>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SsdHealth {
    /// The drive's estimate of its life used, percent (may pass 100).
    pub wear_pct: u8,
    pub written_bytes: u64,
    /// Media and data integrity errors.
    pub errors: u64,
    pub power_on_h: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SsdError {
    /// The health log needs privileges the worker lacks (root on Linux).
    Permission,
    /// The drive or the platform gives no health log.
    Unsupported,
}

impl SsdError {
    pub fn as_str(self) -> &'static str {
        match self {
            SsdError::Permission => "permission",
            SsdError::Unsupported => "unsupported",
        }
    }
}

/// An NVMe SMART / Health Information log page (log 0x02, 512 bytes): the
/// fields the snapshot reports, `None` when the page is too short.
pub fn parse_smart_log(page: &[u8]) -> Option<(SsdHealth, Option<f32>)> {
    if page.len() < 192 {
        return None;
    }
    // 128-bit little-endian counters; the high half is zero for any drive
    // that exists, and saturates otherwise.
    let u128_at = |at: usize| -> u64 {
        let mut b = [0u8; 16];
        b.copy_from_slice(&page[at..at + 16]);
        u64::try_from(u128::from_le_bytes(b)).unwrap_or(u64::MAX)
    };
    let kelvin = u16::from_le_bytes([page[1], page[2]]);
    let c = (kelvin > 0).then(|| f32::from(kelvin) - 273.15);
    Some((
        SsdHealth {
            wear_pct: page[5],
            // Data units are thousands of 512-byte blocks.
            written_bytes: u128_at(48).saturating_mul(512_000),
            errors: u128_at(160),
            power_on_h: u128_at(128),
        },
        c.filter(|c| *c > -40.0 && *c < 125.0),
    ))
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

/// Watts between two readings of an energy counter (µJ, and where it
/// wraps) `secs` apart; one that went down wrapped at its range (0:
/// unknown, then no figure this time).
pub fn watts(prev: Option<(u64, u64)>, cur: Option<(u64, u64)>, secs: f64) -> f64 {
    let (Some((p, _)), Some((c, range))) = (prev, cur) else {
        return f64::NAN;
    };
    if secs <= 0.0 {
        return f64::NAN;
    }
    let uj = if c >= p {
        c - p
    } else if range > p {
        range - p + c
    } else {
        return f64::NAN;
    };
    uj as f64 / 1_000_000.0 / secs
}

/// Percent of `secs` some task stalled, from two cumulative µs counts (a
/// count that went down: none this time), or a percent the reader already
/// had.
pub fn stalled(prev: PressureNow, cur: PressureNow, secs: f64) -> f64 {
    match (prev, cur) {
        (PressureNow::Stalled(p), PressureNow::Stalled(c)) if c >= p && secs > 0.0 => {
            ((c - p) as f64 / (secs * 1_000_000.0) * 100.0).min(100.0)
        }
        (_, PressureNow::Percent(v)) => f64::from(v),
        _ => f64::NAN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watts_are_microjoules_over_the_time_between() {
        assert_eq!(
            watts(Some((1_000_000, 0)), Some((43_000_000, 0)), 1.0),
            42.0
        );
        // Wrapped at its range.
        let range = 262_143_328_850;
        assert_eq!(
            watts(
                Some((range - 10_000_000, range)),
                Some((10_000_000, range)),
                2.0
            ),
            10.0
        );
        assert!(watts(Some((5, 0)), Some((1, 0)), 1.0).is_nan());
        assert!(watts(None, Some((1, 0)), 1.0).is_nan());
    }

    #[test]
    fn stalls_are_the_share_of_the_time_between() {
        let (a, b) = (
            PressureNow::Stalled(1_000_000),
            PressureNow::Stalled(1_250_000),
        );
        assert_eq!(stalled(a, b, 1.0), 25.0);
        assert_eq!(stalled(a, b, 0.5), 50.0);
        assert!(stalled(b, a, 1.0).is_nan());
        assert!(stalled(PressureNow::Unknown, b, 1.0).is_nan());
        assert_eq!(
            stalled(PressureNow::Unknown, PressureNow::Percent(50.0), 1.0),
            50.0
        );
    }

    #[test]
    fn a_smart_log_reads_wear_writes_errors_hours_and_temperature() {
        let mut page = [0u8; 512];
        page[1..3].copy_from_slice(&318u16.to_le_bytes()); // 44.85 °C
        page[5] = 3;
        page[48..56].copy_from_slice(&100_000u64.to_le_bytes());
        page[128..136].copy_from_slice(&1_234u64.to_le_bytes());
        page[160..168].copy_from_slice(&2u64.to_le_bytes());
        let (health, c) = parse_smart_log(&page).unwrap();
        assert_eq!(health.wear_pct, 3);
        assert_eq!(health.written_bytes, 51_200_000_000);
        assert_eq!(health.power_on_h, 1_234);
        assert_eq!(health.errors, 2);
        assert!((c.unwrap() - 44.85).abs() < 0.01);
        assert!(parse_smart_log(&page[..100]).is_none());
        page[1] = 0;
        page[2] = 0;
        assert_eq!(parse_smart_log(&page).unwrap().1, None);
    }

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
