//! The recordings the worker keeps, under `<data_dir>/recordings`. Each is a
//! small record (`<id>.json`), a poster (`<id>.jpg`) and the video, which is
//! beside them unless the caller named a place of its own. They stay until
//! somebody deletes them or a limit of the settings is reached.
//!
//! A record is written before its film begins, as `recording`. One found so
//! when the worker starts is a film a crash cut: it is finished from what
//! ffmpeg had written, or removed, and never shown before that.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::encoder::{Ffmpeg, Filmed, Format, partial_of};
use crate::config::{SharedConfig, WorkerConfig};
use crate::events::{Emitter, EventKind, RecordingChange, RecordingChangedEvent};
use crate::session::now_ms;

const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

/// The most bytes one `browser::recording::read` returns: what the iii app's
/// player asks for at a time, and well inside a bus message.
pub const MAX_READ_BYTES: u64 = 768 * 1024;

/// A film cut by a crash is finished once its file has not grown for this
/// long: the ffmpeg of a killed worker takes a moment to end by itself.
const SETTLED: Duration = Duration::from_secs(2);
/// A file that still grows after this long is somebody else's.
const SETTLE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordingState {
    /// Being recorded now: the numbers are of this moment.
    Recording,
    /// Whole, from its start to its stop.
    Ready,
    /// Playable, but not what was asked for: cut short, or not at the
    /// caller's path. `note` says why.
    Recovered,
}

/// Where a recording was put in Storage (`browser::recording::keep`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeptCopy {
    pub bucket: String,
    pub key: String,
    /// `iii://storage/<bucket>/<key>`: opens it in the iii apps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    pub kept_ms: i64,
}

/// One recording, as the worker keeps it and as every function returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordingInfo {
    pub recording_id: String,
    /// The tab it was made of.
    pub session_id: String,
    pub state: RecordingState,
    pub format: Format,
    /// Where the video is, absolute. While it records: where it will be.
    pub path: String,
    /// The video is in the worker's own folder, where the limits of the
    /// settings apply. False when the caller named the place.
    pub in_worker: bool,
    pub width: u32,
    pub height: u32,
    /// The page's title and address at the start. Absent for an incognito
    /// tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub incognito: bool,
    /// Who asked for it, when the caller said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    pub started_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<i64>,
    /// How long the video is. While it records: how long it has been.
    pub duration_ms: i64,
    /// Pictures in the file.
    pub frames: u64,
    pub size_bytes: u64,
    /// It has a still (`browser::recording::read` with `poster: true`).
    pub has_poster: bool,
    /// Why it is shorter than it should be, or not where it was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The copy in Storage, once there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<KeptCopy>,
    /// When the worker will delete it by age (`recordings_max_days`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<i64>,
    /// The video is no longer at `path`: moved, replaced or deleted by
    /// something else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

impl RecordingInfo {
    /// The words a caller reads instead of `ok: true`.
    pub fn cut_short(&self) -> String {
        format!(
            "{}. What was recorded, {:.1} s, is kept as {} ({})",
            self.note.as_deref().unwrap_or("the recording was cut"),
            self.duration_ms as f64 / 1_000.0,
            self.recording_id,
            self.path
        )
    }
}

/// How a running recording is doing.
pub struct Running {
    pub began: Instant,
    pub encoded: Box<dyn Fn() -> u64 + Send + Sync>,
}

struct Entry {
    info: RecordingInfo,
    running: Option<Running>,
}

/// The limits of the settings; None is no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Limits {
    age_ms: Option<i64>,
    bytes: Option<u64>,
}

impl Limits {
    fn of(config: &WorkerConfig) -> Self {
        let set = |n: u64| (n > 0).then_some(n);
        Self {
            age_ms: set(config.recordings_max_days).map(|days| {
                i64::try_from(days)
                    .unwrap_or(i64::MAX)
                    .saturating_mul(DAY_MS)
            }),
            bytes: set(config.recordings_max_mb).map(|mb| mb.saturating_mul(1024 * 1024)),
        }
    }
}

