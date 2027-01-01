//! One read of Slack's, with what the shared client leaves out of its errors:
//! how long Slack says to wait, and its error code.

use std::time::Duration;

use serde_json::Value;

use crate::clients::slack::{Credentials, request};
use crate::deps::Deps;

/// Slack always sends `Retry-After` with a 429; this is for a proxy that doesn't.
const NO_RETRY_AFTER: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Asked too often: wait this long.
    Slower(Duration),
    /// Slack's error code: it answered, and the answer is no.
    Refused(String),
    /// No answer to go by: Slack or the way to it is down.
    Down(String),
}

/// Slack's codes for trouble of its own.
const TROUBLE: [&str; 4] = [
    "fatal_error",
    "internal_error",
    "request_timeout",
    "service_unavailable",
];

impl Refusal {
    /// The other token of the workspace may still read it.
    pub fn is_about_access(&self) -> bool {
        const ACCESS: [&str; 5] = [
            "channel_not_found",
            "not_in_channel",
            "missing_scope",
            "no_permission",
            "access_denied",
        ];
        matches!(self, Self::Refused(code) if ACCESS.contains(&code.as_str()))
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Slower(wait) => write!(f, "asked too often; wait {} s", wait.as_secs()),
            Self::Refused(why) | Self::Down(why) => f.write_str(why),
        }
    }
}

pub async fn ask(
    deps: &Deps,
    creds: &Credentials,
    method: &str,
    params: &Value,
) -> Result<Value, Refusal> {
    let url = format!("{}/{method}", creds.api_base);
    let answer = request(
        &deps.http,
        &url,
        method,
        params,
        &creds.token,
        creds.timeout_ms,
    )
    .map_err(|e| Refusal::Down(e.to_string()))?
    .send()
    .await
    .map_err(|e| Refusal::Down(format!("no answer from Slack: {}", e.without_url())))?;
    let status = answer.status();
    let retry_after = answer
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.trim().parse().ok())
        .map_or(NO_RETRY_AFTER, Duration::from_secs);
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(Refusal::Slower(retry_after));
    }
    let payload: Value = answer
        .json()
        .await
        .map_err(|_| Refusal::Down(format!("HTTP {}", status.as_u16())))?;
    if status.is_success() && payload["ok"] == true {
        return Ok(payload);
    }
    match payload["error"].as_str() {
        Some("ratelimited" | "rate_limited") => Err(Refusal::Slower(retry_after)),
        Some(code) if TROUBLE.contains(&code) => Err(Refusal::Down(code.to_string())),
        Some(code) => Err(Refusal::Refused(code.to_string())),
        None => Err(Refusal::Down(format!("HTTP {}", status.as_u16()))),
    }
}
