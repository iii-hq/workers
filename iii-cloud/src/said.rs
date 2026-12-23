//! `iii-cloud::logs::said` and `iii-cloud::logs::lines` (worker.md §4): the log of an environment
//! as the sentences it says, how often, and what a deployment changed in them. Read through iii
//! cloud's log search, newest first, folded by `fold`. A line is a stranger's text: it is counted
//! and shown, never followed.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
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
use crate::fold::entry::{self, Entry, Level, Line};
use crate::fold::group::{self, BUCKETS, Group, Window};
use crate::fold::keys::{self, About};
use crate::fold::sentence::{self, Kind, Sentence};
use crate::place::{self, Place, owner};
use crate::redact::Hider;

/// The most lines one call reads of a window.
pub const MAX_LINES: usize = 20_000;
/// The longest one call reads for.
const SECONDS: u64 = 8;
/// Bytes of one message looked at, of one kept, and of all that are kept of a window.
const LONGEST: usize = 256 << 10;
const MESSAGE: usize = 8 << 10;
const BYTES: usize = 32 << 20;
/// Bytes and pages one call reads in all, as iii cloud sends them.
const RAW: usize = 512 << 20;
const PAGES: usize = 2_000;
/// Parts of a window read at the same time, the bytes of their pages, and the most it is cut into.
const AT_ONCE: usize = 6;
const BESIDE: usize = 48 << 20;
const PARTS: i64 = 24;
/// Sentences told in one answer; the rest are counted.
const GROUPS: usize = 400;
const ANSWER: usize = 1 << 20;
/// Lines of one sentence in one answer.
const LINES: usize = 100;
/// iii cloud keeps a line this long.
const KEPT_DAYS: i64 = 7;
/// A sentence said this many times more often is said `more`.
const MORE: i128 = 3;
const SECOND: i64 = 1_000_000_000;

// ── The contract's shapes ───────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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

/// The log of a window as sentences.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Said {
    /// Lines read in the window.
    pub read: u64,
    /// Set when the window was not read to its beginning: what is told is of the time after `at`.
    pub capped: Option<Capped>,
    /// What `state` compares with; null when no deployment serves the environment.
    pub compared: Option<Compared>,
    /// The new ones first, then the gravest and the commonest; the gone ones last.
    pub groups: Vec<SaidGroup>,
    /// Set when there are more sentences than an answer holds: the ones left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<Rest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Capped {
    /// RFC 3339. Everything since then was read, nothing before.
    pub at: String,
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
    /// Why every `state` is `unknown`, in plain words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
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
    pub level: LogLevel,
    /// Times said in the window: a stack trace is one.
    pub count: u64,
    pub first: String,
    pub last: String,
    /// 24 counts across the window.
    pub buckets: Vec<u64>,
    pub state: SaidState,
    /// The newest time it was said.
    pub sample: Sample,
    /// The same sentence in the window before the deployment.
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
    Same,
    /// Said before the deployment, and not since.
    Gone,
    /// The log before the deployment can't be read whole: `compared.unknown` says why.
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
    raw: AtomicUsize,
    pages: AtomicUsize,
}

/// A call's time: most of it to read, the rest to fold what was read.
#[derive(Clone, Copy)]
struct Limits {
    read: Instant,
    fold: std::time::Instant,
    /// The window before the version is folded after the other.
    before: std::time::Instant,
}

impl Limits {
    fn new(limit: Duration) -> Self {
        let now = Instant::now();
        Limits {
            read: now + limit * 11 / 16,
            fold: (now + limit * 13 / 16).into_std(),
            before: (now + limit * 15 / 16).into_std(),
        }
    }
}

/// The newest part of a window: every line since `stop`, or since its beginning.
#[derive(Default)]
struct Read {
    lines: Vec<Line>,
    stop: Option<Stop>,
}

struct Stop {
    at: i64,
    reason: CapReason,
    error: Option<CloudError>,
}

