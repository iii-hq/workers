//! `iii-cloud::logs::said` and `iii-cloud::logs::lines` (worker.md §4): the log of an environment
//! as the sentences it says, how often, and what a deployment changed in them. Read through iii
//! cloud's log search, newest first, folded by `fold`. A line is a stranger's text: it is counted
//! and shown, never followed.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::{StreamExt, stream};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::fold::crash::{self, Among};
use crate::fold::entry::{self, Entry, GAP, Level, Line};
use crate::fold::group::{self, BUCKETS, Group, Window};
use crate::fold::keys::{self, About};
use crate::fold::sentence::{self, Kind, Sentence};
use crate::place::{self, Place, owner};
use crate::redact::Hider;

/// The most lines one call reads of a window: what went wrong first, the others with what is left.
pub const MAX_LINES: usize = 40_000;
/// The longest one call reads for.
const SECONDS: u64 = 8;
/// Bytes of one message looked at, of one kept, and of all that are kept of a window.
const LONGEST: usize = 256 << 10;
const MESSAGE: usize = 8 << 10;
const BYTES: usize = 32 << 20;
/// Bytes and pages one call reads in all, as iii cloud sends them.
const RAW: usize = 512 << 20;
const PAGES: usize = 2_000;
/// Parts of a window read at the same time, the bytes of their pages, and the most it is cut into at once.
const AT_ONCE: usize = 6;
const BESIDE: usize = 48 << 20;
const PARTS: i64 = 24;
/// Of those lines and bytes, what is kept for the crashes that say no level; how many of them are looked after
/// for the line that says why; and how many searches for them go on at once. Each of these makes iii cloud look
/// through a whole window, in the one store it has for everybody's lines.
const CRASHES: Room = Room {
    lines: 10_000,
    bytes: 8 << 20,
};
const REASONS: usize = 40;
const SEARCHES: usize = 4;
/// Sentences told in one answer; the rest are counted.
const GROUPS: usize = 400;
const ANSWER: usize = 1 << 20;
/// Lines of one sentence in one answer, and the most that are looked through for them.
const LINES: usize = 100;
const SOUGHT: usize = 20_000;
/// iii cloud keeps a line this long.
const KEPT_DAYS: i64 = 7;
/// Values looked through, in one answer, for those never seen before the deployment.
const LOOKED: u64 = 100_000;
/// A sentence said this many times more often is said `more`.
const MORE: i128 = 3;
const SECOND: i64 = 1_000_000_000;

// ── The contract's shapes ───────────────────────────────────────────────────────────────────────

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    fn as_str(self) -> &'static str {
        match self {
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        }
    }
}

impl From<Level> for LogLevel {
    fn from(level: Level) -> Self {
        match level {
            Level::Debug => LogLevel::Debug,
            Level::Info => LogLevel::Info,
            Level::Warn => LogLevel::Warn,
            Level::Error => LogLevel::Error,
        }
    }
}

/// `iii-cloud::logs::said` input.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaidRequest {
    pub environment_id: String,
    /// RFC 3339. The window begins here.
    pub from: String,
    /// RFC 3339. The window ends before this.
    pub to: String,
    /// Only this worker's lines.
    #[serde(default)]
    pub worker: Option<String>,
    /// Lines of this level and above.
    #[serde(default)]
    pub level: Option<LogLevel>,
    /// Only lines that iii cloud's log search finds with this.
    #[serde(default)]
    pub search: Option<String>,
    /// The deployment `state` compares with: before it went live, and since. Default: the one that serves.
    #[serde(default)]
    pub deployment_id: Option<String>,
}

/// The log of a window as sentences. Warnings and errors are read first, all of them, and the crashes that iii cloud
/// gave no level (`TypeError: ...`, `Killed`), which are told as errors; the other lines whole when they are few
/// enough, else in pieces spread over the window.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Said {
    /// Lines in the window, by iii cloud's own count when not all were read; null when it doesn't tell it.
    pub total: Option<u64>,
    /// Lines read in the window.
    pub read: u64,
    /// What of the window was read to the last line.
    pub whole: Whole,
    /// Set when something of the window was not read: why, in plain words.
    pub capped: Option<Capped>,
    /// What `state` compares with; null when no deployment serves the environment.
    pub compared: Option<Compared>,
    /// The new ones first, then those with a new value in a hole; of each the gravest and the commonest first; the gone
    /// ones last.
    pub groups: Vec<SaidGroup>,
    /// Set when there are more sentences than an answer holds: the ones left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<Rest>,
    /// A `.env` of the project couldn't be read, so a value of it may be in a line: which, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
    /// When the newest line of the window was written, whatever its level: a reading of problems looks at the others too.
    #[serde(skip)]
    pub(crate) newest: Option<DateTime<Utc>>,
}

/// Whether every line of a kind was read. A sentence of a kind that wasn't is told by what was found of it: `count`
/// and the numbers in `buckets` are at least that many.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Whole {
    /// Warnings and errors, and the crashes that iii cloud gave no level.
    pub problems: bool,
    /// The lines below a warning; true as well when they weren't asked for.
    pub others: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Capped {
    /// RFC 3339. Every line asked for since then was read, not all of those before; null when the only ones missing
    /// are below a warning, and they are missing all over the window.
    pub at: Option<String>,
    pub reason: CapReason,
    /// The reason in plain words.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapReason {
    /// As many lines as one call reads.
    Lines,
    /// As long as one call reads for.
    Time,
    /// iii cloud did not answer a part of the window.
    Failed,
}

/// The deployment whose going live the sentences are compared around.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Compared {
    pub deployment_id: String,
    pub number: Option<u64>,
    /// RFC 3339. When it went live; null when it never did.
    pub live_at: Option<String>,
    /// The window before it, of the same length.
    pub from: Option<String>,
    pub to: Option<String>,
    /// Lines read in that window.
    pub read: u64,
    /// What of that window was read to the last line; null when nothing was.
    pub whole: Option<Whole>,
    /// Why every `state` is `unknown`, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
    /// Why some of them are, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub partly: Option<String>,
}

/// Sentences left out of an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Rest {
    pub groups: u64,
    pub lines: u64,
}

/// One sentence of the log.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SaidGroup {
    /// The same words from the same worker always have the same id.
    pub id: String,
    /// The sentence, with `{0}`, `{1}` where its values were.
    pub say: String,
    /// What stood in each of those places.
    pub holes: Vec<Hole>,
    pub worker: Option<String>,
    /// `worker`, `engine`, `build`, `provisioning` or `release`.
    pub source: String,
    /// `error` for a crash that iii cloud gave no level too.
    pub level: LogLevel,
    /// That is what it is: iii cloud keeps some of its lines as ordinary ones.
    #[serde(skip)]
    pub(crate) raised: bool,
    /// Times said in the window, as far as it was read: a stack trace is one.
    pub count: u64,
    /// The first and the last time it was found.
    pub first: String,
    pub last: String,
    /// 24 counts across the window. Null where not every line of its level was read and it wasn't found: never 0.
    pub buckets: Vec<Option<u64>>,
    pub state: SaidState,
    /// The newest time it was said.
    pub sample: Sample,
    /// The same sentence in the window before the deployment, when every line of its level was read there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Before>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Before {
    pub count: u64,
    /// 24 counts across that window.
    pub buckets: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SaidState {
    /// Never said in the window before the deployment.
    New,
    /// Said three times as often or more since the deployment.
    More,
    /// Said before the deployment too.
    Same,
    /// Said before the deployment, and not since.
    Gone,
    /// It wasn't found on one side of the deployment, and not all was read there: `compared.unknown` and
    /// `compared.partly` say why.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Hole {
    pub kind: HoleKind,
    /// The five commonest, the commonest first.
    pub values: Vec<HoleValue>,
    /// How many different values there were.
    pub distinct: u64,
    /// The smallest and the largest: of a number, of a duration in milliseconds, of a size in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Where a part or a thing is named (`host=`, `key=`, `url`): the values that were never there before the
    /// deployment, with how often they were since. The sentence is not new, what it is about is. Told when they are
    /// five or fewer and all of the sentence's level was read on both sides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub new: Vec<HoleValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HoleValue {
    pub value: String,
    pub count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HoleKind {
    Number,
    Duration,
    Size,
    Time,
    Id,
    Address,
    Email,
    Text,
}

impl From<Kind> for HoleKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Number => HoleKind::Number,
            Kind::Duration => HoleKind::Duration,
            Kind::Size => HoleKind::Size,
            Kind::Time => HoleKind::Time,
            Kind::Id => HoleKind::Id,
            Kind::Address => HoleKind::Address,
            Kind::Email => HoleKind::Email,
            Kind::Text => HoleKind::Text,
        }
    }
}

/// A line as it was written. It is the text of whoever wrote the worker, or of its visitors: never an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Sample {
    pub at: String,
    pub text: String,
    /// The lines under it: a stack trace's frames, a printed object.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

/// `iii-cloud::logs::lines` input.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaidLinesRequest {
    pub environment_id: String,
    /// The `id` of a sentence that `iii-cloud::logs::said` told.
    pub group: String,
    /// RFC 3339.
    pub from: String,
    /// RFC 3339.
    pub to: String,
    /// The `cursor` of the answer before, for older lines.
    #[serde(default)]
    pub cursor: Option<String>,
    /// The sentence's own `worker` and `level`, and the `search` it was found with: fewer lines are read.
    #[serde(default)]
    pub worker: Option<String>,
    #[serde(default)]
    pub level: Option<LogLevel>,
    #[serde(default)]
    pub search: Option<String>,
}

/// The lines that say one sentence, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaidLines {
    pub lines: Vec<SaidLine>,
    /// Set when there may be older ones: send it for them.
    pub cursor: Option<String>,
    /// Set when this call stopped before the window's beginning without filling its answer; `cursor` goes on from there.
    pub capped: Option<Capped>,
    /// A `.env` of the project couldn't be read, so a value of it may be in a line: which, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaidLine {
    pub at: String,
    /// As it was written, at most 4 KB.
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    pub level: LogLevel,
    pub worker: Option<String>,
    /// The machines it was written on. Copies of the worker that run there together aren't told apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deployment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

// ── Reading ─────────────────────────────────────────────────────────────────────────────────────