pub struct Library {
    dir: PathBuf,
    entries: Mutex<BTreeMap<String, Entry>>,
    config: SharedConfig,
    emitter: Arc<Emitter>,
    counter: AtomicU64,
    /// Something the limits are measured on changed.
    changed: Notify,
}

impl Library {
    /// Read the records of `<data_dir>/recordings`. Nothing is created until
    /// the first recording.
    pub fn open(data_dir: &Path, config: SharedConfig, emitter: Arc<Emitter>) -> Arc<Self> {
        let dir = data_dir.join("recordings");
        let library = Self {
            entries: Mutex::new(read_records(&dir)),
            dir,
            config,
            emitter,
            counter: AtomicU64::new(0),
            changed: Notify::new(),
        };
        Arc::new(library)
    }

    /// Finish what a crash cut, then keep to the limits: a removal happens
    /// when it is due, and nothing wakes in between.
    pub fn spawn_keeper(self: &Arc<Self>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let library = self.clone();
        runtime.spawn(async move {
            library.recover().await;
            loop {
                library.enforce_limits().await;
                crate::deadline::until_due(&library.changed, || library.next_removal()).await;
            }
        });
    }

    /// The settings may have new limits.
    pub fn config_changed(&self) {
        self.changed.notify_one();
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A new id, which is also the file's name: when it began (UTC), and
    /// enough to tell two of one second apart.
    pub fn new_id(&self) -> String {
        let now = now_ms();
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        let salt = (uuid::Uuid::new_v4().as_u128() as u16).wrapping_add(count as u16);
        format!("rec-{}-{salt:04x}", utc_stamp(now))
    }

    /// The video of `id` in the worker's own folder.
    pub fn own_path(&self, id: &str, format: Format) -> PathBuf {
        self.dir.join(format!("{id}.{}", format.as_str()))
    }

    /// The film while it is being made, whatever the final format.
    pub fn film_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.part.mkv"))
    }

