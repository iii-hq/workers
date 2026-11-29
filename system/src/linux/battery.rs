//! The battery: `/sys/class/power_supply/<name>/` of `type` `Battery` (not
//! a mouse's or a headset's, whose `scope` is `Device`). The sampler reads
//! `capacity`; the snapshot reads the rest: `status`, the time left
//! (`time_to_{empty,full}_now`, else energy or charge over the power or
//! current drawn), the health (full over design, in energy or charge) and
//! `cycle_count`.
//!
//! ACPI batteries answer `capacity` through the embedded controller, which
//! is slow: the sampler reads it with the other slow sensors.

use std::path::{Path, PathBuf};

use super::{Buf, Root, Source, parse_u64, read_text};
use crate::reading::BatteryInfo;

#[derive(Debug)]
pub struct Battery {
    dir: PathBuf,
    capacity: Source,
}

fn number(dir: &Path, name: &str) -> Option<u64> {
    read_text(&dir.join(name)).and_then(|t| t.parse().ok())
}

impl Battery {
    /// The system's battery, the first by name (`BAT0`), if it has one.
    pub fn find(root: &Root) -> Option<Self> {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.path("sys/class/power_supply"))
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|dir| {
                read_text(&dir.join("type")).as_deref() == Some("Battery")
                    && read_text(&dir.join("scope")).as_deref() != Some("Device")
                    && dir.join("capacity").exists()
            })
            .collect();
        dirs.sort();
        let dir = dirs.into_iter().next()?;
        Some(Self {
            capacity: Source::open(&dir.join("capacity")),
            dir,
        })
    }

    /// Percent charged.
    pub fn read(&self, buf: &mut Buf) -> Option<f32> {
        self.capacity
            .read(buf)
            .and_then(parse_u64)
            .map(|p| p.min(100) as f32)
    }

    pub fn details(&self, buf: &mut Buf) -> Option<BatteryInfo> {
        let pct = self.read(buf)?;
        let dir = &self.dir;
        let state = match read_text(&dir.join("status")).as_deref() {
            Some("Charging") => "charging",
            Some("Discharging") => "discharging",
            Some("Full") => "full",
            _ => "unknown",
        };
        // Energy in µWh and power in µW, or charge in µAh and current in µA.
        let (now, full, design, rate) = match number(dir, "energy_now") {
            Some(now) => (
                Some(now),
                number(dir, "energy_full"),
                number(dir, "energy_full_design"),
                number(dir, "power_now"),
            ),
            None => (
                number(dir, "charge_now"),
                number(dir, "charge_full"),
                number(dir, "charge_full_design"),
                number(dir, "current_now"),
            ),
        };
        let hours = |amount: Option<u64>| -> Option<u64> {
            let rate = rate.filter(|r| *r > 0)?;
            Some((amount? as f64 / rate as f64 * 3600.0).round() as u64)
        };
        let time_s = match state {
            "charging" => number(dir, "time_to_full_now")
                .or_else(|| hours(full.zip(now).map(|(f, n)| f.saturating_sub(n)))),
            "discharging" => number(dir, "time_to_empty_now").or_else(|| hours(now)),
            _ => None,
        };
        let health_pct = match (full, design) {
            (Some(full), Some(design)) if design > 0 => {
                Some((full as f64 / design as f64 * 100.0) as f32)
            }
            _ => None,
        };
        Some(BatteryInfo {
            pct,
            state,
            time_s,
            health_pct,
            // Batteries that do not count report 0.
            cycles: number(dir, "cycle_count")
                .filter(|c| *c > 0)
                .and_then(|c| u32::try_from(c).ok()),
        })
    }
}