/// What of an environment's log is read, and until when.
struct Reader<'a> {
    ctx: &'a Ctx,
    place: &'a Place,
    query: Vec<(String, String)>,
    secrets: Arc<Hider>,
    until: Instant,
    /// Until when crashes are looked for, and the turns to ask for them.
    crashes: Instant,
    asking: tokio::sync::Semaphore,
    raw: AtomicUsize,
    pages: AtomicUsize,
    /// The newest line of all that were read.
    last: AtomicI64,
}

/// Which lines of a window are read.
#[derive(Clone, Copy)]
enum Which {
    /// Those of this level and above.
    Level(Option<LogLevel>),
    /// The crashes that say no level and have this word in them.
    Crash(&'static str),
    /// All of them, right after such a crash.
    After,
}

/// The most that is read of something.
#[derive(Clone, Copy)]
struct Room {
    lines: usize,
    bytes: usize,
}

/// A call's time: most of it to read, the rest to fold what was read.
#[derive(Clone, Copy)]
struct Limits {
    /// What a search of iii cloud's takes isn't known here: the crashes leave time for the other lines.
    crashes: Instant,
    read: Instant,
    fold: std::time::Instant,
    /// The window before the version is folded after the other.
    before: std::time::Instant,
}

impl Limits {
    fn new(limit: Duration) -> Self {
        let now = Instant::now();
        Limits {
            crashes: now + limit * 8 / 16,
            read: now + limit * 11 / 16,
            fold: (now + limit * 13 / 16).into_std(),
            before: (now + limit * 15 / 16).into_std(),
        }
    }
}

/// What was read of a window, the newest line first.
#[derive(Default)]
struct Read {
    lines: Vec<Line>,
    /// The parts of the window that were not read.
    gaps: Vec<Window>,
    /// Why there are any.
    stop: Option<Stop>,
    /// They are all over the window: how often something was said can't be told from what was read.
    spread: bool,
}

impl Read {
    fn take(&mut self, page: Page) {
        self.lines.extend(page.lines);
        self.gaps.extend(page.lost);
    }

    /// What it leaves of `room`.
    fn left(&self, room: Room) -> Room {
        Room {
            lines: room.lines.saturating_sub(self.lines.len()),
            bytes: room.bytes.saturating_sub(size(&self.lines)),
        }
    }

    /// The newest of its lines there is room for.
    fn keep(&mut self, room: Room, window: Window) {
        let mut bytes = 0;
        let over = |l: &Line| {
            bytes += l.text.len();
            bytes > room.bytes
        };
        let full = self.lines.iter().take(room.lines).position(over);
        let kept = full.unwrap_or(room.lines);
        let Some(edge) = self.lines.get(kept).map(|l| l.at) else {
            return;
        };
        self.lines.truncate(kept);
        if self.lines.first().is_some_and(|l| l.at > edge) {
            self.lines.retain(|l| l.at > edge);
        }
        self.gaps.push(Window {
            to: edge + 1,
            ..window
        });
        self.stop = Some(Stop::new(edge + 1, CapReason::Lines));
    }
}

#[derive(Clone)]
struct Stop {
    /// Every line since then was read.
    at: i64,
    reason: CapReason,
    error: Option<CloudError>,
}

impl Stop {
    fn new(at: i64, reason: CapReason) -> Self {
        Stop {
            at,
            reason,
            error: None,
        }
    }

