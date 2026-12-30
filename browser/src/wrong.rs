//! What went wrong on a page since it was opened: requests that got no good
//! answer, and what its scripts threw or reported. One row for each thing,
//! however often it happens, and no sentence: a screen words them. All of it is
//! what Chromium tells anyway, so a page is asked nothing; the answer of a failed
//! request is read when somebody asks for it, and never otherwise.
//!
//! A page writes much of this, and it may hold a person's data. It stays in
//! memory, in no log, and goes out under names that have `secret`, which the SDK
//! leaves out of traces.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::cdp::browser_protocol::log::{EventEntryAdded, LogEntryLevel};
use chromiumoxide::cdp::browser_protocol::network::{
    BlockedReason, EventLoadingFailed, EventLoadingFinished, EventRequestWillBeSent,
    EventResponseReceived, GetResponseBodyParams, RequestId, ResourceType,
};
use chromiumoxide::cdp::browser_protocol::page::EventFrameNavigated;
use chromiumoxide::cdp::js_protocol::runtime::{
    ConsoleApiCalledType, EventConsoleApiCalled, EventExceptionRevoked, EventExceptionThrown,
    RemoteObject, StackTrace,
};
use futures::{FutureExt, StreamExt};
use schemars::JsonSchema;
use serde::Serialize;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use url::Url;

use crate::session::{Session, Sessions, TITLE_SOURCE, now_ms, remote_object_text};

/// Rows of one page. The oldest goes for the next.
const MAX_ROWS: usize = 50;
/// Rows of a tab, with those of pages a person can go back to.
const MAX_KEPT: usize = 200;
/// Characters of a row's text and path.
const MAX_TEXT: usize = 200;
/// Characters of an answer, a stack and an address in the detail.
const MAX_DETAIL: usize = 2_000;
/// Requests under way that are remembered.
const MAX_ASKED: usize = 2_048;
/// Icons this worker asked for that are remembered.
const MAX_ICONS: usize = 8;
/// Exceptions of a row that a page can take back.
const MAX_THROWN: usize = 8;
/// What goes wrong in this time is told at once: a page that breaks breaks in
/// many places.
const GATHER: Duration = Duration::from_secs(1);
/// A page whose thread hangs gives no answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A server answered a request with a 4xx or a 5xx: `status`.
    Answered,
    /// A request got no answer that the page may use: `error`.
    Unreachable,
    /// A script threw, and nothing caught it.
    Threw,
    /// The page called `console.error`, or Chromium wrote an error of its own on
    /// the page's console: what a page's rules or another site's stopped.
    Logged,
}

/// What a request was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Of {
    /// The page itself.
    Page,
    /// A page in the page.
    Frame,
    Picture,
    Style,
    Script,
    Font,
    /// Sound, video and its subtitles.
    Media,
    /// What a script asked for.
    Data,
    Other,
}

impl Of {
    fn resource(resource: Option<&ResourceType>, is_main_frame: bool) -> Self {
        match resource {
            Some(ResourceType::Document) if is_main_frame => Self::Page,
            Some(ResourceType::Document) => Self::Frame,
            Some(ResourceType::Image) => Self::Picture,
            Some(ResourceType::Stylesheet) => Self::Style,
            Some(ResourceType::Script) => Self::Script,
            Some(ResourceType::Font) => Self::Font,
            Some(ResourceType::Media | ResourceType::TextTrack) => Self::Media,
            Some(ResourceType::Xhr | ResourceType::Fetch | ResourceType::EventSource) => Self::Data,
            _ => Self::Other,
        }
    }
}

/// One thing that went wrong, however often. What changes from one time to the
/// next is of the last one.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Wrong {
    /// For `browser::wrong::detail`. No row of this or another page had it before.
    pub id: u64,
    pub kind: Kind,
    /// Of a request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Who was asked, or where the script is from, with the port if it is no
    /// usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Of the request, without its query, or of the script.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// What the request was for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<Of>,
    /// What the server said. Of an `unreachable`, that it began to answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i64>,
    /// Chromium's word for why there is no answer, such as
    /// `ERR_NAME_NOT_RESOLVED`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Of the script, from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
    /// The first line of what was thrown or reported, 200 characters at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_text: Option<String>,
    pub times: u64,
    pub first: i64,
    pub last: i64,
    /// From the request to its answer, or to when it was given up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
}

impl Wrong {
    fn new(kind: Kind) -> Self {
        let now = now_ms();
        Self {
            id: 0,
            kind,
            method: None,
            host: None,
            path: None,
            of: None,
            status: None,
            error: None,
            line: None,
            secret_text: None,
            times: 1,
            first: now,
            last: now,
            took_ms: None,
        }
    }

    /// Whether this is `other` once more. A host that doesn't answer is one thing,
    /// whatever it was asked for.
    fn is_again(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.host == other.host
            && self.status == other.status
            && self.error == other.error
            && self.line == other.line
            && self.secret_text == other.secret_text
            && (self.kind == Kind::Unreachable && self.host.is_some()
                || self.path == other.path && self.method == other.method)
    }
}

