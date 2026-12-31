//! Function registration: the `browser::*` wire surface. One module per
//! function (or small family) holds the typed request/response structs;
//! registration lives here so `register_all` reads as the product surface.

pub mod act;
pub mod ask;
pub mod attach;
pub mod chromium;
pub mod clear_data;
pub mod console;
pub mod cookies;
pub mod doctor;
pub mod dom;
pub mod downloads;
pub mod elements;
pub mod evaluate;
pub mod execute;
pub mod field;
pub mod find_in_page;
pub mod frame;
pub mod handoff;
pub mod hint;
pub mod history;
pub mod history_list;
pub mod navigate;
pub mod network;
pub mod obscura;
pub mod pdf;
pub mod pick;
pub mod profiles;
pub mod recording;
pub mod render_html;
pub mod render_pdf_page;
pub mod resize;
pub mod run;
pub mod screenshot;
pub mod sessions;
pub mod snapshot;
pub mod steps;
pub mod stream;
pub mod styles;
mod turn;
pub mod upload;
pub mod wrong;
pub mod zoom;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::cdp::browser_protocol::accessibility as cdp_ax;
use chromiumoxide::cdp::browser_protocol::css as cdp_css;
use chromiumoxide::cdp::browser_protocol::dom as cdp_dom;
use chromiumoxide::cdp::browser_protocol::emulation as cdp_emulation;
use chromiumoxide::cdp::browser_protocol::input;
use chromiumoxide::cdp::browser_protocol::network as cdp_network;
use chromiumoxide::cdp::browser_protocol::overlay;
use chromiumoxide::cdp::browser_protocol::page as cdp_page;
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat;
use chromiumoxide::cdp::browser_protocol::storage as cdp_storage;
use chromiumoxide::cdp::js_protocol::runtime as cdp_rt;
use chromiumoxide::page::ScreenshotParams;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::json;
use tokio::time::timeout;

use crate::caller::Caller;
use crate::config::{WorkerConfig, origin_label, origin_policy_config_key_for, origin_policy_for};
use crate::events::{EventKind, SessionStartedEvent};
use crate::field::By;
use crate::holder::{Deed, How, words};
use crate::person::Asking;
use crate::session::steps::Act;
use crate::session::{ActiveSession, OpenRequest, Session, Sessions, Tab, now_ms};
use crate::steps::{Doing, Element};
use turn::{ACTS, ALL, GOES, LOOKS, READS, RESIZES, TYPES, Told, on_page};

pub const SESSIONS_START_ID: &str = "browser::sessions::start";
pub const SESSIONS_START_DESC: &str = "Open a browser tab (a session) and return its session_id. Tabs share one browser \
     profile (cookies, logins) and stay open until stopped or until an optional ttl_ms; an \
     unused tab sleeps and wakes on the next call. `profile` opens it in another profile, with \
     sign-ins of its own (browser::profiles::list); the tab stays in it. incognito=true opens a PRIVATE tab: nothing \
     it does is saved, and inactivity closes it for good; with `proxy` (one the operator \
     allowed) that tab's traffic leaves through that proxy while other tabs are unaffected. \
     From a shell, pass conversation_id=$III_SESSION_ID: the person who watches then sees whose \
     page it is, and that conversation hears once they are done with a page you wait for.";
pub const SESSIONS_LIST_ID: &str = "browser::sessions::list";
pub const SESSIONS_LIST_DESC: &str = "List every browser tab, live or asleep, with its current URL, title, activity, and who has \
     its page now (`holder`): an agent that acts in it, or a person who uses it themselves.";
pub const SESSIONS_STOP_ID: &str = "browser::sessions::stop";
pub const SESSIONS_STOP_DESC: &str = "Close an interactive browser tab (a session from browser::sessions::start or attach) \
     for good; do this when the task is done, since every tab holds a Chromium page. \
     Idempotent: closing an unknown or already-closed tab succeeds with was_running=false. \
     Scraping sessions from browser::session-open close with browser::session-close.";
pub const SESSIONS_TAKE_ID: &str = "browser::sessions::take";
pub const SESSIONS_TAKE_DESC: &str = "Internal: the person who watches takes a tab's page for themselves. Agents can look at it, \
     and their acts are not done, until browser::sessions::give_back, or by itself 3 minutes \
     after the last screen that showed the page is gone or 10 minutes after the person's last \
     touch or key. Not an agent function.";
pub const SESSIONS_GIVE_BACK_ID: &str = "browser::sessions::give_back";
pub const SESSIONS_GIVE_BACK_DESC: &str = "Internal: the person who took a tab's page gives it back to the agents, from any screen. \
     Not an agent function.";
pub const STEPS_READ_ID: &str = "browser::steps::read";
pub const STEPS_READ_DESC: &str = "What agents did in a tab lately, for the person who watches: the last 50 steps, newest \
     first, each in a few words (`Wrote in “Postcode”`, `Couldn't press “Place order”`), and \
     which is under way. Never what was typed, chosen or uploaded, an address's query, or a \
     script. browser::on-step tells each one as it begins and as it ends. Doesn't wake a \
     sleeping tab; a worker that starts again begins with none.";
pub const SESSIONS_ATTACH_ID: &str = "browser::sessions::attach";
pub const SESSIONS_ATTACH_DESC: &str = "Attach a session to an already-running browser over CDP. Opens a fresh tab the session \
     owns, or adopts a user tab by URL substring and releases it untouched on stop. Reaches \
     the real profile and its logins; needs Chrome started with --remote-debugging-port and \
     allow_attach in config.";
pub const TABS_LIST_ID: &str = "browser::tabs::list";
pub const TABS_LIST_DESC: &str = "List the open tabs of a running browser reachable at a CDP endpoint (url, title, and \
     whether a session already adopted each). Read-only; adopt one with \
     browser::sessions::attach.";
pub const NAVIGATE_ID: &str = "browser::navigate";
pub const NAVIGATE_DESC: &str = "Navigate a tab to a URL and wait for the page to load. Like a browser, a network failure \
     or an empty HTTP error response leaves Chromium's error page in the tab and is reported \
     in `error` rather than failing the call. A url that is a file downloads instead: the \
     call returns once the download begins, with `download` set, and the tab stays on its \
     page. Element refs from earlier snapshots are invalidated by navigation.";
pub const SNAPSHOT_ID: &str = "browser::snapshot";
/// A full-page capture without chromiumoxide's `full_page` path: Obscura
/// sends `Page.getLayoutMetrics` integers as floats (`0.0`), which that path
/// refuses to parse. Clip to the document's scroll size instead and let the
/// engine paint beyond the viewport; no device-metrics override is touched.
async fn clipped_full_page(
    page: &chromiumoxide::Page,
    png: bool,
    quality: u64,
) -> Result<Vec<u8>, String> {
    let size: [f64; 2] = page
        .evaluate("[document.documentElement.scrollWidth, document.documentElement.scrollHeight]")
        .await
        .map_err(|e| e.to_string())?
        .into_value()
        .map_err(|e| e.to_string())?;
    let clip = cdp_page::Viewport {
        x: 0.0,
        y: 0.0,
        width: size[0].max(1.0),
        height: size[1].max(1.0),
        scale: 1.0,
    };
    capture_clip(page, clip, true, png, quality).await
}

async fn capture_clip(
    page: &chromiumoxide::Page,
    clip: cdp_page::Viewport,
    beyond_viewport: bool,
    png: bool,
    quality: u64,
) -> Result<Vec<u8>, String> {
    let mut params = cdp_page::CaptureScreenshotParams::builder()
        .clip(clip)
        .capture_beyond_viewport(beyond_viewport);
    params = if png {
        params.format(CaptureScreenshotFormat::Png)
    } else {
        params
            .format(CaptureScreenshotFormat::Jpeg)
            .quality(quality as i64)
    };
    let shot = page
        .execute(params.build())
        .await
        .map_err(|e| e.to_string())?;
    STANDARD
        .decode(String::from(shot.result.data))
        .map_err(|e| format!("screenshot data: {e}"))
}

/// A screenshot in a browser whose pages all have its own pixel ratio
/// (`chromium::oopif`), at the size chromiumoxide's has in any other: the view
/// at the ratio the tab was given, the whole page at 1. The caller holds
/// `emulation`, and puts the tab's own back after a whole page.
async fn screenshot_scaled_back(
    session: &Session,
    full_page: bool,
    png: bool,
    quality: u64,
) -> Result<Vec<u8>, String> {
    let page = &session.page;
    page.activate().await.map_err(|e| e.to_string())?;
    let metrics = page
        .execute(cdp_page::GetLayoutMetricsParams::default())
        .await
        .map_err(|e| e.to_string())?;
    let ratio = session.page_ratio();
    let clip = if full_page {
        let size = &metrics.css_content_size;
        let whole = cdp_emulation::SetDeviceMetricsOverrideParams::new(
            size.width as i64,
            size.height as i64,
            ratio,
            false,
        );
        page.execute(whole).await.map_err(|e| e.to_string())?;
        cdp_page::Viewport {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
            scale: 1.0 / ratio,
        }
    } else {
        let view = &metrics.css_visual_viewport;
        let (width, height) = session.viewport();
        cdp_page::Viewport {
            x: view.page_x,
            y: view.page_y,
            width: f64::from(width) / view.scale,
            height: f64::from(height) / view.scale,
            scale: session.asked_ratio() * view.scale / ratio,
        }
    };
    let shot = capture_clip(page, clip, false, png, quality).await;
    if full_page {
        // As chromiumoxide does: a watched page repaints more surely after it.
        let _ = page
            .execute(cdp_emulation::ClearDeviceMetricsOverrideParams::default())
            .await;
    }
    shot
}

pub const SNAPSHOT_DESC: &str = "Read the page as an accessibility-tree outline. Lines carry [ref=eN] handles that \
     browser::act accepts; refs stay valid until the next navigation. Prefer this over \
     browser::screenshot; it is cheaper and machine-readable.";
pub const ELEMENTS_ID: &str = "browser::elements";
pub const ELEMENTS_DESC: &str = "The page's visible, enabled controls in the viewport as an indexed table (ref, role, \
     label, current value, checked/expanded state, what browser::act can do with each, and \
     <select> options), plus the visible text, from one read. Cheaper and flatter than \
     browser::snapshot: use it to drive forms and read what an action changed. Refs (`n4`) \
     stay valid while the element stays in the document.";
pub const SCREENSHOT_ID: &str = "browser::screenshot";
pub const SCREENSHOT_DESC: &str = "Screenshot the session's current page as a JPEG (or a lossless PNG with \
     format=png). Use browser::snapshot for machine-readable structure; \
     screenshot when layout or rendering matters.";
pub const ACT_ID: &str = "browser::act";
pub const ACT_DESC: &str = "Interact with the page: click (left/right/middle, single or double), hover, type, select \
     a native <select> option, press, scroll, or drag (press at the start point, glide to \
     x2/y2, release). Address elements with a ref from browser::elements (`n4`), \
     browser::snapshot (`e3`) or a pick, or raw viewport coordinates. A ref is scrolled into \
     view first, and a click, type or select on a disabled, hidden or covered element is \
     refused instead of landing on whatever is on top. Typing into an input or textarea by \
     ref replaces its value. Returns once the page had a moment to react. `asked` says which \
     windows the page opened meanwhile (alert, confirm, prompt) and what was answered.";
pub const RUN_ID: &str = "browser::run";
pub const RUN_DESC: &str = "Drive the page toward a goal in one call (fill and submit a form, log in, pick filters, \
     step through a wizard): each step reads the visible controls, asks the judge worker which \
     operation (click, type, select, scroll, wait, done, blocked) and which element, acts, and \
     waits for the requests the action started, until the judge says done or blocked, a field \
     needs text you did not give in `inputs`, nothing changes three times, or the step/time \
     budget runs out. State the goal as the end state to reach (\"logged in: the dashboard \
     shows\"), not the clicks. Returns the steps taken and the final page table; read it before \
     reporting success, done is the judge's reading, not proof (a login can end on an error). \
     Without a judge worker it returns status judge_unavailable with the page table: drive with \
     browser::elements and browser::act instead.";
pub const EVALUATE_ID: &str = "browser::evaluate";
pub const EVALUATE_DESC: &str = "Evaluate a JavaScript expression in the page and return its completion value. Use for \
     reads the snapshot can't express; prefer browser::act for interactions.";
pub const EXECUTE_ID: &str = "browser::execute";
pub const EXECUTE_DESC: &str = "Run a multi-step async JavaScript script in the page: top-level await and return work, \
     with log(...), sleep(ms), waitFor(selector), and a state object that persists across \
     execute calls for the session. One call replaces a chain of act/evaluate round-trips; \
     returns { result, logs, state }.";
pub const DOCTOR_ID: &str = "browser::doctor";
pub const DOCTOR_DESC: &str = "Diagnose the browser environment: which Chromium the worker would launch, its version, \
     session capacity, and any degraded capability with how to enable it. Never starts a \
     browser.";
pub const CHROMIUM_STATUS_ID: &str = "browser::chromium::status";
pub const CHROMIUM_STATUS_DESC: &str = "Whether this machine has a Chromium the worker can launch: the binary, its version, where \
     it came from (config, $CHROME, a system install, the copy browser::chromium::install \
     downloaded, or a Playwright/Puppeteer cache), every place searched, whether a download is \
     available here, and the latest install job. Read-only; never starts a browser.";
pub const CHROMIUM_INSTALL_ID: &str = "browser::chromium::install";
pub const CHROMIUM_INSTALL_DESC: &str = "Download Chromium (Chrome for Testing, Stable, about 200 MB) into the worker's cache \
     (~/.cache/iii/browser/chrome) for a machine with no Chrome or Chromium. Returns at once \
     with a job_id; progress arrives as calls of browser::on-chromium-install-progress (observe \
     it) and in browser::chromium::status. A Chrome installed on the system still takes \
     precedence. Does nothing when a Chromium is already found, unless force=true.";
pub const OBSCURA_INSTALL_ID: &str = "browser::obscura::install";
pub const OBSCURA_INSTALL_DESC: &str = "Download the pinned Obscura release (about 70 MB) into the worker's cache \
     (~/.cache/iii/browser/obscura) for `engine: obscura`, refusing an archive whose sha256 does \
     not match. Waits until installed (pass a timeout_ms of a few minutes). The worker also runs \
     this on its own the first time an Obscura browser launches with no binary found; an \
     `obscura` on PATH or a configured `executable` still takes precedence. Does nothing when \
     the pinned version is already installed, unless force=true.";
pub const HANDOFF_ID: &str = "browser::handoff";
pub const HANDOFF_DESC: &str = "Wait for a person. With `instructions`, ask them for a step only a human can do (CAPTCHA, \
     2FA, payment, sign-in): they read it beside the tab's live view, with a button for when it \
     is done. Without, wait until a page that a person uses themselves is yours again. After 25 s \
     it returns via \"timeout\" and the request stays on their screen for 10 minutes: call again \
     with its handoff_id to go on waiting, or say in the chat what you wait for and end your \
     turn: your conversation gets a message once they are done, if the call or its tab names \
     it. Until they are done nothing else that you call for is done on that page. Human \
     acknowledgment is not proof — verify the expected page state after it returns.";
pub const HANDOFF_CONFIRM_ID: &str = "browser::handoff::confirm";
pub const HANDOFF_CONFIRM_DESC: &str = "Say that what browser::handoff asked a person for is done, by its handoff_id, or the oldest \
     request of a session_id. The person's button calls this. Call it yourself only when they \
     told you so in the chat.";
pub const CONSOLE_READ_ID: &str = "browser::console::read";
pub const CONSOLE_READ_DESC: &str = "Read the session's captured console: console.* calls, uncaught exceptions, and \
     browser-level log entries. Filter with pattern/level and page with since_seq instead of \
     dumping everything.";
pub const NETWORK_READ_ID: &str = "browser::network::read";
pub const NETWORK_READ_DESC: &str = "Read the session's captured network requests (method, URL, status, failures). \
     failed_only=true is the fast path for 'what broke'.";
pub const HISTORY_ID: &str = "browser::history";
pub const HISTORY_DESC: &str = "Go back, go forward, or reload the tab's page. History survives the tab sleeping and the \
     worker restarting. Back/forward at the history edge is a no-op with moved=false.";
pub const DOM_READ_ID: &str = "browser::dom::read";
pub const DOM_READ_DESC: &str = "Read the DOM as a tree of tags with id/class and refs. Structure-oriented complement to \
     browser::snapshot; read deep subtrees by passing a ref.";
pub const STYLES_READ_ID: &str = "browser::styles::read";
pub const STYLES_READ_DESC: &str = "Read an element's computed styles (curated design set by default, or named properties) \
     plus its inline style attribute.";
pub const STYLES_WRITE_ID: &str = "browser::styles::write";
pub const STYLES_WRITE_DESC: &str = "Set one inline CSS property on an element, live in the page. Visual experiment only: the \
     page's source files are untouched, and the edit dies with the next navigation.";
pub const SCREENCAST_START_ID: &str = "browser::screencast::start";
pub const SCREENCAST_START_DESC: &str = "Internal: start the live viewport feed — frames arrive as calls of \
     browser::on-frame-event (observe it with { session_id } args) and browser::frame reads the \
     newest. With a viewer_id the viewer holds a lease: repeat the start to renew it, or it \
     lapses. With preview, max_width and every_ms it asks for small pictures of a tab that may \
     sleep meanwhile. Console-UI plumbing; agents use browser::screenshot. Not an agent function.";
pub const SCREENCAST_STOP_ID: &str = "browser::screencast::stop";
pub const SCREENCAST_STOP_DESC: &str =
    "Internal: stop the live frame push. Idempotent. Not an agent function.";
pub const FRAME_ID: &str = "browser::frame";
pub const FRAME_DESC: &str = "Internal: newest screencast frame, or nothing when since_frame is still current \
     (captured now while nobody watches). A viewer reads it once for its first paint, then frames arrive on \
     browser::on-frame-event. With viewer_id and wait_ms the call waits for the next picture \
     that viewer was not given yet, so a slow network never queues them. Not an agent function.";
pub const STREAM_START_ID: &str = "browser::stream::start";
pub const STREAM_START_DESC: &str = "Internal: open a WebRTC live view of the tab for one viewer (live_video) and \
     return the offer. Chromium captures the tab and streams it peer-to-peer; the viewer's \
     input returns on the same connection. Answer with browser::stream::answer, keep it with \
     browser::stream::renew. Console-UI plumbing, not an agent function.";
pub const STREAM_ANSWER_ID: &str = "browser::stream::answer";
pub const STREAM_ANSWER_DESC: &str =
    "Internal: hand a viewer's SDP answer to its live-view stream. Not an agent function.";
pub const STREAM_RENEW_ID: &str = "browser::stream::renew";
pub const STREAM_RENEW_DESC: &str = "Internal: renew a live-view stream's lease (and its density). alive=false: the stream \
     is gone, start a new one. Not an agent function.";
pub const STREAM_STOP_ID: &str = "browser::stream::stop";
pub const STREAM_STOP_DESC: &str =
    "Internal: end a viewer's live-view stream. Idempotent. Not an agent function.";
pub const FIELD_GET_ID: &str = "browser::field::get";
pub const FIELD_GET_DESC: &str = "Internal: the field of a watched tab that has the focus, as browser::on-field-event \
     says it: its kind, label, text and selection (a password's length only). field is null \
     when nothing that takes letters has it. Not an agent function.";
pub const FIELD_EDIT_ID: &str = "browser::field::edit";
pub const FIELD_EDIT_DESC: &str = "Internal: write in that field as a phone's keyboard does: stretches replaced, the caret \
     moved, Enter, Tab or Escape. In order, once for each number of a viewer, and only in the \
     field they were made in. Returns the state after them. Agents use browser::act. Not an \
     agent function.";
pub const FIELD_STEP_ID: &str = "browser::field::step";
pub const FIELD_STEP_DESC: &str = "Internal: move the focus to the next (1) or previous (-1) field of the page, through its \
     frames, or leave the field (0). Returns the state after it. Not an agent function.";
pub const ASK_GET_ID: &str = "browser::ask::get";
pub const ASK_GET_DESC: &str = "What the page of a tab asks and nobody answered yet, as browser::on-ask-event says it: \
     alert, confirm, prompt, leaving a page, and, while somebody who can answer is there, a \
     list, a date, a colour or files. Whoever calls it counts as there for a minute: the page \
     waits for an answer that long.";
pub const ASK_ANSWER_ID: &str = "browser::ask::answer";
pub const ASK_ANSWER_DESC: &str = "Answer what a page asks, by the id of the question (from browser::ask::get, or `asked` in \
     the answer of browser::act): secret_answer is { ok: true } or { ok: false }, with `value` \
     for a prompt, a date or a colour and `picked` for a list. ok is false when nothing waits for it any more. \
     With nobody there an alert is accepted and the others refused after a second. While a person \
     watches, a confirm, a prompt and whether to leave a page are theirs to answer: wait for them \
     with browser::handoff.";
pub const ASK_FILE_ID: &str = "browser::ask::file";
pub const ASK_FILE_DESC: &str = "Internal: a piece of a file that a person chose for a page's question, before \
     browser::ask::answer gives it to the page. Agents use browser::upload. Not an agent \
     function.";
pub const PICK_HINT_ID: &str = "browser::pick::hint";
pub const PICK_HINT_DESC: &str = "Internal: element preview at a viewport point (tag, id, classes, bounds) so the console \
     UI can draw a hover highlight in pick mode. Not an agent function.";
pub const PICK_START_ID: &str = "browser::pick::start";
pub const PICK_START_DESC: &str = "Internal: enter pick mode so the human can select an element in the console UI. Not an \
     agent function.";
pub const PICK_RESOLVE_ID: &str = "browser::pick::resolve";
pub const PICK_RESOLVE_DESC: &str = "Internal: resolve the element at a clicked viewport point and emit browser::on-picked. The \
     console calls this on a pick-mode click. Not an agent function.";