    fn poster_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.jpg"))
    }

    fn record_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// The folder, for its owner's eyes only: films show what was on the
    /// page.
    pub fn create_dir(&self) -> Result<(), String> {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&self.dir)
            .map_err(|e| format!("cannot create {}: {e}", self.dir.display()))
    }

    /// Write the record beside its final name, then rename it.
    fn save(&self, info: &RecordingInfo) -> Result<(), String> {
        let path = self.record_path(&info.recording_id);
        let partial = partial_of(&path)?;
        let json = serde_json::to_vec_pretty(info).map_err(|e| e.to_string())?;
        std::fs::write(&partial, json)
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// A film begins.
    pub fn begin(&self, info: RecordingInfo, running: Running) -> Result<(), String> {
        self.save(&info)?;
        self.entries().insert(
            info.recording_id.clone(),
            Entry {
                info,
                running: Some(running),
            },
        );
        Ok(())
    }

    /// The still of a recording: its first picture, made small.
    pub fn save_poster(&self, id: &str, picture: &[u8]) -> Result<(), String> {
        let image = image::load_from_memory_with_format(picture, image::ImageFormat::Jpeg)
            .map_err(|e| e.to_string())?
            .thumbnail(640, 640);
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 75)
            .encode_image(&image)
            .map_err(|e| e.to_string())?;
        std::fs::write(self.poster_path(id), jpeg).map_err(|e| e.to_string())?;
        if self.update(id, |info| info.has_poster = true).is_err() {
            // Gone meanwhile.
            let _ = std::fs::remove_file(self.poster_path(id));
        }
        Ok(())
    }

    /// Change a record in memory and on disk, one change at a time.
    fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut RecordingInfo),
    ) -> Result<RecordingInfo, String> {
        let mut entries = self.entries();
        let entry = entries.get_mut(id).ok_or_else(|| not_found(id))?;
        change(&mut entry.info);
        if entry.info.state != RecordingState::Recording {
            entry.running = None;
        }
        // The disk may be full: the recording is still there until the
        // worker ends.
        if let Err(error) = self.save(&entry.info) {
            tracing::warn!(recording_id = %id, %error, "recording's record not saved");
        }
        Ok(entry.info.clone())
    }

    /// Turn the film of `id` into its video. `cut` is why the film ended
    /// before its time, if it did. The video goes where it was asked for;
    /// when that fails (the disk is full, the folder is gone) it stays in
    /// the worker's folder rather than being lost, except for an incognito
    /// tab, which leaves nothing where nobody asked. `None`: there was
    /// nothing playable, and nothing is left of it.
    pub async fn develop(
        &self,
        ffmpeg: &Ffmpeg,
        id: &str,
        cut: Option<String>,
    ) -> Result<RecordingInfo, String> {
        let info = self
            .entries()
            .get(id)
            .map(|entry| entry.info.clone())
            .ok_or_else(|| not_found(id))?;
        let film = self.film_path(id);
        let asked = PathBuf::from(&info.path);
        let own = self.own_path(id, info.format);
        let mut note = cut;
        let mut made: Result<(PathBuf, Filmed), String> = ffmpeg
            .copy(&film, info.format, &asked)
            .await
            .map(|filmed| (asked.clone(), filmed));
        if let Err(why) = &made {
            note.get_or_insert_with(|| why.clone());
            if asked != own && !info.incognito {
                made = ffmpeg
                    .copy(&film, info.format, &own)
                    .await
                    .map(|filmed| (own, filmed));
            }
        }
        let _ = std::fs::remove_file(&film);
        let (path, filmed) = match made {
            Ok(made) => made,
            Err(why) => {
                self.forget(id);
                self.changed(id, &info.session_id, RecordingChange::Failed)
                    .await;
                return Err(format!(
                    "{}. There is nothing to play, so nothing was kept",
                    note.unwrap_or(why)
                ));
            }
        };
        let info = self.update(id, |info| {
            info.in_worker = path.parent() == Some(&self.dir);
            info.path = path.display().to_string();
            info.state = match note {
                None => RecordingState::Ready,
                Some(_) => RecordingState::Recovered,
            };
            info.note = note;
            info.ended_ms = Some(info.started_ms + filmed.duration_ms as i64);
            info.duration_ms = filmed.duration_ms as i64;
            info.frames = filmed.frames;
            info.size_bytes = filmed.size_bytes;
        })?;
        self.changed(id, &info.session_id, RecordingChange::Finished)
            .await;
        self.changed.notify_one();
        Ok(self.shown(info, None))
    }

    /// A film that never began.
    pub fn cancel(&self, id: &str) {
        let _ = std::fs::remove_file(self.film_path(id));
        self.forget(id);
    }

    /// Drop the record and the poster, not the video.
    fn forget(&self, id: &str) {
        self.entries().remove(id);
        for path in [self.record_path(id), self.poster_path(id)] {
            let _ = std::fs::remove_file(path);
        }
    }

    pub async fn changed(&self, id: &str, session_id: &str, change: RecordingChange) {
        self.emitter
            .emit(
                EventKind::RecordingChanged,
                session_id,
                &RecordingChangedEvent {
                    recording_id: id.to_string(),
                    session_id: session_id.to_string(),
                    change,
                    timestamp: now_ms(),
                },
            )
            .await;
    }

    /// `info` with what is only known when it is asked for.
    fn shown(&self, mut info: RecordingInfo, running: Option<&Running>) -> RecordingInfo {
        if let Some(running) = running {
            info.duration_ms = running.began.elapsed().as_millis() as i64;
            info.frames = (running.encoded)();
            info.size_bytes = std::fs::metadata(self.film_path(&info.recording_id))
                .map(|m| m.len())
                .unwrap_or(0);
            return info;
        }
        info.missing = checked_len(&info).is_err();
        info.expires_ms = Limits::of(&self.config.load())
            .age_ms
            .filter(|_| info.in_worker)
            .and_then(|age| Some(info.ended_ms?.saturating_add(age)));
        info
    }

    /// Every recording, newest first, the running ones included.
    pub fn list(&self, session_id: Option<&str>) -> Vec<RecordingInfo> {
        let mut list: Vec<RecordingInfo> = self
            .entries()
            .values()
            .filter(|entry| entry.presentable())
            .filter(|entry| session_id.is_none_or(|id| entry.info.session_id == id))
            .map(|entry| self.shown(entry.info.clone(), entry.running.as_ref()))
            .collect();
        list.sort_by_key(|info| std::cmp::Reverse(info.started_ms));
        list
    }

    pub fn get(&self, id: &str) -> Result<RecordingInfo, String> {
        self.entries()
            .get(id)
            .filter(|entry| entry.presentable())
            .map(|entry| self.shown(entry.info.clone(), entry.running.as_ref()))
            .ok_or_else(|| not_found(id))
    }

    /// A recording whose video can be used.
    pub fn finished(&self, id: &str) -> Result<RecordingInfo, String> {
        let info = self.get(id)?;
        match info.state {
            RecordingState::Recording => Err(format!(
                "{id} is still being recorded; stop it first with browser::recording::stop"
            )),
            _ => Ok(info),
        }
    }

    /// The still, whole.
    pub fn poster(&self, id: &str) -> Result<Vec<u8>, String> {
        let info = self.get(id)?;
        if !info.has_poster {
            return Err(format!("{id} has no still"));
        }
        std::fs::read(self.poster_path(id)).map_err(|e| format!("cannot read the still: {e}"))
    }

    /// The video's file, open for reading.
    pub fn open_video(&self, id: &str) -> Result<(RecordingInfo, std::fs::File), String> {
        let info = self.finished(id)?;
        checked_len(&info)?;
        let file = std::fs::File::open(&info.path)
            .map_err(|e| format!("cannot read {}: {e}", info.path))?;
        Ok((info, file))
    }

    /// Bytes `offset..offset + length` of the video, at most
    /// [`MAX_READ_BYTES`]; none past its end.
    pub fn read(&self, id: &str, offset: u64, length: u64) -> Result<Vec<u8>, String> {
        let (info, mut file) = self.open_video(id)?;
        let mut bytes = Vec::new();
        if offset >= info.size_bytes {
            return Ok(bytes);
        }
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| {
                file.take(length.min(MAX_READ_BYTES))
                    .read_to_end(&mut bytes)
            })
            .map_err(|e| format!("cannot read {}: {e}", info.path))?;
        Ok(bytes)
    }

    /// Remember the copy in Storage.
    pub async fn kept(&self, id: &str, kept: KeptCopy) -> Result<RecordingInfo, String> {
        let info = self.update(id, |info| info.kept = Some(kept))?;
        self.changed(id, &info.session_id, RecordingChange::Kept)
            .await;
        Ok(self.shown(info, None))
    }

    /// Delete a recording; the video too when it is in the worker's folder.
    /// Whether the video went is returned.
    pub async fn delete(&self, id: &str) -> Result<bool, String> {
        let info = self.finished(id)?;
        let deleted = info.in_worker && self.delete_video(&info)?;
        self.forget(id);
        self.changed(id, &info.session_id, RecordingChange::Deleted)
            .await;
        self.changed.notify_one();
        Ok(deleted)
    }

    fn delete_video(&self, info: &RecordingInfo) -> Result<bool, String> {
        match std::fs::remove_file(&info.path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("cannot delete {}: {e}", info.path)),
        }
    }

    /// Delete what is past the limits.
    async fn enforce_limits(&self) {
        let limits = Limits::of(&self.config.load());
        let infos: Vec<RecordingInfo> = self
            .entries()
            .values()
            .filter(|entry| entry.running.is_none())
            .map(|entry| entry.info.clone())
            .collect();
        for id in past_limits(&infos, limits, now_ms()) {
            match self.delete(&id).await {
                Ok(_) => tracing::info!(recording_id = %id, "recording removed by the limits"),
                Err(error) => tracing::warn!(recording_id = %id, %error, "recording not removed"),
            }
        }
    }

    /// When the next recording gets too old.
    fn next_removal(&self) -> Option<Instant> {
        let age = Limits::of(&self.config.load()).age_ms?;
        let ends = self
            .entries()
            .values()
            .filter(|entry| entry.info.removable())
            .filter_map(|entry| entry.info.ended_ms)
            .min()?;
        let wait = ends.saturating_add(age).saturating_sub(now_ms()).max(0) as u64;
        // One that could not be deleted is not tried again at once.
        Some(Instant::now() + Duration::from_millis(wait.max(60_000)))
    }

    /// Finish the films a crash cut.
    async fn recover(&self) {
        let cut: Vec<RecordingInfo> = self
            .entries()
            .values()
            .filter(|entry| !entry.presentable())
            .map(|entry| entry.info.clone())
            .collect();
        if cut.is_empty() {
            return;
        }
        let ffmpeg = match Ffmpeg::find().await {
            Ok(ffmpeg) => ffmpeg,
            Err(error) => {
                tracing::warn!(count = cut.len(), %error, "unfinished recordings wait for the next start");
                return;
            }
        };
        for info in cut {
            let id = &info.recording_id;
            if !settled(&self.film_path(id)).await {
                tracing::warn!(recording_id = %id, "unfinished recording left alone: its file still grows");
                continue;
            }
            // Half a copy, when the crash came during the last step.
            if let Ok(partial) = partial_of(Path::new(&info.path)) {
                let _ = std::fs::remove_file(partial);
            }
            let why = "the browser worker ended while it was recording".to_string();
            match self.develop(&ffmpeg, id, Some(why)).await {
                Ok(info) => {
                    tracing::info!(recording_id = %id, duration_ms = info.duration_ms, "unfinished recording recovered");
                }
                Err(error) => {
                    tracing::info!(recording_id = %id, %error, "unfinished recording removed");
                }
            }
        }
    }
}

