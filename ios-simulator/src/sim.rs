//! The worker's state and every operation behind the `ios-simulator::*`
//! functions.
//!
//! Concurrency model:
//! - lifecycle operations on one simulator (boot, shutdown, erase, delete)
//!   serialize on a per-udid lock, so a boot never races a shutdown;
//! - boot admission (the Mac-wide and per-tenant caps) serializes on one
//!   lock held across count + boot, so two tenants cannot both take the
//!   last slot;
//! - input to one simulator is ordered through its single bridge process;
//! - tenants never share a simulator: each works in its own device set.
//!
//! State is observed, not remembered: a watcher lists every tenant's set
//! every two seconds (and right after each lifecycle call) and turns the
//! differences into calls of `ios-simulator::on-device-changed`, so simulators
//! booted from Xcode or a terminal show up live too.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use base64::Engine;
use iii_device_control::room::{self, DeviceStorage, GB, LeftOver, MB, Needs, Storage, gb};
use iii_device_control::{
    Act, Asked, Chats, Controls, called_by_a_chat, calling_session, keys, now_ms, shown_in,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::{Mutex, Notify};

use crate::bridge::{Bridge, Bridges};
use crate::config::SharedConfig;
use crate::events::{ActivityEvent, DeviceChangedEvent, Events, MediaChangedEvent};
use crate::simctl::{Device, Runtime, is_udid};
use crate::tenant::{self, Tenant};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Largest slice `media::read` returns: base64 stays inside one websocket frame.
pub const MAX_READ_CHUNK: u64 = 8 * 1024 * 1024;

struct Recording {
    child: Child,
    name: String,
    path: PathBuf,
    started_ms: i64,
    /// An agent's chat started it: it ends when a person takes control.
    by_a_chat: bool,
}

impl Recording {
    /// SIGINT is simctl's "stop and finalize the movie".
    fn interrupt(&self) {
        if let Some(pid) = self.child.id() {
            // SAFETY: plain kill(2) on our own child's pid.
            unsafe { libc::kill(pid as i32, libc::SIGINT) };
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
pub struct MediaInfo {
    /// `<udid>/<file>`: pass it to `media::read` / `media::delete`.
    pub name: String,
    pub udid: String,
    /// `screenshot` or `recording`.
    pub kind: String,
    pub mime: String,
    pub bytes: u64,
    pub created_ms: i64,
}

pub struct Sim {
    pub config: SharedConfig,
    developer_dir: PathBuf,
    pub bridges: Bridges,
    events: Arc<Events>,
    device_locks: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
    /// One creation or boot at a time. Holds the created simulators that could
    /// neither be noted nor deleted again: they count all the same.
    admission: Mutex<Vec<String>>,
    recordings: Mutex<HashMap<String, Recording>>,
    pub controls: Arc<Controls>,
    pub chats: Chats,
    /// Last observed devices per tenant, for change detection. `None` until
    /// the first poll, which only records the baseline: a worker restart must
    /// not announce every simulator as new.
    seen: Mutex<Option<HashMap<String, HashMap<String, Device>>>>,
    /// Simulators booted from a surface that already shows them.
    quiet_boots: StdMutex<HashSet<String>>,
    poke: Notify,
}

impl Sim {
    pub fn new(
        config: SharedConfig,
        developer_dir: PathBuf,
        bridges: Bridges,
        events: Arc<Events>,
        chats: Chats,
    ) -> Arc<Self> {
        Arc::new(Self {
            controls: Controls::new({
                let config = config.clone();
                move || Duration::from_secs(u64::from(config.load().chat_hold_minutes) * 60)
            }),
            config,
            developer_dir,
            bridges,
            events,
            device_locks: StdMutex::new(HashMap::new()),
            admission: Mutex::default(),
            recordings: Mutex::new(HashMap::new()),
            chats,
            seen: Mutex::new(None),
            quiet_boots: StdMutex::new(HashSet::new()),
            poke: Notify::new(),
        })
    }

    pub fn tenant(&self, requested: Option<&str>) -> Result<Tenant, String> {
        let cfg = self.config.load();
        let dev = if cfg.developer_dir.trim().is_empty() {
            self.developer_dir.clone()
        } else {
            iii_worker_paths::resolve_path(cfg.developer_dir.trim())
        };
        tenant::resolve(&cfg, &dev, requested)
    }

    fn data_root(&self) -> PathBuf {
        self.config.load().data_root()
    }

    fn device_lock(&self, udid: &str) -> Arc<Mutex<()>> {
        self.device_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(udid.to_string())
            .or_default()
            .clone()
    }

    fn check_udid(udid: &str) -> Result<(), String> {
        if is_udid(udid) {
            Ok(())
        } else {
            Err(format!("invalid udid '{udid}'"))
        }
    }

    /// The device, if it is in this tenant's set.
    pub async fn device(&self, tenant: &Tenant, udid: &str) -> Result<Device, String> {
        Self::check_udid(udid)?;
        tenant.set.device(udid).await
    }

    pub async fn devices(&self, tenant: &Tenant) -> Result<Vec<Device>, String> {
        tenant.set.devices().await
    }

    pub async fn runtimes(&self, tenant: &Tenant) -> Result<Vec<Runtime>, String> {
        tenant.set.runtimes().await
    }

    pub async fn is_recording(&self, tenant: &str, udid: &str) -> bool {
        self.recordings
            .lock()
            .await
            .contains_key(&format!("{tenant}/{udid}"))
    }

    // ── control ─────────────────────────────────────────────────────────

    /// Take, renew or give back control of a simulator.
    pub async fn control(
        self: &Arc<Self>,
        tenant: &Tenant,
        udid: &str,
        holder: &str,
        seconds: u64,
        if_free: bool,
    ) -> Result<Asked, String> {
        let key = tenant.key(udid);
        // Asking simctl takes a moment, and a finger may be waiting: not for a
        // simulator in use, and not to give one back that may be gone.
        if seconds > 0
            && self.bridges.find(&tenant.name, udid).is_none()
            && self.controls.told(&key, None).is_none()
        {
            self.device(tenant, udid).await?;
        }
        let asked = self.controls.ask(&key, holder, seconds, if_free);
        if let Some(why) = asked.refused {
            return Err(why.into());
        }
        if asked.changed {
            let sim = self.clone();
            let told = key.clone();
            tokio::spawn(async move { sim.tell(&told, "control").await });
            if asked.control.is_some() {
                self.controls.acts_end(&key).await;
                self.end_a_chats_recording(tenant, udid).await;
            }
            self.let_go(&key, asked.over).await;
        }
        Ok(asked)
    }

    /// Whoever pressed something until the end of turn `over` can't lift it any
    /// more.
    async fn let_go(&self, key: &str, over: u64) {
        let (tenant, udid) = key.split_once('/').unwrap_or_default();
        if let Some(bridge) = self.bridges.find(tenant, udid) {
            bridge.let_go(over).await;
        }
    }

    /// What a person types next is not for an agent's movie. It stops now and
    /// is saved in the background.
    async fn end_a_chats_recording(self: &Arc<Self>, tenant: &Tenant, udid: &str) {
        let key = tenant.key(udid);
        let recording = {
            let mut recordings = self.recordings.lock().await;
            match recordings.get(&key) {
                Some(r) if r.by_a_chat => recordings.remove(&key),
                _ => None,
            }
        };
        let Some(recording) = recording else { return };
        recording.interrupt();
        let (sim, tenant, udid) = (self.clone(), tenant.name.clone(), udid.to_string());
        tokio::spawn(async move { sim.save_recording(&tenant, &udid, recording).await });
    }

    /// Who has control of `<tenant>/<udid>`, or uses it, changed: viewers read
    /// the list again.
    pub async fn tell(&self, key: &str, change: &str) {
        let (tenant, udid) = key.split_once('/').unwrap_or_default();
        let device = {
            let seen = self.seen.lock().await;
            seen.as_ref()
                .and_then(|seen| seen.get(tenant)?.get(udid).cloned())
        };
        let Some(device) = device else { return };
        self.events.device(DeviceChangedEvent {
            tenant: tenant.into(),
            udid: udid.into(),
            name: device.name,
            state: device.state.clone(),
            previous_state: device.state,
            change: change.into(),
            chats: self.shown_in(&format!("{tenant}/{udid}")),
            preview: true,
            timestamp: now_ms(),
        });
    }

    /// The chat that uses a simulator, for who only hears of the simulator.
    fn shown_in(&self, key: &str) -> Vec<String> {
        let used = self.controls.user(key);
        shown_in(None, used.as_ref().map(|used| &used.chat))
    }

    fn not_booted(&self, tenant: &Tenant, device: &Device) -> String {
        if let Some(why) = self.controls.given_up(&tenant.key(&device.udid)) {
            return format!("simulator '{}' {why}", device.name);
        }
        format!(
            "simulator '{}' is {}; boot it first",
            device.name, device.state
        )
    }

    // ── room ────────────────────────────────────────────────────────────

    /// Where a tenant's simulators take their room.
    fn set_folder(tenant: &Tenant) -> PathBuf {
        tenant.set.path.clone().unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default();
            home.join("Library/Developer/CoreSimulator/Devices")
        })
    }

    fn disk_needed(&self) -> Needs {
        Needs {
            memory: 0,
            disk: u64::from(self.config.load().min_free_disk_gb) * GB,
        }
    }

    /// What a tenant's simulators and their media take. It reads every file's
    /// entry, so it is asked for and never watched.
    pub async fn storage(&self, tenant: &Tenant) -> Result<Storage, String> {
        let (left, devices) = self.left_over(tenant).await?;
        // Unreadable, nothing is offered for deletion.
        let made = tenant.made().unwrap_or_default();
        let private = tenant.set.path.is_some();
        let (folder, media) = (Self::set_folder(tenant), tenant.root.join("media"));
        let limit_bytes = u64::from(self.config.load().max_media_gb) * GB;
        tokio::task::spawn_blocking(move || Storage {
            free_bytes: room::free_disk(&folder),
            media_bytes: room::folder_size(&media),
            media_limit_bytes: limit_bytes,
            left_over: LeftOver::of(left.iter().map(|m| m.bytes)),
            devices: devices
                .into_iter()
                .map(|d| DeviceStorage {
                    bytes: room::folder_size(&folder.join(&d.udid)),
                    media_bytes: room::folder_size(&media.join(&d.udid)),
                    ours: private || made.contains(&d.udid),
                    udid: d.udid,
                    name: d.name,
                })
                .collect(),
        })
        .await
        .map_err(|e| format!("could not look at the disk: {e}"))
    }

    // ── lifecycle ───────────────────────────────────────────────────────

    pub async fn create(
        &self,
        tenant: &Tenant,
        name: &str,
        device_type: &str,
        runtime: Option<&str>,
    ) -> Result<Device, String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
            return Err("name must be 1-64 printable characters".into());
        }
        let free = room::free_disk(&Self::set_folder(tenant));
        self.disk_needed().met(None, free, &[])?;
        let cap = self.config.load().max_devices_per_tenant as usize;
        // Admission lock: two concurrent creates cannot both take the last slot.
        let mut unnoted = self.admission.lock().await;
        if let Some(path) = &tenant.set.path {
            tokio::fs::create_dir_all(path)
                .await
                .map_err(|e| format!("create device set: {e}"))?;
        }
        let devices = self.devices(tenant).await?;
        // A private set holds only what the worker created; the Mac's own also
        // holds Xcode's and the ones made by hand, which are nobody's quota.
        let shared = tenant.set.path.is_none();
        let mut owned = if shared {
            let made = tenant.made()?.into_iter().chain(unnoted.iter().cloned());
            still_there(made, &devices)
        } else {
            devices.into_iter().map(|d| d.udid).collect()
        };
        if owned.len() >= cap {
            return Err(format!(
                "tenant '{}' already owns {cap} simulators; delete one first",
                tenant.name
            ));
        }
        let mut args = vec!["create", name, device_type];
        if let Some(runtime) = runtime.filter(|r| !r.is_empty()) {
            args.push(runtime);
        }
        let udid = tenant.set.run(&args).await?.trim().to_string();
        if shared {
            owned.push(udid.clone());
            if let Err(error) = tenant.remember_made(&owned) {
                // Kept, it would never count.
                let gone = tenant.set.run(&["delete", &udid]).await;
                self.poke.notify_one();
                let Err(e) = gone else {
                    return Err(format!("the new simulator was deleted again: {error}"));
                };
                let told = format!(
                    "simulator {udid} was created, but {error}; deleting it failed too: {e}"
                );
                unnoted.push(udid);
                return Err(told);
            }
            unnoted.clear();
        }
        self.poke.notify_one();
        self.device(tenant, &udid).await
    }

    pub async fn delete(&self, tenant: &Tenant, udid: &str, act: &Act) -> Result<(), String> {
        Self::check_udid(udid)?;
        let lock = self.device_lock(udid);
        let _guard = lock.lock().await;
        let device = self.device(tenant, udid).await?;
        act.ends_it()?;
        self.release(&tenant.name, udid).await;
        if device.state != "Shutdown" {
            let _ = tenant.set.run(&["shutdown", udid]).await;
        }
        tenant.set.run(&["delete", udid]).await?;
        let media = tenant.media_dir(udid);
        if media.is_dir() {
            let _ = tokio::fs::remove_dir_all(media).await;
        }
        self.poke.notify_one();
        Ok(())
    }

    /// `preview: false` marks the boot's `on-device-changed` event so live
    /// previews skip it (the caller is already showing the simulator).
    /// `anyway`: a person wants it although this Mac is short of room.
    pub async fn boot(
        &self,
        tenant: &Tenant,
        udid: &str,
        preview: bool,
        anyway: bool,
        act: &Act,
    ) -> Result<Device, String> {
        Self::check_udid(udid)?;
        // Read once it's our turn: somebody may be starting or ending it.
        let lock = self.device_lock(udid);
        let _guard = lock.lock().await;
        let device = self.device(tenant, udid).await?;
        act.check()?;
        if device.state == "Booted" || device.state == "Booting" {
            return Ok(device);
        }
        {
            let _admit = self.admission.lock().await;
            let cfg = self.config.load_full();
            let (total, running) = self.booted(&tenant.name).await;
            let mine = running.len();
            if total >= cfg.max_booted as usize {
                return Err(format!(
                    "this Mac already runs {total} simulators (max_booted {}); shut one down first",
                    cfg.max_booted
                ));
            }
            if mine >= cfg.max_booted_per_tenant as usize {
                return Err(format!(
                    "tenant '{}' already runs {mine} simulators (max_booted_per_tenant {})",
                    tenant.name, cfg.max_booted_per_tenant
                ));
            }
            if !anyway || act.chat().is_some() {
                let needs = Needs {
                    memory: u64::from(cfg.memory_per_device_mb) * MB,
                    ..self.disk_needed()
                };
                let disk = room::free_disk(&Self::set_folder(tenant));
                let memory = self.controls.free_memory(needs.memory).await;
                needs.met(memory, disk, &running)?;
            }
            act.check()?;
            // Noted before the boot, so the watcher cannot see it first.
            self.set_quiet(udid, !preview);
            match tenant.set.run(&["boot", udid]).await {
                Ok(_) => self
                    .controls
                    .started(&tenant.key(udid), act.chat().is_some()),
                Err(e) => {
                    self.set_quiet(udid, false);
                    // Booted meanwhile by someone else (Xcode): that is success,
                    // and theirs.
                    if !e.contains("current state: Booted") {
                        return Err(e);
                    }
                }
            }
        }
        self.poke.notify_one();
        self.device(tenant, udid).await
    }

    /// Whether the next boot of `udid` comes from a surface that shows it. One
    /// that wasn't ours after all must leave nothing: it would hide the next.
    fn set_quiet(&self, udid: &str, quiet: bool) {
        let mut boots = self.quiet_boots.lock().unwrap_or_else(|p| p.into_inner());
        if quiet {
            boots.insert(udid.to_string());
        } else {
            boots.remove(udid);
        }
    }

    pub async fn shutdown(&self, tenant: &Tenant, udid: &str, act: &Act) -> Result<Device, String> {
        Self::check_udid(udid)?;
        let lock = self.device_lock(udid);
        let _guard = lock.lock().await;
        let device = self.device(tenant, udid).await?;
        act.ends_it()?;
        self.release(&tenant.name, udid).await;
        if device.state != "Shutdown"
            && let Err(e) = tenant.set.run(&["shutdown", udid]).await
            && !e.contains("current state: Shutdown")
        {
            return Err(e);
        }
        self.controls.ended(&tenant.key(udid));
        self.poke.notify_one();
        self.device(tenant, udid).await
    }

    pub async fn erase(&self, tenant: &Tenant, udid: &str, act: &Act) -> Result<Device, String> {
        Self::check_udid(udid)?;
        let lock = self.device_lock(udid);
        let _guard = lock.lock().await;
        let device = self.device(tenant, udid).await?;
        if device.state != "Shutdown" {
            return Err("shut the simulator down before erasing it".into());
        }
        act.ends_it()?;
        tenant.set.run(&["erase", udid]).await?;
        self.poke.notify_one();
        self.device(tenant, udid).await
    }

    /// How many simulators run on this Mac across every visible set, and the
    /// names of `tenant`'s own: nobody is told another tenant's.
    async fn booted(&self, tenant: &str) -> (usize, Vec<String>) {
        let mut all = 0;
        let mut mine = Vec::new();
        for name in tenant::known(&self.config.load()) {
            let Ok(t) = self.tenant(Some(&name)) else {
                continue;
            };
            let devices = t.set.devices().await.unwrap_or_default();
            let running = devices
                .into_iter()
                .filter(|d| d.state == "Booted" || d.state == "Booting");
            let names: Vec<String> = running.map(|d| d.name).collect();
            all += names.len();
            if name == tenant {
                mine = names;
            }
        }
        (all, mine)
    }

    /// Stop the bridge and any recording of a simulator going away.
    async fn release(&self, tenant: &str, udid: &str) {
        self.bridges.stop(tenant, udid).await;
        let recording = self
            .recordings
            .lock()
            .await
            .remove(&format!("{tenant}/{udid}"));
        if let Some(recording) = recording {
            let _ = self.finish_recording(tenant, udid, recording).await;
        }
    }

    // ── input ───────────────────────────────────────────────────────────

    /// The simulator's bridge, started on demand. Needs a booted device.
    pub async fn bridge(&self, tenant: &Tenant, udid: &str) -> Result<Arc<Bridge>, String> {
        Self::check_udid(udid)?;
        if let Some(bridge) = self.bridges.find(&tenant.name, udid) {
            return Ok(bridge);
        }
        let device = self.device(tenant, udid).await?;
        if device.state != "Booted" {
            return Err(self.not_booted(tenant, &device));
        }
        self.bridges
            .get_or_start(tenant, udid, &self.data_root())
            .await
    }

    /// Type text: key events for US-keyboard characters, paste otherwise.
    pub async fn type_text(
        &self,
        tenant: &Tenant,
        udid: &str,
        text: &str,
        act: &Act,
    ) -> Result<(), String> {
        let bridge = self.bridge(tenant, udid).await?;
        match keys::type_commands(text) {
            Some(cmds) => {
                bridge
                    .play(cmds.into_iter().map(|c| (c, 0)).collect(), act)
                    .await
            }
            None => {
                act.check()?;
                self.pbcopy(tenant, udid, text).await?;
                bridge
                    .play(
                        keys::chord_commands(&["cmd".into(), "v".into()])?
                            .into_iter()
                            .map(|c| (c, 0))
                            .collect(),
                        act,
                    )
                    .await
            }
        }
    }

    async fn pbcopy(&self, tenant: &Tenant, udid: &str, text: &str) -> Result<(), String> {
        use tokio::io::AsyncWriteExt;
        let mut args = vec!["simctl".to_string()];
        if let Some(path) = &tenant.set.path {
            args.push("--set".into());
            args.push(path.to_string_lossy().into_owned());
        }
        args.extend(["pbcopy".into(), udid.to_string()]);
        let mut child = tokio::process::Command::new("xcrun")
            .env("DEVELOPER_DIR", &tenant.set.developer_dir)
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("simctl pbcopy: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|e| format!("simctl pbcopy: {e}"))?;
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("simctl pbcopy failed".into())
        }
    }

    // ── media ───────────────────────────────────────────────────────────

    fn media_name(udid: &str, kind: &str, ext: &str) -> String {
        format!("{udid}/{kind}-{}.{ext}", now_ms())
    }

    /// Save a PNG screenshot; returns its info and a small JPEG preview.
    pub async fn screenshot(
        &self,
        tenant: &Tenant,
        udid: &str,
        preview: bool,
        act: &Act,
    ) -> Result<Shot, String> {
        let device = self.device(tenant, udid).await?;
        if device.state != "Booted" {
            return Err(self.not_booted(tenant, &device));
        }
        let name = Self::media_name(udid, "screenshot", "png");
        let path = tenant.media_path(&name)?;
        tokio::fs::create_dir_all(tenant.media_dir(udid))
            .await
            .map_err(|e| format!("create media folder: {e}"))?;
        let path_str = path.to_string_lossy().into_owned();
        act.check()?;
        let taken = tenant
            .set
            .run(&["io", udid, "screenshot", "--type=png", &path_str])
            .await;
        if let Err(stopped) = act.check() {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(stopped);
        }
        taken?;
        let png = tokio::fs::read(&path)
            .await
            .map_err(|e| format!("read screenshot: {e}"))?;
        let (width, height) = png_size(&png).unwrap_or((0, 0));
        let preview = if preview {
            Some(jpeg_preview(&path, width.max(height)).await?)
        } else {
            None
        };
        let info = MediaInfo {
            name: name.clone(),
            udid: udid.to_string(),
            kind: "screenshot".into(),
            mime: "image/png".into(),
            bytes: png.len() as u64,
            created_ms: now_ms(),
        };
        self.media_event(&tenant.name, udid, &name, "screenshot", "added");
        Ok(Shot {
            media: info,
            device: device.name,
            width,
            height,
            preview,
        })
    }

    pub async fn recording_start(
        &self,
        tenant: &Tenant,
        udid: &str,
        act: &Act,
    ) -> Result<String, String> {
        let device = self.device(tenant, udid).await?;
        if device.state != "Booted" {
            return Err(self.not_booted(tenant, &device));
        }
        let needs = self.disk_needed();
        let limit = u64::from(self.config.load().max_media_gb) * GB;
        let media = tenant.root.join("media");
        let (free, taken) = tokio::task::spawn_blocking(move || {
            (room::free_disk(&media), room::folder_size(&media))
        })
        .await
        .map_err(|e| format!("could not look at the disk: {e}"))?;
        needs.met(None, free, &[])?;
        if limit > 0 && taken >= limit {
            return Err(format!(
                "screenshots and recordings take {} already (max_media_gb {}): delete some first",
                gb(taken),
                limit / GB
            ));
        }
        let key = format!("{}/{udid}", tenant.name);
        if self.recordings.lock().await.contains_key(&key) {
            return Err("this simulator is already recording".into());
        }
        let name = Self::media_name(udid, "recording", "mov");
        let path = tenant.media_path(&name)?;
        tokio::fs::create_dir_all(tenant.media_dir(udid))
            .await
            .map_err(|e| format!("create media folder: {e}"))?;
        let path_str = path.to_string_lossy().into_owned();
        act.check()?;
        let mut child = tenant.set.spawn(&[
            "io",
            udid,
            "recordVideo",
            "--codec=h264",
            "--mask=black",
            "--force",
            &path_str,
        ])?;
        // simctl prints "Recording started" once the first frame is in.
        let stderr = child.stderr.take().ok_or("recordVideo stderr")?;
        let mut lines = BufReader::new(stderr).lines();
        let started = tokio::time::timeout(Duration::from_secs(15), async {
            let mut last = String::new();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.contains("Recording started") {
                    return Ok(());
                }
                last = line;
            }
            Err(if last.is_empty() {
                "recordVideo exited".to_string()
            } else {
                last
            })
        })
        .await;
        match started {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(format!("recording failed: {e}")),
            Err(_) => {
                let _ = child.kill().await;
                return Err("recording did not start in 15s".into());
            }
        }
        // Keep draining stderr so simctl never blocks on a full pipe.
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        let mut recordings = self.recordings.lock().await;
        let may_stay = if recordings.contains_key(&key) {
            // A concurrent start won.
            Err("this simulator is already recording".to_string())
        } else {
            // Whoever takes control from here on finds it and ends it.
            act.check()
        };
        if let Err(refused) = may_stay {
            // Nobody learns its name, so nothing of it is kept.
            let _ = child.kill().await;
            let _ = tokio::fs::remove_file(&path).await;
            return Err(refused);
        }
        recordings.insert(
            key,
            Recording {
                child,
                name: name.clone(),
                path,
                started_ms: now_ms(),
                by_a_chat: act.chat().is_some(),
            },
        );
        Ok(name)
    }

    pub async fn recording_stop(
        &self,
        tenant: &Tenant,
        udid: &str,
    ) -> Result<Option<(MediaInfo, i64)>, String> {
        Self::check_udid(udid)?;
        let recording = self
            .recordings
            .lock()
            .await
            .remove(&format!("{}/{udid}", tenant.name));
        match recording {
            Some(recording) => self
                .finish_recording(&tenant.name, udid, recording)
                .await
                .map(Some),
            None => Ok(None),
        }
    }

    async fn finish_recording(
        &self,
        tenant: &str,
        udid: &str,
        recording: Recording,
    ) -> Result<(MediaInfo, i64), String> {
        recording.interrupt();
        self.save_recording(tenant, udid, recording).await
    }

    /// Wait for the movie of an interrupted recording.
    async fn save_recording(
        &self,
        tenant: &str,
        udid: &str,
        mut recording: Recording,
    ) -> Result<(MediaInfo, i64), String> {
        if tokio::time::timeout(Duration::from_secs(30), recording.child.wait())
            .await
            .is_err()
        {
            let _ = recording.child.kill().await;
        }
        let duration_ms = now_ms() - recording.started_ms;
        let bytes = tokio::fs::metadata(&recording.path)
            .await
            .map(|m| m.len())
            .map_err(|_| "the recording produced no file".to_string())?;
        self.media_event(tenant, udid, &recording.name, "recording", "added");
        Ok((
            MediaInfo {
                name: recording.name,
                udid: udid.to_string(),
                kind: "recording".into(),
                mime: "video/quicktime".into(),
                bytes,
                created_ms: recording.started_ms,
            },
            duration_ms,
        ))
    }

    pub async fn media_list(
        &self,
        tenant: &Tenant,
        udid: Option<&str>,
    ) -> Result<Vec<MediaInfo>, String> {
        if let Some(udid) = udid {
            Self::check_udid(udid)?;
        }
        let recording: Vec<String> = self
            .recordings
            .lock()
            .await
            .values()
            .map(|r| r.name.clone())
            .collect();
        let mut out = Vec::new();
        let Ok(mut dirs) = tokio::fs::read_dir(tenant.root.join("media")).await else {
            return Ok(out);
        };
        while let Ok(Some(dir)) = dirs.next_entry().await {
            let dev = dir.file_name().to_string_lossy().into_owned();
            if !is_udid(&dev) || udid.is_some_and(|u| u != dev) {
                continue;
            }
            let Ok(mut files) = tokio::fs::read_dir(dir.path()).await else {
                continue;
            };
            while let Ok(Some(file)) = files.next_entry().await {
                let name = format!("{dev}/{}", file.file_name().to_string_lossy());
                if tenant.media_path(&name).is_err() || recording.contains(&name) {
                    continue;
                }
                let Ok(meta) = file.metadata().await else {
                    continue;
                };
                let (kind, mime) = if name.ends_with(".png") {
                    ("screenshot", "image/png")
                } else {
                    ("recording", "video/quicktime")
                };
                out.push(MediaInfo {
                    udid: dev.clone(),
                    kind: kind.into(),
                    mime: mime.into(),
                    bytes: meta.len(),
                    created_ms: created_ms(&name).unwrap_or(0),
                    name,
                });
            }
        }
        out.sort_by_key(|m| std::cmp::Reverse(m.created_ms));
        Ok(out)
    }

    /// One base64 slice of a media file: (data, bytes read, total bytes).
    pub async fn media_read(
        &self,
        tenant: &Tenant,
        name: &str,
        offset: u64,
        length: u64,
    ) -> Result<(String, u64, u64), String> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let path = tenant.media_path(name)?;
        let mut file = tokio::fs::File::open(&path)
            .await
            .map_err(|_| format!("no media named '{name}'"))?;
        let total = file.metadata().await.map_err(|e| e.to_string())?.len();
        let length = length
            .clamp(1, MAX_READ_CHUNK)
            .min(total.saturating_sub(offset));
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(|e| e.to_string())?;
        let mut buf = vec![0; length as usize];
        file.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
        Ok((
            base64::engine::general_purpose::STANDARD.encode(buf),
            length,
            total,
        ))
    }

    pub async fn media_delete(&self, tenant: &Tenant, name: &str) -> Result<bool, String> {
        let path = tenant.media_path(name)?;
        let removed = tokio::fs::remove_file(&path).await.is_ok();
        if removed {
            let (udid, _) = name.split_once('/').unwrap_or_default();
            let kind = if name.ends_with(".png") {
                "screenshot"
            } else {
                "recording"
            };
            self.media_event(&tenant.name, udid, name, kind, "removed");
        }
        Ok(removed)
    }

    /// The screenshots and recordings of simulators that are gone, and the
    /// simulators there are. Looked at in this order: one made meanwhile keeps its
    /// own.
    async fn left_over(&self, tenant: &Tenant) -> Result<(Vec<MediaInfo>, Vec<Device>), String> {
        let mut media = self.media_list(tenant, None).await?;
        let devices = self.devices(tenant).await?;
        let folder = Self::set_folder(tenant);
        media.retain(|m| is_gone(&m.udid, &devices, &folder));
        Ok((media, devices))
    }

    /// Delete them, and tell how much that was.
    pub async fn delete_left_over(&self, tenant: &Tenant) -> Result<LeftOver, String> {
        let (left, _) = self.left_over(tenant).await?;
        let mut deleted = Vec::new();
        for media in left {
            if self.media_delete(tenant, &media.name).await? {
                deleted.push(media.bytes);
            }
        }
        Ok(LeftOver::of(deleted.into_iter()))
    }

    /// `act` does something: tell live previews that `function` drives this
    /// simulator, and viewers whose it is from now on. Call it in
    /// the handler's own task: it tells whether a chat did it.
    pub fn used(self: &Arc<Self>, act: &Act, tenant: &str, udid: &str, function: &str) {
        if act.did() {
            let (sim, key) = (self.clone(), format!("{tenant}/{udid}"));
            tokio::spawn(async move { sim.tell(&key, "use").await });
        }
        self.events.activity(ActivityEvent {
            tenant: tenant.into(),
            udid: udid.into(),
            function: function.into(),
            by_a_chat: called_by_a_chat(),
            chats: shown_in(calling_session(), act.chat()),
            timestamp: now_ms(),
        });
    }

    fn media_event(&self, tenant: &str, udid: &str, name: &str, kind: &str, change: &str) {
        self.events.media(MediaChangedEvent {
            tenant: tenant.into(),
            udid: udid.into(),
            name: name.into(),
            kind: kind.into(),
            change: change.into(),
            timestamp: now_ms(),
        });
    }

    // ── background work ─────────────────────────────────────────────────

    /// Watch every tenant's set; emit changes; release what went away.
    pub async fn watch_loop(self: Arc<Self>) {
        loop {
            self.poll().await;
            tokio::select! {
                _ = tokio::time::sleep(POLL_INTERVAL) => {}
                _ = self.poke.notified() => {}
            }
        }
    }

    // ponytail: lists every tenant's set each tick (one simctl per tenant);
    // switch to CoreSimulator device notifications if tenants reach dozens.
    async fn poll(&self) {
        let cfg = self.config.load_full();
        let mut seen = self.seen.lock().await;
        let baseline = seen.is_none();
        let seen = seen.get_or_insert_with(HashMap::new);
        for name in tenant::known(&cfg) {
            let Ok(t) = self.tenant(Some(&name)) else {
                continue;
            };
            let Ok(devices) = t.set.devices().await else {
                continue;
            };
            let now: HashMap<String, Device> =
                devices.into_iter().map(|d| (d.udid.clone(), d)).collect();
            let before = seen.insert(name.clone(), now.clone()).unwrap_or_default();
            if baseline {
                continue;
            }
            for (udid, device) in &now {
                let (change, previous_state) = match before.get(udid) {
                    None => ("added", String::new()),
                    Some(old) if old != device => ("updated", old.state.clone()),
                    _ => continue,
                };
                if device.state != "Booted" {
                    self.release(&name, udid).await;
                }
                let key = format!("{name}/{udid}");
                match device.state.as_str() {
                    // Not one that is only new, or about to be booted.
                    "Shutdown" if !matches!(previous_state.as_str(), "" | "Shutdown") => {
                        self.controls.ended(&key);
                    }
                    // Somebody else brought it back.
                    "Booted" if self.controls.given_up(&key).is_some() => {
                        self.controls.started(&key, false);
                    }
                    _ => {}
                }
                let quiet = device.state == "Booted"
                    && self
                        .quiet_boots
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .remove(udid);
                self.events.device(DeviceChangedEvent {
                    tenant: name.clone(),
                    udid: udid.clone(),
                    name: device.name.clone(),
                    state: device.state.clone(),
                    previous_state,
                    change: change.into(),
                    chats: self.shown_in(&format!("{name}/{udid}")),
                    preview: !quiet,
                    timestamp: now_ms(),
                });
            }
            for (udid, device) in before.iter().filter(|(u, _)| !now.contains_key(*u)) {
                self.release(&name, udid).await;
                self.controls.forget(&format!("{name}/{udid}"));
                self.events.device(DeviceChangedEvent {
                    tenant: name.clone(),
                    udid: udid.clone(),
                    name: device.name.clone(),
                    state: "Deleted".into(),
                    previous_state: device.state.clone(),
                    change: "removed".into(),
                    chats: Vec::new(),
                    preview: true,
                    timestamp: now_ms(),
                });
            }
        }
    }

    /// Stop over-long recordings; retire idle bridges.
    pub async fn sweep_loop(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            self.bridges.sweep().await;
            for (key, change, over) in self.controls.lapse() {
                if let Some(over) = over {
                    self.let_go(&key, over).await;
                }
                self.tell(&key, change).await;
            }
            let idle = self.config.load().idle_shutdown_minutes;
            if idle > 0 {
                self.give_up_unused(Duration::from_secs(u64::from(idle) * 60))
                    .await;
            }
            let max_ms = self.config.load().max_recording_seconds as i64 * 1000;
            let expired: Vec<(String, Recording)> = {
                let mut recordings = self.recordings.lock().await;
                let keys: Vec<String> = recordings
                    .iter()
                    .filter(|(_, r)| now_ms() - r.started_ms > max_ms)
                    .map(|(k, _)| k.clone())
                    .collect();
                keys.into_iter()
                    .filter_map(|k| recordings.remove(&k).map(|r| (k, r)))
                    .collect()
            };
            for (key, recording) in expired {
                let (tenant, udid) = key.split_once('/').unwrap_or_default();
                tracing::info!(tenant, udid, "recording reached max_recording_seconds");
                let _ = self.finish_recording(tenant, udid, recording).await;
            }
        }
    }

    /// Shut down what an agent started and nobody used, watched or controlled
    /// for `limit`.
    pub async fn give_up_unused(self: &Arc<Self>, limit: Duration) {
        // A movie is being made of it.
        for key in self.recordings.lock().await.keys() {
            self.controls.seen(key);
        }
        for key in self.controls.unused(limit) {
            let (name, udid) = key.split_once('/').unwrap_or_default();
            let Ok(tenant) = self.tenant(Some(name)) else {
                continue;
            };
            // Work in Simulator.app or by xcodebuild goes past this worker.
            if tenant.set.path.is_none() && xcode_is_at_work().await {
                self.controls.seen(&key);
                continue;
            }
            // Somebody may have come back meanwhile.
            let Some(act) = self.controls.begin_giving_up(&key, limit) else {
                continue;
            };
            let (sim, key, udid) = (self.clone(), key.clone(), udid.to_string());
            tokio::spawn(async move {
                match sim.shutdown(&tenant, &udid, &act).await {
                    Ok(device) => {
                        sim.controls.give_up(&key, limit);
                        tracing::info!(key, name = device.name, "nobody used it: shut down");
                    }
                    Err(error) => {
                        tracing::warn!(key, error, "an unused simulator stays on");
                    }
                }
            });
        }
    }

    pub async fn shutdown_all(&self) {
        let recordings: Vec<(String, Recording)> = self.recordings.lock().await.drain().collect();
        for (key, recording) in recordings {
            let (tenant, udid) = key.split_once('/').unwrap_or_default();
            let _ = self.finish_recording(tenant, udid, recording).await;
        }
        self.bridges.stop_all().await;
    }
}