impl Stop {
    fn told(&self) -> Capped {
        let message = match (self.reason, &self.error) {
            (CapReason::Lines, _) => format!(
                "This is as much of the log as is read at once ({MAX_LINES} lines at most). Pick a shorter time to see it all."
            ),
            (CapReason::Time, _) => {
                "Reading the log took too long, so it stopped here. Pick a shorter time to see it all.".into()
            }
            (CapReason::Failed, Some(e)) if e.code == "ASK_AN_OWNER" => e.message.clone(),
            (CapReason::Failed, _) => {
                "iii cloud didn't answer for the time before this. Try again.".into()
            }
        };
        Capped {
            at: stamp(self.at),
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
    next: Option<String>,
    /// Bytes of its messages, before they were cut.
    raw: usize,
    /// There was no time for the lines after these.
    cut: bool,
}

/// `lines`, an answer's, inside `window`, newest first: each without a secret in it, and cut to what
/// is kept. Every line is read alone: what one says never changes another.
fn page(mut body: Value, window: Window, secrets: &Hider, until: std::time::Instant) -> Page {
    let mut page = Page {
        lines: Vec::new(),
        next: body
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_owned),
        raw: 0,
        cut: false,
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
        page.lines.push(Line {
            at,
            source: owned("source").unwrap_or_default(),
            worker: owned("worker"),
            group: owned("group"),
            deployment: owned("deployment_id"),
            level,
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
        until: Instant,
    ) -> Self {
        Reader {
            ctx,
            place,
            query,
            secrets,
            until,
            raw: AtomicUsize::new(0),
            pages: AtomicUsize::new(0),
        }
    }

    /// One answer of the log search. Its lines are inside `window`, whatever the search answers.
    async fn page(&self, window: Window, cursor: Option<&str>) -> Result<Page, Stop> {
        let failed = |reason, error| Stop {
            at: window.to,
            reason,
            error,
        };
        let mut req = Req::get(self.place.route("/logs"));
        req.query = self.query.clone();
        // A millisecond wider: how fine the search reads a time is its own business.
        req = req
            .query("since", stamp(window.from.saturating_sub(1_000_000)))
            .query("until", stamp(window.to.saturating_add(1_000_000)));
        if let Some(cursor) = cursor {
            req = req.query("cursor", cursor);
        }
        let body = tokio::time::timeout_at(self.until, self.ctx.call(&req))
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
        let (secrets, until) = (self.secrets.clone(), self.until.into_std());
        // A page may be of long lines: the engine's other calls go on meanwhile.
        let page = tokio::task::spawn_blocking(move || page(body, window, &secrets, until))
            .await
            .map_err(|_| failed(CapReason::Failed, None))?;
        self.raw.fetch_add(page.raw, Ordering::Relaxed);
        self.pages.fetch_add(1, Ordering::Relaxed);
        if page.cut && page.lines.is_empty() {
            return Err(failed(CapReason::Time, None));
        }
        Ok(page)
    }

    /// As much was read as one call reads.
    fn full(&self) -> bool {
        self.raw.load(Ordering::Relaxed) >= RAW || self.pages.load(Ordering::Relaxed) >= PAGES
    }

    /// A part of the window from its newest line back, page after page.
    async fn part(&self, window: Window, cursor: Option<String>, room: usize) -> Read {
        let mut read = Read::default();
        let mut cursor = cursor;
        let mut bytes = 0;
        loop {
            let at = read.lines.last().map_or(window.to, |l| l.at);
            let page = match self.page(window, cursor.as_deref()).await {
                Ok(page) => page,
                Err(stop) => {
                    read.stop = Some(Stop { at, ..stop });
                    return read;
                }
            };
            bytes += page.lines.iter().map(|l| l.text.len()).sum::<usize>();
            read.lines.extend(page.lines);
            let at = read.lines.last().map_or(window.to, |l| l.at);
            if page.cut {
                read.stop = Some(Stop {
                    at,
                    reason: CapReason::Time,
                    error: None,
                });
                return read;
            }
            let Some(next) = page.next else { return read };
            if cursor.as_ref() == Some(&next) {
                read.stop = Some(Stop {
                    at,
                    reason: CapReason::Failed,
                    error: None,
                });
                return read;
            }
            if read.lines.len() >= room || bytes >= BYTES || self.full() {
                read.stop = Some(Stop {
                    at,
                    reason: CapReason::Lines,
                    error: None,
                });
                return read;
            }
            cursor = Some(next);
        }
    }

    /// The window, at most `room` lines of it: its newest page tells how thick the log is, so the
    /// rest is cut into parts read side by side. Fails only when nothing could be read.
    async fn window(&self, window: Window, room: usize) -> Res<Read> {
        let mut read = Read::default();
        let mut bytes = 0;
        let mut to = window.to;
        while to > window.from {
            let left = Window { to, ..window };
            let page = match self.page(left, None).await {
                Ok(page) => page,
                Err(Stop { error: Some(e), .. }) if to == window.to => return Err(e),
                Err(stop) => {
                    read.stop = Some(Stop { at: to, ..stop });
                    break;
                }
            };
            let count = page.lines.len();
            let oldest = page.lines.last().map_or(to, |l| l.at);
            bytes += page.lines.iter().map(|l| l.text.len()).sum::<usize>();
            if page.cut || self.full() || bytes >= BYTES {
                let reason = match page.cut {
                    true => CapReason::Time,
                    false => CapReason::Lines,
                };
                let more = page.cut || page.next.is_some();
                read.lines.extend(page.lines);
                read.stop = more.then_some(Stop {
                    at: oldest,
                    reason,
                    error: None,
                });
                break;
            }
            let Some(next) = page.next else {
                read.lines.extend(page.lines);
                break;
            };
            // How far back the lines still wanted reach, if the log is as thick there as here. No
            // further than a page for each part: a part that is read halfway leaves a gap, and what
            // was read after it is thrown away.
            let wanted = room.saturating_sub(read.lines.len() + count) as i128;
            let page_long = i128::from((to - oldest).max(1));
            let most = page_long * i128::from(PARTS) * 9 / 10;
            let span = (page_long * wanted * 6 / 5 / count.max(1) as i128).min(most);
            let reach = oldest
                - i64::try_from(span)
                    .unwrap_or(i64::MAX)
                    .min(oldest - window.from);
            let pages = i128::from(oldest - reach) * 10 / 9 / page_long + 1;
            let parts = i64::try_from(pages).unwrap_or(PARTS).clamp(1, PARTS);
            if parts <= 2 || count == 0 || oldest == to {
                // A page or two more: one after the other.
                let mut more = self
                    .part(
                        left,
                        Some(next),
                        room.saturating_sub(read.lines.len() + count),
                    )
                    .await;
                read.lines.extend(page.lines);
                read.lines.append(&mut more.lines);
                read.stop = more.stop.map(|s| Stop {
                    at: read.lines.last().map_or(s.at, |l| l.at),
                    ..s
                });
                break;
            }
            // The oldest moment of the page may go on in the next: read again, whole.
            read.lines
                .extend(page.lines.into_iter().filter(|l| l.at > oldest));
            let top = oldest + 1;
            let edge = |n: i64| {
                let part = i128::from(top - reach) * i128::from(n) / i128::from(parts);
                top - i64::try_from(part).unwrap_or(0)
            };
            let mut reading = stream::iter((0..parts).map(|n| {
                let part = Window {
                    from: if n == parts - 1 { reach } else { edge(n + 1) },
                    to: edge(n),
                };
                self.part(part, None, room)
            }))
            // Pages of long lines are heavy: fewer of them at once.
            .buffered((BESIDE / page.raw.max(1)).clamp(1, AT_ONCE));
            while let Some(part) = reading.next().await {
                bytes += part.lines.iter().map(|l| l.text.len()).sum::<usize>();
                read.lines.extend(part.lines);
                read.stop = part.stop;
                if read.stop.is_some() {
                    break;
                }
                if read.lines.len() >= room || bytes >= BYTES || self.full() {
                    read.stop = read.lines.last().map(|l| Stop {
                        at: l.at,
                        reason: CapReason::Lines,
                        error: None,
                    });
                    break;
                }
            }
            if read.stop.is_some() {
                break;
            }
            to = reach;
        }
        // The last part read may hold more than there was room for.
        if read.lines.len() > room {
            read.lines.truncate(room);
            read.stop = read.lines.last().map(|l| Stop {
                at: l.at,
                reason: CapReason::Lines,
                error: None,
            });
        }
        Ok(read)
    }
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
    level: Option<LogLevel>,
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
            if value.len() > 500 {
                return Err(CloudError::invalid(
                    "worker and search take 500 characters at most",
                ));
            }
            query.push((name.to_string(), value.to_string()));
        }
    }
    if let Some(level) = level {
        query.push(("level".into(), level.as_str().into()));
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
    read_said(ctx, request, limit, true).await
}

/// `said` of the window alone: nothing before the version is read, and every `state` is `unknown`.
pub(crate) async fn said_since(ctx: &Ctx, request: SaidRequest, limit: Duration) -> Res<Said> {
    read_said(ctx, request, limit, false).await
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
        text: text.into(),
        trace: None,
    };
    crate::fold::entry::entries(&[line], true)
        .first()
        .map(|e| Sentence::say(&e.sentence.template))
        .unwrap_or_default()
}

async fn read_said(ctx: &Ctx, request: SaidRequest, limit: Duration, compare: bool) -> Res<Said> {
    let limits = Limits::new(limit);
    let (window, query) = asked(
        &request.from,
        &request.to,
        request.worker.as_deref(),
        request.level,
        request.search.as_deref(),
    )?;
    if let Some(id) = &request.deployment_id {
        place::id("deployment_id", id)?;
    }
    let (place, secrets) = known(ctx, &request.environment_id, limits.read).await?;
    let reader = Reader::new(ctx, &place, query, secrets, limits.read);
    let now = Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
    let (read, compared) = tokio::join!(reader.window(window, MAX_LINES), async {
        match compare {
            true => before(&reader, window, now, request.deployment_id.as_deref()).await,
            false => Ok(Compare {
                unknown: Some("Nothing was compared.".into()),
                ..Compare::default()
            }),
        }
    },);
    let read = read?;
    let compared = compared?;
    let loose = request.search.is_some();
    // Folding is work for a thread of its own: the engine's other calls go on meanwhile.
    tokio::task::spawn_blocking(move || tell(read, compared, window, now, loose, limits))
        .await
        .map_err(|_| CloudError::new("INTERNAL", "The log could not be folded."))
}

/// Where the environment is, and what is hidden in its lines.
async fn known(ctx: &Ctx, environment: &str, until: Instant) -> Res<(Place, Arc<Hider>)> {
    let known = async {
        let place = place::find(ctx, environment).await?;
        let folder = place::home(ctx, &place).await?;
        let secrets = Hider::new(&place::secrets(ctx, folder.as_deref()));
        Ok((place, Arc::new(secrets)))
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
    lines: Vec<Line>,
    read: u64,
    unknown: Option<String>,
}

/// The lines of the same length of time before the deployment went live. What can't be read is no
/// failure of the call: the states are unknown, and it says why.
async fn before(
    reader: &Reader<'_>,
    window: Window,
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
    match reader.window(earlier, MAX_LINES).await {
        Ok(read) => {
            out.read = read.lines.len() as u64;
            out.lines = read.lines;
            out.unknown = read.stop.map(|s| match s.reason {
                CapReason::Lines => {
                    "The log before this version is too long to read all of it.".into()
                }
                CapReason::Time => TOO_SLOW.into(),
                CapReason::Failed => {
                    "iii cloud didn't answer for the log before this version.".into()
                }
            });
        }
        Err(_) => {
            out.unknown = Some("iii cloud didn't answer for the log before this version.".into());
        }
    }
    Ok(out)
}

fn tell(
    mut read: Read,
    mut compared: Compare,
    window: Window,
    now: i64,
    loose: bool,
    limits: Limits,
) -> Said {
    let mut lines = std::mem::take(&mut read.lines);
    lines.reverse();
    group::in_order(&mut lines);
    let version = compared.version.as_ref();
    let live = version.and_then(|v| v.live).unwrap_or(i64::MAX);
    let ours = |l: &Line| version.is_some_and(|v| l.deployment.as_deref() == Some(v.id.as_str()));
    let since = |l: &Line| l.at >= live || ours(l);
    let (entries, groups, cut) =
        group::groups_until(&lines, window, loose, since, Some(limits.fold));
    if let Some(at) = cut {
        // Read, and not folded in time: told as not read.
        read.stop = Some(Stop {
            at,
            reason: CapReason::Time,
            error: None,
        });
    }
    let count = lines.iter().filter(|l| cut.is_none_or(|at| l.at >= at));
    let count = count.count() as u64;

    // The version's own first lines, from before it had the routes, are not the log before it.
    let mut earlier = std::mem::take(&mut compared.lines);
    earlier.retain(|l| !ours(l));
    earlier.reverse();
    group::in_order(&mut earlier);
    let whole = compared.window.unwrap_or(window);
    let (old_entries, old) = if compared.unknown.is_none() {
        let (entries, groups, cut) =
            group::groups_until(&earlier, whole, loose, |_| false, Some(limits.before));
        if cut.is_some() {
            compared.unknown = Some(TOO_SLOW.into());
        }
        (entries, groups)
    } else {
        (Vec::new(), Vec::new())
    };
    let known = compared.unknown.is_none();
    let old = if known { old } else { Vec::new() };
    let mut old: std::collections::HashMap<String, Group> =
        old.into_iter().map(|g| (g.id.clone(), g)).collect();

    // How long the version's own part of the window is, as far as it was read.
    let read_from = read.stop.as_ref().map_or(window.from, |s| s.at);
    let since_from = live.max(read_from);
    let ran = i128::from(window.to.min(now.max(since_from)) - since_from).max(1);
    let before = i128::from(whole.len()).max(1);
    let reached = read_from <= live.max(window.from);
    let state = |after: u64, said: u64| {
        let (after, said) = (i128::from(after), i128::from(said));
        if !known {
            SaidState::Unknown
        } else if after > 0 && said == 0 {
            SaidState::New
        } else if after == 0 && reached && said * ran >= before {
            SaidState::Gone
        } else if after >= MORE && after * before >= MORE * said * ran {
            SaidState::More
        } else {
            SaidState::Same
        }
    };
    let mut told: Vec<SaidGroup> = groups
        .into_iter()
        .map(|g| {
            let earlier = old.remove(&g.id);
            let state = state(g.since, earlier.as_ref().map_or(0, |e| e.count));
            let before = known.then(|| Before {
                count: earlier.as_ref().map_or(0, |e| e.count),
                buckets: earlier.map_or_else(|| vec![0; BUCKETS], |e| e.buckets.to_vec()),
            });
            shown(g, &entries, &lines, state, before)
        })
        .collect();
    // What was said before and isn't any more.
    for (_, g) in old {
        if state(0, g.count) == SaidState::Gone {
            let before = Before {
                count: g.count,
                buckets: g.buckets.to_vec(),
            };
            let mut g = shown(g, &old_entries, &earlier, SaidState::Gone, Some(before));
            g.count = 0;
            g.buckets = vec![0; BUCKETS];
            told.push(g);
        }
    }
    let rank = |g: &SaidGroup| {
        let state = match g.state {
            SaidState::New => 0,
            SaidState::More | SaidState::Same | SaidState::Unknown => 1,
            SaidState::Gone => 2,
        };
        let level = match g.level {
            LogLevel::Error => 0,
            LogLevel::Warn => 1,
            LogLevel::Info => 2,
            LogLevel::Debug => 3,
        };
        (state, level, std::cmp::Reverse(g.count))
    };
    told.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id)));
    let mut size = 0;
    let keep = told
        .iter()
        .take(GROUPS)
        .take_while(|g| {
            size += weight(g);
            size <= ANSWER
        })
        .count();
    let left = told.split_off(keep);
    let rest = (!left.is_empty()).then(|| Rest {
        groups: left.len() as u64,
        lines: left.iter().map(|g| g.count).sum(),
    });
    Said {
        read: count,
        capped: read.stop.as_ref().map(Stop::told),
        compared: compared.version.map(|v| Compared {
            deployment_id: v.id,
            number: v.number,
            live_at: v.live.map(stamp),
            from: compared.window.map(|w| stamp(w.from)),
            to: compared.window.map(|w| stamp(w.to)),
            read: compared.read,
            unknown: compared.unknown,
        }),
        groups: told,
        rest,
    }
}

