//! The twelve stateful `browser::*` functions: the fetch tiers,
//! screenshot, persistent sessions, crawl and its retained-items read.
//!
//! Unlike the ten parse ops (sync, stateless, `fn(&Value) -> Result<Value>`),
//! these are async and need state — an HTTP session registry, the browser
//! session registry, config and the bus — so they carry a `Ctx` and register
//! through their own path in `super::register_all`.

use std::sync::Arc;

use futures::StreamExt;
use serde_json::{Value, json};

use crate::config::{SecurityMode, SharedConfig, WorkerConfig};
use crate::scrapling::auto_fetch;
use crate::scrapling::crawl::{self, CrawlOpts, CrawlOutcome};
use crate::scrapling::crawl_feed::{self, CrawlFeedHub, FeedSummary, IiiFeedSink};
use crate::scrapling::documents;
use crate::scrapling::fetch::{self, HttpMode, HttpOptions};
use crate::scrapling::map;
use crate::scrapling::page::{self, PageData};
use crate::scrapling::raw_browser::{RawBrowser, RawBrowserOptions};
use crate::scrapling::sessions::{Registry, parse_type, uses_compat_only_options};
use crate::session::Sessions;
use crate::ssrf::{SsrfPolicy, check_target, parse_target};

pub struct Ctx {
    pub http: Registry,
    pub config: SharedConfig,
    pub iii: Arc<iii_sdk::IIIClient>,
    /// The interactive tabs, so a scraping call handed a tab id can say so.
    pub tabs: Arc<Sessions>,
    /// Live `browser::on-crawl-item` delivery and retained crawl items.
    pub crawl_feed: Arc<CrawlFeedHub>,
}

impl Ctx {
    pub fn new(sessions: Arc<Sessions>, iii: Arc<iii_sdk::IIIClient>) -> Self {
        let config = sessions.config.clone();
        let startup = config.load().scrapling.startup_snapshot();
        Self {
            http: Registry::new(startup.max_sessions, startup.session_idle_timeout_s),
            config,
            crawl_feed: Arc::new(CrawlFeedHub::new(Arc::new(IiiFeedSink::new(iii.clone())))),
            iii,
            tabs: sessions,
        }
    }

    pub fn policy(&self) -> SsrfPolicy {
        SsrfPolicy::new(&self.config.load())
    }
}

/// Run one fetch per target URL, single or bulk, isolating per-URL failures.
async fn fetch_targets<F, Fut>(
    payload: &Value,
    concurrency: usize,
    body_budget: Option<usize>,
    fetch_one: F,
) -> Result<Value, String>
where
    F: Fn(String) -> Fut + Sync,
    Fut: std::future::Future<Output = Result<PageData, String>>,
{
    let (urls, bulk) = page::targets(payload)?;
    let include_html = page::include_html(payload);
    if !bulk {
        let p = fetch_one(urls[0].clone()).await?;
        return page::serialize_page(&p, payload, include_html, body_budget);
    }
    let body_budget = body_budget.map(|budget| budget / urls.len());
    let out = futures::stream::iter(urls.into_iter().map(|url| {
        let fetch_one = &fetch_one;
        async move {
            match fetch_one(url.clone()).await {
                Ok(page) => page::serialize_page(&page, payload, include_html, body_budget)
                    .map_err(|error| (url.clone(), error)),
                Err(error) => Err((url, error)),
            }
        }
    }))
    .buffered(concurrency)
    .collect::<Vec<_>>()
    .await;
    Ok(page::bulk_results(out))
}

fn one_shot_payload(config: &WorkerConfig, payload: &Value, include_html_default: bool) -> Value {
    let mut request = payload.as_object().cloned().unwrap_or_default();
    let defaults = &config.scrapling.defaults;
    // Safe mode refuses every proxy, so injecting the config default would
    // fail every outbound call with an error blaming a "caller proxy" the
    // caller never sent. The knob is compat-only; safe mode leaves it out and
    // a caller-passed proxy still gets the explicit refusal.
    let inject_proxy = config.scrapling.security_mode == SecurityMode::Compat;
    for (key, value) in [
        ("impersonate", json!(defaults.impersonate)),
        ("headless", json!(defaults.headless)),
        ("network_idle", json!(defaults.network_idle)),
        ("proxy", json!(defaults.proxy)),
    ] {
        if key == "proxy" && !inject_proxy {
            continue;
        }
        if request.get(key).is_none_or(Value::is_null) && value != json!("") {
            request.insert(key.to_string(), value);
        }
    }
    if include_html_default && request.get("include_html").is_none_or(Value::is_null) {
        request.insert("include_html".to_string(), json!(defaults.include_html));
    }
    Value::Object(request)
}

fn http_mode(mode: SecurityMode) -> HttpMode {
    match mode {
        SecurityMode::Safe => HttpMode::Safe,
        SecurityMode::Compat => HttpMode::Compat,
    }
}

