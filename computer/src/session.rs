//! Session registry and lifecycle. A `Session` owns one live driver
//! connection to a desktop plus its screencast pump; `Sessions` is the live
//! table keyed by session id (`c1`, `c2`, ...).
//!
//! Two things here go beyond an ephemeral computer-use client, because iii
//! gives us the primitives for free:
//!
//! - **Durable sessions.** Every session is mirrored into `state` (scope
//!   `computer_sessions`). On boot, [`Sessions::restore`] reconnects them
//!   best-effort, so a worker restart does not lose live desktops.
//! - **A live screen.** The screencast pump keeps exactly one frame per
//!   session (the newest) in memory and calls the observable function
//!   `computer::on-frame-changed` after each one (see [`crate::frames`]);
//!   viewers read the frame with `computer::frame`.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::aim::{self, Aim, Tap, Verdict};
use crate::clock::{self, now_ms, steady_ms};
use crate::config::SharedConfig;
use crate::desktop::{self, Desktop, Place};
use crate::driver::{Driver, RemoteClient, Screen, Shot};
use crate::events::{
    Emitter, EventKind, PointerEvent, SessionChangedEvent, SessionStartedEvent,
    SessionStoppedEvent, What,
};
use crate::frames::{FrameChange, FrameChangeKind, FrameNotifier};
use crate::journal::{Conversation, Journal, Picture, Seen};
use crate::presence::{ANSWER_WITHIN, Hold, Stage, Task, Viewers, short};
use crate::semantic::{Code, SemanticError};

/// State scope for persisted session records.
const STATE_SCOPE: &str = "computer_sessions";
/// Bus RPC timeout for the state side-writes.
const SIDE_WRITE_TIMEOUT_MS: u64 = 5_000;
/// How long a screencast runs with no `computer::on-frame-changed` observer
/// before the pump stops itself (a console window closed without a stop).
#[cfg(not(test))]
const UNWATCHED_STOP: Duration = Duration::from_secs(10);
#[cfg(test)]
const UNWATCHED_STOP: Duration = Duration::from_millis(200);

/// After an act, the capture waits this long so the desktop can draw the
/// input's effect first.
#[cfg(not(test))]
const ACT_SETTLE: Duration = Duration::from_millis(30);
#[cfg(test)]
const ACT_SETTLE: Duration = Duration::from_millis(1);

/// Identity of an encoded frame, to tell a repeated screen from a new one.
pub(crate) fn digest(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Build the native (drive-this-machine) driver. Only available on desktop
/// OSes; elsewhere the worker requires a guest-executor endpoint.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn native_driver(
    cfg: &crate::config::WorkerConfig,
    monitor: Option<u32>,
) -> Result<Arc<dyn Driver>, String> {
    // Surface the macOS Screen Recording prompt and fail loudly if capture would
    // be wallpaper-only, so the model is never handed a blank desktop silently.
    if cfg.screen_capture_preflight {
        crate::driver::native::preflight_screen_capture()?;
    }
    Ok(Arc::new(crate::driver::NativeHost::new(
        cfg.max_screenshot_dimension as u32,
        cfg.screenshot_quality as u8,
        monitor,
    )))
}

