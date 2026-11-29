//! Temperatures and fans: `/sys/class/hwmon/*`, and `/sys/class/thermal`
//! when no hwmon chip is the CPU's.
//!
//! The CPU sensor (the `temp` series) is the first of: `k10temp` or
//! `zenpower` `Tdie`/`Tctl` (AMD), `coretemp` `Package id 0` (Intel),
//! `cpu_thermal` (ARM boards), else a thermal zone of type `x86_pkg_temp`
//! or an ARM `cpu`/`soc` zone. Every other sensor is in the snapshot's
//! `temps`: NVMe `Composite`, the GPU's `edge`/`junction`/`mem`, memory
//! modules (`spd5118`, `jc42`), the board. A sensor's limit is its
//! `temp<n>_crit`, else its `temp<n>_max`.
//!
//! A chip under a GPU's `/sys/class/drm/card<n>/device/hwmon/` is named
//! after that GPU: its first input (amdgpu's `edge`, the one the GPU's own
//! `c` reads) is `gpu:card<n>`, the others `gpu:card<n>.junction`,
//! `gpu:card<n>.mem`; its fan is `gpu:card<n>` too.
//!
//! Fans are every `fan<n>_input` (RPM): the GPU's, a laptop's, the board's.
//! A board's Super-I/O chip lists a header for every fan it could drive, so
//! a board fan that reads 0 RPM at discovery is taken for an empty header
//! and left out until the next discovery.

use std::path::{Path, PathBuf};

use super::{Buf, Root, Source, millidegrees, parse_i64, parse_u64, read_text};
use crate::reading::{FanInfo, SensorInfo, TempInfo};

/// One temperature input.
#[derive(Debug)]
pub struct Sensor {
    pub id: String,
    pub label: String,
    pub max: Option<f32>,
    source: Source,
}

impl Sensor {
    fn read(&self, buf: &mut Buf) -> Option<f32> {
        millidegrees(self.source.read(buf).and_then(parse_i64))
    }

    fn info(&self) -> SensorInfo {
        SensorInfo {
            id: self.id.clone(),
            label: self.label.clone(),
            max: self.max,
        }
    }
}

/// A limit in millidegrees, °C: a plausible one only.
fn limit(path: &Path) -> Option<f32> {
    let raw = parse_i64(read_text(path)?.as_bytes())?;
    let c = raw as f32 / 1000.0;
    (c > 0.0 && c <= 150.0).then_some(c)
}

/// The sensors found, the CPU's first when there is one.
#[derive(Debug, Default)]
pub struct Sensors {
    list: Vec<Sensor>,
    cpu: bool,
}

/// How a chip is named in ids and labels.
fn kind(chip: &str) -> (&str, &str) {
    match chip {
        "k10temp" | "zenpower" | "coretemp" | "cpu_thermal" | "cpu-thermal" => ("cpu", "CPU"),
        "nvme" => ("nvme", "NVMe"),
        "amdgpu" | "radeon" | "nouveau" => ("gpu", "GPU"),
        "spd5118" | "jc42" | "ee1004" => ("memory", "Memory"),
        "acpitz" => ("acpi", "ACPI"),
        c if c.starts_with("iwlwifi") => ("wifi", "Wi-Fi"),
        c if c.starts_with("asus")
            || c.starts_with("nct")
            || c.starts_with("it8")
            || c.starts_with("gigabyte")
            || c.starts_with("dell")
            || c.starts_with("thinkpad") =>
        {
            ("board", "Board")
        }
        c => (c, c),
    }
}

/// A desktop board's sensor chip, which lists a fan header whether or not
/// a fan is plugged in (a laptop's embedded controller lists its own fans).
fn super_io(chip: &str) -> bool {
    ["nct", "it8", "f71", "w83", "asusec", "gigabyte"]
        .iter()
        .any(|p| chip.starts_with(p))
}

