//! `web::fetch` registration + handler. Input is a raw `Value` (parsed
//! internally) so a malformed payload returns `invalid_payload` instead of
//! an SDK-level error. The whole handler is wrapped in catch_unwind so a
//! panic becomes a transport_error envelope rather than a dropped response.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use serde_json::{Value, json};

use crate::config::{SharedConfig, WebConfig};
use crate::fetch::{execute_fetch, resolve_timeout, timeout_envelope};
use crate::page_reader::{self, FunctionCaller, Origin, Outcome};
use crate::schemas::{FetchPayload, TOOL_DESCRIPTION, request_schema, response_schema};

/// Parse + validate + execute. Always returns an envelope (never errors).
/// With a `page_reader` configured, a page-reading request asks it first;
/// `origin` is who called, so the reader's own requests are not forwarded.
pub async fn handle(
    mut payload: Value,
    cfg: &WebConfig,
    caller: &dyn FunctionCaller,
    origin: &Origin,
) -> Value {
    // Raw callers could already send any `offset` or `fresh`, a non-numeric
    // cursor included. Drop both before serde checks the page-reading types.
    if let Some(fields) = payload.as_object_mut()
        && fields.get("format").is_none_or(Value::is_null)
    {
        fields.remove("offset");
        fields.remove("fresh");
    }
    let mut parsed: FetchPayload = match serde_json::from_value(payload) {
        Ok(p) => p,
        Err(e) => {
            return json!({ "ok": false, "error": "invalid_payload", "message": e.to_string() });
        }
    };
    if let Err(msg) = parsed.validate() {
        return json!({ "ok": false, "error": "invalid_payload", "message": msg });
    }
    match page_reader::read(caller, &parsed, cfg, origin).await {
        Outcome::Answer(envelope) => envelope,
        Outcome::Stock {
            timeout_ms: None,
            reader_error,
        } => with_reader_error(execute_fetch(parsed, cfg).await, reader_error),
        // After a reader passed or failed: the whole fetch, every redirect
        // included, within what is left, and a timeout names the caller's own
        // limit.
        Outcome::Stock {
            timeout_ms: Some(left),
            reader_error,
        } => {
            let asked = resolve_timeout(&parsed, cfg);
            let offset = parsed.offset;
            parsed.timeout_ms = Some(left);
            let fetched =
                tokio::time::timeout(Duration::from_millis(left), execute_fetch(parsed, cfg)).await;
            let envelope = match fetched {
                Ok(envelope) if envelope["error"] != "timeout" => envelope,
                _ => timeout_envelope(asked, offset),
            };
            with_reader_error(envelope, reader_error)
        }
    }
}

/// The stock fetch's answer, with why the reader failed beside it when it
/// did, so a caller tells a reader's refusal from a page that is only short.
fn with_reader_error(mut envelope: Value, reader_error: Option<Value>) -> Value {
    if let (Some(why), Some(o)) = (reader_error, envelope.as_object_mut()) {
        o.insert("reader_error".into(), why);
    }
    envelope
}

pub fn register(iii: &Arc<IIIClient>, shared: &SharedConfig) {
    let shared = shared.clone();
    let caller: Arc<dyn FunctionCaller> = iii.clone();
    iii.register_function(
        "web::fetch",
        RegisterFunction::new_async(move |payload: Value| {
            let cfg = shared.load_full(); // single snapshot per request
            let caller = caller.clone();
            async move {
                // Read inside the future: the SDK sets the invocation for
                // the task that polls it.
                let origin = Origin::current();
                // Wrap the whole handler: a panic must become an envelope,
                // not a dropped response (the SDK runs us in a bare spawn
                // with no catch_unwind, so a panic would hang the caller).
                let result = AssertUnwindSafe(handle(payload, &cfg, caller.as_ref(), &origin))
                    .catch_unwind()
                    .await;
                let envelope = result.unwrap_or_else(|_| {
                    json!({ "ok": false, "error": "transport_error", "message": "internal error" })
                });
                Ok::<Value, Error>(envelope)
            }
        })
        .description(TOOL_DESCRIPTION)
        .metadata(json!({ "display": true }))
        .request_format(request_schema())
        .response_format(response_schema()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WebConfig;

    /// No page reader configured, so nothing may be called.
    struct Never;
    impl FunctionCaller for Never {
        fn call<'a>(
            &'a self,
            _: &'a str,
            _: Value,
            _: u64,
        ) -> futures::future::BoxFuture<'a, Result<Value, Error>> {
            panic!("no page reader is configured")
        }
    }

    #[tokio::test]
    async fn invalid_payload_missing_url() {
        let out = handle(
            serde_json::json!({}),
            &WebConfig::default(),
            &Never,
            &Origin::default(),
        )
        .await;
        assert_eq!(out["ok"], false);
        assert_eq!(out["error"], "invalid_payload");
    }

    #[tokio::test]
    async fn invalid_payload_bad_method() {
        let out = handle(
            serde_json::json!({ "url": "https://x.test/", "method": "FETCH" }),
            &WebConfig::default(),
            &Never,
            &Origin::default(),
        )
        .await;
        assert_eq!(out["error"], "invalid_payload");
    }

    #[tokio::test]
    async fn invalid_url_scheme() {
        let out = handle(
            serde_json::json!({ "url": "ftp://x.test/" }),
            &WebConfig::default(),
            &Never,
            &Origin::default(),
        )
        .await;
        assert_eq!(out["error"], "invalid_url");
    }
}
