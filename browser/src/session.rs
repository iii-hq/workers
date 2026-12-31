//! The browser model: one shared browser process (a Chromium, or a
//! `lightpanda serve` / `obscura serve` driven over CDP — see
//! `config::BrowserEngine`) with
//! one page per tab, the way a real browser works. A `Tab` is the durable
//! record — url, title, history, back/forward stack — that survives the page
//! being closed and, for regular tabs, the worker restarting (`tabs.json`
//! under `data_dir`). A `Session` is a tab with its page open: the CDP event
//! pumps that keep the console/network ring buffers live and call the
//! `browser::on-*` event functions hang off it. Selecting or calling into a
//! sleeping tab wakes it: the page is opened again at the remembered url.
//! Incognito tabs live in their own throwaway browser context and never
//! touch `data_dir`. There is one browser process for each profile in use;
//! which one a tab is in is `session/profiles.rs`, the running browsers are
//! `session/browsers.rs`, and the tabs on disk are `session/saved_tabs.rs`.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::Page;
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::cdp::browser_protocol::browser as cdp_browser;
use chromiumoxide::cdp::browser_protocol::dom;
use chromiumoxide::cdp::browser_protocol::emulation as cdp_emulation;
use chromiumoxide::cdp::browser_protocol::fetch as cdp_fetch;
use chromiumoxide::cdp::browser_protocol::log as cdp_log;
use chromiumoxide::cdp::browser_protocol::network as cdp_network;
use chromiumoxide::cdp::browser_protocol::page as cdp_page;
use chromiumoxide::cdp::browser_protocol::target as cdp_target;
use chromiumoxide::cdp::js_protocol::runtime;
use chromiumoxide::error::CdpError;
use futures::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{
    BrowserEngine, SharedConfig, WorkerConfig, origin_label, origin_policy_config_key_for,
    origin_policy_for,
};
use crate::events::{
    Bounds, ConsoleEventPayload, DownloadChangedEvent, Emitter, EventKind, FrameEventPayload,
    NavigatedEvent, PickedElement, PickedEvent, SessionStoppedEvent, SessionUpdatedEvent,
};
use crate::field::By;
use crate::functions::frame::ViewerLease;
use crate::functions::{doctor, resize};
use crate::holder::{Deed, Kept, Now};
use crate::html_render::Renderer;
use crate::live::CallError;
use crate::pdf_render::{RenderGuard, RenderSlots};
use crate::preview::{Casts, Previews};
use crate::profiles::{DEFAULT_ID, Profiles};
use crate::pull::Pulls;
use crate::recorder::Recording;
use crate::recorder::library::Library;
use crate::recorder::marks::Marks;
use crate::sharp::{Next, Rest};
use crate::steps::{Doing, Element};
use crate::wrong::Wrongs;

pub mod holds;
mod local_requests;
mod message;
mod pose;
pub mod steps;
mod windows;

use pose::Pose;
pub(crate) use pose::patient;
use windows::{Context, Windows};
pub use windows::{Opened, Window};

mod browsers;
mod own_browsers;
mod own_downloads;
mod own_files;
mod painting;
mod profiles;
mod resume;
mod saved_tabs;
mod sleep;
pub use own_browsers::OwnBrowsers;
pub use painting::ActiveSession;
pub use profiles::AsleepBecause;
pub(crate) use sleep::hard_limit;

/// Truncation caps for values that end up in ring buffers and event
/// payloads — a page can log megabytes; the model reads a summary.
const MAX_TEXT_LEN: usize = 2_000;
const MAX_ARG_LEN: usize = 300;
const MAX_OUTER_HTML_LEN: usize = 2_000;
const MAX_PICK_TEXT_LEN: usize = 400;
const RECENT_ERRORS_IN_PICK: usize = 3;
/// Minimum wall-clock gap between pushed screencast frames (~30fps ceiling).
/// Chromium emits up to 60; the console cannot show more than this, and each
/// frame crosses the bus as base64 JSON.
const FRAME_MIN_INTERVAL_MS: i64 = 33;
/// How often the reaper drops named screencast viewers whose lease lapsed,
/// so a viewer that vanished stops holding its tab within its lease plus
/// this.
const VIEWER_REAP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
/// How long a (re)started screencast gets to deliver a frame of the
/// current viewport before the worker captures one itself
/// (`Sessions::expect_fresh_frame`). Chromium's own frame comes within tens
/// of milliseconds when it comes at all.
const FRESH_FRAME_GRACE: std::time::Duration = std::time::Duration::from_millis(150);
/// How many times, `FRESH_FRAME_RETRY` apart, the worker tries to capture
/// that frame while the page has not laid out its new size yet.
const FRESH_FRAME_ATTEMPTS: u32 = 10;
const FRESH_FRAME_RETRY: std::time::Duration = std::time::Duration::from_millis(100);
/// A picture of a page nobody watches is as good as new this long (ms) for a
/// plain read, which captures another one after it.
const SEED_AGE_MS: i64 = 1_000;
/// How long a plain read waits for its capture. It is a viewer's first look
/// before its own pictures come: late, it is worth nothing.
const SEED_WAIT: std::time::Duration = std::time::Duration::from_millis(1_500);
/// How long a recording waits for its first picture.
const FIRST_FRAME_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long `Session::capture_frame` waits for Chromium's screenshot: 2 s,
/// plus 100 ms per megapixel of the JPEG it asks for, at most 30 s. Chromium
/// encodes the picture while its screencast keeps encoding frames of the
/// same size, so the time grows with the pixels: the largest frame the
/// worker asks for (a 4000x2000 viewport at `frame_density` 3, 72
/// megapixels) takes about 1 s alone and 3-4 s beside a running screencast,
/// and a fixed 2 s timed out nearly every attempt, leaving the viewers with
/// no frame at all (KAN-113).
fn capture_timeout(pixels: f64) -> std::time::Duration {
    let megapixels = if pixels.is_finite() {
        (pixels / 1e6).max(0.0)
    } else {
        0.0
    };
    std::time::Duration::from_millis((2_000.0 + megapixels * 100.0).min(30_000.0).round() as u64)
}
/// Chromium's error text for a committed HTTP error status (a 4xx/5xx with
/// an empty body). The tab shows the response like any browser does, so it is
/// reported rather than treated as a failed navigation.
pub const HTTP_ERROR_STATUS: &str = "net::ERR_HTTP_RESPONSE_CODE_FAILURE";

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn temp_nonce() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

/// Whether a process of this machine runs; true where that is not known.
pub fn is_running(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 is sent to nobody, it only asks.
        let there = unsafe { libc::kill(pid, 0) } == 0;
        there || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        true
    }
}

fn create_private_temp_dir(prefix: &str, owner: &str, nonce: u128) -> std::io::Result<PathBuf> {
    create_private_dir_in(&std::env::temp_dir(), prefix, owner, nonce)
}

fn create_private_dir_in(
    root: &std::path::Path,
    prefix: &str,
    owner: &str,
    nonce: u128,
) -> std::io::Result<PathBuf> {
    let path = root.join(format!(
        "{prefix}-{}-{owner}-{nonce:032x}",
        std::process::id()
    ));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&path)?;
    Ok(path)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated]", &s[..end])
}

/// Pull `id` and `class` from CDP's flattened `[k0, v0, k1, v1, …]`
/// attribute array, truncating the (often long) class list to `class_cap`.
/// The one place the flattened-attribute convention lives for the
/// element-label callers (`dom::read`, `pick::hint`).
pub fn id_and_classes(attrs: &[String], class_cap: usize) -> (Option<String>, Option<String>) {
    let mut id = None;
    let mut classes = None;
    for pair in attrs.chunks(2) {
        if let [k, v] = pair {
            match k.as_str() {
                "id" => id = Some(v.clone()),
                "class" => classes = Some(truncate(v, class_cap)),
                _ => {}
            }
        }
    }
    (id, classes)
}

/// One captured console/log/exception entry.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConsoleEntry {
    /// Monotonic per-session cursor; pass back as `since_seq`.
    pub seq: u64,
    pub timestamp: i64,
    /// `log`, `info`, `warning`, `error`, `debug`, or `exception`.
    pub level: String,
    pub text: String,
    /// `url:line` of the emitting frame, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// One open tab reported by `browser::tabs::list`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TabInfo {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// True when a session already adopted this tab; it cannot be adopted
    /// again until that session stops.
    pub adopted: bool,
}

/// One captured network request.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NetworkEntry {
    /// Monotonic per-session cursor; pass back as `since_seq`.
    pub seq: u64,
    pub timestamp: i64,
    pub method: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    pub failed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One entry in a tab's navigation history.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HistoryVisit {
    pub url: String,
    pub title: String,
    pub timestamp: i64,
}

/// How many navigations a tab keeps for the history panel.
const HISTORY_CAP: usize = 200;
/// How many entries the back/forward stack keeps.
const NAV_CAP: usize = 100;

/// How many downloads a tab keeps; the oldest record and its file are
/// dropped past this, like the other per-session buffers.
const DOWNLOADS_CAP: usize = 100;

/// How many downloads a tab remembers that ended before it heard of them.
/// Regular tabs hear of each other's downloads, so most are another tab's.
const EARLY_ENDS_CAP: usize = 16;

/// How many upload staging directories a session retains while the page may
/// still read their files.
const UPLOAD_DIRS_CAP: usize = 16;

/// But for those `in_use`, whose files are still coming.
fn remove_oldest_upload_dir(
    upload_dirs: &mut Vec<PathBuf>,
    in_use: &[PathBuf],
) -> Result<(), String> {
    let Some(oldest) = upload_dirs.iter().position(|dir| !in_use.contains(dir)) else {
        return Ok(());
    };
    match std::fs::remove_dir_all(&upload_dirs[oldest]) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("remove oldest upload staging dir failed: {error}")),
    }
    upload_dirs.remove(oldest);
    Ok(())
}

/// A download the tab's main frame began: what `browser::navigate` reports
/// when the url it was given turned out to be a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BeganDownload {
    /// The download's CDP guid, for `browser::download`.
    pub guid: String,
    pub file_name: String,
    /// The origin policy refused it: nothing was saved.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

/// What `Session::navigate_like_a_browser` ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationOutcome {
    /// Chromium's error text, when the tab shows its error page.
    pub error: Option<String>,
    /// The load did not finish inside the budget.
    pub timed_out: bool,
    /// The url was a file: Chromium downloaded it and the tab stayed on
    /// the page it was on.
    pub download: Option<BeganDownload>,
}

/// A download Chromium started, tracked by its CDP guid.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DownloadRecord {
    pub guid: String,
    pub file_name: String,
    pub url: String,
    /// `in_progress`, `completed`, or `canceled`.
    pub state: String,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub started_ms: i64,
}

pub struct RingBuffer<T> {
    entries: VecDeque<T>,
    dropped: u64,
    cap: usize,
}

impl<T> RingBuffer<T> {
    fn new(cap: usize) -> Self {
        Self {
            entries: VecDeque::with_capacity(cap.min(1_024)),
            dropped: 0,
            cap: cap.max(1),
        }
    }

    fn push(&mut self, entry: T) {
        if self.entries.len() >= self.cap {
            self.entries.pop_front();
            self.dropped += 1;
        }
        self.entries.push_back(entry);
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The shared read pipeline behind `console::read` and `network::read`:
/// take entries past `since` that `keep` accepts, newest `limit` retained,
/// plus the drop counter and the next-cursor `last_seq`. `seq_of` reads the
/// per-entry cursor.
pub fn read_ring<T: Clone>(
    buf: &Mutex<RingBuffer<T>>,
    since: u64,
    limit: usize,
    keep: impl Fn(&T) -> bool,
    seq_of: impl Fn(&T) -> u64,
) -> (Vec<T>, u64, u64) {
    let guard = buf.lock().unwrap_or_else(|p| p.into_inner());
    let mut entries: Vec<T> = guard
        .iter()
        .filter(|e| seq_of(e) > since && keep(e))
        .cloned()
        .collect();
    let dropped = guard.dropped();
    drop(guard);
    let overflow = entries.len().saturating_sub(limit);
    entries.drain(..overflow);
    let last_seq = entries.last().map(&seq_of).unwrap_or(since);
    (entries, last_seq, dropped)
}

/// Newest screencast frame, replaced in place as Chromium pushes. Holds the
/// CDP event by `Arc` so the push-rate pump only copies a pointer; the one
/// owned copy of the base64 payload happens in the `browser::frame` handler,
/// which a viewer calls once to seed its first paint. `seq` is the change
/// cursor `browser::frame` compares against `since_frame`.
#[derive(Debug, Clone)]
pub struct LatestFrame {
    pub frame: Arc<ScreencastFrameEvent>,
    pub seq: u64,
    pub timestamp: i64,
    /// Pixels of the picture per CSS pixel of the page.
    pub density: f64,
    /// The tab's address when the picture was taken.
    pub url: String,
}

type ScreencastFrameEvent = cdp_page::EventScreencastFrame;

impl LatestFrame {
    pub fn width(&self) -> u32 {
        self.frame.metadata.device_width.max(0.0) as u32
    }

    pub fn height(&self) -> u32 {
        self.frame.metadata.device_height.max(0.0) as u32
    }

    /// Its size as it travels (KB of base64).
    pub fn kb(&self) -> f64 {
        let data: &str = self.frame.data.as_ref();
        data.len() as f64 / 1024.0
    }
}

/// A named viewer of the live view (`browser::screencast::start` with a
/// `viewer_id`): it holds one screencast consumer, and one pane viewer
/// unless it is a preview, until it stops or its lease lapses.
#[derive(Debug, Clone)]
struct Viewer {
    expires_at: std::time::Instant,
    /// Frame pixels it wants per CSS pixel (0.5..3).
    scale: f64,
    preview: bool,
}

/// A WebRTC live-view viewer (`browser::stream::start`): its stream in the
/// extension host, and the lease that keeps it (and the tab) alive.
struct StreamViewer {
    stream_id: String,
    /// The host that sends it: the stream is gone when that closed.
    host: Arc<crate::live::LiveHost>,
    expires_at: std::time::Instant,
    /// Frame pixels it wants per CSS pixel, already held to the browser's
    /// `frame_density`.
    density: f64,
}

/// The WebRTC viewers of a tab.
#[derive(Default)]
struct Streams {
    open: HashMap<String, StreamViewer>,
    /// Those whose stream is opening, each with a mark of its own. The host
    /// takes seconds for one on a loaded machine: the lock is not held for it,
    /// or no other viewer could answer, renew or stop meanwhile. One that was
    /// stopped by then, or started again, does not find its mark here.
    opening: HashMap<String, uuid::Uuid>,
    /// Streams that ended while one was opening, by id: the host can say so
    /// before the stream is in `open`.
    ended: Vec<String>,
}

impl Streams {
    /// Those that hold the tab.
    fn count(&self) -> usize {
        self.open.len() + self.opening.len()
    }
}

/// What a tab went through since Chromium first refused to capture it for a
/// capture that is gone (`CallError::Held`).
#[derive(Default)]
struct Held {
    since: Option<std::time::Instant>,
    asked: Option<std::time::Instant>,
    loaded_again: Option<std::time::Instant>,
}

/// Only another load of the extension frees such a tab, and it ends every
/// stream of the browser. While somebody watches another tab that waits this
/// long: the viewer has pictures, and asks for video again within a minute.
const HELD_PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);
/// Viewers ask for video again every 60 s: after a longer silence a refusal is
/// another occasion, and waits anew.
const HELD_SILENCE: std::time::Duration = std::time::Duration::from_secs(90);
/// A tab that is held again so soon after a load is not worth another.
const LOAD_AGAIN: std::time::Duration = std::time::Duration::from_secs(45);

impl Held {
    /// Whether to load the extension again for this refusal.
    fn load_again(&mut self, others_watch: bool, now: std::time::Instant) -> bool {
        if self.asked.is_some_and(|at| now - at > HELD_SILENCE) {
            self.since = None;
        }
        self.asked = Some(now);
        let since = *self.since.get_or_insert(now);
        if self.loaded_again.is_some_and(|at| now - at < LOAD_AGAIN) {
            return false;
        }
        let again = !others_watch || now - since >= HELD_PATIENCE;
        if again {
            self.loaded_again = Some(now);
        }
        again
    }

    /// The tab was captured: the next refusal is another occasion, also held
    /// to `LOAD_AGAIN`.
    fn freed(&mut self) {
        self.since = None;
        self.asked = None;
    }
}

/// Refs kept per session before the safety valve clears the table. Only
/// reachable without a navigation (navigation clears refs), so hitting it
/// means thousands of snapshots against one document; clearing degrades to
/// the fail-closed unknown-ref error, never to a wrong element.
const MAX_REFS: usize = 20_000;

/// How a session came to hold its page, which decides what shutdown may
/// destroy. A launched session is a tab in the worker's own shared Chromium:
/// shutdown closes that one target (and its incognito context). An attached
/// session holds a CDP connection into the user's own running browser:
/// shutdown closes at most the one tab the session created (`owns_page`),
/// and an adopted user tab is always released untouched. The user's browser
/// process is never closed or killed in attached mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SessionKind {
    Launched,
    Attached { owns_page: bool },
}

/// The back/forward stack a tab keeps for itself. Chromium's own navigation
/// history dies with the page, so a tab that slept (or the worker restarted)
/// would otherwise lose back/forward; `browser::history` falls back to this
/// when Chromium has no entry to move to. Kept in lockstep with committed
/// navigations: a back/forward move is announced with `set_pending` so its
/// commit moves the index instead of pushing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NavStack {
    pub urls: Vec<String>,
    pub index: usize,
    #[serde(skip)]
    pending: Option<usize>,
}

impl NavStack {
    /// A top-document navigation committed to `url`.
    pub fn commit(&mut self, url: &str) {
        if url.is_empty() || url == "about:blank" {
            self.pending = None;
            return;
        }
        if let Some(target) = self.pending.take()
            && self.urls.get(target).is_some_and(|u| u == url)
        {
            self.index = target;
            return;
        }
        // A reload, or the page coming back after sleep: same entry.
        if self.urls.get(self.index).is_some_and(|u| u == url) {
            return;
        }
        self.urls.truncate(self.index + 1);
        self.urls.push(url.to_string());
        if self.urls.len() > NAV_CAP {
            self.urls.remove(0);
        }
        self.index = self.urls.len() - 1;
    }

    /// The entry one step back (or forward) from the current one.
    pub fn neighbour(&self, back: bool) -> Option<(usize, String)> {
        let target = if back {
            self.index.checked_sub(1)?
        } else {
            self.index + 1
        };
        self.urls.get(target).map(|u| (target, u.clone()))
    }

    /// Announce a back/forward move to `target`; the matching commit lands
    /// there instead of pushing a new entry.
    pub fn set_pending(&mut self, target: usize) {
        self.pending = Some(target);
    }
}

/// Where a tab is, where it was before, and since when (Unix ms).
struct Address {
    url: String,
    before: String,
    since_ms: i64,
}

impl Address {
    fn of(url: String) -> Self {
        Self {
            before: url.clone(),
            url,
            since_ms: 0,
        }
    }
}

/// The durable tab: what the tab strip shows and what a page is reopened
/// from. Regular tabs are persisted to `tabs.json`; incognito and attached
/// tabs live only in memory.
pub struct Tab {
    pub id: String,
    /// Private tab: its page runs in a throwaway browser context, nothing
    /// is written under `data_dir`, and inactivity closes it for good.
    pub incognito: bool,
    pub read_only: bool,
    /// The browser profile the tab was opened in, by id, until it closes; None
    /// for the default one. Incognito and attached tabs have none either.
    pub profile: Option<String>,
    /// Why the worker put the tab to sleep, when it was not for being left
    /// alone; cleared when the tab wakes.
    asleep_because: Mutex<Option<AsleepBecause>>,
    /// Serialize just this tab's first load and any simultaneous callers.
    opening: tokio::sync::Mutex<()>,
    saved_page: Mutex<Option<resume::SavedPage>>,
    /// Bound into an external browser (`sessions::attach`); never persisted
    /// and never put to sleep — inactivity closes it.
    pub attached: bool,
    pub created_ms: i64,
    /// Optional lifetime; the tab closes once this much time passed since
    /// `created_ms`. None = lives until closed.
    pub ttl_ms: Option<u64>,
    last_used_ms: AtomicU64,
    /// Notified whenever the tab's inactivity deadline may have moved: it
    /// was used, a viewer left, or `inactive_after_ms` changed. The live
    /// page's idle timer (see `spawn_idle_timer`) re-arms on it.
    activity: tokio::sync::Notify,
    /// The `ttl_ms` timer: sleeps until `created_ms + ttl_ms`, then closes
    /// the tab. Aborted when the tab closes first.
    expiry: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Kept while a site's window is told as a tab: its end is told after.
    start: tokio::sync::Mutex<()>,
    /// Screencast frame cursor. On the tab, not the page, so a viewer that
    /// ignores frames older than the last one it saw keeps working after
    /// the tab slept and woke into a fresh page.
    frame_seq: AtomicU64,
    /// The number of the last state of the tab's field (`crate::field`), on
    /// the tab for the same reason.
    pub field_rev: AtomicU64,
    /// Ref name counters: snapshot `e` refs, pick `p` refs, dom `d` refs, and the floor
    /// above every `n` element id (a new document's registry numbers from
    /// there). Never reset, so a ref name is never reused for another node:
    /// one from an earlier snapshot, page or pick fails as unknown instead of
    /// naming something else. On the tab, like `frame_seq`, so they hold
    /// across sleep and wake into a fresh page under the same session id.
    pub ref_counter: AtomicU64,
    pick_counter: AtomicU64,
    next_element_id: AtomicU64,
    /// Behind `d` refs (`browser::dom::read`). Chrome's node ids restart in
    /// every renderer process (a cross-site navigation, a wake), so they
    /// cannot name refs themselves.
    dom_counter: AtomicU64,
    /// What the film that is made of it is told of.
    pub(crate) film: Mutex<Weak<Marks>>,
    /// What agents did here lately. A worker that starts again begins anew: they
    /// have words of the page, which are kept with a film of it alone
    /// (`recorder::moments`).
    steps: Mutex<steps::History>,
    address: Mutex<Address>,
    title: Mutex<String>,
    /// The page's icon for the tab strip, as a `data:` URL; empty when it has
    /// none or it could not be read.
    favicon: Mutex<String>,
    /// Visited pages, newest last, for the history panel. Capped.
    pub history: Mutex<Vec<HistoryVisit>>,
    /// Back/forward stack that outlives the page; see `NavStack`.
    pub nav: Mutex<NavStack>,
    /// Downloads Chromium started in this tab, by CDP guid. Empty for
    /// attached tabs, where the worker does not own the download policy.
    pub downloads: Mutex<Vec<DownloadRecord>>,
    /// Downloads whose end came before their beginning: Chromium's two events
    /// arrive on streams of their own, in no order between them.
    early_ends: Mutex<VecDeque<EarlyEnd>>,
    /// Where `allowAndName` writes this tab's files (named by guid): the
    /// shared `data_dir/downloads` for regular tabs (the profile's own folder
    /// in one that is not the default), a private temp dir for incognito ones,
    /// None for attached tabs.
    pub downloads_dir: Option<PathBuf>,
    /// The proxy an incognito tab's browser context sends its traffic
    /// through; None for every other tab (they use the browser's own
    /// network path).
    pub proxy: Option<TabProxy>,
    /// Of a window that a site opened: where it came from.
    pub window: Option<Window>,
    /// The conversation it was opened for (`crate::caller`), a window that of the
    /// tab that opened it. It says whose page it is, and is no permission.
    pub conversation_id: Option<String>,
}

/// How a download ended that this tab has not heard the beginning of.
struct EarlyEnd {
    guid: String,
    received_bytes: u64,
    total_bytes: u64,
    state: String,
}

/// A per-tab proxy: set on the tab's own browser context when its page
/// opens, so it covers that tab (and popups it opens) and nothing else.
/// `server` is already checked against `allowed_proxies` and holds no
/// credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabProxy {
    /// `scheme://host:port`, as `config::normalize_proxy` writes it.
    pub server: String,
    /// Chromium's bypass list (hosts and patterns, separated by `;` or
    /// `,`, that skip the proxy), when the caller gave one.
    pub bypass: Option<String>,
}

/// What `tabs.json` and `profile-tabs.json` hold per regular tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TabRecord {
    id: String,
    url: String,
    title: String,
    #[serde(default)]
    favicon: String,
    #[serde(default)]
    read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    created_ms: i64,
    #[serde(default)]
    ttl_ms: Option<u64>,
    #[serde(default)]
    history: Vec<HistoryVisit>,
    #[serde(default)]
    nav: NavStack,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<Window>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation_id: Option<String>,
    /// What a person has of it (`crate::holder`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<Kept>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TabStore {
    next_slot: u64,
    tabs: Vec<TabRecord>,
}

impl Tab {
    pub(crate) fn new(id: &str, request: &OpenRequest, downloads_dir: Option<PathBuf>) -> Self {
        Self {
            id: id.to_string(),
            incognito: request.incognito,
            read_only: request.read_only,
            profile: request.profile.clone(),
            asleep_because: Mutex::new(None),
            opening: tokio::sync::Mutex::new(()),
            saved_page: Mutex::new(None),
            attached: false,
            created_ms: now_ms(),
            ttl_ms: request.ttl_ms,
            last_used_ms: AtomicU64::new(now_ms() as u64),
            activity: tokio::sync::Notify::new(),
            expiry: Mutex::new(None),
            start: tokio::sync::Mutex::default(),
            frame_seq: AtomicU64::new(0),
            field_rev: AtomicU64::new(0),
            ref_counter: AtomicU64::new(0),
            pick_counter: AtomicU64::new(0),
            next_element_id: AtomicU64::new(1),
            dom_counter: AtomicU64::new(0),
            film: Mutex::default(),
            steps: Mutex::default(),
            address: Mutex::new(Address::of("about:blank".to_string())),
            title: Mutex::new(String::new()),
            favicon: Mutex::new(String::new()),
            history: Mutex::new(Vec::new()),
            nav: Mutex::new(NavStack::default()),
            downloads: Mutex::new(Vec::new()),
            early_ends: Mutex::new(VecDeque::new()),
            downloads_dir,
            proxy: request.proxy.clone(),
            window: None,
            conversation_id: request.conversation_id.clone(),
        }
    }

    pub fn touch(&self) {
        self.last_used_ms.store(now_ms() as u64, Ordering::Relaxed);
        self.activity.notify_one();
    }

    pub(crate) fn next_frame_seq(&self) -> u64 {
        self.frame_seq.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub(crate) fn latest_frame_seq(&self) -> u64 {
        self.frame_seq.load(Ordering::Relaxed)
    }

    /// The tab's idle deadline may have moved without it being used (a
    /// viewer left, a setting changed): wake its idle timer to re-read it.
    pub(crate) fn rearm_idle(&self) {
        self.activity.notify_one();
    }

    pub fn last_used_ms(&self) -> i64 {
        self.last_used_ms.load(Ordering::Relaxed) as i64
    }

    fn address(&self) -> std::sync::MutexGuard<'_, Address> {
        self.address.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn url(&self) -> String {
        self.address().url.clone()
    }

    /// The address of the page that a screencast's picture shows. It waits for
    /// its turn to be read, and the tab may have gone elsewhere meanwhile: by
    /// the time that Chromium gives it, one from before that is of the page
    /// before, and so is one of the same millisecond.
    pub(crate) fn url_of(&self, picture: &ScreencastFrameEvent) -> String {
        let taken = picture.metadata.timestamp.as_ref();
        let address = self.address();
        if taken.is_some_and(|taken| *taken.inner() * 1_000.0 < (address.since_ms + 1) as f64) {
            return address.before.clone();
        }
        address.url.clone()
    }

    pub fn title(&self) -> String {
        self.title.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn favicon(&self) -> String {
        self.favicon
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The page reported its icon. False when it is what the tab already
    /// showed, or not something an `<img>` should load (an oversized or
    /// non-image `data:` URL, any address) — that clears the icon.
    pub fn set_favicon(&self, icon: &str) -> bool {
        let icon = shown_icon(icon);
        let mut current = self.favicon.lock().unwrap_or_else(|p| p.into_inner());
        if *current == icon {
            return false;
        }
        *current = icon.to_string();
        true
    }

    pub fn set_location(&self, url: &str, title: Option<&str>) {
        if !url.is_empty() {
            let mut address = self.address();
            if address.url != url {
                address.before = std::mem::replace(&mut address.url, url.to_string());
                address.since_ms = now_ms();
            }
        }
        if let Some(title) = title {
            *self.title.lock().unwrap_or_else(|p| p.into_inner()) = title.to_string();
        }
    }

    /// The live page's title changed: keep it, and name the newest history
    /// visit with it when that visit is the current page. False when the
    /// title is what the tab already had.
    pub fn retitle(&self, title: &str) -> bool {
        {
            let mut current = self.title.lock().unwrap_or_else(|p| p.into_inner());
            if *current == title {
                return false;
            }
            *current = title.to_string();
        }
        let url = self.url();
        let mut history = self.history.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(last) = history.last_mut().filter(|last| last.url == url) {
            last.title = title.to_string();
        }
        true
    }

    /// A top-document navigation committed to `url`: the tab remembers
    /// where it is, the history panel and the back/forward stack learn about
    /// it. Idempotent, so the navigation pump and the handler that started
    /// the navigation can both report it — whichever runs first wins, and a
    /// pump that dies before it gets there (the tab put to sleep right after)
    /// loses nothing.
    pub fn commit_location(&self, url: &str, title: Option<&str>) {
        self.set_location(url, title);
        self.record_visit(url, title.unwrap_or_default());
        self.nav
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .commit(url);
    }

    /// A top-document navigation arrived: address and back/forward stack move
    /// together, so a tab saved or put to sleep now reopens where it was.
    fn arrive(&self, url: &str) {
        self.set_location(url, None);
        self.nav
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .commit(url);
    }

    /// Whether this tab is written to `tabs.json`.
    pub fn persists(&self) -> bool {
        !self.incognito && !self.attached
    }

    /// Record a committed navigation. Consecutive visits to the same URL
    /// collapse (a reload is not a new entry); the buffer is capped.
    pub fn record_visit(&self, url: &str, title: &str) {
        if url.is_empty() || url == "about:blank" {
            return;
        }
        let mut history = self.history.lock().unwrap_or_else(|p| p.into_inner());
        if history.last().is_some_and(|last| last.url == url) {
            if let Some(last) = history.last_mut() {
                if !title.is_empty() {
                    last.title = title.to_string();
                }
                last.timestamp = now_ms();
            }
            return;
        }
        history.push(HistoryVisit {
            url: url.to_string(),
            title: title.to_string(),
            timestamp: now_ms(),
        });
        let len = history.len();
        if len > HISTORY_CAP {
            history.drain(0..len - HISTORY_CAP);
        }
    }

    /// Note a download beginning; later progress updates it by guid. One that
    /// already ended is noted as that.
    pub fn download_begin(&self, guid: &str, file_name: &str, url: &str) {
        let mut downloads = self.downloads.lock().unwrap_or_else(|p| p.into_inner());
        if downloads.iter().any(|d| d.guid == guid) {
            return;
        }
        let ended = {
            let mut early = self.early_ends.lock().unwrap_or_else(|p| p.into_inner());
            let at = early.iter().position(|end| end.guid == guid);
            at.and_then(|at| early.remove(at))
        };
        let (state, received_bytes, total_bytes) = match ended {
            Some(end) => (end.state, end.received_bytes, end.total_bytes),
            None => ("in_progress".to_string(), 0, 0),
        };
        downloads.push(DownloadRecord {
            guid: guid.to_string(),
            file_name: file_name.to_string(),
            url: url.to_string(),
            state,
            received_bytes,
            total_bytes,
            started_ms: now_ms(),
        });
        if downloads.len() > DOWNLOADS_CAP {
            let overflow = downloads.len() - DOWNLOADS_CAP;
            let evicted: Vec<DownloadRecord> = downloads.drain(0..overflow).collect();
            if let Some(dir) = &self.downloads_dir {
                for record in evicted {
                    let _ = std::fs::remove_file(dir.join(&record.guid));
                }
            }
        }
    }

    /// Update a download's progress and state by guid. False when this tab has
    /// not recorded the guid: it is another tab's in the same browser context,
    /// or its beginning is still to come, so an end is kept for that.
    pub fn download_progress(&self, guid: &str, received: u64, total: u64, state: &str) -> bool {
        let mut downloads = self.downloads.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(record) = downloads.iter_mut().find(|d| d.guid == guid) {
            record.received_bytes = received;
            record.total_bytes = total.max(received);
            record.state = state.to_string();
            return true;
        }
        // Still under the lock of `downloads`, so a beginning noted at the same
        // time finds the end, or is found above.
        if state != "in_progress" {
            let mut early = self.early_ends.lock().unwrap_or_else(|p| p.into_inner());
            if early.len() == EARLY_ENDS_CAP {
                early.pop_front();
            }
            early.push_back(EarlyEnd {
                guid: guid.to_string(),
                received_bytes: received,
                total_bytes: total.max(received),
                state: state.to_string(),
            });
        }
        false
    }

    pub fn remove_download_file(&self, guid: &str) {
        if guid.contains(['/', '\\']) || guid.contains("..") {
            return;
        }
        if let Some(dir) = &self.downloads_dir {
            let _ = std::fs::remove_file(dir.join(guid));
        }
    }

    /// Drop every file this tab downloaded (the dir itself is shared by the
    /// regular tabs and stays; an incognito tab's private dir goes with the
    /// `last` tab that has it).
    fn remove_download_files(&self, last: bool) {
        let guids: Vec<String> = self
            .downloads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|d| d.guid.clone())
            .collect();
        for guid in guids {
            self.remove_download_file(&guid);
        }
        if self.incognito
            && last
            && let Some(dir) = &self.downloads_dir
        {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn record(&self, kept: Option<Kept>) -> TabRecord {
        TabRecord {
            id: self.id.clone(),
            url: self.url(),
            title: self.title(),
            favicon: self.favicon(),
            read_only: self.read_only,
            profile: self.profile.clone(),
            created_ms: self.created_ms,
            ttl_ms: self.ttl_ms,
            history: self
                .history
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
            nav: self.nav.lock().unwrap_or_else(|p| p.into_inner()).clone(),
            window: self.window.clone(),
            conversation_id: self.conversation_id.clone(),
            kept,
        }
    }
}

/// The worker's own browser process on one profile, shared by every tab
/// launched in it. Launched lazily by the first tab that needs a page and
/// closed again when the profile's last live tab sleeps, which also flushes
/// the profile to disk.
pub struct SharedBrowser {
    /// The id of the profile it runs on.
    profile: String,
    renders: Mutex<RenderActivity>,
    browser: tokio::sync::Mutex<Browser>,
    pub engine: BrowserEngine,
    pub headless: bool,
    /// The `frame_density` this process was launched with
    /// (`--force-device-scale-factor`): the most device pixels per CSS
    /// pixel its screencast frames can carry. 1 for Lightpanda and Obscura.
    pub frame_density: f64,
    /// The pixel ratio every page of it is held to, whatever a tab asked for:
    /// set where frames of other sites come out wrong at any other than the
    /// browser's own (`chromium::oopif`). Not in a browser with a window.
    one_ratio: std::sync::OnceLock<f64>,
    /// The browser's user agent with the `Headless` marker dropped, applied
    /// to every page: sites that refuse "HeadlessChrome" (x.com answers 400)
    /// then serve the page they serve any Chrome.
    user_agent: Mutex<String>,
    handler: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The `lightpanda serve` / `obscura serve` process for those engines:
    /// chromiumoxide only *connected* to it, so closing the browser means
    /// ending this child ourselves (SIGTERM first, so it writes its cookie
    /// jar on the way out).
    child: tokio::sync::Mutex<Option<tokio::process::Child>>,
    /// The WebRTC live view's extension loaded into this browser
    /// (`live_video` at launch, and `Extensions.loadUnpacked` took it).
    /// Without it every stream start is refused and viewers keep the
    /// screencast.
    pub live_loaded: AtomicBool,
    /// Where that extension is, to load it again (`live_host`).
    live_dir: std::sync::OnceLock<PathBuf>,
    /// The extension's host page, opened once per browser: by the first
    /// stream, or on a Mac right after launch (`load_live_extension`).
    live_host: tokio::sync::Mutex<Option<Arc<crate::live::LiveHost>>>,
    /// Whether it composites without a GPU, once it said so.
    software: std::sync::OnceLock<bool>,
    /// How many times the extension was loaded again (`Held::load_again`).
    live_reloads: AtomicU64,
}

fn load_live_params(
    dir: &std::path::Path,
) -> chromiumoxide::cdp::browser_protocol::extensions::LoadUnpackedParams {
    chromiumoxide::cdp::browser_protocol::extensions::LoadUnpackedParams::new(
        dir.to_string_lossy().to_string(),
    )
}

/// How long Chromium gets to write its profile and exit once told to close.
const CLOSE_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// The same while the worker stops: a supervisor gives all of it about ten
/// seconds. Before it the open pages get theirs, all together, and around it
/// is what waiting for a launch or a call in flight may add.
const STOP_PAGES_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
const STOP_CLOSE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);
const STOP_BROWSER_GRACE: std::time::Duration = std::time::Duration::from_secs(6);

impl SharedBrowser {
    fn new(
        profile: &str,
        browser: Browser,
        engine: BrowserEngine,
        headless: bool,
        frame_density: f64,
        child: Option<tokio::process::Child>,
    ) -> Arc<Self> {
        Arc::new(Self {
            profile: profile.to_string(),
            renders: Mutex::new(RenderActivity::default()),
            browser: tokio::sync::Mutex::new(browser),
            engine,
            headless,
            frame_density,
            one_ratio: std::sync::OnceLock::new(),
            user_agent: Mutex::new(String::new()),
            handler: Mutex::new(None),
            child: tokio::sync::Mutex::new(child),
            live_loaded: AtomicBool::new(false),
            live_dir: std::sync::OnceLock::new(),
            live_host: tokio::sync::Mutex::new(None),
            software: std::sync::OnceLock::new(),
            live_reloads: AtomicU64::new(0),
        })
    }

    async fn kill_after_loss(&self) {
        let mut browser = self.browser.lock().await;
        if let Some(Err(error)) = browser.kill().await {
            tracing::warn!(%error, "browser kill failed after connection loss");
        }
        self.wait_for_exit(&mut browser).await;
    }

    async fn wait_for_exit(&self, browser: &mut Browser) {
        match browser.wait().await {
            Ok(Some(_)) => self
                .renders
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .exited(),
            Ok(None) => {} // Connected to an external engine.
            Err(error) => tracing::warn!(%error, "waiting for browser exit failed"),
        }
    }

    fn user_agent(&self) -> String {
        self.user_agent
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) async fn websocket_address(&self) -> String {
        self.browser.lock().await.websocket_address().clone()
    }

    /// A new browser context, for a page that must share nothing with the
    /// tabs: no profile, no cookies, no cache.
    pub(crate) async fn create_context(
        &self,
        params: cdp_target::CreateBrowserContextParams,
        guard: RenderGuard,
    ) -> Result<(cdp_browser::BrowserContextId, RenderGuard), String> {
        let result = self
            .browser
            .lock()
            .await
            .create_browser_context(params)
            .await;
        self.renders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .created(guard, result)
    }

    /// Dispose a context from [`Self::create_context`], closing its pages.
    pub(crate) async fn dispose_context(
        &self,
        context: cdp_browser::BrowserContextId,
        guard: RenderGuard,
    ) -> Result<(), String> {
        let result = self
            .browser
            .lock()
            .await
            .dispose_browser_context(context)
            .await
            .map_err(|e| format!("failed to dispose render context: {e}"));
        self.renders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .disposed(guard, result)
    }

    /// Open a page target in this browser.
    pub(crate) async fn open_page(
        &self,
        params: cdp_target::CreateTargetParams,
    ) -> Result<Page, String> {
        open_page(self, params).await.map_err(|e| e.to_string())
    }

    async fn close(&self, grace: std::time::Duration) {
        let mut browser = self.browser.lock().await;
        if let Some(mut child) = self.child.lock().await.take() {
            // A spawned `serve` child is ours to end: SIGTERM is its
            // clean exit (the one that writes the cookie jar), and it does
            // not answer `Browser.close` — waiting on that would stall the
            // caller for chromiumoxide's whole request timeout.
            terminate_child(&mut child).await;
        } else {
            // Bounded: in a process group of its own, a Chromium that hangs on
            // its way out is ended by nobody else.
            let closed = tokio::time::timeout(grace, async {
                browser.close().await.is_ok() && browser.wait().await.is_ok()
            })
            .await
            .unwrap_or(false);
            if !closed && let Some(Err(e)) = browser.kill().await {
                tracing::warn!(error = %e, "browser kill failed");
            }
            self.wait_for_exit(&mut browser).await;
        }
        if let Some(handler) = self
            .handler
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            handler.abort();
        }
    }
}

/// How long the shared browser outlives the last tab-less render when no
/// tab is open: long enough for a caller rendering a document page by page
/// to reuse one launch.
pub const RENDER_LINGER: std::time::Duration = std::time::Duration::from_secs(15);

/// How long closing or sleeping a tab waits for a launch in progress before it
/// answers and leaves the idle browser to be closed after it. A launch takes
/// up to minutes when a `chromium_provider`'s build has to be downloaded.
const LAUNCH_PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);

/// Each idle period has a unique token. A new render invalidates the old
/// deadline, and a replacement browser never inherits its predecessor's token.
#[derive(Default)]
struct RenderActivity {
    // An unconfirmed creation or disposal may leave a context alive.
    // A sleeping tab can keep the browser handle long after process exit.
    undisposed: Vec<RenderGuard>,
    exited: bool,
    active: usize,
    idle: Option<Arc<()>>,
}

impl RenderActivity {
    fn created(
        &mut self,
        guard: RenderGuard,
        result: Result<cdp_browser::BrowserContextId, CdpError>,
    ) -> Result<(cdp_browser::BrowserContextId, RenderGuard), String> {
        match result {
            Ok(id) => Ok((id, guard)),
            Err(error) => {
                // Only a CDP error response confirms rejection. A timeout
                // or a lost reply can leave a context whose id we never saw.
                if !matches!(error, CdpError::Chrome(_)) {
                    self.retain(guard, &error);
                }
                Err(format!("failed to open a render context: {error}"))
            }
        }
    }