pub const PICK_STOP_ID: &str = "browser::pick::stop";
pub const PICK_STOP_DESC: &str = "Internal: leave DevTools inspect mode without picking. Idempotent. Not an agent \
     function.";
pub const FIND_IN_PAGE_ID: &str = "browser::find-in-page";
pub const FIND_IN_PAGE_DESC: &str = "Find text in the page like the browser's find bar: highlights every match in the live \
     document, scrolls the current one into view, and steps with next / previous. close \
     clears the highlights. Returns count and the 1-based index.";
pub const ZOOM_ID: &str = "browser::zoom";
pub const ZOOM_DESC: &str = "Zoom the page in, out, to a level (50-200 %) or back to 100 %, the way the browser's \
     zoom menu does. The viewport keeps its size; the page scales inside it. The level \
     belongs to the loaded document and resets on navigation.";
pub const PDF_ID: &str = "browser::pdf";
pub const PDF_DESC: &str = "Print the page to a PDF (the browser's Print -> Save as PDF). Returns it base64 with a \
     file name from the title.";
pub const RENDER_PDF_PAGE_ID: &str = "browser::render-pdf-page";
pub const RENDER_PDF_PAGE_DESC: &str = "Draw one page of a PDF given as base64 bytes and return it as an image, like \
     browser::screenshot. Uses a separate Chromium context without a session or file URL. \
     Page numbers start at 1. A page past the end draws the last page again. SDK traces may \
     include the PDF and image unless III_DISABLE_TRACE_PAYLOADS=1 is set.";
pub const RENDER_HTML_ID: &str = "browser::render-html";
pub const RENDER_HTML_DESC: &str = "Draw an HTML document given as text and return the picture as base64. The page is alone in \
     a browser of its own: its scripts run, and nothing in it reaches the network, a file or \
     another page, so what it shows must be inside it: pictures and fonts as data: addresses, \
     styles in <style>. measure runs a script beside the page's and returns what it found; \
     errors tells what the page's script threw and the addresses it didn't get, or only their \
     scheme where Chromium tells no more. An error starts with a code: bad_request, too_big, \
     timeout, too_much_memory, no_memory, crashed, left, measure_failed, busy, stopping, \
     chromium_missing or failed. The function is not observable; SDK traces may include the document and the picture unless \
     III_DISABLE_TRACE_PAYLOADS=1 is set.";
pub const HISTORY_LIST_ID: &str = "browser::history::list";
pub const HISTORY_LIST_DESC: &str = "List the pages this session visited, newest first, for a history panel or address-bar \
     suggestions. Filter with query. browser::history moves back / forward / reloads instead.";
pub const CLEAR_DATA_ID: &str = "browser::clear-data";
pub const CLEAR_DATA_DESC: &str = "Clear the browsing data of the site the tab is on: its cookies, its storage, and the \
     shared cache — like a browser's per-site 'Clear cookies and site data'. Other sites keep \
     their logins, except on Obscura, where the whole profile's cookies go. \
     browser::clear-browser-data wipes everything.";
pub const CLEAR_BROWSER_DATA_ID: &str = "browser::clear-browser-data";
pub const CLEAR_BROWSER_DATA_DESC: &str = "Clear ALL data of one browser profile, the default one unless `profile` names another: \
     closes its tabs' pages, quits its Chromium, and deletes the profile \
     (every site's cookies, logins, storage, cache) and the downloads on disk. Tabs stay and \
     reopen signed out. Incognito tabs are closed.";
pub const DOWNLOADS_LIST_ID: &str = "browser::downloads::list";
pub const DOWNLOADS_LIST_DESC: &str = "List the files this session downloaded (name, url, size, state), newest first. Read one \
     with browser::download.";
pub const DOWNLOAD_ID: &str = "browser::download";
pub const DOWNLOAD_DESC: &str = "Read a downloaded file's bytes for saving or attaching to the chat. Base64; guid from \
     browser::downloads::list.";
pub const DOWNLOAD_REMOVE_ID: &str = "browser::download::remove";
pub const DOWNLOAD_REMOVE_DESC: &str =
    "Forget a download and delete its file from the session's download dir.";
pub const UPLOAD_ID: &str = "browser::upload";
pub const UPLOAD_DESC: &str = "Upload up to eight base64 files to exactly one input[type=file] selected by CSS. Files \
     are staged privately for the session and removed when it stops.";
pub const RESIZE_ID: &str = "browser::resize";
pub const RESIZE_DESC: &str = "Set the session's live viewport size (CSS pixels). The console calls this as its browser \
     pane resizes so the streamed frame fills the pane with no letterboxing and clicks map \
     1:1; the device toolbar calls it with a preset. Clamped 200..4000. mobile=true emulates a \
     phone (touch input, an Android Chrome user agent); reload once when mode_changed.";
pub const COOKIES_LIST_ID: &str = "browser::cookies::list";
pub const COOKIES_LIST_DESC: &str = "List the cookies the current page and its frames would send, or with urls those a request to \
     each URL would send. On Obscura it always lists the whole profile. Cookie values are \
     credentials, so this function is not observable.";
pub const COOKIES_SET_ID: &str = "browser::cookies::set";
pub const COOKIES_SET_DESC: &str = "Set cookies on the session, like importing a cookie file. A cookie without a domain is \
     scoped to the current page's URL. same_site is Strict, Lax, or None. Cookie values are \
     credentials (logged-in sessions), so the function is not observable.";
pub const COOKIES_CLEAR_ID: &str = "browser::cookies::clear";
pub const COOKIES_CLEAR_DESC: &str = "Delete the cookies the current page and its frames would send, or with urls those a request to \
     each URL would send. On Obscura it always deletes the whole profile's. \
     browser::clear-browser-data removes everything.";

/// One wire-surface entry: everything the golden schema test pins.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Build a schema exactly the way iii-sdk does at registration, so the
/// catalog snapshot pins what registration emits.
fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    let generator = || schemars::r#gen::SchemaSettings::draft07().into_generator();
    FunctionSpec {
        function_id,
        description,
        request_schema: generator().into_root_schema_for::<Req>(),
        response_schema: generator().into_root_schema_for::<Resp>(),
    }
}

/// The full wire-surface catalog, in registration order. Golden-tested in
/// `tests/schemas.rs`; keep in lockstep with `register_all`.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<sessions::StartInput, sessions::StartOutput>(SESSIONS_START_ID, SESSIONS_START_DESC),
        spec::<sessions::ListInput, sessions::ListOutput>(SESSIONS_LIST_ID, SESSIONS_LIST_DESC),
        spec::<sessions::StopInput, Told<sessions::StopOutput>>(
            SESSIONS_STOP_ID,
            SESSIONS_STOP_DESC,
        ),
        spec::<sessions::TakeInput, sessions::TakeOutput>(SESSIONS_TAKE_ID, SESSIONS_TAKE_DESC),
        spec::<sessions::GiveBackInput, sessions::TakeOutput>(
            SESSIONS_GIVE_BACK_ID,
            SESSIONS_GIVE_BACK_DESC,
        ),
        spec::<steps::StepsReadInput, steps::StepsReadOutput>(STEPS_READ_ID, STEPS_READ_DESC),
        spec::<attach::AttachInput, attach::AttachOutput>(SESSIONS_ATTACH_ID, SESSIONS_ATTACH_DESC),
        spec::<attach::TabsListInput, attach::TabsListOutput>(TABS_LIST_ID, TABS_LIST_DESC),
        spec::<doctor::DoctorInput, doctor::DoctorOutput>(DOCTOR_ID, DOCTOR_DESC),
        spec::<chromium::ChromiumStatusInput, chromium::ChromiumStatusOutput>(
            CHROMIUM_STATUS_ID,
            CHROMIUM_STATUS_DESC,
        ),
        spec::<chromium::ChromiumInstallInput, chromium::ChromiumInstallOutput>(
            CHROMIUM_INSTALL_ID,
            CHROMIUM_INSTALL_DESC,
        ),
        spec::<obscura::ObscuraInstallInput, obscura::ObscuraInstallOutput>(
            OBSCURA_INSTALL_ID,
            OBSCURA_INSTALL_DESC,
        ),
        spec::<navigate::NavigateInput, Told<navigate::NavigateOutput>>(NAVIGATE_ID, NAVIGATE_DESC),
        spec::<snapshot::SnapshotInput, Told<snapshot::SnapshotOutput>>(SNAPSHOT_ID, SNAPSHOT_DESC),
        spec::<elements::ElementsInput, Told<elements::ElementsOutput>>(ELEMENTS_ID, ELEMENTS_DESC),
        spec::<screenshot::ScreenshotInput, Told<screenshot::ScreenshotOutput>>(
            SCREENSHOT_ID,
            SCREENSHOT_DESC,
        ),
        spec::<act::ActInput, Told<act::ActOutput>>(ACT_ID, ACT_DESC),
        spec::<run::RunInput, Told<run::RunOutput>>(RUN_ID, RUN_DESC),
        spec::<evaluate::EvaluateInput, Told<evaluate::EvaluateOutput>>(EVALUATE_ID, EVALUATE_DESC),
        spec::<execute::ExecuteInput, Told<execute::ExecuteOutput>>(EXECUTE_ID, EXECUTE_DESC),
        spec::<handoff::HandoffInput, handoff::HandoffOutput>(HANDOFF_ID, HANDOFF_DESC),
        spec::<handoff::HandoffConfirmInput, handoff::HandoffConfirmOutput>(
            HANDOFF_CONFIRM_ID,
            HANDOFF_CONFIRM_DESC,
        ),
        spec::<console::ConsoleReadInput, Told<console::ConsoleReadOutput>>(
            CONSOLE_READ_ID,
            CONSOLE_READ_DESC,
        ),
        spec::<network::NetworkReadInput, Told<network::NetworkReadOutput>>(
            NETWORK_READ_ID,
            NETWORK_READ_DESC,
        ),
        spec::<history::HistoryInput, Told<history::HistoryOutput>>(HISTORY_ID, HISTORY_DESC),
        spec::<dom::DomReadInput, Told<dom::DomReadOutput>>(DOM_READ_ID, DOM_READ_DESC),
        spec::<styles::StylesReadInput, Told<styles::StylesReadOutput>>(
            STYLES_READ_ID,
            STYLES_READ_DESC,
        ),
        spec::<styles::StylesWriteInput, Told<styles::StylesWriteOutput>>(
            STYLES_WRITE_ID,
            STYLES_WRITE_DESC,
        ),
        spec::<frame::ScreencastStartInput, pick::AckOutput>(
            SCREENCAST_START_ID,
            SCREENCAST_START_DESC,
        ),
        spec::<frame::ScreencastStopInput, pick::AckOutput>(
            SCREENCAST_STOP_ID,
            SCREENCAST_STOP_DESC,
        ),
        spec::<frame::FrameInput, frame::FrameOutput>(FRAME_ID, FRAME_DESC),
        spec::<stream::StreamStartInput, stream::StreamStartOutput>(
            STREAM_START_ID,
            STREAM_START_DESC,
        ),
        spec::<stream::StreamAnswerInput, pick::AckOutput>(STREAM_ANSWER_ID, STREAM_ANSWER_DESC),
        spec::<stream::StreamRenewInput, stream::StreamRenewOutput>(
            STREAM_RENEW_ID,
            STREAM_RENEW_DESC,
        ),
        spec::<stream::StreamStopInput, pick::AckOutput>(STREAM_STOP_ID, STREAM_STOP_DESC),
        spec::<field::FieldGetInput, crate::field::FieldEvent>(FIELD_GET_ID, FIELD_GET_DESC),
        spec::<field::FieldEditInput, Told<crate::field::FieldEvent>>(
            FIELD_EDIT_ID,
            FIELD_EDIT_DESC,
        ),
        spec::<field::FieldStepInput, Told<crate::field::FieldEvent>>(
            FIELD_STEP_ID,
            FIELD_STEP_DESC,
        ),
        spec::<ask::AskGetInput, Told<crate::field::ask::AskEvent>>(ASK_GET_ID, ASK_GET_DESC),
        spec::<ask::AskAnswerInput, Told<ask::AskAnswerOutput>>(ASK_ANSWER_ID, ASK_ANSWER_DESC),
        spec::<ask::AskFileInput, Told<ask::AskAnswerOutput>>(ASK_FILE_ID, ASK_FILE_DESC),
        spec::<recording::RecordingStartInput, recording::RecordingStartOutput>(
            recording::RECORDING_START_ID,
            recording::RECORDING_START_DESC,
        ),
        spec::<recording::RecordingStopInput, recording::RecordingStopOutput>(
            recording::RECORDING_STOP_ID,
            recording::RECORDING_STOP_DESC,
        ),
        spec::<recording::RecordingListInput, recording::RecordingListOutput>(
            recording::RECORDING_LIST_ID,
            recording::RECORDING_LIST_DESC,
        ),
        spec::<recording::RecordingGetInput, recording::RecordingGetOutput>(
            recording::RECORDING_GET_ID,
            recording::RECORDING_GET_DESC,
        ),
        spec::<recording::RecordingReadInput, recording::RecordingReadOutput>(
            recording::RECORDING_READ_ID,
            recording::RECORDING_READ_DESC,
        ),
        spec::<recording::RecordingDeleteInput, recording::RecordingDeleteOutput>(
            recording::RECORDING_DELETE_ID,
            recording::RECORDING_DELETE_DESC,
        ),
        spec::<recording::RecordingKeepInput, recording::RecordingKeepOutput>(
            recording::RECORDING_KEEP_ID,
            recording::RECORDING_KEEP_DESC,
        ),
        spec::<wrong::WrongReadInput, wrong::WrongReadOutput>(
            wrong::WRONG_READ_ID,
            wrong::WRONG_READ_DESC,
        ),
        spec::<wrong::WrongDetailInput, crate::wrong::Detail>(
            wrong::WRONG_DETAIL_ID,
            wrong::WRONG_DETAIL_DESC,
        ),
        spec::<hint::PickHintInput, hint::PickHintOutput>(PICK_HINT_ID, PICK_HINT_DESC),
        spec::<pick::PickStartInput, pick::AckOutput>(PICK_START_ID, PICK_START_DESC),
        spec::<pick::PickResolveInput, pick::AckOutput>(PICK_RESOLVE_ID, PICK_RESOLVE_DESC),
        spec::<pick::PickStopInput, pick::AckOutput>(PICK_STOP_ID, PICK_STOP_DESC),
        spec::<find_in_page::FindInput, Told<find_in_page::FindOutput>>(
            FIND_IN_PAGE_ID,
            FIND_IN_PAGE_DESC,
        ),
        spec::<zoom::ZoomInput, Told<zoom::ZoomOutput>>(ZOOM_ID, ZOOM_DESC),
        spec::<pdf::PdfInput, Told<pdf::PdfOutput>>(PDF_ID, PDF_DESC),
        spec::<render_pdf_page::RenderPdfPageInput, render_pdf_page::RenderPdfPageOutput>(
            RENDER_PDF_PAGE_ID,
            RENDER_PDF_PAGE_DESC,
        ),
        spec::<render_html::RenderHtmlInput, render_html::RenderHtmlOutput>(
            RENDER_HTML_ID,
            RENDER_HTML_DESC,
        ),
        spec::<history_list::HistoryListInput, history_list::HistoryListOutput>(
            HISTORY_LIST_ID,
            HISTORY_LIST_DESC,
        ),
        spec::<clear_data::ClearDataInput, Told<clear_data::ClearDataOutput>>(
            CLEAR_DATA_ID,
            CLEAR_DATA_DESC,
        ),
        spec::<clear_data::ClearBrowserDataInput, Told<clear_data::ClearBrowserDataOutput>>(
            CLEAR_BROWSER_DATA_ID,
            CLEAR_BROWSER_DATA_DESC,
        ),
        spec::<downloads::DownloadsListInput, downloads::DownloadsListOutput>(
            DOWNLOADS_LIST_ID,
            DOWNLOADS_LIST_DESC,
        ),
        spec::<downloads::DownloadInput, downloads::DownloadOutput>(DOWNLOAD_ID, DOWNLOAD_DESC),
        spec::<downloads::DownloadRemoveInput, Told<downloads::DownloadRemoveOutput>>(
            DOWNLOAD_REMOVE_ID,
            DOWNLOAD_REMOVE_DESC,
        ),
        spec::<upload::UploadInput, Told<upload::UploadOutput>>(UPLOAD_ID, UPLOAD_DESC),
        spec::<resize::ResizeInput, Told<resize::ResizeOutput>>(RESIZE_ID, RESIZE_DESC),
        spec::<cookies::CookiesListInput, Told<cookies::CookiesListOutput>>(
            COOKIES_LIST_ID,
            COOKIES_LIST_DESC,
        ),
        spec::<cookies::CookiesSetInput, Told<cookies::CookiesSetOutput>>(
            COOKIES_SET_ID,
            COOKIES_SET_DESC,
        ),
        spec::<cookies::CookiesClearInput, Told<cookies::CookiesClearOutput>>(
            COOKIES_CLEAR_ID,
            COOKIES_CLEAR_DESC,
        ),
    ]
    .into_iter()
    .chain(profiles::catalog())
    .collect()
}

pub fn register_all(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    register_sessions_start(iii, sessions);
    register_sessions_list(iii, sessions);
    register_sessions_stop(iii, sessions);
    register_sessions_take(iii, sessions);
    register_steps_read(iii, sessions);
    register_sessions_attach(iii, sessions);
    register_tabs_list(iii, sessions);
    register_doctor(iii, sessions);
    register_chromium_status(iii, sessions);
    register_chromium_install(iii, sessions);
    register_obscura_install(iii);
    register_navigate(iii, sessions);
    register_snapshot(iii, sessions);
    register_elements(iii, sessions);
    register_screenshot(iii, sessions);
    register_act(iii, sessions);
    register_run(iii, sessions);
    register_evaluate(iii, sessions);
    register_execute(iii, sessions);
    register_handoff(iii, sessions);
    register_handoff_confirm(iii, sessions);
    sessions.register_turn_over();
    register_console_read(iii, sessions);
    register_network_read(iii, sessions);
    register_history(iii, sessions);
    register_dom_read(iii, sessions);
    register_styles_read(iii, sessions);
    register_styles_write(iii, sessions);
    register_screencast_start(iii, sessions);
    register_screencast_stop(iii, sessions);
    register_frame(iii, sessions);
    register_stream(iii, sessions);
    register_field(iii, sessions);
    register_ask(iii, sessions);
    recording::register(iii, sessions);
    wrong::register(iii, sessions);
    register_pick_hint(iii, sessions);
    register_pick_start(iii, sessions);
    register_pick_resolve(iii, sessions);
    register_pick_stop(iii, sessions);
    register_find_in_page(iii, sessions);
    register_zoom(iii, sessions);
    register_pdf(iii, sessions);
    register_render_pdf_page(iii, sessions);
    register_render_html(iii, sessions);
    register_history_list(iii, sessions);
    register_clear_data(iii, sessions);
    register_clear_browser_data(iii, sessions);
    register_downloads_list(iii, sessions);
    register_download(iii, sessions);
    register_download_remove(iii, sessions);
    register_upload(iii, sessions);
    register_resize(iii, sessions);
    register_cookies_list(iii, sessions);
    register_cookies_set(iii, sessions);
    register_cookies_clear(iii, sessions);
    profiles::register(iii, sessions);
    tracing::info!("all functions registered");
}

fn handler_err(msg: impl Into<String>) -> Error {
    Error::Handler(msg.into())
}

/// The other way round.
fn words_of(error: Error) -> String {
    match error {
        Error::Handler(words) => words,
        other => other.to_string(),
    }
}

/// Download guids are used as file names under the session's download dir;
/// reject anything that could escape it before it reaches the filesystem.
fn ensure_safe_guid(guid: &str) -> Result<(), Error> {
    if guid.contains(['/', '\\']) || guid.contains("..") {
        return Err(handler_err("download guids never contain path parts"));
    }
    Ok(())
}

/// `scheme://host[:port]` of a url, for the storage origin. None for
/// about:blank and other origin-less pages.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        None
    } else {
        Some(format!("{scheme}://{host}"))
    }
}

/// Refuse a tab whose profile is closed to agents to them, and to whoever calls
/// for others. A person's call, and one for a tab nobody knows, goes on.
async fn guard_closed(sessions: &Sessions, by: &Asking, id: &str) -> Result<(), Error> {
    let closed = sessions.unseen_tab(id);
    if closed && by.is_for_others(&sessions.iii).await {
        return Err(handler_err(format!(
            "session '{id}' is in a browser profile that agents may not use; open a tab with \
             browser::sessions::start"
        )));
    }
    Ok(())
}

/// The tab's live session, waking it if it sleeps: any call is a selection.
async fn get_session(sessions: &Arc<Sessions>, id: &str) -> Result<ActiveSession, Error> {
    let by = Asking::now();
    guard_closed(sessions, &by, id).await?;
    let session = sessions.begin_call(id).await.map_err(handler_err)?;
    guard_closed(sessions, &by, id).await?;
    turn::may_still_act().await?;
    Ok(session)
}

/// The same for a viewer, who does not wait for the page to load, and for what
/// brings another page.
async fn get_session_to_watch(sessions: &Arc<Sessions>, id: &str) -> Result<ActiveSession, Error> {
    let by = Asking::now();
    guard_closed(sessions, &by, id).await?;
    let session = sessions.activate_to_watch(id).await.map_err(handler_err)?;
    guard_closed(sessions, &by, id).await?;
    turn::may_still_act().await?;
    Ok(session)
}

/// The tab record, live or asleep.
async fn get_tab(sessions: &Sessions, id: &str) -> Result<Arc<Tab>, Error> {
    guard_closed(sessions, &Asking::now(), id).await?;
    sessions.tab(id).ok_or_else(|| no_tab(id))
}

fn no_tab(id: &str) -> Error {
    handler_err(format!(
        "unknown session '{id}'; list tabs with browser::sessions::list"
    ))
}

