//! Live thumbnails: small pictures of many tabs at once, a picture a second
//! of each at most, and none while its page stands still
//! (`browser::screencast::start` with `preview: true`, `max_width` and
//! `every_ms`, read with `browser::frame`).
//!
//! Whoever looks at thumbnails does not watch their tabs: they sleep when
//! their time comes, make room for others, and are never woken for it. A tab
//! asleep shows its last picture, which outlives its page and the worker.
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

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::cdp::browser_protocol::page as cdp_page;
use chromiumoxide::listeners::EventStream;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::config::{WorkerConfig, origin_policy_for};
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
/// How long a screencast that starts gets for its first picture, before the
/// page is captured instead.
const FIRST_PICTURE: Duration = Duration::from_millis(600);
const CAPTURE_LIMIT: Duration = Duration::from_millis(1_500);
/// The same when a tab goes to sleep: another may be waiting for its place.
const LAST_LIMIT: Duration = Duration::from_millis(700);
/// How long a tab that woke is shown as it slept while its page loads.
const LOAD_LIMIT: Duration = Duration::from_secs(3);

type Picture = cdp_page::EventScreencastFrame;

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
    /// The newest picture, and the page it shows.
    last: Option<Last>,
    /// Whether those who look were given it.
    shown: bool,
    /// The page is about to go: its last picture is taken, or being taken.
    leaves: bool,
}

#[derive(Clone)]
struct Last {
    picture: LatestFrame,
    url: String,
}

/// The last picture of a tab, on the disk.
#[derive(Serialize, Deserialize)]
struct Stored {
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
    fn give(&self, tab: &Tab, picture: Picture) -> bool {
        let mut inner = self.lock();
        let news = inner
            .last
            .as_ref()
            .is_none_or(|last| last.picture.frame.data != picture.data);
        let shown = std::mem::replace(&mut inner.shown, true);
        if !news && shown {
            return false;
        }
        let picture = number(tab, picture, now_ms());
        inner.last = Some(Last {
            picture: picture.clone(),
            url: tab.url(),
        });
        drop(inner);
        self.pulls.offer(&picture);
        news
    }
}

/// A picture as `Pulls` takes them, the next of its tab.
fn number(tab: &Tab, picture: Picture, timestamp: i64) -> LatestFrame {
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
    tabs: Mutex<HashMap<String, Arc<Thumb>>>,
}