    fn disposed(&mut self, guard: RenderGuard, result: Result<(), String>) -> Result<(), String> {
        if let Err(error) = &result {
            self.retain(guard, error);
        }
        result
    }

    fn retain(&mut self, guard: RenderGuard, error: &impl std::fmt::Display) {
        // A command can report failure after the loss handler reaped Chromium.
        if !self.exited {
            tracing::warn!(%error, "keeping PDF render reservation until browser exit");
            self.undisposed.push(guard);
        }
    }

    fn exited(&mut self) {
        self.exited = true;
        self.undisposed.clear();
    }

    fn start(&mut self) {
        self.active += 1;
        self.idle = None;
    }

    fn finish(&mut self) -> Option<Arc<()>> {
        self.active -= 1;
        if self.active != 0 {
            return None;
        }
        let token = Arc::new(());
        self.idle = Some(token.clone());
        Some(token)
    }

    fn can_close(&self, deadline: Option<&Arc<()>>) -> bool {
        self.active == 0
            && deadline.is_none_or(|token| {
                self.idle
                    .as_ref()
                    .is_some_and(|idle| Arc::ptr_eq(idle, token))
            })
    }
}

pub(crate) struct ActiveRender {
    sessions: Arc<Sessions>,
    shared: Arc<SharedBrowser>,
}

impl Drop for ActiveRender {
    fn drop(&mut self) {
        let deadline = self
            .shared
            .renders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .finish();
        let (Some(deadline), Ok(runtime)) = (deadline, tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let sessions = Arc::downgrade(&self.sessions);
        runtime.spawn(async move {
            tokio::time::sleep(RENDER_LINGER).await;
            if let Some(sessions) = sessions.upgrade() {
                sessions
                    .shutdown_browser_if_idle(DEFAULT_ID, Some(&deadline))
                    .await;
            }
        });
    }
}

/// A wake owns this lock from before it acquires the browser until the tab
/// is live. Check the tab list only after that handoff, and hold the lock
/// through the render check and close.
async fn lock_if_no_tabs(
    activate_lock: &tokio::sync::Mutex<()>,
    has_live_tab: impl FnOnce() -> bool,
) -> Option<tokio::sync::MutexGuard<'_, ()>> {
    let guard = activate_lock.lock().await;
    (!has_live_tab()).then_some(guard)
}

/// Refuse to render a PDF on an engine without Chromium's PDF viewer.
fn render_engine_check(engine: BrowserEngine) -> Result<(), String> {
    match engine {
        BrowserEngine::Chromium => Ok(()),
        other => Err(format!(
            "rendering a PDF needs the chromium engine, which has a PDF viewer; this worker runs \
             {}",
            other.as_str()
        )),
    }
}

/// SIGTERM, a short grace period, then SIGKILL — the sequence that lets a
/// spawned `serve` child write its cookie jar on the way out.
async fn terminate_child(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: plain libc call on the pid of a child this process spawned
        // and still owns (not yet waited on).
        unsafe {
            libc::kill(pid as i32, libc::SIGTERM);
        }
        if tokio::time::timeout(std::time::Duration::from_secs(3), child.wait())
            .await
            .is_ok()
        {
            return;
        }
    }
    let _ = child.kill().await;
}

/// Which CDP connection a live session speaks over. An attached session's
/// own connection is held here for its lifetime: dropping it would close
/// the connection under the page.
enum Backing {
    Shared(Arc<SharedBrowser>),
    Own(Box<tokio::sync::Mutex<Browser>>),
}

/// How long a capture waits for the document a navigation brings, and a
/// navigation for a capture that began before it.
const SWAP_PATIENCE: std::time::Duration = std::time::Duration::from_millis(1500);

/// See `Session::stay`. The page's router doesn't hear of it.
const STAY: &str = "(() => {
  for (const type of ['navigate', 'currententrychange']) {
    globalThis.navigation?.addEventListener(type, (event) => event.stopImmediatePropagation(), {
      capture: true,
      once: true,
    })
  }
  history.replaceState(history.state, '')
})()";

/// A tab's `page_navigation`, held.
type NavigationTurn = tokio::sync::OwnedMutexGuard<()>;

/// A tab with its page open. Everything here is bound to the page and dies
/// with it (a sleeping tab keeps only its `Tab`).
pub struct Session {
    pub id: String,
    pub tab: Arc<Tab>,
    pub headless: bool,
    /// Ownership model deciding what shutdown may destroy; see `SessionKind`.
    pub kind: SessionKind,
    /// Inspection-only session: interaction functions are rejected while
    /// navigation and reads stay available. Immutable for the tab's lifetime.
    pub read_only: bool,
    pub incognito: bool,
    /// The throwaway browser context an incognito page runs in.
    context: Option<Arc<Context>>,
    backing: Backing,
    painting: painting::Painting,
    /// The live viewport the page renders at. Set at launch, then tracked to
    /// the console pane's size by browser::resize (or overridden by the
    /// device toolbar), so the streamed frame fills the pane with no
    /// letterboxing and click coordinates map 1:1.
    pub viewport_width: AtomicU32,
    pub viewport_height: AtomicU32,
    pub latest_frame: Mutex<Option<LatestFrame>>,
    /// The newest frame for the `browser::on-frame-event` pusher (latest
    /// wins). Fed only by `Session::publish_frame`, with the slot above.
    pub(crate) frames: tokio::sync::watch::Sender<Option<LatestFrame>>,
    /// The viewers that ask for each picture (`browser::frame` with a
    /// `viewer_id`), fed with the slot above.
    pub pulls: Pulls,
    /// Whether the page moves or rests, for the viewers in `pulls` whose
    /// moving pictures are light.
    rest: Rest,
    /// Bumped by every `Sessions::expect_fresh_frame`, so only the latest
    /// pending check after a burst of restarts captures.
    fresh_epoch: AtomicU64,
    /// The device scale factor `browser::resize` emulates (f64 bits; 1 as
    /// every page opens), which a captured frame is scaled against.
    device_scale_factor: AtomicU64,
    /// Held by whatever changes the page's device emulation: a resize, a
    /// full-page screenshot, and the worker's own frame capture, whose clip
    /// Chromium applies as a temporary emulation and then rolls back to what
    /// it found. Interleaved, that rollback undid a resize sent meanwhile.
    pub emulation: tokio::sync::Mutex<()>,
    /// Keeps pictures and clicks out of each other's way.
    pose: Pose,
    /// Number of live consumers of the Chromium screencast: each console
    /// viewer and each recording counts as one. The CDP screencast runs
    /// while this is > 0; it starts on the 0->1 transition and stops on
    /// 1->0, so stopping a recording never cuts off a UI viewer (and vice
    /// versa). A watched tab is never put to sleep.
    pub screencast_consumers: std::sync::atomic::AtomicUsize,
    /// When a navigation left the tab's document behind, until the next one
    /// is there; see `leave_document`.
    leaving: tokio::sync::watch::Sender<Option<tokio::time::Instant>>,
    /// Held while the live view opens a capture of the tab.
    capturing: tokio::sync::Mutex<()>,
    live_held: Mutex<Held>,
    /// Console panes watching (screencast consumers minus previews and
    /// recordings): a pane auto-fit is arbitrated on this count only.
    pub pane_viewers: std::sync::atomic::AtomicUsize,
    /// Named viewers holding the screencast through a lease, by viewer id
    /// (`Sessions::join_viewer`). Locked across the acquire or release each
    /// change pairs with, so a viewer's join, renewals, stop and lapse never
    /// interleave.
    viewers: tokio::sync::Mutex<HashMap<String, Viewer>>,
    /// The largest `scale` among `viewers` (f64 bits; 0 while there is
    /// none), read without the lock whenever the screencast (re)starts. A
    /// viewer whose network only takes light pictures counts as 1 at most.
    viewer_scale: AtomicU64,
    /// The same with every viewer at the scale it asked for: what a capture
    /// of the page at rest is taken at.
    sharp_scale: AtomicU64,
    /// Viewers that did not name themselves (the console's panes and
    /// corner previews): each start adds one, each stop takes one back.
    anon_viewers: AtomicUsize,
    /// WebRTC live-view viewers by viewer id. They never touch the CDP
    /// screencast; they keep the tab awake and count as panes.
    streams: tokio::sync::Mutex<Streams>,
    /// `streams.count()`, readable without the lock (sleep and room checks).
    stream_viewers: AtomicUsize,
    /// Frame pixels per CSS pixel the running screencast was started with
    /// (f64 bits); a change of viewers that moves it restarts the cast.
    cast_density: AtomicU64,
    /// The frame-size cap the running screencast was started with (None:
    /// uncapped). Chromium fixes a cap when the cast starts: a start sent to
    /// a running cast keeps the old one, and a resize under it keeps
    /// streaming at the old size, so a change of cap restarts with a stop.
    cast_limits: Mutex<Option<(i64, i64)>>,
    /// Held across every `Page.startScreencast` / `Page.stopScreencast` and
    /// the consumer count it follows, so Chromium's cast always ends up as
    /// the last transition left it: on while anyone holds it.
    pub(crate) cast: tokio::sync::Mutex<()>,
    /// Frames Chromium sent (published or dropped): how the worker tells a
    /// live cast from one Chromium has gone silent on.
    cast_frames: AtomicU64,
    /// The numbers of its screencasts, big and small.
    pub(crate) casts: Casts,
    /// Phone emulation in force (`browser::resize` with `mobile: true`):
    /// touch input and an Android user agent on top of the mobile viewport.
    mobile: AtomicBool,
    /// Set while a `browser::recording` is capturing `frames`.
    pub recording: tokio::sync::Mutex<Option<Recording>>,
    playing_audio: AtomicBool,
    /// Frame pixels per CSS pixel a recording films at (f64 bits; 0 without
    /// one): the screencast gives it that until its end, whoever comes, goes,
    /// or has a slow network.
    filming: AtomicU64,
    pub page: Page,
    /// The field a person types in, for those who watch.
    pub fields: Arc<crate::field::Fields>,
    pub console: Mutex<RingBuffer<ConsoleEntry>>,
    pub network: Mutex<RingBuffer<NetworkEntry>>,
    /// What went wrong on the page it shows.
    pub wrong: Wrongs,
    seq: AtomicU64,
    /// Snapshot/pick refs (`e1`, `p3`, …) → CDP backend node ids. Cleared on
    /// navigation — backend ids do not survive a document swap. Snapshot
    /// refs accumulate (names are tab-monotonic), so a ref from an
    /// earlier snapshot of the same document still resolves to the node it
    /// named instead of colliding with a newer snapshot's numbering.
    pub refs: Mutex<HashMap<String, i64>>,
    /// What refs are, for the person who watches an agent act on them. Cleared
    /// with `refs`.
    elements: Mutex<HashMap<String, Element>>,
    /// This document's `d` ref per DOM node (backend node id → name), so a
    /// node read twice keeps its name. Cleared with `refs` on navigation.
    dom_names: Mutex<HashMap<i64, String>>,
    /// Bumped on every top-document navigation. Snapshots report it so a
    /// caller can tell which document epoch its refs belong to.
    generation: AtomicU64,
    /// Ref-stripped outline lines of the latest snapshot, the baseline for
    /// `browser::snapshot` diff mode. None before the first snapshot and
    /// after a navigation.
    pub snapshot_keys: Mutex<Option<Vec<String>>>,
    /// Requests the page has started and not finished (id → start epoch ms),
    /// so `browser::run` can wait for what an action triggered.
    pub inflight: Mutex<HashMap<String, i64>>,
    /// Notified (`notify_waiters`) whenever `inflight` gains or loses a
    /// request, so the network settle waits on the page, not on a clock.
    pub inflight_changed: tokio::sync::Notify,
    /// Cross-call state for `browser::execute`; lives until the page closes.
    pub exec_state: Mutex<serde_json::Value>,
    /// Serializes explicit navigation, execute, and file-input attachment.
    pub navigation_lock: tokio::sync::Mutex<()>,
    /// Held while chromiumoxide has a `Page.navigate` of this tab in hand;
    /// see `navigate_page`.
    page_navigation: Arc<tokio::sync::Mutex<()>>,
    /// The latest download the main frame began (or the policy refused), so
    /// a navigation that turned into a download ends instead of waiting for
    /// a load that never comes; see `navigate_like_a_browser`.
    download_began: tokio::sync::watch::Sender<Option<BeganDownload>>,
    /// The page of a tab that slept is loading again: who acts on it waits,
    /// whoever woke the tab (`Sessions::activate`).
    pub(crate) restoring: tokio::sync::watch::Sender<bool>,
    /// What the page had when it went to sleep is on its way back into it.
    resuming: AtomicBool,
    /// Loud policy denial captured by the session navigation gate for the
    /// explicit navigation or execute call currently holding the lock.
    navigation_error: Mutex<Option<String>>,
    /// File-input staging directories retained while Chromium may still read
    /// their paths, then removed on stop.
    upload_root: PathBuf,
    upload_dirs: Mutex<Vec<PathBuf>>,
    upload_counter: AtomicU64,
    /// The windows its page opened, until an agent hears of them.
    opened: Mutex<Vec<(tokio::time::Instant, Opened)>>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// The page went and its tasks with it: one that comes later ends at once.
    ended: AtomicBool,
}

impl Session {
    pub fn touch(&self) {
        self.tab.touch();
        self.painting.changed.notify_one();
    }