/// The live session for a read that must not wake a sleeping tab: `None`
/// while the tab sleeps, an error for an unknown id.
async fn live_session(sessions: &Sessions, id: &str) -> Result<Option<Arc<Session>>, Error> {
    get_tab(sessions, id).await?;
    Ok(sessions.get(id))
}

/// Read-only guard shared by every interaction function. Inspection and
/// navigation stay available on a read-only session; anything that dispatches
/// input or runs script is rejected here.
fn ensure_writable(session: &Session, what: &str) -> Result<(), Error> {
    if session.read_only {
        return Err(handler_err(format!(
            "session '{}' is read-only: {what} is rejected. Navigation, snapshot, dom/styles \
             reads, console/network reads, and screenshots still work; start a writable session \
             with browser::sessions::start.",
            session.id
        )));
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum OriginPermission {
    Access,
    Downloads,
    Uploads,
    Scripting,
}

impl OriginPermission {
    fn key(self) -> &'static str {
        match self {
            Self::Access => "access",
            Self::Downloads => "downloads",
            Self::Uploads => "uploads",
            Self::Scripting => "scripting",
        }
    }

    fn allowed(self, config: &WorkerConfig, url: &str) -> bool {
        let policy = origin_policy_for(config, url);
        match self {
            Self::Access => policy.access,
            Self::Downloads => policy.downloads,
            Self::Uploads => policy.uploads,
            Self::Scripting => policy.scripting,
        }
    }
}

pub(crate) fn check_origin_permission(
    config: &WorkerConfig,
    url: &str,
    permission: OriginPermission,
) -> Result<(), String> {
    if permission.allowed(config, url) {
        return Ok(());
    }
    Err(format!(
        "origin '{}' is denied by {} ({})",
        origin_label(url),
        origin_policy_config_key_for(config, url),
        permission.key()
    ))
}

fn ensure_origin_permission(
    config: &WorkerConfig,
    url: &str,
    permission: OriginPermission,
) -> Result<(), Error> {
    check_origin_permission(config, url, permission).map_err(handler_err)
}

fn register_steps_read(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        STEPS_READ_ID,
        RegisterFunction::new_async(move |req: steps::StepsReadInput| {
            let sx = sx.clone();
            async move {
                let tab = get_tab(&sx, &req.session_id).await?;
                let steps = tab.all_steps();
                guard_closed(&sx, &Asking::now(), &tab.id).await?;
                Ok::<_, Error>(steps::StepsReadOutput { steps })
            }
        })
        .description(STEPS_READ_DESC),
    );
}

fn register_sessions_start(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SESSIONS_START_ID,
        RegisterFunction::new_async(move |call: turn::Call<sessions::StartInput>| {
            let sx = sx.clone();
            async move {
                let by = Asking::now();
                let caller = call.caller(|req| req.conversation_id.as_deref());
                let (_, req) = call.open();
                sx.names().said(&caller);
                let incognito = req.incognito.unwrap_or(false);
                let proxy = {
                    let config = sx.config.load();
                    if let Some(url) = &req.url {
                        sessions::check_scheme(&config, url).map_err(handler_err)?;
                        ensure_origin_permission(&config, url, OriginPermission::Access)?;
                    }
                    sessions::check_proxy(
                        &config,
                        incognito,
                        req.proxy.as_deref(),
                        req.proxy_bypass.as_deref(),
                    )
                    .map_err(handler_err)?
                };
                let profile =
                    profiles::to_open(&sx, &by, req.profile.as_deref(), incognito).await?;
                if let Some(url) = &req.url {
                    let opens_in = profile.as_deref().unwrap_or(crate::profiles::DEFAULT_ID);
                    sx.refuse_own_file(url, (!incognito).then_some(opens_in))
                        .and_then(|()| sx.refuse_control_page(url))
                        .map_err(handler_err)?;
                }
                let (session, error, timed_out) = sx
                    .open(OpenRequest {
                        url: req.url,
                        headful: req.headful,
                        read_only: req.read_only.unwrap_or(false),
                        incognito,
                        profile,
                        ttl_ms: req.ttl_ms,
                        proxy,
                        conversation_id: caller.conversation,
                        by_agent: !caller.person,
                    })
                    .await
                    .map_err(handler_err)?;
                guard_closed(&sx, &by, &session.id).await?;
                let url = session
                    .page
                    .url()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "about:blank".to_string());
                guard_closed(&sx, &by, &session.id).await?;
                sx.emitter
                    .emit(
                        EventKind::SessionStarted,
                        &session.id,
                        &SessionStartedEvent {
                            session_id: session.id.clone(),
                            url: url.clone(),
                            headless: session.headless,
                            preview: req.preview.unwrap_or(true),
                            opener: None,
                            by: None,
                            conversation_id: session.tab.conversation_id.clone(),
                            timestamp: now_ms(),
                        },
                    )
                    .await;
                guard_closed(&sx, &by, &session.id).await?;
                Ok::<_, Error>(sessions::StartOutput {
                    session_id: session.id.clone(),
                    url,
                    headless: session.headless,
                    read_only: session.read_only,
                    incognito: session.incognito,
                    profile: sx.profile_of(&session.tab),
                    timed_out,
                    error,
                })
            }
        })
        .description(SESSIONS_START_DESC),
    );
}

fn register_sessions_list(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SESSIONS_LIST_ID,
        RegisterFunction::new_async(move |_req: sessions::ListInput| {
            let sx = sx.clone();
            async move {
                // A live tab's url + title are two independent CDP
                // round-trips, and tabs are independent of each other: join
                // both axes so the whole list costs one round-trip time
                // instead of 2N. A sleeping tab answers from its record. The
                // fresh title is written back so the record (and the tab
                // strip after the tab sleeps) keeps what the page last said.
                let by = Asking::now();
                let headless_default = sx.config.load().headless;
                let sx = &sx;
                let mut tabs = sx.list_tabs();
                let for_others = by.is_for_others(&sx.iii).await;
                if for_others {
                    tabs.retain(|tab| sx.open_to_agents(tab));
                }
                let mut out = futures::future::join_all(tabs.into_iter().map(|tab| {
                    let live = sx.get(&tab.id);
                    async move {
                        let (headless, console_entries, wrong) = match &live {
                            Some(session) => {
                                // Chromium holds Runtime.evaluate while a
                                // navigation is pending: a tab still loading
                                // keeps its recorded title instead of
                                // holding up the whole list.
                                let (url, title) = futures::join!(
                                    session.page.url(),
                                    timeout(Duration::from_secs(2), session.page.get_title())
                                );
                                let url = url.ok().flatten().unwrap_or_default();
                                let title = title.ok().and_then(|t| t.ok()).flatten();
                                if !tab.attached || !url.is_empty() {
                                    tab.set_location(&url, title.as_deref());
                                }
                                let entries = session
                                    .console
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .len() as u64;
                                (session.headless, entries, session.wrong.count())
                            }
                            None => (headless_default, 0, 0),
                        };
                        let title = tab.title();
                        let favicon = tab.favicon();
                        sessions::SessionInfo {
                            session_id: tab.id.clone(),
                            url: tab.url(),
                            title: (!title.is_empty()).then_some(title),
                            favicon: (!favicon.is_empty()).then_some(favicon),
                            headless,
                            read_only: tab.read_only,
                            incognito: tab.incognito,
                            profile: sx.profile_of(&tab),
                            asleep_because: tab.asleep_because(),
                            active: live.is_some(),
                            opener: tab
                                .window
                                .as_ref()
                                .map(|window| window.opener.clone())
                                .filter(|opener| sx.tab(opener).is_some()),
                            ttl_ms: tab.ttl_ms,
                            created_ms: tab.created_ms,
                            last_used_ms: tab.last_used_ms(),
                            console_entries,
                            wrong,
                            handoffs: Vec::new(),
                            conversation_id: tab.conversation_id.clone(),
                            conversation: None,
                            holder: None,
                            asks: 0,
                        }
                    }
                }))
                .await;
                let visible = |id: &str| !for_others || !sx.unseen_tab(id);
                let tabs = sx
                    .list_tabs()
                    .into_iter()
                    .filter(|tab| visible(&tab.id))
                    .collect::<Vec<_>>();
                sx.name_conversations(&tabs).await;
                if for_others {
                    out.retain(|row| !sx.unseen_tab(&row.session_id));
                }
                // Read last: a slow tab holds the answer up, and what waits
                // for a human must be as of the answer.
                for tab in &mut out {
                    tab.handoffs = sx.waiting_handoffs(&tab.session_id);
                    let id = tab.conversation_id.as_deref();
                    tab.conversation = id.map(|id| sx.names().of(id));
                    tab.holder = sx.holder(&tab.session_id);
                    tab.asks = sx.asks(&tab.session_id);
                }
                Ok::<_, Error>(sessions::ListOutput { sessions: out })
            }
        })
        .description(SESSIONS_LIST_DESC),
    );
}

fn register_sessions_stop(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SESSIONS_STOP_ID,
        on_page(sessions, ACTS, move |req: sessions::StopInput| {
            let sx = sx.clone();
            async move {
                guard_closed(&sx, &Asking::now(), &req.session_id).await?;
                let was_running = sx.stop(&req.session_id, "stopped").await;
                Ok::<_, Error>(sessions::StopOutput {
                    ok: true,
                    was_running,
                })
            }
        })
        .description(SESSIONS_STOP_DESC),
    );
}

/// A person takes a page from the agents, or gives it back.
fn register_sessions_take(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let only_persons = |by_person: bool| match by_person {
        true => Ok(()),
        false => Err(handler_err(words::ONLY_FOR_PERSONS)),
    };
    let sx = sessions.clone();
    iii.register_function(
        SESSIONS_TAKE_ID,
        RegisterFunction::new_async(move |call: turn::Call<sessions::TakeInput>| {
            let sx = sx.clone();
            async move {
                let (by_person, req) = call.open();
                let tab = get_tab(&sx, &req.session_id).await?;
                only_persons(by_person)?;
                let viewer_id = stream::viewer_id(&req.viewer_id).map_err(handler_err)?;
                if !sx.take(&tab, &viewer_id) {
                    return Err(no_tab(&tab.id));
                }
                let holder = sx.holder(&tab.id);
                Ok::<_, Error>(sessions::TakeOutput { ok: true, holder })
            }
        })
        .description(SESSIONS_TAKE_DESC)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        SESSIONS_GIVE_BACK_ID,
        RegisterFunction::new_async(move |call: turn::Call<sessions::GiveBackInput>| {
            let sx = sx.clone();
            async move {
                let (by_person, req) = call.open();
                let tab = get_tab(&sx, &req.session_id).await?;
                only_persons(by_person)?;
                sx.give_back(&tab.id);
                let holder = sx.holder(&tab.id);
                Ok::<_, Error>(sessions::TakeOutput { ok: true, holder })
            }
        })
        .description(SESSIONS_GIVE_BACK_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_sessions_attach(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SESSIONS_ATTACH_ID,
        RegisterFunction::new_async(move |req: attach::AttachInput| {
            let sx = sx.clone();
            async move {
                let cfg = sx.config.load_full();
                if !cfg.allow_attach {
                    return Err(handler_err(
                        "attach mode is disabled; set `allow_attach: true` in the browser worker \
                         config to connect to a running browser. It reaches the real profile with \
                         its logins, so it is opt-in.",
                    ));
                }
                if req.profile.is_some() {
                    return Err(handler_err(
                        "an attached browser has its own sign-ins and no browser profile of this \
                         worker; leave out `profile`, or open a tab with browser::sessions::start",
                    ));
                }
                if let Some(url) = &req.url {
                    sessions::check_scheme(&cfg, url).map_err(handler_err)?;
                    sx.refuse_own_file(url, None)
                        .and_then(|()| sx.refuse_control_page(url))
                        .map_err(handler_err)?;
                }
                let caller = Caller::of_call(false, req.conversation_id.as_deref());
                sx.names().said(&caller);
                let session = sx
                    .attach(
                        req.cdp_url,
                        req.url,
                        req.adopt_url_substring,
                        req.read_only.unwrap_or(false),
                        caller.conversation,
                    )
                    .await
                    .map_err(handler_err)?;
                let adopted = matches!(
                    session.kind,
                    crate::session::SessionKind::Attached { owns_page: false }
                );
                let url = session
                    .page
                    .url()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "about:blank".to_string());
                sx.emitter
                    .emit(
                        EventKind::SessionStarted,
                        &session.id,
                        &SessionStartedEvent {
                            session_id: session.id.clone(),
                            url: url.clone(),
                            headless: session.headless,
                            preview: true,
                            opener: None,
                            by: None,
                            conversation_id: session.tab.conversation_id.clone(),
                            timestamp: now_ms(),
                        },
                    )
                    .await;
                Ok::<_, Error>(attach::AttachOutput {
                    session_id: session.id.clone(),
                    url,
                    read_only: session.read_only,
                    adopted,
                })
            }
        })
        .description(SESSIONS_ATTACH_DESC),
    );
}

fn register_tabs_list(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        TABS_LIST_ID,
        RegisterFunction::new_async(move |req: attach::TabsListInput| {
            let sx = sx.clone();
            async move {
                if !sx.config.load().allow_attach {
                    return Err(handler_err(
                        "attach mode is disabled; set `allow_attach: true` in the browser worker \
                         config to inspect a running browser's tabs.",
                    ));
                }
                let tabs = sx.remote_tabs(&req.cdp_url).await.map_err(handler_err)?;
                Ok::<_, Error>(attach::TabsListOutput { tabs })
            }
        })
        .description(TABS_LIST_DESC),
    );
}

/// The page's title. A page that asks something once it is loaded (`from`:
/// since then) says none until it is answered.
async fn title_of(session: &Session, from: tokio::time::Instant) -> Option<String> {
    tokio::select! {
        title = session.page.get_title() => title.ok().flatten(),
        () = session.asks().until_page_waits(from) => None,
    }
}

fn register_navigate(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        NAVIGATE_ID,
        on_page(sessions, GOES, move |req: navigate::NavigateInput| {
            let sx = sx.clone();
            async move {
                let cfg = sx.config.load_full();
                sessions::check_scheme(&cfg, &req.url).map_err(handler_err)?;
                ensure_origin_permission(&cfg, &req.url, OriginPermission::Access)?;
                let tab = get_tab(&sx, &req.session_id).await?;
                sx.refuse_own_file_in(&tab, &req.url)
                    .and_then(|()| sx.refuse_control_page(&req.url))
                    .map_err(handler_err)?;
                let session = get_session_to_watch(&sx, &req.session_id).await?;
                session.touch();
                let wait = Duration::from_millis(cfg.clamp_timeout(req.timeout_ms));
                let _navigation = session.navigation_lock.lock().await;
                turn::may_still_act().await?;
                turn::begins(Doing::Navigate(req.url.clone()));
                session.clear_navigation_error();

                let allow_http = cfg.allowed_schemes.iter().any(|s| s == "http");
                let from = tokio::time::Instant::now();
                let navigation = tokio::select! {
                    navigation = session.navigate_like_a_browser(&req.url, allow_http, wait) => navigation,
                    // Asked whether to leave the page of now, or by the next
                    // one: it goes on once a person answered.
                    () = session.asks().until_page_waits(from) => {
                        guard_closed(&sx, &Asking::now(), &session.id).await?;
                        return Ok(navigate::NavigateOutput {
                            ok: true,
                            url: session.tab.url(),
                            title: None,
                            timed_out: false,
                            error: None,
                            download: None,
                            asked: session.asks().asked(),
                        });
                    }
                };
                if let Some(policy_error) = session.take_navigation_error() {
                    return Err(handler_err(policy_error));
                }
                let outcome = navigation.map_err(handler_err)?;
                let (error, timed_out) = (outcome.error, outcome.timed_out);

                // A url that was a file left the tab on its page: nothing to
                // commit, and no title to read (the page is reloading, see
                // `release_after_download`).
                let downloaded = outcome.download.is_some();
                // Chromium leaves Runtime.evaluate unanswered while the
                // navigation is still pending: a timed-out load has no title.
                let title = if timed_out || downloaded {
                    None
                } else {
                    title_of(&session, from).await
                };
                // After the title: a page busy past its load answers it only
                // once done, and may have left (pushState) by then.
                let url = session.page.url().await.ok().flatten().unwrap_or(req.url);
                if !downloaded {
                    session.tab.commit_location(&url, title.as_deref());
                    if session.tab.persists() {
                        sx.persist();
                    }
                }
                session.touch();
                guard_closed(&sx, &Asking::now(), &session.id).await?;
                Ok::<_, Error>(navigate::NavigateOutput {
                    ok: error.is_none(),
                    url,
                    title,
                    timed_out,
                    error,
                    download: outcome.download,
                    asked: session.asks().asked(),
                })
            }
        })
        .description(NAVIGATE_DESC),
    );
}

fn register_snapshot(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SNAPSHOT_ID,
        on_page(sessions, LOOKS, move |req: snapshot::SnapshotInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                let cfg = sx.config.load_full();

                let _ = session.page.execute(cdp_ax::EnableParams::default()).await;
                let tree = session
                    .page
                    .execute(cdp_ax::GetFullAxTreeParams::default())
                    .await
                    .map_err(|e| handler_err(format!("accessibility tree failed: {e}")))?;

                let result = crate::snapshot::serialize(
                    &tree.nodes,
                    cfg.max_snapshot_nodes as usize,
                    &session.tab.ref_counter,
                );
                session.append_refs(result.refs);
                session.knows(result.elements);

                // Swap in this snapshot's keys as the next diff baseline,
                // taking the previous baseline out in the same lock.
                let previous_keys = {
                    let mut baseline = session
                        .snapshot_keys
                        .lock()
                        .unwrap_or_else(|p| p.into_inner());
                    baseline.replace(result.keys.clone())
                };

                let diff = match (req.diff.unwrap_or(false), previous_keys) {
                    (true, Some(previous)) => {
                        let d = crate::snapshot::diff_keys(&previous, &result.keys);
                        Some(snapshot::SnapshotDiff {
                            added: d
                                .added
                                .iter()
                                .filter_map(|&i| result.lines.get(i).cloned())
                                .collect(),
                            removed: d.removed,
                            unchanged: d.unchanged,
                        })
                    }
                    _ => None,
                };

                let url = session.page.url().await.ok().flatten().unwrap_or_default();
                let title = session.page.get_title().await.ok().flatten();
                Ok::<_, Error>(snapshot::SnapshotOutput {
                    url,
                    title,
                    tree: if diff.is_some() {
                        String::new()
                    } else {
                        result.tree
                    },
                    truncated: result.truncated,
                    generation: session.generation(),
                    diff,
                })
            }
        })
        .description(SNAPSHOT_DESC)
        .observable(false),
    );
}

fn register_elements(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        ELEMENTS_ID,
        on_page(sessions, LOOKS, move |req: elements::ElementsInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                observe(&session).await
            }
        })
        .description(ELEMENTS_DESC)
        .observable(false),
    );
}

fn register_screenshot(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SCREENSHOT_ID,
        on_page(sessions, LOOKS, move |req: screenshot::ScreenshotInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                let cfg = sx.config.load_full();

                // Lightpanda has no rasterizer and refuses jpeg outright;
                // its text-only png is the picture there is.
                let png = matches!(
                    req.format.as_deref().map(str::trim),
                    Some("png") | Some("PNG")
                ) || session.engine() == crate::config::BrowserEngine::Lightpanda;
                let mut params =
                    ScreenshotParams::builder().full_page(req.full_page.unwrap_or(false));
                params = if png {
                    params.format(CaptureScreenshotFormat::Png)
                } else {
                    params
                        .format(CaptureScreenshotFormat::Jpeg)
                        .quality(cfg.screenshot_quality as i64)
                };
                let params = params.build();
                let full_page = req.full_page.unwrap_or(false);
                let emulation = session.emulation.lock().await;
                let engine = session.engine();
                let density = (!full_page).then(|| session.asked_ratio());
                let posing = session.pose(density).await;
                let shot = if full_page && engine == crate::config::BrowserEngine::Obscura {
                    clipped_full_page(&session.page, png, cfg.screenshot_quality).await
                } else if session.one_ratio().is_some() {
                    screenshot_scaled_back(&session, full_page, png, cfg.screenshot_quality).await
                } else {
                    session
                        .page
                        .screenshot(params)
                        .await
                        .map_err(|e| e.to_string())
                };
                // Chromium's full-page capture sizes the page to its content
                // and then clears every device-metrics override: put back the
                // tab's own (a phone stays a phone, a pane-fitted tab keeps
                // its size).
                if full_page && engine == crate::config::BrowserEngine::Chromium {
                    let _ = session.page.execute(session.device_metrics()).await;
                }
                drop(posing);
                drop(emulation);
                let bytes = shot.map_err(|e| handler_err(format!("screenshot failed: {e}")))?;

                let url = session.page.url().await.ok().flatten().unwrap_or_default();
                let size = bytes.len();
                Ok::<_, Error>(screenshot::ScreenshotOutput {
                    content: vec![
                        screenshot::ContentBlock {
                            r#type: "image".to_string(),
                            mime: Some(if png { "image/png" } else { "image/jpeg" }.to_string()),
                            data: Some(STANDARD.encode(&bytes)),
                            text: None,
                        },
                        screenshot::ContentBlock {
                            r#type: "text".to_string(),
                            mime: None,
                            data: None,
                            text: Some(format!("Screenshot of {url} ({size} bytes)")),
                        },
                    ],
                    details: screenshot::ScreenshotDetails {
                        session_id: session.id.clone(),
                        url,
                        width: session.viewport().0,
                        height: session.viewport().1,
                    },
                })
            }
        })
        .description(SCREENSHOT_DESC)
        .metadata(json!({ "display": true })),
    );
}

