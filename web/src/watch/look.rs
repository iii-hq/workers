//! One look at a page. It is a `web::fetch` underneath, so the address guard
//! and the size, time and redirect limits hold for every look and every hop.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::config::WebConfig;
use crate::fetch::execute_fetch;

/// For the whole look, redirects included.
const LOOK_TIMEOUT: Duration = Duration::from_secs(25);

/// What a server gave to ask "has it changed since?" with.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Where redirects led. Another page there may be older, and would then
    /// be "not modified".
    pub final_url: Option<String>,
}

#[derive(Debug)]
pub struct Body {
    pub html: bool,
    pub text: String,
    pub validators: Validators,
}

/// `Page` is the page as it came, or what one watch reads on it.
#[derive(Debug)]
pub enum Look<Page = Body> {
    Page(Page),
    /// 304: as at the look the validators are from.
    Unchanged,
    /// 404 or 410.
    Gone(u16),
    /// The website is down or asks for time, or the network here is down. It
    /// says nothing about the page.
    Away {
        error: String,
        /// What the server asked to wait.
        retry_after: Option<Duration>,
    },
    /// An answer, but none a watch can read.
    Failed(String),
}

impl Look {
    /// The same look, with the page read by `read`.
    pub async fn read_by<T, F>(&self, read: impl FnOnce() -> F) -> Look<T>
    where
        F: Future<Output = Result<T, String>>,
    {
        match self {
            Look::Page(_) => read().await.map_or_else(Look::Failed, Look::Page),
            Look::Unchanged => Look::Unchanged,
            Look::Gone(status) => Look::Gone(*status),
            Look::Away { error, retry_after } => Look::Away {
                error: error.clone(),
                retry_after: *retry_after,
            },
            Look::Failed(error) => Look::Failed(error.clone()),
        }
    }
}

/// Look at `url`; with `since`, the answer may be [`Look::Unchanged`].
pub async fn look(url: &str, since: &Validators, cfg: &WebConfig, now: DateTime<Utc>) -> Look {
    let envelope = match ask(url, since, cfg).await {
        Ok(envelope)
            if envelope["status"] == json!(304) && final_url(&envelope) != since.final_url =>
        {
            ask(url, &Validators::default(), cfg).await
        }
        answer => answer,
    };
    envelope.map_or_else(Look::Failed, |envelope| outcome(&envelope, now))
}

fn final_url(envelope: &Value) -> Option<String> {
    envelope["final_url"].as_str().map(str::to_string)
}

async fn ask(url: &str, since: &Validators, cfg: &WebConfig) -> Result<Value, String> {
    let mut headers = serde_json::Map::new();
    if let Some(etag) = &since.etag {
        headers.insert("if-none-match".into(), json!(etag));
    }
    if let Some(date) = &since.last_modified {
        headers.insert("if-modified-since".into(), json!(date));
    }
    let request = json!({
        "url": url,
        "format": "html",
        "headers": headers,
        "timeout_ms": LOOK_TIMEOUT.as_millis() as u64,
        "max_bytes": cfg.max_transform_bytes,
    });
    let payload = serde_json::from_value(request).map_err(|error| error.to_string())?;
    // Not the function `web::fetch`: that may ask a `page_reader`, which may keep
    // its answers. A watch has to see the page as it is now.
    let answer = tokio::time::timeout(LOOK_TIMEOUT, execute_fetch(payload, cfg)).await;
    Ok(answer.unwrap_or_else(|_| {
        let message = format!("no answer within {} s", LOOK_TIMEOUT.as_secs());
        json!({ "ok": false, "error": "timeout", "message": message })
    }))
}

/// Whether an error of `web::fetch` means that no website answered. It calls
/// a failed DNS lookup `blocked_host` too; an address it refuses stays refused.
fn nobody_answered(code: &str, message: &str) -> bool {
    match code {
        "timeout" | "transport_error" => true,
        "blocked_host" => message.starts_with("dns "),
        _ => false,
    }
}