    /// `narrow`: what is asked for can still be narrowed to errors. `missing`: the kind of lines that weren't all read.
    fn told(&self, narrow: bool, missing: usize) -> Capped {
        let less = match narrow {
            true => "Pick a shorter time, or only errors, to see it all.",
            false => "Pick a shorter time to see it all.",
        };
        let message = match (self.reason, &self.error) {
            (CapReason::Failed, Some(e)) if e.code == "ASK_AN_OWNER" => e.message.clone(),
            (CapReason::Failed, _) => "iii cloud didn't answer for a part of this time. Try again.".into(),
            (_, _) if missing == CRASHED => "Every line with a warning or an error level was read. A crash that says no level (\"TypeError: ...\", \"Killed\") may be missing: there was too much to look through. Pick a shorter time to find them all.".into(),
            (_, _) if missing == OTHERS => "Every warning and error was read, and a part of the other lines: there are too many. Pick a shorter time to see them all.".into(),
            (CapReason::Lines, _) => format!("There is more here than is read at once. {less}"),
            (CapReason::Time, _) => format!("Reading the log took too long, so not all of it was read. {less}"),
        };
        Capped {
            at: (missing != OTHERS).then(|| stamp(self.at)),
            reason: self.reason,
            message,
        }
    }
}

fn stamp(at: i64) -> String {
    DateTime::from_timestamp_nanos(at).to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn moment(text: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(text)
        .ok()?
        .timestamp_nanos_opt()
}

struct Page {
    lines: Vec<Line>,
    /// iii cloud has older ones.
    more: bool,
    /// Bytes of its messages, before they were cut.
    raw: usize,
    /// There was no time for the lines after these.
    cut: bool,
    /// A moment with more lines than a page: the others can't be asked for.
    lost: Option<Window>,
}

/// `lines`, an answer's, inside `window`, newest first: each without a secret in it, and cut to what
/// is kept. Every line is read alone: what one says never changes another.
///
/// `crash`: only the crashes that say no level are wanted, with this text in them when a person looks for one. The
/// other lines are there without their text: they tell how far the page goes.
fn page(
    mut body: Value,
    window: Window,
    secrets: &Hider,
    crash: Option<&str>,
    until: std::time::Instant,
) -> Page {
    let mut page = Page {
        lines: Vec::new(),
        more: body
            .get("next_cursor")
            .and_then(Value::as_str)
            .is_some_and(|c| !c.is_empty()),
        raw: 0,
        cut: false,
        lost: None,
    };
    let found = body.get_mut("lines").and_then(Value::as_array_mut);
    for v in found.into_iter().flatten() {
        if std::time::Instant::now() >= until {
            page.cut = true;
            break;
        }
        let v = v.take();
        let text = |key: &str| v.get(key).and_then(Value::as_str);
        let message = text("message").unwrap_or("");
        page.raw += message.len();
        let Some(at) = text("time").and_then(moment).filter(|at| window.holds(*at)) else {
            continue;
        };
        let level = Level::read(text("level").unwrap_or("info"));
        let owned = |key: &str| text(key).map(str::to_owned);
        let message = match crash {
            Some(search) if level >= Level::Warn || !message.contains(search) => "",
            _ => message,
        };
        page.lines.push(Line {
            at,
            source: owned("source").unwrap_or_default(),
            worker: owned("worker"),
            group: owned("group"),
            deployment: owned("deployment_id"),
            level,
            raised: false,
            text: shorten(clean(message, secrets), level >= Level::Warn),
            trace: owned("trace_id"),
        });
    }
    page
}

/// A message without a secret in it. Hidden before anything is cut: half a secret is no longer found.
fn clean(message: &str, secrets: &Hider) -> String {
    let mut text = message;
    if text.len() > LONGEST {
        text = &text[..text.floor_char_boundary(LONGEST)];
    }
    let mut clean = secrets.hide(text);
    if text.len() < message.len() {
        // Its end may be the beginning of one.
        let end = clean.len().saturating_sub(secrets.longest.max(1 << 10));
        clean.truncate(clean.floor_char_boundary(end));
    }
    // `"pin":[redacted]` is no JSON any more: hidden in its values instead.
    if clean.starts_with('{')
        && clean.len() != text.len()
        && serde_json::from_str::<serde::de::IgnoredAny>(&clean).is_err()
        && let Ok(mut line) = serde_json::from_str::<Value>(text)
    {
        hide_in(&mut line, secrets);
        return line.to_string();
    }
    clean
}

fn hide_in(value: &mut Value, secrets: &Hider) {
    match value {
        Value::String(s) => *s = secrets.hide(s),
        Value::Number(n) => {
            let text = n.to_string();
            let hidden = secrets.hide(&text);
            if hidden != text {
                *value = Value::String(hidden);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| hide_in(v, secrets)),
        Value::Object(fields) => {
            for (key, mut value) in std::mem::take(fields) {
                hide_in(&mut value, secrets);
                fields.insert(secrets.hide(&key), value);
            }
        }
        _ => {}
    }
}

impl<'a> Reader<'a> {
    fn new(
        ctx: &'a Ctx,
        place: &'a Place,
        query: Vec<(String, String)>,
        secrets: Arc<Hider>,
        (crashes, until): (Instant, Instant),
    ) -> Self {
        Reader {
            ctx,
            place,
            query,
            secrets,
            until,
            crashes,
            asking: tokio::sync::Semaphore::new(SEARCHES),
            raw: AtomicUsize::new(0),
            pages: AtomicUsize::new(0),
            last: AtomicI64::new(i64::MIN),
        }
    }

    fn request(&self, route: &str, window: Window, which: Which) -> Req {
        let mut req = Req::get(self.place.route(route));
        req.query = self.query.clone();
        match which {
            Which::Level(Some(level)) => req = req.query("level", level.as_str()),
            // It looks for one text at a time.
            Which::Crash(word) => {
                req.query.retain(|(name, _)| name != "q");
                req = req.query("q", word);
            }
            Which::Level(None) | Which::After => {}
        }
        req.query("since", stamp(window.from))
            .query("until", stamp(window.to))
    }

    /// The text a person looks for.
    fn search(&self) -> Option<&str> {
        let search = self.query.iter().find(|(name, _)| name == "q");
        search.map(|(_, text)| text.as_str())
    }

    /// The newest lines of `window`. They are inside it, whatever the search answers.
    async fn page(&self, window: Window, which: Which) -> Result<Page, Stop> {
        let failed = |reason, error| Stop {
            at: window.to,
            reason,
            error,
        };
        let req = self.request("/logs", window, which);
        let (until, _turn) = match which {
            Which::Level(_) => (self.until, None),
            Which::Crash(_) | Which::After => {
                let turn = tokio::time::timeout_at(self.crashes, self.asking.acquire()).await;
                let turn = turn.map_err(|_| failed(CapReason::Time, None))?;
                (self.crashes, turn.ok())
            }
        };
        let body = tokio::time::timeout_at(until, self.ctx.call(&req))
            .await
            .map_err(|_| failed(CapReason::Time, None))?
            .map_err(|e| match e.message == crate::cloud::TOO_LONG {
                true => failed(CapReason::Lines, None),
                false => failed(CapReason::Failed, Some(owner(e))),
            })?;
        if body.get("lines").and_then(Value::as_array).is_none() {
            let e = CloudError::new(
                "CLOUD_ERROR",
                "iii cloud answered with a log this worker can't read.",
            );
            return Err(failed(CapReason::Failed, Some(e)));
        }
        let (secrets, until) = (self.secrets.clone(), until.into_std());
        let crash = matches!(which, Which::Crash(_));
        let crash = crash.then(|| self.search().unwrap_or("").to_owned());
        // A page may be of long lines: the engine's other calls go on meanwhile.
        let read = move || page(body, window, &secrets, crash.as_deref(), until);
        let page = tokio::task::spawn_blocking(read)
            .await
            .map_err(|_| failed(CapReason::Failed, None))?;
        self.raw.fetch_add(page.raw, Ordering::Relaxed);
        self.pages.fetch_add(1, Ordering::Relaxed);
        if let Some(newest) = page.lines.first() {
            self.last.fetch_max(newest.at, Ordering::Relaxed);
        }
        if page.cut && page.lines.is_empty() {
            return Err(failed(CapReason::Time, None));
        }
        Ok(page)
    }

    /// The newest page of `window`, and what of the window is left before it. iii cloud's own cursor is
    /// a time, and passes over the other lines of the moment a page ends in: that moment is read again,
    /// whole, with what is left.
    async fn newest(&self, window: Window, which: Which) -> Result<(Page, Option<Window>), Stop> {
        let mut found = self.next(window, which).await?;
        if let Which::Crash(word) = which {
            // One with two of the words is found with each, and told once.
            let page = &mut found.0;
            page.lines.retain(|l| crash::word(&l.text) == Some(word));
        }
        Ok(found)
    }

    async fn next(&self, window: Window, which: Which) -> Result<(Page, Option<Window>), Stop> {
        let mut page = self.page(window, which).await?;
        if !page.more && !page.cut {
            return Ok((page, None));
        }
        let (Some(newest), Some(oldest)) = (page.lines.first(), page.lines.last()) else {
            return Err(Stop::new(window.to, CapReason::Failed));
        };
        let (newest, oldest) = (newest.at, oldest.at);
        let to = if newest > oldest {
            page.lines.retain(|l| l.at > oldest);
            oldest + 1
        } else {
            page.lost = Some(Window {
                from: oldest,
                to: oldest + 1,
            });
            oldest
        };
        let left = Window { to, ..window };
        Ok((page, (!left.is_empty()).then_some(left)))
    }

    /// As much was read as one call reads. Looking for crashes ends at half of it.
    fn full(&self, which: Which) -> bool {
        let part = match which {
            Which::Level(_) => 1,
            Which::Crash(_) | Which::After => 2,
        };
        self.raw.load(Ordering::Relaxed) >= RAW / part
            || self.pages.load(Ordering::Relaxed) >= PAGES / part
    }

    /// Why no more is read after `page`, if it isn't.
    fn enough(&self, page: &Page, lines: bool, which: Which) -> Option<CapReason> {
        match (page.cut, lines || self.full(which)) {
            (true, _) => Some(CapReason::Time),
            (_, true) => Some(CapReason::Lines),
            _ => None,
        }
    }

    /// A part of the window from its newest line back, page after page.
    async fn part(&self, window: Window, which: Which, room: Room) -> Read {
        let mut read = Read::default();
        let mut bytes = 0;
        let mut left = window;
        loop {
            let (page, next) = match self.newest(left, which).await {
                Ok(found) => found,
                Err(stop) => {
                    read.stop = Some(Stop {
                        at: left.to,
                        ..stop
                    });
                    return read;
                }
            };
            let Some(next) = next else {
                read.lines.extend(page.lines);
                return read;
            };
            bytes += size(&page.lines);
            let lines = read.lines.len() + page.lines.len() >= room.lines || bytes >= room.bytes;
            let enough = self.enough(&page, lines, which);
            read.take(page);
            if let Some(reason) = enough {
                read.stop = Some(Stop::new(next.to, reason));
                return read;
            }
            left = next;
        }
    }

    /// The window from its newest line back, at most `room` of it: its newest page tells how thick
    /// the log is, so the rest is cut into parts read side by side. Fails only when nothing could be read.
    async fn window(&self, window: Window, which: Which, room: Room) -> Res<Read> {
        let mut read = Read::default();
        let mut bytes = 0;
        let mut left = window;
        while !left.is_empty() {
            let (page, next) = match self.newest(left, which).await {
                Ok(found) => found,
                Err(Stop { error: Some(e), .. }) if left == window => return Err(e),
                Err(stop) => {
                    read.stop = Some(Stop {
                        at: left.to,
                        ..stop
                    });
                    break;
                }
            };
            let Some(next) = next else {
                read.lines.extend(page.lines);
                break;
            };
            let (count, raw) = (page.lines.len(), page.raw);
            bytes += size(&page.lines);
            let enough = self.enough(&page, bytes >= room.bytes, which);
            read.take(page);
            if let Some(reason) = enough {
                read.stop = Some(Stop::new(next.to, reason));
                break;
            }
            // How far back the lines still wanted reach, if the log is as thick there as here. No
            // further than a page for each part: a part that is read halfway leaves a gap, and what
            // was read after it is thrown away.
            let wanted = room.lines.saturating_sub(read.lines.len());
            let page_long = i128::from((left.to - next.to).max(1));
            let most = page_long * i128::from(PARTS) * 9 / 10;
            let span = (page_long * wanted as i128 * 6 / 5 / count.max(1) as i128).min(most);
            let reach = next.to - i64::try_from(span).unwrap_or(i64::MAX).min(next.len());
            let pages = i128::from(next.to - reach) * 10 / 9 / page_long + 1;
            let parts = i64::try_from(pages).unwrap_or(PARTS).clamp(1, PARTS);
            if parts <= 2 {
                // A page or two more: one after the other.
                let left = Room {
                    lines: wanted,
                    ..room
                };
                let mut more = self.part(next, which, left).await;
                read.lines.append(&mut more.lines);
                read.gaps.append(&mut more.gaps);
                read.stop = more.stop;
                break;
            }
            let edge = |n: i64| {
                let part = i128::from(next.to - reach) * i128::from(n) / i128::from(parts);
                next.to - i64::try_from(part).unwrap_or(0)
            };
            let mut reading = stream::iter((0..parts).map(|n| {
                let part = Window {
                    from: edge(n + 1),
                    to: edge(n),
                };
                self.part(part, which, room)
            }))
            // Pages of long lines are heavy: fewer of them at once.
            .buffered((BESIDE / raw.max(1)).clamp(1, AT_ONCE));
            for n in 1..=parts {
                let Some(part) = reading.next().await else {
                    break;
                };
                bytes += size(&part.lines);
                read.lines.extend(part.lines);
                read.gaps.extend(part.gaps);
                read.stop = part.stop;
                if read.stop.is_some() || edge(n) == window.from {
                    break;
                }
                if read.lines.len() >= room.lines || bytes >= room.bytes || self.full(which) {
                    read.stop = Some(Stop::new(edge(n), CapReason::Lines));
                    break;
                }
            }
            if read.stop.is_some() {
                break;
            }
            left = Window { to: reach, ..left };
        }
        if let Some(stop) = &read.stop {
            read.gaps.push(Window {
                to: stop.at,
                ..window
            });
        }
        // The last part read may hold more than there was room for.
        read.keep(room, window);
        Ok(read)
    }

    /// The first part of a window's reading: what went wrong in it, all of it, and the newest page of
    /// the rest, which tells how much that is.
    async fn begin(&self, window: Window, level: Option<LogLevel>) -> Res<Log> {
        let mut log = Log::default();
        let room = Room {
            lines: MAX_LINES,
            bytes: BYTES,
        };
        if level >= Some(LogLevel::Warn) {
            let problems = self.window(window, Which::Level(level), room);
            let (problems, crashes) = tokio::join!(problems, self.crashed(window));
            (log.problems, log.crashes) = (problems?, crashes);
            log.problems.keep(log.crashes.left(room), window);
            return Ok(log);
        }
        let (problems, (first, crashes)) = tokio::join!(
            self.window(window, Which::Level(Some(LogLevel::Warn)), room),
            async {
                let first = self.newest(window, Which::Level(level)).await;
                let crashes = match whole(&first) {
                    true => Read::default(),
                    false => self.crashes(window).await,
                };
                (first, crashes)
            }
        );
        let mut all = Read::default();
        match first {
            Ok((page, left)) => {
                if let Some(left) = left {
                    log.thick = Some(Thick {
                        lines: page.lines.len().max(1),
                        raw: page.raw,
                        long: (window.to - left.to).max(1),
                    });
                    all.gaps.push(left);
                    all.stop = page.cut.then(|| Stop::new(left.to, CapReason::Time));
                }
                all.take(page);
            }
            Err(stop) => {
                all.gaps.push(window);
                all.stop = Some(stop);
            }
        }
        log.problems = match problems {
            Ok(problems) => problems,
            Err(_) if all.gaps.is_empty() => Read::default(),
            Err(e) => return Err(e),
        };
        log.crashes = crashes;
        log.problems.keep(log.crashes.left(room), window);
        log.all = Some(all);
        Ok(log)
    }

    /// The crashes of `window` that say no level: found among all its lines when they are a page, else looked for.
    async fn crashed(&self, window: Window) -> Read {
        let first = self.newest(window, Which::Level(None)).await;
        if !whole(&first) {
            return self.crashes(window).await;
        }
        let mut read = Read {
            lines: first.map(|(page, _)| page.lines).unwrap_or_default(),
            ..Read::default()
        };
        oldest(&mut read.lines);
        crash::raise(&mut read.lines, self.among());
        read.lines.retain(|l| l.raised);
        read.lines.reverse();
        read
    }

    /// Whether a line may go on with the one before it.
    fn among(&self) -> Among {
        match self.search() {
            Some(_) => Among::Found,
            None => Among::All,
        }
    }

    /// The crashes of `window` that say no level: iii cloud keeps them as it keeps what is no problem. Each
    /// word they are known by is a search of its own.
    async fn crashes(&self, window: Window) -> Read {
        let mut read = Read::default();
        let mut words = stream::iter(crash::WORDS.map(Which::Crash))
            .map(|which| self.window(window, which, CRASHES))
            .buffered(crash::WORDS.len());
        while let Some(found) = words.next().await {
            let found = found.unwrap_or_else(|e| Read {
                gaps: vec![window],
                stop: Some(Stop {
                    at: window.to,
                    reason: CapReason::Failed,
                    error: Some(e),
                }),
                ..Read::default()
            });
            read.lines.extend(found.lines);
            read.gaps.extend(found.gaps);
            read.stop = read.stop.or(found.stop);
        }
        read.lines.sort_by_key(|l| std::cmp::Reverse(l.at));
        read.keep(CRASHES, window);
        oldest(&mut read.lines);
        if self.search().is_some() {
            crash::raise(&mut read.lines, Among::Found);
        } else {
            self.reasons(&mut read, window).await;
        }
        read.lines.reverse();
        read
    }

    /// The lines that say why, of the crashes that say it on a line of its own: what was written right after
    /// each is read. `read`'s lines come oldest first.
    async fn reasons(&self, read: &mut Read, window: Window) {
        let lines = &mut read.lines;
        let without = crash::raise(lines, Among::Crashes);
        let mut looks: Vec<Window> = Vec::new();
        for at in without.iter().rev().map(|n| lines[*n].at) {
            let edge = looks.last().map_or(window.to, |newer| newer.from);
            if at < edge && looks.len() < REASONS {
                looks.push(Window {
                    from: at,
                    to: edge.min(at.saturating_add(GAP + 1)),
                });
            }
        }
        let room = Room {
            lines: 5_000,
            ..CRASHES
        };
        let mut reading = stream::iter(looks)
            .map(|look| async move { (look, self.part(look, Which::After, room).await) })
            .buffered(SEARCHES);
        let mut looked: Vec<Window> = Vec::new();
        let mut after: Vec<Line> = Vec::new();
        let mut stop = None;
        while let Some((look, found)) = reading.next().await {
            if found.stop.is_none() && found.gaps.is_empty() {
                looked.push(look);
                after.extend(found.lines);
            }
            stop = stop.or(found.stop);
        }
        drop(reading);
        oldest(&mut after);
        crash::raise(&mut after, Among::All);
        after.retain(|l| l.raised);
        let seen = |l: &Line| looked.iter().any(|w| w.holds(l.at));
        let left: std::collections::HashSet<usize> =
            without.into_iter().filter(|n| !seen(&lines[*n])).collect();
        if let (Some(old), Some(new)) = (left.iter().min(), left.iter().max()) {
            let gap = Window {
                from: lines[*old].at,
                to: window.to.min(lines[*new].at.saturating_add(GAP + 1)),
            };
            let stop = stop.unwrap_or(Stop::new(gap.to, CapReason::Lines));
            read.gaps.push(gap);
            read.stop = read.stop.take().or(Some(stop));
        }
        // Without its reason it would be told as another failure: it stays only when it is the only one of its kind.
        let told: std::collections::HashSet<String> = after.iter().map(began).collect();
        let mut at = 0..;
        lines.retain(|l| {
            let left = at.next().is_some_and(|n| left.contains(&n));
            !seen(l) && !(left && told.contains(&began(l)))
        });
        lines.append(&mut after);
        group::in_order(lines);
    }

    /// The rest of a window, with what what went wrong left of the ceilings: whole when there is room for
    /// it, else in pieces all over it.
    async fn finish(&self, log: &mut Log, level: Option<LogLevel>) {
        let Some(all) = &mut log.all else { return };
        if let Some(thick) = log.thick.take().filter(|_| all.stop.is_none()) {
            let room = log.crashes.left(log.problems.left(Room {
                lines: MAX_LINES,
                bytes: BYTES,
            }));
            self.spread(all, thick, level, room).await;
        }
        all.spread = !all.gaps.is_empty();
    }

    /// The gaps of `read`, a page of each at a time, until none is left or there is no room for more.
    async fn spread(&self, read: &mut Read, thick: Thick, level: Option<LogLevel>, room: Room) {
        let which = Which::Level(level);
        let mut held = size(&read.lines);
        // A moment that is lost stays so.
        let (mut lost, gaps): (Vec<Window>, Vec<Window>) = std::mem::take(&mut read.gaps)
            .into_iter()
            .partition(|g| g.len() == 1);
        let mut gaps: Vec<Gap> = gaps
            .into_iter()
            .map(|window| Gap {
                window,
                page: thick.long,
            })
            .collect();
        while !gaps.is_empty() && read.stop.is_none() {
            let pages = room.lines.saturating_sub(read.lines.len()) / thick.lines;
            if pages == 0 || held >= room.bytes || self.full(which) {
                read.stop = Some(Stop::new(0, CapReason::Lines));
                break;
            }
            let mut waiting = pieces(&mut gaps, pages);
            let mut reading = stream::iter(waiting.clone())
                .map(|piece| self.newest(piece.window, which))
                .buffered((BESIDE / thick.raw.max(1)).clamp(1, AT_ONCE));
            while let Some(found) = reading.next().await {
                let piece = waiting.remove(0);
                let stop = match found {
                    Ok((page, left)) => {
                        held += size(&page.lines);
                        let enough = self.enough(&page, held >= room.bytes, which);
                        lost.extend(page.lost);
                        read.lines.extend(page.lines);
                        gaps.extend(left.map(|window| Gap {
                            window,
                            page: (piece.window.to - window.to).max(1),
                        }));
                        enough.map(|reason| Stop::new(0, reason))
                    }
                    Err(stop) => {
                        gaps.push(piece);
                        Some(stop)
                    }
                };
                // One piece without an answer: the others being asked for may have one.
                let last = stop.as_ref().is_some_and(|s| s.reason != CapReason::Failed);
                read.stop = read.stop.take().or(stop);
                if last {
                    break;
                }
            }
            gaps.extend(waiting);
        }
        if gaps.is_empty() {
            read.stop = None;
        }
        read.gaps = gaps.into_iter().map(|g| g.window).chain(lost).collect();
        read.lines.sort_by_key(|l| std::cmp::Reverse(l.at));
    }

    /// How many lines there are, by iii cloud's own count. It tells it to a person's sign-in, not to an
    /// API key. (Its histogram leaves out the beginning of the window.)
    async fn total(&self, window: Window, level: Option<LogLevel>) -> Option<u64> {
        let req = self.request("/logs/facets", window, Which::Level(level));
        let answer = tokio::time::timeout_at(self.until, self.ctx.call(&req));
        answer.await.ok()?.ok()?.get("total")?.as_u64()
    }
}

/// Bytes of the texts of `lines`.
fn size(lines: &[Line]) -> usize {
    lines.iter().map(|l| l.text.len()).sum()
}

/// A page that is all there is.
fn whole(found: &Result<(Page, Option<Window>), Stop>) -> bool {
    matches!(found, Ok((page, None)) if page.lost.is_none())
}

/// The lines of a reading, oldest first.
fn oldest(lines: &mut [Line]) {
    lines.reverse();
    group::in_order(lines);
}

/// The first line of a message: where a panic was.
fn began(line: &Line) -> String {
    line.text.lines().next().unwrap_or("").to_owned()
}

/// A window of the log, being read.
#[derive(Default)]
struct Log {
    /// Warnings and errors, from the newest back.
    problems: Read,
    /// The crashes that iii cloud gave no level, when not every line was read for them.
    crashes: Read,
    /// The lines of every level; None when only problems were asked for.
    all: Option<Read>,
    /// How thick the newest page was, when there is more than that page.
    thick: Option<Thick>,
}

/// A full page: its lines, its bytes as they came, and how long a time it covers.
struct Thick {
    lines: usize,
    raw: usize,
    long: i64,
}

/// A part of a window that isn't read yet, and how long a time a page covered next to it.
#[derive(Clone)]
struct Gap {
    window: Window,
    page: i64,
}

/// At most `pages` pieces of the gaps, a page of each to be read; the gaps left out stay. Each piece is
/// what a page holds, when that is enough for all of them; else they are of one length, all over the
/// gaps. In an order that is spread over them wherever it is stopped.
fn pieces(gaps: &mut Vec<Gap>, pages: usize) -> Vec<Gap> {
    let need = |g: &Gap| i128::from(g.window.len()) * 11 / 10 / i128::from(g.page.max(1)) + 1;
    let all: i128 = gaps.iter().map(need).sum();
    let long: i128 = gaps.iter().map(|g| i128::from(g.window.len())).sum();
    let pages = i128::try_from(pages).unwrap_or(1);
    gaps.sort_by_key(|g| (std::cmp::Reverse(g.window.len()), g.window.from));
    let mut left = pages;
    let mut out = Vec::new();
    gaps.retain(|g| {
        let len = i128::from(g.window.len());
        let share = match all <= pages {
            true => need(g),
            false => (pages * len + long / 2) / long.max(1),
        };
        let n = share.max(1).min(len).min(left);
        left -= n;
        let edge = |i: i128| g.window.to - i64::try_from(len * i / n).unwrap_or(0);
        out.extend((0..n).map(|i| Gap {
            window: Window {
                from: edge(i + 1),
                to: edge(i),
            },
            page: g.page,
        }));
        n == 0
    });
    out.sort_by_key(|g| g.window.from);
    let mut order: Vec<(u32, Gap)> = out
        .into_iter()
        .enumerate()
        .map(|(i, g)| ((i as u32).reverse_bits(), g))
        .collect();
    order.sort_by_key(|(i, _)| *i);
    order.into_iter().map(|(_, g)| g).collect()
}

/// A message as long as is kept. A JSON line stays one: its long texts are cut, not its end. What
/// tells one failure from another is kept of what is cut: its codes, the causes and the end of a
/// trace.
fn shorten(message: String, loud: bool) -> String {
    if message.len() <= MESSAGE {
        return message;
    }
    if message.starts_with('{')
        && let Ok(mut line) = serde_json::from_str::<Value>(&message)
    {
        for (text, trace, items) in [(1_000, 4_000, 20), (400, 1_600, 5)] {
            trim(&mut line, text, trace, items, loud);
            let whole = line.to_string();
            if whole.len() <= 2 * MESSAGE {
                return whole;
            }
        }
        return fewer(line, loud);
    }
    kept(&message, MESSAGE, loud)
}

fn trim(value: &mut Value, text: usize, trace: usize, items: usize, loud: bool) {
    match value {
        Value::String(s) if s.len() > text => {
            // A stack keeps its frames.
            let max = if s.contains('\n') { trace } else { text };
            *s = kept(s, max, loud);
        }
        Value::Array(all) => {
            let left: String = all
                .drain(items.min(all.len())..)
                .map(|v| format!("{v} "))
                .collect();
            all.iter_mut()
                .for_each(|v| trim(v, text, trace, items, loud));
            let codes = sentence::codes(&left, loud);
            if !codes.is_empty() {
                all.push(Value::String(codes));
            }
        }
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|v| trim(v, text, trace, items, loud)),
        _ => {}
    }
}

/// The fields of a JSON line there is room for: first those that say what happened.
fn fewer(line: Value, loud: bool) -> String {
    let fields = line.as_object().cloned().unwrap_or_default();
    let mut all: Vec<(String, Value)> = fields.into_iter().collect();
    all.sort_by_key(|(key, _)| !matches!(keys::about(&[], key), About::Why | About::What));
    let mut room = 2 * MESSAGE - 1_000;
    let mut out = serde_json::Map::new();
    let mut left = String::new();
    for (key, value) in all {
        let text = value.to_string();
        let size = key.len() + text.len() + 4;
        if size <= room {
            room -= size;
            out.insert(key, value);
        } else {
            left.push_str(&text);
            left.push(' ');
        }
    }
    let codes = sentence::codes(&left, loud);
    if !codes.is_empty() {
        out.insert("rest".into(), Value::String(cut(&codes, 900)));
    }
    Value::Object(out).to_string()
}

/// The beginning of a long text, and what says why it failed in the rest: its codes; of a text of
/// several lines, the causes and the end, where a trace has its reason.
fn kept(text: &str, max: usize, loud: bool) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let split = |at: usize| text.floor_char_boundary(at);
    if !text.contains('\n') {
        let (head, rest) = text.split_at(split(max));
        let codes = sentence::codes(rest, loud);
        return format!("{head}... {codes}").trim_end().to_string();
    }
    let head = split(max / 2);
    let head = text[..head].rfind('\n').unwrap_or(head);
    let tail = split(text.len() - max * 3 / 8);
    let tail = text[tail..].find('\n').map_or(tail, |n| tail + n + 1);
    let mut out = format!("{}\n", &text[..head]);
    let causes = text[head..tail.max(head)]
        .lines()
        .filter(|l| entry::tells_why(l))
        .take(4);
    for line in causes {
        out.push_str(&cut(line, max / 40));
        out.push('\n');
    }
    out.push_str(&text[tail.max(head)..]);
    out
}

/// The window and the filters of a request, checked.
fn asked(
    from: &str,
    to: &str,
    worker: Option<&str>,
    search: Option<&str>,
) -> Res<(Window, Vec<(String, String)>)> {
    let time = |name: &str, text: &str| {
        moment(text).ok_or_else(|| CloudError::invalid(format!("{name} is not an RFC 3339 time")))
    };
    let window = Window {
        from: time("from", from)?,
        to: time("to", to)?,
    };
    if window.is_empty() {
        return Err(CloudError::invalid("from must be before to"));
    }
    let mut query = Vec::new();
    for (name, value) in [("worker", worker), ("q", search)] {
        if let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) {
            // What iii cloud takes.
            if value.chars().count() > 255 || value.chars().any(char::is_control) {
                return Err(CloudError::invalid(
                    "worker and search take 255 characters at most, on one line",
                ));
            }
            query.push((name.to_string(), value.to_string()));
        }
    }
    Ok((window, query))
}