impl Entry {
    /// Not a film a crash cut and nobody finished yet.
    fn presentable(&self) -> bool {
        self.running.is_some() || self.info.state != RecordingState::Recording
    }
}

impl RecordingInfo {
    /// The limits apply to it.
    fn removable(&self) -> bool {
        self.in_worker && self.state != RecordingState::Recording
    }
}

fn not_found(id: &str) -> String {
    format!("no recording '{id}'; browser::recording::list names them")
}

/// The length of a recording's video, as long as it is still the file the
/// worker wrote: an id never leads to something else put at its path.
fn checked_len(info: &RecordingInfo) -> Result<u64, String> {
    let moved = || {
        format!(
            "the video of {} is no longer at {}",
            info.recording_id, info.path
        )
    };
    let found = std::fs::symlink_metadata(&info.path).map_err(|_| moved())?;
    (found.is_file() && found.len() == info.size_bytes)
        .then_some(info.size_bytes)
        .ok_or_else(moved)
}

/// The recordings to delete: the ones older than the age limit, then the
/// oldest until the rest fits the size limit. The newest is never deleted
/// for its size, or a long one would be gone the moment it is stopped.
fn past_limits(infos: &[RecordingInfo], limits: Limits, now: i64) -> Vec<String> {
    let mut ours: Vec<&RecordingInfo> = infos.iter().filter(|info| info.removable()).collect();
    ours.sort_by_key(|info| std::cmp::Reverse(info.ended_ms));
    let mut total = 0_u64;
    let mut past = Vec::new();
    for (rank, info) in ours.iter().enumerate() {
        total = total.saturating_add(info.size_bytes);
        let old = limits
            .age_ms
            .is_some_and(|age| info.ended_ms.unwrap_or(0).saturating_add(age) <= now);
        let over = rank > 0 && limits.bytes.is_some_and(|most| total > most);
        if old || over {
            past.push(info.recording_id.clone());
        }
    }
    past.reverse();
    past
}