/// Unique Runtime object group per ref-addressed call, released when the call
/// ends so page handles never pile up.
fn object_group() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    format!(
        "iii-ref-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

async fn release_group(session: &Session, group: &str) {
    let _ = session
        .page
        .execute(cdp_rt::ReleaseObjectGroupParams::new(group))
        .await;
}

/// Page-side handle for a ref, in `group`. `n` refs resolve through the
/// page's element registry (`browser::elements`); the rest through their
/// backend node id.
async fn ref_object(
    session: &Session,
    r: &str,
    group: &str,
) -> Result<cdp_rt::RemoteObjectId, Error> {
    if let Some(id) = elements::registry_id(r) {
        let params = cdp_rt::EvaluateParams::builder()
            .expression(format!("window.__iiiElements?.nodes.get({id}) ?? null"))
            .object_group(group)
            .return_by_value(false)
            .build()
            .map_err(handler_err)?;
        let found = session
            .page
            .execute(params)
            .await
            .map_err(|e| handler_err(format!("ref lookup failed: {e}")))?;
        return found
            .result
            .result
            .object_id
            .clone()
            .ok_or_else(|| session.unknown_ref(r));
    }
    let backend_id = session.resolve_ref_or_err(r)?;
    let resolved = session
        .page
        .execute(
            cdp_dom::ResolveNodeParams::builder()
                .backend_node_id(cdp_dom::BackendNodeId::new(backend_id))
                .object_group(group)
                .build(),
        )
        .await
        .map_err(|e| handler_err(format!("node resolve failed: {e}")))?;
    resolved
        .object
        .object_id
        .clone()
        .ok_or_else(|| handler_err("element has no JS object"))
}

/// Backend node id for any ref; `n` refs go through the page registry.
async fn ref_backend_id(session: &Session, r: &str) -> Result<i64, Error> {
    if elements::registry_id(r).is_none() {
        return session.resolve_ref_or_err(r);
    }
    let group = object_group();
    let described = async {
        let object = ref_object(session, r, &group).await?;
        let node = node_of_object(session, object).await?;
        Ok::<_, Error>(*node.inner())
    }
    .await;
    release_group(session, &group).await;
    described
}

async fn node_of_object(
    session: &Session,
    object: cdp_rt::RemoteObjectId,
) -> Result<cdp_dom::BackendNodeId, Error> {
    let node = session
        .page
        .execute(
            cdp_dom::DescribeNodeParams::builder()
                .object_id(object)
                .build(),
        )
        .await
        .map_err(|e| handler_err(format!("describe node failed: {e}")))?;
    Ok(node.node.backend_node_id)
}

/// Run `elements::GUARD_FN` on the element; `{error}` becomes a refusal.
async fn guard(
    session: &Session,
    object: &cdp_rt::RemoteObjectId,
    r: &str,
    kind: &str,
    option: Option<&str>,
) -> Result<serde_json::Value, Error> {
    let call = cdp_rt::CallFunctionOnParams::builder()
        .function_declaration(elements::GUARD_FN)
        .object_id(object.clone())
        .argument(cdp_rt::CallArgument {
            value: Some(json!(kind)),
            unserializable_value: None,
            object_id: None,
        })
        .argument(cdp_rt::CallArgument {
            value: Some(json!(option)),
            unserializable_value: None,
            object_id: None,
        })
        .return_by_value(true)
        .build()
        .map_err(handler_err)?;
    let out = session
        .page
        .execute(call)
        .await
        .map_err(|e| handler_err(format!("element check failed: {e}")))?;
    if let Some(details) = &out.exception_details {
        return Err(handler_err(format!(
            "element check failed: {}",
            details.text
        )));
    }
    let value = out
        .result
        .result
        .value
        .clone()
        .unwrap_or(serde_json::Value::Null);
    if let Some(error) = value.get("error").and_then(|e| e.as_str()) {
        return Err(handler_err(format!(
            "{kind} on {r} refused: {error}. Re-read the page (browser::elements or \
             browser::snapshot) and act on what is there now."
        )));
    }
    Ok(value)
}

/// Let the page react to input before anyone reads it (`settle_script`).
/// Best effort: a navigation or a throttled tab just ends the wait.
async fn settle(session: &Session, typed: bool) {
    let Ok(params) = cdp_rt::EvaluateParams::builder()
        .expression(elements::settle_script(typed))
        .await_promise(true)
        .return_by_value(true)
        .build()
    else {
        return;
    };
    let _ = timeout(Duration::from_millis(400), session.page.execute(params)).await;
}

/// The `browser::elements` table for the session's current page.
async fn observe(session: &Session) -> Result<elements::ElementsOutput, Error> {
    let script = elements::observe_script(session.next_element_id());
    let value = evaluate_json(session, script, "elements").await?;
    if let Some(next) = value.get("next").and_then(serde_json::Value::as_u64) {
        session.saw_element_ids(next);
    }
    if value.is_null() {
        return Err(handler_err(
            "the page has no document body yet; retry once it has loaded",
        ));
    }
    let mut out: elements::ElementsOutput = serde_json::from_value(value)
        .map_err(|e| handler_err(format!("elements returned an unexpected shape: {e}")))?;
    out.generation = session.generation();
    session.knows_listed(&out.elements);
    Ok(out)
}

/// Resolve the target point for a ref- or coordinate-addressed action. A
/// ref is first checked by `elements::GUARD_FN` (scrolled into view; for
/// click/type/select refused when disabled, hidden or covered).
async fn action_point(
    session: &Session,
    req: &act::ActInput,
    group: &str,
) -> Result<(f64, f64), Error> {
    if let Some(r) = &req.r#ref {
        let object = ref_object(session, r, group).await?;
        guard(session, &object, r, &req.action, None).await?;
        let model = session
            .page
            .execute(
                cdp_dom::GetBoxModelParams::builder()
                    .object_id(object)
                    .build(),
            )
            .await
            .map_err(|e| handler_err(format!("element has no box model: {e}")))?;
        let quad = model.model.content.inner();
        let xs: Vec<f64> = quad.iter().step_by(2).copied().collect();
        let ys: Vec<f64> = quad.iter().skip(1).step_by(2).copied().collect();
        let cx = xs.iter().sum::<f64>() / xs.len().max(1) as f64;
        let cy = ys.iter().sum::<f64>() / ys.len().max(1) as f64;
        Ok((cx, cy))
    } else {
        match (req.x, req.y) {
            (Some(x), Some(y)) => Ok((x, y)),
            _ => Err(handler_err("pass either ref or both x and y")),
        }
    }
}

fn mouse_button(name: &str) -> Result<input::MouseButton, Error> {
    match name {
        "left" => Ok(input::MouseButton::Left),
        "right" => Ok(input::MouseButton::Right),
        "middle" => Ok(input::MouseButton::Middle),
        other => Err(handler_err(format!("unknown button '{other}'"))),
    }
}

async fn dispatch_click(
    session: &Session,
    x: f64,
    y: f64,
    button: input::MouseButton,
    click_count: i64,
) -> Result<(), Error> {
    use input::{DispatchMouseEventParams, DispatchMouseEventType};
    let moved = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseMoved)
        .x(x)
        .y(y)
        .build()
        .map_err(handler_err)?;
    session
        .page
        .execute(moved)
        .await
        .map_err(|e| handler_err(format!("mouse event failed: {e}")))?;
    for count in 1..=click_count.max(1) {
        let pressed = DispatchMouseEventParams::builder()
            .r#type(DispatchMouseEventType::MousePressed)
            .x(x)
            .y(y)
            .button(button.clone())
            .click_count(count)
            .build()
            .map_err(handler_err)?;
        let released = DispatchMouseEventParams::builder()
            .r#type(DispatchMouseEventType::MouseReleased)
            .x(x)
            .y(y)
            .button(button.clone())
            .click_count(count)
            .build()
            .map_err(handler_err)?;
        for params in [pressed, released] {
            session
                .page
                .execute(params)
                .await
                .map_err(|e| handler_err(format!("mouse event failed: {e}")))?;
        }
    }
    Ok(())
}

/// `Input.dispatchTouchEvent` lifting every finger. Sent by hand: Chromium
/// requires `touchPoints` (empty) on a touch end, and the generated
/// `DispatchTouchEventParams` drops an empty list, which Chromium refuses as
/// invalid parameters.
#[derive(Debug, Clone, serde::Serialize)]
struct TouchRelease {
    r#type: &'static str,
    #[serde(rename = "touchPoints")]
    touch_points: Vec<input::TouchPoint>,
}

impl chromiumoxide::types::Method for TouchRelease {
    fn identifier(&self) -> chromiumoxide::types::MethodId {
        input::DispatchTouchEventParams::IDENTIFIER.into()
    }
}

impl chromiumoxide::types::Command for TouchRelease {
    type Response = input::DispatchTouchEventReturns;
}

/// A finger tap at (x, y), `count` times: touch start, touch end, and the
/// page makes the click of it the way a phone does. What a left click is
/// while the tab emulates a phone: synthesized mouse events stay mouse
/// events even under touch emulation, so a page listening for touch would
/// never hear the press. Two taps in a row also give the page its
/// `dblclick`.
async fn dispatch_tap(session: &Session, x: f64, y: f64, count: i64) -> Result<(), Error> {
    use input::{DispatchTouchEventParams, DispatchTouchEventType, TouchPoint};
    for _ in 0..count.max(1) {
        let start = DispatchTouchEventParams::builder()
            .r#type(DispatchTouchEventType::TouchStart)
            .touch_point(TouchPoint::new(x, y))
            .build()
            .map_err(handler_err)?;
        session
            .page
            .execute(start)
            .await
            .map_err(|e| handler_err(format!("touch event failed: {e}")))?;
        let end = TouchRelease {
            r#type: "touchEnd",
            touch_points: Vec::new(),
        };
        session
            .page
            .execute(end)
            .await
            .map_err(|e| handler_err(format!("touch event failed: {e}")))?;
    }
    Ok(())
}

/// A frame of another site is at (x, y). Chromium turns the place of an
/// injected touch into such a frame's twice, so the tap would click elsewhere
/// in it, or nothing: a mouse click lands. (The live view's fingers do the
/// same, see `seeFrames` in live-view/host.js.)
async fn over_other_site(session: &Session, x: f64, y: f64) -> bool {
    let ask = async {
        let page = &session.page;
        let found = crate::session::node_at(page, x, y).await.ok()?;
        let node = cdp_dom::DescribeNodeParams::builder().backend_node_id(found);
        let node = page.execute(node.build()).await.ok()?.node.clone();
        // An element with a frame, whose document is not in this process.
        Some(node.frame_id.is_some() && node.content_document.is_none())
    };
    ask.await.unwrap_or(false)
}

async fn dispatch_hover(session: &Session, x: f64, y: f64) -> Result<(), Error> {
    use input::{DispatchMouseEventParams, DispatchMouseEventType};
    let moved = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseMoved)
        .x(x)
        .y(y)
        .build()
        .map_err(handler_err)?;
    session
        .page
        .execute(moved)
        .await
        .map_err(|e| handler_err(format!("mouse event failed: {e}")))?;
    Ok(())
}

/// Press at (x1, y1), glide to (x2, y2) over a few steps, release. The
/// interpolated moves make the drag read as a real gesture so listeners that
/// track pointer movement (drawing surfaces, sliders) follow it.
async fn dispatch_drag(
    session: &Session,
    (x1, y1): (f64, f64),
    (x2, y2): (f64, f64),
) -> Result<(), Error> {
    use input::{DispatchMouseEventParams, DispatchMouseEventType, MouseButton};
    let send = |params| async {
        session
            .page
            .execute(params)
            .await
            .map_err(|e| handler_err(format!("mouse event failed: {e}")))?;
        Ok::<(), Error>(())
    };
    let moved = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseMoved)
        .x(x1)
        .y(y1)
        .build()
        .map_err(handler_err)?;
    send(moved).await?;
    let pressed = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MousePressed)
        .x(x1)
        .y(y1)
        .button(MouseButton::Left)
        .click_count(1)
        .build()
        .map_err(handler_err)?;
    send(pressed).await?;
    const STEPS: i64 = 8;
    for step in 1..=STEPS {
        let t = step as f64 / STEPS as f64;
        let (xi, yi) = (x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
        let step_move = DispatchMouseEventParams::builder()
            .r#type(DispatchMouseEventType::MouseMoved)
            .x(xi)
            .y(yi)
            .button(MouseButton::Left)
            .build()
            .map_err(handler_err)?;
        send(step_move).await?;
    }
    let released = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseReleased)
        .x(x2)
        .y(y2)
        .button(MouseButton::Left)
        .click_count(1)
        .build()
        .map_err(handler_err)?;
    send(released).await
}

fn register_act(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        ACT_ID,
        on_page(sessions, ACTS, move |req: act::ActInput| {
            let sx = sx.clone();
            async move {
                let by_agent = !turn::is_by_person();
                turn::person_did(req.deed());
                // A person acts on what they see, loaded or not.
                let session = match by_agent {
                    false => get_session_to_watch(&sx, &req.session_id).await?,
                    true => get_session(&sx, &req.session_id).await?,
                };
                ensure_writable(&session, "browser::act")?;
                session.touch();
                // It would come to the page once somebody answered, long after.
                let from = tokio::time::Instant::now();
                if session.asks().page_waits(None) {
                    guard_closed(&sx, &Asking::now(), &session.id).await?;
                    return Ok(act::ActOutput {
                        ok: false,
                        detail: "nothing was done: the page asks something (see `asked`) and \
                                 waits for the person who watches, or for browser::ask::answer"
                            .to_string(),
                        asked: session.asks().asked(),
                        opened: Vec::new(),
                    });
                }
                let step = steps::doing(&session, &req).and_then(turn::begins);
                let (acted, by) = (session.clone(), turn::by());
                let mut act =
                    tokio::spawn(async move { perform(&acted, &req, by, step.as_ref()).await });
                let detail = tokio::select! {
                    done = &mut act => done.map_err(|error| handler_err(error.to_string()))??,
                    // The rest of it comes to the page after the answer.
                    () = session.asks().until_page_waits(from) => {
                        "the page asks something (see `asked`) and waits for the person who \
                         watches, or for browser::ask::answer"
                            .to_string()
                    }
                };
                session.touch();
                // Those who watch hear it from browser::on-ask-event, and of
                // windows from browser::on-session-started.
                let (mut asked, mut opened, mut came) = (Vec::new(), Vec::new(), true);
                if by_agent {
                    came = sx.until_windows_came(&session).await;
                    session.asks().until_files_are_asked().await;
                    guard_closed(&sx, &Asking::now(), &session.id).await?;
                    (asked, opened) = (session.asks().asked(), sx.take_opened(&session));
                }
                Ok::<_, Error>(act::ActOutput {
                    ok: true,
                    detail: detail + &act::how_to_answer(&asked) + &act::where_to_go(&opened, came),
                    asked,
                    opened,
                })
            }
        })
        .description(ACT_DESC)
        .observable(false),
    );
}

/// One `browser::act` action; shared with `browser::run`. Page handles the
/// action takes are released before it returns. `step`: an agent's, which has
/// its name by then, or is told without one. That is asked for once the act is
/// done, and the answer waits for it: a few milliseconds (`steps::NAME`).
async fn perform(
    session: &Session,
    req: &act::ActInput,
    by: By,
    step: Option<&Act>,
) -> Result<String, Error> {
    session.fields.acted(by);
    let at_a_place = matches!(req.action.as_str(), "click" | "hover" | "scroll" | "drag");
    let acting = match at_a_place {
        true => Some(session.act_at_a_place().await),
        false => None,
    };
    // What is there is looked up as the page stands for the act, too.
    let pointed = match step {
        Some(_) => steps::pointed_at(session, req).await,
        None => None,
    };
    let group = object_group();
    let done = perform_in(session, req, by, &group).await;
    // A picture of the page waits for the act alone, not for what follows.
    drop(acting);
    let acts = matches!(req.action.as_str(), "click" | "type" | "select" | "press");
    let settles = acts && done.is_ok();
    let settled = async {
        if settles {
            settle(session, req.action == "type").await;
        }
    };
    let named = async {
        if let (Some(step), Some(pointed)) = (step, pointed) {
            steps::name(session, pointed, step, settles).await;
        }
    };
    tokio::join!(settled, named);
    if req.r#ref.is_some() {
        release_group(session, &group).await;
    }
    done
}

/// Key down + up for a `press` key name (`act::key_spec`).
async fn press_key(session: &Session, name: &str) -> Result<(), Error> {
    let spec =
        act::key_spec(name).ok_or_else(|| handler_err(format!("unsupported key '{name}'")))?;
    use input::{DispatchKeyEventParams, DispatchKeyEventType};
    let mut down = DispatchKeyEventParams::builder()
        .r#type(DispatchKeyEventType::KeyDown)
        .key(spec.key)
        .code(spec.code)
        .windows_virtual_key_code(spec.windows_virtual_key_code)
        .native_virtual_key_code(spec.windows_virtual_key_code);
    if let Some(text) = spec.text {
        down = down.text(text);
    }
    let up = DispatchKeyEventParams::builder()
        .r#type(DispatchKeyEventType::KeyUp)
        .key(spec.key)
        .code(spec.code)
        .windows_virtual_key_code(spec.windows_virtual_key_code)
        .native_virtual_key_code(spec.windows_virtual_key_code)
        .build()
        .map_err(handler_err)?;
    session
        .page
        .execute(down.build().map_err(handler_err)?)
        .await
        .map_err(|e| handler_err(format!("key down failed: {e}")))?;
    session
        .page
        .execute(up)
        .await
        .map_err(|e| handler_err(format!("key up failed: {e}")))?;
    Ok(())
}

async fn perform_in(
    session: &Session,
    req: &act::ActInput,
    by: By,
    group: &str,
) -> Result<String, Error> {
    let detail = match req.action.as_str() {
        "click" => {
            let (x, y) = action_point(session, req, group).await?;
            let button = req.button.as_deref().unwrap_or("left");
            let pressed = mouse_button(button)?;
            let clicks = req.clicks();
            session.is_pressed(by, x, y);
            // A phone has no mouse: its left click is a tap. Lightpanda and
            // Obscura answer touch events without dispatching them, so their
            // phone mode (a viewport resize only) keeps the mouse.
            let tap =
                button == "left" && session.is_mobile() && !session.engine().is_spawned_server();
            if tap && !over_other_site(session, x, y).await {
                dispatch_tap(session, x, y, clicks).await?;
            } else {
                dispatch_click(session, x, y, pressed, clicks).await?;
            }
            if tap {
                format!("tapped x{clicks} at ({x:.0}, {y:.0})")
            } else {
                format!("clicked {button} x{clicks} at ({x:.0}, {y:.0})")
            }
        }
        "hover" => {
            let (x, y) = action_point(session, req, group).await?;
            dispatch_hover(session, x, y).await?;
            format!("hovering at ({x:.0}, {y:.0})")
        }
        "type" => {
            let text = req
                .text
                .clone()
                .ok_or_else(|| handler_err("type needs text"))?;
            // The guard focuses the element and selects an input's value, so
            // the inserted text replaces it.
            let mut replaced = false;
            if let Some(r) = &req.r#ref {
                let object = ref_object(session, r, group).await?;
                replaced = guard(session, &object, r, "type", None).await?["replaced"] == true;
            }
            session
                .page
                .execute(
                    input::InsertTextParams::builder()
                        .text(text.clone())
                        .build()
                        .map_err(handler_err)?,
                )
                .await
                .map_err(|e| handler_err(format!("insert text failed: {e}")))?;
            if replaced && text.is_empty() {
                // Inserting nothing leaves the old value selected: delete it.
                press_key(session, "Backspace").await?;
            }
            let verb = if replaced {
                "replaced the value with"
            } else {
                "typed"
            };
            format!("{verb} {} chars", text.chars().count())
        }
        "select" => {
            let r = req
                .r#ref
                .as_deref()
                .ok_or_else(|| handler_err("select needs the <select> element's ref"))?;
            let option = req
                .option
                .as_deref()
                .ok_or_else(|| handler_err("select needs option (a value or label)"))?;
            let object = ref_object(session, r, group).await?;
            let chosen = guard(session, &object, r, "select", Some(option)).await?;
            format!(
                "selected '{}'",
                chosen["selected"].as_str().unwrap_or(option)
            )
        }
        "press" => {
            let name = req
                .key
                .clone()
                .ok_or_else(|| handler_err("press needs key"))?;
            press_key(session, &name).await?;
            format!("pressed {name}")
        }
        "scroll" => {
            let (x, y) = if req.r#ref.is_some() || (req.x.is_some() && req.y.is_some()) {
                action_point(session, req, group).await?
            } else {
                (
                    session.viewport().0 as f64 / 2.0,
                    session.viewport().1 as f64 / 2.0,
                )
            };
            let (delta_x, delta_y) = req.scroll_deltas();
            use input::{DispatchMouseEventParams, DispatchMouseEventType};
            let wheel = DispatchMouseEventParams::builder()
                .r#type(DispatchMouseEventType::MouseWheel)
                .x(x)
                .y(y)
                .delta_x(delta_x)
                .delta_y(delta_y)
                .build()
                .map_err(handler_err)?;
            session
                .page
                .execute(wheel)
                .await
                .map_err(|e| handler_err(format!("scroll failed: {e}")))?;
            if delta_x == 0.0 {
                format!("scrolled {delta_y:.0}px")
            } else {
                format!("scrolled {delta_x:.0}px across, {delta_y:.0}px down")
            }
        }
        "drag" => {
            let (x1, y1) = action_point(session, req, group).await?;
            let (x2, y2) = match (req.x2, req.y2) {
                (Some(x), Some(y)) => (x, y),
                _ => return Err(handler_err("drag needs x2 and y2")),
            };
            dispatch_drag(session, (x1, y1), (x2, y2)).await?;
            format!("dragged ({x1:.0}, {y1:.0}) to ({x2:.0}, {y2:.0})")
        }
        other => {
            return Err(handler_err(format!(
                "unknown action '{other}' (click, hover, type, select, press, scroll, drag)"
            )));
        }
    };
    Ok(detail)
}