    /// Tasks that end with the page.
    pub fn keep(&self, more: Vec<tokio::task::JoinHandle<()>>) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
        if self.ended.load(Ordering::Relaxed) {
            return more.iter().for_each(|task| task.abort());
        }
        tasks.extend(more);
    }

    pub fn last_used_ms(&self) -> i64 {
        self.tab.last_used_ms()
    }

    pub fn created_ms(&self) -> i64 {
        self.tab.created_ms
    }

    pub fn clear_navigation_error(&self) {
        *self
            .navigation_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    pub fn record_navigation_error(&self, error: String) {
        let mut slot = self
            .navigation_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(error);
        }
    }

    pub fn take_navigation_error(&self) -> Option<String> {
        self.navigation_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    pub fn viewport(&self) -> (u32, u32) {
        (
            self.viewport_width.load(Ordering::Relaxed),
            self.viewport_height.load(Ordering::Relaxed),
        )
    }

    pub fn set_viewport(&self, width: u32, height: u32) {
        let before = self.viewport();
        self.viewport_width.store(width, Ordering::Relaxed);
        self.viewport_height.store(height, Ordering::Relaxed);
        if let Some(film) = self.tab.film().filter(|_| before != (width, height)) {
            film.is_resized();
        }
    }

    /// The viewport, after a resize that is on its way (not one that a page
    /// which is stuck holds up).
    async fn settled_viewport(&self) -> (u32, u32) {
        let resized = self.emulation.lock();
        let _ = tokio::time::timeout(std::time::Duration::from_millis(500), resized).await;
        self.viewport()
    }

    /// `Page.navigate` the way a browser does it: Chromium commits its own
    /// error page for a network failure or an empty HTTP error response, and
    /// the tab shows that page. The error text is returned for the caller to
    /// report; only a broken CDP connection is an `Err`.
    pub async fn navigate(&self, url: &str) -> Result<Option<String>, String> {
        let turn = self.navigation_turn().await;
        self.navigate_in_turn(url, turn)
            .await
            .map_err(|e| format!("navigation failed: {e}"))
    }

    async fn navigation_turn(&self) -> NavigationTurn {
        self.page_navigation.clone().lock_owned().await
    }

    /// Before the worker sends the tab to another document, or to the same
    /// one again. A capture that begins as a document goes away is lost with
    /// it, and Chromium then holds the tab for it (`CallError::Held`): one on
    /// its way goes first, and the next waits for the new document
    /// (`document_settled`). A phone's first look at a page is that case: its
    /// `resize` changes the mode, and it reloads the page and starts its
    /// stream at once. Nor does a page that asks something let the tab go.
    /// What it gives is kept until the tab is there.
    pub async fn leave_document(&self) -> crate::field::ask::Sent<'_> {
        self.end_asks().await;
        let sent = self.sent_on();
        let _first = tokio::time::timeout(SWAP_PATIENCE, self.capturing.lock()).await;
        self.leaving.send_replace(Some(tokio::time::Instant::now()));
        sent
    }

    /// Back when no navigation of the worker's is between two documents, or
    /// after `SWAP_PATIENCE`: a server can take its time, and what turns out
    /// to be a download or a fragment brings no document.
    async fn document_settled(&self) {
        let mut leaving = self.leaving.subscribe();
        let since = *leaving.borrow();
        if let Some(since) = since {
            let arrived = leaving.wait_for(Option::is_none);
            let _ = tokio::time::timeout_at(since + SWAP_PATIENCE, arrived).await;
        }
    }

    /// The page asked whether to leave it, and stays. chromiumoxide waits 30 s
    /// for the document of a navigation that was called off, and no other goes
    /// out meanwhile. It lets go for a step within the document of a loaded
    /// page: `STAY` is one that changes nothing, and Chromium, asked for its
    /// lifecycle events again, says again that the page is loaded.
    pub async fn stay(&self) {
        self.leaving.send_replace(None);
        let stayed = async {
            if self.page_navigation.try_lock().is_err() {
                let frame = self.page.target_id().inner().clone();
                let mut world = cdp_page::CreateIsolatedWorldParams::new(frame);
                world.world_name = Some("iii-stay".to_string());
                let world = self.page.execute(world).await?;
                let mut step = runtime::EvaluateParams::new(STAY);
                step.context_id = Some(world.result.execution_context_id);
                self.page.execute(step).await?;
            }
            let loaded = cdp_page::SetLifecycleEventsEnabledParams::new(true);
            self.page.execute(loaded).await
        };
        if let Err(error) = stayed.await {
            tracing::debug!(session_id = %self.id, %error, "a navigation that was called off goes on");
        }
    }

    /// `Page.navigate`, handed to chromiumoxide only once it has let go of
    /// the tab's previous one. chromiumoxide runs one navigation per tab and
    /// lets go of it only when it loads or at its own fixed 30 s deadline;
    /// one handed over meanwhile waits in its queue and is sent whenever that
    /// happens, long after a caller that gave up on it has moved on. Dropping
    /// this future before the hand-over sends nothing; after it, the
    /// navigation keeps the tab until chromiumoxide lets go of it.
    async fn navigate_page(&self, url: &str) -> Result<Option<String>, CdpError> {
        let turn = self.navigation_turn().await;
        self.navigate_in_turn(url, turn).await
    }

    async fn navigate_in_turn(
        &self,
        url: &str,
        held: NavigationTurn,
    ) -> Result<Option<String>, CdpError> {
        let sent = self.leave_document().await;
        let page = self.page.clone();
        let params = cdp_page::NavigateParams::new(url);
        let navigation = tokio::spawn(async move {
            let _held = held;
            let navigate = page.execute(params);
            tokio::pin!(navigate);
            // The first poll hands it over: a new sender always has room.
            if let std::task::Poll::Ready(result) = futures::poll!(&mut navigate) {
                return result;
            }
            // The tab's channel keeps order: once this answers, the handler
            // has taken the navigation and started its own 30 s on it.
            let _ = page.url().await;
            let taken = tokio::time::Instant::now();
            let result = navigate.await;
            if matches!(result, Err(CdpError::Timeout)) {
                // This call's own 30 s started as it was sent, a little before
                // the handler's, which holds the tab until it passes and
                // notices that only when it next wakes. Hand the tab on past
                // it: the next navigation's hand-over wakes the handler, which
                // lets go of this one before taking that.
                let released = taken
                    + std::time::Duration::from_millis(
                        chromiumoxide::handler::REQUEST_TIMEOUT + 500,
                    );
                tokio::time::sleep_until(released).await;
            }
            result
        });
        let result = navigation.await.map_err(|_| CdpError::NoResponse)?;
        // From here on it is another page, or the page itself, that asks.
        drop(sent);
        let result = result?;
        Ok(result.result.error_text.clone())
    }

    /// `navigate`, plus the fallback a browser's address bar gives a local
    /// dev server: an `https://` url on a loopback or private host that fails
    /// the TLS handshake (the server speaks plain HTTP) is retried over
    /// `http://` when that scheme is allowed; then the wait for the load.
    /// `budget` bounds the whole call, including the wait for a navigation
    /// the tab is still busy with: past it, or past chromiumoxide's own fixed
    /// 30 s wait for the load, the call reports it timed out, and a
    /// navigation already handed to chromiumoxide goes on in the tab.
    ///
    /// A url that is a file never loads: Chromium hands it to the download
    /// manager and the tab stays on its page. The call ends as soon as the
    /// download begins, with `download` set (see `release_after_download`).
    pub async fn navigate_like_a_browser(
        &self,
        url: &str,
        allow_http: bool,
        budget: std::time::Duration,
    ) -> Result<NavigationOutcome, String> {
        // Subscribed before the navigation goes out, so a download that
        // begins at once is still seen; the document generation tells a
        // download the navigation became from one a newly loaded page began.
        let mut began = self.download_began.subscribe();
        let generation = self.generation();
        let navigation = async {
            let mut error = self.navigate_page(url).await?;
            if let (true, Some(err)) = (allow_http, error.as_deref())
                && let Some(plain) = http_fallback_url(url, err)
            {
                error = self.navigate_page(&plain).await?;
            }
            // An error page is committed already; only a real load waits.
            if error.is_none() {
                let _ = self.page.wait_for_navigation().await;
            }
            Ok(error)
        };
        let download = async {
            loop {
                if began.changed().await.is_err() {
                    return std::future::pending::<BeganDownload>().await;
                }
                let latest = began.borrow_and_update().clone();
                if let Some(download) = latest
                    && self.generation() == generation
                {
                    return download;
                }
            }
        };
        tokio::select! {
            result = tokio::time::timeout(budget, navigation) => match result {
                Ok(Ok(error)) => Ok(NavigationOutcome {
                    error,
                    timed_out: false,
                    download: None,
                }),
                Err(_) | Ok(Err(CdpError::Timeout)) => Ok(NavigationOutcome {
                    error: None,
                    timed_out: true,
                    download: None,
                }),
                Ok(Err(e)) => Err(format!("navigation failed: {e}")),
            },
            download = download => {
                self.release_after_download().await;
                Ok(NavigationOutcome {
                    error: download
                        .refused
                        .then(|| "downloads from this site are blocked by the origin policy".to_string()),
                    timed_out: false,
                    download: Some(download),
                })
            }
        }
    }

    /// chromiumoxide holds a tab's `Page.navigate` until the frame loads a new
    /// document or its own 30 s deadline passes, and queues every later
    /// navigation behind it. A navigation that became a download loads
    /// nothing, so the next address typed would wait out those 30 s. Reloading
    /// the page the tab stayed on gives the frame the new document the
    /// navigation waits for, and the tab is free again at once.
    async fn release_after_download(&self) {
        let _sent = self.leave_document().await;
        let _ = self.page.execute(cdp_page::ReloadParams::default()).await;
    }

    pub fn create_upload_dir(&self) -> Result<PathBuf, String> {
        let in_use = self.asks().folders();
        let mut upload_dirs = self
            .upload_dirs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Its folders are deleted once, under this lock.
        if self.ended.load(Ordering::Relaxed) {
            return Err("the tab is closed".to_string());
        }
        if upload_dirs.len() >= UPLOAD_DIRS_CAP {
            // Those of questions that came to nothing are deleted already.
            upload_dirs.retain(|dir| dir.exists());
        }
        if upload_dirs.len() >= UPLOAD_DIRS_CAP {
            remove_oldest_upload_dir(&mut upload_dirs, &in_use)?;
        }
        let sequence = self.upload_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let owner = format!("{}-{sequence}", self.id);
        let root = &self.upload_root;
        let path = crate::profile::create_private_dir(root)
            .and_then(|()| create_private_dir_in(root, "iii-browser-upload", &owner, temp_nonce()))
            .map_err(|error| format!("create upload staging dir failed: {error}"))?;
        upload_dirs.push(path.clone());
        Ok(path)
    }

    pub fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    pub fn next_pick_ref(&self) -> String {
        format!(
            "p{}",
            self.tab.pick_counter.fetch_add(1, Ordering::Relaxed) + 1
        )
    }

    pub fn resolve_ref(&self, r: &str) -> Option<i64> {
        self.refs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(r)
            .copied()
    }

    /// Resolve an element ref to its backend node id, or the one canonical
    /// "unknown ref" error every ref-taking handler shares. The message is
    /// load-bearing for agent self-correction, so it lives in one place.
    pub fn resolve_ref_or_err(&self, r: &str) -> Result<i64, iii_sdk::errors::Error> {
        self.resolve_ref(r).ok_or_else(|| self.unknown_ref(r))
    }

    /// The canonical "unknown ref" error, also used for `n` refs the page's
    /// element registry no longer holds.
    pub fn unknown_ref(&self, r: &str) -> iii_sdk::errors::Error {
        iii_sdk::errors::Error::Handler(format!(
            "unknown ref '{r}' (document generation {}); refs come from browser::snapshot / \
             browser::elements / browser::dom::read / a pick and die on navigation. Re-read \
             the page, then use a fresh ref.",
            self.generation()
        ))
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// The first `n` element id a new document's registry hands out.
    pub fn next_element_id(&self) -> u64 {
        self.tab.next_element_id.load(Ordering::Relaxed)
    }

    /// Record a registry's next id after a read (ids only move up).
    pub fn saw_element_ids(&self, next: u64) {
        self.tab.next_element_id.fetch_max(next, Ordering::Relaxed);
    }

    /// Requests started at or after `since_ms` that have not finished.
    pub fn pending_requests_since(&self, since_ms: i64) -> usize {
        self.inflight
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .filter(|started| **started >= since_ms)
            .count()
    }

    /// True while the Chromium screencast is running (at least one consumer:
    /// a console viewer and/or a recording).
    pub fn screencast_on(&self) -> bool {
        self.screencast_consumers.load(Ordering::Relaxed) > 0
    }

    /// Someone is watching the tab (a screencast consumer, a recording, or
    /// a WebRTC live-view stream), or the page is waiting for an answer.
    pub fn watched(&self) -> bool {
        self.screencast_on()
            || self.stream_viewers.load(Ordering::Relaxed) > 0
            || self.fields.asks.pending()
    }

    pub(crate) fn questions_changed(&self) {
        self.tab.rearm_idle();
        self.painting.changed.notify_one();
    }

    /// The tab's streams changed (held lock).
    fn note_streams(&self, streams: &Streams) {
        let count = streams.count();
        if self.stream_viewers.swap(count, Ordering::Relaxed) != count {
            self.tab.rearm_idle();
            self.painting.changed.notify_one();
        }
        let opening = streams.opening.keys().map(|id| (id.clone(), String::new()));
        let open = streams.open.iter();
        let open = open.map(|(id, viewer)| (id.clone(), viewer.stream_id.clone()));
        self.fields.streams_are(opening.chain(open).collect());
    }

    /// At least one WebRTC live-view stream watches the tab.
    pub fn streamed(&self) -> bool {
        self.stream_viewers.load(Ordering::Relaxed) > 0
    }

    /// The page's CDP target id (what the live-view host captures).
    pub fn target_id(&self) -> String {
        self.page.target_id().inner().clone()
    }

    /// The shared browser this page lives in (None for attached browsers).
    pub fn shared_browser(&self) -> Option<Arc<SharedBrowser>> {
        match &self.backing {
            Backing::Shared(shared) => Some(shared.clone()),
            Backing::Own(_) => None,
        }
    }

    /// Record the device scale factor `browser::resize` just emulated.
    pub fn set_device_scale_factor(&self, dpr: f64) {
        self.device_scale_factor
            .store(dpr.to_bits(), Ordering::Relaxed);
    }

    /// The device scale factor the tab was given: what its screenshots come at.
    pub fn asked_ratio(&self) -> f64 {
        f64::from_bits(self.device_scale_factor.load(Ordering::Relaxed))
    }

    /// The one its page is emulated at.
    pub fn page_ratio(&self) -> f64 {
        self.one_ratio().unwrap_or_else(|| self.asked_ratio())
    }

    /// The one all pages of its browser are held to, where there is one.
    pub fn one_ratio(&self) -> Option<f64> {
        match &self.backing {
            Backing::Shared(shared) => shared.one_ratio.get().copied(),
            Backing::Own(_) => None,
        }
    }

    /// The device-metrics override the tab is meant to have: its viewport,
    /// device scale factor and phone mode, as `browser::resize` last set
    /// them (or as the page opened).
    pub fn device_metrics(&self) -> cdp_emulation::SetDeviceMetricsOverrideParams {
        let (width, height) = self.viewport();
        cdp_emulation::SetDeviceMetricsOverrideParams::new(
            i64::from(width),
            i64::from(height),
            self.page_ratio(),
            self.is_mobile(),
        )
    }

    /// Hand a frame to viewers as the newest: the next `frame_seq`, the
    /// `browser::frame` slot, and the `browser::on-frame-event` push. The one
    /// way a frame goes out, for the screencast pump and the worker's own
    /// capture alike; numbered under the slot's lock so the slot and the
    /// push only ever move forward.
    async fn publish_frame(
        &self,
        frame: Arc<ScreencastFrameEvent>,
        density: f64,
        url: String,
    ) -> LatestFrame {
        let latest = {
            let mut slot = self.latest_frame.lock().unwrap_or_else(|p| p.into_inner());
            let latest = self.numbered(frame, density, url);
            *slot = Some(latest.clone());
            self.frames.send_replace(Some(latest.clone()));
            latest
        };
        let now = tokio::time::Instant::now();
        if !self.light_cast() {
            self.rest.sharp_picture(now);
            self.pulls.offer(&latest);
        } else if self
            .rest
            .light_picture(latest.frame.data.as_ref(), now)
            .await
        {
            self.pulls.offer(&latest);
        }
        latest
    }

    /// A screencast is about to start: the page went on unseen since the last
    /// one, whose pictures would show it as it was.
    fn forget_pictures(&self) {
        *self.latest_frame.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.pulls.forget();
        self.rest.forget();
    }

    fn numbered(&self, frame: Arc<ScreencastFrameEvent>, density: f64, url: String) -> LatestFrame {
        LatestFrame {
            frame,
            seq: self.tab.next_frame_seq(),
            timestamp: now_ms(),
            density,
            url,
        }
    }

    /// Whether the running screencast is lighter than its viewers want, so
    /// that a page at rest is captured for them (`crate::sharp`).
    fn light_cast(&self) -> bool {
        self.cast_frame_density() + 0.01 < self.sharp_density()
    }

    /// The newest `frame_seq` this tab gave a frame.
    pub fn latest_seq(&self) -> u64 {
        self.tab.latest_frame_seq()
    }

    /// The newest picture of the screencast.
    pub(crate) fn newest_frame(&self) -> Option<LatestFrame> {
        let slot = self.latest_frame.lock().unwrap_or_else(|p| p.into_inner());
        slot.clone()
    }

    /// Whether a frame of the current viewport has gone out, newer than
    /// `since` when given. A tab in the user's own browser (attach) is not
    /// sized by the worker, so any frame counts there.
    pub(crate) fn has_fresh_frame(&self, since: Option<u64>) -> bool {
        let slot = self.latest_frame.lock().unwrap_or_else(|p| p.into_inner());
        let Some(latest) = slot.as_ref() else {
            return false;
        };
        since.is_none_or(|since| latest.seq > since)
            && (!matches!(self.backing, Backing::Shared(_))
                || (latest.width(), latest.height()) == self.viewport())
    }

    /// The visible viewport as a frame like the screencast's: a JPEG at
    /// `density`, described in CSS pixels. Refused (to be
    /// tried again) while the page still lays out at another size than the
    /// viewport the worker set: a picture of the old size must never go out
    /// as a frame of the new one. With the URL of the page that it is of.
    pub(crate) async fn capture_frame(
        &self,
        quality: i64,
        density: f64,
    ) -> Result<(ScreencastFrameEvent, String), String> {
        // First, as a click that this waits for may scroll the page, or leave it.
        let posing = self.pose(Some(density)).await;
        let url = self.tab.url();
        let metrics = self
            .page
            .execute(cdp_page::GetLayoutMetricsParams::default())
            .await
            .map_err(|e| format!("layout metrics: {e}"))?
            .result;
        let visual = &metrics.css_visual_viewport;
        if let Backing::Shared(_) = &self.backing {
            let (width, height) = self.viewport();
            let laid_out = (
                visual.client_width * visual.scale,
                visual.client_height * visual.scale,
            );
            // A headful window draws scrollbars inside the viewport.
            let slack = if self.headless { 1.0 } else { 24.0 };
            if (laid_out.0 - f64::from(width)).abs() > slack
                || (laid_out.1 - f64::from(height)).abs() > slack
            {
                return Err(format!(
                    "the page still lays out at {:.0}x{:.0}, not {width}x{height}",
                    laid_out.0, laid_out.1
                ));
            }
        }
        let (width, height, scale) = match &self.backing {
            // The clip is in document pixels and comes out at its size times
            // `scale` times the emulated device scale factor.
            Backing::Shared(_) => {
                let (width, height) = self.viewport();
                (
                    f64::from(width),
                    f64::from(height),
                    density * visual.scale / self.page_ratio().max(0.1),
                )
            }
            Backing::Own(_) => (
                (visual.client_width * visual.scale).round(),
                (visual.client_height * visual.scale).round(),
                visual.scale,
            ),
        };
        let clip = cdp_page::Viewport {
            x: visual.page_x,
            y: visual.page_y,
            width: visual.client_width,
            height: visual.client_height,
            scale,
        };
        let params = cdp_page::CaptureScreenshotParams::builder()
            .format(cdp_page::CaptureScreenshotFormat::Jpeg)
            .quality(quality)
            .clip(clip)
            .from_surface(true)
            .capture_beyond_viewport(false)
            .optimize_for_speed(true)
            .build();
        // The JPEG comes out at the clip times its scale times the emulated
        // device scale factor: `density` CSS-pixel multiples in the worker's
        // own browser. The bigger it is, the longer Chromium takes.
        let out_scale = match &self.backing {
            Backing::Shared(_) => density * visual.scale,
            Backing::Own(_) => visual.scale,
        };
        let limit =
            capture_timeout(visual.client_width * out_scale * visual.client_height * out_scale);
        let shot = tokio::time::timeout(limit, self.page.execute(params))
            .await
            .map_err(|_| format!("capture timed out after {limit:?}"))?
            .map_err(|e| format!("capture: {e}"))?;
        drop(posing);
        let frame = ScreencastFrameEvent {
            data: shot.result.data.clone(),
            metadata: cdp_page::ScreencastFrameMetadata {
                offset_top: 0.0,
                page_scale_factor: visual.scale,
                device_width: width,
                device_height: height,
                scroll_offset_x: visual.page_x,
                scroll_offset_y: visual.page_y,
                timestamp: None,
            },
            session_id: 0,
        };
        // The same check the pump makes of Chromium's own frames.
        let data: &str = frame.data.as_ref();
        let bytes = STANDARD.decode(data).map_err(|e| format!("capture: {e}"))?;
        if !self.frame_fits(&frame, &bytes, density) {
            return Err("the capture came out at another size than its viewport".to_string());
        }
        Ok((frame, url))
    }

    /// Whether a frame's JPEG is the picture its metadata names. In the
    /// worker's own headless browser the size is known: the viewport in CSS
    /// pixels times `density` (±2 px for Chromium's rounding), so a frame
    /// rendered at the previous size, or squeezed into it, never passes.
    /// Elsewhere (a headful window, a browser the worker did not launch,
    /// whose pixel density it does not know) the aspect must match within 2%,
    /// and it must not be a late one of the thumbnails' (`Casts::left_by_small`).
    fn frame_fits(&self, frame: &ScreencastFrameEvent, jpeg: &[u8], density: f64) -> bool {
        let known = matches!(self.backing, Backing::Shared(_)) && self.headless;
        let size = jpeg_size(jpeg);
        if !known {
            let page = frame.metadata.device_width * density;
            return frame_matches_metadata(frame, jpeg)
                && size.is_none_or(|(width, _)| !self.casts.left_by_small(width, page));
        }
        let Some((width, height)) = size else {
            return false;
        };
        let expected = |css: f64| (css * density).ceil();
        let near = |a: f64, b: f64| (a - b).abs() <= 2.0;
        let (css_width, css_height) = (frame.metadata.device_width, frame.metadata.device_height);
        // While a screenshot is scaled back from the browser's ratio, so is the
        // page: a frame of then fits itself, and not the tab.
        let the_tabs = self.one_ratio().is_none() || {
            let (width, height) = self.viewport();
            near(css_width, f64::from(width)) && near(css_height, f64::from(height))
        };
        the_tabs
            && near(f64::from(width), expected(css_width))
            && near(f64::from(height), expected(css_height))
    }

    /// The density the running screencast's frames come at: the one it was
    /// started with when capped, CSS pixels otherwise.
    fn cast_frame_density(&self) -> f64 {
        if self
            .cast_limits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
        {
            f64::from_bits(self.cast_density.load(Ordering::Relaxed))
        } else {
            1.0
        }
    }

    /// `Page.startScreencast` at the density the viewers call for
    /// (`Session::frame_limits`), remembered so a change of viewers that
    /// moves it can restart the cast. Called with `cast` held.
    async fn start_cast(&self, quality: i64) -> Result<(), CdpError> {
        let (density, limits) = self.frame_limits();
        let mut params = cdp_page::StartScreencastParams::builder()
            .format(cdp_page::StartScreencastFormat::Jpeg)
            .quality(quality)
            .every_nth_frame(1);
        if let Some((max_width, max_height)) = limits {
            params = params.max_width(max_width).max_height(max_height);
        }
        self.casts.start(&self.page, params.build()).await?;
        self.cast_density
            .store(density.to_bits(), Ordering::Relaxed);
        *self.cast_limits.lock().unwrap_or_else(|p| p.into_inner()) = limits;
        Ok(())
    }

    /// Start a running screencast again for the current viewport and
    /// viewers (`force_stop`: from scratch). Called with `cast` held. A
    /// start sent to the running cast is enough when the frame cap stays
    /// (and pushes a fresh frame); a new cap only takes with a stop first.
    /// A stop and start right at a navigation's commit can leave Chromium
    /// sending nothing at all, so a navigation, whose cap never changes,
    /// never stops the cast.
    async fn restart_cast(&self, quality: i64, force_stop: bool) {
        let running = *self.cast_limits.lock().unwrap_or_else(|p| p.into_inner());
        if force_stop || running != self.frame_limits().1 {
            let _ = self
                .page
                .execute(cdp_page::StopScreencastParams::default())
                .await;
        }
        let _ = self.start_cast(quality).await;
    }

    /// Whether anyone still watches the live view: a console pane or
    /// preview, or a named viewer (a recording is not a viewer).
    pub async fn has_viewers(&self) -> bool {
        self.anon_viewers.load(Ordering::Relaxed) > 0 || !self.viewers.lock().await.is_empty()
    }

    /// The engine of the browser this page lives in: the one the shared
    /// process launched with (a later config change waits for the next
    /// launch), or Chromium for an attached tab of the user's own browser.
    pub fn engine(&self) -> BrowserEngine {
        match &self.backing {
            Backing::Shared(shared) => shared.engine,
            Backing::Own(_) => BrowserEngine::Chromium,
        }
    }

    /// True while `browser::resize` keeps the page in phone emulation.
    pub fn is_mobile(&self) -> bool {
        self.mobile.load(Ordering::Relaxed)
    }

    /// Record the largest `scale` among the named viewers (held lock).
    fn note_viewer_scale(&self, viewers: &HashMap<String, Viewer>) {
        let sharp = viewers.values().map(|v| v.scale).fold(0.0, f64::max);
        let largest = viewers
            .iter()
            .map(|(id, v)| match self.pulls.light(id) {
                true => v.scale.min(1.0),
                false => v.scale,
            })
            .fold(0.0, f64::max);
        self.sharp_scale.store(sharp.to_bits(), Ordering::Relaxed);
        self.viewer_scale
            .store(largest.to_bits(), Ordering::Relaxed);
        self.fields.viewers_are(viewers.keys());
    }

    /// The density the named viewers asked for, held like the cast's.
    fn sharp_density(&self) -> f64 {
        match &self.backing {
            Backing::Shared(shared) => {
                f64::from_bits(self.sharp_scale.load(Ordering::Relaxed)).min(shared.frame_density)
            }
            Backing::Own(_) => 0.0,
        }
    }

    /// What a recording beginning now films at: what the page's viewers asked
    /// for, by video too, and at least 1.
    async fn film_density(&self) -> f64 {
        let streams = self.streams.lock().await;
        streams
            .open
            .values()
            .map(|viewer| viewer.density)
            .fold(self.sharp_density().max(1.0), f64::max)
    }

    /// The frame density a (re)started screencast should stream at, and
    /// the frame-size cap that gives it. The density is the largest named
    /// viewer's `scale` (or a recording's) held to the launch `frame_density` (and to at least
    /// 1 while a console viewer also watches), or 1 with no named viewer.
    /// No cap keeps Chromium's own frame, the viewport in CSS pixels, which
    /// is all a browser launched at `frame_density` 1 paints; a page in a
    /// browser the worker did not launch (attach) always streams as that
    /// browser paints it.
    fn frame_limits(&self) -> (f64, Option<(i64, i64)>) {
        let Backing::Shared(shared) = &self.backing else {
            return (1.0, None);
        };
        let named = f64::from_bits(self.viewer_scale.load(Ordering::Relaxed))
            .max(f64::from_bits(self.filming.load(Ordering::Relaxed)));
        let density = if named > 0.0 {
            let floor = if self.anon_viewers.load(Ordering::Relaxed) > 0 {
                1.0
            } else {
                0.0
            };
            named.max(floor).min(shared.frame_density)
        } else {
            1.0
        };
        if shared.frame_density <= 1.0 && density >= 1.0 {
            return (density, None);
        }
        let (width, height) = self.viewport();
        let cap = |css: u32| (f64::from(css) * density).ceil() as i64;
        (density, Some((cap(width), cap(height))))
    }

    /// Merge new snapshot refs into the table. Names are session-monotonic
    /// so this never overwrites an older snapshot's names; the safety valve
    /// clears everything if the table grows past `MAX_REFS` (subsequent old
    /// refs then fail closed as unknown).
    pub fn append_refs(&self, map: HashMap<String, i64>) {
        let mut refs = self.refs.lock().unwrap_or_else(|p| p.into_inner());
        if refs.len().saturating_add(map.len()) > MAX_REFS {
            refs.clear();
            // A cached `d` name must never outlive its entry in `refs`.
            self.dom_names
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
        }
        refs.extend(map);
    }

    /// The `d` ref for a DOM node: one name per node for the document's
    /// life, numbered from the tab's counter so a name never comes back for
    /// another node (on another page, or after the tab wakes).
    pub fn dom_ref(&self, backend_node_id: i64) -> String {
        let mut names = self.dom_names.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(name) = names.get(&backend_node_id) {
            return name.clone();
        }
        let name = format!(
            "d{}",
            self.tab.dom_counter.fetch_add(1, Ordering::Relaxed) + 1
        );
        names.insert(backend_node_id, name.clone());
        drop(names);
        self.add_ref(name.clone(), backend_node_id);
        name
    }

    pub fn add_ref(&self, r: String, backend_node_id: i64) {
        self.refs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(r, backend_node_id);
    }

    /// Navigation invalidation: refs die, the diff baseline dies, and the
    /// document generation advances. `exec_state` survives — it is session
    /// state, not document state.
    fn clear_refs(&self) {
        self.refs.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.elements
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.dom_names
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        *self.snapshot_keys.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.leaving.send_replace(None);
    }

    pub fn push_console(&self, entry: ConsoleEntry) {
        self.console
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(entry);
    }

    fn recent_errors(&self) -> Vec<String> {
        let buf = self.console.lock().unwrap_or_else(|p| p.into_inner());
        let mut errors: Vec<String> = buf
            .iter()
            .filter(|e| e.level == "error" || e.level == "exception")
            .map(|e| e.text.clone())
            .collect();
        let keep = errors.len().saturating_sub(RECENT_ERRORS_IN_PICK);
        errors.drain(..keep);
        errors
    }

    /// Release what the worker holds for this page without talking to
    /// Chromium: finalize a recording, stop the event pumps, drop upload
    /// staging. Enough on its own when the browser is already gone.
    async fn detach(&self) {
        // Named viewers hold nothing past the page: their consumers die with
        // it. A renewal after a wake joins the new page afresh.
        let leased = {
            let mut viewers = self.viewers.lock().await;
            let count = viewers.len();
            viewers.clear();
            count
        };
        self.pulls.close();
        if leased > 0 {
            tracing::info!(session_id = %self.id, viewers = leased, "page closed; dropped its leased screencast viewers");
        }
        // Live-view streams end with the page too (the capture of a closed
        // tab ends, and the host closes its connections on its own).
        let streams = {
            let mut streams = self.streams.lock().await;
            let count = streams.count();
            *streams = Streams::default();
            self.note_streams(&streams);
            count
        };
        if streams > 0 {
            tracing::info!(session_id = %self.id, streams, "page closed; dropped its live-view streams");
        }
        // Finish any recording first: its video is kept like one stopped by
        // hand, and the wait is bounded there.
        let recording = self.recording.lock().await.take();
        if let Some(recording) = recording
            && let Err(error) = recording.close().await
        {
            tracing::warn!(session_id = %self.id, %error, "the page closed under a recording");
        }
        {
            let mut tasks = self.tasks.lock().unwrap_or_else(|p| p.into_inner());
            self.ended.store(true, Ordering::Relaxed);
            tasks.drain(..).for_each(|task| task.abort());
        }
        self.wrong.forget();
        self.asks().end();
        self.remove_upload_dirs();
    }

    fn remove_upload_dirs(&self) {
        for dir in self
            .upload_dirs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .drain(..)
        {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Close the page. Launched: close the tab's target (and its incognito
    /// context) in the shared browser, which stays up for the other tabs.
    /// Attached: close only a tab the session itself created; an adopted
    /// user tab is released untouched, and the user's browser process is
    /// never closed. Idempotent at the caller level: `Sessions` removes the
    /// session from the live map first, so a second stop never reaches here.
    pub async fn shutdown(&self) {
        self.detach().await;
        match (&self.backing, self.kind) {
            (Backing::Shared(shared), SessionKind::Launched) => {
                let browser = shared.browser.lock().await;
                let target = self.page.target_id().clone();
                if let Err(e) = browser
                    .execute(cdp_target::CloseTargetParams::new(target))
                    .await
                {
                    tracing::debug!(session_id = %self.id, error = %e, "tab close failed");
                }
                if let Some(context) = &self.context {
                    context.leave(&browser).await;
                }
            }
            (Backing::Own(browser), SessionKind::Attached { owns_page: true }) => {
                let target = self.page.target_id().clone();
                if let Err(e) = browser
                    .lock()
                    .await
                    .execute(cdp_target::CloseTargetParams::new(target))
                    .await
                {
                    tracing::debug!(session_id = %self.id, error = %e, "tab close failed");
                }
            }
            _ => {}
        }
    }
}

/// A per-tab proxy is set on a CDP browser context, which only Chromium
/// takes; refuse it on any other engine.
pub fn proxy_engine_check(engine: BrowserEngine) -> Result<(), String> {
    if engine != BrowserEngine::Chromium {
        return Err(format!(
            "a per-tab proxy needs the chromium engine; this browser runs {}",
            engine.as_str()
        ));
    }
    Ok(())
}

/// What `Sessions::open` takes to make a tab.
#[derive(Debug, Default, Clone)]
pub struct OpenRequest {
    pub url: Option<String>,
    /// Applies when this open launches the browser process; a running
    /// browser keeps its mode.
    pub headful: Option<bool>,
    pub read_only: bool,
    pub incognito: bool,
    /// The id of a profile other than the default one; checked by
    /// `Sessions::profile_to_open`.
    pub profile: Option<String>,
    pub ttl_ms: Option<u64>,
    /// Incognito tabs only; checked by `sessions::check_proxy`.
    pub proxy: Option<TabProxy>,
    /// See `Tab::conversation_id`.
    pub conversation_id: Option<String>,
    /// An agent opens it: the page is its own from the start.
    pub by_agent: bool,
}

/// The browser: the tab list, the live pages, the Chromium process of each
/// profile in use, and everything a pump task needs.
pub struct Sessions {
    pub(crate) render_slots: RenderSlots,
    /// Draws other people's documents, in browsers apart from this one.
    pub html_renderer: Renderer,
    /// Every tab in strip order, live or asleep.
    tabs: Mutex<Vec<Arc<Tab>>>,
    /// Tabs with a page open, by id.
    live: Mutex<HashMap<String, Arc<Session>>>,
    counter: AtomicU64,
    browsers: browsers::Browsers,
    own_ports: own_browsers::Ports,
    /// Outside every profile. Known even while a private tab closes and
    /// its files are still being removed.
    temporary_uploads: PathBuf,
    /// The browser profiles there are.
    pub profiles: Profiles,
    /// The ids of the tabs that were closed to agents when they closed, and of
    /// their handoffs; see `hidden_from_agents`.
    unseen_by_agents: Mutex<std::collections::HashSet<String>>,
    /// Windows that sites opened, on their way to be tabs.
    windows: Windows,
    /// Serializes wake-ups so two calls on one sleeping tab open one page.
    activate_lock: tokio::sync::Mutex<()>,
    /// Target ids of user tabs currently adopted by a session. Adoption is
    /// exclusive: a tab in this set cannot be adopted again until its
    /// session stops.
    adopted_targets: Mutex<std::collections::HashSet<String>>,
    /// Who has each page.
    holding: holds::Holding,
    /// No more browsers start once shutdown begins.
    stopping: AtomicBool,
    steps_to_tell: steps::ToTell,
    /// Resolved `config.data_dir`, fixed at startup: the profile, the
    /// downloads, and `tabs.json` live under it.
    pub data_dir: PathBuf,
    /// The recordings kept under `data_dir`.
    pub recordings: Arc<Library>,
    /// The thumbnails of the tabs, and what is kept of them under `data_dir`.
    pub previews: Previews,
    /// Kept while `tabs.json` is written.
    saving: Mutex<()>,
    pub config: SharedConfig,
    pub emitter: Arc<Emitter>,
    pub iii: Arc<iii_sdk::IIIClient>,
}

impl Sessions {
    pub fn new(
        config: SharedConfig,
        emitter: Arc<Emitter>,
        iii: Arc<iii_sdk::IIIClient>,
    ) -> Arc<Self> {
        let data_dir = iii_worker_paths::resolve_path(&config.load().data_dir);
        let sessions = Arc::new(Self {
            render_slots: RenderSlots::new(config.load().render_pdf_max_concurrent),
            html_renderer: Renderer::default(),
            tabs: Mutex::new(Vec::new()),
            live: Mutex::new(HashMap::new()),
            counter: AtomicU64::new(0),
            browsers: browsers::Browsers::default(),
            own_ports: own_browsers::Ports::default(),
            temporary_uploads: std::env::temp_dir().join(format!(
                "iii-browser-upload-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            )),
            profiles: Profiles::load(
                data_dir.join("profiles.json"),
                &data_dir.join(profiles::OWN_PROFILES),
            ),
            unseen_by_agents: Mutex::new(std::collections::HashSet::new()),
            windows: Windows::default(),
            activate_lock: tokio::sync::Mutex::new(()),
            adopted_targets: Mutex::new(std::collections::HashSet::new()),
            holding: holds::Holding::default(),
            saving: Mutex::new(()),
            stopping: AtomicBool::new(false),
            steps_to_tell: steps::teller(emitter.clone()),
            recordings: Library::open(&data_dir, config.clone(), emitter.clone()),
            previews: Previews::new(&data_dir),
            data_dir,
            config,
            emitter,
            iii,
        });
        // Before anything is added to it: whoever can read this folder is signed
        // in wherever its tabs are.
        let exposed = crate::profile::make_private(
            &sessions.data_dir,
            &sessions.login_dirs(),
            &sessions.other_files(),
        );
        if let Some(reason) = &exposed.kept_open {
            tracing::warn!(
                data_dir = %sessions.data_dir.display(),
                reason,
                "the browser's data_dir is not a folder of its own; only what the worker keeps in \
                 it was made private"
            );
        }
        if let Some((path, error)) = &exposed.first {
            tracing::warn!(
                data_dir = %sessions.data_dir.display(),
                paths = exposed.count,
                first = %path.display(),
                error,
                "other users of this machine may read the browser's logins: access could not be \
                 taken away"
            );
        }
        // One a killed worker left behind holds memory and open pages until
        // the next launch would trip over it.
        for profile in sessions.chromium_dirs() {
            if reap_orphan_chromium(&profile, true) {
                tracing::warn!("ended a Chromium that an earlier worker left running");
            }
        }
        sessions.restore();
        sessions
            .previews
            .sweep(&sessions.config.load(), &sessions.list_tabs());
        for tab in sessions.list_tabs() {
            if !sessions.open_to_agents(&tab) {
                sessions.close_to_agents(&tab.id);
            }
            sessions.arm_expiry(&tab);
        }
        sessions.spawn_viewer_reaper();
        sessions.spawn_holds_keeper();
        sessions.recordings.spawn_keeper();
        sessions
    }

    /// Start the tab's `ttl_ms` timer: it sleeps until the tab's own
    /// expiry and closes it then (an already-expired restored tab closes
    /// at once), or once the person who has it is done (`Holds::stays`).
    /// Nothing to do for a tab without a lifetime, or outside a runtime
    /// (unit tests that only build the registry).
    fn arm_expiry(self: &Arc<Self>, tab: &Arc<Tab>) {
        let Some(ttl_ms) = tab.ttl_ms else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let due_ms = tab.created_ms.saturating_add(ttl_ms as i64);
        let at = tokio::time::Instant::now()
            + std::time::Duration::from_millis(due_ms.saturating_sub(now_ms()).max(0) as u64);
        let sessions = Arc::downgrade(self);
        let id = tab.id.clone();
        let timer = runtime.spawn(async move {
            tokio::time::sleep_until(at).await;
            while let Some(sessions) = Self::when_it_may_expire(&sessions, &id).await {
                tracing::info!(session_id = %id, "closing expired tab");
                let id = id.clone();
                // On its own task: closing the tab aborts this timer. It goes on
                // when a person took the page just now.
                let _ = tokio::spawn(async move { sessions.stop(&id, "expired").await }).await;
            }
        });
        if let Some(previous) = tab
            .expiry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(timer)
        {
            previous.abort();
        }
    }

    /// `inactive_after_ms` may have changed: every live tab's idle timer
    /// re-reads its deadline. Called by the configuration-change handler.
    pub fn config_changed(&self) {
        self.render_slots
            .resize(self.config.load().render_pdf_max_concurrent);
        self.recordings.config_changed();
        self.previews.sweep(&self.config.load(), &self.list_tabs());
        for tab in self.list_tabs() {
            tab.rearm_idle();
        }
    }

    /// What in `data_dir` holds logins: one folder per engine, and the one the
    /// profiles beside the default are in.
    pub fn login_dirs(&self) -> [PathBuf; 4] {
        [
            self.profile_dir(),
            self.lightpanda_dir(),
            self.obscura_dir(),
            self.own_profiles_dir(),
        ]
    }

    /// The rest of what the worker keeps in `data_dir`.
    pub fn other_files(&self) -> [PathBuf; 7] {
        [
            self.downloads_dir(),
            self.uploads_dir_of(DEFAULT_ID),
            self.recordings.dir().to_path_buf(),
            self.data_dir.join("previews"),
            self.store_path(),
            self.profile_tabs_path(),
            self.data_dir.join("profiles.json"),
        ]
    }

    /// The default profile's folder.
    pub fn profile_dir(&self) -> PathBuf {
        self.data_dir.join("profile")
    }

    /// Lightpanda's profile: `cookies.json`, loaded at launch and written
    /// at exit (`--cookie` / `--cookie-jar`). Kept apart from Chromium's
    /// profile since the formats share nothing.
    fn lightpanda_dir(&self) -> PathBuf {
        self.data_dir.join("lightpanda")
    }

    /// Obscura's profile: its `--storage-dir` (it keeps `cookies.json`
    /// there), apart from Chromium's and Lightpanda's.
    fn obscura_dir(&self) -> PathBuf {
        self.data_dir.join("obscura")
    }

    fn downloads_dir(&self) -> PathBuf {
        self.data_dir.join("downloads")
    }

    fn store_path(&self) -> PathBuf {
        self.data_dir.join("tabs.json")
    }

    /// Load the regular tabs saved by the previous run, asleep; the first
    /// call on one opens its page again.
    fn restore(&self) {
        let store = self.read_saved_tabs();
        let mut max_slot = store.next_slot;
        let mut tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
        for record in store.tabs {
            if let Some(slot) = record
                .id
                .strip_prefix('b')
                .and_then(|n| n.parse::<u64>().ok())
            {
                max_slot = max_slot.max(slot);
            }
            let downloads_dir = self.downloads_dir_of(record.profile.as_deref());
            if let Some(kept) = record.kept {
                self.restore_hold(&record.id, kept);
            }
            tabs.push(Arc::new(Tab {
                id: record.id,
                incognito: false,
                read_only: record.read_only,
                profile: record.profile,
                asleep_because: Mutex::new(None),
                opening: tokio::sync::Mutex::new(()),
                saved_page: Mutex::new(None),
                attached: false,
                created_ms: record.created_ms,
                ttl_ms: record.ttl_ms,
                last_used_ms: AtomicU64::new(now_ms() as u64),
                activity: tokio::sync::Notify::new(),
                expiry: Mutex::new(None),
                start: tokio::sync::Mutex::default(),
                frame_seq: AtomicU64::new(0),
                field_rev: AtomicU64::new(0),
                ref_counter: AtomicU64::new(0),
                pick_counter: AtomicU64::new(0),
                next_element_id: AtomicU64::new(1),
                dom_counter: AtomicU64::new(0),
                film: Mutex::default(),
                steps: Mutex::default(),
                address: Mutex::new(Address::of(record.url)),
                title: Mutex::new(record.title),
                // Older versions kept an icon's address when they could not
                // read the icon itself.
                favicon: Mutex::new(shown_icon(&record.favicon).to_string()),
                history: Mutex::new(record.history),
                nav: Mutex::new(record.nav),
                downloads: Mutex::new(Vec::new()),
                early_ends: Mutex::new(VecDeque::new()),
                downloads_dir: Some(downloads_dir),
                proxy: None,
                window: record.window,
                conversation_id: record.conversation_id,
            }));
        }
        self.counter.store(max_slot, Ordering::Relaxed);
        tracing::info!(tabs = tabs.len(), "restored tabs");
    }

    /// Write the regular tabs to `tabs.json` (atomically: temp file + rename).
    /// False when it can't be written.
    pub fn persist(&self) -> bool {
        // The newest is written last.
        let _saving = self.saving.lock().unwrap_or_else(|p| p.into_inner());
        let store = TabStore {
            next_slot: self.counter.load(Ordering::Relaxed),
            tabs: self
                .list_tabs()
                .iter()
                .filter(|tab| tab.persists())
                .map(|tab| tab.record(self.kept(tab)))
                .collect(),
        };
        let result = self.save_tabs(store);
        if let Err(e) = &result {
            tracing::warn!(data_dir = %self.data_dir.display(), error = %e, "saving tabs failed");
        }
        result.is_ok()
    }

    pub fn tab(&self, id: &str) -> Option<Arc<Tab>> {
        self.tabs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|t| t.id == id)
            .cloned()
    }

    /// Every tab in strip order.
    pub fn list_tabs(&self) -> Vec<Arc<Tab>> {
        self.tabs.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The live session for a tab, None while it sleeps or is unknown.
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    /// Live sessions, sorted by id.
    pub fn live_sessions(&self) -> Vec<Arc<Session>> {
        let mut sessions: Vec<_> = self
            .live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect();
        sessions.sort_by(|a, b| a.id.cmp(&b.id));
        sessions
    }

    pub fn live_count(&self) -> usize {
        self.live.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    fn next_id(&self) -> String {
        format!("b{}", self.counter.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// Open a new tab: create its record, open its page, and (when asked)
    /// navigate it. An origin-policy denial closes the tab again and fails
    /// the open; a network-level failure leaves Chromium's error page in the
    /// tab and is reported through `open_error`, and a load still running
    /// after the default navigation timeout keeps the tab and reports
    /// `timed_out`.
    pub async fn open(
        self: &Arc<Self>,
        request: OpenRequest,
    ) -> Result<(Arc<Session>, Option<String>, bool), String> {
        let downloads_dir = if request.incognito {
            None
        } else {
            let dir = self.downloads_dir_of(request.profile.as_deref());
            if request.profile.is_none() {
                let _ = crate::profile::create_private_dir(&dir);
            }
            Some(dir)
        };
        let id = self.next_id();
        let downloads_dir = match downloads_dir {
            Some(dir) => Some(dir),
            None => create_private_temp_dir("iii-browser-dl", &id, temp_nonce()).ok(),
        };
        let tab = Arc::new(Tab::new(&id, &request, downloads_dir));
        let _opening = tab.opening.lock().await;
        self.tabs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(tab.clone());
        self.persist();
        self.arm_expiry(&tab);

        let session = match self.wake(&tab, request.headful, false).await {
            Ok((session, _)) => session,
            Err(error) => {
                self.stop(&id, "stopped").await;
                return Err(error);
            }
        };
        // Told once its page is there: before, it would look asleep.
        if request.by_agent {
            self.tab_opened_by(&id, &request.conversation_id);
        }
        let mut open_error = None;
        let mut timed_out = false;
        if let Some(url) = request.url.as_deref() {
            let step = request.by_agent.then(|| {
                let doing = Doing::Navigate(url.to_string());
                self.agent_does(&tab, doing, &request.conversation_id)
            });
            session.clear_navigation_error();
            // Before the navigation: the page that opens reports its own address.
            tab.set_location(url, None);
            if tab.persists() {
                self.persist();
            }
            let cfg = self.config.load_full();
            let allow_http = cfg.allowed_schemes.iter().any(|s| s == "http");
            let budget = std::time::Duration::from_millis(cfg.default_timeout_ms);
            let navigation = session
                .navigate_like_a_browser(url, allow_http, budget)
                .await;
            if let Some(policy_error) = session.take_navigation_error() {
                self.stop(&id, "stopped").await;
                return Err(policy_error);
            }
            match navigation {
                Ok(outcome) => {
                    open_error = outcome.error;
                    timed_out = outcome.timed_out;
                }
                Err(error) => {
                    self.stop(&id, "stopped").await;
                    return Err(error);
                }
            }
            if let Some(step) = step {
                step.is_over(open_error.is_none());
            }
        }
        Ok((session, open_error, timed_out))
    }

    /// The live session for a tab, opening its page again if it sleeps.
    pub async fn activate(self: &Arc<Self>, id: &str) -> Result<Arc<Session>, String> {
        Ok(self.begin_call(id).await?.clone())
    }

    /// Select a tab and keep it drawing through the caller's last action.
    pub async fn begin_call(self: &Arc<Self>, id: &str) -> Result<ActiveSession, String> {
        let session = self.activate_to_watch(id).await?;
        if *session.restoring.borrow() {
            let wait = std::time::Duration::from_millis(self.config.load().default_timeout_ms);
            let mut loading = session.restoring.subscribe();
            let _ = tokio::time::timeout(wait, loading.wait_for(|loading| !*loading)).await;
            if session.ended.load(Ordering::Relaxed) {
                return Err("could not restore the sleeping page".to_string());
            }
        }
        Ok(session)
    }

    /// Show the page to a viewer while it loads.
    pub async fn activate_to_watch(self: &Arc<Self>, id: &str) -> Result<ActiveSession, String> {
        let tab = self.tab(id).ok_or_else(|| {
            format!("unknown session '{id}'; list tabs with browser::sessions::list")
        })?;
        {
            let _opening = tab.opening.lock().await;
            if let Some(session) = self.get(id) {
                session.touch();
                return Ok(session.start_work(self).await);
            }
            if tab.attached {
                return Err(format!(
                    "session '{id}' was attached to an external browser and has closed"
                ));
            }
        }
        let session = tokio::spawn(self.clone().reopen(tab))
            .await
            .map_err(|_| "could not reopen the tab".to_string())??;
        Ok(session.start_work(self).await)
    }

    /// Open the page for `tab` in its profile's browser (launching it if
    /// needed) and register the session as live. Serialized so a burst of calls on
    /// one sleeping tab opens one page.
    async fn wake(
        self: &Arc<Self>,
        tab: &Arc<Tab>,
        headful: Option<bool>,
        restores: bool,
    ) -> Result<(Arc<Session>, Option<NavigationTurn>), String> {
        let _guard = self.activate_lock.lock().await;
        if let Some(session) = self.get(&tab.id) {
            return Ok((session, None));
        }
        if self.tab(&tab.id).is_none() {
            return Err("the tab was closed".to_string());
        }
        // Never in another profile's browser: a tab whose profile is gone says
        // so instead of opening signed out, or signed in as somebody else.
        self.check_profile_of(tab).await?;
        // Refuse a proxy the engine cannot honour before making room puts
        // another tab to sleep (or closes an idle incognito one): the engine
        // that runs, or the configured one that would launch.
        if tab.proxy.is_some() {
            let running = self.running_engine(tab.profile_id()).await;
            proxy_engine_check(running.unwrap_or(self.config.load().engine))?;
        }
        // The browser first: when it cannot be had, no tab went to sleep for it.
        if self.running_engine(tab.profile_id()).await.is_none() {
            self.make_room_for_browser(tab.profile_id()).await?;
        }
        self.make_room(tab).await?;
        let shared = self.ensure_browser(tab.profile_id(), headful, None).await?;
        // Again for the browser that actually launched (the config may have
        // changed in between).
        if tab.proxy.is_some() {
            proxy_engine_check(shared.engine)?;
        }
        let context_id = if tab.incognito {
            // A proxy is a property of the browser context, so it covers
            // this tab and the windows it opens, and no other tab.
            let mut params = cdp_target::CreateBrowserContextParams::builder()
                .dispose_on_detach(true)
                .build();
            if let Some(proxy) = &tab.proxy {
                params.proxy_server = Some(proxy.server.clone());
                params.proxy_bypass_list = proxy.bypass.clone();
            }
            Some(
                shared
                    .browser
                    .lock()
                    .await
                    .create_browser_context(params)
                    .await
                    .map_err(|e| format!("failed to open an incognito context: {e}"))?,
            )
        } else {
            None
        };
        // Every tab gets its own headless window: a window shows only its
        // active tab, so a second tab in the same window would hide the
        // first — no repaints, no screencast frames, a frozen picture.
        let mut params = cdp_target::CreateTargetParams::new("about:blank");
        params.browser_context_id = context_id.clone();
        params.new_window = Some(true);
        let page = match open_page(&shared, params).await {
            Ok(page) => page,
            Err(e) => {
                if let Some(context) = &context_id {
                    let _ = shared
                        .browser
                        .lock()
                        .await
                        .dispose_browser_context(context.clone())
                        .await;
                }
                return Err(format!("failed to open page: {e}"));
            }
        };
        let context = context_id.map(Context::new);
        let opened = self.make_live(tab, &shared, page, context, restores);
        let (session, turn) = opened.await?;
        self.emit_updated(tab).await;
        Ok((session, Some(turn)))
    }

    /// From now on `page` is the one of `tab`. The caller has the
    /// `activate_lock`.
    async fn make_live(
        self: &Arc<Self>,
        tab: &Arc<Tab>,
        shared: &Arc<SharedBrowser>,
        page: Page,
        context: Option<Arc<Context>>,
        restores: bool,
    ) -> Result<(Arc<Session>, NavigationTurn), String> {
        let cfg = self.config.load_full();
        let origin_gate_enabled = origin_gate_configured(&cfg);

        let _ = page.set_user_agent(shared.user_agent()).await;
        // Log + Network are not enabled by default; console API events are.
        let _ = page.execute(cdp_log::EnableParams::default()).await;
        let _ = page.execute(cdp_network::EnableParams::default()).await;
        // Downloads land in the tab's download dir, named by guid, with
        // progress events. Best-effort: a browser that refuses leaves
        // downloads disabled, not the tab broken. The behavior is per
        // browser context, so an incognito tab names its own. Asked for on the
        // browser's own connection: Chromium drops it with the page it was
        // asked for on, whichever other tabs there are, and says nothing there
        // of a download that a window was opened for.
        if let Some(downloads_dir) = &tab.downloads_dir {
            let mut behavior = cdp_browser::SetDownloadBehaviorParams::builder()
                .behavior(cdp_browser::SetDownloadBehaviorBehavior::AllowAndName)
                .download_path(downloads_dir.to_string_lossy().to_string())
                .events_enabled(true);
            if let Some(context) = &context {
                behavior = behavior.browser_context_id(context.id().clone());
            }
            if let Ok(params) = behavior.build() {
                let _ = shared.browser.lock().await.execute(params).await;
            }
        }

        let session = Arc::new(Session {
            id: tab.id.clone(),
            tab: tab.clone(),
            headless: shared.headless,
            kind: SessionKind::Launched,
            read_only: tab.read_only,
            incognito: tab.incognito,
            context,
            backing: Backing::Shared(shared.clone()),
            painting: painting::Painting::default(),
            viewport_width: AtomicU32::new(cfg.viewport_width),
            viewport_height: AtomicU32::new(cfg.viewport_height),
            latest_frame: Mutex::new(None),
            frames: tokio::sync::watch::channel(None).0,
            pulls: Pulls::default(),
            rest: Rest::default(),
            fresh_epoch: AtomicU64::new(0),
            device_scale_factor: AtomicU64::new(1.0f64.to_bits()),
            emulation: tokio::sync::Mutex::new(()),
            pose: Pose::default(),
            screencast_consumers: std::sync::atomic::AtomicUsize::new(0),
            leaving: tokio::sync::watch::Sender::new(None),
            capturing: tokio::sync::Mutex::new(()),
            live_held: Mutex::default(),
            pane_viewers: std::sync::atomic::AtomicUsize::new(0),
            viewers: tokio::sync::Mutex::new(HashMap::new()),
            viewer_scale: AtomicU64::new(0),
            sharp_scale: AtomicU64::new(0),
            anon_viewers: AtomicUsize::new(0),
            streams: tokio::sync::Mutex::default(),
            stream_viewers: AtomicUsize::new(0),
            cast_density: AtomicU64::new(1.0f64.to_bits()),
            cast_limits: Mutex::new(None),
            cast: tokio::sync::Mutex::new(()),
            cast_frames: AtomicU64::new(0),
            casts: Casts::default(),
            mobile: AtomicBool::new(false),
            recording: tokio::sync::Mutex::new(None),
            playing_audio: AtomicBool::new(false),
            filming: AtomicU64::new(0),
            page: page.clone(),
            fields: Arc::new(crate::field::Fields::new(page.clone(), self.config.clone())),
            console: Mutex::new(RingBuffer::new(cfg.console_buffer as usize)),
            network: Mutex::new(RingBuffer::new(cfg.network_buffer as usize)),
            wrong: Wrongs::default(),
            seq: AtomicU64::new(1),
            refs: Mutex::new(HashMap::new()),
            elements: Mutex::new(HashMap::new()),
            generation: AtomicU64::new(1),
            snapshot_keys: Mutex::new(None),
            dom_names: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
            inflight_changed: tokio::sync::Notify::new(),
            exec_state: Mutex::new(serde_json::Value::Object(serde_json::Map::new())),
            navigation_lock: tokio::sync::Mutex::new(()),
            restoring: tokio::sync::watch::Sender::new(restores),
            resuming: AtomicBool::new(false),
            page_navigation: Arc::default(),
            download_began: tokio::sync::watch::Sender::new(None),
            navigation_error: Mutex::new(None),
            upload_root: self.upload_root(tab.as_ref()),
            upload_dirs: Mutex::new(Vec::new()),
            upload_counter: AtomicU64::new(0),
            opened: Mutex::default(),
            tasks: Mutex::new(Vec::new()),
            ended: AtomicBool::new(false),
        });

        // chromiumoxide opened it at a ratio of 1.
        if session.one_ratio().is_some_and(|ratio| ratio != 1.0) {
            let _ = page.execute(session.device_metrics()).await;
        }

        // Waking is using the tab: the new page's idle timer (started with
        // the pumps) must count from now. Left at the tab's last use before
        // it slept, its deadline was already past, so it fired before this
        // page was live, found no page of its own to sleep, and ended: the
        // tab then never slept again.
        tab.touch();
        let pumps =
            match spawn_event_pumps(self.clone(), session.clone(), origin_gate_enabled).await {
                Ok(pumps) => pumps,
                Err(error) => {
                    session.shutdown().await;
                    return Err(error);
                }
            };
        session
            .tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(pumps);
        tab.touch();
        let turn = session.navigation_turn().await;
        self.live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(tab.id.clone(), session.clone());
        tab.slept_because(None);
        Ok((session, turn))
    }

    /// Ask in order of last use. A busy page gets one vote per opening,
    /// even when we are already over the target.
    async fn make_room(self: &Arc<Self>, tab: &Tab) -> Result<(), String> {
        let target = self.config.load().max_sessions;
        let limit = hard_limit(target);
        let mut candidates = self.live_sessions();
        candidates.sort_by_key(|s| s.last_used_ms());
        for candidate in candidates {
            if (self.live_count() as u64) < target || target == 0 {
                break;
            }
            if let Some(ready) = self.prepare_sleep(&candidate).await
                && ready.sleep(self, "idle").await
                && candidate.tab.profile_id() != tab.profile_id()
            {
                self.close_browser_if_idle(candidate.tab.profile_id(), None)
                    .await;
            }
        }
        if self.live_count() as u64 >= limit {
            return Err(format!(
                "tab limit reached ({limit}); close one with browser::sessions::stop or raise max_sessions"
            ));
        }
        Ok(())
    }

    /// The engine a page would open in now: a running browser is reused
    /// whatever the config says since. None while one starts or closes, which
    /// nobody waits for.
    pub fn next_engine(&self, profile: &str) -> Option<BrowserEngine> {
        let browser = self.browsers.slot(profile);
        let slot = browser.try_lock().ok()?;
        let running = slot.as_ref().map(|shared| shared.engine);
        Some(running.unwrap_or_else(|| self.config.load().engine))
    }

    /// The browser of `profile`, launched on first use. `headful` overrides
    /// the configured mode for a Chromium launch; a running browser keeps its
    /// mode, and Lightpanda and Obscura have no window to show. The caller
    /// holds `activate_lock`. A launch waits for a `chromium_provider` until
    /// about `provider_until`.
    async fn ensure_browser(
        self: &Arc<Self>,
        profile: &str,
        headful: Option<bool>,
        provider_until: Option<tokio::time::Instant>,
    ) -> Result<Arc<SharedBrowser>, String> {
        // A running browser is reused whatever the config says now.
        if self.stopping.load(Ordering::SeqCst) {
            return Err("the browser worker is stopping".to_string());
        }
        let slot = self.browsers.slot(profile);
        if let Some(shared) = slot.lock().await.as_ref() {
            return Ok(shared.clone());
        }
        self.make_room_for_browser(profile).await?;
        // Nothing configured or on PATH: an Obscura installs itself first
        // (the ~70 MB download), outside the browser slot so nothing else
        // waits on it.
        let cfg = self.config.load_full();
        if cfg.engine == BrowserEngine::Obscura
            && cfg.executable.is_empty()
            && doctor::detect_executable(&cfg).is_none()
        {
            crate::obscura::install(false)
                .await
                .map_err(|e| format!("installing Obscura failed: {e}"))?;
        }
        // A `chromium_provider` is asked here, outside the browser slot too:
        // the build it names may need a download first (see
        // `crate::chromium::provider`). Any failure leaves `provided` empty and
        // the launch below uses the browser's own Chromium.
        let asked_headless = headful.map(|headful| !headful).unwrap_or(cfg.headless);
        let provided = match (&cfg.chromium_provider, cfg.engine) {
            (Some(provider), BrowserEngine::Chromium) => {
                let caller = crate::chromium::provider::EngineCaller(self.iii.clone());
                crate::chromium::provider::prepare(
                    &caller,
                    provider,
                    asked_headless,
                    provider_until,
                )
                .await
            }
            _ => {
                crate::chromium::provider::clear();
                None
            }
        };
        let mut slot = slot.lock().await;
        // Again: the wait for the slot may have been for the last close.
        if self.stopping.load(Ordering::SeqCst) {
            return Err("the browser worker is stopping".to_string());
        }
        if let Some(shared) = slot.as_ref() {
            return Ok(shared.clone());
        }
        let cfg = self.config.load_full();
        // Again too: the engine may have been changed meanwhile.
        browsers::engine_check(profile, cfg.engine)?;
        // The setting, or the mode the provider answered for, may have changed
        // while it was asked: this launch is then the browser's own Chromium.
        let provided = provided.and_then(|prepared| {
            let still = cfg.engine == BrowserEngine::Chromium
                && cfg
                    .chromium_provider
                    .as_ref()
                    .is_some_and(|provider| provider.worker == prepared.launch.worker)
                && headful.map(|headful| !headful).unwrap_or(cfg.headless) == asked_headless;
            if !still {
                crate::chromium::provider::note_not_used(&prepared);
            }
            still.then_some(prepared)
        });
        let frame_density = match cfg.engine {
            BrowserEngine::Chromium => cfg.frame_density(),
            BrowserEngine::Lightpanda | BrowserEngine::Obscura => 1.0,
        };
        let (browser, mut handler, child, headless, live_extension) = match cfg.engine {
            BrowserEngine::Chromium => {
                let headless = match headful {
                    Some(headful) => !headful,
                    None => cfg.headless,
                };
                let live_extension = if cfg.live_video {
                    match crate::live::install(&self.data_dir) {
                        Ok(dir) => Some(dir),
                        Err(error) => {
                            tracing::warn!(%error, "webrtc live view unavailable: cannot write its extension");
                            None
                        }
                    }
                } else {
                    None
                };
                let (browser, handler) = launch_chromium(
                    &cfg,
                    headless,
                    &self.chromium_dir(profile),
                    live_extension.as_deref(),
                    provided.as_ref(),
                )
                .await?;
                (browser, handler, None, headless, live_extension)
            }
            BrowserEngine::Lightpanda => {
                let (browser, handler, child) = launch_server(&cfg, &self.lightpanda_dir()).await?;
                (browser, handler, Some(child), true, None)
            }
            BrowserEngine::Obscura => {
                let (browser, handler, child) = launch_server(&cfg, &self.obscura_dir()).await?;
                (browser, handler, Some(child), true, None)
            }
        };
        let shared =
            SharedBrowser::new(profile, browser, cfg.engine, headless, frame_density, child);
        // The handler pump ends when the CDP connection drops: a clean
        // close (the slot was already emptied) or Chromium dying underneath
        // us, in which case every live tab goes to sleep so the next call
        // relaunches instead of talking to a corpse.
        let sessions = Arc::downgrade(self);
        let mine = Arc::downgrade(&shared);
        let handler_task = tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                if let Err(e) = event {
                    // chromiumoxide never ends the stream on a dead socket: it
                    // yields `Ws(AlreadyClosed)` forever, so without this the
                    // worker kept a corpse and every call on every tab hung
                    // until its timeout (seen after a ResetWithoutClosingHandshake).
                    if connection_lost(&e) {
                        tracing::warn!(error = %e, "cdp connection lost");
                        break;
                    }
                    tracing::debug!(error = %e, "cdp handler event error");
                }
            }
            // Wake pending commands before waiting for the browser lock.
            drop(handler);
            if let (Some(sessions), Some(mine)) = (sessions.upgrade(), mine.upgrade()) {
                sessions.on_browser_lost(&mine).await;
            }
        });
        *shared.handler.lock().unwrap_or_else(|p| p.into_inner()) = Some(handler_task);
        // Only now that the handler pump runs can the browser answer.
        if let Ok(version) = shared.browser.lock().await.version().await {
            *shared.user_agent.lock().unwrap_or_else(|p| p.into_inner()) =
                version.user_agent.replace("HeadlessChrome", "Chrome");
            if cfg.engine == BrowserEngine::Chromium
                && headless
                && crate::chromium::oopif::needs_one_ratio(&version.product)
            {
                let _ = shared.one_ratio.set(frame_density);
            }
        }
        if let Err(error) = self.watch_downloads(&shared).await {
            tracing::error!(%error, "closing the browser that was just launched");
            shared.close(CLOSE_GRACE).await;
            return Err(error);
        }
        if let Some(dir) = &live_extension {
            self.load_live_extension(&shared, dir).await;
        }
        self.note_port(&shared).await;
        if let Err(error) = self.guard_local_requests(&shared).await {
            shared.close(CLOSE_GRACE).await;
            return Err(error);
        }
        self.follow_windows(&shared).await;
        *slot = Some(shared.clone());
        tracing::info!(
            engine = cfg.engine.as_str(),
            headless,
            frame_density,
            "browser launched"
        );
        Ok(shared)
    }

    /// A Chromium went away without us closing it: forget every session
    /// launched in it (their pages are gone) and the browser, keeping the
    /// tabs. Those of the other profiles run on.
    async fn on_browser_lost(self: &Arc<Self>, lost: &Arc<SharedBrowser>) {
        {
            let slot = self.browsers.slot(&lost.profile);
            let mut slot = slot.lock().await;
            match slot.as_ref() {
                Some(current) if Arc::ptr_eq(current, lost) => {
                    *slot = None;
                }
                _ => return,
            }
        }
        // The socket can drop while the process lives on (a reset
        // connection): end it, so its profile lock is free for the relaunch.
        // Bound the wait for tab cleanup, but let the reaper finish even
        // when a pending command holds the browser lock past that deadline.
        let browser = lost.clone();
        let reaper = tokio::spawn(async move { browser.kill_after_loss().await });
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), reaper).await;
        tracing::warn!("browser connection lost; live tabs are asleep until used again");
        for session in self.live_sessions() {
            if !matches!(&session.backing, Backing::Shared(shared) if Arc::ptr_eq(shared, lost)) {
                continue;
            }
            self.previews.page_goes(&session.id);
            self.live
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&session.id);
            session.detach().await;
            if session.incognito {
                self.recordings.forget_private(&session.id);
            }
            // A window on its way to be a tab: nobody knows of it.
            if self.tab(&session.id).is_none() {
                continue;
            }
            if session.tab.persists() {
                session.tab.slept_because(Some(AsleepBecause::Crashed));
                self.previews.keep_last(self, &session.tab);
                self.emit_updated(&session.tab).await;
            } else {
                self.remove_tab(&session.id, "crashed");
                drop(session.tab.start.lock().await);
                self.emit_stopped(&session.id, "crashed").await;
            }
        }
    }

    /// The default profile's browser for a render that belongs to no tab,
    /// launching it when no tab has. The guard keeps the browser up while the render
    /// runs; once the last guard drops with no tab live, the browser closes
    /// after [`RENDER_LINGER`], so pages rendered one after another share
    /// one launch. Chromium only: the other engines have no PDF viewer.
    /// Its own launch waits for a provider until `provider_until`; one that a
    /// tab began has the tab's time.
    pub(crate) async fn render_browser(
        self: &Arc<Self>,
        provider_until: tokio::time::Instant,
    ) -> Result<(Arc<SharedBrowser>, ActiveRender), String> {
        let _activation = self.activate_lock.lock().await;
        let running = self.running_engine(DEFAULT_ID).await;
        render_engine_check(running.unwrap_or(self.config.load().engine))?;
        let shared = self
            .ensure_browser(DEFAULT_ID, None, Some(provider_until))
            .await?;
        render_engine_check(shared.engine)?;
        shared
            .renders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .start();
        let guard = ActiveRender {
            sessions: self.clone(),
            shared: shared.clone(),
        };
        Ok((shared, guard))
    }

    pub(crate) async fn emit_updated(&self, tab: &Tab) {
        let mut told = self.holding.telling.lock().await;
        let shown = self.shown(&tab.id);
        let (holder, asks) = (shown.holder.clone(), shown.asks);
        told.insert(tab.id.clone(), shown);
        // As of now: its turn may have been long in coming.
        let session = self.get(&tab.id);
        self.emitter
            .emit(
                EventKind::SessionUpdated,
                &tab.id,
                &SessionUpdatedEvent {
                    session_id: tab.id.clone(),
                    active: session.is_some(),
                    url: tab.url(),
                    title: tab.title(),
                    profile: self.profile_of(tab),
                    asleep_because: tab.asleep_because(),
                    holder,
                    asks,
                    wrong: session.map_or(0, |session| session.wrong.tell()),
                    timestamp: now_ms(),
                },
            )
            .await;
    }

    async fn emit_stopped(&self, id: &str, reason: &str) {
        self.emitter
            .emit(
                EventKind::SessionStopped,
                id,
                &SessionStoppedEvent {
                    session_id: id.to_string(),
                    reason: reason.to_string(),
                    timestamp: now_ms(),
                },
            )
            .await;
    }

    /// Take a tab off the list, and end what a person had of it: whoever waits
    /// for them is told so. Its time alone (`expired`) does not close one that a
    /// person took just now, or gave back.
    fn remove_tab(&self, id: &str, reason: &str) -> Option<Arc<Tab>> {
        let tab = {
            let mut tabs = self.tabs.lock().unwrap_or_else(|p| p.into_inner());
            let index = tabs.iter().position(|t| t.id == id)?;
            let stays = || self.holds().stays(id, Now::read());
            if reason == "expired" && stays().is_none_or(|stays| !stays.is_zero()) {
                return None;
            }
            self.remember_unseen(&tabs[index]);
            tabs.remove(index)
        };
        tab.forget_steps();
        self.tab_gone(id);
        if let Some(expiry) = tab.expiry.lock().unwrap_or_else(|p| p.into_inner()).take() {
            expiry.abort();
        }
        self.previews.forget(id);
        Some(tab)
    }

    /// Put a tab to sleep: close its page, keep the tab. Incognito and
    /// attached tabs cannot sleep — they close (`stop`) instead.
    pub async fn sleep(self: &Arc<Self>, id: &str, reason: &str) {
        let _guard = self.activate_lock.lock().await;
        if let Some(session) = self.get(id)
            && let Some(ready) = self.prepare_sleep(&session).await
            && ready.sleep(self, reason).await
        {
            self.close_browser_if_idle(session.tab.profile_id(), None)
                .await;
        }
    }

    async fn sleep_inner(self: &Arc<Self>, id: &str, reason: &str) {
        // Before the page is looked up: a person's clearing passes over one that
        // is on its way to sleep.
        let cleared = self.previews.cleared();
        let Some(session) = self.get(id) else {
            return;
        };
        if !session.tab.persists() {
            self.stop_inner(id, reason, false).await;
            return;
        }
        self.previews.page_goes(id);
        self.live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
        if reason == "idle" || reason == "make_room" || self.stopping.load(Ordering::Relaxed) {
            self.previews.keep(self, &session, cleared).await;
        }
        session.shutdown().await;
        self.window_left(&session.tab);
        self.emit_updated(&session.tab).await;
    }

    /// Attach to an already-running browser over CDP and bind a session to
    /// one of its tabs: a fresh tab (`adopt_url_substring` absent, session
    /// owns and later closes it) or an existing user tab matched by URL
    /// substring (adopted exclusively, released untouched on stop). The
    /// caller has already gated on `allow_attach` and scheme-checked `url`.
    pub async fn attach(
        self: &Arc<Self>,
        cdp_url: String,
        url: Option<String>,
        adopt_url_substring: Option<String>,
        read_only: bool,
        conversation_id: Option<String>,
    ) -> Result<Arc<Session>, String> {
        let cfg = self.config.load_full();
        let limit = hard_limit(cfg.max_sessions);
        if self.live_count() as u64 >= limit {
            return Err(format!(
                "tab limit reached ({limit}); stop one with browser::sessions::stop"
            ));
        }
        let origin_gate_enabled = origin_gate_configured(&cfg);

        self.refuse_own_address(&cdp_url).await?;
        let (browser, mut handler) =
            Browser::connect_with_config(cdp_url.clone(), checking_certificates())
                .await
                .map_err(|e| format!("failed to connect to '{cdp_url}': {e}"))?;
        self.refuse_own_address(browser.websocket_address()).await?;
        let handler_task = tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                if let Err(e) = event {
                    if connection_lost(&e) {
                        tracing::warn!(error = %e, "attached browser connection lost");
                        break;
                    }
                    tracing::debug!(error = %e, "cdp handler event error");
                }
            }
        });

        let targets = own_browsers::targets_of(&browser);
        if let Err(refused) = self.refuse_own_targets(targets).await {
            handler_task.abort();
            return Err(refused);
        }

        let outcome: Result<(Page, bool), String> = match &adopt_url_substring {
            Some(needle) => match self.find_adoptable(&browser, needle).await {
                Ok(page) => Ok((page, false)),
                Err(e) => Err(e),
            },
            None => browser
                .new_page(if origin_gate_enabled {
                    "about:blank"
                } else {
                    url.as_deref().unwrap_or("about:blank")
                })
                .await
                .map(|p| (p, true))
                .map_err(|e| format!("failed to open tab: {e}")),
        };
        let (page, owns_page) = match outcome {
            Ok(v) => v,
            Err(e) => {
                handler_task.abort();
                return Err(e);
            }
        };

        let _ = page.execute(cdp_log::EnableParams::default()).await;
        let _ = page.execute(cdp_network::EnableParams::default()).await;

        let id = self.next_id();
        let now = now_ms();
        let tab = Arc::new(Tab {
            id: id.clone(),
            incognito: false,
            read_only,
            profile: None,
            asleep_because: Mutex::new(None),
            opening: tokio::sync::Mutex::new(()),
            saved_page: Mutex::new(None),
            attached: true,
            created_ms: now,
            ttl_ms: None,
            last_used_ms: AtomicU64::new(now as u64),
            activity: tokio::sync::Notify::new(),
            expiry: Mutex::new(None),
            start: tokio::sync::Mutex::default(),
            frame_seq: AtomicU64::new(0),
            field_rev: AtomicU64::new(0),
            ref_counter: AtomicU64::new(0),
            pick_counter: AtomicU64::new(0),
            next_element_id: AtomicU64::new(1),
            dom_counter: AtomicU64::new(0),
            film: Mutex::default(),
            steps: Mutex::default(),
            address: Mutex::new(Address::of(
                url.clone().unwrap_or_else(|| "about:blank".to_string()),
            )),
            title: Mutex::new(String::new()),
            favicon: Mutex::new(String::new()),
            history: Mutex::new(Vec::new()),
            nav: Mutex::new(NavStack::default()),
            downloads: Mutex::new(Vec::new()),
            early_ends: Mutex::new(VecDeque::new()),
            downloads_dir: None,
            proxy: None,
            window: None,
            conversation_id,
        });
        let session = Arc::new(Session {
            id: id.clone(),
            tab: tab.clone(),
            headless: false,
            kind: SessionKind::Attached { owns_page },
            read_only,
            incognito: false,
            context: None,
            backing: Backing::Own(Box::new(tokio::sync::Mutex::new(browser))),
            painting: painting::Painting::default(),
            viewport_width: AtomicU32::new(cfg.viewport_width),
            viewport_height: AtomicU32::new(cfg.viewport_height),
            latest_frame: Mutex::new(None),
            frames: tokio::sync::watch::channel(None).0,
            pulls: Pulls::default(),
            rest: Rest::default(),
            fresh_epoch: AtomicU64::new(0),
            device_scale_factor: AtomicU64::new(1.0f64.to_bits()),
            emulation: tokio::sync::Mutex::new(()),
            pose: Pose::default(),
            screencast_consumers: std::sync::atomic::AtomicUsize::new(0),
            leaving: tokio::sync::watch::Sender::new(None),
            capturing: tokio::sync::Mutex::new(()),
            live_held: Mutex::default(),
            pane_viewers: std::sync::atomic::AtomicUsize::new(0),
            viewers: tokio::sync::Mutex::new(HashMap::new()),
            viewer_scale: AtomicU64::new(0),
            sharp_scale: AtomicU64::new(0),
            anon_viewers: AtomicUsize::new(0),
            streams: tokio::sync::Mutex::default(),
            stream_viewers: AtomicUsize::new(0),
            cast_density: AtomicU64::new(1.0f64.to_bits()),
            cast_limits: Mutex::new(None),
            cast: tokio::sync::Mutex::new(()),
            cast_frames: AtomicU64::new(0),
            casts: Casts::default(),
            mobile: AtomicBool::new(false),
            recording: tokio::sync::Mutex::new(None),
            playing_audio: AtomicBool::new(false),
            filming: AtomicU64::new(0),
            page: page.clone(),
            fields: Arc::new(crate::field::Fields::new(page.clone(), self.config.clone())),
            console: Mutex::new(RingBuffer::new(cfg.console_buffer as usize)),
            network: Mutex::new(RingBuffer::new(cfg.network_buffer as usize)),
            wrong: Wrongs::default(),
            seq: AtomicU64::new(1),
            refs: Mutex::new(HashMap::new()),
            elements: Mutex::new(HashMap::new()),
            generation: AtomicU64::new(1),
            snapshot_keys: Mutex::new(None),
            dom_names: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
            inflight_changed: tokio::sync::Notify::new(),
            exec_state: Mutex::new(serde_json::Value::Object(serde_json::Map::new())),
            navigation_lock: tokio::sync::Mutex::new(()),
            restoring: tokio::sync::watch::Sender::new(false),
            resuming: AtomicBool::new(false),
            page_navigation: Arc::default(),
            download_began: tokio::sync::watch::Sender::new(None),
            navigation_error: Mutex::new(None),
            upload_root: self.upload_root(tab.as_ref()),
            upload_dirs: Mutex::new(Vec::new()),
            upload_counter: AtomicU64::new(0),
            opened: Mutex::default(),
            tasks: Mutex::new(vec![handler_task]),
            ended: AtomicBool::new(false),
        });

        let pumps =
            match spawn_event_pumps(self.clone(), session.clone(), origin_gate_enabled).await {
                Ok(pumps) => pumps,
                Err(error) => {
                    self.release_adopted_page(&session);
                    session.shutdown().await;
                    return Err(error);
                }
            };
        session
            .tasks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(pumps);

        if origin_gate_enabled
            && owns_page
            && let Some(url) = url.as_deref()
        {
            session.clear_navigation_error();
            let navigation = session.navigate(url).await;
            let policy_error = session.take_navigation_error();
            if let Some(error) = policy_error {
                session.shutdown().await;
                return Err(error);
            }
            if let Err(error) = navigation {
                session.shutdown().await;
                return Err(format!("failed to open tab: {error}"));
            }
        }

        // Other sessions may have filled the last slot while we connected.
        let _guard = self.activate_lock.lock().await;
        if let Err(error) = self.make_room(&tab).await {
            self.release_adopted_page(&session);
            session.shutdown().await;
            return Err(error);
        }
        self.tabs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(tab);
        self.live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, session.clone());
        Ok(session)
    }

    /// Connect to a running browser and report its open tabs (url, title,
    /// and whether a session already adopted each). Read-only: opens a
    /// throwaway CDP connection, lists, and drops it without touching any
    /// tab. Used by `browser::tabs::list`.
    pub async fn remote_tabs(&self, cdp_url: &str) -> Result<Vec<TabInfo>, String> {
        self.refuse_own_address(cdp_url).await?;
        let (browser, mut handler) =
            Browser::connect_with_config(cdp_url.to_string(), checking_certificates())
                .await
                .map_err(|e| format!("failed to connect to '{cdp_url}': {e}"))?;
        self.refuse_own_address(browser.websocket_address()).await?;
        let pump = tokio::spawn(async move { while handler.next().await.is_some() {} });
        let targets = own_browsers::targets_of(&browser);
        if let Err(refused) = self.refuse_own_targets(targets).await {
            pump.abort();
            return Err(refused);
        }
        let pages = discovered_pages(&browser).await?;
        let mut tabs = Vec::new();
        for page in pages {
            let url = page.url().await.ok().flatten().unwrap_or_default();
            let title = page.get_title().await.ok().flatten();
            let target = page.target_id().as_ref().to_string();
            let adopted = self
                .adopted_targets
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(&target);
            tabs.push(TabInfo {
                url,
                title,
                adopted,
            });
        }
        pump.abort();
        Ok(tabs)
    }

    /// Resolve a user tab by URL substring for adoption. Exactly one match
    /// is required; zero or several fail closed with the candidate list so
    /// the caller can narrow the substring. A tab already adopted by another
    /// session is excluded up front.
    async fn find_adoptable(&self, browser: &Browser, needle: &str) -> Result<Page, String> {
        let pages = discovered_pages(browser).await?;
        let mut candidates = Vec::new();
        let mut urls = Vec::new();
        for page in pages {
            let url = page.url().await.ok().flatten().unwrap_or_default();
            let target = page.target_id().as_ref().to_string();
            let taken = self
                .adopted_targets
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(&target);
            if url.contains(needle) && !taken && self.refuse_own_file(&url, None).is_ok() {
                candidates.push((page, target));
            }
            urls.push(url);
        }
        match candidates.len() {
            1 => {
                let (page, target) = candidates.into_iter().next().expect("one candidate");
                // Authoritative claim: test-and-set under one lock so two
                // concurrent attaches cannot both adopt the same tab. The
                // per-page `taken` filter above only narrows the candidate
                // set; this is what actually guarantees exclusivity.
                let mut adopted = self
                    .adopted_targets
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                if adopted.contains(&target) {
                    return Err(format!(
                        "no adoptable tab matches '{needle}' (open tabs: {})",
                        urls.join(", ")
                    ));
                }
                adopted.insert(target);
                Ok(page)
            }
            0 => Err(format!(
                "no adoptable tab matches '{needle}' (open tabs: {})",
                urls.join(", ")
            )),
            n => Err(format!(
                "'{needle}' matches {n} tabs; use a longer substring (open tabs: {})",
                urls.join(", ")
            )),
        }
    }

    fn release_adopted_page(&self, session: &Session) {
        if let SessionKind::Attached { owns_page: false } = session.kind {
            let target = session.page.target_id().as_ref().to_string();
            self.adopted_targets
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&target);
        }
    }

    /// Close a tab for good: its page (if open), its record, its downloads.
    /// Returns whether the tab existed — closing an unknown id succeeds
    /// (delete semantics: the caller wants it gone, and it is).
    pub async fn stop(self: &Arc<Self>, id: &str, reason: &str) -> bool {
        self.stop_inner(id, reason, true).await
    }

    async fn stop_inner(self: &Arc<Self>, id: &str, reason: &str, close_browser: bool) -> bool {
        let (session, tab) = {
            let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
            let tab = self.remove_tab(id, reason);
            if tab.is_none() && reason == "expired" {
                return false;
            }
            (live.remove(id), tab)
        };
        if let Some(session) = &session {
            self.release_adopted_page(session);
            session.shutdown().await;
            if session.incognito {
                self.recordings.forget_private(id);
            }
        }
        let Some(tab) = tab else {
            return false;
        };
        let has_it = |other: &Arc<Tab>| other.downloads_dir == tab.downloads_dir;
        tab.remove_download_files(!self.list_tabs().iter().any(has_it));
        if tab.persists() {
            self.persist();
        }
        self.window_left(&tab);
        drop(tab.start.lock().await);
        self.emit_stopped(id, reason).await;
        if close_browser {
            self.shutdown_browser_soon(tab.profile_id()).await;
        }
        true
    }

    /// Hold the screencast on for a recording, whoever else watches, and
    /// return the tab's frames once the newest one is of the page as it is
    /// now: a page that does not repaint is captured. Pair with
    /// `let_frames_go`.
    pub(crate) async fn hold_frames(
        self: &Arc<Self>,
        session: &Arc<Session>,
    ) -> Result<tokio::sync::watch::Receiver<Option<LatestFrame>>, String> {
        let mut frames = session.frames.subscribe();
        let before = session.tab.frame_seq.load(Ordering::Relaxed);
        // Before the acquire, as with a viewer's scale.
        let density = session.film_density().await;
        session.filming.store(density.to_bits(), Ordering::Relaxed);
        let began = match self.acquire_screencast(session).await {
            Ok(began) => began,
            Err(error) => {
                session.filming.store(0, Ordering::Relaxed);
                return Err(error);
            }
        };
        if !began {
            self.refresh_cast_density(session).await;
            self.expect_fresh_frame(session, false);
        }
        let density = session.frame_limits().0;
        // Not `has_fresh_frame`: it takes the lock `publish_frame` holds
        // while it writes to this channel.
        let sized = matches!(session.backing, Backing::Shared(_));
        let current = frames.wait_for(|latest| {
            latest.as_ref().is_some_and(|latest| {
                (!began || latest.seq > before)
                    // The first picture gives the film its size.
                    && latest.density + 0.01 >= density
                    && (!sized || (latest.width(), latest.height()) == session.viewport())
            })
        });
        let found = tokio::time::timeout(FIRST_FRAME_LIMIT, current)
            .await
            .is_ok_and(|found| found.is_ok());
        if found {
            return Ok(frames);
        }
        self.let_frames_go(session).await;
        Err("no picture of the page came; is it still loading?".to_string())
    }

    /// The recording needs no more frames. It always happens, on a task of
    /// its own; the wait for it is short, since the page may be gone.
    pub(crate) async fn let_frames_go(self: &Arc<Self>, session: &Arc<Session>) {
        let (sessions, session) = (self.clone(), session.clone());
        let release = tokio::spawn(async move {
            session.filming.store(0, Ordering::Relaxed);
            sessions.release_screencast(&session).await;
            sessions.refresh_cast_density(&session).await;
        });
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), release).await;
    }

    /// Register a screencast consumer (a console viewer or a recording).
    /// Starts the Chromium screencast on the 0->1 transition; later
    /// acquisitions just bump the count. On a CDP start failure the count is
    /// rolled back so it stays honest.
    pub async fn acquire_screencast(&self, session: &Arc<Session>) -> Result<bool, String> {
        let _starting = session.start_work(self).await;
        let cast = session.cast.lock().await;
        if !session.screencast_on() {
            session.forget_pictures();
        }
        let prev = session
            .screencast_consumers
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if prev > 0 {
            return Ok(false);
        }
        self.previews.give_way(session).await;
        if let Err(e) = session.start_cast(self.cast_quality()).await {
            session
                .screencast_consumers
                .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            // The thumbnail made room for nothing.
            self.previews.cast_changed(&session.id);
            return Err(format!("screencast start failed: {e}"));
        }
        drop(cast);
        self.expect_fresh_frame(session, true);
        Ok(true)
    }

    /// The JPEG quality screencast frames are encoded at.
    /// Live frames have their own JPEG quality (`live_view_quality`):
    /// screenshots are kept small for agents, the live view sharp for people.
    fn cast_quality(&self) -> i64 {
        self.config.load().live_view_quality()
    }

    /// A (re)started screencast owes its viewers a frame of the current
    /// viewport, and Chromium does not always pay: on a page that does not
    /// repaint, the frame of a restart can be one of the old size (dropped
    /// by the pump, rightly) or none at all, and nothing follows. So when no
    /// frame of the current viewport has gone out `FRESH_FRAME_GRACE` after
    /// the restart, the worker captures the visible viewport and publishes
    /// it as the next frame. `newer` asks for a frame newer than the restart
    /// (the page may have changed); without it any frame of the current
    /// viewport will do (a viewer joining a running cast). A burst of
    /// restarts (a resize per animation step) checks once, after the last.
    fn expect_fresh_frame(&self, session: &Arc<Session>, newer: bool) {
        if matches!(&session.backing, Backing::Shared(shared) if shared.engine == BrowserEngine::Lightpanda)
        {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        // Only a restart supersedes a pending check; a join's weaker one
        // runs on its own.
        let epoch = newer.then(|| session.fresh_epoch.fetch_add(1, Ordering::Relaxed) + 1);
        let since = newer.then(|| session.tab.frame_seq.load(Ordering::Relaxed));
        let quality = self.cast_quality();
        let session = session.clone();
        runtime.spawn(async move {
            tokio::time::sleep(FRESH_FRAME_GRACE).await;
            for attempt in 1..=FRESH_FRAME_ATTEMPTS {
                let superseded = epoch
                    .is_some_and(|epoch| session.fresh_epoch.load(Ordering::Relaxed) != epoch);
                if superseded || !session.screencast_on() || session.has_fresh_frame(since) {
                    return;
                }
                // No resize may land between the layout check, the capture
                // (and Chromium's rollback of its clip) and the publish.
                let emulation = session.emulation.lock().await;
                let density = session.frame_limits().0;
                let captured = session.capture_frame(quality, density).await;
                let current = |frame: &ScreencastFrameEvent| {
                    !matches!(session.backing, Backing::Shared(_))
                        || (
                            frame.metadata.device_width as u32,
                            frame.metadata.device_height as u32,
                        ) == session.viewport()
                };
                match captured {
                    // Checked again: a real frame may have come meanwhile,
                    // and it is the newer picture.
                    Ok((frame, url)) if !session.has_fresh_frame(since) && current(&frame) => {
                        let published = session.publish_frame(Arc::new(frame), density, url).await;
                        tracing::debug!(
                            session_id = %session.id,
                            frame_seq = published.seq,
                            width = published.width(),
                            height = published.height(),
                            attempt,
                            "no screencast frame of the new viewport came; published a capture"
                        );
                        drop(emulation);
                        revive_silent_cast(&session, quality, epoch).await;
                        return;
                    }
                    // The capture's own redraw usually makes Chromium send
                    // the frame it owed.
                    Ok(_) => {
                        tracing::debug!(session_id = %session.id, "the screencast frame came during the capture");
                        return;
                    }
                    Err(error) => {
                        tracing::debug!(session_id = %session.id, %error, attempt, "fresh frame capture failed");
                    }
                }
                drop(emulation);
                tokio::time::sleep(FRESH_FRAME_RETRY).await;
            }
        });
    }

    /// The page's picture for a plain read (`browser::frame`): the newest of
    /// the screencast, or one of now while nobody watches. None when there is
    /// none to have in time.
    pub async fn picture(&self, session: &Session) -> Option<LatestFrame> {
        let newest = || {
            let slot = session
                .latest_frame
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            slot.clone().filter(|latest| {
                session.screencast_on() || now_ms() - latest.timestamp <= SEED_AGE_MS
            })
        };
        if let Some(latest) = newest() {
            return Some(latest);
        }
        // A screencast that just started brings its first frame by itself.
        if session.screencast_on()
            || matches!(&session.backing, Backing::Shared(shared) if shared.engine == BrowserEngine::Lightpanda)
        {
            return None;
        }
        let capture = async {
            // As in `expect_fresh_frame`.
            let _emulation = session.emulation.lock().await;
            // Another read may have taken one meanwhile.
            if let Some(latest) = newest() {
                return Some(latest);
            }
            let density = session.frame_limits().0;
            let captured = session.capture_frame(self.cast_quality(), density).await;
            let (frame, url) = captured
                .inspect_err(|error| tracing::debug!(session_id = %session.id, %error, "no picture for a plain read"))
                .ok()?;
            let mut slot = session
                .latest_frame
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            // The frames of a screencast that started meanwhile are newer.
            if !session.screencast_on() {
                *slot = Some(session.numbered(Arc::new(frame), density, url));
            }
            slot.clone()
        };
        tokio::time::timeout(SEED_WAIT, capture).await.ok()?
    }

    /// The viewers changed: restart a running screencast whose density no
    /// longer matches theirs, through the counted `nudge` path.
    async fn refresh_cast_density(&self, session: &Arc<Session>) {
        if !session.screencast_on() {
            return;
        }
        let wanted = session.frame_limits().0;
        let running = f64::from_bits(session.cast_density.load(Ordering::Relaxed));
        if (wanted - running).abs() > f64::EPSILON {
            tracing::debug!(session_id = %session.id, from = running, to = wanted, "screencast density changed; restarting");
            self.nudge_screencast(session).await;
        }
    }

    /// The network of a viewer that pulls got slower or faster: the cast goes
    /// light or sharp for it.
    async fn viewers_pace_changed(&self, session: &Arc<Session>) {
        let viewers = session.viewers.lock().await;
        session.note_viewer_scale(&viewers);
        drop(viewers);
        self.refresh_cast_density(session).await;
    }

    /// Give the viewers of a light screencast a sharp picture whenever the
    /// page rests (`crate::sharp`), and the screencast the density their
    /// networks take. Runs as long as the page.
    async fn keep_sharp(self: Arc<Self>, session: Arc<Session>) {
        let mut failed = 0;
        loop {
            let due = session.rest.next(tokio::time::Instant::now());
            let wait = async {
                match due {
                    Next::Nothing => std::future::pending().await,
                    Next::At(at) => tokio::time::sleep_until(at).await,
                    Next::Now => {}
                }
            };
            tokio::select! {
                biased;
                _ = session.pulls.slowed.notified() => {
                    self.viewers_pace_changed(&session).await;
                    continue;
                }
                _ = session.rest.changed.notified() => continue,
                _ = wait => {}
            }
            if !session.light_cast() || !session.screencast_on() {
                session.rest.give_up();
                continue;
            }
            if session.pulls.rest() {
                self.viewers_pace_changed(&session).await;
                continue;
            }
            // A picture nobody waits for would be old when somebody does.
            if !session.pulls.wanted() {
                session.pulls.asked.notified().await;
                continue;
            }
            let capture = session.rest.capture();
            // As in `expect_fresh_frame`: no resize between the layout check
            // and the picture.
            let emulation = session.emulation.lock().await;
            let density = session.sharp_density();
            let captured = session.capture_frame(self.cast_quality(), density).await;
            drop(emulation);
            match captured {
                Ok((frame, url)) => {
                    failed = 0;
                    let now = tokio::time::Instant::now();
                    session.rest.captured(&capture, now, || {
                        let sharp = session.numbered(Arc::new(frame), density, url);
                        session.pulls.offer(&sharp);
                    });
                }
                Err(error) => {
                    failed += 1;
                    tracing::debug!(session_id = %session.id, %error, failed, "sharp capture failed");
                    if failed >= FRESH_FRAME_ATTEMPTS {
                        failed = 0;
                        session.rest.give_up();
                    }
                    tokio::time::sleep(FRESH_FRAME_RETRY).await;
                }
            }
        }
    }

    /// A viewer without a `viewer_id` (the console's panes and previews)
    /// starts watching: one more screencast consumer, and a pane viewer for
    /// fit arbitration unless it is a corner preview.
    pub async fn join_anonymous_viewer(
        &self,
        session: &Arc<Session>,
        preview: bool,
    ) -> Result<(), String> {
        let started = self.acquire_screencast(session).await?;
        session.anon_viewers.fetch_add(1, Ordering::Relaxed);
        if !preview {
            session.pane_viewers.fetch_add(1, Ordering::Relaxed);
        }
        self.refresh_cast_density(session).await;
        // A cast this start began already checks for a frame of its own.
        if !started {
            self.expect_fresh_frame(session, false);
        }
        Ok(())
    }

    /// An anonymous viewer stops. Releases nothing unless one is watching,
    /// so a stray stop can never take the slot a named viewer or a
    /// recording holds.
    pub async fn leave_anonymous_viewer(&self, session: &Arc<Session>, preview: bool) -> bool {
        let left = session
            .anon_viewers
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok();
        if !left {
            return false;
        }
        self.release_screencast(session).await;
        if !preview {
            let _ = session
                .pane_viewers
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
        }
        self.refresh_cast_density(session).await;
        true
    }

    /// A named viewer starts or renews its lease. The first start with an
    /// id joins the screencast (one consumer, one pane viewer unless a
    /// preview); every later one only moves the lease's end and the
    /// viewer's `scale`, so repeating it is safe. True when it joined.
    pub async fn join_viewer(
        &self,
        session: &Arc<Session>,
        lease: &ViewerLease,
        preview: bool,
    ) -> Result<bool, String> {
        let expires_at =
            std::time::Instant::now() + std::time::Duration::from_millis(lease.lease_ms);
        let mut viewers = session.viewers.lock().await;
        let joined = match viewers.get_mut(&lease.viewer_id) {
            Some(viewer) => {
                viewer.expires_at = expires_at;
                viewer.scale = lease.scale;
                false
            }
            None => {
                viewers.insert(
                    lease.viewer_id.clone(),
                    Viewer {
                        expires_at,
                        scale: lease.scale,
                        preview,
                    },
                );
                // Counted before the acquire so a first start already
                // streams at this viewer's density.
                session.note_viewer_scale(&viewers);
                let started = match self.acquire_screencast(session).await {
                    Ok(started) => started,
                    Err(error) => {
                        session.pulls.leave(&lease.viewer_id);
                        viewers.remove(&lease.viewer_id);
                        session.note_viewer_scale(&viewers);
                        return Err(error);
                    }
                };
                // After the acquire: what is there now is of the running cast.
                session.pulls.join(&lease.viewer_id);
                if !preview {
                    session.pane_viewers.fetch_add(1, Ordering::Relaxed);
                }
                // A cast this start began already checks for a frame.
                if !started {
                    self.expect_fresh_frame(session, false);
                }
                true
            }
        };
        session.note_viewer_scale(&viewers);
        drop(viewers);
        session.watch_fields_soon(&self.emitter);
        if joined {
            tracing::info!(
                session_id = %session.id,
                viewer_id = %lease.viewer_id,
                lease_ms = lease.lease_ms,
                scale = lease.scale,
                "screencast viewer joined"
            );
        } else {
            tracing::trace!(session_id = %session.id, viewer_id = %lease.viewer_id, "screencast viewer lease renewed");
        }
        self.refresh_cast_density(session).await;
        Ok(joined)
    }

    /// A named viewer stops. False when the id holds nothing (never
    /// joined, already stopped, or its lease lapsed).
    pub async fn leave_viewer(&self, session: &Arc<Session>, viewer_id: &str) -> bool {
        let mut viewers = session.viewers.lock().await;
        let Some(viewer) = viewers.remove(viewer_id) else {
            return false;
        };
        session.pulls.leave(viewer_id);
        session.note_viewer_scale(&viewers);
        self.release_viewer(session, &viewer).await;
        drop(viewers);
        tracing::info!(session_id = %session.id, viewer_id, "screencast viewer left");
        self.refresh_cast_density(session).await;
        true
    }

    /// Give back what a named viewer held. Called under the viewers lock.
    async fn release_viewer(&self, session: &Arc<Session>, viewer: &Viewer) {
        self.release_screencast(session).await;
        if !viewer.preview {
            let _ = session
                .pane_viewers
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
        }
    }

    /// Drop every named viewer whose lease lapsed, on every live page. A
    /// viewer that vanished without a stop (an app killed or sent to the
    /// background) thereby stops holding its tab awake and streaming.
    pub async fn reap_viewers(&self) {
        let now = std::time::Instant::now();
        // Page by page in parallel: a wedged page waiting out its CDP
        // timeout must not hold up every other tab's lapsed viewers.
        let reaps = self
            .live_sessions()
            .into_iter()
            .map(|session| async move {
                session.pulls.resend_lost();
                let mut viewers = session.viewers.lock().await;
                let lapsed: Vec<String> = viewers
                    .iter()
                    .filter(|(_, viewer)| viewer.expires_at <= now)
                    .map(|(id, _)| id.clone())
                    .collect();
                if lapsed.is_empty() {
                    return;
                }
                for viewer_id in lapsed {
                    if let Some(viewer) = viewers.remove(&viewer_id) {
                        session.pulls.leave(&viewer_id);
                        self.release_viewer(&session, &viewer).await;
                        tracing::info!(session_id = %session.id, viewer_id, "screencast viewer lease expired");
                    }
                }
                session.note_viewer_scale(&viewers);
                drop(viewers);
                self.refresh_cast_density(&session).await;
            });
        futures::future::join_all(reaps).await;
    }

    // -----------------------------------------------------------------------
    // WebRTC live view (`live_video`; see `crate::live`)

    /// Load the live-view extension into a freshly launched Chromium over
    /// CDP (branded Chrome ignores `--load-extension`). On a Mac its host
    /// also opens in the background: the hardware encoder takes about two
    /// seconds to come up the first time, so it warms up before anyone
    /// watches. Elsewhere nothing runs until the first stream.
    async fn load_live_extension(
        self: &Arc<Self>,
        shared: &Arc<SharedBrowser>,
        dir: &std::path::Path,
    ) {
        let loaded = shared
            .browser
            .lock()
            .await
            .execute(load_live_params(dir))
            .await;
        match loaded {
            Ok(response) if response.result.id == crate::live::EXTENSION_ID => {
                let _ = shared.live_dir.set(dir.to_path_buf());
                shared.live_loaded.store(true, Ordering::Relaxed);
                tracing::info!("webrtc live view ready (extension loaded)");
                if !cfg!(target_os = "macos") {
                    return;
                }
                let sessions = self.clone();
                let shared = shared.clone();
                tokio::spawn(async move {
                    if let Err(error) = sessions.live_host(&shared, None).await {
                        tracing::warn!(%error, "webrtc live view host did not open");
                    }
                });
            }
            Ok(response) => {
                tracing::warn!(id = %response.result.id, "webrtc live view: the extension loaded under an unexpected id");
            }
            Err(error) => {
                tracing::warn!(%error, "webrtc live view unavailable: Chromium refused the extension; viewers keep the screencast");
            }
        }
    }

    /// The browser's live-view host, opened on first use, or another one in
    /// place of `gone`: the page can close while Chromium stays up, or hang,
    /// or the extension with it be loaded again (`CallError::Held`).
    async fn live_host(
        self: &Arc<Self>,
        shared: &Arc<SharedBrowser>,
        gone: Option<(&Arc<crate::live::LiveHost>, &CallError)>,
    ) -> Result<Arc<crate::live::LiveHost>, String> {
        if !shared.live_loaded.load(Ordering::Relaxed) {
            return Err("the webrtc live view is not loaded in this browser".to_string());
        }
        let mut slot = shared.live_host.lock().await;
        if let Some(host) = slot.as_ref() {
            // Another viewer may have found out before this one.
            let Some((_, why)) = gone.filter(|(gone, _)| Arc::ptr_eq(gone, host)) else {
                return Ok(host.clone());
            };
            // It ends every stream of every tab: for one that only fell behind,
            // not while another tab is watched.
            let tabs = self.live_sessions().into_iter();
            let streams: usize = tabs
                .map(|tab| tab.stream_viewers.load(Ordering::Relaxed))
                .sum();
            if matches!(why, CallError::Gone(_)) && streams > 1 && host.answers().await {
                return Ok(host.clone());
            }
            tracing::warn!(%why, streams, "webrtc live view: opening a new host");
            if let Some(dead) = slot.take() {
                dead.close(&shared.browser).await;
            }
            if let (CallError::Held(_), Some(dir)) = (why, shared.live_dir.get()) {
                let times = shared.live_reloads.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::warn!(times, "webrtc live view: loading the extension again");
                let again = shared
                    .browser
                    .lock()
                    .await
                    .execute(load_live_params(dir))
                    .await;
                again.map_err(|e| format!("the live view did not load again: {e}"))?;
            }
        }
        // Asked once: every other command of the browser waits for the answer.
        let software = match shared.software.get() {
            Some(software) => *software,
            None => {
                let browser = shared.browser.lock().await;
                let said = crate::live::composites_in_software(&browser).await;
                said.is_some_and(|said| *shared.software.get_or_init(|| said))
            }
        };
        let mut params = cdp_target::CreateTargetParams::new(crate::live::host_url(software));
        params.new_window = Some(true);
        params.background = Some(true);
        let page = tokio::time::timeout(crate::live::CALL_TIMEOUT, open_page(shared, params))
            .await
            .map_err(|_| "the live-view host did not open in time".to_string())?
            .map_err(|e| format!("cannot open the live-view host: {e}"))?;
        let sessions = Arc::downgrade(self);
        let of = Arc::downgrade(shared);
        let runtime = tokio::runtime::Handle::current();
        let host = crate::live::LiveHost::attach(page, move |event| {
            let Some(sessions) = sessions.upgrade() else {
                return;
            };
            if let crate::live::HostEvent::Holds { on } = event {
                if let Some(shared) = of.upgrade().filter(|_| on) {
                    runtime.spawn(sessions.mind_waiting_frames(shared));
                }
                return;
            }
            // What is written keeps its order, which tasks do not.
            if let Some(event) = sessions.on_live_input(event) {
                runtime.spawn(async move { sessions.on_live_event(event).await });
            }
        })
        .await?;
        let host = Arc::new(host);
        *slot = Some(host.clone());
        Ok(host)
    }

    /// While frames of a page wait for the live view's host (a finger is on
    /// the page): one that goes or hangs meanwhile would leave them blank, also
    /// for an agent, so another takes its place at once, and lets them in. One
    /// that answers again may stay (`live_host`), and is watched on.
    /// (Boxed: it may open a host, and a host starts it.)
    fn mind_waiting_frames(
        self: Arc<Self>,
        shared: Arc<SharedBrowser>,
    ) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(async move {
            let why = CallError::Gone("the live-view host went with frames waiting".to_string());
            loop {
                let Some(host) = shared.live_host.lock().await.clone() else {
                    return;
                };
                // Nothing waits for a new one.
                if !host.left_frames_waiting().await {
                    return;
                }
                if let Err(error) = self.live_host(&shared, Some((&host, &why))).await {
                    tracing::warn!(%error, "webrtc live view: frames may wait for a host that is gone");
                    return;
                }
            }
        })
    }

    /// What a viewer's hand does to a field, for `crate::field`. Gives any
    /// other event back.
    fn on_live_input(&self, event: crate::live::HostEvent) -> Option<crate::live::HostEvent> {
        use crate::live::HostEvent;
        let (deed, stream_id) = match &event {
            HostEvent::Tapped { stream_id, .. } => (Deed::Other, stream_id),
            HostEvent::Pressed { stream_id, what } => (what.deed(), stream_id),
            HostEvent::Edit { stream_id, .. } => (Deed::Typed, stream_id),
            _ => return Some(event),
        };
        let of = |session: Arc<Session>| {
            let viewer = session.fields.viewer_of(stream_id)?;
            Some((session, viewer))
        };
        let (session, viewer) = self.live_sessions().into_iter().find_map(of)?;
        if let HostEvent::Tapped {
            x,
            y,
            width,
            height,
            ..
        } = event
        {
            session.is_pressed_on_picture(By::Person, x, y, (width, height));
            return None;
        }
        self.person_did(&session.id, deed);
        // Nothing in the page is for a wheel.
        if deed != Deed::Scrolled {
            session.fields.acted(By::Person);
        }
        let HostEvent::Edit {
            stream_id,
            batch,
            field,
            edits,
        } = event
        else {
            return None;
        };
        // No field has that name: none takes them.
        let (field, edits) = match crate::functions::field::edits_of(edits) {
            Ok(edits) => (field, edits),
            Err(none) => (String::new(), none),
        };
        session.touch();
        let (to, of) = (session.clone(), viewer.clone());
        let applied = Box::new(move || {
            tokio::spawn(async move {
                let streams = to.streams.lock().await;
                let host = streams.open.get(&of).map(|stream| stream.host.clone());
                drop(streams);
                if let Some(host) = host {
                    let stream = serde_json::json!({ "stream_id": stream_id, "batch": batch });
                    let _ = host.call("applied", stream).await;
                }
            });
        });
        session.fields.edit_later(viewer, field, edits, applied);
        None
    }

    async fn on_live_event(&self, event: crate::live::HostEvent) {
        match event {
            crate::live::HostEvent::Pressed { .. }
            | crate::live::HostEvent::Tapped { .. }
            | crate::live::HostEvent::Edit { .. }
            | crate::live::HostEvent::Holds { .. } => {}
            crate::live::HostEvent::Closed { stream_id, reason } => {
                for session in self.live_sessions() {
                    let mut streams = session.streams.lock().await;
                    let ended: Vec<String> = streams
                        .open
                        .iter()
                        .filter(|(_, viewer)| viewer.stream_id == stream_id)
                        .map(|(id, _)| id.clone())
                        .collect();
                    // Only the tab whose stream ended: touching every tab
                    // would push back an unwatched tab's idle deadline.
                    if ended.is_empty() {
                        if !streams.opening.is_empty() {
                            streams.ended.push(stream_id.clone());
                        }
                        continue;
                    }
                    for viewer_id in ended {
                        streams.open.remove(&viewer_id);
                        tracing::info!(session_id = %session.id, %viewer_id, %reason, "live-view stream ended");
                    }
                    session.note_streams(&streams);
                    drop(streams);
                    session.touch();
                }
            }
            crate::live::HostEvent::Reshaped {
                target_id,
                over: true,
                ..
            } => {
                tracing::warn!(%target_id, "live-view frames keep another shape than their page; left alone until its size changes");
            }
            crate::live::HostEvent::Reshaped {
                target_id, anew, ..
            } => {
                tracing::info!(%target_id, anew, "live-view frames had another shape than their page; asked again");
            }
            crate::live::HostEvent::State { stream_id, state } => {
                tracing::debug!(%stream_id, %state, "live-view stream state");
            }
            crate::live::HostEvent::Warm { ms, encoder } => {
                tracing::info!(
                    ms,
                    encoder = encoder.as_deref().unwrap_or("unknown"),
                    "live-view encoder warmed up"
                );
            }
        }
    }

    /// Why a tab cannot stream over WebRTC, if it cannot.
    fn stream_refusal(&self, session: &Session) -> Option<String> {
        if !self.config.load().live_video {
            return Some("video is off (live_video)".to_string());
        }
        if session.incognito {
            return Some("incognito tabs stream over the screencast".to_string());
        }
        match session.shared_browser() {
            None => Some("an attached browser streams over the screencast".to_string()),
            Some(shared) if shared.engine != BrowserEngine::Chromium => Some(format!(
                "{} has no webrtc live view",
                shared.engine.as_str()
            )),
            Some(shared) if !shared.live_loaded.load(Ordering::Relaxed) => Some(
                "the webrtc live view is not loaded in this browser (it applies when the browser \
                 next launches)"
                    .to_string(),
            ),
            Some(_) => None,
        }
    }

    /// `browser::stream::start`: open (or reopen) this viewer's stream and
    /// return the host's offer.
    pub async fn stream_start(
        self: &Arc<Self>,
        session: &Arc<Session>,
        request: &crate::functions::stream::StreamRequest,
    ) -> Result<crate::functions::stream::StreamStartOutput, String> {
        if let Some(refusal) = self.stream_refusal(session) {
            return Err(format!("webrtc live view unavailable: {refusal}"));
        }
        let _starting = session.start_work(self).await;
        let shared = session.shared_browser().ok_or("no shared browser")?;
        let viewer_id = &request.viewer_id;
        let mark = uuid::Uuid::new_v4();
        // A reconnect: the viewer's old connection goes first.
        let previous = {
            let mut streams = session.streams.lock().await;
            streams.opening.insert(viewer_id.clone(), mark);
            let previous = streams.open.remove(viewer_id);
            session.note_streams(&streams);
            previous
        };
        let opened = self.open_stream(session, &shared, request, previous).await;
        let mut streams = session.streams.lock().await;
        let ours = streams.opening.get(viewer_id) == Some(&mark);
        if ours {
            streams.opening.remove(viewer_id);
        }
        let over = opened
            .as_ref()
            .is_ok_and(|(stream, _)| streams.ended.contains(&stream.stream_id));
        if streams.opening.is_empty() {
            streams.ended.clear();
        }
        let mut output = match opened {
            Ok(_) if over => {
                session.note_streams(&streams);
                return Err("the stream ended while it opened".to_string());
            }
            Ok((stream, output)) if ours => {
                tracing::info!(
                    session_id = %session.id,
                    %viewer_id,
                    density = stream.density,
                    frame_width = output.frame_width,
                    frame_height = output.frame_height,
                    "live-view stream offered"
                );
                streams.open.insert(viewer_id.clone(), stream);
                session.note_streams(&streams);
                output
            }
            Ok((stream, _)) => {
                drop(streams);
                close_stream(&stream, "stopped").await;
                return Err("the stream was stopped while it opened".to_string());
            }
            Err(error) => {
                session.note_streams(&streams);
                tracing::warn!(session_id = %session.id, %viewer_id, %error, "live-view stream refused");
                return Err(error);
            }
        };
        drop(streams);
        session.touch();
        session.watch_fields_soon(&self.emitter);
        // A viewer sends its size and starts its stream at once. A resize that
        // landed while the host was opening this stream found no stream to
        // tell: bring it, and this answer, to the size the tab has now.
        for _ in 0..3 {
            let (width, height) = session.settled_viewport().await;
            if (width, height) == (output.width, output.height) {
                break;
            }
            let Some((frame_width, frame_height)) = self.resize_streams(session).await else {
                break;
            };
            output = crate::functions::stream::StreamStartOutput {
                width,
                height,
                frame_width,
                frame_height,
                ..output
            };
        }
        Ok(output)
    }

    /// The host's part of `stream_start`, for which nobody else waits but
    /// another stream of the same tab.
    async fn open_stream(
        self: &Arc<Self>,
        session: &Arc<Session>,
        shared: &Arc<SharedBrowser>,
        request: &crate::functions::stream::StreamRequest,
        previous: Option<StreamViewer>,
    ) -> Result<(StreamViewer, crate::functions::stream::StreamStartOutput), String> {
        let mut host = match self.live_host(shared, None).await {
            Ok(host) => host,
            Err(error) => {
                if let Some(previous) = &previous {
                    close_stream(previous, "replaced").await;
                }
                return Err(error);
            }
        };
        let cfg = self.config.load_full();
        let density = request.scale.min(shared.frame_density).max(0.5);
        // A fresh id per open: a late `closed` from the stream this one
        // replaces can then never end the new one.
        let fresh_id = || {
            let mark = uuid::Uuid::new_v4().simple().to_string();
            format!("{}/{}/{}", session.id, request.viewer_id, &mark[..8])
        };
        let mut stream_id = fresh_id();
        let ice_servers: Vec<serde_json::Value> = cfg
            .live_view_ice_servers
            .iter()
            .filter_map(|server| serde_json::to_value(server).ok())
            .collect();
        let previous =
            previous.map(|p| serde_json::json!({ "stream_id": p.stream_id, "reason": "replaced" }));
        let _capturing = session.capturing.lock().await;
        session.document_settled().await;
        let (width, height) = session.settled_viewport().await;
        let mut args = serde_json::json!({
            "stream_id": stream_id,
            "target_id": session.target_id(),
            "width": width,
            "height": height,
            "density": density,
            "fps": 60,
            "max_bitrate_kbps": cfg.live_view_max_kbps(),
            "ice_servers": ice_servers,
            "input": !session.read_only,
            "screen": request.screen.map(|(width, height)| {
                serde_json::json!({ "width": width, "height": height })
            }),
        });
        let open = async |host: &crate::live::LiveHost, args: serde_json::Value| {
            if let Some(previous) = &previous {
                host.call("close", previous.clone()).await?;
            }
            host.call("open", args).await
        };
        let mut offer = open(&host, args.clone()).await;
        // Once more, with a new host in place of one that hangs or cannot
        // have the tab.
        let again = match &offer {
            Err(why @ CallError::Gone(_)) => Some(why),
            Err(why @ CallError::Held(_)) => {
                let others_watch = self
                    .live_sessions()
                    .iter()
                    .any(|other| other.id != session.id && other.streamed());
                let mut held = session.live_held.lock().unwrap_or_else(|p| p.into_inner());
                held.load_again(others_watch, std::time::Instant::now())
                    .then_some(why)
            }
            _ => None,
        };
        if let Some(why) = again {
            offer = match self.live_host(shared, Some((&host, why))).await {
                Ok(fresh) => {
                    host = fresh;
                    stream_id = fresh_id();
                    args["stream_id"] = stream_id.clone().into();
                    open(&host, args).await
                }
                Err(error) => Err(CallError::Failed(error)),
            };
        }
        let offer = offer.map_err(|error| error.to_string())?;
        let mut held = session.live_held.lock().unwrap_or_else(|p| p.into_inner());
        held.freed();
        drop(held);
        let (frame_width, frame_height) = frame_size(&offer).unwrap_or_default();
        let output = crate::functions::stream::StreamStartOutput {
            stream_id: stream_id.clone(),
            sdp: offer
                .get("sdp")
                .and_then(serde_json::Value::as_str)
                .ok_or("the live-view host returned no offer")?
                .to_string(),
            width,
            height,
            frame_width,
            frame_height,
            input: offer
                .get("input")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            ice_servers,
        };
        let lease = std::time::Duration::from_millis(request.lease_ms);
        let stream = StreamViewer {
            stream_id,
            host,
            expires_at: std::time::Instant::now() + lease,
            density,
        };
        Ok((stream, output))
    }

    /// `browser::stream::answer`: hand the viewer's answer to the host.
    pub async fn stream_answer(
        self: &Arc<Self>,
        session: &Arc<Session>,
        viewer_id: &str,
        sdp: &str,
    ) -> Result<(), String> {
        let (stream_id, host) = {
            let streams = session.streams.lock().await;
            streams
                .open
                .get(viewer_id)
                .filter(|viewer| !viewer.host.closed())
                .map(|viewer| (viewer.stream_id.clone(), viewer.host.clone()))
                .ok_or_else(|| format!("no live-view stream for viewer '{viewer_id}'; start one"))?
        };
        host.call(
            "answer",
            serde_json::json!({ "stream_id": stream_id, "sdp": sdp }),
        )
        .await
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// `browser::stream::renew`: move the lease's end (and the density, if
    /// the viewer moved to another screen). False when the stream is gone.
    pub async fn stream_renew(
        self: &Arc<Self>,
        session: &Arc<Session>,
        viewer_id: &str,
        scale: Option<f64>,
        lease_ms: u64,
    ) -> bool {
        let (alive, moved) = {
            let mut streams = session.streams.lock().await;
            match streams.open.get_mut(viewer_id) {
                Some(viewer) if !viewer.host.closed() => {
                    viewer.expires_at =
                        std::time::Instant::now() + std::time::Duration::from_millis(lease_ms);
                    let mut moved = None;
                    if let (Some(scale), Some(shared)) = (scale, session.shared_browser()) {
                        let density = scale.min(shared.frame_density).max(0.5);
                        if (density - viewer.density).abs() > f64::EPSILON {
                            viewer.density = density;
                            moved = Some((viewer.stream_id.clone(), density));
                        }
                    }
                    (true, moved)
                }
                _ => (streams.opening.contains_key(viewer_id), None),
            }
        };
        if alive {
            session.touch();
        }
        if let Some(moved) = moved {
            self.resize_streams_at(session, Some(moved)).await;
        }
        alive
    }

    /// `browser::stream::stop`: end this viewer's stream. False when it
    /// held none.
    pub async fn stream_stop(self: &Arc<Self>, session: &Arc<Session>, viewer_id: &str) -> bool {
        let removed = {
            let mut streams = session.streams.lock().await;
            // One that still opens is closed as soon as it is there.
            let opening = streams.opening.remove(viewer_id).is_some();
            let removed = streams.open.remove(viewer_id);
            session.note_streams(&streams);
            if removed.is_none() && !opening {
                return false;
            }
            removed
        };
        if let Some(stream) = removed {
            close_stream(&stream, "stopped").await;
        }
        session.touch();
        true
    }

    /// The tab's viewport changed (`browser::resize`): every stream of it
    /// captures at the new size and tells its viewer the new coordinate
    /// space. Nothing to renegotiate. The size of its frames then; None
    /// without a stream.
    pub async fn resize_streams(self: &Arc<Self>, session: &Arc<Session>) -> Option<(u32, u32)> {
        self.resize_streams_at(session, None).await
    }

    async fn resize_streams_at(
        self: &Arc<Self>,
        session: &Arc<Session>,
        moved: Option<(String, f64)>,
    ) -> Option<(u32, u32)> {
        // Their own host, and not whichever is being opened: a page that
        // changes its size does not wait for that.
        let host = {
            let streams = session.streams.lock().await;
            let mut hosts = streams.open.values().map(|stream| &stream.host);
            hosts.find(|host| !host.closed())?.clone()
        };
        let (width, height) = session.viewport();
        let mut args = serde_json::json!({
            "target_id": session.target_id(),
            "width": width,
            "height": height,
        });
        if let Some((stream_id, density)) = moved {
            args["moved"] = serde_json::json!({ "stream_id": stream_id, "density": density });
        }
        match host.call("resize", args).await {
            Ok(resized) => frame_size(&resized),
            Err(error) => {
                tracing::debug!(session_id = %session.id, %error, "live-view resize failed");
                None
            }
        }
    }

    /// Drop every stream whose lease lapsed: its viewer went away without a
    /// stop (a closed window), so it stops holding the tab awake.
    async fn reap_streams(self: &Arc<Self>) {
        let now = std::time::Instant::now();
        for session in self.live_sessions() {
            let lapsed: Vec<StreamViewer> = {
                let mut streams = session.streams.lock().await;
                let ids: Vec<String> = streams
                    .open
                    .iter()
                    .filter(|(_, viewer)| viewer.expires_at <= now || viewer.host.closed())
                    .map(|(id, _)| id.clone())
                    .collect();
                let lapsed = ids
                    .iter()
                    .filter_map(|id| streams.open.remove(id))
                    .collect();
                session.note_streams(&streams);
                lapsed
            };
            for stream in lapsed {
                tracing::info!(session_id = %session.id, stream_id = %stream.stream_id, "live-view stream lease lapsed");
                close_stream(&stream, "lapsed").await;
                session.touch();
            }
        }
    }

    /// Run `reap_viewers` every `VIEWER_REAP_INTERVAL` for as long as the
    /// registry lives. Nothing to do outside a runtime (unit tests that only
    /// build the registry).
    fn spawn_viewer_reaper(self: &Arc<Self>) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let sessions = Arc::downgrade(self);
        runtime.spawn(async move {
            let mut tick = tokio::time::interval(VIEWER_REAP_INTERVAL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                let Some(sessions) = sessions.upgrade() else {
                    return;
                };
                sessions.reap_viewers().await;
                sessions.reap_streams().await;
                sessions.previews.reap(&sessions.list_tabs());
                let live = sessions.live_sessions();
                let reaps = live.iter().map(|session| async {
                    session.reap_asks(&sessions.emitter).await;
                    session.reap_fields().await;
                });
                futures::future::join_all(reaps).await;
            }
        });
    }

    /// Force a fresh screencast frame (e.g. after a viewport resize) without
    /// racing the acquire/release counter: hold a consumer slot of our own
    /// while restarting the cast (`Session::restart_cast`, which also sizes
    /// its frames to the new viewport), so a real viewer's release cannot
    /// hit the 1 -> 0 stop transition mid-restart. With no other viewer the
    /// acquire starts and the release stops the cast; both are the counted
    /// paths, so the counter and the CDP state stay in step.
    pub async fn nudge_screencast(&self, session: &Arc<Session>) {
        if self.acquire_screencast(session).await.is_err() {
            return;
        }
        let restarted = {
            let _cast = session.cast.lock().await;
            let others = session
                .screencast_consumers
                .load(std::sync::atomic::Ordering::Relaxed)
                > 1;
            if others {
                session.restart_cast(self.cast_quality(), false).await;
            }
            others
        };
        if restarted {
            self.expect_fresh_frame(session, true);
        }
        self.release_screencast(session).await;
    }

    /// Switch the page between phone and desktop emulation, the half of
    /// `browser::resize`'s `mobile` the device-metrics override does not
    /// cover: touch input (`navigator.maxTouchPoints`, `(pointer: coarse)`,
    /// touch events) and an Android Chrome user agent with client hints, of
    /// the running Chromium's major version (`Browser.getVersion`). Back on
    /// desktop the page gets the touch setting and user agent it was opened
    /// with. True when the mode changed; the user agent reaches the page on
    /// its next load.
    pub async fn emulate_mobile(
        &self,
        session: &Arc<Session>,
        mobile: bool,
    ) -> Result<bool, String> {
        if session.is_mobile() == mobile {
            return Ok(false);
        }
        // Lightpanda and Obscura take no touch or agent emulation; their
        // resize stays the device-metrics override it always was.
        if matches!(&session.backing, Backing::Shared(shared) if shared.engine.is_spawned_server())
        {
            session.mobile.store(mobile, Ordering::Relaxed);
            return Ok(true);
        }
        let page = &session.page;
        let failed = |what: &str, e: CdpError| format!("mobile emulation failed ({what}): {e}");
        if mobile {
            let version = page
                .execute(cdp_browser::GetVersionParams::default())
                .await
                .map_err(|e| failed("browser version", e))?
                .result;
            let full = resize::chrome_version(&version.product)
                .or_else(|| resize::chrome_version(&version.user_agent))
                .ok_or_else(|| {
                    format!(
                        "mobile emulation needs a Chromium; this browser reports '{}'",
                        version.product
                    )
                })?;
            let major = full.split('.').next().unwrap_or(full);
            let touch = cdp_emulation::SetTouchEmulationEnabledParams::builder()
                .enabled(true)
                .max_touch_points(5)
                .build()
                .map_err(|e| format!("mobile emulation failed: {e}"))?;
            page.execute(touch).await.map_err(|e| failed("touch", e))?;
            let agent = cdp_emulation::SetUserAgentOverrideParams::builder()
                .user_agent(resize::android_user_agent(major))
                .platform("Linux armv8l")
                .user_agent_metadata(resize::android_user_agent_metadata(full))
                .build()
                .map_err(|e| format!("mobile emulation failed: {e}"))?;
            page.execute(agent)
                .await
                .map_err(|e| failed("user agent", e))?;
        } else {
            match &session.backing {
                // As `wake` opened it: chromiumoxide's page setup turns touch
                // emulation on (one touch point) with the viewport, and the
                // tab carries the browser's own agent minus `Headless`.
                Backing::Shared(shared) => {
                    page.execute(cdp_emulation::SetTouchEmulationEnabledParams::new(true))
                        .await
                        .map_err(|e| failed("touch", e))?;
                    page.execute(cdp_network::SetUserAgentOverrideParams::new(
                        shared.user_agent(),
                    ))
                    .await
                    .map_err(|e| failed("user agent", e))?;
                }
                // A tab of the user's own browser had no overrides: an empty
                // agent clears the one set here.
                Backing::Own(_) => {
                    page.execute(cdp_emulation::SetTouchEmulationEnabledParams::new(false))
                        .await
                        .map_err(|e| failed("touch", e))?;
                    page.execute(cdp_emulation::SetUserAgentOverrideParams::new(""))
                        .await
                        .map_err(|e| failed("user agent", e))?;
                }
            }
        }
        session.mobile.store(mobile, Ordering::Relaxed);
        tracing::info!(session_id = %session.id, mobile, "phone emulation switched");
        Ok(true)
    }

    /// Release a screencast consumer. Stops the Chromium screencast on the
    /// 1->0 transition, leaving it running while any other consumer remains
    /// (so stopping a recording never cuts off a UI viewer). Never
    /// underflows. Watching counts as using the tab, so the release also
    /// touches it — the inactivity clock starts when the viewer leaves. The
    /// touch comes after the count drops, so the idle timer it wakes sees
    /// the tab unwatched.
    pub async fn release_screencast(&self, session: &Arc<Session>) {
        let _cast = session.cast.lock().await;
        let prev = session
            .screencast_consumers
            .fetch_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |n| n.checked_sub(1),
            )
            .unwrap_or(0);
        session.touch();
        if prev == 1 {
            let _ = session
                .page
                .execute(cdp_page::StopScreencastParams::default())
                .await;
            self.previews.cast_changed(&session.id);
        }
    }

    /// Worker shutdown: close every page and every browser. Regular tabs stay
    /// in `tabs.json` and come back asleep on the next boot.
    pub async fn stop_all(self: &Arc<Self>) {
        self.stopping.store(true, Ordering::SeqCst);
        // Side by side: the pages drawn for `render-html` must not use up the
        // time Chromium needs to write its profile.
        tokio::join!(self.html_renderer.close(), self.stop_tabs());
    }

    async fn stop_tabs(self: &Arc<Self>) {
        // Bounded: a page that does not answer must not use up the time
        // Chromium needs to write its profile. Listed before: a tab that is
        // stuck while closing has already left the lists.
        let (tabs, live) = (self.list_tabs(), self.live_sessions());
        // Side by side: a slow page must not keep the worker from closing its
        // tab in somebody else's browser, which outlives the worker.
        let pages = futures::future::join_all(
            live.iter()
                .map(|session| self.sleep_inner(&session.id, "stopped")),
        );
        if tokio::time::timeout(STOP_PAGES_GRACE, pages).await.is_err() {
            tracing::warn!("a page did not close in time; closing the browser with it open");
            for tab in tabs.iter().filter(|tab| !tab.persists()) {
                tab.remove_download_files(true);
            }
            for session in &live {
                session.remove_upload_dirs();
            }
        }
        let _ = std::fs::remove_dir(&self.temporary_uploads);
        // Side by side too: each writes a profile, and none waits for another.
        let browser = self.close_every_browser(STOP_CLOSE_GRACE);
        if tokio::time::timeout(STOP_BROWSER_GRACE, browser)
            .await
            .is_err()
        {
            tracing::warn!("a browser was still busy when the worker had to stop");
        }
    }
}

