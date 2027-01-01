//! A machine over SSH: a Mac or a Linux computer with simulators and emulators
//! of its own, as T3 Code uses one.
//!
//! They are somebody's own devices. So nothing is made or deleted here: one that
//! is off is started and shut down again, and one that ran before is only let
//! go of. The machine knows no leases. They are ours alone, and are written
//! down before anything is started for them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::commands::{self, Do};
use crate::config::MachineConfig;
use crate::hub::Hub;
use crate::models::{Model, Platform};
use crate::source::{Closing, Failure, Input, Lease, Picture, PlatformThere, Progress, other};
use crate::ssh::{Broke, Ssh, Tunnel, quoted};

mod boot;
mod helper;
mod list;
mod notes;
mod reach;

use notes::{Kept, Notes, Stage, home, version};

const SAME: &str = "this is the same machine; its devices are listed already";
const PLUGGED_IN: &str = "Plugged in there, can't be used from here yet";

const COMMAND_WITHIN: Duration = Duration::from_secs(60);
/// More than any picture of a screen.
const MOST: usize = 64 * 1024 * 1024;
/// How long one question for a device on its way may take.
const LONGEST_WAIT: Duration = Duration::from_secs(50);
/// Why a device didn't start is told for this long.
const TOLD_FOR: Duration = Duration::from_secs(10 * 60);

/// How often things are looked at, and how long they are left alone.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// Whether the helper answers.
    pub health: Duration,
    /// The first rest before a new connection. The next ones are longer.
    pub again: Duration,
    /// What has to be closed or shut down.
    pub look: Duration,
    /// A lease nobody renewed for so long is over.
    pub left_alone: Duration,
    /// `adb` hears of a new emulator within this time, and `simctl` of a
    /// simulator.
    pub listed: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            health: Duration::from_secs(10),
            again: Duration::from_secs(1),
            look: Duration::from_secs(30),
            // A lease is renewed for 15 minutes after its device was used: 30
            // together.
            left_alone: Duration::from_secs(15 * 60),
            listed: Duration::from_secs(30),
        }
    }
}

struct Link {
    hub: Hub,
    /// Its `ssh` ends with it.
    tunnel: Tunnel,
    number: u64,
    platforms: Vec<PlatformThere>,
}

struct State {
    /// What the person calls it now.
    name: String,
    notes: Notes,
    link: Option<Link>,
    /// How many connections there were.
    links: u64,
    /// It isn't in the settings any more.
    retired: bool,
    /// It has what the helper needs.
    probed: bool,
    /// It was tried a moment ago: until when nobody tries again, and why not.
    resting: Option<(Instant, Failure)>,
    /// The leases whose device somebody is starting now.
    starting: HashSet<String>,
    failed: HashMap<String, (Failure, Instant)>,
}

pub struct Machine {
    ssh: Ssh,
    file: PathBuf,
    pace: Pace,
    /// For what goes on after a call.
    me: Weak<Self>,
    state: Mutex<State>,
    /// Every step towards the machine, one at a time.
    step: AsyncMutex<()>,
    /// A device came, or didn't.
    changed: Notify,
}

