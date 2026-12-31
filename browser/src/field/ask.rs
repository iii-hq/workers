//! What a page asks (`browser::ask::*`, `browser::on-ask-event`).
//!
//! `alert`, `confirm`, `prompt` and "leave this page?" are the browser's own
//! windows, and the page stands still until they are answered. A list, a date,
//! a colour and files are windows too. None of them is in the picture of the
//! page, so whoever watches is asked, with what their own device has for it.
//!
//! Watching, here, is observing the tab with `browser::on-ask-event`, or
//! having read `browser::ask::get` a moment ago: a viewer whose app cannot
//! show a question must not freeze the page. With nobody there the worker
//! answers the first four by itself, and leaves the others to the browser.
//!
//! What a person chooses or writes is never in a log, only that they answered.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::cdp::browser_protocol::page as cdp_page;

use super::*;
use crate::functions::ask::{Answer, Piece};
use crate::functions::{OriginPermission, check_origin_permission};

const SCRIPT: &str = include_str!("ask.js");

/// How long a question waits for those who watch, and one for files for whoever
/// is choosing them. The tests have less time.
fn waits() -> Duration {
    static WAITS: LazyLock<Duration> = LazyLock::new(|| {
        let ms = std::env::var("BROWSER_TEST_ASK_WAITS_MS").ok();
        let ms = ms.filter(|_| cfg!(debug_assertions));
        let ms = ms.and_then(|ms| ms.parse().ok());
        Duration::from_millis(ms.unwrap_or(600_000))
    });
    *WAITS
}
/// And with nobody there.
const ALONE: Duration = Duration::from_secs(1);
/// Whoever read the questions counts as watching this long.
const LOOKED: Duration = Duration::from_secs(60);
/// An observer that went counts as watching this long: a phone may only be
/// between two networks.
const BACK: Duration = Duration::from_secs(10);
/// Between two looks at the questions that are open.
const TICK: Duration = Duration::from_millis(250);
/// From this question of a page in a minute, it can be told to ask no more.
const OFTEN: usize = 3;
const OFTEN_IN: Duration = Duration::from_secs(60);
/// A page asks whether to leave it within this long after the tab was sent on.
const SENT: Duration = Duration::from_secs(10);
/// A page that is left has this long to end what it asks, and it asks no more
/// once it was quiet for that long.
const LETS_GO: Duration = Duration::from_secs(2);
const QUIET: Duration = Duration::from_millis(50);
/// An act waits this long for what it brought about to be a question.
const COMES: Duration = Duration::from_millis(500);
const MAX_OPEN: usize = 8;
/// Questions remembered for the acts that caused them, and for how long.
const MAX_ASKED: usize = 20;
/// Of those that a person answered.
const MAX_ANSWERED: usize = 8;
const ASKED_FOR: Duration = Duration::from_secs(60);
/// Characters of a page's words.
const MAX_MESSAGE: usize = 2_000;
/// Files for one question, their bytes together, and folders in folders.
const MAX_FILES: usize = 1_000;
const MAX_BYTES: u64 = 1 << 30;
const MAX_FOLDERS: usize = 32;

/// What is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    Alert,
    Confirm,
    Prompt,
    /// Whether to leave a page with something unsaved.
    Leave,
    List,
    Date,
    Color,
    File,
}

impl AskKind {
    /// Those a page can be told to ask no more.
    fn can_be_muted(self) -> bool {
        matches!(self, Self::Alert | Self::Confirm | Self::Prompt)
    }
}

/// An option of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    /// Names it in `picked`, as long as the question is open.
    pub i: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub selected: bool,
}

/// One question. Which keys it has beside the first ones depends on `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    pub id: String,
    pub kind: AskKind,
    /// The host of the document that asks.
    pub site: String,
    /// That document came over https.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secure: bool,
    pub by: By,
    /// Where its field is in the picture of the page: x, y, width and height,
    /// in CSS px. Not there for one that cannot be seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<[f64; 4]>,
    /// `alert`, `confirm`, `prompt`, `leave`: the page's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `alert`, `confirm`, `prompt`: the page asked twice or more in the
    /// minute before, and can be told to stop (`"again": false`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub often: bool,
    /// `list`, `date`, `color`, `file`: what the page calls the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `prompt`, `date`, `color`: what is there now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_value: Option<String>,
    /// `list`, `file`: whether it takes more than one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiple: Option<bool>,
    /// `list`: at most 5000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<Choice>>,
    /// `date`: `date`, `time`, `datetime-local`, `month` or `week`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// `color`: those the page suggests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestions: Option<Vec<String>>,
    /// `file`: MIME types and extensions, as in HTML.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept: Option<Vec<String>>,
    /// `file`: it takes a folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<bool>,
    /// `file`: the camera it wants first, `user` or `environment`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<String>,
}

/// `browser::on-ask-event`, and what `browser::ask::get` answers: every open
/// question of a tab, whole, the oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AskEvent {
    pub session_id: String,
    pub asks: Vec<Ask>,
}

/// What a page asked during an act, for the agent that acted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Asked {
    /// For `browser::ask::answer`, while nobody answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub kind: AskKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// None while it is open, waiting for the person who watches.
    pub answered: Option<Answered>,
    /// Why nobody was asked, or could answer: a rule of the operator's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denied: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Answered {
    pub ok: bool,
}

/// What `ask.js` says.
#[derive(Deserialize)]
pub(super) struct Said {
    asks: Option<InPage>,
}

#[derive(Deserialize)]
struct InPage {
    n: u64,
    kind: AskKind,
    label: String,
    site: String,
    secure: bool,
    rect: Option<[f64; 4]>,
    value: Option<String>,
    multiple: Option<bool>,
    options: Option<Vec<Choice>>,
    r#type: Option<String>,
    min: Option<String>,
    max: Option<String>,
    step: Option<String>,
    suggestions: Option<Vec<String>>,
    accept: Option<Vec<String>>,
    folder: Option<bool>,
    capture: Option<String>,
    /// For files: the origin of the document, its address, and the origins of
    /// the documents around it, the nearest first.
    #[serde(default)]
    origins: Vec<String>,
}

impl InPage {
    fn ask(self, id: String, by: By) -> Ask {
        Ask {
            id,
            by,
            kind: self.kind,
            site: self.site,
            secure: self.secure,
            rect: self.rect,
            message: None,
            often: false,
            label: Some(self.label),
            secret_value: self.value,
            multiple: self.multiple,
            options: self.options,
            r#type: self.r#type,
            min: self.min,
            max: self.max,
            step: self.step.filter(|step| !step.is_empty()),
            suggestions: self.suggestions,
            accept: self.accept,
            folder: self.folder,
            capture: self.capture,
        }
    }
}

/// Where a question comes from.
enum Of {
    /// A window of the browser's: the page stands still.
    Dialog,
    /// A field of a document, by the script's number for the question.
    Page { doc: DocKey, n: u64 },
    /// The same, for files: Chromium's number for the field, and what came.
    Files {
        doc: DocKey,
        n: u64,
        node: i64,
        came: Arc<tokio::sync::Mutex<Came>>,
        /// Whose rules say whether it takes files.
        owners: Vec<String>,
    },
}

impl Of {
    fn of_page(&self) -> Option<(&DocKey, u64)> {
        match self {
            Self::Dialog => None,
            Self::Page { doc, n } | Self::Files { doc, n, .. } => Some((doc, *n)),
        }
    }
}

struct Open {
    ask: Ask,
    of: Of,
    since: Instant,
    /// Since when nobody is there who could answer.
    alone: Option<Instant>,
    /// When somebody last said that files are being chosen or are on their way.
    held: Option<Instant>,
    /// Where its files are kept.
    folder: Option<PathBuf>,
    /// It waits for a person.
    waits: bool,
    /// The page was told to ask no more: answered at once, and nobody hears of
    /// it.
    muted: bool,
    /// Whether to leave the page, asked because `browser::navigate` or
    /// `browser::history` sends the tab elsewhere: whoever called it said so.
    sent: bool,
    /// Somebody's answer is being given to the page.
    answering: bool,
}

impl Open {
    fn is_held(&self) -> bool {
        self.held.is_some_and(|at| at.elapsed() < waits())
    }
}

struct Logged {
    id: String,
    kind: AskKind,
    message: Option<String>,
    answered: Option<bool>,
    denied: Option<String>,
    told: bool,
    /// When it was asked, then when it was answered.
    at: Instant,
}

/// What became of a question that was a person's to answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Went {
    Answered,
    /// With the page that asked, or nobody answered in time.
    Gone,
    /// It is still there, and nobody watches any more.
    Alone,
}

#[derive(Default)]
struct Asking {
    /// The oldest first.
    open: Vec<Open>,
    /// When `browser::ask::get` was called, and when an observer was last seen.
    looked: Option<Instant>,
    others_looked: Option<Instant>,
    seen: Option<Instant>,
    /// When a person's screen called it, and the last questions that a person
    /// answered, with whether the page has the answer: until then it may yet
    /// refuse it.
    person: Option<Instant>,
    answered: VecDeque<(String, bool)>,
    /// The page (by the tab's generation) that asked lately, when, and whether
    /// it was told to stop.
    page: u64,
    lately: VecDeque<Instant>,
    muted: bool,
    log: VecDeque<Logged>,
    /// Windows closed by an answer of ours, of which the browser has yet to
    /// say so. By then the page may have opened the next one.
    owed: u32,
    /// When a window was last closed: the script that opened it may be about to
    /// open the next.
    closed: Option<Instant>,
    /// When the page last stayed though it was to be left.
    stayed: Option<Instant>,
    /// When the tab was last sent elsewhere, and the page it was on.
    sent: Option<(u64, Instant)>,
    /// The page is being left: until then, no window of it waits for anybody.
    leaving: Option<Instant>,
    /// The script by target (None: the page's own), while it runs there.
    scripts: HashMap<Option<String>, String>,
}

