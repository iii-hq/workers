//! `browser::crawl` — breadth-first crawl from one or more start
//! URLs, extracting per page and handing every result to an `emit` callback
//! (crawl.py:73-190); `net::op_crawl` routes them to `crawl_feed`.
//!
//! The frontier walk is parameterised over the fetch step, so the whole
//! algorithm — ordering, dedup, the depth and page caps, per-page error
//! isolation — is testable against a canned link graph with no network and no
//! browser. Only the closure passed in at registration does I/O.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use futures::stream::{FuturesUnordered, StreamExt};
use serde_json::{Value, json};
use url::Position;

use crate::config::SecurityMode;
use crate::scrapling::dom;
use crate::scrapling::fetch::{MAX_BODY_BYTES, REDIRECT_REFUSED, RedirectCheck};
use crate::scrapling::markdown;
use crate::scrapling::page::{PageData, serialize_page};
use crate::scrapling::robots::{self, Robots};

/// The RPC response carries only a sample; the full set is retained by
/// `crawl_feed` for `browser::crawl::items`.
const SAMPLE_MAX: usize = 10;
/// Ceiling on the per-page politeness delay (see the note where it is read).
const MAX_DOWNLOAD_DELAY_SECS: f64 = 300.0;
/// Spec rule 17: `robots_skipped` lists at most this many URLs.
const ROBOTS_SKIPPED_MAX: usize = 100;
/// Spec rule 20: robots.txt requests per crawl.
const MAX_ROBOTS_ORIGINS: usize = 50;
/// A longer `<base href>` is ignored: each link and canonical tag of the page would copy or parse it.
const MAX_BASE_BYTES: usize = 2_048;
const PATH_PATTERN_SIZE_LIMIT: usize = 256 * 1024;
const PATH_PATTERN_NEST_LIMIT: u32 = 50;

#[derive(Debug)]
pub struct CrawlOpts {
    pub start_urls: Vec<String>,
    pub fetcher: String,
    pub allowed_domains: Vec<String>,
    pub same_domain: bool,
    pub ignore_robots: bool,
    pub include_subdomains: bool,
    pub include_paths: regex::bytes::RegexSet,
    pub exclude_paths: regex::bytes::RegexSet,
    pub max_pages: i64,
    pub max_depth: i64,
    pub concurrency: usize,
    pub download_delay: Duration,
    /// Deprecated and ignored: only echoed back as `stream.name` in the
    /// response for callers that still read it. Nothing is written to a
    /// stream.
    pub stream_name: Value,
}

impl CrawlOpts {
    /// Defaults are crawl.py's, which are hardcoded there rather than
    /// configurable: 20 pages, depth 2, same-domain on, no delay.
    pub fn from_payload(payload: &Value, max_concurrency: usize) -> Result<Self, String> {
        Self::from_payload_for_mode(payload, max_concurrency, SecurityMode::Safe)
    }

    pub fn from_payload_for_mode(
        payload: &Value,
        max_concurrency: usize,
        mode: SecurityMode,
    ) -> Result<Self, String> {
        let mut start_urls = crawl_strings(payload.get("start_urls"), "decode")?;
        if start_urls.is_empty()
            && let Some(value) = payload.get("url").filter(|value| json_truthy(value))
        {
            if let Some(url) = value.as_str() {
                start_urls.push(url.to_string());
            } else {
                return Err(format!(
                    "'{}' object has no attribute 'decode'",
                    python_type(value)
                ));
            }
        }
        if start_urls.is_empty() {
            return Err("provide `start_urls`".to_string());
        }
        let fetcher = match payload.get("fetcher") {
            None => "http".to_string(),
            Some(Value::String(value)) => value.clone(),
            Some(value) => {
                return Err(format!(
                    "unknown fetcher: {} (use http|stealthy|dynamic)",
                    python_repr(value)
                ));
            }
        };
        if !matches!(fetcher.as_str(), "http" | "stealthy" | "dynamic") {
            return Err(format!(
                "unknown fetcher: {fetcher} (use http|stealthy|dynamic)"
            ));
        }
        let concurrency_ceiling = max_concurrency.max(1).min(i64::MAX as usize) as i64;
        Ok(Self {
            start_urls,
            fetcher,
            allowed_domains: crawl_strings(payload.get("allowed_domains"), "lower")?
                .into_iter()
                // Normalize to the same punycode form host_of/normalize_link
                // produce, so an IDN allow-entry matches IDN candidate hosts.
                .map(|value| ascii_host(&value))
                .collect(),
            same_domain: payload.get("same_domain").is_none_or(json_truthy),
            ignore_robots: payload.get("ignore_robots").is_some_and(json_truthy),
            include_subdomains: payload
                .get("include_subdomains")
                .filter(|value| !value.is_null())
                .is_none_or(json_truthy),
            include_paths: path_patterns(payload, "include_paths")?,
            exclude_paths: path_patterns(payload, "exclude_paths")?,
            max_pages: python_int(payload, "max_pages", 20)?,
            max_depth: python_int(payload, "max_depth", 2)?,
            // The caller may ask for less, never for more than the server cap.
            concurrency: python_int(payload, "concurrency", concurrency_ceiling)?
                .clamp(1, concurrency_ceiling) as usize,
            // Clamped for the same reason the fetch timeouts are:
            // `from_secs_f64` panics on an unrepresentable value, and a panic
            // in a detached handler drops the invocation and hangs the caller.
            download_delay: crawl_delay(payload.get("download_delay"), mode)?,
            stream_name: payload
                .get("stream_name")
                .filter(|value| json_truthy(value))
                .cloned()
                .unwrap_or_else(|| json!("browser::crawl")),
        })
    }
}

fn python_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(value) if value.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub(crate) fn python_repr(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(value) => format!("'{value}'"),
        Value::Number(value) => value.to_string(),
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(python_repr)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(values) => format!(
            "{{{}}}",
            values
                .iter()
                .map(|(key, value)| format!("'{key}': {}", python_repr(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn crawl_strings(value: Option<&Value>, method: &str) -> Result<Vec<String>, String> {
    let Some(value) = value.filter(|value| json_truthy(value)) else {
        return Ok(Vec::new());
    };
    let values = match value {
        Value::String(value) => return Ok(value.chars().map(String::from).collect()),
        Value::Array(values) => values
            .iter()
            .map(|value| {
                value.as_str().map(str::to_string).ok_or_else(|| {
                    format!(
                        "'{}' object has no attribute '{method}'",
                        python_type(value)
                    )
                })
            })
            .collect(),
        Value::Object(values) => Ok(values.keys().cloned().collect()),
        _ => Err(format!("'{}' object is not iterable", python_type(value))),
    }?;
    Ok(values)
}

fn path_patterns(payload: &Value, key: &str) -> Result<regex::bytes::RegexSet, String> {
    let patterns = match payload.get(key) {
        None | Some(Value::Null) => return Ok(regex::bytes::RegexSet::empty()),
        Some(Value::Array(values)) => values.iter().map(Value::as_str).collect::<Option<Vec<_>>>(),
        Some(_) => None,
    }
    .ok_or_else(|| format!("`{key}` must be an array of strings"))?;
    // The caps bound what an untrusted pattern list can cost.
    regex::bytes::RegexSetBuilder::new(patterns)
        .unicode(false)
        .size_limit(PATH_PATTERN_SIZE_LIMIT)
        .dfa_size_limit(PATH_PATTERN_SIZE_LIMIT)
        .nest_limit(PATH_PATTERN_NEST_LIMIT)
        .build()
        .map_err(|e| format!("invalid `{key}`: {e}"))
}

fn python_int(payload: &Value, key: &str, default: i64) -> Result<i64, String> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(i64::from(*value)),
        Some(Value::Number(value)) => Ok(value
            .as_i64()
            .or_else(|| {
                value
                    .as_u64()
                    .map(|value| value.min(i64::MAX as u64) as i64)
            })
            .or_else(|| value.as_f64().map(|value| value as i64))
            .unwrap_or(default)),
        Some(Value::String(value)) => value
            .trim()
            .parse()
            .map_err(|_| format!("invalid literal for int() with base 10: '{}'", value)),
        Some(value) => Err(format!(
            "int() argument must be a string, a bytes-like object or a real number, not '{}'",
            python_type(value)
        )),
    }
}

fn crawl_delay(value: Option<&Value>, mode: SecurityMode) -> Result<Duration, String> {
    let value = match value {
        None | Some(Value::Null | Value::Bool(false)) => 0.0,
        Some(Value::Bool(true)) => 1.0,
        Some(Value::Number(value)) => value.as_f64().unwrap_or_default(),
        Some(Value::String(value)) if value.is_empty() => 0.0,
        Some(Value::String(value)) => value
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("could not convert string to float: '{value}'"))?,
        Some(Value::Array(value)) if value.is_empty() => 0.0,
        Some(Value::Object(value)) if value.is_empty() => 0.0,
        Some(Value::Array(_)) => {
            return Err("float() argument must be a string or a real number, not 'list'".into());
        }
        Some(Value::Object(_)) => {
            return Err("float() argument must be a string or a real number, not 'dict'".into());
        }
    };
    let value = if value <= 0.0 {
        0.0
    } else if mode == SecurityMode::Safe {
        value.min(MAX_DOWNLOAD_DELAY_SECS)
    } else {
        value
    };
    Duration::try_from_secs_f64(value).map_err(|_| "timestamp too large to convert".to_string())
}

/// Host with a leading `www.` folded away, so `example.com` and
/// `www.example.com` count as one site (crawl.py `_same_site`).
fn fold_www(host: &str) -> &str {
    host.strip_prefix("www.").unwrap_or(host)
}

/// Same site if either host is the other, or a subdomain of it, after folding
/// `www.` — the relationship holds in both directions, as in the reference.
pub fn same_site(a: &str, b: &str) -> bool {
    let (a, b) = (fold_www(a), fold_www(b));
    a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}"))
}

/// Same host, ignoring one leading `www.` and ASCII case; a port is part of
/// the host.
pub fn same_host(a: &str, b: &str) -> bool {
    fold_www(&a.to_ascii_lowercase()) == fold_www(&b.to_ascii_lowercase())
}

/// Normalize a bare domain to its lowercase ASCII/punycode form, matching
/// what `host_of` yields for a full URL. Falls back to the lowercased input
/// for anything url can't parse as a host.
fn ascii_host(domain: &str) -> String {
    url::Url::parse(&format!("http://{domain}"))
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))
        .unwrap_or_else(|| domain.to_lowercase())
}