/// `Browser::pages()` reads the handler's tracked targets, which populate
/// asynchronously from `Target.targetCreated` events fired after connect.
/// Called immediately, it races those events and returns empty against a
/// browser that has tabs. Poll briefly until a page target appears (or the
/// budget expires — a browser with genuinely no page tabs returns empty).
async fn discovered_pages(browser: &Browser) -> Result<Vec<Page>, String> {
    const ATTEMPTS: u32 = 20;
    for attempt in 0..ATTEMPTS {
        let pages = browser
            .pages()
            .await
            .map_err(|e| format!("failed to list tabs: {e}"))?;
        if !pages.is_empty() || attempt == ATTEMPTS - 1 {
            return Ok(pages);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    Ok(Vec::new())
}

/// Spawn the interactive Chromium on `profile_dir`: the provider's build when
/// one is `provided`, else (and when that build does not start) the resolved
/// Chromium, reaping an orphan from a killed worker once if it still holds
/// the profile lock.
async fn launch_chromium(
    cfg: &WorkerConfig,
    headless: bool,
    profile: &std::path::Path,
    live_extension: Option<&std::path::Path>,
    provided: Option<&crate::chromium::provider::Prepared>,
) -> Result<(Browser, chromiumoxide::Handler), String> {
    let create_profile = || {
        crate::profile::create_private_dir(profile)
            .map_err(|e| format!("cannot create profile dir {}: {e}", profile.display()))
    };
    if let Some(prepared) = provided {
        create_profile()?;
        // A download in the worker's own cache, sandboxed as the managed
        // Chromium download is.
        let resolved = crate::chromium::Resolved {
            path: prepared.executable.clone(),
            source: crate::chromium::Source::Managed,
        };
        match launch_resolved(
            cfg,
            &resolved,
            headless,
            profile,
            live_extension,
            Some(&prepared.launch),
        )
        .await
        {
            Ok(launched) => {
                crate::chromium::provider::note_launched(prepared);
                return Ok(launched);
            }
            // Only the exit status: the build's stderr may echo what its
            // provider passed it.
            Err(failure) => {
                crate::chromium::provider::note_launch_failed(prepared, failure.exit_code)
            }
        }
    }
    // One resolver for the launcher, browser::doctor and
    // browser::chromium::status, so what they report is what launches. A
    // miss is reported with the `chromium_missing` marker and the way out,
    // never as chromiumoxide's bare "Could not auto detect" string.
    let resolved = crate::chromium::resolve_executable(cfg)
        .ok_or_else(|| crate::chromium::missing_error(cfg))?;
    create_profile()?;
    launch_resolved(cfg, &resolved, headless, profile, live_extension, None)
        .await
        .map_err(|failure| failure.message)
}

/// Why a launch failed: chromiumoxide's words (with Chromium's stderr), and
/// the exit status when the process exited.
struct LaunchFailure {
    message: String,
    exit_code: Option<i32>,
}

impl LaunchFailure {
    fn of(error: &CdpError) -> Self {
        let exit_code = match error {
            CdpError::LaunchExit(status, _) => status.code(),
            _ => None,
        };
        Self {
            message: format!("failed to launch Chromium: {error}"),
            exit_code,
        }
    }

    /// One before any process ran.
    fn unstarted(message: String) -> Self {
        Self {
            message,
            exit_code: None,
        }
    }
}

/// Launch `resolved` (with a provider's switches and environment when
/// `provided`), retrying once after reaping an orphan on the profile, or
/// without the sandbox when a cache copy aborted for want of one.
async fn launch_resolved(
    cfg: &WorkerConfig,
    resolved: &crate::chromium::Resolved,
    headless: bool,
    profile: &std::path::Path,
    live_extension: Option<&std::path::Path>,
    provided: Option<&crate::chromium::provider::Launch>,
) -> Result<(Browser, chromiumoxide::Handler), LaunchFailure> {
    let no_sandbox = crate::chromium::needs_no_sandbox(resolved);
    if no_sandbox {
        tracing::warn!(
            path = %resolved.path.display(),
            "launching chromium with --no-sandbox: this Linux blocks the user-namespace sandbox \
             for binaries without an AppArmor profile"
        );
    }
    tracing::debug!(path = %resolved.path.display(), source = resolved.source.as_str(), "launching chromium");
    // Pages get theirs from the worker (`SharedBrowser::user_agent`), but a
    // window that a site opens asks for its first document before that, and
    // sites that refuse "HeadlessChrome" have sign-ins in one. A provider's
    // browser says what it wants to, and Windows prints no version.
    let user_agent = match headless && provided.is_none() && !cfg!(windows) {
        true => {
            let version = crate::functions::doctor::version_soon(&resolved.path).await;
            version.and_then(|version| resize::plain_user_agent(&version))
        }
        false => None,
    };
    let start = |no_sandbox| {
        start_chromium(
            cfg,
            &resolved.path,
            no_sandbox,
            headless,
            profile,
            live_extension,
            provided,
            user_agent.as_deref(),
        )
    };
    match start(no_sandbox).await {
        Ok(launched) => Ok(launched),
        Err(first) if reap_orphan_chromium(profile, false) => {
            // A provided build's error is not logged whole: its stderr may
            // echo what its provider passed it.
            if provided.is_some() {
                tracing::warn!(
                    exit_code = first.exit_code,
                    "launch failed against an orphaned Chromium; reaped it, retrying"
                );
            } else {
                tracing::warn!(error = %first.message, "launch failed against an orphaned Chromium; reaped it, retrying");
            }
            let retry_no_sandbox = no_sandbox
                || sandbox_abort_on_cache_copy(resolved, &first.message, provided.is_none());
            start(retry_no_sandbox).await
        }
        Err(e)
            if !no_sandbox
                && sandbox_abort_on_cache_copy(resolved, &e.message, provided.is_none()) =>
        {
            // The probe and sysctls said the sandbox would work, yet Chromium
            // aborted: remember it (browser::chromium::status then reports
            // `sandboxed: false`) and relaunch once without the sandbox.
            tracing::warn!(
                path = %resolved.path.display(),
                error = %if provided.is_some() { "<provided build>" } else { e.message.as_str() },
                "chromium aborted with \"No usable sandbox\"; relaunching once with --no-sandbox"
            );
            start(true).await
        }
        Err(e) => Err(e),
    }
}

/// One start of Chromium on `profile`. Each start forgets the pages the last
/// one had open: an orphan reaped in between leaves its own list behind.
#[allow(clippy::too_many_arguments)]
async fn start_chromium(
    cfg: &WorkerConfig,
    executable: &std::path::Path,
    no_sandbox: bool,
    headless: bool,
    profile: &std::path::Path,
    live_extension: Option<&std::path::Path>,
    provided: Option<&crate::chromium::provider::Launch>,
    user_agent: Option<&str>,
) -> Result<(Browser, chromiumoxide::Handler), LaunchFailure> {
    let keep_logins = crate::profile::forget_open_pages(profile);
    let config = build_browser_config(
        cfg,
        executable,
        no_sandbox,
        headless,
        profile,
        keep_logins,
        live_extension,
        provided,
        user_agent,
    )
    .map_err(LaunchFailure::unstarted)?;
    crate::own_group::on_lasting_thread(Browser::launch(config))
        .await
        .map_err(LaunchFailure::unstarted)?
        .map_err(|e| LaunchFailure::of(&e))
}

/// Chromium aborted for want of a sandbox and it is a copy the worker may
/// launch with `--no-sandbox`; remembers it for status and doctor when
/// `remember` (the browser's own Chromium: a provider's build that aborts
/// says nothing about the machine's sandbox).
pub(crate) fn sandbox_abort_on_cache_copy(
    resolved: &crate::chromium::Resolved,
    error: &str,
    remember: bool,
) -> bool {
    let hit = crate::chromium::is_no_usable_sandbox(error)
        && crate::chromium::runs_without_sandbox(resolved.source, true);
    if hit && remember {
        crate::chromium::mark_sandbox_failed();
    }
    hit
}

/// Open a page target in the shared browser. chromiumoxide's `new_page`
/// resolves only once the main frame reports `Page.lifecycleEvent(load)`,
/// which Chromium replays the moment lifecycle events are enabled;
/// Lightpanda (and Obscura, treated alike) emits it on a real navigation
/// only, so a fresh `about:blank` target never counts as loaded and
/// `new_page` would wait forever. There the target is created raw and the
/// handler's `get_page` (which needs the session, not the load) is polled
/// while it attaches and initializes.
async fn open_page(
    shared: &SharedBrowser,
    params: cdp_target::CreateTargetParams,
) -> Result<Page, chromiumoxide::error::CdpError> {
    let browser = shared.browser.lock().await;
    if !shared.engine.is_spawned_server() {
        return browser.new_page(params).await;
    }
    let target_id = browser.execute(params).await?.result.target_id;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match browser.get_page(target_id.clone()).await {
            Ok(page) => return Ok(page),
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// How long a spawned `serve` gets to start listening before the launch is
/// reported failed. Both binaries start in well under a second.
const SERVER_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Spawn the engine's `serve` (`lightpanda serve` or `obscura serve`) on a
/// free loopback port and connect to it over CDP. The child is returned to
/// be owned (and ended) by the `SharedBrowser`. Cookies persist in
/// `profile_dir`: Lightpanda loads and writes `cookies.json` there
/// (`--cookie` / `--cookie-jar`), Obscura keeps its own `cookies.json` in
/// its `--storage-dir`. Loopback and private networks are reachable
/// (Obscura blocks them unless told otherwise), so a dev server on
/// localhost loads; the worker's own scheme allowlist and origin policies
/// still gate every navigation.
async fn launch_server(
    cfg: &WorkerConfig,
    profile_dir: &std::path::Path,
) -> Result<(Browser, chromiumoxide::Handler, tokio::process::Child), String> {
    let name = cfg.engine.as_str();
    let bin = doctor::detect_executable(cfg).ok_or_else(|| {
        let issue = doctor::missing_executable_issue(cfg);
        format!("{}; {}", issue.what, issue.enable_how)
    })?;
    crate::profile::create_private_dir(profile_dir)
        .map_err(|e| format!("cannot create profile dir {}: {e}", profile_dir.display()))?;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map_err(|e| format!("no free loopback port for {name}: {e}"))?
        .port();
    reap_orphan_server(name, profile_dir);
    let cookie_jar = profile_dir.join("cookies.json");
    let mut command = tokio::process::Command::new(&bin);
    command
        .arg("serve")
        .args(["--host", "127.0.0.1", "--port", &port.to_string()]);
    match cfg.engine {
        BrowserEngine::Obscura => {
            command
                .arg("--storage-dir")
                .arg(profile_dir)
                .args(["--allow-private-network", "--quiet"]);
        }
        _ => {
            command.arg("--cookie-jar").arg(&cookie_jar);
            if cookie_jar.is_file() {
                command.arg("--cookie").arg(&cookie_jar);
            }
        }
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        // Quiet unless it fails (its default log level is warn): a crash
        // message is what an operator needs in the worker's own log.
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", bin.display()))?;
    if let Some(pid) = child.id() {
        let _ = std::fs::write(profile_dir.join(SERVER_PID_FILE), pid.to_string());
    }

    // Straight to the socket: both serve CDP on `/`, and Lightpanda's
    // `/json/version` lacks the `V8-Version`/`WebKit-Version` fields
    // chromiumoxide's discovery parser insists on (it would silently fall
    // back to dialing the http URL as a websocket).
    let endpoint = format!("ws://127.0.0.1:{port}/");
    let deadline = tokio::time::Instant::now() + SERVER_READY_TIMEOUT;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("{name} exited before serving CDP: {status}"));
        }
        let handler_config = chromiumoxide::handler::HandlerConfig {
            viewport: Some(chromiumoxide::handler::viewport::Viewport {
                width: cfg.viewport_width,
                height: cfg.viewport_height,
                ..Default::default()
            }),
            ..checking_certificates()
        };
        match Browser::connect_with_config(endpoint.clone(), handler_config).await {
            Ok((browser, handler)) => {
                tracing::info!(engine = name, port, profile = %profile_dir.display(), "engine serve started");
                return Ok((browser, handler, child));
            }
            Err(e) if tokio::time::Instant::now() < deadline => {
                tracing::debug!(engine = name, error = %e, "engine not accepting CDP yet");
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            Err(e) => {
                terminate_child(&mut child).await;
                return Err(format!("{name} did not accept CDP on {endpoint}: {e}"));
            }
        }
    }
}

/// Left to its default, chromiumoxide has every tab take any certificate.
fn checking_certificates() -> chromiumoxide::handler::HandlerConfig {
    chromiumoxide::handler::HandlerConfig {
        ignore_https_errors: false,
        ..Default::default()
    }
}

/// Where `launch_server` notes its child's pid, for the next launch to reap
/// it if this worker died without closing it.
const SERVER_PID_FILE: &str = "serve.pid";

/// A worker killed without cleanup leaves its `serve` child running
/// (nothing ties the child to the parent). When the pid noted at the last
/// launch still runs that engine's `serve` on THIS profile directory, end
/// it; nothing else is ever touched.
#[cfg(not(unix))]
fn reap_orphan_server(_name: &str, _profile: &std::path::Path) {}

#[cfg(unix)]
fn reap_orphan_server(name: &str, profile: &std::path::Path) {
    let pid_file = profile.join(SERVER_PID_FILE);
    let Some(pid) = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|raw| raw.trim().parse::<i32>().ok())
    else {
        return;
    };
    let _ = std::fs::remove_file(&pid_file);
    let Ok(ps) = std::process::Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
    else {
        return;
    };
    let command = String::from_utf8_lossy(&ps.stdout);
    if !command.contains(name) || !command.contains(&*profile.to_string_lossy()) {
        return;
    }
    tracing::warn!(
        pid,
        engine = name,
        "reaping an orphaned engine serve from a previous run"
    );
    // SAFETY: plain libc call on a pid we just verified runs this engine on
    // our own profile directory.
    unsafe {
        libc::kill(pid, libc::SIGKILL);
    }
}

/// One process for the whole profile, like a browser: Chromium holds a
/// process singleton per profile, which is exactly why every tab of it shares
/// one process instead of getting its own.
#[allow(clippy::too_many_arguments)]
fn build_browser_config(
    cfg: &WorkerConfig,
    executable: &std::path::Path,
    no_sandbox: bool,
    headless: bool,
    profile_dir: &std::path::Path,
    keep_logins: bool,
    live_extension: Option<&std::path::Path>,
    provided: Option<&crate::chromium::provider::Launch>,
    user_agent: Option<&str>,
) -> Result<BrowserConfig, String> {
    // Certificates are checked, but a dev server on localhost may sign its own.
    let mut builder = BrowserConfig::builder()
        .respect_https_errors()
        .arg("allow-insecure-localhost");
    // A provider that leaves default switches out gets chromiumoxide's
    // defaults without them; otherwise chromiumoxide adds its defaults
    // itself, exactly as without a provider.
    if let Some(launch) = provided.filter(|launch| !launch.drop.is_empty()) {
        builder = builder.disable_default_args();
        for (name, values) in crate::chromium::provider::DEFAULT_ARGS {
            if launch.drop.iter().any(|dropped| dropped == name) {
                continue;
            }
            builder = match values {
                [] => builder.arg(*name),
                values => builder.arg((*name, *values)),
            };
        }
    }
    // Every page opens with an explicit device scale factor of 1, so
    // screenshots, PDFs, picks and `act` coordinates stay in CSS pixels even
    // when `frame_density` makes the whole browser paint at a higher one. Where
    // a page can't have another than the browser's (`SharedBrowser::one_ratio`),
    // whoever takes a picture scales it back.
    builder = builder
        .window_size(cfg.viewport_width, cfg.viewport_height)
        .viewport(chromiumoxide::handler::viewport::Viewport {
            width: cfg.viewport_width,
            height: cfg.viewport_height,
            device_scale_factor: Some(1.0),
            ..Default::default()
        })
        .user_data_dir(profile_dir);
    let frame_density = cfg.frame_density();
    if frame_density > 1.0 {
        // The one way to get screencast frames denser than the viewport's
        // CSS pixels: the compositor then renders every page at this scale,
        // and each screencast caps its frames to what its viewers asked for
        // (`Session::frame_limits`).
        builder = builder.arg((
            "force-device-scale-factor",
            frame_density.to_string().as_str(),
        ));
    }
    if let Some(extension) = live_extension {
        // An extension list drops chromiumoxide's `--disable-extensions`
        // and passes `--load-extension`, which Chromium builds honor;
        // branded Chrome ignores it and gets the extension over CDP after
        // launch instead (`Sessions::load_live_extension`).
        builder = builder.extension(extension.to_string_lossy().to_string());
        for (flag, value) in crate::live::chromium_flags() {
            builder = match value {
                Some(value) => builder.arg((flag, value.as_str())),
                None => builder.arg(flag),
            };
        }
    }
    builder = if headless {
        builder.new_headless_mode()
    } else {
        builder.with_head()
    };
    if no_sandbox {
        builder = builder.no_sandbox();
    }
    if keep_logins {
        // Without it Chromium starts by deleting every cookie that has no
        // expiry, which is how many sites keep a login, and it starts often:
        // it quits whenever the last tab sleeps.
        // With a visible window Chromium offers to restore the old pages: the
        // last exit is noted as a crash (`profile::forget_open_pages`). The
        // switch that hides the offer also undoes that note.
        builder = builder.arg("restore-last-session");
    }
    if let Some(user_agent) = user_agent {
        builder = builder.arg(("user-agent", user_agent));
    }
    if let Some(launch) = provided {
        // A switch the browser passes too gets the provider's values after
        // its own (`--disable-features=TranslateUI,<theirs>`).
        for switch in &launch.add {
            builder = match &switch.value {
                Some(value) => builder.arg((switch.name.as_str(), value.as_str())),
                None => builder.arg(switch.name.as_str()),
            };
        }
        // In the launched process's environment only: never its arguments.
        builder = builder.envs(
            launch
                .env
                .iter()
                .map(|(name, value)| (name.clone(), value.expose().to_string())),
        );
    }
    // After the provider's environment, which must not replace it.
    let (executable, env) = crate::own_group::command(executable);
    if let Some((name, value)) = env {
        builder = builder.env(name, value);
    }
    builder.chrome_executable(executable).build()
}

/// A worker killed without cleanup leaves its Chromium alive holding the
/// profile's singleton lock; the next launch hands off to that orphan and
/// times out. When the lock names a process that is running on THIS profile,
/// kill it so the caller can launch again. Nothing else is ever touched.
///
/// `parentless` is for a caller that has not tried to launch: it also leaves
/// one alone whose own worker still runs and may be closing it.
#[cfg(not(unix))]
fn reap_orphan_chromium(_profile: &std::path::Path, _parentless: bool) -> bool {
    false
}

#[cfg(unix)]
fn reap_orphan_chromium(profile: &std::path::Path, parentless: bool) -> bool {
    let Ok(lock) = std::fs::read_link(profile.join("SingletonLock")) else {
        return false;
    };
    // The link target is `<hostname>-<pid>`.
    let Some(pid) = lock
        .to_string_lossy()
        .rsplit('-')
        .next()
        .and_then(|p| p.parse::<i32>().ok())
    else {
        return false;
    };
    let Ok(ps) = std::process::Command::new("ps")
        .args(["-ww", "-o", "ppid=,command=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    let command = String::from_utf8_lossy(&ps.stdout);
    // The lock can be old and its pid somebody else's by now: only a browser
    // started on this profile counts, not one that merely mentions it.
    if !command.contains(&format!("--user-data-dir={}", profile.display())) {
        return false;
    }
    let parent = command.split_whitespace().next().unwrap_or_default();
    if parentless && belongs_to_a_worker(parent) {
        return false;
    }
    // SAFETY: plain libc call on a pid we just verified runs Chromium on our
    // own profile directory.
    let killed = unsafe { libc::kill(pid, libc::SIGKILL) } == 0;
    if killed {
        std::thread::sleep(std::time::Duration::from_millis(300));
        // Still its lock, not one a new owner took meanwhile.
        if std::fs::read_link(profile.join("SingletonLock")).is_ok_and(|now| now == lock) {
            let _ = std::fs::remove_file(profile.join("SingletonLock"));
        }
    }
    killed
}

/// Whether another worker is among the parents, `pid` first: a wrapper script
/// may stand between it and its Chromium. Whatever took over a dead worker's
/// child (init, systemd, a container's first process) is none. Yes when `ps`
/// cannot say.
#[cfg(unix)]
fn belongs_to_a_worker(pid: &str) -> bool {
    // Parent and program name. The name alone: macOS says the path it was
    // started by.
    let look = |pid: &str| {
        let ps = std::process::Command::new("ps")
            .args(["-ww", "-o", "ppid=,comm=", "-p", pid])
            .output()
            .ok()?;
        let line = String::from_utf8_lossy(&ps.stdout).trim().to_string();
        let (parent, started) = line.split_once(char::is_whitespace)?;
        let name = std::path::Path::new(started.trim()).file_name()?.to_owned();
        Some((parent.to_string(), name))
    };
    let own = std::process::id().to_string();
    let Some((_, worker)) = look(&own) else {
        return true;
    };
    let mut pid = pid.to_string();
    // Deeper than any real chain; ends a loop of reused pids.
    for _ in 0..32 {
        // As a container's first process this one adopts orphans itself.
        if pid == own {
            return false;
        }
        match look(&pid) {
            Some((_, name)) if name == worker => return true,
            Some((parent, _)) if parent != "0" => pid = parent,
            _ => return false,
        }
    }
    false
}

/// The `http://` twin of an `https://` url on a local host whose TLS
/// handshake failed — `https://localhost:3000` against a plain dev server
/// answers `net::ERR_SSL_PROTOCOL_ERROR`. Public hosts never downgrade. A
/// refused certificate (`net::ERR_CERT_*`) is no reason to retry: that server
/// does speak TLS.
fn http_fallback_url(url: &str, error: &str) -> Option<String> {
    let tls_failure = error.starts_with("net::ERR_SSL_")
        || matches!(
            error,
            "net::ERR_CONNECTION_CLOSED" | "net::ERR_CONNECTION_RESET" | "net::ERR_EMPTY_RESPONSE"
        );
    if !tls_failure {
        return None;
    }
    let mut parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let local = match parsed.host()? {
        url::Host::Domain(host) => host == "localhost" || host.ends_with(".localhost"),
        url::Host::Ipv4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    if !local {
        return None;
    }
    let port = parsed.port();
    parsed.set_scheme("http").ok()?;
    // `set_scheme` keeps an explicit port; a bare https url moves to 80.
    parsed.set_port(port).ok()?;
    Some(parsed.to_string())
}

fn origin_gate_configured(config: &WorkerConfig) -> bool {
    config.origin_policies.is_some() || config.default_origin_policy.is_some()
}

fn origin_access_denial(config: &WorkerConfig, url: &str) -> Option<String> {
    if origin_policy_for(config, url).access {
        return None;
    }
    Some(format!(
        "origin '{}' is denied by {} (access)",
        origin_label(url),
        origin_policy_config_key_for(config, url)
    ))
}

/// A top-document navigation committed: the tab gets its title, the history
/// panel learns about it, observers of `browser::on-navigated` hear it, and
/// regular tabs are saved. The tab already has the address (`Tab::arrive`):
/// set here, after the awaits, it could land behind a later move.
async fn note_navigation(sessions: &Arc<Sessions>, session: &Arc<Session>, url: &str) {
    // At once: the worker may stop while the title is on its way. Not the blank
    // page a sleeping tab opens on before its own.
    if session.tab.persists() && url != "about:blank" {
        sessions.persist();
    }
    // A wedged renderer must not stall the navigation pump on a title read;
    // after a short wait the visit records untitled.
    let title = tokio::time::timeout(std::time::Duration::from_secs(2), session.page.get_title())
        .await
        .ok()
        .and_then(|r| r.ok())
        .flatten()
        .unwrap_or_default();
    session.tab.set_location("", Some(&title)); // the title alone
    session.tab.record_visit(url, &title);
    if session.tab.persists() {
        sessions.persist();
    }
    sessions
        .emitter
        .emit(
            EventKind::Navigated,
            &session.id,
            &NavigatedEvent {
                session_id: session.id.clone(),
                url: url.to_string(),
                timestamp: now_ms(),
            },
        )
        .await;
}

/// The page's title changed (reported by the title watcher): keep it on the
/// tab and tell the tab strip (`browser::on-session-updated`).
async fn note_title(sessions: &Arc<Sessions>, session: &Arc<Session>, title: &str) {
    if !session.tab.retitle(title) {
        return;
    }
    if session.tab.persists() {
        sessions.persist();
    }
    sessions.emit_updated(&session.tab).await;
}

/// A handler error that means the CDP socket itself is gone (closed, reset,
/// unreadable): nothing more will ever arrive on it.
fn connection_lost(error: &CdpError) -> bool {
    matches!(error, CdpError::Ws(_) | CdpError::Io(_))
}

/// The page's icon changed (reported by the watcher): keep it on the tab and
/// tell the tab strip, like a title change.
async fn note_favicon(sessions: &Arc<Sessions>, session: &Arc<Session>, icon: &str) {
    if !session.tab.set_favicon(icon) {
        return;
    }
    if session.tab.persists() {
        sessions.persist();
    }
    sessions.emit_updated(&session.tab).await;
}

/// Largest icon the tab keeps: a `data:` URL past this (a multi-size .ico)
/// stays out of every `sessions::list` and `tabs.json`, and the tab shows no
/// icon.
const FAVICON_MAX_LEN: usize = 24 * 1024;

/// What the tab strip gets for a reported or stored icon: it, or nothing.
fn shown_icon(icon: &str) -> &str {
    if favicon_ok(icon) { icon } else { "" }
}

/// Whether a reported icon is safe and small enough for the tab strip's
/// `<img>`: an image `data:` URL under the cap. Never an address: the
/// console would load it from the viewer's own machine, and the site would
/// learn who watches the tab.
fn favicon_ok(icon: &str) -> bool {
    if icon.len() > FAVICON_MAX_LEN {
        return false;
    }
    // The second is what an icon served without a content type reads as.
    ["data:image/", "data:application/octet-stream"]
        .iter()
        .any(|kind| {
            icon.get(..kind.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(kind))
        })
}

/// The tab's inactivity timer: sleeps until `last_used + inactive_after_ms`
/// and puts the tab to sleep then (incognito and attached tabs close). Use
/// re-arms it (`Tab::touch`), a watching viewer or a recording holds it off
/// until released, and `inactive_after_ms: 0` disables it until the setting
/// changes. Between those events and the deadline nothing wakes.
fn spawn_idle_timer(sessions: Arc<Sessions>, session: Arc<Session>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_check = 0;
        loop {
            crate::deadline::until_due(&session.tab.activity, || {
                let inactive_after_ms = sessions.config.load().inactive_after_ms;
                // A recording holds a screencast consumer too; a live-view
                // stream holds the tab like a viewer.
                if inactive_after_ms == 0 || sessions.is_needed(&session) {
                    return None;
                }
                let due_ms = session
                    .last_used_ms()
                    .max(last_check)
                    .saturating_add(inactive_after_ms as i64);
                let wait = due_ms.saturating_sub(now_ms()).max(0) as u64;
                Some(tokio::time::Instant::now() + std::time::Duration::from_millis(wait))
            })
            .await;
            // Shutdown aborts this timer. Finish closing the page on its own
            // task, and re-arm on a veto without changing the tab's LRU order.
            let sx = sessions.clone();
            let page = session.clone();
            let _ = tokio::spawn(async move {
                let _guard = sx.activate_lock.lock().await;
                let idle = || {
                    let after = sx.config.load().inactive_after_ms;
                    after != 0 && now_ms().saturating_sub(page.last_used_ms()) >= after as i64
                };
                if idle()
                    && let Some(ready) = sx.prepare_sleep(&page).await
                    && idle()
                    && ready.sleep(&sx, "idle").await
                {
                    sx.close_browser_if_idle(page.tab.profile_id(), None).await;
                }
            })
            .await;
            last_check = now_ms();
        }
    })
}

/// The binding the title watcher reports through, and the isolated world it
/// runs in: the page's own scripts see neither.
const TITLE_BINDING: &str = "__iiiTitle";
/// The icon binding, in the same world: the tab strip's favicon.
const ICON_BINDING: &str = "__iiiIcon";
const TITLE_WORLD: &str = "iii-title";
/// What that script calls itself: a request with it asks for an icon for this
/// worker, and not for the page.
pub(crate) const TITLE_SOURCE: &str = "iii-title.js";
/// Runs in every new top-level document (isolated world): reports the title
/// and the icon once the document parsed, then on every change under
/// `<head>` (a MutationObserver, so only when the DOM there actually
/// changes). The icon is the page's `<link rel=icon>` (an SVG first, else
/// the size closest to 32px), else `/favicon.ico` on an http(s) page, read
/// into a `data:` URL so the tab strip needs nothing from the page's host;
/// one the page can't read back (cross-origin, too big) goes as "", like a
/// missing one.
const TITLE_WATCH_SCRIPT: &str = r#"(() => {
  if (window.top !== window) return;
  const report = globalThis.__iiiTitle;
  if (typeof report !== 'function') return;
  const reportIcon = globalThis.__iiiIcon;
  let last;
  let lastIcon;
  const iconHref = () => {
    const links = [...document.querySelectorAll('link[rel~="icon" i]')].filter((l) => l.href);
    const size = (l) => {
      const m = /(\d+)x\d+/.exec(l.getAttribute('sizes') || '');
      return m ? Math.abs(Number(m[1]) - 32) : 16;
    };
    const svg = links.find((l) => /svg/i.test(l.type) || /\.svg(\?|$)/i.test(l.href));
    const best = svg || links.sort((a, b) => size(a) - size(b))[0];
    if (best) return best.href;
    return /^https?:$/.test(location.protocol) ? location.origin + '/favicon.ico' : '';
  };
  const sendIcon = () => {
    if (typeof reportIcon !== 'function') return;
    const href = iconHref();
    if (href === lastIcon) return;
    lastIcon = href;
    if (!href || href.startsWith('data:')) {
      reportIcon(href.length <= 24000 ? href : '');
      return;
    }
    const current = () => href === lastIcon;
    fetch(href, { credentials: 'include' })
      .then((res) => {
        const type = res.headers.get('content-type') || 'image/';
        return res.ok && /^image\//i.test(type) ? res.blob() : null;
      })
      .then((blob) => {
        if (!current()) return;
        if (!blob) return reportIcon('');
        if (blob.size > 16384) return reportIcon('');
        const reader = new FileReader();
        reader.onload = () => current() && reportIcon(String(reader.result));
        reader.onerror = () => current() && reportIcon('');
        reader.readAsDataURL(blob);
      })
      .catch(() => current() && reportIcon(''));
  };
  const send = () => {
    sendIcon();
    const title = document.title;
    if (title === last) return;
    last = title;
    report(title);
  };
  const arm = () => {
    send();
    if (document.head) {
      new MutationObserver(send).observe(document.head, {
        subtree: true,
        childList: true,
        characterData: true,
      });
    }
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', arm, { once: true });
  } else {
    arm();
  }
})()
//# sourceURL=iii-title.js"#;

/// Install the title watcher for every document this page loads from now
/// on: the binding (exposed only to the watcher's isolated world) and the
/// new-document script, which runs at once in a page that is `loaded`. False
/// when the engine refuses either.
async fn arm_title_watch(page: &Page, loaded: bool) -> bool {
    let Ok(binding) = runtime::AddBindingParams::builder()
        .name(TITLE_BINDING)
        .execution_context_name(TITLE_WORLD)
        .build()
    else {
        return false;
    };
    let Ok(script) = cdp_page::AddScriptToEvaluateOnNewDocumentParams::builder()
        .source(TITLE_WATCH_SCRIPT)
        .world_name(TITLE_WORLD)
        .run_immediately(loaded)
        .build()
    else {
        return false;
    };
    // The icon is extra: an engine that refuses its binding still gets
    // titles (the watcher skips an icon it can't report).
    if let Ok(icon) = runtime::AddBindingParams::builder()
        .name(ICON_BINDING)
        .execution_context_name(TITLE_WORLD)
        .build()
    {
        let _ = page.execute(icon).await;
    }
    page.execute(binding).await.is_ok() && page.execute(script).await.is_ok()
}

/// Arm the per-session CDP event listeners. Each pump owns one event stream,
/// pushes into the ring buffer, and (console + pick) calls the matching
/// `browser::on-*` event function.
async fn spawn_event_pumps(
    sessions: Arc<Sessions>,
    session: Arc<Session>,
    origin_gate_enabled: bool,
) -> Result<Vec<tokio::task::JoinHandle<()>>, String> {
    let mut tasks = Vec::new();
    let page = &session.page;
    let counted = sessions.holding.asks.clone();
    let asks = crate::field::ask::follow(&session, &sessions.emitter, counted);
    tasks.extend(asks.await.map_err(|e| format!("what the page asks: {e}"))?);
    // chromiumoxide auto-attaches child targets (service workers, workers,
    // OOPIFs) with waitForDebuggerOnStart, then resumes a service worker and
    // detaches from it back to back: the resume is lost and the worker stays
    // paused, holding every navigation it intercepts until Chromium kills it.
    // Re-arm auto-attach without the pause; chromiumoxide sends its own once,
    // while initializing the page, before it hands the page over.
    let _ = page
        .execute(
            cdp_target::SetAutoAttachParams::builder()
                .auto_attach(true)
                .wait_for_debugger_on_start(false)
                .flatten(true)
                .build()?,
        )
        .await;
    let main_frame = page
        .mainframe()
        .await
        .map_err(|error| format!("failed to read the main frame: {error}"))?;

    // Chromium alone opens files. It asks before it reads one, whatever led
    // there: an address, a link, a folder's listing, a frame, a script. It asks
    // about documents of this machine too, for the browser's own control page.
    let files_gate_enabled = session.engine() == BrowserEngine::Chromium;
    if origin_gate_enabled || files_gate_enabled {
        let main_frame = main_frame.clone();
        if origin_gate_enabled && main_frame.is_none() {
            return Err("origin policy gate found no main frame".to_string());
        }
        let mut events = page
            .event_listener::<cdp_fetch::EventRequestPaused>()
            .await
            .map_err(|error| format!("origin policy gate failed to listen: {error}"))?;
        let mut patterns = Vec::new();
        if origin_gate_enabled {
            patterns.push(
                cdp_fetch::RequestPattern::builder()
                    .resource_type(cdp_network::ResourceType::Document)
                    .build(),
            );
        }
        if files_gate_enabled {
            patterns.push(
                cdp_fetch::RequestPattern::builder()
                    .url_pattern("file:*")
                    .build(),
            );
            patterns.extend(own_browsers::THIS_MACHINE.map(|here| {
                cdp_fetch::RequestPattern::builder()
                    .url_pattern(here)
                    .resource_type(cdp_network::ResourceType::Document)
                    .build()
            }));
        }
        let enabled = page
            .execute(
                cdp_fetch::EnableParams::builder()
                    .patterns(patterns)
                    .build(),
            )
            .await;
        enabled.map_err(|error| format!("origin policy gate failed to enable: {error}"))?;

        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                let is_top_document = event.resource_type == cdp_network::ResourceType::Document
                    && Some(&event.frame_id) == main_frame.as_ref();
                let own = sx
                    .refuse_own_file_in(&s.tab, &event.request.url)
                    .and_then(|()| sx.refuse_control_page(&event.request.url));
                let denial = match own {
                    Err(refused) => Some(refused),
                    Ok(()) if is_top_document && origin_gate_enabled => {
                        let config = sx.config.load();
                        origin_access_denial(&config, &event.request.url)
                    }
                    Ok(()) => None,
                };
                if let Some(error) = denial {
                    if is_top_document {
                        s.record_navigation_error(error);
                    }
                    if let Err(command_error) = s
                        .page
                        .execute(cdp_fetch::FailRequestParams::new(
                            event.request_id.clone(),
                            cdp_network::ErrorReason::BlockedByClient,
                        ))
                        .await
                    {
                        tracing::warn!(
                            session_id = %s.id,
                            error = %command_error,
                            "origin policy request failure command failed"
                        );
                    }
                } else if let Err(command_error) = s
                    .page
                    .execute(cdp_fetch::ContinueRequestParams::new(
                        event.request_id.clone(),
                    ))
                    .await
                {
                    tracing::debug!(
                        session_id = %s.id,
                        error = %command_error,
                        "origin policy request continue failed"
                    );
                }
            }
        }));
    }

    if session.kind != (SessionKind::Attached { owns_page: false }) {
        sleep::arm(page).await;
        tasks.extend(sleep::watch_audio(&session).await);
    }
    tasks.push(spawn_idle_timer(sessions.clone(), session.clone()));
    if painting::can_rest(session.kind, session.headless, session.engine()) {
        tasks.push(tokio::spawn(
            session.clone().rest_when_idle(sessions.clone()),
        ));
    }
    tasks.extend(crate::wrong::watch(&sessions, &session).await);

    // A title the page sets once it parsed, or later: the title watcher
    // reports `document.title` through a binding the moment it changes, and
    // the tab strip hears it as `browser::on-session-updated` instead of
    // re-reading the list on a timer. Best-effort: an engine without
    // isolated worlds or bindings keeps the title read at each navigation.
    if let Ok(mut events) = page.event_listener::<runtime::EventBindingCalled>().await
        && arm_title_watch(page, session.tab.is_new_window()).await
    {
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                if event.name == TITLE_BINDING {
                    note_title(&sx, &s, &event.payload).await;
                } else if event.name == ICON_BINDING {
                    note_favicon(&sx, &s, &event.payload).await;
                }
            }
        }));
    }

    // console.* calls
    if let Ok(mut events) = page
        .event_listener::<runtime::EventConsoleApiCalled>()
        .await
    {
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                let text = event
                    .args
                    .iter()
                    .map(preview_remote_object)
                    .collect::<Vec<_>>()
                    .join(" ");
                let entry = ConsoleEntry {
                    seq: s.next_seq(),
                    timestamp: now_ms(),
                    level: console_level(&event.r#type),
                    text: truncate(&text, MAX_TEXT_LEN),
                    source: None,
                };
                push_and_emit(&sx, &s, entry).await;
            }
        }));
    }

    // uncaught exceptions
    if let Ok(mut events) = page.event_listener::<runtime::EventExceptionThrown>().await {
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                let details = &event.exception_details;
                let description = details
                    .exception
                    .as_ref()
                    .and_then(|e| e.description.clone())
                    .unwrap_or_else(|| details.text.clone());
                let source = details
                    .url
                    .as_ref()
                    .map(|u| format!("{}:{}", u, details.line_number));
                let entry = ConsoleEntry {
                    seq: s.next_seq(),
                    timestamp: now_ms(),
                    level: "exception".to_string(),
                    text: truncate(&description, MAX_TEXT_LEN),
                    source,
                };
                push_and_emit(&sx, &s, entry).await;
            }
        }));
    }

    // browser-level log entries (network errors, security, deprecations)
    if let Ok(mut events) = page.event_listener::<cdp_log::EventEntryAdded>().await {
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                let entry = &event.entry;
                let source = entry
                    .url
                    .as_ref()
                    .map(|u| format!("{}:{}", u, entry.line_number.unwrap_or(0)));
                let entry = ConsoleEntry {
                    seq: s.next_seq(),
                    timestamp: now_ms(),
                    level: log_level(&entry.level),
                    text: truncate(&entry.text, MAX_TEXT_LEN),
                    source,
                };
                push_and_emit(&sx, &s, entry).await;
            }
        }));
    }

    // In-flight requests, for the post-action network settle. One task owns
    // every update and drains starts before finishes (`biased`): the CDP
    // handler delivers a request's start to its channel before its finish,
    // so a fast request can never be finished first and then left pending.
    if let (Ok(mut started), Ok(mut finished), Ok(mut failed)) = (
        page.event_listener::<cdp_network::EventRequestWillBeSent>()
            .await,
        page.event_listener::<cdp_network::EventLoadingFinished>()
            .await,
        page.event_listener::<cdp_network::EventLoadingFailed>()
            .await,
    ) {
        let s = session.clone();
        tasks.push(tokio::spawn(async move {
            loop {
                let done = tokio::select! {
                    biased;
                    Some(event) = started.next() => {
                        let mut inflight = s.inflight.lock().unwrap_or_else(|p| p.into_inner());
                        if inflight.len() >= 2_048 {
                            inflight.clear();
                        }
                        inflight.insert(event.request_id.inner().to_string(), now_ms());
                        drop(inflight);
                        s.inflight_changed.notify_waiters();
                        continue;
                    }
                    Some(event) = finished.next() => event.request_id.inner().to_string(),
                    Some(event) = failed.next() => event.request_id.inner().to_string(),
                    else => break,
                };
                let removed = s
                    .inflight
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&done)
                    .is_some();
                if removed {
                    s.inflight_changed.notify_waiters();
                }
            }
        }));
    }

    // network: request → response/failure, correlated by request id. One
    // task takes all four streams, starts first (`biased`): the CDP handler
    // hands a request's start to its channel before its response, finish or
    // failure, so every response and failure finds its request's method and
    // url. Split across tasks, an instant failure (a refused port) could run
    // before its start and lose its url. A request is kept until it finishes
    // or fails, so a failure after its response (an aborted body) keeps its
    // url too.
    if let (Ok(mut started), Ok(mut responded), Ok(mut finished), Ok(mut failed)) = (
        page.event_listener::<cdp_network::EventRequestWillBeSent>()
            .await,
        page.event_listener::<cdp_network::EventResponseReceived>()
            .await,
        page.event_listener::<cdp_network::EventLoadingFinished>()
            .await,
        page.event_listener::<cdp_network::EventLoadingFailed>()
            .await,
    ) {
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            // request id → (method, url)
            let mut requests: HashMap<String, (String, String)> = HashMap::new();
            loop {
                tokio::select! {
                    biased;
                    Some(event) = started.next() => {
                        if requests.len() >= 2_048 {
                            requests.clear();
                        }
                        requests.insert(
                            event.request_id.inner().to_string(),
                            (event.request.method.clone(), event.request.url.clone()),
                        );
                    }
                    Some(event) = responded.next() => {
                        let method = requests
                            .get(event.request_id.inner())
                            .map(|(method, _)| method.clone());
                        let entry = NetworkEntry {
                            seq: s.next_seq(),
                            timestamp: now_ms(),
                            method: method.unwrap_or_else(|| "GET".to_string()),
                            url: truncate(&event.response.url, MAX_TEXT_LEN),
                            status: Some(event.response.status),
                            mime_type: Some(event.response.mime_type.clone()),
                            failed: event.response.status >= 400,
                            error: None,
                        };
                        push_network_and_emit(&sx, &s, entry).await;
                    }
                    Some(event) = finished.next() => {
                        requests.remove(event.request_id.inner());
                    }
                    Some(event) = failed.next() => {
                        let (method, url) = requests
                            .remove(event.request_id.inner())
                            .unwrap_or_else(|| ("GET".to_string(), String::new()));
                        if event.canceled.unwrap_or(false) {
                            continue;
                        }
                        let entry = NetworkEntry {
                            seq: s.next_seq(),
                            timestamp: now_ms(),
                            method,
                            url: truncate(&url, MAX_TEXT_LEN),
                            status: None,
                            mime_type: None,
                            failed: true,
                            error: Some(event.error_text.clone()),
                        };
                        push_network_and_emit(&sx, &s, entry).await;
                    }
                    else => break,
                }
            }
        }));
    }

    // Committed navigations reach the tab as they arrive: the title read of
    // `note_navigation` is slow, and a back/forward stack fed after it lets a
    // later `browser::history` move land first. The slow part runs on its own
    // task, in arrival order; a page that outruns it by 256 navigations loses
    // visits and `on-navigated` events, never its place.
    let (noted, mut to_note) = tokio::sync::mpsc::channel::<String>(256);

    // committed navigations: drop stale element refs
    if let Ok(mut events) = page.event_listener::<cdp_page::EventFrameNavigated>().await {
        let s = session.clone();
        let sx = sessions.clone();
        let noted = noted.clone();
        // One waiting restart is enough, it serves every navigation before it.
        let (recast, mut to_recast) = tokio::sync::mpsc::channel::<()>(1);
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                if event.frame.parent_id.is_some() {
                    continue; // subframes don't invalidate top-document refs
                }
                s.clear_refs();
                // Chromium reports the `#fragment` apart from the url.
                let fragment = event.frame.url_fragment.as_deref().unwrap_or_default();
                let url = format!("{}{fragment}", event.frame.url);
                s.tab.arrive(&url);
                let _ = recast.try_send(());
                sx.check_window(&s, &url);
                let _ = noted.try_send(url);
            }
        }));
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            // A cross-process navigation kills a running screencast with the
            // old renderer; restart it so the stream never blanks.
            while to_recast.recv().await.is_some() {
                sx.nudge_screencast(&s).await;
                // A commit can drop the view size of the tab's device-metrics
                // override while the page still lays out at it (Chrome 159
                // does, under its automation infobar): the cast then streams
                // the window, and a capped cast drops every such frame as
                // stale, until the override is sent again. Only a Chromium
                // of the worker's own has an override to lose. After the
                // nudge: on a loading page this waits on the renderer, and
                // the nudge must not.
                if matches!(s.backing, Backing::Shared(_)) && s.engine() == BrowserEngine::Chromium
                {
                    let _emulation = s.emulation.lock().await;
                    let _ = s.page.execute(s.device_metrics()).await;
                }
            }
        }));
    }

    // same-document navigations (hash routes, pushState): single-page apps
    // move this way, so they count as visits and emit the same event
    if let Ok(mut events) = page
        .event_listener::<cdp_page::EventNavigatedWithinDocument>()
        .await
    {
        let s = session.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                let main_frame = s.page.mainframe().await.ok().flatten();
                if main_frame.is_some_and(|id| id != event.frame_id) {
                    continue;
                }
                s.tab.arrive(&event.url);
                let _ = noted.try_send(event.url.clone());
            }
        }));
    }

    {
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            while let Some(url) = to_note.recv().await {
                note_navigation(&sx, &s, &url).await;
            }
        }));
    }

    // screencast frames: keep only the newest, ack every frame so Chromium
    // keeps pushing. Delivery to the console (a call of
    // `browser::on-frame-event`, delivered to the tab's viewers) runs on its
    // own task fed by a watch channel — latest frame wins — so a slow bus
    // never stalls the pump. An observer skips nothing, whatever its
    // `max_in_flight`: the engine queues what it cannot take (up to 1,024
    // calls), so a viewer on a slow network pulls instead (`crate::pull`).
    // The worker's own captures (`Sessions::expect_fresh_frame`) go out on
    // the same channel.
    if let Ok(mut events) = page
        .event_listener::<cdp_page::EventScreencastFrame>()
        .await
    {
        tasks.push(tokio::spawn(sessions.clone().keep_sharp(session.clone())));
        tasks.push(tokio::spawn(
            sessions.clone().draw_previews(session.clone()),
        ));
        let mut frame_rx = session.frames.subscribe();
        {
            let s = session.clone();
            let sx = sessions.clone();
            tasks.push(tokio::spawn(async move {
                while frame_rx.changed().await.is_ok() {
                    let next = frame_rx.borrow_and_update().clone();
                    if let Some(frame) = next {
                        // Nobody watches this tab: copy nothing.
                        if !sx.emitter.is_observed(EventKind::FrameEvent, &s.id) {
                            continue;
                        }
                        let data: &str = frame.frame.data.as_ref();
                        sx.emitter
                            .emit(
                                EventKind::FrameEvent,
                                &s.id,
                                &FrameEventPayload {
                                    session_id: s.id.clone(),
                                    frame: data.to_string(),
                                    width: frame.width(),
                                    height: frame.height(),
                                    frame_seq: frame.seq,
                                    timestamp: frame.timestamp,
                                },
                            )
                            .await;
                    }
                }
            }));
        }
        let s = session.clone();
        let sx = sessions.clone();
        tasks.push(tokio::spawn(async move {
            let mut last_push_ms = 0i64;
            // Trailing-edge throttle: a frame that arrives inside the
            // interval waits here and goes out when the interval elapses
            // unless a newer one replaced it, so the final frame of a burst
            // (the settled page after a resize or a navigation) is always
            // delivered. Dropping it instead left a stale picture on a
            // static page.
            let mut held: Option<(Arc<ScreencastFrameEvent>, f64, String)> = None;
            loop {
                let wait = std::time::Duration::from_millis(
                    (FRAME_MIN_INTERVAL_MS - (now_ms() - last_push_ms))
                        .clamp(0, FRAME_MIN_INTERVAL_MS) as u64,
                );
                let next = tokio::select! {
                    event = events.next() => match event {
                        Some(event) => Some(event),
                        None => break,
                    },
                    _ = tokio::time::sleep(wait), if held.is_some() => None,
                };
                if let Some(event) = next {
                    // For the thumbnails (`crate::preview`), also when it was
                    // under way as the big screencast took over. One that was
                    // still being encoded then has this one's number:
                    // `frame_fits` knows it by its size.
                    if s.casts.is_small(event.session_id) || sx.previews.casting(&s.id) {
                        continue;
                    }
                    s.cast_frames.fetch_add(1, Ordering::Relaxed);
                    let url = s.tab.url_of(&event);
                    let ack = cdp_page::ScreencastFrameAckParams::new(event.session_id);
                    if let Err(e) = s.page.execute(ack).await {
                        tracing::debug!(session_id = %s.id, error = %e, "screencast ack failed");
                    }
                    let data: &str = event.data.as_ref();
                    let Ok(bytes) = STANDARD.decode(data) else {
                        continue;
                    };
                    // Right after a (re)start Chromium can emit one frame
                    // rendered at the previous surface size (or squeezed
                    // into it) while its metadata already reports the new
                    // viewport. Pushed, it would show letterboxed or blurred
                    // and map clicks off by the difference. The corrected
                    // frame usually follows at once; on a page that does
                    // not repaint it may not, and
                    // `Sessions::expect_fresh_frame` captures one instead.
                    let density = s.cast_frame_density();
                    if !s.frame_fits(&event, &bytes, density) {
                        tracing::debug!(
                            session_id = %s.id,
                            width = event.metadata.device_width,
                            height = event.metadata.device_height,
                            jpeg = ?jpeg_size(&bytes),
                            viewport = ?s.viewport(),
                            cap = ?*s.cast_limits.lock().unwrap_or_else(|p| p.into_inner()),
                            "screencast frame of a stale size dropped"
                        );
                        continue;
                    }
                    // With the density and the address it came at: the cast, and
                    // the page, may be others by the time it goes out.
                    held = Some((event, density, url));
                    if now_ms() - last_push_ms < FRAME_MIN_INTERVAL_MS {
                        continue;
                    }
                }
                let Some((event, density, url)) = held.take() else {
                    continue;
                };
                last_push_ms = now_ms();
                // Offer it to the pusher (the console observes
                // `browser::on-frame-event`); the in-memory slot stays as the
                // seed for a fresh viewer's first paint, and a recording
                // reads the same channel at its own pace.
                s.publish_frame(event, density, url).await;
            }
        }));
    }

    // downloads: guid-named files land in the tab's download dir; the
    // begin/progress events feed the downloads panel. Only armed when the
    // worker owns the download policy. The behavior is per browser context,
    // so every regular tab hears every regular tab's downloads: the begin
    // event's frame id keeps each tab to its own, and to those of the windows
    // that its page opened for them alone.
    if session.tab.downloads_dir.is_some()
        && let Backing::Shared(shared) = &session.backing
    {
        let (begun, progress) = {
            let browser = shared.browser.lock().await;
            tokio::join!(
                browser.event_listener::<cdp_browser::EventDownloadWillBegin>(),
                browser.event_listener::<cdp_browser::EventDownloadProgress>(),
            )
        };
        if let Ok(mut events) = begun {
            let s = session.clone();
            let sx = sessions.clone();
            tasks.push(tokio::spawn(async move {
                while let Some(event) = events.next().await {
                    // One of the worker's own files is no download of the tab,
                    // and `own_downloads.rs` lets none stay.
                    if sx.refuse_own_file_in(&s.tab, &event.url).is_err() {
                        continue;
                    }
                    let own = main_frame.as_ref() == Some(&event.frame_id);
                    if !sx.downloads_here(&s, own, &event.frame_id).await {
                        continue;
                    }
                    let refused = !origin_policy_for(&sx.config.load(), &event.url).downloads;
                    if refused {
                        let _ = s
                            .page
                            .execute(cdp_browser::CancelDownloadParams::new(event.guid.clone()))
                            .await;
                        s.tab.remove_download_file(&event.guid);
                    } else {
                        s.tab
                            .download_begin(&event.guid, &event.suggested_filename, &event.url);
                        s.painting.changed.notify_one();
                    }
                    // A navigation waiting on this frame ends here: the url
                    // was a file, not a page.
                    if own {
                        s.download_began.send_replace(Some(BeganDownload {
                            guid: event.guid.clone(),
                            file_name: event.suggested_filename.clone(),
                            refused,
                        }));
                    }
                    if !refused {
                        emit_download_changed(&sx, &s).await;
                    }
                }
            }));
        }
        if let Ok(mut events) = progress {
            let s = session.clone();
            let sx = sessions.clone();
            tasks.push(tokio::spawn(async move {
                // Chromium reports progress very often on a fast download;
                // terminal states always emit, in-flight ones at most every
                // 250ms so the bus is not flooded.
                let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
                while let Some(event) = events.next().await {
                    let state = match event.state {
                        cdp_browser::DownloadProgressState::InProgress => "in_progress",
                        cdp_browser::DownloadProgressState::Completed => "completed",
                        cdp_browser::DownloadProgressState::Canceled => "canceled",
                    };
                    // Progress events carry no frame; a guid this tab has not
                    // recorded belongs to another tab, was refused, or begins
                    // only after this.
                    let recorded = s.tab.download_progress(
                        &event.guid,
                        event.received_bytes as u64,
                        event.total_bytes as u64,
                        state,
                    );
                    if !recorded {
                        continue;
                    }
                    if state != "in_progress" {
                        s.painting.changed.notify_one();
                    }
                    if state != "in_progress" || last_emit.elapsed().as_millis() >= 250 {
                        last_emit = std::time::Instant::now();
                        emit_download_changed(&sx, &s).await;
                    }
                }
            }));
        }
    }

    Ok(tasks)
}

