//! The macOS readers. `sysinfo` (already in every worker's graph) reads the
//! CPU, each core, memory and temperature sensors; `getloadavg` the load;
//! one `sysctl` the interfaces' counters and another the memory pressure
//! level; IOKit the GPU (`IOAccelerator`'s `PerformanceStatistics`), the
//! disks (`IOBlockStorageDriver`'s `Statistics`), the battery
//! (`AppleSmartBattery`) and the NVMe health log (the `NVMeSMARTLib`
//! plug-in), each device's service held from one discovery to the next;
//! `getmntinfo` and `statfs` the volumes. No subprocess.
//!
//! No fan speeds, power figures or CPU and I/O stall figures: macOS gives
//! none of them without privileges or private frameworks.

mod battery;
mod iokit;
mod net;
pub mod procs;
mod smart;

use std::ffi::CStr;
use std::time::{Duration, Instant};

use sysinfo::{Components, CpuRefreshKind, System};

use self::iokit::{Io, Key};
use crate::config::Config;
use crate::model::{human_bytes, link_speed};
use crate::reading::{
    Details, Devices, DiskIo, GpuInfo, GpuNow, HostInfo, Memory, NetIo, PressureNow, Reading,
    SensorInfo, SsdInfo, TempInfo, VolumeInfo,
};
use crate::unix::{Statvfs, loadavg};

/// How often the slow sensors are read: the temperatures other than the
/// CPU's and the battery. Between two reads their series repeat the last.
pub const SLOW_EVERY: Duration = Duration::from_millis(4_500);

/// How long the NVMe health log is kept.
pub const SSD_EVERY: Duration = Duration::from_secs(3_600);

/// The registry keys the readers look up, made once.
struct Keys {
    perf: Key,
    device_util: Key,
    in_use: Key,
    vram_used: Key,
    vram_total_mb: Key,
    model: Key,
    cores: Key,
    statistics: Key,
    bytes_read: Key,
    bytes_written: Key,
    bsd_name: Key,
    protocol: Key,
    interconnect: Key,
    characteristics: Key,
    product: Key,
    size: Key,
}

impl Keys {
    fn new() -> Self {
        Self {
            perf: Key::new("PerformanceStatistics"),
            device_util: Key::new("Device Utilization %"),
            in_use: Key::new("In use system memory"),
            vram_used: Key::new("vramUsedBytes"),
            vram_total_mb: Key::new("VRAM,totalMB"),
            model: Key::new("model"),
            cores: Key::new("gpu-core-count"),
            statistics: Key::new("Statistics"),
            bytes_read: Key::new("Bytes (Read)"),
            bytes_written: Key::new("Bytes (Write)"),
            bsd_name: Key::new("BSD Name"),
            protocol: Key::new("Protocol Characteristics"),
            interconnect: Key::new("Physical Interconnect"),
            characteristics: Key::new("Device Characteristics"),
            product: Key::new("Product Name"),
            size: Key::new("Size"),
        }
    }
}

struct Gpu {
    service: Io,
    /// Its own memory (a discrete GPU), or `None` when it shares the
    /// machine's (Apple Silicon, Intel graphics).
    vram: Option<u64>,
}

struct Volume {
    mount: String,
    fs: String,
    stat: Option<Statvfs>,
}

/// A group of temperature sensors read as one (`temp:<id>`): their mean.
struct TempGroup {
    info: SensorInfo,
    /// Indexes into `components` of the sensors read for it (a few, spread
    /// over the group: see [`SENSORS_READ`]).
    sensors: Vec<usize>,
}

/// Every macOS reader, with the services of the devices found at discovery.
pub struct Probe {
    sys: System,
    interfaces: net::Interfaces,
    components: Components,
    keys: Keys,
    /// The sensor groups, the CPU's first when there is one: its clusters'
    /// sensors, or on chips with none in reach (M3 and later) the power
    /// manager's die sensors.
    temps: Vec<TempGroup>,
    cpu_temp: bool,
    cpu_primed: bool,
    battery: Option<battery::Battery>,
    pressure: bool,
    /// The slow sensors' last values, and when they were read.
    held_temps: Vec<f32>,
    held_battery: f32,
    slow_at: Option<Instant>,
    ssd: Option<(Instant, Vec<SsdInfo>)>,
    gpus: Vec<Gpu>,
    disks: Vec<Io>,
    disk_names: Vec<String>,
    nets: Vec<String>,
    volumes: Vec<Volume>,
}

