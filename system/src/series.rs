//! The series a sample carries, laid out once per discovery, and their
//! values from a reading and its rates.
//!
//! | Key | Unit | What |
//! |---|---|---|
//! | `cpu` | % | all cores busy; `cpu:<n>` each logical CPU |
//! | `ram`, `swap` | % | used of total |
//! | `load` | — | 1-minute load average |
//! | `temp` | °C | the CPU sensor; `temp:<id>` every sensor |
//! | `gpu`, `vram` | % | the first GPU; `gpu:<id>`, `vram:<id>` for each |
//! | `power.gpu` | W | every GPU together; `power.gpu:<id>` for each |
//! | `power.cpu` | W | the CPU package (RAPL) |
//! | `fan:<id>` | RPM | each fan |
//! | `psi.cpu`, `psi.mem`, `psi.io` | % | of the time some task stalled |
//! | `battery` | % | charged |
//! | `disk.read`, `disk.write` | B/s | all disks; `disk.read:<id>` for each |
//! | `space` | % | `/`; `space:<mount>` for each volume |
//! | `net.rx`, `net.tx` | B/s | all interfaces; `net.rx:<id>` for each |

use crate::reading::{Devices, Reading};

/// The pressure series, in the order of [`Reading::pressure`].
pub const PRESSURE_KEYS: [&str; 3] = ["psi.cpu", "psi.mem", "psi.io"];

/// Where a series' value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Cpu,
    Core(usize),
    Ram,
    Swap,
    Load,
    /// A sensor of [`Devices::temps`] (`temp` is the first, the CPU's).
    Temp(usize),
    Fan(usize),
    Gpu(usize),
    Vram(usize),
    /// `None`: the sum of every GPU that says.
    GpuPower(Option<usize>),
    CpuPower,
    Pressure(usize),
    Battery,
    /// `None`: the sum of every disk.
    DiskRead(Option<usize>),
    DiskWrite(Option<usize>),
    Space(usize),
    NetRx(Option<usize>),
    NetTx(Option<usize>),
}

/// Decimals a series keeps on the wire: tenths for percents and degrees,
/// hundredths for the load, whole bytes for rates.
pub fn decimals(key: &str) -> i32 {
    if key == "load" {
        2
    } else if key.starts_with("disk.")
        || key.starts_with("net.")
        || key.starts_with("fan:")
        || key == "battery"
    {
        0
    } else {
        1
    }
}

/// Rates of one sample, aligned with [`Devices`]; `NaN` when unknown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rates {
    /// `(read, write)` bytes a second.
    pub disks: Vec<(f64, f64)>,
    /// Percent of the time with I/O in flight.
    pub disk_busy: Vec<f64>,
    /// `(rx, tx)` bytes a second.
    pub nets: Vec<(f64, f64)>,
    /// Watts of the CPU package.
    pub cpu_power: f64,
    /// Percent of the time some task stalled on CPU, memory, I/O.
    pub pressure: [f64; 3],
}

impl Rates {
    pub fn sized(devices: &Devices) -> Self {
        Self {
            disks: vec![(f64::NAN, f64::NAN); devices.disks.len()],
            disk_busy: vec![f64::NAN; devices.disks.len()],
            nets: vec![(f64::NAN, f64::NAN); devices.nets.len()],
            cpu_power: f64::NAN,
            pressure: [f64::NAN; 3],
        }
    }
}

/// The series of the devices found, in a fixed order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub keys: Vec<String>,
    pub sources: Vec<Source>,
}

