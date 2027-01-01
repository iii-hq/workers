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
use std::future::poll_fn;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::task::Poll;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::Page;
use chromiumoxide::cdp::IntoEventKind;
use chromiumoxide::cdp::browser_protocol::log::{EventEntryAdded, LogEntryLevel};
use chromiumoxide::cdp::browser_protocol::network::{
    BlockedReason, EventLoadingFailed, EventLoadingFinished, EventRequestWillBeSent,
    EventResponseReceived, GetResponseBodyParams, GetResponseBodyReturns, RequestId, ResourceType,
};
use chromiumoxide::cdp::browser_protocol::page::EventFrameNavigated;
use chromiumoxide::cdp::js_protocol::runtime::{
    ConsoleApiCalledType, EventConsoleApiCalled, EventExceptionRevoked, EventExceptionThrown,
    RemoteObject, StackTrace,
};
use futures::stream::BoxStream;
use futures::{FutureExt, Stream, StreamExt};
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
/// Promises that failed uncaught, and are remembered in case somebody catches
/// them: as many as Blink takes back (`kMaxReportedHandlersPendingResolution`).
const MAX_REJECTED: usize = 1_000;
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
    /// `at` is when it happened (`or_now`).
    fn new(kind: Kind, at: f64) -> Self {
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
            first: at as i64,
            last: at as i64,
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

struct Row {
    wrong: Wrong,
    /// When it happened last, to less than a millisecond: a script that reports
    /// something and then throws needs no longer.
    at: f64,
    /// The document it is of, by its loader.
    page: Option<String>,
    /// The request whose answer Chromium may still have.
    request: Option<RequestId>,
    url: Option<String>,
    mime_type: Option<String>,
    /// As much as is shown of it, and whether there was more.
    stack: Option<(String, bool)>,
}

impl Row {
    fn new(wrong: Wrong, at: f64, page: Option<String>) -> Self {
        Self {
            wrong,
            at,
            page,
            request: None,
            url: None,
            mime_type: None,
            stack: None,
        }
    }
}

/// A request under way.
struct Asked {
    page: Option<String>,
    method: String,
    url: String,
    of: Of,
    /// By the clock that its end is told by, which only counts on.
    began: f64,
    /// The same moment by the clock of all else.
    came: f64,
    status: Option<i64>,
}

impl Asked {
    /// Chromium asks every site for it, and most pages have none.
    fn is_usual_icon(&self) -> bool {
        place(&self.url).1.as_deref() == Some("/favicon.ico")
    }

    /// How long it took until `ended`, in ms.
    fn took(&self, ended: f64) -> Option<f64> {
        let took = usable(ended)? - usable(self.began)?;
        Some((took * 1_000.0).max(0.0))
    }

    fn row(self, kind: Kind, error: Option<String>, ended: f64) -> Row {
        let (host, path) = place(&self.url);
        let took = self.took(ended);
        let at = or_now(took.map(|took| self.came + took));
        let wrong = Wrong {
            method: Some(self.method),
            host,
            path,
            of: Some(self.of),
            status: self.status,
            error,
            took_ms: took.map(|took| took.round() as u64),
            ..Wrong::new(kind, at)
        };
        Row {
            url: Some(self.url),
            ..Row::new(wrong, at, self.page)
        }
    }
}

/// What is known of a tab's pages. Times are the browser's, which may run on
/// another machine.
#[derive(Default)]
struct Pages {
    /// The page ended. A last batch from Chromium must not put its errors back.
    ended: bool,
    /// The document on the tab, by its loader. A step inside a single-page app
    /// keeps it, going back to a page that was kept brings the old one again.
    shown: Option<String>,
    /// When its server answered, which is before its first word. Chromium doesn't
    /// say when a page takes the place of another. What is of before is of another
    /// page, or told again by one that came back.
    opened: f64,
    /// The last document asked for, and when; once its server answered, when that
    /// did.
    coming: Option<(String, f64)>,
    /// The latest time heard of.
    newest: f64,
    asked: HashMap<String, Asked>,
    /// Icons that this worker's own script asked for: nothing of the page's is
    /// wrong when one of them doesn't come.
    icons: VecDeque<String>,
    /// Promises that failed uncaught, the latest last: each one's exception, and
    /// its row, if it has one.
    rejected: VecDeque<(i64, Option<u64>)>,
    rows: Vec<Row>,
    told: usize,
}

impl Pages {
    fn learns(&mut self, said: &Said, main_frame: &str) {
        match said {
            Said::Opened(event) => self.opens(event),
            Said::Asked(event) => self.asks(event, main_frame),
            Said::Answered(event) => self.answers(event),
            Said::Failed(event) => self.fails(event),
            Said::Finished(event) => {
                self.asked.remove(event.request_id.inner());
            }
            Said::Threw(event) => self.throws(event),
            Said::TookBack(event) => self.takes_back(event),
            Said::Called(event) => self.calls(event),
            Said::Noted(event) => self.notes(event),
        }
    }

    /// Only times of the browser's are compared with each other.
    fn heard(&mut self, at: Option<f64>) {
        self.newest = at.map_or(self.newest, |at| self.newest.max(at));
    }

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
        let at = usable(event.wall_time.inner() * 1_000.0);
        self.heard(at);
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
            self.coming = Some((loader.clone(), at.unwrap_or(self.newest)));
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
            self.forget_requests();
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
            came: or_now(at),
            status: None,
        };
        self.asked.insert(id.to_string(), asked);
    }

    /// Some never end, such as a stream of a page that is gone. Those of other
    /// pages go first, then the oldest.
    fn forget_requests(&mut self) {
        if let Some(shown) = &self.shown {
            let coming = self.coming.as_ref().map_or(shown, |(page, _)| page);
            let stays = |page: &String| page == shown || page == coming;
            self.asked
                .retain(|_, asked| asked.page.as_ref().is_some_and(stays));
        }
        while self.asked.len() >= MAX_ASKED {
            let by_age =
                |a: &(&String, &Asked), b: &(&String, &Asked)| a.1.began.total_cmp(&b.1.began);
            let oldest = self.asked.iter().min_by(by_age).map(|(id, _)| id.clone());
            self.asked.remove(&oldest.unwrap_or_default());
        }
    }

    fn answers(&mut self, event: &EventResponseReceived) {
        let id = event.request_id.inner();
        let status = event.response.status;
        let Some(asked) = self.asked.get_mut(id) else {
            return;
        };
        let is_first = asked.status.replace(status).is_none();
        if asked.of == Of::Page
            && is_first
            && let Some(took) = asked.took(*event.timestamp.inner())
            && let Some((page, at)) = &mut self.coming
            && asked.page.as_ref() == Some(page)
        {
            *at += took;
            // Each kind of event comes by its own way, that of the page may
            // have been the faster.
            if self.shown.as_ref() == Some(page) {
                self.opened = *at;
            }
        }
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
            None => details.text.as_str().into(),
        };
        let url = details.url.as_deref().filter(|url| !url.is_empty());
        let at = url.map(|url| (url, details.line_number));
        let at = at.or_else(|| top_of(trace));
        let stamp = *event.timestamp.inner();
        let row = self.says(Kind::Threw, stamp, &said, at, trace);
        // Nothing else that was thrown is ever taken back. One without a row is known
        // too: an earlier exception with its number is another's.
        if details.text.starts_with("Uncaught (in promise)") {
            if self.rejected.len() >= MAX_REJECTED {
                self.rejected.pop_front();
            }
            self.rejected.push_back((details.exception_id, row));
        }
    }

    /// A promise that failed was caught after all.
    fn takes_back(&mut self, event: &EventExceptionRevoked) {
        // The latest: another process of the browser counts from 1 again.
        let is_it = |(id, _): &(i64, Option<u64>)| *id == event.exception_id;
        let rejected = self.rejected.iter().rposition(is_it);
        let rejected = rejected.and_then(|index| self.rejected.remove(index));
        let Some((_, Some(id))) = rejected else {
            return;
        };
        let Some(index) = self.rows.iter().position(|row| row.wrong.id == id) else {
            return;
        };
        let wrong = &mut self.rows[index].wrong;
        wrong.times -= 1;
        if wrong.times == 0 {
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
    /// address and line, from 0. Returns the row's id.
    fn says(
        &mut self,
        kind: Kind,
        stamp: f64,
        said: &str,
        at: Option<(&str, i64)>,
        trace: Option<&StackTrace>,
    ) -> Option<u64> {
        // A page may write without end.
        let said = start(said, MAX_DETAIL + 1);
        // Without a time nothing says that it is of the page before.
        let came = usable(stamp);
        let is_news = came.is_none_or(|came| came > self.opened);
        self.heard(came);
        // Not the page's: this worker has an extension in the browser, and a
        // person who attached their own has others.
        let is_an_extensions = at.is_some_and(|(url, _)| url.starts_with("chrome-extension://"));
        if !is_news || is_an_extensions {
            return None;
        }
        let came = or_now(came);
        let (host, path) = at.map_or((None, None), |(url, _)| place(url));
        let line = at.map(|(_, line)| line + 1);
        let wrong = Wrong {
            line: line.filter(|line| *line > 0 && path.is_some()),
            host,
            path,
            secret_text: Some(first_line(said)),
            ..Wrong::new(kind, came)
        };
        let row = Row {
            stack: Some(cut(&with_stack(said, trace), MAX_DETAIL)),
            ..Row::new(wrong, came, self.shown.clone())
        };
        self.add(row)
    }

    /// Each kind of event comes by its own way, so one may come after another that
    /// happened later. Returns the row's id, if it is kept.
    fn add(&mut self, mut row: Row) -> Option<u64> {
        let again = self
            .rows
            .iter()
            .position(|old| old.page == row.page && old.wrong.is_again(&row.wrong));
        if let Some(index) = again {
            let old = &mut self.rows[index];
            let id = old.wrong.id;
            let first = old.wrong.first.min(row.wrong.first);
            let times = old.wrong.times + 1;
            if row.at >= old.at {
                *old = row;
            }
            old.wrong.id = id;
            old.wrong.first = first;
            old.wrong.times = times;
            return Some(id);
        }
        // All are shown until the page is known (`of_the_page`).
        let is_known = self.shown.is_some();
        let beside = |old: &Row| !is_known || old.page == row.page;
        let has_room = if self.rows.iter().filter(|old| beside(old)).count() >= MAX_ROWS {
            self.make_room(&row, beside)
        } else if self.rows.len() >= MAX_KEPT {
            let shown = self.shown.clone();
            self.make_room(&row, |row| row.page != shown)
        } else {
            true
        };
        if !has_room {
            return None;
        }
        let id = next_id();
        row.wrong.id = id;
        self.rows.push(row);
        Some(id)
    }

    /// The oldest goes. False when that is the one that comes.
    fn make_room(&mut self, coming: &Row, may_go: impl Fn(&Row) -> bool) -> bool {
        let oldest = self.rows.iter().enumerate();
        let oldest = oldest
            .filter(|(_, row)| may_go(row))
            .min_by(|(_, a), (_, b)| a.at.total_cmp(&b.at));
        let Some((index, oldest)) = oldest else {
            return true;
        };
        if may_go(coming) && coming.at < oldest.at {
            return false;
        }
        self.rows.remove(index);
        true
    }

    /// Rows of the page shown; all there are until it is known.
    fn of_the_page(&self) -> impl Iterator<Item = &Row> {
        let shown = self.shown.as_ref();
        self.rows
            .iter()
            .filter(move |row| shown.is_none() || row.page.as_ref() == shown)
    }

    fn read(&self) -> Vec<Wrong> {
        let mut rows: Vec<_> = self.of_the_page().collect();
        rows.sort_by(|a, b| (b.at.total_cmp(&a.at)).then(b.wrong.id.cmp(&a.wrong.id)));
        rows.into_iter().map(|row| row.wrong.clone()).collect()
    }

    fn row(&self, id: u64) -> Option<&Row> {
        self.of_the_page().find(|row| row.wrong.id == id)
    }

    fn detail(&self, id: u64) -> Option<(Detail, Option<RequestId>)> {
        let row = self.row(id)?;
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

    pub(crate) fn forget(&self) {
        *self.pages() = Pages {
            ended: true,
            ..Pages::default()
        };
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

    /// A row in full, now that Chromium gave what the server answered, or has it
    /// no more. The tab may have gone to another page meanwhile.
    fn answered(&self, id: u64, detail: Detail, answer: Option<&GetResponseBodyReturns>) -> Detail {
        if self.pages().row(id).is_none() {
            return Detail::default();
        }
        let text = answer.and_then(|answer| text_of(&answer.body, answer.base64_encoded));
        let (secret_answer, cut) = text.unzip();
        Detail {
            kept: answer.is_some(),
            secret_answer,
            cut: cut.unwrap_or(false),
            ..detail
        }
    }
}

impl Session {
    /// A row in full. The answer of a failed request is asked of Chromium now,
    /// which keeps it as long as the page is there, and has room.
    pub async fn wrong_detail(&self, id: u64) -> Result<Detail, String> {
        let known = self.wrong.pages().detail(id);
        let Some((detail, request)) = known else {
            return Ok(Detail::default());
        };
        let Some(request) = request else {
            return Ok(detail);
        };
        let ask = self.page.execute(GetResponseBodyParams::new(request));
        let answer = tokio::time::timeout(ANSWER_TIMEOUT, ask)
            .await
            .map_err(|_| "the page is busy and gave no answer; try again".to_string())?;
        let answer = answer.ok().map(|answer| answer.result);
        Ok(self.wrong.answered(id, detail, answer.as_ref()))
    }
}

/// One thing that Chromium says of a page.
enum Said {
    Opened(Arc<EventFrameNavigated>),
    Asked(Arc<EventRequestWillBeSent>),
    Answered(Arc<EventResponseReceived>),
    Failed(Arc<EventLoadingFailed>),
    Finished(Arc<EventLoadingFinished>),
    Threw(Arc<EventExceptionThrown>),
    TookBack(Arc<EventExceptionRevoked>),
    Called(Arc<EventConsoleApiCalled>),
    Noted(Arc<EventEntryAdded>),
}

/// Each kind comes by a way of its own, and in its own order. A kind that another
/// one needs has the way before it: a page before its words, a request before its
/// answer, what was thrown before it is taken back.
async fn ways(page: &Page) -> Option<Vec<BoxStream<'static, Said>>> {
    async fn way<T: IntoEventKind + Send + Sync + Unpin>(
        page: &Page,
        said: fn(Arc<T>) -> Said,
    ) -> Option<BoxStream<'static, Said>> {
        Some(page.event_listener::<T>().await.ok()?.map(said).boxed())
    }
    Some(vec![
        way(page, Said::Opened).await?,
        way(page, Said::Asked).await?,
        way(page, Said::Answered).await?,
        way(page, Said::Failed).await?,
        way(page, Said::Finished).await?,
        way(page, Said::Threw).await?,
        way(page, Said::TookBack).await?,
        way(page, Said::Called).await?,
        way(page, Said::Noted).await?,
    ])
}

/// Waits for something to be said, and gives all that is there, in the order in
/// which it is to be learned: that of the ways, and in each its own. They are
/// looked at one after another, while more comes. So they are emptied from the
/// last to the first: what is found on one had what it needs on its way before,
/// and that is looked at after it. None when every way has ended.
async fn hear<T>(ways: &mut [impl Stream<Item = T> + Unpin]) -> Option<Vec<T>> {
    let first = poll_fn(|cx| {
        let mut have_ended = true;
        for (n, way) in ways.iter_mut().enumerate() {
            match way.poll_next_unpin(cx) {
                Poll::Ready(Some(said)) => return Poll::Ready(Some((n, said))),
                Poll::Ready(None) => {}
                Poll::Pending => have_ended = false,
            }
        }
        if have_ended {
            Poll::Ready(None)
        } else {
            Poll::Pending
        }
    });
    let (n, said) = first.await?;
    let mut heard: Vec<Vec<T>> = ways.iter().map(|_| Vec::new()).collect();
    heard[n].push(said);
    for (way, heard) in ways.iter_mut().zip(&mut heard).rev() {
        while let Some(Some(said)) = way.next().now_or_never() {
            heard.push(said);
        }
    }
    Some(heard.into_iter().flatten().collect())
}

/// Listens to a page for as long as it is there.
pub async fn watch(sessions: &Arc<Sessions>, session: &Arc<Session>) -> Option<JoinHandle<()>> {
    let mut ways = ways(&session.page).await?;
    let sessions = sessions.clone();
    let session = session.clone();
    // Chromium names the main frame as the page.
    let main_frame = session.page.target_id().inner().to_string();
    Some(tokio::spawn(async move {
        let mut tell_at: Option<Instant> = None;
        loop {
            tokio::select! {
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
                }
                heard = hear(&mut ways) => {
                    let Some(heard) = heard else {
                        break;
                    };
                    let mut pages = session.wrong.pages();
                    if pages.ended {
                        break;
                    }
                    for said in &heard {
                        pages.learns(said, &main_frame);
                    }
                }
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
    let Ok(url) = Url::parse(start(url, MAX_DETAIL)) else {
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

/// The first characters.
fn start(text: &str, max: usize) -> &str {
    let end = text.char_indices().nth(max);
    end.map_or(text, |(end, _)| &text[..end])
}

/// The same, and whether there were more.
fn cut(text: &str, max: usize) -> (String, bool) {
    let start = start(text, max);
    (start.to_string(), start.len() < text.len())
}

/// A time that the browser says, if it is one.
fn usable(stamp: f64) -> Option<f64> {
    (stamp.is_finite() && stamp > 0.0).then_some(stamp)
}

/// When something happened: as the browser says, or else now.
fn or_now(at: Option<f64>) -> f64 {
    at.unwrap_or_else(|| now_ms() as f64)
}

/// Text that grows no longer than is shown of it, and one character that tells
/// that there was more.
struct Words {
    text: String,
    room: usize,
}

impl Words {
    fn new() -> Self {
        Self {
            text: String::new(),
            room: MAX_DETAIL + 1,
        }
    }

    fn is_full(&self) -> bool {
        self.room == 0
    }

    fn add(&mut self, more: &str) {
        let more = start(more, self.room);
        self.text.push_str(more);
        self.room -= more.chars().count();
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
    let mut words = Words::new();
    words.add(said);
    if said.contains("\n    at ") {
        return words.text;
    }
    for frame in trace.iter().flat_map(|trace| &trace.call_frames) {
        if words.is_full() {
            break;
        }
        let name = match frame.function_name.as_str() {
            "" => "(anonymous)",
            name => name,
        };
        let (line, column) = (frame.line_number + 1, frame.column_number + 1);
        for part in ["\n    at ", name, " (", &frame.url] {
            words.add(part);
        }
        words.add(&format!(":{line}:{column})"));
    }
    words.text
}

/// What `console.error` was given, as the console writes it: React's messages
/// have their names in `%s`.
fn formatted(args: &[RemoteObject]) -> String {
    let mut rest = args.iter();
    let mut words = Words::new();
    if let Some(serde_json::Value::String(format)) = args.first().and_then(|arg| arg.value.as_ref())
    {
        rest.next();
        let mut chars = format.chars().peekable();
        while let Some(c) = chars.next().filter(|_| !words.is_full()) {
            match chars.peek() {
                Some('%') if c == '%' => {
                    chars.next();
                    words.add("%");
                }
                Some('s' | 'd' | 'i' | 'f' | 'o' | 'O' | 'c') if c == '%' && rest.len() > 0 => {
                    let is_style = chars.next() == Some('c');
                    if let Some(arg) = rest.next().filter(|_| !is_style) {
                        words.add(&remote_object_text(arg));
                    }
                }
                _ => words.add(c.encode_utf8(&mut [0; 4])),
            }
        }
    }
    for arg in rest {
        if !words.text.is_empty() {
            words.add(" ");
        }
        words.add(&remote_object_text(arg));
    }
    words.text
}

/// The start of an answer, when it is text, and whether it goes on. No more of
/// it is looked at than is shown, and a character has 4 bytes at most.
fn text_of(body: &str, is_base64: bool) -> Option<(String, bool)> {
    if !is_base64 {
        return Some(cut(body, MAX_DETAIL));
    }
    const LOOKED_AT: usize = MAX_DETAIL * 4 / 3 * 4 + 4;
    let start = body.get(..LOOKED_AT).unwrap_or(body);
    let goes_on = start.len() < body.len();
    let bytes = STANDARD.decode(start).ok()?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        // In the middle of a character.
        Err(e) if goes_on && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    if text.contains('\0') {
        return None;
    }
    let (text, was_cut) = cut(text, MAX_DETAIL);
    Some((text, was_cut || goes_on))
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
            self.threw(id, "Uncaught", thrown, url, line, at);
        }

        /// A promise fails, and nothing catches it.
        fn rejects(&mut self, id: i64, thrown: &str, at: f64) {
            let url = "http://a.example/a.js";
            self.threw(id, "Uncaught (in promise)", thrown, url, 1, at);
        }

        /// And then something does.
        fn catches(&mut self, id: i64) {
            let revoked = json!({"reason": "Handler added", "exceptionId": id});
            self.0.takes_back(&event(revoked));
        }

        fn threw(&mut self, id: i64, how: &str, thrown: &str, url: &str, line: i64, at: f64) {
            let thrown = json!({
                "timestamp": 1_000_000.0 + at * 1_000.0,
                "exceptionDetails": {
                    "exceptionId": id, "text": how, "lineNumber": line,
                    "columnNumber": 4, "url": url,
                    "exception": {"type": "object", "description": thrown},
                },
            });
            self.0.throws(&event(thrown));
        }

        fn calls(&mut self, kind: &str, args: Value) {
            self.called(kind, args, 9.0);
        }

        fn called(&mut self, kind: &str, args: Value, at: f64) {
            let called = json!({
                "type": kind, "args": args, "executionContextId": 1,
                "timestamp": 1_000_000.0 + at * 1_000.0,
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

    /// Whenever the browser speaks while its ways are looked at, nothing is
    /// learned before what it needs.
    #[test]
    fn what_is_said_is_learned_in_an_order_that_makes_sense() {
        const WAYS: usize = 4;
        /// Said in this order, each by the way of its number, as the ways are
        /// looked at for the `at`th time.
        struct Browser {
            looks: usize,
            at: usize,
            says: Vec<(usize, &'static str)>,
            ways: [VecDeque<&'static str>; WAYS],
        }
        for at in 0..40 {
            let says = vec![
                (0, "page 1"),
                (1, "request"),
                (1, "sent on"),
                (2, "answer"),
                (0, "page 2"),
                (3, "word 1"),
                (3, "word 2"),
            ];
            let mut ways: [VecDeque<&str>; WAYS] = Default::default();
            ways[3].push_back("before");
            let looks = 0;
            let browser = &std::cell::RefCell::new(Browser {
                looks,
                at,
                says,
                ways,
            });
            let mut ways: Vec<_> = (0..WAYS)
                .map(|n| {
                    futures::stream::poll_fn(move |_| {
                        let mut browser = browser.borrow_mut();
                        browser.looks += 1;
                        if browser.looks > browser.at {
                            for (way, said) in std::mem::take(&mut browser.says) {
                                browser.ways[way].push_back(said);
                            }
                        }
                        browser.ways[n]
                            .pop_front()
                            .map_or(Poll::Pending, |said| Poll::Ready(Some(said)))
                    })
                })
                .collect();
            let mut learned = Vec::new();
            for _ in 0..20 {
                learned.extend(hear(&mut ways).now_or_never().flatten().unwrap_or_default());
            }
            let place = |said: &str| learned.iter().position(|learned| *learned == said).unwrap();
            assert_eq!(learned.len(), 8, "{at}: {learned:?}");
            for order in [
                ["page 1", "page 2"],
                ["page 1", "word 1"],
                ["request", "sent on"],
                ["sent on", "answer"],
                ["page 2", "word 1"],
                ["word 1", "word 2"],
            ] {
                assert!(place(order[0]) < place(order[1]), "{at}: {learned:?}");
            }
        }
        let mut ended = [futures::stream::empty::<&str>(), futures::stream::empty()];
        assert_eq!(hear(&mut ended).now_or_never(), Some(None));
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

    /// All that is there at once is learned kind by kind, what was thrown before
    /// what was reported.
    #[test]
    fn a_thing_has_the_time_at_which_it_happened() {
        let mut told = Told::default();
        let times = |wrong: &Wrong| (wrong.times, wrong.first, wrong.last);
        let kinds = |told: &Told| told.0.read().iter().map(|w| w.kind).collect::<Vec<_>>();
        let words = json!([{"type": "string", "value": "no total"}]);
        told.goes("P1", 1.0);
        told.asks("1", "P1", TAB, "Fetch", "http://a.example/api", 2.0);
        told.answers("1", "Fetch", 500, 4.5);
        told.throws(1, "Error: x", "http://a.example/a.js", 1, 4.0004);
        told.called("error", words.clone(), 4.0001);
        assert_eq!(kinds(&told), [Kind::Answered, Kind::Threw, Kind::Logged]);
        let rows = told.0.read();
        assert_eq!(times(&rows[0]), (1, 1_004_500, 1_004_500));
        assert_eq!(times(&rows[1]), (1, 1_004_000, 1_004_000));
        assert_eq!(times(&rows[2]), (1, 1_004_000, 1_004_000));

        // Again, and then an older one that was slower to come.
        told.asks("2", "P1", TAB, "Fetch", "http://a.example/api?n=2", 5.0);
        told.asks("3", "P1", TAB, "Fetch", "http://a.example/api?n=3", 3.0);
        told.answers("2", "Fetch", 500, 6.0);
        told.answers("3", "Fetch", 500, 3.5);
        let row = &told.0.read()[0];
        assert_eq!(times(row), (3, 1_003_500, 1_006_000));
        assert_eq!(row.took_ms, Some(1_000), "of the last one");
        let (detail, request) = told.0.detail(row.id).unwrap();
        assert_eq!(request.unwrap().inner(), "2");
        assert_eq!(detail.last, Some(1_006_000));
        told.called("error", words, 7.0);
        assert_eq!(kinds(&told), [Kind::Logged, Kind::Answered, Kind::Threw]);
        assert_eq!(times(&told.0.read()[0]), (2, 1_004_000, 1_007_000));
    }

    /// Then it has the worker's, which isn't compared with the browser's.
    #[test]
    fn a_browser_that_does_not_say_when_is_heard_as_well() {
        let script = "http://a.example/a.js";
        // `at` in seconds from 1,000 on, so this is 0 for the browser.
        const NEVER: f64 = -1_000.0;
        let mut told = Told::default();
        told.goes("P1", 1.0);
        let newest = told.0.newest;
        let before = now_ms();
        told.throws(1, "Error: 0", script, 1, NEVER);
        told.throws(2, "Error: negative", script, 1, NEVER - 5.0);
        told.called("error", json!([{"type": "string", "value": "0"}]), NEVER);
        told.0.says(Kind::Logged, f64::NAN, "none", None, None);
        told.0
            .says(Kind::Logged, f64::INFINITY, "never", None, None);
        told.asks("1", "P1", TAB, "Fetch", "http://a.example/a", NEVER);
        told.answers("1", "Fetch", 500, 2.0);
        told.asks("2", "P1", TAB, "Fetch", "http://a.example/b", 2.0);
        told.answers("2", "Fetch", 500, 0.0);
        let rows = told.0.read();
        assert_eq!(rows.len(), 7, "{rows:#?}");
        for row in &rows {
            let is_now = |at| (before..=now_ms()).contains(&at);
            assert!(is_now(row.first) && is_now(row.last), "{row:#?}");
            assert_eq!(row.took_ms, None);
        }
        assert_eq!((newest, told.0.newest), (1_001_000.0, 1_002_000.0));

        // And the next page has its own.
        told.goes("P2", NEVER);
        told.answers("P2", "Document", 200, 5.0);
        assert_eq!(told.0.opened, 1_002_000.0);
        told.throws(3, "Error: old", script, 1, 1.5);
        assert_eq!(told.0.read(), []);
        told.throws(4, "Error: new", script, 1, 3.0);
        assert_eq!(told.row().last, 1_003_000);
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
        // Said late, of before its server answered.
        told.throws(2, "Error: late", "http://a.example/a.js", 1, 5.5);
        let page = told.row();
        assert_eq!((page.of, page.status), (Some(Of::Page), Some(502)));
        // The answer may be told after the page.
        told.asks("P3", "P3", TAB, "Document", "http://a.example/3", 7.0);
        told.shows("P3");
        told.answers("P3", "Document", 200, 8.0);
        told.throws(4, "Error: late", "http://a.example/a.js", 1, 7.5);
        assert_eq!(told.0.read(), []);
        told.throws(5, "Error: first", "http://a.example/a.js", 1, 8.01);
        assert_eq!(told.row().secret_text.as_deref(), Some("Error: first"));
        told.shows("P2");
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
        told.goes("P1", 0.5);
        for id in 1..=2 {
            told.rejects(id, "Error: x", id as f64);
        }
        told.catches(7);
        told.catches(1);
        assert_eq!(told.row().times, 1);
        told.catches(1);
        told.catches(2);
        assert_eq!(told.0.read(), []);

        // However many, with errors between them that nobody can catch.
        for id in 0..20 {
            told.rejects(100 + id, "Error: x", 3.0);
            told.throws(200 + id, "Error: y", "http://a.example/a.js", 1, 3.0);
        }
        for id in 0..20 {
            told.catches(100 + id);
        }
        let row = told.row();
        assert_eq!(
            (row.secret_text.as_deref(), row.times),
            (Some("Error: y"), 20)
        );
        assert!(told.0.rejected.is_empty());

        // Another process of the browser counts from 1 again: the page before
        // keeps its own.
        told.rejects(1, "Error: old", 4.0);
        told.goes("P2", 5.0);
        told.rejects(1, "Error: new", 6.0);
        told.catches(1);
        assert_eq!(told.0.read(), []);
        told.shows("P1");
        assert_eq!(told.0.read().len(), 2);
    }

    #[test]
    fn requests_that_never_end_leave_room_for_those_of_the_page() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        for n in 0..1_000 {
            told.asks(
                &format!("old{n}"),
                "P1",
                TAB,
                "EventSource",
                "http://a.example/s",
                2.0,
            );
        }
        told.goes("P2", 3.0);
        told.asks("first", "P2", TAB, "Fetch", "http://a.example/first", 4.0);
        told.asks("second", "P2", TAB, "Fetch", "http://a.example/second", 5.0);
        for n in 0..1_100 {
            told.asks(
                &format!("a{n}"),
                "P2",
                TAB,
                "Fetch",
                "http://a.example/s",
                6.0,
            );
        }
        // Those of the page before went.
        told.answers("first", "Fetch", 500, 7.0);
        assert_eq!(told.row().path.as_deref(), Some("/first"));
        // The page's own, and a document on its way: the oldest goes.
        told.asks("P3", "P3", TAB, "Document", "http://a.example/3", 8.0);
        for n in 0..1_000 {
            told.asks(
                &format!("b{n}"),
                "P2",
                TAB,
                "Fetch",
                "http://a.example/s",
                9.0,
            );
        }
        assert_eq!(told.0.asked.len(), MAX_ASKED);
        told.answers("second", "Fetch", 500, 10.0);
        told.answers("b999", "Fetch", 500, 10.0);
        let paths = |told: &Told| {
            told.0
                .read()
                .into_iter()
                .filter_map(|row| row.path)
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&told), ["/s", "/first"]);
        told.shows("P3");
        told.answers("P3", "Document", 502, 11.0);
        assert_eq!(paths(&told), ["/3"]);

        // On a page that isn't known yet the oldest goes as well, and no more.
        let mut told = Told::default();
        for n in 0..=MAX_ASKED {
            let url = "http://a.example/s";
            told.asks(&n.to_string(), "P1", TAB, "Fetch", url, 1.0 + n as f64);
        }
        assert_eq!(told.0.asked.len(), MAX_ASKED);
        assert!(!told.0.asked.contains_key("0"));
    }

    #[test]
    fn a_page_that_is_not_known_yet_has_no_more_rows_than_another() {
        let mut told = Told::default();
        for n in 0..40 {
            let (id, url) = (format!("r{n}"), format!("http://a.example/{n}"));
            told.asks(&id, "P1", TAB, "Fetch", &url, 1.0);
            told.answers(&id, "Fetch", 500, 2.0);
            told.throws(n, &format!("Error {n}"), "http://a.example/a.js", 1, 2.0);
        }
        let rows = told.0.read();
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(rows[0].secret_text.as_deref(), Some("Error 39"));
        assert_eq!(rows[1].path.as_deref(), Some("/39"));
    }

    #[test]
    fn at_a_limit_the_oldest_goes_also_when_it_is_the_one_that_comes() {
        let script = "http://a.example/a.js";
        let has = |told: &Told, path: &str| {
            let mut rows = told.0.rows.iter();
            rows.any(|row| row.wrong.path.as_deref() == Some(path))
        };
        let oldest = |told: &Told| {
            let times = told.0.rows.iter().map(|row| row.wrong.last);
            times.min().unwrap()
        };
        let mut told = Told::default();
        told.goes("P1", 1.0);
        told.asks("late", "P1", TAB, "Fetch", "http://a.example/late", 2.0);
        for n in 0..50 {
            told.throws(n, &format!("Error {n}"), script, 1, 5.0 + n as f64);
        }
        told.answers("late", "Fetch", 500, 4.0);
        told.rejects(99, "Error: late", 4.5);
        assert!(!has(&told, "/late") && told.0.rejected == [(99, None)]);
        assert_eq!((told.0.rows.len(), oldest(&told)), (MAX_ROWS, 1_005_000));
        told.rejects(100, "Error: new", 60.0);
        assert_eq!((told.0.rows.len(), oldest(&told)), (MAX_ROWS, 1_006_000));
        assert_eq!(told.0.rejected.len(), 2);

        // Those of a tab: the page shown keeps its own.
        let mut told = Told::default();
        for page in 0..5 {
            let at = 100.0 * f64::from(page + 1);
            let shown = format!("P{page}");
            told.goes(&shown, at);
            for late in ["a", "b"] {
                let url = format!("http://a.example/{page}{late}");
                told.asks(&url[17..], &shown, TAB, "Fetch", &url, 2.0);
            }
            for n in 0..40 {
                told.throws(n, &format!("Error {n}"), script, 1, at + 1.0 + n as f64);
            }
        }
        told.goes("P5", 600.0);
        assert_eq!((told.0.rows.len(), oldest(&told)), (MAX_KEPT, 1_101_000));
        told.answers("2a", "Fetch", 500, 100.0);
        assert!(!has(&told, "/2a"));
        assert_eq!((told.0.rows.len(), oldest(&told)), (MAX_KEPT, 1_101_000));
        told.answers("2b", "Fetch", 500, 101.5);
        assert!(has(&told, "/2b"));
        assert_eq!((told.0.rows.len(), oldest(&told)), (MAX_KEPT, 1_101_500));
        told.asks("own", "P5", TAB, "Fetch", "http://a.example/own", 2.0);
        told.answers("own", "Fetch", 500, 3.0);
        assert!(has(&told, "/own"));
        assert_eq!(told.0.rows.len(), MAX_KEPT);
    }

    #[test]
    fn an_answer_that_comes_after_its_page_is_gone_is_not_told() {
        let mut told = Told::default();
        told.goes("P1", 1.0);
        told.asks("1", "P1", TAB, "Fetch", "http://a.example/api", 2.0);
        told.answers("1", "Fetch", 500, 3.0);
        let id = told.row().id;
        let (detail, _) = told.0.detail(id).unwrap();
        let answer = GetResponseBodyReturns {
            body: "no table".to_string(),
            base64_encoded: false,
        };
        let wrongs = Wrongs(Mutex::new(told.0));
        let full = wrongs.answered(id, detail.clone(), Some(&answer));
        assert_eq!(
            (full.kept, full.secret_answer.as_deref()),
            (true, Some("no table"))
        );
        let gone = wrongs.answered(id, detail.clone(), None);
        assert_eq!(
            (gone.kept, gone.secret_url),
            (false, detail.secret_url.clone())
        );

        let mut told = Told(wrongs.0.into_inner().unwrap());
        told.goes("P2", 4.0);
        let wrongs = Wrongs(Mutex::new(told.0));
        assert_eq!(
            wrongs.answered(id, detail, Some(&answer)),
            Detail::default()
        );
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
        // The same thing, always: one row, and as many can be taken back as Blink
        // does.
        told.goes("P3", 5.0);
        for n in 0..1_500 {
            told.rejects(n, "Error", 6.0);
        }
        assert_eq!(told.row().times, 1_500);
        assert_eq!(told.0.rejected.len(), MAX_REJECTED);
        // And one that has no end.
        let endless = "x".repeat(5_000_000);
        told.calls(
            "error",
            json!([{"type": "string", "value": endless}, {"type": "number", "value": 1}]),
        );
        let args: Vec<RemoteObject> = [json!("%s"), json!(endless), json!(endless)]
            .map(|value| event(json!({"type": "string", "value": value})))
            .into();
        assert_eq!(formatted(&args).len(), MAX_DETAIL + 1);
        let trace: StackTrace = event(json!({"callFrames": [{
            "functionName": "f", "scriptId": "1", "url": format!("data:{endless}"),
            "lineNumber": 0, "columnNumber": 0,
        }]}));
        let stack = with_stack("Error", Some(&trace));
        assert!(stack.starts_with("Error\n    at f (data:xxx"));
        assert_eq!(stack.len(), MAX_DETAIL + 1);
    }

    // Prevents: what went wrong on the page before goes, as another process of the
    // browser counts from 1 again.
    #[test]
    fn a_promise_without_a_row_takes_no_other_back() {
        let script = "http://a.example/a.js";
        let mut told = Told::default();
        told.goes("P1", 1.0);
        told.rejects(1, "Error: the first", 2.0);
        told.goes("P2", 10.0);
        for n in 0..50 {
            told.throws(100 + n, &format!("Error {n}"), script, 1, 20.0 + n as f64);
        }
        let first = |told: &Told| {
            let mut rows = told.0.rows.iter();
            let first = rows.find(|row| row.page.as_deref() == Some("P1"));
            first.map(|row| row.wrong.times)
        };
        // Older than all there are, of the page before, and an extension's.
        told.rejects(1, "Error: late", 15.0);
        told.catches(1);
        assert_eq!(first(&told), Some(1));
        told.rejects(1, "Error: of the page before", 9.0);
        told.catches(1);
        assert_eq!(first(&told), Some(1));
        let extension = "chrome-extension://abc/a.js";
        told.threw(1, "Uncaught (in promise)", "Error", extension, 1, 80.0);
        told.catches(1);
        assert_eq!(first(&told), Some(1));
        assert!(told.0.read().len() == MAX_ROWS && told.0.rejected.len() == 1);
        // Its own.
        told.catches(1);
        assert_eq!((first(&told), told.0.rejected.len()), (None, 0));
    }

    #[test]
    fn an_answer_is_shown_when_it_is_text() {
        let whole = |text: &str| Some((text.to_string(), false));
        assert_eq!(text_of("{}", false), whole("{}"));
        assert_eq!(text_of("w6k=", true), whole("é"));
        assert_eq!(text_of(&STANDARD.encode(b"\x89PNG\0"), true), None);
        assert_eq!(text_of(&STANDARD.encode(b"a\0b"), true), None);
        // A long one is read as far as it is shown, wherever a character ends.
        for (before, c) in [("", "x"), ("", "é"), ("", "🙂"), ("é", "🙂"), ("€", "🙂")] {
            let long = format!("{before}{}", c.repeat(9_000));
            for (body, is_base64) in [(STANDARD.encode(&long), true), (long.clone(), false)] {
                let (text, goes_on) = text_of(&body, is_base64).unwrap();
                assert!(goes_on && long.starts_with(&text));
                assert_eq!(text.chars().count(), MAX_DETAIL);
            }
        }
        // Not text after all, further than anybody looks.
        let mut long = "x".repeat(9_000).into_bytes();
        long.push(0xff);
        assert!(text_of(&STANDARD.encode(&long), true).is_some());
    }
}