impl Probe {
    pub fn new() -> Self {
        Self {
            sys: System::new(),
            interfaces: net::Interfaces::default(),
            components: Components::new(),
            keys: Keys::new(),
            temps: Vec::new(),
            cpu_temp: false,
            cpu_primed: false,
            battery: None,
            pressure: false,
            held_temps: Vec::new(),
            held_battery: f32::NAN,
            slow_at: None,
            ssd: None,
            gpus: Vec::new(),
            disks: Vec::new(),
            disk_names: Vec::new(),
            nets: Vec::new(),
            volumes: Vec::new(),
        }
    }

    /// Finds the devices again: CPUs, sensors, GPUs, disks, interfaces,
    /// volumes, and whether the battery and memory pressure read.
    pub fn discover(&mut self, config: &Config) -> Devices {
        if self.sys.cpus().is_empty() {
            self.sys.refresh_cpu_list(CpuRefreshKind::nothing());
        }
        let cores: Vec<u32> = (0..self.sys.cpus().len() as u32).collect();
        self.discover_temps();
        self.held_temps = vec![f32::NAN; self.temps.len()];
        self.battery = battery::Battery::find();
        self.held_battery = f32::NAN;
        self.slow_at = None;
        self.pressure = pressure_level().is_some();

        let mut gpus: Vec<(GpuInfo, Gpu)> = Io::services(c"IOAccelerator")
            .into_iter()
            .map(|service| {
                let model = service
                    .search(&self.keys.model, true)
                    .and_then(|m| m.value().string())
                    .unwrap_or_else(|| "GPU".into());
                let cores = service
                    .property(&self.keys.cores)
                    .and_then(|c| c.value().i64());
                let name = match cores {
                    Some(n) => format!("{model} ({n}-core GPU)"),
                    None => model,
                };
                let vram = service
                    .search(&self.keys.vram_total_mb, true)
                    .and_then(|v| v.value().u64())
                    .map(|mb| mb * 1024 * 1024);
                (
                    GpuInfo {
                        id: String::new(),
                        name,
                        vram_total: vram,
                        power: false,
                    },
                    Gpu { service, vram },
                )
            })
            .collect();
        // A discrete GPU (its own memory, the most of it) first.
        gpus.sort_by_key(|(_, g)| std::cmp::Reverse(g.vram.unwrap_or(0)));
        for (i, (info, _)) in gpus.iter_mut().enumerate() {
            info.id = format!("gpu{i}");
        }
        let (gpu_infos, gpus): (Vec<GpuInfo>, Vec<_>) = gpus.into_iter().unzip();
        self.gpus = gpus;
        // The SoC's GPU sensors are its integrated GPU's (`gpu:gpu0`).
        if let Some(soc) = gpu_infos.iter().find(|g| g.vram_total.is_none()) {
            for group in &mut self.temps {
                if group.info.id == "gpu" {
                    group.info.id = format!("gpu:{}", soc.id);
                }
            }
        }

        let mut disks = Vec::new();
        let mut disk_names = Vec::new();
        for driver in Io::services(c"IOBlockStorageDriver") {
            let Some(name) = driver
                .search(&self.keys.bsd_name, false)
                .and_then(|n| n.value().string())
            else {
                continue;
            };
            let interconnect = driver
                .search(&self.keys.protocol, true)
                .and_then(|p| p.get(&self.keys.interconnect).and_then(|v| v.string()));
            // Disk images (cryptexes, simulators, mounted .dmg files) sit on
            // a "Virtual Interface".
            let physical = interconnect.as_deref() != Some("Virtual Interface");
            if config.disks.admits(&name, physical) {
                disk_names.push(name);
                disks.push(driver);
            }
        }
        self.disks = disks;
        self.disk_names = disk_names.clone();

        self.interfaces.refresh();
        let mut nets = Vec::new();
        let mut net_virtual = Vec::new();
        for (name, _, _) in self.interfaces.each() {
            let name = String::from_utf8_lossy(name).into_owned();
            if nets.contains(&name) || net_virtual.contains(&name) {
                continue;
            }
            if config.net.admits(&name, is_hardware_port(&name)) {
                nets.push(name);
            } else {
                net_virtual.push(name);
            }
        }
        nets.sort_by_key(|a| natural(a));
        net_virtual.sort();
        self.nets = nets;

        self.volumes = mounts()
            .into_iter()
            .filter(|(mount, _)| config.volumes.admits(mount))
            .map(|(mount, fs)| Volume {
                stat: Statvfs::new(&mount),
                mount,
                fs,
            })
            .collect();

        Devices {
            gpus: gpu_infos,
            disks: disk_names,
            nets: self.nets.clone(),
            net_virtual,
            volumes: self
                .volumes
                .iter()
                .map(|v| VolumeInfo {
                    mount: v.mount.clone(),
                    fs: v.fs.clone(),
                })
                .collect(),
            cpu_temp: self.cpu_temp,
            cores,
            temps: self.temps.iter().map(|g| g.info.clone()).collect(),
            fans: Vec::new(),
            cpu_power: false,
            pressure: [false, self.pressure, false],
            battery: self.battery.is_some(),
            ssd: smart::any(),
        }
    }