/// `browser::wrong::detail`: the last time of a row, as far as it is known.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct Detail {
    /// False when there is nothing to show any more: the tab shows another page
    /// (then this comes alone), or Chromium let go of the answer.
    pub kept: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// The request's address, with its query.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// When it happened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// The first 2,000 characters of what the server answered. Absent when that
    /// isn't text, and when there was no answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_answer: Option<String>,
    /// The first 2,000 characters of what was thrown or reported, and where.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_stack: Option<String>,
    /// True when the answer or the stack goes on.
    #[serde(skip_serializing_if = "is_false")]
    pub cut: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

struct Row {
    wrong: Wrong,
    /// The document it is of, by its loader.
    page: Option<String>,
    /// The request whose answer Chromium may still have.
    request: Option<RequestId>,
    url: Option<String>,
    mime_type: Option<String>,
    /// As much as is shown of it, and whether there was more.
    stack: Option<(String, bool)>,
    thrown: Vec<i64>,
}

impl Row {
    fn new(wrong: Wrong, page: Option<String>) -> Self {
        Self {
            wrong,
            page,
            request: None,
            url: None,
            mime_type: None,
            stack: None,
            thrown: Vec::new(),
        }
    }
}

/// A request under way.
struct Asked {
    page: Option<String>,
    method: String,
    url: String,
    of: Of,
    began: f64,
    status: Option<i64>,
}

impl Asked {
    /// Chromium asks every site for it, and most pages have none.
    fn is_usual_icon(&self) -> bool {
        place(&self.url).1.as_deref() == Some("/favicon.ico")
    }

    fn row(self, kind: Kind, error: Option<String>, ended: f64) -> Row {
        let (host, path) = place(&self.url);
        let took_ms = ((ended - self.began) * 1_000.0).round().max(0.0) as u64;
        let wrong = Wrong {
            method: Some(self.method),
            host,
            path,
            of: Some(self.of),
            status: self.status,
            error,
            took_ms: Some(took_ms),
            ..Wrong::new(kind)
        };
        Row {
            url: Some(self.url),
            ..Row::new(wrong, self.page)
        }
    }
}

/// What is known of a tab's pages. Times are the browser's, which may run on
/// another machine.
#[derive(Default)]
struct Pages {
    /// The document on the tab, by its loader. A step inside a single-page app
    /// keeps it, going back to a page that was kept brings the old one again.
    shown: Option<String>,
    /// When it was asked for: what is of before is of another page, or told again
    /// by one that came back.
    opened: f64,
    /// The last document asked for, and when.
    coming: Option<(String, f64)>,
    /// The latest time heard of.
    newest: f64,
    asked: HashMap<String, Asked>,
    /// Icons that this worker's own script asked for: nothing of the page's is
    /// wrong when one of them doesn't come.
    icons: VecDeque<String>,
    rows: Vec<Row>,
    told: usize,
}

impl Pages {
    fn opens(&mut self, event: &EventFrameNavigated) {
        if event.frame.parent_id.is_some() {
            return;
        }
        let page = event.frame.loader_id.inner().to_string();
        let asked_for = self.coming.as_ref().filter(|(coming, _)| *coming == page);
        self.opened = asked_for.map_or(self.newest, |(_, at)| *at);
        self.shown = Some(page);
    }

    fn asks(&mut self, event: &EventRequestWillBeSent, main_frame: &str) {
        let url = &event.request.url;
        let at = event.wall_time.inner() * 1_000.0;
        self.newest = self.newest.max(at);
        let is_main_frame = event
            .frame_id
            .as_ref()
            .is_some_and(|frame| frame.inner() == main_frame);
        let of = Of::resource(event.r#type.as_ref(), is_main_frame);
        let id = event.request_id.inner();
        let method = event.request.method.clone();
        // It was sent on to another address.
        if let Some(asked) = self.asked.get_mut(id) {
            asked.url = cut(url, MAX_DETAIL).0;
            asked.method = method;
            return;
        }
        let loader = event.loader_id.inner().to_string();
        if of == Of::Page {
            self.coming = Some((loader.clone(), at));
        }
        if !["http://", "https://", "file://"]
            .iter()
            .any(|scheme| url.starts_with(scheme))
        {
            return;
        }
        let script = top_of(event.initiator.stack.as_ref());
        if script.is_some_and(|(script, _)| script == TITLE_SOURCE) {
            self.icons.truncate(MAX_ICONS - 1);
            self.icons.push_front(url.clone());
            return;
        }
        if self.asked.len() >= MAX_ASKED {
            self.asked.clear();
        }
        let asked = Asked {
            // The document itself is asked for before the tab shows it. A frame
            // has a loader of its own.
            page: if is_main_frame {
                Some(loader)
            } else {
                self.shown.clone()
            },
            method,
            url: cut(url, MAX_DETAIL).0,
            of,
            began: *event.timestamp.inner(),
            status: None,
        };
        self.asked.insert(id.to_string(), asked);
    }

    fn answers(&mut self, event: &EventResponseReceived) {
        let id = event.request_id.inner();
        let status = event.response.status;
        let Some(asked) = self.asked.get_mut(id) else {
            return;
        };
        asked.status = Some(status);
        // The request that a browser sends before one to another site: Chromium
        // says on the console what came of it.
        if status < 400 || event.r#type == ResourceType::Preflight || asked.is_usual_icon() {
            return;
        }
        // Gone from here, so an answer that also breaks off is one thing.
        let Some(asked) = self.asked.remove(id) else {
            return;
        };
        let mut row = asked.row(Kind::Answered, None, *event.timestamp.inner());
        row.request = Some(event.request_id.clone());
        row.mime_type = Some(event.response.mime_type.clone()).filter(|mime| !mime.is_empty());
        self.add(row);
    }