/// Linux: an X server gets the X11 driver; a Wayland desktop (directly or
/// through XWayland) gets a semantic-only session (spec §5.1).
#[cfg(target_os = "linux")]
fn native_driver(
    cfg: &crate::config::WorkerConfig,
    monitor: Option<u32>,
) -> Result<Arc<dyn Driver>, String> {
    use crate::driver::native::{Desktop, WAYLAND, detect};
    Ok(match detect()? {
        Desktop::X11 => Arc::new(crate::driver::NativeHost::new(
            cfg.max_screenshot_dimension as u32,
            cfg.screenshot_quality as u8,
            monitor,
        )),
        Desktop::Wayland => Arc::new(crate::driver::SemanticOnly(WAYLAND.to_string())),
    })
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn native_driver(
    _cfg: &crate::config::WorkerConfig,
    _monitor: Option<u32>,
) -> Result<Arc<dyn Driver>, String> {
    Err(
        "native driver (drive this machine) is only available on macOS, Windows and Linux; \
         pass an `endpoint` to drive a remote or sandboxed desktop"
            .to_string(),
    )
}

/// The accessibility layer for a native session on this OS, counting
/// invalidations on the shared native desktop.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn native_semantic(invalidations: Arc<AtomicU64>) -> Option<crate::semantic::SemanticSession> {
    Some(crate::semantic::SemanticSession::on_desktop(
        crate::semantic::platform::factory(),
        invalidations,
    ))
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn native_semantic(_: Arc<AtomicU64>) -> Option<crate::semantic::SemanticSession> {
    None
}

/// The desktop at `place`, which its other sessions share, and its
/// accessibility layer: only this machine's has one. Input on any native
/// session kills the refs of all of them, so they share one counter.
fn desktop_for(
    place: Place,
) -> Result<(Arc<Desktop>, Option<crate::semantic::SemanticSession>), String> {
    static NATIVE_INVALIDATIONS: LazyLock<Arc<AtomicU64>> = LazyLock::new(Default::default);
    let semantic = match place {
        Place::Native => native_semantic(NATIVE_INVALIDATIONS.clone()),
        _ => None,
    };
    Ok((desktop::at(place)?, semantic))
}

/// The newest screencast frame, handed to `computer::frame` without a capture
/// round-trip.
#[derive(Clone)]
pub struct LatestFrame {
    pub data_b64: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub frame_seq: u64,
    /// Encoded image size (before base64).
    pub bytes: u64,
    /// Hash of the encoded bytes: a capture with the same digest is the same
    /// screen, and is neither stored nor announced again.
    pub digest: u64,
    pub timestamp: i64,
}

/// Persisted session record (state value). Enough to reconnect on boot; an
/// address that needs credentials is not, as they stay in this process.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionRecord {
    session_id: String,
    endpoint: String,
    os: String,
    width: u32,
    height: u32,
    created_ms: i64,
    /// The name somebody gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

/// Wheel points not yet turned into notches (see [`Session::notches`]).
#[derive(Default)]
struct WheelRest {
    x: f64,
    y: f64,
    at: i64,
}

/// Pages scroll about this much per wheel notch.
const NOTCH_PX: f64 = 53.0;
/// A finger that rested this long starts a new scroll (ms).
const WHEEL_REST_MS: i64 = 1_500;

/// The longest label of an operating system.
const OS_CHARS: usize = 40;
/// Shown to a person as it is.
const OTHER_SIZE: &str = "The screen has another size, nothing was done";
/// A person's tap gets a look of its own while one takes at most this (ms).
/// Where it takes longer, a picture this young is the screen as it is.
const OWN_LOOK_MS: u64 = 50;
const FRESH_MS: i64 = 100;

/// The oldest picture (its time, ms) a tap held to the screen at `from` may be
/// judged by, where the last look took `look_ms`.
fn own_look(from: i64, look_ms: u64) -> i64 {
    from - if look_ms > OWN_LOOK_MS { FRESH_MS } else { 0 }
}

/// A picture older than this is not the screen before an act (ms).
const BEFORE_MS: i64 = 1_000;
/// Where a look takes longer, nobody waits for one before they act (ms).
const LOOK_BEFORE_MS: u64 = 250;
/// What moved by itself this long ago may have stopped since (ms).
const MOVED_MS: i64 = 60_000;
/// How long after an act the screen shows what goes on by itself (ms), and how
/// far apart two pictures have to be to show it: no whole second, in which a
/// clock can stand still, and no time a caret takes to be back.
#[cfg(not(test))]
pub(crate) const AT_REST_MS: i64 = 1_800;
#[cfg(test)]
pub(crate) const AT_REST_MS: i64 = 25;
#[cfg(not(test))]
const APART_MS: i64 = 1_300;
#[cfg(test)]
const APART_MS: i64 = 10;

/// Pictures a session keeps for those who are reading them.
const SHOWN: usize = 4;

/// Pictures of the screen at rest from acts, a while apart: what differs
/// between two of them moves by itself.
#[derive(Default)]
struct Rested {
    /// Since the last act.
    now: VecDeque<Seen>,
    /// The last time there were two or more.
    then: VecDeque<Seen>,
}

pub struct Session {
    pub id: String,
    /// What it drives, without what an address must not tell.
    pub endpoint: String,
    pub os: String,
    /// The size of the newest picture, and when that was taken: a desktop can
    /// be turned, or change its resolution.
    screen: StdMutex<(i64, Screen)>,
    /// The size of the last picture an agent was answered: what it aims in.
    told_size: StdMutex<Option<Screen>>,
    pub created_ms: i64,
    /// When this worker process created (or restored) this session object;
    /// `frame_seq` starts over with it.
    pub epoch: i64,
    last_used: AtomicI64,
    driver: Arc<dyn Driver>,
    screencast_active: AtomicBool,
    /// Console viewers of the live screen (the page and the corner previews,
    /// in any window): the pump runs while one remains. A mutex, not an
    /// atomic, so a leave and a join never interleave around start/stop.
    screencast_viewers: Mutex<Viewers>,
    /// Counts from `epoch`, so a number is never used again, not even by the
    /// next worker for a session of the same name.
    frame_seq: AtomicU64,
    /// The ONLY frame storage: the newest frame, replaced on every capture.
    latest_frame: StdMutex<Option<Arc<LatestFrame>>>,
    screencast_task: Mutex<Option<JoinHandle<()>>>,
    /// An act just landed: the pump captures as soon as the fps allows
    /// instead of waiting for its next tick (see `frame_soon`).
    capture_soon: tokio::sync::Notify,
    config: SharedConfig,
    frames: Arc<FrameNotifier>,
    journal: Arc<Journal>,
    name: StdMutex<Option<String>>,
    /// The newest picture anybody took of this screen, while the journal is on.
    seen: StdMutex<Option<Seen>>,
    rested: StdMutex<Rested>,
    /// How long the last picture took (ms).
    look_ms: AtomicU64,
    /// The last pictures `computer::look` answered, each whole for as long as
    /// somebody still reads its parts.
    shown: StdMutex<VecDeque<(String, Arc<Shot>)>>,
    /// Several who look at once share one capture.
    looking: Mutex<()>,
    /// Counts the acts that began; a look at the screen ends when it moves.
    acts: tokio::sync::watch::Sender<u64>,
    act_ended_ms: AtomicI64,
    /// What a person's tap is held against (see [`crate::aim`]).
    aim: StdMutex<Aim>,
    wheel: StdMutex<WheelRest>,
    task: StdMutex<Option<Task>>,
    /// Accessibility layer: native sessions only.
    pub semantic: Option<crate::semantic::SemanticSession>,
    /// What it shares with every other session on the same screen: the lock
    /// that puts input one after another, and the wheel.
    pub desktop: Arc<Desktop>,
    /// One `computer::run` at a time on this session.
    // ponytail: per session; two native sessions can still run on one
    // desktop at once (their semantic acts never share pointer or focus).
    pub run_lock: Mutex<()>,
}

impl Session {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        id: String,
        endpoint: String,
        os: String,
        screen: Screen,
        created_ms: i64,
        driver: Arc<dyn Driver>,
        config: SharedConfig,
        frames: Arc<FrameNotifier>,
        journal: Arc<Journal>,
        desktop: Arc<Desktop>,
        semantic: Option<crate::semantic::SemanticSession>,
    ) -> Arc<Self> {
        // Past those of any earlier session, also on a clock that was set back.
        let epoch = steady_ms();
        let session = Arc::new(Self {
            id,
            endpoint,
            os,
            screen: StdMutex::new((0, screen)),
            told_size: StdMutex::new(None),
            created_ms,
            epoch,
            last_used: AtomicI64::new(steady_ms()),
            driver,
            screencast_active: AtomicBool::new(false),
            screencast_viewers: Mutex::default(),
            frame_seq: AtomicU64::new(epoch.max(0) as u64),
            latest_frame: StdMutex::new(None),
            screencast_task: Mutex::new(None),
            capture_soon: tokio::sync::Notify::new(),
            config,
            frames,
            journal,
            name: StdMutex::new(None),
            seen: StdMutex::new(None),
            rested: StdMutex::default(),
            look_ms: AtomicU64::new(0),
            shown: StdMutex::default(),
            looking: Mutex::new(()),
            acts: tokio::sync::watch::Sender::new(0),
            act_ended_ms: AtomicI64::new(0),
            aim: StdMutex::default(),
            wheel: StdMutex::default(),
            task: StdMutex::new(None),
            semantic,
            desktop,
            run_lock: Mutex::new(()),
        });
        session.desktop.joined(&session);
        session
    }

    /// The size of the screen, as the newest picture has it.
    pub fn screen(&self) -> Screen {
        lock(&self.screen).1
    }

    pub fn driver(&self) -> &Arc<dyn Driver> {
        &self.driver
    }

    /// The worker configuration as it is now.
    pub fn config(&self) -> Arc<crate::config::WorkerConfig> {
        self.config.load_full()
    }

    pub fn touch(&self) {
        self.last_used.store(steady_ms(), Ordering::Relaxed);
    }

    /// Nobody used it for longer than this.
    fn idle_for(&self, ms: u64) -> bool {
        self.last_used.load(Ordering::Relaxed) < steady_ms() - ms as i64
    }

    /// Ask the screencast for a frame soon: an act just changed (or tried to
    /// change) the desktop. A no-op while no screencast runs; a request made
    /// during a capture is kept for the next wait.
    pub fn frame_soon(&self) {
        if self.screencast_active() {
            self.capture_soon.notify_one();
        }
    }

    pub fn last_used_ms(&self) -> i64 {
        clock::told(self.last_used.load(Ordering::Relaxed))
    }

    pub fn screencast_active(&self) -> bool {
        self.screencast_active.load(Ordering::Relaxed)
    }

    pub fn latest_frame(&self) -> Option<Arc<LatestFrame>> {
        self.latest_frame
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn record(&self) -> SessionRecord {
        // Not the one a person gave it: a restart takes the wheel from them.
        let own = self.desktop.own_size(self);
        SessionRecord {
            session_id: self.id.clone(),
            endpoint: self.endpoint.clone(),
            os: self.os.clone(),
            width: own.width,
            height: own.height,
            created_ms: self.created_ms,
            name: self.name(),
        }
    }

    pub fn journal(&self) -> &Arc<Journal> {
        &self.journal
    }

    /// Which computer this is, for good: `cN` alone can come back for another
    /// one after a restart.
    pub fn computer(&self) -> String {
        format!("{}-{}", self.id, self.created_ms)
    }

    pub fn name(&self) -> Option<String> {
        lock(&self.name).clone()
    }

    pub(crate) fn set_name(&self, name: Option<String>) {
        *lock(&self.name) = name;
    }

    // ── what the screen shows ───────────────────────────────────────────

    /// Take a picture of the screen now. Everything that is known of it is
    /// learned here, its size too.
    pub async fn shoot(&self) -> Result<Seen, String> {
        let (at, began) = (steady_ms(), std::time::Instant::now());
        let shot = self.driver.screenshot().await?;
        if shot.mime == "application/octet-stream" {
            // An undetectable encoding would otherwise reach the model inside
            // an image block, where it shows nothing and says nothing.
            return Err(format!(
                "session {} returned {} bytes that are neither PNG nor JPEG; the desktop's \
                 capture tool is misconfigured",
                self.id,
                shot.byte_len()
            ));
        }
        self.look_ms
            .store(began.elapsed().as_millis() as u64, Ordering::Relaxed);
        Ok(self.saw(Arc::new(shot), at))
    }

    /// A picture of this screen whose capture began at `at`.
    fn saw(&self, shot: Arc<Shot>, at: i64) -> Seen {
        self.measured(shot.size, at);
        let picture = Seen::new(shot, at);
        let mut seen = lock(&self.seen);
        if !self.journal.sees() {
            *seen = None;
            *lock(&self.rested) = Rested::default();
            return picture;
        }
        if seen.as_ref().is_none_or(|old| old.at <= at) {
            *seen = Some(picture.clone());
        }
        drop(seen);
        self.rests(&picture);
        picture
    }

    /// Give the screen another size. The caller has the act lock.
    pub(crate) async fn resize(&self, to: Screen) -> Result<(), String> {
        self.driver.resize(to).await?;
        // Known before a picture shows it: no tap lands on the old one.
        self.measured(Some(to), steady_ms());
        self.frame_soon();
        Ok(())
    }

    /// The screen is as large as its newest picture.
    fn measured(&self, size: Option<Screen>, at: i64) {
        let Some(size) = size else { return };
        let mut screen = lock(&self.screen);
        if screen.0 > at {
            return;
        }
        let resized = screen.1 != size;
        *screen = (at, size);
        drop(screen);
        if resized {
            self.changed(What::Screen);
        }
    }

    /// Keep `picture` when it shows the screen at rest from the last act.
    fn rests(&self, picture: &Seen) {
        const KEPT: usize = 4;
        if picture.at < self.act_ended_ms.load(Ordering::SeqCst) + AT_REST_MS {
            return;
        }
        let now = &mut lock(&self.rested).now;
        if now
            .back()
            .is_none_or(|last| picture.at - last.at >= APART_MS)
        {
            now.push_back(picture.clone());
            if now.len() > KEPT {
                now.pop_front();
            }
        }
    }

    /// The newest picture, when nothing was done on the screen since.
    pub fn seen_since_act(&self) -> Option<Seen> {
        let after = self.act_ended_ms.load(Ordering::SeqCst);
        lock(&self.seen).clone().filter(|seen| seen.at > after)
    }

    /// The screen right before an act, and pictures of it at rest a while
    /// apart, which say what moves by itself. Taken anew when the newest is not
    /// from right now; none where a look takes too long to wait for. Call it
    /// with the act lock held.
    pub async fn before(&self) -> (Option<Seen>, Vec<Arc<Shot>>) {
        if !self.journal.sees() || self.driver.coordinates().is_some() {
            return (None, Vec::new());
        }
        let newest = self
            .seen_since_act()
            .filter(|seen| seen.at >= steady_ms() - BEFORE_MS);
        let before = match newest {
            Some(seen) => Some(seen),
            None if self.look_ms.load(Ordering::Relaxed) > LOOK_BEFORE_MS => None,
            None => self.shoot().await.ok(),
        };
        let Some(seen) = &before else {
            return (None, Vec::new());
        };
        let rested = lock(&self.rested);
        let at_rest = seen.at >= self.act_ended_ms.load(Ordering::SeqCst) + AT_REST_MS;
        let mut rest: Vec<_> = rested.now.iter().collect();
        if at_rest {
            rest.retain(|older| older.at <= seen.at - APART_MS);
            rest.push(seen);
        }
        if rest.len() < 2 {
            // Acts come quicker than the screen rests: the last time it did.
            rest = rested.then.iter().collect();
            rest.retain(|older| older.at >= seen.at - MOVED_MS);
        }
        let rest = rest.into_iter().map(|seen| seen.shot.clone()).collect();
        drop(rested);
        (before, rest)
    }

    /// A picture whose capture began after `after`: the live screen's while
    /// it runs, else one taken now.
    pub async fn look(&self, after: i64) -> Option<Seen> {
        if !self.screencast_active()
            && let Err(e) = self.shoot().await
        {
            tracing::debug!(session = %self.id, error = %e, "no picture after an act");
            return None;
        }
        lock(&self.seen).clone().filter(|seen| seen.at >= after)
    }

    /// The screen for a person to see: the newest picture there is when it is
    /// at most `max_age_ms` old and nothing was done since, else a new one.
    pub async fn glance(&self, max_age_ms: i64) -> Result<Picture, String> {
        let asked = steady_ms();
        let _one = self.looking.lock().await;
        // Another one that looked meanwhile took it for this one too.
        let newest = self.seen_since_act();
        let seen = match newest.filter(|seen| seen.at >= asked - max_age_ms) {
            Some(seen) => seen,
            None => self.shoot().await?,
        };
        let picture = seen.picture(self);
        let mut shown = lock(&self.shown);
        shown.retain(|(id, _)| *id != picture.id);
        shown.push_back((picture.id.clone(), seen.shot));
        while shown.len() > SHOWN {
            shown.pop_front();
        }
        Ok(picture)
    }

    /// A picture [`Self::glance`] answered not long ago.
    pub fn shown(&self, id: &str) -> Option<Arc<Shot>> {
        lock(&self.shown)
            .iter()
            .find(|(shown, _)| shown == id)
            .map(|(_, shot)| shot.clone())
    }

    /// Whether `tap`, made on a picture of the live screen, may land: the
    /// screen still has that picture's size, and the place still looks as it
    /// did when the finger went for it (see [`crate::aim`]). Call it with the
    /// act lock held.
    pub async fn aimed(&self, tap: Tap) -> Result<(), SemanticError> {
        let refused = |why: &str| SemanticError::new(Code::ScreenChanged, why);
        let blind = |e: String| {
            SemanticError::with_recovery(
                Code::BackendError,
                format!("The screen couldn’t be read, so nothing was clicked ({e})"),
                "try again",
            )
        };
        let wait = lock(&self.aim).wait(tap, steady_ms());
        if wait > 0 {
            tokio::time::sleep(Duration::from_millis(wait as u64)).await;
        }
        let Some(aimed) = lock(&self.aim).aimed(tap.seen, tap.came) else {
            return Err(refused("That picture was old, nothing was clicked"));
        };
        // The screen as it is now, not as it was when the finger went for it.
        let oldest = own_look(tap.came + wait, self.look_ms.load(Ordering::Relaxed));
        let fresh = self.seen_since_act().filter(|seen| seen.at >= oldest);
        let now = match fresh {
            Some(seen) => seen.shot,
            None => self.shoot().await.map_err(blind)?.shot,
        };
        let size = now.size;
        if aimed.seen.shot.size != size || aimed.picture.shot.size != size {
            self.frame_soon();
            return Err(refused("The screen has another size, nothing was clicked"));
        }
        let question = lock(&self.aim).question(&aimed, now, tap, self.screen());
        let verdict = tokio::task::spawn_blocking(move || question.answer())
            .await
            .map_err(|e| blind(e.to_string()))?
            .map_err(blind)?;
        if verdict == Verdict::Lands {
            return Ok(());
        }
        let screen = self.screen();
        let moving = {
            let (mut aim, now) = (lock(&self.aim), steady_ms());
            let moving = verdict == Verdict::Moving && aim.may_promise(tap.point, now, screen);
            aim.refused(tap.point, now, moving);
            moving
        };
        // The person taps on the new picture: it comes now.
        self.frame_soon();
        Err(refused(if moving {
            "This keeps moving. Tap again: it clicks unless something new appeared"
        } else {
            "The screen changed, nothing was clicked"
        }))
    }

    /// A tap landed: what comes at once at the same place goes on with it.
    pub fn tapped(&self, tap: Tap) {
        lock(&self.aim).clicked(tap, steady_ms());
    }

    /// Why a place on the picture numbered `seen` is no place on the screen as
    /// it is now, when it isn't.
    pub fn misplaced(&self, seen: u64) -> Option<&'static str> {
        let of = lock(&self.aim).size_of(seen);
        match of {
            None => Some("That picture was old, nothing was done"),
            Some(size) if size != self.screen() => Some(OTHER_SIZE),
            Some(_) => None,
        }
    }

    /// An agent was answered a picture, whose pixels it will aim in.
    pub fn told_size(&self, size: Option<Screen>) {
        *lock(&self.told_size) = size;
    }

    /// The same for an agent, which aims on the last picture it was answered.
    pub fn resized(&self) -> Option<&'static str> {
        lock(&self.told_size)
            .is_some_and(|told| told != self.screen())
            .then_some(OTHER_SIZE)
    }

    /// As if the last look had taken this long.
    #[cfg(test)]
    pub fn look_took(&self, ms: u64) {
        self.look_ms.store(ms, Ordering::Relaxed);
    }

    pub fn act_begins(&self) {
        self.acts.send_modify(|n| *n += 1);
    }

    pub fn act_ended(&self) {
        self.act_ended_ms.store(steady_ms(), Ordering::SeqCst);
        let rested = &mut *lock(&self.rested);
        let now = std::mem::take(&mut rested.now);
        if now.len() > 1 {
            rested.then = now;
        }
    }

    pub fn next_act(&self) -> tokio::sync::watch::Receiver<u64> {
        self.acts.subscribe()
    }

    /// A wheel moved `(x, y)` points: the notches it makes, keeping the rest
    /// for the next move. A slow drag scrolls like a fast one.
    pub fn notches(&self, x: f64, y: f64) -> (i64, i64) {
        let mut rest = lock(&self.wheel);
        let now = steady_ms();
        if now - rest.at > WHEEL_REST_MS {
            *rest = WheelRest::default();
        }
        rest.at = now;
        let take = |rest: &mut f64, moved: f64| {
            if *rest * moved < 0.0 {
                *rest = 0.0;
            }
            *rest += moved;
            let notches = (*rest / NOTCH_PX).trunc();
            *rest -= notches * NOTCH_PX;
            notches as i64
        };
        let rest = &mut *rest;
        (take(&mut rest.x, x), take(&mut rest.y, y))
    }

    // ── the wheel ───────────────────────────────────────────────────────

    /// Tell who follows this session that something about it changed.
    pub(crate) fn changed(&self, what: What) {
        let emitter = self.journal.emitter().clone();
        let event = SessionChangedEvent {
            session_id: self.id.clone(),
            what,
            timestamp: now_ms(),
        };
        tokio::spawn(async move { emitter.emit(EventKind::SessionChanged, &event).await });
    }

    /// Tell the app where the pointer is. Awaited: the next place comes after it.
    pub(crate) async fn pointed(
        &self,
        (x, y): (i64, i64),
        screen: Screen,
        moves: u64,
    ) -> PointerEvent {
        let event = PointerEvent {
            session_id: self.id.clone(),
            x,
            y,
            width: screen.width,
            height: screen.height,
            moves,
            timestamp: now_ms(),
        };
        self.journal
            .emitter()
            .emit(EventKind::Pointer, &event)
            .await;
        event
    }

    /// The person at the wheel of this desktop now, on whichever session.
    pub fn held(&self) -> Option<Hold> {
        self.desktop.held()
    }

    /// Refuse what anybody asks while a person has the wheel, but for them: a
    /// call that says whose hold it is, and that no conversation makes.
    pub fn refuse_if_held(
        &self,
        who: Option<&Conversation>,
        holder: Option<&str>,
    ) -> Result<(), SemanticError> {
        let theirs = |hold: &Hold| who.is_none() && holder == Some(hold.holder.as_str());
        if self.held().is_none_or(|hold| theirs(&hold)) {
            return Ok(());
        }
        Err(SemanticError::with_recovery(
            Code::Busy,
            "a person has the wheel of this computer",
            "wait until `hold` is gone from computer::sessions::list, then read the screen again: \
             they may have changed it",
        ))
    }

    // ── the run ─────────────────────────────────────────────────────────

    pub fn task(&self) -> Option<Task> {
        lock(&self.task).clone()
    }

    /// Remember the run that begins, or what became of it.
    pub fn set_task(&self, task: Option<Task>) {
        *lock(&self.task) = task;
        self.changed(What::Run);
    }

    /// End the run, or stop waiting for its answer. False when there was
    /// neither, or when it is not the one named.
    pub fn end_task(&self, named: Option<&str>) -> bool {
        let mut task = lock(&self.task);
        let Some(run) = task
            .as_mut()
            .filter(|t| named.is_none_or(|run| t.brief.run == run))
        else {
            return false;
        };
        match run.brief.stage {
            Stage::Running => run.stop.store(true, Ordering::SeqCst),
            Stage::Asking => {
                run.brief.stage = Stage::Ended;
                run.inputs.clear();
                drop(task);
                self.changed(What::Run);
            }
            Stage::Ended => return false,
        }
        true
    }

    /// Nobody waits for ever: a run that asks lets go of its inputs in time.
    pub fn forget_answer_later(self: &Arc<Self>, run: &str) {
        let (session, run) = (Arc::downgrade(self), run.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(ANSWER_WITHIN).await;
            let Some(session) = session.upgrade() else {
                return;
            };
            session.end_task(Some(&run));
        });
    }

    /// A run holds this session, or waits for an answer.
    fn at_work(&self) -> bool {
        lock(&self.task)
            .as_ref()
            .is_some_and(|t| t.brief.stage == Stage::Running || t.answerable())
    }

    /// Start (or confirm) the screencast pump. Idempotent: a second call while
    /// active is a no-op. The pump polls the driver screenshot at the
    /// configured fps and stores each frame in the session's single slot.
    pub async fn start_screencast(self: &Arc<Self>) {
        if self.screencast_active.swap(true, Ordering::SeqCst) {
            return;
        }
        let session = self.clone();
        let handle = tokio::spawn(async move { session.screencast_pump().await });
        if let Some(old) = self.screencast_task.lock().await.replace(handle) {
            old.abort();
        }
    }

    /// A viewer joins the live screen (`computer::screencast::start`), or
    /// renews its lease: the pump starts with the first, and restarts if a
    /// capture error ended it.
    pub async fn acquire_screencast(self: &Arc<Self>, lease: Option<(String, u64)>) {
        let mut viewers = self.screencast_viewers.lock().await;
        match lease {
            Some((id, for_ms)) => viewers.lease(id, for_ms),
            None => viewers.anonymous += 1,
        }
        self.start_screencast().await;
    }

    /// A viewer leaves (`computer::screencast::stop`): the last one out stops
    /// the pump and clears the frame. One that was not there changes nothing.
    pub async fn release_screencast(&self, viewer: Option<&str>) {
        let mut viewers = self.screencast_viewers.lock().await;
        let left = match viewer {
            Some(id) => viewers.leave(id),
            None if viewers.anonymous > 0 => {
                viewers.anonymous -= 1;
                true
            }
            None => false,
        };
        if left && viewers.none() {
            self.stop_screencast().await;
        }
    }

    /// Stop the screencast pump and clear the stored frame so a later viewer
    /// does not see a stale image. Idempotent.
    pub async fn stop_screencast(&self) {
        self.screencast_active.store(false, Ordering::SeqCst);
        if let Some(handle) = self.screencast_task.lock().await.take() {
            handle.abort();
            // Wait for the abort to land: a pump mid-capture would otherwise
            // store a frame back after the clear below.
            let _ = handle.await;
        }
        // Release the last frame's buffer immediately; a stopped screencast
        // must not keep a multi-MB image resident.
        self.clear_frame();
    }

    async fn screencast_pump(self: Arc<Self>) {
        let mut unwatched_since: Option<std::time::Instant> = None;
        // The last capture: an act's capture keeps to the configured fps.
        // A still screen is captured at that rate too (a change the desktop
        // makes by itself shows within one frame), but only a changed one is
        // stored and announced.
        let mut last_capture: Option<tokio::time::Instant> = None;
        loop {
            if !self.screencast_active.load(Ordering::Relaxed) {
                break;
            }
            // A window that closed never says stop, but the engine removes its
            // frame observer: with nobody following for a while, stop. A lease
            // says for itself when its viewer is gone.
            // Never wait here: a leaving viewer may hold the viewers while it
            // awaits this very task.
            let mut leased = false;
            if let Ok(mut viewers) = self.screencast_viewers.try_lock() {
                let lapsed = viewers.lapse();
                leased = viewers.leased();
                if lapsed && viewers.none() {
                    tracing::info!(session = %self.id, "the last viewer's lease ended; stopping pump");
                    self.screencast_active.store(false, Ordering::Relaxed);
                    self.clear_frame();
                    break;
                }
            }
            if leased || self.frames.watching(&self.id) {
                unwatched_since = None;
            } else if unwatched_since
                .get_or_insert_with(std::time::Instant::now)
                .elapsed()
                >= UNWATCHED_STOP
            {
                tracing::info!(session = %self.id, "screencast unwatched; stopping pump");
                self.screencast_active.store(false, Ordering::Relaxed);
                if let Ok(mut viewers) = self.screencast_viewers.try_lock() {
                    viewers.clear();
                }
                self.clear_frame();
                break;
            }
            let interval =
                Duration::from_millis(self.config.load().screencast_interval_ms().max(1));
            tokio::select! {
                _ = tokio::time::sleep(interval) => {}
                _ = self.capture_soon.notified() => {
                    // An act: capture once its effect had time to draw, but
                    // never faster than the configured fps.
                    let now = tokio::time::Instant::now();
                    let earliest = last_capture.map_or(now, |at| at + interval);
                    tokio::time::sleep_until(earliest.max(now + ACT_SETTLE)).await;
                }
            }
            if !self.screencast_active.load(Ordering::Relaxed) {
                break;
            }
            last_capture = Some(tokio::time::Instant::now());
            match self.shoot().await {
                Ok(Seen { shot, digest, .. }) => {
                    if self.latest_frame().is_some_and(|f| f.digest == digest) {
                        // The same screen as the stored frame: viewers
                        // already have it, so nothing is stored or sent.
                        continue;
                    }
                    let seq = self.frame_seq.fetch_add(1, Ordering::Relaxed) + 1;
                    let bytes = shot.byte_len() as u64;
                    // Before anybody is sent it: a tap on it can come at once.
                    lock(&self.aim).show(
                        aim::Shown {
                            seq,
                            at: steady_ms(),
                            shot: shot.clone(),
                        },
                        self.held().is_some(),
                    );
                    let screen = shot.size.unwrap_or_else(|| self.screen());
                    self.store_frame(Arc::new(LatestFrame {
                        data_b64: shot.to_base64(),
                        mime: shot.mime.clone(),
                        width: screen.width,
                        height: screen.height,
                        frame_seq: seq,
                        bytes,
                        digest,
                        timestamp: now_ms(),
                    }));
                }
                Err(e) => {
                    tracing::warn!(session = %self.id, error = %e, "screencast capture failed; stopping pump");
                    self.screencast_active.store(false, Ordering::Relaxed);
                    // A viewer must not keep showing a frame from before the
                    // driver broke.
                    self.clear_frame();
                    break;
                }
            }
        }
    }

    /// Commit a new frame to the session's single slot (the previous frame is
    /// released here), THEN tell those who follow it. A viewer that reads after
    /// the notification always finds this frame or a newer one.
    fn store_frame(&self, frame: Arc<LatestFrame>) {
        let change = FrameChange {
            session_id: self.id.clone(),
            epoch: self.epoch,
            frame_seq: frame.frame_seq,
            change: FrameChangeKind::Updated,
            width: frame.width,
            height: frame.height,
            mime: Some(frame.mime.clone()),
            bytes: Some(frame.bytes),
            timestamp: frame.timestamp,
        };
        *lock(&self.latest_frame) = Some(frame.clone());
        self.frames.notify(&change);
        self.frames.show(&self.id, self.epoch, frame);
    }

    /// Drop the stored frame (frees its buffer) and, when there was one, tell
    /// observers it is gone.
    fn clear_frame(&self) {
        lock(&self.aim).clear();
        let dropped = self
            .latest_frame
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        self.frames.forget(&self.id);
        if let Some(frame) = dropped {
            self.frames.notify(&FrameChange {
                session_id: self.id.clone(),
                epoch: self.epoch,
                frame_seq: frame.frame_seq,
                change: FrameChangeKind::Cleared,
                width: frame.width,
                height: frame.height,
                mime: None,
                bytes: None,
                timestamp: now_ms(),
            });
        }
    }

    /// Tear down: stop the screencast pump (clearing the stored frame), then
    /// close the driver. Idempotent.
    pub(crate) async fn shutdown(&self) {
        // A run ends with its computer, and what it could type goes with it.
        if let Some(task) = lock(&self.task).take() {
            task.stop.store(true, Ordering::SeqCst);
        }
        *lock(&self.seen) = None;
        *lock(&self.rested) = Rested::default();
        if let Some(semantic) = &self.semantic {
            semantic.close();
        }
        self.stop_screencast().await;
        self.desktop.closed(self);
        if let Err(e) = self.driver.close().await {
            tracing::warn!(session = %self.id, error = %e, "driver close failed");
        }
    }
}