    /// The sensor groups that read now, the CPU's first, each with a few of
    /// its sensors.
    fn discover_temps(&mut self) {
        self.components.refresh(true);
        let mut groups: Vec<(String, String, Vec<usize>, Option<f32>)> = Vec::new();
        for (i, c) in self.components.list().iter().enumerate() {
            if !c.temperature().is_some_and(plausible) {
                continue;
            }
            let (id, label) = sensor_group(c.label());
            let critical = c.critical().filter(|t| plausible(*t));
            match groups.iter_mut().find(|g| g.0 == id) {
                Some(g) => {
                    g.2.push(i);
                    g.3 = g.3.or(critical);
                }
                None => groups.push((id, label, vec![i], critical)),
            }
        }
        let cpu = ["cpu", "pmu-tdie"]
            .into_iter()
            .find_map(|id| groups.iter().position(|g| g.0 == id));
        if let Some(at) = cpu {
            let group = groups.remove(at);
            groups.insert(0, group);
        }
        self.cpu_temp = cpu.is_some();
        self.temps = groups
            .into_iter()
            .enumerate()
            .map(|(k, (id, label, all, max))| {
                let for_cpu = k == 0 && self.cpu_temp;
                let sensors = spread(
                    &all,
                    if for_cpu {
                        CPU_SENSORS_READ
                    } else {
                        SENSORS_READ
                    },
                );
                let label = if !for_cpu {
                    label
                } else if id == "cpu" {
                    format!("CPU (mean of {} sensors)", sensors.len())
                } else {
                    format!("CPU (SoC die, mean of {} sensors)", sensors.len())
                };
                TempGroup {
                    info: SensorInfo {
                        id: if for_cpu { "cpu".into() } else { id },
                        label,
                        max,
                    },
                    sensors,
                }
            })
            .collect();
    }

    /// The mean of group `k`'s sensors, read now.
    fn read_group(&mut self, k: usize) -> f32 {
        let Some(group) = self.temps.get(k) else {
            return f32::NAN;
        };
        let sensors = self.components.list_mut();
        let mut sum = 0f32;
        let mut n = 0u32;
        for &i in &group.sensors {
            if let Some(c) = sensors.get_mut(i) {
                c.refresh();
                if let Some(t) = c.temperature().filter(|t| plausible(*t)) {
                    sum += t;
                    n += 1;
                }
            }
        }
        if n > 0 { sum / n as f32 } else { f32::NAN }
    }