fn register_run(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    let bus = iii.clone();
    iii.register_function(
        RUN_ID,
        on_page(sessions, ACTS, move |req: run::RunInput| {
            let sx = sx.clone();
            let bus = bus.clone();
            async move {
                let by = Asking::now();
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::run")?;
                if req.goal.trim().is_empty() {
                    return Err(handler_err("run needs a goal"));
                }
                session.touch();
                let budget = sx
                    .config
                    .load()
                    .clamp_timeout(Some(req.timeout_ms.unwrap_or(run::DEFAULT_TIMEOUT_MS)));
                // The caller session's judge provider, read here in the
                // handler's context and sent on every judge call of the run.
                let provider = crate::judge::session_provider();
                let out = drive(&bus, &sx, &by, &session, &req, budget, provider.as_deref()).await;
                session.touch();
                out
            }
        })
        .description(RUN_DESC)
        .observable(false),
    );
}

/// A request counts as the action's when it starts within this long.
const NETWORK_START_GRACE_MS: u64 = 150;
/// Quiet after the action's last request finishes, for a follow-up request.
const NETWORK_QUIET_MS: u64 = 250;
/// Longest wait for an action's requests; past it the page reads `busy`.
const NETWORK_SETTLE_MAX_MS: u64 = 5_000;

/// Wait until the requests started since `since_ms` have finished and the
/// network stayed quiet for `NETWORK_QUIET_MS` (or, when none started,
/// `NETWORK_START_GRACE_MS` passed). False when some were still in flight
/// at the cap. Long-lived requests (SSE, long polls) cost the cap once.
/// Driven by the page's request events (`Session::inflight_changed`): it
/// wakes when a request starts or ends, or when the quiet window, the grace,
/// or the cap is due — never on a cadence.
async fn settle_network(session: &Session, since_ms: i64, deadline: std::time::Instant) -> bool {
    let begun = tokio::time::Instant::now();
    let cap = (begun + Duration::from_millis(NETWORK_SETTLE_MAX_MS))
        .min(tokio::time::Instant::from_std(deadline));
    let grace = begun + Duration::from_millis(NETWORK_START_GRACE_MS);
    let mut quiet_since: Option<tokio::time::Instant> = None;
    let mut saw_request = false;
    loop {
        // Subscribe before reading, so a change between the read and the
        // wait is not missed.
        let changed = session.inflight_changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let pending = session.pending_requests_since(since_ms);
        let now = tokio::time::Instant::now();
        let due = if pending > 0 {
            saw_request = true;
            quiet_since = None;
            cap
        } else if !saw_request {
            if now >= grace {
                return true;
            }
            grace
        } else {
            let quiet = *quiet_since.get_or_insert(now) + Duration::from_millis(NETWORK_QUIET_MS);
            if now >= quiet {
                return true;
            }
            quiet
        };
        if now >= cap {
            return pending == 0;
        }
        tokio::select! {
            _ = changed => {}
            _ = tokio::time::sleep_until(due.min(cap)) => {}
        }
    }
}

/// `observe`, retried briefly while a navigation swaps the document.
async fn observe_settled(session: &Session) -> Result<elements::ElementsOutput, Error> {
    let mut last = None;
    for _ in 0..10 {
        match observe(session).await {
            Ok(page) => return Ok(page),
            Err(e) => last = Some(e),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(last.unwrap_or_else(|| handler_err("the page did not settle")))
}

/// The `browser::run` loop: observe, ask the judge, check the chosen element
/// is still what the judge saw, act once (never retried), observe again.
async fn drive(
    iii: &IIIClient,
    sessions: &Sessions,
    by: &Asking,
    session: &Session,
    req: &run::RunInput,
    budget_ms: u64,
    provider: Option<&str>,
) -> Result<run::RunOutput, Error> {
    use run::{Action, RunStatus};
    let started = std::time::Instant::now();
    let deadline = started + Duration::from_millis(budget_ms);
    let max_steps = req
        .max_steps
        .unwrap_or(run::DEFAULT_MAX_STEPS)
        .clamp(1, run::MAX_STEPS) as usize;
    let mut steps: Vec<run::RunStep> = Vec::new();
    let mut judge_requests = 0u32;
    // A DONE is taken once the page reads as the judge saw it; the first
    // DONE on a page that has since changed is asked again instead.
    let mut done_rechecked = false;
    let mut page = observe_settled(session).await?;
    let taken = |held: Error, steps: &[run::RunStep]| {
        let held = words::held_midway(words_of(held), steps.len());
        (RunStatus::Held, Some(held), None)
    };
    let (status, reason, needs_text) = loop {
        if let Err(held) = turn::may_still_act().await {
            break taken(held, &steps);
        }
        // Re-asking after a stale choice costs a request, never an action.
        if steps.len() >= max_steps || judge_requests as usize >= 2 * max_steps {
            break (RunStatus::MaxSteps, None, None);
        }
        let remaining = deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_millis() as u64;
        if remaining < 100 {
            break (RunStatus::Deadline, None, None);
        }
        // Before each step, not once: a person may close the tab's profile to
        // agents while a run is under way.
        guard_closed(sessions, by, &session.id).await?;
        judge_requests += 1;
        let evaluation = run::evaluation(&req.goal, &page, &steps, &req.inputs);
        let judged = crate::judge::evaluate(
            iii,
            evaluation,
            remaining.min(run::JUDGE_TIMEOUT_MS),
            provider,
        )
        .await
        .and_then(|(answers, ms)| Ok((run::decide(&answers, &page)?, ms)));
        let (decision, judge_ms) = match judged {
            Ok(judged) => judged,
            Err(e) => break (RunStatus::JudgeUnavailable, Some(e.to_string()), None),
        };
        let text = match &decision.action {
            Action::Done => {
                if !done_rechecked {
                    done_rechecked = true;
                    let fresh = observe_settled(session).await?;
                    if !fresh.same_page(&page) {
                        page = fresh;
                        continue;
                    }
                }
                break (RunStatus::Done, None, None);
            }
            Action::Blocked => break (RunStatus::Blocked, None, None),
            Action::Type(e) => match run::text_for(e, &req.inputs) {
                Some(text) => Some(text.to_string()),
                None => {
                    let ask = run::NeedsText {
                        r#ref: e.r#ref.clone(),
                        label: e.label.clone(),
                        input_keys: req.inputs.keys().cloned().collect(),
                    };
                    break (RunStatus::NeedsText, None, Some(ask));
                }
            },
            _ => None,
        };
        if run::repeats_a_no_op(&steps, &decision) {
            break (
                RunStatus::Stalled,
                Some(format!(
                    "the judge chose {} again after it changed nothing",
                    decision.operation
                )),
                None,
            );
        }
        // The page may have moved while the judge thought: act only if the
        // chosen element still reads as it did.
        if let Some(chosen) = decision.element() {
            let fresh = observe_settled(session).await?;
            let now = fresh.elements.iter().find(|e| e.r#ref == chosen.r#ref);
            if now != Some(chosen) {
                page = fresh;
                continue;
            }
        }
        // Somebody may have taken it, too.
        if let Err(held) = turn::may_still_act().await {
            break taken(held, &steps);
        }
        let mut act = act::ActInput {
            session_id: session.id.clone(),
            ..Default::default()
        };
        match &decision.action {
            Action::Click(e) => {
                act.action = "click".into();
                act.r#ref = Some(e.r#ref.clone());
            }
            Action::Type(e) => {
                act.action = "type".into();
                act.r#ref = Some(e.r#ref.clone());
                act.text = text;
            }
            Action::Select(e, option) => {
                act.action = "select".into();
                act.r#ref = Some(e.r#ref.clone());
                act.option = Some(option.clone());
            }
            Action::Scroll(delta) => {
                act.action = "scroll".into();
                act.delta_y = Some(*delta);
            }
            Action::Wait | Action::Done | Action::Blocked => {}
        }
        // Again: the judge took its time.
        guard_closed(sessions, by, &session.id).await?;
        let acted_ms = now_ms();
        let outcome = if act.action.is_empty() {
            turn::begins(Doing::Wait);
            tokio::time::sleep(Duration::from_millis(150)).await;
            Ok(String::new())
        } else {
            let step = steps::doing(session, &act).and_then(turn::begins);
            perform(session, &act, turn::by(), step.as_ref()).await
        };
        // Read the page only once what the action started has finished: a
        // submit shows "Signing in…" until its request answers, and a DONE
        // read off that frame reports an outcome that has not happened.
        let settled = match &decision.action {
            Action::Click(_) | Action::Select(..) => {
                settle_network(session, acted_ms, deadline).await
            }
            // WAIT means "results are still loading": wait for what is.
            Action::Wait => {
                settle_network(session, acted_ms - NETWORK_SETTLE_MAX_MS as i64, deadline).await
            }
            _ => true,
        };
        turn::ends(outcome.is_ok());
        let mut next = observe_settled(session).await?;
        next.busy |= !settled;
        steps.push(run::RunStep {
            operation: decision.operation.clone(),
            r#ref: decision.element().map(|e| e.r#ref.clone()),
            label: decision.element().map(|e| e.label.clone()),
            option: act.option.clone(),
            probability: decision.probability,
            page_changed: !next.same_page(&page),
            error: outcome.err().map(|e| e.to_string()),
            judge_ms,
        });
        page = next;
        if run::stalled(&steps) {
            break (RunStatus::Stalled, None, None);
        }
    };
    // The answer has the page in it.
    guard_closed(sessions, by, &session.id).await?;
    Ok(run::RunOutput {
        status,
        reason,
        steps,
        needs_text,
        page,
        judge_requests,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn register_evaluate(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        EVALUATE_ID,
        on_page(sessions, ACTS, move |req: evaluate::EvaluateInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::evaluate")?;
                session.touch();
                session.fields.acted(turn::by());
                let cfg = sx.config.load();
                let wait = Duration::from_millis(cfg.clamp_timeout(req.timeout_ms));

                turn::begins(Doing::Script);
                let evaluated = timeout(wait, session.page.evaluate(req.expression.as_str())).await;
                let output = match evaluated {
                    Err(_) => evaluate::EvaluateOutput {
                        ok: false,
                        value: None,
                        error: Some("evaluation timed out".to_string()),
                    },
                    Ok(Err(e)) => evaluate::EvaluateOutput {
                        ok: false,
                        value: None,
                        error: Some(e.to_string()),
                    },
                    Ok(Ok(result)) => evaluate::EvaluateOutput {
                        ok: true,
                        value: result.value().cloned(),
                        error: None,
                    },
                };
                Ok::<_, Error>(output)
            }
        })
        .description(EVALUATE_DESC),
    );
}

fn register_execute(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        EXECUTE_ID,
        on_page(sessions, ACTS, move |req: execute::ExecuteInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::execute")?;
                session.touch();
                session.fields.acted(turn::by());
                let cfg = sx.config.load_full();
                let wait = Duration::from_millis(cfg.clamp_timeout(req.timeout_ms));
                let _navigation = session.navigation_lock.lock().await;
                turn::may_still_act().await?;
                let page_url = session.page.url().await.ok().flatten().unwrap_or_default();
                ensure_origin_permission(&cfg, &page_url, OriginPermission::Scripting)?;
                session.clear_navigation_error();

                let state_json = {
                    let state = session.exec_state.lock().unwrap_or_else(|p| p.into_inner());
                    serde_json::to_string(&*state).unwrap_or_else(|_| "{}".to_string())
                };
                let wrapped = execute::wrap_code(&req.code, &state_json);

                let params = cdp_rt::EvaluateParams::builder()
                    .expression(wrapped)
                    .await_promise(true)
                    .return_by_value(true)
                    .build()
                    .map_err(handler_err)?;

                turn::begins(Doing::Script);
                let evaluated = timeout(wait, session.page.execute(params)).await;
                if let Some(error) = session.take_navigation_error() {
                    return Err(handler_err(error));
                }
                session.touch();

                let current_state = || {
                    session
                        .exec_state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone()
                };
                let response = match evaluated {
                    Err(_) => {
                        return Ok::<_, Error>(execute::ExecuteOutput {
                            ok: false,
                            result: None,
                            error: Some(format!(
                                "script timed out after {}ms; state was not updated",
                                wait.as_millis()
                            )),
                            logs: Vec::new(),
                            state: current_state(),
                        });
                    }
                    Ok(Err(e)) => {
                        let text = e.to_string();
                        let hint = if text.contains("context") {
                            "; the execution context was destroyed, which usually means the \
                             script navigated — split the script at the navigation boundary"
                        } else {
                            ""
                        };
                        return Ok(execute::ExecuteOutput {
                            ok: false,
                            result: None,
                            error: Some(format!("script failed: {text}{hint}")),
                            logs: Vec::new(),
                            state: current_state(),
                        });
                    }
                    Ok(Ok(r)) => r,
                };

                if let Some(details) = &response.exception_details {
                    return Ok(execute::ExecuteOutput {
                        ok: false,
                        result: None,
                        error: Some(format!("script threw: {}", details.text)),
                        logs: Vec::new(),
                        state: current_state(),
                    });
                }
                let raw = response
                    .result
                    .result
                    .value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| handler_err("script returned no envelope"))?;
                if raw.len() > execute::MAX_ENVELOPE_BYTES {
                    return Ok(execute::ExecuteOutput {
                        ok: false,
                        result: None,
                        error: Some(format!(
                            "script result is {} bytes (cap {}); return a summary, not a dump",
                            raw.len(),
                            execute::MAX_ENVELOPE_BYTES
                        )),
                        logs: Vec::new(),
                        state: current_state(),
                    });
                }
                let envelope: execute::Envelope = serde_json::from_str(raw)
                    .map_err(|e| handler_err(format!("script envelope did not parse: {e}")))?;

                if envelope.state.is_object() {
                    *session.exec_state.lock().unwrap_or_else(|p| p.into_inner()) =
                        envelope.state.clone();
                }
                Ok(execute::ExecuteOutput {
                    ok: envelope.ok,
                    result: envelope.result,
                    error: envelope.error,
                    logs: envelope.logs,
                    state: envelope.state,
                })
            }
        })
        .description(EXECUTE_DESC),
    );
}

/// Mounts the banner in a tab that has its own window and returns once its
/// button is clicked. Never returns otherwise: a headless tab gets no banner
/// (its viewer shows the request beside the page, where it covers nothing),
/// and a page that rejects the binding or the injection leaves the confirm
/// call to resolve the handoff.
async fn in_page_confirm(session: &Session, waiting: &handoff::WaitingHandoff) {
    if !session.headless {
        // Listen first, then expose the binding, then mount the banner, so
        // no click can land before the listener.
        let clicks = session
            .page
            .event_listener::<cdp_rt::EventBindingCalled>()
            .await;
        let _ = session
            .page
            .execute(cdp_rt::AddBindingParams::new(handoff::BINDING))
            .await;
        let _ = session
            .page
            .evaluate(handoff::banner_script(
                &waiting.handoff_id,
                &waiting.instructions,
                &waiting.confirm_label,
            ))
            .await;
        if let Ok(mut clicks) = clicks {
            while let Some(event) = futures::StreamExt::next(&mut clicks).await {
                if handoff::is_in_page_confirm(&event.name, &event.payload, &waiting.handoff_id) {
                    return;
                }
            }
        }
    }
    std::future::pending().await
}

fn register_handoff(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        HANDOFF_ID,
        RegisterFunction::new_async(move |req: handoff::HandoffInput| {
            let sx = sx.clone();
            async move {
                let by = Asking::now();
                let id = req.session_id.clone();
                let asked = req
                    .handoff_id
                    .as_deref()
                    .and_then(|id| sx.handoff_session(id));
                for tab in std::iter::once(&id).chain(&asked) {
                    guard_closed(&sx, &by, tab).await?;
                }
                let for_others = by.is_for_others(&sx.iii).await;
                let answer = tokio::select! {
                    biased;
                    () = sx.until_hidden(&id, asked.as_deref()), if for_others => {
                        return Err(handler_err("agents may not use this browser profile"));
                    }
                    answer = handoff::wait_for_person(&sx, req) => answer,
                };
                for tab in std::iter::once(&id).chain(&asked) {
                    guard_closed(&sx, &by, tab).await?;
                }
                answer
            }
        })
        .description(HANDOFF_DESC),
    );
}

fn register_handoff_confirm(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        HANDOFF_CONFIRM_ID,
        RegisterFunction::new_async(move |call: turn::Call<handoff::HandoffConfirmInput>| {
            let sx = sx.clone();
            async move {
                let (by_person, req) = call.open();
                if req.handoff_id.is_none() && req.session_id.is_none() {
                    return Err(handler_err("pass handoff_id or session_id"));
                }
                let by = Asking::now();
                let of_handoff = req
                    .handoff_id
                    .as_deref()
                    .and_then(|id| sx.handoff_session(id));
                for id in of_handoff.iter().chain(&req.session_id) {
                    guard_closed(&sx, &by, id).await?;
                }
                // It knows that it is done, as it says so itself.
                let agent = (!by_person).then(|| {
                    let id = req.handoff_id.as_deref();
                    let tab = id.and_then(|id| sx.read_holds(|holds| holds.tab_of(id)));
                    let tab = tab.or_else(|| req.session_id.clone()).unwrap_or_default();
                    sx.agent_of(&Caller::of_call(false, None), &tab)
                });
                let resolved = sx.confirm_handoff(
                    req.handoff_id.as_deref(),
                    req.session_id.as_deref(),
                    agent.as_ref(),
                    How::Confirmed,
                );
                Ok::<_, Error>(handoff::HandoffConfirmOutput {
                    ok: resolved.is_some(),
                    handoff_id: resolved,
                })
            }
        })
        .description(HANDOFF_CONFIRM_DESC),
    );
}

fn register_chromium_status(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        CHROMIUM_STATUS_ID,
        RegisterFunction::new_async(move |_req: chromium::ChromiumStatusInput| {
            let sx = sx.clone();
            async move {
                let cfg = sx.config.load_full();
                tokio::task::spawn_blocking(move || chromium::status(&cfg))
                    .await
                    .map_err(|e| handler_err(format!("chromium status failed: {e}")))
            }
        })
        .description(CHROMIUM_STATUS_DESC),
    );
}

fn register_chromium_install(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        CHROMIUM_INSTALL_ID,
        RegisterFunction::new_async(move |req: chromium::ChromiumInstallInput| {
            let sx = sx.clone();
            async move {
                let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
                let Some(platform) = crate::chromium::cft_platform(os, arch) else {
                    return Err(handler_err(format!(
                        "{}: {}",
                        crate::chromium::UNSUPPORTED_CODE,
                        crate::chromium::unsupported_reason(os, arch)
                    )));
                };
                if !req.force {
                    let cfg = sx.config.load_full();
                    if let Some(found) = crate::chromium::resolve_executable(&cfg) {
                        let path = found.path.clone();
                        let version =
                            tokio::task::spawn_blocking(move || doctor::chromium_version(&path))
                                .await
                                .ok()
                                .flatten();
                        return Ok(chromium::ChromiumInstallOutput {
                            job_id: None,
                            status: chromium::InstallStatus::AlreadyInstalled,
                            path: Some(found.path.display().to_string()),
                            version,
                        });
                    }
                }
                let (job_id, status) = match crate::chromium::install::start(
                    sx.emitter.clone(),
                    platform,
                    req.force,
                ) {
                    crate::chromium::install::Start::Started(id) => {
                        (id, chromium::InstallStatus::Started)
                    }
                    crate::chromium::install::Start::Running(id) => {
                        (id, chromium::InstallStatus::Running)
                    }
                };
                Ok::<_, Error>(chromium::ChromiumInstallOutput {
                    job_id: Some(job_id),
                    status,
                    path: None,
                    version: None,
                })
            }
        })
        .description(CHROMIUM_INSTALL_DESC),
    );
}

fn register_obscura_install(iii: &Arc<IIIClient>) {
    iii.register_function(
        OBSCURA_INSTALL_ID,
        RegisterFunction::new_async(move |req: obscura::ObscuraInstallInput| async move {
            let done = crate::obscura::install(req.force)
                .await
                .map_err(|e| handler_err(format!("obscura install failed: {e}")))?;
            Ok::<_, Error>(obscura::ObscuraInstallOutput {
                status: if done.downloaded {
                    obscura::ObscuraInstallStatus::Installed
                } else {
                    obscura::ObscuraInstallStatus::AlreadyInstalled
                },
                path: done.path.display().to_string(),
                version: done.version,
            })
        })
        .description(OBSCURA_INSTALL_DESC),
    );
}