impl Asking {
    fn is_watched(&self, now: Instant) -> bool {
        let within = |at: Option<Instant>, time| at.is_some_and(|at| now - at < time);
        within(self.looked, LOOKED) || within(self.others_looked, LOOKED) || within(self.seen, BACK)
    }

    fn push(&mut self, ask: Ask, of: Of) {
        let now = Instant::now();
        self.log(Logged {
            id: ask.id.clone(),
            kind: ask.kind,
            message: ask.message.clone(),
            answered: None,
            denied: None,
            told: false,
            at: now,
        });
        self.open.push(Open {
            ask,
            of,
            since: now,
            alone: None,
            held: None,
            folder: None,
            waits: false,
            muted: false,
            sent: false,
            answering: false,
        });
    }

    fn log(&mut self, asked: Logged) {
        self.log.push_back(asked);
        if self.log.len() > MAX_ASKED {
            let over = self.log.iter().position(|old| old.answered.is_some());
            self.log.remove(over.unwrap_or_default());
        }
    }

    /// Somebody is choosing files, perhaps with the app out of sight.
    fn holds(&self) -> bool {
        self.open.iter().any(Open::is_held)
    }

    fn is_left(&self) -> bool {
        self.leaving.is_some_and(|until| Instant::now() < until)
    }

    /// The browser's own window that is open.
    fn window(&self) -> Option<&Open> {
        self.open.iter().find(|open| matches!(open.of, Of::Dialog))
    }

    /// See `Asks::theirs`.
    fn theirs(&self, id: Option<&str>) -> Option<&Open> {
        let within = |at: Option<Instant>, time| at.is_some_and(|at| at.elapsed() < time);
        if !within(self.person, LOOKED) && !within(self.seen, BACK) {
            return None;
        }
        let theirs = |open: &&Open| {
            let kinds = [AskKind::Confirm, AskKind::Prompt, AskKind::Leave];
            open.waits && kinds.contains(&open.ask.kind)
        };
        let is_it = |open: &&Open| id.is_none_or(|id| open.ask.id == id);
        self.open.iter().filter(theirs).find(is_it)
    }

    /// The question is over, with this answer.
    fn close(&mut self, id: &str, ok: bool) -> Option<Open> {
        let at = self.open.iter().position(|open| open.ask.id == id)?;
        if let Some(logged) = self.log.iter_mut().find(|logged| logged.id == id) {
            logged.answered = Some(ok);
            logged.at = Instant::now();
        }
        let open = self.open.remove(at);
        if matches!(open.of, Of::Dialog) {
            self.closed = Some(Instant::now());
        }
        Some(open)
    }

    /// Those that end without an answer, which leave no file behind.
    fn drop_if(&mut self, over: impl Fn(&Open) -> bool) {
        let over: Vec<String> = self
            .open
            .iter()
            .filter(|open| !open.answering && over(open))
            .map(|open| open.ask.id.clone())
            .collect();
        for id in over {
            if let Some(Open {
                of: Of::Files { came, .. },
                ..
            }) = self.close(&id, false)
            {
                tokio::spawn(async move { came.lock().await.clear() });
            }
        }
    }
}

/// The questions of a live page.
#[derive(Default)]
pub struct Asks {
    inner: Mutex<Asking>,
    /// The page's fields are asked about.
    on: AtomicBool,
    pub(super) changed: Notify,
    /// Some question waits for a person, or the page stays, or files it wants
    /// were asked for.
    waiting: Notify,
    /// Wishes for files that are no question yet.
    coming: AtomicUsize,
}

/// Whatever the page asks once this is gone, no call sent the tab elsewhere.
#[must_use]
pub struct Sent<'a>(&'a Asks);

impl Drop for Sent<'_> {
    fn drop(&mut self) {
        self.0.lock().sent = None;
    }
}

impl Asks {
    fn lock(&self) -> MutexGuard<'_, Asking> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The page's own document is another one, perhaps with the number that the
    /// one before had in another process.
    pub(super) fn page_went(&self) {
        let of_it = |open: &Open| open.of.of_page().is_some_and(|((of, _), _)| of.is_none());
        self.lock().drop_if(of_it);
        self.changed.notify_one();
    }

    /// Whether the page's fields are asked about: the script stays for it.
    pub(super) fn are_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// Somebody is choosing files, perhaps with the app out of sight.
    pub fn holds(&self) -> bool {
        self.lock().holds()
    }

    pub(crate) fn pending(&self) -> bool {
        self.lock()
            .open
            .iter()
            .any(|open| open.is_held() || open.since.elapsed() < waits())
    }

    pub(crate) fn screens_only(&self) {
        let mut inner = self.lock();
        inner.others_looked = None;
        inner.seen = None;
        self.changed.notify_one();
    }

    /// The folders of files that are still coming.
    pub fn folders(&self) -> Vec<PathBuf> {
        let inner = self.lock();
        let folders = inner.open.iter().filter_map(|open| open.folder.clone());
        folders.collect()
    }

    /// The questions of the page's fields.
    fn of_fields(&self) -> Vec<String> {
        let inner = self.lock();
        let open = inner.open.iter();
        let open = open.filter(|open| open.of.of_page().is_some());
        open.map(|open| open.ask.id.clone()).collect()
    }

    /// Whether the page stands still until a person answers something it asked
    /// (`from`: since then).
    pub fn page_waits(&self, from: Option<Instant>) -> bool {
        let inner = self.lock();
        let stands = |open: &Open| open.waits && matches!(open.of, Of::Dialog);
        let new = |open: &Open| from.is_none_or(|from| open.since >= from);
        inner.open.iter().any(|open| stands(open) && new(open))
    }

    /// How long the page waits already for the person who watches it to answer a
    /// `confirm`, a `prompt` or whether to leave: no agent does that for them.
    /// `id`: with this question.
    pub fn theirs(&self, id: Option<&str>) -> Option<Duration> {
        self.lock().theirs(id).map(|open| open.since.elapsed())
    }

    /// Back once nothing is theirs to answer.
    pub async fn until_answered(&self) -> Went {
        let mut last = String::new();
        loop {
            {
                let inner = self.lock();
                let still = inner.open.iter().find(|open| open.ask.id == last);
                match (inner.theirs(None), still) {
                    (Some(open), _) => last.clone_from(&open.ask.id),
                    // Whether that goes through is not known yet.
                    (None, Some(open)) if open.answering => {}
                    (None, Some(_)) => return Went::Alone,
                    (None, None) => match inner.answered.iter().find(|(id, _)| *id == last) {
                        Some((_, true)) => return Went::Answered,
                        Some((_, false)) => {}
                        None => return Went::Gone,
                    },
                }
            }
            tokio::time::sleep(TICK).await;
        }
    }

    /// The page is gone, and what it asked with it.
    pub fn end(&self) {
        self.lock().open.clear();
    }

    /// The questions that wait for a person.
    pub fn count(&self) -> u32 {
        let inner = self.lock();
        inner.open.iter().filter(|open| open.waits).count() as u32
    }

    /// Back once it does.
    pub async fn until_page_waits(&self, from: Instant) {
        self.until(|asks| asks.page_waits(Some(from))).await;
    }

    /// Back once files that the page wants are asked for, or refused.
    pub async fn until_files_are_asked(&self) {
        let none = |asks: &Self| asks.coming.load(Ordering::Relaxed) == 0;
        let _ = tokio::time::timeout(COMES, self.until(none)).await;
    }

    async fn until(&self, is: impl Fn(&Self) -> bool) {
        loop {
            let mut waiting = std::pin::pin!(self.waiting.notified());
            waiting.as_mut().enable();
            if is(self) {
                return;
            }
            waiting.await;
        }
    }

    /// Back once the page is not left at once, nor perhaps at all: it waits
    /// for a person, or it was told to stay.
    pub async fn until_it_stays(&self, from: Instant) {
        self.until(|asks| {
            asks.page_waits(Some(from)) || asks.lock().stayed.is_some_and(|at| at >= from)
        })
        .await;
    }

    /// The page asked this before it was a tab, and was answered for nobody.
    pub fn asked_before(&self, event: &cdp_page::EventJavascriptDialogOpening, ok: bool) {
        let (kind, message) = said_by(event);
        self.lock().log(Logged {
            id: new_id(),
            kind,
            message,
            answered: Some(ok),
            denied: None,
            told: false,
            at: Instant::now(),
        });
    }

    /// What was asked since an agent last heard of it.
    pub fn asked(&self) -> Vec<Asked> {
        let mut inner = self.lock();
        let is_new = |logged: &Logged| logged.at.elapsed() < ASKED_FOR;
        inner
            .log
            .retain(|logged| logged.answered.is_none() || is_new(logged));
        let new = inner.log.iter_mut().filter(|logged| !logged.told);
        new.map(|logged| {
            logged.told = logged.answered.is_some();
            Asked {
                id: logged.answered.is_none().then(|| logged.id.clone()),
                kind: logged.kind,
                message: logged.message.clone(),
                answered: logged.answered.map(|ok| Answered { ok }),
                denied: logged.denied.clone(),
            }
        })
        .collect()
    }
}

