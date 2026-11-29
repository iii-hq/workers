//! Temperatures: `/sys/class/hwmon/*`, and `/sys/class/thermal` when no
//! hwmon chip is the CPU's.
//!
//! The CPU sensor (the `temp` series) is the first of: `k10temp` or
//! `zenpower` `Tdie`/`Tctl` (AMD), `coretemp` `Package id 0` (Intel),
//! `cpu_thermal` (ARM boards), else a thermal zone of type `x86_pkg_temp`
//! or an ARM `cpu`/`soc` zone. Every other sensor is in the snapshot's
//! `temps`: NVMe `Composite`, the GPU's `edge`/`junction`/`mem`, memory
//! modules (`spd5118`, `jc42`), the board.

use std::path::{Path, PathBuf};

use super::{Buf, Root, Source, millidegrees, parse_i64, read_text};
use crate::reading::TempInfo;

/// One temperature input.
#[derive(Debug)]
pub struct Sensor {
    pub id: String,
    pub label: String,
    source: Source,
}

impl Sensor {
    fn read(&self, buf: &mut Buf) -> Option<f32> {
        millidegrees(self.source.read(buf).and_then(parse_i64))
    }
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
    pub fn discover(root: &Root) -> Self {
        let chips = chips(root);
        let mut cpu: Option<Sensor> = None;
        let mut list = Vec::new();
        let mut seen: Vec<(String, u32)> = Vec::new();
        for (chip, dir) in &chips {
            let (prefix, pretty) = kind(chip);
            let n = match seen.iter_mut().find(|(p, _)| p == prefix) {
                Some((_, count)) => {
                    *count += 1;
                    *count - 1
                }
                None => {
                    seen.push((prefix.to_string(), 1));
                    0
                }
            };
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
                let sensor = Sensor {
                    id: if single {
                        format!("{prefix}{n}")
                    } else {
                        format!("{prefix}{n}-{}", slug(&name))
                    },
                    label: match &label {
                        Some(label) => format!("{pretty} ({label})"),
                        None => pretty.to_string(),
                    },
                    source: Source::open(&path),
                };
                if own == Some(i) {
                    cpu = Some(Sensor {
                        id: "cpu".into(),
                        ..sensor
                    });
                } else {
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

    pub fn read_cpu(&self, buf: &mut Buf) -> Option<f32> {
        self.cpu()?.read(buf)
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
                })
            })
            .collect()
    }

    pub fn ids(&self) -> Vec<&str> {
        self.list.iter().map(|s| s.id.as_str()).collect()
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