pub fn host_of(raw: &str) -> Option<String> {
    // Use url::Url's host, not a raw netloc scan: extracted links are
    // re-serialized through url::Url (punycode), so an IDN seed scanned raw
    // (`münchen.example`) would never match a candidate (`xn--mnchen-3ya…`)
    // and the crawl would follow zero links. Normalizing both sides the same
    // way keeps IDN crawls working. The non-default port is kept, matching
    // urllib's netloc (so `e.com:8443` and `e.com:9443` stay distinct sites).
    let url = url::Url::parse(raw).ok()?;
    let host = url.host_str()?.to_lowercase();
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// Should we follow this link? (crawl.py `_domain_ok`)
pub fn domain_ok(candidate: &str, opts: &CrawlOpts, seed_hosts: &[String]) -> bool {
    let Some(host) = host_of(candidate) else {
        return false;
    };
    if !opts.allowed_domains.is_empty() {
        return opts.allowed_domains.iter().any(|d| {
            if opts.include_subdomains {
                host == *d || host.ends_with(&format!(".{d}"))
            } else {
                same_host(&host, d)
            }
        });
    }
    if opts.same_domain {
        return seed_hosts.iter().any(|s| {
            if opts.include_subdomains {
                same_site(&host, s)
            } else {
                same_host(&host, s)
            }
        });
    }
    true
}

/// Do the path filters admit this link? They see the percent-encoded path,
/// never the query.
fn path_ok(link: &str, opts: &CrawlOpts) -> bool {
    let Ok(url) = url::Url::parse(link) else {
        return false;
    };
    let path = url.path().as_bytes();
    !opts.exclude_paths.is_match(path)
        && (opts.include_paths.is_empty() || opts.include_paths.is_match(path))
}

/// Absolutise against the page URL and drop the `#fragment`, so `p#a` and
/// `p#b` collapse onto one already-seen URL (crawl.py uses `urldefrag`).
pub fn normalize_link(base: &str, href: &str) -> Option<String> {
    join_link(&url::Url::parse(base).ok()?, href)
}

fn join_link(base: &url::Url, href: &str) -> Option<String> {
    let mut joined = base.join(href).ok()?;
    joined.set_fragment(None);
    if !matches!(joined.scheme(), "http" | "https") {
        return None;
    }
    Some(joined.to_string())
}

/// The first `<base href>` resolved against the page URL, when it is http(s);
/// otherwise the page URL.
pub fn document_base(doc: &dom::Doc, page_url: &str) -> String {
    dom::descendant_elements(doc.root())
        .into_iter()
        .filter(|element| element.name() == "base")
        .find_map(|element| element.attr("href"))
        .and_then(|href| normalize_link(page_url, href))
        .filter(|base| base.len() <= MAX_BASE_BYTES)
        .unwrap_or_else(|| page_url.to_string())
}

/// Every `<a href>` on the page, absolutised, fragment-stripped and kept once,
/// in document order.
pub fn doc_links(doc: &dom::Doc, base: &str) -> Vec<String> {
    let Ok(base) = url::Url::parse(base) else {
        return Vec::new();
    };
    let (mut seen, mut bytes) = (HashSet::new(), 0);
    dom::descendant_elements(doc.root())
        .into_iter()
        .filter(|element| element.name() == "a")
        .filter_map(|element| element.attr("href"))
        .map(str::trim)
        .filter(|href| !href.is_empty() && !href.starts_with('#'))
        .filter_map(|href| join_link(&base, href))
        // The page sets the base: a long one would turn short links into gigabytes.
        .take_while(|link| {
            bytes += link.len();
            bytes <= MAX_BODY_BYTES
        })
        .filter(|link| seen.insert(link.clone()))
        .collect()
}

pub fn extract_links(html: &str, page_url: &str) -> Result<Vec<String>, String> {
    let doc = dom::parse(html)?;
    Ok(doc_links(&doc, &document_base(&doc, page_url)))
}

pub fn fetch_payload(payload: &Value, url: &str) -> Value {
    const FETCH_KEYS: &[&str] = &[
        "impersonate",
        "proxy",
        "headless",
        "network_idle",
        "solve_cloudflare",
        "real_chrome",
        "wait_selector",
        "timeout",
        "useragent",
    ];
    let mut request = serde_json::Map::new();
    for key in FETCH_KEYS {
        if let Some(value) = payload.get(*key) {
            request.insert((*key).into(), value.clone());
        }
    }
    request.insert("url".into(), json!(url));
    if let Some(value) = payload.get("selectors").filter(|value| json_truthy(value)) {
        request.insert("selectors".into(), value.clone());
    }
    if let Some(value) = payload.get("format").filter(|value| json_truthy(value)) {
        request.insert("format".into(), value.clone());
        for key in ["main_content_only", "css_selector"] {
            if let Some(value) = payload.get(key).filter(|value| !value.is_null()) {
                request.insert(key.into(), value.clone());
            }
        }
    }
    Value::Object(request)
}

/// The robots.txt URL of an http(s) URL's origin (no user info, no query)
/// and the path and query its rules match. Spec rules 10 and 11.
fn robots_target(url: &str) -> Option<(String, String)> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    Some((
        format!("{}/robots.txt", u.origin().ascii_serialization()),
        u[Position::BeforePath..Position::AfterQuery].to_string(),
    ))
}

/// One origin's rules from its robots.txt answer (spec rules 13 to 15).
/// `Ok(None)` is a host the egress policy refused: no rules. `Err` holds the
/// rule 14 warning.
fn origin_rules(
    robots_url: &str,
    fetched: Result<Option<PageData>, String>,
) -> Result<Robots, String> {
    let cause = match fetched {
        Ok(None) => return Ok(robots::parse("")),
        Ok(Some(page)) => match page.status.unwrap_or(0) {
            200..=299 => return Ok(robots::parse(&page.html)),
            300..=499 => return Ok(robots::parse("")),
            status => format!("HTTP {status}"),
        },
        Err(e) => e,
    };
    Err(format!(
        "robots.txt at {robots_url} is unreachable ({}); every URL on that origin was skipped; pass ignore_robots: true to crawl it anyway",
        cut(&cause, 200)
    ))
}

/// May a fetcher request this redirect target? Only when its origin's
/// robots.txt was read and allows it; a URL that is not http(s) is not checked.
fn hop_allowed(rules: &HashMap<String, Arc<Result<Robots, String>>>, url: &str) -> bool {
    robots_target(url).is_none_or(|(robots_url, path)| {
        matches!(rules.get(&robots_url).map(|r| &**r), Some(Ok(r)) if r.allowed(&path))
    })
}

/// The longest prefix of at most `max_bytes` bytes that ends on a char
/// boundary (spec rule 21).
fn cut(text: &str, max_bytes: usize) -> &str {
    &text[..text.floor_char_boundary(max_bytes)]
}

pub struct CrawlOutcome {
    /// A bounded SAMPLE for the RPC response — never the full set. Use
    /// `item_count` for the real total; `items.len()` caps at `SAMPLE_MAX`.
    pub items: Vec<Value>,
    /// Pages that produced a result, matching crawl.py's `stats["items"]`.
    pub item_count: usize,
    pub crawled: usize,
    pub errors: usize,
    pub stopped: &'static str,
    /// URLs robots.txt kept out of the crawl, the first `ROBOTS_SKIPPED_MAX`.
    pub robots_skipped: Vec<String>,
    pub warnings: Vec<String>,
}