/// Stable, as it names a file: another address is another machine.
fn place(config: &MachineConfig) -> u64 {
    let port = config.port.map(|port| port.to_string()).unwrap_or_default();
    let parts = [
        &config.target,
        &port,
        config.identity_file.as_ref().unwrap_or(&port),
    ];
    let bytes = parts.iter().flat_map(|part| part.bytes().chain([0]));
    // FNV-1a.
    bytes.fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Machine {
    /// Nothing is connected yet. `ssh` is the program, `folder` where its notes
    /// are.
    pub fn new(
        config: &MachineConfig,
        folder: &Path,
        ssh: impl Into<PathBuf>,
        pace: Pace,
    ) -> Result<Arc<Self>, String> {
        let file = folder.join(format!("{}-{:016x}.json", config.id, place(config)));
        let mut notes = Notes::read(&file)?;
        notes.machine = Some(config.clone());
        let identity_file = config.identity_file.as_deref();
        let machine = Arc::new_cyclic(|me| Self {
            ssh: Ssh::new(ssh, &config.target, config.port, identity_file),
            file,
            pace,
            me: me.clone(),
            state: Mutex::new(State {
                name: config.name.clone(),
                notes,
                link: None,
                links: 0,
                retired: false,
                probed: false,
                resting: None,
                starting: HashSet::new(),
                failed: HashMap::new(),
            }),
            step: AsyncMutex::default(),
            changed: Notify::new(),
        });
        tokio::spawn(boot::tend(Arc::downgrade(&machine), pace.look));
        Ok(machine)
    }

    /// The machines something was noted of that `known` doesn't have: they left
    /// the settings, or are reached in another way now, while this worker was
    /// away. What it opened there goes back, and its helper is ended.
    pub fn left_behind(
        known: &[MachineConfig],
        folder: &Path,
        ssh: impl Into<PathBuf>,
        pace: Pace,
    ) -> Vec<(MachineConfig, Arc<Self>)> {
        let ssh = ssh.into();
        let mut left = Vec::new();
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = entry.path();
            if file.extension().is_none_or(|kind| kind != "json") {
                continue;
            }
            let config = match crate::file::read::<Notes>(&file) {
                Ok(notes) => notes.and_then(|notes| notes.machine),
                Err(error) => {
                    tracing::warn!(%error, file = %file.display(), "can't tell what is open there");
                    None
                }
            };
            let Some(config) = config else {
                continue;
            };
            if known
                .iter()
                .any(|k| k.id == config.id && k.same_place(&config))
            {
                continue;
            }
            match Self::new(&config, folder, &ssh, pace) {
                Ok(machine) => {
                    // Nobody waits for what was on its way.
                    machine.note(|notes| {
                        for kept in notes.leases.values_mut() {
                            if kept.stage == Stage::Starting {
                                kept.stage = Stage::Leaving;
                            }
                        }
                    });
                    machine.clone().retire();
                    left.push((config, machine));
                }
                Err(why) => tracing::warn!(%why, "what is open on a machine of before"),
            }
        }
        left
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn name(&self) -> String {
        self.state().name.clone()
    }

    pub fn rename(&self, name: &str) {
        self.state().name = name.to_string();
    }

    /// Change the notes. When that can't be written down, it isn't changed.
    fn noted<T>(&self, change: impl FnOnce(&mut Notes) -> T) -> Result<T, String> {
        let mut state = self.state();
        let before = state.notes.clone();
        let out = change(&mut state.notes);
        if let Err(why) = state.notes.write(&self.file) {
            state.notes = before;
            return Err(why);
        }
        Ok(out)
    }

    /// The same for what is so, noted or not.
    fn note(&self, change: impl FnOnce(&mut Notes)) {
        let mut state = self.state();
        change(&mut state.notes);
        if let Err(error) = state.notes.write(&self.file) {
            tracing::warn!(%error, "a machine's devices");
        }
    }

    fn kept(&self, name: &str) -> Option<Kept> {
        self.state().notes.leases.get(name).cloned()
    }

    /// A lease whose device is there.
    fn there(&self, name: &str) -> Result<Kept, Failure> {
        let kept = self.kept(name).filter(|kept| kept.stage == Stage::There);
        kept.ok_or(Failure::LeaseEnded)
    }

    /// The same before something is done to it: another emulator can have got its
    /// serial since.
    async fn itself(&self, name: &str) -> Result<Kept, Failure> {
        if self.there(name)?.platform == Platform::Android {
            self.still_there(name).await?;
        }
        self.there(name)
    }

    /// The device's id among [`Self::models`].
    pub fn home_of(&self, name: &str) -> Option<String> {
        self.kept(name).map(|kept| kept.home)
    }

    /// Something of ours is there, and nothing leads to it now.
    pub fn is_reconnecting(&self) -> bool {
        let state = self.state();
        let gone = state.link.as_ref().is_none_or(|link| link.tunnel.is_over());
        gone && !state.notes.leases.is_empty()
    }

    // ── what can be opened ──────────────────────────────────────────────

    /// Every simulator, emulator and phone there, one by one.
    pub async fn models(&self) -> Result<Vec<Model>, Failure> {
        let hub = self.hub().await?;
        let there = self.list(&hub).await?;
        if there.devices.is_empty() && (there.ios_unsure || there.android_unsure) {
            return Err(other(format!(
                "the machine '{}' couldn't list its devices; check `xcrun simctl list` and \
                 `avdmanager list avd` there",
                self.name()
            )));
        }
        let each = there.devices.iter().map(|device| Model {
            platform: device.platform,
            name: device.name.clone(),
            version: version(device),
            id: Some(home(device).to_string()),
            running: device.booted,
            phone: false,
            closed_to_us: device.physical.then(|| PLUGGED_IN.to_string()),
        });
        Ok(each.collect())
    }

    // ── our leases ──────────────────────────────────────────────────────

    /// Take a device and have it started. What is allowed is decided by what the
    /// machine says of it, not by what the caller does.
    pub async fn ask(&self, model: &Model, label: &str, name: &str) -> Result<String, Failure> {
        if self.kept(name).is_some() {
            self.start(name, false);
            return Ok(name.to_string());
        }
        let hub = self.hub().await?;
        let there = self.list(&hub).await?;
        let wanted = |device: &&crate::hub::HubDevice| {
            device.platform == model.platform
                && match &model.id {
                    Some(id) => home(device) == id,
                    None => device.name == model.name,
                }
        };
        let Some(device) = there.devices.iter().find(wanted) else {
            return Err(other(
                "that device isn't there any more: see devices::models",
            ));
        };
        if device.physical {
            return Err(other(PLUGGED_IN));
        }
        let kept = Kept::new(device, label);
        // Looked up and noted in one go: of two wishes one is first.
        let noted = self.noted(|notes| {
            let same = |other: &&Kept| (other.platform, &other.home) == (kept.platform, &kept.home);
            if let Some(other) = notes.leases.values().find(same) {
                return Err(taken(other));
            }
            notes.leases.insert(name.to_string(), kept);
            Ok(())
        });
        noted.map_err(other)?.map_err(other)?;
        self.start(name, true);
        Ok(name.to_string())
    }

    /// How far a device is. With `wait` it answers when it came or didn't, or
    /// after a while.
    pub async fn progress(&self, name: &str, wait: bool) -> Result<Progress, Failure> {
        let until = tokio::time::Instant::now() + LONGEST_WAIT;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // From here on, so that nothing is missed in between.
            changed.as_mut().enable();
            if let Some((why, _)) = self.state().failed.get(name) {
                return Ok(Progress::Failed(why.clone()));
            }
            match self.kept(name) {
                None => return Err(Failure::Unknown),
                Some(kept) if kept.stage == Stage::There => {
                    return Ok(Progress::Granted(kept.lease(name)));
                }
                // After a restart nobody is at it yet.
                Some(_) => self.start(name, false),
            }
            if !wait || tokio::time::timeout_at(until, changed).await.is_err() {
                return Ok(Progress::Preparing);
            }
        }
    }

    /// One that is being started comes first, and goes back then.
    pub fn cancel(&self, name: &str) -> bool {
        self.kept(name).is_none()
    }

    pub async fn renew(&self, name: &str) -> Result<(), Failure> {
        self.there(name)?;
        self.note(|notes| {
            if let Some(kept) = notes.leases.get_mut(name) {
                kept.renew();
            }
        });
        self.still_there(name).await
    }

    /// Shut it down if we started it, or let go of it.
    pub async fn release(&self, name: &str) -> Result<(), Failure> {
        let kept = self.kept(name).ok_or(Failure::LeaseEnded)?;
        if kept.stage == Stage::Starting {
            return Err(other(
                "this device is still starting; close it once it is there",
            ));
        }
        if kept.started {
            let hub = self.hub().await?;
            self.shut_down(&hub, &kept).await?;
        }
        self.forget(name);
        Ok(())
    }

    fn forget(&self, name: &str) {
        self.note(|notes| {
            notes.leases.remove(name);
        });
        self.changed.notify_waiters();
    }

    pub fn held(&self) -> Vec<String> {
        let state = self.state();
        let there = state.notes.leases.iter();
        let there = there.filter(|(_, kept)| kept.stage == Stage::There);
        there.map(|(name, _)| name.clone()).collect()
    }

    /// A machine that can't be reached now still has its devices.
    pub async fn lease(&self, name: &str) -> Result<Lease, Failure> {
        let kept = self.there(name)?;
        if kept.left_alone(self.pace.left_alone) {
            self.release(name).await?;
            return Err(Failure::LeaseEnded);
        }
        match self.still_there(name).await {
            Ok(()) | Err(Failure::Unreachable(_)) => Ok(self.there(name)?.lease(name)),
            Err(why) => Err(why),
        }
    }

    pub fn closing(&self, name: &str) -> Closing {
        match self.kept(name) {
            Some(kept) if !kept.started => Closing::LeftRunning,
            _ => Closing::ShutDown,
        }
    }

    // ── on a device ─────────────────────────────────────────────────────

    pub async fn exec(
        &self,
        name: &str,
        platform: Platform,
        what: Do<'_>,
    ) -> Result<Vec<u8>, Failure> {
        let kept = self.itself(name).await?;
        if matches!(what, Do::Screenshot) {
            let shot = self.hub().await?.screenshot(platform, &kept.device).await;
            // The hub's way fails with some versions of iOS where `simctl`'s own
            // doesn't.
            if platform != Platform::Ios || !matches!(shot, Err(Failure::Other(_))) {
                return shot;
            }
        }
        let words = commands::line(platform, &kept.device, what).map_err(other)?;
        let input = match what {
            Do::Copy(text) => Some(text.as_bytes()),
            _ => None,
        };
        match self.command(&words, input, COMMAND_WITHIN).await {
            Ok(said) => match commands::complaint(platform, &said) {
                Some(why) => Err(other(why)),
                None => Ok(said),
            },
            Err(Broke::Ssh(why)) => Err(why.failure(&self.name())),
            Err(Broke::Ended { .. }) => Err(other(commands::failed(what))),
        }
    }

    /// Run a command there, each word as it is.
    async fn command(
        &self,
        words: &[impl AsRef<str>],
        input: Option<&[u8]>,
        limit: Duration,
    ) -> Result<Vec<u8>, Broke> {
        let words: Vec<String> = words.iter().map(|word| quoted(word.as_ref())).collect();
        let line = helper::shell(&format!("exec {}", words.join(" ")));
        self.ssh.run(&line, input, limit, MOST).await
    }

    pub async fn picture(&self, name: &str) -> Result<Picture, Failure> {
        let kept = self.there(name)?;
        self.hub().await?.picture(kept.platform, &kept.device).await
    }

    pub async fn input(&self, name: &str) -> Result<Input, Failure> {
        let kept = self.itself(name).await?;
        self.hub().await?.input(kept.platform, &kept.device).await
    }
}

/// Why a device isn't to be had: one chat at a time.
fn taken(by: &Kept) -> String {
    match (by.stage, by.label.as_str()) {
        (Stage::Leaving, _) => "this device is being shut down; try again in a minute".into(),
        (_, "") => "somebody here has this device open already: see devices::list".into(),
        (_, chat) => format!("the chat '{chat}' has this device open already; take another one"),
    }
}