    fn fails(&mut self, event: &EventLoadingFailed) {
        let Some(asked) = self.asked.remove(event.request_id.inner()) else {
            return;
        };
        let error = event.error_text.trim_start_matches("net::");
        let was_given_up = event.canceled.unwrap_or(false) || error == "ERR_ABORTED";
        // A rule of the operator's, or an extension of theirs.
        let was_forbidden = error == "ERR_BLOCKED_BY_CLIENT"
            || event.blocked_reason == Some(BlockedReason::Inspector);
        // Chromium writes a line about each of these.
        let has_a_line = event.cors_error_status.is_some()
            || matches!(
                event.blocked_reason,
                Some(BlockedReason::Csp | BlockedReason::MixedContent | BlockedReason::Integrity)
            );
        if was_given_up || was_forbidden || has_a_line || asked.is_usual_icon() {
            return;
        }
        let ended = *event.timestamp.inner();
        self.add(asked.row(Kind::Unreachable, Some(error.to_string()), ended));
    }

    fn throws(&mut self, event: &EventExceptionThrown) {
        let details = &event.exception_details;
        let trace = details.stack_trace.as_ref();
        let said = match &details.exception {
            Some(thrown) => remote_object_text(thrown),
            None => details.text.clone(),
        };
        let url = details.url.as_deref().filter(|url| !url.is_empty());
        let at = url.map(|url| (url, details.line_number));
        let at = at.or_else(|| top_of(trace));
        let stamp = *event.timestamp.inner();
        if let Some(row) = self.says(Kind::Threw, stamp, &said, at, trace) {
            row.thrown.push(details.exception_id);
        }
    }

    /// A promise that failed was caught after all.
    fn takes_back(&mut self, event: &EventExceptionRevoked) {
        let id = event.exception_id;
        let Some(index) = self.rows.iter().position(|row| row.thrown.contains(&id)) else {
            return;
        };
        let row = &mut self.rows[index];
        row.thrown.retain(|thrown| *thrown != id);
        row.wrong.times -= 1;
        if row.wrong.times == 0 {
            self.rows.remove(index);
        }
    }

    fn calls(&mut self, event: &EventConsoleApiCalled) {
        if !matches!(
            event.r#type,
            ConsoleApiCalledType::Error | ConsoleApiCalledType::Assert
        ) {
            return;
        }
        let trace = event.stack_trace.as_ref();
        let said = formatted(&event.args);
        let at = *event.timestamp.inner();
        self.says(Kind::Logged, at, &said, top_of(trace), trace);
    }

    fn notes(&mut self, event: &EventEntryAdded) {
        let entry = &event.entry;
        // With a request it is the line that repeats its failure.
        if entry.level != LogEntryLevel::Error || entry.network_request_id.is_some() {
            return;
        }
        // Of another site, which doesn't let this worker have it.
        if self.icons.iter().any(|icon| entry.text.contains(icon)) {
            return;
        }
        let trace = entry.stack_trace.as_ref();
        // Line 0 is what Chromium says of a line it doesn't know.
        let line = entry.line_number.filter(|line| *line > 0).unwrap_or(-1);
        let at = entry.url.as_deref().map(|url| (url, line));
        self.says(
            Kind::Logged,
            *entry.timestamp.inner(),
            &entry.text,
            at,
            trace,
        );
    }

    /// Words of the page shown, or of Chromium about it, with the script's
    /// address and line, from 0.
    fn says(
        &mut self,
        kind: Kind,
        stamp: f64,
        said: &str,
        at: Option<(&str, i64)>,
        trace: Option<&StackTrace>,
    ) -> Option<&mut Row> {
        let is_news = stamp > self.opened;
        self.newest = self.newest.max(stamp);
        // Not the page's: this worker has an extension in the browser, and a
        // person who attached their own has others.
        let is_an_extensions = at.is_some_and(|(url, _)| url.starts_with("chrome-extension://"));
        if !is_news || is_an_extensions {
            return None;
        }
        let (host, path) = at.map_or((None, None), |(url, _)| place(url));
        let line = at.map(|(_, line)| line + 1);
        let wrong = Wrong {
            line: line.filter(|line| *line > 0 && path.is_some()),
            host,
            path,
            secret_text: Some(first_line(said)),
            ..Wrong::new(kind)
        };
        let row = Row {
            stack: Some(cut(&with_stack(said, trace), MAX_DETAIL)),
            ..Row::new(wrong, self.shown.clone())
        };
        Some(self.add(row))
    }

