//! Recording a tab: `browser::recording::*`.
//!
//! - [`clock`] films the tab's newest picture 15 times a second, so a video
//!   lasts as long as the recording did;
//! - [`encoder`] is ffmpeg: the film while it is made, the video at the end;
//! - [`library`] keeps the videos until somebody decides about them;
//! - [`marks`] draws where somebody pressed into the film;
//! - [`moments`] says what was done on the page, and when in the film;
//! - [`keep`] puts one in Storage;
//! - [`starter`] says who began one.
//!
//! A recording takes the pictures from the tab's own channel of frames, as
//! any viewer does, and holds the screencast on while it lasts. It runs on
//! a task of its own and always ends there, whoever ends it: a stop, the tab
//! closing, ffmpeg dying, the worker shutting down.

pub mod clock;
pub mod encoder;
pub mod keep;
pub mod library;
pub mod marks;
pub mod moments;
pub mod starter;

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures::FutureExt;
use futures::future::BoxFuture;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::events::RecordingChange;
use crate::session::{LatestFrame, Session, Sessions, jpeg_size, now_ms};
use encoder::{Ffmpeg, Format, Size, finish_budget};
use library::{Library, Outcome, RecordingInfo, RecordingState, Running};
use marks::{Marked, Marks};
use moments::Moments;
use starter::{StartedBy, Starter};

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
    /// The profile of the tab, by its id; None for an incognito one.
    pub profile: Option<String>,
    pub requested_by: Option<String>,
    pub by: Starter,
    /// The same for whoever reads the recording.
    pub started_by: StartedBy,
}

/// A recording under way. Dropping it stops it.
pub struct Recording {
    pub info: RecordingInfo,
    by: Starter,
    /// The process to look at when a recording goes wrong.
    pub ffmpeg_pid: Option<u32>,
    /// What the film is told of. Gone with the film.
    pub marks: Weak<Marks>,
    library: Arc<Library>,
    stop: watch::Sender<Option<Instant>>,
    outcome: Outcome,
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
        let id = Library::new_id();
        let path = match &plan.path {
            Some(path) => path.clone(),
            None => library.own_path(&id, plan.format),
        };
        let place = plan.path.as_deref().map(place_of).transpose()?;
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
            profile: plan.profile,
            requested_by: plan.requested_by.as_deref().and_then(label),
            started_by: Some(plan.started_by),
            taps_drawn: true,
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
        let encoded = Arc::new(AtomicU64::new(0));
        let moments = Arc::new(Moments::new(plan.incognito));
        let running = Running {
            began: Instant::now(),
            encoded: encoded.clone(),
            moments: moments.clone(),
            place,
        };
        library.begin(info.clone(), running)?;
        let film = library.film_path(&id);
        let (encoding, feed) = ffmpeg
            .encode(plan.format, size, &film, encoded.clone())
            .inspect_err(|_| library.forget(&id))?;
        if !plan.incognito {
            let (library, id, picture) = (library.clone(), id.clone(), picture.clone());
            tokio::task::spawn_blocking(move || {
                if let Err(error) = library.save_poster(&id, &picture) {
                    tracing::debug!(recording_id = %id, %error, "no still for the recording");
                }
            });
        }