impl Layout {
    pub fn new(devices: &Devices) -> Self {
        let mut layout = Layout::default();
        let mut add = |key: String, source: Source| {
            layout.keys.push(key);
            layout.sources.push(source);
        };
        add("cpu".into(), Source::Cpu);
        for (i, n) in devices.cores.iter().enumerate() {
            add(format!("cpu:{n}"), Source::Core(i));
        }
        add("ram".into(), Source::Ram);
        add("swap".into(), Source::Swap);
        add("load".into(), Source::Load);
        if devices.cpu_temp {
            add("temp".into(), Source::Temp(0));
        }
        for (i, sensor) in devices.temps.iter().enumerate() {
            add(format!("temp:{}", sensor.id), Source::Temp(i));
        }
        if !devices.gpus.is_empty() {
            add("gpu".into(), Source::Gpu(0));
            add("vram".into(), Source::Vram(0));
            for (i, gpu) in devices.gpus.iter().enumerate() {
                add(format!("gpu:{}", gpu.id), Source::Gpu(i));
                add(format!("vram:{}", gpu.id), Source::Vram(i));
            }
            if devices.gpus.iter().any(|g| g.power) {
                add("power.gpu".into(), Source::GpuPower(None));
            }
            for (i, gpu) in devices.gpus.iter().enumerate() {
                if gpu.power {
                    add(format!("power.gpu:{}", gpu.id), Source::GpuPower(Some(i)));
                }
            }
        }
        if devices.cpu_power {
            add("power.cpu".into(), Source::CpuPower);
        }
        for (i, fan) in devices.fans.iter().enumerate() {
            add(format!("fan:{}", fan.id), Source::Fan(i));
        }
        for (k, key) in PRESSURE_KEYS.iter().enumerate() {
            if devices.pressure[k] {
                add((*key).into(), Source::Pressure(k));
            }
        }
        if devices.battery {
            add("battery".into(), Source::Battery);
        }
        if !devices.disks.is_empty() {
            add("disk.read".into(), Source::DiskRead(None));
            add("disk.write".into(), Source::DiskWrite(None));
            for (i, disk) in devices.disks.iter().enumerate() {
                add(format!("disk.read:{disk}"), Source::DiskRead(Some(i)));
                add(format!("disk.write:{disk}"), Source::DiskWrite(Some(i)));
            }
        }
        if let Some(root) = devices.volumes.iter().position(|v| v.mount == "/") {
            add("space".into(), Source::Space(root));
        }
        for (i, volume) in devices.volumes.iter().enumerate() {
            add(format!("space:{}", volume.mount), Source::Space(i));
        }
        if !devices.nets.is_empty() {
            add("net.rx".into(), Source::NetRx(None));
            add("net.tx".into(), Source::NetTx(None));
            for (i, net) in devices.nets.iter().enumerate() {
                add(format!("net.rx:{net}"), Source::NetRx(Some(i)));
                add(format!("net.tx:{net}"), Source::NetTx(Some(i)));
            }
        }
        layout
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Each series' value into `out` (same length as the layout).
    pub fn values(&self, reading: &Reading, rates: &Rates, out: &mut [f32]) {
        for (slot, source) in out.iter_mut().zip(&self.sources) {
            *slot = value(*source, reading, rates);
        }
    }
}

fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        f32::NAN
    } else {
        (part as f64 / whole as f64 * 100.0) as f32
    }
}

/// The sum of the finite rates picked by `pick`, `NaN` when none is.
fn total(rates: &[(f64, f64)], pick: impl Fn(&(f64, f64)) -> f64) -> f32 {
    let mut sum = 0.0;
    let mut any = false;
    for r in rates {
        let v = pick(r);
        if v.is_finite() {
            sum += v;
            any = true;
        }
    }
    if any { sum as f32 } else { f32::NAN }
}

fn at<T: Copy>(list: &[T], i: usize) -> Option<T> {
    list.get(i).copied()
}

