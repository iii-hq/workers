//! The recordings the worker keeps, under `<data_dir>/recordings`. Each is a
//! small record (`<id>.json`), a poster (`<id>.jpg`) and the video, which is
//! beside them unless the caller named a place of its own. They stay until
//! somebody deletes them or a limit of the settings is reached.
//!
//! A record is written before its film begins, as `recording`. One found so
//! when the worker starts is a film a crash cut: it is finished from what
//! ffmpeg had written, or removed, and never shown before that. A film that
//! plays is not thrown away because no video could be made of it (the disk
//! was full): it is kept as `unfinished`, and tried again. The limits apply
//! to it as to any video in the folder.

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;

use super::encoder::{Ffmpeg, Filmed, Format, modified_ms};
use super::moments::{self, Moment, Moments};
use super::starter::{StartedBy, Starter};
use crate::config::{SharedConfig, WorkerConfig};
use crate::events::{Emitter, EventKind, RecordingChange, RecordingChangedEvent};
use crate::profiles::DEFAULT_ID;
use crate::session::now_ms;

/// The ending of a film.
const FILM: &str = "part.mkv";
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

/// The most bytes one `browser::recording::read` returns: what the iii app's
/// player asks for at a time, and well inside a bus message.
pub const MAX_READ_BYTES: u64 = 768 * 1024;

/// A film cut by a crash is finished once its file has not grown for this
/// long: the ffmpeg of a killed worker takes a moment to end by itself.
const SETTLED: Duration = Duration::from_secs(2);
/// A file that still grows after this long is somebody else's.
const SETTLE_LIMIT: Duration = Duration::from_secs(30);
/// An event that takes longer than this to call is given up, so that the
/// next one goes.
const EVENT_LIMIT: Duration = Duration::from_secs(10);
/// How much of the moments of a film a crash may cost.
const MOMENTS_EVERY: Duration = Duration::from_secs(5);
/// How many recordings a stop can still ask about.
const OUTCOMES: usize = 64;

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
    /// Recorded, and not made into a video yet: `note` says why, `path` is
    /// the film itself (Matroska). The worker tries again when a recording
    /// is deleted or added, and when it starts.
    Unfinished,
}

/// How a recording came out, once it has.
pub type Outcome = watch::Receiver<Option<Result<RecordingInfo, String>>>;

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
    /// The browser profile of the tab, by its id. Absent for an incognito tab,
    /// and in a recording from before there were several: that is of the
    /// default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Who asked for it, when the caller said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    /// Who began it, as the worker knows them. Absent for one of an older
    /// worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<StartedBy>,
    /// Where the page is pressed is drawn into the film for a moment: by a person only
    /// in a recording that a person began. False for one of an older worker, and once
    /// that failed in the middle of it.
    #[serde(default)]
    pub taps_drawn: bool,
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
    /// The profile it belongs to; None for an incognito tab's.
    pub fn of_profile(&self) -> Option<&str> {
        let profile = self.profile.as_deref().unwrap_or(DEFAULT_ID);
        (!self.incognito).then_some(profile)
    }

    /// The words a caller reads instead of `ok: true`.
    pub fn cut_short(&self) -> String {
        let why = self.note.as_deref().unwrap_or("the recording was cut");
        let seconds = self.duration_ms as f64 / 1_000.0;
        let (id, path) = (&self.recording_id, &self.path);
        if self.state == RecordingState::Unfinished {
            return format!(
                "{why}. What was recorded, {seconds:.1} s, is not lost: its film is {path} \
                 ({id}), and the worker tries to finish it when another recording is deleted \
                 and when it starts"
            );
        }
        format!("{why}. What was recorded, {seconds:.1} s, is kept as {id} ({path})")
    }
}

/// How a running recording is doing.
pub struct Running {
    pub began: Instant,
    /// Pictures encoded so far.
    pub encoded: Arc<AtomicU64>,
    pub moments: Arc<Moments>,
    /// The caller's path, with nothing in it that has two names: no other
    /// recording can go there meanwhile.
    pub place: Option<PathBuf>,
}

struct Entry {
    info: RecordingInfo,
    /// When the video was written, as its file says.
    modified_ms: Option<i64>,
    /// Where the caller asked for the video, also while it is not there.
    asked_path: Option<String>,
    /// Why the film ended before its time. Why the last try to make a video
    /// of it failed is only in the note, and passes.
    cut: Option<String>,
    /// While it is recorded, as they were when this was last saved.
    moments: Vec<Moment>,
    /// The record on disk says the same.
    saved: bool,
    running: Option<Running>,
}

