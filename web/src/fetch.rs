//! The HTTP call for `web::fetch`: SSRF-checked, IP-pinned, manual redirect
//! loop with per-hop re-validation, byte-capped streaming read, and
//! page-reading transforms. `execute_fetch` lands in Task 9; this file
//! starts with the pure helpers.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures::StreamExt;
use serde_json::{Value, json};

use crate::config::WebConfig;
use crate::content::{self, ContentOpts};
use crate::convert::{
    ACCEPT_LANGUAGE, BROWSER_USER_AGENT, MAX_NESTING_DEPTH, accept_header_for, extract_text,
    html_to_markdown, is_image_mime, is_viewable_image_mime, max_tag_depth,
};
use crate::schemas::{FetchPayload, PageFormat, ResponseFormat};
use crate::ssrf::{SsrfPolicy, check_target, parse_target};

const DENY_ON_REDIRECT: [&str; 3] = ["authorization", "cookie", "proxy-authorization"];

/// Default to `default_timeout_ms`, never exceed `max_timeout_ms`.
pub fn resolve_timeout(p: &FetchPayload, cfg: &WebConfig) -> u64 {
    p.timeout_ms
        .unwrap_or(cfg.default_timeout_ms)
        .min(cfg.max_timeout_ms)
}

/// Raw fetches default to the hard ceiling; page mode defaults to the
/// context-safe `default_response_bytes`. Never exceed `max_response_bytes`.
pub fn resolve_max_bytes(p: &FetchPayload, cfg: &WebConfig) -> u64 {
    let fallback = if p.format.is_some() {
        cfg.default_response_bytes
    } else {
        cfg.max_response_bytes
    };
    p.max_bytes.unwrap_or(fallback).min(cfg.max_response_bytes)
}

/// Build the content-pipeline options from the payload for a given page format.
pub fn build_content_opts(p: &FetchPayload, format: PageFormat) -> ContentOpts {
    ContentOpts {
        format,
        content_filter: p.content_filter.clone(),
        target_elements: p.target_elements.clone().unwrap_or_default(),
        excluded_tags: p.excluded_tags.clone().unwrap_or_default(),
        include_links: p.include_links.unwrap_or(false),
        include_media: p.include_media.unwrap_or(false),
    }
}

/// If `json` is set, stringify it into the body and set content-type to
/// application/json (only when the caller didn't set one). `json` wins.
pub fn apply_json_payload(
    p: &FetchPayload,
    mut headers: BTreeMap<String, String>,
) -> (Option<String>, BTreeMap<String, String>) {
    let Some(json) = &p.json else {
        return (p.body.clone(), headers);
    };
    let has_ct = headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("content-type"));
    if !has_ct {
        headers.insert("content-type".to_string(), "application/json".to_string());
    }
    (Some(json.to_string()), headers)
}

/// Strip auth/cookie when the redirect leaves the origin OR downgrades
/// https→http (a same-host downgrade still leaks creds in cleartext).
pub fn strip_cross_origin_auth(
    headers: BTreeMap<String, String>,
    from: &reqwest::Url,
    to: &reqwest::Url,
) -> BTreeMap<String, String> {
    let same_host = from.host_str() == to.host_str()
        && from.port_or_known_default() == to.port_or_known_default();
    let downgrade = from.scheme() == "https" && to.scheme() == "http";
    if same_host && !downgrade {
        return headers;
    }
    headers
        .into_iter()
        .filter(|(k, _)| !DENY_ON_REDIRECT.contains(&k.to_lowercase().as_str()))
        .collect()
}