pub fn value(source: Source, r: &Reading, rates: &Rates) -> f32 {
    match source {
        Source::Cpu => r.cpu,
        Source::Core(i) => at(&r.cores, i).unwrap_or(f32::NAN),
        Source::Temp(i) => at(&r.temps, i).unwrap_or(f32::NAN),
        Source::Fan(i) => at(&r.fans, i).unwrap_or(f32::NAN),
        Source::GpuPower(None) => {
            let mut watts = r.gpus.iter().filter_map(|g| g.power).peekable();
            if watts.peek().is_some() {
                watts.sum()
            } else {
                f32::NAN
            }
        }
        Source::GpuPower(Some(i)) => at(&r.gpus, i).and_then(|g| g.power).unwrap_or(f32::NAN),
        Source::CpuPower => rates.cpu_power as f32,
        Source::Pressure(k) => rates.pressure[k] as f32,
        Source::Battery => r.battery,
        Source::Ram => r.memory.map_or(f32::NAN, |m| {
            percent(m.total.saturating_sub(m.available), m.total)
        }),
        Source::Swap => r.memory.map_or(f32::NAN, |m| {
            percent(m.swap_total.saturating_sub(m.swap_free), m.swap_total)
        }),
        Source::Load => r.load[0],
        Source::Gpu(i) => at(&r.gpus, i).and_then(|g| g.busy).unwrap_or(f32::NAN),
        Source::Vram(i) => at(&r.gpus, i)
            .and_then(|g| Some(percent(g.vram_used?, g.vram_total?)))
            .unwrap_or(f32::NAN),
        Source::DiskRead(None) => total(&rates.disks, |d| d.0),
        Source::DiskWrite(None) => total(&rates.disks, |d| d.1),
        Source::DiskRead(Some(i)) => at(&rates.disks, i).map_or(f32::NAN, |d| d.0 as f32),
        Source::DiskWrite(Some(i)) => at(&rates.disks, i).map_or(f32::NAN, |d| d.1 as f32),
        Source::Space(i) => r
            .volumes
            .get(i)
            .copied()
            .flatten()
            .map_or(f32::NAN, |s| s.percent()),
        Source::NetRx(None) => total(&rates.nets, |n| n.0),
        Source::NetTx(None) => total(&rates.nets, |n| n.1),
        Source::NetRx(Some(i)) => at(&rates.nets, i).map_or(f32::NAN, |n| n.0 as f32),
        Source::NetTx(Some(i)) => at(&rates.nets, i).map_or(f32::NAN, |n| n.1 as f32),
    }
}