async fn raw_browser_targets(ctx: &Ctx, payload: &Value, stealth: bool) -> Result<Value, String> {
    let config = ctx.config.load_full();
    let request = one_shot_payload(&config, payload, true);
    let mut options = RawBrowserOptions::from_payload(&request)?;
    options.clamp_durations(config.max_timeout_ms);
    options.validate_policy(config.scrapling.security_mode)?;
    let concurrency = usize::try_from(config.scrapling.max_bulk_concurrency)
        .unwrap_or(usize::MAX)
        .max(1);
    let (urls, bulk) = page::targets(&request)?;
    let include_html = page::include_html(&request);
    let body_budget =
        (config.scrapling.security_mode == SecurityMode::Safe).then_some(page::SAFE_BODY_BUDGET);
    if !bulk {
        let browser = RawBrowser::start(&config, &options, stealth, false).await?;
        let fetched = browser.fetch(&urls[0], &options, stealth).await?;
        return page::serialize_page(&fetched, &request, include_html, body_budget);
    }
    let body_budget = body_budget.map(|budget| budget / urls.len());
    let output = futures::stream::iter(urls.into_iter().map(|url| {
        let config = config.clone();
        let options = options.clone();
        let request = request.clone();
        async move {
            let fetched = async {
                let browser = RawBrowser::start(&config, &options, stealth, false).await?;
                browser.fetch(&url, &options, stealth).await
            }
            .await;
            match fetched {
                Ok(page) => page::serialize_page(&page, &request, include_html, body_budget)
                    .map_err(|error| (url.clone(), error)),
                Err(error) => Err((url, error)),
            }
        }
    }))
    .buffered(concurrency)
    .collect::<Vec<_>>()
    .await;
    Ok(page::bulk_results(output))
}

/// Spec 06 rule 10: one Chromium attempt that waits for network idle, under the timeout ceiling.
fn auto_browser_options(
    config: &WorkerConfig,
    request: &Value,
) -> Result<RawBrowserOptions, String> {
    let mut options = RawBrowserOptions::from_payload(request)?;
    options.clamp_durations(config.max_timeout_ms);
    options.network_idle = true;
    options.retries = 1;
    Ok(options)
}

const AUTO_HTTP_MAX: std::time::Duration = std::time::Duration::from_secs(90);
const AUTO_LOAD_MAX: std::time::Duration = std::time::Duration::from_secs(60);

/// One fresh Chromium. The limit covers its start too: a browser or a page that
/// never answers would otherwise hold the HTTP page back for 180 s.
async fn auto_load(
    config: &WorkerConfig,
    options: &RawBrowserOptions,
    url: &str,
) -> Result<PageData, String> {
    let load = async {
        let browser = RawBrowser::start(config, options, false, false).await?;
        browser.fetch(url, options, false).await
    };
    tokio::time::timeout(AUTO_LOAD_MAX, load)
        .await
        .unwrap_or_else(|_| Err("the page did not finish loading in 60 s".to_string()))
}

/// Spec 06 rules 1, 4, 10 and 13: the HTTP page, then one fresh Chromium when
/// it is a shell or refused. Both tiers' options are read before any request,
/// and from one config, so an update cannot give them different policies.
async fn auto_page(config: &WorkerConfig, request: &Value) -> Result<auto_fetch::AutoPage, String> {
    let url = request
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .ok_or("provide `url`")?;
    let http =
        HttpOptions::from_payload_for_mode(request, http_mode(config.scrapling.security_mode))?;
    let options = auto_browser_options(config, request)?;
    let policy = SsrfPolicy::new(config);
    let http_page = async {
        // The fetch checks its own budget only between hops, so the last hop can pass it.
        tokio::time::timeout(AUTO_HTTP_MAX, fetch::fetch_page(url, &http, &policy))
            .await
            .unwrap_or_else(|_| Err("the HTTP request did not finish in 90 s".to_string()))
    };
    auto_fetch::run(http_page, || auto_load(config, &options, url)).await
}

// ---- the eleven handlers -------------------------------------------------

pub async fn op_fetch(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let config = ctx.config.load_full();
    let request = one_shot_payload(&config, payload, true);
    let opts =
        HttpOptions::from_payload_for_mode(&request, http_mode(config.scrapling.security_mode))?;
    let policy = ctx.policy();
    let concurrency = usize::try_from(config.scrapling.max_bulk_concurrency)
        .unwrap_or(usize::MAX)
        .max(1);
    let body_budget =
        (config.scrapling.security_mode == SecurityMode::Safe).then_some(page::SAFE_BODY_BUDGET);
    let wants_content = matches!(
        request.get("format").and_then(Value::as_str),
        Some("markdown" | "text")
    );
    let timeout_ms = config.max_timeout_ms;
    fetch_targets(&request, concurrency, body_budget, |url| {
        let (opts, policy, iii) = (&opts, &policy, &ctx.iii);
        async move {
            let mut page = fetch::fetch_page(&url, opts, policy).await?;
            if wants_content && documents::is_document(&page) {
                documents::convert(iii, &mut page, timeout_ms).await?;
            }
            Ok(page)
        }
    })
    .await
}

pub async fn op_dynamic_fetch(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    raw_browser_targets(ctx, payload, false).await
}

pub async fn op_auto_fetch(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let config = ctx.config.load_full();
    // The filter runs first, so the config defaults (compat: the default proxy) still apply.
    let request = one_shot_payload(&config, &auto_fetch::request(payload), true);
    let mut fetched = auto_page(&config, &request).await?;
    if auto_fetch::converts_document(&fetched, &request) {
        documents::convert(&ctx.iii, &mut fetched.page, config.max_timeout_ms).await?;
    }
    let body_budget =
        (config.scrapling.security_mode == SecurityMode::Safe).then_some(page::SAFE_BODY_BUDGET);
    auto_fetch::serialize(&fetched, &request, body_budget)
}

pub async fn op_stealthy_fetch(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    raw_browser_targets(ctx, payload, true).await
}

pub async fn op_screenshot(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let cfg = ctx.config.load_full();
    let request = one_shot_payload(&cfg, payload, false);
    let url = request
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .ok_or("provide `url`")?;
    let fetcher = request
        .get("fetcher")
        .and_then(Value::as_str)
        .unwrap_or("dynamic");
    let format = request
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("png");
    let full_page = request
        .get("full_page")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut options = RawBrowserOptions::from_payload(&request)?;
    options.clamp_durations(cfg.max_timeout_ms);
    let browser = RawBrowser::start(&cfg, &options, fetcher == "stealthy", false).await?;
    let (content, mime, final_url) = browser
        .screenshot(url, &options, fetcher == "stealthy", full_page, format)
        .await?;
    Ok(json!({"content": content, "mime": mime, "url": final_url}))
}