fn register_doctor(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        DOCTOR_ID,
        RegisterFunction::new_async(move |_req: doctor::DoctorInput| {
            let sx = sx.clone();
            async move {
                let cfg = sx.config.load_full();
                let mut issues = Vec::new();

                let detected = doctor::detect(&cfg);
                let chromium_source = detected.as_ref().and_then(|(_, source)| *source);
                let chromium_path = detected.map(|(path, _)| path);
                let chromium_version = match &chromium_path {
                    Some(path) => {
                        let path = path.clone();
                        let engine = cfg.engine;
                        tokio::task::spawn_blocking(move || doctor::engine_version(engine, &path))
                            .await
                            .ok()
                            .flatten()
                    }
                    None => None,
                };
                // A Chromium that prints no version cannot start either: a
                // wrapper script whose target is gone exits 127 on --version.
                let chromium_silent = cfg.engine == crate::config::BrowserEngine::Chromium
                    && chromium_version.is_none();
                match &chromium_path {
                    None => issues.push(doctor::missing_executable_issue(&cfg)),
                    Some(path) if chromium_silent => issues.push(doctor::DoctorIssue {
                        what: format!("executable '{}' printed no version", path.display()),
                        enable_how: "run it with --version by hand; if it is a wrapper, fix the \
                                     path it execs"
                            .to_string(),
                    }),
                    Some(_) => {}
                }
                let unsandboxed = chromium_source.is_some_and(|source| {
                    crate::chromium::runs_without_sandbox(
                        source,
                        crate::chromium::sandbox_blocked(),
                    )
                });
                if unsandboxed {
                    issues.push(doctor::DoctorIssue {
                        what: "Chromium runs without its sandbox: this Linux blocks the \
                               user-namespace sandbox for a Chromium that has no AppArmor profile"
                            .to_string(),
                        enable_how: crate::chromium::NO_SANDBOX_HOW.to_string(),
                    });
                }

                let unprotected = chromium_path
                    .as_deref()
                    .filter(|_| cfg.engine == crate::config::BrowserEngine::Chromium)
                    .and_then(crate::own_group::unprotected);
                if let Some(why) = unprotected {
                    issues.push(doctor::DoctorIssue {
                        what: "a login made shortly before the worker is stopped may be lost: the \
                               next Chromium starts in the worker's own process group"
                            .to_string(),
                        enable_how: why.to_string(),
                    });
                }

                let active_sessions = sx.live_count() as u64;
                let limit = crate::session::hard_limit(cfg.max_sessions);
                if active_sessions >= limit {
                    issues.push(doctor::DoctorIssue {
                        what: format!("session capacity reached ({active_sessions}/{limit})"),
                        enable_how: "stop a session with browser::sessions::stop, or raise \
                                     `max_sessions` in the worker config"
                            .to_string(),
                    });
                }

                if let Some(path) =
                    crate::profile::first_exposed(&sx.data_dir, &sx.login_dirs(), &sx.other_files())
                {
                    issues.push(doctor::DoctorIssue {
                        what: format!(
                            "other users of this machine can get at '{}', where the browser keeps \
                             logins, downloads, recordings or open tabs",
                            path.display()
                        ),
                        enable_how: "the worker takes that access away when it starts and could \
                                     not; point `data_dir` at a folder of its own, or give the \
                                     path to the user the worker runs as, then restart it"
                            .to_string(),
                    });
                }

                let recording_issue = doctor::recording_issue(&cfg).await;
                let recording_available = recording_issue.is_none();
                issues.extend(recording_issue);
                issues.extend(doctor::scraping_sandbox_issue(&cfg));

                Ok::<_, Error>(doctor::DoctorOutput {
                    ok: chromium_path.is_some() && !chromium_silent && active_sessions < limit,
                    engine: cfg.engine.as_str().to_string(),
                    chromium_path: chromium_path.map(|p| p.display().to_string()),
                    chromium_version,
                    chromium_source,
                    headless_default: cfg.headless,
                    max_sessions: cfg.max_sessions,
                    active_sessions,
                    open_tabs: sx.tab_count() as u64,
                    browser_running: sx.browser_running().await,
                    data_dir: sx.data_dir.display().to_string(),
                    allowed_schemes: cfg.allowed_schemes.clone(),
                    configured_origin_policies: cfg
                        .origin_policies
                        .as_ref()
                        .map(|policies| policies.len() as u64)
                        .unwrap_or(0),
                    default_origin_policy_set: cfg.default_origin_policy.is_some(),
                    allow_history_access: cfg.allow_history_access,
                    allow_cookie_import: cfg.allow_cookie_import,
                    attach_enabled: cfg.allow_attach,
                    allowed_proxy_count: cfg.allowed_proxies.len() as u64,
                    recording_available,
                    issues,
                })
            }
        })
        .description(DOCTOR_DESC),
    );
}

fn register_console_read(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        CONSOLE_READ_ID,
        on_page(sessions, LOOKS, move |req: console::ConsoleReadInput| {
            let sx = sx.clone();
            async move {
                // Reading logs never wakes a sleeping tab: its buffers went
                // with the page, so the answer is simply empty.
                let Some(session) = live_session(&sx, &req.session_id).await? else {
                    return Ok::<_, Error>(console::ConsoleReadOutput {
                        entries: Vec::new(),
                        last_seq: req.since_seq.unwrap_or(0),
                        dropped: 0,
                    });
                };
                session.touch();
                let matcher = req
                    .pattern
                    .as_deref()
                    .map(regex::Regex::new)
                    .transpose()
                    .map_err(|e| handler_err(format!("invalid pattern: {e}")))?;
                let since = req.since_seq.unwrap_or(0);
                let limit = req.limit.unwrap_or(console::DEFAULT_LIMIT as u64) as usize;
                let level = req.level.clone();

                let (entries, last_seq, dropped) = crate::session::read_ring(
                    &session.console,
                    since,
                    limit,
                    |e| {
                        level
                            .as_deref()
                            .map(|want| console::level_matches(want, &e.level))
                            .unwrap_or(true)
                            && matcher
                                .as_ref()
                                .map(|m| m.is_match(&e.text))
                                .unwrap_or(true)
                    },
                    |e| e.seq,
                );
                Ok::<_, Error>(console::ConsoleReadOutput {
                    entries,
                    last_seq,
                    dropped,
                })
            }
        })
        .description(CONSOLE_READ_DESC),
    );
}

fn register_network_read(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        NETWORK_READ_ID,
        on_page(sessions, LOOKS, move |req: network::NetworkReadInput| {
            let sx = sx.clone();
            async move {
                let Some(session) = live_session(&sx, &req.session_id).await? else {
                    return Ok::<_, Error>(network::NetworkReadOutput {
                        entries: Vec::new(),
                        last_seq: req.since_seq.unwrap_or(0),
                        dropped: 0,
                    });
                };
                session.touch();
                let matcher = req
                    .pattern
                    .as_deref()
                    .map(regex::Regex::new)
                    .transpose()
                    .map_err(|e| handler_err(format!("invalid pattern: {e}")))?;
                let since = req.since_seq.unwrap_or(0);
                let limit = req.limit.unwrap_or(console::DEFAULT_LIMIT as u64) as usize;
                let failed_only = req.failed_only.unwrap_or(false);

                let (entries, last_seq, dropped) = crate::session::read_ring(
                    &session.network,
                    since,
                    limit,
                    |e| {
                        (!failed_only || e.failed)
                            && matcher.as_ref().map(|m| m.is_match(&e.url)).unwrap_or(true)
                    },
                    |e| e.seq,
                );
                Ok::<_, Error>(network::NetworkReadOutput {
                    entries,
                    last_seq,
                    dropped,
                })
            }
        })
        .description(NETWORK_READ_DESC),
    );
}

fn register_pick_start(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        PICK_START_ID,
        RegisterFunction::new_async(move |req: pick::PickStartInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                // Enable the DOM domain so getNodeForLocation can hit-test.
                // The pick itself is resolved by browser::pick::resolve from
                // the click coordinates, so no DevTools inspect mode is
                // needed (and none is wanted: it would draw a second overlay
                // the console already draws itself, and its synthesized-click
                // hit-test is unreliable in headless).
                let _ = session.page.execute(cdp_dom::EnableParams::default()).await;
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(PICK_START_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_pick_resolve(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        PICK_RESOLVE_ID,
        RegisterFunction::new_async(move |req: pick::PickResolveInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                crate::session::resolve_pick_at(&sx, &session, req.x, req.y)
                    .await
                    .map_err(handler_err)?;
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(PICK_RESOLVE_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_pick_stop(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        PICK_STOP_ID,
        RegisterFunction::new_async(move |req: pick::PickStopInput| {
            let sx = sx.clone();
            async move {
                guard_closed(&sx, &Asking::now(), &req.session_id).await?;
                if let Some(session) = sx.get(&req.session_id) {
                    session.touch();
                    let _ = session
                        .page
                        .execute(
                            overlay::SetInspectModeParams::builder()
                                .mode(overlay::InspectMode::None)
                                .build()
                                .map_err(handler_err)?,
                        )
                        .await;
                }
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(PICK_STOP_DESC)
        .metadata(json!({ "internal": true })),
    );
}

/// Runs an injected script and reads one JSON field from its completion
/// value, for the find / zoom helpers that keep their state in the page.
async fn evaluate_json(
    session: &Session,
    script: String,
    what: &str,
) -> Result<serde_json::Value, Error> {
    let evaluated = session
        .page
        .evaluate(script)
        .await
        .map_err(|e| handler_err(format!("{what} failed: {e}")))?;
    evaluated
        .value()
        .cloned()
        .ok_or_else(|| handler_err(format!("{what} returned nothing")))
}

fn register_find_in_page(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        FIND_IN_PAGE_ID,
        on_page(sessions, ACTS, move |req: find_in_page::FindInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::find-in-page")?;
                session.touch();
                let action = req.action.as_deref().unwrap_or("search");
                if !matches!(action, "search" | "next" | "previous" | "close") {
                    return Err(handler_err(format!(
                        "unknown action '{action}' (search, next, previous, close)"
                    )));
                }
                let script = find_in_page::find_script(
                    &req.query,
                    action,
                    req.case_sensitive.unwrap_or(false),
                );
                let value = evaluate_json(&session, script, "find").await?;
                let count = value.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
                let index = value.get("index").and_then(|v| v.as_u64()).unwrap_or(0);
                let query = value
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or(req.query);
                Ok::<_, Error>(find_in_page::FindOutput {
                    ok: true,
                    count,
                    index,
                    query: if action == "close" {
                        String::new()
                    } else {
                        query
                    },
                })
            }
        })
        .description(FIND_IN_PAGE_DESC)
        .observable(false),
    );
}

fn register_zoom(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        ZOOM_ID,
        on_page(sessions, ACTS, move |req: zoom::ZoomInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                let action = req.action.as_deref().unwrap_or(if req.level.is_some() {
                    "set"
                } else {
                    "reset"
                });
                if action != "read" {
                    ensure_writable(&session, "browser::zoom")?;
                }
                session.touch();
                let current = evaluate_json(&session, zoom::read_script().to_string(), "zoom")
                    .await?
                    .as_u64()
                    .map(|n| n as u32)
                    .unwrap_or(100);
                if action == "read" {
                    return Ok::<_, Error>(zoom::ZoomOutput {
                        ok: true,
                        level: zoom::snap(current),
                    });
                }
                let level = match action {
                    "in" => zoom::step(current, true),
                    "out" => zoom::step(current, false),
                    "reset" => 100,
                    "set" => match req.level {
                        Some(level) => zoom::snap(level.clamp(50, 200)),
                        None => return Err(handler_err("set needs a level (50-200)")),
                    },
                    other => {
                        return Err(handler_err(format!(
                            "unknown action '{other}' (in, out, reset, set, read)"
                        )));
                    }
                };
                evaluate_json(&session, zoom::apply_script(level), "zoom").await?;
                Ok::<_, Error>(zoom::ZoomOutput { ok: true, level })
            }
        })
        .description(ZOOM_DESC),
    );
}

fn register_render_pdf_page(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        RENDER_PDF_PAGE_ID,
        RegisterFunction::new_async(move |req: render_pdf_page::RenderPdfPageInput| {
            let sx = sx.clone();
            async move {
                let cfg = sx.config.load_full();
                let page = render_pdf_page::check_page(req.page).map_err(handler_err)?;
                let png = matches!(
                    req.format.as_deref().map(str::trim),
                    Some("png") | Some("PNG")
                );
                let settle = req
                    .settle_ms
                    .unwrap_or(render_pdf_page::DEFAULT_SETTLE_MS)
                    .min(cfg.max_timeout_ms);
                let (rendered, pdf_bytes) =
                    crate::pdf_render::render(&sx, cfg.render_pdf_timeout_ms, || {
                        Ok(crate::pdf_render::Job {
                            pdf: render_pdf_page::decode_pdf(&req.pdf, cfg.render_pdf_max_bytes)?,
                            page,
                            png,
                            quality: cfg.screenshot_quality,
                            width: cfg.viewport_width,
                            height: cfg.viewport_height,
                            settle: Duration::from_millis(settle),
                            load_timeout: Duration::from_millis(cfg.clamp_timeout(req.timeout_ms)),
                        })
                    })
                    .await
                    .map_err(|e| handler_err(format!("rendering page {page} failed: {e}")))?;
                let size = rendered.image.len();
                Ok::<_, Error>(render_pdf_page::RenderPdfPageOutput {
                    content: vec![
                        screenshot::ContentBlock {
                            r#type: "image".to_string(),
                            mime: Some(if png { "image/png" } else { "image/jpeg" }.to_string()),
                            data: Some(STANDARD.encode(&rendered.image)),
                            text: None,
                        },
                        screenshot::ContentBlock {
                            r#type: "text".to_string(),
                            mime: None,
                            data: None,
                            text: Some(format!("Page {page} of the PDF ({size} bytes)")),
                        },
                    ],
                    details: render_pdf_page::RenderPdfPageDetails {
                        page,
                        pdf_bytes,
                        width: cfg.viewport_width,
                        height: cfg.viewport_height,
                        requests_fulfilled: rendered.fulfilled,
                        requests_blocked: rendered.blocked,
                    },
                })
            }
        })
        .description(RENDER_PDF_PAGE_DESC),
    );
}

fn register_render_html(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        RENDER_HTML_ID,
        RegisterFunction::new_async(move |req: render_html::RenderHtmlInput| {
            let sx = sx.clone();
            async move {
                let job = render_html::Job::check(req).map_err(handler_err)?;
                let config = sx.config.load_full();
                let drawn = sx
                    .html_renderer
                    .render(&config, &job)
                    .await
                    .map_err(handler_err)?;
                Ok::<_, Error>(render_html::RenderHtmlOutput {
                    data: drawn.data,
                    mime: job.format.mime().to_string(),
                    width: drawn.width,
                    height: drawn.height,
                    page: drawn.page,
                    measured: drawn.measured,
                    errors: drawn.errors,
                })
            }
        })
        .description(RENDER_HTML_DESC)
        // The document and its picture are somebody's work in progress.
        .observable(false)
        // What the iii app and the registry show a person.
        .metadata(json!({ "title": "Draw a page as a picture" })),
    );
}

fn register_pdf(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        PDF_ID,
        on_page(sessions, LOOKS, move |req: pdf::PdfInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                let mut params = cdp_page::PrintToPdfParams::builder()
                    .landscape(req.landscape.unwrap_or(false))
                    .print_background(req.print_background.unwrap_or(true));
                if let Some(scale) = req.scale {
                    params = params.scale(scale.clamp(0.1, 2.0));
                }
                let bytes = session
                    .page
                    .pdf(params.build())
                    .await
                    .map_err(|e| handler_err(format!("print to pdf failed: {e}")))?;
                if bytes.len() > pdf::MAX_PDF_BYTES {
                    return Err(handler_err(format!(
                        "pdf is {} bytes, over the {} byte cap; print a narrower page",
                        bytes.len(),
                        pdf::MAX_PDF_BYTES
                    )));
                }
                let url = session.page.url().await.ok().flatten().unwrap_or_default();
                let title = session
                    .page
                    .get_title()
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                Ok::<_, Error>(pdf::PdfOutput {
                    ok: true,
                    size_bytes: bytes.len() as u64,
                    data: STANDARD.encode(&bytes),
                    file_name: pdf::file_name(&title, &url),
                    url,
                })
            }
        })
        .description(PDF_DESC),
    );
}

fn same_site_from(value: &str) -> Option<cdp_network::CookieSameSite> {
    match value.to_ascii_lowercase().as_str() {
        "strict" => Some(cdp_network::CookieSameSite::Strict),
        "lax" => Some(cdp_network::CookieSameSite::Lax),
        "none" => Some(cdp_network::CookieSameSite::None),
        _ => None,
    }
}

fn same_site_str(value: &cdp_network::CookieSameSite) -> String {
    match value {
        cdp_network::CookieSameSite::Strict => "Strict",
        cdp_network::CookieSameSite::Lax => "Lax",
        cdp_network::CookieSameSite::None => "None",
    }
    .to_string()
}

fn register_cookies_list(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        COOKIES_LIST_ID,
        on_page(sessions, READS, move |req: cookies::CookiesListInput| {
            let sx = sx.clone();
            async move {
                let urls = cookies::check_urls(&sx.config.load(), req.urls).map_err(handler_err)?;
                let session = get_session(&sx, &req.session_id).await?;
                let cookies = get_cookies(&session, urls)
                    .await?
                    .iter()
                    .map(|c| cookies::CookieSpec {
                        name: c.name.clone(),
                        value: c.value.clone(),
                        domain: Some(c.domain.clone()),
                        path: Some(c.path.clone()),
                        expires: if c.expires < 0.0 {
                            None
                        } else {
                            Some(c.expires)
                        },
                        secure: Some(c.secure),
                        http_only: Some(c.http_only),
                        same_site: c.same_site.as_ref().map(same_site_str),
                    })
                    .collect();
                Ok::<_, Error>(cookies::CookiesListOutput { cookies })
            }
        })
        .description(COOKIES_LIST_DESC)
        // The output carries cookie values: credentials.
        .observable(false),
    );
}

fn register_cookies_set(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        COOKIES_SET_ID,
        on_page(sessions, ACTS, move |req: cookies::CookiesSetInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::cookies::set")?;
                if !sx.config.load().allow_cookie_import {
                    return Err(handler_err(
                        "browser::cookies::set is denied by allow_cookie_import=false",
                    ));
                }
                session.touch();
                let page_url = session.page.url().await.ok().flatten().unwrap_or_default();
                let count = req.cookies.len();
                let params: Vec<cdp_network::CookieParam> = req
                    .cookies
                    .into_iter()
                    .map(|c| {
                        let mut param = cdp_network::CookieParam::new(c.name, c.value);
                        if c.domain.is_some() {
                            param.domain = c.domain;
                        } else if !page_url.is_empty() {
                            param.url = Some(page_url.clone());
                        }
                        param.path = c.path;
                        param.secure = c.secure;
                        param.http_only = c.http_only;
                        param.expires = c.expires.map(cdp_network::TimeSinceEpoch::new);
                        param.same_site = c.same_site.as_deref().and_then(same_site_from);
                        param
                    })
                    .collect();
                session
                    .page
                    .execute(cdp_network::SetCookiesParams::new(params))
                    .await
                    .map_err(|e| handler_err(format!("set cookies failed: {e}")))?;
                Ok::<_, Error>(cookies::CookiesSetOutput { ok: true, count })
            }
        })
        .description(COOKIES_SET_DESC)
        // The input carries cookie values: credentials.
        .observable(false),
    );
}

/// The cookies a request to `urls` would send, or the engine's default set.
/// `urls` must have passed [`cookies::check_urls`], which holds them to the
/// session's navigation policy.
async fn get_cookies(
    session: &Session,
    urls: Option<Vec<String>>,
) -> Result<Vec<cdp_network::Cookie>, Error> {
    cookies::check_engine(session.engine(), urls.as_deref()).map_err(handler_err)?;
    let result = session
        .page
        .execute(cdp_network::GetCookiesParams { urls: urls.clone() })
        .await
        .map_err(|e| handler_err(format!("get cookies failed: {e}")))?;
    let found = result.result.cookies;
    if let Some(urls) = urls
        && !found
            .iter()
            .all(|c| cookies::covered(&urls, &c.domain, &c.path))
    {
        return Err(handler_err(
            "this browser answered with cookies the urls would not send, so it does not \
             support urls; nothing was listed or deleted",
        ));
    }
    Ok(found)
}

/// Delete only the cookies returned by `get_cookies`. Regular tabs share a
/// profile, so `Network.clearBrowserCookies` would sign every site out.
async fn delete_site_cookies(session: &Session, urls: Option<Vec<String>>) -> Result<usize, Error> {
    let cookies = get_cookies(session, urls).await?;
    for cookie in &cookies {
        let mut params = cdp_network::DeleteCookiesParams::new(cookie.name.clone());
        params.domain = Some(cookie.domain.clone());
        params.path = Some(cookie.path.clone());
        params.partition_key = cookie.partition_key.clone();
        session
            .page
            .execute(params)
            .await
            .map_err(|e| handler_err(format!("delete cookie failed: {e}")))?;
    }
    Ok(cookies.len())
}

fn register_cookies_clear(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        COOKIES_CLEAR_ID,
        on_page(sessions, ACTS, move |req: cookies::CookiesClearInput| {
            let sx = sx.clone();
            async move {
                let urls = cookies::check_urls(&sx.config.load(), req.urls).map_err(handler_err)?;
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::cookies::clear")?;
                session.touch();
                delete_site_cookies(&session, urls).await?;
                Ok::<_, Error>(cookies::CookiesClearOutput { ok: true })
            }
        })
        .description(COOKIES_CLEAR_DESC),
    );
}

fn register_resize(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        RESIZE_ID,
        on_page(sessions, RESIZES, move |req: resize::ResizeInput| {
            let sx = sx.clone();
            async move {
                let session = match req.fit {
                    Some(true) => get_session_to_watch(&sx, &req.session_id).await?,
                    _ => get_session(&sx, &req.session_id).await?,
                };
                ensure_writable(&session, "browser::resize")?;
                session.touch();
                let width = resize::clamp(req.width);
                let height = resize::clamp(req.height);
                let mobile = req.mobile.unwrap_or(false);
                // A pane fit applies like any resize: the pane that last
                // changed size (or was last used, see the console's refit on
                // focus) wins. It used to only grow the viewport while more
                // than one pane watched, but a viewer that vanished without
                // `screencast::stop` (a closed window) kept that count up for
                // good, and the one pane left letterboxed in a viewport it
                // could never shrink.
                // Not while a full-page screenshot or a frame capture has the
                // page's emulation in hand: either would roll this back.
                let emulation = session.emulation.lock().await;
                turn::may_still_act().await?;
                let mode_changed = sx
                    .emulate_mobile(&session, mobile)
                    .await
                    .map_err(handler_err)?;
                let dpr = req.device_scale_factor.unwrap_or(1.0).clamp(0.5, 3.0);
                let params = cdp_emulation::SetDeviceMetricsOverrideParams::builder()
                    .width(i64::from(width))
                    .height(i64::from(height))
                    .device_scale_factor(session.one_ratio().unwrap_or(dpr))
                    .mobile(mobile)
                    .build()
                    .map_err(handler_err)?;
                session
                    .page
                    .execute(params)
                    .await
                    .map_err(|e| handler_err(format!("resize failed: {e}")))?;
                session.set_viewport(width, height);
                session.set_device_scale_factor(dpr);
                drop(emulation);
                // The page content did not change, so the compositor may not
                // push a screencast frame at the new size on its own; nudge
                // one out through the counted screencast paths. The restart
                // also sizes the frames to the new viewport, and a page that
                // still sends none gets one captured for it. A tab watched
                // only over WebRTC has no screencast to nudge: its streams
                // capture at the new size instead.
                if session.screencast_on() || !session.streamed() {
                    sx.nudge_screencast(&session).await;
                }
                sx.resize_streams(&session).await;
                session.fields.reveal();
                Ok::<_, Error>(resize::ResizeOutput {
                    ok: true,
                    width,
                    height,
                    mobile,
                    mode_changed,
                })
            }
        })
        .description(RESIZE_DESC),
    );
}