async fn close_stream(stream: &StreamViewer, reason: &str) {
    let args = serde_json::json!({ "stream_id": stream.stream_id, "reason": reason });
    if !stream.host.closed() {
        let _ = stream.host.call("close", args).await;
    }
}

/// The size of a stream's frames in an answer of the live-view host.
fn frame_size(answer: &serde_json::Value) -> Option<(u32, u32)> {
    let field = |name: &str| u32::try_from(answer.get(name)?.as_u64()?).ok();
    Some((field("frame_width")?, field("frame_height")?))
}

/// How long after a capture stood in for a restart's frame Chromium gets to
/// show its cast is alive (any frame, published or not) before the worker
/// starts it again.
const SILENT_CAST_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

/// The worker had to capture the frame a restart owed. On a page that does
/// not repaint that is all there is to it, but Chromium can also have gone
/// silent on the cast itself (seen after a stop and start racing a
/// navigation's commit): then not even the capture's redraw brings a frame,
/// and nothing would until the next restart. So when no frame at all comes
/// within `SILENT_CAST_WAIT`, start the cast again, once.
async fn revive_silent_cast(session: &Arc<Session>, quality: i64, epoch: Option<u64>) {
    let seen = session.cast_frames.load(Ordering::Relaxed);
    tokio::time::sleep(SILENT_CAST_WAIT).await;
    let superseded =
        epoch.is_some_and(|epoch| session.fresh_epoch.load(Ordering::Relaxed) != epoch);
    if superseded || session.cast_frames.load(Ordering::Relaxed) != seen {
        return;
    }
    let _cast = session.cast.lock().await;
    if !session.screencast_on() {
        return;
    }
    tracing::info!(session_id = %session.id, "the screencast stayed silent after its restart; starting it again");
    session.restart_cast(quality, true).await;
}