    fn add(&mut self, mut row: Row) -> &mut Row {
        let again = self
            .rows
            .iter()
            .position(|old| old.page == row.page && old.wrong.is_again(&row.wrong));
        if let Some(index) = again {
            let old = &mut self.rows[index];
            row.wrong.id = old.wrong.id;
            row.wrong.first = old.wrong.first;
            row.wrong.times += old.wrong.times;
            let extra = old.thrown.len().saturating_sub(MAX_THROWN - 1);
            row.thrown = old.thrown.split_off(extra);
            *old = row;
            return old;
        }
        let of_page = self.rows.iter().filter(|old| old.page == row.page).count();
        if of_page >= MAX_ROWS {
            self.drop_oldest(|old| old.page == row.page);
        } else if self.rows.len() >= MAX_KEPT {
            let shown = self.shown.clone();
            self.drop_oldest(|old| old.page != shown);
        }
        row.wrong.id = next_id();
        self.rows.push(row);
        let last = self.rows.len() - 1;
        &mut self.rows[last]
    }

    fn drop_oldest(&mut self, may_go: impl Fn(&Row) -> bool) {
        let oldest = self.rows.iter().enumerate();
        let oldest = oldest
            .filter(|(_, row)| may_go(row))
            .min_by_key(|(_, row)| row.wrong.last);
        if let Some((index, _)) = oldest {
            self.rows.remove(index);
        }
    }

    /// Rows of the page shown; all there are until it is known.
    fn of_the_page(&self) -> impl Iterator<Item = &Row> {
        let shown = self.shown.as_ref();
        self.rows
            .iter()
            .filter(move |row| shown.is_none() || row.page.as_ref() == shown)
    }

    fn read(&self) -> Vec<Wrong> {
        let mut rows: Vec<_> = self.of_the_page().map(|row| row.wrong.clone()).collect();
        rows.sort_by_key(|wrong| std::cmp::Reverse((wrong.last, wrong.id)));
        rows
    }

    fn detail(&self, id: u64) -> Option<(Detail, Option<RequestId>)> {
        let row = self.of_the_page().find(|row| row.wrong.id == id)?;
        let detail = Detail {
            kept: true,
            method: row.wrong.method.clone(),
            secret_url: row.url.clone(),
            status: row.wrong.status,
            error: row.wrong.error.clone(),
            mime_type: row.mime_type.clone(),
            last: Some(row.wrong.last),
            took_ms: row.wrong.took_ms,
            secret_answer: None,
            secret_stack: row.stack.as_ref().map(|(stack, _)| stack.clone()),
            cut: row.stack.as_ref().is_some_and(|(_, was_cut)| *was_cut),
        };
        Some((detail, row.request.clone()))
    }
}

/// What went wrong on the pages of a live tab.
#[derive(Default)]
pub struct Wrongs(Mutex<Pages>);

impl Wrongs {
    fn pages(&self) -> MutexGuard<'_, Pages> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How many rows the page shown has.
    pub fn count(&self) -> u64 {
        self.pages().of_the_page().count() as u64
    }

    /// The same, for an event that says it.
    pub fn tell(&self) -> u64 {
        let mut pages = self.pages();
        pages.told = pages.of_the_page().count();
        pages.told as u64
    }

    fn is_untold(&self) -> bool {
        let pages = self.pages();
        pages.told != pages.of_the_page().count()
    }

    /// The rows of the page shown, the latest first.
    pub fn read(&self) -> Vec<Wrong> {
        self.pages().read()
    }
}

impl Session {
    /// A row in full. The answer of a failed request is asked of Chromium now,
    /// which keeps it as long as the page is there, and has room.
    pub async fn wrong_detail(&self, id: u64) -> Result<Detail, String> {
        let known = self.wrong.pages().detail(id);
        let Some((mut detail, request)) = known else {
            return Ok(Detail::default());
        };
        let Some(request) = request else {
            return Ok(detail);
        };
        let ask = self.page.execute(GetResponseBodyParams::new(request));
        let answer = tokio::time::timeout(ANSWER_TIMEOUT, ask)
            .await
            .map_err(|_| "the page is busy and gave no answer; try again".to_string())?;
        let Ok(answer) = answer else {
            detail.kept = false;
            return Ok(detail);
        };
        if let Some(text) = text_of(&answer.body, answer.base64_encoded) {
            let (text, was_cut) = cut(&text, MAX_DETAIL);
            detail.secret_answer = Some(text);
            detail.cut = was_cut;
        }
        Ok(detail)
    }
}