fn register_history_list(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        HISTORY_LIST_ID,
        RegisterFunction::new_async(move |req: history_list::HistoryListInput| {
            let sx = sx.clone();
            async move {
                if !sx.config.load().allow_history_access {
                    return Err(handler_err(
                        "browser::history::list is denied by allow_history_access=false",
                    ));
                }
                let tab = get_tab(&sx, &req.session_id).await?;
                let visits = tab.history.lock().unwrap_or_else(|p| p.into_inner());
                let out =
                    history_list::select(&visits, req.query.as_deref(), req.limit.unwrap_or(100));
                Ok::<_, Error>(history_list::HistoryListOutput { visits: out })
            }
        })
        .description(HISTORY_LIST_DESC),
    );
}

fn register_clear_data(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        CLEAR_DATA_ID,
        on_page(sessions, ACTS, move |req: clear_data::ClearDataInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::clear-data")?;
                session.touch();
                let mut cleared = Vec::new();
                if req.cookies.unwrap_or(true) {
                    delete_site_cookies(&session, None).await?;
                    cleared.push("cookies".to_string());
                }
                if req.cache.unwrap_or(true) {
                    session
                        .page
                        .execute(cdp_network::ClearBrowserCacheParams::default())
                        .await
                        .map_err(|e| handler_err(format!("clear cache failed: {e}")))?;
                    cleared.push("cache".to_string());
                }
                if req.storage.unwrap_or(true) {
                    let url = session.page.url().await.ok().flatten().unwrap_or_default();
                    if let Some(origin) = origin_of(&url)
                        && let Ok(params) = cdp_storage::ClearDataForOriginParams::builder()
                            .origin(origin)
                            .storage_types("all".to_string())
                            .build()
                        && session.page.execute(params).await.is_ok()
                    {
                        sx.clear_sleeping_storage(&session.tab, &url).await;
                        cleared.push("storage".to_string());
                    }
                }
                Ok::<_, Error>(clear_data::ClearDataOutput { ok: true, cleared })
            }
        })
        .description(CLEAR_DATA_DESC),
    );
}

fn register_clear_browser_data(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        CLEAR_BROWSER_DATA_ID,
        on_page::<clear_data::ClearBrowserDataInput, _, _, _>(sessions, ALL, move |_req| {
            let sx = sx.clone();
            async move {
                let profile = turn::profile_to_clear();
                let may = async {
                    profiles::to_clear(&sx, &Asking::now(), Some(&profile))
                        .await
                        .map_err(words_of)?;
                    turn::may_still_act().await.map_err(words_of)
                };
                let closed_pages = sx.clear_if(&profile, may).await.map_err(handler_err)?;
                Ok::<_, Error>(clear_data::ClearBrowserDataOutput {
                    ok: true,
                    closed_pages: closed_pages as u64,
                    profile_dir: sx.chromium_dir(&profile).display().to_string(),
                })
            }
        })
        .description(CLEAR_BROWSER_DATA_DESC),
    );
}

fn register_downloads_list(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        DOWNLOADS_LIST_ID,
        RegisterFunction::new_async(move |req: downloads::DownloadsListInput| {
            let sx = sx.clone();
            async move {
                let tab = get_tab(&sx, &req.session_id).await?;
                let mut list = tab
                    .downloads
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                list.reverse();
                Ok::<_, Error>(downloads::DownloadsListOutput { downloads: list })
            }
        })
        .description(DOWNLOADS_LIST_DESC),
    );
}

fn register_download(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        DOWNLOAD_ID,
        RegisterFunction::new_async(move |req: downloads::DownloadInput| {
            let sx = sx.clone();
            async move {
                let tab = get_tab(&sx, &req.session_id).await?;
                let (file_name, url, dir) = {
                    let downloads = tab.downloads.lock().unwrap_or_else(|p| p.into_inner());
                    let record = downloads
                        .iter()
                        .find(|d| d.guid == req.guid)
                        .ok_or_else(|| handler_err(format!("no download '{}'", req.guid)))?;
                    (
                        record.file_name.clone(),
                        record.url.clone(),
                        tab.downloads_dir.clone(),
                    )
                };
                ensure_origin_permission(&sx.config.load(), &url, OriginPermission::Downloads)?;
                let dir = dir.ok_or_else(|| {
                    handler_err("this session does not own downloads (attached session)")
                })?;
                ensure_safe_guid(&req.guid)?;
                let path = dir.join(&req.guid);
                let size = std::fs::metadata(&path)
                    .map_err(|e| handler_err(format!("read download failed: {e}")))?
                    .len();
                if size > downloads::MAX_DOWNLOAD_BYTES {
                    return Err(handler_err(format!(
                        "download is {size} bytes, over the {} byte cap; it stays on disk at {}",
                        downloads::MAX_DOWNLOAD_BYTES,
                        path.display()
                    )));
                }
                let bytes = tokio::task::spawn_blocking(move || std::fs::read(path))
                    .await
                    .map_err(|e| handler_err(format!("read download failed: {e}")))?
                    .map_err(|e| handler_err(format!("read download failed: {e}")))?;
                Ok::<_, Error>(downloads::DownloadOutput {
                    ok: true,
                    size_bytes: bytes.len() as u64,
                    data: STANDARD.encode(&bytes),
                    file_name,
                })
            }
        })
        .description(DOWNLOAD_DESC),
    );
}

fn register_download_remove(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        DOWNLOAD_REMOVE_ID,
        on_page(
            sessions,
            ACTS,
            move |req: downloads::DownloadRemoveInput| {
                let sx = sx.clone();
                async move {
                    let tab = get_tab(&sx, &req.session_id).await?;
                    // Only a guid the tab actually recorded names a file the
                    // worker wrote; anything else must not reach the filesystem.
                    let known = {
                        let downloads = tab.downloads.lock().unwrap_or_else(|p| p.into_inner());
                        downloads.iter().any(|d| d.guid == req.guid)
                    };
                    if !known {
                        return Err(handler_err(format!("no download '{}'", req.guid)));
                    }
                    ensure_safe_guid(&req.guid)?;
                    if let Some(dir) = &tab.downloads_dir {
                        let _ = std::fs::remove_file(dir.join(&req.guid));
                    }
                    tab.downloads
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .retain(|d| d.guid != req.guid);
                    Ok::<_, Error>(downloads::DownloadRemoveOutput { ok: true })
                }
            },
        )
        .description(DOWNLOAD_REMOVE_DESC),
    );
}

fn register_upload(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        UPLOAD_ID,
        on_page(sessions, ACTS, move |req: upload::UploadInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::upload")?;
                upload::validate_files(&req.files).map_err(handler_err)?;
                session.touch();
                let _navigation = session.navigation_lock.lock().await;
                turn::may_still_act().await?;
                let config = sx.config.load_full();
                let url = session.page.url().await.ok().flatten().unwrap_or_default();
                ensure_origin_permission(&config, &url, OriginPermission::Uploads)?;

                session
                    .page
                    .execute(cdp_dom::EnableParams::default())
                    .await
                    .map_err(|error| handler_err(format!("enable DOM failed: {error}")))?;
                let document = session
                    .page
                    .execute(cdp_dom::GetDocumentParams::default())
                    .await
                    .map_err(|error| handler_err(format!("document read failed: {error}")))?;
                let selected = session
                    .page
                    .execute(cdp_dom::QuerySelectorParams::new(
                        document.root.node_id,
                        req.selector.clone(),
                    ))
                    .await
                    .map_err(|error| handler_err(format!("selector failed: {error}")))?;
                let matches = session
                    .page
                    .execute(cdp_dom::QuerySelectorAllParams::new(
                        document.root.node_id,
                        req.selector.clone(),
                    ))
                    .await
                    .map_err(|error| handler_err(format!("selector failed: {error}")))?;
                if matches.node_ids.len() != 1 {
                    return Err(handler_err(format!(
                        "selector '{}' matched {} elements; expected exactly one input[type=file]",
                        req.selector,
                        matches.node_ids.len()
                    )));
                }

                let described = session
                    .page
                    .execute(
                        cdp_dom::DescribeNodeParams::builder()
                            .node_id(selected.node_id)
                            .build(),
                    )
                    .await
                    .map_err(|error| handler_err(format!("describe file input failed: {error}")))?;
                let is_file_input = described.node.node_name.eq_ignore_ascii_case("input")
                    && described
                        .node
                        .attributes
                        .as_deref()
                        .unwrap_or_default()
                        .chunks(2)
                        .any(|pair| {
                            pair.len() == 2
                                && pair[0].eq_ignore_ascii_case("type")
                                && pair[1].eq_ignore_ascii_case("file")
                        });
                if !is_file_input {
                    return Err(handler_err(format!(
                        "selector '{}' must match an input[type=file]",
                        req.selector
                    )));
                }

                let file_names: Vec<String> =
                    req.files.iter().map(|file| file.name.clone()).collect();
                let staging_dir = session.create_upload_dir().map_err(handler_err)?;
                let paths = tokio::task::spawn_blocking(move || {
                    upload::stage_files(&staging_dir, req.files)
                })
                .await
                .map_err(|error| handler_err(format!("stage upload files failed: {error}")))?
                .map_err(handler_err)?;
                let path_strings: Vec<String> = paths
                    .iter()
                    .map(|path| path.to_string_lossy().to_string())
                    .collect();
                let step = turn::begins(Doing::Upload(Element::unknown()));
                session
                    .page
                    .execute(
                        cdp_dom::SetFileInputFilesParams::builder()
                            .files(path_strings)
                            .node_id(selected.node_id)
                            .build()
                            .map_err(handler_err)?,
                    )
                    .await
                    .map_err(|error| handler_err(format!("attach upload files failed: {error}")))?;
                if let Some(step) = step {
                    let input = steps::Pointed::Node(described.node.backend_node_id);
                    steps::name(&session, input, &step, false).await;
                }
                session.touch();
                Ok::<_, Error>(upload::UploadOutput {
                    ok: true,
                    attached: file_names.len(),
                    file_names,
                })
            }
        })
        .description(UPLOAD_DESC),
    );
}

/// A history move landed: the top frame committed a document, or the main
/// frame moved within its document; then the document is complete.
async fn history_committed(
    session: &Session,
    frames: &mut chromiumoxide::listeners::EventStream<cdp_page::EventFrameNavigated>,
    within: &mut chromiumoxide::listeners::EventStream<cdp_page::EventNavigatedWithinDocument>,
    main: Option<&cdp_page::FrameId>,
) {
    use futures::StreamExt;
    loop {
        tokio::select! {
            Some(event) = frames.next() => {
                if event.frame.parent_id.is_none() {
                    break;
                }
            }
            Some(event) = within.next() => {
                if main.is_none_or(|main| *main == event.frame_id) {
                    break;
                }
            }
            else => break,
        }
    }
    // Then the document's own `load` (already complete answers at once).
    // A failed read (the document swapped again) ends the wait: the move
    // committed, and the caller's timeout bounds the rest.
    let _ = session
        .page
        .evaluate(
            "new Promise((resolve) => document.readyState === 'complete' \
               ? resolve(true) \
               : window.addEventListener('load', () => resolve(true), { once: true }))",
        )
        .await;
}

fn register_history(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        HISTORY_ID,
        on_page(sessions, GOES, move |req: history::HistoryInput| {
            let sx = sx.clone();
            async move {
                let session = get_session_to_watch(&sx, &req.session_id).await?;
                session.touch();
                let from = tokio::time::Instant::now();
                // The page asks whether to leave it, or was told to stay.
                let stays = || session.asks().until_it_stays(from);
                let mut stayed = false;
                let mut sent = None;
                let doing = match req.action.as_str() {
                    "back" => Some(Doing::Back),
                    "forward" => Some(Doing::Forward),
                    "reload" => Some(Doing::Reload),
                    _ => None,
                };
                if let Some(doing) = doing {
                    turn::begins(doing);
                }

                // Set for a move within Chromium's own history: see the wait
                // below.
                let mut committed = None;
                let moved = match req.action.as_str() {
                    "reload" => {
                        sent = Some(session.leave_document().await);
                        session
                            .page
                            .execute(cdp_page::ReloadParams::default())
                            .await
                            .map_err(|e| handler_err(format!("reload failed: {e}")))?;
                        true
                    }
                    dir @ ("back" | "forward") => {
                        let back = dir == "back";
                        let history = session
                            .page
                            .execute(cdp_page::GetNavigationHistoryParams::default())
                            .await
                            .map_err(|e| handler_err(format!("history read failed: {e}")))?;
                        // Every tab opens on `about:blank` before its first
                        // page, so Chromium's list starts with it; like the
                        // tab's own stack, a step never lands there.
                        let step = if back { -1 } else { 1 };
                        let mut target = history.current_index + step;
                        while usize::try_from(target)
                            .ok()
                            .and_then(|i| history.entries.get(i))
                            .is_some_and(|entry| entry.url == "about:blank")
                        {
                            target += step;
                        }
                        // The tab's own stack moves with Chromium's so the
                        // two stay aligned; it is also what remains after the
                        // page slept or the worker restarted.
                        let remembered = session
                            .tab
                            .nav
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .neighbour(back);
                        match usize::try_from(target)
                            .ok()
                            .and_then(|i| history.entries.get(i))
                        {
                            Some(entry) => {
                                if let Some((index, _)) = remembered {
                                    session
                                        .tab
                                        .nav
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .set_pending(index);
                                }
                                // Listen before moving: the commit may
                                // arrive before the command returns. A move
                                // within the current document (a fragment,
                                // pushState) reports its own event.
                                let main = session.page.mainframe().await.ok().flatten();
                                let frames = session
                                    .page
                                    .event_listener::<cdp_page::EventFrameNavigated>()
                                    .await
                                    .ok();
                                let within = session
                                    .page
                                    .event_listener::<cdp_page::EventNavigatedWithinDocument>()
                                    .await
                                    .ok();
                                if let (Some(frames), Some(within)) = (frames, within) {
                                    committed = Some((frames, within, main));
                                }
                                sent = Some(session.leave_document().await);
                                session
                                    .page
                                    .execute(cdp_page::NavigateToHistoryEntryParams::new(entry.id))
                                    .await
                                    .map_err(|e| {
                                        handler_err(format!("history navigation failed: {e}"))
                                    })?;
                                true
                            }
                            None => match remembered {
                                Some((index, url)) => {
                                    session
                                        .tab
                                        .nav
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .set_pending(index);
                                    // It ends with the load, which a page
                                    // that asks meanwhile holds up.
                                    tokio::select! {
                                        there = session.navigate(&url) => {
                                            there.map_err(handler_err)?;
                                        }
                                        () = stays() => stayed = true,
                                    }
                                    true
                                }
                                None => false,
                            },
                        }
                    }
                    other => {
                        return Err(handler_err(format!(
                            "unknown action '{other}' (back, forward, reload)"
                        )));
                    }
                };

                let wait = Duration::from_millis(sx.config.load().default_timeout_ms);
                match (moved && !stayed, committed.as_mut()) {
                    // A back/forward-cache restore commits the page without a
                    // load event, so `wait_for_navigation` would sit out its
                    // whole timeout: wait for the top frame's commit and a
                    // complete document instead, which both kinds reach.
                    (true, Some((frames, within, main))) => {
                        tokio::select! {
                            _ = timeout(
                                wait,
                                history_committed(&session, frames, within, main.as_ref()),
                            ) => {}
                            () = stays() => stayed = true,
                        }
                    }
                    (true, None) => {
                        tokio::select! {
                            _ = timeout(wait, session.page.wait_for_navigation()) => {}
                            () = stays() => stayed = true,
                        }
                    }
                    (false, _) => {}
                }
                drop(sent);
                if stayed {
                    guard_closed(&sx, &Asking::now(), &session.id).await?;
                    return Ok(history::HistoryOutput {
                        ok: true,
                        url: session.tab.url(),
                        moved: false,
                        asked: session.asks().asked(),
                    });
                }
                // The url after the title, as in `browser::navigate`.
                let title = if moved {
                    title_of(&session, from).await
                } else {
                    None
                };
                let url = session.page.url().await.ok().flatten().unwrap_or_default();
                if moved {
                    session.tab.commit_location(&url, title.as_deref());
                    if session.tab.persists() {
                        sx.persist();
                    }
                }
                session.touch();
                guard_closed(&sx, &Asking::now(), &session.id).await?;
                Ok::<_, Error>(history::HistoryOutput {
                    ok: true,
                    url,
                    moved,
                    asked: session.asks().asked(),
                })
            }
        })
        .description(HISTORY_DESC),
    );
}

/// Convert a CDP node subtree into the wire outline, registering a `d` ref
/// per element so the tree is actionable. Whitespace-only text nodes are
/// skipped. `budget` caps total emitted nodes.
fn convert_dom_node(
    session: &Session,
    node: &cdp_dom::Node,
    budget: &mut usize,
) -> Option<dom::DomNode> {
    if *budget == 0 {
        return None;
    }
    const TEXT_NODE: i64 = 3;
    let mut text = None;
    if node.node_type == TEXT_NODE {
        let trimmed = node.node_value.trim();
        if trimmed.is_empty() {
            return None;
        }
        text = Some(crate::session::truncate(trimmed, 120));
    }
    *budget -= 1;

    let (id, classes) =
        crate::session::id_and_classes(node.attributes.as_deref().unwrap_or(&[]), 200);

    let r#ref = session.dom_ref(*node.backend_node_id.inner());

    let children = node
        .children
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter_map(|child| convert_dom_node(session, child, budget))
        .collect();

    Some(dom::DomNode {
        r#ref,
        tag: node.node_name.to_lowercase(),
        id,
        classes,
        text,
        child_count: node.child_node_count.unwrap_or(0).max(0) as u32,
        children,
    })
}

fn register_dom_read(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        DOM_READ_ID,
        on_page(sessions, LOOKS, move |req: dom::DomReadInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                let depth = i64::from(req.depth.unwrap_or(dom::DEFAULT_DEPTH).clamp(1, 20));

                let node = match &req.r#ref {
                    Some(r) => {
                        let backend_id = ref_backend_id(&session, r).await?;
                        session
                            .page
                            .execute(
                                cdp_dom::DescribeNodeParams::builder()
                                    .backend_node_id(cdp_dom::BackendNodeId::new(backend_id))
                                    .depth(depth)
                                    .pierce(true)
                                    .build(),
                            )
                            .await
                            .map_err(|e| handler_err(format!("describe node failed: {e}")))?
                            .node
                            .clone()
                    }
                    None => session
                        .page
                        .execute(
                            cdp_dom::GetDocumentParams::builder()
                                .depth(depth)
                                .pierce(true)
                                .build(),
                        )
                        .await
                        .map_err(|e| handler_err(format!("document read failed: {e}")))?
                        .root
                        .clone(),
                };

                let mut budget = dom::MAX_DOM_NODES;
                let root = convert_dom_node(&session, &node, &mut budget)
                    .ok_or_else(|| handler_err("document root is empty"))?;
                Ok::<_, Error>(dom::DomReadOutput {
                    root,
                    truncated: budget == 0,
                })
            }
        })
        .description(DOM_READ_DESC)
        .observable(false),
    );
}

/// Push a backend node id into the CSS agent's id space. CSS.* functions
/// take frontend node ids, not backend ids.
async fn frontend_node_id(session: &Session, backend_id: i64) -> Result<cdp_dom::NodeId, Error> {
    let _ = session.page.execute(cdp_dom::EnableParams::default()).await;
    let _ = session.page.execute(cdp_css::EnableParams::default()).await;
    let pushed = session
        .page
        .execute(cdp_dom::PushNodesByBackendIdsToFrontendParams::new(vec![
            cdp_dom::BackendNodeId::new(backend_id),
        ]))
        .await
        .map_err(|e| handler_err(format!("node push failed: {e}")))?;
    pushed
        .node_ids
        .first()
        .cloned()
        .ok_or_else(|| handler_err("element no longer exists"))
}

fn register_styles_read(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        STYLES_READ_ID,
        on_page(sessions, LOOKS, move |req: styles::StylesReadInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                session.touch();
                let backend_id = ref_backend_id(&session, &req.r#ref).await?;
                let node_id = frontend_node_id(&session, backend_id).await?;

                let computed = session
                    .page
                    .execute(cdp_css::GetComputedStyleForNodeParams::new(node_id))
                    .await
                    .map_err(|e| handler_err(format!("computed styles failed: {e}")))?;

                let wanted: Option<Vec<&str>> = match &req.properties {
                    None => Some(styles::DEFAULT_PROPERTIES.to_vec()),
                    Some(list) if list.iter().any(|p| p == "*") => None,
                    Some(list) => Some(list.iter().map(String::as_str).collect()),
                };
                let properties = computed
                    .computed_style
                    .iter()
                    .filter(|p| {
                        wanted
                            .as_ref()
                            .map(|w| w.contains(&p.name.as_str()))
                            .unwrap_or(true)
                    })
                    .map(|p| styles::StyleProperty {
                        name: p.name.clone(),
                        value: p.value.clone(),
                    })
                    .collect();

                let inline_style = session
                    .page
                    .execute(cdp_css::GetInlineStylesForNodeParams::new(node_id))
                    .await
                    .ok()
                    .and_then(|r| r.inline_style.clone())
                    .and_then(|s| s.css_text)
                    .filter(|t| !t.is_empty());

                Ok::<_, Error>(styles::StylesReadOutput {
                    r#ref: req.r#ref,
                    properties,
                    inline_style,
                })
            }
        })
        .description(STYLES_READ_DESC),
    );
}