/// Whether the JPEG's pixel aspect matches the viewport its metadata claims
/// (the frame is always CSS-pixel sized, whatever the device scale factor).
pub(crate) fn frame_matches_metadata(event: &ScreencastFrameEvent, jpeg: &[u8]) -> bool {
    let Some((width, height)) = jpeg_size(jpeg) else {
        return true;
    };
    let (meta_w, meta_h) = (event.metadata.device_width, event.metadata.device_height);
    if meta_w <= 0.0 || meta_h <= 0.0 || width == 0 || height == 0 {
        return true;
    }
    let jpeg_aspect = width as f64 / height as f64;
    let meta_aspect = meta_w / meta_h;
    (jpeg_aspect - meta_aspect).abs() / meta_aspect < 0.02
}

/// A JPEG's (or PNG's) pixel size, read from its header.
pub(crate) fn jpeg_size(jpeg: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(jpeg))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

async fn emit_download_changed(sessions: &Arc<Sessions>, session: &Arc<Session>) {
    sessions
        .emitter
        .emit(
            EventKind::DownloadChanged,
            &session.id,
            &DownloadChangedEvent {
                session_id: session.id.clone(),
                timestamp: now_ms(),
            },
        )
        .await;
}

async fn push_and_emit(sessions: &Arc<Sessions>, session: &Arc<Session>, entry: ConsoleEntry) {
    session.push_console(entry.clone());
    sessions
        .emitter
        .emit(
            EventKind::ConsoleEvent,
            &session.id,
            &ConsoleEventPayload {
                session_id: session.id.clone(),
                entry,
            },
        )
        .await;
}