/// Listens to a page for as long as it is there. One task takes every stream: a
/// navigation first, so that no word of a page is heard before the page itself.
pub async fn watch(sessions: &Arc<Sessions>, session: &Arc<Session>) -> Option<JoinHandle<()>> {
    let page = &session.page;
    let mut opened = page.event_listener::<EventFrameNavigated>().await.ok()?;
    let mut asked = page.event_listener::<EventRequestWillBeSent>().await.ok()?;
    let mut answered = page.event_listener::<EventResponseReceived>().await.ok()?;
    let mut failed = page.event_listener::<EventLoadingFailed>().await.ok()?;
    let mut finished = page.event_listener::<EventLoadingFinished>().await.ok()?;
    let mut thrown = page.event_listener::<EventExceptionThrown>().await.ok()?;
    let mut revoked = page.event_listener::<EventExceptionRevoked>().await.ok()?;
    let mut called = page.event_listener::<EventConsoleApiCalled>().await.ok()?;
    let mut noted = page.event_listener::<EventEntryAdded>().await.ok()?;
    let sessions = sessions.clone();
    let session = session.clone();
    // Chromium names the main frame as the page.
    let main_frame = page.target_id().inner().to_string();
    Some(tokio::spawn(async move {
        let mut tell_at: Option<Instant> = None;
        loop {
            type Learn = Box<dyn FnOnce(&mut Pages) + Send>;
            let main_frame = main_frame.clone();
            let learn: Learn = tokio::select! {
                biased;
                () = tokio::time::sleep_until(tell_at.unwrap_or_else(Instant::now)),
                    if tell_at.is_some() =>
                {
                    tell_at = None;
                    // A window that a site opens is no tab at first.
                    let is_a_tab = sessions.tab(&session.id).is_some();
                    if is_a_tab && session.wrong.is_untold() {
                        sessions.emit_updated(&session.tab).await;
                    }
                    continue;
                }
                Some(event) = opened.next() => Box::new(move |pages| pages.opens(&event)),
                Some(event) = asked.next() => {
                    Box::new(move |pages| pages.asks(&event, &main_frame))
                }
                Some(event) = answered.next() => Box::new(move |pages| pages.answers(&event)),
                Some(event) = failed.next() => Box::new(move |pages| pages.fails(&event)),
                Some(event) = finished.next() => Box::new(move |pages| {
                    pages.asked.remove(event.request_id.inner());
                }),
                Some(event) = thrown.next() => Box::new(move |pages| pages.throws(&event)),
                Some(event) = revoked.next() => Box::new(move |pages| pages.takes_back(&event)),
                Some(event) = called.next() => Box::new(move |pages| pages.calls(&event)),
                Some(event) = noted.next() => Box::new(move |pages| pages.notes(&event)),
                else => break,
            };
            {
                let mut pages = session.wrong.pages();
                // It may have come between the look at its stream and the one at
                // the other.
                while let Some(Some(event)) = opened.next().now_or_never() {
                    pages.opens(&event);
                }
                learn(&mut pages);
            }
            if tell_at.is_none() && session.wrong.is_untold() {
                tell_at = Some(Instant::now() + GATHER);
            }
        }
    }))
}

/// Ids go on from the clock's, so that a worker that starts again gives none
/// twice.
fn next_id() -> u64 {
    static NEXT: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(now_ms().max(1) as u64));
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The host and the path of an address, without its query.
fn place(url: &str) -> (Option<String>, Option<String>) {
    let Ok(url) = Url::parse(url) else {
        return (None, None);
    };
    if url.cannot_be_a_base() {
        return (None, None);
    }
    let host = url.host_str().filter(|host| !host.is_empty());
    let host = host.map(|host| match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    });
    (host, Some(cut(url.path(), MAX_TEXT).0))
}

fn top_of(trace: Option<&StackTrace>) -> Option<(&str, i64)> {
    let mut frames = trace?.call_frames.iter();
    let frame = frames.find(|frame| !frame.url.is_empty())?;
    Some((&frame.url, frame.line_number))
}

/// The first characters, and whether there were more.
fn cut(text: &str, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((end, _)) => (text[..end].to_string(), true),
        None => (text.to_string(), false),
    }
}

/// The first line that says something, in one direction: what a page writes must
/// not turn the words around it.
fn first_line(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let plain = line.chars().filter(|c| !c.is_control() && !turns(*c));
        plain.collect::<String>().trim().to_string()
    });
    let line = lines.into_iter().find(|line| !line.is_empty());
    match cut(&line.unwrap_or_default(), MAX_TEXT) {
        (line, false) => line,
        (line, true) => format!("{}…", cut(&line, MAX_TEXT - 1).0),
    }
}

fn turns(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The words, and the calls that led to them when the words don't have them.
fn with_stack(said: &str, trace: Option<&StackTrace>) -> String {
    let mut stack = said.to_string();
    if said.contains("\n    at ") {
        return stack;
    }
    for frame in trace.iter().flat_map(|trace| &trace.call_frames) {
        let name = match frame.function_name.as_str() {
            "" => "(anonymous)",
            name => name,
        };
        let (line, column) = (frame.line_number + 1, frame.column_number + 1);
        stack.push_str(&format!("\n    at {name} ({}:{line}:{column})", frame.url));
    }
    stack
}

/// What `console.error` was given, as the console writes it: React's messages
/// have their names in `%s`.
fn formatted(args: &[RemoteObject]) -> String {
    let mut rest = args.iter();
    let mut out = String::new();
    if let Some(serde_json::Value::String(format)) = args.first().and_then(|arg| arg.value.as_ref())
    {
        rest.next();
        let mut chars = format.chars().peekable();
        while let Some(c) = chars.next() {
            match chars.peek() {
                Some('%') if c == '%' => {
                    chars.next();
                    out.push('%');
                }
                Some('s' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c') if c == '%' && rest.len() > 0 => {
                    let is_style = chars.next() == Some('c');
                    if let Some(arg) = rest.next().filter(|_| !is_style) {
                        out.push_str(&remote_object_text(arg));
                    }
                }
                _ => out.push(c),
            }
        }
    }
    for arg in rest {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&remote_object_text(arg));
    }
    out
}

