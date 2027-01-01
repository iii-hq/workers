//! What is written down of a machine: our leases on its devices, which it knows
//! nothing of itself, and the name its helper knows this server by.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::MachineConfig;
use crate::file;
use crate::hub::HubDevice;
use crate::models::Platform;
use crate::source::Lease;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Notes {
    /// Whose helper it is there: another server has one of its own.
    pub owner: String,
    /// How it is reached, for when the settings don't say it any more.
    #[serde(default)]
    pub machine: Option<MachineConfig>,
    /// A helper of ours was started there.
    #[serde(default)]
    pub helper: bool,
    /// By the name the asker gave each.
    #[serde(default)]
    pub leases: BTreeMap<String, Kept>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Kept {
    /// What the hub calls it now.
    pub device: String,
    /// What it is called whether it runs or not.
    pub home: String,
    pub name: String,
    pub platform: Platform,
    pub version: String,
    /// The chat it is for.
    pub label: String,
    /// We started it. Else it ran before.
    pub started: bool,
    pub stage: Stage,
    renewed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    Starting,
    There,
    /// Nobody gets it, and it may run because of us: to be shut down.
    Leaving,
}

/// A device's name that stays: an emulator's id is its serial while it runs.
pub(super) fn home(device: &HubDevice) -> &str {
    if device.platform == Platform::Android && !device.physical {
        &device.name
    } else {
        &device.id
    }
}

/// `iOS 27.0` and `Android 16.0` as the number alone.
pub(super) fn version(device: &HubDevice) -> String {
    let version = device.version.as_str();
    let number = ["iOS", "Android"]
        .iter()
        .find_map(|system| version.strip_prefix(system))
        .unwrap_or(version);
    number.trim().to_string()
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_millis() as u64
}

impl Kept {
    pub fn new(device: &HubDevice, label: &str) -> Self {
        Self {
            device: device.id.clone(),
            home: home(device).to_string(),
            name: device.name.clone(),
            platform: device.platform,
            version: version(device),
            label: label.to_string(),
            started: !device.booted,
            stage: Stage::Starting,
            renewed_ms: now_ms(),
        }
    }

    pub fn renew(&mut self) {
        self.renewed_ms = now_ms();
    }

    /// Nobody renewed it for so long. A clock that was set back makes it no
    /// older.
    pub fn left_alone(&self, long: Duration) -> bool {
        u128::from(now_ms().saturating_sub(self.renewed_ms)) >= long.as_millis()
    }

    pub fn lease(&self, name: &str) -> Lease {
        Lease {
            id: name.to_string(),
            platform: self.platform.as_str().to_string(),
            device: self.name.clone(),
            os: self.version.clone(),
            udid: Some(self.device.clone()),
            label: Some(self.label.clone()).filter(|label| !label.is_empty()),
        }
    }
}

impl Notes {
    /// What was noted, or the beginning of it.
    pub fn read(file: &Path) -> Result<Self, String> {
        let trouble = |_| {
            format!(
                "the note of what this server opened there can't be read; look at {}, or remove \
                 it and shut those devices down yourself",
                file.display()
            )
        };
        if let Some(notes) = file::read(file).map_err(trouble)? {
            return Ok(notes);
        }
        let notes = Self {
            owner: owner().map_err(|_| "this server has no random numbers")?,
            machine: None,
            helper: false,
            leases: BTreeMap::new(),
        };
        notes.write(file)?;
        Ok(notes)
    }

    pub fn write(&self, file: &Path) -> Result<(), String> {
        file::write(file, self)
            .map_err(|_| "could not note what this server opened on that machine".to_string())
    }
}

/// 24 hexadecimal digits: part of a folder's name there.
fn owner() -> std::io::Result<String> {
    let mut bytes = [0; 12];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
