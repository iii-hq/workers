//! Live thumbnails: small pictures of many tabs at once, a picture a second
//! of each at most, and none while its page stands still
//! (`browser::screencast::start` with `preview: true`, `max_width` and
//! `every_ms`, read with `browser::frame`).
//!
//! Whoever looks at thumbnails does not watch their tabs: they sleep when
//! their time comes, and make room for others. A tab asleep stays asleep, and
//! shows its last picture, which outlives its page and the worker.
//!
//! Where a picture comes from, cheapest first:
//!
//! - a page that stands still, or changes now and then, has a small
//!   screencast: Chromium says by itself when something changed;
//! - a page that moves all the time has that screencast for one picture a
//!   turn. Left on, it draws the page over and over for pictures that nobody
//!   takes, however late they are acknowledged (four such pages: 112% of a
//!   core against 22%);
//! - Chromium gives a page one screencast. When somebody watches the tab, the
//!   thumbnail is made from theirs.
//! - a screencast that fell silent is not waited for: the page is captured now
//!   and then (`Silence`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::page as cdp_page;
use chromiumoxide::error::CdpError;
use chromiumoxide::listeners::EventStream;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::config::{BrowserEngine, SharedConfig, WorkerConfig, origin_policy_for};
use crate::functions::frame::ViewerLease;
use crate::pull::{Answer, Pulls};
use crate::session::{
    LatestFrame, Session, Sessions, Tab, frame_matches_metadata, jpeg_size, now_ms,
};

/// What a start that names only one of the two gets, and the bounds.
pub const DEFAULT_MAX_WIDTH: u32 = 340;
pub const MIN_MAX_WIDTH: u32 = 64;
pub const MAX_MAX_WIDTH: u32 = 1_024;
pub const DEFAULT_EVERY_MS: u64 = 1_000;
pub const MIN_EVERY_MS: u64 = 500;
pub const MAX_EVERY_MS: u64 = 60_000;

/// At this size 70 looks the same, and weighs a quarter more.
const QUALITY: i64 = 50;
/// So many pictures within one turn, and the page moves. As many as Chromium
/// sends without an answer: with fewer, the last of them is the page as it
/// is.
const MOVES: usize = 3;
/// So many turns without a picture, and the page rests.
const RESTS: u32 = 2;
/// How long a screencast that starts gets for its first picture, before the
/// page is captured instead.
const FIRST_PICTURE: Duration = Duration::from_millis(600);
const CAPTURE_LIMIT: Duration = Duration::from_millis(1_500);
/// A page whose screencast is silent is looked at this often at least, or once a
/// turn.
const LONGEST_LOOK: Duration = Duration::from_secs(60);
/// The time for a capture when a tab goes to sleep: another may be waiting for
/// its place.
const LAST_LIMIT: Duration = Duration::from_millis(700);
/// How long a tab that woke is shown as it slept while its page loads.
const LOAD_LIMIT: Duration = Duration::from_secs(3);

type Picture = cdp_page::EventScreencastFrame;

/// A picture, and the tab's address when it was taken: by the time it is given
/// the tab may be elsewhere, under another rule of the operator's.
struct Taken {
    picture: Picture,
    url: String,
}

/// Chromium numbers the screencasts of a page, one after another, and puts the
/// number on their pictures. Counted here as well, a picture of the small one
/// is known for one however late it comes. CDP calls `sessionId` a "Frame number",
/// but it is the screencast's: `PageHandler::StartScreencast` alone raises
/// `session_id_` (content/browser/devtools/protocol/page_handler.cc).
#[derive(Default)]
pub struct Casts {
    last: AtomicI64,
    /// The last small one's. None is 0.
    small: AtomicI64,
    /// How wide its pictures are at most.
    small_width: AtomicI64,
}

impl Casts {
    /// Start one, and return its number. Called with `cast` held.
    pub async fn start(
        &self,
        page: &Page,
        start: cdp_page::StartScreencastParams,
    ) -> Result<i64, CdpError> {
        let number = self.last.load(Ordering::Relaxed) + 1;
        page.execute(start).await?;
        self.last.fetch_max(number, Ordering::Relaxed);
        Ok(number)
    }

    /// Whether a picture is of the last small screencast. Every picture is asked
    /// about: one that Chromium started and gave an error for sets the count
    /// right.
    pub fn is_small(&self, number: i64) -> bool {
        self.last.fetch_max(number, Ordering::Relaxed);
        number > 0 && self.small.load(Ordering::Relaxed) == number
    }

    /// Whether a picture with the big screencast's number is of the small one
    /// before it: Chromium numbers a picture once it is encoded
    /// (`PageHandler::ScreencastFrameEncoded`), and the big one may have started
    /// since. It is no wider than those were, and the big one's pictures of this
    /// page, `asked` pixels wide, are.
    pub fn left_by_small(&self, width: u32, asked: f64) -> bool {
        let small = self.small_width.load(Ordering::Relaxed) + 1;
        i64::from(width) <= small && asked > (small + 1) as f64
    }
}

/// How far the small screencast is believed when it says nothing. Chromium can
/// go silent on one that a navigation's commit overtook (`revive_silent_cast`
/// is for the big one), and then no change of the page is told any more. One that
/// starts begins with a picture, so without that it may be silent.
#[derive(Debug, Default)]
struct Silence {
    /// Captures that stood in for its pictures, since it gave one or the page
    /// changed.
    captures: u32,
}

#[derive(Debug, PartialEq, Eq)]
enum Then {
    /// Start the screencast once more.
    StartAgain,
    /// Take the page for one that moves: a new screencast for each picture, and
    /// a capture where that gives none.
    EachTurn,
    /// Capture the page again after so many turns.
    Look(u32),
}

impl Silence {
    /// A capture stood in. `news`: the page changed since the last picture.
    fn captured(&mut self, news: bool) -> Then {
        self.captures += 1;
        match self.captures {
            1 => Then::StartAgain,
            _ if news => {
                self.captures = 1;
                Then::EachTurn
            }
            // 4 turns, 8, 16, 32 from then on.
            many => Then::Look(1 << many.min(5)),
        }
    }

    fn broken(&mut self) {
        self.captures = 0;
    }
}

/// What one viewer asks of its thumbnail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wish {
    /// Width in pixels at most.
    pub max_width: u32,
    /// Time between two pictures at least.
    pub every: Duration,
}

struct Looker {
    expires_at: Instant,
    wish: Wish,
}

/// One tab's thumbnail. It outlives the page.
#[derive(Default)]
struct Thumb {
    inner: Mutex<Inner>,
    pulls: Pulls,
    /// Those who look, or the page's big screencast, changed.
    changed: Notify,
    /// The page's screencast is the small one.
    casting: AtomicBool,
}

