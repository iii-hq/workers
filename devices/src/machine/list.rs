//! What is on a machine now, and what became of a device of ours.

use std::time::Duration;

use super::notes::{Kept, home};
use super::{Machine, Stage};
use crate::hub::{Hub, HubDevice, HubList};
use crate::models::Platform;
use crate::source::Failure;

/// `adb` can lose sight of an emulator for a moment: only one that is missing
/// twice is off.
pub(super) const LOOK_AGAIN: Duration = Duration::from_millis(1_500);
const TOOL_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Now {
    /// It runs, and is called this.
    On(String),
    Off,
    /// The machine couldn't say.
    Unsure,
}

fn now(list: &HubList, kept: &Kept) -> Now {
    let unsure = match kept.platform {
        Platform::Ios => list.ios_unsure,
        Platform::Android => list.android_unsure,
    };
    let mut same = list
        .devices
        .iter()
        .filter(|d| d.platform == kept.platform && !d.physical && home(d) == kept.home);
    match same.find(|device| device.booted) {
        Some(device) => Now::On(device.id.clone()),
        None if unsure => Now::Unsure,
        None => Now::Off,
    }
}

impl Machine {
    /// Everything there. The hub leaves out emulators that never ran; their
    /// names come from the emulator itself.
    pub(super) async fn list(&self, hub: &Hub) -> Result<HubList, Failure> {
        let mut list = hub.list().await?;
        if list.android_unsure {
            tracing::warn!(machine = self.name(), "could not list its emulators");
            return Ok(list);
        }
        if !self.has(Platform::Android) {
            return Ok(list);
        }
        let named = self.command(&["emulator", "-list-avds"], None, TOOL_WITHIN);
        let Ok(named) = named.await else {
            tracing::warn!(
                machine = self.name(),
                "could not list emulators that are off"
            );
            return Ok(list);
        };
        for name in String::from_utf8_lossy(&named).lines().map(str::trim) {
            // Newer versions write notices among the names, which have no blanks.
            let is_name = !name.is_empty() && !name.contains(char::is_whitespace);
            let is_new = !list
                .devices
                .iter()
                .any(|d| d.platform == Platform::Android && d.name == name);
            if is_name && is_new {
                list.devices.push(HubDevice {
                    id: name.to_string(),
                    name: name.to_string(),
                    version: String::new(),
                    platform: Platform::Android,
                    booted: false,
                    physical: false,
                });
            }
        }
        Ok(list)
    }

    fn has(&self, platform: Platform) -> bool {
        let state = self.state();
        let platforms = state.link.iter().flat_map(|link| &link.platforms);
        let mut there = platforms.filter(|p| p.missing.is_none());
        there.any(|p| p.platform == platform.as_str())
    }

    /// How a device of ours is.
    pub(super) async fn look_at(&self, hub: &Hub, kept: &Kept) -> Result<Now, Failure> {
        match now(&hub.list().await?, kept) {
            Now::Off => {}
            other => return Ok(other),
        }
        tokio::time::sleep(LOOK_AGAIN).await;
        Ok(now(&hub.list().await?, kept))
    }

    /// Whether a device that was there still is: somebody can shut it down over
    /// there.
    pub(super) async fn still_there(&self, name: &str) -> Result<(), Failure> {
        let kept = self.there(name)?;
        let hub = self.hub().await?;
        match self.look_at(&hub, &kept).await? {
            Now::On(id) if id != kept.device => self.note(|notes| {
                if let Some(kept) = notes.leases.get_mut(name) {
                    kept.device = id;
                }
            }),
            Now::On(_) | Now::Unsure => {}
            Now::Off => {
                self.forget(name);
                return Err(Failure::LeaseEnded);
            }
        }
        Ok(())
    }

    /// Whether `adb` lost sight of an emulator for good.
    pub(super) async fn is_gone(&self, serial: &str) -> bool {
        for look in 0..2 {
            if look > 0 {
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            if self.is_listed(serial).await != Some(false) {
                return false;
            }
        }
        true
    }

    /// `None` when `adb` didn't say.
    pub(super) async fn is_listed(&self, serial: &str) -> Option<bool> {
        let said = self.command(&["adb", "devices"], None, TOOL_WITHIN).await;
        let said = said.ok()?;
        let said = String::from_utf8_lossy(&said);
        let mut serials = said.lines().filter_map(|l| l.split_whitespace().next());
        Some(serials.any(|s| s == serial))
    }

    /// The leases that are to end by themselves.
    pub(super) fn overdue(&self) -> Vec<(String, Kept)> {
        let state = self.state();
        let due = state
            .notes
            .leases
            .iter()
            .filter(|(_, kept)| match kept.stage {
                Stage::Starting => false,
                Stage::There => kept.left_alone(self.pace.left_alone),
                Stage::Leaving => true,
            });
        due.map(|(name, kept)| (name.clone(), kept.clone()))
            .collect()
    }
}