/// What one of the browser's windows is for, and the page's words in it.
fn said_by(event: &cdp_page::EventJavascriptDialogOpening) -> (AskKind, Option<String>) {
    let kind = match event.r#type {
        cdp_page::DialogType::Alert => AskKind::Alert,
        cdp_page::DialogType::Confirm => AskKind::Confirm,
        cdp_page::DialogType::Prompt => AskKind::Prompt,
        cdp_page::DialogType::Beforeunload => AskKind::Leave,
    };
    let message = words(&event.message, MAX_MESSAGE);
    let is_said = kind != AskKind::Leave || !message.is_empty();
    (kind, is_said.then_some(message))
}

/// A name no question had, also before the worker started again.
fn new_id() -> String {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = u64::try_from(now_ms()).unwrap_or_default();
    let last = LAST.fetch_max(now, Ordering::Relaxed).max(now);
    let id = LAST.fetch_add(1, Ordering::Relaxed).max(last);
    format!("a{id:x}")
}

/// A page's words for a person: without what turns the direction of the text
/// around, which can make one address look like another.
fn words(text: &str, most: usize) -> String {
    let hides = |c: char| {
        matches!(
            c,
            '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
        ) || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
            || (c.is_control() && c != '\n' && c != '\t')
    };
    let text = text.replace("\r\n", "\n");
    text.chars().filter(|c| !hides(*c)).take(most).collect()
}

/// The host of a document and whether it came over https. One without an
/// address of its own (`about:srcdoc`) is of the page around it.
fn site_of(url: &str, page: &str) -> (String, bool) {
    let host = |url: &str| {
        let url = url::Url::parse(url.strip_prefix("blob:").unwrap_or(url)).ok()?;
        let host = url.host_str()?.to_string();
        let host = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host,
        };
        Some((host, url.scheme() == "https"))
    };
    let own = host(url);
    own.or_else(|| url.starts_with("about:").then(|| host(page)).flatten())
        .unwrap_or_default()
}

/// Whose rules a document is under: its own, or, for one that has no address
/// (`data:`, or `about:srcdoc` in a sandbox), those of every document around it.
fn owners(mut origins: Vec<String>) -> Vec<String> {
    let has_host = |origin: &String| {
        let origin = url::Url::parse(origin).map(|url| url.origin());
        origin.is_ok_and(|origin| origin.is_tuple())
    };
    let own = origins.iter().take(2).position(has_host);
    match own {
        Some(own) => vec![origins.swap_remove(own)],
        None => origins.split_off(origins.len().min(2)),
    }
}

// ---------------------------------------------------------------------------
// Files

/// The files that came for a question, in a folder of the tab's.
#[derive(Default)]
struct Came {
    dir: Option<PathBuf>,
    files: BTreeMap<u32, OneFile>,
}

struct OneFile {
    /// Its path among the others, of names the worker made.
    name: PathBuf,
    size: u64,
    got: u64,
}

/// A file's name on this machine: the page sees it, so it stays as it came but
/// for what a path is made of.
fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let safe = safe.trim();
    if safe.is_empty() || safe.chars().all(|c| c == '.') {
        return "file".to_string();
    }
    // Most file systems take 255 bytes. The end says what kind it is.
    let cut = |text: &str, most: usize| {
        let mut end = text.len().min(most);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text[..end].to_string()
    };
    match safe.rsplit_once('.') {
        Some((name, kind)) if !name.is_empty() && kind.len() <= 20 => {
            format!("{}.{kind}", cut(name, 220))
        }
        _ => cut(safe, 240),
    }
}

/// The path of a file inside the folder that was chosen.
fn path_in_folder(path: &str) -> Result<PathBuf, String> {
    let parts: Vec<&str> = path.split('/').collect();
    let leaves = |part: &&str| part.is_empty() || *part == "." || *part == "..";
    if parts.iter().any(leaves) || path.contains(['\\', '\0']) || parts[0].ends_with(':') {
        return Err("a file's path must stay inside its folder".to_string());
    }
    if parts.len() > MAX_FOLDERS {
        return Err(format!("at most {MAX_FOLDERS} folders in folders"));
    }
    Ok(parts.into_iter().map(file_name).collect())
}

/// The first of `name`, `name (1)`… that is not `taken`. The disk says which
/// are: to some, `A.txt` and `a.txt` are one file.
fn free_name(dir: &Path, name: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = name.file_stem().unwrap_or_default().to_string_lossy();
    let kind = name.extension().unwrap_or_default().to_string_lossy();
    let dot = if kind.is_empty() { "" } else { "." };
    let others = (1..).map(|i| dir.join(format!("{stem} ({i}){dot}{kind}")));
    let mut names = std::iter::once(dir.join(name)).chain(others);
    names.find(|path| !taken(path)).unwrap_or_default()
}

/// Move a file to its `name` in `root`, over none of those there.
fn place(from: &Path, root: &Path, name: &Path) -> std::io::Result<PathBuf> {
    let is_there = |path: &Path| path.symlink_metadata().is_ok();
    let mut dir = root.to_path_buf();
    for folder in name.parent().into_iter().flat_map(Path::iter) {
        dir = free_name(&dir, folder.as_ref(), |path| {
            is_there(path) && !path.is_dir()
        });
    }
    std::fs::create_dir_all(&dir)?;
    let file = Path::new(name.file_name().unwrap_or_default());
    let path = free_name(&dir, file, is_there);
    std::fs::rename(from, &path)?;
    Ok(path)
}

impl Came {
    /// Take a piece. One that came already is not written twice, the first one
    /// of a file begins that file again, and the first of all the whole choice:
    /// nothing is left of one that failed halfway.
    fn take(
        &mut self,
        dir: &Path,
        piece: &Piece,
        name: PathBuf,
        data: &[u8],
    ) -> Result<(), String> {
        use std::io::Write;

        if (piece.n, piece.at) == (0, 0) {
            for n in std::mem::take(&mut self.files).into_keys() {
                let _ = std::fs::remove_file(dir.join(format!("{n}.part")));
            }
        }
        let others: u64 = self
            .files
            .iter()
            .filter(|(n, _)| **n != piece.n)
            .map(|(_, file)| file.size)
            .sum();
        if others + piece.size > MAX_BYTES {
            return Err("at most 1 GB for one question".to_string());
        }
        let path = dir.join(format!("{}.part", piece.n));
        let failed =
            |error: std::io::Error| format!("the file could not be kept: {}", error.kind());
        if piece.at == 0 {
            std::fs::write(&path, data).map_err(failed)?;
            let file = OneFile {
                name,
                size: piece.size,
                got: data.len() as u64,
            };
            self.files.insert(piece.n, file);
            return Ok(());
        }
        let file = self.files.get_mut(&piece.n);
        let file = file.ok_or("a file begins with its first piece (at: 0)")?;
        if piece.size != file.size {
            return Err("a file keeps its size from piece to piece".to_string());
        }
        let end = piece.at + data.len() as u64;
        if end <= file.got {
            return Ok(());
        }
        if piece.at != file.got {
            return Err(format!("the next piece of this file is at {}", file.got));
        }
        let mut whole = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .map_err(failed)?;
        if let Err(error) = whole.write_all(data) {
            // Written in part: it goes on from where it was.
            let _ = whole.set_len(file.got);
            return Err(failed(error));
        }
        file.got = end;
        Ok(())
    }

    /// Put them where the page finds them, each under its own name: their
    /// paths, or that of the folder.
    fn settle(&mut self, folder: bool) -> Result<Vec<PathBuf>, String> {
        if let Some((n, file)) = self.files.iter().find(|(_, file)| file.got != file.size) {
            let (got, size) = (file.got, file.size);
            return Err(format!("file {n} is not whole: {got} of {size} bytes"));
        }
        let Some(dir) = self.dir.clone() else {
            return Ok(Vec::new());
        };
        let root = dir.join("folder");
        let part = |n: &u32| dir.join(format!("{n}.part"));
        let mut paths = Vec::new();
        for (n, file) in &self.files {
            let own = dir.join(n.to_string());
            match place(&part(n), if folder { &root } else { &own }, &file.name) {
                Ok(path) => paths.push(path),
                Err(error) => {
                    // As they were, for another try.
                    for (n, path) in self.files.keys().zip(paths) {
                        let _ = std::fs::rename(path, part(n));
                    }
                    return Err(format!("the files could not be kept: {}", error.kind()));
                }
            }
        }
        if !folder || paths.is_empty() {
            return Ok(paths);
        }
        // The page sees the name of the folder that was chosen.
        let mut tops = paths.iter().map(|path| {
            let mut parts = path.strip_prefix(&root).unwrap_or(path).iter();
            let top = parts.next();
            parts.next().and(top).map(ToOwned::to_owned)
        });
        let top = tops.next().flatten();
        let same = top.filter(|top| tops.all(|other| other.as_ref() == Some(top)));
        Ok(vec![same.map_or(root.clone(), |top| root.join(top))])
    }

