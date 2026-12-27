//! Linux readers: `/proc` and `/sys`, read directly.
//!
//! Each source file is opened once (at discovery) and re-read from offset 0
//! into one reusable buffer, then parsed over byte slices: a sample
//! allocates nothing. Every path hangs off a [`Root`], so the tests read
//! fixtures captured from real machines.
//!
//! Inside a container or a microVM, `/proc` describes that sandbox (libkrun
//! rewrites `/proc/meminfo`): the worker reports what it reads and says so
//! in the snapshot's `host.virtual`.

pub mod battery;
pub mod cgroups;
pub mod cpu;
pub mod disk;
pub mod docker;
pub mod gpu_amd;
pub mod host;
pub mod hwmon;
pub mod load;
pub mod mem;
pub mod net;
pub mod nvme;
pub mod nvml;
pub mod power;
pub mod pressure;
pub mod procs;
pub mod volumes;

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::model::{human_bytes, link_speed};
use crate::reading::{
    Details, Devices, GpuInfo, GpuNow, PressureNow, Reading, SensorInfo, SsdInfo, TempInfo,
};
use crate::trouble::work_folders;

/// Where `/proc`, `/sys` and `/etc` are: `/` on a machine, a fixture
/// directory in the tests.
#[derive(Debug, Clone)]
pub struct Root {
    base: PathBuf,
}

impl Default for Root {
    fn default() -> Self {
        Self::new("/")
    }
}

impl Root {
    pub fn new(base: impl Into<PathBuf>) -> Self {
        Self { base: base.into() }
    }

    /// `rel` (written without the leading `/`) under the root.
    pub fn path(&self, rel: &str) -> PathBuf {
        self.base.join(rel)
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.path(rel).exists()
    }

    /// A whole small file as text, trimmed (discovery and snapshot only).
    pub fn text(&self, rel: &str) -> Option<String> {
        read_text(&self.path(rel))
    }
}

pub fn read_text(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.trim().to_string())
}

/// The reusable read buffer. Its length is its capacity, zero-filled once;
/// it only grows when a file outgrows it.
#[derive(Debug)]
pub struct Buf {
    data: Vec<u8>,
}

impl Default for Buf {
    fn default() -> Self {
        Self {
            data: vec![0; 64 * 1024],
        }
    }
}

/// A file opened once and read again from offset 0 on every sample.
#[derive(Debug)]
pub struct Source {
    file: Option<File>,
}

