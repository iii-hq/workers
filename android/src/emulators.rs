//! The worker's state and every operation behind the `android::*` functions.
//!
//! - Only virtual devices (AVDs) exist here, and only the emulators this worker
//!   started are ever talked to: see [`crate::adb`] for why a phone can't be.
//! - An emulator is a process of its own. It outlives the worker, which finds
//!   it again by what it wrote down (`running.json`).
//! - State is observed: one loop looks at the device files and at the emulators
//!   that run, and turns differences into `android::on-device-changed`. While
//!   nothing runs, it starts no program.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_device_control::android::environment;
use iii_device_control::android::picture::Picture;
use iii_device_control::android::reading;
use iii_device_control::room::{self, DeviceStorage, GB, LeftOver, MB, Needs, Storage};
use iii_device_control::{
    Act, Asked, Chats, Controls, called_by_a_chat, calling_session, event_id, now_ms, shown_in,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::{Mutex, Notify};

use crate::adb::{self, Adb};
use crate::avd::{self, Avd};
use crate::config::SharedConfig;
use crate::events::{ActivityEvent, DeviceChangedEvent, Events, FrameEvent, MediaChangedEvent};
use crate::media::{Kind, Media, MediaInfo};
use crate::process::{PORTS, free_port, gone_within, is_alive, open_log, signal, why};
use crate::reading::Readings;
use crate::recording::Recordings;
use crate::sdk::Sdk;
use crate::shell::Shell;
use crate::video::{self, Videos};

pub const TENANT: &str = "default";
const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// How long `devices::boot` waits for Android. A first start can take longer:
/// that is no error, the device is then told as `Booting`.
const BOOT_WAIT: Duration = Duration::from_secs(150);
/// Android 10: before it, `input` knows no single touches and says nothing.
const OLDEST_API: u32 = 29;
const STOP_WAIT: Duration = Duration::from_secs(20);
/// How long one watch call keeps the pictures coming; watchers renew it.
pub const WATCH_LEASE_MS: i64 = 15_000;
/// A shell nobody types into closes after this long.
const SHELL_IDLE_MS: i64 = 60_000;

/// A virtual device as every device worker tells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Device {
    /// The virtual device's own name (AVD); pass it to the other functions.
    pub udid: String,
    pub name: String,
    /// `Booted`, `Shutdown` or `Booting`.
    pub state: String,
    /// e.g. `android-35`.
    pub runtime: String,
    /// e.g. `pixel_7`.
    pub device_type: String,
    /// Its system image is installed.
    pub available: bool,
}

pub struct Shot {
    pub media: MediaInfo,
    pub device: String,
    pub width: u32,
    pub height: u32,
    /// Base64 JPEG and its longest edge.
    pub preview: Option<(String, u32)>,
}

/// An emulator this worker started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Running {
    /// Its console port, which names it for adb.
    port: u16,
    pid: u32,
    /// The port of the adb server it reports to, whatever the settings say now.
    adb_port: u16,
    /// A chat's agent started it.
    #[serde(default)]
    by_an_agent: bool,
    /// Android runs, not only the emulator.
    #[serde(skip)]
    up: bool,
}

#[derive(Debug, Clone)]
pub struct Frame {
    /// Base64 JPEG.
    pub data: String,
    pub width: u32,
    pub height: u32,
    /// Screen pixels: the space of every touch.
    pub screen: (u32, u32),
    pub seq: u64,
    pub timestamp: i64,
}

/// The live view of one emulator while somebody watches.
#[derive(Default)]
pub struct Screen {
    watch_until: AtomicI64,
    latest: StdMutex<Option<Arc<Frame>>>,
    /// Why there was none the last time.
    trouble: StdMutex<Option<String>>,
}

impl Screen {
    pub fn latest(&self) -> Option<Arc<Frame>> {
        lock(&self.latest).clone()
    }

    fn is_watched(&self) -> bool {
        self.watch_until.load(Ordering::SeqCst) > now_ms()
    }
}

fn lock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct Emulators {
    pub config: SharedConfig,
    avd_home: Option<PathBuf>,
    events: Arc<Events>,
    pub controls: Arc<Controls>,
    pub chats: Chats,
    running: StdMutex<HashMap<String, Running>>,
    /// One start at a time: two callers can't both take the last place.
    admission: Mutex<()>,
    shells: StdMutex<HashMap<String, Arc<Shell>>>,
    screens: StdMutex<HashMap<String, Arc<Screen>>>,
    pub(crate) videos: Videos,
    pub recordings: Recordings,
    pub readings: Readings,
    /// The devices as last told. `None` until the first look, which tells
    /// nothing: a restart must not announce every device as new.
    seen: Mutex<Option<HashMap<String, Device>>>,
    /// Devices started from a surface that shows them already.
    quiet_boots: StdMutex<HashSet<String>>,
    poke: Notify,
}

