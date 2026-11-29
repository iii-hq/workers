//! The macOS readers. `sysinfo` (already in every worker's graph) reads the
//! CPU, memory and temperature sensors; `getloadavg` the load; one `sysctl`
//! the interfaces' counters; IOKit the GPU (`IOAccelerator`'s
//! `PerformanceStatistics`) and the disks (`IOBlockStorageDriver`'s
//! `Statistics`), each device's service held from one discovery to the
//! next; `getmntinfo` and `statfs` the volumes. No subprocess.

mod iokit;
mod net;

use std::ffi::CStr;

use sysinfo::{Components, System};

use self::iokit::{Io, Key};
use crate::config::Config;
use crate::reading::{
    Details, Devices, DiskIo, GpuInfo, GpuNow, HostInfo, Memory, NetIo, Reading, TempInfo,
    VolumeInfo,
};
use crate::unix::{Statvfs, loadavg};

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

/// Every macOS reader, with the services of the devices found at discovery.
pub struct Probe {
    sys: System,
    interfaces: net::Interfaces,
    components: Components,
    keys: Keys,
    /// The sensor group read as the CPU's temperature: its clusters'
    /// sensors, or on chips with none in reach (M3 and later) the power
    /// manager's die sensors; empty when neither is there.
    cpu_group: String,
    /// Indexes into `components` of the sensors of that group read for it
    /// (at most [`CPU_SENSORS_READ`], spread over the group).
    cpu_sensors: Vec<usize>,
    cpu_primed: bool,
    gpus: Vec<Gpu>,
    disks: Vec<Io>,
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
            cpu_group: String::new(),
            cpu_sensors: Vec::new(),
            cpu_primed: false,
            gpus: Vec::new(),
            disks: Vec::new(),
            nets: Vec::new(),
            volumes: Vec::new(),
        }
    }

    /// Finds the devices again: sensors, GPUs, disks, interfaces, volumes.
    pub fn discover(&mut self, config: &Config) -> Devices {
        self.components.refresh(true);
        let groups: Vec<String> = self
            .components
            .list()
            .iter()
            .map(|c| sensor_group(c.label()).0)
            .collect();
        self.cpu_group = ["cpu", "pmu-tdie"]
            .into_iter()
            .find(|g| groups.iter().any(|x| x == g))
            .unwrap_or_default()
            .to_string();
        let in_group: Vec<usize> = (0..groups.len())
            .filter(|&i| !self.cpu_group.is_empty() && groups[i] == self.cpu_group)
            .collect();
        self.cpu_sensors = spread(&in_group, CPU_SENSORS_READ);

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
        let (gpu_infos, gpus): (Vec<_>, Vec<_>) = gpus.into_iter().unzip();
        self.gpus = gpus;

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
            cpu_temp: !self.cpu_sensors.is_empty(),
        }
    }

    /// One reading into `out`, which is sized for the last discovery.
    pub fn read(&mut self, out: &mut Reading) {
        self.sys.refresh_cpu_usage();
        out.cpu = if self.cpu_primed {
            self.sys.global_cpu_usage()
        } else {
            self.cpu_primed = true;
            f32::NAN
        };
        self.sys.refresh_memory();
        let total = self.sys.total_memory();
        out.memory = (total > 0).then(|| Memory {
            total,
            available: self.sys.available_memory(),
            swap_total: self.sys.total_swap(),
            swap_free: self.sys.free_swap(),
        });
        out.load = loadavg();

        let sensors = self.components.list_mut();
        let mut sum = 0f32;
        let mut n = 0u32;
        for &i in &self.cpu_sensors {
            if let Some(c) = sensors.get_mut(i) {
                c.refresh();
                if let Some(t) = c.temperature().filter(|t| plausible(*t)) {
                    sum += t;
                    n += 1;
                }
            }
        }
        out.cpu_temp = if n > 0 { sum / n as f32 } else { f32::NAN };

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

    /// What only the snapshot needs.
    pub fn details(&mut self) -> Details {
        self.sys.refresh_cpu_frequency();
        let temps = self.temperatures();
        let cpus = self.sys.cpus();
        let gpu_temp = temps.iter().find(|t| t.id == "gpu").map(|t| t.c);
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
            // Apple Silicon's GPU sensors are the one GPU's.
            gpu_temps: self
                .gpus
                .iter()
                .map(|g| if g.vram.is_none() { gpu_temp } else { None })
                .collect(),
            gpu_vram_total: self.gpus.iter().map(|g| g.vram.or(Some(memsize))).collect(),
            temps,
        }
    }

    /// Every sensor, read now, averaged by group (the CPU's clusters, the
    /// GPU, the SoC…): Apple Silicon has dozens of them.
    fn temperatures(&mut self) -> Vec<TempInfo> {
        let mut groups: Vec<(String, String, f32, u32)> = Vec::new();
        let mut cpu = (0f32, 0u32);
        let cpu_group = self.cpu_group.as_str();
        let cpu_sensors = &self.cpu_sensors;
        for (i, c) in self.components.list_mut().iter_mut().enumerate() {
            let (group, label) = sensor_group(c.label());
            // The CPU's figure is the sensors the series reads, so the two
            // agree; the group's other sensors are left out.
            let for_cpu = group == cpu_group;
            if for_cpu && !cpu_sensors.contains(&i) {
                continue;
            }
            c.refresh();
            let Some(t) = c.temperature().filter(|t| plausible(*t)) else {
                continue;
            };
            if for_cpu {
                cpu.0 += t;
                cpu.1 += 1;
                continue;
            }
            match groups.iter_mut().find(|g| g.0 == group) {
                Some(g) => {
                    g.2 += t;
                    g.3 += 1;
                }
                None => groups.push((group, label, t, 1)),
            }
        }
        let mut out = Vec::new();
        if cpu.1 > 0 {
            out.push(TempInfo {
                id: "cpu".into(),
                label: if cpu_group == "cpu" {
                    format!("CPU (mean of {} sensors)", cpu.1)
                } else {
                    format!("CPU (SoC die, mean of {} sensors)", cpu.1)
                },
                c: cpu.0 / cpu.1 as f32,
            });
        }
        out.extend(groups.into_iter().map(|(id, label, sum, n)| TempInfo {
            id,
            label,
            c: sum / n as f32,
        }));
        out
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
    fn this_mac_reads() {
        let mut probe = Probe::new();
        let devices = probe.discover(&Config::default());
        assert!(devices.volumes.first().is_some_and(|v| v.mount == "/"));
        let mut reading = Reading::sized(&devices);
        probe.read(&mut reading);
        std::thread::sleep(std::time::Duration::from_millis(300));
        probe.read(&mut reading);
        assert!((0.0..=100.0).contains(&reading.cpu), "cpu {}", reading.cpu);
        let memory = reading.memory.expect("memory");
        assert!(memory.total > 0 && memory.available <= memory.total);
        assert!(reading.load[0] >= 0.0);
        assert!(reading.volumes[0].is_some_and(|s| s.total > 0));
        let details = probe.details();
        assert!(details.threads > 0);
        assert!(!details.host.os.is_empty());
    }
}