/// The label of the CPU's own input on `chip`, in order of preference.
fn cpu_labels(chip: &str) -> &'static [&'static str] {
    match chip {
        "k10temp" | "zenpower" => &["Tdie", "Tctl"],
        "coretemp" => &["Package id 0"],
        _ => &[],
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

/// `(n, input, label)` of a chip's `temp<n>_input` files, by `n`.
fn inputs(dir: &Path) -> Vec<(u32, PathBuf, Option<String>)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(n) = name
            .strip_prefix("temp")
            .and_then(|r| r.strip_suffix("_input"))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let label = read_text(&dir.join(format!("temp{n}_label"))).filter(|l| !l.is_empty());
        found.push((n, entry.path(), label));
    }
    found.sort_by_key(|f| f.0);
    found
}

/// Each chip with its id prefix, its label and its number among all the
/// chips of the same kind (`gpu0`, `gpu1`). The label carries a number only
/// when more than one chip of that kind has inputs (`has`) of what is being
/// listed (`Memory 1`, `Memory 2`), counting those chips only.
fn numbered(chips: &[(String, PathBuf)], has: &[bool]) -> Vec<(String, String, u32)> {
    let prefixes: Vec<&str> = chips.iter().map(|(chip, _)| kind(chip).0).collect();
    let mut seen: Vec<(&str, u32, u32)> = Vec::new();
    chips
        .iter()
        .enumerate()
        .map(|(i, (chip, _))| {
            let prefix = prefixes[i];
            let entry = match seen.iter_mut().position(|(p, _, _)| *p == prefix) {
                Some(k) => k,
                None => {
                    seen.push((prefix, 0, 0));
                    seen.len() - 1
                }
            };
            let n = seen[entry].1;
            seen[entry].1 += 1;
            if has[i] {
                seen[entry].2 += 1;
            }
            let rank = seen[entry].2;
            let pretty = kind(chip).1;
            let many = (0..chips.len())
                .filter(|&j| prefixes[j] == prefix && has[j])
                .count()
                > 1;
            let label = if many {
                format!("{pretty} {rank}")
            } else {
                pretty.to_string()
            };
            (prefix.to_string(), label, n)
        })
        .collect()
}

/// The hwmon chips, by number (`hwmon2` before `hwmon10`).
fn chips(root: &Root) -> Vec<(String, PathBuf)> {
    let mut chips = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.path("sys/class/hwmon")) else {
        return chips;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if let Some(name) = read_text(&dir.join("name")) {
            chips.push((name, dir));
        }
    }
    let number = |dir: &PathBuf| -> u32 {
        dir.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("hwmon"))
            .and_then(|n| n.parse().ok())
            .unwrap_or(u32::MAX)
    };
    chips.sort_by_key(|(_, dir)| number(dir));
    chips
}

/// The GPU each hwmon chip belongs to, as `(hwmon<n>, card<m>)`: the
/// chips under `/sys/class/drm/card<m>/device/hwmon/`.
fn gpu_cards(root: &Root) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.path("sys/class/drm")) else {
        return out;
    };
    for entry in entries.flatten() {
        let card = entry.file_name().to_string_lossy().into_owned();
        // `card1`, not a connector (`card1-DP-1`) or a render node.
        if card
            .strip_prefix("card")
            .is_none_or(|n| n.parse::<u32>().is_err())
        {
            continue;
        }
        let Ok(chips) = std::fs::read_dir(entry.path().join("device/hwmon")) else {
            continue;
        };
        for chip in chips.flatten() {
            out.push((
                chip.file_name().to_string_lossy().into_owned(),
                card.clone(),
            ));
        }
    }
    out
}

/// The GPU card the chip at `dir` belongs to.
fn card_of<'a>(cards: &'a [(String, String)], dir: &Path) -> Option<&'a str> {
    let name = dir.file_name()?.to_str()?;
    cards
        .iter()
        .find(|(chip, _)| chip == name)
        .map(|(_, card)| card.as_str())
}

/// An input's id: after its GPU's card when the chip is a GPU's (the first
/// input the GPU's own, the others by label), else after its chip.
fn input_id(card: Option<&str>, first: bool, single: bool, chip: &str, name: &str) -> String {
    match card {
        Some(card) if first => format!("gpu:{card}"),
        Some(card) => format!("gpu:{card}.{}", slug(name)),
        None if single => chip.to_string(),
        None => format!("{chip}-{}", slug(name)),
    }
}

