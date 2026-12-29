//! Recording a tab: `browser::recording::*`.
//!
//! - [`clock`] films the tab's newest picture 15 times a second, so a video
//!   lasts as long as the recording did;
//! - [`encoder`] is ffmpeg: the film while it is made, the video at the end;
//! - [`library`] keeps the videos until somebody decides about them;
//! - [`keep`] puts one in Storage.
//!
//! A recording takes the pictures from the tab's own channel of frames, as
//! any viewer does, and holds the screencast on while it lasts. It runs on
//! a task of its own and always ends there, whoever ends it: a stop, the tab
//! closing, ffmpeg dying, the worker shutting down.

pub mod clock;
pub mod encoder;
pub mod keep;
pub mod library;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures::future::BoxFuture;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::events::RecordingChange;
use crate::session::{LatestFrame, Session, Sessions, jpeg_size, now_ms};
use encoder::{Ffmpeg, Format, Size, finish_budget};
use library::{Library, RecordingInfo, RecordingState, Running};

/// The longest `requested_by` and title a record keeps.
const LABEL_CHARS: usize = 200;

/// The tab's channel of frames as the clock reads it.
pub struct TabPictures {
    frames: watch::Receiver<Option<LatestFrame>>,
}

impl TabPictures {
    pub fn new(frames: watch::Receiver<Option<LatestFrame>>) -> Self {
        Self { frames }
    }
}

impl clock::Pictures for TabPictures {
    fn fresh(&mut self) -> Option<Vec<u8>> {
        if !self.frames.has_changed().unwrap_or(false) {
            return None;
        }
        // The copy of the pointer is all that is made under the channel's
        // lock.
        let frame = self.frames.borrow_and_update().clone()?;
        jpeg_of(&frame)
    }
}

fn jpeg_of(frame: &LatestFrame) -> Option<Vec<u8>> {
    let data: &str = frame.frame.data.as_ref();
    STANDARD.decode(data).ok()
}

/// What to record and where; the caller has checked it.
pub struct Plan {
    pub session_id: String,
    pub format: Format,
    /// The caller's own place for the video; None keeps it in the worker.
    pub path: Option<PathBuf>,
    pub title: String,
    pub url: String,
    pub incognito: bool,
    pub requested_by: Option<String>,
}

/// A recording under way. Dropping it stops it.
pub struct Recording {
    pub info: RecordingInfo,
    /// The process to look at when a recording goes wrong.
    pub ffmpeg_pid: Option<u32>,
    stop: watch::Sender<bool>,
    outcome: watch::Receiver<Option<Result<RecordingInfo, String>>>,
}

impl Recording {
    /// Begin a recording of `frames`, whose newest is the first picture.
    /// `released` runs once no more pictures are needed.
    pub async fn start(
        library: Arc<Library>,
        ffmpeg: Ffmpeg,
        plan: Plan,
        mut frames: watch::Receiver<Option<LatestFrame>>,
        released: BoxFuture<'static, ()>,
    ) -> Result<Self, String> {
        let first = frames.borrow_and_update().clone();
        let first = first.ok_or("there is no picture of the page to begin with")?;
        let css = Size::new(first.width(), first.height());
        let picture = jpeg_of(&first).ok_or("the page's picture is unreadable")?;
        let (width, height) = jpeg_size(&picture).ok_or("the page's picture is not a JPEG")?;
        let size = Size::of_film(Size::new(width, height), css);

        library.create_dir()?;
        let id = library.new_id();
        let path = match &plan.path {
            Some(path) => path.clone(),
            None => library.own_path(&id, plan.format),
        };
        let (encoding, mut feed) = ffmpeg.encode(plan.format, size, &library.film_path(&id))?;
        let even = size.even();
        // An incognito tab leaves no trace of what it was: the video is what
        // the caller asked for, the page's name, address and still are not.
        let label = |text: &str| -> Option<String> {
            let text: String = text.trim().chars().take(LABEL_CHARS).collect();
            (!text.is_empty()).then_some(text)
        };
        let info = RecordingInfo {
            recording_id: id.clone(),
            session_id: plan.session_id,
            state: RecordingState::Recording,
            format: plan.format,
            path: path.display().to_string(),
            in_worker: plan.path.is_none(),
            width: even.width,
            height: even.height,
            title: label(&plan.title).filter(|_| !plan.incognito),
            url: (!plan.incognito).then_some(plan.url),
            incognito: plan.incognito,
            requested_by: plan.requested_by.as_deref().and_then(label),
            started_ms: now_ms(),
            ended_ms: None,
            duration_ms: 0,
            frames: 0,
            size_bytes: 0,
            has_poster: false,
            note: None,
            kept: None,
            expires_ms: None,
            missing: false,
        };
        let encoded = encoding.encoded();
        let running = Running {
            began: Instant::now(),
            encoded: Box::new(encoded),
        };
        if let Err(error) = library.begin(info.clone(), running) {
            drop(feed);
            let _ = encoding.broken().await;
            library.cancel(&id);
            return Err(error);
        }
        if !plan.incognito {
            let (library, id, picture) = (library.clone(), id.clone(), picture.clone());
            tokio::task::spawn_blocking(move || {
                if let Err(error) = library.save_poster(&id, &picture) {
                    tracing::debug!(recording_id = %id, %error, "no still for the recording");
                }
            });
        }

        let ffmpeg_pid = encoding.pid();
        let (stop, stopped) = watch::channel(false);
        let (done, outcome) = watch::channel(None);
        let session_id = info.session_id.clone();
        tokio::spawn(async move {
            library
                .changed(&id, &session_id, RecordingChange::Started)
                .await;
            let written = AtomicU64::new(0);
            let encoded = encoding.encoded();
            let left = || written.load(Ordering::Relaxed).saturating_sub(encoded());
            let mut pictures = TabPictures::new(frames);
            let filmed = tokio::select! {
                end = clock::run(&mut feed, &mut pictures, picture, stopped.clone(), &written) => {
                    end.is_ok()
                }
                // Asked to stop, and ffmpeg does not even take the picture
                // it is being given.
                _ = overdue(stopped.clone(), &left) => false,
            };
            // The end of its input is what tells ffmpeg to finish.
            drop(feed);
            released.await;
            let cut = if filmed {
                encoding.finish(finish_budget(left())).await.err()
            } else {
                Some(encoding.broken().await)
            };
            if let Some(why) = &cut {
                tracing::warn!(recording_id = %id, %why, "recording cut short");
            }
            let result = library.develop(&ffmpeg, &id, cut).await;
            let _ = done.send(Some(result));
        });
        Ok(Self {
            info,
            ffmpeg_pid,
            stop,
            outcome,
        })
    }