        // An agent's film never tells what a person presses, whoever has the page: on a
        // keypad that the page draws it may be a PIN, which the page itself never shows.
        // To show an agent something, they record it themselves.
        let tells_of_a_person = plan.by == Starter::Person;
        let marks = Marks::new(tells_of_a_person, moments.clone());
        let is_told = Arc::downgrade(&marks);
        let mut feed = Marked::new(feed, marks, {
            let (library, id) = (library.clone(), id.clone());
            move || library.draws_no_taps(&id)
        });
        let ffmpeg_pid = encoding.pid();
        let (stop, stopped) = watch::channel(None);
        let (done, outcome) = watch::channel(None);
        library.changed(&info, RecordingChange::Started);
        library.follow(&info, &plan.by, outcome.clone());
        let keeper = library.clone();
        tokio::spawn(async move {
            let mut released = Some(released);
            let filming = async {
                let written = AtomicU64::new(0);
                let left = || {
                    let encoded = encoded.load(Ordering::Relaxed);
                    written.load(Ordering::Relaxed).saturating_sub(encoded)
                };
                let mut pictures = TabPictures::new(frames);
                let filmed = tokio::select! {
                    end = clock::run(&mut feed, &mut pictures, picture, stopped.clone(), &written) => {
                        end.is_ok()
                    }
                    // Asked to stop, and ffmpeg does not even take the picture
                    // it is being given.
                    _ = overdue(stopped.clone(), &left) => false,
                    never = library.saves(&id, &moments) => match never {},
                };
                // The end of its input is what tells ffmpeg to finish.
                drop(feed);
                if let Some(released) = released.take() {
                    released.await;
                }
                let cut = if filmed {
                    encoding.finish(finish_budget(left())).await.err()
                } else {
                    Some(encoding.broken().await)
                };
                if let Some(why) = &cut {
                    tracing::warn!(recording_id = %id, %why, "recording cut short");
                }
                library.develop(&ffmpeg, &id, cut).await
            };
            // Whatever goes wrong in there, the recording is over, its place
            // is free and the screencast is let go.
            let ended = AssertUnwindSafe(filming).catch_unwind().await;
            let result = match ended {
                Ok(result) => result,
                Err(_) => {
                    if let Some(released) = released.take() {
                        released.await;
                    }
                    library.abandon(&id);
                    Err(format!(
                        "the recorder broke down; what it filmed is being finished, and \
                         browser::recording::list then has it as {id}"
                    ))
                }
            };
            let _ = done.send(Some(result));
        });
        Ok(Self {
            info,
            by: plan.by,
            ffmpeg_pid,
            marks: is_told,
            library: keeper,
            stop,
            outcome,
        })
    }

    /// It ended by itself: ffmpeg died.
    pub fn over(&self) -> bool {
        self.outcome.borrow().is_some()
    }

    /// Stop, and wait for the video. A video cut short is an error, which
    /// says what was kept of it. Unless it `is_theirs` who stops it, the one who
    /// began it can still ask for it.
    pub async fn stop(self, is_theirs: bool) -> Result<RecordingInfo, String> {
        self.library.told(&self.info.recording_id, is_theirs);
        self.close().await
    }

    /// The same when nobody asked: the tab closed. The next stop of that
    /// tab is still told how it came out.
    pub async fn close(self) -> Result<RecordingInfo, String> {
        if let Some(marks) = self.marks.upgrade() {
            marks.stops();
        }
        let _ = self.stop.send(Some(Instant::now()));
        came_out(self.outcome.clone()).await
    }
}

/// Wait for a recording that was told to stop.
async fn came_out(mut outcome: Outcome) -> Result<RecordingInfo, String> {
    let result = match outcome.wait_for(Option::is_some).await {
        Ok(result) => result.clone(),
        Err(_) => None,
    };
    let info = result.ok_or("the recorder ended without a result")??;
    match info.state {
        RecordingState::Ready => Ok(info),
        _ => Err(info.cut_short()),
    }
}

/// Resolves when a stopped recording has waited too long for the encoder.
async fn overdue(mut stop: clock::Stop, left: &(dyn Fn() -> u64 + Sync)) {
    clock::asked(&mut stop).await;
    tokio::time::sleep(finish_budget(left())).await;
}

/// `path` with nothing in it that has two names: whatever `..` and links
/// lead to its folder, and A.mp4 is a.mp4, as some file systems have it.
fn place_of(path: &Path) -> Result<PathBuf, String> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(format!(
            "the path '{}' does not name a file",
            path.display()
        ));
    };
    let folder = folder.canonicalize().map_err(|e| {
        format!(
            "the folder '{}' cannot be used: {e}; create it first",
            folder.display()
        )
    })?;
    Ok(folder.join(name.to_string_lossy().to_lowercase()))
}