impl Source {
    pub fn open(path: &Path) -> Self {
        Self {
            file: File::open(path).ok(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.file.is_some()
    }

    /// The whole file, read into `buf` from offset 0 with `pread`. `None`
    /// when it is not open or the read fails (a device gone since).
    pub fn read<'b>(&self, buf: &'b mut Buf) -> Option<&'b [u8]> {
        let file = self.file.as_ref()?;
        let mut len = 0;
        loop {
            if len == buf.data.len() {
                let grown = buf.data.len() * 2;
                buf.data.resize(grown, 0);
            }
            match file.read_at(&mut buf.data[len..], len as u64) {
                Ok(0) => return Some(&buf.data[..len]),
                Ok(n) => len += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}

// ── Byte-slice parsing ──────────────────────────────────────────────────────

pub fn lines(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split(|&b| b == b'\n')
}

pub fn fields(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(|b| b.is_ascii_whitespace())
        .filter(|f| !f.is_empty())
}

pub fn parse_u64(s: &[u8]) -> Option<u64> {
    let s = s.trim_ascii();
    if s.is_empty() {
        return None;
    }
    let mut v: u64 = 0;
    for &b in s {
        if !b.is_ascii_digit() {
            return None;
        }
        v = v.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(v)
}

pub fn parse_i64(s: &[u8]) -> Option<i64> {
    let s = s.trim_ascii();
    match s.split_first() {
        Some((b'-', rest)) => parse_u64(rest)
            .and_then(|v| i64::try_from(v).ok())
            .map(|v| -v),
        _ => parse_u64(s).and_then(|v| i64::try_from(v).ok()),
    }
}

pub fn parse_f32(s: &[u8]) -> Option<f32> {
    std::str::from_utf8(s.trim_ascii()).ok()?.parse().ok()
}

/// A plausible temperature in °C from a millidegree reading: unplugged
/// probes read -62 °C or 127 °C and more.
pub fn millidegrees(raw: Option<i64>) -> Option<f32> {
    let c = raw? as f32 / 1000.0;
    (c > -40.0 && c < 125.0).then_some(c)
}

// ── The probe ───────────────────────────────────────────────────────────────

/// How often the slow sensors are read: the temperatures other than the
/// CPU's, the fans and the battery. Each sits behind a slow bus (the
/// board's embedded controller, SMBus for memory modules, the GPU's power
/// manager, the NVMe drive itself) and costs 0.1 to 0.8 ms of CPU a read;
/// they change in seconds, not in one. Between two reads their series
/// repeat the last one.
pub const SLOW_EVERY: Duration = Duration::from_millis(4_500);

/// How long the NVMe health log is kept.
pub const SSD_EVERY: Duration = Duration::from_secs(3_600);

/// Every Linux reader, with the files of the devices found at discovery.
pub struct Probe {
    root: Root,
    buf: Buf,
    stat: Source,
    meminfo: Source,
    loadavg: Source,
    diskstats: Source,
    netdev: Source,
    pressure: [Source; 3],
    cpu_prev: Option<cpu::Times>,
    cores: Vec<u32>,
    cores_prev: Vec<Option<cpu::Times>>,
    sensors: hwmon::Sensors,
    fans: hwmon::Fans,
    rapl: Option<power::Rapl>,
    battery: Option<battery::Battery>,
    /// The order of a slow round: the GPUs' temperatures, the GPUs' fans,
    /// then the other temperatures (not the CPU's) and fans.
    slow_order: Vec<Slow>,
    /// The slow sensors' last values, and when they were read.
    held_temps: Vec<f32>,
    held_fans: Vec<f32>,
    held_battery: f32,
    slow_at: Option<Instant>,
    ssd: Option<(Instant, Vec<SsdInfo>)>,
    amd: Vec<gpu_amd::AmdGpu>,
    nvml: Option<nvml::Nvml>,
    nvml_tried: bool,
    /// The NVIDIA devices that read a temperature, after the hwmon sensors
    /// in [`Devices::temps`] (`gpu:nvidia0`).
    nv_temps: Vec<usize>,
    /// What each entry of [`Devices::gpus`] is.
    gpus: Vec<GpuRef>,
    pci_names: gpu_amd::PciNames,
    disks: Vec<String>,
    nets: Vec<String>,
    volumes: Vec<volumes::Volume>,
}

#[derive(Debug, Clone, Copy)]
enum Slow {
    Temp(usize),
    Fan(usize),
}

/// A slow round's order. A GPU's sensors come first, right after the
/// sample read the GPU's busy figure: amdgpu answers them from the copy of
/// the firmware's metrics that read fetched, which it keeps for about a
/// millisecond; read after the other chips, the first of them fetches it
/// again (0.6 ms for this workstation's card).
fn slow_order(temps: &[&str], first_temp: usize, fans: &[&str]) -> Vec<Slow> {
    let gpu = |id: &&str| id.starts_with("gpu:");
    let temps = (first_temp..temps.len()).map(|i| (i, gpu(&temps[i])));
    let fans = (0..fans.len()).map(|i| (i, gpu(&fans[i])));
    let mut order: Vec<Slow> = Vec::new();
    for want in [true, false] {
        order.extend(
            temps
                .clone()
                .filter(|t| t.1 == want)
                .map(|t| Slow::Temp(t.0)),
        );
        order.extend(fans.clone().filter(|f| f.1 == want).map(|f| Slow::Fan(f.0)));
    }
    order
}

#[derive(Debug, Clone, Copy)]
enum GpuRef {
    Amd(usize),
    Nvidia(usize),
}

impl Probe {
    pub fn new() -> Self {
        Self::with_root(Root::default())
    }

    pub fn with_root(root: Root) -> Self {
        let source = |rel: &str| Source::open(&root.path(rel));
        Self {
            stat: source("proc/stat"),
            meminfo: source("proc/meminfo"),
            loadavg: source("proc/loadavg"),
            diskstats: source("proc/diskstats"),
            netdev: source("proc/net/dev"),
            pressure: pressure::FILES.map(source),
            buf: Buf::default(),
            cpu_prev: None,
            cores: Vec::new(),
            cores_prev: Vec::new(),
            sensors: hwmon::Sensors::default(),
            fans: hwmon::Fans::default(),
            rapl: None,
            battery: None,
            slow_order: Vec::new(),
            held_temps: Vec::new(),
            held_fans: Vec::new(),
            held_battery: f32::NAN,
            slow_at: None,
            ssd: None,
            amd: Vec::new(),
            nvml: None,
            nvml_tried: false,
            nv_temps: Vec::new(),
            gpus: Vec::new(),
            pci_names: gpu_amd::PciNames::default(),
            disks: Vec::new(),
            nets: Vec::new(),
            volumes: Vec::new(),
            root,
        }
    }

    /// Never load NVML (the tests, which must not depend on the machine).
    pub fn without_nvml(mut self) -> Self {
        self.nvml_tried = true;
        self
    }

    /// Finds the devices again: CPUs, sensors, fans, GPUs, disks,
    /// interfaces, volumes, and which of power, pressure and battery read.
    pub fn discover(&mut self, config: &Config) -> Devices {
        let stat = self.stat.read(&mut self.buf).unwrap_or_default();
        let cores: Vec<u32> = cpu::cores(stat).map(|(n, _)| n).collect();
        if cores != self.cores {
            self.cores_prev = vec![None; cores.len()];
            self.cores = cores;
        }
        self.sensors = hwmon::Sensors::discover(&self.root, &mut self.buf);
        self.fans = hwmon::Fans::discover(&self.root, &mut self.buf);
        self.rapl = power::Rapl::open(&self.root, &mut self.buf);
        self.battery = battery::Battery::find(&self.root);
        self.held_fans = vec![f32::NAN; self.fans.len()];
        self.slow_order = slow_order(
            &self.sensors.ids(),
            usize::from(self.sensors.has_cpu()),
            &self.fans.ids(),
        );
        self.held_battery = f32::NAN;
        self.slow_at = None;
        let mut pressure = [false; 3];
        for (k, source) in self.pressure.iter().enumerate() {
            pressure[k] = source
                .read(&mut self.buf)
                .and_then(pressure::parse_some_total)
                .is_some();
        }
        self.amd = gpu_amd::discover(&self.root, &mut self.pci_names, &mut self.buf);
        if !self.nvml_tried {
            self.nvml_tried = true;
            self.nvml = nvml::Nvml::load();
        }
        let mut temps = self.sensors.infos();
        self.nv_temps.clear();
        if let Some(nvml) = &self.nvml {
            for (i, gpu) in nvml.devices().iter().enumerate() {
                if nvml.temperature(i).is_some() {
                    self.nv_temps.push(i);
                    temps.push(SensorInfo {
                        id: format!("gpu:{}", gpu.id),
                        label: gpu.name.clone(),
                        max: None,
                    });
                }
            }
        }
        self.held_temps = vec![f32::NAN; temps.len()];
        let mut gpus: Vec<(GpuInfo, u64, GpuRef)> = Vec::new();
        for (i, gpu) in self.amd.iter().enumerate() {
            gpus.push((gpu.info(), gpu.vram_total, GpuRef::Amd(i)));
        }
        if let Some(nvml) = &self.nvml {
            for (i, gpu) in nvml.devices().iter().enumerate() {
                gpus.push((gpu.info(), gpu.vram_total, GpuRef::Nvidia(i)));
            }
        }
        // The one with the most memory first: `gpu` and `vram` follow it.
        gpus.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.id.cmp(&b.0.id)));
        self.gpus = gpus.iter().map(|g| g.2).collect();

        let diskstats = self.diskstats.read(&mut self.buf).unwrap_or_default();
        self.disks = disk::discover(&self.root, diskstats, &config.disks);
        let netdev = self.netdev.read(&mut self.buf).unwrap_or_default();
        let (nets, net_virtual) = net::discover(&self.root, netdev, &config.net);
        self.nets = nets;
        let mountinfo = std::fs::read(self.root.path("proc/self/mountinfo")).unwrap_or_default();
        self.volumes = volumes::discover(&mountinfo, &config.volumes, work_folders());

        Devices {
            gpus: gpus.into_iter().map(|g| g.0).collect(),
            disks: self.disks.clone(),
            nets: self.nets.clone(),
            net_virtual,
            volumes: self.volumes.iter().map(|v| v.info()).collect(),
            cpu_temp: self.sensors.has_cpu(),
            cores: self.cores.clone(),
            temps,
            fans: self.fans.infos(),
            cpu_power: self.rapl.is_some(),
            pressure,
            battery: self.battery.is_some(),
            ssd: !nvme::controllers(&self.root).is_empty(),
        }
    }

    /// One reading into `out`, which is sized for the last discovery.
    pub fn read(&mut self, out: &mut Reading) {
        out.cpu = f32::NAN;
        out.cores.iter_mut().for_each(|c| *c = f32::NAN);
        if let Some(stat) = self.stat.read(&mut self.buf) {
            if let Some(times) = cpu::parse_stat(stat) {
                if let Some(prev) = self.cpu_prev {
                    out.cpu = times.usage_since(prev);
                }
                self.cpu_prev = Some(times);
            }
            // The cores in the file's order, as at discovery; one that went
            // offline since is skipped.
            let mut at = 0;
            for (n, times) in cpu::cores(stat) {
                let Some(i) = self.cores[at..]
                    .iter()
                    .position(|c| *c == n)
                    .map(|i| i + at)
                else {
                    continue;
                };
                at = i + 1;
                if let Some(prev) = self.cores_prev[i]
                    && let Some(slot) = out.cores.get_mut(i)
                {
                    *slot = times.usage_since(prev);
                }
                self.cores_prev[i] = Some(times);
            }
        }
        out.memory = self
            .meminfo
            .read(&mut self.buf)
            .and_then(mem::parse_meminfo);
        out.load = self
            .loadavg
            .read(&mut self.buf)
            .and_then(load::parse_loadavg)
            .unwrap_or([f32::NAN; 3]);
        // The GPUs before the sensors: an amdgpu card's busy figure fetches
        // its firmware's metrics (0.1 to 0.8 ms of CPU), which the driver
        // keeps for a moment; its power, temperatures and fan, read right
        // after, answer from that copy (3 µs each) instead of fetching again.
        for (slot, gpu) in out.gpus.iter_mut().zip(&self.gpus) {
            *slot = match *gpu {
                GpuRef::Amd(i) => self.amd[i].read(&mut self.buf),
                GpuRef::Nvidia(i) => self
                    .nvml
                    .as_ref()
                    .map_or(GpuNow::default(), |nvml| nvml.read(i)),
            };
        }
        self.read_sensors(out);
        for (k, source) in self.pressure.iter().enumerate() {
            out.pressure[k] = source
                .read(&mut self.buf)
                .and_then(pressure::parse_some_total)
                .map_or(PressureNow::Unknown, PressureNow::Stalled);
        }
        out.cpu_energy = self.rapl.as_ref().and_then(|r| r.read(&mut self.buf));
        match self.diskstats.read(&mut self.buf) {
            Some(data) => disk::read(data, &self.disks, &mut out.disks),
            None => out.disks.iter_mut().for_each(|d| *d = Default::default()),
        }
        match self.netdev.read(&mut self.buf) {
            Some(data) => net::read(data, &self.nets, &mut out.nets),
            None => out.nets.iter_mut().for_each(|n| *n = Default::default()),
        }
        for (slot, volume) in out.volumes.iter_mut().zip(&self.volumes) {
            *slot = volume.space();
        }
    }

    /// The temperatures, fans and battery into `out`: the CPU's sensor
    /// every time, the slow ones every [`SLOW_EVERY`] (their last values
    /// in between).
    fn read_sensors(&mut self, out: &mut Reading) {
        let slow = self.slow_at.is_none_or(|t| t.elapsed() >= SLOW_EVERY);
        if slow {
            self.slow_at = Some(Instant::now());
            for slow in &self.slow_order {
                match *slow {
                    Slow::Temp(i) => self.held_temps[i] = self.sensors.read(i, &mut self.buf),
                    Slow::Fan(i) => self.held_fans[i] = self.fans.read(i, &mut self.buf),
                }
            }
            for (k, &i) in self.nv_temps.iter().enumerate() {
                self.held_temps[self.sensors.len() + k] = self
                    .nvml
                    .as_ref()
                    .and_then(|n| n.temperature(i))
                    .unwrap_or(f32::NAN);
            }
            self.held_battery = self
                .battery
                .as_ref()
                .and_then(|b| b.read(&mut self.buf))
                .unwrap_or(f32::NAN);
        }
        if self.sensors.has_cpu() && !self.held_temps.is_empty() {
            self.held_temps[0] = self.sensors.read(0, &mut self.buf);
        }
        for (slot, held) in out.temps.iter_mut().zip(&self.held_temps) {
            *slot = *held;
        }
        for (slot, held) in out.fans.iter_mut().zip(&self.held_fans) {
            *slot = *held;
        }
        out.battery = self.held_battery;
    }

    /// Each NVMe drive's health, read at most once an hour; its temperature
    /// read now.
    pub fn ssd(&mut self) -> Vec<SsdInfo> {
        self.ssd_with(nvme::read_log)
    }

    /// As [`Self::ssd`], the log pages read by `read_log` (the tests').
    pub fn ssd_with(
        &mut self,
        read_log: impl Fn(&Path) -> std::io::Result<Vec<u8>>,
    ) -> Vec<SsdInfo> {
        let controllers = nvme::controllers(&self.root);
        let fresh = self
            .ssd
            .as_ref()
            .is_some_and(|(at, list)| at.elapsed() < SSD_EVERY && list.len() == controllers.len());
        if !fresh {
            self.ssd = Some((Instant::now(), nvme::read_with(&controllers, read_log)));
        }
        let mut list = self
            .ssd
            .as_ref()
            .map(|(_, l)| l.clone())
            .unwrap_or_default();
        for (ssd, controller) in list.iter_mut().zip(&controllers) {
            if let Some(c) = controller.temperature() {
                ssd.c = Some(c);
            }
        }
        list
    }

    /// An interface for a person: `Wi-Fi`, or `Ethernet` and its link speed.
    pub fn net_detail(&self, id: &str) -> Option<String> {
        let dir = format!("sys/class/net/{id}");
        if self.root.exists(&format!("{dir}/wireless"))
            || self.root.exists(&format!("{dir}/phy80211"))
        {
            return Some("Wi-Fi".into());
        }
        let speed = self
            .root
            .text(&format!("{dir}/speed"))
            .and_then(|t| t.parse::<i64>().ok())
            .filter(|mbps| *mbps > 0);
        Some(match speed {
            Some(mbps) => format!("Ethernet · {}", link_speed(mbps as u64)),
            None => "Ethernet".into(),
        })
    }

    /// A disk for a person: its model and size.
    pub fn disk_detail(&self, id: &str) -> Option<String> {
        let model = self
            .root
            .text(&format!("sys/block/{id}/device/model"))
            .or_else(|| self.root.text(&format!("sys/block/{id}/device/name")))
            .filter(|m| !m.is_empty());
        let size = self
            .root
            .text(&format!("sys/block/{id}/size"))
            .and_then(|t| t.parse::<u64>().ok())
            .filter(|s| *s > 0)
            .map(|sectors| human_bytes(sectors * 512));
        match (model, size) {
            (Some(m), Some(s)) => Some(format!("{m} · {s}")),
            (m, s) => m.or(s),
        }
    }

    /// Every sensor that reads a plausible temperature now: hwmon's, then
    /// each NVIDIA GPU's.
    fn temperatures(&mut self) -> Vec<TempInfo> {
        let mut temps = self.sensors.read_all(&mut self.buf);
        if let Some(nvml) = &self.nvml {
            for &i in &self.nv_temps {
                let gpu = &nvml.devices()[i];
                if let Some(c) = nvml.temperature(i) {
                    temps.push(TempInfo {
                        id: format!("gpu:{}", gpu.id),
                        label: gpu.name.clone(),
                        c,
                        max: None,
                    });
                }
            }
        }
        temps
    }

    /// What only the snapshot needs.
    pub fn details(&mut self) -> Details {
        let stat = std::fs::read(self.root.path("proc/stat")).unwrap_or_default();
        Details {
            host: host::read(&self.root),
            cpu_model: host::cpu_model(&self.root),
            threads: cpu::count_threads(&stat),
            mhz: cpu::max_mhz(&self.root),
            temps: self.temperatures(),
            fans: self.fans.read_all(&mut self.buf),
            battery: self.battery.as_ref().and_then(|b| b.details(&mut self.buf)),
            gpu_temps: self
                .gpus
                .iter()
                .map(|gpu| match *gpu {
                    GpuRef::Amd(i) => self.amd[i].temperature(&mut self.buf),
                    GpuRef::Nvidia(i) => self.nvml.as_ref().and_then(|n| n.temperature(i)),
                })
                .collect(),
            gpu_vram_total: self
                .gpus
                .iter()
                .map(|gpu| match *gpu {
                    GpuRef::Amd(i) => Some(self.amd[i].vram_total),
                    GpuRef::Nvidia(i) => self.nvml.as_ref().map(|n| n.devices()[i].vram_total),
                })
                .collect(),
        }
    }
}

impl Default for Probe {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_round_reads_the_gpus_sensors_first() {
        let temps = [
            "cpu",
            "nvme0",
            "board1-vrm",
            "gpu:card1",
            "gpu:card1.mem",
            "gpu:card2",
        ];
        let fans = ["board2-cpu-fan", "gpu:card1"];
        let order: Vec<String> = slow_order(&temps, 1, &fans)
            .into_iter()
            .map(|s| match s {
                Slow::Temp(i) => temps[i].to_string(),
                Slow::Fan(i) => format!("fan {}", fans[i]),
            })
            .collect();
        assert_eq!(
            order,
            [
                "gpu:card1",
                "gpu:card1.mem",
                "gpu:card2",
                "fan gpu:card1",
                "nvme0",
                "board1-vrm",
                "fan board2-cpu-fan",
            ]
        );
    }

    #[test]
    fn numbers_parse_from_bytes() {
        assert_eq!(parse_u64(b" 42\n"), Some(42));
        assert_eq!(parse_u64(b""), None);
        assert_eq!(parse_u64(b"4x"), None);
        assert_eq!(parse_u64(b"99999999999999999999999"), None);
        assert_eq!(parse_i64(b"-62000\n"), Some(-62_000));
        assert_eq!(parse_f32(b"0.28"), Some(0.28));
        assert_eq!(
            fields(b"  a  b\tc ").collect::<Vec<_>>(),
            [b"a", b"b", b"c"]
        );
    }

    #[test]
    fn unplugged_probes_are_not_temperatures() {
        assert_eq!(millidegrees(Some(83_875)), Some(83.875));
        assert_eq!(millidegrees(Some(-62_000)), None);
        assert_eq!(millidegrees(Some(127_000)), None);
        assert_eq!(millidegrees(None), None);
    }

    #[test]
    fn a_source_reads_again_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, "one").unwrap();
        let source = Source::open(&path);
        let mut buf = Buf { data: vec![0; 2] };
        assert_eq!(source.read(&mut buf), Some(&b"one"[..]));
        std::fs::write(&path, "twelve").unwrap();
        assert_eq!(source.read(&mut buf), Some(&b"twelve"[..]));
        assert!(
            Source::open(&dir.path().join("missing"))
                .read(&mut buf)
                .is_none()
        );
    }
}
