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

pub mod cpu;
pub mod disk;
pub mod gpu_amd;
pub mod host;
pub mod hwmon;
pub mod load;
pub mod mem;
pub mod net;
pub mod nvml;
pub mod volumes;

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::reading::{Details, Devices, GpuInfo, GpuNow, Reading};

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

/// Every Linux reader, with the files of the devices found at discovery.
pub struct Probe {
    root: Root,
    buf: Buf,
    stat: Source,
    meminfo: Source,
    loadavg: Source,
    diskstats: Source,
    netdev: Source,
    cpu_prev: Option<cpu::Times>,
    sensors: hwmon::Sensors,
    amd: Vec<gpu_amd::AmdGpu>,
    nvml: Option<nvml::Nvml>,
    nvml_tried: bool,
    /// What each entry of [`Devices::gpus`] is.
    gpus: Vec<GpuRef>,
    pci_names: gpu_amd::PciNames,
    disks: Vec<String>,
    nets: Vec<String>,
    volumes: Vec<volumes::Volume>,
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
            buf: Buf::default(),
            cpu_prev: None,
            sensors: hwmon::Sensors::default(),
            amd: Vec::new(),
            nvml: None,
            nvml_tried: false,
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

    /// Finds the devices again: sensors, GPUs, disks, interfaces, volumes.
    pub fn discover(&mut self, config: &Config) -> Devices {
        self.sensors = hwmon::Sensors::discover(&self.root);
        self.amd = gpu_amd::discover(&self.root, &mut self.pci_names);
        if !self.nvml_tried {
            self.nvml_tried = true;
            self.nvml = nvml::Nvml::load();
        }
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
        self.volumes = volumes::discover(&mountinfo, &config.volumes);

        Devices {
            gpus: gpus.into_iter().map(|g| g.0).collect(),
            disks: self.disks.clone(),
            nets: self.nets.clone(),
            net_virtual,
            volumes: self.volumes.iter().map(|v| v.info()).collect(),
            cpu_temp: self.sensors.cpu().is_some(),
        }
    }

    /// One reading into `out`, which is sized for the last discovery.
    pub fn read(&mut self, out: &mut Reading) {
        out.cpu = f32::NAN;
        if let Some(times) = self.stat.read(&mut self.buf).and_then(cpu::parse_stat) {
            if let Some(prev) = self.cpu_prev {
                out.cpu = times.usage_since(prev);
            }
            self.cpu_prev = Some(times);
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
        out.cpu_temp = self.sensors.read_cpu(&mut self.buf).unwrap_or(f32::NAN);
        for (slot, gpu) in out.gpus.iter_mut().zip(&self.gpus) {
            *slot = match *gpu {
                GpuRef::Amd(i) => self.amd[i].read(&mut self.buf),
                GpuRef::Nvidia(i) => self
                    .nvml
                    .as_ref()
                    .map_or(GpuNow::default(), |nvml| nvml.read(i)),
            };
        }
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

    /// What only the snapshot needs.
    pub fn details(&mut self) -> Details {
        let stat = std::fs::read(self.root.path("proc/stat")).unwrap_or_default();
        Details {
            host: host::read(&self.root),
            cpu_model: host::cpu_model(&self.root),
            threads: cpu::count_threads(&stat),
            mhz: cpu::max_mhz(&self.root),
            temps: self.sensors.read_all(&mut self.buf),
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