/// Wait until nothing writes `path` any more.
async fn settled(path: &Path) -> bool {
    let len = || std::fs::metadata(path).map(|m| m.len()).ok();
    let deadline = Instant::now() + SETTLE_LIMIT;
    let mut before = len();
    while Instant::now() < deadline {
        tokio::time::sleep(SETTLED).await;
        let now = len();
        if now == before {
            return true;
        }
        before = now;
    }
    false
}

fn read_records(dir: &Path) -> BTreeMap<String, Entry> {
    let Ok(files) = std::fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    let mut entries = BTreeMap::new();
    for path in files.flatten().map(|file| file.path()) {
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let read = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| {
                serde_json::from_slice::<RecordingInfo>(&raw).map_err(|e| e.to_string())
            });
        match read {
            // The name decides which files are its own.
            Ok(mut info) if path.file_stem().is_some_and(|s| *s == *info.recording_id) => {
                if info.in_worker {
                    // Beside its record, also when the whole folder moved.
                    let name = format!("{}.{}", info.recording_id, info.format.as_str());
                    info.path = dir.join(name).display().to_string();
                }
                entries.insert(
                    info.recording_id.clone(),
                    Entry {
                        info,
                        running: None,
                    },
                );
            }
            Ok(_) => tracing::warn!(path = %path.display(), "recording record of another id"),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "recording record unreadable");
            }
        }
    }
    entries
}