async fn push_network_and_emit(
    sessions: &Arc<Sessions>,
    session: &Arc<Session>,
    entry: NetworkEntry,
) {
    session
        .network
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(entry.clone());
    sessions
        .emitter
        .emit(
            EventKind::NetworkEvent,
            &session.id,
            &crate::events::NetworkEventPayload {
                session_id: session.id.clone(),
                entry,
            },
        )
        .await;
}

/// The element at a point of the viewport: the deepest one in the page's own
/// frames and shadow roots, a control and not the parts the browser draws it
/// with, and of a frame of another site the frame itself.
/// `DOM.getNodeForLocation` counts from the top of the document, so where the
/// viewport is on it is added (the visual one, which moves on its own in a
/// page zoomed with two fingers).
pub async fn node_at(page: &Page, x: f64, y: f64) -> Result<dom::BackendNodeId, CdpError> {
    let metrics = page
        .execute(cdp_page::GetLayoutMetricsParams::default())
        .await?;
    let view = &metrics.css_visual_viewport;
    let at = dom::GetNodeForLocationParams::new(
        (view.page_x + x).floor() as i64,
        (view.page_y + y).floor() as i64,
    );
    Ok(page.execute(at).await?.backend_node_id)
}

/// Resolve a pick from viewport coordinates: hit-test the exact point
/// (`node_at`), then run the shared resolution. This is the console's pick
/// path, so the element picked is exactly the one under the cursor the hover
/// highlight drew, with no dependency on inspect-mode intercepting a
/// synthesized click (which is unreliable in headless).
pub async fn resolve_pick_at(
    sessions: &Arc<Sessions>,
    session: &Arc<Session>,
    x: f64,
    y: f64,
) -> Result<(), String> {
    let node = node_at(&session.page, x, y)
        .await
        .map_err(|e| format!("DOM.getNodeForLocation: {e}"))?;
    handle_pick(sessions, session, *node.inner()).await
}