// ── The deployment compared with ────────────────────────────────────────────────────────────────

/// A deployment, and when it went live.
struct Version {
    id: String,
    number: Option<u64>,
    live: Option<i64>,
    /// None served before it.
    first: bool,
}

/// `wanted`, or the deployment that serves; None when none does.
async fn version(ctx: &Ctx, place: &Place, wanted: Option<&str>) -> Res<Option<Version>> {
    let listed = ctx
        .call(&Req::get(place.route("/deployments")))
        .await
        .map_err(owner)?;
    let all = listed
        .get("deployments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let id_of = |d: &Value| d.get("id").and_then(Value::as_str).map(str::to_owned);
    let serves = |d: &&Value| d.get("current").and_then(Value::as_bool) == Some(true);
    let Some(id) = wanted
        .map(str::to_owned)
        .or_else(|| all.iter().find(serves).and_then(id_of))
    else {
        return Ok(None);
    };
    let found = ctx
        .call(&Req::get(place.route(&format!(
            "/deployments/{}",
            place::id("deployment_id", &id)?
        ))))
        .await
        .map_err(owner)?;
    if found
        .get("environment_id")
        .and_then(Value::as_str)
        .is_some_and(|e| e != place.environment)
    {
        return Err(CloudError::invalid(
            "that deployment belongs to another environment",
        ));
    }
    let number = found.get("number").and_then(Value::as_u64);
    let more = listed.get("next_cursor").and_then(Value::as_str).is_some();
    let served_before = all.iter().any(|d| {
        d.get("number").and_then(Value::as_u64) < number
            && matches!(
                d.get("status").and_then(Value::as_str),
                Some("ready" | "replaced")
            )
    });
    Ok(Some(Version {
        live: went_live(&found),
        first: number == Some(1) || !more && !served_before,
        id,
        number,
    }))
}

/// When the routes were given to it; else when it ended, if it ended well.
fn went_live(deployment: &Value) -> Option<i64> {
    let time = |v: &Value| {
        v.get("finished_at")
            .and_then(Value::as_str)
            .and_then(moment)
    };
    let routes = deployment
        .get("stages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|s| {
            s.get("name").and_then(Value::as_str) == Some("routes_tls")
                && s.get("status").and_then(Value::as_str) == Some("passed")
        })
        .and_then(time);
    let ended = matches!(
        deployment.get("status").and_then(Value::as_str),
        Some("ready" | "replaced")
    );
    routes.or_else(|| ended.then(|| time(deployment)).flatten())
}