fn register_styles_write(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        STYLES_WRITE_ID,
        on_page(sessions, ACTS, move |req: styles::StylesWriteInput| {
            let sx = sx.clone();
            async move {
                let session = get_session(&sx, &req.session_id).await?;
                ensure_writable(&session, "browser::styles::write")?;
                session.touch();
                let backend_id = ref_backend_id(&session, &req.r#ref).await?;

                let resolved = session
                    .page
                    .execute(
                        cdp_dom::ResolveNodeParams::builder()
                            .backend_node_id(cdp_dom::BackendNodeId::new(backend_id))
                            .build(),
                    )
                    .await
                    .map_err(|e| handler_err(format!("node resolve failed: {e}")))?;
                let object_id = resolved
                    .object
                    .object_id
                    .clone()
                    .ok_or_else(|| handler_err("element has no JS object"))?;

                let priority = if req.important.unwrap_or(false) {
                    "important"
                } else {
                    ""
                };
                let call = cdp_rt::CallFunctionOnParams::builder()
                    .function_declaration(
                        "function(p, v, imp) { if (v === '') { this.style.removeProperty(p); } \
                         else { this.style.setProperty(p, v, imp); } \
                         return this.getAttribute('style') || ''; }",
                    )
                    .object_id(object_id)
                    .argument(cdp_rt::CallArgument {
                        value: Some(serde_json::Value::String(req.property.clone())),
                        unserializable_value: None,
                        object_id: None,
                    })
                    .argument(cdp_rt::CallArgument {
                        value: Some(serde_json::Value::String(req.value.clone())),
                        unserializable_value: None,
                        object_id: None,
                    })
                    .argument(cdp_rt::CallArgument {
                        value: Some(serde_json::Value::String(priority.to_string())),
                        unserializable_value: None,
                        object_id: None,
                    })
                    .return_by_value(true)
                    .build()
                    .map_err(handler_err)?;
                let result = session
                    .page
                    .execute(call)
                    .await
                    .map_err(|e| handler_err(format!("style write failed: {e}")))?;
                if let Some(details) = &result.exception_details {
                    return Err(handler_err(format!("style write threw: {}", details.text)));
                }
                let inline_style = result
                    .result
                    .result
                    .value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                session.touch();
                Ok::<_, Error>(styles::StylesWriteOutput {
                    ok: true,
                    inline_style,
                })
            }
        })
        .description(STYLES_WRITE_DESC),
    );
}

fn register_pick_hint(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        PICK_HINT_ID,
        RegisterFunction::new_async(move |req: hint::PickHintInput| {
            let sx = sx.clone();
            async move {
                let miss = hint::PickHintOutput {
                    hit: false,
                    tag: None,
                    id: None,
                    classes: None,
                    bounds: None,
                };
                // Hover sampling runs at cursor cadence; it never wakes a tab.
                let Some(session) = live_session(&sx, &req.session_id).await? else {
                    return Ok::<_, Error>(miss);
                };
                let backend_id = match crate::session::node_at(&session.page, req.x, req.y).await {
                    Ok(node) => *node.inner(),
                    Err(_) => return Ok::<_, Error>(miss),
                };

                // describeNode and getBoxModel both depend only on
                // backend_id and not on each other; join them so a hint at
                // the 120ms cursor cadence pays one round-trip, not two.
                let (described, box_model) = futures::join!(
                    session.page.execute(
                        cdp_dom::DescribeNodeParams::builder()
                            .backend_node_id(cdp_dom::BackendNodeId::new(backend_id))
                            .build(),
                    ),
                    session.page.execute(
                        cdp_dom::GetBoxModelParams::builder()
                            .backend_node_id(cdp_dom::BackendNodeId::new(backend_id))
                            .build(),
                    ),
                );
                let described =
                    described.map_err(|e| handler_err(format!("describe node failed: {e}")))?;
                let node = &described.node;
                let (id, classes) =
                    crate::session::id_and_classes(node.attributes.as_deref().unwrap_or(&[]), 120);
                let bounds = box_model
                    .ok()
                    .map(|r| crate::session::quad_bounds(&r.model.content));

                Ok::<_, Error>(hint::PickHintOutput {
                    hit: true,
                    tag: Some(node.node_name.to_lowercase()),
                    id,
                    classes,
                    bounds,
                })
            }
        })
        .description(PICK_HINT_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_screencast_start(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SCREENCAST_START_ID,
        RegisterFunction::new_async(move |req: frame::ScreencastStartInput| {
            let sx = sx.clone();
            async move {
                let lease = req.lease().map_err(handler_err)?;
                if let Some(wish) = req.thumbnail().map_err(handler_err)?
                    && let Some(lease) = &lease
                {
                    let tab = get_tab(&sx, &req.session_id).await?;
                    let live = sx.get(&tab.id);
                    let engine = match &live {
                        Some(live) => Some(live.engine()),
                        // Not known now: the renewal tells.
                        None => sx.next_engine(tab.profile_id()),
                    };
                    if engine == Some(crate::config::BrowserEngine::Lightpanda) {
                        return Err(handler_err(
                            "lightpanda draws no pages: a tab of it has no thumbnail",
                        ));
                    }
                    // A viewer has one of the two, the one it asked for last.
                    if let Some(live) = &live {
                        sx.leave_viewer(live, &lease.viewer_id).await;
                    }
                    guard_closed(&sx, &Asking::now(), &tab.id).await?;
                    sx.previews
                        .join(&sx.config.load(), &tab, live.is_some(), lease, wish);
                    return Ok::<_, Error>(pick::AckOutput { ok: true });
                }
                let session = get_session_to_watch(&sx, &req.session_id).await?;
                session.touch();
                let preview = req.preview.unwrap_or(false);
                // Register the viewer as a screencast consumer; the CDP
                // screencast starts on the first consumer (see
                // Sessions::acquire_screencast, which uses every_nth_frame(1)
                // and caps the push rate by time in the pump). A named
                // viewer's repeat only renews its lease.
                let joined = match &lease {
                    Some(lease) => {
                        let joined = sx
                            .join_viewer(&session, lease, preview)
                            .await
                            .map_err(handler_err)?;
                        sx.previews.leave(&session.id, &lease.viewer_id);
                        joined
                    }
                    None => {
                        sx.join_anonymous_viewer(&session, preview)
                            .await
                            .map_err(handler_err)?;
                        true
                    }
                };
                guard_closed(&sx, &Asking::now(), &session.id).await?;
                if !joined {
                    return Ok::<_, Error>(pick::AckOutput { ok: true });
                }
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(SCREENCAST_START_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_screencast_stop(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        SCREENCAST_STOP_ID,
        RegisterFunction::new_async(move |req: frame::ScreencastStopInput| {
            let sx = sx.clone();
            async move {
                guard_closed(&sx, &Asking::now(), &req.session_id).await?;
                let viewer_id = req.viewer_id.as_deref().map(str::trim);
                if let Some(viewer_id) = viewer_id {
                    sx.previews.leave(&req.session_id, viewer_id);
                }
                if let Some(session) = sx.get(&req.session_id) {
                    // Release this viewer; the CDP screencast stops only if
                    // no other consumer (e.g. a recording) remains.
                    let released = match viewer_id {
                        Some(viewer_id) => sx.leave_viewer(&session, viewer_id).await,
                        None => {
                            sx.leave_anonymous_viewer(&session, req.preview.unwrap_or(false))
                                .await
                        }
                    };
                    guard_closed(&sx, &Asking::now(), &session.id).await?;
                    if !released {
                        return Ok::<_, Error>(pick::AckOutput { ok: true });
                    }
                }
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(SCREENCAST_STOP_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_stream(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        STREAM_START_ID,
        RegisterFunction::new_async(move |req: stream::StreamStartInput| {
            let sx = sx.clone();
            async move {
                let request = req.request().map_err(handler_err)?;
                let session = get_session_to_watch(&sx, &req.session_id).await?;
                let offered = sx
                    .stream_start(&session, &request)
                    .await
                    .map_err(handler_err)?;
                if let Err(error) = guard_closed(&sx, &Asking::now(), &session.id).await {
                    sx.stream_stop(&session, &request.viewer_id).await;
                    return Err(error);
                }
                Ok(offered)
            }
        })
        .description(STREAM_START_DESC)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        STREAM_ANSWER_ID,
        RegisterFunction::new_async(move |req: stream::StreamAnswerInput| {
            let sx = sx.clone();
            async move {
                let viewer_id = stream::viewer_id(&req.viewer_id).map_err(handler_err)?;
                let Some(session) = live_session(&sx, &req.session_id).await? else {
                    return Err(handler_err("the tab went to sleep; start the stream again"));
                };
                sx.stream_answer(&session, &viewer_id, &req.sdp)
                    .await
                    .map_err(handler_err)?;
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(STREAM_ANSWER_DESC)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        STREAM_RENEW_ID,
        RegisterFunction::new_async(move |req: stream::StreamRenewInput| {
            let sx = sx.clone();
            async move {
                let viewer_id = stream::viewer_id(&req.viewer_id).map_err(handler_err)?;
                // A renew never wakes a sleeping tab: its stream is gone.
                let alive = match live_session(&sx, &req.session_id).await? {
                    Some(session) => {
                        sx.stream_renew(
                            &session,
                            &viewer_id,
                            req.scale.map(|scale| stream::scale(Some(scale))),
                            stream::lease_ms(req.lease_ms),
                        )
                        .await
                    }
                    None => false,
                };
                Ok::<_, Error>(stream::StreamRenewOutput { alive })
            }
        })
        .description(STREAM_RENEW_DESC)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        STREAM_STOP_ID,
        RegisterFunction::new_async(move |req: stream::StreamStopInput| {
            let sx = sx.clone();
            async move {
                guard_closed(&sx, &Asking::now(), &req.session_id).await?;
                if let (Some(session), Ok(viewer_id)) =
                    (sx.get(&req.session_id), stream::viewer_id(&req.viewer_id))
                {
                    sx.stream_stop(&session, &viewer_id).await;
                }
                Ok::<_, Error>(pick::AckOutput { ok: true })
            }
        })
        .description(STREAM_STOP_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn register_field(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    // None of them brings a sleeping tab back: it has no field.
    let sx = sessions.clone();
    iii.register_function(
        FIELD_GET_ID,
        RegisterFunction::new_async(move |req: field::FieldGetInput| {
            let sx = sx.clone();
            async move {
                let tab = get_tab(&sx, &req.session_id).await?;
                let viewer = viewer_name(req.viewer_id.as_deref())?;
                match sx.get(&req.session_id) {
                    Some(session) => {
                        let result = session.field(&sx.emitter, viewer.as_deref()).await;
                        guard_closed(&sx, &Asking::now(), &session.id).await?;
                        result.map_err(handler_err)
                    }
                    None => Ok(tab.asleep(None, &[])),
                }
            }
        })
        .description(FIELD_GET_DESC)
        // The answer carries what a person writes.
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        FIELD_EDIT_ID,
        on_page(sessions, TYPES, move |req: field::FieldEditInput| {
            let sx = sx.clone();
            async move {
                let tab = get_tab(&sx, &req.session_id).await?;
                let viewer = stream::viewer_id(&req.viewer_id).map_err(handler_err)?;
                let Some(session) = sx.get(&req.session_id) else {
                    return Ok(tab.asleep(Some(&viewer), &req.secret_edits));
                };
                ensure_writable(&session, "browser::field::edit")?;
                session.touch();
                let (field, edits, leave) = (req.field, req.secret_edits, turn::leave());
                let edited = session
                    .edit_field(&sx.emitter, viewer, field, edits, leave)
                    .await;
                guard_closed(&sx, &Asking::now(), &session.id).await?;
                turn::in_its_turn(edited).await
            }
        })
        .description(FIELD_EDIT_DESC)
        // The input carries what a person writes, passwords too.
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
    let sx = sessions.clone();
    iii.register_function(
        FIELD_STEP_ID,
        on_page(sessions, TYPES, move |req: field::FieldStepInput| {
            let sx = sx.clone();
            async move {
                if !field::is_step(req.step) {
                    return Err(handler_err(field::STEPS));
                }
                let tab = get_tab(&sx, &req.session_id).await?;
                let viewer = viewer_name(req.viewer_id.as_deref())?;
                let Some(session) = sx.get(&req.session_id) else {
                    return Ok(tab.asleep(None, &[]));
                };
                ensure_writable(&session, "browser::field::step")?;
                session.touch();
                let (field, step, leave) = (req.field, req.step, turn::leave());
                let stepped = session
                    .step_field(&sx.emitter, viewer.as_deref(), field, step, leave)
                    .await;
                guard_closed(&sx, &Asking::now(), &session.id).await?;
                turn::in_its_turn(stepped).await
            }
        })
        .description(FIELD_STEP_DESC)
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
}

fn register_ask(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    // Whoever observes a tab's questions can answer them: the page's fields are
    // asked about before the first of them.
    let sx = sessions.clone();
    iii.on_observer_added_for(
        crate::events::ON_ASK_EVENT_FN,
        move |observer: iii_sdk::Observer| {
            let sx = sx.clone();
            async move {
                let args = observer.args_value();
                let live = match args.get("session_id").and_then(serde_json::Value::as_str) {
                    Some(id) => sx.get(id).into_iter().collect(),
                    None => sx.live_sessions(),
                };
                let screen = crate::screen::is_a_screens(observer.target());
                let observed = live
                    .iter()
                    .filter(|session| screen || sx.open_to_agents(&session.tab))
                    .map(|session| session.asks_observed(&sx.emitter));
                futures::future::join_all(observed).await;
                Ok::<_, iii_sdk::ObserveRejection>(())
            }
        },
    );
    // None of them brings a sleeping tab back: its page asks nothing.
    let sx = sessions.clone();
    iii.register_function(
        ASK_GET_ID,
        on_page(sessions, READS, move |req: ask::AskGetInput| {
            let sx = sx.clone();
            async move {
                get_tab(&sx, &req.session_id).await?;
                match sx.get(&req.session_id) {
                    Some(session) => {
                        let by = Asking::now();
                        let for_others = by.is_for_others(&sx.iii).await;
                        guard_closed(&sx, &by, &session.id).await?;
                        let answer = session
                            .read_asks(&sx.emitter, for_others, turn::is_by_person())
                            .await;
                        guard_closed(&sx, &by, &session.id).await?;
                        answer.map_err(handler_err)
                    }
                    None => Ok(crate::field::ask::AskEvent {
                        session_id: req.session_id,
                        asks: Vec::new(),
                    }),
                }
            }
        })
        // Observers get a copy of a call: none for what is a person's own.
        .observable(false)
        .description(ASK_GET_DESC),
    );
    let sx = sessions.clone();
    iii.register_function(
        ASK_ANSWER_ID,
        on_page(sessions, ACTS, move |req: ask::AskAnswerInput| {
            let sx = sx.clone();
            async move {
                get_tab(&sx, &req.session_id).await?;
                let Some(session) = sx.get(&req.session_id) else {
                    return Ok(ask::AskAnswerOutput { ok: false });
                };
                ensure_writable(&session, "browser::ask::answer")?;
                if req.secret_answer.holding != Some(true) {
                    turn::person_did(Deed::Touched);
                }
                if !turn::is_by_person()
                    && let Some(time) = session.asks().theirs(Some(&req.ask_id))
                {
                    let words = words::theirs_to_answer(time.as_millis() as i64);
                    return turn::stop(words);
                }
                session.touch();
                let by = Asking::now();
                let for_others = by.is_for_others(&sx.iii).await;
                guard_closed(&sx, &by, &session.id).await?;
                let allowed = || !for_others || sx.open_to_agents(&session.tab);
                let ok = session
                    .answer_ask(&req.ask_id, req.secret_answer, &allowed, turn::by())
                    .await;
                guard_closed(&sx, &by, &session.id).await?;
                ok.map(|ok| ask::AskAnswerOutput { ok })
                    .map_err(handler_err)
            }
        })
        .observable(false)
        .description(ASK_ANSWER_DESC),
    );
    let sx = sessions.clone();
    iii.register_function(
        ASK_FILE_ID,
        on_page(sessions, ACTS, move |req: ask::AskFileInput| {
            let sx = sx.clone();
            async move {
                get_tab(&sx, &req.session_id).await?;
                let Some(session) = sx.get(&req.session_id) else {
                    return Ok(ask::AskAnswerOutput { ok: false });
                };
                ensure_writable(&session, "browser::ask::file")?;
                let by = Asking::now();
                let for_others = by.is_for_others(&sx.iii).await;
                guard_closed(&sx, &by, &session.id).await?;
                let allowed = || !for_others || sx.open_to_agents(&session.tab);
                let ok = session
                    .ask_file(&req.ask_id, req.secret_file, &allowed)
                    .await;
                guard_closed(&sx, &by, &session.id).await?;
                ok.map(|ok| ask::AskAnswerOutput { ok })
                    .map_err(handler_err)
            }
        })
        .observable(false)
        .description(ASK_FILE_DESC)
        .metadata(json!({ "internal": true })),
    );
}

fn viewer_name(raw: Option<&str>) -> Result<Option<String>, Error> {
    raw.map(stream::viewer_id).transpose().map_err(handler_err)
}

/// What a viewer's call for a picture answers. Without one, `frame_seq` stays
/// the viewer's own: it must not take a picture it was not given for seen.
fn pulled_output(
    (width, height): (u32, u32),
    answer: crate::pull::Answer,
    since: Option<u64>,
) -> frame::FrameOutput {
    use crate::pull::Answer;
    match answer {
        Answer::Picture(picture) => {
            let data: &str = picture.frame.data.as_ref();
            frame::FrameOutput {
                frame: Some(data.to_string()),
                width: picture.width(),
                height: picture.height(),
                frame_seq: picture.seq,
                timestamp: picture.timestamp,
                active: true,
                asleep: false,
            }
        }
        Answer::Nothing | Answer::Gone => frame::FrameOutput {
            frame: None,
            width,
            height,
            frame_seq: since.unwrap_or(0),
            timestamp: crate::session::now_ms(),
            active: matches!(answer, Answer::Nothing),
            asleep: false,
        },
    }
}

/// `browser::frame` for one that looks at the tab's thumbnail.
async fn thumbnail(
    sessions: &Sessions,
    req: &frame::FrameInput,
    pull: &frame::PullRequest,
) -> Result<frame::FrameOutput, Error> {
    let tab = get_tab(sessions, &req.session_id).await?;
    let answer = sessions
        .previews
        .pull(&tab, &pull.viewer_id, req.since_frame, pull.wait)
        .await;
    guard_closed(sessions, &Asking::now(), &tab.id).await?;
    let size = match sessions.get(&tab.id) {
        Some(session) => Some(session.viewport()),
        None => sessions.previews.size(&tab.id),
    };
    Ok(frame::FrameOutput {
        // Not one that closed meanwhile.
        asleep: sessions.get(&tab.id).is_none() && sessions.tab(&tab.id).is_some(),
        ..pulled_output(size.unwrap_or_default(), answer, req.since_frame)
    })
}

fn register_frame(iii: &Arc<IIIClient>, sessions: &Arc<Sessions>) {
    let sx = sessions.clone();
    iii.register_function(
        FRAME_ID,
        RegisterFunction::new_async(move |req: frame::FrameInput| {
            let sx = sx.clone();
            async move {
                guard_closed(&sx, &Asking::now(), &req.session_id).await?;
                let pull = req.pull().map_err(handler_err)?;
                if let Some(pull) = &pull
                    && req
                        .preview
                        .unwrap_or_else(|| sx.previews.looks(&req.session_id, &pull.viewer_id))
                {
                    return thumbnail(&sx, &req, pull).await;
                }
                let Some(session) = live_session(&sx, &req.session_id).await? else {
                    return Ok::<_, Error>(frame::FrameOutput {
                        frame: None,
                        width: 0,
                        height: 0,
                        frame_seq: 0,
                        timestamp: 0,
                        active: false,
                        asleep: false,
                    });
                };
                if let Some(pull) = pull {
                    let issued = session.latest_seq();
                    let answer = session
                        .pulls
                        .pull(&pull.viewer_id, req.since_frame, issued, pull.wait)
                        .await;
                    guard_closed(&sx, &Asking::now(), &session.id).await?;
                    return Ok(pulled_output(session.viewport(), answer, req.since_frame));
                }
                let active = session.screencast_on();
                let output = match sx.picture(&session).await {
                    Some(latest) => {
                        let unchanged = req.since_frame == Some(latest.seq);
                        frame::FrameOutput {
                            frame: if unchanged {
                                None
                            } else {
                                let data: &str = latest.frame.data.as_ref();
                                Some(data.to_string())
                            },
                            width: latest.width(),
                            height: latest.height(),
                            frame_seq: latest.seq,
                            timestamp: latest.timestamp,
                            active,
                            asleep: false,
                        }
                    }
                    None => frame::FrameOutput {
                        frame: None,
                        width: 0,
                        height: 0,
                        frame_seq: 0,
                        timestamp: 0,
                        active,
                        asleep: false,
                    },
                };
                guard_closed(&sx, &Asking::now(), &session.id).await?;
                Ok::<_, Error>(output)
            }
        })
        .description(FRAME_DESC)
        .observable(false)
        .metadata(json!({ "internal": true })),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{OriginPolicy, OriginPolicyDecision};

    #[test]
    fn origin_denial_names_the_origin_source_and_permission() {
        let config = WorkerConfig {
            origin_policies: Some(std::collections::BTreeMap::from([(
                "https://x.y".to_string(),
                OriginPolicy {
                    access: Some(OriginPolicyDecision::Deny),
                    ..OriginPolicy::default()
                },
            )])),
            ..WorkerConfig::default()
        };

        assert_eq!(
            check_origin_permission(&config, "https://x.y/path", OriginPermission::Access)
                .unwrap_err(),
            "origin 'https://x.y' is denied by origin_policies (access)"
        );
    }
}
