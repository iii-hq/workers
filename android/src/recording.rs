//! Recordings of a screen. The emulator itself writes them, a `.webm` as long
//! as somebody wants; Android's own `screenrecord` ends after three minutes.
//!
//! A recording stays known until the emulator said that it ended: until then
//! its file is neither shown nor deleted, and a shutdown waits for it. One that
//! gets no answer is asked again by the look loop.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use iii_device_control::room::{self, GB, Needs, gb};
use iii_device_control::{Act, now_ms};
use tokio::sync::Mutex;

use crate::adb::{Adb, Refusal};
use crate::emulators::{Emulators, blocking};
use crate::media::{Kind, Media, MediaInfo};

/// Taking control waits so long for an agent's recording to end; what takes
/// longer goes on ending by itself.
const CONTROL_WAITS: Duration = Duration::from_secs(3);
const STOP: [&str; 2] = ["screenrecord", "stop"];

/// The file, and for how many ms was filmed.
pub type Film = (MediaInfo, i64);

pub struct Recording {
    adb: Adb,
    port: u16,
    /// Where its file lies, whatever the settings say later.
    media: Media,
    name: String,
    started_ms: i64,
    limit_ms: i64,
    /// An agent's chat started it: it ends when a person takes control.
    by_a_chat: bool,
    /// Somebody wants it to end.
    unwanted: AtomicBool,
    /// Held while the emulator is asked to start or to stop; then what came of
    /// it, for everybody who waited.
    ended: Mutex<Option<Result<Film, String>>>,
}

#[derive(Default)]
pub struct Recordings(StdMutex<HashMap<String, Arc<Recording>>>);

impl Recordings {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Recording>>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn of(&self, udid: &str) -> Option<Arc<Recording>> {
        self.lock().get(udid).cloned()
    }

    fn forget(&self, udid: &str, recording: &Arc<Recording>) {
        let mut all = self.lock();
        if all.get(udid).is_some_and(|r| Arc::ptr_eq(r, recording)) {
            all.remove(udid);
        }
    }

    /// The devices that are being recorded.
    pub fn devices(&self) -> HashSet<String> {
        self.lock().keys().cloned().collect()
    }

    /// The media names that aren't whole yet.
    pub fn unfinished(&self) -> HashSet<String> {
        self.lock().values().map(|r| r.name.clone()).collect()
    }
}

impl Emulators {
    /// Start to record a device; the media name the recording will have.
    pub async fn recording_start(&self, udid: &str, act: &Act) -> Result<String, String> {
        let (adb, port) = self.reach(udid)?;
        let cfg = self.config.load_full();
        self.recording_has_room().await?;
        let (media, started_ms) = (self.media(), now_ms());
        let (name, path) = media.place(udid, Kind::Recording, started_ms).await?;
        let path = std::path::absolute(path).map_err(|e| format!("the media folder: {e}"))?;
        let target = path_for_the_emulator(&path)?;
        let recording = Arc::new(Recording {
            adb,
            port,
            media,
            name: name.clone(),
            started_ms,
            limit_ms: i64::from(cfg.max_recording_seconds) * 1000,
            by_a_chat: act.chat().is_some(),
            unwanted: AtomicBool::new(false),
            ended: Mutex::default(),
        });
        // Whoever wants it to end waits until it began.
        let starting = recording.ended.lock().await;
        act.check()?;
        {
            let mut all = self.recordings.lock();
            if all.contains_key(udid) {
                return Err("this device is being recorded already".into());
            }
            all.insert(udid.to_string(), recording.clone());
        }
        let limit = cfg.max_recording_seconds.to_string();
        let start = ["screenrecord", "start", "--time-limit", &limit, target];
        if let Err(refusal) = recording.adb.console(port, &start).await {
            // No answer: it may have begun all the same. A `no` says that it
            // didn't, and what runs then is somebody else's.
            if matches!(refusal, Refusal::Silent(_)) {
                let _ = recording.adb.console(port, &STOP).await;
            }
            self.recordings.forget(udid, &recording);
            return Err(format!("the emulator did not start to record: {refusal}"));
        }
        drop(starting);
        // Whoever took control while it started may have looked for it in vain.
        if let Err(stopped) = act.check() {
            let _ = self.end(udid, &recording).await;
            return Err(stopped);
        }
        self.tell_who(udid, "recording").await;
        Ok(name)
    }