fn lock<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// A session slot held while its driver connects. The connect can boot a
/// microVM, so the cap has to be claimed before that work starts, not after:
/// dropping the guard releases the slot on every failure path.
struct SlotGuard(Arc<AtomicU64>);

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The `(image, endpoint)` a start drives: the call's own, else the configured
/// `sandbox_image` / `default_endpoint`. A sandbox image boots a fresh desktop
/// in an iii-sandbox and wins over an endpoint; neither drives this machine.
/// `native` pins this machine, configured defaults included.
fn target(
    image: Option<String>,
    endpoint: Option<String>,
    native: bool,
    cfg: &crate::config::WorkerConfig,
) -> Result<(Option<String>, Option<String>), String> {
    let given = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let (image, endpoint) = (given(image), given(endpoint));
    if native {
        if image.is_some() || endpoint.is_some() {
            return Err("native drives this machine: drop image and endpoint".to_string());
        }
        return Ok((None, None));
    }
    let configured = |d: &str| given(Some(d.to_string()));
    Ok((
        image.or_else(|| configured(&cfg.sandbox_image)),
        endpoint.or_else(|| configured(&cfg.default_endpoint)),
    ))
}

pub struct Sessions {
    map: Mutex<HashMap<String, Arc<Session>>>,
    /// Sessions whose driver is still connecting; counted against the cap.
    connecting: Arc<AtomicU64>,
    counter: AtomicU64,
    config: SharedConfig,
    emitter: Arc<Emitter>,
    frames: Arc<FrameNotifier>,
    journal: Arc<Journal>,
    iii: Arc<IIIClient>,
}

