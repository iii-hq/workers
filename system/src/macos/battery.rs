//! The battery: IOKit's `AppleSmartBattery` service, whose properties the
//! power manager keeps current. Desktops have the service too, with
//! `BatteryInstalled` false. The sampler reads `CurrentCapacity` over
//! `MaxCapacity` (a percent already on Apple Silicon, mAh on Intel); the
//! snapshot reads the rest: charging state, time left, health and cycles.

use super::iokit::{Io, Key};
use crate::reading::BatteryInfo;

/// What IOKit says of the battery, before it is turned into figures.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Raw {
    pub current: Option<u64>,
    pub max: Option<u64>,
    pub charging: Option<bool>,
    pub full: Option<bool>,
    pub external: Option<bool>,
    /// Minutes; 65535 means not known yet.
    pub to_full: Option<u64>,
    pub to_empty: Option<u64>,
    /// mAh the battery holds now when full (Apple Silicon reports it raw;
    /// Intel in `MaxCapacity`), and what it held new.
    pub full_mah: Option<u64>,
    pub design_mah: Option<u64>,
    pub cycles: Option<u64>,
}

impl Raw {
    pub fn percent(&self) -> Option<f32> {
        let max = self.max.filter(|m| *m > 0)?;
        Some((self.current? as f32 * 100.0 / max as f32).min(100.0))
    }

    pub fn info(&self) -> Option<BatteryInfo> {
        let pct = self.percent()?;
        let state = if self.full == Some(true) {
            "full"
        } else if self.charging == Some(true) {
            "charging"
        } else if self.external == Some(false) {
            "discharging"
        } else {
            // On power, not charging: held below full to spare the cells.
            "unknown"
        };
        let minutes = |m: Option<u64>| m.filter(|m| *m > 0 && *m < 65_535).map(|m| m * 60);
        let time_s = match state {
            "charging" => minutes(self.to_full),
            "discharging" => minutes(self.to_empty),
            _ => None,
        };
        // Intel Macs report `MaxCapacity` in mAh; Apple Silicon in percent.
        let full = self.full_mah.or(self.max.filter(|m| *m > 100));
        let health_pct = match (full, self.design_mah) {
            (Some(full), Some(design)) if design > 0 => {
                Some((full as f32 * 100.0 / design as f32).min(150.0))
            }
            _ => None,
        };
        Some(BatteryInfo {
            pct,
            state,
            time_s,
            health_pct,
            cycles: self.cycles.filter(|c| *c > 0).map(|c| c as u32),
        })
    }
}

struct Keys {
    current: Key,
    max: Key,
    charging: Key,
    full: Key,
    external: Key,
    to_full: Key,
    to_empty: Key,
    raw_max: Key,
    design: Key,
    cycles: Key,
}

pub struct Battery {
    service: Io,
    keys: Keys,
}

impl Battery {
    /// The Mac's battery, if one is installed.
    pub fn find() -> Option<Self> {
        let installed = Key::new("BatteryInstalled");
        let service = Io::services(c"AppleSmartBattery").into_iter().find(|s| {
            s.property(&installed)
                .and_then(|v| v.value().bool())
                .unwrap_or(false)
        })?;
        Some(Self {
            service,
            keys: Keys {
                current: Key::new("CurrentCapacity"),
                max: Key::new("MaxCapacity"),
                charging: Key::new("IsCharging"),
                full: Key::new("FullyCharged"),
                external: Key::new("ExternalConnected"),
                to_full: Key::new("AvgTimeToFull"),
                to_empty: Key::new("AvgTimeToEmpty"),
                raw_max: Key::new("AppleRawMaxCapacity"),
                design: Key::new("DesignCapacity"),
                cycles: Key::new("CycleCount"),
            },
        })
    }

    fn number(&self, key: &Key) -> Option<u64> {
        self.service.property(key).and_then(|v| v.value().u64())
    }

    fn flag(&self, key: &Key) -> Option<bool> {
        self.service.property(key).and_then(|v| v.value().bool())
    }

    /// Percent charged: two properties.
    pub fn read(&self) -> Option<f32> {
        Raw {
            current: self.number(&self.keys.current),
            max: self.number(&self.keys.max),
            ..Raw::default()
        }
        .percent()
    }

    pub fn details(&self) -> Option<BatteryInfo> {
        let k = &self.keys;
        Raw {
            current: self.number(&k.current),
            max: self.number(&k.max),
            charging: self.flag(&k.charging),
            full: self.flag(&k.full),
            external: self.flag(&k.external),
            to_full: self.number(&k.to_full),
            to_empty: self.number(&k.to_empty),
            full_mah: self.number(&k.raw_max),
            design_mah: self.number(&k.design),
            cycles: self.number(&k.cycles),
        }
        .info()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apple_silicon_battery_discharging() {
        let raw = Raw {
            current: Some(76),
            max: Some(100),
            charging: Some(false),
            full: Some(false),
            external: Some(false),
            to_full: Some(65_535),
            to_empty: Some(312),
            full_mah: Some(4_382),
            design_mah: Some(4_563),
            cycles: Some(211),
        };
        let info = raw.info().unwrap();
        assert_eq!(info.pct, 76.0);
        assert_eq!(info.state, "discharging");
        assert_eq!(info.time_s, Some(312 * 60));
        assert!((info.health_pct.unwrap() - 96.03).abs() < 0.01);
        assert_eq!(info.cycles, Some(211));
    }

    #[test]
    fn an_intel_battery_charging_in_mah() {
        let raw = Raw {
            current: Some(2_500),
            max: Some(5_000),
            charging: Some(true),
            external: Some(true),
            to_full: Some(65_535),
            design_mah: Some(6_000),
            ..Raw::default()
        };
        let info = raw.info().unwrap();
        assert_eq!(info.pct, 50.0);
        assert_eq!(info.state, "charging");
        assert_eq!(info.time_s, None);
        assert!((info.health_pct.unwrap() - 83.33).abs() < 0.01);
        assert_eq!(info.cycles, None);
    }

    #[test]
    fn held_on_power_and_full() {
        let held = Raw {
            current: Some(80),
            max: Some(100),
            charging: Some(false),
            external: Some(true),
            ..Raw::default()
        };
        assert_eq!(held.info().unwrap().state, "unknown");
        let full = Raw {
            full: Some(true),
            ..held
        };
        assert_eq!(full.info().unwrap().state, "full");
        assert_eq!(Raw::default().info(), None);
    }
}