// ── The sentences ───────────────────────────────────────────────────────────────────────────────

/// `iii-cloud::logs::said`.
pub async fn said(ctx: &Arc<Ctx>, request: SaidRequest) -> Res<Said> {
    said_within(ctx, request, ctx.secs(SECONDS)).await
}

/// `said`, in at most `limit`.
pub async fn said_within(ctx: &Ctx, request: SaidRequest, limit: Duration) -> Res<Said> {
    let how = How {
        compare: true,
        apart: false,
    };
    read_said(ctx, request, limit, how).await
}

/// `said` for a hand-off, which looks for the same sentence again later: warnings and errors are always folded by
/// themselves, so that one has the same id in a log that is read whole and in one that isn't. Without `compare`,
/// nothing before the version is read, and every `state` is `unknown`. On the heap: it is large, and called from deep.
pub(crate) fn said_apart<'a>(
    ctx: &'a Ctx,
    request: SaidRequest,
    limit: Duration,
    compare: bool,
) -> Pin<Box<dyn Future<Output = Res<Said>> + Send + 'a>> {
    let how = How {
        compare,
        apart: true,
    };
    Box::pin(read_said(ctx, request, limit, how))
}

/// How the log is read and folded.
#[derive(Clone, Copy)]
struct How {
    /// Against the window before the version.
    compare: bool,
    /// Warnings and errors by themselves, also when every line was read.
    apart: bool,
}

/// The sentence one line says, as `SaidGroup::say` tells it.
pub(crate) fn sentence_of(text: &str) -> String {
    let line = Line {
        at: 0,
        source: "worker".into(),
        worker: None,
        group: None,
        deployment: None,
        level: Level::Info,
        raised: false,
        text: text.into(),
        trace: None,
    };
    crate::fold::entry::entries(&[line], true)
        .first()
        .map(|e| Sentence::say(&e.sentence.template))
        .unwrap_or_default()
}

async fn read_said(ctx: &Ctx, request: SaidRequest, limit: Duration, how: How) -> Res<Said> {
    let limits = Limits::new(limit);
    let (window, query) = asked(
        &request.from,
        &request.to,
        request.worker.as_deref(),
        request.search.as_deref(),
    )?;
    if let Some(id) = &request.deployment_id {
        place::id("deployment_id", id)?;
    }
    let _turn = turn(ctx, limits.read).await?;
    let known = known(ctx, &request.environment_id, limits.read).await?;
    let until = (limits.crashes, limits.read);
    let reader = Reader::new(ctx, &known.place, query, known.secrets, until);
    let level = request.level;
    let now = Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
    // What went wrong first, before the version and since; the other lines with what that leaves.
    let (log, compared) = tokio::join!(reader.begin(window, level), async {
        match how.compare {
            true => {
                let id = request.deployment_id.as_deref();
                before(&reader, window, level, now, id).await
            }
            false => Ok(Compare {
                unknown: Some("Nothing was compared.".into()),
                ..Compare::default()
            }),
        }
    },);
    let (mut log, mut compared) = (log?, compared?);
    let read = [&log.problems, &log.crashes];
    let missing = log.thick.is_some() || read.iter().any(|r| !r.gaps.is_empty());
    let ((), (), total) = tokio::join!(
        reader.finish(&mut log, level),
        async {
            if let Some(log) = &mut compared.log {
                reader.finish(log, level).await;
            }
        },
        async {
            match missing {
                true => reader.total(window, level).await,
                false => None,
            }
        },
    );
    let asked = Asked {
        window,
        now,
        loose: request.search.is_some(),
        apart: how.apart,
        level,
        total,
        unhidden: known.unhidden,
    };
    let newest = Some(reader.last.into_inner()).filter(|at| window.holds(*at));
    // Folding is work for a thread of its own: the engine's other calls go on meanwhile.
    let told = tokio::task::spawn_blocking(move || tell(log, compared, asked, limits))
        .await
        .map_err(|_| CloudError::new("INTERNAL", "The log could not be folded."))?;
    Ok(Said {
        newest: newest.map(DateTime::from_timestamp_nanos),
        ..told
    })
}

/// Room for one more log in this worker's memory: each may hold a hundred megabytes of a stranger's
/// lines. Waited for inside the call's own time.
async fn turn(ctx: &Ctx, until: Instant) -> Res<tokio::sync::SemaphorePermit<'_>> {
    match tokio::time::timeout_at(until, ctx.readings.acquire()).await {
        Ok(Ok(turn)) => Ok(turn),
        _ => Err(CloudError::new(
            "LOGS_BUSY",
            "Other logs are being read. Try again in a moment.",
        )),
    }
}

