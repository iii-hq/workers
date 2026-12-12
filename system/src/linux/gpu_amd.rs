//! AMD GPUs: `/sys/class/drm/card<N>/device/` (`gpu_busy_percent`,
//! `mem_info_vram_used`, `mem_info_vram_total`, and the card's hwmon for its
//! temperature and power: `power1_average`, else `power1_input`, µW). The name comes from the PCI id database when the system
//! has one (`pci.ids`), read once per PCI id.
//!
//! A card in runtime suspend (a laptop's idle discrete GPU) reads as 0 %
//! busy without touching `gpu_busy_percent`, so the monitor never wakes it.
//! Intel GPUs have no busy figure in sysfs (i915 needs the perf PMU) and
//! are left out.

use std::collections::HashMap;
use std::path::Path;

use super::{Buf, Root, Source, millidegrees, parse_i64, parse_u64, read_text};
use crate::reading::{GpuInfo, GpuNow};

#[derive(Debug)]
pub struct AmdGpu {
    pub id: String,
    pub name: String,
    pub vram_total: u64,
    busy: Source,
    vram_used: Source,
    runtime_status: Source,
    temp: Option<Source>,
    power: Option<Source>,
}

impl AmdGpu {
    pub fn info(&self) -> GpuInfo {
        GpuInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            vram_total: Some(self.vram_total),
            power: self.power.is_some(),
        }
    }

    pub fn read(&self, buf: &mut Buf) -> GpuNow {
        let suspended = self
            .runtime_status
            .read(buf)
            .is_some_and(|s| s.trim_ascii() == b"suspended");
        let busy = if suspended {
            Some(0.0)
        } else {
            self.busy
                .read(buf)
                .and_then(parse_u64)
                .map(|v| v.min(100) as f32)
        };
        // A suspended card draws next to nothing and is not woken to say so.
        let power = if suspended {
            self.power.as_ref().map(|_| 0.0)
        } else {
            self.power
                .as_ref()
                .and_then(|p| p.read(buf))
                .and_then(parse_u64)
                .map(|uw| uw as f32 / 1_000_000.0)
        };
        GpuNow {
            busy,
            vram_used: self.vram_used.read(buf).and_then(parse_u64),
            vram_total: Some(self.vram_total),
            power,
        }
    }

    /// The `edge` sensor (the first input of the card's hwmon), °C.
    pub fn temperature(&self, buf: &mut Buf) -> Option<f32> {
        let suspended = self
            .runtime_status
            .read(buf)
            .is_some_and(|s| s.trim_ascii() == b"suspended");
        if suspended {
            return None;
        }
        millidegrees(self.temp.as_ref()?.read(buf).and_then(parse_i64))
    }
}

/// Names by PCI id (`1002:7550`), from `pci.ids`.
#[derive(Debug, Default)]
pub struct PciNames {
    known: HashMap<String, String>,
}

impl PciNames {
    fn name(&mut self, root: &Root, vendor: &str, device: &str) -> String {
        let key = format!("{vendor}:{device}");
        if let Some(name) = self.known.get(&key) {
            return name.clone();
        }
        let name = ["usr/share/misc/pci.ids", "usr/share/hwdata/pci.ids"]
            .iter()
            .find_map(|rel| lookup(&root.path(rel), vendor, device))
            .map(|n| format!("AMD {n}"))
            .unwrap_or_else(|| format!("AMD GPU ({key})"));
        self.known.insert(key, name.clone());
        name
    }
}

/// The marketing name of `vendor:device` in a `pci.ids` file: the part in
/// brackets when there is one (`Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]`
/// → `Radeon RX 9070/9070 XT/9070 GRE`).
fn lookup(path: &Path, vendor: &str, device: &str) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).ok()?;
    let mut in_vendor = false;
    for line in std::io::BufReader::new(file).lines() {
        let line = line.ok()?;
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                return None;
            }
            in_vendor = line.len() > 4 && line[..4].eq_ignore_ascii_case(vendor);
            continue;
        }
        if !in_vendor || line.starts_with("\t\t") {
            continue;
        }
        let entry = &line[1..];
        if entry.len() > 4 && entry[..4].eq_ignore_ascii_case(device) {
            let name = entry[4..].trim();
            let marketing = name
                .find('[')
                .and_then(|open| Some(&name[open + 1..open + 1 + name[open + 1..].find(']')?]));
            return Some(marketing.unwrap_or(name).to_string());
        }
    }
    None
}

/// The AMD cards under `/sys/class/drm`, by card number.
pub fn discover(root: &Root, names: &mut PciNames, buf: &mut Buf) -> Vec<AmdGpu> {
    let mut cards: Vec<(u32, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root.path("sys/class/drm")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(n) = name
                .strip_prefix("card")
                .and_then(|n| n.parse::<u32>().ok())
            {
                cards.push((n, name));
            }
        }
    }
    cards.sort();
    let mut gpus = Vec::new();
    for (_, card) in cards {
        let dev = root.path(&format!("sys/class/drm/{card}/device"));
        let uevent = read_text(&dev.join("uevent")).unwrap_or_default();
        let amd = uevent.lines().any(|l| l == "DRIVER=amdgpu");
        if !amd || !dev.join("gpu_busy_percent").exists() {
            continue;
        }
        let pci_id = uevent
            .lines()
            .find_map(|l| l.strip_prefix("PCI_ID="))
            .unwrap_or("1002:0000")
            .to_ascii_lowercase();
        let (vendor, device) = pci_id.split_once(':').unwrap_or(("1002", "0000"));
        let hwmon = std::fs::read_dir(dev.join("hwmon"))
            .ok()
            .and_then(|mut d| d.next())
            .and_then(|e| e.ok())
            .map(|e| e.path());
        let temp = hwmon
            .as_ref()
            .map(|dir| Source::open(&dir.join("temp1_input")));
        let power = hwmon.as_ref().and_then(|dir| {
            ["power1_average", "power1_input"]
                .iter()
                .map(|name| Source::open(&dir.join(name)))
                .find(|s| s.read(buf).and_then(parse_u64).is_some())
        });
        gpus.push(AmdGpu {
            name: names.name(root, vendor, device),
            vram_total: read_text(&dev.join("mem_info_vram_total"))
                .and_then(|t| t.parse().ok())
                .unwrap_or(0),
            busy: Source::open(&dev.join("gpu_busy_percent")),
            vram_used: Source::open(&dev.join("mem_info_vram_used")),
            runtime_status: Source::open(&dev.join("power/runtime_status")),
            temp,
            power,
            id: card,
        });
    }
    gpus
}
