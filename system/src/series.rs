//! The series a sample carries, laid out once per discovery, and their
//! values from a reading and its rates.
//!
//! | Key | Unit | What |
//! |---|---|---|
//! | `cpu` | % | all cores busy |
//! | `ram`, `swap` | % | used of total |
//! | `load` | — | 1-minute load average |
//! | `temp` | °C | the CPU sensor |
//! | `gpu`, `vram` | % | the first GPU; `gpu:<id>`, `vram:<id>` for each |
//! | `disk.read`, `disk.write` | B/s | all disks; `disk.read:<id>` for each |
//! | `space` | % | `/`; `space:<mount>` for each volume |
//! | `net.rx`, `net.tx` | B/s | all interfaces; `net.rx:<id>` for each |

use crate::reading::{Devices, Reading};

/// Where a series' value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Cpu,
    Ram,
    Swap,
    Load,
    Temp,
    Gpu(usize),
    Vram(usize),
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
    } else if key.starts_with("disk.") || key.starts_with("net.") {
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
}

impl Rates {
    pub fn sized(devices: &Devices) -> Self {
        Self {
            disks: vec![(f64::NAN, f64::NAN); devices.disks.len()],
            disk_busy: vec![f64::NAN; devices.disks.len()],
            nets: vec![(f64::NAN, f64::NAN); devices.nets.len()],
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
        add("ram".into(), Source::Ram);
        add("swap".into(), Source::Swap);
        add("load".into(), Source::Load);
        if devices.cpu_temp {
            add("temp".into(), Source::Temp);
        }
        if !devices.gpus.is_empty() {
            add("gpu".into(), Source::Gpu(0));
            add("vram".into(), Source::Vram(0));
            for (i, gpu) in devices.gpus.iter().enumerate() {
                add(format!("gpu:{}", gpu.id), Source::Gpu(i));
                add(format!("vram:{}", gpu.id), Source::Vram(i));
            }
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
        Source::Ram => r.memory.map_or(f32::NAN, |m| {
            percent(m.total.saturating_sub(m.available), m.total)
        }),
        Source::Swap => r.memory.map_or(f32::NAN, |m| {
            percent(m.swap_total.saturating_sub(m.swap_free), m.swap_total)
        }),
        Source::Load => r.load[0],
        Source::Temp => r.cpu_temp,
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
    use crate::reading::{GpuInfo, GpuNow, Memory, Space, VolumeInfo};

    fn devices() -> Devices {
        Devices {
            gpus: vec![
                GpuInfo {
                    id: "card1".into(),
                    name: "AMD Radeon RX 9070".into(),
                },
                GpuInfo {
                    id: "card2".into(),
                    name: "AMD Radeon Graphics".into(),
                },
            ],
            disks: vec!["nvme0n1".into()],
            nets: vec!["enp8s0".into(), "wlp9s0".into()],
            net_virtual: vec!["docker0".into()],
            volumes: vec![
                VolumeInfo {
                    mount: "/".into(),
                    fs: "ext4".into(),
                },
                VolumeInfo {
                    mount: "/boot/efi".into(),
                    fs: "vfat".into(),
                },
            ],
            cpu_temp: true,
        }
    }

    #[test]
    fn the_layout_names_every_series_of_the_spec() {
        let layout = Layout::new(&devices());
        assert_eq!(
            layout.keys,
            [
                "cpu",
                "ram",
                "swap",
                "load",
                "temp",
                "gpu",
                "vram",
                "gpu:card1",
                "vram:card1",
                "gpu:card2",
                "vram:card2",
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
        reading.cpu_temp = 61.5;
        reading.gpus[0] = GpuNow {
            busy: Some(3.0),
            vram_used: Some(4),
            vram_total: Some(16),
        };
        reading.volumes[0] = Some(Space {
            total: 100,
            used: 50,
            avail: 50,
        });
        let mut rates = Rates::sized(&devices);
        rates.disks[0] = (100.0, 200.0);
        rates.nets[0] = (10.0, 20.0);
        // wlp9s0 vanished this time: the totals count what is known.
        let mut out = vec![0.0; layout.len()];
        layout.values(&reading, &rates, &mut out);
        let get = |k: &str| out[layout.keys.iter().position(|x| x == k).unwrap()];
        assert_eq!(get("cpu"), 24.1);
        assert_eq!(get("ram"), 75.0);
        assert!(get("swap").is_nan(), "no swap: no percent");
        assert_eq!(get("load"), 0.28);
        assert_eq!(get("temp"), 61.5);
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
    }
}
