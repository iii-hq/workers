//! A worker that reads pages for `web::fetch` (`page_reader` in the config).
//!
//! For a page-reading request (`format` is `markdown` or `text`, a GET with
//! no body that follows redirects, without the DOM options, with no headers
//! beyond content negotiation, no URL userinfo, no query unless enabled, and time
//! enough to ask a reader, see [`reader_timeout`]) `web::fetch` first
//! checks the link and any destinations reported in the reply against its
//! address guard. It asks
//! `<page_reader>::web::fetch` with the request's `url`, `format`, `method`
//! and content-negotiation `headers`, the resolved `max_bytes`, the caller's
//! `offset` if any, `fresh: true` on a first window when asked, and the reader's share of `timeout_ms`. The
//! reader answers with a `web::fetch` success envelope (with, under `reader`,
//! what it says of its read), a `timeout` that says it is still working, a
//! failure with its own code, or `{ "pass": true }` for a link it does not read
//! better than a plain fetch. A success is marked `page_reader: true`, since its
//! offsets count in the reader's text, and its `next_offset` is passed on
//! only past the caller's `offset` and when `web` did not cut its body. A
//! pass, any other failure, a failed or late call and a reply that is not an
//! envelope fall through to the stock fetch with the time that is left (all
//! but a pass with `reader_error` beside its answer), but
//! past `offset` 0 all but a pass are an error, since the plain fetch's
//! offsets count another text. A missing reader leaves the stock fetch
//! with `reader_error.error` set to `not_running` on any window.
//! The call to the reader carries the baggage entry [`BAGGAGE_KEY`], which travels
//! down every call made from it; a request that carries it, or whose caller
//! (or that caller's caller) is the reader, is never forwarded.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use iii_helpers::observability::{get_baggage_entry, run_with_baggage};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::WebConfig;
use crate::fetch::{resolve_max_bytes, resolve_timeout};
use crate::schemas::{FetchPayload, PageFormat};
use crate::ssrf::{SsrfPolicy, check_target, parse_target};

/// The baggage entry the call to the reader carries. W3C baggage travels with
/// every call made in its context, across workers and queues, so a request
/// that carries it comes from the reader's own work, however deep.
pub const BAGGAGE_KEY: &str = "iii.web.page_reader";

/// The engine's code for a call to a function no worker serves.
const FUNCTION_NOT_FOUND: &str = "function_not_found";

/// The only headers a forwarded request may carry: content negotiation. Any
/// other header may be a credential for the site (`authorization`, `cookie`,
/// an API key under any name), and goes to the site alone.
const FORWARDED_HEADERS: [&str; 3] = ["accept", "accept-language", "user-agent"];

/// Time kept back from the reader for a stock fetch after a pass: a quarter
/// of the caller's, at least three and at most five seconds. One second of it
/// is kept for the answer to travel back (`ANSWER_SLACK_MS`), so the plain
/// fetch has at least two.
const MIN_RESERVE_MS: u64 = 3_000;
const MAX_RESERVE_MS: u64 = 5_000;

/// The least time a reader is asked with; a shorter request goes to the
/// stock fetch alone.
const MIN_READER_MS: u64 = 1_000;

/// How much earlier than `web`'s deadline the reader is told to answer, so
/// its own `pass` or `timeout` reaches `web` before the call is cut off.
const READER_SLACK_MS: u64 = 300;

/// How much earlier than `timeout_ms` the fetch after a reader ends, so its
/// answer travels back before a caller's call timeout of the same length.
const ANSWER_SLACK_MS: u64 = 1_000;

/// Below this, a stock fetch after a pass is not started: the caller's time
/// is spent.
const MIN_FETCH_MS: u64 = 500;

/// How a caller paging through a reader's text reads on when one window fails.
const READ_ELSE: &str = "If the earlier windows were marked page_reader: true, read again from offset 0 (with the header cache-control: no-cache to read from 0 with the plain fetch alone), since the plain fetch's offsets count another text; if they were not, add cache-control: no-cache and call again with the same offset.";

/// The longest `status_text` or `content_type` a reader may set.
const MAX_FIELD_CHARS: usize = 256;

const TRUNCATED_NOTE: &str =
    "\n\n[Content truncated at max_bytes — the page continues beyond this point]";

/// Calls an iii function: the engine connection in the worker, a stub in tests.
pub trait FunctionCaller: Send + Sync {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::Error>>;
}

