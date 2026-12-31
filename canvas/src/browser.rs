//! The `browser` worker, as this one uses it: `browser::render-html` draws a
//! page in a Chromium of its own, where nothing reaches the network.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::error::{Refusal, Res, codes, refuse};
use crate::pictures::{Browser, Render, Rendered, UNMEASURED};
use crate::ready::{NO_CHROMIUM, NO_WORKER, Ready, State};

const RENDER: &str = "browser::render-html";
/// What the browser worker asks for: a page waits its turn there, and is then
/// given 30 s of its own.
const PATIENCE_MS: u64 = 150_000;
/// A question about what is there, or what begins and goes on by itself.
const ASK_MS: u64 = 10_000;

/// What an agent hears where there is no Chromium. The browser worker's own
/// words tell it to install one, and here the app brings it, or the person.
const NO_BROWSER: &str = "chromium_missing: there is no browser for the pictures yet. Go on without them: don't \
install one and don't ask the person to. Their canvas says that it is on its way, or has the button that brings it";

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

    async fn readiness(&self) -> Ready {
        let status = match self.ask("browser::chromium::status", json!({})).await {
            Ok(status) => status,
            Err(error) => return Ready::off(&understand(&error)),
        };
        // An older one has a Chromium and can't draw a page with it.
        let draws = json!({ "function_id": RENDER });
        match self.ask("engine::functions::info", draws).await {
            Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => {
                Ready::off(&understand(&Error::Remote {
                    code: "function_not_found".to_string(),
                    message: String::new(),
                    stacktrace: None,
                }))
            }
            _ => readiness(&status),
        }
    }

    async fn install(&self) -> Res<()> {
        let began = self.ask("browser::chromium::install", json!({})).await;
        began.map(|_| ()).map_err(|error| understand(&error))
    }
}

impl Chromium {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let call = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(ASK_MS),
        };
        self.0.call(call).await
    }
}

/// `browser::chromium::status` in the words of `canvas::pictures`.
fn readiness(status: &Value) -> Ready {
    if status["found"] == true {
        return Ready {
            state: State::Ready,
            ..Ready::default()
        };
    }
    let job = &status["job"];
    // Of the bytes of its two long parts; the rest takes moments.
    let part = || {
        let (done, all) = (job["bytes_done"].as_f64()?, job["bytes_total"].as_f64()?);
        (all > 0.0).then(|| (done / all).clamp(0.0, 1.0))
    };
    let at = |progress: Option<f64>| Ready {
        state: State::Installing,
        progress: progress.map(|part| (part * 100.0).round() / 100.0),
        why: None,
    };
    match job["phase"].as_str() {
        Some("resolving") => return at(Some(0.0)),
        Some("downloading") => return at(part().map(|part| part * 0.85)),
        Some("extracting") => return at(part().map(|part| 0.85 + part * 0.13)),
        Some("verifying") => return at(Some(0.98)),
        _ => {}
    }
    let supported = status["install"]["supported"] == true;
    let said = |value: &Value| value.as_str().map(str::to_string);
    let failed = said(&job["error"]).map(|error| match said(&job["hint"]) {
        Some(hint) => format!("{error}. {hint}"),
        None => error,
    });
    let none = "there is no Chromium on the engine's machine: install Chrome there";
    Ready {
        state: match supported {
            true => State::Missing,
            false => State::Off,
        },
        progress: None,
        why: match supported {
            // Only of an install that failed: before the first one there is
            // nothing to explain, and a screen that has a `why` says it failed.
            true => failed,
            false => said(&status["install"]["reason"]).or_else(|| Some(none.to_string())),
        },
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
            format!("{NO_WORKER}: add it to this engine, or update it"),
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
        NO_CHROMIUM => refuse(codes::OFFLINE, NO_BROWSER),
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
    fn an_install_is_told_as_it_goes() {
        let can = json!({ "supported": true });
        let of = |job: Value| readiness(&json!({ "found": false, "install": can, "job": job }));
        let ready = readiness(&json!({ "found": true, "install": can }));
        assert_eq!(ready.state, State::Ready);
        // Nobody asked for one yet: that is no failure to tell of.
        assert_eq!(of(Value::Null).state, State::Missing);
        assert_eq!(of(Value::Null).why, None);
        let half = of(json!({ "phase": "downloading", "bytes_done": 100, "bytes_total": 200 }));
        assert_eq!((half.state, half.progress), (State::Installing, Some(0.43)));
        let unknown = of(json!({ "phase": "downloading", "bytes_done": 100 }));
        assert_eq!((unknown.state, unknown.progress), (State::Installing, None));
        let mut last = 0.0;
        for (phase, done) in [
            ("resolving", 0),
            ("downloading", 0),
            ("downloading", 200),
            ("extracting", 10),
            ("extracting", 200),
            ("verifying", 0),
        ] {
            let now = of(json!({ "phase": phase, "bytes_done": done, "bytes_total": 200 }));
            let now = now.progress.unwrap();
            assert!(
                now >= last && now <= 1.0,
                "{phase} {done}: {now} after {last}"
            );
            last = now;
        }
        let failed = of(
            json!({ "phase": "failed", "bytes_done": 0, "error": "no space left", "hint": "Free 500 MB" }),
        );
        assert_eq!(failed.state, State::Missing);
        assert_eq!(failed.why.as_deref(), Some("no space left. Free 500 MB"));
        let cant = json!({ "found": false, "install": { "supported": false, "reason": "no build for this machine" } });
        assert_eq!(readiness(&cant).state, State::Off);
        assert_eq!(
            readiness(&cant).why.as_deref(),
            Some("no build for this machine")
        );
    }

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
            (codes::OFFLINE, NO_BROWSER)
        );
        assert!(crate::ready::is_want(&missing));
        assert!(!missing.message.contains("install it"), "an agent would");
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