/// Where the environment is, what is hidden in its lines, and what couldn't be.
struct Known {
    place: Place,
    secrets: Arc<Hider>,
    unhidden: Option<String>,
}

async fn known(ctx: &Ctx, environment: &str, until: Instant) -> Res<Known> {
    let known = async {
        let place = place::find(ctx, environment).await?;
        let folder = place::home(ctx, &place).await?;
        let hidden = place::hidden(ctx, folder.as_deref());
        Ok(Known {
            place,
            secrets: Arc::new(Hider::new(&hidden.values)),
            unhidden: hidden.unread,
        })
    };
    tokio::time::timeout_at(until, known)
        .await
        .unwrap_or_else(|_| {
            Err(CloudError::new(
                "CLOUD_UNREACHABLE",
                "iii cloud took too long to answer. Try again.",
            ))
        })
}

/// Why nothing is compared when there was no time for the window before the version.
const TOO_SLOW: &str = "Reading the log before this version took too long.";

/// The version, and its window before.
#[derive(Default)]
struct Compare {
    version: Option<Version>,
    window: Option<Window>,
    log: Option<Log>,
    unknown: Option<String>,
}

const UNANSWERED: &str = "iii cloud didn't answer for the log before this version.";

/// The lines of the same length of time before the deployment went live. What can't be read is no
/// failure of the call: the states are unknown, and it says why.
async fn before(
    reader: &Reader<'_>,
    window: Window,
    level: Option<LogLevel>,
    now: i64,
    wanted: Option<&str>,
) -> Res<Compare> {
    let mut out = Compare::default();
    let found =
        tokio::time::timeout_at(reader.until, version(reader.ctx, reader.place, wanted)).await;
    let version = match found {
        Ok(Ok(Some(version))) => version,
        Ok(Ok(None)) => {
            out.unknown = Some("No deployment serves this environment.".into());
            return Ok(out);
        }
        // A deployment the caller named and iii cloud doesn't have is the caller's mistake.
        Ok(Err(e))
            if wanted.is_some() && (e.code == "INVALID_REQUEST" || e.status == Some(404)) =>
        {
            return Err(e);
        }
        Ok(Err(e)) if e.code == "ASK_AN_OWNER" => {
            out.unknown = Some(e.message);
            return Ok(out);
        }
        Ok(Err(_)) | Err(_) => {
            out.unknown =
                Some("iii cloud didn't say which version serves this environment.".into());
            return Ok(out);
        }
    };
    let live = version.live;
    let first = version.first;
    out.version = Some(version);
    let Some(live) = live else {
        out.unknown = Some("This version never went live.".into());
        return Ok(out);
    };
    if window.to <= live {
        out.unknown = Some("This time ends before the version went live.".into());
        return Ok(out);
    }
    if first {
        out.unknown =
            Some("This is the first version: there is nothing to compare it with.".into());
        return Ok(out);
    }
    let earlier = Window {
        from: live.saturating_sub(window.len()),
        to: live,
    };
    out.window = Some(earlier);
    if earlier.from < now - KEPT_DAYS * 86_400 * SECOND {
        out.unknown =
            Some("The log before this version is gone: iii cloud keeps it for 7 days.".into());
        return Ok(out);
    }
    match reader.begin(earlier, level).await {
        Ok(log) => out.log = Some(log),
        Err(_) => out.unknown = Some(UNANSWERED.into()),
    }
    Ok(out)
}

/// What was asked for, for the answer.
struct Asked {
    window: Window,
    now: i64,
    /// A search found the lines: each stands for itself.
    loose: bool,
    /// Warnings and errors are folded by themselves, whatever was read.
    apart: bool,
    level: Option<LogLevel>,
    total: Option<u64>,
    unhidden: Option<String>,
}

/// The kinds of lines, by how they were read: a warning or worse, by its level; the others; and a crash that iii
/// cloud gave no level.
const PROBLEMS: usize = 0;
const OTHERS: usize = 1;
const CRASHED: usize = 2;

fn kind(level: Level) -> usize {
    match level < Level::Warn {
        true => OTHERS,
        false => PROBLEMS,
    }
}

/// What of a window was read, of one kind of its lines.
#[derive(Clone, Default)]
struct Cover {
    gaps: Vec<Window>,
    stop: Option<Stop>,
    spread: bool,
}

impl Cover {
    fn whole(&self) -> bool {
        self.gaps.is_empty()
    }

    /// Every line since then was read.
    fn since(&self, window: Window) -> i64 {
        let gaps = self.gaps.iter().map(|g| g.to);
        gaps.max().map_or(window.from, |to| to.min(window.to))
    }

    /// Counts across the window; none where not all was read and nothing was found.
    fn bars(&self, window: Window, counts: &[u64; BUCKETS]) -> Vec<Option<u64>> {
        let mut read = [true; BUCKETS];
        for gap in self.gaps.iter().filter(|g| !g.is_empty()) {
            read[window.bucket(gap.from)..=window.bucket(gap.to - 1)].fill(false);
        }
        let told = counts.iter().zip(read);
        told.map(|(n, read)| (read || *n > 0).then_some(*n))
            .collect()
    }
}

/// Lines folded together, and the groups of them that are told.
struct Part {
    lines: Vec<Line>,
    entries: Vec<Entry>,
    groups: Vec<Group>,
}

/// A window, folded.
#[derive(Default)]
struct Folded {
    parts: Vec<Part>,
    /// Lines read.
    read: u64,
    cover: [Cover; 3],
}

/// `apart`: warnings and errors by themselves, for they were read by themselves on one side of the
/// version. Then no other line goes on with one of them, on either side.
fn fold(
    log: Log,
    window: Window,
    apart: bool,
    loose: bool,
    since: impl Fn(&Line) -> bool,
    skip: impl Fn(&Line) -> bool,
    until: std::time::Instant,
) -> Folded {
    let Log {
        mut problems,
        mut crashes,
        all,
        ..
    } = log;
    oldest(&mut problems.lines);
    oldest(&mut crashes.lines);
    let all = all.map(|mut all| {
        oldest(&mut all.lines);
        let among = if loose { Among::Found } else { Among::All };
        crash::raise(&mut all.lines, among);
        all
    });
    if let Some(all) = all.as_ref().filter(|all| all.gaps.is_empty()) {
        // Every line was read: the problems are those among them.
        let loud = |l: &&Line| l.level >= Level::Warn;
        problems = Read::default();
        if apart {
            problems.lines = all.lines.iter().filter(loud).cloned().collect();
        }
        crashes = Read::default();
    }
    problems.lines.append(&mut crashes.lines);
    group::in_order(&mut problems.lines);
    let reads = match all {
        // Nothing else was asked for, so nothing else is missing.
        None => vec![(problems, [true, false])],
        Some(all) if !apart => vec![(all, [true, true])],
        Some(all) => vec![(problems, [true, false]), (all, [false, true])],
    };
    let mut out = Folded::default();
    for (read, kinds) in reads {
        let mut lines = read.lines;
        lines.retain(|l| !skip(l));
        let (entries, mut groups, cut) =
            group::groups_until(&lines, window, loose, &since, Some(until));
        let mut cover = Cover {
            gaps: read.gaps,
            stop: read.stop,
            spread: read.spread,
        };
        if let Some(at) = cut {
            // Read, and not folded in time: told as not read.
            cover.gaps.push(Window { to: at, ..window });
            cover.stop = Some(Stop::new(at, CapReason::Time));
        }
        let told = |level: Level| kinds[kind(level)];
        let counted = |l: &&Line| told(l.level) && cut.is_none_or(|at| l.at >= at);
        out.read += lines.iter().filter(counted).count() as u64;
        groups.retain(|g| told(g.level));
        for (n, _) in kinds.iter().enumerate().filter(|(_, told)| **told) {
            out.cover[n] = cover.clone();
        }
        if kinds[PROBLEMS] {
            cover.gaps.append(&mut crashes.gaps);
            cover.stop = cover.stop.or(crashes.stop.take());
            out.cover[CRASHED] = cover;
        }
        out.parts.push(Part {
            lines,
            entries,
            groups,
        });
    }
    out
}