/// The thermal zone that is the CPU's, as `(type, temp file)`.
fn cpu_zone(root: &Root) -> Option<(String, PathBuf)> {
    const TYPES: [&str; 6] = [
        "x86_pkg_temp",
        "cpu-thermal",
        "cpu_thermal",
        "cpu0-thermal",
        "soc-thermal",
        "soc_thermal",
    ];
    let mut zones: Vec<(usize, String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(root.path("sys/class/thermal"))
        .ok()?
        .flatten()
    {
        let dir = entry.path();
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with("thermal_zone")
        {
            continue;
        }
        let Some(kind) = read_text(&dir.join("type")) else {
            continue;
        };
        if let Some(rank) = TYPES.iter().position(|t| *t == kind) {
            zones.push((rank, kind, dir.join("temp")));
        }
    }
    zones.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
    zones.into_iter().next().map(|(_, kind, path)| (kind, path))
}

impl Sensors {
    /// The sensors of every chip that read a plausible temperature now (the
    /// CPU's is kept whatever it reads).
    pub fn discover(root: &Root, buf: &mut Buf) -> Self {
        let chips = chips(root);
        let has: Vec<bool> = chips
            .iter()
            .map(|(_, dir)| !inputs(dir).is_empty())
            .collect();
        let names = numbered(&chips, &has);
        let cards = gpu_cards(root);
        let mut cpu: Option<Sensor> = None;
        let mut list = Vec::new();
        for ((chip, dir), (prefix, pretty, n)) in chips.iter().zip(&names) {
            let card = card_of(&cards, dir);
            let mut found = inputs(dir);
            if chip == "nvme" && found.iter().any(|f| f.2.as_deref() == Some("Composite")) {
                found.retain(|f| f.2.as_deref() == Some("Composite"));
            }
            // The CPU's own input on this chip, if it is a CPU chip.
            let own = if cpu.is_none() {
                cpu_labels(chip)
                    .iter()
                    .find_map(|want| found.iter().position(|f| f.2.as_deref() == Some(want)))
                    .or_else(|| {
                        matches!(chip.as_str(), "cpu_thermal" | "cpu-thermal")
                            .then_some(0)
                            .filter(|_| !found.is_empty())
                    })
            } else {
                None
            };
            let single = found.len() == 1;
            for (i, (num, path, label)) in found.into_iter().enumerate() {
                let name = label.clone().unwrap_or_else(|| format!("temp{num}"));
                let max = limit(&dir.join(format!("temp{num}_crit")))
                    .or_else(|| limit(&dir.join(format!("temp{num}_max"))));
                let sensor = Sensor {
                    id: input_id(card, i == 0, single, &format!("{prefix}{n}"), &name),
                    label: match &label {
                        Some(label) => format!("{pretty} ({label})"),
                        None => pretty.clone(),
                    },
                    max,
                    source: Source::open(&path),
                };
                if own == Some(i) {
                    cpu = Some(Sensor {
                        id: "cpu".into(),
                        // A CPU chip's own name says which input it is.
                        label: match &label {
                            Some(label) => format!("CPU ({label})"),
                            None => "CPU".into(),
                        },
                        ..sensor
                    });
                } else if sensor.read(buf).is_some() {
                    list.push(sensor);
                }
            }
        }
        if cpu.is_none()
            && let Some((kind, path)) = cpu_zone(root)
        {
            cpu = Some(Sensor {
                id: "cpu".into(),
                label: format!("CPU ({kind})"),
                max: None,
                source: Source::open(&path),
            });
        }
        let has_cpu = cpu.is_some();
        if let Some(cpu) = cpu {
            list.insert(0, cpu);
        }
        Sensors { list, cpu: has_cpu }
    }

    /// The CPU sensor, if one was found.
    pub fn cpu(&self) -> Option<&Sensor> {
        self.list.first().filter(|_| self.cpu)
    }

    pub fn has_cpu(&self) -> bool {
        self.cpu
    }

    pub fn infos(&self) -> Vec<SensorInfo> {
        self.list.iter().map(Sensor::info).collect()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Sensor `i` now, °C (`NaN` when it does not answer).
    pub fn read(&self, i: usize, buf: &mut Buf) -> f32 {
        self.list
            .get(i)
            .and_then(|s| s.read(buf))
            .unwrap_or(f32::NAN)
    }

    /// Every sensor that reads a plausible temperature now.
    pub fn read_all(&self, buf: &mut Buf) -> Vec<TempInfo> {
        self.list
            .iter()
            .filter_map(|s| {
                Some(TempInfo {
                    id: s.id.clone(),
                    label: s.label.clone(),
                    c: s.read(buf)?,
                    max: s.max,
                })
            })
            .collect()
    }

    pub fn ids(&self) -> Vec<&str> {
        self.list.iter().map(|s| s.id.as_str()).collect()
    }
}

/// One fan input.
#[derive(Debug)]
pub struct Fan {
    pub id: String,
    pub label: String,
    source: Source,
}

impl Fan {
    fn read(&self, buf: &mut Buf) -> Option<f32> {
        // Some drivers report an unreadable tachometer as 65535 or more.
        self.source
            .read(buf)
            .and_then(parse_u64)
            .filter(|rpm| *rpm < 65_535)
            .map(|rpm| rpm as f32)
    }
}

/// Every fan found, by chip and input number.
#[derive(Debug, Default)]
pub struct Fans {
    list: Vec<Fan>,
}

/// `(n, input, label)` of a chip's `fan<n>_input` files, by `n`.
fn fan_inputs(dir: &Path) -> Vec<(u32, PathBuf, Option<String>)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(n) = name
            .strip_prefix("fan")
            .and_then(|r| r.strip_suffix("_input"))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let label = read_text(&dir.join(format!("fan{n}_label"))).filter(|l| !l.is_empty());
        found.push((n, entry.path(), label));
    }
    found.sort_by_key(|f| f.0);
    found
}