impl Emulators {
    pub fn new(
        config: SharedConfig,
        avd_home: Option<PathBuf>,
        events: Arc<Events>,
        chats: Chats,
    ) -> Arc<Self> {
        Arc::new(Self {
            controls: Controls::new({
                let config = config.clone();
                move || Duration::from_secs(u64::from(config.load().chat_hold_minutes) * 60)
            }),
            config,
            avd_home,
            events,
            chats,
            running: StdMutex::default(),
            admission: Mutex::new(()),
            shells: StdMutex::default(),
            screens: StdMutex::default(),
            videos: Videos::default(),
            recordings: Recordings::default(),
            readings: Readings::default(),
            seen: Mutex::new(None),
            quiet_boots: StdMutex::default(),
            poke: Notify::new(),
        })
    }

    /// How a device is known to [`Controls`].
    pub fn key(udid: &str) -> String {
        format!("{TENANT}/{udid}")
    }

    fn sdk(&self) -> Result<Sdk, String> {
        Sdk::find(&self.config.load().sdk_dir)
    }

    fn adb(&self, port: u16) -> Result<Adb, String> {
        let program = self.sdk()?.adb()?;
        Ok(Adb { program, port })
    }

    // ── devices ─────────────────────────────────────────────────────────

    fn avds(&self) -> Vec<Avd> {
        let sdk = self.sdk().ok();
        self.avd_home
            .as_deref()
            .map(|home| avd::list(home, sdk.as_ref().map(|s| s.root.as_path())))
            .unwrap_or_default()
    }

    pub fn devices(&self) -> Vec<Device> {
        let running = lock(&self.running);
        let state = |id: &str| match running.get(id) {
            Some(r) if r.up => "Booted",
            Some(_) => "Booting",
            None => "Shutdown",
        };
        self.avds()
            .into_iter()
            .map(|avd| Device {
                state: state(&avd.id).to_string(),
                udid: avd.id,
                name: avd.name,
                runtime: avd.runtime,
                device_type: avd.model,
                available: avd.available,
            })
            .collect()
    }

    /// The device list for a person or an agent. Without any, say why.
    pub fn list(&self) -> Result<Vec<Device>, String> {
        let devices = self.devices();
        if devices.is_empty() {
            self.sdk()?;
        }
        Ok(devices)
    }

    pub fn device(&self, udid: &str) -> Result<Device, String> {
        self.devices()
            .into_iter()
            .find(|d| d.udid == udid)
            .ok_or_else(|| "unknown device: see android::devices::list".to_string())
    }

    /// A device Android runs on: how to reach it, and its console port.
    pub(crate) fn reach(&self, udid: &str) -> Result<(Adb, u16), String> {
        let running = lock(&self.running).get(udid).filter(|r| r.up).cloned();
        if let Some(running) = running {
            return Ok((self.adb(running.adb_port)?, running.port));
        }
        let device = self.device(udid)?;
        if device.state == "Booting" {
            return Err(format!(
                "'{}' is still starting; try again in a moment",
                device.name
            ));
        }
        let why = self.controls.given_up(&Self::key(udid));
        let why = why.unwrap_or_else(|| "is shut down; boot it first".into());
        Err(format!("'{}' {why}", device.name))
    }

    /// Start a device and wait for Android. `preview: false` marks the event,
    /// so that live previews skip a start whose caller shows the device itself.
    /// `anyway`: a person wants it although this machine is short of room.
    pub async fn boot(
        self: &Arc<Self>,
        udid: &str,
        preview: bool,
        anyway: bool,
        act: &Act,
    ) -> Result<Device, String> {
        let device = self.device(udid)?;
        if device.state == "Booted" {
            act.check()?;
            return Ok(device);
        }
        if device.state == "Shutdown" {
            if !device.available {
                return Err(format!(
                    "the Android version of '{}' is not installed: add its system image in \
                     Android Studio's SDK Manager",
                    device.name
                ));
            }
            let level = self
                .avds()
                .iter()
                .find(|a| a.id == udid)
                .and_then(Avd::api_level);
            if level.is_some_and(|level| level < OLDEST_API) {
                return Err(format!(
                    "'{}' has an Android older than 10, which can't be touched from here",
                    device.name
                ));
            }
            let anyway = anyway && act.chat().is_none();
            self.start(udid, preview, anyway, act).await?;
        }
        let began = tokio::time::Instant::now();
        loop {
            let device = self.device(udid)?;
            match device.state.as_str() {
                "Shutdown" => return Err(self.why_it_ended(udid)),
                "Booting" if began.elapsed() < BOOT_WAIT => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                _ => return Ok(device),
            }
        }
    }