impl FunctionCaller for iii_sdk::IIIClient {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::Error>> {
        Box::pin(iii_sdk::IIIClient::call(
            self,
            iii_sdk::CallRequest {
                timeout_ms: Some(timeout_ms),
                ..iii_sdk::CallRequest::new(function_id, payload)
            },
        ))
    }
}

/// Who called `web::fetch`: the caller and the caller's own caller, one
/// level up, as the invocation carries them, and whether the call came from
/// a page reader's work ([`BAGGAGE_KEY`]). The worker names are the engine's;
/// a function id and the baggage are what the calling SDK says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Origin {
    pub callers: Vec<(Option<String>, Option<String>)>,
    pub from_reader: bool,
}

impl Origin {
    /// The callers of the invocation the current task runs for.
    pub fn current() -> Self {
        let from_reader = get_baggage_entry(BAGGAGE_KEY).is_some();
        let Some(caller) = iii_sdk::current_invocation().and_then(|ctx| ctx.caller) else {
            return Origin {
                from_reader,
                ..Origin::default()
            };
        };
        let mut callers = vec![(caller.worker_name, caller.function_id)];
        if let Some(parent) = caller.parent {
            callers.push((parent.worker_name, parent.function_id));
        }
        Origin {
            callers,
            from_reader,
        }
    }

    /// A caller made by `worker` or by one of its functions.
    pub fn by(worker_name: Option<&str>, function_id: Option<&str>) -> Self {
        Origin {
            callers: vec![(worker_name.map(Into::into), function_id.map(Into::into))],
            from_reader: false,
        }
    }

    fn involves(&self, worker: &str) -> bool {
        let prefix = format!("{worker}::");
        self.from_reader
            || self.callers.iter().any(|(name, function)| {
                name.as_deref() == Some(worker)
                    || function
                        .as_deref()
                        .is_some_and(|id| id.starts_with(&prefix))
            })
    }
}

/// What the page reader made of a request.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The envelope to return to the caller.
    Answer(Value),
    /// Fetch as usual; with the reader asked, within the time that is left,
    /// and, when it failed rather than passed, why: `{ error, message }`, set
    /// on the answer as `reader_error`, a key the stock fetch never sets.
    Stock {
        timeout_ms: Option<u64>,
        reader_error: Option<Value>,
    },
}

const STOCK: Outcome = Outcome::Stock {
    timeout_ms: None,
    reader_error: None,
};

/// Whether a request is one a page reader is asked about.
fn applies(p: &FetchPayload, allow_query: bool) -> bool {
    matches!(p.format, Some(PageFormat::Markdown | PageFormat::Text))
        && p.normalized_method() == "GET"
        && p.body.is_none()
        && p.json.is_none()
        && p.follow_redirects != Some(false)
        && p.content_filter.is_none()
        && p.target_elements.as_ref().is_none_or(Vec::is_empty)
        && p.excluded_tags.as_ref().is_none_or(Vec::is_empty)
        && p.include_links != Some(true)
        && p.include_media != Some(true)
        && p.headers.as_ref().is_none_or(|h| {
            h.keys()
                .all(|k| FORWARDED_HEADERS.contains(&k.to_ascii_lowercase().as_str()))
        })
        && url::Url::parse(&p.url).is_ok_and(|u| {
            u.username().is_empty()
                && u.password().is_none()
                && (allow_query || u.query().is_none())
        })
}

pub fn function_id(worker: &str) -> String {
    format!("{worker}::web::fetch")
}

/// The reader's share of the caller's time; `None` when what is left after
/// the reserve is too short to ask a reader at all: under a second and the
/// 300 ms the reader is told to keep. The address check comes out of it too.
pub fn reader_timeout(timeout_ms: u64) -> Option<u64> {
    let reserve = (timeout_ms / 4).clamp(MIN_RESERVE_MS, MAX_RESERVE_MS);
    timeout_ms
        .checked_sub(reserve)
        .filter(|ms| *ms >= MIN_READER_MS + READER_SLACK_MS)
}