fn tell(log: Log, mut compared: Compare, asked: Asked, limits: Limits) -> Said {
    let (window, now) = (asked.window, asked.now);
    let version = compared.version.as_ref();
    let live = version.and_then(|v| v.live).unwrap_or(i64::MAX);
    let ours = |l: &Line| version.is_some_and(|v| l.deployment.as_deref() == Some(v.id.as_str()));
    let since = |l: &Line| l.at >= live || ours(l);
    let whole = |log: &Log| log.all.as_ref().is_none_or(|all| all.gaps.is_empty());
    let apart = asked.apart || !whole(&log) || !compared.log.as_ref().is_none_or(whole);
    let mut told = fold(
        log,
        window,
        apart,
        asked.loose,
        since,
        |_| false,
        limits.fold,
    );

    let earlier = compared.window.unwrap_or(window);
    // The version's own first lines, from before it had the routes, are not the log before it.
    let mut old = compared.log.take().map(|log| {
        let until = limits.before;
        fold(log, earlier, apart, asked.loose, |_| false, ours, until)
    });
    if let Some(log) = old.as_ref().filter(|log| log.read == 0)
        && let Some(stop) = log.cover[..CRASHED].iter().find_map(|c| c.stop.as_ref())
    {
        compared.unknown = Some(match stop.reason {
            CapReason::Lines => "The log before this version is too long to be read.".into(),
            CapReason::Time => TOO_SLOW.into(),
            CapReason::Failed => UNANSWERED.into(),
        });
        old = None;
    }
    let mut before: std::collections::HashMap<String, (usize, Group)> = Default::default();
    for (n, part) in old.iter_mut().flat_map(|log| &mut log.parts).enumerate() {
        before.extend(part.groups.drain(..).map(|g| (g.id.clone(), (n, g))));
    }

    // Of one kind of lines, from how often a sentence was said since the version and before it.
    let state = |kind: usize, after: u64, said: u64| {
        let Some(old) = &old else {
            return SaidState::Unknown;
        };
        let (new, old) = (&told.cover[kind], &old.cover[kind]);
        // How long the version's own part of the window is, as far as it was read.
        let from = live.max(new.since(window));
        let ran = i128::from(window.to.min(now.max(from)) - from).max(1);
        let reached = new.since(window) <= live.max(window.from);
        let long = i128::from(match old.spread {
            true => earlier.len(),
            false => earlier.to - old.since(earlier),
        })
        .max(1);
        let (after, said) = (i128::from(after), i128::from(said));
        if said == 0 {
            match old.whole() {
                true if after > 0 => SaidState::New,
                true => SaidState::Same,
                false => SaidState::Unknown,
            }
        } else if after == 0 {
            match reached {
                true if said * ran >= long => SaidState::Gone,
                true => SaidState::Same,
                false => SaidState::Unknown,
            }
        } else if new.spread || old.spread {
            SaidState::Same
        } else if after >= MORE && after * long >= MORE * said * ran {
            SaidState::More
        } else {
            SaidState::Same
        }
    };
    // What it said before is a number only when all of it was read.
    let then = |kind: usize, g: Option<&Group>| {
        let whole = old.as_ref().is_some_and(|old| old.cover[kind].whole());
        whole.then(|| Before {
            count: g.map_or(0, |g| g.count),
            buckets: g.map_or_else(|| vec![0; BUCKETS], |g| g.buckets.to_vec()),
        })
    };
    let mut looked = 0;
    // The names it had not before, in each of its places: for sure only when all was read.
    let mut news = |kind: usize, g: &Group, then: Option<&Group>| -> Vec<Vec<(String, u64)>> {
        let whole = old.as_ref().is_some_and(|old| old.cover[kind].whole())
            && (told.cover[kind].whole() || live <= window.from);
        let Some(then) = then.filter(|_| whole) else {
            return Vec::new();
        };
        let mut names = |n: usize| {
            looked += g.places[n].distinct + then.places.get(n).map_or(0, |p| p.distinct);
            match looked <= LOOKED {
                true => g.new_names(n, then),
                false => Vec::new(),
            }
        };
        (0..g.places.len()).map(&mut names).collect()
    };
    let mut groups: Vec<SaidGroup> = Vec::new();
    for part in &mut told.parts {
        for g in std::mem::take(&mut part.groups) {
            let earlier = before.remove(&g.id).map(|(_, g)| g);
            let kind = match g.raised || earlier.as_ref().is_some_and(|e| e.raised) {
                true => CRASHED,
                false => kind(g.level),
            };
            let new = news(kind, &g, earlier.as_ref());
            let state = state(kind, g.since, earlier.as_ref().map_or(0, |e| e.count));
            let then = then(kind, earlier.as_ref());
            let bars = told.cover[kind].bars(window, &g.buckets);
            let mut g = shown(g, &part.entries, &part.lines, state, bars, then);
            for (hole, new) in g.holes.iter_mut().zip(new) {
                hole.new = values(new);
            }
            groups.push(g);
        }
    }
    // What was said before and isn't any more.
    for (n, g) in before.into_values() {
        let kind = if g.raised { CRASHED } else { kind(g.level) };
        if let Some(old) = &old
            && state(kind, 0, g.count) == SaidState::Gone
        {
            let part = &old.parts[n];
            let then = then(kind, Some(&g));
            let bars = told.cover[kind].bars(window, &[0; BUCKETS]);
            let mut g = shown(g, &part.entries, &part.lines, SaidState::Gone, bars, then);
            g.count = 0;
            groups.push(g);
        }
    }
    let rank = |g: &SaidGroup| {
        let state = match g.state {
            SaidState::New => 0,
            SaidState::Gone => 3,
            _ if g.holes.iter().any(|h| !h.new.is_empty()) => 1,
            SaidState::More | SaidState::Same | SaidState::Unknown => 2,
        };
        let level = match g.level {
            LogLevel::Error => 0,
            LogLevel::Warn => 1,
            LogLevel::Info => 2,
            LogLevel::Debug => 3,
        };
        (state, level, std::cmp::Reverse(g.count))
    };
    groups.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id)));
    let mut size = 0;
    let keep = groups
        .iter()
        .take(GROUPS)
        .take_while(|g| {
            size += weight(g);
            size <= ANSWER
        })
        .count();
    let left = groups.split_off(keep);
    let rest = (!left.is_empty()).then(|| Rest {
        groups: left.len() as u64,
        lines: left.iter().map(|g| g.count).sum(),
    });
    let whole = |cover: &[Cover; 3]| Whole {
        problems: cover[CRASHED].whole(),
        others: cover[OTHERS].whole(),
    };
    let partly = old.as_ref().and_then(|old| match whole(&old.cover) {
        Whole { others: true, problems: true } => None,
        Whole { problems: true, .. } => Some("Every warning and error from before this version was read, and a part of the other lines: what is unknown may have been said before."),
        _ => Some("The log from before this version was read in part: what is unknown may have been said before."),
    });
    let kinds = [PROBLEMS, CRASHED, OTHERS].into_iter();
    let capped = kinds.map(|kind| (kind, &told.cover[kind]));
    let mut capped = capped.filter(|(_, c)| !c.whole());
    let capped = capped.next().map(|(kind, cover)| {
        let reason = cover.stop.as_ref();
        let stop = Stop {
            at: cover.since(window),
            reason: reason.map_or(CapReason::Lines, |s| s.reason),
            error: reason.and_then(|s| s.error.clone()),
        };
        stop.told(asked.level != Some(LogLevel::Error), kind)
    });
    Said {
        total: match &capped {
            None => Some(told.read),
            // iii cloud counts by its own levels.
            Some(_) => asked.total.map(|total| total.max(told.read)),
        },
        read: told.read,
        whole: whole(&told.cover),
        capped,
        compared: compared.version.map(|v| Compared {
            deployment_id: v.id,
            number: v.number,
            live_at: v.live.map(stamp),
            from: compared.window.map(|w| stamp(w.from)),
            to: compared.window.map(|w| stamp(w.to)),
            read: old.as_ref().map_or(0, |old| old.read),
            whole: old.as_ref().map(|old| whole(&old.cover)),
            unknown: compared.unknown,
            partly: partly.map(str::to_owned),
        }),
        groups,
        rest,
        unhidden: asked.unhidden,
        newest: None,
    }
}

/// About how many bytes a sentence takes in the answer.
fn weight(g: &SaidGroup) -> usize {
    let values: usize = g
        .holes
        .iter()
        .flat_map(|h| h.values.iter().chain(&h.new))
        .map(|v| v.value.len() + 24)
        .sum();
    400 + g.say.len() + values + g.sample.text.len() + g.sample.body.as_ref().map_or(0, String::len)
}

fn values(values: Vec<(String, u64)>) -> Vec<HoleValue> {
    let told = values.into_iter();
    told.map(|(value, count)| HoleValue { value, count })
        .collect()
}

fn shown(
    g: Group,
    entries: &[Entry],
    lines: &[Line],
    state: SaidState,
    buckets: Vec<Option<u64>>,
    before: Option<Before>,
) -> SaidGroup {
    let entry = &entries[g.sample];
    let line = &lines[entry.line];
    SaidGroup {
        id: g.id,
        say: Sentence::say(&g.template),
        holes: g
            .places
            .into_iter()
            .map(|p| Hole {
                kind: p.kind.into(),
                values: values(p.values),
                distinct: p.distinct,
                min: p.min,
                max: p.max,
                new: Vec::new(),
            })
            .collect(),
        worker: g.worker,
        source: g.source,
        level: g.level.into(),
        raised: g.raised,
        count: g.count,
        first: stamp(g.first),
        last: stamp(g.last),
        buckets,
        state,
        sample: Sample {
            at: stamp(line.at),
            text: written(entry, line, 1_000),
            body: body(entry),
            trace_id: line.trace.clone(),
        },
        before,
    }
}

/// The line as it was written; a trace's, what went wrong.
fn written(entry: &Entry, line: &Line, max: usize) -> String {
    if line.text.starts_with('{') && !line.text.contains('\n') {
        cut(&sentence::clean(&line.text, max + 4), max)
    } else {
        cut(&entry.text, max)
    }
}

fn body(entry: &Entry) -> Option<String> {
    (!entry.body.is_empty()).then(|| cut(&entry.body.join("\n"), 4_000))
}

// ── The lines of one sentence ───────────────────────────────────────────────────────────────────

/// Where an answer ended: that many lines of that moment were told. `.l` after it: the sentence was found among
/// the lines of its own level, so the others need not be read.
fn cursor(text: &str) -> Option<(i64, usize, bool)> {
    let own = text.strip_suffix(".l");
    let (at, told) = own.unwrap_or(text).split_once('.')?;
    let digits = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|c| c.is_ascii_digit())
    };
    (digits(at, 19) && digits(told, 6))
        .then(|| Some((at.parse().ok()?, told.parse().ok()?, own.is_some())))
        .flatten()
}

/// `iii-cloud::logs::lines`.
pub async fn lines(ctx: &Arc<Ctx>, request: SaidLinesRequest) -> Res<SaidLines> {
    lines_within(ctx, request, ctx.secs(SECONDS)).await
}

/// What a call looks through for the lines of one sentence.
struct Sought {
    lines: Vec<Line>,
    entries: Vec<Entry>,
    /// The warnings and errors by themselves, when there are other lines among them: that is how they
    /// were folded where not every other line was read.
    problems: Vec<Entry>,
    /// Since when, if there was no time for all of them.
    cut: Option<i64>,
}

impl Sought {
    /// Folding is work for a thread of its own.
    async fn new(mut lines: Vec<Line>, loose: bool, until: std::time::Instant) -> Res<Self> {
        tokio::task::spawn_blocking(move || {
            crash::raise(&mut lines, if loose { Among::Found } else { Among::All });
            let (entries, cut) = entry::entries_until(&lines, loose, Some(until));
            let (at, loud): (Vec<usize>, Vec<Line>) = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.level >= Level::Warn)
                .map(|(at, l)| (at, l.clone()))
                .unzip();
            let mut problems = Vec::new();
            if loud.len() < lines.len() {
                problems = entry::entries_until(&loud, loose, Some(until)).0;
                problems.iter_mut().for_each(|e| e.line = at[e.line]);
            }
            Sought {
                lines,
                entries,
                problems,
                cut,
            }
        })
        .await
        .map_err(|_| CloudError::new("INTERNAL", "The log could not be folded."))
    }

    /// The entries that say `wanted`, the newest first.
    fn say(&self, wanted: &str) -> Vec<&Entry> {
        let says = |e: &&Entry| group::id_of(&self.lines[e.line], e) == wanted;
        let mut all: Vec<&Entry> = self.entries.iter().filter(says).collect();
        let known: std::collections::HashSet<usize> = all.iter().map(|e| e.line).collect();
        let alone = self.problems.iter().filter(says);
        all.extend(alone.filter(|e| !known.contains(&e.line)));
        all.sort_by_key(|e| std::cmp::Reverse(e.line));
        all
    }
}