/// `<id>.json`: what every function returns, and what only the worker needs.
#[derive(Serialize, Deserialize)]
struct Record<Info> {
    #[serde(flatten)]
    info: Info,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    video_modified_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cut: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "moments::known"
    )]
    moments: Vec<Moment>,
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

/// How a recording comes out, for the one who began it.
struct Owed {
    session_id: String,
    recording_id: String,
    by: Starter,
    /// Somebody else was told: they stopped it, or asked first after its tab
    /// closed. Nobody but who began it hears of it again.
    told: bool,
    outcome: Outcome,
}

pub struct Library {
    dir: PathBuf,
    entries: Mutex<BTreeMap<String, Entry>>,
    config: SharedConfig,
    emitter: Arc<Emitter>,
    /// The events, in their order, to the task that calls them.
    events: OnceLock<mpsc::UnboundedSender<RecordingChangedEvent>>,
    /// The last recording of each tab and starter, until its starter was told how
    /// it came out.
    outcomes: Mutex<VecDeque<Owed>>,
    /// Recordings came or went: the limits and the unfinished ones are
    /// looked at again.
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
            events: OnceLock::new(),
            outcomes: Mutex::new(VecDeque::new()),
            changed: Notify::new(),
        };
        Arc::new(library)
    }

    /// Finish what a crash cut or a full disk left, and keep to the limits:
    /// at once, when recordings come or go, and when the next one gets too
    /// old. Nothing wakes in between.
    pub fn spawn_keeper(self: &Arc<Self>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let library = self.clone();
        runtime.spawn(async move {
            loop {
                library.finish_films().await;
                library.enforce_limits();
                let due = library.next_removal();
                tokio::select! {
                    _ = library.changed.notified() => {}
                    _ = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)),
                        if due.is_some() => {}
                }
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

    /// A new id, which is also the file's name: when it began (UTC), and 48
    /// random bits to tell two of one second apart.
    pub fn new_id() -> String {
        let salt = uuid::Uuid::new_v4().as_u128() as u64 & 0xFFFF_FFFF_FFFF;
        format!("rec-{}-{salt:012x}", utc_stamp(now_ms()))
    }

    /// The video of `id` in the worker's own folder.
    pub fn own_path(&self, id: &str, format: Format) -> PathBuf {
        self.dir.join(format!("{id}.{}", format.as_str()))
    }

    /// The film while it is being made, whatever the final format.
    pub fn film_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{FILM}"))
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
    fn save(&self, entry: &Entry) -> Result<(), String> {
        let id = &entry.info.recording_id;
        let path = self.record_path(id);
        let partial = self.dir.join(partial_name(&format!("{id}.json")));
        // An incognito film may be saved, but its activity and starter stay in memory.
        let mut info = entry.info.clone();
        let moments = if info.incognito {
            info.started_by = None;
            Vec::new()
        } else {
            entry.moments.clone()
        };
        let record = Record {
            info,
            video_modified_ms: entry.modified_ms,
            asked_path: entry.asked_path.clone(),
            cut: entry.cut.clone(),
            moments,
        };
        let json = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
        std::fs::write(&partial, json)
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    /// An incognito tab ended. Its explicitly requested videos stay, but
    /// their activity and the names of their starters go with the tab.
    pub(crate) fn forget_private(&self, session_id: &str) {
        for entry in self
            .entries()
            .values_mut()
            .filter(|e| e.info.incognito && e.info.session_id == session_id)
        {
            if let Some(running) = &entry.running {
                running.moments.forget();
            }
            entry.moments.clear();
            entry.info.started_by = None;
        }
    }

    /// Clearing a profile keeps its videos but removes the steps and presses
    /// from their records, including those of tabs that are long gone.
    pub(crate) async fn forget_moments(self: &Arc<Self>, profile: &str) -> Result<(), String> {
        let (library, profile) = (self.clone(), profile.to_string());
        tokio::task::spawn_blocking(move || library.erase_moments(&profile))
            .await
            .map_err(|error| error.to_string())?
    }

    fn erase_moments(&self, profile: &str) -> Result<(), String> {
        let mut entries = self.entries();
        for entry in entries
            .values_mut()
            .filter(|e| e.info.of_profile() == Some(profile))
        {
            if let Some(running) = &entry.running {
                running.moments.forget();
            }
            if entry.moments.is_empty() && entry.saved {
                continue;
            }
            entry.moments.clear();
            entry.saved = false;
            self.save(entry)?;
            entry.saved = true;
        }
        Ok(())
    }

    /// A film begins. Refused when another one is going to the same place.
    pub fn begin(&self, info: RecordingInfo, running: Running) -> Result<(), String> {
        let id = info.recording_id.clone();
        let saved = {
            let mut entries = self.entries();
            let rival = entries.values().find(|entry| {
                let other = entry.running.as_ref().and_then(|r| r.place.as_ref());
                other.is_some() && other == running.place.as_ref()
            });
            if let Some(rival) = rival {
                return Err(format!(
                    "{} is being recorded to {}; give this one another path",
                    rival.info.recording_id, info.path
                ));
            }
            let entry = Entry {
                modified_ms: None,
                asked_path: (!info.in_worker).then(|| info.path.clone()),
                cut: None,
                moments: Vec::new(),
                saved: true,
                running: Some(running),
                info,
            };
            let saved = self.save(&entry);
            entries.insert(id.clone(), entry);
            saved
        };
        saved.inspect_err(|_| self.forget(&id))
    }

    fn outcomes(&self) -> MutexGuard<'_, VecDeque<Owed>> {
        self.outcomes.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Remember how a recording comes out, for a stop that comes after its tab
    /// closed or after somebody else stopped it.
    pub fn follow(&self, info: &RecordingInfo, by: &Starter, outcome: Outcome) {
        let mut outcomes = self.outcomes();
        outcomes.retain(|owed| owed.session_id != info.session_id || owed.by != *by);
        if outcomes.len() == OUTCOMES {
            outcomes.pop_front();
        }
        outcomes.push_back(Owed {
            session_id: info.session_id.clone(),
            recording_id: info.recording_id.clone(),
            by: by.clone(),
            told: false,
            outcome,
        });
    }

    /// A recording is stopped, and who stops it is told how it came out.
    pub fn told(&self, recording_id: &str, is_theirs: bool) {
        let mut outcomes = self.outcomes();
        match is_theirs {
            true => outcomes.retain(|owed| owed.recording_id != recording_id),
            false => outcomes
                .iter_mut()
                .filter(|owed| owed.recording_id == recording_id)
                .for_each(|owed| owed.told = true),
        }
    }

    /// Nobody asks any more for the ones that they began before it on that tab.
    pub fn replaces(&self, info: &RecordingInfo, is_theirs: impl Fn(&Starter) -> bool) {
        let mut outcomes = self.outcomes();
        let is_it = |owed: &Owed| owed.recording_id == info.recording_id;
        let mut is_before = outcomes.iter().any(is_it);
        outcomes.retain(|owed| {
            is_before &= !is_it(owed);
            !(is_before && owed.session_id == info.session_id && is_theirs(&owed.by))
        });
    }

    /// How a tab's last recording by them came out, once. The one with the id
    /// `but` still runs.
    pub fn own_outcome(
        &self,
        session_id: &str,
        is_theirs: impl Fn(&Starter) -> bool,
        but: Option<&str>,
    ) -> Option<Outcome> {
        self.last_outcome(session_id, is_theirs, |owed, is_theirs| {
            is_theirs && Some(owed.recording_id.as_str()) != but
        })
    }

    /// The same of theirs and of any that nobody was told of: its tab closed. Who
    /// began that one can still ask.
    pub fn untold_outcome(
        &self,
        session_id: &str,
        is_theirs: impl Fn(&Starter) -> bool,
    ) -> Option<Outcome> {
        self.last_outcome(session_id, is_theirs, |owed, is_theirs| {
            is_theirs || !owed.told
        })
    }

    fn last_outcome(
        &self,
        session_id: &str,
        is_theirs: impl Fn(&Starter) -> bool,
        is_meant: impl Fn(&Owed, bool) -> bool,
    ) -> Option<Outcome> {
        let mut outcomes = self.outcomes();
        let at = outcomes.iter().rposition(|owed| {
            owed.session_id == session_id && is_meant(owed, is_theirs(&owed.by))
        })?;
        if is_theirs(&outcomes[at].by) {
            return outcomes.remove(at).map(|owed| owed.outcome);
        }
        outcomes[at].told = true;
        Some(outcomes[at].outcome.clone())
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
        if self
            .update(id, |entry| entry.info.has_poster = true)
            .is_err()
        {
            // Gone meanwhile.
            let _ = std::fs::remove_file(self.poster_path(id));
        }
        Ok(())
    }

    /// Change a record in memory and on disk, one change at a time. Whether
    /// the disk took it is returned too; the keeper tries again.
    fn update(
        &self,
        id: &str,
        change: impl FnOnce(&mut Entry),
    ) -> Result<(RecordingInfo, bool), String> {
        let mut entries = self.entries();
        let entry = entries.get_mut(id).ok_or_else(|| not_found(id))?;
        entry.moments = entry.moments();
        change(entry);
        if entry.info.state != RecordingState::Recording {
            entry.running = None;
        }
        let saved = self.save(entry);
        if let Err(error) = &saved {
            tracing::warn!(recording_id = %id, %error, "recording's record not saved");
            // The keeper leaves it alone while it is made: `saves` tries again.
            if let Some(running) = &entry.running {
                running.moments.are_not_saved();
            }
        }
        entry.saved = saved.is_ok();
        Ok((entry.info.clone(), entry.saved))
    }

    /// Turn the film of `id` into its video. `cut` is why the film ended
    /// before its time, if it did. The video goes where it was asked for;
    /// when it cannot, or when a file is there that it may not replace, it
    /// stays in the worker's folder. When that fails too (the disk is full),
    /// the film is kept as it is. The error is for a film with nothing to
    /// play, of which nothing is left.
    pub async fn develop(
        &self,
        ffmpeg: &Ffmpeg,
        id: &str,
        cut: Option<String>,
    ) -> Result<RecordingInfo, String> {
        let (info, asked) = self.unshown(id).ok_or_else(|| not_found(id))?;
        let film = self.film_path(id);
        // A file of the caller's gives way to a whole video only, and only
        // at its stop: on a later try it may be newer than the film.
        let replaces = cut.is_none() && info.state == RecordingState::Recording;
        let own = self.own_path(id, info.format);
        let mut notes: Vec<String> = cut.iter().cloned().collect();
        let mut places = vec![own];
        places.extend(asked.map(PathBuf::from));
        let mut made = None;
        while let (None, Some(place)) = (&made, places.pop()) {
            let partial = place.with_file_name(partial_name(id));
            let replace = replaces || places.is_empty();
            match ffmpeg
                .copy(&film, info.format, &partial, &place, replace)
                .await
            {
                Ok(filmed) => made = Some((place, filmed)),
                Err(why) if notes.contains(&why) => {}
                Err(why) => notes.push(why),
            }
        }
        let note = (!notes.is_empty()).then(|| notes.join("; "));
        let Some((path, filmed)) = made else {
            let why = note.unwrap_or_default();
            return self.keep_film(ffmpeg, info, cut, why).await;
        };
        let change = |entry: &mut Entry| {
            entry.info.state = match note {
                None => RecordingState::Ready,
                Some(_) => RecordingState::Recovered,
            };
            entry.info.note = note;
            self.has_video(entry, &path, filmed);
        };
        let (made, saved) = self.update(id, change).inspect_err(|_| {
            // Deleted while it was being finished.
            for file in [&film, &path] {
                let _ = std::fs::remove_file(file);
            }
        })?;
        // While the disk does not say so, only its name tells the video from
        // another file. In our folder that is enough, and the film makes
        // room; at a path of the caller's the film stays until it does.
        if saved || made.in_worker {
            let _ = std::fs::remove_file(&film);
        }
        self.changed(&made, RecordingChange::Finished);
        self.changed.notify_one();
        self.get(id)
    }

    /// No video could be made of a film: keep the film, unless there is
    /// nothing to play in it.
    async fn keep_film(
        &self,
        ffmpeg: &Ffmpeg,
        info: RecordingInfo,
        cut: Option<String>,
        why: String,
    ) -> Result<RecordingInfo, String> {
        let id = &info.recording_id;
        let film = self.film_path(id);
        let found = ffmpeg.look(&film).await;
        if self.unshown(id).is_none() {
            // Deleted meanwhile, its film too.
            return Err(not_found(id));
        }
        if matches!(found, Ok(None)) {
            self.forget(id);
            self.changed(&info, RecordingChange::Failed);
            return Err(format!(
                "{why}. There is nothing to play, so nothing was kept"
            ));
        }
        if info.state == RecordingState::Unfinished {
            // Still so, and nobody to tell.
            self.update(id, |entry| entry.info.note = Some(why))?;
            return self.get(id);
        }
        let filmed = found.ok().flatten().unwrap_or_else(|| Filmed {
            frames: info.frames,
            // Nobody knows.
            duration_ms: 0,
            size_bytes: std::fs::metadata(&film).map(|m| m.len()).unwrap_or(0),
            modified_ms: None,
        });
        self.update(id, |entry| {
            entry.info.state = RecordingState::Unfinished;
            entry.info.note = Some(why);
            entry.cut = cut;
            self.has_video(entry, &film, filmed);
        })?;
        self.changed(&info, RecordingChange::Finished);
        self.get(id)
    }

    /// What there is to play of a recording, and where.
    fn has_video(&self, entry: &mut Entry, path: &Path, filmed: Filmed) {
        entry.modified_ms = filmed.modified_ms;
        let info = &mut entry.info;
        info.in_worker = path.parent() == Some(&self.dir);
        info.path = path.display().to_string();
        info.ended_ms = Some(info.started_ms + filmed.duration_ms as i64);
        info.duration_ms = filmed.duration_ms as i64;
        info.frames = filmed.frames;
        info.size_bytes = filmed.size_bytes;
        // ffmpeg may have ended before the page did. Where that is not known, they
        // wait for the video.
        if filmed.duration_ms > 0 {
            let is_filmed = |moment: &Moment| moment.at_ms <= filmed.duration_ms;
            entry.moments.retain(is_filmed);
        }
    }

    /// A record as it is, shown or not, and the path it was asked for.
    fn unshown(&self, id: &str) -> Option<(RecordingInfo, Option<String>)> {
        let entries = self.entries();
        let entry = entries.get(id)?;
        Some((entry.info.clone(), entry.asked_path.clone()))
    }

    /// Its recorder broke down: what it filmed is finished as after a crash.
    pub fn abandon(&self, id: &str) {
        if let Some(entry) = self.entries().get_mut(id)
            && entry.running.is_some()
        {
            entry.moments = entry.moments();
            entry.running = None;
            entry.cut = Some("the recorder broke down".to_string());
        }
        self.changed.notify_one();
    }

    /// Drop the record, the poster and the film, and what a copy of them
    /// left half done; not the video.
    pub fn forget(&self, id: &str) {
        self.outcomes().retain(|owed| owed.recording_id != id);
        let entry = self.entries().remove(id);
        for path in [
            self.record_path(id),
            self.poster_path(id),
            self.film_path(id),
            self.dir.join(partial_name(id)),
            self.dir.join(partial_name(&format!("{id}.json"))),
        ] {
            let _ = std::fs::remove_file(path);
        }
        if let Some(asked) = entry.and_then(|entry| entry.asked_path) {
            let _ = std::fs::remove_file(Path::new(&asked).with_file_name(partial_name(id)));
        }
    }

    /// Say what happened, without waiting for anybody: the events are called
    /// one after the other on a task of their own, so a bus that does not
    /// answer holds no start, no stop and no tab that closes.
    pub fn changed(&self, info: &RecordingInfo, change: RecordingChange) {
        let event = RecordingChangedEvent {
            recording_id: info.recording_id.clone(),
            session_id: info.session_id.clone(),
            profile: info.of_profile().map(str::to_string),
            change,
            started_by: info.started_by.clone(),
            timestamp: now_ms(),
        };
        let events = self.events.get_or_init(|| {
            let (events, mut next) = mpsc::unbounded_channel::<RecordingChangedEvent>();
            let emitter = self.emitter.clone();
            tokio::spawn(async move {
                while let Some(event) = next.recv().await {
                    let call =
                        emitter.emit(EventKind::RecordingChanged, &event.session_id, &event);
                    if tokio::time::timeout(EVENT_LIMIT, call).await.is_err() {
                        tracing::warn!(recording_id = %event.recording_id, "recording event given up");
                    }
                }
            });
            events
        });
        let _ = events.send(event);
    }

    /// `info` with what is only known when it is asked for.
    fn shown(&self, entry: &Entry) -> RecordingInfo {
        let mut info = entry.info.clone();
        if let Some(running) = &entry.running {
            info.duration_ms = running.began.elapsed().as_millis() as i64;
            info.frames = running.encoded.load(Ordering::Relaxed);
            info.size_bytes = std::fs::metadata(self.film_path(&info.recording_id))
                .map(|m| m.len())
                .unwrap_or(0);
            return info;
        }
        info.missing = !entry.is_video(std::fs::symlink_metadata(&info.path));
        info.expires_ms = Limits::of(&self.config.load())
            .age_ms
            .filter(|_| info.in_worker)
            .and_then(|age| Some(info.ended_ms?.saturating_add(age)));
        info
    }

    /// Whether `test` holds for one of the recordings.
    pub fn any(&self, test: impl Fn(&RecordingInfo) -> bool) -> bool {
        self.entries().values().any(|entry| test(&entry.info))
    }

    /// Every recording, newest first, the running ones included.
    pub fn list(&self, session_id: Option<&str>) -> Vec<RecordingInfo> {
        self.list_where(session_id, |_| true)
    }

    pub(crate) fn list_where(
        &self,
        session_id: Option<&str>,
        visible: impl Fn(&RecordingInfo) -> bool,
    ) -> Vec<RecordingInfo> {
        let mut list: Vec<RecordingInfo> = self
            .entries()
            .values()
            .filter(|entry| entry.presentable())
            .filter(|entry| session_id.is_none_or(|id| entry.info.session_id == id))
            .filter(|entry| visible(&entry.info))
            .map(|entry| self.shown(entry))
            .collect();
        list.sort_by_key(|info| std::cmp::Reverse(info.started_ms));
        list
    }

    pub fn get(&self, id: &str) -> Result<RecordingInfo, String> {
        self.entries()
            .get(id)
            .filter(|entry| entry.presentable())
            .map(|entry| self.shown(entry))
            .ok_or_else(|| not_found(id))
    }

    /// What was done on the page while it was filmed, in the order of the film.
    pub fn moments(&self, id: &str) -> Vec<Moment> {
        let entries = self.entries();
        entries.get(id).map(Entry::moments).unwrap_or_default()
    }

    /// Have the moments of a film on disk while it is made.
    pub async fn saves(self: &Arc<Self>, id: &str, moments: &Moments) -> Infallible {
        loop {
            tokio::time::sleep(MOMENTS_EVERY).await;
            if moments.is_news() {
                let (library, id) = (self.clone(), id.to_string());
                // The disk may be slow, and the film is not to wait for it.
                let _ = tokio::task::spawn_blocking(move || library.update(&id, |_| ())).await;
            }
        }
    }

    /// A recording that is over.
    fn stopped(&self, id: &str) -> Result<RecordingInfo, String> {
        let info = self.get(id)?;
        match info.state {
            RecordingState::Recording => Err(format!(
                "{id} is still being recorded; stop it first with browser::recording::stop"
            )),
            _ => Ok(info),
        }
    }

    /// A recording whose video can be used.
    pub fn finished(&self, id: &str) -> Result<RecordingInfo, String> {
        let info = self.stopped(id)?;
        match info.state {
            RecordingState::Unfinished => Err(info.cut_short()),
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

    /// The video's file, open for reading, as long as it is still the one
    /// the worker wrote: an id never leads to something else put at its path.
    pub fn open_video(&self, id: &str) -> Result<(RecordingInfo, std::fs::File), String> {
        let info = self.finished(id)?;
        let moved = || format!("the video of {id} is no longer at {}", info.path);
        if info.missing {
            return Err(moved());
        }
        let file = std::fs::File::open(&info.path)
            .map_err(|e| format!("cannot read {}: {e}", info.path))?;
        // What was opened, not what was at the path a moment ago.
        let opened = file.metadata();
        let same = |entry: &Entry| entry.is_video(opened);
        if !self.entries().get(id).is_some_and(same) {
            return Err(moved());
        }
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

    /// From now on nothing is drawn into the film of a recording.
    pub fn draws_no_taps(&self, id: &str) {
        let _ = self.update(id, |entry| entry.info.taps_drawn = false);
    }

    /// The conversation that began a recording has a name now.
    pub fn began_by(&self, info: &RecordingInfo) {
        let known = self.unshown(&info.recording_id);
        if known.is_some_and(|(known, _)| known.started_by != info.started_by) {
            let _ = self.update(&info.recording_id, |entry| {
                // A name that arrived late must not undo forget_private.
                if !entry.info.incognito || entry.info.started_by.is_some() {
                    entry.info.started_by.clone_from(&info.started_by);
                }
            });
        }
    }

    /// Remember the copy in Storage. The recording may have been deleted
    /// while it was sent: the copy is no less there.
    pub fn kept(&self, id: &str, kept: KeptCopy) {
        if let Ok((info, _)) = self.update(id, |entry| entry.info.kept = Some(kept)) {
            self.changed(&info, RecordingChange::Kept);
        }
    }

    /// Delete a recording; the video too when it is in the worker's folder.
    /// Whether the video went is returned.
    pub fn delete(&self, id: &str) -> Result<bool, String> {
        let info = self.stopped(id)?;
        let deleted = info.in_worker && self.delete_video(&info)?;
        self.forget(id);
        self.changed(&info, RecordingChange::Deleted);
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
    fn enforce_limits(&self) {
        let limits = Limits::of(&self.config.load());
        let infos: Vec<RecordingInfo> = self
            .entries()
            .values()
            .filter(|entry| entry.running.is_none())
            .map(|entry| entry.info.clone())
            .collect();
        for id in past_limits(&infos, limits, now_ms()) {
            match self.delete(&id) {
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

    /// Finish the films a crash cut, and the ones no video could be made of.
    async fn finish_films(&self) {
        let mut films = Vec::new();
        let mut done = Vec::new();
        {
            let entries = self.entries();
            for entry in entries.values().filter(|entry| entry.running.is_none()) {
                match entry.info.state {
                    RecordingState::Recording | RecordingState::Unfinished => {
                        let (asked, cut) = (entry.asked_path.clone(), entry.cut.clone());
                        films.push((entry.info.clone(), asked, cut));
                    }
                    _ => done.push((entry.info.recording_id.clone(), entry.saved)),
                }
            }
        }
        for (id, saved) in done {
            // The worker ended between the video and the end of its film, or
            // the disk did not take the record.
            if saved || self.update(&id, |_| {}).is_ok_and(|(_, saved)| saved) {
                let _ = std::fs::remove_file(self.film_path(&id));
            }
        }
        if films.is_empty() {
            return;
        }
        let ffmpeg = match Ffmpeg::find().await {
            Ok(ffmpeg) => ffmpeg,
            Err(error) => {
                tracing::warn!(count = films.len(), %error, "unfinished recordings wait for ffmpeg");
                return;
            }
        };
        for (info, asked, mut cut) in films {
            let id = &info.recording_id;
            let film = self.film_path(id);
            // Half a copy, when the worker ended during the last step.
            if let Some(asked) = asked {
                let _ = std::fs::remove_file(Path::new(&asked).with_file_name(partial_name(id)));
            }
            if info.state == RecordingState::Recording {
                if !film.exists() {
                    self.find_video(&ffmpeg, &info).await;
                    continue;
                }
                if !settled(&film).await {
                    tracing::warn!(recording_id = %id, "unfinished recording left alone: its file still grows");
                    continue;
                }
                cut.get_or_insert_with(|| {
                    "the browser worker ended before this recording was finished".to_string()
                });
            }
            match self.develop(&ffmpeg, id, cut).await {
                Ok(info) if info.state == RecordingState::Unfinished => {
                    tracing::warn!(recording_id = %id, "recording still not finished");
                }
                Ok(info) => {
                    tracing::info!(recording_id = %id, duration_ms = info.duration_ms, "unfinished recording recovered");
                }
                Err(error) => {
                    tracing::info!(recording_id = %id, %error, "unfinished recording removed");
                }
            }
        }
    }

    /// A record says `recording` and there is no film: the film made room
    /// for a record that could not be written. That happens to a video in our
    /// own folder only, where its name says whose it is.
    async fn find_video(&self, ffmpeg: &Ffmpeg, info: &RecordingInfo) {
        let id = &info.recording_id;
        let own = self.own_path(id, info.format);
        match ffmpeg.look(&own).await {
            Err(error) => {
                tracing::warn!(recording_id = %id, %error, "a recording's video could not be read");
            }
            Ok(Some(filmed)) => {
                let _ = self.update(id, |entry| {
                    entry.info.state = RecordingState::Recovered;
                    entry.info.note = Some(
                        "the worker could not write down how the recording ended; the video was \
                         found afterwards"
                            .to_string(),
                    );
                    self.has_video(entry, &own, filmed);
                });
                self.changed(info, RecordingChange::Finished);
            }
            Ok(None) => {
                self.forget(id);
                self.changed(info, RecordingChange::Failed);
            }
        }
    }
}

impl Entry {
    /// Not a film a crash cut and nobody finished yet.
    fn presentable(&self) -> bool {
        self.running.is_some() || self.info.state != RecordingState::Recording
    }

    fn moments(&self) -> Vec<Moment> {
        let made = self.running.as_ref().map(|running| running.moments.all());
        made.unwrap_or_else(|| self.moments.clone())
    }

    /// Whether `file` is the video the worker wrote. In its own folder the
    /// name and the length say so; at a path of the caller's another one can
    /// be as long, and was written at another time.
    fn is_video(&self, file: std::io::Result<std::fs::Metadata>) -> bool {
        file.is_ok_and(|file| {
            file.is_file()
                && file.len() == self.info.size_bytes
                && (self.info.in_worker
                    || self.modified_ms.is_none()
                    || self.modified_ms == modified_ms(&file))
        })
    }
}

impl RecordingInfo {
    /// The limits apply to it.
    fn removable(&self) -> bool {
        self.in_worker && self.state != RecordingState::Recording
    }
}

/// What a video or a record is called while it is written, in the folder it
/// goes to: the id makes the name nobody else's.
fn partial_name(name: &str) -> String {
    format!(".{name}.partial")
}

pub(crate) fn not_found(id: &str) -> String {
    format!("no recording '{id}'; browser::recording::list names them")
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
        if path.extension().is_some_and(|e| e == "partial") {
            // Half written when the last worker ended.
            let _ = std::fs::remove_file(&path);
        }
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let read = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| {
                serde_json::from_slice::<Record<RecordingInfo>>(&raw).map_err(|e| e.to_string())
            });
        match read {
            // The name decides which files are its own.
            Ok(Record {
                mut info,
                video_modified_ms,
                asked_path,
                cut,
                moments,
            }) if path.file_stem().is_some_and(|s| *s == *info.recording_id) => {
                let moments = if info.incognito {
                    info.started_by = None;
                    Vec::new()
                } else {
                    moments
                };
                if info.in_worker {
                    // Beside its record, also when the whole folder moved.
                    let kind = match info.state {
                        RecordingState::Unfinished => FILM,
                        _ => info.format.as_str(),
                    };
                    let name = format!("{}.{kind}", info.recording_id);
                    info.path = dir.join(name).display().to_string();
                }
                entries.insert(
                    info.recording_id.clone(),
                    Entry {
                        info,
                        modified_ms: video_modified_ms,
                        asked_path,
                        cut,
                        moments,
                        saved: true,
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
pub(super) mod tests {
    use super::*;

    pub fn recording(id: &str, ended_ms: i64, size_bytes: u64) -> RecordingInfo {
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
            profile: None,
            requested_by: None,
            started_by: None,
            taps_drawn: false,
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

    // Prevents: what was done on the page lost with a crash, as the disk was full once.
    #[tokio::test(start_paused = true)]
    async fn moments_that_the_disk_did_not_take_are_written_later() {
        let name = format!("iii-browser-test-moments-{}", uuid::Uuid::new_v4());
        let data_dir = std::env::temp_dir().join(name);
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"));
        let emitter = Arc::new(Emitter::for_iii(iii));
        let library = Library::open(&data_dir, WorkerConfig::default().into_shared(), emitter);
        library.create_dir().unwrap();
        let moments = Arc::new(Moments::new(false));
        let running = Running {
            began: Instant::now(),
            encoded: Arc::default(),
            moments: moments.clone(),
            place: None,
        };
        let mut info = recording("rec-1", NOW, 0);
        info.state = RecordingState::Recording;
        info.taps_drawn = true;
        library.begin(info, running).unwrap();
        // A folder is where the record is written first.
        let refused = library.dir().join(partial_name("rec-1.json"));
        std::fs::create_dir(&refused).unwrap();
        moments.tap(Instant::now());
        let saving = {
            let library = library.clone();
            tokio::spawn(async move { library.saves("rec-1", &moments).await })
        };
        let is_on_disk = |what: &str| {
            let record = std::fs::read_to_string(library.record_path("rec-1")).unwrap();
            record.contains(what)
        };
        tokio::time::sleep(MOMENTS_EVERY * 3 / 2).await;
        assert!(!is_on_disk("Pressed"));
        std::fs::remove_dir(&refused).unwrap();
        tokio::time::sleep(MOMENTS_EVERY).await;
        assert!(is_on_disk("Pressed"));
        // Nor is anything else of the record lost, with no moment after it.
        std::fs::create_dir(&refused).unwrap();
        library.draws_no_taps("rec-1");
        std::fs::remove_dir(&refused).unwrap();
        assert!(is_on_disk("\"taps_drawn\": true"));
        tokio::time::sleep(MOMENTS_EVERY).await;
        assert!(is_on_disk("\"taps_drawn\": false"));
        saving.abort();
        let _ = std::fs::remove_dir_all(data_dir);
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
    fn ids_are_their_own() {
        let ids: std::collections::BTreeSet<String> =
            (0..5_000).map(|_| Library::new_id()).collect();
        assert_eq!(ids.len(), 5_000);
        let long = "rec-20261229-083112-".len() + 12;
        assert!(ids.iter().all(|id| id.len() == long));
    }

    #[test]
    fn stamps_are_utc_dates() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(951_827_696_000), "20000229-123456");
        assert_eq!(utc_stamp(1_767_225_599_999), "20251231-235959");
    }
}
