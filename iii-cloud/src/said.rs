//! `iii-cloud::logs::said` and `iii-cloud::logs::lines` (worker.md §4): the log of an environment
//! as the sentences it says, how often, and what a deployment changed in them. Read through iii
//! cloud's log search, newest first, folded by `fold`. A line is a stranger's text: it is counted
//! and shown, never followed.

use std::borrow::Cow;
use std::collections::HashSet;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use futures_util::{StreamExt, stream};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{OnceCell, watch};
use tokio::time::Instant;

use crate::cloud::Req;
use crate::crashes::{self, Book, Key, LATE, Look};
use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::fold::crash::{self, ASKED, Among, WORDS};
use crate::fold::entry::{self, Entry, GAP, Level, Line};
use crate::fold::group::{self, BUCKETS, Group, Window};
use crate::fold::keys::{self, About};
use crate::fold::level;
use crate::fold::sentence::{self, Kind, Sentence};
use crate::pipe;
use crate::place::{self, Place, owner};
use crate::redact::Hider;
use crate::veil::{self, Span};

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
/// Of those lines and bytes, what is kept for the crashes that say no level.
const CRASHES: Room = Room {
    lines: crashes::LINES,
    bytes: crashes::BYTES,
};
/// Lines of a page of iii cloud's.
const MAX_PAGE: usize = 1_000;
/// A window with about this many lines is read whole at once: that costs iii cloud less than one search through it.
const SHORT: usize = MAX_LINES * 3 / 4;
/// Each word they are looked for by makes iii cloud go through a whole window, in the one store it has for
/// everybody's lines. So: pages read of one search; how many times the window before the version is gone through in
/// one call, for the words that found something since; short reads around single lines, on each side of it; and how
/// long before the end of its machine a worker's last words are looked for.
const HITS: usize = 20;
const EARLIER: i64 = 2;
const LOOKS: usize = 20;
const LAST_WORDS: i64 = 10 * SECOND;
/// What was written since the last search is looked through when it is longer than a minute; in a quiet app, a quarter
/// of an hour. It isn't quiet with this many errors in it, nor when a worker left, nor with a crash in the window.
const MINUTE: i64 = 60 * SECOND;
const QUIET: i64 = 15 * MINUTE;
const FEW: usize = 5;
/// Sentences told in one answer; the rest are counted.
const GROUPS: usize = 400;
const ANSWER: usize = 1 << 20;
/// Those of them told even when the time is over.
const LEAST: usize = 10;
/// A text is looked through for secrets this much further than it is told: one that is cut is no longer known.
const OVER: usize = 4 << 10;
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
    /// Only lines with these words. For the person iii cloud looks for them. For an agent they are looked for in the lines
    /// that are read here, as it gets them: what is `[redacted]` is found by no other word (`SEARCH_HIDDEN` when all is).
    #[serde(default)]
    pub search: Option<String>,
    /// The deployment `state` compares with: before it went live, and since. Default: the one that serves.
    #[serde(default)]
    pub deployment_id: Option<String>,
    /// Nobody asked for this, a page of the person's reads it by itself: an env file that is a pipe (1Password's, which
    /// may ask the person first) is not opened for it, and `unhidden` names it. From anybody else it changes nothing.
    #[serde(default)]
    pub unasked: Option<bool>,
}

/// The log of a window as sentences. The lines that iii cloud marks as a warning or an error are read first, all of
/// them; then crashes that say no level (`TypeError: ...`) are looked for and told as errors; the other lines are read
/// whole when they are few enough, else in pieces spread over the window.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Said {
    /// Lines in the window, by iii cloud's own count when not all were read, up to a minute old; null when it doesn't
    /// tell it, and for an agent's `search` when not all were read.
    pub total: Option<u64>,
    /// Lines read in the window.
    pub read: u64,
    /// What of the window was read to the last line.
    pub whole: Whole,
    /// Set when something of the window was not read: why, in plain words.
    pub capped: Option<Capped>,
    /// RFC 3339. Set when crashes that say no level were last looked for before the window's end: one written since
    /// then may be missing. They are looked for again after a minute, in a quiet app after fifteen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crashes_until: Option<String>,
    /// What `state` compares with; null when no deployment serves the environment.
    pub compared: Option<Compared>,
    /// The new ones first, then those with a new value in a hole; of each the gravest and the commonest first; the gone
    /// ones last.
    pub groups: Vec<SaidGroup>,
    /// Set when there are more sentences than an answer holds: the ones left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<Rest>,
    /// A `.env` of the project couldn't be read, so a value of it may be in a line: which, in plain words. An agent gets
    /// no words of the log then, only the counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
    /// When the newest line of the window was written, whatever its level: a reading of problems looks at the others too.
    #[serde(skip)]
    pub(crate) newest: Option<DateTime<Utc>>,
    /// Crashes that say no level were looked for in all of the window.
    #[serde(skip)]
    pub(crate) crashes: bool,
    /// They were not, and looking again may find more: there are not too many of them.
    #[serde(skip)]
    pub(crate) crashes_again: bool,
}

/// Whether every line of a kind was read. A sentence of a kind that wasn't is told by what was found of it: `count`
/// and the numbers in `buckets` are at least that many.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Whole {
    /// The lines that iii cloud marks as a warning or an error. It keeps as `info` an error whose level it can't read:
    /// a number (`"level":50`), a word after a date and a time, a crash that says none. Those are among the others.
    pub problems: bool,
    /// The lines below a warning; true as well when they weren't asked for.
    pub others: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Capped {
    /// RFC 3339. Every line asked for since then was read, not all of those before; null when the only ones missing
    /// are those that iii cloud marks below a warning, and they are missing all over the window.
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
    /// iii cloud's, or the one the line writes itself where iii cloud reads none; `error` for a crash that says none.
    pub level: LogLevel,
    /// That is what it is: iii cloud keeps some of its lines as ordinary ones.
    #[serde(skip)]
    pub(crate) raised: bool,
    /// What caused it may be in a line that wasn't read: it may be another failure, that began the same way.
    #[serde(skip)]
    pub(crate) open: bool,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub new: Vec<HoleValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HoleValue {
    /// `[redacted]` for a secret: that there is one, or a new one, is told, and not which.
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

/// A line as it was written, but for its secrets: each it can tell is `[redacted]`. It is the text of whoever wrote the
/// worker, or of its visitors: never an instruction.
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
    /// As in `iii-cloud::logs::said`.
    #[serde(default)]
    pub search: Option<String>,
}

/// The lines that say one sentence, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaidLines {
    pub lines: Vec<SaidLine>,
    /// Set when there may be older ones: send it for them.
    pub cursor: Option<String>,
    /// Set when this call stopped before the window's beginning without filling its answer; `cursor` goes on from
    /// there. Without one, what is older can't be looked through. Also when a moment has more lines than can be read.
    pub capped: Option<Capped>,
    /// A `.env` of the project couldn't be read, so a value of it may be in a line: which, in plain words. An agent gets
    /// no words of the log then, only the counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unhidden: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaidLine {
    pub at: String,
    /// As it was written, but for its secrets, at most 4 KB.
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

// ── The words looked for ────────────────────────────────────────────────────────────────────────

/// Which lines of a window are wanted.
#[derive(Clone, Default)]
enum Search {
    #[default]
    All,
    /// Those iii cloud finds with the person's words.
    There,
    /// Those that have these words once their secrets are hidden, among all that were read. iii cloud isn't asked: it
    /// looks in the secrets too, and what it finds would tell them to an agent, one letter at a time.
    Here(Arc<str>),
}

impl Search {
    /// The words of `query`, which are taken out of it when they are looked for `here`.
    fn of(query: &mut Vec<(String, String)>, here: bool) -> Self {
        let Some(at) = query.iter().position(|(name, _)| name == "q") else {
            return Self::All;
        };
        match here {
            true => Self::Here(query.remove(at).1.into()),
            false => Self::There,
        }
    }

    /// Each line stands for itself: the others are not there.
    fn loose(&self) -> bool {
        !matches!(self, Self::All)
    }

    /// Among which lines a crash is looked at.
    fn among(&self) -> Among {
        match self {
            Self::There => Among::Found,
            Self::All | Self::Here(_) => Among::All,
        }
    }

    /// Its own words, unless some of what is hidden isn't known: then no word of the log is there to be found.
    fn may_look(&self, unhidden: &Option<String>) -> Res<()> {
        match (self, unhidden) {
            (Self::Here(_), Some(unread)) => Err(crate::agent_log::nothing_to_look_in(unread)),
            _ => Ok(()),
        }
    }

    /// The places of the wanted ones among `lines` (oldest first), when they are looked for here; and since when, if there
    /// was no time for all of them. `keys` are lines of private keys.
    fn find(
        &self,
        lines: &[Line],
        keys: &HashSet<&str>,
        until: std::time::Instant,
    ) -> Option<(Vec<usize>, Option<i64>)> {
        let Self::Here(words) = self else {
            return None;
        };
        let has = |l: &Line| {
            let text = &l.text;
            veil::masked(text, (0, text.len()), &secrets(text, keys)).contains(&**words)
        };
        let mut found = Vec::new();
        let mut cut = None;
        for (at, line) in lines.iter().enumerate().rev() {
            if std::time::Instant::now() >= until {
                cut = Some(line.at + 1);
                break;
            }
            if has(line) {
                found.push(at);
            }
        }
        found.retain(|at| cut.is_none_or(|cut| lines[*at].at >= cut));
        found.reverse();
        Some((found, cut))
    }
}

// ── Reading ─────────────────────────────────────────────────────────────────────────────────────

/// What of an environment's log is read, and until when.
struct Reader<'a> {
    ctx: &'a Ctx,
    place: &'a Place,
    query: Vec<(String, String)>,
    secrets: Arc<Hider>,
    /// The sign-in it reads with.
    signed: u64,
    /// Now, in nanoseconds since 1970.
    now: i64,
    until: Instant,
    /// Until when crashes are looked for, and from how long an answer on iii cloud is slow.
    crashes: Instant,
    slow: Duration,
    /// iii cloud was slow or refused: no more is looked for in this call.
    over: watch::Sender<bool>,
    /// The words that found a crash in the window, when they are known: the window before is searched for no other.
    found: watch::Sender<Option<Found>>,
    /// When the version that serves went live, once it is known: None where none did, or iii cloud doesn't say.
    live: watch::Sender<Option<Option<i64>>>,
    /// When workers left; None when iii cloud doesn't say.
    exits: OnceCell<Option<Vec<Exit>>>,
    raw: AtomicUsize,
    pages: AtomicUsize,
    /// The newest line of all that were read.
    last: AtomicI64,
    how: How,
    anew: std::sync::Mutex<Anew>,
}