impl Sessions {
    pub fn new(
        config: SharedConfig,
        emitter: Arc<Emitter>,
        frames: Arc<FrameNotifier>,
        journal: Arc<Journal>,
        iii: Arc<IIIClient>,
    ) -> Arc<Self> {
        Arc::new(Self {
            map: Mutex::new(HashMap::new()),
            connecting: Arc::new(AtomicU64::new(0)),
            counter: AtomicU64::new(0),
            config,
            emitter,
            frames,
            journal,
            iii,
        })
    }

    /// Connect a new desktop session. Enforces the concurrency cap, resolves
    /// the target ([`target`]), verifies the connection with a `screen_size`
    /// probe, persists the record, and calls `computer::on-session-started`.
    pub async fn start(
        &self,
        image: Option<String>,
        endpoint: Option<String>,
        os: Option<String>,
        monitor: Option<u32>,
        native: bool,
    ) -> Result<Arc<Session>, String> {
        let cfg = self.config.load_full();
        let (image, endpoint) = target(image, endpoint, native, &cfg)?;
        // Claim a slot under the map lock, counting sessions still connecting:
        // the connect below can boot a whole microVM, so two concurrent starts
        // must not both get past the cap and then discover it at insert time.
        let cap_slot = {
            let map = self.map.lock().await;
            let live = map.len() as u64 + self.connecting.load(Ordering::SeqCst);
            if live >= cfg.max_sessions {
                return Err(format!(
                    "session cap reached ({}); stop a session before starting another",
                    cfg.max_sessions
                ));
            }
            self.connecting.fetch_add(1, Ordering::SeqCst);
            SlotGuard(self.connecting.clone())
        };
        // Driver selection: a sandbox image wins, else a remote endpoint,
        // else the local machine (native driver).
        let (driver, endpoint_used, place, default_os): (Arc<dyn Driver>, String, Place, String) =
            if let Some(img) = &image {
                let host = crate::driver::IiiSandboxHost::create(
                    self.iii.clone(),
                    img,
                    cfg.sandbox_width as u32,
                    cfg.sandbox_height as u32,
                    cfg.screenshot_quality as u8,
                    cfg.sandbox_network,
                    cfg.sandbox_idle_timeout_secs,
                    cfg.sandbox_memory_mb,
                    cfg.sandbox_cpus,
                    cfg.command_timeout_ms,
                )
                .await?;
                let id = host.sandbox_id().to_string();
                let label = format!("sandbox:{id}");
                (
                    Arc::new(host),
                    label,
                    Place::Sandbox(id),
                    "linux".to_string(),
                )
            } else if let Some(ep) = &endpoint {
                let client = RemoteClient::connect(
                    ep,
                    cfg.connect_timeout_ms,
                    cfg.command_timeout_ms,
                    cfg.max_screenshot_dimension as u32,
                    cfg.screenshot_quality as u8,
                )
                .await?;
                let label = client.endpoint().to_string();
                let place = Place::Remote(client.address().clone());
                (Arc::new(client), label, place, cfg.os.clone())
            } else {
                (
                    native_driver(&cfg, monitor)?,
                    "native".to_string(),
                    Place::Native,
                    std::env::consts::OS.to_string(),
                )
            };
        // A caller's label, told with every session.
        let os = os
            .filter(|s| !s.is_empty())
            .map_or(default_os, |os| short(&os, OS_CHARS));
        let screen = driver
            .screen_size()
            .await
            .map_err(|e| format!("driver '{endpoint_used}' screen_size failed: {e}"))?;

        let seq = self.counter.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("c{seq}");
        let (desktop, semantic) = desktop_for(place)?;
        let session = Session::new(
            id.clone(),
            endpoint_used,
            os,
            screen,
            now_ms(),
            driver,
            self.config.clone(),
            self.frames.clone(),
            self.journal.clone(),
            desktop,
            semantic,
        );
        // The slot this session claimed becomes the map entry; releasing the
        // guard after the insert keeps the two counts from ever both missing it.
        self.map.lock().await.insert(id.clone(), session.clone());
        self.frames.session_opened(&id);
        drop(cap_slot);
        self.persist(&session).await;
        self.emitter
            .emit(
                EventKind::SessionStarted,
                &SessionStartedEvent {
                    session_id: id.clone(),
                    endpoint: session.endpoint.clone(),
                    os: session.os.clone(),
                    screen,
                    timestamp: now_ms(),
                },
            )
            .await;
        Ok(session)
    }