#[derive(Default)]
struct Inner {
    lookers: HashMap<String, Looker>,
    /// The newest picture.
    last: Option<LatestFrame>,
    /// Whether those who look were given it.
    shown: bool,
    /// The page is about to go: its last picture is taken, or being taken.
    leaves: bool,
}

/// The last picture of a tab, on the disk.
#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    url: String,
    /// The page's size in CSS pixels.
    width: f64,
    height: f64,
    timestamp: i64,
    frame: String,
}

impl Thumb {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What everybody who looks is content with: one picture serves all.
    fn wish(&self) -> Option<Wish> {
        self.lock()
            .lookers
            .values()
            .map(|looker| looker.wish)
            .reduce(|a, b| Wish {
                max_width: a.max_width.max(b.max_width),
                every: a.every.min(b.every),
            })
    }

    /// The page as it is now. False when that is what the last picture shows.
    fn give(&self, tab: &Tab, taken: Taken) -> bool {
        self.put(self.lock(), tab, taken)
    }

    /// The same from the painter, which may have held the picture for a while.
    /// Whoever clears or sweeps has the lock before this, and what they left is
    /// looked at here, or after it, and drops the picture.
    fn paint(&self, config: &SharedConfig, tab: &Tab, taken: Taken) -> bool {
        let mut inner = self.lock();
        // The last picture of a page is not its painter's to change.
        if inner.leaves {
            return false;
        }
        // The page of now is drawn anew.
        if is_refused(config, tab, &taken.url) {
            inner.shown = false;
            return false;
        }
        self.put(inner, tab, taken)
    }

    /// Kept and handed over under one lock, so that no clearing comes between.
    fn put(&self, mut inner: MutexGuard<'_, Inner>, tab: &Tab, taken: Taken) -> bool {
        let shown = std::mem::replace(&mut inner.shown, true);
        let size = |picture: &Picture| {
            let page = &picture.metadata;
            (page.device_width, page.device_height)
        };
        // A blank page looks the same at another size.
        let same = inner.last.as_mut().filter(|last| {
            last.frame.data == taken.picture.data && size(&last.frame) == size(&taken.picture)
        });
        let news = same.is_none();
        if let Some(last) = same.filter(|_| shown) {
            last.url = taken.url;
            return false;
        }
        let picture = number(tab, taken, now_ms());
        self.pulls.offer(&picture);
        inner.last = Some(picture);
        news
    }
}

/// A picture as `Pulls` takes them, the next of its tab.
fn number(tab: &Tab, taken: Taken, timestamp: i64) -> LatestFrame {
    let Taken { picture, url } = taken;
    let across = STANDARD
        .decode(AsRef::<str>::as_ref(&picture.data))
        .ok()
        .and_then(|jpeg| jpeg_size(&jpeg));
    let density = across.map_or(1.0, |(width, _)| {
        f64::from(width) / picture.metadata.device_width.max(1.0)
    });
    LatestFrame {
        frame: Arc::new(picture),
        seq: tab.next_frame_seq(),
        timestamp,
        density,
        url,
    }
}

/// Whether the picture of a page may outlast it. An operator who keeps the
/// browser off a site, or lets nothing of it reach the disk, finds no picture
/// of it there either.
fn may_keep(config: &WorkerConfig, url: &str) -> bool {
    let policy = origin_policy_for(config, url);
    policy.access && policy.downloads
}

/// The thumbnails of all tabs.
pub struct Previews {
    /// The last picture of each tab that outlives its page, a file each.
    dir: PathBuf,
    /// Held while the last pictures are written, read or deleted. Counts how
    /// often a person cleared them: one that was taken before is not kept after.
    /// Locked before `tabs` and a thumbnail, never with the worker's tabs held.
    files: Mutex<u64>,
    tabs: Mutex<HashMap<String, Arc<Thumb>>>,
}