/// Resolve the picked node into a `PickedElement`, register a ref for it,
/// and emit `browser::on-picked`.
async fn handle_pick(
    sessions: &Arc<Sessions>,
    session: &Arc<Session>,
    backend_node_id: i64,
) -> Result<(), String> {
    let page = &session.page;
    let node_id = dom::BackendNodeId::new(backend_node_id);

    let describe = page
        .execute(
            dom::DescribeNodeParams::builder()
                .backend_node_id(node_id)
                .build(),
        )
        .await
        .map_err(|e| format!("DOM.describeNode: {e}"))?;
    let node = &describe.node;
    let tag = node.node_name.to_lowercase();
    let mut attributes = HashMap::new();
    if let Some(attrs) = &node.attributes {
        for pair in attrs.chunks(2) {
            if let [k, v] = pair {
                attributes.insert(k.clone(), truncate(v, MAX_ARG_LEN));
            }
        }
    }

    let outer_html = page
        .execute(
            dom::GetOuterHtmlParams::builder()
                .backend_node_id(node_id)
                .build(),
        )
        .await
        .map(|r| truncate(&r.outer_html, MAX_OUTER_HTML_LEN))
        .unwrap_or_default();

    let bounds = page
        .execute(
            dom::GetBoxModelParams::builder()
                .backend_node_id(node_id)
                .build(),
        )
        .await
        .ok()
        .map(|r| quad_bounds(&r.model.content))
        .unwrap_or(Bounds {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        });

    let text = element_inner_text(&outer_html);

    let url = page.url().await.ok().flatten().unwrap_or_default();

    let r#ref = session.next_pick_ref();
    session.add_ref(r#ref.clone(), backend_node_id);

    let element = PickedElement {
        r#ref,
        tag,
        attributes,
        outer_html,
        text,
        bounds,
        url,
        console_recent: session.recent_errors(),
    };

    sessions
        .emitter
        .emit(
            EventKind::Picked,
            &session.id,
            &PickedEvent {
                session_id: session.id.clone(),
                element,
                timestamp: now_ms(),
            },
        )
        .await;
    session.touch();
    Ok(())
}

/// Bounds from a CDP content quad `[x1,y1,x2,y2,x3,y3,x4,y4]`.
pub fn quad_bounds(quad: &dom::Quad) -> Bounds {
    let points = quad.inner();
    let xs: Vec<f64> = points.iter().step_by(2).copied().collect();
    let ys: Vec<f64> = points.iter().skip(1).step_by(2).copied().collect();
    let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min);
    let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min);
    let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !min_x.is_finite() || !min_y.is_finite() {
        return Bounds {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
    }
    Bounds {
        x: min_x,
        y: min_y,
        width: max_x - min_x,
        height: max_y - min_y,
    }
}

/// Cheap innerText approximation from outer HTML — good enough for a chat
/// chip; the model can `browser::evaluate` for the real thing.
fn element_inner_text(outer_html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in outer_html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    truncate(
        text.split_whitespace().collect::<Vec<_>>().join(" ").trim(),
        MAX_PICK_TEXT_LEN,
    )
}

fn preview_remote_object(obj: &runtime::RemoteObject) -> String {
    truncate(&remote_object_text(obj), MAX_ARG_LEN)
}

/// What a script's value says, whole.
pub(crate) fn remote_object_text(obj: &runtime::RemoteObject) -> Cow<'_, str> {
    if let Some(v) = &obj.value {
        match v {
            serde_json::Value::String(s) => s.into(),
            other => other.to_string().into(),
        }
    } else if let Some(d) = &obj.description {
        d.into()
    } else if let Some(u) = &obj.unserializable_value {
        u.inner().into()
    } else {
        format!("[{}]", obj.r#type.as_ref()).into()
    }
}

fn console_level(t: &runtime::ConsoleApiCalledType) -> String {
    match t {
        runtime::ConsoleApiCalledType::Log => "log",
        runtime::ConsoleApiCalledType::Debug => "debug",
        runtime::ConsoleApiCalledType::Info => "info",
        runtime::ConsoleApiCalledType::Error => "error",
        runtime::ConsoleApiCalledType::Warning => "warning",
        _ => "log",
    }
    .to_string()
}

fn log_level(l: &cdp_log::LogEntryLevel) -> String {
    match l {
        cdp_log::LogEntryLevel::Verbose => "debug",
        cdp_log::LogEntryLevel::Info => "info",
        cdp_log::LogEntryLevel::Warning => "warning",
        cdp_log::LogEntryLevel::Error => "error",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn idle_shutdown_waits_for_a_waking_tab_to_go_live() {
        let lock = tokio::sync::Mutex::new(());
        let waking = lock.lock().await;
        let live = AtomicBool::new(false);
        let shutdown = lock_if_no_tabs(&lock, || live.load(Ordering::SeqCst));
        tokio::pin!(shutdown);
        assert!(futures::poll!(&mut shutdown).is_pending());
        live.store(true, Ordering::SeqCst);
        drop(waking);
        assert!(shutdown.await.is_none());
    }

    #[tokio::test]
    async fn failed_disposal_reserves_proxy_and_slot_while_another_tab_is_live() {
        let slots = RenderSlots::new(1);
        let guard = RenderGuard::reserve(slots.acquire().await).unwrap();
        let url = guard.proxy.context_params().unwrap().proxy_server.unwrap();
        let address = url.strip_prefix("http://").unwrap();
        let mut renders = RenderActivity::default();
        renders.start();
        let error = renders.disposed(guard, Err("rejected".into())).unwrap_err();
        assert_eq!(error, "rejected");
        let deadline = renders.finish().unwrap();
        let lock = tokio::sync::Mutex::new(());
        let live_tab = AtomicBool::new(true);
        let has_live_tab = || live_tab.load(Ordering::SeqCst);
        assert!(lock_if_no_tabs(&lock, has_live_tab).await.is_none());
        assert_eq!(
            std::net::TcpListener::bind(address).unwrap_err().kind(),
            std::io::ErrorKind::AddrInUse
        );
        let waiting = slots.acquire();
        tokio::pin!(waiting);
        assert!(futures::poll!(&mut waiting).is_pending());

        live_tab.store(false, Ordering::SeqCst);
        let _activation = lock_if_no_tabs(&lock, has_live_tab).await.unwrap();
        assert!(renders.can_close(Some(&deadline)));
    }

    /// Removes the profile of a Chromium that exited. Its helpers outlive the
    /// main process by some milliseconds and may still write there, so this
    /// waits until no process names the profile. The removal is tried again
    /// for one that doesn't name it.
    async fn remove_profile(profile: PathBuf) {
        let path = profile.to_string_lossy();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let in_use = std::process::Command::new("ps")
                .args(["-Awwo", "args="])
                .output()
                .is_ok_and(|ps| String::from_utf8_lossy(&ps.stdout).contains(&*path));
            let left = if in_use {
                "a process still uses it".to_string()
            } else {
                match std::fs::remove_dir_all(&profile) {
                    Ok(()) => return,
                    Err(error) => error.to_string(),
                }
            };
            assert!(tokio::time::Instant::now() < deadline, "{path}: {left}");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    // Prevents: the picture of one site kept as another's, whose rules let it.
    #[test]
    fn a_picture_read_late_has_the_address_of_its_own_page() {
        let picture = |timestamp| ScreencastFrameEvent {
            data: String::new().into(),
            metadata: cdp_page::ScreencastFrameMetadata {
                offset_top: 0.0,
                page_scale_factor: 1.0,
                device_width: 412.0,
                device_height: 760.0,
                scroll_offset_x: 0.0,
                scroll_offset_y: 0.0,
                timestamp,
            },
            session_id: 1,
        };
        let now = || Some(cdp_network::TimeSinceEpoch::new(now_ms() as f64 / 1_000.0));
        let soon = || std::thread::sleep(std::time::Duration::from_millis(3));
        let tab = Tab::new("b1", &OpenRequest::default(), None);
        tab.arrive("https://a.example/");
        soon();
        let first = picture(now());
        assert_eq!(tab.url_of(&first), "https://a.example/");
        soon();
        tab.arrive("https://b.example/");
        // The same address told twice is no other page.
        soon();
        let second = picture(now());
        soon();
        tab.set_location("https://b.example/", None);
        assert_eq!(tab.url_of(&first), "https://a.example/");
        assert_eq!(tab.url_of(&second), "https://b.example/");
        assert_eq!(tab.url_of(&picture(None)), "https://b.example/");
        // In the same millisecond, whose part is not known.
        let came = tab.address().since_ms as f64;
        let at = |ms: f64| {
            picture(Some(cdp_network::TimeSinceEpoch::new(
                (came + ms) / 1_000.0,
            )))
        };
        assert_eq!(tab.url_of(&at(0.9)), "https://a.example/");
        assert_eq!(tab.url_of(&at(1.1)), "https://b.example/");
    }

    // Prevents: a thumbnail refused by a setting that the browser about to be
    // there was not started with.
    #[tokio::test]
    async fn the_engine_is_unknown_while_the_browser_starts_or_closes() {
        let dir = create_private_temp_dir("iii-browser-test", "engine", temp_nonce()).unwrap();
        let cfg = WorkerConfig {
            engine: BrowserEngine::Lightpanda,
            data_dir: dir.to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"));
        let emitter = Arc::new(Emitter::for_iii(iii.clone()));
        let sessions = Sessions::new(cfg.into_shared(), emitter, iii);
        let slot = sessions.browsers.slot(DEFAULT_ID);
        let starts = slot.lock().await;
        assert_eq!(sessions.next_engine(DEFAULT_ID), None);
        drop(starts);
        assert_eq!(
            sessions.next_engine(DEFAULT_ID),
            Some(BrowserEngine::Lightpanda)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    // Prevents: an idle browser that nobody closes, because the stop that would
    // have closed it answered while a launch was going on.
    #[tokio::test]
    async fn an_idle_browser_is_closed_after_the_launch_a_stop_did_not_wait_for() {
        if crate::chromium::resolve_executable(&WorkerConfig::default()).is_none() {
            assert!(std::env::var_os("BROWSER_TEST_REQUIRE_ENGINE").is_none_or(|v| v.is_empty()));
            return;
        }
        let profile = create_private_temp_dir("iii-browser-test", "idle", temp_nonce()).unwrap();
        let cfg = WorkerConfig {
            data_dir: profile.to_string_lossy().into_owned(),
            ..WorkerConfig::default()
        };
        // It never connects: nothing here needs the engine.
        let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:9"));
        let emitter = Arc::new(Emitter::for_iii(iii.clone()));
        let sessions = Sessions::new(cfg.clone().into_shared(), emitter, iii);
        // Not through `ensure_browser`, which resets the provider's status for
        // the whole process, and other tests read it.
        let (browser, mut handler) = launch_chromium(&cfg, true, &profile, None, None)
            .await
            .unwrap();
        let pump = tokio::spawn(async move { while let Some(Ok(_)) = handler.next().await {} });
        let shared = SharedBrowser::new(
            DEFAULT_ID,
            browser,
            BrowserEngine::Chromium,
            true,
            1.0,
            None,
        );
        *sessions.browsers.slot(DEFAULT_ID).lock().await = Some(shared);

        let launching = sessions.activate_lock.lock().await;
        let patience = std::time::Duration::from_secs(15);
        let stops = sessions.shutdown_browser_soon(DEFAULT_ID);
        let answered = tokio::time::timeout(patience, stops).await;
        assert!(answered.is_ok(), "it waits for the launch");
        assert!(sessions.browser_running().await, "a launch has the browser");
        drop(launching);
        let closed = tokio::time::timeout(patience, async {
            while sessions.browser_running().await {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        });
        assert!(closed.await.is_ok(), "nobody closed the idle browser");
        pump.abort();
        remove_profile(profile).await;
    }

    #[tokio::test]
    async fn render_reservations_release_on_exit_even_with_a_stale_browser_reference() {
        let cfg = WorkerConfig::default();
        if crate::chromium::resolve_executable(&cfg).is_none() {
            assert!(std::env::var_os("BROWSER_TEST_REQUIRE_ENGINE").is_none_or(|v| v.is_empty()));
            return;
        }
        for lost in [false, true] {
            let profile =
                create_private_temp_dir("iii-browser-test", "render", temp_nonce()).unwrap();
            let (browser, mut handler) = launch_chromium(&cfg, true, &profile, None, None)
                .await
                .unwrap();
            let shared = SharedBrowser::new(
                DEFAULT_ID,
                browser,
                BrowserEngine::Chromium,
                true,
                1.0,
                None,
            );
            let stale = shared.clone();
            let pump = tokio::spawn(async move { while let Some(Ok(_)) = handler.next().await {} });
            let slots = RenderSlots::new(1);
            let guard = RenderGuard::reserve(slots.acquire().await).unwrap();
            let url = guard.proxy.context_params().unwrap().proxy_server.unwrap();
            let address = url.strip_prefix("http://").unwrap();
            assert!(
                shared
                    .dispose_context("missing".to_string().into(), guard)
                    .await
                    .is_err()
            );
            let waiting = slots.acquire();
            tokio::pin!(waiting);
            assert!(futures::poll!(&mut waiting).is_pending());
            if lost {
                shared.kill_after_loss().await;
            } else {
                shared.close(CLOSE_GRACE).await;
            }
            pump.abort();
            assert!(futures::poll!(&mut waiting).is_ready(), "lost={lost}");
            assert!(std::net::TcpListener::bind(address).is_ok());
            assert!(stale.browser.lock().await.try_wait().unwrap().is_some());
            let late = RenderGuard::reserve(slots.acquire().await).unwrap();
            let _ = stale
                .renders
                .lock()
                .unwrap()
                .disposed(late, Err("lost".into()));
            assert!(futures::poll!(std::pin::pin!(slots.acquire())).is_ready());
            remove_profile(profile).await;
        }
    }

    #[tokio::test]
    async fn render_creation_releases_only_a_definite_rejection() {
        let rejection = CdpError::Chrome(chromiumoxide::types::Error {
            code: -32602,
            message: "invalid parameters".into(),
        });
        for (error, released) in [
            (rejection, true),
            (CdpError::Timeout, false),
            (CdpError::NoResponse, false),
        ] {
            let slots = RenderSlots::new(1);
            let guard = RenderGuard::reserve(slots.acquire().await).unwrap();
            let mut renders = RenderActivity::default();
            let expected = error.to_string();
            let message = renders.created(guard, Err(error)).err().unwrap();
            assert!(message.contains(&expected));
            assert_eq!(
                futures::poll!(std::pin::pin!(slots.acquire())).is_ready(),
                released,
                "{message}"
            );
        }
    }

    #[test]
    fn consecutive_renders_restart_the_idle_period() {
        let mut renders = RenderActivity::default();
        renders.start();
        let first = renders.finish().unwrap();
        renders.start();
        assert!(!renders.can_close(Some(&first)));
        let last = renders.finish().unwrap();
        assert!(!renders.can_close(Some(&first)));
        assert!(renders.can_close(Some(&last)));
    }

    #[test]
    fn overlapping_renders_only_schedule_shutdown_after_the_last_one() {
        let mut renders = RenderActivity::default();
        renders.start();
        renders.start();
        assert!(renders.finish().is_none());
        assert!(!renders.can_close(None));
        let deadline = renders.finish().unwrap();
        assert!(renders.can_close(Some(&deadline)));
    }

    #[test]
    fn a_render_deadline_cannot_close_a_replacement_browser() {
        let mut old = RenderActivity::default();
        old.start();
        let deadline = old.finish().unwrap();
        let mut replacement = RenderActivity::default();
        replacement.start();
        let own = replacement.finish().unwrap();
        assert!(!replacement.can_close(Some(&deadline)));
        assert!(replacement.can_close(Some(&own)));
    }

    #[test]
    fn a_capture_waits_longer_for_a_bigger_picture() {
        use std::time::Duration;
        assert_eq!(capture_timeout(0.0), Duration::from_secs(2));
        assert_eq!(capture_timeout(f64::NAN), Duration::from_secs(2));
        assert_eq!(capture_timeout(-1.0), Duration::from_secs(2));
        // 1280x800 at density 2: about 4 megapixels.
        assert_eq!(
            capture_timeout(2560.0 * 1600.0),
            Duration::from_millis(2_410)
        );
        // The largest frame the worker asks for: 4000x2000 at density 3.
        assert_eq!(
            capture_timeout(12_000.0 * 6_000.0),
            Duration::from_millis(9_200)
        );
        assert_eq!(capture_timeout(1e12), Duration::from_secs(30));
    }

    #[test]
    fn ring_buffer_drops_oldest_and_counts() {
        let mut buf = RingBuffer::new(2);
        buf.push(1);
        buf.push(2);
        buf.push(3);
        assert_eq!(buf.len(), 2);
        assert_eq!(buf.dropped(), 1);
        assert_eq!(buf.iter().copied().collect::<Vec<_>>(), vec![2, 3]);
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        let s = "héllo wörld";
        let t = truncate(s, 3);
        assert!(t.starts_with("hé") || t.starts_with("h"));
        assert!(t.ends_with("[truncated]"));
        assert_eq!(truncate("short", 100), "short");
    }

    #[test]
    fn inner_text_strips_tags() {
        let html = "<button class=\"x\"> Place <b>order</b> </button>";
        assert_eq!(element_inner_text(html), "Place order");
    }

    #[test]
    fn quad_bounds_from_rect() {
        let quad = dom::Quad::new(vec![10.0, 20.0, 110.0, 20.0, 110.0, 60.0, 10.0, 60.0]);
        let b = quad_bounds(&quad);
        assert_eq!(b.x, 10.0);
        assert_eq!(b.y, 20.0);
        assert_eq!(b.width, 100.0);
        assert_eq!(b.height, 40.0);
    }

    #[test]
    fn private_temp_dir_is_fresh_and_owner_only() {
        let owner = format!("test-{}", temp_nonce());
        let nonce = temp_nonce();
        let path = create_private_temp_dir("iii-browser-dir-test", &owner, nonce).unwrap();
        assert!(create_private_temp_dir("iii-browser-dir-test", &owner, nonce).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn upload_dir_cap_removes_the_oldest_directory() {
        let owner = format!("upload-cap-test-{}", temp_nonce());
        let root = create_private_temp_dir("iii-browser-dir-test", &owner, temp_nonce()).unwrap();
        let mut upload_dirs = Vec::new();
        for index in 0..UPLOAD_DIRS_CAP {
            let path = root.join(index.to_string());
            std::fs::create_dir(&path).unwrap();
            upload_dirs.push(path);
        }
        let oldest = upload_dirs[0].clone();

        remove_oldest_upload_dir(&mut upload_dirs, &[]).unwrap();

        assert_eq!(upload_dirs.len(), UPLOAD_DIRS_CAP - 1);
        assert!(!oldest.exists());
        assert_eq!(upload_dirs[0], root.join("1"));

        remove_oldest_upload_dir(&mut upload_dirs, &[root.join("1")]).unwrap();
        assert!(root.join("1").exists() && !root.join("2").exists());
        assert_eq!(upload_dirs[..2], [root.join("1"), root.join("3")]);
        let all = upload_dirs.clone();
        remove_oldest_upload_dir(&mut upload_dirs, &all).unwrap();
        assert_eq!(upload_dirs, all);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The stack that survives sleep: pushes forward, collapses reloads,
    /// truncates the forward branch on a fresh navigation, and follows an
    /// announced back/forward move instead of pushing.
    #[test]
    fn nav_stack_tracks_back_and_forward_across_commits() {
        let mut nav = NavStack::default();
        nav.commit("about:blank");
        assert!(nav.urls.is_empty());
        nav.commit("https://a.test/");
        nav.commit("https://b.test/");
        nav.commit("https://b.test/"); // reload
        nav.commit("https://c.test/");
        assert_eq!(nav.urls.len(), 3);
        assert_eq!(nav.index, 2);

        let (target, url) = nav.neighbour(true).unwrap();
        assert_eq!(url, "https://b.test/");
        nav.set_pending(target);
        nav.commit("https://b.test/");
        assert_eq!(nav.index, 1);
        assert_eq!(nav.neighbour(false).unwrap().1, "https://c.test/");

        // A pending move that lands elsewhere (redirect) is a new entry and
        // drops the forward branch.
        nav.set_pending(0);
        nav.commit("https://d.test/");
        assert_eq!(
            nav.urls,
            ["https://a.test/", "https://b.test/", "https://d.test/"]
        );
        assert_eq!(nav.index, 2);
        assert!(nav.neighbour(false).is_none());
    }

    fn tab(url: &str, title: &str) -> Tab {
        Tab {
            id: "b1".to_string(),
            incognito: false,
            read_only: false,
            profile: None,
            asleep_because: Mutex::new(None),
            opening: tokio::sync::Mutex::new(()),
            saved_page: Mutex::new(None),
            attached: false,
            created_ms: 1,
            ttl_ms: None,
            last_used_ms: AtomicU64::new(1),
            activity: tokio::sync::Notify::new(),
            expiry: Mutex::new(None),
            start: tokio::sync::Mutex::default(),
            frame_seq: AtomicU64::new(0),
            field_rev: AtomicU64::new(0),
            ref_counter: AtomicU64::new(0),
            pick_counter: AtomicU64::new(0),
            next_element_id: AtomicU64::new(1),
            dom_counter: AtomicU64::new(0),
            film: Mutex::default(),
            steps: Mutex::default(),
            address: Mutex::new(Address::of(url.to_string())),
            title: Mutex::new(title.to_string()),
            favicon: Mutex::new(String::new()),
            history: Mutex::new(Vec::new()),
            nav: Mutex::new(NavStack::default()),
            downloads: Mutex::new(Vec::new()),
            early_ends: Mutex::new(VecDeque::new()),
            downloads_dir: None,
            proxy: None,
            window: None,
            conversation_id: None,
        }
    }

    #[test]
    fn a_download_that_ended_before_it_began_is_not_in_progress() {
        let tab = tab("https://a.test/", "A");
        assert!(!tab.download_progress("g-1", 12, 12, "completed"));
        assert!(!tab.download_progress("g-2", 3, 0, "canceled"));
        assert!(!tab.download_progress("g-3", 1, 9, "in_progress"));
        assert!(tab.downloads.lock().unwrap().is_empty());

        for guid in ["g-1", "g-2", "g-3"] {
            tab.download_begin(guid, "a.txt", "https://a.test/a.txt");
        }
        let seen: Vec<_> = tab
            .downloads
            .lock()
            .unwrap()
            .iter()
            .map(|d| (d.state.clone(), d.received_bytes, d.total_bytes))
            .collect();
        assert_eq!(
            seen,
            [
                ("completed".to_string(), 12, 12),
                ("canceled".to_string(), 3, 3),
                ("in_progress".to_string(), 0, 0),
            ]
        );
        assert!(tab.early_ends.lock().unwrap().is_empty());
        // The usual order still works.
        assert!(tab.download_progress("g-3", 9, 9, "completed"));
        assert_eq!(tab.downloads.lock().unwrap()[2].state, "completed");
    }

    #[test]
    fn only_the_last_downloads_of_other_tabs_are_remembered() {
        let tab = tab("https://a.test/", "A");
        for n in 0..=EARLY_ENDS_CAP {
            assert!(!tab.download_progress(&format!("g-{n}"), 1, 1, "completed"));
        }
        assert_eq!(tab.early_ends.lock().unwrap().len(), EARLY_ENDS_CAP);
        tab.download_begin("g-0", "a.txt", "https://a.test/a.txt");
        assert_eq!(tab.downloads.lock().unwrap()[0].state, "in_progress");
    }

    #[test]
    fn a_favicon_must_be_an_image_the_strip_can_load() {
        let tab = tab("https://a.test/", "A");
        assert!(tab.set_favicon("data:image/png;base64,AAAA"));
        assert!(!tab.set_favicon("data:image/png;base64,AAAA"));
        // An icon served without a content type.
        assert!(tab.set_favicon("data:application/octet-stream;base64,AAAA"));
        assert_eq!(tab.favicon(), "data:application/octet-stream;base64,AAAA");
        // Anything else clears the icon rather than reaching an <img>, an
        // address above all: loading it would tell the site who watches.
        for other in [
            "https://cdn.test/icon.svg",
            "HTTP://cdn.test/icon.svg",
            "//cdn.test/icon.svg",
            "javascript:alert(1)",
            "data:text/html,x",
        ] {
            assert!(tab.set_favicon(other), "{other}");
            assert_eq!(tab.favicon(), "", "{other}");
            assert!(tab.set_favicon("data:image/png;base64,AAAA"));
        }
        assert!(tab.set_favicon(""));
        let huge = format!("data:image/png;base64,{}", "A".repeat(FAVICON_MAX_LEN));
        assert!(!tab.set_favicon(&huge));
        assert_eq!(tab.favicon(), "");
    }

    #[test]
    fn a_new_title_renames_the_tab_and_its_current_visit() {
        let tab = tab("https://a.test/", "");
        tab.record_visit("https://old.test/", "Old");
        tab.record_visit("https://a.test/", "");
        assert!(tab.retitle("Inbox (3)"));
        assert_eq!(tab.title(), "Inbox (3)");
        let history = tab.history.lock().unwrap();
        assert_eq!(history[0].title, "Old");
        assert_eq!(history[1].title, "Inbox (3)");
        drop(history);
        // The same title again is no change (nothing to emit).
        assert!(!tab.retitle("Inbox (3)"));
    }

    #[tokio::test(start_paused = true)]
    async fn touching_a_tab_wakes_its_idle_timer() {
        let tab = Arc::new(tab("about:blank", ""));
        let woke = {
            let tab = tab.clone();
            tokio::spawn(async move { tab.activity.notified().await })
        };
        tokio::task::yield_now().await;
        assert!(!woke.is_finished());
        tab.touch();
        tokio::time::timeout(std::time::Duration::from_secs(1), woke)
            .await
            .expect("touch did not notify")
            .unwrap();
    }

    #[test]
    fn tab_store_round_trips_regular_tabs() {
        let mut holds = crate::holder::Holds::default();
        let (who, place) = (Some("s_1".to_string()), crate::holder::Place::default());
        holds.take("b7", "phone", &who, place, crate::holder::Now::read());
        let record = TabRecord {
            id: "b7".to_string(),
            url: "https://a.test/".to_string(),
            title: "A".to_string(),
            favicon: "data:image/png;base64,AAAA".to_string(),
            read_only: false,
            profile: None,
            created_ms: 1,
            ttl_ms: Some(5_000),
            history: vec![HistoryVisit {
                url: "https://a.test/".to_string(),
                title: "A".to_string(),
                timestamp: 1,
            }],
            nav: NavStack {
                urls: vec!["https://a.test/".to_string()],
                index: 0,
                pending: None,
            },
            window: None,
            conversation_id: Some("s_1".to_string()),
            kept: holds.kept("b7"),
        };
        let json = serde_json::to_string(&TabStore {
            next_slot: 7,
            tabs: vec![record],
        })
        .unwrap();
        let back: TabStore = serde_json::from_str(&json).unwrap();
        assert_eq!(back.next_slot, 7);
        assert_eq!(back.tabs[0].id, "b7");
        assert_eq!(back.tabs[0].ttl_ms, Some(5_000));
        assert_eq!(back.tabs[0].nav.urls, ["https://a.test/"]);
        assert_eq!(back.tabs[0].favicon, "data:image/png;base64,AAAA");
        assert_eq!(back.tabs[0].conversation_id.as_deref(), Some("s_1"));
        let kept = back.tabs[0].kept.clone().expect("what a person has");
        let mut again = crate::holder::Holds::default();
        again.restore("b7", kept);
        assert_eq!(again.held("b7"), holds.held("b7"));

        // A tab of a worker that knew of neither, and one that nobody has.
        let old = r#"{"id":"b3","url":"https://a.test/","title":"A","created_ms":1}"#;
        let old: TabRecord = serde_json::from_str(old).unwrap();
        assert!(old.conversation_id.is_none() && old.kept.is_none());
        let json = serde_json::to_value(&old).unwrap();
        assert!(json.get("conversation_id").is_none() && json.get("kept").is_none());
    }
}

#[cfg(test)]
mod certificate_tests {
    use super::*;

    #[test]
    fn a_launched_browser_checks_certificates() {
        let config = build_browser_config(
            &WorkerConfig::default(),
            std::path::Path::new("chrome"),
            false,
            true,
            std::path::Path::new("profile"),
            false,
            None,
            None,
            None,
        )
        .unwrap();
        // chromiumoxide shows its settings only through Debug.
        let config = format!("{config:?}");
        assert!(config.contains("ignore_https_errors: false"), "{config}");
        assert!(config.contains("\"allow-insecure-localhost\""), "{config}");
    }
}

#[cfg(test)]
mod fallback_tests {
    use super::http_fallback_url;

    #[test]
    fn https_on_a_local_host_falls_back_to_http_only_for_tls_failures() {
        assert_eq!(
            http_fallback_url("https://localhost:3000/app", "net::ERR_SSL_PROTOCOL_ERROR"),
            Some("http://localhost:3000/app".to_string())
        );
        assert_eq!(
            http_fallback_url("https://app.localhost:8443/", "net::ERR_SSL_PROTOCOL_ERROR"),
            Some("http://app.localhost:8443/".to_string())
        );
        // A refused certificate stays an error, on a local address too.
        for url in ["https://127.0.0.1/", "https://192.168.1.1/"] {
            assert!(http_fallback_url(url, "net::ERR_CERT_AUTHORITY_INVALID").is_none());
        }
        assert!(http_fallback_url("https://example.com/", "net::ERR_SSL_PROTOCOL_ERROR").is_none());
        assert!(
            http_fallback_url("https://localhost:3000/", "net::ERR_NAME_NOT_RESOLVED").is_none()
        );
        assert!(
            http_fallback_url("http://localhost:3000/", "net::ERR_SSL_PROTOCOL_ERROR").is_none()
        );
    }
}

#[cfg(all(test, unix))]
mod provider_launch_tests {
    use super::*;
    use crate::chromium::provider::{Launch, parse_reply};

    /// A stand-in Chromium that writes its arguments, one per line, and the
    /// value of `VENDOR_KEY` next to itself, then exits.
    fn recorder(dir: &std::path::Path) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("chrome");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nprintf '%s' \"${VENDOR_KEY-unset}\" > \"$0.env\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    async fn launched_with(
        script: &std::path::Path,
        provided: Option<&Launch>,
    ) -> (std::collections::BTreeSet<String>, String) {
        let profile = script.with_file_name("profile");
        let config = build_browser_config(
            &WorkerConfig::default(),
            script,
            false,
            true,
            &profile,
            false,
            None,
            provided,
            None,
        )
        .unwrap();
        let mut child = config.launch().unwrap();
        child.wait().await.unwrap();
        let args = std::fs::read_to_string(script.with_extension("args")).unwrap();
        let env = std::fs::read_to_string(script.with_extension("env")).unwrap();
        (args.lines().map(str::to_string).collect(), env)
    }

    fn launch(drop: &[&str]) -> Launch {
        parse_reply(
            "vendor",
            &serde_json::json!({
                "build": {
                    "id": "vendor-1",
                    "url": "https://downloads.example.com/1",
                    "sha256": "a".repeat(64),
                    "format": "tar.gz",
                    "executable": "chrome"
                },
                "args": {
                    "add": ["--fingerprint=12345", "--disable-features=Foo", "--start-maximized"],
                    "drop": drop
                },
                "env": { "VENDOR_KEY": "key-value-5678" }
            }),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn the_copied_defaults_are_chromiumoxides_own() {
        let dir = std::env::temp_dir().join(format!(
            "browser-recorder-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = recorder(&dir);
        let (stock, stock_env) = launched_with(&script, None).await;
        assert!(stock.contains("--enable-automation"), "{stock:?}");
        assert_eq!(stock_env, "unset");
        // Dropping one default rebuilds the rest from DEFAULT_ARGS: they must
        // be exactly what chromiumoxide passes by itself.
        let provided = launch(&["enable-automation"]);
        let (mine, env) = launched_with(&script, Some(&provided)).await;
        assert_eq!(env, "key-value-5678");
        let expected: std::collections::BTreeSet<String> = stock
            .iter()
            .filter(|arg| *arg != "--enable-automation")
            .map(|arg| {
                if arg.starts_with("--disable-features=") {
                    format!("{arg},Foo")
                } else {
                    arg.clone()
                }
            })
            .chain([
                "--fingerprint=12345".to_string(),
                "--start-maximized".to_string(),
            ])
            .collect();
        assert_eq!(mine, expected);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_provider_that_drops_nothing_keeps_chromiumoxides_defaults() {
        let dir = std::env::temp_dir().join(format!(
            "browser-recorder-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = recorder(&dir);
        let (mine, _) = launched_with(&script, Some(&launch(&[]))).await;
        assert!(mine.contains("--enable-automation"), "{mine:?}");
        assert!(mine.contains("--fingerprint=12345"), "{mine:?}");
        // The key never reaches the arguments.
        assert!(
            !mine.iter().any(|arg| arg.contains("key-value-5678")),
            "{mine:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The extension's reload frees a held tab and ends every other stream:
    /// at once when nobody else watches, else only when nothing else helped,
    /// and not again and again.
    #[test]
    fn a_held_tab_loads_the_extension_again_when_that_costs_nobody() {
        let start = std::time::Instant::now();
        let at = |seconds: u64| start + std::time::Duration::from_secs(seconds);
        let mut alone = Held::default();
        assert!(alone.load_again(false, at(0)));
        assert!(!alone.load_again(false, at(5)));
        assert!(alone.load_again(false, at(60)));
        let mut beside = Held::default();
        assert!(!beside.load_again(true, at(0)));
        assert!(!beside.load_again(true, at(4)));
        // The other one went.
        assert!(beside.load_again(false, at(6)));
        let mut waited = Held::default();
        assert!(!waited.load_again(true, at(0)));
        assert!(waited.load_again(true, at(60)));
        // One that freed it for a moment only is not repeated at once.
        let mut freed = Held::default();
        assert!(freed.load_again(false, at(0)));
        freed.freed();
        assert!(!freed.load_again(false, at(5)));
        assert!(freed.load_again(false, at(45)));
        // Long after, the wait begins anew.
        let mut later = Held::default();
        assert!(!later.load_again(true, at(0)));
        assert!(!later.load_again(true, at(600)));
        assert!(later.load_again(true, at(660)));
        // And after a load that freed it for a while.
        assert!(!later.load_again(true, at(1800)));
    }
}