/// `20261229-083112`, in UTC.
fn utc_stamp(ms: i64) -> String {
    let seconds = ms.div_euclid(1_000);
    let (days, second) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Days to a date in the Gregorian calendar, counting years from March so
    // that a leap day is the last of its year (Hinnant's civil_from_days).
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        second / 3_600,
        second / 60 % 60,
        second % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(id: &str, ended_ms: i64, size_bytes: u64) -> RecordingInfo {
        RecordingInfo {
            recording_id: id.to_string(),
            session_id: "b1".to_string(),
            state: RecordingState::Ready,
            format: Format::Mp4,
            path: format!("/nowhere/{id}.mp4"),
            in_worker: true,
            width: 1280,
            height: 800,
            title: None,
            url: None,
            incognito: false,
            requested_by: None,
            started_ms: ended_ms - 1_000,
            ended_ms: Some(ended_ms),
            duration_ms: 1_000,
            frames: 15,
            size_bytes,
            has_poster: false,
            note: None,
            kept: None,
            expires_ms: None,
            missing: false,
        }
    }

    const NOW: i64 = 100 * DAY_MS;

    fn limits(days: i64, bytes: u64) -> Limits {
        Limits {
            age_ms: Some(days * DAY_MS),
            bytes: Some(bytes),
        }
    }

    #[test]
    fn the_oldest_go_first_when_the_folder_is_full() {
        let infos = [
            recording("new", NOW - 1, 400),
            recording("old", NOW - 4_000, 400),
            recording("older", NOW - 5_000, 400),
        ];
        assert_eq!(past_limits(&infos, limits(7, 1_200), NOW).len(), 0);
        assert_eq!(past_limits(&infos, limits(7, 1_000), NOW), ["older"]);
        assert_eq!(past_limits(&infos, limits(7, 500), NOW), ["older", "old"]);
        // Bigger than the limit by itself, and still there after the stop.
        assert_eq!(past_limits(&infos, limits(7, 1), NOW), ["older", "old"]);
    }

    #[test]
    fn what_is_too_old_goes_whatever_its_size() {
        let infos = [
            recording("week", NOW - 7 * DAY_MS, 1),
            recording("almost", NOW - 7 * DAY_MS + 1, 1),
        ];
        assert_eq!(past_limits(&infos, limits(7, 1_000), NOW), ["week"]);
        let none = Limits {
            age_ms: None,
            bytes: None,
        };
        assert!(past_limits(&infos, none, NOW).is_empty());
    }

    #[test]
    fn the_limits_leave_other_folders_and_running_films_alone() {
        let mut elsewhere = recording("elsewhere", 0, 10_000);
        elsewhere.in_worker = false;
        let mut running = recording("running", 0, 10_000);
        running.state = RecordingState::Recording;
        running.ended_ms = None;
        let infos = [elsewhere, running, recording("ours", NOW, 1)];
        assert!(past_limits(&infos, limits(7, 5), NOW).is_empty());
    }

    #[test]
    fn zero_in_the_settings_is_no_limit() {
        let config = WorkerConfig {
            recordings_max_days: 0,
            recordings_max_mb: 0,
            ..WorkerConfig::default()
        };
        assert_eq!(
            Limits::of(&config),
            Limits {
                age_ms: None,
                bytes: None
            }
        );
        assert_eq!(
            Limits::of(&WorkerConfig::default()),
            limits(7, 2 * 1024 * 1024 * 1024)
        );
    }

    #[test]
    fn stamps_are_utc_dates() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(951_827_696_000), "20000229-123456");
        assert_eq!(utc_stamp(1_767_225_599_999), "20251231-235959");
    }
}