impl Fans {
    pub fn discover(root: &Root, buf: &mut Buf) -> Self {
        let chips = chips(root);
        let has: Vec<bool> = chips
            .iter()
            .map(|(_, dir)| !fan_inputs(dir).is_empty())
            .collect();
        let names = numbered(&chips, &has);
        let cards = gpu_cards(root);
        let mut list = Vec::new();
        for ((chip, dir), (prefix, pretty, n)) in chips.iter().zip(&names) {
            let card = card_of(&cards, dir);
            let found = fan_inputs(dir);
            let super_io = super_io(chip);
            let single = found.len() == 1;
            for (i, (num, path, label)) in found.into_iter().enumerate() {
                let name = label.clone().unwrap_or_else(|| format!("fan{num}"));
                let fan = Fan {
                    id: input_id(card, i == 0, single, &format!("{prefix}{n}"), &name),
                    label: match (&label, single) {
                        (Some(label), _) => format!("{pretty} ({label})"),
                        (None, true) => format!("{pretty} fan"),
                        (None, false) => format!("{pretty} fan {num}"),
                    },
                    source: Source::open(&path),
                };
                match fan.read(buf) {
                    // An empty header of the board's.
                    Some(rpm) if rpm == 0.0 && super_io => {}
                    Some(_) => list.push(fan),
                    None => {}
                }
            }
        }
        Fans { list }
    }

    pub fn infos(&self) -> Vec<SensorInfo> {
        self.list
            .iter()
            .map(|f| SensorInfo {
                id: f.id.clone(),
                label: f.label.clone(),
                max: None,
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn read(&self, i: usize, buf: &mut Buf) -> f32 {
        self.list
            .get(i)
            .and_then(|f| f.read(buf))
            .unwrap_or(f32::NAN)
    }

    pub fn ids(&self) -> Vec<&str> {
        self.list.iter().map(|f| f.id.as_str()).collect()
    }

    pub fn read_all(&self, buf: &mut Buf) -> Vec<FanInfo> {
        self.list
            .iter()
            .filter_map(|f| {
                Some(FanInfo {
                    id: f.id.clone(),
                    label: f.label.clone(),
                    rpm: f.read(buf)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_lowercase_words() {
        assert_eq!(slug("CPU Package"), "cpu-package");
        assert_eq!(slug("Package id 0"), "package-id-0");
        assert_eq!(slug("T_Sensor"), "t-sensor");
    }
}