/// Whether somebody works with the Mac's own simulators outside this worker, as
/// far as that can be seen.
async fn xcode_is_at_work() -> bool {
    tokio::process::Command::new("/usr/bin/pgrep")
        .args(["-x", "Simulator|xcodebuild"])
        .stdout(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|status| status.success())
}

/// The created simulators that were not deleted since.
fn still_there(made: impl IntoIterator<Item = String>, devices: &[Device]) -> Vec<String> {
    made.into_iter()
        .filter(|udid| devices.iter().any(|d| d.udid == *udid))
        .collect()
}

/// Width/height from a PNG's IHDR.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let w = png.get(16..20)?;
    let h = png.get(20..24)?;
    Some((
        u32::from_be_bytes(w.try_into().ok()?),
        u32::from_be_bytes(h.try_into().ok()?),
    ))
}

/// `<kind>-<ms>.<ext>` → ms.
fn created_ms(name: &str) -> Option<i64> {
    let file = name.rsplit('/').next()?;
    let stem = file.split('.').next()?;
    stem.rsplit('-').next()?.parse().ok()
}

/// Base64 bytes a screenshot preview may take. The harness caps a whole
/// result at 256 KB and counts the image twice (content and details).
const PREVIEW_BUDGET: usize = 96 * 1024;