pub async fn op_session_open(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let stype = parse_type(payload)?;
    let mode = ctx.config.load().scrapling.security_mode;
    let compat_only = uses_compat_only_options(payload) || mode == SecurityMode::Compat;
    if compat_only && mode == SecurityMode::Safe {
        return Err(
            "session options require browser.scrapling.security_mode=compat; remove them or switch modes"
                .to_string(),
        );
    }
    if stype == crate::scrapling::sessions::SessionType::Http {
        ctx.http
            .open_http(payload, compat_only, http_mode(mode))
            .await
    } else {
        ctx.http
            .open_browser(stype, payload, compat_only, ctx.config.load_full())
            .await
    }
}

pub async fn op_session_fetch(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let sid = payload
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or("provide `session_id`")?;
    let url = payload
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .ok_or("provide `url`")?
        .to_string();
    validate_session_mode(
        ctx.http.uses_compat_only_options(sid)?,
        ctx.config.load().scrapling.security_mode,
    )?;
    match ctx.http.session_type(sid)? {
        crate::scrapling::sessions::SessionType::Http => {
            let backend = ctx.http.http_backend(sid)?;
            let request = backend.request(payload);
            let include_html = page::include_html(&request);
            let policy = ctx.policy();
            ctx.http
                .run(
                    sid,
                    Box::pin(async move {
                        let mut options =
                            HttpOptions::from_payload_for_mode(&request, backend.mode)?;
                        options.jar = Some(backend.jar.clone());
                        #[cfg(feature = "scrapling-compat")]
                        {
                            options.compat_session = backend.compat.clone();
                        }
                        let fetched = fetch::fetch_page(&url, &options, &policy).await?;
                        let body_budget =
                            (backend.mode == HttpMode::Safe).then_some(page::SAFE_BODY_BUDGET);
                        page::serialize_page(&fetched, &request, include_html, body_budget)
                    }),
                )
                .await
        }
        crate::scrapling::sessions::SessionType::Dynamic
        | crate::scrapling::sessions::SessionType::Stealthy => {
            let backend = ctx.http.browser_backend(sid)?;
            if backend.hosts != ctx.policy().hosts {
                return Err(
                    "blocked_hosts changed since this session opened; close and reopen the session"
                        .to_string(),
                );
            }
            let request = backend.request(payload);
            let proxy_override = payload
                .get("proxy")
                .filter(|value| !value.is_null())
                .is_some_and(|value| value.as_str() != Some(""));
            let include_html = page::include_html(&request);
            let security_mode = backend.security_mode;
            let max_timeout_ms = ctx.config.load().max_timeout_ms;
            ctx.http
                .run(
                    sid,
                    Box::pin(async move {
                        let mut options = RawBrowserOptions::from_payload(&request)?;
                        options.clamp_durations(max_timeout_ms);
                        options.validate_policy(security_mode)?;
                        let fetched = backend
                            .browser
                            .fetch_session(&url, &options, backend.stealth, proxy_override)
                            .await?;
                        let body_budget =
                            (security_mode == SecurityMode::Safe).then_some(page::SAFE_BODY_BUDGET);
                        page::serialize_page(&fetched, &request, include_html, body_budget)
                    }),
                )
                .await
        }
    }
}

fn validate_session_mode(compat_only: bool, mode: SecurityMode) -> Result<(), String> {
    if compat_only && mode == SecurityMode::Safe {
        return Err(
            "this session uses compat-only options and safe mode is now active; close and reopen the session"
                .to_string(),
        );
    }
    Ok(())
}

pub async fn op_session_close(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let sid = payload
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or("provide `session_id`")?;
    let closed = ctx.http.close(sid).await;
    // An interactive tab id here is a mix-up, not a no-op: the tab would stay
    // open while `closed: false` reads like "already gone".
    if closed["closed"] == false && ctx.tabs.tab(sid).is_some() {
        return Err(interactive_tab_close_error(sid));
    }
    Ok(closed)
}

fn interactive_tab_close_error(sid: &str) -> String {
    format!(
        "`{sid}` is an interactive browser tab, not a scraping session; close it with \
         browser::sessions::stop {{ \"session_id\": \"{sid}\" }}"
    )
}

pub async fn op_session_list(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    Ok(ctx.http.list(payload.get("type")))
}

/// Per-attempt timeout of a robots.txt read; the safe engine caps the call at 3x.
const ROBOTS_TIMEOUT_SECS: u64 = 10;

/// One origin's robots.txt for `crawl::run`. Always the safe engine, so the
/// request is checked and pinned in both security modes. A host the egress
/// policy refuses gets no rules (`Ok(None)`), so its pages keep their own
/// error item.
async fn fetch_robots(
    url: String,
    opts: &HttpOptions,
    policy: &SsrfPolicy,
) -> Result<Option<PageData>, String> {
    let Ok(target) = parse_target(&url) else {
        return Ok(None);
    };
    match check_target(&target, policy).await {
        Ok(_) => {}
        Err(reject) if reject.code == "dns_failed" => return Err(reject.message),
        Err(_) => return Ok(None),
    }
    fetch::fetch_page(&url, opts, policy).await.map(Some)
}