    /// A caller started driving `id` with `function`: the console's live
    /// preview shows it. Fire-and-forget, like every event here.
    pub async fn activity(&self, id: &str, function: &str, who: Option<Conversation>) {
        self.emitter
            .emit(
                EventKind::Activity,
                &crate::events::ActivityEvent {
                    session_id: id.to_string(),
                    function: function.to_string(),
                    conversation: who,
                    timestamp: now_ms(),
                },
            )
            .await;
    }

    pub async fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.map.lock().await.get(id).cloned()
    }

    pub async fn list(&self) -> Vec<Arc<Session>> {
        let mut sessions: Vec<Arc<Session>> = self.map.lock().await.values().cloned().collect();
        sessions.sort_by_key(|s| s.created_ms);
        sessions
    }

    /// Stop a session and delete its persisted record. Idempotent: stopping an
    /// unknown or already-stopped id returns `false`.
    pub async fn stop(&self, id: &str, reason: &str) -> bool {
        let removed = self.map.lock().await.remove(id);
        match removed {
            Some(session) => {
                self.frames.session_closed(id);
                session.shutdown().await;
                self.forget(id).await;
                self.emitter
                    .emit(
                        EventKind::SessionStopped,
                        &SessionStoppedEvent {
                            session_id: id.to_string(),
                            reason: reason.to_string(),
                            timestamp: now_ms(),
                        },
                    )
                    .await;
                true
            }
            None => false,
        }
    }

    pub fn journal(&self) -> &Arc<Journal> {
        &self.journal
    }

    /// Give a session a name, or take it away with `None`.
    pub async fn rename(&self, session: &Session, name: Option<String>) {
        session.set_name(name);
        self.persist(session).await;
        self.journal.renamed(session);
        session.changed(What::Name);
    }

    /// Tear down local resources for every session on worker shutdown. Keeps
    /// the persisted records so [`restore`](Self::restore) can reconnect on
    /// the next boot; does not emit stopped events (observers are gone).
    pub async fn stop_all(&self) {
        let sessions: Vec<Arc<Session>> = {
            let mut map = self.map.lock().await;
            map.drain().map(|(_, s)| s).collect()
        };
        for session in sessions {
            session.shutdown().await;
        }
    }

    /// The bytes of a picture `computer::look` answered.
    pub async fn shown(&self, id: &str) -> Option<Arc<Shot>> {
        let map = self.map.lock().await;
        map.values().find_map(|session| session.shown(id))
    }

    /// Stop sessions idle longer than `idle_stop_ms` (0 disables).
    pub async fn sweep_idle(&self) {
        let idle_ms = self.config.load().idle_stop_ms;
        if idle_ms == 0 {
            return;
        }
        // A live screencast is somebody watching, so it counts as use: the
        // console viewport would otherwise have the desktop stopped under it
        // for the crime of not clicking anything. So does a run, and one that
        // waits for an answer.
        let stale: Vec<String> = {
            let map = self.map.lock().await;
            map.values()
                .filter(|s| s.idle_for(idle_ms) && !s.screencast_active() && !s.at_work())
                .map(|s| s.id.clone())
                .collect()
        };
        for id in stale {
            tracing::info!(session = %id, "stopping idle session");
            self.stop(&id, "idle").await;
        }
    }

    /// Reconnect sessions persisted on a previous run. Best-effort: a record
    /// whose driver no longer answers is dropped. Run once at boot.
    pub async fn restore(&self) {
        let records = match self.list_records().await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "restore: state::list failed; starting empty");
                return;
            }
        };
        if records.is_empty() {
            return;
        }
        let cfg = self.config.load_full();
        let mut restored = 0u64;
        for rec in records {
            if (self.map.lock().await.len() as u64) >= cfg.max_sessions {
                tracing::warn!("restore: cap reached; leaving remaining records for a later start");
                break;
            }
            match self.reconnect(&rec, &cfg).await {
                Ok(session) => {
                    self.advance_counter_past(&rec.session_id);
                    // Functions are live before restore finishes, so a session
                    // may already own this id. The live one wins: overwriting
                    // it would strand its driver with nobody left to stop it.
                    let mut map = self.map.lock().await;
                    if map.contains_key(&rec.session_id) {
                        drop(map);
                        tracing::warn!(session = %rec.session_id, "restore: id already live; dropping the reconnected desktop");
                        session.shutdown().await;
                        continue;
                    }
                    map.insert(rec.session_id.clone(), session);
                    drop(map);
                    self.frames.session_opened(&rec.session_id);
                    restored += 1;
                }
                Err(e) => {
                    tracing::warn!(session = %rec.session_id, endpoint = %rec.endpoint, error = %e, "restore: reconnect failed; dropping record");
                    self.forget(&rec.session_id).await;
                }
            }
        }
        if restored > 0 {
            tracing::info!(restored, "restored persisted computer sessions");
        }
    }

    async fn reconnect(
        &self,
        rec: &SessionRecord,
        cfg: &crate::config::WorkerConfig,
    ) -> Result<Arc<Session>, String> {
        let (driver, endpoint_used, place): (Arc<dyn Driver>, String, Place) =
            if rec.endpoint == "native" {
                (
                    native_driver(cfg, None)?,
                    "native".to_string(),
                    Place::Native,
                )
            } else if let Some(sid) = rec.endpoint.strip_prefix("sandbox:") {
                // Re-attach to a sandbox that outlived the restart; attach re-runs
                // the idempotent display bootstrap and fails if the VM is gone.
                let host = crate::driver::IiiSandboxHost::attach(
                    self.iii.clone(),
                    sid.to_string(),
                    rec.width,
                    rec.height,
                    cfg.screenshot_quality as u8,
                    cfg.command_timeout_ms,
                )
                .await?;
                let id = host.sandbox_id().to_string();
                (Arc::new(host), format!("sandbox:{id}"), Place::Sandbox(id))
            } else {
                let client = RemoteClient::connect(
                    &rec.endpoint,
                    cfg.connect_timeout_ms,
                    cfg.command_timeout_ms,
                    cfg.max_screenshot_dimension as u32,
                    cfg.screenshot_quality as u8,
                )
                .await?;
                let label = client.endpoint().to_string();
                let place = Place::Remote(client.address().clone());
                (Arc::new(client), label, place)
            };
        let screen = driver.screen_size().await?;
        let (desktop, semantic) = desktop_for(place)?;
        let session = Session::new(
            rec.session_id.clone(),
            endpoint_used,
            rec.os.clone(),
            screen,
            rec.created_ms,
            driver,
            self.config.clone(),
            self.frames.clone(),
            self.journal.clone(),
            desktop,
            semantic,
        );
        session.set_name(rec.name.clone());
        Ok(session)
    }

    /// Keep the id counter ahead of a restored `cN` so a new session never
    /// reuses a live id.
    fn advance_counter_past(&self, session_id: &str) {
        if let Some(n) = session_id
            .strip_prefix('c')
            .and_then(|n| n.parse::<u64>().ok())
        {
            let mut cur = self.counter.load(Ordering::Relaxed);
            while n > cur {
                match self.counter.compare_exchange_weak(
                    cur,
                    n,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(observed) => cur = observed,
                }
            }
        }
    }

    async fn persist(&self, session: &Session) {
        let payload = json!({ "scope": STATE_SCOPE, "key": session.id, "value": session.record() });
        if let Err(e) = side_write(&self.iii, "state::set", payload).await {
            tracing::warn!(session = %session.id, error = %e, "failed to persist session record; it may be lost on restart");
        }
    }

    async fn forget(&self, id: &str) {
        let payload = json!({ "scope": STATE_SCOPE, "key": id });
        if let Err(e) = side_write(&self.iii, "state::delete", payload).await {
            tracing::warn!(session = %id, error = %e, "failed to delete session record");
        }
    }

    async fn list_records(&self) -> Result<Vec<SessionRecord>, String> {
        let listed = self
            .iii
            .call(CallRequest {
                function_id: "state::list".to_string(),
                payload: json!({ "scope": STATE_SCOPE }),
                action: None,
                timeout_ms: Some(10_000),
            })
            .await
            .map_err(|e| e.to_string())?;
        let Value::Array(items) = listed else {
            tracing::warn!(
                scope = STATE_SCOPE,
                "state::list did not answer with an array; restoring nothing"
            );
            return Ok(Vec::new());
        };
        let mut records = Vec::with_capacity(items.len());
        for item in items {
            match serde_json::from_value::<SessionRecord>(item) {
                Ok(rec) => records.push(rec),
                Err(e) => {
                    tracing::warn!(scope = STATE_SCOPE, error = %e, "dropping unreadable session record")
                }
            }
        }
        Ok(records)
    }
}