/// `lines`, in at most `limit`.
pub async fn lines_within(ctx: &Ctx, request: SaidLinesRequest, limit: Duration) -> Res<SaidLines> {
    let limits = Limits::new(limit);
    let (window, query) = asked(
        &request.from,
        &request.to,
        request.worker.as_deref(),
        request.search.as_deref(),
    )?;
    let wanted = request.group.clone();
    if wanted.len() != 16 || !wanted.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(CloudError::invalid("group is not the id of a sentence"));
    }
    let (at, told, own) = match request.cursor.as_deref().map(cursor) {
        None => (window.to, 0, false),
        Some(Some(found)) if window.from <= found.0 && found.0 <= window.to => found,
        Some(_) => return Err(CloudError::invalid("cursor is not one this worker gave")),
    };
    let _turn = turn(ctx, limits.read).await?;
    let known = known(ctx, &request.environment_id, limits.read).await?;
    let until = (limits.read, limits.read);
    let reader = Reader::new(ctx, &known.place, query, known.secrets, until);
    let loose = request.search.is_some();
    // Two seconds more: the frames of the first trace come after it.
    let newest = Window {
        from: window.from,
        to: at.saturating_add(2 * SECOND).min(window.to),
    };
    let mut level = request.level;
    let (sought, stop) = loop {
        let enough = (wanted.as_str(), at, LINES + told + 1);
        let (mut sought, mut stop) =
            seek(&reader, newest, level, enough, loose, limits.before).await?;
        let read = Window {
            from: stop.as_ref().map_or(window.from, |s| s.at),
            ..newest
        };
        if level >= Some(LogLevel::Warn) && !read.is_empty() {
            // A crash that iii cloud gave no level isn't among them.
            let mut crashes = reader.crashed(read).await;
            if !crashes.lines.is_empty() {
                oldest(&mut crashes.lines);
                let mut lines = sought.lines;
                lines.append(&mut crashes.lines);
                group::in_order(&mut lines);
                sought = Sought::new(lines, loose, limits.before).await?;
            }
            // They matter only for a sentence that isn't found without them.
            let gap = crashes.gaps.iter().map(|g| g.to).max();
            let gap = gap.filter(|_| sought.say(&wanted).is_empty());
            if let Some(at) = gap.max(sought.cut) {
                let reason = crashes.stop.map_or(CapReason::Time, |s| s.reason);
                stop = Some(Stop::new(at, reason));
            }
        }
        // A trace may have its cause on a line of another level: then it is found among all of them.
        let missing = !own && sought.say(&wanted).is_empty();
        if stop.is_none() && level >= Some(LogLevel::Warn) && missing {
            level = None;
            continue;
        }
        break (sought, stop);
    };
    let mut skip = told;
    let mut found = Vec::new();
    let mut more = false;
    let mut last: Option<(i64, usize)> = None;
    for entry in sought.say(&wanted) {
        let line = &sought.lines[entry.line];
        if line.at > at || !window.holds(line.at) {
            continue;
        }
        if line.at == at && skip > 0 {
            skip -= 1;
            continue;
        }
        if found.len() == LINES {
            more = true;
            break;
        }
        last = Some(match last {
            Some((l, n)) if l == line.at => (l, n + 1),
            _ => (line.at, if line.at == at { told + 1 } else { 1 }),
        });
        found.push(SaidLine {
            at: stamp(line.at),
            text: written(entry, line, 4_000),
            body: body(entry),
            level: entry.level.into(),
            worker: line.worker.clone(),
            group: line.group.clone(),
            deployment_id: line.deployment.clone(),
            trace_id: line.trace.clone(),
        });
    }
    // Read again from where it stopped, or from the same place when it got no further.
    let next = if more {
        last
    } else {
        stop.as_ref().map(|s| match last {
            Some((l, n)) if l <= s.at => (l, n),
            _ if s.at < at => (s.at, 0),
            _ => (at, told),
        })
    };
    let capped = stop.filter(|_| !more);
    let own = own || level >= Some(LogLevel::Warn) && !found.is_empty();
    let own = if own { ".l" } else { "" };
    Ok(SaidLines {
        lines: found,
        cursor: next.map(|(at, n)| format!("{at}.{n}{own}")),
        capped: capped.map(|s| s.told(false, PROBLEMS)),
        unhidden: known.unhidden,
    })
}

/// The lines of `window`, from the newest back, until enough of those until `at` say `wanted`; and where
/// that stopped, when it isn't the window's beginning.
async fn seek(
    reader: &Reader<'_>,
    window: Window,
    level: Option<LogLevel>,
    (wanted, at, enough): (&str, i64, usize),
    loose: bool,
    until: std::time::Instant,
) -> Res<(Sought, Option<Stop>)> {
    let mut left = window;
    let mut lines: Vec<Line> = Vec::new();
    // A few lines first: a sentence said often is on the first pages.
    let mut room = 2_000;
    let mut more = [6_000, SOUGHT - 8_000].into_iter();
    loop {
        let least = Room {
            lines: room,
            bytes: BYTES,
        };
        let part = match reader.window(left, Which::Level(level), least).await {
            Ok(part) => part,
            Err(e) if lines.is_empty() => return Err(e),
            Err(e) => Read {
                stop: Some(Stop {
                    at: left.to,
                    reason: CapReason::Failed,
                    error: Some(e),
                }),
                ..Read::default()
            },
        };
        // Oldest first, before what was read already.
        let mut older = part.lines;
        older.reverse();
        older.append(&mut lines);
        lines = older;
        group::in_order(&mut lines);
        let sought = Sought::new(lines, loose, until).await?;
        if let Some(at) = sought.cut {
            return Ok((sought, Some(Stop::new(at, CapReason::Time))));
        }
        let full = part.stop.as_ref().filter(|s| s.reason == CapReason::Lines);
        let said = |e: &&&Entry| sought.lines[e.line].at <= at;
        match (full, more.next()) {
            (Some(stop), Some(next)) if sought.say(wanted).iter().filter(said).count() < enough => {
                left.to = stop.at;
                room = next;
                lines = sought.lines;
            }
            _ => return Ok((sought, part.stop)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gap(from: i64, to: i64, page: i64) -> Gap {
        Gap {
            window: Window { from, to },
            page,
        }
    }

    /// The windows, oldest first, and that none overlaps another.
    fn apart(all: &[Gap]) -> Vec<(i64, i64)> {
        let mut all: Vec<(i64, i64)> = all.iter().map(|g| (g.window.from, g.window.to)).collect();
        all.sort_unstable();
        assert!(all.windows(2).all(|w| w[0].1 <= w[1].0), "{all:?}");
        assert!(all.iter().all(|(from, to)| from < to), "{all:?}");
        all
    }

    #[test]
    fn a_log_there_is_room_for_is_cut_into_pages_and_a_longer_one_into_pieces_all_over_it() {
        // Ten pages, and room for more: all of it, each piece less than a page.
        let mut gaps = vec![gap(0, 1_000, 100)];
        let cut = pieces(&mut gaps, 40);
        assert!(gaps.is_empty());
        let all = apart(&cut);
        assert_eq!((all[0].0, all[all.len() - 1].1), (0, 1_000));
        assert_eq!(all.iter().map(|(f, t)| t - f).sum::<i64>(), 1_000);
        assert!(all.iter().all(|(f, t)| t - f <= 100), "{all:?}");
        // A thousand pages, room for sixteen: pieces of one length, over all of it.
        let mut gaps = vec![gap(0, 160_000, 160)];
        let cut = pieces(&mut gaps, 16);
        assert!(gaps.is_empty());
        assert!(apart(&cut).iter().all(|(f, t)| t - f == 10_000));
        // Wherever it is stopped, what was read isn't all of one end.
        let first: Vec<i64> = cut[..4].iter().map(|g| g.window.from / 40_000).collect();
        let mut quarters = first.clone();
        quarters.sort_unstable();
        assert_eq!(quarters, [0, 1, 2, 3], "{first:?}");
        // Several gaps share it by their length; those there is no room for stay.
        let mut gaps = vec![gap(0, 10, 1), gap(100, 1_100, 1), gap(2_000, 5_000, 1)];
        let cut = pieces(&mut gaps, 4);
        assert_eq!(cut.len(), 4);
        let left = gaps.iter().chain(&cut).cloned().collect::<Vec<_>>();
        let all = apart(&left);
        assert_eq!(all.iter().map(|(f, t)| t - f).sum::<i64>(), 4_010);
        assert_eq!(gaps.len(), 1);
        // No shorter than a moment.
        let mut gaps = vec![gap(0, 3, 1)];
        assert_eq!(pieces(&mut gaps, 50).len(), 3);
    }

    #[test]
    fn a_count_of_what_was_not_read_is_none_unless_something_was_found() {
        let window = Window { from: 0, to: 240 };
        let mut counts = [0; BUCKETS];
        (counts[2], counts[20]) = (3, 5);
        let mut cover = Cover::default();
        assert_eq!(cover.bars(window, &counts)[0], Some(0));
        assert_eq!(cover.since(window), 0);
        // Up to 45 nothing was read, but for what was found; the part from 40 on is not whole.
        cover.gaps = vec![Window { from: 0, to: 45 }];
        let bars = cover.bars(window, &counts);
        assert_eq!(bars[..6], [None, None, Some(3), None, None, Some(0)]);
        assert_eq!((bars[20], cover.since(window)), (Some(5), 45));
        // A gap that ends where a part begins isn't in it.
        cover.gaps = vec![Window { from: 10, to: 20 }, Window { from: 239, to: 240 }];
        let bars = cover.bars(window, &counts);
        let none: Vec<usize> = (0..BUCKETS).filter(|n| bars[*n].is_none()).collect();
        assert_eq!((none, cover.since(window)), (vec![1, 23], 240));
    }
}