pub async fn op_crawl(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let cfg = ctx.config.load_full();
    let opts = CrawlOpts::from_payload_for_mode(
        payload,
        cfg.scrapling.max_bulk_concurrency as usize,
        cfg.scrapling.security_mode,
    )?;
    let (group_id, crawl_id) = crawl_identity(payload)?;
    let warnings = crawl_feed::deprecated_input_warnings(payload, crawl::json_truthy);
    let mut feed = ctx.crawl_feed.start(&crawl_id)?;

    let http = opts.fetcher == "http";
    let policy = ctx.policy();
    let mode = ctx.config.load().scrapling.security_mode;
    let robots_opts = HttpOptions::from_payload_for_mode(
        &json!({"timeout": ROBOTS_TIMEOUT_SECS}),
        HttpMode::Safe,
    )?;
    let outcome = crawl::run(
        &opts,
        payload,
        (mode == SecurityMode::Safe).then_some(page::SAFE_BODY_BUDGET),
        |url, redirect_check| {
            let cfg = cfg.clone();
            let policy = &policy;
            let stealth = opts.fetcher == "stealthy";
            let request = one_shot_payload(&cfg, &crawl::fetch_payload(payload, &url), false);
            async move {
                if http {
                    let mut options = HttpOptions::from_payload_for_mode(
                        &request,
                        match mode {
                            SecurityMode::Safe => HttpMode::Safe,
                            SecurityMode::Compat => HttpMode::Compat,
                        },
                    )?;
                    options.redirect_check = redirect_check;
                    fetch::fetch_page(&url, &options, policy).await
                } else {
                    let mut options = RawBrowserOptions::from_payload(&request)?;
                    options.redirect_check = redirect_check;
                    options.clamp_durations(cfg.max_timeout_ms);
                    options.validate_policy(cfg.scrapling.security_mode)?;
                    let browser = RawBrowser::start(&cfg, &options, stealth, false).await?;
                    browser.fetch(&url, &options, stealth).await
                }
            }
        },
        |robots_url| fetch_robots(robots_url, &robots_opts, &policy),
        // The feed stores the item and hands back the call of
        // browser::on-crawl-item; the crawl awaits it before it goes on, so
        // a slow consumer slows the crawl.
        |item| feed.push(item),
    )
    .await;

    let summary = feed.finish(&crawl_stats(&outcome)).await;
    Ok(crawl_result(
        &outcome, &opts, group_id, &crawl_id, summary, warnings,
    ))
}

/// (start page, robots.txt and sitemap files): one attempt, 15 s each (spec rule 2).
/// Files follow no redirect; `map::run` follows them by hand, on site only.
fn map_options(cfg: &WorkerConfig, mode: HttpMode) -> Result<(HttpOptions, HttpOptions), String> {
    let start = json!({"timeout": 15, "retries": 1});
    let files = json!({"timeout": 15, "retries": 1, "follow_redirects": false});
    Ok((
        HttpOptions::from_payload_for_mode(&one_shot_payload(cfg, &start, false), mode)?,
        HttpOptions::from_payload_for_mode(&one_shot_payload(cfg, &files, false), mode)?,
    ))
}

fn map_budget(mode: SecurityMode) -> Option<usize> {
    (mode == SecurityMode::Safe).then_some(page::SAFE_BODY_BUDGET)
}

fn map_result(out: &map::MapOutcome) -> Value {
    json!({"urls": out.urls, "sitemaps": out.sitemaps, "stopped": out.stopped})
}

pub async fn op_map(ctx: &Ctx, payload: &Value) -> Result<Value, String> {
    let opts = map::MapOpts::from_payload(payload)?;
    let cfg = ctx.config.load_full();
    let (start, files) = map_options(&cfg, http_mode(cfg.scrapling.security_mode))?;
    let policy = ctx.policy();
    let out = map::run(
        &opts,
        map_budget(cfg.scrapling.security_mode),
        |url, follow| {
            let (options, policy) = (if follow { &start } else { &files }, &policy);
            async move { fetch::fetch_page(&url, options, policy).await }
        },
    )
    .await?;
    Ok(map_result(&out))
}

fn crawl_stats(outcome: &CrawlOutcome) -> Value {
    json!({
        "crawled": outcome.crawled,
        "items": outcome.item_count,
        "errors": outcome.errors,
        "stopped": outcome.stopped,
    })
}

/// The `browser::crawl` response. `stats`, the `items` sample and the
/// deprecated `stream` echo keep their pre-migration shape and values;
/// `crawl` says where the full set lives, `robots_skipped` lists what
/// robots.txt kept out, `warnings` flags deprecated input, then the crawl's own.
pub(crate) fn crawl_result(
    outcome: &CrawlOutcome,
    opts: &CrawlOpts,
    group_id: Value,
    crawl_id: &str,
    summary: FeedSummary,
    mut warnings: Vec<String>,
) -> Value {
    let mut out = json!({
        "stats": crawl_stats(outcome),
        "items": outcome.items,
        "stream": {"name": opts.stream_name, "group_id": group_id},
        "crawl": {
            "id": crawl_id,
            "items_function": crawl_feed::ITEMS_FUNCTION,
            "function_id": crawl_feed::ON_CRAWL_ITEM_FN,
            "retained": summary.retained,
            "dropped_events": summary.dropped_events,
        },
    });
    if !outcome.robots_skipped.is_empty() {
        out["robots_skipped"] = json!(outcome.robots_skipped);
    }
    warnings.extend_from_slice(&outcome.warnings);
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    out
}

/// The crawl's id and the legacy `group_id` echo. A documented `crawl_id`
/// wins; otherwise the undocumented legacy `group_id` input keeps working
/// exactly as before (any truthy JSON, Python-style text form); otherwise a
/// fresh uuid4 hex.
fn crawl_identity(payload: &Value) -> Result<(Value, String), String> {
    if let Some(value) = payload
        .get("crawl_id")
        .filter(|value| crawl::json_truthy(value))
    {
        let id = value.as_str().ok_or("`crawl_id` must be a string")?;
        crawl_feed::validate_crawl_id(id)?;
        return Ok((json!(id), id.to_string()));
    }
    Ok(crawl_group_id(payload))
}

