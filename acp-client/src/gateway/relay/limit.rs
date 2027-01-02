//! The gateway's own time to try again. A short wait stays with the agent.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use hyper::header::RETRY_AFTER;
use serde_json::Value;

const SHORT: Duration = Duration::from_secs(60);
const MAX_BODY: usize = 16 * 1024;

/// Retry-After can be a number of seconds or an HTTP date. The last second
/// an HTTP date can show is in year 9999.
fn long_wait(value: &str, now: SystemTime) -> Option<String> {
    let value = value.trim();
    let at = if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        let seconds = value.parse::<u64>().unwrap_or(u64::MAX);
        let at = now.checked_add(Duration::from_secs(seconds));
        let Some(at) = at.filter(|time| {
            time.duration_since(UNIX_EPOCH)
                .is_ok_and(|d| d.as_secs() < 253_402_300_800)
        }) else {
            return Some("Try again later.".into());
        };
        at
    } else {
        httpdate::parse_http_date(value).ok()?
    };
    (at.duration_since(now).ok()? > SHORT)
        .then(|| format!("Try again at {}.", httpdate::fmt_http_date(at)))
}

async fn sentence(mut answer: reqwest::Response, key: &str) -> Option<String> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_BODY {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    let text = std::str::from_utf8(&body).ok()?.trim();
    let json = serde_json::from_str::<Value>(text).ok();
    let words = match &json {
        Some(value) => value["error"]["message"]
            .as_str()
            .or_else(|| value["message"].as_str())
            .or_else(|| value["error"].as_str())
            .or_else(|| value.as_str())?,
        None if !text.starts_with(['{', '[', '<']) => text,
        None => return None,
    };
    let line = crate::permission::single_line(
        &words.replace(key, "[redacted]"),
        crate::elicitation::MAX_WHY_CHARS,
    );
    (!line.is_empty()).then_some(line)
}

/// Only the long 429 is consumed. A slow error body cannot hold up the turn.
pub(super) async fn check(
    answer: reqwest::Response,
    key: &str,
) -> Result<reqwest::Response, String> {
    let wait = answer
        .headers()
        .get(RETRY_AFTER)
        .filter(|_| answer.status() == StatusCode::TOO_MANY_REQUESTS)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| long_wait(value, SystemTime::now()));
    let Some(wait) = wait else { return Ok(answer) };
    let words = tokio::time::timeout(Duration::from_secs(1), sentence(answer, key))
        .await
        .ok()
        .flatten();
    let words = words
        .as_deref()
        .unwrap_or("The gateway's request limit was reached.");
    Err(format!("{words} {wait}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_agent_keeps_a_minute_and_the_turn_gets_a_longer_wait() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        for value in ["0", "60", "soon", "-1", ""] {
            assert_eq!(long_wait(value, now), None);
        }
        let date = httpdate::fmt_http_date(now + Duration::from_secs(36_000));
        assert_eq!(
            long_wait("36000", now),
            Some(format!("Try again at {date}."))
        );
        assert_eq!(long_wait(&date, now), long_wait("36000", now));
        assert_eq!(long_wait(&date, now + Duration::from_secs(36_001)), None);
        assert!(long_wait("61", now).is_some());
        assert!(long_wait("18446744073709551616", now).is_some());
    }
}