/// Read the envelope of `web::fetch`.
fn outcome(envelope: &Value, now: DateTime<Utc>) -> Look {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    if envelope["content"].is_array() {
        return Look::Failed("this is an image, not a page with text".into());
    }
    if envelope["ok"] != json!(true) {
        let (code, message) = (text(&envelope["error"]), text(&envelope["message"]));
        let error = format!("{code}: {message}");
        return if nobody_answered(&code, &message) {
            Look::Away {
                error,
                retry_after: None,
            }
        } else {
            Look::Failed(error)
        };
    }
    let header = |name: &str| envelope["headers"][name].as_str().map(str::to_string);
    let status = envelope["status"].as_u64().unwrap_or(0) as u16;
    match status {
        200..=299 => {}
        304 => return Look::Unchanged,
        404 | 410 => return Look::Gone(status),
        _ => {
            let error = format!("the website answered {status}");
            let retry_after = header("retry-after").and_then(|value| retry_after(&value, now));
            let away = retry_after.is_some() || matches!(status, 408 | 425 | 429 | 500..=599);
            return if away {
                Look::Away { error, retry_after }
            } else {
                Look::Failed(error)
            };
        }
    }
    if envelope["bytes_truncated"] == json!(true) {
        return Look::Failed(
            "the page is larger than this worker reads (max_transform_bytes)".into(),
        );
    }
    let mime = text(&envelope["content_type"]);
    let html = matches!(mime.as_str(), "text/html" | "application/xhtml+xml");
    let readable = html
        || mime.is_empty()
        || mime.starts_with("text/")
        || ["json", "xml"].iter().any(|kind| mime.ends_with(kind));
    if !readable {
        return Look::Failed(format!("{mime} is not a page with text"));
    }
    Look::Page(Body {
        html,
        text: text(&envelope["body"]),
        validators: Validators {
            etag: header("etag"),
            last_modified: header("last-modified"),
            final_url: final_url(envelope),
        },
    })
}

/// `Retry-After` as seconds or as a date.
fn retry_after(value: &str, now: DateTime<Utc>) -> Option<Duration> {
    if let Ok(seconds) = value.trim().parse() {
        return Some(Duration::from_secs(seconds));
    }
    let date = DateTime::parse_from_rfc2822(value.trim()).ok()?;
    (date.with_timezone(&Utc) - now).to_std().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_is_seconds_or_a_date() {
        let now = "2026-01-02T10:00:00Z".parse().unwrap();
        assert_eq!(retry_after("120", now), Some(Duration::from_secs(120)));
        let date = retry_after("Fri, 02 Jan 2026 10:05:00 GMT", now);
        assert_eq!(date, Some(Duration::from_secs(300)));
        assert_eq!(retry_after("Fri, 02 Jan 2026 09:00:00 GMT", now), None);
        assert_eq!(retry_after("soon", now), None);
    }

    #[test]
    fn only_a_page_with_text_is_read() {
        let now = Utc::now();
        let answer = |mime: &str, cut: bool| {
            let envelope = json!({
                "ok": true, "status": 200, "headers": {}, "body": "x",
                "content_type": mime, "bytes_truncated": cut,
            });
            matches!(outcome(&envelope, now), Look::Page(_))
        };
        assert!(answer("text/html", false) && answer("application/json", false));
        assert!(!answer("application/pdf", false));
        assert!(!answer("text/html", true), "half a page would look changed");
        let image = json!({ "content": [{ "type": "image" }], "details": {} });
        assert!(matches!(outcome(&image, now), Look::Failed(_)));
    }

    #[test]
    fn a_website_that_is_down_is_not_one_nobody_can_read() {
        let now = Utc::now();
        let away = |envelope: Value| matches!(outcome(&envelope, now), Look::Away { .. });
        let answer = |status: u16, headers: Value| {
            away(json!({ "ok": true, "status": status, "headers": headers }))
        };
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(answer(status, json!({})), "{status}");
        }
        assert!(answer(403, json!({ "retry-after": "60" })), "asks for time");
        for status in [400, 401, 403, 406] {
            assert!(!answer(status, json!({})), "{status}");
        }
        let error = |code: &str| away(json!({ "ok": false, "error": code, "message": "x" }));
        assert!(error("timeout") && error("transport_error"));
        assert!(!error("too_many_redirects") && !error("blocked_host"));
    }

    #[tokio::test]
    async fn a_network_that_is_down_is_told_from_an_address_that_is_refused() {
        let cfg = WebConfig::default();
        let since = Validators::default();
        // Nothing listens on a port that was just given back.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = format!("http://{}/", free.local_addr().unwrap());
        drop(free);
        // RFC 2606: no DNS server knows a name in `.invalid`.
        for url in [closed.as_str(), "http://nobody.invalid/"] {
            let seen = look(url, &since, &cfg, Utc::now()).await;
            assert!(matches!(seen, Look::Away { .. }), "{url}: {seen:?}");
        }
        let refused = look("http://10.0.0.1/", &since, &cfg, Utc::now()).await;
        assert!(matches!(refused, Look::Failed(_)), "{refused:?}");
    }
}
