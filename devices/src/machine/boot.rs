//! Starting and shutting down the devices of a machine, as T3 Code does it.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use super::list::{LOOK_AGAIN, Now};
use super::notes::Kept;
use super::{Machine, Stage, TOLD_FOR};
use crate::hub::{Hub, HubDevice, Warm, away, is_serial};
use crate::models::Platform;
use crate::source::{Failure, other};
use crate::ssh::Broke;

/// While its machine can't be reached, a start is tried again for so long.
const TRIED_FOR: Duration = Duration::from_secs(5 * 60);
/// Android itself comes up after its emulator.
const UP_WITHIN: Duration = Duration::from_secs(2 * 60);
const WARM_WITHIN: Duration = Duration::from_secs(60);
const WARM_AGAIN: Duration = Duration::from_secs(2);
const ADB_WITHIN: Duration = Duration::from_secs(10);

/// Look now and then whether something is to be shut down, or was being started
/// when this worker ended. Keeps the machine alive no longer than its users do.
pub(super) async fn tend(machine: Weak<Machine>, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        let Some(machine) = machine.upgrade() else {
            return;
        };
        for (name, _) in machine.overdue() {
            if let Err(why) = machine.release(&name).await {
                tracing::warn!(%why, "a device nobody uses was not shut down yet");
            }
        }
        let mut state = machine.state();
        state.failed.retain(|_, (_, at)| at.elapsed() < TOLD_FOR);
        drop(state);
        machine.start_what_waits();
    }
}

impl Machine {
    fn start_what_waits(&self) {
        let waits = |kept: &Kept| kept.stage == Stage::Starting;
        let state = self.state();
        let leases = state.notes.leases.iter().filter(|(_, kept)| waits(kept));
        let names: Vec<String> = leases.map(|(name, _)| name.clone()).collect();
        drop(state);
        for name in names {
            self.start(&name, false);
        }
    }

    /// Have a lease's device started, unless somebody is at it. `fresh`: it was
    /// noted just now, so nobody began before.
    pub(super) fn start(&self, name: &str, fresh: bool) {
        let mut state = self.state();
        let waits = state
            .notes
            .leases
            .get(name)
            .is_some_and(|k| k.stage == Stage::Starting);
        if waits
            && state.starting.insert(name.to_string())
            && let Some(me) = self.me.upgrade()
        {
            tokio::spawn(me.bring(name.to_string(), fresh));
        }
    }

    async fn bring(self: Arc<Self>, name: String, fresh: bool) {
        let Some(kept) = self.kept(&name) else {
            return;
        };
        let since = Instant::now();
        let mut again = !fresh;
        let ended = loop {
            match self.boot(&name, &kept, again).await {
                // The line broke: it may have begun all the same.
                Err(Failure::Unreachable(_)) if since.elapsed() < TRIED_FOR => {
                    again = true;
                    tokio::time::sleep(self.pace.again).await;
                }
                ended => break ended,
            }
        };
        match ended {
            Ok(device) => self.note(|notes| {
                if let Some(kept) = notes.leases.get_mut(&name) {
                    kept.device = device;
                    kept.stage = Stage::There;
                    kept.renew();
                }
            }),
            Err(why) => self.did_not_come(&name, why).await,
        }
        self.state().starting.remove(&name);
        self.changed.notify_waiters();
    }

    /// Nothing stays running that nobody gets.
    async fn did_not_come(&self, name: &str, why: Failure) {
        let Some(kept) = self.kept(name) else {
            return;
        };
        self.note(|notes| {
            if let Some(kept) = notes.leases.get_mut(name) {
                kept.stage = Stage::Leaving;
            }
        });
        let failed = (why, Instant::now());
        self.state().failed.insert(name.to_string(), failed);
        // Whoever waits hears of it now; the rest can take a while.
        self.changed.notify_waiters();
        let off = !kept.started
            || match self.hub().await {
                Ok(hub) => self.shut_down(&hub, &kept).await.is_ok(),
                Err(_) => false,
            };
        if off {
            self.forget(name);
        }
    }