    /// One reading into `out`, which is sized for the last discovery.
    pub fn read(&mut self, out: &mut Reading) {
        self.sys.refresh_cpu_usage();
        let primed = self.cpu_primed;
        self.cpu_primed = true;
        out.cpu = if primed {
            self.sys.global_cpu_usage()
        } else {
            f32::NAN
        };
        let cpus = self.sys.cpus();
        for (i, slot) in out.cores.iter_mut().enumerate() {
            *slot = match cpus.get(i) {
                Some(c) if primed => c.cpu_usage(),
                _ => f32::NAN,
            };
        }
        self.sys.refresh_memory();
        let total = self.sys.total_memory();
        out.memory = (total > 0).then(|| Memory {
            total,
            // Not `available_memory()`: that counts every active page, so
            // memory in use, as available. This leaves what macOS can hand
            // out at once: free, file cache and purgeable.
            available: total.saturating_sub(self.sys.used_memory()),
            swap_total: self.sys.total_swap(),
            swap_free: self.sys.free_swap(),
        });
        out.load = loadavg();
        self.read_sensors(out);
        out.pressure[1] = if self.pressure {
            pressure_level().map_or(PressureNow::Unknown, PressureNow::Percent)
        } else {
            PressureNow::Unknown
        };

        let memsize = total;
        for (slot, gpu) in out.gpus.iter_mut().zip(&self.gpus) {
            *slot = read_gpu(&self.keys, gpu, memsize);
        }
        for (slot, driver) in out.disks.iter_mut().zip(&self.disks) {
            let stats = driver.property(&self.keys.statistics);
            let get = |key: &Key| {
                stats
                    .as_ref()
                    .and_then(|s| s.get(key))
                    .and_then(|v| v.u64())
            };
            *slot = DiskIo {
                read: get(&self.keys.bytes_read),
                write: get(&self.keys.bytes_written),
                // IOKit counts time per operation, not time with any in
                // flight: no busy figure.
                busy_ms: None,
            };
        }
        // An interface no longer listed reads as unknown.
        out.nets.iter_mut().for_each(|n| *n = NetIo::default());
        if self.interfaces.refresh() {
            for (name, rx, tx) in self.interfaces.each() {
                if let Some(i) = self.nets.iter().position(|n| n.as_bytes() == name) {
                    out.nets[i] = NetIo {
                        rx: Some(rx),
                        tx: Some(tx),
                    };
                }
            }
        }
        for (slot, volume) in out.volumes.iter_mut().zip(&self.volumes) {
            *slot = volume
                .stat
                .as_ref()
                .and_then(|s| s.space(volume.fs == "apfs"));
        }
    }

    /// The temperatures and battery into `out`: the CPU's sensors every
    /// time, the others every [`SLOW_EVERY`] (their last values between).
    fn read_sensors(&mut self, out: &mut Reading) {
        let slow = self.slow_at.is_none_or(|t| t.elapsed() >= SLOW_EVERY);
        let first_slow = usize::from(self.cpu_temp);
        if slow {
            self.slow_at = Some(Instant::now());
            for k in first_slow..self.held_temps.len() {
                self.held_temps[k] = self.read_group(k);
            }
            self.held_battery = self
                .battery
                .as_ref()
                .and_then(|b| b.read())
                .unwrap_or(f32::NAN);
        }
        if self.cpu_temp && !self.held_temps.is_empty() {
            self.held_temps[0] = self.read_group(0);
        }
        for (slot, held) in out.temps.iter_mut().zip(&self.held_temps) {
            *slot = *held;
        }
        out.battery = self.held_battery;
    }