pub struct Shot {
    pub media: MediaInfo,
    /// The simulator's name.
    pub device: String,
    /// Screenshot pixels: the coordinate space of touch.
    pub width: u32,
    pub height: u32,
    pub preview: Option<Preview>,
}

pub struct Preview {
    /// Base64 JPEG.
    pub data: String,
    /// Longest edge, in pixels.
    pub edge: u32,
}

/// A JPEG of the screenshot for the model, via macOS `sips`: the largest
/// (longest edge, quality) step whose base64 fits [`PREVIEW_BUDGET`].
async fn jpeg_preview(png: &Path, longest: u32) -> Result<Preview, String> {
    const STEPS: [(u32, u32); 4] = [(1024, 60), (900, 55), (800, 50), (640, 45)];
    let out = png.with_extension("preview.jpg");
    let mut result = Err("could not encode the screenshot preview".to_string());
    for (edge, quality) in STEPS {
        let edge = edge.min(longest.max(1));
        let status = tokio::process::Command::new("sips")
            .args(["-s", "format", "jpeg", "-s", "formatOptions"])
            .arg(quality.to_string())
            .arg("-Z")
            .arg(edge.to_string())
            .arg(png)
            .arg("--out")
            .arg(&out)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .map_err(|e| format!("sips: {e}"))?;
        if !status.success() {
            break;
        }
        let Ok(bytes) = tokio::fs::read(&out).await else {
            break;
        };
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let fits = data.len() <= PREVIEW_BUDGET;
        result = Ok(Preview { data, edge });
        if fits {
            break;
        }
    }
    let _ = tokio::fs::remove_file(&out).await;
    result
}