    fn clear(&mut self) {
        self.files.clear();
        if let Some(dir) = self.dir.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

// ---------------------------------------------------------------------------
// In the page

impl Fields {
    /// Ask about the page's fields, from now on. False when the script that
    /// follows them is no longer there.
    async fn ask_on(self: &Arc<Self>) -> Result<bool, String> {
        let watch = self.watch.lock().await;
        if watch.script.is_none() || self.asks.are_on() {
            return Ok(watch.script.is_some());
        }
        self.install_asks(None).await?;
        self.asks.on.store(true, Ordering::Relaxed);
        let targets: Vec<String> = self.lock().targets.keys().cloned().collect();
        for target in &targets {
            let _ = self.install_asks(Some(target)).await;
        }
        drop(watch);
        self.follow_frames(None);
        Ok(true)
    }

    /// In the page's own target, or in that of a frame of another site.
    pub(super) async fn install_asks(&self, target: Option<&str>) -> Result<(), String> {
        let arrows = cfg!(target_os = "macos");
        let script = json!({
            "source": format!("{SCRIPT}\n;globalThis.iiiAsk.keys({arrows})"),
            "worldName": WORLD,
            "runImmediately": true,
        });
        let script = self
            .command(target, "Page.addScriptToEvaluateOnNewDocument", script)
            .await?;
        let id = script["identifier"].as_str().unwrap_or_default();
        let target_name = target.map(str::to_string);
        self.asks.lock().scripts.insert(target_name, id.to_string());
        let intercept = json!({ "enabled": true });
        self.command(target, "Page.setInterceptFileChooserDialog", intercept)
            .await?;
        Ok(())
    }

    /// The browser opens its own windows again, but not while files are being
    /// chosen for one of its questions. Called with `watch` held.
    async fn ask_off(&self) {
        let scripts = {
            let mut inner = self.asks.lock();
            if inner.holds() || !self.asks.on.swap(false, Ordering::Relaxed) {
                return;
            }
            inner.drop_if(|open| open.of.of_page().is_some());
            std::mem::take(&mut inner.scripts)
        };
        self.asks.changed.notify_one();
        for (target, script) in scripts {
            let target = target.as_deref();
            let remove = json!({ "identifier": script });
            let _ = self
                .command(target, "Page.removeScriptToEvaluateOnNewDocument", remove)
                .await;
            let intercept = json!({ "enabled": false });
            let _ = self
                .command(target, "Page.setInterceptFileChooserDialog", intercept)
                .await;
        }
        let docs: Vec<DocKey> = self.lock().docs.keys().cloned().collect();
        for doc in &docs {
            let _ = self.evaluate(doc, "globalThis.iiiAsk?.stop()").await;
        }
    }

    /// A tap in a frame of another site finds the script there already, unlike
    /// a field, whose frame is known once it has the focus. `new` is one that
    /// Chromium just told of, and may not list yet.
    pub(super) fn follow_frames(self: &Arc<Self>, new: Option<String>) {
        if !self.asks.are_on() {
            return;
        }
        let fields = self.clone();
        tokio::spawn(async move {
            if let Some(frame) = new {
                let _ = fields.attach_once(&frame).await;
            }
            let only = json!({ "filter": [{ "type": "iframe" }] });
            let Ok(found) = fields.command(None, "Target.getTargets", only).await else {
                return;
            };
            let frames: HashMap<&str, &str> = found["targetInfos"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|info| Some((info["targetId"].as_str()?, info["parentId"].as_str()?)))
                .collect();
            let page = fields.page.target_id().inner().as_str();
            for frame in frames.keys() {
                let of_page = std::iter::successors(Some(*frame), |at| frames.get(at).copied())
                    .take(MAX_DEPTH)
                    .any(|at| at == page);
                if of_page {
                    let _ = fields.attach_once(frame).await;
                }
            }
        });
    }

    /// A document says what it asks, or that it does no more.
    pub(super) fn heard_asks(&self, doc: DocKey, said: Said) {
        let mut inner = self.asks.lock();
        let Some(new) = said.asks else {
            inner.drop_if(|open| open.of.of_page().is_some_and(|(of, _)| *of == doc));
            drop(inner);
            self.asks.changed.notify_one();
            return;
        };
        let known = inner
            .open
            .iter_mut()
            .find(|open| open.of.of_page() == Some((&doc, new.n)));
        match known {
            Some(open) => open.ask = new.ask(open.ask.id.clone(), open.ask.by),
            None if new.kind != AskKind::File => {
                let n = new.n;
                self.put(&mut inner, new, Of::Page { doc, n });
            }
            // Its answer to `file` brings it.
            None => {}
        }
        drop(inner);
        self.asks.changed.notify_one();
    }

    /// One at a time for a document, and so many for a tab.
    fn put(&self, inner: &mut Asking, new: InPage, of: Of) {
        let doc = of.of_page().map(|(doc, _)| doc.clone());
        inner.drop_if(|open| open.of.of_page().map(|(doc, _)| doc) == doc.as_ref());
        if inner.open.len() >= MAX_OPEN {
            let oldest = inner.open.iter().find(|open| open.of.of_page().is_some());
            let oldest = oldest.map(|open| open.ask.id.clone());
            inner.drop_if(|open| Some(&open.ask.id) == oldest.as_ref());
        }
        inner.push(new.ask(new_id(), self.who()), of);
    }

    /// Chromium would open its window for files.
    pub(super) fn files_wanted(self: &Arc<Self>, params: &Value) {
        // Without a field, it is an API of the page's that takes no files from
        // outside.
        let (Some(node), Some(frame)) = (
            params["backendNodeId"].as_i64(),
            params["frameId"].as_str().map(str::to_string),
        ) else {
            return;
        };
        let fields = self.clone();
        fields.asks.coming.fetch_add(1, Ordering::Relaxed);
        tokio::spawn(async move {
            fields.want_files(node, &frame).await;
            fields.asks.coming.fetch_sub(1, Ordering::Relaxed);
            fields.asks.waiting.notify_waiters();
        });
    }

    async fn want_files(&self, node: i64, frame: &str) {
        let doc = {
            let inner = self.lock();
            inner.doc_of(frame).map(|(key, _)| key.clone())
        };
        let Some(doc) = doc else { return };
        let group = self.group();
        let asked = self.ask_for_files(&doc, node, &group).await;
        self.release(&doc, &group).await;
        let mut new = match asked {
            Ok(new) => new,
            Err(error) => {
                tracing::debug!(%error, "a page's files were not asked for");
                return;
            }
        };
        let mut owners = owners(std::mem::take(&mut new.origins));
        if owners.is_empty() {
            owners.extend(self.page.url().await.ok().flatten());
        }
        let Some(why) = self.denies_files(&owners) else {
            let of = Of::Files {
                n: new.n,
                node,
                doc,
                came: Arc::default(),
                owners,
            };
            self.put(&mut self.asks.lock(), new, of);
            self.asks.changed.notify_one();
            return;
        };
        // Nobody is asked, and the page hears that nothing was chosen.
        let nothing = json!({ "n": new.n, "ok": false });
        let _ = self.answer_in(&doc, nothing).await;
        self.asks.lock().log(Logged {
            id: new_id(),
            kind: new.kind,
            message: None,
            answered: Some(false),
            denied: Some(why),
            told: false,
            at: Instant::now(),
        });
    }

    /// Why no files go to a document of these `owners`: the operator's rules, as
    /// they are now.
    fn denies_files(&self, owners: &[String]) -> Option<String> {
        let config = self.config.load();
        let check = |owner| check_origin_permission(&config, owner, OriginPermission::Uploads);
        owners.iter().find_map(|owner| check(owner).err())
    }

    async fn ask_for_files(&self, doc: &DocKey, node: i64, group: &str) -> Result<InPage, String> {
        let target = doc.0.as_deref();
        let field = json!({
            "backendNodeId": node,
            "executionContextId": doc.1,
            "objectGroup": group,
        });
        let field = self.command(target, "DOM.resolveNode", field).await?;
        let ask = json!({
            "objectId": field["object"]["objectId"],
            "functionDeclaration": "function () { return iiiAsk.file(this) }",
            "returnByValue": true,
        });
        let mut asked = self.command(target, "Runtime.callFunctionOn", ask).await?;
        serde_json::from_value(asked["result"]["value"].take())
            .map_err(|_| "the script failed".to_string())
    }

    /// The script's word on an answer: `done`, `gone` or `bad`.
    async fn answer_in(&self, doc: &DocKey, answer: Value) -> Result<String, String> {
        let said = self
            .evaluate(doc, &format!("globalThis.iiiAsk.answer({answer})"))
            .await?;
        Ok(said.as_str().unwrap_or("gone").to_string())
    }

    /// A place in a document as it is in the picture of the page, when the
    /// frames that lead to it are known: those that lead to the focus.
    fn placed(&self, inner: &Inner, doc: &DocKey, rect: [f64; 4]) -> Option<[f64; 4]> {
        let mut frame = self.page.target_id().inner().clone();
        let mut places = Vec::new();
        for _ in 0..MAX_DEPTH {
            let (key, around) = inner.doc_of(&frame)?;
            if key == doc {
                return Some(through(places, rect));
            }
            let Some(State::Frame { place, .. }) = &around.state else {
                return None;
            };
            places.push(*place);
            frame = around.child.clone()?;
        }
        None
    }
}

// ---------------------------------------------------------------------------
// The questions of a tab

impl Session {
    pub fn asks(&self) -> &Asks {
        &self.fields.asks
    }

    /// Somebody who can answer is there: the page's fields are asked about.
    pub async fn watch_asks(self: &Arc<Self>, emitter: &Arc<Emitter>) -> Result<(), String> {
        if !self.has_fields() || self.asks().are_on() {
            return Ok(());
        }
        // The fields may be let go of between the two.
        for _ in 0..3 {
            self.watch_fields(emitter).await?;
            if self.fields.ask_on().await? {
                return Ok(());
            }
        }
        Err("the page's fields are not followed".to_string())
    }

    /// Somebody observes the tab's questions. Back once they are followed, or
    /// soon: a page that stands still answers nothing.
    pub async fn asks_observed(self: &Arc<Self>, emitter: &Arc<Emitter>) {
        self.asks().lock().seen = Some(Instant::now());
        self.follow_asks(emitter).await;
    }

    /// For whoever answers: an agent that reads them may be the only one.
    async fn follow_asks(self: &Arc<Self>, emitter: &Arc<Emitter>) {
        self.asks().changed.notify_one();
        let (session, emitter) = (self.clone(), emitter.clone());
        let followed = tokio::spawn(async move {
            if let Err(error) = session.watch_asks(&emitter).await {
                tracing::debug!(session_id = %session.id, %error, "the page's questions are not followed");
            }
        });
        let _ = tokio::time::timeout(Duration::from_millis(500), followed).await;
    }

    /// Called now and then, before `reap_fields`.
    pub async fn reap_asks(self: &Arc<Self>, emitter: &Arc<Emitter>) {
        if !self.has_fields() {
            return;
        }
        match (self.asks_watched(emitter), self.asks().are_on()) {
            (true, false) => self.follow_asks(emitter).await,
            // Frames in the frames of other sites are not told of.
            (true, true) => self.fields.follow_frames(None),
            (false, true) if self.asks().holds() => {}
            (false, true) => {
                // The page hears that nothing was chosen.
                for id in self.asks().of_fields() {
                    let _ = self
                        .give_answer(&id, Answer::with(false), By::Page, None)
                        .await;
                }
                let watch = self.fields.watch.lock().await;
                self.fields.ask_off().await;
                drop(watch);
                // Somebody came on the way, and took them for followed.
                if self.asks_watched(emitter) {
                    self.follow_asks(emitter).await;
                }
            }
            (false, false) => {}
        }
    }

    fn asks_watched(&self, emitter: &Emitter) -> bool {
        let now = Instant::now();
        let observed = emitter.is_observed(EventKind::AskEvent, &self.id);
        let mut inner = self.asks().lock();
        if observed {
            inner.seen = Some(now);
        }
        self.has_fields() && inner.is_watched(now)
    }

    /// `browser::ask::get`.
    pub async fn read_asks(
        self: &Arc<Self>,
        emitter: &Arc<Emitter>,
        for_others: bool,
        by_person: bool,
    ) -> Result<AskEvent, String> {
        if self.has_fields() {
            {
                let mut inner = self.asks().lock();
                let now = Some(Instant::now());
                if for_others {
                    inner.others_looked = now;
                } else {
                    inner.looked = now;
                }
                if by_person {
                    inner.person = now;
                }
            }
            // Not while a question holds the page: nothing in it answers.
            let stands = self.asks().lock().window().is_some();
            if !stands {
                self.watch_asks(emitter).await?;
            }
        }
        Ok(self.ask_event())
    }

    fn ask_event(&self) -> AskEvent {
        let fields = self.fields.lock();
        let inner = self.asks().lock();
        let left = inner.is_left();
        let open = inner.open.iter();
        let asks = open.filter(|open| !open.muted && !(left && matches!(open.of, Of::Dialog)));
        let asks = asks.map(|open| {
            let mut ask = open.ask.clone();
            ask.rect = match (open.of.of_page(), ask.rect) {
                (Some((doc, _)), Some(rect)) => self.fields.placed(&fields, doc, rect),
                _ => None,
            };
            if let Some(rect) = &mut ask.rect {
                rect.iter_mut()
                    .for_each(|side| *side = (*side * 10.0).round() / 10.0);
            }
            ask
        });
        AskEvent {
            session_id: self.id.clone(),
            asks: asks.collect(),
        }
    }

    fn dialog_opened(&self, event: &cdp_page::EventJavascriptDialogOpening) {
        let (kind, message) = said_by(event);
        let (site, secure) = site_of(&event.url, &self.tab.url());
        let now = Instant::now();
        let mut inner = self.asks().lock();
        let page = self.generation();
        if inner.page != page {
            (inner.page, inner.muted) = (page, false);
            inner.lately.clear();
        }
        if kind.can_be_muted() {
            inner.lately.retain(|at| now - *at < OFTEN_IN);
            inner.lately.push_back(now);
            if inner.lately.len() > OFTEN {
                inner.lately.pop_front();
            }
        }
        let often = kind.can_be_muted() && inner.lately.len() >= OFTEN;
        // The browser has one at a time.
        inner.drop_if(|open| matches!(open.of, Of::Dialog));
        let ask = Ask {
            id: new_id(),
            kind,
            site,
            secure,
            by: self.fields.who(),
            rect: None,
            message,
            often,
            label: None,
            secret_value: (kind == AskKind::Prompt)
                .then(|| words(event.default_prompt.as_deref().unwrap_or(""), MAX_MESSAGE)),
            multiple: None,
            options: None,
            r#type: None,
            min: None,
            max: None,
            step: None,
            suggestions: None,
            accept: None,
            folder: None,
            capture: None,
        };
        inner.push(ask, Of::Dialog);
        let muted = inner.muted && kind.can_be_muted();
        if let Some(open) = inner.open.last_mut() {
            open.muted = muted;
        }
        if kind == AskKind::Leave {
            let sent = inner.sent.take();
            let sent = sent.is_some_and(|(of, at)| of == page && at.elapsed() < SENT);
            inner.open.iter_mut().for_each(|open| open.sent |= sent);
        }
        drop(inner);
        self.asks().changed.notify_one();
    }

    /// The browser says so: by an answer, or because the page went.
    fn dialog_closed(self: &Arc<Self>, ok: bool) {
        let mut inner = self.asks().lock();
        if inner.owed > 0 {
            inner.owed -= 1;
            return;
        }
        let Some(id) = inner.window().map(|open| open.ask.id.clone()) else {
            return;
        };
        let closed = inner.close(&id, ok);
        drop(inner);
        self.closed(closed, ok);
    }

    fn closed(self: &Arc<Self>, closed: Option<Open>, ok: bool) {
        if !ok && closed.is_some_and(|open| open.ask.kind == AskKind::Leave) {
            self.asks().lock().stayed = Some(Instant::now());
            self.asks().waiting.notify_waiters();
            let session = self.clone();
            tokio::spawn(async move { session.stay().await });
        }
        self.asks().changed.notify_one();
    }

    /// Whether each question waits, and an answer for those nobody is there
    /// for.
    fn keep_asks(self: &Arc<Self>, emitter: &Emitter) {
        let watched = self.asks_watched(emitter);
        let docs: HashSet<DocKey> = self.fields.lock().docs.keys().cloned().collect();
        let now = Instant::now();
        let mut due = Vec::new();
        {
            let mut inner = self.asks().lock();
            let gone = |open: &Open| {
                open.of
                    .of_page()
                    .is_some_and(|(doc, _)| !docs.contains(doc))
            };
            inner.drop_if(gone);
            let left = inner.is_left();
            for open in &mut inner.open {
                if left && matches!(open.of, Of::Dialog) {
                    open.waits = false;
                    if !open.answering {
                        due.push((open.ask.id.clone(), false));
                    }
                    continue;
                }
                let held = open.is_held();
                open.waits = held || (watched && !open.muted);
                let over = if open.waits {
                    open.alone = None;
                    !held && now - open.since >= waits()
                } else {
                    // In a window on somebody's screen the browser asks them,
                    // and only what an agent brought about is answered here.
                    let theirs = !self.headless && open.ask.by != By::Agent;
                    let alone = now - *open.alone.get_or_insert(now);
                    open.sent || open.muted || !theirs && alone >= ALONE
                };
                if over && !open.answering {
                    let ok = open.sent || open.ask.kind == AskKind::Alert;
                    due.push((open.ask.id.clone(), ok));
                }
            }
        }
        if self.asks().page_waits(None) {
            self.asks().waiting.notify_waiters();
        }
        for (id, ok) in due {
            let session = self.clone();
            tokio::spawn(async move {
                let answer = Answer::with(ok);
                if let Err(error) = session.give_answer(&id, answer, By::Page, None).await {
                    tracing::debug!(session_id = %session.id, %error, "a page's question was not answered");
                }
            });
        }
    }

    /// The tab is sent elsewhere by a call, for as long as this is kept: see
    /// `Open::sent`.
    pub fn sent_on(&self) -> Sent<'_> {
        self.asks().lock().sent = Some((self.generation(), Instant::now()));
        Sent(self.asks())
    }

    /// Before the tab is sent elsewhere. Chromium closes the window that is
    /// open, but one that the page opens next, with the new document already on
    /// its way, can be answered by nobody and holds the tab. So the script that
    /// asks is ended, and what it asks until then is refused. (One without an
    /// end, `for (;;) alert()`, holds the tab still: it can be closed.)
    pub async fn end_asks(&self) {
        let runs = {
            let mut inner = self.asks().lock();
            let kind = inner.window().map(|open| open.ask.kind);
            let lately = inner.closed.is_some_and(|at| at.elapsed() < LETS_GO);
            if kind.is_none() && !lately {
                return;
            }
            inner.leaving = Some(Instant::now() + LETS_GO);
            kind != Some(AskKind::Leave)
        };
        self.asks().changed.notify_one();
        let fields = self.fields.clone();
        let ended = tokio::spawn(async move {
            let after = json!({ "expression": "0" });
            // Answered once no script runs, and what an end finds nothing to
            // end takes instead.
            let after = fields.command(None, "Runtime.evaluate", after);
            if runs {
                let end = fields.command(None, "Runtime.terminateExecution", json!({}));
                let _ = tokio::join!(end, after);
            } else {
                let _ = after.await;
            }
        });
        let mut quiet = Instant::now();
        while quiet.elapsed() < QUIET && self.asks().lock().is_left() {
            tokio::time::sleep(QUIET / 5).await;
            if !ended.is_finished() || self.asks().lock().window().is_some() {
                quiet = Instant::now();
            }
        }
        self.asks().lock().leaving = None;
    }

    /// `browser::ask::answer`: false when nothing waits for it any more.
    pub(crate) async fn answer_ask(
        self: &Arc<Self>,
        id: &str,
        answer: Answer,
        allowed: &(dyn Fn() -> bool + Sync),
        by: By,
    ) -> Result<bool, String> {
        if answer.ok != Some(false) {
            self.end_denied(id).await?;
        }
        self.give_answer(id, answer, by, Some(allowed)).await
    }

    /// The rules may be others than when files were asked for: then the page
    /// hears that nothing was chosen, and whoever chose them why.
    async fn end_denied(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let owners = {
            let inner = self.asks().lock();
            let open = inner.open.iter().find(|open| open.ask.id == id);
            match open.map(|open| &open.of) {
                Some(Of::Files { owners, .. }) => owners.clone(),
                _ => return Ok(()),
            }
        };
        let Some(why) = self.fields.denies_files(&owners) else {
            return Ok(());
        };
        let _ = self
            .give_answer(id, Answer::with(false), By::Page, None)
            .await;
        let mut inner = self.asks().lock();
        if let Some(logged) = inner.log.iter_mut().find(|logged| logged.id == id) {
            logged.denied = Some(why.clone());
        }
        Err(why)
    }

    /// A caller's permission can change while files are arriving.
    /// `by`: `Page` when the worker answers for nobody.
    async fn give_answer(
        self: &Arc<Self>,
        id: &str,
        answer: Answer,
        by: By,
        allowed: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<bool, String> {
        if allowed.is_some_and(|check| !check()) {
            return Ok(false);
        }
        /// What an answer needs once the lock is gone.
        enum To {
            Dialog(AskKind),
            Page(DocKey, u64),
            Files(DocKey, u64, i64, bool, Arc<tokio::sync::Mutex<Came>>),
        }
        let (to, kind) = {
            let mut inner = self.asks().lock();
            let is = |open: &&mut Open| open.ask.id == id && !open.answering;
            let Some(open) = inner.open.iter_mut().find(is) else {
                return Ok(false);
            };
            let kind = open.ask.kind;
            if answer.holding == Some(true) {
                if kind != AskKind::File {
                    return Err("only a question for files can be held".to_string());
                }
                open.held = Some(Instant::now());
                return Ok(true);
            }
            answer.fits(kind, open.ask.multiple == Some(true))?;
            open.answering = true;
            let to = match &open.of {
                Of::Dialog => To::Dialog(kind),
                Of::Page { doc, n } => To::Page(doc.clone(), *n),
                Of::Files {
                    doc, n, node, came, ..
                } => {
                    let folder = open.ask.folder == Some(true);
                    To::Files(doc.clone(), *n, *node, folder, came.clone())
                }
            };
            // Before the page has it: the question may be gone the moment after.
            if by == By::Person {
                inner.answered.push_back((id.to_string(), false));
                if inner.answered.len() > MAX_ANSWERED {
                    inner.answered.pop_front();
                }
            }
            if answer.again == Some(false) && kind.can_be_muted() {
                (inner.page, inner.muted) = (self.generation(), true);
            }
            (to, kind)
        };
        let ok = answer.ok == Some(true);
        let options = answer.picked.as_ref().filter(|_| ok).map(Vec::len);
        let mut files = None;
        let done = match to {
            To::Dialog(kind) => {
                let mut params = json!({ "accept": ok });
                if kind == AskKind::Prompt && ok {
                    params["promptText"] = json!(answer.value.unwrap_or_default());
                }
                let closed = self
                    .fields
                    .command(None, "Page.handleJavaScriptDialog", params)
                    .await;
                Ok(closed.is_ok())
            }
            To::Page(doc, n) => {
                let said =
                    json!({ "n": n, "ok": ok, "picked": answer.picked, "value": answer.value });
                match self.fields.answer_in(&doc, said).await.as_deref() {
                    Ok("bad") => Err("no value of this kind".to_string()),
                    Ok(said) => Ok(said == "done"),
                    Err(_) => Ok(false),
                }
            }
            To::Files(doc, n, node, folder, came) => {
                let permission = || allowed.is_none_or(|check| check()).then_some(ok);
                let given = self
                    .give_files(&doc, n, node, folder, came, permission)
                    .await;
                given.map(|(done, given)| {
                    files = ok.then_some(given);
                    done
                })
            }
        };
        let mut inner = self.asks().lock();
        match done {
            Ok(true) => {
                let mut answered = inner.answered.iter_mut();
                if let Some((_, has_it)) = answered.find(|(answered, _)| answered == id) {
                    *has_it = true;
                }
            }
            _ => inner.answered.retain(|(answered, _)| answered != id),
        }
        let closed = match &done {
            // Asked on.
            Err(_) => {
                let open = inner.open.iter_mut().find(|open| open.ask.id == id);
                open.into_iter().for_each(|open| open.answering = false);
                None
            }
            Ok(was_there) => {
                let closed = inner.close(id, ok);
                let is_window = |open: &Open| matches!(open.of, Of::Dialog);
                if *was_there && closed.as_ref().is_some_and(is_window) {
                    inner.owed += 1;
                }
                closed
            }
        };
        drop(inner);
        self.closed(closed, ok);
        if by != By::Page && done == Ok(true) {
            // Never what was chosen or written, nor the page's words.
            tracing::info!(session_id = %self.id, ?kind, ok, options, files, "a page's question was answered");
        } else {
            tracing::debug!(session_id = %self.id, ?kind, ok, "a page's question is over");
        }
        done
    }

    async fn give_files(
        &self,
        doc: &DocKey,
        n: u64,
        node: i64,
        folder: bool,
        came: Arc<tokio::sync::Mutex<Came>>,
        permission: impl Fn() -> Option<bool>,
    ) -> Result<(bool, usize), String> {
        let mut came = came.lock_owned().await;
        let ok = permission().ok_or("the profile is closed to agents")?;
        let (paths, mut came) = match ok {
            false => (Vec::new(), came),
            true => tokio::task::spawn_blocking(move || {
                let paths = came.settle(folder);
                paths.map(|paths| (paths, came))
            })
            .await
            .map_err(|_| "the files could not be kept")??,
        };
        let mut done = true;
        if permission().is_none() {
            if ok {
                came.clear();
            }
            return Err("the profile is closed to agents".to_string());
        }
        if !paths.is_empty() {
            let give = json!({ "files": paths, "backendNodeId": node });
            let given = self
                .fields
                .command(doc.0.as_deref(), "DOM.setFileInputFiles", give)
                .await;
            done = given.is_ok();
        }
        // The page hears that nothing was chosen, as from the browser.
        let given = done && !paths.is_empty();
        let files = if given { came.files.len() } else { 0 };
        let said = self.fields.answer_in(doc, json!({ "n": n, "ok": given }));
        let said = said.await;
        if !given {
            came.clear();
            done = done && said.is_ok_and(|said| said == "done");
        }
        Ok((done, files))
    }

    /// `browser::ask::file`: false when nothing waits for it any more.
    pub(crate) async fn ask_file(
        self: &Arc<Self>,
        id: &str,
        piece: Piece,
        allowed: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, String> {
        let data = {
            let data = STANDARD.decode(&piece.data);
            data.map_err(|_| "the piece is not base64")?
        };
        piece.fits(data.len())?;
        self.end_denied(id).await?;
        let (came, folder) = {
            let mut inner = self.asks().lock();
            let is = |open: &&mut Open| open.ask.id == id && !open.answering;
            let Some(open) = inner.open.iter_mut().find(is) else {
                return Ok(false);
            };
            let Of::Files { came, .. } = &open.of else {
                return Err("this question takes no files".to_string());
            };
            let several = open.ask.multiple == Some(true);
            if piece.n as usize >= if several { MAX_FILES } else { 1 } {
                return Err(match several {
                    true => format!("at most {MAX_FILES} files"),
                    false => "this field takes one file".to_string(),
                });
            }
            open.held = Some(Instant::now());
            (came.clone(), open.ask.folder == Some(true))
        };
        self.touch();
        let name = match folder {
            true => path_in_folder(&piece.name)?,
            false => PathBuf::from(file_name(&piece.name)),
        };
        let mut came = came.lock_owned().await;
        // It may be over since: then its files are gone, and this one with them.
        let stands = |open: &Open| open.ask.id == id && !open.answering;
        if !allowed() || !self.asks().lock().open.iter().any(stands) {
            return Ok(false);
        }
        let dir = match &came.dir {
            Some(dir) => dir.clone(),
            None => {
                let dir = self.create_upload_dir()?;
                came.dir = Some(dir.clone());
                let mut inner = self.asks().lock();
                if let Some(open) = inner.open.iter_mut().find(|open| open.ask.id == id) {
                    open.folder = Some(dir.clone());
                }
                dir
            }
        };
        tokio::task::spawn_blocking(move || came.take(&dir, &piece, name, &data))
            .await
            .map_err(|_| "the file could not be kept")??;
        Ok(true)
    }
}

/// Follow what a page asks from its first document on. `counted` hears that its
/// questions are others, or more or fewer of them wait.
pub async fn follow(
    session: &Arc<Session>,
    emitter: &Arc<Emitter>,
    counted: Arc<Notify>,
) -> Result<Vec<tokio::task::JoinHandle<()>>, chromiumoxide::error::CdpError> {
    let page = &session.fields.page;
    let mut opening = page
        .event_listener::<cdp_page::EventJavascriptDialogOpening>()
        .await?;
    let mut closed = page
        .event_listener::<cdp_page::EventJavascriptDialogClosed>()
        .await?;
    let weak = Arc::downgrade(session);
    let dialogs = tokio::spawn(async move {
        loop {
            tokio::select! {
                // The end of one before the next one's beginning.
                biased;
                Some(event) = closed.next() => {
                    let Some(session) = weak.upgrade() else { return };
                    session.dialog_closed(event.result);
                }
                Some(event) = opening.next() => {
                    let Some(session) = weak.upgrade() else { return };
                    session.dialog_opened(&event);
                }
                else => return,
            }
        }
    });
    let (weak, emitter, fields) = (
        Arc::downgrade(session),
        emitter.clone(),
        session.fields.clone(),
    );
    let keep = tokio::spawn(async move {
        let mut told = ToldLast::default();
        let mut held = false;
        if let Some(session) = weak.upgrade()
            && emitter.is_observed(EventKind::AskEvent, &session.id)
        {
            session.asks_observed(&emitter).await;
        }
        loop {
            let changed = fields.asks.changed.notified();
            let open = !fields.asks.lock().open.is_empty();
            match open {
                true => drop(tokio::time::timeout(TICK, changed).await),
                false => changed.await,
            }
            let Some(session) = weak.upgrade() else {
                return;
            };
            session.keep_asks(&emitter);
            let pending = session.asks().pending();
            if held != pending || !open {
                session.questions_changed();
                held = pending;
            }
            let event = session.ask_event();
            let news = told.news(&event.asks, session.asks().count());
            if news.is_any {
                counted.notify_one();
            }
            if news.are_others {
                emitter.emit(EventKind::AskEvent, &session.id, &event).await;
            }
            // A page can change them as fast as it likes.
            if news.is_any {
                tokio::time::sleep(EVERY).await;
            }
        }
    });
    Ok(vec![dialogs, keep])
}

/// The questions of a page as they were told last.
#[derive(Default)]
struct ToldLast {
    asks: Vec<Ask>,
    count: u32,
}

struct News {
    are_others: bool,
    /// Also when as many wait as before: with none between two of them, something
    /// else of the tab's may have been told, and that none waits with it.
    is_any: bool,
}

impl ToldLast {
    fn news(&mut self, asks: &[Ask], count: u32) -> News {
        let are_others = self.asks != asks;
        let is_any = are_others || self.count != count;
        if are_others {
            self.asks = asks.to_vec();
        }
        self.count = count;
        News { are_others, is_any }
    }
}

/// Folders of files for pages that a worker which ended without closing its
/// tabs left behind. Looked for before this one has a tab: from then on, a
/// folder with its number may be its own.
pub fn left_folders(temp: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return Vec::new();
    };
    let is_left = |entry: &std::fs::DirEntry| {
        let name = entry.file_name();
        let owner = name
            .to_str()
            .and_then(|name| name.strip_prefix("iii-browser-upload-"))
            .and_then(|rest| rest.split('-').next())
            .and_then(|pid| pid.parse::<u32>().ok());
        // In a container every worker may have the same number.
        let ended = |pid| pid == std::process::id() || !crate::session::is_running(pid);
        owner.is_some_and(ended)
    };
    let left = entries.flatten().filter(is_left);
    left.map(|entry| entry.path()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(asks: &Asks, id: &str, kind: &str) {
        let ask = serde_json::json!({ "id": id, "kind": kind, "site": "a.test", "by": "page" });
        let mut inner = asks.lock();
        inner.push(serde_json::from_value(ask).unwrap(), Of::Dialog);
        inner.open.last_mut().unwrap().waits = true;
    }

    #[test]
    fn what_a_person_who_watches_is_asked_is_theirs_to_answer() {
        let asks = Asks::default();
        asked(&asks, "a1", "list");
        asked(&asks, "a2", "confirm");
        assert!(asks.theirs(None).is_none(), "nobody watches");
        asks.lock().looked = Some(Instant::now());
        assert!(asks.theirs(None).is_none(), "an agent looks");
        asks.lock().person = Some(Instant::now());
        assert!(asks.theirs(None).is_some() && asks.theirs(Some("a2")).is_some());
        assert!(asks.theirs(Some("a1")).is_none(), "an agent chooses, too");
        assert_eq!(asks.count(), 2);
    }

    // Prevents: a list of the tabs says that nothing waits on one whose next
    // question came as fast as the one before it went.
    #[test]
    fn another_question_is_news_when_as_many_wait() {
        let asks = Asks::default();
        let mut told = ToldLast::default();
        let mut news = |asks: &Asks| {
            let open: Vec<Ask> = asks.lock().open.iter().map(|o| o.ask.clone()).collect();
            let news = told.news(&open, asks.count());
            (news.are_others, news.is_any)
        };
        assert_eq!(news(&asks), (false, false));
        asked(&asks, "a1", "confirm");
        assert_eq!(news(&asks), (true, true));
        assert_eq!(news(&asks), (false, false));
        asks.lock().close("a1", true);
        asked(&asks, "a2", "confirm");
        assert_eq!(news(&asks), (true, true));
        // Nobody watches any more.
        asks.lock().open[0].waits = false;
        assert_eq!(news(&asks), (false, true));
    }

    #[tokio::test]
    async fn whoever_waits_for_an_answer_hears_how_it_went() {
        type Goes = fn(&mut Asking);
        let ways: [(Goes, Went); 5] = [
            (
                |inner| {
                    inner.answered.push_back(("a1".to_string(), true));
                    inner.close("a1", true);
                },
                Went::Answered,
            ),
            // And the next question of the page before anybody looked.
            (
                |inner| {
                    let both = ["a1", "a2"].map(|id| (id.to_string(), true));
                    inner.answered.extend(both);
                    inner.close("a1", true);
                },
                Went::Answered,
            ),
            // The answer did not fit, and they are gone.
            (
                |inner| {
                    inner.answered.clear();
                    inner.person = None;
                },
                Went::Alone,
            ),
            (|inner| drop(inner.close("a1", false)), Went::Gone),
            (|inner| inner.person = None, Went::Alone),
        ];
        for (goes, went) in ways {
            let asks = Asks::default();
            asked(&asks, "a1", "confirm");
            {
                let mut inner = asks.lock();
                inner.person = Some(Instant::now());
                // Of another question, earlier.
                inner.answered.push_back(("a0".to_string(), true));
            }
            let (how, ()) = tokio::join!(asks.until_answered(), async {
                tokio::time::sleep(TICK / 2).await;
                goes(&mut asks.lock());
            });
            assert_eq!(how, went);
        }
    }

    // Prevents: a person who answers as the page goes counts as having answered,
    // though the page never had it.
    #[tokio::test]
    async fn an_answer_counts_once_the_page_has_it() {
        for has_it in [true, false] {
            let asks = Asks::default();
            asked(&asks, "a1", "confirm");
            asks.lock().person = Some(Instant::now());
            let (how, ()) = tokio::join!(asks.until_answered(), async {
                tokio::time::sleep(TICK / 2).await;
                {
                    let mut inner = asks.lock();
                    inner.answered.push_back(("a1".to_string(), false));
                    inner.close("a1", false);
                }
                tokio::time::sleep(TICK * 3).await;
                let mut inner = asks.lock();
                match has_it {
                    true => inner.answered[0].1 = true,
                    false => inner.answered.clear(),
                }
            });
            let went = if has_it { Went::Answered } else { Went::Gone };
            assert_eq!(how, went);
        }
    }

    #[test]
    fn a_file_keeps_its_name_and_nothing_of_a_path() {
        for (came, name) in [
            ("photo 1.jpg", "photo 1.jpg"),
            ("../../etc/passwd", ".._.._etc_passwd"),
            ("C:\\a\\b.txt", "C__a_b.txt"),
            ("..", "file"),
            (" ", "file"),
            ("a\0b\n.txt", "a_b_.txt"),
            (".env", ".env"),
        ] {
            assert_eq!(file_name(came), name);
        }
        let long = file_name(&format!("{}.jpeg", "ã".repeat(300)));
        assert!(
            long.len() <= 255 && long.ends_with("ã.jpeg"),
            "{}",
            long.len()
        );
        assert!(file_name(&"x".repeat(999)).len() <= 255);
    }

    #[test]
    fn a_file_of_a_folder_stays_in_it() {
        let path = path_in_folder("photos/2026/a?.jpg").unwrap();
        assert_eq!(path, Path::new("photos/2026/a_.jpg"));
        for path in [
            "",
            "/etc/a",
            "a/../../b",
            "a//b",
            "./a",
            "a/",
            "a\\..\\b",
            "C:/a",
        ] {
            assert!(path_in_folder(path).is_err(), "{path}");
        }
        assert!(path_in_folder(&"a/".repeat(MAX_FOLDERS)).is_err());
    }

    #[test]
    fn the_pieces_of_a_file_make_it_once() {
        let owner = format!("{:?}", std::thread::current().id()).replace(['(', ')'], "-");
        let dir = std::env::temp_dir().join(format!("ask-{}-{owner}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut came = Came {
            dir: Some(dir.clone()),
            files: BTreeMap::new(),
        };
        let take = |came: &mut Came, n: u32, size: u64, at: u64, data: &str| {
            let piece = Piece {
                n,
                name: String::new(),
                mime: None,
                size,
                at,
                data: String::new(),
            };
            let name = PathBuf::from(format!("in/{n}.txt"));
            let taken = came.take(&dir, &piece, name, data.as_bytes());
            taken.map(|()| came.files[&n].got)
        };
        assert!(
            take(&mut came, 0, 9, 3, "def").is_err(),
            "it has no beginning"
        );
        assert_eq!(take(&mut came, 0, 9, 0, "xyz"), Ok(3));
        // The person took another file.
        assert_eq!(take(&mut came, 0, 6, 0, "abc"), Ok(3));
        assert!(take(&mut came, 0, 9, 3, "def").is_err(), "its size changed");
        assert!(
            take(&mut came, 0, 6, 4, "ef")
                .unwrap_err()
                .ends_with("at 3")
        );
        assert_eq!(take(&mut came, 0, 6, 3, "def"), Ok(6));
        assert_eq!(take(&mut came, 0, 6, 3, "def"), Ok(6));
        assert_eq!(take(&mut came, 1, 0, 0, ""), Ok(0));
        assert!(take(&mut came, 2, MAX_BYTES, 0, "a").is_err());
        assert_eq!(take(&mut came, 2, 2, 0, "a"), Ok(1));
        assert!(came.settle(true).unwrap_err().contains("file 2"));
        came.files.remove(&2);
        assert_eq!(came.settle(true).unwrap(), [dir.join("folder/in")]);
        let whole = std::fs::read(dir.join("folder/in/0.txt")).unwrap();
        assert_eq!(whole, b"abcdef");
        came.clear();
        assert!(!dir.exists());

        // One stopped halfway, and the person chose again: fewer.
        std::fs::create_dir_all(&dir).unwrap();
        came.dir = Some(dir.clone());
        assert_eq!(take(&mut came, 0, 1, 0, "a"), Ok(1));
        assert_eq!(take(&mut came, 1, MAX_BYTES - 1, 0, "b"), Ok(1));
        assert_eq!(take(&mut came, 0, 2, 0, "c"), Ok(1));
        assert_eq!(take(&mut came, 0, 2, 1, "d"), Ok(2));
        assert!(!dir.join("1.part").exists());
        assert_eq!(came.settle(false).unwrap().len(), 1);
        came.clear();
        assert!(!dir.exists());
    }

    #[test]
    fn no_file_of_a_folder_takes_the_place_of_another() {
        let dir = std::env::temp_dir().join(format!("ask-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut came = Came {
            dir: Some(dir.clone()),
            files: BTreeMap::new(),
        };
        // `a_` is a file, and a folder to others.
        let names = [
            "in/a?.txt",
            "in/a*.txt",
            "in/a_.txt",
            "in/b",
            "in/b/c",
            "in/b/d",
        ];
        for (n, name) in (0..).zip(names) {
            let piece = Piece {
                n,
                name: String::new(),
                mime: None,
                size: 1,
                at: 0,
                data: String::new(),
            };
            let name = path_in_folder(name).unwrap();
            came.take(&dir, &piece, name, n.to_string().as_bytes())
                .unwrap();
        }
        // One that cannot be moved leaves the others where they were.
        std::fs::rename(dir.join("5.part"), dir.join("away")).unwrap();
        assert!(came.settle(true).is_err());
        std::fs::rename(dir.join("away"), dir.join("5.part")).unwrap();
        assert_eq!(came.settle(true).unwrap(), [dir.join("folder/in")]);
        let kept = [
            "in/a_.txt",
            "in/a_ (1).txt",
            "in/a_ (2).txt",
            "in/b",
            "in/b (1)/c",
            "in/b (1)/d",
        ];
        for (n, name) in kept.iter().enumerate() {
            let is = std::fs::read_to_string(dir.join("folder").join(name));
            assert_eq!(is.unwrap(), n.to_string(), "{name}");
        }
        came.clear();
    }

    #[test]
    fn a_document_without_an_address_is_under_the_rules_around_it() {
        let owners = |origins: &[&str]| owners(origins.iter().map(ToString::to_string).collect());
        let (shop, pay) = ("https://shop.example", "https://pay.example");
        assert_eq!(owners(&[pay, "about:srcdoc", shop]), [pay]);
        assert_eq!(
            owners(&["null", "https://pay.example/a", shop]),
            ["https://pay.example/a"]
        );
        let blob = "blob:https://pay.example/1";
        assert_eq!(owners(&["null", blob, shop]), [blob]);
        assert_eq!(
            owners(&["null", "about:srcdoc", "null", shop]),
            ["null", shop]
        );
        assert_eq!(owners(&["null", "data:text/html,a"]), [""; 0]);
        assert_eq!(owners(&[]), [""; 0]);
    }

    #[test]
    fn only_what_an_ended_worker_left_is_swept() {
        let temp = std::env::temp_dir().join(format!("ask-sweep-{}", std::process::id()));
        let own = std::process::id();
        let folder = |of: &str| temp.join(format!("iii-browser-upload-{of}-b1-1"));
        for of in ["4294967294", &own.to_string(), "1"] {
            std::fs::create_dir_all(folder(of)).unwrap();
        }
        std::fs::create_dir_all(temp.join("else")).unwrap();
        let mut left = left_folders(&temp);
        left.sort();
        let mut want = [folder(&own.to_string()), folder("4294967294")];
        want.sort();
        assert_eq!(left, want);
        std::fs::remove_dir_all(&temp).unwrap();
        assert!(left_folders(&temp).is_empty());
    }

    #[test]
    fn a_question_says_who_asks() {
        let page = "https://shop.example:8443/cart";
        let shop = ("shop.example:8443".to_string(), true);
        assert_eq!(site_of(page, ""), shop);
        assert_eq!(site_of("about:srcdoc", page), shop);
        assert_eq!(
            site_of("blob:http://a.example/1", page),
            ("a.example".into(), false)
        );
        assert_eq!(site_of("data:text/html,x", page), (String::new(), false));
        assert_eq!(words("a\u{202e}b\r\nc\u{7}", 9), "ab\nc");
        assert_eq!(words("ãéî", 2), "ãé");
    }

    #[test]
    fn an_answer_has_what_its_question_takes() {
        let says = |answer: Value| serde_json::from_value::<Answer>(answer).unwrap();
        let fits = |kind, answer| says(answer).fits(kind, false).is_ok();
        assert!(fits(AskKind::Confirm, json!({ "ok": true })));
        assert!(!fits(AskKind::Confirm, json!({})));
        assert!(fits(AskKind::List, json!({ "ok": false })));
        assert!(!fits(AskKind::List, json!({ "ok": true })));
        assert!(!fits(AskKind::List, json!({ "ok": true, "picked": [] })));
        assert!(!fits(
            AskKind::List,
            json!({ "ok": true, "picked": [1, 2] })
        ));
        assert!(fits(AskKind::List, json!({ "ok": true, "picked": [1] })));
        assert!(!fits(AskKind::Date, json!({ "ok": true })));
        assert!(!fits(AskKind::Prompt, json!({ "ok": true })));
        assert!(fits(AskKind::Prompt, json!({ "ok": false })));
        assert!(fits(AskKind::Prompt, json!({ "ok": true, "value": "" })));
        assert!(fits(AskKind::Date, json!({ "ok": true, "value": "" })));
        let several = says(json!({ "ok": true, "picked": [] }));
        assert!(several.fits(AskKind::List, true).is_ok());
    }

    #[test]
    fn what_was_asked_is_told_until_it_is_answered() {
        let asks = Asks::default();
        let ask: Ask = serde_json::from_value(
            json!({ "id": "a1", "kind": "confirm", "site": "a.example", "by": "agent", "message": "Sure?" }),
        )
        .unwrap();
        asks.lock().push(ask, Of::Dialog);
        for _ in 0..2 {
            let told = asks.asked();
            assert_eq!(told[0].id.as_deref(), Some("a1"));
            assert_eq!(told[0].answered, None);
        }
        // However long ago it was asked, nor does it make room for others.
        if let Some(before) = Instant::now().checked_sub(ASKED_FOR * 2) {
            asks.lock().log[0].at = before;
        }
        for i in 0..2 * MAX_ASKED {
            let mut inner = asks.lock();
            let other = Ask {
                id: format!("b{i}"),
                ..inner.open[0].ask.clone()
            };
            inner.push(other, Of::Dialog);
            inner.close(&format!("b{i}"), true);
        }
        let told = asks.asked();
        assert_eq!(told.len(), MAX_ASKED);
        assert_eq!(told[0].id.as_deref(), Some("a1"));
        assert!(asks.lock().close("a1", true).is_some());
        assert!(asks.lock().close("a1", false).is_none());
        let told = asks.asked();
        assert_eq!(
            (told[0].id.as_ref(), told[0].answered.as_ref()),
            (None, Some(&Answered { ok: true }))
        );
        assert_eq!(asks.asked(), []);
    }
}