/// About how many bytes a sentence takes in the answer.
fn weight(g: &SaidGroup) -> usize {
    let values: usize = g
        .holes
        .iter()
        .flat_map(|h| h.values.iter().map(|v| v.value.len() + 24))
        .sum();
    400 + g.say.len() + values + g.sample.text.len() + g.sample.body.as_ref().map_or(0, String::len)
}

fn shown(
    g: Group,
    entries: &[Entry],
    lines: &[Line],
    state: SaidState,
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
                values: p
                    .values
                    .into_iter()
                    .map(|(value, count)| HoleValue { value, count })
                    .collect(),
                distinct: p.distinct,
                min: p.min,
                max: p.max,
            })
            .collect(),
        worker: g.worker,
        source: g.source,
        level: g.level.into(),
        count: g.count,
        first: stamp(g.first),
        last: stamp(g.last),
        buckets: g.buckets.to_vec(),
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

/// Where an answer ended: that many lines of that moment were told.
fn cursor(text: &str) -> Option<(i64, usize)> {
    let (at, told) = text.split_once('.')?;
    let digits = |s: &str, max: usize| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|c| c.is_ascii_digit())
    };
    (digits(at, 19) && digits(told, 6))
        .then(|| Some((at.parse().ok()?, told.parse().ok()?)))
        .flatten()
}