    async fn start(
        self: &Arc<Self>,
        udid: &str,
        preview: bool,
        anyway: bool,
        act: &Act,
    ) -> Result<(), String> {
        let _admit = self.admission.lock().await;
        let (used, most) = {
            let running = lock(&self.running);
            if running.contains_key(udid) {
                return Ok(());
            }
            let used: Vec<u16> = running.values().map(|r| r.port).collect();
            (used, self.config.load().max_booted as usize)
        };
        if used.len() >= most {
            return Err(format!(
                "{} emulators run already (max_booted {most}); shut one down first",
                used.len()
            ));
        }
        let sdk = self.sdk()?;
        let program = sdk.emulator();
        if !program.is_file() {
            return Err(
                "the Android Emulator is not installed: add it in Android Studio's SDK Manager"
                    .into(),
            );
        }
        if !anyway {
            self.has_room(udid).await?;
        }
        let adb = self.adb(self.config.load().adb_port)?;
        adb.start_server().await?;
        let port = free_port(&used).ok_or("no free port for another emulator")?;
        let log_path = self.log_path(udid);
        let log = open_log(&log_path)?;
        let errors = log.try_clone().map_err(|e| format!("emulator log: {e}"))?;
        act.check()?;
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            if adb::is_kept_back(&name.to_string_lossy()) {
                command.env_remove(name);
            }
        }
        command
            .args(["-avd", udid, "-port", &port.to_string()])
            // A snapshot of before would bring old data back, and a new one
            // takes gigabytes: always a real start.
            .args(["-no-window", "-no-audio", "-no-boot-anim", "-no-snapshot"])
            .envs(environment(adb.port))
            // Set for another SDK, these would lead it to that one's images.
            .env("ANDROID_HOME", &sdk.root)
            .env("ANDROID_SDK_ROOT", &sdk.root)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(errors)
            // Its own group: what stops the worker doesn't stop the phone.
            .process_group(0);
        if let Some(home) = &self.avd_home {
            command.env("ANDROID_AVD_HOME", home);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("start the emulator: {e}"))?;
        let pid = child.id().ok_or("the emulator ended at once")?;
        if !preview {
            lock(&self.quiet_boots).insert(udid.to_string());
        }
        lock(&self.running).insert(
            udid.to_string(),
            Running {
                port,
                pid,
                adb_port: adb.port,
                by_an_agent: act.chat().is_some(),
                up: false,
            },
        );
        self.controls
            .started(&Self::key(udid), act.chat().is_some());
        self.write_down();
        self.poke.notify_one();
        tracing::info!(device = udid, port, pid, "emulator started");
        let (this, udid) = (self.clone(), udid.to_string());
        tokio::spawn(async move {
            let _ = child.wait().await;
            this.ended(&udid, pid).await;
        });
        Ok(())
    }

    /// Refuse a start this machine has no room for.
    async fn has_room(&self, udid: &str) -> Result<(), String> {
        let cfg = self.config.load_full();
        let needs = Needs {
            memory: u64::from(cfg.memory_per_device_mb) * MB,
            disk: u64::from(cfg.min_free_disk_gb) * GB,
        };
        let running: Vec<String> = self
            .devices()
            .into_iter()
            .filter(|d| d.state != "Shutdown")
            .map(|d| d.name)
            .collect();
        // The device can lie on another disk than the list of devices.
        let folder = self.avds().into_iter().find(|avd| avd.id == udid);
        let folder = folder.and_then(|avd| avd.folder);
        let disk = folder.as_deref().and_then(room::free_disk);
        let memory = self.controls.free_memory(needs.memory).await;
        needs.met(memory, disk, &running)
    }

    /// The emulator this worker started at `port` still is this device's.
    pub(crate) fn runs_at(&self, udid: &str, port: u16) -> bool {
        lock(&self.running)
            .get(udid)
            .is_some_and(|r| r.port == port)
    }

    /// Whether the device has an Android older than `level`, as far as its files
    /// say.
    pub fn is_older_than(&self, udid: &str, level: u32) -> bool {
        let avd = self.avds().into_iter().find(|avd| avd.id == udid);
        avd.and_then(|avd| avd.api_level())
            .is_some_and(|its| its < level)
    }

    /// An emulator's process is gone, whoever ended it.
    async fn ended(&self, udid: &str, pid: u32) {
        {
            let mut running = lock(&self.running);
            if running.get(udid).is_none_or(|r| r.pid != pid) {
                return;
            }
            running.remove(udid);
        }
        lock(&self.quiet_boots).remove(udid);
        self.controls.ended(&Self::key(udid));
        self.write_down();
        self.release(udid).await;
        self.poke.notify_one();
        tracing::info!(device = udid, "emulator ended");
    }

    async fn release(&self, udid: &str) {
        self.videos.stop(udid, u64::MAX, video::ENDED).await;
        self.end_recording(udid).await;
        lock(&self.screens).remove(udid);
        self.readings.forget(udid);
        // A reading that broke off may have left the screen's text there.
        if let Ok((adb, port)) = self.reach(udid) {
            let gone = adb.quietly(port, reading::FORGET);
            let _ = tokio::time::timeout(Duration::from_secs(3), gone).await;
        }
        let shell = lock(&self.shells).remove(udid);
        if let Some(shell) = shell {
            shell.close().await;
        }
    }

    pub async fn shutdown(self: &Arc<Self>, udid: &str, act: &Act) -> Result<Device, String> {
        self.device(udid)?;
        let Some(running) = lock(&self.running).get(udid).cloned() else {
            self.controls.ended(&Self::key(udid));
            return self.device(udid);
        };
        act.ends_it()?;
        self.release(udid).await;
        // It may hang, be gone already, or adb be uninstalled: then the process
        // says.
        if let Ok(adb) = self.adb(running.adb_port) {
            let _ = adb.kill_emulator(running.port).await;
        }
        if !gone_within(running.pid, STOP_WAIT).await {
            signal(running.pid, libc::SIGTERM);
            if !gone_within(running.pid, STOP_WAIT).await {
                return Err("the emulator does not stop".into());
            }
        }
        self.ended(udid, running.pid).await;
        self.device(udid)
    }

    fn log_path(&self, udid: &str) -> PathBuf {
        let logs = self.config.load().data_root().join("logs");
        logs.join(format!("{udid}.log"))
    }

    fn why_it_ended(&self, udid: &str) -> String {
        let log = std::fs::read_to_string(self.log_path(udid)).unwrap_or_default();
        why(&log)
    }

    // ── emulators that outlive the worker ───────────────────────────────

    fn notes(&self) -> PathBuf {
        self.config.load().data_root().join("running.json")
    }

    fn write_down(&self) {
        let running = lock(&self.running);
        let text = serde_json::to_string(&*running).expect("a map serializes");
        let path = self.notes();
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text));
        if let Err(error) = written {
            tracing::warn!(%error, path = %path.display(), "could not write down what runs");
        }
    }

    /// Find the emulators of before a restart again. Each has to say itself
    /// which device it is: its process number may be somebody else's by now.
    pub async fn adopt(self: &Arc<Self>) {
        let notes: HashMap<String, Running> = std::fs::read_to_string(self.notes())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let left: Vec<(String, Running)> = notes
            .into_iter()
            .filter(|(udid, r)| avd::valid_id(udid) && PORTS.contains(&r.port) && is_alive(r.pid))
            .collect();
        for (udid, running) in left {
            let known = match self.adb(running.adb_port) {
                Ok(adb) => is_really(&adb, &udid, running.port).await,
                Err(error) => {
                    tracing::warn!(error, "could not look for running emulators");
                    return;
                }
            };
            if !known {
                continue;
            }
            tracing::info!(device = udid, port = running.port, "emulator found again");
            let pid = running.pid;
            // What was recorded until then is on the list; nobody would end it.
            if let Ok(adb) = self.adb(running.adb_port) {
                let _ = adb.console(running.port, &["screenrecord", "stop"]).await;
            }
            self.controls
                .started(&Self::key(&udid), running.by_an_agent);
            lock(&self.running).insert(udid.clone(), running);
            // Not our child any more, so nobody tells when it ends.
            let this = self.clone();
            tokio::spawn(async move {
                while is_alive(pid) {
                    tokio::time::sleep(POLL_INTERVAL).await;
                }
                this.ended(&udid, pid).await;
            });
        }
        self.write_down();
    }

    // ── input ───────────────────────────────────────────────────────────

    /// The open shell of a running device, opened on demand.
    pub async fn shell(&self, udid: &str) -> Result<Arc<Shell>, String> {
        let (adb, port) = self.reach(udid)?;
        let open = |shells: &HashMap<String, Arc<Shell>>| {
            shells.get(udid).filter(|s| s.is_alive()).cloned()
        };
        if let Some(shell) = open(&lock(&self.shells)) {
            return Ok(shell);
        }
        adb.meet(port).await?;
        let mut shells = lock(&self.shells);
        // Somebody else may have opened one meanwhile.
        if let Some(shell) = open(&shells) {
            return Ok(shell);
        }
        let shell = Shell::open(&adb, port, self.readings.activity(udid))?;
        shells.insert(udid.to_string(), shell.clone());
        Ok(shell)
    }

    /// One line in the device's shell, and what it wrote.
    pub async fn run(&self, udid: &str, line: &str, act: &Act) -> Result<String, String> {
        let (adb, port) = self.reach(udid)?;
        act.check()?;
        let _running = self.readings.activity(udid).begin();
        adb.shell(port, line).await
    }

    // ── pictures ────────────────────────────────────────────────────────

    async fn picture(&self, udid: &str) -> Result<Vec<u8>, String> {
        let (adb, port) = self.reach(udid)?;
        adb.screen(port).await
    }

    pub fn media(&self) -> Media {
        Media {
            root: self.config.load().data_root().join("media"),
        }
    }

    /// The saved files, newest first: not what is still being recorded.
    pub fn media_list(&self, udid: Option<&str>) -> Vec<MediaInfo> {
        let unfinished = self.recordings.unfinished();
        let mut media = self.media().list(udid);
        media.retain(|m| !unfinished.contains(&m.name));
        media
    }

    pub async fn media_delete(&self, name: &str) -> Result<bool, String> {
        if self.recordings.unfinished().contains(name) {
            return Err("it is still being recorded: stop that first".into());
        }
        let media = self.media();
        let known = media.info(name);
        let removed = media.delete(name).await?;
        if let Some(media) = known.filter(|_| removed) {
            self.media_event(&media.udid, name, media.kind, "removed");
        }
        Ok(removed)
    }

    /// The saved files of devices that are gone. A name can come back with another
    /// device, which then keeps them.
    fn left_over(&self) -> Result<Vec<MediaInfo>, String> {
        let mut media = self.media_list(None);
        // A folder that can't be read has no devices, and all of them are there.
        let home = self.avd_home.as_deref();
        if !home.is_some_and(|home| std::fs::read_dir(home).is_ok()) {
            return Err("can't tell which virtual devices there are".into());
        }
        let avds = self.avds();
        media.retain(|m| avds.iter().all(|avd| avd.id != m.udid));
        Ok(media)
    }

    /// Delete them, and tell how much that was.
    pub async fn delete_left_over(&self) -> Result<LeftOver, String> {
        let mut deleted = Vec::new();
        for media in self.left_over()? {
            if self.media_delete(&media.name).await? {
                deleted.push(media.bytes);
            }
        }
        Ok(LeftOver::of(deleted.into_iter()))
    }

    pub(crate) fn media_event(&self, udid: &str, name: &str, kind: Kind, change: &str) {
        self.events.media(MediaChangedEvent {
            event_id: event_id(),
            tenant: TENANT.into(),
            udid: udid.into(),
            name: name.into(),
            kind: kind.as_str().into(),
            change: change.into(),
            timestamp: now_ms(),
        });
    }

    /// Save a PNG of the screen; with `preview`, also a small JPEG.
    pub async fn screenshot(&self, udid: &str, preview: bool, act: &Act) -> Result<Shot, String> {
        let device = self.device(udid)?;
        let raw = self.picture(udid).await?;
        act.check()?;
        let (png, size, preview) = blocking(move || {
            let picture = Picture::read(&raw)?;
            let small = if preview {
                Some(small(&picture)?)
            } else {
                None
            };
            Ok((picture.png()?, picture.size(), small))
        })
        .await?;
        let media = self.media().save(udid, &png).await?;
        self.media_event(udid, &media.name, media.kind, "added");
        Ok(Shot {
            media,
            device: device.name,
            width: size.0,
            height: size.1,
            preview,
        })
    }

    pub fn screen(&self, udid: &str) -> Option<Arc<Screen>> {
        lock(&self.screens).get(udid).cloned()
    }

    /// Start or renew the live view; returns when there is a picture.
    pub async fn watch(self: &Arc<Self>, udid: &str, preview: bool) -> Result<Arc<Frame>, String> {
        self.reach(udid)?;
        if !preview {
            self.controls.seen(&Self::key(udid));
        }
        let (screen, new) = {
            let mut screens = lock(&self.screens);
            let known = screens.get(udid).cloned();
            let new = known.is_none();
            let screen = known.unwrap_or_default();
            screen
                .watch_until
                .store(now_ms() + WATCH_LEASE_MS, Ordering::SeqCst);
            screens.insert(udid.to_string(), screen.clone());
            (screen, new)
        };
        if new {
            let (this, udid, screen) = (self.clone(), udid.to_string(), screen.clone());
            tokio::spawn(async move { this.film(&udid, &screen).await });
        }
        for _ in 0..150 {
            if let Some(frame) = screen.latest() {
                return Ok(frame);
            }
            if self.screen(udid).is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let why = lock(&screen.trouble).clone();
        Err(why.unwrap_or_else(|| "no picture came from the emulator".into()))
    }

    /// Take pictures while somebody watches. One that looks like the one
    /// before is not sent again.
    async fn film(&self, udid: &str, screen: &Arc<Screen>) {
        // Counted on from the clock: a viewer that saw the live view of before
        // drops everything that isn't newer.
        let (mut before, mut seq, mut failures) = (0, now_ms() as u64, 0);
        while screen.is_watched() && failures < 3 {
            let began = tokio::time::Instant::now();
            let cfg = self.config.load_full();
            let (edge, quality) = (cfg.stream_max_dimension, cfg.stream_quality);
            let made = match self.picture(udid).await {
                Ok(raw) => {
                    blocking(move || {
                        let mut hasher = std::hash::DefaultHasher::new();
                        raw.hash(&mut hasher);
                        let hash = hasher.finish();
                        if hash == before {
                            return Ok(None);
                        }
                        let picture = Picture::read(&raw)?;
                        Ok(Some((hash, picture.size(), picture.jpeg(edge, quality)?)))
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            match made {
                Ok(None) => failures = 0,
                Ok(Some((hash, size, jpeg))) => {
                    (before, failures) = (hash, 0);
                    seq += 1;
                    let frame = Arc::new(Frame {
                        data: BASE64.encode(&jpeg.bytes),
                        width: jpeg.width,
                        height: jpeg.height,
                        screen: size,
                        seq,
                        timestamp: now_ms(),
                    });
                    *lock(&screen.latest) = Some(frame.clone());
                    self.show(udid, &frame);
                }
                Err(error) => {
                    failures += 1;
                    tracing::warn!(device = udid, error, "no picture");
                    *lock(&screen.trouble) = Some(error);
                }
            }
            let pace = Duration::from_millis(1000 / u64::from(cfg.stream_fps.max(1)));
            tokio::time::sleep(pace.saturating_sub(began.elapsed())).await;
        }
        let mut screens = lock(&self.screens);
        if screens.get(udid).is_some_and(|s| Arc::ptr_eq(s, screen)) {
            screens.remove(udid);
        }
    }

    fn show(&self, udid: &str, frame: &Frame) {
        if !self.events.frame_observed(TENANT, udid) {
            return;
        }
        self.events.frame(FrameEvent {
            event_id: event_id(),
            notice: iii_device_control::ON_THE_SCREEN.into(),
            tenant: TENANT.into(),
            udid: udid.into(),
            data: frame.data.clone(),
            width: frame.width,
            height: frame.height,
            device_width: frame.screen.0,
            device_height: frame.screen.1,
            seq: frame.seq,
        });
    }

    // ── control ─────────────────────────────────────────────────────────

    /// Take, renew or give back control of a device.
    pub async fn control(
        self: &Arc<Self>,
        udid: &str,
        holder: &str,
        seconds: u64,
        if_free: bool,
    ) -> Result<Asked, String> {
        // Giving back works for a device that is gone, too.
        if seconds > 0 {
            self.device(udid)?;
        }
        let key = Self::key(udid);
        let asked = self.controls.ask(&key, holder, seconds, if_free);
        if let Some(why) = asked.refused {
            return Err(why.into());
        }
        if asked.changed {
            let (this, told) = (self.clone(), udid.to_string());
            tokio::spawn(async move { this.tell_who(&told, "control").await });
            self.videos.stop(udid, asked.over, video::AGAIN).await;
            if asked.control.is_some() {
                self.controls.acts_end(&key).await;
            }
            self.let_go(udid, asked.over).await;
            if asked.control.is_some() {
                self.end_recording_of_a_chat(udid).await;
                if self
                    .controls
                    .told(&key, Some(holder))
                    .is_some_and(|c| c.yours)
                {
                    self.videos.ready(udid, asked.over + 1);
                }
            }
        }
        Ok(asked)
    }

    /// Whoever pressed something until the end of turn `over` can't lift it any
    /// more.
    async fn let_go(&self, udid: &str, over: u64) {
        let shell = lock(&self.shells).get(udid).cloned();
        if let Some(shell) = shell {
            shell.let_go(over).await;
        }
    }

    /// Who has control of a device, or uses it, changed: viewers read the list
    /// again.
    pub async fn tell_who(&self, udid: &str, change: &str) {
        if let Ok(device) = self.device(udid) {
            let state = device.state.clone();
            self.tell(&device, state, change, true);
        }
    }

    // ── events ──────────────────────────────────────────────────────────

    /// `act` does something: tell live previews that `function` drives this
    /// device, and viewers whose it is from now on. Call it in the
    /// handler's own task: it tells whether a chat did it.
    pub fn used(self: &Arc<Self>, act: &Act, udid: &str, function: &str) {
        if act.did() {
            let (this, udid) = (self.clone(), udid.to_string());
            tokio::spawn(async move { this.tell_who(&udid, "use").await });
        }
        self.events.activity(ActivityEvent {
            event_id: event_id(),
            tenant: TENANT.into(),
            udid: udid.into(),
            function: function.into(),
            by_a_chat: called_by_a_chat(),
            chats: shown_in(calling_session(), act.chat()),
            timestamp: now_ms(),
        });
    }

    /// The chat that uses a device, for who only hears of the device.
    fn shown_in(&self, udid: &str) -> Vec<String> {
        let used = self.controls.user(&Self::key(udid));
        shown_in(None, used.as_ref().map(|used| &used.chat))
    }

    fn tell(&self, device: &Device, previous_state: String, change: &str, preview: bool) {
        self.events.device(DeviceChangedEvent {
            event_id: event_id(),
            tenant: TENANT.into(),
            udid: device.udid.clone(),
            name: device.name.clone(),
            state: device.state.clone(),
            previous_state,
            change: change.into(),
            chats: self.shown_in(&device.udid),
            preview,
            timestamp: now_ms(),
        });
    }

    // ── background work ─────────────────────────────────────────────────

    pub async fn watch_loop(self: Arc<Self>) {
        loop {
            self.look().await;
            tokio::select! {
                _ = tokio::time::sleep(POLL_INTERVAL) => {}
                _ = self.poke.notified() => {}
            }
        }
    }

    /// See which emulators came up, tell what changed, end what nobody uses.
    async fn look(self: &Arc<Self>) {
        let starting: Vec<(String, Running)> = lock(&self.running)
            .iter()
            .filter(|(_, r)| !r.up)
            .map(|(udid, r)| (udid.clone(), r.clone()))
            .collect();
        for (udid, starting) in starting {
            let Ok(adb) = self.adb(starting.adb_port) else {
                break;
            };
            if !adb.is_up(starting.port).await {
                continue;
            }
            self.recover_video(&udid, &adb, starting.port).await;
            if let Some(running) = lock(&self.running).get_mut(&udid)
                && running.pid == starting.pid
            {
                running.up = true;
            }
        }
        // The settings may have moved it.
        if !lock(&self.running).is_empty() && !self.notes().is_file() {
            self.write_down();
        }
        self.tell_changes().await;
        for (key, change, over) in self.controls.lapse() {
            let (_, udid) = key.split_once('/').unwrap_or_default();
            if let Some(over) = over {
                self.videos.stop(udid, over, video::AGAIN).await;
                self.let_go(udid, over).await;
            }
            self.tell_who(udid, change).await;
        }
        self.look_after_recordings();
        let idle = self.config.load().idle_shutdown_minutes;
        if idle > 0 {
            self.give_up_unused(Duration::from_secs(u64::from(idle) * 60));
        }
        let idle: Vec<Arc<Shell>> = lock(&self.shells)
            .extract_if(|_, s| !s.is_alive() || s.is_idle_for(SHELL_IDLE_MS))
            .map(|(_, shell)| shell)
            .collect();
        for shell in idle {
            shell.close().await;
        }
    }

    /// Shut down what an agent started and nobody used, watched or controlled
    /// for `limit`.
    pub fn give_up_unused(self: &Arc<Self>, limit: Duration) {
        for key in self.controls.unused(limit) {
            // Somebody may have come back meanwhile.
            let Some(act) = self.controls.begin_giving_up(&key, limit) else {
                continue;
            };
            let this = self.clone();
            tokio::spawn(async move {
                let (_, udid) = key.split_once('/').unwrap_or_default();
                match this.shutdown(udid, &act).await {
                    Ok(_) => {
                        this.controls.give_up(&key, limit);
                        tracing::info!(device = udid, "nobody used it: shut down");
                    }
                    Err(error) => {
                        tracing::warn!(device = udid, error, "an unused device stays on");
                    }
                }
            });
        }
    }

    // ── room ────────────────────────────────────────────────────────────

    /// What the devices, their screenshots and recordings take. It reads every file's
    /// entry, so it is asked for and never watched.
    pub async fn storage(&self) -> Result<Storage, String> {
        let avds = self.avds();
        let home = self.avd_home.clone().unwrap_or_default();
        let media = self.media().root;
        let left = self.left_over().unwrap_or_default();
        let limit = u64::from(self.config.load().max_media_gb) * GB;
        blocking(move || {
            Ok(Storage {
                free_bytes: room::free_disk(&home),
                media_bytes: room::folder_size(&media),
                media_limit_bytes: limit,
                left_over: LeftOver::of(left.iter().map(|m| m.bytes)),
                devices: avds
                    .into_iter()
                    .map(|avd| DeviceStorage {
                        bytes: avd.folder.as_deref().map_or(0, room::folder_size),
                        media_bytes: room::folder_size(&media.join(&avd.id)),
                        ours: false,
                        udid: avd.id,
                        name: avd.name,
                    })
                    .collect(),
            })
        })
        .await
    }

    async fn tell_changes(&self) {
        let now: HashMap<String, Device> = self
            .devices()
            .into_iter()
            .map(|d| (d.udid.clone(), d))
            .collect();
        let mut seen = self.seen.lock().await;
        let Some(before) = seen.replace(now.clone()) else {
            return;
        };
        for (udid, device) in &now {
            let (change, was) = match before.get(udid) {
                None => ("added", String::new()),
                Some(old) if old != device => ("updated", old.state.clone()),
                Some(_) => continue,
            };
            let quiet = device.state == "Booted" && lock(&self.quiet_boots).remove(udid);
            self.tell(device, was, change, !quiet);
        }
        for (udid, old) in before.iter().filter(|(udid, _)| !now.contains_key(*udid)) {
            self.controls.forget(&Self::key(udid));
            let gone = Device {
                state: "Deleted".into(),
                ..old.clone()
            };
            self.tell(&gone, old.state.clone(), "removed", true);
        }
    }

    /// The worker ends. The emulators don't.
    pub async fn leave(&self) {
        self.videos.leave().await;
        for udid in self.recordings.devices() {
            self.end_recording(&udid).await;
        }
        let shells: Vec<Arc<Shell>> = lock(&self.shells).drain().map(|(_, s)| s).collect();
        for shell in shells {
            shell.let_go(u64::MAX).await;
            shell.close().await;
        }
    }
}

/// Work that takes the processor for a while, off the async threads.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("the work was not finished: {e}"))?
}

/// Base64 bytes a screenshot preview may take: the harness caps a whole result
/// at 256 KB and counts the picture twice (content and details).
const PREVIEW_BUDGET: usize = 96 * 1024;

/// The largest preview that fits, and its longest edge.
fn small(picture: &Picture) -> Result<(String, u32), String> {
    let mut last = (String::new(), 0);
    for (edge, quality) in [(1024, 60), (900, 55), (800, 50), (640, 45)] {
        let jpeg = picture.jpeg(edge, quality)?;
        last = (BASE64.encode(&jpeg.bytes), jpeg.width.max(jpeg.height));
        if last.0.len() <= PREVIEW_BUDGET {
            break;
        }
    }
    Ok(last)
}

/// Whether the emulator at `port` runs `udid`. A busy one gets some time.
async fn is_really(adb: &Adb, udid: &str, port: u16) -> bool {
    for _ in 0..10 {
        if let Ok(name) = adb.avd_name(port).await {
            return name == udid;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}