/// Best-effort side-write onto the bus (state mutation). Returns the error
/// string for the caller to log (durability writes are logged at warn).
async fn side_write(iii: &IIIClient, function_id: &str, payload: Value) -> Result<(), String> {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(SIDE_WRITE_TIMEOUT_MS),
    })
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::FrameTarget;
    use crate::functions::frame::read_latest;
    use crate::test_support::FakeDesktop;
    use async_trait::async_trait;
    use std::sync::Weak;

    #[test]
    fn a_picture_from_before_a_tap_counts_only_where_a_look_is_slow() {
        assert_eq!(own_look(10_000, OWN_LOOK_MS), 10_000);
        assert_eq!(own_look(10_000, OWN_LOOK_MS + 1), 10_000 - FRESH_MS);
    }

    /// Records every notification its observers receive, per observer id.
    #[derive(Default)]
    struct Viewers(StdMutex<Vec<(String, Value)>>);

    /// One observer of `computer::on-frame-changed`, recording into
    /// [`Viewers`].
    struct Viewer {
        id: String,
        viewers: Arc<Viewers>,
    }

    #[async_trait]
    impl FrameTarget for Viewer {
        fn id(&self) -> &str {
            &self.id
        }

        async fn deliver(&self, payload: Value) -> Result<(), String> {
            self.viewers
                .0
                .lock()
                .unwrap()
                .push((self.id.clone(), payload));
            Ok(())
        }
    }

    impl Viewers {
        fn for_observer(&self, observer_id: &str) -> Vec<Value> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .filter(|(id, _)| id == observer_id)
                .map(|(_, p)| p.clone())
                .collect()
        }
    }

    fn session(id: &str, notifier: &Arc<FrameNotifier>) -> (Arc<Session>, Arc<FakeDesktop>) {
        crate::test_support::session_on(notifier, id, None)
    }

    /// What the added hook does for an observer `id` of `session_id`.
    fn observe(notifier: &FrameNotifier, viewers: &Arc<Viewers>, id: &str, session_id: &str) {
        notifier.session_opened(session_id);
        notifier
            .open(
                crate::frames::ON_FRAME_CHANGED_FN,
                session_id.to_string(),
                false,
                Arc::new(Viewer {
                    id: id.to_string(),
                    viewers: viewers.clone(),
                }),
            )
            .unwrap();
    }

    async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
        for _ in 0..400 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn frame_at(seq: u64) -> Arc<LatestFrame> {
        Arc::new(LatestFrame {
            data_b64: "x".repeat(100_000),
            mime: "image/jpeg".to_string(),
            width: 1280,
            height: 800,
            frame_seq: seq,
            bytes: 75_000,
            digest: seq,
            timestamp: seq as i64,
        })
    }

    /// The app tells the worker the picture by its number alone.
    #[tokio::test]
    async fn no_number_of_a_picture_comes_back_after_a_restart() {
        let notifier = FrameNotifier::detached();
        let (mut last, mut epochs) = (0, Vec::new());
        for _ in 0..2 {
            let (s, _) = session("c1", &notifier);
            s.acquire_screencast(None).await;
            for _ in 0..1_000 {
                if s.latest_frame().is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let first = s.latest_frame().expect("a picture").frame_seq;
            assert!(first > last && first > s.epoch as u64, "{first}, {last}");
            last = first;
            epochs.push(s.epoch);
            s.stop_screencast().await;
            tokio::time::sleep(Duration::from_millis(5)).await;
            // Nor by a clock that is set back meanwhile.
            crate::clock::step(-20_000);
        }
        assert!(epochs[1] > epochs[0]);
    }

    /// A clock that is set stops no computer somebody just used, and keeps none
    /// open.
    #[test]
    fn a_computer_is_idle_by_the_time_that_went_by() {
        for by in [-600_000, 1_200_000] {
            let (s, _) = session("c1", &FrameNotifier::detached());
            crate::clock::step(by);
            assert!(!s.idle_for(5_000), "opened just now, {by}");
            std::thread::sleep(Duration::from_millis(30));
            assert!(s.idle_for(10), "{by}");
            s.touch();
            assert!(!s.idle_for(5_000), "used just now, {by}");
            std::thread::sleep(Duration::from_millis(30));
            assert!(s.idle_for(10), "{by}");
        }
    }

    #[tokio::test]
    async fn only_the_latest_frame_is_kept() {
        let notifier = FrameNotifier::detached();
        let (s, _) = session("c1", &notifier);
        let mut previous: Option<Weak<LatestFrame>> = None;
        for seq in 1..=200 {
            let frame = frame_at(seq);
            let weak = Arc::downgrade(&frame);
            s.store_frame(frame);
            // Storing frame N released frame N-1: one resident frame per
            // session, no history.
            if let Some(prev) = previous.take() {
                assert!(prev.upgrade().is_none(), "frame {} still resident", seq - 1);
            }
            previous = Some(weak);
        }
        let out = read_latest(&s, None);
        assert_eq!(out.frame_seq, 200);
        assert_eq!(out.frame.as_deref().map(str::len), Some(100_000));
        assert_eq!(out.epoch, s.epoch);
        // A read with the current cursor carries no image.
        assert!(read_latest(&s, Some(200)).frame.is_none());
    }

    #[tokio::test]
    async fn viewer_reads_the_initial_frame_then_follows_updates_for_its_session_only() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (c1, _) = session("c1", &notifier);
        let (c2, _) = session("c2", &notifier);

        // A frame exists before anyone watches: only the initial read shows it.
        c1.start_screencast().await;
        wait_until("first c1 frame", || c1.latest_frame().is_some()).await;
        observe(&notifier, &viewers, "v1", "c1");
        observe(&notifier, &viewers, "v2", "c2");
        let initial = read_latest(&c1, None);
        assert!(initial.frame.is_some() && initial.frame_seq >= 1 && initial.active);

        // Then updates arrive as notifications, each followed by a read.
        c2.start_screencast().await;
        let after = initial.frame_seq;
        wait_until("c1 notifications", || {
            viewers
                .for_observer("v1")
                .iter()
                .any(|p| p["frame_seq"].as_u64().unwrap() > after + 2)
        })
        .await;
        let n = viewers.for_observer("v1").last().cloned().unwrap();
        assert_eq!(n["session_id"], "c1");
        assert_eq!(n["change"], "updated");
        assert_eq!(n["epoch"], c1.epoch);
        assert_eq!(n["bytes"], 64 * 1024 + 4);
        let fresh = read_latest(&c1, Some(after));
        assert!(fresh.frame.is_some());
        assert!(fresh.frame_seq >= n["frame_seq"].as_u64().unwrap());

        // Filter by session: v1 never hears c2, v2 never hears c1.
        wait_until("c2 notifications", || {
            !viewers.for_observer("v2").is_empty()
        })
        .await;
        assert!(
            viewers
                .for_observer("v1")
                .iter()
                .all(|p| p["session_id"] == "c1")
        );
        assert!(
            viewers
                .for_observer("v2")
                .iter()
                .all(|p| p["session_id"] == "c2")
        );
        // Within one viewer, revisions only move forward.
        let seqs: Vec<u64> = viewers
            .for_observer("v1")
            .iter()
            .map(|p| p["frame_seq"].as_u64().unwrap())
            .collect();
        assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");

        c1.shutdown().await;
        c2.shutdown().await;
    }

    #[tokio::test]
    async fn session_end_clears_the_frame_and_notifies_cleared() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (s, desktop) = session("c1", &notifier);
        observe(&notifier, &viewers, "v", "c1");
        s.start_screencast().await;
        wait_until("a frame", || s.latest_frame().is_some()).await;
        let resident = Arc::downgrade(&s.latest_frame().unwrap());

        s.shutdown().await; // what sessions::stop / idle stop / worker shutdown run
        assert!(!s.screencast_active());
        assert!(s.latest_frame().is_none());
        let out = read_latest(&s, None);
        assert!(out.frame.is_none() && !out.active && out.frame_seq == 0);
        wait_until("cleared notification", || {
            viewers
                .for_observer("v")
                .last()
                .is_some_and(|p| p["change"] == "cleared")
        })
        .await;
        // The frame buffer is gone once in-flight notifications drained.
        wait_until("frame released", || resident.upgrade().is_none()).await;

        // The pump is really dead: no capture and no notification after stop.
        let shots = desktop.shots.load(Ordering::SeqCst);
        let seen = viewers.for_observer("v").len();
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(desktop.shots.load(Ordering::SeqCst), shots);
        assert_eq!(viewers.for_observer("v").len(), seen);
        assert!(s.latest_frame().is_none());
    }

    #[tokio::test]
    async fn capture_failure_clears_the_frame() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (s, desktop) = session("c1", &notifier);
        observe(&notifier, &viewers, "v", "c1");
        s.start_screencast().await;
        wait_until("a frame", || s.latest_frame().is_some()).await;
        desktop.fail.store(true, Ordering::SeqCst);
        wait_until("pump stopped", || !s.screencast_active()).await;
        assert!(s.latest_frame().is_none());
        wait_until("cleared notification", || {
            viewers
                .for_observer("v")
                .last()
                .is_some_and(|p| p["change"] == "cleared")
        })
        .await;
        s.stop_screencast().await;
    }

    #[tokio::test]
    async fn a_still_screen_is_sent_once_until_it_changes() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (s, desktop) = session("c1", &notifier);
        observe(&notifier, &viewers, "v", "c1");
        desktop.still.store(true, Ordering::SeqCst);
        s.start_screencast().await;
        wait_until("a frame", || s.latest_frame().is_some()).await;
        // The pump keeps capturing, but the same screen is neither stored
        // again nor announced again.
        wait_until("repeat captures", || {
            desktop.shots.load(Ordering::SeqCst) >= 3
        })
        .await;
        let first = s.latest_frame().unwrap().frame_seq;
        tokio::time::sleep(Duration::from_millis(20)).await;
        let updates = |v: &Viewers| {
            v.for_observer("v")
                .iter()
                .filter(|p| p["change"] == "updated")
                .count()
        };
        assert_eq!(updates(&viewers), 1);

        // The desktop changes by itself (no act): the next capture sends it.
        desktop.still.store(false, Ordering::SeqCst);
        wait_until("the changed frame", || {
            s.latest_frame().is_some_and(|f| f.frame_seq > first)
        })
        .await;
        wait_until("its notification", || updates(&viewers) >= 2).await;
        s.shutdown().await;
    }

    #[tokio::test]
    async fn an_act_asks_the_screencast_for_a_frame() {
        let (s, _desktop) = session("c1", &FrameNotifier::detached());
        // Active with no pump running: the request stays here to be seen (a
        // pump's own tick would capture either way).
        s.screencast_active.store(true, Ordering::Relaxed);
        crate::functions::act::handle(
            &s,
            serde_json::from_value(serde_json::json!({
                "session_id": "c1", "action": "click", "x": 5, "y": 5
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        tokio::time::timeout(Duration::from_secs(1), s.capture_soon.notified())
            .await
            .expect("the act asked for a frame");
    }

    #[tokio::test]
    async fn asking_for_a_frame_without_a_screencast_does_nothing() {
        let notifier = FrameNotifier::detached();
        let (s, desktop) = session("c1", &notifier);
        s.frame_soon();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(desktop.shots.load(Ordering::SeqCst), 0);
        assert!(s.latest_frame().is_none());
    }

    #[tokio::test]
    async fn viewers_share_one_screencast_and_the_last_one_out_stops_it() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (s, _) = session("c1", &notifier);
        observe(&notifier, &viewers, "page", "c1");
        s.acquire_screencast(None).await; // the page
        s.acquire_screencast(None).await; // a corner preview in another window
        wait_until("a frame", || s.latest_frame().is_some()).await;
        s.release_screencast(None).await;
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(s.screencast_active(), "the page still watches");
        assert!(s.latest_frame().is_some());
        s.release_screencast(None).await;
        assert!(!s.screencast_active());
        assert!(s.latest_frame().is_none());
        // A stray leave never underflows into a stop of the next viewer.
        s.release_screencast(None).await;
        s.acquire_screencast(None).await;
        assert!(s.screencast_active());
        s.shutdown().await;
    }

    #[tokio::test]
    async fn a_leased_viewer_leaves_by_itself() {
        let (s, _) = session("c1", &FrameNotifier::detached());
        let phone = |ms| Some(("phone".to_string(), ms));
        // No frame observer: the lease alone keeps the screen going, past the
        // time an unwatched one stops.
        s.acquire_screencast(phone(700)).await;
        wait_until("a frame", || s.latest_frame().is_some()).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(s.screencast_active());
        s.acquire_screencast(phone(700)).await;
        tokio::time::sleep(Duration::from_millis(450)).await;
        assert!(s.screencast_active(), "it was renewed");
        wait_until("the lease ended", || !s.screencast_active()).await;
        assert!(s.latest_frame().is_none());

        // Renewing is not joining twice: one stop is enough.
        s.acquire_screencast(phone(5_000)).await;
        s.acquire_screencast(phone(5_000)).await;
        s.release_screencast(Some("another")).await;
        assert!(s.screencast_active());
        s.release_screencast(Some("phone")).await;
        assert!(!s.screencast_active());
    }

    #[tokio::test]
    async fn a_slow_drag_scrolls_as_far_as_a_fast_one() {
        let (s, _) = session("c1", &FrameNotifier::detached());
        let moved: i64 = (0..53).map(|_| s.notches(0.0, 4.0).1).sum();
        assert_eq!(moved, 4);
        assert_eq!(s.notches(0.0, 212.0), (0, 4));
        // Turning back starts from there, not from what was left over.
        assert_eq!(s.notches(0.0, 50.0), (0, 0));
        assert_eq!(s.notches(0.0, -53.0), (0, -1));
        // A clock that is set in the middle of it is no rest of the finger.
        for by in [-600_000, 1_200_000] {
            assert_eq!(s.notches(0.0, 30.0), (0, 0));
            crate::clock::step(by);
            assert_eq!(s.notches(0.0, 30.0), (0, 1), "{by}");
            assert_eq!(s.notches(0.0, -7.0), (0, 0));
            tokio::time::sleep(Duration::from_millis(WHEEL_REST_MS as u64 + 20)).await;
        }
    }

    /// A clock that is set makes no picture younger, and none older.
    #[tokio::test]
    async fn a_glance_is_as_old_as_the_time_that_went_by() {
        let (s, desktop, _) = crate::test_support::session_kept(Default::default(), None, None);
        let looks = || desktop.shots.load(Ordering::SeqCst);
        s.glance(0).await.unwrap();
        for by in [-600_000, 1_200_000] {
            let before = looks();
            crate::clock::step(by);
            tokio::time::sleep(Duration::from_millis(60)).await;
            s.glance(30).await.unwrap();
            assert_eq!(looks(), before + 1, "{by}");
            s.glance(10_000).await.unwrap();
            assert_eq!(looks(), before + 1, "{by}");
        }
    }

    #[tokio::test]
    async fn a_screencast_nobody_follows_stops_itself() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (s, _) = session("c1", &notifier);
        // A window joined, then closed: no frame observer, no stop.
        s.acquire_screencast(None).await;
        wait_until("pump stopped", || !s.screencast_active()).await;
        assert!(s.latest_frame().is_none());
        // Its count went with it: the next viewer's leave stops the pump.
        observe(&notifier, &viewers, "page", "c1");
        s.acquire_screencast(None).await;
        assert!(s.screencast_active());
        s.release_screencast(None).await;
        assert!(!s.screencast_active());
    }

    #[tokio::test]
    async fn stopping_without_a_frame_sends_nothing() {
        let viewers = Arc::new(Viewers::default());
        let notifier = FrameNotifier::detached();
        let (s, _) = session("c1", &notifier);
        observe(&notifier, &viewers, "v", "c1");
        s.stop_screencast().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(viewers.for_observer("v").is_empty());
    }

    #[tokio::test]
    async fn shutdown_closes_the_semantic_layer() {
        use crate::semantic::{Code, Query, Scope, SemanticSession, fake::FakeTree};
        let tree = Arc::new(FakeTree::new("App", 1));
        let notifier = FrameNotifier::detached();
        let (s, _) = crate::test_support::session_on(
            &notifier,
            "c9",
            Some(SemanticSession::new(tree.factory())),
        );
        let q = Query {
            scope: Scope::default(),
            selector: None,
            max_nodes: 256,
            max_depth: 6,
        };
        s.semantic
            .as_ref()
            .unwrap()
            .snapshot(q.clone(), true)
            .await
            .unwrap();
        s.shutdown().await;
        let err = s
            .semantic
            .as_ref()
            .unwrap()
            .snapshot(q, true)
            .await
            .unwrap_err();
        assert_eq!(err.code, Code::UnsupportedSession);
    }

    #[test]
    fn native_sessions_share_a_desktop_and_others_do_not() {
        let (a, _) = desktop_for(Place::Native).unwrap();
        let (b, _) = desktop_for(Place::Native).unwrap();
        let (c, semantic) = desktop_for(Place::Sandbox("5b1f".into())).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &c));
        assert!(semantic.is_none());
    }

    #[tokio::test]
    async fn stopping_a_session_never_waits_for_the_shared_desktop() {
        use crate::semantic::{SemanticSession, fake::FakeTree};
        let desktop = Arc::new(Desktop::default());
        let tree = Arc::new(FakeTree::new("App", 1));
        let (s1, _) = crate::test_support::session_sharing("c1", &desktop, None);
        let (s2, _) = crate::test_support::session_sharing(
            "c2",
            &desktop,
            Some(SemanticSession::new(tree.factory())),
        );
        let _held = s1.desktop.act_lock.lock().await;
        tokio::time::timeout(Duration::from_secs(1), s2.shutdown())
            .await
            .expect("shutdown waited for the shared act lock");
    }

    #[tokio::test]
    async fn a_glance_takes_a_picture_only_when_it_has_to() {
        for journal in [true, false] {
            let cfg = crate::config::WorkerConfig {
                journal,
                ..Default::default()
            };
            let (session, desktop, _) = crate::test_support::session_kept(cfg, None, None);
            let taken = || desktop.shots.load(Ordering::SeqCst);
            let first = session.glance(60_000).await.unwrap();
            assert_eq!((first.width, first.height, taken()), (1280, 800, 1));
            let again = session.glance(60_000).await.unwrap();
            // With the journal off no picture stays to be used again.
            assert_eq!(again.id == first.id, journal);
            assert!(session.shown(&first.id).is_some());

            let before = taken();
            session.act_ended();
            tokio::time::sleep(Duration::from_millis(2)).await;
            let after_an_act = session.glance(60_000).await.unwrap();
            assert_ne!(after_an_act.id, again.id);
            assert_eq!(taken(), before + 1);
            // Set back, the machine's clock makes no picture older than the act.
            crate::clock::step(-20_000);
            session.act_ended();
            tokio::time::sleep(Duration::from_millis(2)).await;
            let first_since = session.glance(60_000).await.unwrap();
            let used_again = session.glance(60_000).await.unwrap();
            assert_eq!(used_again.id == first_since.id, journal);

            for _ in 0..SHOWN {
                session.act_ended();
                tokio::time::sleep(Duration::from_millis(2)).await;
                session.glance(0).await.unwrap();
            }
            assert!(session.shown(&first.id).is_none(), "only the last few stay");

            desktop.fail.store(true, Ordering::SeqCst);
            session.act_ended();
            assert!(session.glance(60_000).await.is_err());
        }
    }

    #[tokio::test]
    async fn those_who_look_at_once_share_one_capture() {
        let (session, desktop, _) =
            crate::test_support::session_kept(crate::config::WorkerConfig::default(), None, None);
        let (a, b, c) = tokio::join!(
            session.glance(500),
            session.glance(500),
            session.glance(500)
        );
        assert_eq!(a.as_ref().unwrap().id, b.unwrap().id);
        assert_eq!(a.unwrap().id, c.unwrap().id);
        assert_eq!(desktop.shots.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn native_pins_this_machine_over_configured_defaults() {
        let cfg = crate::config::WorkerConfig {
            sandbox_image: "anthropic".into(),
            default_endpoint: "guest:7000".into(),
            ..Default::default()
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            target(None, None, false, &cfg),
            Ok((some("anthropic"), some("guest:7000"))),
            "a bare start takes the configured defaults"
        );
        assert_eq!(
            target(some(" cua "), some(" "), false, &cfg),
            Ok((some("cua"), some("guest:7000")))
        );
        assert_eq!(
            target(None, Some(String::new()), true, &cfg),
            Ok((None, None))
        );
        assert!(target(some("cua"), None, true, &cfg).is_err());
        assert!(target(None, some("guest:7000"), true, &cfg).is_err());
    }
}