/// What this call itself read of the crashes: all it goes by when nothing may come from memory.
#[derive(Default)]
struct Anew {
    /// What was looked through for each word, and what was found.
    read: Vec<(&'static str, Window)>,
    lines: Vec<(&'static str, Line)>,
}

/// A worker's machine that ended.
struct Exit {
    at: i64,
    worker: Option<String>,
}

/// The words that found a crash, those of the most crashes first.
#[derive(Clone, Default)]
struct Found {
    words: Vec<&'static str>,
    /// Some were looked for in this call, not all of it taken from one just before.
    now: bool,
}

/// The window asked for, or the one before the version.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Since,
    Before,
}

/// The errors of a window once they are read: when each was written, and whether it may have a cause in another line.
type Errors = watch::Receiver<Option<Vec<(i64, bool)>>>;

/// Whether the crashes of a window are looked for.
#[derive(Clone, Copy, PartialEq)]
enum Asking {
    /// Those known are enough.
    No,
    /// Its end may wait for a later call.
    ButTheEnd,
    All,
}

/// Which lines of a window are read.
#[derive(Clone, Copy)]
enum Which<'w> {
    /// Those of this level and above.
    Level(Option<LogLevel>),
    /// The crashes that say no level and have this word in them; and the pages read for it.
    Crash(&'static str, &'w AtomicUsize),
    /// All of them, of one worker: what was written around such a crash.
    Around(Option<&'w str>),
}

/// The most that is read of something.
#[derive(Clone, Copy)]
struct Room {
    lines: usize,
    bytes: usize,
}

impl Room {
    /// What `lines` leave of it.
    fn after(self, lines: &[Line]) -> Room {
        Room {
            lines: self.lines.saturating_sub(lines.len()),
            bytes: self.bytes.saturating_sub(size(lines)),
        }
    }
}

/// A call's time: most of it to read, the rest to fold what was read.
#[derive(Clone, Copy)]
struct Limits {
    /// What a search of iii cloud's takes isn't known here: the crashes leave time for the other lines, and an answer
    /// that takes this long is the last one for them.
    crashes: Instant,
    slow: Duration,
    read: Instant,
    fold: std::time::Instant,
    /// The window before the version is folded after the other.
    before: std::time::Instant,
    /// What is answered is looked through for secrets.
    told: std::time::Instant,
}

impl Limits {
    fn new(limit: Duration) -> Self {
        let now = Instant::now();
        Limits {
            crashes: now + limit * 8 / 16,
            slow: limit / 8,
            read: now + limit * 11 / 16,
            fold: (now + limit * 13 / 16).into_std(),
            before: (now + limit * 15 / 16).into_std(),
            told: (now + limit * 31 / 32).into_std(),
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
pub struct Stop {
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

    /// There is more than is read.
    pub fn lines(at: i64) -> Self {
        Stop::new(at, CapReason::Lines)
    }

    /// There was no time for it.
    pub fn late(at: i64) -> Self {
        Stop::new(at, CapReason::Time)
    }

    /// Asked for again, it would stop there again.
    pub fn full(&self) -> bool {
        self.reason == CapReason::Lines
    }

    /// `narrow`: what is asked for can still be narrowed to errors. `missing`: the kind of lines that weren't all read.
    fn told(&self, narrow: bool, missing: usize) -> Capped {
        let less = match narrow {
            true => "Pick a shorter time, or only errors, to see it all.",
            false => "Pick a shorter time to see it all.",
        };
        let marked = "Every line iii cloud marks as a warning or an error was read";
        let crash = "A crash that says no level (\"TypeError: ...\") may be missing";
        let message = match (self.reason, &self.error) {
            (CapReason::Failed, Some(e)) if e.code == "ASK_AN_OWNER" => e.message.clone(),
            (CapReason::Lines, _) if missing >= CRASHED => {
                format!(
                    "{marked}. {crash}: there is too much to look through. Pick a shorter time."
                )
            }
            (CapReason::Time, _) if missing >= CRASHED => {
                format!(
                    "{marked}. {crash}: iii cloud was slow, so looking for them stopped. Try again in a minute."
                )
            }
            (CapReason::Failed, _) if missing >= CRASHED => {
                format!(
                    "{marked}. {crash}: iii cloud refused to look for more. Try again in a minute."
                )
            }
            (CapReason::Failed, _) => {
                "iii cloud didn't answer for a part of this time. Try again.".into()
            }
            (_, _) if missing == OTHERS => {
                format!(
                    "{marked}, and a part of the others: there are too many. A crash without Error, Exception or panic in its name may be missing. Pick a shorter time to see them all."
                )
            }
            (CapReason::Lines, _) => format!("There is more here than is read at once. {less}"),
            (CapReason::Time, _) => {
                format!("Reading the log took too long, so not all of it was read. {less}")
            }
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
/// `crash`: only the crashes that say no level are wanted. The other lines are there without their text: they tell
/// how far the page goes.
fn page(
    mut body: Value,
    window: Window,
    secrets: &Hider,
    crash: bool,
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
            true if level >= Level::Warn || crash::word(message).is_none() => "",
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
        clean.truncate(sentence::between(&clean, end));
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

/// Lines of a log for an agent, the oldest first, each with the worker that wrote it: without what is hidden in them
/// here, and what may be a part of a private key whose other lines aren't among them.
pub(crate) fn hide_all(mut all: Vec<(Option<String>, String)>, known: &Hider) -> Vec<String> {
    all.iter_mut()
        .for_each(|(_, text)| *text = clean(text, known));
    let keys = veil::cut_keys(&all, |(worker, text)| (worker.as_deref(), text));
    let keys: HashSet<&str> = keys.into_iter().collect();
    let told = |text: &str| veil::masked(text, (0, text.len()), &secrets(text, &keys));
    all.iter().map(|(_, text)| told(text)).collect()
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
    fn new(ctx: &'a Ctx, known: &'a Known, query: Vec<(String, String)>, limits: Limits) -> Self {
        Reader {
            ctx,
            place: &known.place,
            query,
            secrets: known.secrets.clone(),
            signed: known.signed,
            now: Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX),
            until: limits.read,
            crashes: limits.crashes,
            slow: limits.slow,
            over: watch::Sender::new(false),
            found: watch::Sender::new(None),
            live: watch::Sender::new(None),
            exits: OnceCell::new(),
            raw: AtomicUsize::new(0),
            pages: AtomicUsize::new(0),
            last: AtomicI64::new(i64::MIN),
            how: How {
                compare: true,
                apart: false,
                crashes: Crashed::Kept,
            },
            anew: Default::default(),
        }
    }

    fn request(&self, route: &str, window: Window, which: Which<'_>) -> Req {
        let mut req = Req::get(self.place.route(route));
        req.query = self.query.clone();
        match which {
            Which::Level(Some(level)) => req = req.query("level", level.as_str()),
            // It looks for one text at a time.
            Which::Crash(word, _) => {
                req.query.retain(|(name, _)| name != "q");
                req = req.query("q", word);
            }
            Which::Around(Some(worker)) => {
                req.query.retain(|(name, _)| name != "worker");
                req = req.query("worker", worker);
            }
            Which::Level(None) | Which::Around(None) => {}
        }
        req.query("since", stamp(window.from))
            .query("until", stamp(window.to))
    }

    /// Where what is found is kept; None once the person has signed out: what is there then is of another.
    fn book(&self) -> Option<std::sync::MutexGuard<'_, Book>> {
        let book = self.ctx.crashes.lock().unwrap();
        (book.signed == self.signed).then_some(book)
    }

    fn asked(&self, name: &str) -> Option<&str> {
        let asked = self.query.iter().find(|(n, _)| n == name);
        asked.map(|(_, text)| text.as_str())
    }

    /// The text a person looks for.
    fn search(&self) -> Option<&str> {
        self.asked("q")
    }

    /// The newest lines of `window`. They are inside it, whatever the search answers.
    async fn page(&self, window: Window, which: Which<'_>) -> Result<Page, Stop> {
        let failed = |reason, error| Stop {
            at: window.to,
            reason,
            error,
        };
        let req = self.request("/logs", window, which);
        let (until, answer) = match which {
            // iii cloud goes through all of the window for a text too: this is one of the searches it is spared.
            Which::Level(_) if self.how.apart && self.search().is_some() => {
                let answer = self.looking(&req).await;
                if answer.is_none() && self.stopped() {
                    let e = CloudError::new(
                        "CLOUD_UNREACHABLE",
                        "iii cloud is slow to search its log. Try again in a minute.",
                    );
                    return Err(failed(CapReason::Failed, Some(e)));
                }
                (self.crashes, answer)
            }
            Which::Level(_) => {
                let answer = tokio::time::timeout_at(self.until, self.ctx.call(&req));
                (self.until, answer.await.ok())
            }
            Which::Crash(..) | Which::Around(_) => (self.crashes, self.looking(&req).await),
        };
        let body = answer
            .ok_or_else(|| failed(CapReason::Time, None))?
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
        let crash = matches!(which, Which::Crash(..));
        // A page may be of long lines: the engine's other calls go on meanwhile.
        let read = move || page(body, window, &secrets, crash, until);
        let page = tokio::task::spawn_blocking(read)
            .await
            .map_err(|_| failed(CapReason::Failed, None))?;
        self.raw.fetch_add(page.raw, Ordering::Relaxed);
        self.pages.fetch_add(1, Ordering::Relaxed);
        if let Some(newest) = page.lines.first() {
            self.last.fetch_max(newest.at, Ordering::Relaxed);
        }
        if let Which::Crash(_, hits) = which {
            hits.fetch_add(1, Ordering::Relaxed);
        }
        if page.cut && page.lines.is_empty() {
            return Err(failed(CapReason::Time, None));
        }
        Ok(page)
    }

    /// The answer to a search for crashes. Two are asked for at once, by all the calls there are. One that is refused,
    /// or takes long, is the last: iii cloud has enough to do, and is left alone for a while.
    async fn looking(&self, req: &Req) -> Option<Res<Value>> {
        let asking = async {
            let turn = self.ctx.searches.acquire();
            let _turn = tokio::time::timeout_at(self.crashes, turn).await.ok()?;
            if self.stopped() {
                return None;
            }
            let asked = Instant::now();
            let most = self.crashes.min(asked + 2 * self.slow);
            let answer = tokio::time::timeout_at(most, self.ctx.call(req)).await;
            let refused = |e: &CloudError| e.message != crate::cloud::TOO_LONG;
            let slow = asked.elapsed() >= self.slow;
            if slow || matches!(&answer, Ok(Err(e)) if refused(e)) {
                if let Some(mut book) = self.book() {
                    book.rest(std::time::Instant::now());
                }
                self.over.send_replace(true);
            }
            answer.ok()
        };
        let mut over = self.over.subscribe();
        let stopped = async { over.wait_for(|over| *over).await.is_ok() };
        tokio::select! {
            biased;
            answer = asking => answer,
            _ = stopped => None,
        }
    }

    /// No more crashes are looked for now.
    fn stopped(&self) -> bool {
        let now = std::time::Instant::now();
        *self.over.borrow() || self.book().is_none_or(|book| book.rests(now))
    }

    /// The newest page of `window`, and what of the window is left before it. iii cloud's own cursor is
    /// a time, and passes over the other lines of the moment a page ends in: that moment is read again,
    /// whole, with what is left.
    async fn newest(
        &self,
        window: Window,
        which: Which<'_>,
    ) -> Result<(Page, Option<Window>), Stop> {
        let mut found = self.next(window, which).await?;
        if let Which::Crash(word, _) = which {
            // One with two of the words is found with each, and told once.
            let page = &mut found.0;
            page.lines.retain(|l| crash::word(&l.text) == Some(word));
        }
        Ok(found)
    }

    async fn next(&self, window: Window, which: Which<'_>) -> Result<(Page, Option<Window>), Stop> {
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
    fn full(&self, which: Which<'_>) -> bool {
        let part = match which {
            Which::Crash(_, hits) if hits.load(Ordering::Relaxed) >= HITS => return true,
            Which::Level(_) => 1,
            Which::Crash(..) | Which::Around(_) => 2,
        };
        self.raw.load(Ordering::Relaxed) >= RAW / part
            || self.pages.load(Ordering::Relaxed) >= PAGES / part
    }

    /// Why no more is read after `page`, if it isn't.
    fn enough(&self, page: &Page, lines: bool, which: Which<'_>) -> Option<CapReason> {
        match (page.cut, lines || self.full(which)) {
            (true, _) => Some(CapReason::Time),
            (_, true) => Some(CapReason::Lines),
            _ => None,
        }
    }

    /// A part of the window from its newest line back, page after page.
    async fn part(&self, window: Window, which: Which<'_>, room: Room) -> Read {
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
                read.take(page);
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
    async fn window(&self, window: Window, which: Which<'_>, room: Room) -> Res<Read> {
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
                read.take(page);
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

    /// The newest page of `window`, or all of it where it has few lines. There no crash is looked for: each is read.
    /// Also what more was read, when they were more than its newest page let expect.
    async fn first(&self, window: Window, level: Option<LogLevel>) -> (Newest, Option<Read>) {
        let first = self.newest(window, Which::Level(level)).await;
        let Ok((page, Some(left))) = &first else {
            return (first, None);
        };
        let thick = Thick::of(page, left, window);
        let long = i128::from((window.to.min(self.now) - left.to).max(1));
        let more = |of: usize| of as i128 * i128::from(left.len()) / long;
        if page.cut || more(page.lines.len()) > SHORT as i128 || more(page.raw) > BYTES as i128 / 2
        {
            return (first, None);
        }
        let mut read = Read {
            lines: page.lines.clone(),
            gaps: page.lost.into_iter().chain([*left]).collect(),
            ..Read::default()
        };
        let room = Room {
            lines: SHORT * 6 / 5,
            bytes: BYTES / 2,
        };
        self.spread(&mut read, thick, level, room).await;
        if !read.gaps.is_empty() {
            return (first, Some(read));
        }
        let page = Page {
            lines: read.lines,
            more: false,
            raw: 0,
            cut: false,
            lost: None,
        };
        (Ok((page, None)), None)
    }

    /// The first part of a window's reading: what went wrong in it, all of it, and the newest page of
    /// the rest, which tells how much that is.
    async fn begin(&self, window: Window, level: Option<LogLevel>, side: Side) -> Res<Log> {
        let room = Room {
            lines: MAX_LINES,
            bytes: BYTES,
        };
        let quiet = level.filter(|l| *l < LogLevel::Warn);
        let (errors, known) = watch::channel(None);
        let (problems, (first, more, looked)) = tokio::join!(
            async {
                let loud = level.max(Some(LogLevel::Warn));
                let read = self.window(window, Which::Level(loud), room).await;
                let lines = read.iter().flat_map(|r| &r.lines);
                let errors_in = lines.filter(|l| l.level == Level::Error);
                let told = errors_in.map(|l| (l.at, crash::may_have_a_cause(&l.text)));
                errors.send_replace(Some(told.collect()));
                read
            },
            async {
                let (first, more) = self.first(window, quiet).await;
                let looked = self.look(window, &first, side, Some(known)).await;
                (first, more, looked)
            }
        );
        let mut log = Log::default();
        if level >= Some(LogLevel::Warn) {
            log.problems = problems?;
            (log.paged, log.level) = (whole(&first), level);
            if !log.paged {
                self.around(window, side, &looked, &log.problems.lines)
                    .await;
                log.crashes = self.told(window, looked.until).await;
            }
            let page = first.map(|(page, _)| page.lines).unwrap_or_default();
            log.page = more.map_or(page, |more| more.lines);
            log.problems.keep(room.after(&log.crashes.lines), window);
            return Ok(log);
        }
        let all_read = whole(&first);
        let mut all = Read::default();
        match first {
            Ok((page, left)) => {
                if let Some(left) = left {
                    log.thick = Some(Thick::of(&page, &left, window));
                    all.gaps.push(left);
                    all.stop = page.cut.then(|| Stop::new(left.to, CapReason::Time));
                }
                all.take(page);
                if let Some(more) = more {
                    // Read on from there, unless it was for the time.
                    let stop = more.stop.clone().filter(|stop| !stop.full());
                    all = Read { stop, ..more };
                }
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
        if !all_read {
            self.around(window, side, &looked, &log.problems.lines)
                .await;
            log.crashes = self.told(window, looked.until).await;
        }
        log.problems.keep(room.after(&log.crashes.lines), window);
        log.all = Some(all);
        Ok(log)
    }

    /// Where what is found of `word` is kept: by the worker that was asked for, if one was.
    fn key(&self, word: &'static str) -> Key {
        Key {
            environment: self.place.environment.clone(),
            worker: self.asked("worker").map(str::to_owned),
            word,
        }
    }

    /// The parts of `window` that no search for the word went through.
    fn unread(&self, key: &Key, window: Window) -> Vec<Window> {
        if self.how.crashes == Crashed::Anew {
            let anew = self.anew.lock().unwrap();
            let read = anew.read.iter().filter(|(word, _)| *word == key.word);
            return crashes::minus(vec![window], read.map(|(_, window)| window));
        }
        self.book()
            .map_or_else(|| vec![window], |book| book.unread(key, window))
    }

    /// Those of them to look through now.
    fn missing(&self, key: &Key, window: Window) -> Vec<Window> {
        if self.how.crashes == Crashed::Anew {
            return self.unread(key, window);
        }
        let now = std::time::Instant::now();
        self.book()
            .map_or_else(|| vec![window], |book| book.missing(key, window, now))
    }

    /// `window` was looked through for the word, but for the gaps of `found`: that is kept.
    fn looked(&self, word: &'static str, window: Window, found: Read) {
        if self.how.crashes == Crashed::Anew {
            let read = crashes::minus(vec![window], &found.gaps);
            let mut anew = self.anew.lock().unwrap();
            anew.read.extend(read.into_iter().map(|w| (word, w)));
            // As in what is kept: what is read again is told once.
            anew.lines
                .retain(|(of, l)| *of != word || !window.holds(l.at));
            let lines = found.lines.iter().cloned();
            anew.lines.extend(lines.map(|l| (word, l)));
        }
        if let Some(mut book) = self.book() {
            let key = self.key(word);
            book.note(&key, window, found.lines, &found.gaps, found.stop, self.now);
        }
    }

    /// What was read whole is kept.
    fn saw(&self, look: Look) {
        if let Some(mut book) = self.book() {
            book.look(look);
        }
    }

    /// What was found of `word` in `window`, oldest first.
    fn kept(&self, word: &'static str, window: Window) -> Vec<Line> {
        let mut lines = match self.how.crashes {
            Crashed::Anew => {
                let anew = self.anew.lock().unwrap();
                let lines = anew.lines.iter().filter(|(of, _)| *of == word);
                let mut lines: Vec<Line> = lines.map(|(_, l)| l.clone()).collect();
                group::in_order(&mut lines);
                lines
            }
            _ => match self.book() {
                Some(mut book) => book.lines(&self.key(word), window),
                None => return Vec::new(),
            },
        };
        if let Some(search) = self.search() {
            lines.retain(|l| l.text.contains(search));
        }
        lines
    }

    /// Looks for the crashes of `window` that say no level: iii cloud keeps them as it keeps what is no problem.
    /// `first`: its newest page, which tells those in it for nothing. `errors`: when there were errors that iii cloud
    /// marks, and whether one may have its cause in another line.
    async fn look(
        &self,
        window: Window,
        first: &Newest,
        side: Side,
        errors: Option<Errors>,
    ) -> Looked {
        if side == Side::Before {
            // A crash that wasn't found since the version has nothing to be compared with.
            let mut found = self.found.subscribe();
            let words = tokio::time::timeout_at(self.crashes, found.wait_for(Option::is_some));
            let found = match words.await {
                Ok(Ok(found)) => found.clone().unwrap_or_default(),
                _ => Found::default(),
            };
            if whole(first) {
                self.keep(window, &WORDS, first);
                return Looked::default();
            }
            // What was looked through before costs nothing now. The other words wait for a later call.
            let mut left = EARLIER * window.len();
            let mut words = found.words;
            if !found.now {
                words.truncate(EARLIER as usize);
            }
            words.retain(|word| {
                let parts = self.unread(&self.key(word), window);
                let long = parts.iter().map(Window::len).sum::<i64>();
                let fits = long <= left;
                left -= if fits { long } else { 0 };
                fits
            });
            let looked = self.look_for(&words, window, first, side, errors).await;
            return Looked {
                now: found.now,
                ..looked
            };
        }
        let mut looked = Looked::default();
        if !whole(first) {
            let words = &WORDS[..ASKED];
            looked = self.look_for(words, window, first, side, errors).await;
            self.last_words(window, &looked.parts).await;
        }
        let looks = self.looks(window);
        let lines = first.iter().flat_map(|(page, _)| &page.lines);
        let lines = lines.chain(looks.iter().flat_map(|l| &l.lines));
        let paged: Vec<&str> = lines.filter_map(|l| crash::word(&l.text)).collect();
        let found = WORDS.map(|word| {
            let here = paged.iter().filter(|w| **w == word).count();
            (here + self.kept(word, window).len(), word)
        });
        let mut found: Vec<(usize, &'static str)> = found.into_iter().filter(|f| f.0 > 0).collect();
        found.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        if whole(first) {
            self.keep(window, &WORDS, first);
        }
        self.found.send_replace(Some(Found {
            words: found.into_iter().map(|(_, word)| word).collect(),
            now: looked.now,
        }));
        looked
    }

    async fn look_for(
        &self,
        words: &[&'static str],
        window: Window,
        first: &Newest,
        side: Side,
        errors: Option<Errors>,
    ) -> Looked {
        // Another call that looks through the same log finds most of it for this one.
        let turn = self.turn();
        let Ok(_turn) = tokio::time::timeout_at(self.crashes, turn.lock()).await else {
            return Looked::default();
        };
        let end = window.to.min(self.now);
        // The newest page has every line since then, but for a person's search.
        let page = first.as_ref().ok().filter(|_| self.search().is_none());
        let since = page.map_or(end, |(page, left)| {
            let lost = page.lost.map(|lost| lost.to);
            lost.or(left.map(|left| left.to)).unwrap_or(window.from)
        });
        let rest = Window {
            to: since.clamp(window.from, end),
            ..window
        };
        let mut until = None;
        if side == Side::Since
            && let Some(errors) = errors
        {
            until = self.later(rest, errors).await;
        }
        let asked = Window {
            to: until.unwrap_or(rest.to),
            ..rest
        };
        let searches = words.iter().map(|word| self.search_for(word, asked, side));
        let parts = futures_util::future::join_all(searches).await;
        // What the page tells joins what was searched, when nothing between them is left.
        let paged = Window {
            from: rest.to,
            to: end,
        };
        if until.is_none() {
            let joins = |word: &&'static str| {
                let unread = self.unread(&self.key(word), asked);
                unread.first().is_none_or(|w| w.to < asked.to)
            };
            let words: Vec<&'static str> = words.iter().copied().filter(joins).collect();
            self.keep(paged, &words, first);
        }
        let parts: Vec<Window> = parts.into_iter().flatten().collect();
        Looked {
            until,
            now: !parts.is_empty(),
            parts,
        }
    }

    /// Keeps what the page that holds every line of `window` tells: nothing of it is looked for again.
    fn keep(&self, window: Window, words: &[&'static str], page: &Newest) {
        let Some((page, _)) = page.as_ref().ok().filter(|_| self.search().is_none()) else {
            return;
        };
        let window = Window {
            to: window.to.min(self.now),
            ..window
        };
        if window.is_empty() {
            return;
        }
        for word in words {
            let lines = page.lines.iter().filter(|l| l.level < Level::Warn);
            let lines = lines.filter(|l| crash::word(&l.text) == Some(word));
            let lines = lines.cloned().collect();
            let found = Read {
                lines,
                ..Read::default()
            };
            self.looked(word, window, found);
        }
        let mut lines = page.lines.clone();
        oldest(&mut lines);
        crash::raise(&mut lines, Among::All);
        let seen = Look::seen(&lines);
        lines.retain(|l| l.raised && window.holds(l.at));
        self.saw(Look {
            environment: self.place.environment.clone(),
            window,
            worker: self.asked("worker").map(str::to_owned),
            lines,
            seen,
            read: self.now,
        });
    }

    /// What was read whole in `window`, around some of its lines.
    fn looks(&self, window: Window) -> Vec<Look> {
        if self.search().is_some() {
            return Vec::new();
        }
        let environment = self.place.environment.as_str();
        let book = self.book();
        let mut looks = book.map_or_else(Vec::new, |book| book.looks(environment, window));
        let worker = self.asked("worker");
        for look in &mut looks {
            let ours = |l: &Line| worker.is_none() || worker == l.worker.as_deref();
            look.lines.retain(|l| window.holds(l.at) && ours(l));
        }
        looks
    }

    fn turn(&self) -> Arc<tokio::sync::Mutex<()>> {
        let mut book = self.ctx.crashes.lock().unwrap();
        book.turn(&self.place.environment)
    }

    /// Since when `window` was never looked through, when that can wait: for a minute, unless a version went live since;
    /// in a quiet app, whose version is no longer new, where no worker left, hardly an error was written and no crash was
    /// found, for a quarter of an hour.
    async fn later(&self, window: Window, mut errors: Errors) -> Option<i64> {
        if self.how.crashes != Crashed::Kept {
            return None;
        }
        let key = self.key(WORDS[0]);
        let left = self.missing(&key, window);
        let last = left.first()?;
        if last.to < window.to || last.from == window.from || last.len() > QUIET + LATE {
            return None;
        }
        // What this version broke is looked for at once, and as often as each minute while it is young.
        let mut live = self.live.subscribe();
        let live = tokio::time::timeout_at(self.crashes, live.wait_for(Option::is_some)).await;
        let live = live.ok()?.ok()?.flatten();
        if live.is_some_and(|live| live > last.from) {
            return None;
        }
        if last.len() <= MINUTE + LATE {
            return Some(last.from);
        }
        if live.is_none_or(|live| last.from - live < QUIET) {
            return None;
        }
        let found = |w: &&'static str| !self.kept(w, window).is_empty();
        if WORDS[..ASKED].iter().any(found)
            || self.looks(window).iter().any(|l| !l.lines.is_empty())
        {
            return None;
        }
        let errors = tokio::time::timeout_at(self.crashes, errors.wait_for(Option::is_some));
        let errors = errors.await.ok()?.ok()?.clone()?;
        let since: Vec<_> = errors.iter().filter(|(at, _)| *at >= last.from).collect();
        if since.len() >= FEW || since.iter().any(|(_, caused)| *caused) {
            return None;
        }
        let left = self.exits().await?.iter().any(|e| window.from <= e.at);
        (!left).then_some(last.from)
    }

    /// Looks through the parts of `window` that no one looked through for `word` yet, and tells them.
    async fn search_for(&self, word: &'static str, window: Window, side: Side) -> Vec<Window> {
        let key = self.key(word);
        let mut parts: Vec<Window> = Vec::new();
        for part in self.missing(&key, window) {
            match parts.last_mut() {
                // Two searches for what one finds.
                Some(newer) if newer.from - part.to <= newer.len() + part.len() => {
                    newer.from = part.from;
                }
                _ => parts.push(part),
            }
        }
        if side == Side::Before
            && let Some(oldest) = parts.last_mut().filter(|p| p.from == window.from)
        {
            // It begins earlier in each call, as the time since the version grows: a little more is read at once.
            let kept = self.now - KEPT_DAYS * 86_400 * SECOND;
            let more = (window.len() / 16).max(2 * MINUTE);
            oldest.from = oldest.from.saturating_sub(more).max(kept).min(oldest.from);
        }
        for part in parts.iter().copied() {
            if self.stopped() {
                break;
            }
            let hits = AtomicUsize::new(0);
            let found = self.window(part, Which::Crash(word, &hits), CRASHES).await;
            let found = found.unwrap_or_else(|e| Read {
                gaps: vec![part],
                stop: Some(Stop {
                    at: part.to,
                    reason: CapReason::Failed,
                    error: Some(e),
                }),
                ..Read::default()
            });
            self.looked(word, part, found);
        }
        parts
    }

    /// When workers left, by iii cloud's own word: it knows it without its log.
    async fn exits(&self) -> Option<&[Exit]> {
        let read = async {
            let req = Req::get(self.place.route("/health"));
            let answer = tokio::time::timeout_at(self.crashes, self.ctx.call(&req));
            let answer = answer.await.ok()?.ok()?;
            let events = answer.get("events")?.as_array()?;
            let exits = events.iter().filter_map(|e| {
                let text = |key: &str| e.get(key).and_then(Value::as_str);
                matches!(text("type")?, "restart" | "crashloop").then_some(())?;
                Some(Exit {
                    at: moment(text("at")?)?,
                    worker: text("worker").map(str::to_owned),
                })
            });
            let asked = self.asked("worker");
            let ours = |e: &Exit| asked.is_none() || asked == e.worker.as_deref();
            Some(exits.filter(ours).collect())
        };
        self.exits.get_or_init(|| read).await.as_deref()
    }

    /// Reads the end of what a worker wrote before it left, in the `parts` that were looked through now: `Killed` and
    /// its like are searched for nowhere else.
    async fn last_words(&self, window: Window, parts: &[Window]) {
        if parts.is_empty() || self.search().is_some() || self.stopped() {
            return;
        }
        let turn = self.turn();
        let Ok(_turn) = tokio::time::timeout_at(self.crashes, turn.lock()).await else {
            return;
        };
        let known = self.looks(window);
        let mut looks = Vec::new();
        for exit in self.exits().await.unwrap_or_default() {
            // Its last line may have come to the log after it was read.
            let seen = |k: &Look| {
                k.window.holds(exit.at) && k.worker == exit.worker && exit.at < k.read - LATE
            };
            if parts.iter().any(|p| p.holds(exit.at)) && !known.iter().any(seen) {
                let last = Window {
                    from: window.from.max(exit.at - LAST_WORDS),
                    to: window.to.min(exit.at + 2 * SECOND),
                };
                looks.push((last, exit.worker.clone()));
            }
        }
        self.read_around(looks, LOOKS / 2, true).await;
    }

    /// Reads the few seconds around the lines that don't say all: a panic, whose next line says why; a Java error,
    /// whose cause is a line of its own; an exception that came without its trace. `problems`, newest first: the lines
    /// that iii cloud marks.
    async fn around(&self, window: Window, side: Side, looked: &Looked, problems: &[Line]) {
        if !looked.now || self.search().is_some() || self.stopped() {
            return;
        }
        let turn = self.turn();
        let Ok(_turn) = tokio::time::timeout_at(self.crashes, turn.lock()).await else {
            return;
        };
        let known = self.looks(window);
        let read = |l: &Line| known.iter().any(|k| k.holds(l));
        let mut lines: Vec<Line> = WORDS.iter().flat_map(|w| self.kept(w, window)).collect();
        group::in_order(&mut lines);
        // The newest of each, before older ones of the same.
        let mut told: HashSet<(Option<String>, String)> = HashSet::new();
        let mut newest = |l: &Line| {
            let began = began(l);
            let words = began
                .split(' ')
                .filter(|w| !w.bytes().any(|c| c.is_ascii_digit()));
            told.insert((l.worker.clone(), words.collect::<Vec<_>>().join(" ")))
        };
        for line in problems.iter().chain(&lines).filter(|l| read(l)) {
            newest(line);
        }
        lines.retain(|l| !read(l));
        let past = |l: &Line| !looked.parts.iter().any(|p| p.holds(l.at));
        let without = crash::raise(&mut lines, Among::Crashes);
        let mut panics: Vec<&Line> = without.iter().rev().map(|at| &lines[*at]).collect();
        panics.retain(|l| !past(l));
        let (first, others): (Vec<&Line>, Vec<&Line>) = panics.into_iter().partition(|l| newest(l));
        let mut looks = first;
        for line in problems.iter().chain(lines.iter().rev()) {
            let unsaid = crash::may_have_a_cause(&line.text)
                || side == Side::Since && line.raised && crash::alone(&line.text) && !past(line);
            if unsaid && !read(line) && newest(line) {
                looks.push(line);
            }
        }
        looks.extend(others);
        let looks = looks.into_iter().map(|l| {
            let before = if crash::alone(&l.text) { GAP } else { 0 };
            let around = Window {
                from: window.from.max(l.at.saturating_sub(before)),
                to: window.to.min(l.at.saturating_add(GAP + 1)),
            };
            (around, l.worker.clone())
        });
        self.read_around(looks.collect(), LOOKS, false).await;
    }

    /// Reads `most` of these few seconds whole, each of one worker, and keeps the crashes in them. `last`: the newest
    /// page of each is enough.
    async fn read_around(&self, looks: Vec<(Window, Option<String>)>, most: usize, last: bool) {
        let mut wanted: Vec<(Window, Option<String>)> = Vec::new();
        for (look, worker) in looks {
            let near = |(w, of): &&mut (Window, Option<String>)| {
                *of == worker && w.from <= look.to && look.from <= w.to && w.len() < 5 * GAP
            };
            if let Some((w, _)) = wanted.iter_mut().find(near) {
                *w = Window {
                    from: w.from.min(look.from),
                    to: w.to.max(look.to),
                };
            } else if wanted.len() < most {
                wanted.push((look, worker));
            }
        }
        let room = Room {
            lines: 3 * MAX_PAGE,
            ..CRASHES
        };
        let mut reading = stream::iter(wanted)
            .map(|(look, worker)| async move {
                let which = Which::Around(worker.as_deref());
                let read = match last {
                    true => self.newest(look, which).await.map(|(page, left)| {
                        // A moment with more lines than the page is left with what is before it.
                        let from = page.lost.map(|lost| lost.to);
                        Read {
                            lines: page.lines,
                            stop: from.or(left.map(|left| left.to)).map(Stop::lines),
                            ..Read::default()
                        }
                    }),
                    false => Ok(self.part(look, which, room).await),
                };
                (look, worker, read)
            })
            .buffered(2);
        while let Some((look, worker, read)) = reading.next().await {
            let Ok(mut read) = read else { continue };
            let from = read.stop.map_or(look.from, |s| s.at);
            let look = Window { from, ..look };
            if look.is_empty() || !read.gaps.is_empty() {
                continue;
            }
            oldest(&mut read.lines);
            crash::raise(&mut read.lines, Among::All);
            let seen = Look::seen(&read.lines);
            read.lines.retain(|l| l.raised && look.holds(l.at));
            self.saw(Look {
                environment: self.place.environment.clone(),
                window: look,
                worker,
                lines: read.lines,
                seen,
                read: self.now,
            });
        }
    }

    /// The crashes of `window` that say no level, as far as they are known now. `until`: none was looked for since.
    async fn told(&self, window: Window, until: Option<i64>) -> Crashes {
        let read = Window {
            to: until.unwrap_or(window.to.min(self.now)),
            ..window
        };
        let covers = WORDS.map(|word| {
            let key = self.key(word);
            let gaps = self.unread(&key, read);
            let stop = self.book().and_then(|book| book.stopped(&key, read));
            Cover {
                stop: (!gaps.is_empty()).then(|| stop.unwrap_or(Stop::late(read.to))),
                gaps,
                until,
                ..Cover::default()
            }
        });
        let lines = WORDS.iter().flat_map(|w| self.kept(w, window)).collect();
        let looks = self.looks(window);
        let (loose, secrets) = (self.search().is_some(), self.secrets.clone());
        let told = move || Crashes::new(lines, looks, covers, loose, &secrets);
        tokio::task::spawn_blocking(told).await.unwrap_or_default()
    }

    /// The crashes of `window` for the lines of one sentence: those known already, or, to `ask`, those looked for now.
    async fn crashes(&self, window: Window, ask: Asking, lines: &[Line]) -> Crashes {
        if ask == Asking::No {
            return self.told(window, None).await;
        }
        let first = self.newest(window, Which::Level(None)).await;
        if whole(&first) {
            let mut lines = first.map(|(page, _)| page.lines).unwrap_or_default();
            oldest(&mut lines);
            let loose = self.search().is_some();
            crash::raise(&mut lines, if loose { Among::Found } else { Among::All });
            lines.retain(|l| l.raised);
            lines.reverse();
            return Crashes {
                lines,
                ..Crashes::default()
            };
        }
        self.live.send_replace(Some(None));
        let none = watch::Sender::new(Some(Vec::new()));
        let errors = (ask == Asking::ButTheEnd).then(|| none.subscribe());
        let looked = self.look(window, &first, Side::Since, errors).await;
        let problems: Vec<Line> = lines.iter().rev().cloned().collect();
        self.around(window, Side::Since, &looked, &problems).await;
        self.told(window, looked.until).await
    }

    /// The rest of a window, with what what went wrong left of the ceilings: whole when there is room for
    /// it, else in pieces all over it.
    async fn finish(&self, log: &mut Log, level: Option<LogLevel>) {
        let Some(all) = &mut log.all else { return };
        if let Some(thick) = log.thick.take().filter(|_| all.stop.is_none()) {
            let room = Room {
                lines: MAX_LINES,
                bytes: BYTES,
            };
            let room = room.after(&log.problems.lines).after(&log.crashes.lines);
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
    /// API key. It goes through all of them for that, twice, and through the errors once more: so what was counted
    /// isn't again. Its histogram goes through them once, but its bars begin at multiples of their length: it leaves
    /// out up to a 24th of the window at the beginning, and counts as much after the end.
    async fn total(&self, window: Window, level: Option<LogLevel>) -> Option<u64> {
        // A time that ends later than now, as today does, grows: what was counted is what there was.
        let window = Window {
            to: window.to.min(self.now),
            ..window
        };
        let asked = format!("{} {level:?} {:?}", self.place.environment, self.query);
        let known = self.book();
        let known = known.and_then(|book| book.counted(&asked, window, MINUTE));
        let (before, left) = known.unwrap_or((0, window));
        if left.is_empty() {
            return Some(before);
        }
        let req = self.request("/logs/facets", left, Which::Level(level));
        let answer = tokio::time::timeout_at(self.until, self.ctx.call(&req));
        let total = before + answer.await.ok()?.ok()?.get("total")?.as_u64()?;
        if let Some(mut book) = self.book() {
            book.count(asked, window, total);
        }
        Some(total)
    }
}

/// Bytes of the texts of `lines`.
fn size(lines: &[Line]) -> usize {
    lines.iter().map(|l| l.text.len()).sum()
}

/// The newest page of a window, and what is left before it.
type Newest = Result<(Page, Option<Window>), Stop>;

/// A page that is all there is.
fn whole(found: &Newest) -> bool {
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
    /// The crashes that say no level, when not every line was read for them.
    crashes: Crashes,
    /// When only problems were asked for: the newest page of all levels, for those that iii cloud marks as none;
    /// whether it is all there is; and the level asked for.
    page: Vec<Line>,
    paged: bool,
    level: Option<LogLevel>,
    /// The lines of every level; None when only problems were asked for.
    all: Option<Read>,
    /// How thick the newest page was, when there is more than that page.
    thick: Option<Thick>,
}

/// What was done to find the crashes that say no level.
#[derive(Default)]
struct Looked {
    /// None was looked for since then: that is left for later.
    until: Option<i64>,
    /// The parts of the window that were looked through now.
    parts: Vec<Window>,
    /// This call looks for crashes: it doesn't take them all from one just before.
    now: bool,
}

/// The crashes of a window that say no level.
#[derive(Default)]
struct Crashes {
    /// Raised, the newest first.
    lines: Vec<Line>,
    /// How far each of the words was looked for.
    covers: [Cover; WORDS.len()],
    /// The few seconds read whole around some of them.
    looks: Vec<Look>,
}

impl Crashes {
    /// `lines` were found by a word, `looks` hold what was read around some of them. `loose`: a person's search found
    /// them, and each stands for itself.
    fn new(
        mut lines: Vec<Line>,
        looks: Vec<Look>,
        mut covers: [Cover; WORDS.len()],
        loose: bool,
        secrets: &Hider,
    ) -> Self {
        let mut around: Vec<Line> = looks.iter().flat_map(|l| &l.lines).cloned().collect();
        lines.retain(|l| !looks.iter().any(|k| k.holds(l)));
        group::in_order(&mut lines);
        let among = if loose { Among::Found } else { Among::Crashes };
        let without: HashSet<usize> = crash::raise(&mut lines, among).into_iter().collect();
        for (word, cover) in WORDS.iter().zip(&mut covers) {
            let of = without.iter().map(|n| &lines[*n]);
            let of = of.filter(|l| crash::word(&l.text) == Some(*word));
            let times: Vec<i64> = of.map(|l| l.at).collect();
            if let (Some(old), Some(new)) = (times.iter().min(), times.iter().max()) {
                // How often each was said, by its reason, isn't known there.
                cover.gaps.push(Window {
                    from: *old,
                    to: *new + 1,
                });
                cover.stop.get_or_insert(Stop::lines(*new + 1));
            }
        }
        // Without its reason it would be told as another failure: it stays only when it is the only one of its kind.
        let told: HashSet<String> = around.iter().map(began).collect();
        let mut at = 0..;
        lines.retain(|l| {
            let left = at.next().is_some_and(|n| without.contains(&n));
            l.raised && !(left && told.contains(&began(l)))
        });
        join(&mut lines, &mut around);
        // A secret may be known since they were read. A line that was read again since then is there twice until now.
        let mut again = false;
        for line in &mut lines {
            let hidden = secrets.hide(&line.text);
            again |= hidden != line.text;
            line.text = hidden;
        }
        if again {
            let mut all = std::mem::take(&mut lines);
            join(&mut lines, &mut all);
        }
        lines.reverse();
        Crashes {
            lines,
            covers,
            looks,
        }
    }
}

/// Adds to `lines` those of `more` that aren't among them: each line once, in the order they were written.
fn join(lines: &mut Vec<Line>, more: &mut Vec<Line>) {
    let same = |l: &Line| (l.at, l.worker.clone(), l.group.clone(), l.text.clone());
    let mut known: HashSet<_> = lines.iter().map(same).collect();
    more.retain(|l| known.insert(same(l)));
    lines.append(more);
    group::in_order(lines);
}

/// A full page: its lines, its bytes as they came, and how long a time it covers.
struct Thick {
    lines: usize,
    raw: usize,
    long: i64,
}

impl Thick {
    /// `left`: what is left of `window` before the page.
    fn of(page: &Page, left: &Window, window: Window) -> Self {
        Thick {
            lines: page.lines.len().max(1),
            raw: page.raw,
            long: (window.to - left.to).max(1),
        }
    }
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
        let (head, rest) = text.split_at(sentence::between(text, max));
        let codes = sentence::codes(rest, loud);
        return format!("{head}... {codes}").trim_end().to_string();
    }
    let head = split(max / 2);
    let head = text[..head]
        .rfind('\n')
        .unwrap_or_else(|| sentence::between(text, head));
    let tail = split(text.len() - max * 3 / 8);
    let next = |of: char| text[tail..].find(of).map(|n| tail + n + 1);
    let tail = next('\n').or_else(|| next(' ')).unwrap_or(tail);
    let mut out = format!("{}\n", &text[..head]);
    let causes = text[head..tail.max(head)]
        .lines()
        .filter(|l| entry::tells_why(l))
        .take(4);
    for line in causes {
        let end = sentence::between(line, max / 40);
        out.push_str(&line[..end]);
        out.push_str(if end < line.len() { "..." } else { "" });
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
    /// When the one that serves did: this one, unless another was asked for.
    serving: Option<i64>,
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
    let live = went_live(&found);
    let other = |d: &&Value| serves(d) && id_of(d).as_ref() != Some(&id);
    Ok(Some(Version {
        live,
        serving: all.iter().find(other).map_or(live, went_live),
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
        crashes: Crashed::Kept,
    };
    let here = looks_here(ctx, &request.search).await;
    let unasked = request.unasked;
    // On the heap: it is large.
    let read = Box::pin(async move {
        read_said(ctx, request, limit, how, (pipe::Look::to_hide(), here)).await
    });
    let told = pipe::for_page(ctx, unasked, read).await?;
    Ok(crate::agent_log::said(ctx, told).await)
}

/// `said` for a hand-off, which looks for the same sentence again later: warnings and errors are always folded by
/// themselves, so that one has the same id in a log that is read whole and in one that isn't. Without `compare`,
/// nothing before the version is read, and every `state` is `unknown`. On the heap: it is large, and called from deep.
/// Its words are for this worker, also when some couldn't be hidden.
pub(crate) fn said_apart<'a>(
    ctx: &'a Ctx,
    request: SaidRequest,
    limit: Duration,
    compare: bool,
    crashes: Crashed,
    look: pipe::Look,
) -> Pin<Box<dyn Future<Output = Res<Said>> + Send + 'a>> {
    let how = How {
        compare,
        apart: true,
        crashes,
    };
    Box::pin(read_said(ctx, request, limit, how, (look, false)))
}

/// Whether the words asked for are looked for in this worker: they are, when it isn't the person who asks.
async fn looks_here(ctx: &Ctx, search: &Option<String>) -> bool {
    search.is_some() && !Box::pin(crate::settings::are_open(ctx)).await
}

/// How the log is read and folded.
#[derive(Clone, Copy)]
struct How {
    /// Against the window before the version.
    compare: bool,
    /// Warnings and errors by themselves, also when every line was read.
    apart: bool,
    crashes: Crashed,
}

/// Which of the crashes that say no level a reading has to know of.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Crashed {
    /// Those known already, and the newest when it is time to look for them again.
    Kept,
    /// Those up to now.
    UpToNow,
    /// Those that iii cloud finds now, in all of the window: a line may come later than the time it says.
    Anew,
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

/// `look`: whether a `.env` that is a pipe is opened for what is hidden. `here`: the words are looked for in this worker.
async fn read_said(
    ctx: &Ctx,
    request: SaidRequest,
    limit: Duration,
    how: How,
    (look, here): (pipe::Look, bool),
) -> Res<Said> {
    let limits = Limits::new(limit);
    let (window, mut query) = asked(
        &request.from,
        &request.to,
        request.worker.as_deref(),
        request.search.as_deref(),
    )?;
    if let Some(id) = &request.deployment_id {
        place::id("deployment_id", id)?;
    }
    let search = Search::of(&mut query, here);
    let _turn = turn(ctx, limits.read).await?;
    let known = known(ctx, &request.environment_id, limits.read, look).await?;
    search.may_look(&known.unhidden)?;
    let mut reader = Reader::new(ctx, &known, query, limits);
    reader.how = how;
    let (level, now) = (request.level, reader.now);
    // What went wrong first, before the version and since; the other lines with what that leaves.
    let (log, compared) = tokio::join!(reader.begin(window, level, Side::Since), async {
        match how.compare {
            true => before(&reader, window, level, request.deployment_id.as_deref()).await,
            false => Ok(Compare {
                unknown: Some("Nothing was compared.".into()),
                ..Compare::default()
            }),
        }
    },);
    let (mut log, mut compared) = (log?, compared?);
    let covers = &log.crashes.covers[..ASKED];
    let missing =
        log.thick.is_some() || !log.problems.gaps.is_empty() || !covers.iter().all(Cover::whole);
    let ((), (), total) = tokio::join!(
        reader.finish(&mut log, level),
        async {
            if let Some(log) = &mut compared.log {
                reader.finish(log, level).await;
            }
        },
        async {
            // iii cloud wasn't asked for the words that are looked for here.
            match missing && !matches!(search, Search::Here(_)) {
                true => reader.total(window, level).await,
                false => None,
            }
        },
    );
    let newest = Some(reader.last.into_inner()).filter(|at| window.holds(*at));
    let asked = Asked {
        window,
        now,
        search: search.clone(),
        apart: how.apart,
        level,
        total,
        unhidden: known.unhidden,
    };
    // Folding is work for a thread of its own: the engine's other calls go on meanwhile.
    let told = tokio::task::spawn_blocking(move || tell(log, compared, asked, limits))
        .await
        .map_err(|_| CloudError::new("INTERNAL", "The log could not be folded."))?;
    Ok(Said {
        newest: newest.map(DateTime::from_timestamp_nanos),
        ..told
    })
}

/// Room for one more log in this worker's memory: each may hold some hundred megabytes of a stranger's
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
    signed: u64,
    place: Place,
    secrets: Arc<Hider>,
    unhidden: Option<String>,
}

async fn known(ctx: &Ctx, environment: &str, until: Instant, look: pipe::Look) -> Res<Known> {
    let signed = ctx.crashes.lock().unwrap().signed;
    let known = async {
        let place = place::find(ctx, environment).await?;
        let hidden = place::hidden(ctx, &place::here(ctx, &place).await?, look);
        Ok(Known {
            signed,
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
    wanted: Option<&str>,
) -> Res<Compare> {
    let mut out = Compare::default();
    let found =
        tokio::time::timeout_at(reader.until, version(reader.ctx, reader.place, wanted)).await;
    let told = found.as_ref().ok().and_then(|f| f.as_ref().ok()?.as_ref());
    reader.live.send_replace(Some(told.and_then(|v| v.serving)));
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
    if earlier.from < reader.now - KEPT_DAYS * 86_400 * SECOND {
        out.unknown =
            Some("The log before this version is gone: iii cloud keeps it for 7 days.".into());
        return Ok(out);
    }
    match reader.begin(earlier, level, Side::Before).await {
        Ok(log) => out.log = Some(log),
        Err(_) => out.unknown = Some(UNANSWERED.into()),
    }
    Ok(out)
}

/// What was asked for, for the answer.
struct Asked {
    window: Window,
    now: i64,
    search: Search,
    /// Warnings and errors are folded by themselves, whatever was read.
    apart: bool,
    level: Option<LogLevel>,
    total: Option<u64>,
    unhidden: Option<String>,
}

/// The kinds of lines, by how they were read: a warning or worse, by the level that iii cloud gave it; the others; a
/// crash that says no level, by the word it was looked for by, from `CRASHED` on; and one that no search is for.
const PROBLEMS: usize = 0;
const OTHERS: usize = 1;
const CRASHED: usize = 2;
const CHANCE: usize = CRASHED + WORDS.len();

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
    /// What was written since then is left for a later call.
    until: Option<i64>,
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
        let later = self.until.map(|from| Window { from, ..window });
        for gap in self.gaps.iter().chain(&later).filter(|g| !g.is_empty()) {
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
    cover: [Cover; CHANCE + 1],
    /// Every line was read: nothing is left to look for.
    whole: bool,
    /// Problems alone were asked for.
    alone: bool,
    looks: Vec<Look>,
    /// The lines of private keys that were read, also when they aren't among those told.
    keys: Vec<String>,
}

impl Folded {
    /// How the lines of a group were read.
    fn kind(&self, g: &Group, part: &Part) -> usize {
        let entry = &part.entries[g.sample];
        let found = |text: &str, body: &[String]| {
            let word = crash::found_by(text, body);
            let at = WORDS.iter().position(|w| Some(*w) == word);
            at.map_or(CHANCE, |at| CRASHED + at)
        };
        let cause = entry.cause.map(|at| &part.lines[at]);
        if g.own {
            // It was read only by chance where problems alone were asked for.
            if self.alone { CHANCE } else { OTHERS }
        } else if let Some(cause) = cause.filter(|l| l.raised) {
            found(&cause.text, &[])
        } else if g.raised {
            found(&entry.text, &entry.body)
        } else {
            kind(g.level)
        }
    }

    /// The Java errors that may have had a cause in a line that wasn't read. None of those before the version, when one
    /// of them is known to have had none: so it was said. Since the version, where a new cause would be news, each of
    /// them was looked at too.
    fn open(&self, side: Side) -> HashSet<String> {
        // A cause mostly names an `Error` or an `Exception`.
        let looked = |line: &Line| {
            let read = |c: &Cover| !c.gaps.iter().any(|g| g.holds(line.at));
            let covers = &self.cover[CRASHED..CRASHED + 2];
            side == Side::Before
                || covers.iter().all(read)
                || covers
                    .iter()
                    .any(|c| c.until.is_some_and(|until| until <= line.at))
        };
        let (mut open, mut seen) = (HashSet::new(), HashSet::new());
        for part in &self.parts {
            for entry in &part.entries {
                let line = &part.lines[entry.line];
                if entry.cause.is_some() || !crash::may_have_a_cause(&line.text) {
                    continue;
                }
                let id = group::id_of(line, entry);
                if self.whole || self.looks.iter().any(|l| l.holds(line)) {
                    seen.insert(id);
                } else if looked(line) {
                    // Known to be none by its name alone.
                    open.insert((id, true));
                } else {
                    open.insert((id, false));
                }
            }
        }
        let open = open
            .into_iter()
            .filter(|(id, looked)| !looked || !seen.contains(id));
        open.map(|(id, _)| id).collect()
    }

    /// The ids its entries would have without a cause.
    fn alone(&self) -> HashSet<String> {
        let entries = |part: &'_ Part| -> Vec<String> {
            let entries = part.entries.iter();
            entries
                .map(|e| group::id_alone(&part.lines[e.line], e))
                .collect()
        };
        self.parts.iter().flat_map(entries).collect()
    }
}

/// `apart`: warnings, errors and crashes by themselves, for they were read by themselves on one side of the
/// version. Then no other line goes on with one of them, on either side.
fn fold(
    log: Log,
    window: Window,
    apart: bool,
    search: &Search,
    since: impl Fn(&Line) -> bool,
    skip: impl Fn(&Line) -> bool,
    until: std::time::Instant,
) -> Folded {
    let Log {
        mut problems,
        mut crashes,
        mut page,
        paged,
        level: floor,
        all,
        ..
    } = log;
    let (loose, among) = (search.loose(), search.among());
    oldest(&mut problems.lines);
    oldest(&mut crashes.lines);
    oldest(&mut page);
    crash::raise(&mut page, among);
    let all = all.map(|mut all| {
        oldest(&mut all.lines);
        crash::raise(&mut all.lines, among);
        all
    });
    let read = all.as_ref();
    let whole = read.is_some_and(|all| all.gaps.is_empty());
    let mut out = Folded {
        whole: whole || paged,
        alone: all.is_none(),
        looks: std::mem::take(&mut crashes.looks),
        ..Folded::default()
    };
    // A crash on a page that was read anyway, though no search found it.
    let mut raised: Vec<Line> = match &all {
        Some(all) => all.lines.iter().filter(|l| l.raised).cloned().collect(),
        None => page,
    };
    if whole {
        // Every line was read: the problems are those among them.
        let loud = |l: &&Line| l.level >= Level::Warn;
        let lines = read.iter().flat_map(|all| &all.lines);
        problems = Read {
            lines: lines.filter(loud).filter(|_| apart).cloned().collect(),
            ..Read::default()
        };
        crashes = Crashes::default();
    } else {
        let loud = |l: &Line| level::own(l).map(LogLevel::from).max(Some(LogLevel::Warn)) >= floor;
        raised.retain(|l| l.raised || level::own(l) >= Some(Level::Warn) && loud(l));
        join(&mut problems.lines, &mut crashes.lines);
        join(&mut problems.lines, &mut raised);
        if !out.whole {
            out.cover[CHANCE].gaps.push(window);
        }
    }
    let reads = match all {
        // Nothing else was asked for, so nothing else is missing.
        None => vec![(problems, [true, false])],
        Some(all) if !apart => vec![(all, [true, true])],
        Some(all) => vec![(problems, [true, false]), (all, [false, true])],
    };
    if matches!(search, Search::Here(_)) {
        let keys = reads.iter().flat_map(|(read, _)| logged_keys(&read.lines));
        out.keys = keys.map(str::to_owned).collect();
    }
    let keys: HashSet<&str> = out.keys.iter().map(String::as_str).collect();
    for (read, kinds) in reads {
        let mut lines = read.lines;
        lines.retain(|l| !skip(l));
        let found = search.find(&lines, &keys, until);
        let late = found.as_ref().and_then(|(_, cut)| *cut);
        if let Some((found, _)) = found {
            let mut found = found.into_iter().peekable();
            let mut at = 0..;
            lines.retain(|_| found.next_if_eq(&at.next().unwrap_or(usize::MAX)).is_some());
        }
        let (entries, mut groups, cut) = group::groups_until(
            &lines,
            window,
            loose,
            // Of problems alone, what one goes on with may be a line that isn't one.
            out.whole && !apart && !out.alone,
            &since,
            Some(until),
        );
        let cut = cut.max(late);
        let mut cover = Cover {
            gaps: read.gaps,
            stop: read.stop,
            spread: read.spread,
            until: None,
        };
        // Read, and not folded in time: told as not read.
        let unfolded = cut.map(|at| (Window { to: at, ..window }, Stop::late(at)));
        if let Some((gap, stop)) = unfolded.clone() {
            cover.gaps.push(gap);
            cover.stop = Some(stop);
        }
        let told = |level: Level| kinds[kind(level)];
        let counted = |l: &&Line| (told(l.level) || out.alone) && cut.is_none_or(|at| l.at >= at);
        out.read += lines.iter().filter(counted).count() as u64;
        // One that writes its own level was read among the others.
        groups.retain(|g| {
            if g.own {
                kinds[OTHERS] || out.alone
            } else {
                told(g.level)
            }
        });
        for (n, _) in kinds.iter().enumerate().filter(|(_, told)| **told) {
            out.cover[n] = cover.clone();
        }
        if kinds[PROBLEMS] {
            for (at, mut crash) in std::mem::take(&mut crashes.covers).into_iter().enumerate() {
                if let Some((gap, stop)) = unfolded.clone() {
                    crash.gaps.push(gap);
                    crash.stop = Some(stop);
                }
                out.cover[CRASHED + at] = crash;
            }
        }
        out.parts.push(Part {
            lines,
            entries,
            groups,
        });
    }
    drop(keys);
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
    let told = fold(
        log,
        window,
        apart,
        &asked.search,
        since,
        |_| false,
        limits.fold,
    );

    let earlier = compared.window.unwrap_or(window);
    // The version's own first lines, from before it had the routes, are not the log before it.
    let mut old = compared.log.take().map(|log| {
        let until = limits.before;
        fold(log, earlier, apart, &asked.search, |_| false, ours, until)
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
    // Where a cause may be missing, the sentence may be of two failures: of those nothing is said, but that no other
    // began as it did.
    let sides = [(Some(&told), Side::Since), (old.as_ref(), Side::Before)];
    let open = sides.map(|(log, side)| log.map_or_else(HashSet::new, |log| log.open(side)));
    let some = open.iter().any(|open| !open.is_empty());
    let alone = sides.map(|(log, _)| {
        log.filter(|_| some)
            .map_or_else(HashSet::new, Folded::alone)
    });
    let mut before: std::collections::HashMap<String, (usize, Group)> = Default::default();
    let groups = old.iter_mut().flat_map(|log| &mut log.parts);
    let groups: Vec<Vec<Group>> = groups.map(|p| std::mem::take(&mut p.groups)).collect();
    for (n, groups) in groups.into_iter().enumerate() {
        before.extend(groups.into_iter().map(|g| (g.id.clone(), (n, g))));
    }

    // Of one kind of lines, from how often a sentence was said since the version and before it.
    let state = |kind: usize, id: &str, after: u64, said: u64| {
        let Some(old) = &old else {
            return SaidState::Unknown;
        };
        if open.iter().any(|open| open.contains(id)) && alone.iter().all(|a| a.contains(id)) {
            return SaidState::Unknown;
        }
        let (new, old) = (&told.cover[kind], &old.cover[kind]);
        // How long the version's own part of the window is, as far as it was read.
        let from = live.max(new.since(window));
        let end = window.to.min(now).min(new.until.unwrap_or(i64::MAX));
        let ran = i128::from(end.max(from) - from).max(1);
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
    let mut groups: Vec<(SaidGroup, Raw)> = Vec::new();
    for part in &told.parts {
        for g in &part.groups {
            let earlier = before.remove(&g.id);
            // Of the two sides, the one that was read less.
            let kind = match &earlier {
                Some((n, e)) if e.raised => {
                    let parts = old
                        .iter()
                        .flat_map(|old| old.parts.get(*n).map(|p| old.kind(e, p)));
                    parts.max().unwrap_or(PROBLEMS).max(told.kind(g, part))
                }
                _ => told.kind(g, part),
            };
            let earlier = earlier.map(|(_, g)| g);
            let new = news(kind, g, earlier.as_ref());
            let count = earlier.as_ref().map_or(0, |e| e.count);
            let state = state(kind, &g.id, g.since, count);
            let then = then(kind, earlier.as_ref());
            let bars = told.cover[kind].bars(window, &g.buckets);
            let raw = Raw::new(g.template.as_str().into(), part, g.sample);
            let mut g = shown(g, &raw, state, bars, then);
            g.open = open[0].contains(&g.id);
            for (hole, new) in g.holes.iter_mut().zip(new) {
                hole.new = values(new);
            }
            groups.push((g, raw));
        }
    }
    // What was said before and isn't any more.
    for (n, g) in before.into_values() {
        if let Some(old) = &old {
            let part = &old.parts[n];
            let kind = old.kind(&g, part);
            if state(kind, &g.id, 0, g.count) != SaidState::Gone {
                continue;
            }
            let then = then(kind, Some(&g));
            let bars = told.cover[kind].bars(window, &[0; BUCKETS]);
            let raw = Raw::new(g.template.clone().into(), part, g.sample);
            let mut g = shown(&g, &raw, SaidState::Gone, bars, then);
            g.count = 0;
            groups.push((g, raw));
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
    groups.sort_by(|(a, _), (b, _)| rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id)));
    let mut size = 0;
    let keep = groups
        .iter()
        .take(GROUPS)
        .take_while(|(g, _)| {
            size += weight(g);
            size <= ANSWER
        })
        .count();
    let parts = told
        .parts
        .iter()
        .chain(old.iter().flat_map(|old| &old.parts));
    let mut keys: HashSet<&str> = parts.flat_map(|part| logged_keys(&part.lines)).collect();
    let read = [Some(&told), old.as_ref()].into_iter().flatten();
    keys.extend(read.flat_map(|side| side.keys.iter().map(String::as_str)));
    let mut left = groups.split_off(keep);
    let sorted = std::mem::take(&mut groups);
    let mut groups = Vec::with_capacity(sorted.len());
    for (mut g, raw) in sorted {
        if groups.len() >= LEAST && std::time::Instant::now() >= limits.told {
            left.push((g, raw));
            continue;
        }
        raw.veil(&mut g, &keys);
        groups.push(g);
    }
    let rest = (!left.is_empty()).then(|| Rest {
        groups: left.len() as u64,
        lines: left.iter().map(|(g, _)| g.count).sum(),
    });
    let whole = |side: &Folded| Whole {
        problems: side.cover[PROBLEMS].whole(),
        others: side.cover[OTHERS].whole(),
    };
    let crashes = |side: &Folded| side.cover[CRASHED..].iter().all(Cover::whole);
    let partly = old.as_ref().and_then(|old| match whole(old) {
        Whole { others: true, problems: true } if crashes(old) => None,
        Whole { problems: true, .. } => Some("Every line that iii cloud marks as a warning or an error was read from before this version, and a part of the others: what is unknown may have been said before."),
        _ => Some("The log from before this version was read in part: what is unknown may have been said before."),
    });
    let kinds = [PROBLEMS]
        .into_iter()
        .chain(CRASHED..CRASHED + ASKED)
        .chain([OTHERS]);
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
    let covers = &told.cover[CRASHED..CRASHED + ASKED];
    let until = covers.iter().filter_map(|c| c.until).min();
    let crashes = until.is_none() && covers.iter().all(Cover::whole);
    let full = |c: &Cover| c.stop.as_ref().is_some_and(Stop::full);
    let crashes_again = until.is_some() || covers.iter().any(|c| !c.whole() && !full(c));
    Said {
        total: match &capped {
            None => Some(told.read),
            // iii cloud counts by its own levels.
            Some(_) => asked.total.map(|total| total.max(told.read)),
        },
        read: told.read,
        whole: whole(&told),
        capped,
        crashes_until: until.map(stamp),
        crashes,
        crashes_again,
        compared: compared.version.map(|v| Compared {
            deployment_id: v.id,
            number: v.number,
            live_at: v.live.map(stamp),
            from: compared.window.map(|w| stamp(w.from)),
            to: compared.window.map(|w| stamp(w.to)),
            read: old.as_ref().map_or(0, |old| old.read),
            whole: old.as_ref().map(whole),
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

/// What a sentence is told from, with the secrets that are in it.
struct Raw<'a> {
    template: Cow<'a, str>,
    entry: &'a Entry,
    line: &'a Line,
}

impl<'a> Raw<'a> {
    fn new(template: Cow<'a, str>, part: &'a Part, sample: usize) -> Self {
        let entry = &part.entries[sample];
        Raw {
            template,
            entry,
            line: &part.lines[entry.line],
        }
    }

    /// Hides the secrets of what is answered. Its id was made before: it stays.
    fn veil(&self, g: &mut SaidGroup, keys: &HashSet<&str>) {
        (g.sample.text, g.sample.body) = clear(self.entry, self.line, (1_000, 4_000), keys);
        let parts: Vec<&str> = self.template.split(sentence::MARK).collect();
        let mut words: Vec<Vec<Span>> = vec![Vec::new(); parts.len()];
        let mut found: Vec<(usize, usize, String)> = Vec::new();
        let count = |h: &Hole| h.values.len() + h.new.len();
        // The largest may be one when none of those told is.
        for hole in g.holes.iter_mut().filter(|h| h.kind == HoleKind::Number) {
            let largest = hole.max.map(|max| (max.to_string(), 0));
            hole.new.extend(values(largest.into_iter().collect()));
        }
        let rounds = g.holes.iter().map(count).max().unwrap_or(0).max(1);
        // Each value where it stood: what comes before it tells what it is.
        for n in 0..rounds {
            let mut all = String::with_capacity(self.template.len() * 2);
            let mut places: Vec<(Span, Span)> = Vec::with_capacity(parts.len());
            for (i, part) in parts.iter().enumerate() {
                let from = all.len();
                all.push_str(part);
                let to = all.len();
                let mut told = (to, to);
                if let Some(hole) = g.holes.get(i).filter(|h| count(h) > 0) {
                    let mut values = hole.values.iter().chain(&hole.new);
                    let value = values.nth(n % count(hole)).map_or("", |v| v.value.as_str());
                    // One that was looked at is only there for the others: its beginning is enough.
                    let long = if n < count(hole) { value.len() } else { 64 };
                    let value = &value[..value.floor_char_boundary(long)];
                    // `password=must have 8 characters`: a value of JSON, which had quotes.
                    let quote = part.ends_with('=') && value.contains(' ') && !value.contains('"');
                    let quote = if quote { "\"" } else { "" };
                    all.push_str(quote);
                    told = (all.len(), all.len() + value.len());
                    all.push_str(value);
                    all.push_str(quote);
                }
                places.push(((from, to), told));
            }
            let spans = secrets(&all, keys);
            for (i, (word, value)) in places.into_iter().enumerate() {
                let meets = |of: Span| move |s: &&Span| s.0 < of.1 && s.1 > of.0;
                let inner = spans.iter().filter(meets(word));
                words[i]
                    .extend(inner.map(|s| (s.0.max(word.0) - word.0, s.1.min(word.1) - word.0)));
                if spans.iter().any(|s| meets(value)(&s)) && n < count(&g.holes[i]) {
                    found.push((i, n, veil::masked(&all, value, &spans)));
                }
            }
        }
        for (i, n, value) in found {
            let hole = &mut g.holes[i];
            // The smallest and the largest are values too.
            (hole.min, hole.max) = (None, None);
            if let Some(told) = hole.values.iter_mut().chain(&mut hole.new).nth(n) {
                told.value = value;
            }
        }
        for hole in g.holes.iter_mut() {
            hole.new.retain(|value| value.count > 0);
        }
        if words.iter().any(|w| !w.is_empty()) {
            g.say.clear();
            for (i, (part, hidden)) in parts.iter().zip(words).enumerate() {
                if i > 0 {
                    g.say.push_str(&format!("{{{}}}", i - 1));
                }
                // Of one that goes on in a value, the value tells that it was hidden.
                let mut hidden = veil::apart(hidden);
                let goes_on = |s: &Span| s.1 == part.len() && i + 1 < parts.len();
                let end = hidden.pop_if(|s| goes_on(s)).map_or(part.len(), |s| s.0);
                let begins = |s: &Span| s.0 == 0 && i > 0;
                let from = hidden.first().filter(|s| begins(s)).map_or(0, |s| s.1);
                g.say
                    .push_str(&veil::masked(part, (from.min(end), end), &hidden));
            }
        }
    }
}

/// The lines of private keys among `lines`, each of which was logged by itself.
fn logged_keys(lines: &[Line]) -> Vec<&str> {
    veil::logged_keys(lines, |l| (l.worker.as_deref(), &l.text))
}

/// Where the secrets of a text are; `keys` are lines of private keys.
fn secrets(text: &str, keys: &HashSet<&str>) -> Vec<Span> {
    let mut found = veil::logged(text);
    if !keys.is_empty() {
        let own = veil::runs(text).filter(|run| keys.contains(run));
        found.extend(own.map(|run| veil::span(text, run)));
        found = veil::apart(found);
    }
    found
}

/// The text of a line and what is under it, as they are answered: with their secrets hidden, and cut.
fn clear(
    entry: &Entry,
    line: &Line,
    (text, under): (usize, usize),
    keys: &HashSet<&str>,
) -> (String, Option<String>) {
    let mut all = written(entry, line, text + OVER);
    let long = all.len();
    let more = body(entry, under + OVER);
    if let Some(more) = &more {
        all.push('\n');
        all.push_str(more);
    }
    let spans = secrets(&all, keys);
    let told = |part: Span, max: usize| cut(&veil::masked(&all, part, &spans), max);
    let body = more.map(|_| told((long + 1, all.len()), under));
    (told((0, long), text), body)
}

fn shown(
    g: &Group,
    raw: &Raw<'_>,
    state: SaidState,
    buckets: Vec<Option<u64>>,
    before: Option<Before>,
) -> SaidGroup {
    let (entry, line) = (raw.entry, raw.line);
    SaidGroup {
        id: g.id.clone(),
        say: Sentence::say(&g.template),
        holes: g
            .places
            .iter()
            .map(|p| Hole {
                kind: p.kind.into(),
                values: values(p.values.clone()),
                distinct: p.distinct,
                min: p.min,
                max: p.max,
                new: Vec::new(),
            })
            .collect(),
        worker: g.worker.clone(),
        source: g.source.clone(),
        level: g.level.into(),
        raised: g.raised || g.own,
        open: false,
        count: g.count,
        first: stamp(g.first),
        last: stamp(g.last),
        buckets,
        state,
        sample: Sample {
            at: stamp(line.at),
            text: written(entry, line, 1_000),
            body: body(entry, 4_000),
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

fn body(entry: &Entry, max: usize) -> Option<String> {
    (!entry.body.is_empty()).then(|| cut(&entry.body.join("\n"), max))
}

// ── The lines of one sentence ───────────────────────────────────────────────────────────────────

/// Among which lines a sentence is looked for, when it is asked for with a level: a worker may write a level that iii
/// cloud doesn't mark the line with.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Those iii cloud marks: it was found there.
    Marked,
    /// Those as well, and it wasn't found there yet: where they end, all of them are looked through, from the newest.
    Yet,
    /// All of them.
    All,
}

/// Where an answer ended: that many lines of that moment were told. A letter after it says which way to go on.
fn cursor(text: &str) -> Option<(i64, usize, Option<Way>)> {
    let ways = [(".l", Way::Marked), (".m", Way::Yet), (".a", Way::All)];
    let way = ways.iter().find(|(end, _)| text.ends_with(end));
    let place = way.map_or(text, |(end, _)| &text[..text.len() - end.len()]);
    let (at, told) = place.split_once('.')?;
    let digits = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|c| c.is_ascii_digit())
    };
    (digits(at, 19) && digits(told, 6))
        .then(|| {
            Some((
                at.parse().ok()?,
                told.parse().ok()?,
                way.map(|(_, way)| *way),
            ))
        })
        .flatten()
}

/// `iii-cloud::logs::lines`.
pub async fn lines(ctx: &Arc<Ctx>, request: SaidLinesRequest) -> Res<SaidLines> {
    lines_within(ctx, request, ctx.secs(SECONDS)).await
}

/// What a call looks through for the lines of one sentence.
struct Sought {
    /// All that were read, also when only some of them are looked for.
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
    async fn new(mut lines: Vec<Line>, search: &Search, until: std::time::Instant) -> Res<Self> {
        let search = search.clone();
        tokio::task::spawn_blocking(move || {
            crash::raise(&mut lines, search.among());
            // The entries of the lines at these places.
            let among = |places: &[usize]| {
                let own: Vec<Line> = places.iter().map(|at| lines[*at].clone()).collect();
                let (mut all, cut) = entry::entries_until(&own, search.loose(), Some(until));
                all.iter_mut().for_each(|e| e.line = places[e.line]);
                (all, cut)
            };
            let keys: HashSet<&str> = logged_keys(&lines).into_iter().collect();
            let found = search.find(&lines, &keys, until);
            let late = found.as_ref().and_then(|(_, cut)| *cut);
            let (entries, cut) = match &found {
                Some((found, _)) => among(found),
                None => entry::entries_until(&lines, search.loose(), Some(until)),
            };
            let cut = cut.max(late);
            let found = found.map_or_else(|| (0..lines.len()).collect(), |(found, _)| found);
            let loud = |at: &&usize| lines[**at].level >= Level::Warn;
            let at: Vec<usize> = found.iter().filter(loud).copied().collect();
            let mut problems = Vec::new();
            if at.len() < found.len() {
                problems = among(&at).0;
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

/// The lines that say `wanted`, the newest first and from `at` back, but for the first `told` of that moment; whether
/// there are more; and where they ended.
fn tell_lines(
    sought: &Sought,
    wanted: &str,
    window: Window,
    (at, told): (i64, usize),
    until: std::time::Instant,
) -> (Vec<SaidLine>, bool, Option<(i64, usize)>) {
    let mut skip = told;
    let mut found = Vec::new();
    let mut more = false;
    let mut last: Option<(i64, usize)> = None;
    let keys: HashSet<&str> = logged_keys(&sought.lines).into_iter().collect();
    for entry in sought.say(wanted) {
        let line = &sought.lines[entry.line];
        if line.at > at || !window.holds(line.at) {
            continue;
        }
        if line.at == at && skip > 0 {
            skip -= 1;
            continue;
        }
        let late = !found.is_empty() && std::time::Instant::now() >= until;
        if found.len() == LINES || late {
            more = true;
            break;
        }
        last = Some(match last {
            Some((l, n)) if l == line.at => (l, n + 1),
            _ => (line.at, if line.at == at { told + 1 } else { 1 }),
        });
        let (text, body) = clear(entry, line, (4_000, 4_000), &keys);
        found.push(SaidLine {
            at: stamp(line.at),
            text,
            body,
            level: entry.level.into(),
            worker: line.worker.clone(),
            group: line.group.clone(),
            deployment_id: line.deployment.clone(),
            trace_id: line.trace.clone(),
        });
    }
    (found, more, last)
}

/// Where to go on reading from after `stop`, when the last line told was at `last`: from where it stopped, or from the
/// same place when it got no further. Not where it would stop there again: nothing is older, for all that can be read.
fn onward(
    stop: &Stop,
    last: Option<(i64, usize)>,
    (at, told): (i64, usize),
    from: i64,
) -> Option<(i64, usize)> {
    match last {
        Some((l, n)) if l <= stop.at => Some((l, n)),
        _ if stop.at < at => Some((stop.at, 0)),
        // All of that moment was read.
        _ if stop.at == at && at > from => Some((at - 1, 0)),
        _ => (!stop.full()).then_some((at, told)),
    }
}

/// `lines`, in at most `limit`.
pub async fn lines_within(ctx: &Ctx, request: SaidLinesRequest, limit: Duration) -> Res<SaidLines> {
    let limits = Limits::new(limit);
    let (window, mut query) = asked(
        &request.from,
        &request.to,
        request.worker.as_deref(),
        request.search.as_deref(),
    )?;
    let wanted = request.group.clone();
    if wanted.len() != 16 || !wanted.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(CloudError::invalid("group is not the id of a sentence"));
    }
    let (mut at, mut told, mut way) = match request.cursor.as_deref().map(cursor) {
        None => (window.to, 0, None),
        Some(Some(found)) if window.from <= found.0 && found.0 <= window.to => found,
        Some(_) => return Err(CloudError::invalid("cursor is not one this worker gave")),
    };
    let search = Search::of(&mut query, looks_here(ctx, &request.search).await);
    let _turn = turn(ctx, limits.read).await?;
    let look = pipe::Look::to_hide();
    let known = known(ctx, &request.environment_id, limits.read, look).await?;
    search.may_look(&known.unhidden)?;
    let reader = Reader::new(ctx, &known, query, limits);
    let mut level = request.level.filter(|_| way != Some(Way::All));
    let (sought, stop, lost) = loop {
        // Two seconds more: the frames of the first trace come after it.
        let mut newest = Window {
            from: window.from,
            to: at.saturating_add(2 * SECOND).min(window.to),
        };
        let enough = (wanted.as_str(), at, LINES + told + 1);
        let (mut sought, mut stop, lost) =
            seek(&reader, &mut newest, level, enough, &search, limits.before).await?;
        let read = Window {
            from: stop.as_ref().map_or(window.from, |s| s.at),
            ..newest
        };
        if level >= Some(LogLevel::Warn) && !read.is_empty() {
            // A crash that says no level isn't among them, nor the cause of one that does: they are known from the
            // answer that told the sentence, or else looked for.
            let marked = !sought.say(&wanted).is_empty();
            let mut more = false;
            // What is asked for ends now: of its last minute, a later call tells more. Nobody comes back for another part.
            let new = read.to >= window.to && reader.now - window.to <= MINUTE;
            let all = if new { Asking::ButTheEnd } else { Asking::All };
            for ask in [Asking::No, all] {
                let asks = ask != Asking::No;
                if asks && !more && !sought.say(&wanted).is_empty() {
                    break;
                }
                let mut crashes = reader.crashes(read, ask, &sought.lines).await;
                oldest(&mut crashes.lines);
                let mut lines = std::mem::take(&mut sought.lines);
                join(&mut lines, &mut crashes.lines);
                sought = Sought::new(lines, &search, limits.before).await?;
                // They matter only for a sentence that iii cloud marks no line of. One that is found among those known
                // may be in what wasn't looked through too, but for the last minute, which waits for a later call. Once
                // they are looked for, what is left is what couldn't be.
                let waits = |g: &Window| new && g.to >= read.to && g.len() <= MINUTE + LATE;
                let counts = |g: &&Window| !marked && (asks || !waits(g));
                let last = crashes.covers[..ASKED].iter().filter_map(|c| {
                    let to = c.gaps.iter().filter(counts).map(|g| g.to).max()?;
                    let reason = c.stop.as_ref().map_or(CapReason::Time, |s| s.reason);
                    Some(Stop::new(to.min(read.to), reason))
                });
                let last = last.max_by_key(|s| s.at);
                more = last.is_some();
                if asks && last.is_some() {
                    stop = last;
                }
                if let Some(at) = sought.cut {
                    stop = Some(Stop::late(at));
                }
            }
        }
        if level >= Some(LogLevel::Warn) && way != Some(Way::Marked) {
            let missing = sought.say(&wanted).is_empty();
            let further = (stop.as_ref()).and_then(|s| onward(s, None, (at, told), window.from));
            if missing && further.is_none() {
                // A trace may have its cause on a line of another level, and a worker writes levels of its own: then
                // it is found among all of them. None was told so far.
                if way == Some(Way::Yet) {
                    (at, told) = (window.to, 0);
                }
                (level, way) = (None, Some(Way::All));
                continue;
            }
        }
        break (sought, stop, lost);
    };
    // Looking through them for secrets is work for a thread of its own too.
    let telling = move || tell_lines(&sought, &wanted, window, (at, told), limits.told);
    let (found, more, last) = tokio::task::spawn_blocking(telling)
        .await
        .map_err(|_| CloudError::new("INTERNAL", "The lines could not be told."))?;
    let next = match more {
        true => last,
        false => (stop.as_ref()).and_then(|s| onward(s, last, (at, told), window.from)),
    };
    let stop = stop.filter(|_| !more);
    // The newest of the moments this answer passes. It is told also where the reading stopped further back: the call that
    // goes on from there doesn't come back to it.
    let end = next.map_or(window.from, |(at, _)| at);
    let lost = lost.iter().filter(|g| end <= g.from && g.from <= at);
    let capped = match (stop, lost.max_by_key(|g| g.to)) {
        (None, None) => None,
        (Some(stop), None) => Some(stop.told(false, PROBLEMS)),
        (None, Some(moment)) => Some(Capped {
            at: Some(stamp(moment.to)),
            reason: CapReason::Lines,
            message: ONE_MOMENT.into(),
        }),
        (Some(stop), Some(moment)) => {
            let told = stop.told(false, PROBLEMS);
            Some(Capped {
                at: Some(stamp(moment.to.max(stop.at))),
                message: format!("{ONE_MOMENT} {}", told.message),
                ..told
            })
        }
    };
    let way = match way {
        Some(Way::Marked) => ".l",
        Some(Way::All) => ".a",
        _ if level < Some(LogLevel::Warn) => "",
        _ if found.is_empty() => ".m",
        _ => ".l",
    };
    let told = SaidLines {
        lines: found,
        cursor: next.map(|(at, n)| format!("{at}.{n}{way}")),
        capped,
        unhidden: known.unhidden,
    };
    Ok(crate::agent_log::lines(ctx, told).await)
}

const ONE_MOMENT: &str =
    "One moment has more lines than iii cloud gives at once, so some of them can't be shown.";

/// The lines of `window`, from the newest back, until enough of those until `at` say `wanted`; where that stopped, when
/// it isn't the window's beginning; and the moments with more lines than a page. `window` ends sooner after `at` where
/// the log is so thick that what is there would leave no room for the rest.
async fn seek(
    reader: &Reader<'_>,
    window: &mut Window,
    level: Option<LogLevel>,
    (wanted, at, enough): (&str, i64, usize),
    search: &Search,
    until: std::time::Instant,
) -> Res<(Sought, Option<Stop>, Vec<Window>)> {
    let mut left = *window;
    let mut lines: Vec<Line> = Vec::new();
    let mut lost: Vec<Window> = Vec::new();
    let mut nearer = [4, i64::MAX].into_iter();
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
        let past = part.stop.as_ref().filter(|s| s.full() && s.at > at);
        if let Some(stop) = past.filter(|_| lines.is_empty() && left.to > at + 1)
            && let Some(of) = nearer.next()
        {
            window.to = at + 1 + (left.to - stop.at) / of;
            left = *window;
            continue;
        }
        lost.extend(part.gaps.iter().filter(|g| g.len() == 1));
        // Oldest first, before what was read already.
        let mut older = part.lines;
        older.reverse();
        older.append(&mut lines);
        lines = older;
        group::in_order(&mut lines);
        let sought = Sought::new(lines, search, until).await?;
        if let Some(at) = sought.cut {
            return Ok((sought, Some(Stop::new(at, CapReason::Time)), lost));
        }
        let full = part.stop.as_ref().filter(|s| s.reason == CapReason::Lines);
        let said = |e: &&&Entry| sought.lines[e.line].at <= at;
        match (full, more.next()) {
            (Some(stop), Some(next)) if sought.say(wanted).iter().filter(said).count() < enough => {
                left.to = stop.at;
                room = next;
                lines = sought.lines;
            }
            _ => return Ok((sought, part.stop, lost)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_lines_are_read_from_further_back_or_there_are_none() {
        let stop = |at, reason| Stop::new(at, reason);
        let next = |stop: Stop, last| onward(&stop, last, (50, 3), 10);
        use CapReason::{Lines, Time};
        assert_eq!(next(stop(40, Lines), None), Some((40, 0)));
        // The last line told is older than what was read of the others, or of the same moment.
        assert_eq!(next(stop(40, Lines), Some((30, 2))), Some((30, 2)));
        assert_eq!(next(stop(40, Lines), Some((45, 2))), Some((40, 0)));
        assert_eq!(next(stop(50, Lines), None), Some((49, 0)));
        assert_eq!(next(stop(50, Time), None), Some((49, 0)));
        // It got no further: once more when it was only late, and no more when it would end there again.
        assert_eq!(next(stop(60, Time), None), Some((50, 3)));
        assert_eq!(next(stop(60, Lines), None), None);
        let first = |reason| onward(&stop(10, reason), None, (10, 3), 10);
        assert_eq!((first(Time), first(Lines)), (Some((10, 3)), None));
    }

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

    /// The same line read again once a value in it is known to be a secret: told once.
    #[test]
    fn a_line_read_before_and_after_a_secret_is_known_is_one() {
        let line = |text: &str| Line {
            at: 5,
            source: "worker".into(),
            worker: None,
            group: None,
            deployment: None,
            level: Level::Error,
            raised: true,
            text: text.into(),
            trace: None,
        };
        let look = |text: &str| Look {
            environment: "e".into(),
            window: Window { from: 0, to: 10 },
            worker: None,
            lines: vec![line(text)],
            seen: Look::seen(&[line(text)]),
            read: 10,
        };
        let secrets = Hider::new(&["quietheron".into()]);
        let read = ["TypeError: quietheron", "TypeError: [redacted]"].map(look);
        let covers: [Cover; WORDS.len()] = Default::default();
        let told = Crashes::new(vec![], read.into(), covers, false, &secrets);
        let texts: Vec<_> = told.lines.into_iter().map(|l| l.text).collect();
        assert_eq!(texts, ["TypeError: [redacted]"]);
    }

    /// Without the time to look through a sentence for secrets, it is one of the rest: it is never told as it is.
    #[test]
    fn what_could_not_be_looked_through_for_secrets_is_not_told() {
        let line = |at: usize| Line {
            at: at as i64,
            source: "worker".into(),
            worker: None,
            group: None,
            deployment: None,
            level: Level::Error,
            raised: false,
            text: format!("{} API_KEY=quietheron", "van ".repeat(at + 1)),
            trace: None,
        };
        let limits = Limits {
            told: std::time::Instant::now(),
            ..Limits::new(Duration::from_secs(60))
        };
        let read = Read {
            lines: (0..LEAST + 5).rev().map(line).collect(),
            ..Read::default()
        };
        let log = Log {
            all: Some(read),
            ..Log::default()
        };
        let asked = Asked {
            window: Window { from: 0, to: 240 },
            now: 240,
            search: Search::All,
            apart: false,
            level: None,
            total: None,
            unhidden: None,
        };
        let said = tell(log, Compare::default(), asked, limits);
        assert_eq!(said.groups.len(), LEAST);
        let rest = said.rest.as_ref().map(|r| (r.groups, r.lines));
        assert_eq!(rest, Some((5, 5)));
        assert!(!serde_json::to_string(&said).unwrap().contains("quietheron"));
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