pub fn content_blocks(image_b64: Option<String>, text: String) -> Value {
    let mut blocks = Vec::new();
    if let Some(data) = image_b64 {
        blocks.push(json!({ "type": "image", "mime": "image/jpeg", "data": data }));
    }
    blocks.push(json!({ "type": "text", "text": text }));
    Value::Array(blocks)
}

/// Whether a simulator is gone for sure, as its pictures can't come back: simctl
/// doesn't list it, and its own folder in the set's is gone as well. An empty list
/// alone proves nothing.
fn is_gone(udid: &str, devices: &[Device], folder: &Path) -> bool {
    let listed = devices.iter().any(|d| d.udid == udid);
    let no_folder = matches!(folder.join(udid).try_exists(), Ok(false));
    !listed && no_folder && (!devices.is_empty() || folder.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(n: usize) -> Device {
        Device {
            udid: format!("5FEFD8EB-AB2D-4B6A-A5AB-{n:012}"),
            name: format!("iPhone {n}"),
            state: "Shutdown".into(),
            runtime: String::new(),
            device_type: String::new(),
            available: true,
        }
    }

    #[test]
    fn a_simulator_is_gone_only_when_its_folder_is_too() {
        let set = std::env::temp_dir().join(format!("ios-simulator-gone-{}", std::process::id()));
        let (here, other) = (device(1), device(2));
        let listed = [here.clone()];
        // No set yet, and simctl names none: nothing is known.
        assert!(!is_gone(&other.udid, &[], &set));
        std::fs::create_dir_all(set.join(&here.udid)).unwrap();
        assert!(!is_gone(&here.udid, &listed, &set));
        // simctl doesn't name it for a moment.
        assert!(!is_gone(&here.udid, &[], &set));
        assert!(is_gone(&other.udid, &listed, &set));
        // The last one was deleted, and what it left can still go.
        assert!(is_gone(&other.udid, &[], &set));
        std::fs::remove_dir_all(&set).unwrap();
    }

    #[test]
    fn xcodes_own_simulators_use_up_no_quota() {
        let devices: Vec<Device> = (0..12).map(device).collect();
        assert!(still_there([], &devices).is_empty());
        // One of ours, and one of ours that is deleted.
        let made = vec![device(3).udid, device(99).udid];
        assert_eq!(still_there(made, &devices), vec![device(3).udid]);
    }

    #[test]
    fn png_size_reads_ihdr() {
        let mut png = vec![0u8; 24];
        png[16..20].copy_from_slice(&1206u32.to_be_bytes());
        png[20..24].copy_from_slice(&2622u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((1206, 2622)));
        assert_eq!(png_size(&[0; 8]), None);
    }

    #[test]
    fn media_names_carry_their_timestamp() {
        assert_eq!(
            created_ms("5FEFD8EB-AB2D-4B6A-A5AB-6604312D1993/recording-1790532937493.mov"),
            Some(1790532937493)
        );
    }
}