/// `v` rounded to `decimals`, as JSON carries it; `None` for `NaN`.
pub fn rounded(v: f32, decimals: i32) -> Option<f64> {
    if !v.is_finite() {
        return None;
    }
    let scale = 10f64.powi(decimals);
    Some((f64::from(v) * scale).round() / scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::{GpuInfo, GpuNow, Memory, PressureNow, SensorInfo, Space, VolumeInfo};

    fn sensor(id: &str) -> SensorInfo {
        SensorInfo {
            id: id.into(),
            label: id.into(),
            max: None,
        }
    }

    fn devices() -> Devices {
        Devices {
            gpus: vec![
                GpuInfo {
                    id: "card1".into(),
                    name: "AMD Radeon RX 9070".into(),
                    vram_total: Some(16),
                    power: true,
                },
                GpuInfo {
                    id: "card2".into(),
                    name: "AMD Radeon Graphics".into(),
                    vram_total: Some(2),
                    power: true,
                },
            ],
            disks: vec!["nvme0n1".into()],
            nets: vec!["enp8s0".into(), "wlp9s0".into()],
            net_virtual: vec!["docker0".into()],
            volumes: vec![
                VolumeInfo {
                    mount: "/".into(),
                    fs: "ext4".into(),
                    work: false,
                },
                VolumeInfo {
                    mount: "/boot/efi".into(),
                    fs: "vfat".into(),
                    work: false,
                },
            ],
            cpu_temp: true,
            cores: vec![0, 1],
            temps: vec![sensor("cpu"), sensor("nvme0")],
            fans: vec![sensor("gpu:card1")],
            cpu_power: true,
            pressure: [true, true, false],
            battery: true,
            ssd: true,
        }
    }

    #[test]
    fn the_layout_names_every_series_of_the_spec() {
        let layout = Layout::new(&devices());
        assert_eq!(
            layout.keys,
            [
                "cpu",
                "cpu:0",
                "cpu:1",
                "ram",
                "swap",
                "load",
                "temp",
                "temp:cpu",
                "temp:nvme0",
                "gpu",
                "vram",
                "gpu:card1",
                "vram:card1",
                "gpu:card2",
                "vram:card2",
                "power.gpu",
                "power.gpu:card1",
                "power.gpu:card2",
                "power.cpu",
                "fan:gpu:card1",
                "psi.cpu",
                "psi.mem",
                "battery",
                "disk.read",
                "disk.write",
                "disk.read:nvme0n1",
                "disk.write:nvme0n1",
                "space",
                "space:/",
                "space:/boot/efi",
                "net.rx",
                "net.tx",
                "net.rx:enp8s0",
                "net.tx:enp8s0",
                "net.rx:wlp9s0",
                "net.tx:wlp9s0",
            ]
        );
        let bare = Layout::new(&Devices::default());
        assert_eq!(bare.keys, ["cpu", "ram", "swap", "load"]);
    }

    #[test]
    fn values_come_from_the_reading_and_the_rates() {
        let devices = devices();
        let layout = Layout::new(&devices);
        let mut reading = Reading::sized(&devices);
        reading.cpu = 24.1;
        reading.memory = Some(Memory {
            total: 1000,
            available: 250,
            swap_total: 0,
            swap_free: 0,
        });
        reading.load = [0.28, 2.08, 4.02];
        reading.temps = vec![61.5, 40.0];
        reading.cores = vec![10.0, f32::NAN];
        reading.fans = vec![1200.0];
        reading.battery = 87.0;
        reading.pressure[0] = PressureNow::Stalled(5);
        reading.gpus[0] = GpuNow {
            busy: Some(3.0),
            vram_used: Some(4),
            vram_total: Some(16),
            power: Some(15.5),
        };
        reading.gpus[1] = GpuNow {
            power: Some(0.5),
            ..GpuNow::default()
        };
        reading.volumes[0] = Some(Space {
            total: 100,
            used: 50,
            avail: 50,
        });
        let mut rates = Rates::sized(&devices);
        rates.disks[0] = (100.0, 200.0);
        rates.nets[0] = (10.0, 20.0);
        rates.cpu_power = 42.0;
        rates.pressure = [1.5, 0.0, f64::NAN];
        // wlp9s0 vanished this time: the totals count what is known.
        let mut out = vec![0.0; layout.len()];
        layout.values(&reading, &rates, &mut out);
        let get = |k: &str| out[layout.keys.iter().position(|x| x == k).unwrap()];
        assert_eq!(get("cpu"), 24.1);
        assert_eq!(get("ram"), 75.0);
        assert!(get("swap").is_nan(), "no swap: no percent");
        assert_eq!(get("load"), 0.28);
        assert_eq!(get("temp"), 61.5);
        assert_eq!(get("temp:cpu"), 61.5);
        assert_eq!(get("temp:nvme0"), 40.0);
        assert_eq!(get("cpu:0"), 10.0);
        assert!(get("cpu:1").is_nan());
        assert_eq!(get("fan:gpu:card1"), 1200.0);
        assert_eq!(get("battery"), 87.0);
        // Every GPU's together; each its own.
        assert_eq!(get("power.gpu"), 16.0);
        assert_eq!(get("power.gpu:card1"), 15.5);
        assert_eq!(get("power.gpu:card2"), 0.5);
        assert_eq!(get("power.cpu"), 42.0);
        assert_eq!(get("psi.cpu"), 1.5);
        assert_eq!(get("psi.mem"), 0.0);
        assert_eq!(get("gpu"), 3.0);
        assert_eq!(get("vram"), 25.0);
        assert!(get("gpu:card2").is_nan());
        assert_eq!(get("disk.read"), 100.0);
        assert_eq!(get("disk.write:nvme0n1"), 200.0);
        assert_eq!(get("space"), 50.0);
        assert!(get("space:/boot/efi").is_nan());
        assert_eq!(get("net.rx"), 10.0);
        assert_eq!(get("net.tx"), 20.0);
        assert!(get("net.rx:wlp9s0").is_nan());
    }

    #[test]
    fn rounding_keeps_what_the_unit_needs() {
        assert_eq!(rounded(24.123, 1), Some(24.1));
        assert_eq!(rounded(0.284, 2), Some(0.28));
        assert_eq!(rounded(81_920.4, 0), Some(81_920.0));
        assert_eq!(rounded(f32::NAN, 1), None);
        assert_eq!(decimals("net.rx:enp8s0"), 0);
        assert_eq!(decimals("load"), 2);
        assert_eq!(decimals("space:/"), 1);
        assert_eq!(decimals("fan:gpu:card1"), 0);
        assert_eq!(decimals("battery"), 0);
        assert_eq!(decimals("power.gpu"), 1);
        assert_eq!(decimals("psi.io"), 1);
    }
}