/// An answer, when it is text.
fn text_of(body: &str, is_base64: bool) -> Option<String> {
    if !is_base64 {
        return Some(body.to_string());
    }
    let text = String::from_utf8(STANDARD.decode(body).ok()?).ok()?;
    let is_text = !text.contains('\0');
    is_text.then_some(text)
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;

    const TAB: &str = "TAB";
    const FRAME: &str = "FRAME";

    fn event<T: DeserializeOwned>(event: Value) -> T {
        serde_json::from_value(event).unwrap()
    }

    /// A tab, told what Chromium would tell. `at` counts seconds.
    #[derive(Default)]
    struct Told(Pages);

    impl Told {
        fn asks(&mut self, id: &str, page: &str, frame: &str, kind: &str, url: &str, at: f64) {
            self.asked_by(json!({"type": "other"}), id, page, frame, kind, url, at);
        }

        fn icon(&mut self, url: &str) {
            let by = json!({"type": "script", "stack": {"callFrames": [{
                "functionName": "sendIcon", "scriptId": "1", "url": TITLE_SOURCE,
                "lineNumber": 9, "columnNumber": 1,
            }]}});
            self.asked_by(by, "mine", "P1", TAB, "Fetch", url, 1.0);
        }

        #[allow(clippy::too_many_arguments)]
        fn asked_by(
            &mut self,
            by: Value,
            id: &str,
            page: &str,
            frame: &str,
            kind: &str,
            url: &str,
            at: f64,
        ) {
            let asked = json!({
                "requestId": id, "loaderId": page, "documentURL": url, "timestamp": at,
                "wallTime": 1_000.0 + at, "initiator": by, "type": kind,
                "frameId": frame, "redirectHasExtraInfo": false,
                "request": {
                    "url": url, "method": "GET", "headers": {}, "initialPriority": "High",
                    "referrerPolicy": "origin",
                },
            });
            self.0.asks(&event(asked), TAB);
        }

        fn answers(&mut self, id: &str, kind: &str, status: i64, at: f64) {
            let answered = json!({
                "requestId": id, "loaderId": "any", "timestamp": at, "type": kind,
                "hasExtraInfo": false,
                "response": {
                    "url": "http://a.example/", "status": status, "statusText": "",
                    "headers": {}, "mimeType": "text/html", "charset": "",
                    "connectionReused": false, "connectionId": 0, "encodedDataLength": 0,
                    "securityState": "secure",
                },
            });
            self.0.answers(&event(answered));
        }

        fn fails(&mut self, id: &str, error: &str, more: Value) {
            let mut failed = json!({
                "requestId": id, "timestamp": 2.0, "type": "Fetch", "errorText": error,
            });
            let more = more.as_object().unwrap().clone();
            failed.as_object_mut().unwrap().extend(more);
            self.0.fails(&event(failed));
        }

        /// Goes to a page, as Chromium does it.
        fn goes(&mut self, page: &str, at: f64) {
            self.asks(page, page, TAB, "Document", "http://a.example/", at);
            self.shows(page);
        }

        fn shows(&mut self, page: &str) {
            let opened = json!({
                "type": "Navigation",
                "frame": {
                    "id": TAB, "loaderId": page, "url": "http://a.example/",
                    "domainAndRegistry": "", "securityOrigin": "", "mimeType": "",
                    "secureContextType": "Secure", "gatedAPIFeatures": [],
                    "crossOriginIsolatedContextType": "Isolated",
                },
            });
            self.0.opens(&event(opened));
        }

        fn throws(&mut self, id: i64, thrown: &str, url: &str, line: i64, at: f64) {
            let thrown = json!({
                "timestamp": 1_000_000.0 + at * 1_000.0,
                "exceptionDetails": {
                    "exceptionId": id, "text": "Uncaught", "lineNumber": line,
                    "columnNumber": 4, "url": url,
                    "exception": {"type": "object", "description": thrown},
                },
            });
            self.0.throws(&event(thrown));
        }

        fn calls(&mut self, kind: &str, args: Value) {
            let called = json!({
                "type": kind, "args": args, "executionContextId": 1, "timestamp": 1_009_000.0,
                "stackTrace": {"callFrames": [{
                    "functionName": "load", "scriptId": "1", "url": "http://a.example/a.js?v=2",
                    "lineNumber": 9, "columnNumber": 1,
                }]},
            });
            self.0.calls(&event(called));
        }

        fn row(&self) -> Wrong {
            let rows = self.0.read();
            assert_eq!(rows.len(), 1, "{rows:#?}");
            rows[0].clone()
        }
    }

    #[test]
    fn a_failed_request_is_one_thing_however_often() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        for (id, url) in [
            ("1", "http://a.example/api/orders?q=1"),
            ("2", "http://a.example/api/orders?q=2"),
        ] {
            told.asks(id, "P1", TAB, "Fetch", url, 2.0);
            told.answers(id, "Fetch", 500, 3.2);
            // It breaks off as well.
            told.fails(id, "net::ERR_CONTENT_LENGTH_MISMATCH", json!({}));
        }
        let row = told.row();
        let said = (row.kind, row.status, row.times, row.took_ms, row.of);
        let want = (Kind::Answered, Some(500), 2, Some(1_200), Some(Of::Data));
        assert_eq!(said, want);
        assert_eq!(row.host.as_deref(), Some("a.example"));
        assert_eq!(row.path.as_deref(), Some("/api/orders"));
        assert_eq!(row.error, None);
        let (detail, request) = told.0.detail(row.id).unwrap();
        let url = detail.secret_url.as_deref();
        assert_eq!(url, Some("http://a.example/api/orders?q=2"));
        assert_eq!(request.unwrap().inner(), "2");

        told.asks("3", "P1", TAB, "Image", "http://a.example/api/orders", 4.0);
        told.answers("3", "Image", 404, 5.0);
        assert_eq!(told.0.read().len(), 2, "another status is another thing");
        assert_eq!(told.0.read()[0].of, Some(Of::Picture), "the latest first");
    }

    #[test]
    fn a_host_that_does_not_answer_is_one_thing() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        told.asks("1", "P1", TAB, "Fetch", "http://b.example:81/a", 1.0);
        told.asks("2", "P1", TAB, "Image", "http://b.example:81/b.png", 1.0);
        told.fails("1", "net::ERR_NAME_NOT_RESOLVED", json!({}));
        told.fails("2", "net::ERR_NAME_NOT_RESOLVED", json!({}));
        let row = told.row();
        assert_eq!((row.kind, row.times), (Kind::Unreachable, 2));
        assert_eq!(row.host.as_deref(), Some("b.example:81"));
        assert_eq!(row.error.as_deref(), Some("ERR_NAME_NOT_RESOLVED"));
        assert!(told.0.detail(row.id).unwrap().1.is_none());
    }

    #[test]
    fn what_nobody_has_to_know_of_is_left_out() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        let asks = |told: &mut Told, id: &str, url: &str| {
            told.asks(id, "P1", TAB, "Fetch", url, 1.0);
        };
        for (n, (error, more)) in [
            ("net::ERR_ABORTED", json!({"canceled": true})),
            ("net::ERR_ABORTED", json!({})),
            ("net::ERR_BLOCKED_BY_CLIENT", json!({})),
            (
                "net::ERR_BLOCKED_BY_CLIENT",
                json!({"blockedReason": "inspector"}),
            ),
            // Chromium writes a line about these.
            ("", json!({"blockedReason": "csp"})),
            (
                "net::ERR_FAILED",
                json!({"corsErrorStatus": {
                "corsError": "MissingAllowOriginHeader", "failedParameter": ""}}),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let id = n.to_string();
            asks(&mut told, &id, "http://a.example/x");
            told.fails(&id, error, more);
        }
        asks(&mut told, "blob", "blob:http://a.example/1-2");
        told.fails("blob", "", json!({}));
        asks(&mut told, "pre", "http://b.example/x");
        told.answers("pre", "Preflight", 405, 2.0);
        let icon = "http://a.example/favicon.ico";
        told.asks("icon", "P1", TAB, "Other", icon, 1.0);
        told.answers("icon", "Other", 404, 2.0);
        // This worker's own.
        told.icon("http://b.example/icon.png");
        told.fails("mine", "net::ERR_FAILED", json!({}));
        told.0.notes(&event(json!({"entry": {
            "source": "javascript", "level": "error", "timestamp": 1_009_000.0,
            "text": "Access to fetch at 'http://b.example/icon.png' from origin",
        }})));
        asks(&mut told, "ok", "http://a.example/x");
        told.answers("ok", "Fetch", 304, 2.0);
        told.calls("warning", json!([{"type": "string", "value": "careful"}]));
        told.throws(1, "Error", "chrome-extension://abc/host.js", 1, 3.0);
        for (level, request) in [("error", Some("9")), ("warning", None)] {
            told.0.notes(&event(json!({"entry": {
                "source": "network", "level": level, "timestamp": 1_009_000.0,
                "text": "Failed to load resource", "networkRequestId": request,
            }})));
        }
        assert_eq!(told.0.read(), []);

        // But an answer that breaks off, or that another site keeps from the page.
        asks(&mut told, "half", "http://a.example/half");
        told.answers("half", "Fetch", 200, 2.0);
        told.fails("half", "net::ERR_CONNECTION_RESET", json!({}));
        let row = told.row();
        assert_eq!((row.kind, row.status), (Kind::Unreachable, Some(200)));
        asks(&mut told, "corp", "http://b.example/a.png");
        let reason = json!({"blockedReason": "corp-not-same-origin"});
        told.fails("corp", "net::ERR_BLOCKED_BY_RESPONSE.NotSameOrigin", reason);
        assert_eq!(told.0.read().len(), 2);
    }

    #[test]
    fn a_new_page_begins_with_its_own() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        told.throws(1, "Error: old\n    at a", "http://a.example/a.js", 40, 2.0);
        let old = told.row();
        assert_eq!((old.kind, old.line), (Kind::Threw, Some(41)));
        assert_eq!(old.secret_text.as_deref(), Some("Error: old"));

        // Its document fails before the tab shows it, a request of the last page
        // after that.
        told.asks("slow", "P1", TAB, "Fetch", "http://a.example/slow", 3.0);
        told.asks("P2", "P2", TAB, "Document", "http://a.example/2", 5.0);
        told.answers("P2", "Document", 502, 6.0);
        assert_eq!(told.row(), old, "still the page before");
        told.shows("P2");
        told.answers("slow", "Fetch", 500, 6.1);
        // Said late, of before the page was asked for.
        told.throws(2, "Error: late", "http://a.example/a.js", 1, 4.0);
        let page = told.row();
        assert_eq!((page.of, page.status), (Some(Of::Page), Some(502)));
        assert!(told.0.detail(old.id).is_none());
        // A frame has a loader of its own, and is a part of the page.
        let inner = "http://a.example/inner.png";
        told.asks("i", "F1", FRAME, "Image", inner, 6.0);
        told.answers("i", "Image", 404, 7.0);
        assert_eq!(told.0.read().len(), 2);

        // A page that was kept comes back as it was, and Chromium says its errors
        // again.
        told.shows("P1");
        told.throws(3, "Error: old\n    at a", "http://a.example/a.js", 40, 2.0);
        assert_eq!(told.0.read().len(), 2, "its error and the slow answer");
        assert!(told.0.read().iter().all(|row| row.times == 1));
        assert!(told.0.detail(old.id).is_some());
    }

    #[test]
    fn a_promise_caught_late_is_taken_back() {
        let mut told = Told::default();
        for id in 1..=2 {
            told.throws(id, "Error: x", "http://a.example/a.js", 1, id as f64);
        }
        let revoked = |id: i64| event(json!({"reason": "Handler added", "exceptionId": id}));
        told.0.takes_back(&revoked(7));
        told.0.takes_back(&revoked(1));
        assert_eq!(told.row().times, 1);
        told.0.takes_back(&revoked(1));
        told.0.takes_back(&revoked(2));
        assert_eq!(told.0.read(), []);
    }

    #[test]
    fn a_text_is_one_short_line_that_cannot_turn_the_words_around_it() {
        let mut told = Told::default();
        let long = "é".repeat(300);
        told.calls(
            "error",
            json!([
                {"type": "string", "value": format!("\n\u{202e}%cIn %s:\u{7} %d% {long}\nand more")},
                {"type": "string", "value": "color: red"},
                {"type": "string", "value": "<Table>"},
                {"type": "number", "value": 7},
                {"type": "string", "value": "after"},
            ]),
        );
        let row = told.row();
        let text = row.secret_text.unwrap();
        assert!(text.starts_with("In <Table>: 7% éé"), "{text}");
        assert!(text.ends_with("é…"), "{text}");
        assert_eq!(text.chars().count(), MAX_TEXT);
        assert_eq!((row.path.as_deref(), row.line), (Some("/a.js"), Some(10)));
        let (detail, _) = told.0.detail(row.id).unwrap();
        let stack = detail.secret_stack.unwrap();
        assert!(stack.contains("and more after\n    at load (http://a.example/a.js?v=2:10:2)"));
        assert!(!detail.cut);

        let deep = format!(
            "Error: deep{}",
            "\n    at a (http://a.example/a.js:1:1)".repeat(99)
        );
        told.throws(1, &deep, "http://a.example/a.js", 0, 10.0);
        let (detail, _) = told.0.detail(told.0.read()[0].id).unwrap();
        let stack = detail.secret_stack.unwrap();
        assert_eq!((stack.chars().count(), detail.cut), (MAX_DETAIL, true));

        assert_eq!(first_line(" \n\t\n"), "");
        assert_eq!(cut("éé", 1), ("é".to_string(), true));
        assert_eq!(cut("éé", 2), ("éé".to_string(), false));
    }

    #[test]
    fn a_page_that_breaks_all_the_time_has_an_end() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        for n in 0..500 {
            told.throws(n, &format!("Error {n}"), "http://a.example/a.js", 1, 2.0);
        }
        let rows = told.0.read();
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(rows[0].secret_text.as_deref(), Some("Error 499"));
        for page in 0..20 {
            told.goes(&format!("Q{page}"), 3.0);
            for n in 0..40 {
                told.throws(n, &format!("Error {n}"), "http://a.example/a.js", 1, 4.0);
            }
            assert_eq!(told.0.read().len(), 40);
            assert!(told.0.rows.len() <= MAX_KEPT);
        }
        // The same thing, always: one row, and it can still be taken back.
        told.goes("P3", 5.0);
        for n in 0..500 {
            told.throws(n, "Error", "http://a.example/a.js", 1, 6.0);
        }
        assert_eq!(told.row().times, 500);
        assert_eq!(told.0.rows.last().unwrap().thrown.len(), MAX_THROWN);
    }

    #[test]
    fn an_answer_is_shown_when_it_is_text() {
        assert_eq!(text_of("{}", false).as_deref(), Some("{}"));
        assert_eq!(text_of("w6k=", true).as_deref(), Some("é"));
        assert_eq!(text_of(&STANDARD.encode(b"\x89PNG\0"), true), None);
        assert_eq!(text_of(&STANDARD.encode(b"a\0b"), true), None);
    }
}