    /// Refuse a recording the disk, or the settings, have no room for.
    async fn recording_has_room(&self) -> Result<(), String> {
        let cfg = self.config.load_full();
        let (root, media) = (cfg.data_root(), self.media().root);
        let limit = u64::from(cfg.max_media_gb) * GB;
        let needs = Needs {
            memory: 0,
            disk: u64::from(cfg.min_free_disk_gb) * GB,
        };
        let (free, taken) = blocking(move || {
            let taken = if limit > 0 {
                room::folder_size(&media)
            } else {
                0
            };
            Ok((room::free_disk(&root), taken))
        })
        .await?;
        needs.met(None, free, &[])?;
        if limit > 0 && taken >= limit {
            return Err(format!(
                "screenshots and recordings take {} already (max_media_gb {}): delete some first",
                gb(taken),
                limit / GB
            ));
        }
        Ok(())
    }

    /// End a device's recording. `None` when nothing was recorded.
    pub async fn recording_stop(&self, udid: &str) -> Result<Option<Film>, String> {
        match self.recordings.of(udid) {
            Some(recording) => self.end(udid, &recording).await.map(Some),
            None => Ok(None),
        }
    }

    /// End it, or wait for whoever does already.
    async fn end(&self, udid: &str, recording: &Arc<Recording>) -> Result<Film, String> {
        recording.unwanted.store(true, Ordering::SeqCst);
        let mut ended = recording.ended.lock().await;
        if let Some(film) = &*ended {
            return film.clone();
        }
        // The file is whole when this answers. It may have ended by itself, or
        // the emulator may be gone: what was written until then is kept.
        let stopped = recording.adb.console(recording.port, &STOP).await;
        if let Err(Refusal::Silent(why)) = stopped
            && self.runs_at(udid, recording.port)
        {
            return Err(format!(
                "the emulator did not say that the recording ended, and is asked again: {why}"
            ));
        }
        let film = recording
            .media
            .info(&recording.name)
            .filter(|media| media.bytes > 0)
            .map(|media| {
                let took = (now_ms() - recording.started_ms).min(recording.limit_ms);
                (media, took)
            })
            .ok_or_else(|| "the emulator saved no recording".to_string());
        self.recordings.forget(udid, recording);
        match &film {
            Ok((media, _)) => self.media_event(udid, &media.name, media.kind, "added"),
            // Nobody has anything of an empty file.
            Err(_) => drop(recording.media.delete(&recording.name).await),
        }
        *ended = Some(film.clone());
        self.tell_who(udid, "recording").await;
        film
    }

    /// End a device's recording, if there is one, whoever started it.
    pub(crate) async fn end_recording(&self, udid: &str) {
        if let Err(error) = self.recording_stop(udid).await {
            tracing::warn!(device = udid, error, "a recording was not saved");
        }
    }

    /// A person took control: what an agent records of the screen ends.
    pub(crate) async fn end_recording_of_a_chat(&self, udid: &str) {
        let theirs = self.recordings.of(udid).filter(|r| r.by_a_chat);
        let Some(recording) = theirs else { return };
        let end = self.end(udid, &recording);
        match tokio::time::timeout(CONTROL_WAITS, end).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::warn!(device = udid, error, "an agent's recording"),
            // Unwanted by now: the look loop goes on with it.
            Err(_) => tracing::warn!(device = udid, "an agent's recording takes long to end"),
        }
    }

    /// A device that is recorded isn't unused. End what is unwanted, what
    /// reached its limit, and everything when the disk runs full.
    pub(crate) fn look_after_recordings(self: &Arc<Self>) {
        let all: Vec<(String, Arc<Recording>)> = {
            let all = self.recordings.lock();
            all.iter().map(|(u, r)| (u.clone(), r.clone())).collect()
        };
        for (udid, recording) in all {
            self.controls.seen(&Self::key(&udid));
            let least = u64::from(self.config.load().min_free_disk_gb) * GB;
            let full = least > 0
                && room::free_disk(&recording.media.root).is_some_and(|free| free < least);
            let over = full
                || recording.unwanted.load(Ordering::SeqCst)
                || now_ms() - recording.started_ms >= recording.limit_ms;
            // Somebody is at it already.
            if !over || recording.ended.try_lock().is_err() {
                continue;
            }
            tracing::info!(device = udid, full, "ending a recording");
            let this = self.clone();
            tokio::spawn(async move {
                if let Err(error) = this.end(&udid, &recording).await {
                    tracing::warn!(device = udid, error, "a recording was not saved");
                }
            });
        }
    }
}

/// The console takes words, and a path is one of them.
fn path_for_the_emulator(path: &Path) -> Result<&str, String> {
    let words = path.to_str().filter(|p| !p.contains(char::is_whitespace));
    words.ok_or_else(|| {
        format!(
            "the emulator can't record into a folder with a space in its path ({}): set data_dir \
             to another one",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_a_space_is_refused_with_what_to_do() {
        assert!(path_for_the_emulator(Path::new("/srv/data/a.webm")).is_ok());
        let error = path_for_the_emulator(Path::new("/Users/me/My Files/a.webm"));
        assert!(error.unwrap_err().contains("data_dir"));
    }
}