    /// Each NVMe drive's health, read at most once an hour.
    pub fn ssd(&mut self) -> Vec<SsdInfo> {
        let fresh = self
            .ssd
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < SSD_EVERY);
        if !fresh {
            self.ssd = Some((Instant::now(), smart::read_all()));
        }
        self.ssd
            .as_ref()
            .map(|(_, l)| l.clone())
            .unwrap_or_default()
    }

    /// An interface for a person: `Wi-Fi`, `Thunderbolt`, `USB`, or
    /// `Ethernet` and its link speed when it has a link.
    pub fn net_detail(&self, id: &str) -> Option<String> {
        let bsd_name = &self.keys.bsd_name;
        let interface = Io::services(c"IONetworkInterface").into_iter().find(|s| {
            s.property(bsd_name)
                .and_then(|v| v.value().string())
                .is_some_and(|n| n == id)
        })?;
        // The driver a few levels up says what the port is.
        let mut entry = interface.parent();
        for _ in 0..5 {
            let Some(e) = entry else { break };
            let class = e.class();
            if class.contains("WLAN") || class.contains("80211") {
                return Some("Wi-Fi".into());
            }
            if class.contains("Thunderbolt") {
                return Some("Thunderbolt".into());
            }
            // A USB-C port acting as a USB device (to another Mac).
            if class.contains("USBDeviceNCM") {
                return Some("USB".into());
            }
            entry = e.parent();
        }
        let mut interfaces = net::Interfaces::default();
        interfaces.refresh();
        let speed = interfaces
            .baudrate(id.as_bytes())
            .filter(|b| *b >= 1_000_000);
        Some(match speed {
            Some(bps) => format!("Ethernet · {}", link_speed(bps / 1_000_000)),
            None => "Ethernet".into(),
        })
    }

    /// A disk for a person: its model and size.
    pub fn disk_detail(&self, id: &str) -> Option<String> {
        let i = self.disk_names.iter().position(|n| n == id)?;
        let driver = self.disks.get(i)?;
        let model = driver
            .search(&self.keys.characteristics, true)
            .and_then(|d| d.get(&self.keys.product).and_then(|v| v.string()))
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        let size = driver
            .search(&self.keys.size, false)
            .and_then(|v| v.value().u64())
            .filter(|s| *s > 0)
            .map(human_bytes);
        match (model, size) {
            (Some(m), Some(s)) => Some(format!("{m} · {s}")),
            (m, s) => m.or(s),
        }
    }

    /// What only the snapshot needs.
    pub fn details(&mut self) -> Details {
        self.sys.refresh_cpu_frequency();
        let temps = self.temperatures();
        let cpus = self.sys.cpus();
        let memsize = self.sys.total_memory();
        Details {
            host: HostInfo {
                name: System::host_name().unwrap_or_else(|| "localhost".into()),
                os: System::long_os_version()
                    .or_else(System::os_version)
                    .unwrap_or_else(|| "macOS".into()),
                kernel: System::kernel_version()
                    .map(|k| format!("Darwin {k}"))
                    .unwrap_or_default(),
                arch: std::env::consts::ARCH.to_string(),
                uptime_s: System::uptime(),
                virtualized: (sysctl_u32(c"kern.hv_vmm_present") == Some(1)).then(|| "vm".into()),
            },
            cpu_model: cpus
                .first()
                .map(|c| c.brand().trim().to_string())
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "CPU".into()),
            threads: cpus.len() as u32,
            mhz: cpus
                .iter()
                .map(|c| c.frequency())
                .max()
                .filter(|&f| f > 0)
                .map(|f| f as u32),
            // Apple Silicon's GPU sensors are its one GPU's.
            gpu_temps: (0..self.gpus.len())
                .map(|i| {
                    let id = format!("gpu:gpu{i}");
                    temps.iter().find(|t| t.id == id).map(|t| t.c)
                })
                .collect(),
            gpu_vram_total: self.gpus.iter().map(|g| g.vram.or(Some(memsize))).collect(),
            temps,
            fans: Vec::new(),
            battery: self.battery.as_ref().and_then(|b| b.details()),
        }
    }

    /// Every sensor group, read now: the same sensors the series read.
    fn temperatures(&mut self) -> Vec<TempInfo> {
        (0..self.temps.len())
            .filter_map(|k| {
                let c = self.read_group(k);
                let info = &self.temps[k].info;
                (!c.is_nan()).then(|| TempInfo {
                    id: info.id.clone(),
                    label: info.label.clone(),
                    c,
                    max: info.max,
                })
            })
            .collect()
    }
}

impl Default for Probe {
    fn default() -> Self {
        Self::new()
    }
}

/// How many of the CPU group's sensors a sample reads. Each read is a
/// round trip to the HID event system (Apple Silicon has 14 die sensors on
/// an M5 Pro): a few spread over the die cost a fraction and move together.
const CPU_SENSORS_READ: usize = 4;

/// How many of each other group's sensors are read (every
/// [`SLOW_EVERY`]).
const SENSORS_READ: usize = 2;

/// `kern.memorystatus_vm_pressure_level` as a percent: normal (1) 0, warn
/// (2) 50, critical (4) 100. The kernel's own level, the one Activity
/// Monitor colours its memory pressure graph by; there is no stall time.
fn pressure_level() -> Option<f32> {
    match sysctl_u32(c"kern.memorystatus_vm_pressure_level")? {
        1 => Some(0.0),
        2 => Some(50.0),
        4 => Some(100.0),
        _ => None,
    }
}

/// At most `n` of `list`, spread evenly from its first.
fn spread(list: &[usize], n: usize) -> Vec<usize> {
    if list.len() <= n {
        return list.to_vec();
    }
    (0..n).map(|k| list[k * list.len() / n]).collect()
}