pub fn encode_body(bytes: &[u8], format: ResponseFormat) -> String {
    match format {
        ResponseFormat::Base64 => STANDARD.encode(bytes),
        // text and json both return raw utf8 in `body`; json parsing is additive.
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub fn try_parse_json(text: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// Stop at the first chunk that exceeds the cap. An exact fit needs
/// another read to distinguish EOF from truncation. Any error we read
/// is a transport error, even if the buffer is already full.
pub async fn read_capped<S>(mut stream: S, cap: u64) -> Result<(Vec<u8>, bool), String>
where
    S: futures::Stream<Item = reqwest::Result<bytes::Bytes>> + Unpin,
{
    let cap = cap as usize;
    let mut buf: Vec<u8> = Vec::new();
    while let Some(item) = stream.next().await {
        let chunk = match item {
            Ok(c) => c,
            Err(e) => return Err(e.to_string()),
        };
        if buf.len() + chunk.len() > cap {
            let remaining = cap.saturating_sub(buf.len());
            buf.extend_from_slice(&chunk[..remaining]);
            return Ok((buf, true)); // truncation is terminal; drop the stream
        }
        buf.extend_from_slice(&chunk);
    }
    Ok((buf, false))
}

struct RawResponse {
    status: u16,
    status_text: String,
    headers: BTreeMap<String, String>,
    bytes: Vec<u8>,
    truncated: bool,
}

enum Outcome {
    Response(RawResponse),
    Timeout,
    Transport(String),
}

fn error_envelope(code: &str, message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": code, "message": message.into() })
}

pub(crate) fn timeout_envelope(timeout_ms: u64, offset: Option<u64>) -> Value {
    // When paging, a smaller window need not shrink the download.
    let hint = if offset.is_some() {
        "raise timeout_ms"
    } else {
        "raise timeout_ms or shrink response with smaller max_bytes"
    };
    error_envelope(
        "timeout",
        format!("request timed out after {timeout_ms}ms ({hint})"),
    )
}

/// Flatten reqwest headers into a lower-cased string map, joining repeated
/// headers (e.g. set-cookie) with ", ".
fn flatten_headers(h: &reqwest::header::HeaderMap) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in h.iter() {
        let k = name.as_str().to_lowercase();
        let v = value.to_str().unwrap_or("").to_string();
        out.entry(k)
            .and_modify(|existing| {
                existing.push_str(", ");
                existing.push_str(&v);
            })
            .or_insert(v);
    }
    out
}

/// Drop any caller-supplied Host header so reqwest derives it from the URL.
fn without_host(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("host"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// How much of a response body is read: `max`, `html` for an HTML one and
/// `image` for an image.
#[derive(Clone, Copy)]
struct ReadCap {
    max: u64,
    html: u64,
    image: u64,
}

/// One HTTP request, pinned to `address`. SNI/cert/Host stay on the URL
/// hostname; only the TCP target is overridden (DNS-rebinding defense).
async fn perform_request(
    target: &crate::ssrf::ParsedTarget,
    address: SocketAddr,
    method: &str,
    headers: &BTreeMap<String, String>,
    body: Option<&str>,
    timeout: Duration,
    cap: ReadCap,
) -> Outcome {
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .resolve(&target.hostname, address)
        .pool_max_idle_per_host(0)
        .timeout(timeout)
        .build()
    {
        Ok(c) => c,
        Err(e) => return Outcome::Transport(e.to_string()),
    };

    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req = client.request(m, target.url.clone());
    for (k, v) in without_host(headers) {
        req = req.header(k, v);
    }
    if let Some(b) = body
        && method != "GET"
        && method != "HEAD"
    {
        req = req.body(b.to_string());
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return if e.is_timeout() {
                Outcome::Timeout
            } else {
                Outcome::Transport(e.to_string())
            };
        }
    };

    let status = resp.status().as_u16();
    let status_text = resp.status().canonical_reason().unwrap_or("").to_string();
    let headers = flatten_headers(resp.headers());
    let content_type = headers.get("content-type");
    let max_bytes = if is_html(content_type) {
        cap.html
    } else if is_image_mime(&bare_mime(content_type)) {
        cap.image
    } else {
        cap.max
    };
    // Box::pin so the `Unpin` bound on read_capped holds regardless of
    // reqwest's internal stream type.
    let (bytes, truncated) = match read_capped(Box::pin(resp.bytes_stream()), max_bytes).await {
        Ok(v) => v,
        Err(e) => return Outcome::Transport(e),
    };
    Outcome::Response(RawResponse {
        status,
        status_text,
        headers,
        bytes,
        truncated,
    })
}

pub async fn execute_fetch(payload: FetchPayload, cfg: &WebConfig) -> Value {
    let method = payload.normalized_method();
    let follow_redirects = payload.follow_redirects.unwrap_or(true);
    let page_format = payload.format;
    let response_format = if page_format.is_some() {
        ResponseFormat::Text
    } else {
        payload.response_format.unwrap_or(ResponseFormat::Text)
    };
    let timeout_ms = resolve_timeout(&payload, cfg);
    let timeout = Duration::from_millis(timeout_ms);
    // With `offset` the answer is a window of the page's text, so the page
    // is read up to the ceiling and the window, not the download, is
    // `max_bytes` long.
    let offset = page_format.and(payload.offset);
    let window = offset.map(|offset| (offset, resolve_max_bytes(&payload, cfg)));
    let max_bytes = if window.is_some() {
        cfg.max_response_bytes
    } else {
        resolve_max_bytes(&payload, cfg)
    };
    let content_opts = page_format.map(|f| build_content_opts(&payload, f));
    // HTML that is converted (markdown, text, or the content options) is
    // read for a window only as far as it is converted.
    let converts = matches!(page_format, Some(PageFormat::Markdown | PageFormat::Text))
        || content_opts.as_ref().is_some_and(ContentOpts::is_enriched);
    let read_cap = ReadCap {
        max: max_bytes,
        html: if window.is_some() && converts {
            max_bytes.min(cfg.max_transform_bytes)
        } else {
            max_bytes
        },
        // Images use the same streaming cap with or without `offset`.
        image: window.map_or(max_bytes, |(_, len)| len),
    };
    let policy = SsrfPolicy {
        allow_loopback: cfg.allow_loopback,
    };

    let mut current_url = payload.url.clone();

    // Build base headers: page mode injects a browser UA + Accept + Accept-Language
    // for headers the caller didn't supply; otherwise the configured UA.
    let caller_keys: std::collections::BTreeSet<String> = payload
        .headers
        .as_ref()
        .map(|h| h.keys().map(|k| k.to_lowercase()).collect())
        .unwrap_or_default();
    let browser_ua_injected = page_format.is_some() && !caller_keys.contains("user-agent");

    let mut base: BTreeMap<String, String> = BTreeMap::new();
    base.insert(
        "user-agent".to_string(),
        if browser_ua_injected {
            BROWSER_USER_AGENT.to_string()
        } else {
            cfg.user_agent.clone()
        },
    );
    if let Some(f) = page_format {
        if !caller_keys.contains("accept") {
            base.insert("accept".to_string(), accept_header_for(f).to_string());
        }
        if !caller_keys.contains("accept-language") {
            base.insert("accept-language".to_string(), ACCEPT_LANGUAGE.to_string());
        }
    }
    if let Some(h) = &payload.headers {
        for (k, v) in h {
            // caller wins case-insensitively: drop any default we injected
            // under a different case, then keep the caller's header verbatim.
            base.retain(|bk, _| !bk.eq_ignore_ascii_case(k));
            base.insert(k.clone(), v.clone());
        }
    }
    let (effective_body, mut current_headers) = apply_json_payload(&payload, base);

    let mut redirect_chain: Vec<String> = Vec::new();

    for hop in 0..=cfg.max_redirects {
        let parsed = match parse_target(&current_url) {
            Ok(p) => p,
            Err(e) => return error_envelope("invalid_url", e),
        };
        let resolved = match check_target(&parsed, &policy).await {
            Ok(r) => r,
            Err(rej) => return error_envelope(rej.code, rej.message),
        };
        let socket = SocketAddr::new(resolved.address, resolved.port);

        let mut outcome = perform_request(
            &parsed,
            socket,
            &method,
            &current_headers,
            effective_body.as_deref(),
            timeout,
            read_cap,
        )
        .await;

        // Cloudflare cf-mitigated:challenge: retry the SAME hop once with the
        // honest UA. Only when we injected the browser UA, GET/HEAD, 403+challenge.
        if browser_ua_injected
            && (method == "GET" || method == "HEAD")
            && let Outcome::Response(r) = &outcome
            && r.status == 403
            && r.headers.get("cf-mitigated").map(|s| s.as_str()) == Some("challenge")
        {
            let mut retry_headers = current_headers.clone();
            retry_headers.insert("user-agent".to_string(), cfg.user_agent.clone());
            outcome = perform_request(
                &parsed,
                socket,
                &method,
                &retry_headers,
                effective_body.as_deref(),
                timeout,
                read_cap,
            )
            .await;
        }

        let resp = match outcome {
            Outcome::Timeout => return timeout_envelope(timeout_ms, offset),
            Outcome::Transport(m) => return error_envelope("transport_error", m),
            Outcome::Response(r) => r,
        };

        // Redirect handling.
        if follow_redirects
            && (300..400).contains(&resp.status)
            && let Some(location) = resp.headers.get("location")
        {
            let next = match parsed.url.join(location) {
                Ok(u) => u,
                Err(_) => {
                    return error_envelope(
                        "transport_error",
                        format!("redirect target is not a valid URL: {location}"),
                    );
                }
            };
            if hop == cfg.max_redirects {
                return error_envelope(
                    "too_many_redirects",
                    format!("exceeded max_redirects ({})", cfg.max_redirects),
                );
            }
            redirect_chain.push(current_url.clone());
            current_headers = strip_cross_origin_auth(current_headers, &parsed.url, &next);
            current_url = next.to_string();
            continue;
        }
        // 3xx without Location: fall through and return the response.

        let html_cap = (read_cap.html < read_cap.max).then_some(read_cap.html);
        let (resp, cut_html) = match window {
            Some((_, max)) => fit_for_window(resp, max, html_cap),
            None => (resp, false),
        };
        let cut = resp.truncated;
        let out = shape_response(
            resp,
            page_format,
            response_format,
            &redirect_chain,
            cfg,
            content_opts.as_ref(),
            &current_url,
        )
        .await;
        return match window {
            Some((offset, max)) => paged(renote(out, cut, cut_html), offset, max),
            None => out,
        };
    }

    error_envelope(
        "too_many_redirects",
        format!("exceeded max_redirects ({})", cfg.max_redirects),
    )
}

/// The window of `len` bytes of `body` that starts at `offset`, both ends on
/// character boundaries, and where the next window starts while the text
/// goes on.
/// A window shorter than the character at its start holds that character
/// whole, so every window moves the reading on.
pub fn window_of(body: &str, offset: u64, len: u64) -> (&str, Option<u64>) {
    let total = body.len();
    let mut start = usize::try_from(offset).unwrap_or(usize::MAX).min(total);
    while !body.is_char_boundary(start) {
        start += 1;
    }
    let mut end = start
        .saturating_add(usize::try_from(len).unwrap_or(usize::MAX))
        .min(total);
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    if end == start && start < total {
        end += 1;
        while !body.is_char_boundary(end) {
            end += 1;
        }
    }
    let next = (end < total).then_some(end as u64);
    (&body[start..end], next)
}

/// A response read for a window, cut back to what page reading handles:
/// an image to the window's length, as without `offset`. `html_cap` is
/// where HTML that is converted stops being read, when that is short of the
/// ceiling; says whether it was cut there.
fn fit_for_window(
    mut resp: RawResponse,
    window: u64,
    html_cap: Option<u64>,
) -> (RawResponse, bool) {
    let content_type = resp.headers.get("content-type");
    if is_html(content_type) {
        let cut = html_cap.is_some_and(|cap| resp.truncated && resp.bytes.len() as u64 >= cap);
        return (resp, cut);
    }
    let mime = bare_mime(content_type);
    let cap = usize::try_from(window).unwrap_or(usize::MAX);
    if is_image_mime(&mime) && resp.bytes.len() > cap {
        resp.bytes.truncate(cap);
        resp.truncated = true;
    }
    (resp, false)
}

/// A content type's media type alone, lower-cased.
fn bare_mime(content_type: Option<&String>) -> String {
    content_type
        .and_then(|ct| ct.split(';').next())
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

fn is_html(content_type: Option<&String>) -> bool {
    let mime = content_type
        .and_then(|ct| ct.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    mime == "text/html" || mime == "application/xhtml+xml"
}

const MAX_BYTES_NOTE: &str =
    "\n\n[Content truncated at max_bytes — the page continues beyond this point]";
const MAX_TRANSFORM_NOTE: &str = "\n\n[Content truncated at max_transform_bytes, the most of a page that is converted — the page continues beyond this point]";
const CEILING_NOTE: &str = "\n\n[Content truncated at max_response_bytes, the most of a page that is read — the page continues beyond this point]";

/// With `offset`, `max_bytes` is the window, not where the page was cut: a
/// page is cut at `max_transform_bytes` (HTML that is converted) or at the
/// ceiling, and the note names the one that applied. Only a body `web` cut
/// and converted to markdown or text carries the note it added, as
/// `shape_response` adds it; any other page whose own text ends that way is
/// left as it is.
fn renote(mut out: Value, cut: bool, cut_html: bool) -> Value {
    let noted = matches!(out["transformed"].as_str(), Some("markdown" | "text"));
    if !(cut && noted) {
        return out;
    }
    if let Some(body) = out["body"].as_str()
        && let Some(text) = body.strip_suffix(MAX_BYTES_NOTE)
    {
        let note = if cut_html {
            MAX_TRANSFORM_NOTE
        } else {
            CEILING_NOTE
        };
        out["body"] = json!(format!("{text}{note}"));
    }
    out
}

/// A page-reading envelope cut to its window. An image, a base64 body and a
/// failure pass as they are. The links and media of the page come with its
/// first window only.
fn paged(mut out: Value, offset: u64, len: u64) -> Value {
    if out.get("ok") != Some(&Value::Bool(true)) {
        return out;
    }
    // A base64 body is not windowed: it is all there is, and the text ends here.
    if out.get("response_format").and_then(Value::as_str) == Some("base64") {
        out["next_offset"] = Value::Null;
        return out;
    }
    let Some(body) = out.get("body").and_then(Value::as_str).map(str::to_owned) else {
        return out;
    };
    let (part, next) = window_of(&body, offset, len);
    out["body"] = json!(part);
    out["next_offset"] = json!(next);
    if next.is_some() {
        out["bytes_truncated"] = json!(true);
    }
    if offset > 0
        && let Some(o) = out.as_object_mut()
    {
        o.remove("links");
        o.remove("media");
    }
    out
}

async fn shape_response(
    resp: RawResponse,
    page_format: Option<PageFormat>,
    response_format: ResponseFormat,
    redirect_chain: &[String],
    cfg: &WebConfig,
    content_opts: Option<&ContentOpts>,
    final_url: &str,
) -> Value {
    if let Some(pf) = page_format {
        let content_type = resp
            .headers
            .get("content-type")
            .cloned()
            .unwrap_or_default();
        let mime = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();

        if is_image_mime(&mime) {
            let viewable = is_viewable_image_mime(&mime)
                && (200..300).contains(&resp.status)
                && !resp.truncated
                && !resp.bytes.is_empty();
            if viewable {
                let mut details = json!({
                    "ok": true,
                    "status": resp.status,
                    "status_text": resp.status_text,
                    "content_type": mime,
                    "bytes": resp.bytes.len(),
                });
                if !redirect_chain.is_empty() {
                    details["redirect_chain"] = json!(redirect_chain);
                    details["final_url"] = json!(final_url);
                }
                return json!({
                    "content": [
                        { "type": "image", "mime": mime, "data": STANDARD.encode(&resp.bytes) },
                        { "type": "text", "text": format!("Image fetched ({mime}, {} bytes)", resp.bytes.len()) },
                    ],
                    "details": details,
                });
            }
            // Non-viewable image → base64 envelope.
            let mut out = json!({
                "ok": true,
                "status": resp.status,
                "status_text": resp.status_text,
                "headers": resp.headers,
                "body": STANDARD.encode(&resp.bytes),
                "response_format": "base64",
                "bytes_truncated": resp.truncated,
                "content_type": mime,
            });
            if !redirect_chain.is_empty() {
                out["redirect_chain"] = json!(redirect_chain);
                out["final_url"] = json!(final_url);
            }
            return out;
        }

        let raw = String::from_utf8_lossy(&resp.bytes).into_owned();
        let is_html = mime == "text/html" || mime == "application/xhtml+xml";
        let within_cap = (resp.bytes.len() as u64) <= cfg.max_transform_bytes;
        let enriched = content_opts.map(|o| o.is_enriched()).unwrap_or(false);

        let mut body = raw.clone();
        let mut transformed: Option<&str> = None;
        let mut links_val: Option<Value> = None;
        let mut media_val: Option<Value> = None;

        let format_label = |pf: PageFormat| match pf {
            PageFormat::Markdown => "markdown",
            PageFormat::Text => "text",
            PageFormat::Html => "html",
        };

        if is_html && enriched {
            // Enriched path: flat link/media extraction always runs; the recursive
            // transform + filtering run only within the size cap (`within_cap`).
            let raw_clone = raw.clone();
            let base = final_url.to_string();
            let o = content_opts.expect("enriched implies opts");
            let opts_owned = ContentOpts {
                format: pf,
                content_filter: o.content_filter.clone(),
                target_elements: o.target_elements.clone(),
                excluded_tags: o.excluded_tags.clone(),
                include_links: o.include_links,
                include_media: o.include_media,
            };
            let pc: content::PageContent = tokio::task::spawn_blocking(move || {
                content::process(&raw_clone, &base, &opts_owned, within_cap)
            })
            .await
            .unwrap_or(content::PageContent {
                rendered: None,
                filtered: false,
                links: None,
                media: None,
            });
            if let Some(r) = pc.rendered {
                body = r;
                transformed = Some(format_label(pf));
                // Don't inject a plain-text note into HTML output; `bytes_truncated`
                // already signals truncation for every format.
                if resp.truncated && !matches!(pf, PageFormat::Html) {
                    body.push_str("\n\n[Content truncated at max_bytes — the page continues beyond this point]");
                }
            }
            links_val = pc.links.as_ref().map(|l| serde_json::to_value(l).unwrap());
            media_val = pc.media.as_ref().map(|m| serde_json::to_value(m).unwrap());
        } else if is_html && within_cap && matches!(pf, PageFormat::Markdown | PageFormat::Text) {
            // Backward-compatible path: unchanged from before enrichment existed.
            let raw_clone = raw.clone();
            let maybe_text: Option<String> = tokio::task::spawn_blocking(move || {
                if max_tag_depth(&raw_clone) > MAX_NESTING_DEPTH {
                    return None;
                }
                match pf {
                    PageFormat::Markdown => html_to_markdown(&raw_clone).ok(),
                    PageFormat::Text => Some(extract_text(&raw_clone)),
                    PageFormat::Html => None,
                }
            })
            .await
            .unwrap_or(None);
            if let Some(text) = maybe_text {
                body = text;
                transformed = Some(format_label(pf));
                if resp.truncated {
                    body.push_str("\n\n[Content truncated at max_bytes — the page continues beyond this point]");
                }
            }
        }

        let mut out = json!({
            "ok": true,
            "status": resp.status,
            "status_text": resp.status_text,
            "headers": resp.headers,
            "body": body,
            "response_format": "text",
            "bytes_truncated": resp.truncated,
            "content_type": mime,
        });
        if let Some(t) = transformed {
            out["transformed"] = json!(t);
        }
        if let Some(l) = links_val {
            out["links"] = l;
        }
        if let Some(m) = media_val {
            out["media"] = m;
        }
        if !redirect_chain.is_empty() {
            out["redirect_chain"] = json!(redirect_chain);
            out["final_url"] = json!(final_url);
        }
        return out;
    }

    // Raw (non-page) mode.
    let body = encode_body(&resp.bytes, response_format);
    let mut out = json!({
        "ok": true,
        "status": resp.status,
        "status_text": resp.status_text,
        "headers": resp.headers,
        "body": body,
        "response_format": match response_format {
            ResponseFormat::Text => "text",
            ResponseFormat::Base64 => "base64",
            ResponseFormat::Json => "json",
        },
        "bytes_truncated": resp.truncated,
    });
    if !redirect_chain.is_empty() {
        out["redirect_chain"] = json!(redirect_chain);
        out["final_url"] = json!(final_url);
    }
    if matches!(response_format, ResponseFormat::Json) && !resp.truncated {
        match try_parse_json(&body) {
            Ok(v) => out["json"] = v,
            Err(e) => out["parse_error"] = json!(e),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WebConfig;
    use crate::schemas::{FetchPayload, ResponseFormat};
    use std::collections::BTreeMap;

    fn p(j: serde_json::Value) -> FetchPayload {
        serde_json::from_value(j).unwrap()
    }

    #[test]
    fn content_opts_built_from_payload() {
        let pl = p(serde_json::json!({
            "url": "https://x.test/",
            "format": "markdown",
            "excluded_tags": ["nav"],
            "include_links": true
        }));
        let opts = build_content_opts(&pl, crate::schemas::PageFormat::Markdown);
        assert!(opts.is_enriched());
        assert_eq!(opts.excluded_tags, vec!["nav".to_string()]);
        assert!(opts.include_links);
        assert!(!opts.include_media);
    }

    #[test]
    fn content_opts_empty_is_not_enriched() {
        let pl = p(serde_json::json!({ "url": "https://x.test/", "format": "markdown" }));
        let opts = build_content_opts(&pl, crate::schemas::PageFormat::Markdown);
        assert!(!opts.is_enriched());
    }

    #[test]
    fn timeout_defaults_and_caps() {
        let cfg = WebConfig::default();
        assert_eq!(
            resolve_timeout(&p(serde_json::json!({"url":"x"})), &cfg),
            30_000
        );
        assert_eq!(
            resolve_timeout(&p(serde_json::json!({"url":"x","timeout_ms":5000})), &cfg),
            5_000
        );
        assert_eq!(
            resolve_timeout(&p(serde_json::json!({"url":"x","timeout_ms":999999})), &cfg),
            120_000
        );
    }

    #[test]
    fn max_bytes_defaults_by_page_mode() {
        let cfg = WebConfig::default();
        assert_eq!(
            resolve_max_bytes(&p(serde_json::json!({"url":"x"})), &cfg),
            5 * 1024 * 1024
        );
        assert_eq!(
            resolve_max_bytes(&p(serde_json::json!({"url":"x","format":"markdown"})), &cfg),
            256 * 1024
        );
        assert_eq!(
            resolve_max_bytes(
                &p(serde_json::json!({"url":"x","max_bytes":999999999u64})),
                &cfg
            ),
            5 * 1024 * 1024
        );
    }

    #[test]
    fn json_payload_sets_body_and_content_type() {
        let pl = p(serde_json::json!({"url":"x","json":{"a":1}}));
        let (body, headers) = apply_json_payload(&pl, BTreeMap::new());
        assert_eq!(body.unwrap(), "{\"a\":1}");
        assert_eq!(headers.get("content-type").unwrap(), "application/json");
    }

    #[test]
    fn json_payload_respects_caller_content_type() {
        let pl = p(serde_json::json!({"url":"x","json":{"a":1}}));
        let mut h = BTreeMap::new();
        h.insert("content-type".to_string(), "application/vnd.x".to_string());
        let (_, headers) = apply_json_payload(&pl, h);
        assert_eq!(headers.get("content-type").unwrap(), "application/vnd.x");
    }

    #[test]
    fn strip_creds_on_host_change_and_downgrade() {
        let mut h = BTreeMap::new();
        h.insert("authorization".to_string(), "Bearer t".to_string());
        h.insert("cookie".to_string(), "s=1".to_string());
        let same = strip_cross_origin_auth(
            h.clone(),
            &"https://a.test/".parse().unwrap(),
            &"https://a.test/2".parse().unwrap(),
        );
        assert!(same.contains_key("authorization"));
        let cross = strip_cross_origin_auth(
            h.clone(),
            &"https://a.test/".parse().unwrap(),
            &"https://b.test/".parse().unwrap(),
        );
        assert!(!cross.contains_key("authorization"));
        let downgrade = strip_cross_origin_auth(
            h,
            &"https://a.test/".parse().unwrap(),
            &"http://a.test/".parse().unwrap(),
        );
        assert!(!downgrade.contains_key("cookie"));
    }

    #[test]
    fn encode_body_base64_and_text() {
        assert_eq!(encode_body(b"hi", ResponseFormat::Text), "hi");
        assert_eq!(encode_body(b"hi", ResponseFormat::Base64), "aGk=");
    }

    #[test]
    fn parse_json_ok_and_err() {
        assert!(try_parse_json("{\"a\":1}").is_ok());
        assert!(try_parse_json("not json").is_err());
    }

    #[tokio::test]
    async fn read_capped_truncates_and_marks() {
        let chunks: Vec<reqwest::Result<bytes::Bytes>> = vec![
            Ok(bytes::Bytes::from_static(b"aaaa")),
            Ok(bytes::Bytes::from_static(b"bbbb")),
        ];
        let (bytes, truncated) = read_capped(futures::stream::iter(chunks), 6).await.unwrap();
        assert_eq!(bytes, b"aaaabb");
        assert!(truncated);
    }

    #[tokio::test]
    async fn read_capped_full_under_cap() {
        let chunks: Vec<reqwest::Result<bytes::Bytes>> =
            vec![Ok(bytes::Bytes::from_static(b"hello"))];
        let (bytes, truncated) = read_capped(futures::stream::iter(chunks), 100)
            .await
            .unwrap();
        assert_eq!(bytes, b"hello");
        assert!(!truncated);
    }

    #[tokio::test]
    async fn read_capped_stops_only_after_overflow() {
        let chunk = bytes::Bytes::from_static(b"abcd");
        // Get a reqwest error without making a network request.
        let failure = || reqwest::Client::new().get("invalid").build().unwrap_err();
        let mut chunks = futures::stream::iter([Ok(chunk.clone()), Err(failure())]);
        let (bytes, truncated) = read_capped(&mut chunks, 3).await.unwrap();
        assert_eq!(bytes, b"abc");
        assert!(truncated);
        assert!(chunks.next().await.unwrap().is_err());

        let chunks = futures::stream::iter([Ok(chunk.clone()), Err(failure())]);
        assert!(read_capped(chunks, 4).await.is_err());

        let chunks = futures::stream::iter([Ok(chunk)]);
        let (bytes, truncated) = read_capped(chunks, 4).await.unwrap();
        assert_eq!(bytes, b"abcd");
        assert!(!truncated);
    }
}