impl Previews {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("previews"),
            files: Mutex::default(),
            tabs: Mutex::default(),
        }
    }

    fn files(&self) -> MutexGuard<'_, u64> {
        self.files.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How often a person cleared the pictures.
    pub fn cleared(&self) -> u64 {
        *self.files()
    }

    fn thumb(&self, id: &str) -> Arc<Thumb> {
        let mut tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
        tabs.entry(id.to_string()).or_default().clone()
    }

    fn known(&self, id: &str) -> Option<Arc<Thumb>> {
        let tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
        tabs.get(id).cloned()
    }

    fn all(&self) -> Vec<Arc<Thumb>> {
        let tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
        tabs.values().cloned().collect()
    }

    /// Whether this viewer looks at the tab's thumbnail.
    pub fn looks(&self, id: &str, viewer_id: &str) -> bool {
        self.known(id)
            .is_some_and(|thumb| thumb.lock().lookers.contains_key(viewer_id))
    }

    /// A viewer looks, or goes on looking. `live`: the tab's page is open.
    pub fn join(
        &self,
        config: &WorkerConfig,
        tab: &Tab,
        live: bool,
        lease: &ViewerLease,
        wish: Wish,
    ) {
        let thumb = self.thumb(&tab.id);
        let joined = {
            let mut inner = thumb.lock();
            if inner.lookers.is_empty() && live {
                // The page went on unseen since the last one looked.
                inner.shown = false;
                thumb.pulls.forget();
            }
            let looker = Looker {
                expires_at: Instant::now() + Duration::from_millis(lease.lease_ms),
                wish,
            };
            let before = inner.lookers.insert(lease.viewer_id.clone(), looker);
            // One that stops meanwhile is out of both.
            if before.is_none() {
                thumb.pulls.join(&lease.viewer_id);
            }
            if before.as_ref().is_none_or(|before| before.wish != wish) {
                thumb.changed.notify_one();
            }
            before.is_none()
        };
        if !live {
            let _files = self.files();
            self.show_last(config, tab, &thumb);
        }
        if joined {
            tracing::debug!(session_id = %tab.id, viewer_id = %lease.viewer_id, "a viewer looks at the thumbnail");
        }
    }

    /// A profile closed to agents. Each viewer starts again under the new rule.
    pub(crate) fn leave_all(&self, id: &str) {
        if let Some(thumb) = self.known(id) {
            let mut inner = thumb.lock();
            for (id, _) in inner.lookers.drain() {
                thumb.pulls.leave(&id);
            }
            thumb.changed.notify_one();
        }
    }

    /// A viewer stopped looking, if it did look.
    pub fn leave(&self, id: &str, viewer_id: &str) {
        let Some(thumb) = self.known(id) else {
            return;
        };
        let mut inner = thumb.lock();
        if inner.lookers.remove(viewer_id).is_some() {
            thumb.pulls.leave(viewer_id);
            thumb.changed.notify_one();
        }
    }

    /// Drop those whose lease lapsed, and hand again what was lost.
    pub fn reap(&self, tabs: &[Arc<Tab>]) {
        // A window whose page closed before it was a tab leaves one behind.
        self.tabs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|id, thumb| {
                Arc::strong_count(thumb) > 1 || tabs.iter().any(|tab| tab.id == *id)
            });
        let now = Instant::now();
        for thumb in self.all() {
            thumb.pulls.resend_lost();
            let mut inner = thumb.lock();
            let lapsed: Vec<String> = inner
                .lookers
                .iter()
                .filter(|(_, looker)| looker.expires_at <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for viewer_id in lapsed {
                inner.lookers.remove(&viewer_id);
                thumb.pulls.leave(&viewer_id);
                thumb.changed.notify_one();
            }
        }
    }

    /// The next picture for a viewer (`Pulls::pull`).
    pub async fn pull(
        &self,
        tab: &Tab,
        viewer_id: &str,
        since: Option<u64>,
        wait: Duration,
    ) -> Answer {
        let thumb = self.thumb(&tab.id);
        thumb
            .pulls
            .pull(viewer_id, since, tab.latest_frame_seq(), wait)
            .await
    }

    /// The page's size in CSS pixels, as the last picture has it.
    pub fn size(&self, id: &str) -> Option<(u32, u32)> {
        let thumb = self.known(id)?;
        let inner = thumb.lock();
        let picture = inner.last.as_ref()?;
        Some((picture.width(), picture.height()))
    }

    /// The tab's big screencast began or ended.
    pub fn cast_changed(&self, id: &str) {
        if let Some(thumb) = self.known(id) {
            thumb.changed.notify_one();
        }
    }

    /// Whether the page's screencast is the small one, whose pictures are for
    /// nobody else.
    pub fn casting(&self, id: &str) -> bool {
        self.known(id)
            .is_some_and(|thumb| thumb.casting.load(Ordering::Relaxed))
    }

    /// The big screencast is about to start, in the place of the small one.
    /// Called with `cast` held.
    pub async fn give_way(&self, session: &Session) {
        let Some(thumb) = self.known(&session.id) else {
            return;
        };
        if thumb.casting.swap(false, Ordering::Relaxed) {
            // A running screencast only takes another size after a stop.
            let stop = cdp_page::StopScreencastParams::default();
            let _ = session.page.execute(stop).await;
        }
        thumb.changed.notify_one();
    }

    /// The tab's page is about to go: its painter changes nothing from here on.
    /// Told while the page is still live: a clearing puts the live ones to sleep,
    /// and waits for no other.
    pub fn page_goes(&self, id: &str) {
        if let Some(thumb) = self.known(id) {
            thumb.lock().leaves = true;
        }
    }

    /// The tab goes to sleep: take its last picture while there is a page,
    /// show it, and keep it. `cleared` is from before its page was looked up.
    pub async fn keep(&self, sessions: &Sessions, session: &Session, cleared: u64) {
        // What does not sleep closes, and its picture with it. A page that is
        // still loading is not what the tab showed.
        if !session.tab.persists() || *session.restoring.borrow() {
            return;
        }
        let thumb = self.thumb(&session.id);
        let width = thumb.wish().map_or(DEFAULT_MAX_WIDTH, |w| w.max_width);
        let taking = async {
            let big = session.newest_frame();
            // One of the page before is not what the tab shows.
            match big.filter(|big| session.screencast_on() && big.url == session.tab.url()) {
                Some(big) => shrink_apart(big, width).await,
                None => capture(session, width, false).await,
            }
        };
        thumb.lock().leaves = true;
        self.keep_taken(&sessions.config, &session.tab, &thumb, cleared, taking)
            .await;
        self.drop_if_closed(sessions, &session.tab);
    }

    /// Take the last picture of a tab that sleeps now, show it and keep it,
    /// unless a rule comes meanwhile, or the page goes elsewhere. None is left
    /// when the pictures were cleared since they were `cleared` times.
    async fn keep_taken(
        &self,
        config: &SharedConfig,
        tab: &Tab,
        thumb: &Thumb,
        cleared: u64,
        taking: impl Future<Output = Option<Taken>>,
    ) {
        let taken = tokio::time::timeout(LAST_LIMIT, taking).await;
        let files = self.files();
        if *files != cleared {
            // Nor one that its painter still had.
            return self.drop_picture(&tab.id, thumb);
        }
        // Told again, now that it sleeps.
        thumb.lock().shown = false;
        let config = config.load();
        let taken = taken
            .ok()
            .flatten()
            .filter(|taken| taken.url == tab.url() && may_keep(&config, &taken.url));
        match taken {
            Some(taken) => {
                thumb.give(tab, taken);
            }
            None => {
                tracing::debug!(session_id = %tab.id, "no last picture of the tab");
                self.show_last(&config, tab, thumb);
            }
        }
        self.write_last(&config, tab, thumb);
    }

    /// Write the newest picture of a tab whose page is gone.
    pub fn keep_last(&self, sessions: &Sessions, tab: &Tab) {
        let Some(thumb) = self.known(&tab.id).filter(|_| tab.persists()) else {
            return;
        };
        {
            let _files = self.files();
            self.write_last(&sessions.config.load(), tab, &thumb);
        }
        self.drop_if_closed(sessions, tab);
    }

    /// Closed meanwhile: whoever closed it found no file yet.
    fn drop_if_closed(&self, sessions: &Sessions, tab: &Tab) {
        if sessions.tab(&tab.id).is_none() {
            let _ = std::fs::remove_file(self.path(&tab.id));
        }
    }

    /// Called with `files` held, as all that follows.
    fn write_last(&self, config: &WorkerConfig, tab: &Tab, thumb: &Thumb) {
        if !may_keep(config, &tab.url()) {
            return self.drop_picture(&tab.id, thumb);
        }
        let last = thumb.lock().last.clone();
        // One of another page would lie about this one.
        let Some(last) = last.filter(|last| last.url == tab.url()) else {
            return self.drop_picture(&tab.id, thumb);
        };
        let frame = &last.frame;
        let stored = Stored {
            profile: tab.profile.clone(),
            width: frame.metadata.device_width,
            height: frame.metadata.device_height,
            timestamp: last.timestamp,
            frame: String::from(frame.data.clone()),
            url: last.url,
        };
        if let Err(error) = self.write(&tab.id, &stored) {
            tracing::warn!(session_id = %tab.id, %error, "keeping the tab's last picture failed");
        }
    }

    /// The tab is closed for good.
    pub fn forget(&self, id: &str) {
        let thumb = self
            .tabs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
        if let Some(thumb) = thumb {
            thumb.pulls.close();
        }
        let _ = std::fs::remove_file(self.path(id));
    }

    pub(crate) fn clear_tabs(&self, tabs: &[Arc<Tab>]) -> std::io::Result<()> {
        let mut files = self.files();
        *files += 1;
        for tab in tabs {
            if let Some(thumb) = self.known(&tab.id) {
                Self::drop_shown(&thumb);
            }
            match std::fs::remove_file(self.path(&tab.id)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// The person cleared what the browser knows: no tab has a picture, and
    /// none gets one that was taken before.
    pub fn clear(&self) -> std::io::Result<()> {
        let mut files = self.files();
        *files += 1;
        for thumb in self.all() {
            Self::drop_shown(&thumb);
        }
        match std::fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Delete the pictures of tabs that are no more, and those an operator's
    /// rule does not let stay: at the start, and when the rules change. Each is
    /// judged by the page it shows, where the tab may not be any more.
    pub fn sweep(&self, config: &WorkerConfig, tabs: &[Arc<Tab>]) {
        let _files = self.files();
        for thumb in tabs.iter().filter_map(|tab| self.known(&tab.id)) {
            let last = thumb.lock().last.as_ref().map(|last| last.url.clone());
            if last.is_some_and(|url| !may_keep(config, &url)) {
                Self::drop_shown(&thumb);
                // A page that is open is drawn anew.
                thumb.changed.notify_one();
            }
        }
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for path in files.flatten().map(|file| file.path()) {
            let known = tabs.iter().any(|tab| path == self.path(&tab.id));
            if !known || read(&path).is_none_or(|stored| !may_keep(config, &stored.url)) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    fn drop_picture(&self, id: &str, thumb: &Thumb) {
        Self::drop_shown(thumb);
        let _ = std::fs::remove_file(self.path(id));
    }

    fn drop_shown(thumb: &Thumb) {
        let mut inner = thumb.lock();
        inner.last = None;
        inner.shown = false;
        thumb.pulls.forget();
    }

    /// A sleeping tab's last picture, for those who began to look since.
    fn show_last(&self, config: &WorkerConfig, tab: &Tab, thumb: &Thumb) {
        let mut inner = thumb.lock();
        if inner.shown || !may_keep(config, &tab.url()) {
            return;
        }
        let picture = match inner.last.take() {
            Some(last) if last.url == tab.url() => LatestFrame {
                seq: tab.next_frame_seq(),
                ..last
            },
            _ => {
                let stored = read(&self.path(&tab.id));
                let here = |s: &Stored| s.profile == tab.profile && s.url == tab.url();
                let Some(stored) = stored.filter(here) else {
                    return;
                };
                let taken = Taken {
                    picture: picture_of(stored.frame, stored.width, stored.height),
                    url: stored.url,
                };
                number(tab, taken, stored.timestamp)
            }
        };
        inner.shown = true;
        thumb.pulls.offer(&picture);
        inner.last = Some(picture);
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn write(&self, id: &str, stored: &Stored) -> std::io::Result<()> {
        let mut dir = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.recursive(true).create(&self.dir)?;
        let path = self.path(id);
        let part = path.with_extension("part");
        crate::profile::write_private(&part, &serde_json::to_vec(stored)?)?;
        std::fs::rename(&part, &path)
    }
}

fn read(path: &Path) -> Option<Stored> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn picture_of(jpeg: String, width: f64, height: f64) -> Picture {
    Picture {
        data: jpeg.into(),
        metadata: cdp_page::ScreencastFrameMetadata {
            offset_top: 0.0,
            page_scale_factor: 1.0,
            device_width: width,
            device_height: height,
            scroll_offset_x: 0.0,
            scroll_offset_y: 0.0,
            timestamp: None,
        },
        session_id: 0,
    }
}

/// The same picture, `width` pixels wide at most.
fn shrink(big: &Picture, width: u32) -> Option<Picture> {
    let data: &str = big.data.as_ref();
    let jpeg = STANDARD.decode(data).ok()?;
    let metadata = &big.metadata;
    let as_it_is = |data| picture_of(data, metadata.device_width, metadata.device_height);
    if jpeg_size(&jpeg)?.0 <= width {
        return Some(as_it_is(data.to_string()));
    }
    let picture = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .thumbnail(width, u32::MAX);
    let mut small = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut small, QUALITY as u8)
        .encode_image(&picture)
        .ok()?;
    Some(as_it_is(STANDARD.encode(small)))
}

/// Whether a picture is of an address that the tab left, and a rule denies.
fn is_refused(config: &SharedConfig, tab: &Tab, url: &str) -> bool {
    url != tab.url() && !may_keep(&config.load(), url)
}

async fn shrink_apart(big: LatestFrame, width: u32) -> Option<Taken> {
    let small = tokio::task::spawn_blocking(move || shrink(&big.frame, width));
    let picture = small.await.ok()??;
    Some(Taken {
        picture,
        url: big.url,
    })
}

/// A picture of the page now, without a screencast. With `beside_the_big_one`
/// at the scale that the browser paints at, and made smaller after. A capture at
/// another scale makes Chromium keep the page's next change to itself, if it comes
/// at once, and whoever watches would go on with the page as it was.
async fn capture(session: &Session, width: u32, beside_the_big_one: bool) -> Option<Taken> {
    let (across, _) = session.viewport();
    let densest = session
        .shared_browser()
        .map_or(1.0, |shared| shared.frame_density);
    let density = if beside_the_big_one {
        densest
    } else {
        (f64::from(width) / f64::from(across.max(1))).min(densest)
    };
    let captured = {
        // As in `expect_fresh_frame`: no resize in between.
        let _emulation = session.emulation.lock().await;
        session.capture_frame(QUALITY, density).await
    };
    let (picture, url) = captured
        .inspect_err(|error| tracing::debug!(session_id = %session.id, %error, "no thumbnail"))
        .ok()?;
    // Of which of the two pages is it?
    if session.tab.url() != url {
        return None;
    }
    // A browser the worker did not launch captures at its own density.
    let small = tokio::task::spawn_blocking(move || shrink(&picture, width));
    let picture = small.await.ok()??;
    Some(Taken { picture, url })
}

/// Whether a picture is whole and of the page as it lays out now. Right after
/// a start, a resize or a screenshot Chromium can send one of another size.
fn shows_the_page(session: &Session, picture: &Picture, width: u32) -> bool {
    let data: &str = picture.data.as_ref();
    let size = (
        picture.metadata.device_width as u32,
        picture.metadata.device_height as u32,
    );
    (session.tab.attached || size == session.viewport())
        && STANDARD.decode(data).is_ok_and(|jpeg| {
            frame_matches_metadata(picture, &jpeg)
                && jpeg_size(&jpeg).is_some_and(|(across, _)| across <= width + 1)
        })
}

impl Sessions {
    /// Draw a page's thumbnail for as long as the page is open and somebody
    /// looks.
    pub(crate) async fn draw_previews(self: Arc<Self>, session: Arc<Session>) {
        let thumb = self.previews.thumb(&session.id);
        // From the page before, if it went without a word.
        thumb.casting.store(false, Ordering::Relaxed);
        {
            let mut inner = thumb.lock();
            inner.leaves = false;
            // Told again, now that it is awake.
            inner.shown = false;
        }
        let painter = Painter {
            config: self.config.clone(),
            big: session.frames.subscribe(),
            session,
            thumb,
            casts: None,
            running: None,
            first_by: None,
            silence: Silence::default(),
            number: None,
            waiting: None,
            unanswered: Vec::new(),
            ended: None,
            looked_at: None,
            failures: 0,
            fresh: false,
            unsure: false,
            heard_at: Instant::now(),
            followed: Followed::default(),
            moving: false,
        };
        painter.run().await;
    }
}

/// The big screencast's last picture that a small one was made of, or in the place
/// of, and how wide that is.
#[derive(Default)]
struct Followed {
    seq: u64,
    width: u32,
}

impl Followed {
    fn owes(&self, seq: u64, width: u32) -> bool {
        seq != self.seq || width > self.width
    }

    /// One that gave no picture is still owed: nothing else may come of a page
    /// that stands still.
    fn tried(&mut self, seq: u64, width: u32, gave: bool) {
        if gave {
            *self = Self { seq, width };
        }
    }
}

struct Painter {
    config: SharedConfig,
    session: Arc<Session>,
    thumb: Arc<Thumb>,
    /// The small screencast's pictures. Heard only while it runs: they wait
    /// here, and somebody else's big ones would pile up.
    casts: Option<EventStream<Picture>>,
    big: tokio::sync::watch::Receiver<Option<LatestFrame>>,
    /// The width the small screencast runs at.
    running: Option<u32>,
    /// When to capture the page, if it says nothing until then: it just began,
    /// and owes its first picture, or it is not believed.
    first_by: Option<Instant>,
    silence: Silence,
    /// Its number, where the engine counts as Chromium does.
    number: Option<i64>,
    /// It began, and gave no picture yet: that is `first_by`'s to see to.
    fresh: bool,
    /// Chromium may have kept the last change to itself: it now and then loses
    /// one that comes right after a start, or with others on a busy machine.
    /// Started again once the page rests, it begins with the page as it is.
    unsure: bool,
    /// When it began, or gave its last picture.
    heard_at: Instant,
    /// A picture whose turn has not come, and when it came itself.
    waiting: Option<(Instant, Taken)>,
    /// Pictures Chromium has no answer to: the numbers of their screencast.
    unanswered: Vec<i64>,
    /// The number of the last screencast that ended: a picture of it that
    /// comes late is an old one.
    ended: Option<i64>,
    looked_at: Option<Instant>,
    failures: u32,
    followed: Followed,
    moving: bool,
}

impl Painter {
    async fn run(mut self) {
        let opened = Instant::now();
        loop {
            let Some(wish) = self.thumb.wish() else {
                self.stop().await;
                self.thumb.changed.notified().await;
                continue;
            };
            if self.session.resting().await {
                self.stop().await;
                self.thumb.changed.notified().await;
            } else if *self.session.restoring.borrow() && opened.elapsed() < LOAD_LIMIT {
                tokio::time::sleep(Duration::from_millis(100)).await;
            } else if self.session.screencast_on() {
                self.follow_the_big_one(wish).await;
            } else if self.moving {
                self.once_a_turn(wish).await;
            } else {
                self.as_it_changes(wish).await;
            }
        }
    }

    /// When the next picture may go out. Later and later while the page gives
    /// none.
    fn due(&self, wish: Wish) -> Instant {
        let turn = wish.every * (1 << self.failures.min(4));
        self.looked_at
            .map_or_else(Instant::now, |looked| looked + turn)
    }

    /// True when the page changed since the last one.
    fn give(&mut self, taken: Option<Taken>) -> bool {
        self.looked_at = Some(Instant::now());
        self.failures = match taken {
            Some(_) => 0,
            None => self.failures + 1,
        };
        let tab = &self.session.tab;
        taken.is_some_and(|taken| self.thumb.paint(&self.config, tab, taken))
    }

    /// Somebody began to look, and has no picture: on a page that stands still
    /// none comes by itself.
    fn owes(&self) -> bool {
        !self.thumb.lock().shown
    }

    /// A page that changes once a turn would be shown as late as its first
    /// picture was, for good: after one that `waited`, the next may come a
    /// little sooner.
    fn catch_up(&mut self, waited: Duration, wish: Wish) {
        let sooner = waited.min(wish.every / 4);
        self.looked_at = self.looked_at.map(|looked| looked - sooner);
    }

    async fn follow_the_big_one(&mut self, wish: Wish) {
        self.settle();
        self.moving = false;
        let newest = self.session.newest_frame();
        let owes = |seq| self.owes() || self.followed.owes(seq, wish.max_width);
        if !newest.is_some_and(|big| owes(big.seq)) {
            tokio::select! {
                more = self.big.changed() => if more.is_err() {
                    std::future::pending::<()>().await;
                },
                _ = self.thumb.changed.notified() => {}
            }
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(self.due(wish)) => {}
            _ = self.thumb.changed.notified() => return,
        }
        // The newest of now, not of before the wait.
        if let Some(big) = self.session.newest_frame() {
            let (seq, width) = (big.seq, wish.max_width);
            // A page that takes another address and stands still gives no picture
            // of it by itself.
            if is_refused(&self.config, &self.session.tab, &big.url) {
                let picture = self.capture(wish, true).await;
                self.followed.tried(seq, width, picture.is_some());
                self.give(picture);
                return;
            }
            let waited = now_ms().saturating_sub(big.timestamp).max(0) as u64;
            let small = shrink_apart(big, width).await;
            self.followed.tried(seq, width, small.is_some());
            self.give(small);
            self.catch_up(Duration::from_millis(waited), wish);
        }
    }

    async fn as_it_changes(&mut self, wish: Wish) {
        let owes = !self.fresh && self.waiting.is_none() && self.owes();
        let runs = self.running == Some(wish.max_width);
        if !runs || owes || !self.thumb.casting.load(Ordering::Relaxed) {
            if self.failures > 0 {
                tokio::select! {
                    _ = tokio::time::sleep_until(self.due(wish)) => {}
                    _ = self.thumb.changed.notified() => return,
                }
            }
            if !self.start(wish.max_width).await {
                // Without a screencast nothing tells of a change: look each
                // turn.
                self.moving = true;
                return;
            }
            self.unsure = true;
        }
        let due = self.due(wish);
        let first_by = self.first_by.unwrap_or(due);
        let rests = self.unsure && self.waiting.is_none() && self.first_by.is_none();
        tokio::select! {
            Some(picture) = heard(&mut self.casts) => self.took(picture),
            _ = tokio::time::sleep_until(self.heard_at + wish.every * RESTS), if rests => {
                self.moving = !self.start(wish.max_width).await;
                self.unsure = false;
                return;
            }
            _ = tokio::time::sleep_until(due), if self.waiting.is_some() => {}
            _ = tokio::time::sleep_until(first_by), if self.first_by.is_some() => {
                return self.stand_in(wish).await;
            }
            _ = self.thumb.changed.notified() => return,
        }
        if self.unanswered.len() >= MOVES {
            self.moving = true;
            self.stop().await;
        } else if Instant::now() >= due
            && let Some((came, taken)) = self.waiting.take()
        {
            let waited = came.elapsed();
            self.unsure |= self.give(Some(taken));
            self.catch_up(waited, wish);
            self.answer().await;
        }
    }

    /// The screencast owes a picture: capture the page instead.
    async fn stand_in(&mut self, wish: Wish) {
        let picture = self.capture(wish, false).await;
        let news = self.give(picture);
        let looked = self.looked_at.unwrap_or_else(Instant::now);
        self.first_by = Some(self.due(wish));
        if self.failures > 0 {
            return;
        }
        match self.silence.captured(news) {
            Then::StartAgain => {
                tracing::debug!(session_id = %self.session.id, "the small screencast is silent; starting it again");
                // Not started: the next turn sees why.
                if self.start(wish.max_width).await {
                    self.first_by = self.first_by.max(Some(self.due(wish)));
                }
            }
            Then::EachTurn => {
                self.moving = true;
                self.stop().await;
            }
            Then::Look(turns) => {
                let after = (wish.every * turns).min(wish.every.max(LONGEST_LOOK));
                self.first_by = Some(looked + after);
                self.fresh = false;
            }
        }
    }

    /// One picture, with the screencast on for no longer than it takes.
    async fn once_a_turn(&mut self, wish: Wish) {
        tokio::select! {
            _ = tokio::time::sleep_until(self.due(wish)) => {}
            _ = self.thumb.changed.notified() => return,
        }
        let started = self.start(wish.max_width).await;
        if started {
            let by = Instant::now() + FIRST_PICTURE;
            while self.waiting.is_none() && self.thumb.casting.load(Ordering::Relaxed) {
                match tokio::time::timeout_at(by, heard(&mut self.casts)).await {
                    Ok(Some(picture)) => self.took(picture),
                    _ => break,
                }
            }
        }
        let mut picture = self.waiting.take().map(|(_, taken)| taken);
        self.stop().await;
        if self.session.screencast_on() {
            return;
        }
        if picture.is_none() {
            picture = self.capture(wish, false).await;
        }
        // The same picture twice: it rests.
        self.moving = self.give(picture) || !started;
    }

    async fn capture(&self, wish: Wish, beside_the_big_one: bool) -> Option<Taken> {
        let taking = capture(&self.session, wish.max_width, beside_the_big_one);
        tokio::time::timeout(CAPTURE_LIMIT, taking).await.ok()?
    }

    /// A picture of the small screencast.
    fn took(&mut self, picture: Arc<Picture>) {
        if !self.thumb.casting.load(Ordering::Relaxed) || self.ended == Some(picture.session_id) {
            return;
        }
        self.unanswered.push(picture.session_id);
        let width = self.running.unwrap_or(0);
        if shows_the_page(&self.session, &picture, width) {
            self.first_by = None;
            self.fresh = false;
            self.heard_at = Instant::now();
            self.silence.broken();
            let taken = Taken {
                picture: (*picture).clone(),
                url: self.session.tab.url_of(&picture),
            };
            self.waiting = Some((Instant::now(), taken));
        }
    }

    /// Chromium goes on once it knows that its pictures arrived.
    async fn answer(&mut self) {
        for number in self.unanswered.drain(..) {
            let ack = cdp_page::ScreencastFrameAckParams::new(number);
            let _ = self.session.page.execute(ack).await;
        }
    }

    /// False when Chromium starts none, or somebody began to watch.
    async fn start(&mut self, width: u32) -> bool {
        self.stop().await;
        let _cast = self.session.cast.lock().await;
        if self.session.screencast_on() {
            return false;
        }
        let start = cdp_page::StartScreencastParams::builder()
            .format(cdp_page::StartScreencastFormat::Jpeg)
            .quality(QUALITY)
            .max_width(i64::from(width))
            .every_nth_frame(1)
            .build();
        // Before the start: its first picture can overtake the answer.
        self.casts = self.session.page.event_listener().await.ok();
        self.thumb.casting.store(true, Ordering::Relaxed);
        let casts = &self.session.casts;
        match casts.start(&self.session.page, start).await {
            // Another engine may have one number for all.
            Ok(number) if self.session.engine() == BrowserEngine::Chromium => {
                casts.small.store(number, Ordering::Relaxed);
                casts.small_width.store(i64::from(width), Ordering::Relaxed);
                self.number = Some(number);
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(session_id = %self.session.id, %error, "no small screencast");
                self.thumb.casting.store(false, Ordering::Relaxed);
                return false;
            }
        }
        self.running = Some(width);
        self.fresh = true;
        self.heard_at = Instant::now();
        self.first_by = Some(Instant::now() + FIRST_PICTURE);
        true
    }

    async fn stop(&mut self) {
        {
            let _cast = self.session.cast.lock().await;
            if self.thumb.casting.swap(false, Ordering::Relaxed) {
                let stop = cdp_page::StopScreencastParams::default();
                let _ = self.session.page.execute(stop).await;
            }
        }
        self.settle();
    }

    /// The small screencast is over.
    fn settle(&mut self) {
        self.casts = None;
        self.ended = self.number.take().or(self.ended);
        self.unanswered.clear();
        self.running = None;
        self.fresh = false;
        self.first_by = None;
        self.waiting = None;
    }
}

async fn heard(casts: &mut Option<EventStream<Picture>>) -> Option<Arc<Picture>> {
    casts.as_mut()?.next().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{OriginPolicy, OriginPolicyDecision};

    fn jpeg(width: u32, height: u32) -> String {
        let picture = image::RgbImage::from_pixel(width, height, image::Rgb([0, 120, 200]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&picture)
            .unwrap();
        STANDARD.encode(jpeg)
    }

    fn size(picture: &Picture) -> (u32, u32) {
        let data: &str = picture.data.as_ref();
        jpeg_size(&STANDARD.decode(data).unwrap()).unwrap()
    }

    #[test]
    fn one_picture_serves_all_who_look() {
        let thumb = Thumb::default();
        assert_eq!(thumb.wish(), None);
        let look = |id: &str, max_width, every| {
            let wish = Wish {
                max_width,
                every: Duration::from_millis(every),
            };
            let expires_at = Instant::now();
            thumb
                .lock()
                .lookers
                .insert(id.to_string(), Looker { expires_at, wish });
        };
        look("phone", 340, 1_000);
        look("desktop", 640, 2_000);
        let wish = thumb.wish().unwrap();
        assert_eq!((wish.max_width, wish.every.as_millis()), (640, 1_000));
    }

    #[test]
    fn a_big_picture_shrinks_and_a_small_one_stays_as_it_is() {
        let big = picture_of(jpeg(824, 1_520), 412.0, 760.0);
        let small = shrink(&big, 340).unwrap();
        assert_eq!(size(&small), (340, 627));
        assert_eq!(small.metadata.device_width, 412.0);
        assert_eq!(shrink(&small, 340).unwrap().data, small.data);
        assert_eq!(shrink(&small, 341).unwrap().data, small.data);
        assert!(shrink(&picture_of("nothing".to_string(), 1.0, 1.0), 340).is_none());
    }

    #[test]
    fn a_silent_screencast_is_started_once_more_and_then_looked_after() {
        let mut silence = Silence::default();
        assert_eq!(silence.captured(true), Then::StartAgain);
        let looks: Vec<Then> = (0..5).map(|_| silence.captured(false)).collect();
        assert_eq!(looks, [4, 8, 16, 32, 32].map(Then::Look));
        assert_eq!(silence.captured(true), Then::EachTurn);
        assert_eq!(silence.captured(false), Then::Look(4));
        silence.broken();
        assert_eq!(silence.captured(false), Then::StartAgain);
    }

    #[test]
    fn a_late_picture_of_the_small_screencast_is_known_for_one() {
        let casts = Casts::default();
        assert!(!casts.is_small(0), "no small one yet");
        // The third, after two that a start gave an error for.
        assert!(!casts.is_small(2));
        assert_eq!(casts.last.load(Ordering::Relaxed), 2);
        casts.small.store(3, Ordering::Relaxed);
        assert!(casts.is_small(3));
        assert!(!casts.is_small(4), "the big one after it");
        assert!(casts.is_small(3));
    }

    #[test]
    fn a_small_picture_with_the_big_screencasts_number_is_known_by_its_width() {
        let casts = Casts::default();
        assert!(!casts.left_by_small(340, 1_280.0), "no small one yet");
        casts.small_width.store(340, Ordering::Relaxed);
        assert!(casts.left_by_small(340, 1_280.0));
        assert!(!casts.left_by_small(1_280, 1_280.0));
        assert!(
            !casts.left_by_small(2_560, 1_280.0),
            "a denser browser's own"
        );
        // As wide as the big one's are: no loss, whosever it is.
        assert!(!casts.left_by_small(320, 320.0));
        assert!(!casts.left_by_small(340, 341.4));
    }

    #[test]
    fn a_blank_page_of_another_size_is_news() {
        let tab = Tab::new("b1", &crate::session::OpenRequest::default(), None);
        let thumb = Thumb::default();
        let blank = |width, height| Taken {
            picture: picture_of(jpeg(340, 200), width, height),
            url: tab.url(),
        };
        assert!(thumb.give(&tab, blank(680.0, 400.0)));
        assert!(!thumb.give(&tab, blank(680.0, 400.0)));
        assert!(thumb.give(&tab, blank(1_360.0, 800.0)));
        let last = thumb.lock().last.clone().unwrap();
        assert_eq!((last.width(), last.density), (1_360, 0.25));
    }

    /// A tab, and previews of its own directory, gone with it.
    struct Kept(Previews, Arc<Tab>, SharedConfig);

    impl Kept {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "iii-browser-test-previews-{}",
                uuid::Uuid::new_v4().simple()
            ));
            let tab = Tab::new("b1", &crate::session::OpenRequest::default(), None);
            Self(Previews::new(&dir), Arc::new(tab), SharedConfig::default())
        }

        /// The tab sleeps, and `meanwhile` its picture is taken. Whether there
        /// is one in memory, and on the disk.
        async fn sleeps(&self, meanwhile: impl FnOnce()) -> (bool, bool) {
            self.slept(self.0.cleared(), meanwhile).await
        }

        /// It began to when the pictures were `cleared` so often.
        async fn slept(&self, cleared: u64, meanwhile: impl FnOnce()) -> (bool, bool) {
            let Self(previews, tab, config) = self;
            let thumb = previews.thumb(&tab.id);
            let taking = async {
                let picture = picture_of(jpeg(340, 627), 412.0, 760.0);
                let url = tab.url();
                meanwhile();
                Some(Taken { picture, url })
            };
            previews
                .keep_taken(config, tab, &thumb, cleared, taking)
                .await;
            let in_memory = thumb.lock().last.is_some();
            (in_memory, previews.path(&tab.id).exists())
        }

        fn goes(&self, url: &str) {
            self.1.set_location(url, None);
        }

        /// A picture of the page as it is.
        fn takes(&self, height: u32) -> Taken {
            Taken {
                picture: picture_of(jpeg(340, height), 412.0, 760.0),
                url: self.1.url(),
            }
        }

        /// The turn of a picture that the tab's painter has.
        fn shows(&self, taken: Taken) -> bool {
            self.0.thumb("b1").paint(&self.2, &self.1, taken)
        }

        fn paints(&self, height: u32) -> bool {
            self.shows(self.takes(height))
        }

        /// Whether somebody who asks now is given a picture.
        async fn has_one_to_give(&self) -> bool {
            let pulls = &self.0.thumb("b1").pulls;
            pulls.join("asks");
            let answer = pulls.pull("asks", None, 0, Duration::ZERO).await;
            pulls.leave("asks");
            matches!(answer, Answer::Picture(_))
        }

        fn in_memory(&self) -> bool {
            self.0.thumb("b1").lock().last.is_some()
        }

        /// An operator lets nothing of this site be kept.
        fn denies(&self, origin: &str) {
            let no_downloads = OriginPolicy {
                downloads: Some(OriginPolicyDecision::Deny),
                ..OriginPolicy::default()
            };
            let rules = [(origin.to_string(), no_downloads)];
            let config = Arc::new(WorkerConfig {
                origin_policies: Some(std::collections::BTreeMap::from(rules)),
                ..WorkerConfig::default()
            });
            self.2.store(config.clone());
            self.0.sweep(&config, std::slice::from_ref(&self.1));
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let data_dir = self.0.dir.parent().unwrap();
            let _ = std::fs::remove_dir_all(data_dir);
        }
    }

    #[tokio::test]
    async fn a_saved_thumbnail_belongs_to_its_profile_even_at_the_same_address() {
        let kept = Kept::new();
        assert_eq!(kept.sleeps(|| ()).await, (true, true));
        let request = crate::session::OpenRequest {
            profile: Some("work".to_string()),
            ..Default::default()
        };
        let other = Tab::new("b1", &request, None);
        let thumb = Thumb::default();
        kept.0.show_last(&kept.2.load(), &other, &thumb);
        assert!(thumb.lock().last.is_none());
        kept.0.show_last(&kept.2.load(), &kept.1, &thumb);
        assert!(thumb.lock().last.is_some());
    }

    #[tokio::test]
    async fn a_picture_taken_before_the_pictures_are_cleared_is_not_kept_after() {
        let kept = Kept::new();
        assert_eq!(kept.sleeps(|| ()).await, (true, true));
        let clear = || kept.0.clear().unwrap();
        assert_eq!(kept.sleeps(clear).await, (false, false));
        assert_eq!(kept.sleeps(|| ()).await, (true, true));
        clear();
        assert!(!kept.0.path("b1").exists());

        // All of it done before the picture is taken, and the painter had one.
        let cleared = kept.0.cleared();
        clear();
        assert!(kept.paints(100));
        assert_eq!(kept.slept(cleared, || ()).await, (false, false));
    }

    #[tokio::test]
    async fn a_picture_is_kept_under_the_rules_of_its_own_page() {
        let kept = Kept::new();
        // The rule comes while the picture is taken: there is no file to sweep.
        kept.goes("https://look.example/a");
        let rule = || kept.denies("https://look.example");
        assert_eq!(kept.sleeps(rule).await, (false, false));
        // The page goes from there to a site without a rule meanwhile.
        let leaves = || kept.goes("https://shop.example/");
        assert_eq!(kept.sleeps(leaves).await, (false, false));

        // Kept, and awake elsewhere as the rule for the first site comes: its
        // picture goes, that of the page now stays.
        assert_eq!(kept.sleeps(|| ()).await, (true, true));
        kept.goes("https://other.example/");
        assert!(kept.paints(200));
        kept.denies("https://shop.example");
        assert!(!kept.0.path("b1").exists());
        assert!(kept.in_memory());
        // The page now gave none yet: the newest is still of the one before.
        kept.goes("https://shop.example/");
        assert!(kept.paints(300));
        kept.goes("https://other.example/");
        kept.denies("https://shop.example");
        assert!(!kept.in_memory());
    }

    #[tokio::test]
    async fn a_picture_that_waited_is_not_shown_when_a_rule_came_for_its_page() {
        let kept = Kept::new();
        kept.goes("https://look.example/a");
        let (first, second) = (kept.takes(100), kept.takes(200));
        kept.goes("https://shop.example/");
        assert!(kept.shows(first), "late, and nobody minds");
        kept.denies("https://look.example");
        assert!(!kept.in_memory());
        assert!(!kept.shows(second));
        assert!(!kept.in_memory() && !kept.has_one_to_give().await);
        let owes = !kept.0.thumb("b1").lock().shown;
        assert!(owes, "the page of now is drawn anew");
        assert!(kept.paints(300));
        // To look at it while it is open is allowed there too.
        kept.goes("https://look.example/a");
        assert!(kept.paints(400) && kept.has_one_to_give().await);
    }

    #[tokio::test]
    async fn a_page_that_goes_is_painted_no_more_whoever_cleared_meanwhile() {
        let kept = Kept::new();
        let late = kept.takes(100);
        assert!(kept.paints(200) && kept.has_one_to_give().await);
        kept.0.page_goes("b1");
        kept.0.clear().unwrap();
        assert!(!kept.shows(late));
        assert!(!kept.in_memory() && !kept.has_one_to_give().await);
    }

    #[test]
    fn a_try_that_gives_no_picture_leaves_it_owed() {
        let mut followed = Followed::default();
        followed.tried(1, 340, false);
        assert!(followed.owes(1, 340));
        followed.tried(1, 340, true);
        assert!(!followed.owes(1, 340));
        assert!(followed.owes(2, 340) && followed.owes(1, 680));
        followed.tried(1, 680, false);
        assert!(followed.owes(1, 680) && !followed.owes(1, 340));
        followed.tried(1, 680, true);
        assert!(!followed.owes(1, 680) && !followed.owes(1, 340));
    }

    /// Whoever clears finds a picture in both places, or in none.
    #[tokio::test]
    async fn a_picture_is_handed_over_before_the_thumbnail_is_let_go() {
        struct Asks(Arc<Thumb>, AtomicBool);
        impl std::task::Wake for Asks {
            fn wake(self: Arc<Self>) {
                let is_held = self.0.inner.try_lock().is_err();
                self.1.store(is_held, Ordering::Relaxed);
            }
        }
        let kept = Kept::new();
        let thumb = kept.0.thumb("b1");
        thumb.pulls.join("asks");
        let asks = Arc::new(Asks(thumb.clone(), AtomicBool::new(false)));
        let waker = asks.clone().into();
        let mut cx = std::task::Context::from_waker(&waker);
        let pull = thumb.pulls.pull("asks", None, 0, Duration::from_secs(9));
        let mut pull = std::pin::pin!(pull);
        assert!(pull.as_mut().poll(&mut cx).is_pending());
        assert!(kept.paints(100));
        assert!(asks.1.load(Ordering::Relaxed));
        assert!(pull.as_mut().poll(&mut cx).is_ready());
    }

    #[test]
    fn an_operators_rule_decides_what_outlasts_the_page() {
        let deny = |access: bool, downloads: bool| {
            let decision = |deny: bool| deny.then_some(OriginPolicyDecision::Deny);
            OriginPolicy {
                access: decision(access),
                downloads: decision(downloads),
                ..OriginPolicy::default()
            }
        };
        let config = WorkerConfig {
            origin_policies: Some(std::collections::BTreeMap::from([
                ("https://no.example".to_string(), deny(true, false)),
                ("https://look.example".to_string(), deny(false, true)),
            ])),
            ..WorkerConfig::default()
        };
        assert!(may_keep(&config, "https://shop.example/orders"));
        assert!(!may_keep(&config, "https://no.example/"));
        assert!(!may_keep(&config, "https://look.example/a"));
    }
}