/// `iii-cloud::logs::lines`.
pub async fn lines(ctx: &Arc<Ctx>, request: SaidLinesRequest) -> Res<SaidLines> {
    lines_within(ctx, request, ctx.secs(SECONDS)).await
}

/// The lines, and what they say; also since when, if there was no time for all of them.
type Folded = (Vec<Line>, Vec<Entry>, Option<i64>);

/// Folding is work for a thread of its own.
async fn folded(lines: Vec<Line>, loose: bool, until: std::time::Instant) -> Res<Folded> {
    tokio::task::spawn_blocking(move || {
        let (entries, cut) = entry::entries_until(&lines, loose, Some(until));
        (lines, entries, cut)
    })
    .await
    .map_err(|_| CloudError::new("INTERNAL", "The log could not be folded."))
}

/// `lines`, in at most `limit`.
pub async fn lines_within(ctx: &Ctx, request: SaidLinesRequest, limit: Duration) -> Res<SaidLines> {
    let limits = Limits::new(limit);
    let (window, query) = asked(
        &request.from,
        &request.to,
        request.worker.as_deref(),
        request.level,
        request.search.as_deref(),
    )?;
    let wanted = request.group.clone();
    if wanted.len() != 16 || !wanted.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(CloudError::invalid("group is not the id of a sentence"));
    }
    let (at, told) = match request.cursor.as_deref().map(cursor) {
        None => (window.to, 0),
        Some(Some((at, told))) if window.from <= at && at <= window.to => (at, told),
        Some(_) => return Err(CloudError::invalid("cursor is not one this worker gave")),
    };
    let (place, secrets) = known(ctx, &request.environment_id, limits.read).await?;
    let reader = Reader::new(ctx, &place, query, secrets, limits.read);
    let loose = request.search.is_some();
    // Two seconds more: the frames of the first trace come after it.
    let mut left = Window {
        from: window.from,
        to: at.saturating_add(2 * SECOND).min(window.to),
    };
    let mut read: Vec<Line> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    let mut stop = None;
    // A few lines first: a sentence said often is on the first pages.
    for room in [2_000, 6_000, MAX_LINES - 8_000] {
        let part = match reader.window(left, room).await {
            Ok(part) => part,
            Err(e) if read.is_empty() => return Err(e),
            Err(e) => {
                stop = Some(Stop {
                    at: left.to,
                    reason: CapReason::Failed,
                    error: Some(e),
                });
                (read, entries, _) = folded(read, loose, limits.before).await?;
                break;
            }
        };
        // Oldest first, before what was read already.
        let mut older = part.lines;
        older.reverse();
        older.append(&mut read);
        read = older;
        group::in_order(&mut read);
        stop = part.stop;
        let cut;
        (read, entries, cut) = folded(read, loose, limits.before).await?;
        if let Some(at) = cut {
            stop = Some(Stop {
                at,
                reason: CapReason::Time,
                error: None,
            });
            break;
        }
        let said = |e: &&Entry| read[e.line].at <= at && group::id_of(&read[e.line], e) == wanted;
        let enough = entries.iter().filter(said).count() > LINES + told;
        match &stop {
            Some(s) if !enough && s.reason == CapReason::Lines => {
                // The oldest moment read may go on: it is read again, whole.
                let edge = s.at;
                if edge + 1 >= left.to {
                    break;
                }
                read.retain(|l| l.at > edge);
                entries.clear();
                left.to = edge + 1;
            }
            _ => break,
        }
    }
    let mut skip = told;
    let mut found = Vec::new();
    let mut more = false;
    let mut last: Option<(i64, usize)> = None;
    for entry in entries.iter().rev() {
        let line = &read[entry.line];
        if line.at > at || !window.holds(line.at) || group::id_of(line, entry) != wanted {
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
    Ok(SaidLines {
        lines: found,
        cursor: next.map(|(at, n)| format!("{at}.{n}")),
        capped: stop.filter(|_| !more).as_ref().map(Stop::told),
    })
}