/// The place a caller asks for, checked before anything is recorded, so a
/// wrong one is not found out at the stop. Nothing that is there is touched.
pub fn check_path(path: &str, library: &Library) -> Result<PathBuf, String> {
    let mut given = PathBuf::from(path.trim());
    if !given.is_absolute() {
        let whole = std::env::current_dir().unwrap_or_default().join(&given);
        return Err(format!(
            "the path '{path}' is not absolute; pass a whole one, such as '{}', or leave `path` \
             out to keep the recording in the worker",
            whole.display()
        ));
    }
    if given.is_symlink() {
        // The file it leads to is the one to replace, not the link.
        given = given.canonicalize().map_err(|e| {
            format!("'{path}' is a link that leads nowhere ({e}); pass the path of the file")
        })?;
    }
    let place = place_of(&given)?;
    if library
        .dir()
        .canonicalize()
        .is_ok_and(|ours| place.starts_with(ours))
    {
        return Err(
            "that is the folder the worker keeps its own recordings in; leave `path` out to \
             record there"
                .to_string(),
        );
    }
    if given.is_dir() {
        return Err(format!(
            "'{}' is a folder; pass the path of a file in it",
            given.display()
        ));
    }
    if given.exists() {
        if !given.is_file() {
            return Err(format!(
                "'{}' is not a file; pass the path of one",
                given.display()
            ));
        }
        // It is replaced at the end, and a file that is protected is not to
        // be replaced.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&given)
            .map_err(|e| {
                format!(
                    "cannot replace '{}': {e}; pass another path",
                    given.display()
                )
            })?;
    }
    let probe = given.with_file_name(format!(
        ".browser-recording-{}.probe",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|e| {
            format!(
                "cannot write next to '{}': {e}; pass a path in another folder",
                given.display()
            )
        })?;
    let _ = std::fs::remove_file(probe);
    Ok(given)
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
        by: &Starter,
    ) -> Result<RecordingInfo, String> {
        let path = path.map(|p| check_path(p, &self.recordings)).transpose()?;
        let format = Format::choose(format, path.as_deref())?;
        // Before the tab's lock: a stop and a close wait for it.
        let ffmpeg = Ffmpeg::find().await.map_err(|error| {
            if error == encoder::MISSING {
                format!("{error}: {}", encoder::MISSING_HOW)
            } else {
                error
            }
        })?;
        ffmpeg.check(format)?;
        // Held to the end: two starts cannot both record.
        let mut slot = session.recording.lock().await;
        if let Some(running) = slot.as_ref().filter(|recording| !recording.over()) {
            return Err(format!(
                "session '{}' is already being recorded ({}); stop it first",
                session.id, running.info.recording_id
            ));
        }
        let frames = self.hold_frames(session).await?;
        let released: BoxFuture<'static, ()> = {
            let (sessions, session) = (self.clone(), session.clone());
            Box::pin(async move { sessions.let_frames_go(&session).await })
        };
        // A profile can close while we wait for ffmpeg, the slot or the first frame.
        if !session.incognito
            && !self.profiles.open_to_agents(session.tab.profile_id())
            && crate::person::Asking::now().is_for_others(&self.iii).await
        {
            released.await;
            return Err("agents may not use this browser profile".to_string());
        }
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
            profile: (!session.incognito).then(|| session.tab.profile_id().to_string()),
            requested_by,
            by: by.clone(),
            started_by: self.shown_starter(by),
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
        session.tab.is_filmed(recording.marks.clone());
        let info = recording.info.clone();
        *slot = Some(recording);
        drop(slot);
        self.learn_starter(&info, by);
        Ok(info)
    }

    /// Revocation ends just the running film, never an earlier result owed
    /// to its starter, or a later recording that took its place.
    pub(crate) async fn end_recording(&self, session: &Session, id: Option<&str>) -> bool {
        let mut slot = session.recording.lock().await;
        let Some(recording) = slot.take_if(|r| id.is_none_or(|id| r.info.recording_id == id))
        else {
            return false;
        };
        drop(slot);
        let _ = recording.stop(true).await;
        true
    }

    /// Stop a tab's recording and wait for its video. One that ended because
    /// the tab closed is told once too, and to who began it also when somebody
    /// else stopped it. None when there was none.
    pub async fn stop_recording(
        &self,
        session_id: &str,
        by: &Starter,
    ) -> Option<Result<RecordingInfo, String>> {
        let is_theirs = |starter: &Starter| self.is_same_starter(starter, by);
        let session = self.get(session_id);
        let mut running = match &session {
            Some(session) => Some(session.recording.lock().await),
            None => None,
        };
        // Do not consume an earlier result or take a person's new film
        // if the profile closed while we waited for the slot.
        if self.recordings_closed(session_id)
            && crate::person::Asking::now().is_for_others(&self.iii).await
        {
            return None;
        }
        let now = running.as_deref().and_then(Option::as_ref);
        let of_another = now.filter(|recording| !is_theirs(&recording.by));
        // An agent asks for the one it began, which somebody stopped meanwhile.
        // They may have begun another, which is not its to end. A person ends what
        // they see.
        if let (Some(other), Starter::Agent(_)) = (of_another, by)
            && let Some(outcome) =
                self.recordings
                    .own_outcome(session_id, is_theirs, Some(&other.info.recording_id))
        {
            drop(running);
            return Some(came_out(outcome).await);
        }
        let recording = running.as_deref_mut().and_then(Option::take);
        drop(running);
        if let Some(recording) = recording {
            let is_theirs = is_theirs(&recording.by);
            return Some(recording.stop(is_theirs).await);
        }
        let own = match by {
            Starter::Agent(_) => self.recordings.own_outcome(session_id, is_theirs, None),
            // What closed last is what they saw, whoever began it.
            Starter::Person => None,
        };
        let outcome = own.or_else(|| self.recordings.untold_outcome(session_id, is_theirs))?;
        Some(came_out(outcome).await)
    }
}