/// Walk the frontier. `fetch` does the I/O and, unless `ignore_robots`, gets a
/// check to ask before it follows a redirect; `robots` does the robots.txt I/O,
/// called at most once per origin (`Ok(None)`: the egress policy refused the
/// host); `emit` receives every item (in completion order) for the crawl feed.
/// None is allowed to abort the crawl: a failing page becomes an
/// `{url, error}` item, exactly as in the reference where `visit()` never
/// raises.
pub async fn run<F, Fut, R, RFut, E>(
    opts: &CrawlOpts,
    payload: &Value,
    body_budget: Option<usize>,
    fetch: F,
    robots: R,
    mut emit: E,
) -> CrawlOutcome
where
    F: Fn(String, Option<RedirectCheck>) -> Fut,
    Fut: std::future::Future<Output = Result<PageData, String>>,
    R: Fn(String) -> RFut,
    RFut: std::future::Future<Output = Result<Option<PageData>, String>>,
    E: for<'a> FnMut(
        &'a Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>,
{
    let seed_hosts: Vec<String> = opts.start_urls.iter().filter_map(|u| host_of(u)).collect();
    let include_html = crate::scrapling::page::include_html(payload);

    // (URL checked against robots.txt, depth, URL fetched instead): the third is
    // set when a fetcher stopped before that redirect target.
    let mut frontier: VecDeque<(String, i64, Option<String>)> = opts
        .start_urls
        .iter()
        .map(|u| (u.clone(), 0, None))
        .collect();
    let mut seen: HashSet<String> = opts.start_urls.iter().cloned().collect();
    let mut items = Vec::new();
    let (mut crawled, mut errors, mut started, mut item_count) = (0usize, 0usize, 0usize, 0usize);
    // A robots.txt Crawl-delay raises these for the rest of the crawl (rule 18).
    let (mut concurrency, mut delay) = (opts.concurrency, opts.download_delay);
    let mut rules: HashMap<String, Arc<Result<Robots, String>>> = HashMap::new();
    let (mut robots_skipped, mut warnings) = (Vec::new(), Vec::new());
    let (mut skipped, mut capped, mut slowed, mut unparsed) = (HashSet::new(), false, false, false);
    // A round ended, so the next page that starts waits `delay` first (rule 22).
    let mut round_ended = false;

    let mut pending = FuturesUnordered::new();
    loop {
        while pending.len() < concurrency && (started as i64) < opts.max_pages {
            let Some((url, depth, redirected_from)) = frontier.pop_front() else {
                break;
            };
            if !opts.ignore_robots
                && let Some((robots_url, path)) = robots_target(&url)
            {
                let read = rules.len();
                let allowed = match rules.entry(robots_url.clone()) {
                    Entry::Occupied(known) => matches!(&**known.get(), Ok(r) if r.allowed(&path)),
                    Entry::Vacant(_) if read >= MAX_ROBOTS_ORIGINS => {
                        if !capped {
                            capped = true;
                            warnings.push(format!(
                                "robots.txt was read for {MAX_ROBOTS_ORIGINS} origins; URLs on further origins were skipped"
                            ));
                        }
                        false
                    }
                    // Read a new origin only with no page in flight: awaiting here
                    // would stop the pages already started from being polled.
                    Entry::Vacant(_) if !pending.is_empty() => {
                        frontier.push_front((url, depth, redirected_from));
                        break;
                    }
                    Entry::Vacant(slot) => {
                        let origin = origin_rules(&robots_url, robots(robots_url.clone()).await);
                        match &origin {
                            Ok(r) => {
                                if let Some(d) = r.crawl_delay() {
                                    let d = d.min(Duration::from_secs_f64(MAX_DOWNLOAD_DELAY_SECS));
                                    if !slowed {
                                        slowed = true;
                                        warnings.push(format!(
                                            "robots.txt at {robots_url} asks for Crawl-delay {s} s; the crawl now starts one page at a time, at least {s} s apart",
                                            s = d.as_secs_f64()
                                        ));
                                    }
                                    delay = delay.max(d);
                                    concurrency = 1;
                                }
                            }
                            Err(warning) => warnings.push(warning.clone()),
                        }
                        matches!(&**slot.insert(Arc::new(origin)), Ok(r) if r.allowed(&path))
                    }
                };
                if !allowed {
                    // Many pages can redirect to the same URL.
                    if skipped.insert(url.clone()) && robots_skipped.len() < ROBOTS_SKIPPED_MAX {
                        robots_skipped.push(cut(&url, 500).to_string());
                    }
                    // A page can queue many disallowed URLs; let other tasks run.
                    tokio::task::yield_now().await;
                    continue;
                }
            }
            if std::mem::take(&mut round_ended) && !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let url = redirected_from.unwrap_or(url);
            started += 1;
            let check = (!opts.ignore_robots).then(|| {
                let rules = rules.clone();
                RedirectCheck(Arc::new(move |target: &str| hop_allowed(&rules, target)))
            });
            let fut = fetch(url.clone(), check);
            pending.push(async move { (url, depth, fut.await) });
        }
        let Some(first) = pending.next().await else {
            break;
        };

        // `asyncio.wait(..., FIRST_COMPLETED)` returns every task that is
        // already done, not just the one that woke the scheduler. Process that
        // whole batch before refilling the pool or applying the delay.
        let mut done = vec![first];
        while let Some(Some(completed)) = pending.next().now_or_never() {
            done.push(completed);
        }
        for (url, depth, result) in done {
            if let Err(e) = &result
                && let Some(target) = e.strip_prefix(REDIRECT_REFUSED)
            {
                // Check the target like a queued URL (reading its origin's
                // robots.txt first if needed); if allowed, fetch `url` again.
                started -= 1;
                frontier.push_front((target.to_string(), depth, Some(url)));
                continue;
            }
            let item = match result {
                Ok(page) => {
                    let serialized = serialize_page(&page, payload, include_html, body_budget);
                    // A page too large to render still has links. Any other error
                    // (a bad selector) would come back on every page they lead to.
                    let readable = match &serialized {
                        Ok(_) => true,
                        Err(e) => e.starts_with(markdown::NOT_RENDERED),
                    };
                    if readable && depth < opts.max_depth {
                        let links = extract_links(&page.html, &page.url).unwrap_or_else(|e| {
                            if !unparsed {
                                unparsed = true;
                                warnings.push(format!(
                                    "links of {} were not followed: {e}; the same holds for any later page past that limit",
                                    cut(&url, 500)
                                ));
                            }
                            Vec::new()
                        });
                        for link in links {
                            if seen.contains(&link)
                                || !domain_ok(&link, opts, &seed_hosts)
                                || !path_ok(&link, opts)
                            {
                                continue;
                            }
                            seen.insert(link.clone());
                            frontier.push_back((link, depth + 1, None));
                        }
                    }
                    match serialized {
                        Ok(serialized) => reduce_page(&url, serialized, include_html),
                        Err(e) => {
                            errors += 1;
                            json!({"url": url, "error": e})
                        }
                    }
                }
                Err(e) => {
                    errors += 1;
                    json!({"url": url, "error": e})
                }
            };
            crawled += 1;
            if item.get("error").is_none() {
                item_count += 1;
            }
            emit(&item).await;
            if items.len() < SAMPLE_MAX {
                items.push(item);
            }
        }
        round_ended = true;
    }
    if skipped.len() > ROBOTS_SKIPPED_MAX {
        warnings.push(format!(
            "robots.txt skipped {} URLs; robots_skipped lists the first {ROBOTS_SKIPPED_MAX}",
            skipped.len()
        ));
    }

    if let Some(body_budget) = body_budget {
        let per_sample = body_budget / items.len().max(1);
        for item in &mut items {
            if let Some(item) = item.as_object_mut() {
                crate::scrapling::page::budget_page_derived_fields(item, per_sample);
            }
        }
    }

    CrawlOutcome {
        items,
        item_count,
        crawled,
        errors,
        // Anything left in the frontier means the page cap, not exhaustion,
        // ended the crawl.
        stopped: if frontier.is_empty() {
            "done"
        } else {
            "max_pages"
        },
        robots_skipped,
        warnings,
    }
}

fn reduce_page(url: &str, page: Value, include_html: bool) -> Value {
    let mut item = serde_json::Map::new();
    item.insert("url".into(), json!(url));
    item.insert(
        "status".into(),
        page.get("status").cloned().unwrap_or(Value::Null),
    );
    if page.get("extracted").is_some_and(json_truthy) {
        item.insert("extracted".into(), page["extracted"].clone());
    }
    if page.get("content").is_some_and(|value| !value.is_null()) {
        item.insert("content".into(), page["content"].clone());
    }
    if include_html && page.get("html").is_some_and(|value| !value.is_null()) {
        item.insert("html".into(), page["html"].clone());
    }
    // Present only when the crawl asked (spec rule 20).
    for key in ["metadata", "links"] {
        if let Some(value) = page.get(key) {
            item.insert(key.into(), value.clone());
        }
    }
    Value::Object(item)
}