/// Ask the configured page reader about a request, which already passed
/// `FetchPayload::validate`.
pub async fn read(
    caller: &dyn FunctionCaller,
    p: &FetchPayload,
    cfg: &WebConfig,
    origin: &Origin,
) -> Outcome {
    if cfg.page_reader.is_none() || origin.from_reader || !applies(p, cfg.page_reader_allow_query) {
        return STOCK;
    }
    let timeout_ms = resolve_timeout(p, cfg);
    let Some(share) = reader_timeout(timeout_ms) else {
        return STOCK;
    };
    let worker = match cfg.reader_name() {
        Ok(Some(name)) if !origin.involves(name) => name,
        Ok(_) => return STOCK,
        Err(message) => {
            return Outcome::Stock {
                timeout_ms: None,
                reader_error: Some(reader_error("invalid_page_reader", message)),
            };
        }
    };
    let started = Instant::now();
    // The address guard runs here first, so a link web::fetch would refuse
    // never reaches the reader and fails exactly as it would without one.
    let mut target = match parse_target(&p.url) {
        Ok(t) => t,
        Err(e) => return Outcome::Answer(error("invalid_url", e)),
    };
    // A fragment never goes on the HTTP request and can contain private state.
    target.url.set_fragment(None);
    let policy = SsrfPolicy {
        allow_loopback: cfg.allow_loopback,
    };
    if let Err(rej) = check_target(&target, &policy).await {
        return Outcome::Answer(error(rej.code, rej.message));
    }

    // The address check is charged to the caller's time like the rest.
    let checked = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    // Too little time to ask a reader: the plain fetch, exactly as without one.
    // The share is the caller's `timeout_ms` less the reserve, and the
    // address check comes out of it.
    let reader_ms = share.saturating_sub(checked);
    if reader_ms < MIN_READER_MS + READER_SLACK_MS {
        return STOCK;
    }
    let max_bytes = resolve_max_bytes(p, cfg);
    // What a reader is given, and nothing else of the caller's: an option a
    // caller adds never reaches the reader.
    let mut payload = json!({
        // The link as web parsed and checked it, not the caller's string,
        // which another URL parser could read as another host.
        "url": target.url.as_str(),
        "format": match p.format {
            Some(PageFormat::Text) => "text",
            _ => "markdown",
        },
        "method": "GET",
        "timeout_ms": reader_ms.saturating_sub(READER_SLACK_MS),
        "max_bytes": max_bytes,
    });
    if let Some(headers) = p.headers.as_ref().filter(|h| !h.is_empty()) {
        payload["headers"] = json!(headers);
    }
    if let Some(offset) = p.offset {
        payload["offset"] = json!(offset);
    }
    // Only a first window reads again: a later one keeps to the text the
    // first came from.
    if p.fresh == Some(Value::Bool(true)) && p.offset.is_none_or(|at| at == 0) {
        payload["fresh"] = json!(true);
    }

    let id = function_id(worker);
    let mut passed = false;
    let mut late = false;
    // Added to the caller's baggage, which the reader's work keeps carrying.
    // The envelope to return, if any, and why the reader did not answer
    // when it failed rather than passed.
    let (answered, failed) = match run_with_baggage(
        &[(BAGGAGE_KEY, worker)],
        caller.call(&id, payload, reader_ms),
    )
    .await
    {
        Ok(reply) => {
            reached(&id);
            passed = reply.get("pass").and_then(Value::as_bool) == Some(true);
            let said = said_why(&reply);
            let left = Duration::from_millis(timeout_ms.saturating_sub(ANSWER_SLACK_MS))
                .saturating_sub(started.elapsed());
            let Ok(answer) = tokio::time::timeout(left, accept(reply, max_bytes, &policy)).await
            else {
                return Outcome::Answer(error(
                    "timeout",
                    "Timed out checking page reader destinations.",
                ));
            };
            // A reply that is neither an answer nor a pass is a failure.
            let why = (answer.is_none() && !passed).then(|| {
                said.unwrap_or_else(|| {
                    reader_error("failed", "the page reader's answer was not usable")
                })
            });
            (answer, why)
        }
        Err(iii_sdk::Error::Remote { code, message, .. })
            if code.eq_ignore_ascii_case(FUNCTION_NOT_FOUND) && names_function(&message, &id) =>
        {
            // No reader ran. Keep the plain fetch's full timeout on every hop.
            warn_not_running(&id, &message);
            return Outcome::Stock {
                timeout_ms: None,
                reader_error: Some(reader_error(
                    "not_running",
                    &format!(
                        "Start the configured reader {worker} or correct the page_reader setting."
                    ),
                )),
            };
        }
        Err(iii_sdk::Error::Timeout) => {
            tracing::warn!(reader = %id, reader_ms, "page reader did not answer in time; fetching as usual");
            late = true;
            (
                None,
                Some(reader_error(
                    "timeout",
                    "the page reader did not answer in time",
                )),
            )
        }
        Err(e) => {
            // A reader that answered with an error is running; web's own
            // connection failing says nothing about it.
            if matches!(e, iii_sdk::Error::Remote { .. }) {
                reached(&id);
            }
            tracing::warn!(reader = %id, error = %e, "page reader failed; fetching as usual");
            (
                None,
                Some(reader_error("failed", "the call to the page reader failed")),
            )
        }
    };
    if let Some(mut envelope) = answered {
        tracing::debug!(reader = %id, ok = %envelope["ok"], "page reader answered");
        // A place to read on from only where one was asked for, and only
        // further on: a caller following it always moves forward.
        let onward = envelope["next_offset"]
            .as_u64()
            .zip(p.offset)
            .is_some_and(|(next, at)| next > at);
        if !onward && let Some(o) = envelope.as_object_mut() {
            o.remove("next_offset");
        }
        return Outcome::Answer(envelope);
    }
    // Past the first window, a reader that failed, ran late or answered with
    // no envelope leaves an error, not the plain fetch: the plain fetch's
    // offsets count another text than the reader's earlier windows. A pass
    // says the reader does not read such a request, so the earlier windows
    // were the plain fetch's too.
    if !passed && p.offset.is_some_and(|at| at > 0) {
        return Outcome::Answer(if late {
            error(
                "timeout",
                format!(
                    "the page reader did not answer in time (raise timeout_ms). Call again with the same offset; if it is late again: {READ_ELSE}"
                ),
            )
        } else {
            error(
                "transport_error",
                format!("the page reader did not read this window. {READ_ELSE}"),
            )
        });
    }
    // Ends a little before `timeout_ms`, so the answer reaches a caller
    // whose own call timeout is `timeout_ms` too (the SDKs' default 30 s).
    let spent = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let left = timeout_ms.saturating_sub(spent.saturating_add(ANSWER_SLACK_MS));
    if left < MIN_FETCH_MS {
        let mut late = error(
            "timeout",
            format!("request timed out after {timeout_ms}ms (raise timeout_ms)"),
        );
        if let Some(why) = failed {
            late["reader_error"] = why;
        }
        return Outcome::Answer(late);
    }
    Outcome::Stock {
        timeout_ms: Some(left),
        reader_error: failed,
    }
}