    /// Start a device, and see to it that it can be used: what it is called now.
    async fn boot(&self, name: &str, kept: &Kept, again: bool) -> Result<String, Failure> {
        let hub = self.hub().await?;
        let mut ours = kept.started;
        let device = match self.look_at(&hub, kept).await? {
            Now::On(device) => {
                // Nobody here began yet, so somebody there did.
                if ours && !again {
                    ours = false;
                    self.note(|notes| {
                        if let Some(kept) = notes.leases.get_mut(name) {
                            kept.started = false;
                        }
                    });
                }
                device
            }
            // It ran when it was asked for.
            Now::Unsure if !kept.started => kept.device.clone(),
            Now::Off if !kept.started => {
                return Err(other(
                    "this device was shut down on its machine; open it again",
                ));
            }
            _ => match self.is_coming(&hub, kept, again).await? {
                Some(device) => device,
                None => self.boot_now(&hub, kept).await?,
            },
        };
        match kept.platform {
            Platform::Ios => hub.attach(&device).await?,
            Platform::Android if ours && is_serial(&device) => {
                if self.is_up(&device).await? {
                    self.warm(&hub, &device).await?;
                }
            }
            Platform::Android => {}
        }
        Ok(device)
    }

    /// A device whose start began just before the line broke isn't listed as
    /// running at once, and to start it again would fail.
    async fn is_coming(
        &self,
        hub: &Hub,
        kept: &Kept,
        again: bool,
    ) -> Result<Option<String>, Failure> {
        let until = Instant::now() + self.pace.listed;
        while again && Instant::now() < until {
            tokio::time::sleep(LOOK_AGAIN).await;
            if let Now::On(device) = self.look_at(hub, kept).await? {
                return Ok(Some(device));
            }
        }
        Ok(None)
    }

    async fn boot_now(&self, hub: &Hub, kept: &Kept) -> Result<String, Failure> {
        let device = HubDevice {
            id: kept.home.clone(),
            name: kept.name.clone(),
            version: String::new(),
            platform: kept.platform,
            booted: false,
            physical: false,
        };
        let failed = match hub.boot(&device).await {
            Ok(device) => return Ok(device),
            Err(failed) => failed,
        };
        // The hub gave up waiting, and the emulator runs on. `adb` can stop it
        // only once it knows it.
        if let Some(serial) = &failed.left {
            let until = Instant::now() + self.pace.listed;
            while self.is_listed(serial).await != Some(true) && Instant::now() < until {
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            let _ = hub.shutdown(Platform::Android, serial).await;
        }
        Err(failed.why)
    }

    /// Wait until Android is up. False when that takes too long: it can be
    /// looked at all the same.
    async fn is_up(&self, serial: &str) -> Result<bool, Failure> {
        let until = Instant::now() + UP_WITHIN;
        let ask = [
            "adb",
            "-s",
            serial,
            "shell",
            "getprop",
            "sys.boot_completed",
        ];
        while Instant::now() < until {
            match self.command(&ask, None, ADB_WITHIN).await {
                Ok(said) if said.trim_ascii() == b"1" => return Ok(true),
                Err(Broke::Ended { .. }) if self.is_gone(serial).await => return Err(ended()),
                Err(Broke::Ssh(why)) => return Err(why.failure(&self.name())),
                _ => tokio::time::sleep(LOOK_AGAIN).await,
            }
        }
        Ok(false)
    }

    /// The first picture takes longest. Without one, the device can still be
    /// used, and its picture asked for again.
    async fn warm(&self, hub: &Hub, serial: &str) -> Result<(), Failure> {
        let until = Instant::now() + WARM_WITHIN;
        let mut failures = 0;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match hub.warm(serial, left).await {
                Ok(Warm::Ready | Warm::Unknown) | Err(_) => return Ok(()),
                Ok(Warm::CoolingDown) => {}
                Ok(Warm::Failed) => failures += 1,
            }
            if self.is_gone(serial).await {
                return Err(ended());
            }
            if failures >= 2 {
                return Ok(());
            }
            tokio::time::sleep(WARM_AGAIN).await;
        }
        Ok(())
    }

    /// Shut a device down that we started. Another one can have its serial by
    /// now, so it is looked up first.
    pub(super) async fn shut_down(&self, hub: &Hub, kept: &Kept) -> Result<(), Failure> {
        let device = match self.look_at(hub, kept).await? {
            Now::On(device) => device,
            Now::Off => return Ok(()),
            Now::Unsure => return Err(away()),
        };
        let Err(why) = hub.shutdown(kept.platform, &device).await else {
            return Ok(());
        };
        // It can be off all the same, or have been before.
        match self.look_at(hub, kept).await {
            Ok(Now::Off) => Ok(()),
            _ => Err(why),
        }
    }
}

fn ended() -> Failure {
    other("the emulator ended while it was starting; start it once on its machine to see why")
}