pub(crate) fn json_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        Value::Object(value) => !value.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn opts(payload: Value) -> CrawlOpts {
        CrawlOpts::from_payload(&payload, 5).unwrap()
    }

    fn crawl_err(payload: Value) -> String {
        CrawlOpts::from_payload(&payload, 5).unwrap_err()
    }

    fn page(url: &str, html: &str) -> PageData {
        PageData {
            status: Some(200),
            url: url.to_string(),
            html: html.to_string(),
            ..Default::default()
        }
    }

    /// A canned site: url -> html. Anything not in the map is a fetch error.
    async fn run_on(o: &CrawlOpts, site: &[(&str, &str)], payload: &Value) -> CrawlOutcome {
        let order = RefCell::new(Vec::new());

        run(
            o,
            payload,
            None,
            |url, _| {
                order.borrow_mut().push(url.clone());
                let found = site
                    .iter()
                    .find(|(u, _)| *u == url)
                    .map(|(u, h)| page(u, h));
                async move { found.ok_or_else(|| "404 not found".to_string()) }
            },
            no_robots,
            |_| Box::pin(async {}),
        )
        .await
    }

    fn no_robots(_: String) -> std::future::Ready<Result<Option<PageData>, String>> {
        std::future::ready(Ok(None))
    }

    fn robots_txt(status: u16, body: &str) -> Result<Option<PageData>, String> {
        Ok(Some(PageData {
            status: Some(status),
            html: body.to_string(),
            ..Default::default()
        }))
    }

    /// Like run_on, with canned robots answers by robots URL (absent: Ok(None)).
    /// Returns the outcome and, in call order, the page URLs fetched, the robots
    /// URLs requested and the `url` of each emitted item.
    async fn run_robots(
        o: &CrawlOpts,
        site: &[(&str, &str)],
        answers: &[(&str, Result<Option<PageData>, String>)],
    ) -> (CrawlOutcome, Vec<String>, Vec<String>, Vec<String>) {
        let fetched = RefCell::new(Vec::new());
        let requested = RefCell::new(Vec::new());
        let emitted = RefCell::new(Vec::new());
        let out = run(
            o,
            &json!({}),
            None,
            |url, _| {
                fetched.borrow_mut().push(url.clone());
                let found = site
                    .iter()
                    .find(|(u, _)| *u == url)
                    .map(|(u, h)| page(u, h));
                async move { found.ok_or_else(|| "404 not found".to_string()) }
            },
            |url| {
                requested.borrow_mut().push(url.clone());
                let answer = answers
                    .iter()
                    .find(|(u, _)| *u == url)
                    .map_or(Ok(None), |(_, answer)| answer.clone());
                std::future::ready(answer)
            },
            |item| {
                emitted
                    .borrow_mut()
                    .push(item["url"].as_str().unwrap().to_string());
                Box::pin(async {})
            },
        )
        .await;
        (
            out,
            fetched.into_inner(),
            requested.into_inner(),
            emitted.into_inner(),
        )
    }

    #[tokio::test]
    async fn a_disallowed_url_is_skipped_listed_and_frees_its_page_slot() {
        let o = opts(
            json!({"url": "https://e.com/", "max_pages": 3, "max_depth": 1, "concurrency": 1}),
        );
        let site = [
            (
                "https://e.com/",
                r#"<a href="/private">p</a><a href="/a">a</a><a href="/b">b</a>"#,
            ),
            ("https://e.com/private", ""),
            ("https://e.com/a", ""),
            ("https://e.com/b", ""),
        ];
        let answers = [(
            "https://e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /private\n"),
        )];
        let (out, fetched, requested, emitted) = run_robots(&o, &site, &answers).await;
        let pages = ["https://e.com/", "https://e.com/a", "https://e.com/b"];
        assert_eq!(fetched, pages);
        assert_eq!(emitted, pages);
        assert_eq!(requested, ["https://e.com/robots.txt"]);
        assert_eq!((out.crawled, out.stopped), (3, "done"));
        assert_eq!(out.robots_skipped, ["https://e.com/private"]);
        assert!(out.warnings.is_empty());
    }

    #[tokio::test]
    async fn a_disallowed_seed_crawls_nothing() {
        let o = opts(json!({"url": "https://e.com/"}));
        let answers = [(
            "https://e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /"),
        )];
        let (out, fetched, _, _) = run_robots(&o, &[("https://e.com/", "")], &answers).await;
        assert!(fetched.is_empty());
        assert_eq!(out.crawled, 0);
        assert!(out.items.is_empty());
        assert_eq!(out.robots_skipped, ["https://e.com/"]);
        assert_eq!(out.stopped, "done");
        assert!(out.warnings.is_empty());
    }

    #[tokio::test]
    async fn a_new_origin_reads_robots_txt_once_with_no_page_in_flight() {
        // Concurrency 3, so www.e.com/3 leaves the queue while /1 and /2 are in flight.
        let o = opts(json!({
            "start_urls": ["https://e.com/1", "https://e.com/2", "https://www.e.com/3"],
            "concurrency": 3,
            "max_depth": 0,
        }));
        let log = RefCell::new(Vec::new());
        let out = run(
            &o,
            &json!({}),
            None,
            |url, _| {
                log.borrow_mut().push(format!("start:{url}"));
                async move { Ok(page(&url, "")) }
            },
            |url| {
                log.borrow_mut().push(format!("robots:{url}"));
                no_robots(url)
            },
            |item| {
                log.borrow_mut()
                    .push(format!("emit:{}", item["url"].as_str().unwrap()));
                Box::pin(async {})
            },
        )
        .await;
        assert_eq!(out.crawled, 3);

        let log = log.into_inner();
        let at = |event: &str| {
            log.iter()
                .position(|e| e == event)
                .unwrap_or_else(|| panic!("no {event} in {log:?}"))
        };
        assert_eq!(
            log.iter().filter(|e| e.starts_with("robots:")).count(),
            2,
            "{log:?}"
        );
        assert!(at("robots:https://e.com/robots.txt") < at("start:https://e.com/1"));
        let www = at("robots:https://www.e.com/robots.txt");
        assert!(
            at("emit:https://e.com/1") < www && at("emit:https://e.com/2") < www,
            "{log:?}"
        );
        assert!(www < at("start:https://www.e.com/3"), "{log:?}");
    }

    /// A canned site with redirects (from, to) that the fetcher follows the way
    /// the real ones do: it asks the check before each hop. Returns the outcome,
    /// every URL requested (hops included) and every robots URL read.
    async fn run_redirects(
        o: &CrawlOpts,
        site: &[(&str, &str)],
        redirects: &[(&str, &str)],
        answers: &[(&str, Result<Option<PageData>, String>)],
    ) -> (CrawlOutcome, Vec<String>, Vec<String>) {
        let requested = RefCell::new(Vec::new());
        let robots = RefCell::new(Vec::new());
        let out = run(
            o,
            &json!({}),
            None,
            |url, check: Option<RedirectCheck>| {
                let mut current = url;
                let result = loop {
                    requested.borrow_mut().push(current.clone());
                    let Some((_, next)) = redirects.iter().find(|(from, _)| *from == current)
                    else {
                        break site
                            .iter()
                            .find(|(u, _)| *u == current)
                            .map(|(u, h)| page(u, h))
                            .ok_or_else(|| "404 not found".to_string());
                    };
                    if check.as_ref().is_some_and(|c| !(c.0)(next)) {
                        break Err(format!("{REDIRECT_REFUSED}{next}"));
                    }
                    current = next.to_string();
                };
                std::future::ready(result)
            },
            |url| {
                robots.borrow_mut().push(url.clone());
                let answer = answers
                    .iter()
                    .find(|(u, _)| *u == url)
                    .map_or(Ok(None), |(_, answer)| answer.clone());
                std::future::ready(answer)
            },
            |_| Box::pin(async {}),
        )
        .await;
        (out, requested.into_inner(), robots.into_inner())
    }

    #[tokio::test]
    async fn a_redirect_to_a_disallowed_url_is_not_requested_and_is_listed() {
        let o = opts(json!({"url": "https://e.com/", "max_pages": 2, "concurrency": 1}));
        let site = [
            (
                "https://e.com/",
                r#"<a href="/start">s</a><a href="/a">a</a>"#,
            ),
            ("https://e.com/a", ""),
            ("https://e.com/private", ""),
        ];
        let redirects = [("https://e.com/start", "https://e.com/private")];
        let answers = [(
            "https://e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /private\n"),
        )];
        let (out, requested, robots) = run_redirects(&o, &site, &redirects, &answers).await;
        assert_eq!(
            requested,
            ["https://e.com/", "https://e.com/start", "https://e.com/a"]
        );
        assert_eq!(robots, ["https://e.com/robots.txt"]);
        assert_eq!(out.robots_skipped, ["https://e.com/private"]);
        // The page that redirected uses no max_pages slot and is no item.
        assert_eq!((out.crawled, out.errors, out.stopped), (2, 0, "done"));
    }

    #[tokio::test]
    async fn a_redirect_to_a_new_origin_reads_its_robots_txt_then_fetches_the_url_again() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 0}));
        let redirects = [("https://e.com/", "https://www.e.com/")];
        let site = [("https://www.e.com/", "")];
        let (out, requested, robots) = run_redirects(&o, &site, &redirects, &[]).await;
        assert_eq!(
            robots,
            ["https://e.com/robots.txt", "https://www.e.com/robots.txt"]
        );
        assert_eq!(
            requested,
            ["https://e.com/", "https://e.com/", "https://www.e.com/"]
        );
        assert_eq!((out.crawled, out.errors), (1, 0));
        assert_eq!(out.items[0]["url"], "https://e.com/");
        assert!(out.robots_skipped.is_empty());

        let disallow = [(
            "https://www.e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /\n"),
        )];
        let (out, requested, _) = run_redirects(&o, &site, &redirects, &disallow).await;
        assert_eq!(requested, ["https://e.com/"]);
        assert_eq!(out.robots_skipped, ["https://www.e.com/"]);
        assert_eq!(out.crawled, 0);
    }

    #[tokio::test]
    async fn a_disallowed_url_reached_from_many_pages_is_listed_once() {
        let o = opts(json!({"url": "https://e.com/"}));
        let site = [(
            "https://e.com/",
            r#"<a href="/s1">1</a><a href="/s2">2</a><a href="/private">p</a>"#,
        )];
        let redirects = [
            ("https://e.com/s1", "https://e.com/private"),
            ("https://e.com/s2", "https://e.com/private"),
        ];
        let answers = [(
            "https://e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /private\n"),
        )];
        let (out, _, _) = run_redirects(&o, &site, &redirects, &answers).await;
        assert_eq!(out.robots_skipped, ["https://e.com/private"]);
        assert_eq!(out.crawled, 1);
    }

    #[tokio::test]
    async fn a_redirect_to_a_new_origin_waits_for_the_page_in_flight() {
        // e.com/ is stopped before www.e.com/ while e.com/slow is still in flight.
        let o = opts(json!({
            "start_urls": ["https://e.com/", "https://e.com/slow"],
            "concurrency": 2,
            "max_depth": 0,
        }));
        let log = RefCell::new(Vec::new());
        run(
            &o,
            &json!({}),
            None,
            |url, check: Option<RedirectCheck>| {
                log.borrow_mut().push(format!("start:{url}"));
                let refused =
                    url == "https://e.com/" && check.is_some_and(|c| !(c.0)("https://www.e.com/"));
                async move {
                    if url.ends_with("/slow") {
                        tokio::time::sleep(Duration::from_millis(30)).await;
                    }
                    if refused {
                        Err(format!("{REDIRECT_REFUSED}https://www.e.com/"))
                    } else {
                        Ok(page(&url, ""))
                    }
                }
            },
            |url| {
                log.borrow_mut().push(format!("robots:{url}"));
                no_robots(url)
            },
            |item| {
                log.borrow_mut()
                    .push(format!("emit:{}", item["url"].as_str().unwrap()));
                Box::pin(async {})
            },
        )
        .await;
        assert_eq!(
            log.into_inner(),
            [
                "robots:https://e.com/robots.txt",
                "start:https://e.com/",
                "start:https://e.com/slow",
                "emit:https://e.com/slow",
                "robots:https://www.e.com/robots.txt",
                "start:https://e.com/",
                "emit:https://e.com/",
            ]
        );
    }

    #[tokio::test]
    async fn a_redirect_past_the_origin_cap_is_skipped() {
        let start_urls: Vec<String> = (0..50).map(|i| format!("https://h{i}.com/")).collect();
        let o = opts(json!({"start_urls": start_urls, "max_pages": 100, "max_depth": 0}));
        let site: Vec<(String, String)> = (0..49)
            .map(|i| (format!("https://h{i}.com/"), String::new()))
            .collect();
        let site: Vec<(&str, &str)> = site.iter().map(|(u, h)| (u.as_str(), h.as_str())).collect();
        // h49 is the 50th origin read; its redirect needs a 51st.
        let (out, _, robots) = run_redirects(
            &o,
            &site,
            &[("https://h49.com/", "https://other.com/")],
            &[],
        )
        .await;
        assert_eq!(robots.len(), 50);
        assert_eq!(out.crawled, 49);
        assert_eq!(out.robots_skipped, ["https://other.com/"]);
        assert_eq!(
            out.warnings,
            ["robots.txt was read for 50 origins; URLs on further origins were skipped"]
        );
    }

    #[tokio::test]
    async fn ignore_robots_lets_the_fetcher_follow_every_redirect() {
        let o = opts(json!({"url": "https://e.com/", "ignore_robots": true}));
        let (out, requested, robots) = run_redirects(
            &o,
            &[("https://e.com/private", "")],
            &[("https://e.com/", "https://e.com/private")],
            &[],
        )
        .await;
        assert!(robots.is_empty());
        assert_eq!(requested, ["https://e.com/", "https://e.com/private"]);
        assert_eq!(out.crawled, 1);
    }

    #[tokio::test]
    async fn a_3xx_or_4xx_robots_txt_imposes_no_rules() {
        let o = opts(json!({"url": "https://e.com/"}));
        for status in [301, 401, 403, 404, 429] {
            let answers = [(
                "https://e.com/robots.txt",
                robots_txt(status, "User-agent: *\nDisallow: /"),
            )];
            let (out, ..) = run_robots(&o, &[("https://e.com/", "")], &answers).await;
            assert_eq!(out.crawled, 1, "{status}");
            assert!(out.robots_skipped.is_empty(), "{status}");
            assert!(out.warnings.is_empty(), "{status}");
        }
    }

    #[tokio::test]
    async fn an_unreachable_robots_txt_skips_its_origin_with_a_warning() {
        let o = opts(json!({
            "start_urls": ["https://e.com/", "https://n.com/", "https://o.com/"],
            "max_depth": 0,
        }));
        let site = [
            ("https://e.com/", ""),
            ("https://n.com/", ""),
            ("https://o.com/", ""),
        ];
        let answers = [
            ("https://e.com/robots.txt", robots_txt(503, "")),
            ("https://n.com/robots.txt", robots_txt(600, "")),
            (
                "https://o.com/robots.txt",
                Err("timeout after 10s fetching https://o.com/robots.txt".into()),
            ),
        ];
        let (out, fetched, _, _) = run_robots(&o, &site, &answers).await;
        let w = |o: &str, cause: &str| {
            format!(
                "robots.txt at {o}/robots.txt is unreachable ({cause}); every URL on that origin was skipped; pass ignore_robots: true to crawl it anyway"
            )
        };
        assert!(fetched.is_empty());
        assert_eq!(out.crawled, 0);
        assert_eq!(out.errors, 0);
        assert_eq!(out.stopped, "done");
        assert_eq!(
            out.robots_skipped,
            ["https://e.com/", "https://n.com/", "https://o.com/"]
        );
        assert_eq!(
            out.warnings,
            [
                w("https://e.com", "HTTP 503"),
                w("https://n.com", "HTTP 600"),
                w(
                    "https://o.com",
                    "timeout after 10s fetching https://o.com/robots.txt"
                ),
            ]
        );
    }

    #[tokio::test]
    async fn a_robots_txt_the_egress_policy_refused_imposes_no_rules() {
        let o = opts(json!({"url": "https://e.com/"}));
        let (out, _, requested, _) = run_robots(&o, &[], &[]).await;
        assert_eq!(requested, ["https://e.com/robots.txt"]);
        assert_eq!(out.crawled, 1);
        assert_eq!(out.errors, 1);
        assert_eq!(out.items[0]["error"], "404 not found");
        assert!(out.robots_skipped.is_empty());
    }

    #[tokio::test]
    async fn robots_txt_url_is_the_origin_and_non_http_urls_are_not_checked() {
        let o = opts(json!({
            "start_urls": ["notaurl", "https://user:pw@e.com:8443/a?q=1"],
            "max_depth": 0,
        }));
        let (out, _, requested, _) = run_robots(&o, &[], &[]).await;
        assert_eq!(requested, ["https://e.com:8443/robots.txt"]);
        assert_eq!(out.crawled, 2);
        assert_eq!(out.errors, 2);
    }

    #[tokio::test]
    async fn ignore_robots_never_requests_robots_txt() {
        let o = opts(json!({"url": "https://e.com/", "ignore_robots": true}));
        let answers = [(
            "https://e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /"),
        )];
        let (out, fetched, requested, _) =
            run_robots(&o, &[("https://e.com/", "")], &answers).await;
        assert!(requested.is_empty());
        assert_eq!(fetched, ["https://e.com/"]);
        assert_eq!(out.crawled, 1);
    }

    #[test]
    fn ignore_robots_is_read_like_same_domain() {
        assert!(!opts(json!({"url": "u"})).ignore_robots);
        assert!(!opts(json!({"url": "u", "ignore_robots": ""})).ignore_robots);
        assert!(opts(json!({"url": "u", "ignore_robots": true})).ignore_robots);
        assert!(opts(json!({"url": "u", "ignore_robots": 1})).ignore_robots);
    }

    #[tokio::test]
    async fn skipped_urls_are_capped_at_100_with_a_warning() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 1}));
        let links: String = (1..=150)
            .map(|i| format!(r#"<a href="/p{i}">p</a>"#))
            .collect();
        let answers = [(
            "https://e.com/robots.txt",
            robots_txt(200, "User-agent: *\nDisallow: /p\n"),
        )];
        let (out, fetched, _, _) = run_robots(&o, &[("https://e.com/", &links)], &answers).await;
        assert_eq!(fetched, ["https://e.com/"]);
        assert_eq!(out.robots_skipped.len(), 100);
        assert_eq!(out.robots_skipped[0], "https://e.com/p1");
        assert_eq!(out.robots_skipped[99], "https://e.com/p100");
        assert_eq!(
            out.warnings,
            ["robots.txt skipped 150 URLs; robots_skipped lists the first 100"]
        );
        assert_eq!(out.stopped, "done");
    }

    #[tokio::test(start_paused = true)]
    async fn crawl_delay_sets_the_round_delay_floor_and_one_page_per_round() {
        for (crawl_delay, download_delay, gap, shown) in [
            ("2", 0.5, 2, "2"),
            ("100000", 0.5, 300, "300"),
            ("2", 5.0, 5, "2"),
        ] {
            let o = opts(json!({
                "start_urls": ["https://e.com/1", "https://e.com/2", "https://e.com/3"],
                "max_depth": 0,
                "concurrency": 5,
                "download_delay": download_delay,
            }));
            let body = format!("User-agent: *\nCrawl-delay: {crawl_delay}\n");
            let starts = RefCell::new(Vec::new());
            let out = run(
                &o,
                &json!({}),
                None,
                |url, _| {
                    starts.borrow_mut().push(tokio::time::Instant::now());
                    async move { Ok(page(&url, "")) }
                },
                |_| std::future::ready(robots_txt(200, &body)),
                |_| Box::pin(async {}),
            )
            .await;
            let starts = starts.into_inner();
            assert_eq!(starts.len(), 3, "{crawl_delay}");
            for pair in starts.windows(2) {
                let apart = pair[1] - pair[0];
                assert!(
                    apart >= Duration::from_secs(gap)
                        && apart < Duration::from_secs(gap) + Duration::from_millis(5),
                    "{crawl_delay}, {download_delay}: {apart:?}"
                );
            }
            assert_eq!(
                out.warnings,
                [format!(
                    "robots.txt at https://e.com/robots.txt asks for Crawl-delay {shown} s; the crawl now starts one page at a time, at least {shown} s apart"
                )]
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_delay_after_the_last_page() {
        let o = opts(json!({"url": "https://e.com/", "download_delay": 5}));
        let began = tokio::time::Instant::now();
        let (out, ..) = run_robots(&o, &[("https://e.com/", "")], &[]).await;
        assert_eq!(out.crawled, 1);
        assert!(began.elapsed() < Duration::from_secs(1));

        // Nor when every URL left is disallowed.
        let answer = robots_txt(200, "User-agent: *\nDisallow: /no\n");
        let (out, ..) = run_robots(
            &o,
            &[("https://e.com/", r#"<a href="/no">x</a>"#)],
            &[("https://e.com/robots.txt", answer)],
        )
        .await;
        assert_eq!(out.robots_skipped, ["https://e.com/no"]);
        assert!(began.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test]
    async fn origins_past_the_cap_are_skipped_with_one_warning() {
        let start_urls: Vec<String> = (0..=50).map(|i| format!("https://h{i}.com/")).collect();
        let o = opts(json!({"start_urls": start_urls, "max_pages": 100, "max_depth": 0}));
        let (out, _, requested, _) = run_robots(&o, &[], &[]).await;
        assert_eq!(requested.len(), 50);
        assert_eq!(out.crawled, 50);
        assert_eq!(out.robots_skipped, ["https://h50.com/"]);
        assert_eq!(
            out.warnings,
            ["robots.txt was read for 50 origins; URLs on further origins were skipped"]
        );
    }

    #[tokio::test]
    async fn long_urls_and_causes_are_truncated() {
        let long = format!("https://e.com/p{}", "a".repeat(10_000));
        let o = opts(json!({"start_urls": [&long, "https://o.com/"], "max_depth": 0}));
        let answers = [
            (
                "https://e.com/robots.txt",
                robots_txt(200, "User-agent: *\nDisallow: /p\n"),
            ),
            ("https://o.com/robots.txt", Err("x".repeat(10_000))),
        ];
        let (out, ..) = run_robots(&o, &[], &answers).await;
        assert_eq!(out.robots_skipped[0].len(), 500);
        assert!(long.starts_with(&out.robots_skipped[0]));
        assert_eq!(out.robots_skipped[1], "https://o.com/");
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].len() < 400, "{}", out.warnings[0]);
    }

    #[tokio::test]
    async fn links_of_pages_the_parser_refuses_are_one_warning() {
        let huge = "<br>".repeat(crate::scrapling::dom::MAX_NODES);
        let long = format!("https://e.com/p{}", "a".repeat(10_000));
        let (a, b) = (format!("{long}/a"), format!("{long}/b"));
        let o = opts(json!({"start_urls": [&a, &b], "max_depth": 1}));
        let out = run_on(&o, &[(&a, &huge), (&b, &huge)], &json!({})).await;
        assert_eq!((out.crawled, out.errors), (2, 0));
        assert_eq!(
            out.warnings,
            [format!(
                "links of {} were not followed: HTML not parsed: more than 2000000 nodes and attributes; the same holds for any later page past that limit",
                &long[..500]
            )]
        );
    }

    #[tokio::test]
    async fn links_of_a_page_too_large_to_render_are_followed() {
        let (a, b) = ("https://e.com/", "https://e.com/b");
        let cells = "<td colspan=1000>".repeat(8_000);
        let large = format!("<a href='/b'>b</a><table><tr>{cells}</table>");
        let o = opts(json!({"url": a, "max_depth": 1}));
        let payload = json!({"format": "markdown"});
        let out = run_on(&o, &[(a, &large), (b, "<p>b</p>")], &payload).await;
        assert_eq!((out.crawled, out.errors, out.item_count), (2, 1, 1));
        assert_eq!(
            out.items[0]["error"],
            "HTML not rendered: the markdown needs more than 64 MiB"
        );

        // An error that every page would give still ends the crawl there.
        let payload = json!({"format": "markdown", "css_selector": "["});
        let out = run_on(&o, &[(a, &large), (b, "<p>b</p>")], &payload).await;
        assert_eq!((out.crawled, out.errors), (1, 1));

        // Text that reads as too many tags is an error of that page alone.
        let tags = "<br>".repeat(crate::scrapling::dom::MAX_NODES + 1);
        let page = format!("<a href='/b'>b</a><p title='{tags}'>");
        let payload = json!({"format": "markdown", "css_selector": "p::attr(title)"});
        let out = run_on(&o, &[(a, &page), (b, "<p>b</p>")], &payload).await;
        assert_eq!((out.crawled, out.errors), (2, 1));
    }

    #[test]
    fn same_site_folds_www_both_directions() {
        assert!(same_site("example.com", "www.example.com"));
        assert!(same_site("blog.example.com", "example.com"));
        assert!(same_site("example.com", "blog.example.com"));
        assert!(!same_site("example.com", "example.org"));
        assert!(!same_site("notexample.com", "example.com"));
    }

    #[test]
    fn same_host_ignores_one_leading_www_and_ascii_case() {
        assert!(same_host("e.com", "www.e.com"));
        assert!(same_host("WWW.E.com", "e.com"));
        assert!(same_host("e.com:8443", "www.e.com:8443"));
        assert!(!same_host("blog.e.com", "e.com"));
        assert!(!same_host("e.com", "e.com:8443"));
        assert!(!same_host("www.www.e.com", "e.com"));
    }

    #[test]
    fn include_subdomains_defaults_to_true_and_null_means_default() {
        assert!(opts(json!({"url": "https://e.com/"})).include_subdomains);
        assert!(
            opts(json!({"url": "https://e.com/", "include_subdomains": null})).include_subdomains
        );
        assert!(
            !opts(json!({"url": "https://e.com/", "include_subdomains": false})).include_subdomains
        );
        assert!(
            !opts(json!({"url": "https://e.com/", "include_subdomains": 0})).include_subdomains
        );
    }

    #[test]
    fn include_subdomains_false_keeps_only_the_same_host() {
        let on = opts(json!({"url": "https://www.e.com/"}));
        let off = opts(json!({"url": "https://www.e.com/", "include_subdomains": false}));
        let www = vec!["www.e.com".to_string()];
        for link in ["https://e.com/x", "https://www.e.com/x"] {
            assert!(
                domain_ok(link, &on, &www) && domain_ok(link, &off, &www),
                "{link}"
            );
        }
        assert!(domain_ok("https://blog.e.com/x", &on, &www));
        assert!(!domain_ok("https://blog.e.com/x", &off, &www));
        let blog = vec!["blog.e.com".to_string()];
        assert!(
            domain_ok("https://e.com/x", &on, &blog),
            "today a parent counts"
        );
        assert!(!domain_ok("https://e.com/x", &off, &blog));
        let any = opts(
            json!({"url": "https://www.e.com/", "same_domain": false, "include_subdomains": false}),
        );
        assert!(
            domain_ok("https://other.org/x", &any, &www),
            "no effect when any host is followed"
        );
    }

    #[test]
    fn include_subdomains_false_narrows_allowed_domains_to_the_same_host() {
        let e = vec!["e.com".to_string()];
        let off = opts(
            json!({"url": "https://e.com/", "allowed_domains": ["o.com"], "include_subdomains": false}),
        );
        assert!(domain_ok("https://o.com/x", &off, &e));
        assert!(domain_ok("https://www.o.com/x", &off, &e));
        assert!(!domain_ok("https://sub.o.com/x", &off, &e));
        assert!(!domain_ok("https://e.com/x", &off, &e));
        let www_entry = opts(
            json!({"url": "https://e.com/", "allowed_domains": ["www.o.com"], "include_subdomains": false}),
        );
        assert!(domain_ok("https://o.com/x", &www_entry, &e));
    }

    #[test]
    fn path_lists_must_be_arrays_of_strings() {
        let msg = "`include_paths` must be an array of strings";
        assert_eq!(
            crawl_err(json!({"url": "https://e.com/", "include_paths": "^/docs"})),
            msg
        );
        assert_eq!(
            crawl_err(json!({"url": "https://e.com/", "include_paths": ["^/docs", 3]})),
            msg
        );
        let msg = "`exclude_paths` must be an array of strings";
        assert_eq!(
            crawl_err(json!({"url": "https://e.com/", "exclude_paths": {"^/a": 1}})),
            msg
        );
        assert_eq!(
            crawl_err(json!({"url": "https://e.com/", "exclude_paths": false})),
            msg
        );
    }

    #[test]
    fn an_invalid_or_oversized_pattern_is_rejected_with_its_key() {
        assert!(
            crawl_err(json!({"url": "https://e.com/", "include_paths": ["("]}))
                .starts_with("invalid `include_paths`: regex parse error")
        );
        assert_eq!(
            crawl_err(json!({"url": "https://e.com/", "exclude_paths": ["a{1000}{1000}"]})),
            "invalid `exclude_paths`: Compiled regex exceeds size limit of 262144 bytes."
        );
        let deep = format!("{}a{}", "(".repeat(51), ")".repeat(51));
        assert!(
            crawl_err(json!({"url": "https://e.com/", "include_paths": [deep]}))
                .starts_with("invalid `include_paths`: regex parse error")
        );
    }

    #[test]
    fn path_filters_match_the_encoded_path_unanchored_and_exclude_wins() {
        let o = opts(json!({
            "url": "https://e.com/",
            "include_paths": ["/blog", "^/caf%C3%A9$", "\\d{4}"],
            "exclude_paths": ["^/blog/drafts/"],
        }));
        assert!(path_ok("https://e.com/blog/post", &o));
        assert!(path_ok("https://e.com/old/blog-archive", &o), "unanchored");
        assert!(!path_ok("https://e.com/blog/drafts/x", &o), "exclude wins");
        assert!(!path_ok("https://e.com/docs/x", &o), "no include matches");
        assert!(
            path_ok(&normalize_link("https://e.com/", "/café").unwrap(), &o),
            "percent-encoded"
        );
        assert!(
            !path_ok("https://e.com/x?blog=1", &o),
            "the query is not matched"
        );
        assert!(path_ok("https://e.com/2026/x", &o), "ASCII \\d still works");
        let any = opts(
            json!({"url": "https://e.com/", "same_domain": false, "include_paths": ["^/docs/"]}),
        );
        assert!(
            path_ok("https://other.org/docs/x", &any),
            "the filter applies on every host"
        );
        assert!(!path_ok("https://other.org/blog/x", &any));
        let empty =
            opts(json!({"url": "https://e.com/", "include_paths": [], "exclude_paths": null}));
        assert!(path_ok("https://e.com/anything", &empty));
        let none = opts(json!({"url": "https://e.com/", "exclude_paths": [""]}));
        assert!(!path_ok("https://e.com/", &none));
    }

    #[test]
    fn links_are_absolutised_and_fragment_stripped() {
        let links = extract_links(
            r#"<a href="/a">1</a><a href="/a#x">2</a><a href="https://o.com/b">3</a>
               <a href="mailto:x@y.z">4</a>"#,
            "https://e.com/start",
        )
        .unwrap();
        // #x stripped -> same url, kept once
        assert_eq!(links, vec!["https://e.com/a", "https://o.com/b"]);
    }

    #[test]
    fn links_resolve_against_the_first_http_base_href() {
        let html = r#"<base href="/docs/"><base href="/other/"><a href="x">1</a><a href=" #top">2</a><a href="">3</a><a href="x#y">4</a><area href="/area"><a href="http:/x">5</a><a href="http://münchen.example/">6</a>"#;
        assert_eq!(
            extract_links(html, "https://e.com/start").unwrap(),
            vec![
                "https://e.com/docs/x",
                "http://x/",
                "http://xn--mnchen-3ya.example/"
            ]
        );
        for bad in ["javascript:alert(1)", "data:text/html,hi", "ftp://f.com/"] {
            let html = format!(r#"<base href="{bad}"><a href="x">1</a>"#);
            assert_eq!(
                extract_links(&html, "https://e.com/start").unwrap(),
                vec!["https://e.com/x"],
                "{bad}"
            );
        }
    }

    #[test]
    fn a_long_base_href_cannot_multiply_the_links_without_limit() {
        let page = |base: usize, links: usize| {
            let anchors: String = (0..links)
                .map(|i| format!(r#"<a href="{i}">x</a>"#))
                .collect();
            extract_links(
                &format!(r#"<base href="/{}/">{anchors}"#, "b".repeat(base)),
                "https://e.com/",
            )
            .unwrap()
        };
        let links = page(2_000, 20_000);
        assert!((16_000..17_000).contains(&links.len()), "{}", links.len());
        assert_eq!(page(2_100, 1), ["https://e.com/0"]);
    }

    #[tokio::test]
    async fn frontier_resolves_links_against_base_href() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 1, "concurrency": 1}));
        let off_site = [
            (
                "https://e.com/",
                r#"<base href="https://other.com/"><a href="/a">a</a>"#,
            ),
            ("https://e.com/a", ""),
        ];
        assert_eq!(run_on(&o, &off_site, &json!({})).await.crawled, 1);
        let sub = [
            ("https://e.com/", r#"<base href="/sub/"><a href="a">a</a>"#),
            ("https://e.com/sub/a", ""),
        ];
        let out = run_on(&o, &sub, &json!({})).await;
        assert_eq!((out.crawled, out.errors), (2, 0));
    }

    #[test]
    fn allowed_domains_overrides_same_domain() {
        let o = opts(json!({"url": "https://e.com/", "allowed_domains": ["o.com"]}));
        let seeds = vec!["e.com".to_string()];
        assert!(domain_ok("https://o.com/x", &o, &seeds));
        assert!(domain_ok("https://sub.o.com/x", &o, &seeds));
        assert!(!domain_ok("https://e.com/x", &o, &seeds));
    }

    #[tokio::test]
    async fn breadth_first_order_and_fragment_dedup() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 2, "concurrency": 1}));
        let site = [
            (
                "https://e.com/",
                r#"<a href="/a">a</a><a href="/b">b</a><a href="/a#dup">a</a>"#,
            ),
            ("https://e.com/a", r#"<a href="/c">c</a>"#),
            ("https://e.com/b", ""),
            ("https://e.com/c", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        // seed, then depth 1 (a, b), then depth 2 (c) — and /a only once
        assert_eq!(out.crawled, 4);
        assert_eq!(out.errors, 0);
        assert_eq!(out.stopped, "done");
    }

    #[tokio::test]
    async fn max_depth_zero_visits_only_the_seeds() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 0}));
        let site = [
            ("https://e.com/", r#"<a href="/a">a</a>"#),
            ("https://e.com/a", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 1);
        assert_eq!(out.stopped, "done");
    }

    #[tokio::test]
    async fn page_cap_stops_and_reports_max_pages() {
        let o = opts(json!({"url": "https://e.com/", "max_pages": 2, "max_depth": 3}));
        let site = [
            ("https://e.com/", r#"<a href="/a">a</a><a href="/b">b</a>"#),
            ("https://e.com/a", ""),
            ("https://e.com/b", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 2);
        assert_eq!(out.stopped, "max_pages");
    }

    #[tokio::test]
    async fn a_failing_page_never_sinks_the_crawl() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 1}));
        // /missing is not in the canned site -> fetch error
        let site = [
            (
                "https://e.com/",
                r#"<a href="/missing">x</a><a href="/ok">y</a>"#,
            ),
            ("https://e.com/ok", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 3);
        assert_eq!(out.errors, 1);
        let err_item = out
            .items
            .iter()
            .find(|i| i.get("error").is_some())
            .expect("the failed page is still reported");
        assert_eq!(err_item["url"], json!("https://e.com/missing"));
        assert_eq!(err_item["error"], json!("404 not found"));
    }

    #[tokio::test]
    async fn off_site_links_are_not_followed_by_default() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 2}));
        let site = [
            ("https://e.com/", r#"<a href="https://other.com/x">x</a>"#),
            ("https://other.com/x", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 1, "off-site link must not be crawled");
    }

    #[tokio::test]
    async fn a_crawl_without_subdomains_skips_a_subdomain_link() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 1, "include_subdomains": false}));
        let site = [
            (
                "https://e.com/",
                r#"<a href="https://blog.e.com/">b</a><a href="https://www.e.com/w">w</a>"#,
            ),
            ("https://blog.e.com/", ""),
            ("https://www.e.com/w", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 2, "the start URL and www.e.com/w only");
    }

    #[tokio::test]
    async fn path_filters_never_skip_start_urls_and_prune_links() {
        let o = opts(json!({
            "url": "https://e.com/blog/", "max_depth": 2, "concurrency": 1,
            "include_paths": ["^/docs(/|$)"], "exclude_paths": ["/private/"],
        }));
        let site = [
            (
                "https://e.com/blog/",
                r#"<a href="/docs">d</a><a href="/docs/private/k">p</a><a href="/blog/2">b</a><a href="/docsx">x</a>"#,
            ),
            ("https://e.com/docs", r#"<a href="/docs/a">a</a>"#),
            ("https://e.com/docs/a", ""),
            ("https://e.com/docs/private/k", ""),
            ("https://e.com/blog/2", ""),
            ("https://e.com/docsx", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        let urls: Vec<&str> = out
            .items
            .iter()
            .map(|i| i["url"].as_str().unwrap())
            .collect();
        assert_eq!(
            urls,
            [
                "https://e.com/blog/",
                "https://e.com/docs",
                "https://e.com/docs/a"
            ]
        );
        assert_eq!(out.stopped, "done");

        let o = opts(json!({"url": "https://e.com/blog/", "max_depth": 2, "exclude_paths": [""]}));
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 1, "only the start URL");
    }

    #[tokio::test]
    async fn path_filters_skip_redirect_targets_and_links_resolve_against_them() {
        // /moved redirects to the excluded /final/: the fetch reports the final URL.
        let o = opts(
            json!({"url": "https://e.com/", "max_depth": 2, "concurrency": 1, "exclude_paths": ["^/final/$"]}),
        );
        let asked = RefCell::new(Vec::new());
        let out = run(
            &o,
            &json!({}),
            None,
            |url, _| {
                asked.borrow_mut().push(url.clone());
                let found = match url.as_str() {
                    "https://e.com/" => Some(page(&url, r#"<a href="/moved">m</a>"#)),
                    "https://e.com/moved" => {
                        Some(page("https://e.com/final/", r#"<a href="z">z</a>"#))
                    }
                    "https://e.com/final/z" => Some(page(&url, "")),
                    _ => None,
                };
                async move { found.ok_or_else(|| "404 not found".to_string()) }
            },
            no_robots,
            |_| Box::pin(async {}),
        )
        .await;
        assert_eq!(
            *asked.borrow(),
            [
                "https://e.com/",
                "https://e.com/moved",
                "https://e.com/final/z"
            ]
        );
        assert_eq!((out.crawled, out.errors), (3, 0));
    }

    #[tokio::test]
    async fn response_items_are_sampled_but_every_item_is_emitted() {
        let o = opts(json!({"url": "https://e.com/p0", "max_pages": 30, "max_depth": 1}));
        // one seed linking to 20 pages
        let links: String = (1..=20)
            .map(|i| format!(r#"<a href="/p{i}">p</a>"#))
            .collect();
        let mut site: Vec<(String, String)> = vec![("https://e.com/p0".into(), links)];
        for i in 1..=20 {
            site.push((format!("https://e.com/p{i}"), String::new()));
        }
        let refs: Vec<(&str, &str)> = site.iter().map(|(u, h)| (u.as_str(), h.as_str())).collect();

        let emitted = RefCell::new(0usize);
        let out = run(
            &o,
            &json!({}),
            None,
            |url, _| {
                let found = refs
                    .iter()
                    .find(|(u, _)| *u == url)
                    .map(|(u, h)| page(u, h));
                async move { found.ok_or_else(|| "missing".to_string()) }
            },
            no_robots,
            |_| {
                *emitted.borrow_mut() += 1;
                Box::pin(async {})
            },
        )
        .await;

        assert_eq!(out.crawled, 21);
        assert_eq!(*emitted.borrow(), 21, "every page is streamed");
        assert_eq!(out.items.len(), SAMPLE_MAX, "the response only samples");
        // The reported count is the real one, not the sample size — reporting
        // items=10 for a 21-page crawl would silently cap forever.
        assert_eq!(out.item_count, 21);
    }

    #[tokio::test]
    async fn every_item_reaches_an_observer_of_the_crawl_in_seq_order_and_is_retained() {
        use crate::scrapling::crawl_feed::{CrawlFeedHub, FeedSink};
        use std::sync::{Arc, Mutex};

        /// Observes crawls k1 and k2; records every delivered event.
        struct Recorder(Mutex<Vec<Value>>);
        #[async_trait::async_trait]
        impl FeedSink for Recorder {
            fn is_observed(&self, crawl_id: &str) -> bool {
                matches!(crawl_id, "k1" | "k2")
            }

            async fn deliver(&self, event: Value) -> Result<(), String> {
                self.0.lock().unwrap().push(event);
                Ok(())
            }
        }

        let o = opts(json!({"url": "https://e.com/p0", "max_pages": 30, "max_depth": 1}));
        let links: String = (1..=15)
            .map(|i| format!(r#"<a href="/p{i}">p</a>"#))
            .collect();
        let mut site: Vec<(String, String)> = vec![("https://e.com/p0".into(), links)];
        for i in 1..=14 {
            site.push((format!("https://e.com/p{i}"), String::new()));
        }
        // /p15 is missing: an error item travels the same path.
        let refs: Vec<(&str, &str)> = site.iter().map(|(u, h)| (u.as_str(), h.as_str())).collect();

        let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
        let hub = CrawlFeedHub::new(recorder.clone());

        let mut feed = hub.start("k1").unwrap();
        let out = run(
            &o,
            &json!({}),
            None,
            |url, _| {
                let found = refs
                    .iter()
                    .find(|(u, _)| *u == url)
                    .map(|(u, h)| page(u, h));
                async move { found.ok_or_else(|| "404 not found".to_string()) }
            },
            no_robots,
            |item| feed.push(item),
        )
        .await;
        let summary = feed.finish(&json!({"crawled": out.crawled})).await;

        assert_eq!(out.crawled, 16);
        assert_eq!(out.errors, 1);
        assert_eq!(summary.retained, 16);
        assert_eq!(summary.dropped_events, 0);

        let seen = recorder.0.lock().unwrap().clone();
        assert_eq!(seen.len(), 17, "16 items + done, all of crawl k1");
        let page = hub.items(&json!({"crawl_id": "k1", "limit": 100})).unwrap();
        let retained = page["items"].as_array().unwrap();
        for (i, event) in seen[..16].iter().enumerate() {
            assert_eq!(event["crawl_id"], "k1");
            assert_eq!(event["seq"], json!(i + 1), "events arrive in seq order");
            assert_eq!(
                event["item"], retained[i]["item"],
                "live and retained agree"
            );
        }
        assert_eq!(seen[16]["event"], "done");
        // The RPC sample is the head of the same sequence, unchanged.
        assert_eq!(out.items.len(), SAMPLE_MAX);
        for (i, sample) in out.items.iter().enumerate() {
            assert_eq!(sample, &retained[i]["item"]);
        }
    }

    #[tokio::test]
    async fn a_slow_consumer_slows_the_crawl() {
        use crate::scrapling::crawl_feed::{CrawlFeedHub, FeedSink};
        use std::sync::{Arc, Mutex};
        use tokio::sync::Notify;

        /// Observes every crawl; each delivery waits for the gate.
        #[derive(Default)]
        struct Slow {
            gate: Notify,
            seen: Mutex<Vec<String>>,
        }
        #[async_trait::async_trait]
        impl FeedSink for Slow {
            fn is_observed(&self, _crawl_id: &str) -> bool {
                true
            }

            async fn deliver(&self, event: Value) -> Result<(), String> {
                self.gate.notified().await;
                let label = format!("{}:{}", event["event"], event["seq"]);
                self.seen.lock().unwrap().push(label);
                Ok(())
            }
        }

        let o = opts(json!({
            "start_urls": ["https://e.com/1", "https://e.com/2", "https://e.com/3"],
            "concurrency": 1,
            "max_depth": 0,
        }));
        let sink = Arc::new(Slow::default());
        let hub = CrawlFeedHub::new(sink.clone());
        let mut feed = hub.start("slow").unwrap();
        let started = RefCell::new(0usize);
        let payload = json!({});
        let crawl = run(
            &o,
            &payload,
            None,
            |url, _| {
                *started.borrow_mut() += 1;
                async move { Ok(page(&url, "")) }
            },
            no_robots,
            |item| feed.push(item),
        );
        let consumer = async {
            for answered in 0..3 {
                for _ in 0..20 {
                    tokio::task::yield_now().await;
                }
                assert_eq!(
                    *started.borrow(),
                    answered + 1,
                    "the crawl fetches nothing more while the consumer holds an item"
                );
                assert_eq!(sink.seen.lock().unwrap().len(), answered);
                sink.gate.notify_one();
            }
        };
        let (out, ()) = tokio::join!(crawl, consumer);
        assert_eq!(out.crawled, 3);

        let stats = json!({"crawled": out.crawled});
        let finish = feed.finish(&stats);
        sink.gate.notify_one();
        let summary = finish.await;
        assert_eq!(summary.dropped_events, 0);
        assert_eq!(
            *sink.seen.lock().unwrap(),
            [r#""item":1"#, r#""item":2"#, r#""item":3"#, r#""done":4"#]
        );
    }

    #[tokio::test]
    async fn item_count_counts_successes_only_and_errors_count_separately() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 1}));
        let site = [
            (
                "https://e.com/",
                r#"<a href="/gone">x</a><a href="/ok">y</a>"#,
            ),
            ("https://e.com/ok", ""),
        ];
        let out = run_on(&o, &site, &json!({})).await;
        assert_eq!(out.crawled, 3, "every visit counts as crawled");
        assert_eq!(out.errors, 1);
        assert_eq!(out.item_count, 2, "the failed page is not an item");
    }

    #[test]
    fn concurrency_is_clamped_to_the_server_cap() {
        let o = CrawlOpts::from_payload(&json!({"url": "https://e.com/"}), 5).unwrap();
        assert_eq!(
            o.concurrency, 5,
            "the oracle defaults to the configured ceiling"
        );
        let o = CrawlOpts::from_payload(&json!({"url": "https://e.com/", "concurrency": 99}), 5)
            .unwrap();
        assert_eq!(o.concurrency, 5);
        let o = CrawlOpts::from_payload(&json!({"url": "https://e.com/", "concurrency": 0}), 5)
            .unwrap();
        assert_eq!(o.concurrency, 1);
    }

    #[test]
    fn domain_keys_include_the_port_like_urllib_netloc() {
        assert_eq!(
            host_of("https://e.com:8443/a").as_deref(),
            Some("e.com:8443")
        );
        assert!(!same_site("e.com:8443", "e.com:9443"));
    }

    #[tokio::test]
    async fn negative_page_cap_starts_nothing() {
        let o = opts(json!({"url": "https://e.com/", "max_pages": -1}));
        let out = run_on(&o, &[("https://e.com/", "")], &json!({})).await;
        assert_eq!(out.crawled, 0);
        assert_eq!(out.stopped, "max_pages");
    }

    #[tokio::test]
    async fn crawl_sample_has_the_reduced_wrapper_shape() {
        let o = opts(json!({"url": "https://e.com/"}));
        let out = run_on(
            &o,
            &[("https://e.com/", "<h1>Hi</h1>")],
            &json!({"selectors": [{"name": "h", "css": "h1"}]}),
        )
        .await;
        assert_eq!(
            out.items,
            vec![json!({
                "url": "https://e.com/",
                "status": 200,
                "extracted": {"h": "Hi"},
            })]
        );
    }

    #[tokio::test]
    async fn crawl_items_carry_metadata_and_links_when_asked() {
        let o = opts(json!({"url": "https://e.com/", "max_depth": 0}));
        let site = [(
            "https://e.com/",
            r#"<html lang="en"><head><title>Home</title></head><body><a href="/a">a</a></body></html>"#,
        )];
        let out = run_on(
            &o,
            &site,
            &json!({"include_metadata": true, "include_links": true}),
        )
        .await;
        assert_eq!(
            out.items,
            vec![json!({"url": "https://e.com/", "status": 200,
                "metadata": {"title": "Home", "description": null, "language": "en", "canonical_url": null, "og": {}},
                "links": ["https://e.com/a"]})]
        );
        assert_eq!(
            out.items[0].as_object().unwrap().keys().collect::<Vec<_>>(),
            ["url", "status", "metadata", "links"]
        );
    }

    #[tokio::test]
    async fn safe_crawl_samples_keep_whole_links() {
        let o = opts(json!({
            "start_urls": ["https://e.com/a", "https://e.com/b", "https://e.com/c"],
            "concurrency": 1,
            "max_depth": 0,
        }));
        let html: String = (0..1500)
            .map(|i| format!(r#"<a href="/p{i:04}">x</a>"#))
            .collect();
        let out = run(
            &o,
            &json!({"include_links": true}),
            Some(crate::scrapling::page::SAFE_BODY_BUDGET),
            |url, _| {
                let html = html.clone();
                async move { Ok::<_, String>(page(&url, &html)) }
            },
            no_robots,
            |_| Box::pin(async {}),
        )
        .await;
        assert_eq!(out.items.len(), 3);
        for item in &out.items {
            let links = item["links"].as_array().unwrap();
            assert_eq!(
                links.len(),
                crate::scrapling::page::SAFE_BODY_BUDGET / 3 / 19
            ); // 1,149
            assert_eq!(links.last().unwrap(), "https://e.com/p1148");
        }
    }

    #[tokio::test]
    async fn safe_crawl_divides_body_budget_across_returned_samples_with_errors_in_place() {
        let o = opts(json!({
            "start_urls": ["https://e.com/a", "https://e.com/b", "https://e.com/c"],
            "concurrency": 1,
            "max_depth": 0,
        }));
        let payload = json!({"format": "text"});
        let out = run(
            &o,
            &payload,
            Some(crate::scrapling::page::SAFE_BODY_BUDGET),
            |url, _| async move {
                if url.ends_with("/b") {
                    Err("boom".to_string())
                } else {
                    Ok(page(&url, &format!("<p>{}</p>", "x".repeat(30_000))))
                }
            },
            no_robots,
            |_| Box::pin(async {}),
        )
        .await;
        let per_sample = crate::scrapling::page::SAFE_BODY_BUDGET / 3;

        assert_eq!(out.items[0]["url"], "https://e.com/a");
        assert_eq!(out.items[0]["content"].as_str().unwrap().len(), per_sample);
        assert_eq!(
            out.items[1],
            json!({"url": "https://e.com/b", "error": "boom"})
        );
        assert_eq!(out.items[2]["url"], "https://e.com/c");
        assert_eq!(out.items[2]["content"].as_str().unwrap().len(), per_sample);
    }

    #[tokio::test]
    async fn a_completion_batch_is_recorded_before_refilling_the_pool() {
        let o = opts(json!({
            "start_urls": ["https://e.com/1", "https://e.com/2", "https://e.com/3"],
            "concurrency": 2,
            "max_depth": 0,
        }));
        let events = RefCell::new(Vec::new());
        let out = run(
            &o,
            &json!({}),
            None,
            |url, _| {
                events.borrow_mut().push(format!("start:{url}"));
                async move { Ok(page(&url, "")) }
            },
            no_robots,
            |item| {
                events
                    .borrow_mut()
                    .push(format!("emit:{}", item["url"].as_str().unwrap()));
                Box::pin(async {})
            },
        )
        .await;
        assert_eq!(out.crawled, 3);

        let events = events.into_inner();
        let third_start = events
            .iter()
            .position(|event| event == "start:https://e.com/3")
            .unwrap();
        assert_eq!(
            events[..third_start]
                .iter()
                .filter(|event| event.starts_with("emit:"))
                .count(),
            2,
            "the oracle processes every task returned by FIRST_COMPLETED before refilling: {events:?}"
        );
    }

    #[test]
    fn missing_start_urls_and_bad_fetcher_are_rejected() {
        assert_eq!(
            CrawlOpts::from_payload(&json!({}), 5).unwrap_err(),
            "provide `start_urls`"
        );
        assert!(
            CrawlOpts::from_payload(&json!({"url": "u", "fetcher": "carrier"}), 5)
                .unwrap_err()
                .contains("unknown fetcher")
        );
    }

    #[test]
    fn wrapper_coercions_and_errors_match_python() {
        assert_eq!(
            CrawlOpts::from_payload(&json!({"url": "https://e.com/", "max_pages": [1]}), 5)
                .unwrap_err(),
            "int() argument must be a string, a bytes-like object or a real number, not 'list'"
        );
        assert_eq!(
            CrawlOpts::from_payload(&json!({"url": "https://e.com/", "max_depth": "x"}), 5)
                .unwrap_err(),
            "invalid literal for int() with base 10: 'x'"
        );
        assert_eq!(
            CrawlOpts::from_payload(&json!({"url": "https://e.com/", "fetcher": null}), 5)
                .unwrap_err(),
            "unknown fetcher: None (use http|stealthy|dynamic)"
        );
        assert_eq!(
            CrawlOpts::from_payload(&json!({"start_urls": [1]}), 5).unwrap_err(),
            "'int' object has no attribute 'decode'"
        );

        let options = opts(json!({
            "start_urls": "ab",
            "allowed_domains": {"EXAMPLE.COM": true},
            "same_domain": 0,
            "max_pages": " 2 "
        }));
        assert_eq!(options.start_urls, ["a", "b"]);
        assert_eq!(options.allowed_domains, ["example.com"]);
        assert!(!options.same_domain);
        assert_eq!(options.max_pages, 2);
    }

    #[test]
    fn per_page_payload_only_forwards_the_wrapper_allowlist() {
        let request = fetch_payload(
            &json!({
                "url": "https://old.invalid",
                "headers": {"x": "silently excluded by the oracle crawl wrapper"},
                "impersonate": "chrome",
                "timeout": 9,
                "selectors": [{"name": "h", "css": "h1"}],
                "format": "text",
                "main_content_only": false,
                "css_selector": "main",
                "include_html": true,
            }),
            "https://e.com/page",
        );
        assert_eq!(
            request,
            json!({
                "impersonate": "chrome",
                "timeout": 9,
                "url": "https://e.com/page",
                "selectors": [{"name": "h", "css": "h1"}],
                "format": "text",
                "main_content_only": false,
                "css_selector": "main",
            })
        );
    }

    #[test]
    fn an_absurd_download_delay_is_clamped_not_panicked_on() {
        for v in [1e20, f64::MAX] {
            let o = opts(json!({"url": "https://e.com/", "download_delay": v}));
            assert!(o.download_delay <= Duration::from_secs_f64(MAX_DOWNLOAD_DELAY_SECS));
        }
        assert_eq!(
            opts(json!({"url": "https://e.com/", "download_delay": f64::NAN})).download_delay,
            Duration::ZERO
        );
        assert_eq!(
            CrawlOpts::from_payload_for_mode(
                &json!({"url": "https://e.com/", "download_delay": 301}),
                5,
                SecurityMode::Compat,
            )
            .unwrap()
            .download_delay,
            Duration::from_secs(301)
        );
        assert_eq!(
            CrawlOpts::from_payload_for_mode(
                &json!({"url": "https://e.com/", "download_delay": -1}),
                5,
                SecurityMode::Compat,
            )
            .unwrap()
            .download_delay,
            Duration::ZERO
        );
        assert_eq!(
            CrawlOpts::from_payload(&json!({"url": "https://e.com/", "download_delay": [1]}), 5,)
                .unwrap_err(),
            "float() argument must be a string or a real number, not 'list'"
        );
    }

    #[test]
    fn deprecated_stream_name_echo_defaults_to_our_namespace() {
        assert_eq!(opts(json!({"url": "u"})).stream_name, "browser::crawl");
        assert_eq!(
            opts(json!({"url": "u", "stream_name": 3})).stream_name,
            json!(3)
        );
    }
}