/// The reader last found not running, so that is said once per outage, not
/// on every page read; cleared when a call reaches it again.
static NOT_RUNNING: Mutex<Option<String>> = Mutex::new(None);

fn warn_not_running(id: &str, engine_said: &str) {
    let mut down = NOT_RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if down.as_deref() != Some(id) {
        // The engine's own words name the namespaces a function of that id
        // is registered in, when it is in another one.
        tracing::warn!(reader = %id, engine = %engine_said, "no worker serves the page reader; fetching as usual");
        *down = Some(id.to_string());
    }
}

/// A call reached a reader: whatever it answered, the one last found not
/// running is no longer remembered, so its next outage is said again.
fn reached(id: &str) {
    let mut down = NOT_RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(was) = down.take()
        && was == id
    {
        tracing::info!(reader = %id, "the page reader answers again");
    }
}

/// Whether an engine `function_not_found` message names `function_id` as a
/// whole word, not a function whose id merely ends with it.
fn names_function(message: &str, function_id: &str) -> bool {
    message
        .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`'))
        .any(|word| word.trim_end_matches(['.', ',', ':', ';']) == function_id)
}

/// A reader's success, as far as it is passed on. Fields of another type
/// make the reply unusable; fields not listed are dropped.
#[derive(Deserialize)]
struct Success {
    status: u16,
    #[serde(default)]
    status_text: Option<String>,
    body: String,
    #[serde(default)]
    content_type: Option<String>,
    #[serde(default)]
    transformed: Option<String>,
    #[serde(default)]
    bytes_truncated: Option<bool>,
    #[serde(default)]
    redirect_chain: Option<Vec<String>>,
    #[serde(default)]
    final_url: Option<String>,
    #[serde(default)]
    next_offset: Option<u64>,
    /// What the reader says of what it read; see [`details`].
    #[serde(default)]
    reader: Option<Value>,
}

#[derive(Deserialize)]
struct Failure {
    error: String,
    #[serde(default)]
    message: Option<String>,
}

/// Turn a reader's reply into the envelope returned to the caller, or `None`
/// to fetch as usual (a pass, or a reply that is not an envelope).
async fn accept(reply: Value, max_bytes: u64, policy: &SsrfPolicy) -> Option<Value> {
    if reply.get("pass").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    match reply.get("ok").and_then(Value::as_bool) {
        Some(true) => match serde_json::from_value::<Success>(reply) {
            Ok(s) if !(100..600).contains(&s.status) => malformed(&"invalid status"),
            Ok(s) if !s.allowed_destinations(policy).await => Some(error(
                "blocked_host",
                "The page reader reported a destination Web could not verify.",
            )),
            Ok(s) => Some(success(s, max_bytes)),
            Err(e) => malformed(&e),
        },
        Some(false) => match serde_json::from_value::<Failure>(reply) {
            Ok(f) if f.error == "timeout" => Some(still_reading(f)),
            Ok(f) => {
                tracing::debug!(error = %f.error, "page reader could not read it; fetching as usual");
                None
            }
            Err(e) => malformed(&e),
        },
        None => malformed(&"no boolean `ok`"),
    }
}

impl Success {
    // Check the full report, even a final URL without a chain. Never turn
    // an unchecked suffix into an apparently safe, truncated redirect list.
    async fn allowed_destinations(&self, policy: &SsrfPolicy) -> bool {
        let chain = self.redirect_chain.as_deref().unwrap_or_default();
        if chain.len() > MAX_CHAIN {
            return false;
        }
        for url in chain.iter().chain(&self.final_url) {
            if url.chars().nth(2048).is_some() {
                return false;
            }
            let Ok(target) = parse_target(url) else {
                return false;
            };
            if check_target(&target, policy).await.is_err() {
                return false;
            }
        }
        true
    }
}

fn success(s: Success, max_bytes: u64) -> Value {
    // The body first, held to `max_bytes` as without an account, so a reader
    // that fills it keeps its `next_offset`; what the reader says of its read
    // takes what the body leaves.
    let (body, cut) = cap(&s.body, max_bytes);
    let left = max_bytes.saturating_sub(u64::try_from(body.len()).unwrap_or(u64::MAX));
    let read = s
        .reader
        .as_ref()
        .and_then(details)
        .and_then(|r| fit_details(r, left));
    let status_text = s.status_text.map(|t| short(&t)).unwrap_or_else(|| {
        reqwest::StatusCode::from_u16(s.status)
            .ok()
            .and_then(|c| c.canonical_reason())
            .unwrap_or("")
            .to_string()
    });
    // The reader's answer is not the site's: no response headers are passed on.
    let mut out = json!({
        "ok": true,
        "status": s.status,
        "status_text": status_text,
        "headers": {},
        "body": body,
        "response_format": "text",
        // A reader that says where its text goes on has cut it, whether it said so or not.
        "bytes_truncated": cut || s.bytes_truncated.unwrap_or(false) || s.next_offset.is_some(),
        "page_reader": true,
    });
    if let Some(ct) = s.content_type {
        // The bare media type, as stock reports it.
        let mime = ct.split(';').next().unwrap_or("").trim().to_lowercase();
        if !mime.is_empty() {
            out["content_type"] = json!(short(&mime));
        }
    }
    if let Some(t) = s.transformed.filter(|t| t == "markdown" || t == "text") {
        out["transformed"] = json!(t);
    }
    // Where the reader's text goes on, in its own text; a body web had to
    // cut has no such place, and says only that it was cut.
    if let Some(next) = s.next_offset.filter(|_| !cut) {
        out["next_offset"] = json!(next);
    }
    if let Some(read) = read {
        out["reader"] = read;
    }
    if let Some(chain) = s.redirect_chain.filter(|c| !c.is_empty()) {
        out["redirect_chain"] = json!(chain);
        if let Some(url) = s.final_url {
            out["final_url"] = json!(url);
        }
    }
    out
}

/// The most redirects a reader may report.
const MAX_CHAIN: usize = 20;

/// The most warnings a reader may pass on, and the longest one.
const MAX_WARNINGS: usize = 20;
const MAX_WARNING_CHARS: usize = 1_024;

/// The longest error code of a reader's failure.
const MAX_CODE_CHARS: usize = 64;

/// What a reader says of what it read, passed on under `reader`: only these
/// fields, each of its type and cut to size; any other, or one of another
/// type, is dropped. `None` when nothing is left.
fn details(v: &Value) -> Option<Value> {
    let mut out = serde_json::Map::new();
    for key in ["kind", "site", "author", "published"] {
        if let Some(text) = v.get(key).and_then(Value::as_str) {
            out.insert(key.into(), json!(short(text)));
        }
    }
    // As the reader wrote it (754 stays 754), when it is a length at all.
    if let Some(seconds) = v
        .get("duration_seconds")
        .filter(|n| n.as_f64().is_some_and(|s| s.is_finite() && s >= 0.0))
    {
        out.insert("duration_seconds".into(), seconds.clone());
    }
    for key in ["complete", "paywalled"] {
        if let Some(flag) = v.get(key).and_then(Value::as_bool) {
            out.insert(key.into(), json!(flag));
        }
    }
    if let Some(warnings) = v.get("warnings").and_then(Value::as_array) {
        let kept: Vec<String> = warnings
            .iter()
            .filter_map(Value::as_str)
            .take(MAX_WARNINGS)
            .map(|w| w.chars().take(MAX_WARNING_CHARS).collect())
            .collect();
        out.insert("warnings".into(), json!(kept));
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// A reader's account as it fits the `room` the body left of `max_bytes`:
/// whole, else without its warnings (the body's heading may still have
/// them), else left out.
fn fit_details(mut read: Value, room: u64) -> Option<Value> {
    if json_bytes(&read) <= room {
        return Some(read);
    }
    if let Some(warnings) = read.get_mut("warnings") {
        *warnings = json!([]);
    }
    (json_bytes(&read) <= room).then_some(read)
}

/// The bytes a value takes as JSON.
fn json_bytes(v: &Value) -> u64 {
    u64::try_from(v.to_string().len()).unwrap_or(u64::MAX)
}

/// What a reader's failure says of itself: its own non-empty code (cut to
/// size) and message, for a `{ ok: false, error }` other than `timeout`.
/// `None` for anything else; [`read`] calls a reply that is neither an
/// answer nor a pass a failure of its own.
fn said_why(reply: &Value) -> Option<Value> {
    if reply.get("ok").and_then(Value::as_bool) != Some(false) {
        return None;
    }
    // The same typed parse `accept` uses: a failure of another shape (a
    // message that is not a string, say) is not usable, and says nothing.
    let failure = Failure::deserialize(reply).ok()?;
    if failure.error.is_empty() || failure.error == "timeout" {
        return None;
    }
    Some(json!({
        "error": failure.error.chars().take(MAX_CODE_CHARS).collect::<String>(),
        "message": failure.message.as_deref().map(short).unwrap_or_default(),
    }))
}

fn reader_error(code: &str, message: &str) -> Value {
    json!({ "error": code, "message": message })
}

fn short(text: &str) -> String {
    text.chars().take(MAX_FIELD_CHARS).collect()
}

/// Only `timeout` (still reading: call again) is passed on. Any other
/// failure falls back to the stock fetch, which may read what the reader
/// could not.
fn still_reading(f: Failure) -> Value {
    let message = f
        .message
        .map(|m| short(&m))
        .unwrap_or_else(|| "the page reader is still reading: call again".to_string());
    error("timeout", message)
}

fn malformed(why: &dyn std::fmt::Display) -> Option<Value> {
    tracing::warn!(%why, "page reader reply is not a web::fetch envelope; fetching as usual");
    None
}

/// Hold a body to `max_bytes`, cut on a character boundary, with the note
/// page-reading mode adds when it truncates text.
fn cap(body: &str, max_bytes: u64) -> (String, bool) {
    let max = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    // One whole character is kept as it is, as `web`'s own windows keep it,
    // so a window narrower than a character still moves the reading on.
    if body.len() <= max || body.chars().nth(1).is_none() {
        return (body.to_string(), false);
    }
    // The note goes inside the limit, as the text before it does; where the
    // limit is too small for it, the text alone is cut, and `bytes_truncated`
    // says so.
    let note = if max > TRUNCATED_NOTE.len() {
        TRUNCATED_NOTE
    } else {
        ""
    };
    let mut end = max.saturating_sub(note.len());
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    // Never nothing: the first character whole, as `web`'s own windows keep
    // it, and then no note, which would not fit beside it.
    if end == 0 {
        let first = body.chars().next().map_or(0, char::len_utf8);
        return (body[..first].to_string(), true);
    }
    (format!("{}{note}", &body[..end]), true)
}

fn error(code: &str, message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": code, "message": message.into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(j: Value) -> FetchPayload {
        serde_json::from_value(j).unwrap()
    }

    #[test]
    fn applies_only_to_plain_page_reading_gets() {
        let applies = |request: &FetchPayload| super::applies(request, false);
        let url = "https://x.test/";
        assert!(applies(&p(json!({ "url": url, "format": "markdown" }))));
        assert!(applies(&p(
            json!({ "url": url, "format": "text", "method": "get" })
        )));
        assert!(applies(&p(
            json!({ "url": url, "format": "markdown", "headers": { "accept-language": "de" } })
        )));
        for not in [
            json!({ "url": url }),
            json!({ "url": url, "response_format": "base64" }),
            json!({ "url": url, "format": "html" }),
            json!({ "url": url, "format": "markdown", "method": "POST" }),
            json!({ "url": url, "format": "markdown", "body": "x" }),
            json!({ "url": url, "format": "markdown", "json": {} }),
            json!({ "url": url, "format": "markdown", "follow_redirects": false }),
            json!({ "url": url, "format": "markdown", "include_links": true }),
            json!({ "url": url, "format": "markdown", "include_media": true }),
            json!({ "url": url, "format": "markdown", "target_elements": ["main"] }),
            json!({ "url": url, "format": "markdown", "excluded_tags": ["nav"] }),
            json!({ "url": url, "format": "markdown", "content_filter": { "type": "pruning" } }),
            json!({ "url": url, "format": "markdown", "headers": { "Authorization": "Bearer t" } }),
            json!({ "url": url, "format": "markdown", "headers": { "cookie": "s=1" } }),
            json!({ "url": url, "format": "markdown", "headers": { "x-api-key": "k" } }),
            json!({ "url": "https://user:pw@x.test/", "format": "markdown" }),
        ] {
            assert!(!applies(&p(not.clone())), "{not}");
        }
    }

    #[test]
    fn the_reader_gets_most_of_the_time() {
        assert_eq!(reader_timeout(30_000), Some(25_000));
        assert_eq!(reader_timeout(120_000), Some(115_000));
        // At least three seconds stay: two for a stock fetch after a pass,
        // one for the answer to travel back.
        assert_eq!(reader_timeout(5_000), Some(2_000));
        assert_eq!(reader_timeout(4_300), Some(1_300));
        assert_eq!(reader_timeout(4_000), None);
        assert_eq!(reader_timeout(3_500), None);
    }

    #[test]
    fn a_function_is_named_as_a_whole_word() {
        let id = "example-reader::web::fetch";
        assert!(names_function(
            "Function example-reader::web::fetch not found",
            id
        ));
        assert!(names_function(
            "function 'example-reader::web::fetch' not found.",
            id
        ));
        assert!(!names_function(
            "Function other-example-reader::web::fetch not found",
            id
        ));
    }

    #[test]
    fn the_reader_itself_is_recognised() {
        assert!(Origin::by(Some("example-reader"), None).involves("example-reader"));
        assert!(Origin::by(None, Some("example-reader::web::fetch")).involves("example-reader"));
        // A worker the reader called, calling web::fetch in turn.
        let through = Origin {
            callers: vec![
                (Some("converter".into()), Some("converter::run".into())),
                (
                    Some("example-reader".into()),
                    Some("example-reader::web::fetch".into()),
                ),
            ],
            from_reader: false,
        };
        assert!(through.involves("example-reader"));
        // Deeper than that, the baggage the call to the reader carries.
        let deep = Origin {
            callers: vec![(Some("agent".into()), Some("agent::turn".into()))],
            from_reader: true,
        };
        assert!(deep.involves("example-reader"));
        assert!(
            !Origin::by(Some("example-reader-two"), Some("example-readers::x"))
                .involves("example-reader")
        );
        assert!(!Origin::default().involves("example-reader"));
    }

    const LOCAL: SsrfPolicy = SsrfPolicy {
        allow_loopback: true,
    };

    #[tokio::test]
    async fn reader_reports_respect_the_loopback_policy() {
        let reply = json!({
            "ok": true, "status": 200, "body": "read",
            "redirect_chain": ["http://localhost/start"], "final_url": "http://[::1]/end"
        });
        let allowed = accept(reply.clone(), 100, &LOCAL).await.unwrap();
        assert_eq!(allowed["final_url"], "http://[::1]/end");
        let restricted = SsrfPolicy {
            allow_loopback: false,
        };
        let refused = accept(reply, 100, &restricted).await.unwrap();
        assert_eq!(refused["error"], "blocked_host");
        assert!(refused.get("body").is_none());
    }

    #[tokio::test]
    async fn a_pass_or_a_shapeless_reply_fetches_as_usual() {
        for reply in [
            json!({ "pass": true }),
            json!("text"),
            json!({ "body": "x" }),
            json!({ "ok": true, "status": 200 }),
            json!({ "ok": true, "status": 999, "body": "x" }),
            json!({ "ok": false, "error": "nope" }),
            json!({ "ok": false, "error": "transport_error" }),
            json!({ "ok": true, "status": 200, "body": "x", "redirect_chain": "nope" }),
        ] {
            assert_eq!(accept(reply.clone(), 100, &LOCAL).await, None, "{reply}");
        }
    }

    #[tokio::test]
    async fn a_success_keeps_envelope_keys_and_drops_the_rest() {
        let out = accept(
            json!({
                "ok": true, "status": 200, "body": "# Title", "content_type": "application/pdf",
                "transformed": "markdown", "title": "dropped", "response_format": "base64",
                "links": { "internal": [] }, "media": {}, "headers": { "x-made-up": "1" }
            }),
            100,
            &LOCAL,
        )
        .await
        .unwrap();
        assert_eq!(out["body"], "# Title");
        assert_eq!(out["status_text"], "OK");
        assert_eq!(out["content_type"], "application/pdf");
        assert_eq!(out["transformed"], "markdown");
        assert_eq!(out["response_format"], "text");
        assert_eq!(out["bytes_truncated"], false);
        assert_eq!(out["headers"], json!({}));
        for dropped in ["title", "links", "media", "redirect_chain"] {
            assert!(out.get(dropped).is_none(), "{dropped}");
        }
        let odd = accept(
            json!({
                "ok": true, "status": 200, "body": "x", "transformed": "pdf",
                "content_type": "Text/Markdown; charset=utf-8", "status_text": "x".repeat(1000),
                "redirect_chain": vec!["http://[::1]/a"; 20], "final_url": "http://[::1]/b"
            }),
            100,
            &LOCAL,
        )
        .await
        .unwrap();
        assert!(odd.get("transformed").is_none());
        assert_eq!(odd["content_type"], "text/markdown");
        assert_eq!(odd["status_text"].as_str().unwrap().len(), 256);
        assert_eq!(odd["redirect_chain"].as_array().unwrap().len(), 20);
        assert_eq!(odd["final_url"], "http://[::1]/b");
    }

    #[tokio::test]
    async fn a_long_body_is_held_to_max_bytes_on_a_char_boundary_note_and_all() {
        let out = accept(
            json!({ "ok": true, "status": 200, "body": "aé".repeat(100) }),
            100,
            &LOCAL,
        )
        .await
        .unwrap();
        let body = out["body"].as_str().unwrap();
        assert!(body.starts_with("aéa"));
        assert!(body.ends_with("beyond this point]"));
        assert!(body.len() <= 100, "{}", body.len());
        assert_eq!(out["bytes_truncated"], true);
        // A reader that says its text goes on has cut it, flag or not.
        let more = accept(
            json!({ "ok": true, "status": 200, "body": "part", "next_offset": 4 }),
            100,
            &LOCAL,
        )
        .await
        .unwrap();
        assert_eq!(more["bytes_truncated"], true);
    }

    #[tokio::test]
    async fn still_reading_is_passed_on() {
        let out = accept(
            json!({ "ok": false, "error": "timeout", "message": "still reading" }),
            1,
            &LOCAL,
        )
        .await
        .unwrap();
        assert_eq!(
            out,
            json!({ "ok": false, "error": "timeout", "message": "still reading" })
        );
    }
}
