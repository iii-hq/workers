//! The `browser` worker, as this one uses it: `browser::render-html` draws a
//! page in a Chromium of its own, where nothing reaches the network.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;

use crate::error::{Refusal, Res, codes, refuse};
use crate::pictures::{Browser, Render, Rendered, UNMEASURED};

const RENDER: &str = "browser::render-html";
/// What the browser worker asks for: a page waits its turn there, and is then
/// given 30 s of its own.
const PATIENCE_MS: u64 = 150_000;

/// What a page can do wrong. It is the page's fault, and no other fails for it.
const OF_THE_PAGE: [&str; 6] = [
    "bad_request",
    "too_big",
    "timeout",
    "too_much_memory",
    "crashed",
    "left",
];

pub struct Chromium(pub Arc<IIIClient>);

#[async_trait::async_trait]
impl Browser for Chromium {
    async fn render(&self, page: Render) -> Res<Rendered> {
        let call = CallRequest {
            function_id: RENDER.to_string(),
            payload: json!(page),
            action: None,
            timeout_ms: Some(PATIENCE_MS),
        };
        let answer = self
            .0
            .call(call)
            .await
            .map_err(|error| understand(&error))?;
        serde_json::from_value(answer).map_err(|error| {
            refuse(
                codes::OFFLINE,
                format!("the browser worker answered something else: {error}"),
            )
        })
    }
}

/// The browser's errors begin with a code and a colon.
fn understand(error: &Error) -> Refusal {
    let (code, message) = match error {
        Error::Remote { code, message, .. } => (code.as_str(), message.as_str()),
        other => {
            return refuse(
                codes::OFFLINE,
                format!("the browser worker didn't answer: {other}"),
            );
        }
    };
    if code == "function_not_found" {
        return refuse(
            codes::OFFLINE,
            "pictures need the browser worker: add it to this engine, or update it",
        );
    }
    // As the SDK hands on what a function refused with.
    let message = message.strip_prefix("handler error: ").unwrap_or(message);
    let said = message
        .split_once(':')
        .map_or(("", message), |(code, why)| (code.trim(), why.trim()));
    let (code, why) = if said.0.contains(' ') {
        ("", message)
    } else {
        said
    };
    match code {
        "chromium_missing" => refuse(codes::OFFLINE, format!("chromium_missing: {why}")),
        "busy" => refuse(
            codes::BUSY,
            "the browser is busy with other pages: try again soon",
        ),
        UNMEASURED => refuse(UNMEASURED, format!("this page can't be measured: {why}")),
        code if OF_THE_PAGE.contains(&code) => refuse(
            codes::UNSUPPORTED,
            format!("the browser can't draw this page ({code}): {why}"),
        ),
        _ => refuse(
            codes::OFFLINE,
            format!("the browser worker failed: {message}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_says_whose_it_is() {
        let of = |code: &str, message: &str| {
            understand(&Error::Remote {
                code: code.into(),
                message: message.into(),
                stacktrace: None,
            })
        };
        let missing = of("invocation_failed", "chromium_missing: install it");
        assert_eq!(
            (missing.code, missing.message.as_str()),
            (codes::OFFLINE, "chromium_missing: install it")
        );
        assert_eq!(of("invocation_failed", "busy: 8 wait").code, codes::BUSY);
        let slow = of("invocation_failed", "handler error: timeout: 30 s went by");
        assert_eq!(slow.code, codes::UNSUPPORTED);
        assert!(slow.message.contains("30 s went by"));
        let odd = of("invocation_failed", "measure_failed: x is not a function");
        assert_eq!(odd.code, UNMEASURED);
        assert_eq!(of("function_not_found", "x").code, codes::OFFLINE);
        let other = of("invocation_failed", "no such thing: x");
        assert!(other.message.ends_with("no such thing: x"), "{other}");
    }
}