fn plausible(c: f32) -> bool {
    c > -40.0 && c < 125.0
}

fn read_gpu(keys: &Keys, gpu: &Gpu, memsize: u64) -> GpuNow {
    let Some(perf) = gpu.service.property(&keys.perf) else {
        return GpuNow::default();
    };
    let busy = perf
        .get(&keys.device_util)
        .and_then(|v| v.i64())
        .map(|v| v.clamp(0, 100) as f32);
    let (vram_used, vram_total) = match gpu.vram {
        Some(total) => (perf.get(&keys.vram_used).and_then(|v| v.u64()), Some(total)),
        None => (
            perf.get(&keys.in_use).and_then(|v| v.u64()),
            (memsize > 0).then_some(memsize),
        ),
    };
    GpuNow {
        busy,
        vram_used,
        vram_total,
        power: None,
    }
}

/// `(group id, label)` of a sensor: Apple Silicon's `pACC MTR Temp
/// Sensor3` and `eACC MTR Temp Sensor1` are the CPU, `GPU MTR Temp
/// Sensor4` the GPU; an Intel Mac's SMC labels start with `CPU`.
fn sensor_group(label: &str) -> (String, String) {
    let base = label
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .trim_end()
        .trim_end_matches("MTR Temp Sensor")
        .trim_end_matches("Temp Sensor")
        .trim_end();
    let known = |id: &str, label: &str| (id.to_string(), label.to_string());
    match base {
        "pACC" | "eACC" | "sACC" | "mACC" => known("cpu", "CPU"),
        b if b.starts_with("CPU") => known("cpu", "CPU"),
        "GPU" => known("gpu", "GPU"),
        "SOC" => known("soc", "SoC"),
        "ANE" => known("ane", "Neural Engine"),
        "ISP" => known("isp", "Image processor"),
        b if b.starts_with("NAND") => known("ssd", "SSD"),
        b if b.contains("battery") => known("battery", "Battery"),
        b if b.starts_with("PMU") => known(&slug(b), &format!("Power manager ({b})")),
        b => known(&slug(b), b),
    }
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// `en0`, `en1`…: the Mac's Ethernet, Wi-Fi and Thunderbolt ports. Bridges,
/// `utun` tunnels, `awdl`/`llw` (AirDrop), `ap`, `anpi` and loopback are
/// virtual.
fn is_hardware_port(name: &str) -> bool {
    name.strip_prefix("en")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Sorts `en2` before `en10`.
fn natural(name: &str) -> (String, u32) {
    let digits = name.len() - name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (head, tail) = name.split_at(name.len() - digits);
    (head.to_string(), tail.parse().unwrap_or(0))
}

const REAL_FS: &[&str] = &["apfs", "hfs", "exfat", "msdos", "ntfs", "ufs", "zfs"];

/// `(mount, fs)` of the volumes to report: `/` first, then local real
/// filesystems the Finder shows (no `/System/Volumes/*`, no Recovery, no
/// cryptex or simulator images, which are all `nobrowse`), one per device.
fn mounts() -> Vec<(String, String)> {
    let mut ptr: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: `getmntinfo` points `ptr` at `n` entries in a buffer it owns
    // and keeps until the next call; they are copied out before returning.
    let n = unsafe { libc::getmntinfo(&mut ptr, libc::MNT_NOWAIT) };
    if n <= 0 || ptr.is_null() {
        return Vec::new();
    }
    let entries = unsafe { std::slice::from_raw_parts(ptr, n as usize) };
    let text = |chars: &[libc::c_char]| {
        // SAFETY: the kernel NUL-terminates these fixed-size names.
        unsafe { CStr::from_ptr(chars.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut devices: Vec<String> = Vec::new();
    for e in entries {
        let fs = text(&e.f_fstypename);
        let mount = text(&e.f_mntonname);
        let device = text(&e.f_mntfromname);
        let flags = e.f_flags as libc::c_int;
        let local = flags & libc::MNT_LOCAL != 0;
        let hidden = flags & libc::MNT_DONTBROWSE != 0;
        if !REAL_FS.contains(&fs.as_str()) || !local || (hidden && mount != "/") {
            continue;
        }
        if mount.starts_with("/System/Volumes/") || devices.contains(&device) {
            continue;
        }
        devices.push(device);
        out.push((mount, fs));
    }
    out.sort_by_key(|(mount, _)| mount != "/");
    out
}

fn sysctl_u32(name: &CStr) -> Option<u32> {
    let mut v: u32 = 0;
    let mut len = std::mem::size_of::<u32>();
    // SAFETY: `v` has room for the `len` bytes asked.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut v).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensors_group_by_kind() {
        assert_eq!(sensor_group("pACC MTR Temp Sensor3").0, "cpu");
        assert_eq!(sensor_group("eACC MTR Temp Sensor1").0, "cpu");
        assert_eq!(sensor_group("CPU Proximity").0, "cpu");
        assert_eq!(sensor_group("GPU MTR Temp Sensor4").0, "gpu");
        assert_eq!(sensor_group("NAND CH0 temp").0, "ssd");
        assert_eq!(
            sensor_group("PMU tdie5"),
            ("pmu-tdie".into(), "Power manager (PMU tdie)".into())
        );
    }

    #[test]
    fn a_few_cpu_sensors_spread_over_the_group() {
        let all: Vec<usize> = (10..24).collect();
        assert_eq!(spread(&all, 4), [10, 13, 17, 20]);
        assert_eq!(spread(&all[..3], 4), [10, 11, 12]);
        assert!(spread(&[], 4).is_empty());
    }

    #[test]
    fn hardware_ports_are_en_and_a_number() {
        assert!(is_hardware_port("en0"));
        assert!(is_hardware_port("en12"));
        assert!(!is_hardware_port("en"));
        assert!(!is_hardware_port("bridge0"));
        assert!(!is_hardware_port("utun3"));
        assert!(!is_hardware_port("awdl0"));
        let mut names = vec!["en10", "en2", "en1"];
        names.sort_by_key(|a| natural(a));
        assert_eq!(names, ["en1", "en2", "en10"]);
    }

    #[test]
    fn memory_in_use_is_not_available() {
        // No `discover` here: `getmntinfo` has one buffer for the process,
        // and the tests run side by side.
        let mut probe = Probe::new();
        let mut reading = Reading::sized(&Devices::default());
        let mut available = || {
            probe.read(&mut reading);
            reading.memory.expect("memory").available
        };
        // macOS answers from a copy that can be a second old.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let before = available();
        let taken = std::hint::black_box(vec![1u8; 512 << 20]);
        let start = std::time::Instant::now();
        let mut after = available();
        while before.saturating_sub(after) <= 256 << 20 && start.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            after = available();
        }
        assert!(
            before.saturating_sub(after) > 256 << 20,
            "available was {before} bytes, and {after} with {} more in use",
            taken.len()
        );
    }

    #[test]
    fn this_mac_reads() {
        let mut probe = Probe::new();
        let devices = probe.discover(&Config::default());
        assert!(devices.volumes.first().is_some_and(|v| v.mount == "/"));
        let mut reading = Reading::sized(&devices);
        probe.read(&mut reading);
        std::thread::sleep(std::time::Duration::from_millis(300));
        probe.read(&mut reading);
        assert!((0.0..=100.0).contains(&reading.cpu), "cpu {}", reading.cpu);
        assert_eq!(reading.cores.len(), devices.cores.len());
        assert!(!devices.cores.is_empty());
        assert!(reading.cores.iter().all(|c| (0.0..=100.0).contains(c)));
        assert_eq!(reading.temps.len(), devices.temps.len());
        if devices.cpu_temp {
            assert!(reading.cpu_temp(&devices) > 0.0);
        }
        if devices.pressure[1] {
            assert!(matches!(reading.pressure[1], PressureNow::Percent(_)));
        }
        let memory = reading.memory.expect("memory");
        assert!(memory.total > 0 && memory.available <= memory.total);
        assert!(reading.load[0] >= 0.0);
        assert!(reading.volumes[0].is_some_and(|s| s.total > 0));
        let details = probe.details();
        assert!(details.threads > 0);
        assert!(!details.host.os.is_empty());
        assert!(!details.cpu_model.is_empty());
        assert_eq!(details.battery.is_some(), devices.battery);
        for ssd in probe.ssd() {
            assert!(ssd.id.starts_with("disk"), "{ssd:?}");
        }
    }
}