impl Previews {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("previews"),
            tabs: Mutex::default(),
        }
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
            let changed = before.as_ref().is_none_or(|before| before.wish != wish);
            if changed {
                thumb.changed.notify_one();
            }
            before.is_none()
        };
        if !live {
            self.show_last(config, tab, &thumb);
        }
        if joined {
            thumb.pulls.join(&lease.viewer_id);
            tracing::debug!(session_id = %tab.id, viewer_id = %lease.viewer_id, "a viewer looks at the thumbnail");
        }
    }

    /// A viewer stopped looking, if it did look.
    pub fn leave(&self, id: &str, viewer_id: &str) {
        let Some(thumb) = self.known(id) else {
            return;
        };
        if thumb.lock().lookers.remove(viewer_id).is_some() {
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
        let picture = &inner.last.as_ref()?.picture;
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

    /// The tab goes to sleep: take its last picture while there is a page,
    /// show it, and keep it.
    pub async fn keep(&self, sessions: &Sessions, session: &Session) {
        // What does not sleep closes, and its picture with it. A page that is
        // still loading is not what the tab showed.
        if !session.tab.persists() || session.restoring.load(Ordering::Relaxed) {
            return;
        }
        let thumb = self.thumb(&session.id);
        let width = thumb.wish().map_or(DEFAULT_MAX_WIDTH, |w| w.max_width);
        let taken = async {
            match session.newest_frame().filter(|_| session.screencast_on()) {
                Some(big) => shrink_apart(big.frame, width).await,
                None => capture(session, width).await,
            }
        };
        thumb.lock().leaves = true;
        let taken = tokio::time::timeout(LAST_LIMIT, taken).await;
        // Told again, now that it sleeps.
        thumb.lock().shown = false;
        match taken {
            Ok(Some(picture)) => {
                thumb.give(&session.tab, picture);
            }
            _ => {
                tracing::debug!(session_id = %session.id, "no last picture of the tab");
                self.show_last(&sessions.config.load(), &session.tab, &thumb);
            }
        }
        self.keep_last(sessions, &session.tab);
    }

    /// Write the newest picture of a tab whose page is gone.
    pub fn keep_last(&self, sessions: &Sessions, tab: &Tab) {
        let Some(thumb) = self.known(&tab.id).filter(|_| tab.persists()) else {
            return;
        };
        if !may_keep(&sessions.config.load(), &tab.url()) {
            return self.drop_picture(&tab.id, &thumb);
        }
        let last = thumb.lock().last.clone();
        // One of another page would lie about this one.
        let Some(last) = last.filter(|last| last.url == tab.url()) else {
            return self.drop_picture(&tab.id, &thumb);
        };
        let frame = &last.picture.frame;
        let stored = Stored {
            url: last.url,
            width: frame.metadata.device_width,
            height: frame.metadata.device_height,
            timestamp: last.picture.timestamp,
            frame: String::from(frame.data.clone()),
        };
        if let Err(error) = self.write(&tab.id, &stored) {
            tracing::warn!(session_id = %tab.id, %error, "keeping the tab's last picture failed");
        }
        // Closed meanwhile: whoever closed it found no file yet.
        if sessions.tab(&tab.id).is_none() {
            let _ = std::fs::remove_file(self.path(&tab.id));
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

    /// The person cleared what the browser knows: no tab has a picture.
    pub fn clear(&self) -> std::io::Result<()> {
        for thumb in self.all() {
            Self::drop_shown(&thumb);
        }
        match std::fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Delete the pictures of tabs that are no more, and those an operator's
    /// rule does not let stay: at the start, and when the rules change.
    pub fn sweep(&self, config: &WorkerConfig, tabs: &[Arc<Tab>]) {
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for path in files.flatten().map(|file| file.path()) {
            let tab = tabs.iter().find(|tab| path == self.path(&tab.id));
            if tab.is_some_and(|tab| may_keep(config, &tab.url())) {
                continue;
            }
            let _ = std::fs::remove_file(&path);
            if let Some(thumb) = tab.and_then(|tab| self.known(&tab.id)) {
                Self::drop_shown(&thumb);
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
                ..last.picture
            },
            _ => {
                let Some(stored) = self.read(&tab.id).filter(|s| s.url == tab.url()) else {
                    return;
                };
                let picture = picture_of(stored.frame, stored.width, stored.height);
                number(tab, picture, stored.timestamp)
            }
        };
        inner.shown = true;
        inner.last = Some(Last {
            picture: picture.clone(),
            url: tab.url(),
        });
        drop(inner);
        thumb.pulls.offer(&picture);
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn read(&self, id: &str) -> Option<Stored> {
        serde_json::from_slice(&std::fs::read(self.path(id)).ok()?).ok()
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
        std::fs::write(&part, serde_json::to_vec(stored)?)?;
        std::fs::rename(&part, &path)
    }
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

async fn shrink_apart(big: Arc<Picture>, width: u32) -> Option<Picture> {
    tokio::task::spawn_blocking(move || shrink(&big, width))
        .await
        .ok()?
}

/// A picture of the page now, without a screencast.
async fn capture(session: &Session, width: u32) -> Option<Picture> {
    let (across, _) = session.viewport();
    let densest = session
        .shared_browser()
        .map_or(1.0, |shared| shared.frame_density);
    let density = (f64::from(width) / f64::from(across.max(1))).min(densest);
    let captured = {
        // As in `expect_fresh_frame`: no resize in between.
        let _emulation = session.emulation.lock().await;
        session.capture_frame(QUALITY, density).await
    };
    let picture = captured
        .inspect_err(|error| tracing::debug!(session_id = %session.id, %error, "no thumbnail"))
        .ok()?;
    // A browser the worker did not launch captures at its own density.
    shrink_apart(Arc::new(picture), width).await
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
            big: session.frames.subscribe(),
            session,
            thumb,
            casts: None,
            running: None,
            first_by: None,
            waiting: None,
            unanswered: Vec::new(),
            ended: None,
            looked_at: None,
            failures: 0,
            big_seen: 0,
            moving: false,
        };
        painter.run().await;
    }
}

struct Painter {
    session: Arc<Session>,
    thumb: Arc<Thumb>,
    /// The small screencast's pictures. Heard only while it runs: they wait
    /// here, and somebody else's big ones would pile up.
    casts: Option<EventStream<Picture>>,
    big: tokio::sync::watch::Receiver<Option<LatestFrame>>,
    /// The width the small screencast runs at.
    running: Option<u32>,
    /// It just began, and owes its first picture.
    first_by: Option<Instant>,
    /// A picture whose turn has not come, and when it came itself.
    waiting: Option<(Instant, Arc<Picture>)>,
    /// Pictures Chromium has no answer to: the numbers of their screencast.
    unanswered: Vec<i64>,
    /// The number of the last screencast that ended: a picture of it that
    /// comes late is an old one.
    ended: Option<i64>,
    looked_at: Option<Instant>,
    failures: u32,
    /// The big screencast's last picture that was looked at.
    big_seen: u64,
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
            if self.session.restoring.load(Ordering::Relaxed) && opened.elapsed() < LOAD_LIMIT {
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
    fn give(&mut self, picture: Option<Picture>) -> bool {
        self.looked_at = Some(Instant::now());
        self.failures = match picture {
            Some(_) => 0,
            None => self.failures + 1,
        };
        // Its last picture is not this one's to change.
        let picture = picture.filter(|_| !self.thumb.lock().leaves);
        picture.is_some_and(|picture| self.thumb.give(&self.session.tab, picture))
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
        let news = |seen| move |big: &LatestFrame| big.seq != seen;
        if self
            .session
            .newest_frame()
            .filter(news(self.big_seen))
            .is_none()
        {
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
            self.big_seen = big.seq;
            let waited = now_ms().saturating_sub(big.timestamp).max(0) as u64;
            let small = shrink_apart(big.frame, wish.max_width).await;
            self.give(small);
            self.catch_up(Duration::from_millis(waited), wish);
        }
    }

    async fn as_it_changes(&mut self, wish: Wish) {
        if self.running != Some(wish.max_width) || !self.thumb.casting.load(Ordering::Relaxed) {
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
        }
        let due = self.due(wish);
        let first_by = self.first_by.unwrap_or(due);
        tokio::select! {
            Some(picture) = heard(&mut self.casts) => self.took(picture),
            _ = tokio::time::sleep_until(due), if self.waiting.is_some() => {}
            _ = tokio::time::sleep_until(first_by), if self.first_by.is_some() => {
                self.first_by = None;
                let picture = self.capture(wish).await;
                self.give(picture);
                // Still none: the page may stand still, and tell nothing.
                self.first_by = (self.failures > 0).then(|| self.due(wish));
                return;
            }
            _ = self.thumb.changed.notified() => return,
        }
        if self.unanswered.len() >= MOVES {
            self.moving = true;
            self.stop().await;
        } else if Instant::now() >= due
            && let Some((came, picture)) = self.waiting.take()
        {
            let waited = came.elapsed();
            self.give(Some((*picture).clone()));
            self.catch_up(waited, wish);
            self.answer().await;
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
        let mut picture = self.waiting.take().map(|(_, picture)| (*picture).clone());
        self.stop().await;
        if self.session.screencast_on() {
            return;
        }
        if picture.is_none() {
            picture = self.capture(wish).await;
        }
        // The same picture twice: it rests.
        self.moving = self.give(picture) || !started;
    }

    async fn capture(&self, wish: Wish) -> Option<Picture> {
        tokio::time::timeout(CAPTURE_LIMIT, capture(&self.session, wish.max_width))
            .await
            .ok()?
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
            self.waiting = Some((Instant::now(), picture));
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
        if let Err(error) = self.session.page.execute(start).await {
            tracing::debug!(session_id = %self.session.id, %error, "no small screencast");
            self.thumb.casting.store(false, Ordering::Relaxed);
            return false;
        }
        self.running = Some(width);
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
        self.ended = self.unanswered.pop().or(self.ended);
        self.unanswered.clear();
        self.running = None;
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