    /// It ended by itself: ffmpeg died.
    pub fn over(&self) -> bool {
        self.outcome.borrow().is_some()
    }

    /// Stop, and wait for the video. A video cut short is an error, which
    /// says what was kept of it.
    pub async fn stop(mut self) -> Result<RecordingInfo, String> {
        let _ = self.stop.send(true);
        let result = match self.outcome.wait_for(Option::is_some).await {
            Ok(result) => result.clone(),
            Err(_) => None,
        };
        let info = result.ok_or("the recorder ended without a result")??;
        match info.state {
            RecordingState::Ready => Ok(info),
            _ => Err(info.cut_short()),
        }
    }
}

/// Resolves when a stopped recording has waited too long for the encoder.
async fn overdue(mut stop: watch::Receiver<bool>, left: &(dyn Fn() -> u64 + Sync)) {
    clock::asked(&mut stop).await;
    tokio::time::sleep(finish_budget(left())).await;
}

/// The place a caller asks for, checked before anything is recorded, so a
/// wrong one is not found out at the stop.
pub fn check_path(path: &str, library: &Library) -> Result<PathBuf, String> {
    let given = Path::new(path.trim());
    if !given.is_absolute() {
        return Err(format!(
            "the path '{path}' is not absolute; give the whole path, or leave `path` out to \
             keep the recording in the worker"
        ));
    }
    let (Some(folder), Some(_)) = (given.parent(), given.file_name()) else {
        return Err(format!("the path '{path}' does not name a file"));
    };
    // The folder itself, whatever `..` and links lead to it.
    let folder = folder.canonicalize().map_err(|e| {
        format!(
            "the folder '{}' cannot be used: {e}; create it first",
            folder.display()
        )
    })?;
    if library
        .dir()
        .canonicalize()
        .is_ok_and(|ours| folder.starts_with(ours))
    {
        return Err(
            "that is the folder the worker keeps its own recordings in; leave `path` out to \
             record there"
                .to_string(),
        );
    }
    if given.is_dir() {
        return Err(format!("'{}' is a folder", given.display()));
    }
    let probe = encoder::partial_of(given)?;
    std::fs::File::create(&probe)
        .map_err(|e| format!("cannot write in '{}': {e}", folder.display()))?;
    let _ = std::fs::remove_file(probe);
    Ok(given.to_path_buf())
}

impl Sessions {
    /// Begin to record a tab. The screencast is held on until the pictures
    /// are no longer needed, whether or not anybody watches.
    pub async fn start_recording(
        self: &Arc<Self>,
        session: &Arc<Session>,
        format: Option<&str>,
        path: Option<&str>,
        requested_by: Option<String>,
    ) -> Result<RecordingInfo, String> {
        let path = path.map(|p| check_path(p, &self.recordings)).transpose()?;
        let format = Format::choose(format, path.as_deref())?;
        // Held to the end: two starts cannot both record.
        let mut slot = session.recording.lock().await;
        if let Some(running) = slot.as_ref().filter(|recording| !recording.over()) {
            return Err(format!(
                "session '{}' is already being recorded ({}); stop it first",
                session.id, running.info.recording_id
            ));
        }
        let ffmpeg = Ffmpeg::find().await.map_err(|error| {
            if error == encoder::MISSING {
                format!("{error}: {}", encoder::MISSING_HOW)
            } else {
                error
            }
        })?;
        ffmpeg.check(format)?;
        let frames = self.hold_frames(session).await?;
        let released: BoxFuture<'static, ()> = {
            let (sessions, session) = (self.clone(), session.clone());
            Box::pin(async move { sessions.let_frames_go(&session).await })
        };
        // The tab may have closed while its first picture was awaited; its
        // own end of recordings came and went.
        if !self
            .get(&session.id)
            .is_some_and(|live| Arc::ptr_eq(&live, session))
        {
            released.await;
            return Err(format!("session '{}' closed meanwhile", session.id));
        }
        let plan = Plan {
            session_id: session.id.clone(),
            format,
            path,
            title: session.tab.title(),
            url: session.tab.url(),
            incognito: session.incognito,
            requested_by,
        };
        let recording =
            Recording::start(self.recordings.clone(), ffmpeg, plan, frames, released).await;
        let recording = match recording {
            Ok(recording) => recording,
            Err(error) => {
                self.let_frames_go(session).await;
                return Err(error);
            }
        };
        let info = recording.info.clone();
        *slot = Some(recording);
        Ok(info)
    }

    /// Stop a tab's recording and wait for its video. None when nothing was
    /// recording.
    pub async fn stop_recording(&self, session_id: &str) -> Option<Result<RecordingInfo, String>> {
        let session = self.get(session_id)?;
        let recording = session.recording.lock().await.take()?;
        Some(recording.stop().await)
    }
}