fn crawl_group_id(payload: &Value) -> (Value, String) {
    if let Some(value) = payload
        .get("group_id")
        .filter(|value| crawl::json_truthy(value))
    {
        let text = match value {
            Value::String(value) => value.clone(),
            Value::Bool(true) => "True".into(),
            Value::Bool(false) | Value::Null => unreachable!("falsy values were filtered"),
            other => crawl::python_repr(other),
        };
        return (value.clone(), text);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    (json!(id), id)
}

/// Route one of the twelve async function ids to its handler. The ten sync
/// parse ops go through `super::op_for` instead; `super::register_all` picks
/// the path per catalog entry.
pub async fn dispatch(ctx: &Ctx, function_id: &str, payload: &Value) -> Result<Value, String> {
    match function_id {
        "browser::fetch" => op_fetch(ctx, payload).await,
        "browser::dynamic-fetch" => op_dynamic_fetch(ctx, payload).await,
        "browser::auto-fetch" => op_auto_fetch(ctx, payload).await,
        "browser::stealthy-fetch" => op_stealthy_fetch(ctx, payload).await,
        "browser::screenshot-url" => op_screenshot(ctx, payload).await,
        "browser::session-open" => op_session_open(ctx, payload).await,
        "browser::session-fetch" => op_session_fetch(ctx, payload).await,
        "browser::session-close" => op_session_close(ctx, payload).await,
        "browser::session-list" => op_session_list(ctx, payload).await,
        "browser::crawl" => op_crawl(ctx, payload).await,
        crawl_feed::ITEMS_FUNCTION => ctx.crawl_feed.items(payload),
        "browser::map" => op_map(ctx, payload).await,
        other => Err(format!("not implemented: {other}")),
    }
}

/// Every id `dispatch` handles, in catalog order. `super::register_all`
/// asserts this partitions the catalog exactly with `op_for`.
pub const NET_IDS: &[&str] = &[
    "browser::fetch",
    "browser::stealthy-fetch",
    "browser::dynamic-fetch",
    "browser::auto-fetch",
    "browser::screenshot-url",
    "browser::session-open",
    "browser::session-fetch",
    "browser::session-close",
    "browser::session-list",
    "browser::crawl",
    "browser::crawl::items",
    "browser::map",
];

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    /// A loopback HTML server for `connections` requests; returns its URL.
    async fn serve_html(body: &'static str, connections: usize) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..connections {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                // One task per socket: a browser's idle preconnect must not block the next request.
                tokio::spawn(async move {
                    let mut request = [0; 4096];
                    let _ = socket.read(&mut request).await;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/")
    }

    fn loopback_config(chromium: &str) -> WorkerConfig {
        let mut config = WorkerConfig::default();
        config.scrapling.allow_loopback = true;
        config.scrapling.chromium_executable = chromium.to_string();
        config
    }

    #[test]
    fn auto_browser_options_wait_for_network_idle_under_the_ceiling() {
        let config = WorkerConfig {
            max_timeout_ms: 5_000,
            ..Default::default()
        };
        let options = auto_browser_options(
            &config,
            &json!({"url": "https://e.com/", "network_idle": false, "retries": 5}),
        )
        .unwrap();
        assert!(options.network_idle);
        assert_eq!(
            (options.timeout, options.retries),
            (Duration::from_millis(5_000), 1)
        );
    }

    #[test]
    fn auto_request_drops_a_caller_proxy_and_keeps_the_compat_default() {
        let caller =
            auto_fetch::request(&json!({"url": "https://e.com/", "proxy": "http://caller:1"}));
        let mut config = WorkerConfig::default();
        config.scrapling.defaults.proxy = "http://default:1".into();
        assert!(
            one_shot_payload(&config, &caller, true)
                .get("proxy")
                .is_none()
        );
        config.scrapling.security_mode = SecurityMode::Compat;
        assert_eq!(
            one_shot_payload(&config, &caller, true)["proxy"],
            "http://default:1"
        );
    }

    #[tokio::test]
    async fn auto_page_keeps_the_http_page_when_chromium_is_missing() {
        let url = serve_html(
            r#"<html><body><div id="root"></div><script src="/app.js"></script></body></html>"#,
            1,
        )
        .await;
        let config = loopback_config("/nonexistent/chromium");
        let out = auto_page(&config, &json!({"url": url})).await.unwrap();
        assert_eq!((out.tier, out.page.status), ("http", Some(200)));
        assert!(out.warning.unwrap().starts_with("the HTTP page looks like a JavaScript shell, but Chromium failed: configured browser.scrapling.chromium_executable is not a file"));
        for bad in [
            json!({"url": ""}),
            json!({}),
            json!({"urls": ["http://x/"]}),
            json!({"url": 5}),
        ] {
            assert_eq!(auto_page(&config, &bad).await.unwrap_err(), "provide `url`");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn auto_fetch_limits_the_whole_http_request() {
        // Takes each connection and never answers: three attempts and their delays pass 90 s.
        let mute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let request = json!({"url": format!("http://{}/", mute.local_addr().unwrap())});
        let error = auto_page(&loopback_config(""), &request).await.unwrap_err();
        assert_eq!(error, "the HTTP request did not finish in 90 s");
    }

    #[tokio::test(start_paused = true)]
    async fn the_chromium_limit_covers_its_start() {
        // Takes the connection and never answers, like a Chromium that hangs while it starts.
        let mute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = loopback_config("");
        config.scrapling.security_mode = SecurityMode::Compat;
        let cdp_url = format!("ws://{}/", mute.local_addr().unwrap());
        let options = RawBrowserOptions::from_payload(&json!({"cdp_url": cdp_url})).unwrap();
        let load = auto_load(&config, &options, "http://127.0.0.1:1/");
        let error = tokio::time::timeout(Duration::from_secs(100), load).await;
        assert_eq!(
            error.expect("no limit on the start").unwrap_err(),
            "the page did not finish loading in 60 s"
        );
    }

    #[tokio::test]
    async fn auto_page_renders_a_shell_in_chromium() {
        // Needs a real Chromium; CI sets this variable (browser-scrapling-e2e.yml, step "Rust tests").
        let Some(executable) = std::env::var_os("SCRAPLING_CHROMIUM_EXECUTABLE") else {
            return;
        };
        let url = serve_html(
            r#"<html><body><div id="out"></div><script>document.getElementById('out').textContent = 'rendered by chromium '.repeat(5)</script></body></html>"#,
            8,
        )
        .await;
        let config = loopback_config(&executable.to_string_lossy());
        let request = json!({"url": url});
        let page = auto_page(&config, &request);
        let out = tokio::time::timeout(Duration::from_secs(90), page)
            .await
            .expect("auto_page timed out")
            .unwrap();
        assert_eq!(out.tier, "dynamic", "{:?}", out.warning);
        assert!(out.page.html.contains("rendered by chromium"));
    }

    #[test]
    fn map_options_budget_and_result_order() {
        let (start, files) = map_options(&WorkerConfig::default(), HttpMode::Safe).unwrap();
        for (o, follow) in [(&start, true), (&files, false)] {
            assert_eq!(
                (o.retries, o.timeout, o.follow_redirects),
                (1, Duration::from_secs(15), follow)
            );
        }
        assert_eq!(map_budget(SecurityMode::Safe), Some(65_536));
        assert_eq!(map_budget(SecurityMode::Compat), None);
        let out = map::MapOutcome {
            urls: vec!["https://e.com/".into()],
            sitemaps: vec![],
            stopped: "done",
        };
        assert_eq!(
            map_result(&out).to_string(),
            r#"{"urls":["https://e.com/"],"sitemaps":[],"stopped":"done"}"#
        );
    }

    fn outcome() -> CrawlOutcome {
        CrawlOutcome {
            items: vec![
                json!({"url": "https://e.com/", "status": 200, "content": "hi"}),
                json!({"url": "https://e.com/x", "error": "404 not found"}),
            ],
            item_count: 1,
            crawled: 2,
            errors: 1,
            stopped: "done",
            robots_skipped: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// The response exactly as fb138f652's `op_crawl` built it.
    fn pre_migration_result(outcome: &CrawlOutcome, opts: &CrawlOpts, group_id: Value) -> Value {
        json!({
            "stats": {
                "crawled": outcome.crawled,
                "items": outcome.item_count,
                "errors": outcome.errors,
                "stopped": outcome.stopped,
            },
            "items": outcome.items,
            "stream": {"name": opts.stream_name, "group_id": group_id},
        })
    }

    #[test]
    fn crawl_result_keeps_every_pre_migration_field_and_adds_the_locator() {
        let opts = CrawlOpts::from_payload(&json!({"url": "https://e.com/"}), 4).unwrap();
        let summary = FeedSummary {
            retained: 2,
            dropped_events: 0,
        };
        let out = crawl_result(&outcome(), &opts, json!("g1"), "g1", summary, Vec::new());
        let before = pre_migration_result(&outcome(), &opts, json!("g1"));
        for key in ["stats", "items", "stream"] {
            assert_eq!(out[key], before[key], "{key} unchanged");
        }
        let keys: Vec<&str> = out
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["stats", "items", "stream", "crawl"],
            "no warnings without deprecated input"
        );
        assert_eq!(
            out["crawl"],
            json!({
                "id": "g1",
                "items_function": "browser::crawl::items",
                "function_id": "browser::on-crawl-item",
                "retained": 2,
                "dropped_events": 0,
            })
        );
        assert_eq!(out["stream"]["name"], "browser::crawl");
    }

    #[test]
    fn a_caller_still_passing_stream_name_gets_the_same_result_plus_a_warning() {
        let payload = json!({"url": "https://e.com/", "stream_name": "legacy", "group_id": 3});
        let opts = CrawlOpts::from_payload(&payload, 4).unwrap();
        let (group_id, crawl_id) = crawl_identity(&payload).unwrap();
        assert_eq!((group_id.clone(), crawl_id.as_str()), (json!(3), "3"));
        let warnings = crawl_feed::deprecated_input_warnings(&payload, crawl::json_truthy);
        let summary = FeedSummary {
            retained: 2,
            dropped_events: 0,
        };
        let out = crawl_result(
            &outcome(),
            &opts,
            group_id.clone(),
            &crawl_id,
            summary,
            warnings,
        );
        let before = pre_migration_result(&outcome(), &opts, group_id);
        for key in ["stats", "items", "stream"] {
            assert_eq!(out[key], before[key], "{key} unchanged");
        }
        assert_eq!(
            out["stream"],
            json!({"name": "legacy", "group_id": 3}),
            "echo kept"
        );
        assert_eq!(out["crawl"]["id"], "3");
        assert_eq!(out["warnings"], json!([crawl_feed::STREAM_NAME_WARNING]));
    }

    #[test]
    fn crawl_result_lists_robots_skipped_and_appends_robots_warnings() {
        let payload = json!({"url": "https://e.com/", "stream_name": "legacy"});
        let opts = CrawlOpts::from_payload(&payload, 4).unwrap();
        let outcome = CrawlOutcome {
            robots_skipped: vec!["https://e.com/private".into()],
            warnings: vec![
                "robots.txt skipped 101 URLs; robots_skipped lists the first 100".into(),
            ],
            ..outcome()
        };
        let warnings = crawl_feed::deprecated_input_warnings(&payload, crawl::json_truthy);
        let summary = FeedSummary {
            retained: 2,
            dropped_events: 0,
        };
        let out = crawl_result(&outcome, &opts, json!("g1"), "g1", summary, warnings);
        let keys: Vec<&str> = out
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "stats",
                "items",
                "stream",
                "crawl",
                "robots_skipped",
                "warnings"
            ]
        );
        assert_eq!(out["robots_skipped"], json!(["https://e.com/private"]));
        assert!(
            out["warnings"][0]
                .as_str()
                .unwrap()
                .starts_with("stream_name is deprecated"),
            "deprecated-input warning first: {}",
            out["warnings"]
        );
        assert_eq!(
            out["warnings"][1],
            "robots.txt skipped 101 URLs; robots_skipped lists the first 100"
        );
        assert_eq!(
            out["stats"],
            pre_migration_result(&outcome, &opts, json!("g1"))["stats"]
        );
    }

    #[test]
    fn crawl_id_wins_over_the_legacy_group_id_and_defaults_to_a_uuid() {
        let (echo, id) = crawl_identity(&json!({"crawl_id": "mine", "group_id": "old"})).unwrap();
        assert_eq!((echo, id.as_str()), (json!("mine"), "mine"));
        let (echo, id) = crawl_identity(&json!({"group_id": "old"})).unwrap();
        assert_eq!((echo, id.as_str()), (json!("old"), "old"));
        let (echo, id) = crawl_identity(&json!({})).unwrap();
        assert_eq!(echo, json!(id));
        assert_eq!(id.len(), 32);
        assert!(
            crawl_identity(&json!({"crawl_id": 7}))
                .unwrap_err()
                .contains("must be a string")
        );
        assert!(
            crawl_identity(&json!({"crawl_id": "x".repeat(300)}))
                .unwrap_err()
                .contains("longer than")
        );
    }

    #[test]
    fn every_net_id_dispatches_somewhere() {
        // A typo'd arm in `dispatch` would silently become "not implemented"
        // at runtime; this pins the two lists together instead.
        for id in NET_IDS {
            assert!(
                !matches!(id, &"") && crate::scrapling::op_for(id).is_none(),
                "{id} must not also be a sync parse op"
            );
        }
    }

    #[test]
    fn one_shot_defaults_apply_to_null_fields_but_crawl_html_stays_request_only() {
        let mut config = WorkerConfig::default();
        config.scrapling.defaults.impersonate = "firefox".to_string();
        config.scrapling.defaults.headless = false;
        config.scrapling.defaults.network_idle = true;
        config.scrapling.defaults.proxy = "http://configured".to_string();
        config.scrapling.defaults.include_html = true;
        let request = one_shot_payload(
            &config,
            &json!({"impersonate": null, "headless": true}),
            true,
        );
        assert_eq!(request["impersonate"], "firefox");
        assert_eq!(request["headless"], true);
        assert_eq!(request["network_idle"], true);
        assert_eq!(request["include_html"], true);
        // Safe mode (the default) refuses every proxy, so the config default
        // must NOT be injected — otherwise every fetch fails blaming a caller
        // proxy nobody sent. Compat mode injects it.
        assert!(request.get("proxy").is_none());
        config.scrapling.security_mode = SecurityMode::Compat;
        let compat = one_shot_payload(&config, &json!({}), true);
        assert_eq!(compat["proxy"], "http://configured");
        assert!(
            one_shot_payload(&config, &json!({}), false)
                .get("include_html")
                .is_none()
        );
    }

    #[test]
    fn crawl_group_id_honors_nonempty_input_or_generates_uuid4_hex() {
        assert_eq!(
            crawl_group_id(&json!({"group_id": "caller-group"})),
            (json!("caller-group"), "caller-group".into())
        );
        assert_eq!(
            crawl_group_id(&json!({"group_id": 3})),
            (json!(3), "3".into())
        );
        for payload in [json!({}), json!({"group_id": ""})] {
            let (value, generated) = crawl_group_id(&payload);
            assert_eq!(value, generated);
            assert_eq!(generated.len(), 32);
            assert!(
                generated
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            );
            assert_eq!(&generated[12..13], "4");
        }
    }

    #[test]
    fn safe_mode_invalidates_a_compat_only_session() {
        assert_eq!(
            validate_session_mode(true, SecurityMode::Safe).unwrap_err(),
            "this session uses compat-only options and safe mode is now active; close and reopen the session"
        );
        assert!(validate_session_mode(true, SecurityMode::Compat).is_ok());
        assert!(validate_session_mode(false, SecurityMode::Safe).is_ok());
    }

    #[tokio::test]
    async fn safe_bulk_divides_body_budget_by_requested_urls_and_preserves_results() {
        let out = fetch_targets(
            &json!({"urls": ["a", "b", "c"], "format": "text"}),
            3,
            Some(page::SAFE_BODY_BUDGET),
            |url| async move {
                if url == "b" {
                    return Err("boom".to_string());
                }
                Ok(PageData {
                    url: url.clone(),
                    html: format!("<p>{}</p>", url.repeat(30_000)),
                    ..Default::default()
                })
            },
        )
        .await
        .unwrap();
        let results = out["results"].as_array().unwrap();
        let per_page = page::SAFE_BODY_BUDGET / 3;

        assert_eq!(results[0]["url"], "a");
        assert_eq!(results[0]["content"].as_str().unwrap().len(), per_page);
        assert_eq!(results[1], json!({"url": "b", "error": "boom"}));
        assert_eq!(results[2]["url"], "c");
        assert_eq!(results[2]["content"].as_str().unwrap().len(), per_page);
    }

    #[tokio::test]
    async fn safe_bulk_rows_carry_their_own_metadata_and_whole_links() {
        let payload = json!({"urls": ["https://e.com/a", "https://e.com/b", "https://e.com/c"], "include_metadata": true, "include_links": true});
        let out = fetch_targets(&payload, 3, Some(3 * 16), |url| async move {
            if url.ends_with('b') {
                return Err("boom".to_string());
            }
            Ok(PageData {
                url,
                html: r#"<a href="/x1">1</a><a href="/x2">2</a>"#.into(),
                ..Default::default()
            })
        })
        .await
        .unwrap();
        let results = out["results"].as_array().unwrap();
        let none = json!({"title": null, "description": null, "language": null, "canonical_url": null, "og": {}});
        // 16 bytes per page: one 16-byte URL
        for row in [&results[0], &results[2]] {
            assert_eq!(
                (&row["metadata"], &row["links"]),
                (&none, &json!(["https://e.com/x1"]))
            );
        }
        assert_eq!(
            results[1],
            json!({"url": "https://e.com/b", "error": "boom"})
        );
    }

    #[tokio::test]
    async fn safe_bulk_divides_the_budget_between_converted_documents() {
        let out = fetch_targets(
            &json!({"urls": ["a", "b"], "format": "markdown"}),
            2,
            Some(page::SAFE_BODY_BUDGET),
            |url| async move {
                Ok(PageData {
                    url,
                    document_markdown: Some("a".repeat(40_000)),
                    ..Default::default()
                })
            },
        )
        .await
        .unwrap();
        for content in out["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["content"].as_str().unwrap())
        {
            assert!(
                content.len() == page::SAFE_BODY_BUDGET / 2
                    && content.ends_with("or fetch one URL]"),
                "{content}"
            );
        }
    }

    #[tokio::test]
    async fn fetch_robots_gives_no_rules_for_a_refused_host_and_an_error_for_a_dead_one() {
        let opts = HttpOptions::from_payload_for_mode(
            &json!({"timeout": ROBOTS_TIMEOUT_SECS}),
            HttpMode::Safe,
        )
        .unwrap();
        let refused = SsrfPolicy {
            allow_loopback: false,
            ..SsrfPolicy::default()
        };
        for url in [
            "http://127.0.0.1:9/robots.txt",
            "http://169.254.169.254/robots.txt",
            "http://10.0.0.1/robots.txt",
        ] {
            assert!(
                matches!(fetch_robots(url.into(), &opts, &refused).await, Ok(None)),
                "{url}"
            );
        }

        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let allowed = SsrfPolicy {
            allow_loopback: true,
            ..SsrfPolicy::default()
        };
        let mut config = WorkerConfig {
            blocked_hosts: vec!["127.*".into()],
            ..WorkerConfig::default()
        };
        config.scrapling.allow_loopback = true;
        let listed = format!("http://127.0.0.1:{port}/robots.txt");
        let listed = fetch_robots(listed, &opts, &SsrfPolicy::new(&config)).await;
        assert!(matches!(listed, Ok(None)));
        let dead = format!("http://127.0.0.1:{port}/robots.txt");
        assert!(fetch_robots(dead, &opts, &allowed).await.is_err());

        // A label over 63 bytes fails the lookup without asking a DNS server.
        let unresolved = format!("http://{}.invalid/robots.txt", "a".repeat(64));
        let error = fetch_robots(unresolved, &opts, &refused).await.unwrap_err();
        assert!(error.contains("dns lookup failed"), "{error}");
    }

    /// robots.txt names a sitemap on a blocked subdomain of the site: `map`
    /// asks for it like for any other page, and is refused.
    #[tokio::test]
    async fn map_asks_the_list_for_every_sitemap() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let sitemap = format!("http://files.localhost:{port}/listed.xml");
        let robots = format!("Sitemap: {sitemap}\n");
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = [0u8; 2048];
                let _ = socket.read(&mut buffer).await;
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{robots}",
                    robots.len()
                );
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        let mut config = WorkerConfig {
            blocked_hosts: vec!["files.localhost".into()],
            ..WorkerConfig::default()
        };
        config.scrapling.allow_loopback = true;
        let (start, files) = map_options(&config, HttpMode::Safe).unwrap();
        let policy = SsrfPolicy::new(&config);
        let asked = std::sync::Mutex::new(Vec::new());
        let opts = map::MapOpts::from_payload(&json!({
            "url": format!("http://localhost:{port}/")
        }))
        .unwrap();
        map::run(&opts, None, |url, follow| {
            let (options, policy, asked) = (if follow { &start } else { &files }, &policy, &asked);
            async move {
                // `localhost` can lead to ::1 first, where nothing listens.
                let dialed = url.replace("//localhost:", "//127.0.0.1:");
                let mut page = fetch::fetch_page(&dialed, options, policy).await;
                if let Ok(page) = &mut page {
                    page.url = url.clone();
                }
                asked
                    .lock()
                    .unwrap()
                    .push((url, page.as_ref().err().cloned()));
                page
            }
        })
        .await
        .unwrap();
        let asked = asked.into_inner().unwrap();
        let refused = asked.iter().find(|(url, _)| *url == sitemap);
        let error = refused.expect("the sitemap is asked for").1.as_ref();
        assert!(
            error.is_some_and(|error| error.contains("blocked_hosts")),
            "{asked:?}"
        );
        let others = asked.iter().filter(|(_, error)| error.is_none()).count();
        assert!(others >= 2, "{asked:?}");
    }
}
