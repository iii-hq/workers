//! Middleware execution: global (config-driven) and per-route (observer
//! args-driven) `preHandler` middleware.
//!
//! Ported from the in-engine `iii-http` `execute_middleware` /
//! `build_middleware_input` (`views.rs`), adapted to this worker's
//! invocation: instead of `engine.call` wrapped in an external
//! `tokio::time::timeout`, this worker uses `IIIClient::call`, which
//! already applies `timeout_ms` internally and surfaces an expired timeout as
//! `Error::Timeout`.
//!
//! Both run in `http::on-request`'s deliver hook, global middleware first. A
//! middleware that short-circuits produces a response as a function returns
//! one (`{ status_code, headers, body }`); the hook returns it, and the server
//! turns it into the HTTP response with
//! [`crate::types::HttpResponse::from_function_return`].

use std::collections::HashMap;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// Outcome of a middleware invocation that did not short-circuit the request.
pub enum MiddlewareOutcome {
    Continue,
}

/// Generates a short, time-based id correlating an error response with server
/// logs. Not cryptographically unique -- just enough to grep for.
pub(crate) fn generate_error_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", timestamp & 0xFFFF_FFFF_FFFF)
}

/// Standardized error envelope: `{"error": {"code", "message", "error_id"?}}`.
pub(crate) fn error_body(code: &str, message: &str, error_id: Option<&str>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(id) = error_id {
        error["error_id"] = json!(id);
    }
    json!({ "error": error })
}

/// A response as a function returns it, for [`crate::types::HttpResponse::from_function_return`].
pub(crate) fn response_value(status_code: u16, body: Value) -> Value {
    json!({ "status_code": status_code, "body": body })
}

/// The engine's refusal of a call because the observer already runs its
/// `max_in_flight` calls. It is load, not a bug: the caller may retry.
const OVERFLOW: &str = "OVERFLOW";

/// Whether `err` is an `OVERFLOW` refusal. ponytail: decided by the code alone,
/// so a function that throws `OVERFLOW` itself is a 503 too; give it another code.
pub(crate) fn is_overflow(err: &Error) -> bool {
    err.invocation_error()
        .is_some_and(|inv| inv.code == OVERFLOW)
}

/// The response (as a function returns one) for a failed `IIIClient::call`.
///
/// The response (as a function returns one) for the call of a route's target
/// through its observer: `OVERFLOW` (the observer is at its `max_in_flight`)
/// is a `503` with `Retry-After: 1`, whatever `expose_detail` says (it names
/// no internal text); anything else is [`call_failure`].
pub(crate) fn observer_call_failure(err: &Error, error_id: &str, expose_detail: bool) -> Value {
    if !is_overflow(err) {
        return call_failure(err, error_id, expose_detail);
    }
    let mut response = response_value(
        503,
        error_body(
            OVERFLOW,
            "The service is at capacity. Retry shortly.",
            Some(error_id),
        ),
    );
    response["headers"] = json!({ "retry-after": "1" });
    response
}

/// The `500` response (as a function returns one) for a failed call. With
/// `expose_detail`, the body propagates the invoked function's own error
/// code/message (mirrors the engine's `Error::Remote` -> `{code, message}`
/// propagation, see `engine/src/workers/rest_api/views.rs:248-251,518`),
/// falling back to `"INTERNAL_ERROR"` + the error's `Display`; without it, a
/// generic `INTERNAL_ERROR` / `Internal Server Error`. Either way the body
/// carries `error_id`, the one the caller logged with the full error.
pub(crate) fn call_failure(err: &Error, error_id: &str, expose_detail: bool) -> Value {
    let body = match (expose_detail, err.invocation_error()) {
        (true, Some(inv)) => error_body(&inv.code, &inv.message, Some(error_id)),
        (true, None) => error_body("INTERNAL_ERROR", &err.to_string(), Some(error_id)),
        (false, _) => error_body("INTERNAL_ERROR", "Internal Server Error", Some(error_id)),
    };
    response_value(500, body)
}

/// Builds the payload sent to a middleware function: the lifecycle phase, the
/// inbound request shape (path/query params, headers, method), and an empty
/// `context` map for the middleware to populate (unused by this worker today).
pub fn build_middleware_input(
    path_params: &HashMap<String, String>,
    query_params: &HashMap<String, String>,
    headers: &HashMap<String, String>,
    method: &str,
) -> Value {
    json!({
        "phase": "preHandler",
        "request": {
            "path_params": path_params,
            "query_params": query_params,
            "headers": headers,
            "method": method,
        },
        "context": {},
    })
}

/// Turns a middleware's `{"action": "respond", "response": {...}}` result into
/// the response it describes: `status_code` (default 200), `body` (default
/// null), and `headers` (an object of header values; entries that are not
/// valid header name/value pairs are skipped when the response is built).
fn respond_to_response(response: &Value) -> Value {
    let status = response
        .get("status_code")
        .and_then(|s| s.as_u64())
        .unwrap_or(200);
    let body = response.get("body").cloned().unwrap_or(Value::Null);
    let headers: HashMap<String, String> = response
        .get("headers")
        .and_then(|h| serde_json::from_value(h.clone()).ok())
        .unwrap_or_default();
    json!({ "status_code": status, "headers": headers, "body": body })
}

/// What a middleware's answer means. Only `continue` lets the request on: a
/// middleware that checks who may pass and answers something else, because of a
/// typo or a branch that returns nothing, must not let everybody pass.
fn outcome(fn_id: &str, answer: &Value) -> Result<MiddlewareOutcome, Value> {
    match answer.get("action").and_then(Value::as_str) {
        Some("continue") => Ok(MiddlewareOutcome::Continue),
        Some("respond") => Err(respond_to_response(&answer["response"])),
        other => {
            let error_id = generate_error_id();
            tracing::error!(
                middleware_fn = %fn_id,
                action = ?other,
                error_id = %error_id,
                "Middleware answered neither \"continue\" nor \"respond\"; the request ends here"
            );
            Err(response_value(
                500,
                error_body(
                    "MIDDLEWARE_INVALID_ANSWER",
                    "Middleware gave no valid answer",
                    Some(&error_id),
                ),
            ))
        }
    }
}

/// Invokes a middleware function and maps its result to either
/// [`MiddlewareOutcome::Continue`] or a short-circuit response (the `Err`
/// arm, as a function returns one): `action: "continue"` continues,
/// `action: "respond"` builds the response from
/// `response.{status_code,body,headers}`, any other or missing action maps to a
/// 500 `MIDDLEWARE_INVALID_ANSWER` envelope, a call error maps to a 500 envelope, and a timed-out call maps
/// to a 504 `MIDDLEWARE_TIMEOUT` envelope.
pub async fn execute_middleware(
    iii: &IIIClient,
    fn_id: &str,
    input: Value,
    timeout_ms: u64,
    expose_detail: bool,
) -> Result<MiddlewareOutcome, Value> {
    let result = iii
        .call(CallRequest {
            function_id: fn_id.to_string(),
            payload: input,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await;

    match result {
        Ok(value) => outcome(fn_id, &value),
        Err(Error::Timeout) => {
            tracing::error!(middleware_fn = %fn_id, "Middleware timed out");
            Err(response_value(
                504,
                error_body("MIDDLEWARE_TIMEOUT", "Middleware timeout", None),
            ))
        }
        Err(err) => {
            let error_id = generate_error_id();
            tracing::error!(
                middleware_fn = %fn_id,
                error = %err,
                stacktrace = ?err.invocation_error().and_then(|inv| inv.stacktrace),
                error_id = %error_id,
                "Middleware execution failed"
            );
            Err(call_failure(&err, &error_id, expose_detail))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::HttpResponse;
    use axum::http::StatusCode;

    /// The HTTP response a short-circuit value turns into.
    fn http(value: Value) -> axum::response::Response {
        HttpResponse::from_function_return(value).into_axum_response()
    }

    // =========================================================================
    // build_middleware_input
    // =========================================================================

    #[test]
    fn build_middleware_input_has_prehandler_phase_and_request_shape() {
        let mut headers = HashMap::new();
        headers.insert("x-trace".to_string(), "abc".to_string());
        let mut path_params = HashMap::new();
        path_params.insert("id".to_string(), "42".to_string());
        let mut query_params = HashMap::new();
        query_params.insert("q".to_string(), "1".to_string());

        let input = build_middleware_input(&path_params, &query_params, &headers, "POST");

        assert_eq!(input["phase"], "preHandler");
        assert_eq!(input["request"]["method"], "POST");
        assert_eq!(input["request"]["path_params"]["id"], "42");
        assert_eq!(input["request"]["query_params"]["q"], "1");
        assert_eq!(input["request"]["headers"]["x-trace"], "abc");
        assert_eq!(input["context"], json!({}));
    }

    // =========================================================================
    // respond_to_response
    // =========================================================================

    #[tokio::test]
    async fn respond_to_response_defaults_status_200_and_null_body() {
        let resp = http(respond_to_response(&json!({})));
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], b"null");
    }

    #[tokio::test]
    async fn respond_to_response_honors_status_code_and_body() {
        let resp = http(respond_to_response(&json!({
            "status_code": 403,
            "body": { "denied": true },
        })));
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value, json!({ "denied": true }));
    }

    #[tokio::test]
    async fn respond_to_response_applies_valid_headers_and_skips_invalid() {
        let resp = http(respond_to_response(&json!({
            "status_code": 200,
            "headers": { "X-Custom": "value", "": "skip-empty-name" },
        })));
        assert_eq!(
            resp.headers().get("x-custom").and_then(|v| v.to_str().ok()),
            Some("value")
        );
    }

    // =========================================================================
    // outcome
    // =========================================================================

    #[test]
    fn only_continue_lets_a_request_on() {
        assert!(outcome("mw", &json!({ "action": "continue" })).is_ok());
        let answered = json!({ "action": "respond", "response": { "status_code": 401 } });
        let response = outcome("mw", &answered).err().expect("the request ends");
        assert_eq!(response["status_code"], 401);
        for answer in [
            json!(null),
            json!({}),
            json!("continue"),
            json!({ "action": null }),
            json!({ "action": "Continue" }),
            json!({ "action": "respnd", "response": { "status_code": 401 } }),
        ] {
            let response = outcome("mw", &answer).err().expect("the request ends");
            assert_eq!(response["status_code"], 500, "{answer}");
            let error = &response["body"]["error"];
            assert_eq!(error["code"], "MIDDLEWARE_INVALID_ANSWER");
            assert!(error["error_id"].is_string());
        }
    }

    // =========================================================================
    // error_body
    // =========================================================================

    #[test]
    fn error_body_omits_error_id_when_none() {
        let body = error_body("MIDDLEWARE_TIMEOUT", "Middleware timeout", None);
        assert_eq!(body["error"]["code"], "MIDDLEWARE_TIMEOUT");
        assert!(body["error"].get("error_id").is_none());
    }

    #[test]
    fn error_body_includes_error_id_when_present() {
        let body = error_body("INTERNAL_ERROR", "boom", Some("abc123"));
        assert_eq!(body["error"]["error_id"], "abc123");
    }

    // =========================================================================
    // call_failure
    // =========================================================================

    fn remote(code: &str, message: &str) -> Error {
        Error::Remote {
            code: code.to_string(),
            message: message.to_string(),
            stacktrace: Some("at /srv/app/secret.js:1".to_string()),
        }
    }

    #[test]
    fn call_failure_with_detail_propagates_remote_code_and_message() {
        let r = call_failure(&remote("CUSTOM", "boom"), "abc123", true);
        assert_eq!(r["status_code"], 500);
        assert_eq!(r["body"]["error"]["code"], "CUSTOM");
        assert_eq!(r["body"]["error"]["message"], "boom");
        assert_eq!(r["body"]["error"]["error_id"], "abc123");
    }

    #[test]
    fn call_failure_with_detail_falls_back_to_internal_error_for_non_remote() {
        let r = call_failure(&Error::Timeout, "abc123", true);
        assert_eq!(r["body"]["error"]["code"], "INTERNAL_ERROR");
        assert_eq!(r["body"]["error"]["message"], "invocation timed out");
    }

    #[test]
    fn call_failure_without_detail_is_generic_and_keeps_the_error_id() {
        for err in [
            remote("invocation_failed", "pool.querry is not a function"),
            Error::Timeout,
        ] {
            let r = call_failure(&err, "abc123", false);
            assert_eq!(r["status_code"], 500);
            assert_eq!(
                r["body"],
                json!({"error": {
                    "code": "INTERNAL_ERROR",
                    "message": "Internal Server Error",
                    "error_id": "abc123",
                }})
            );
        }
    }

    #[test]
    fn call_failure_turns_an_overflow_into_a_503_with_retry_after() {
        let err = remote("OVERFLOW", "observer `6e2e` already has 64 calls in flight");
        // Only the route's own observer call: a middleware's `OVERFLOW` is a 500.
        assert_eq!(call_failure(&err, "abc123", false)["status_code"], 500);
        for expose in [true, false] {
            let r = observer_call_failure(&err, "abc123", expose);
            assert_eq!(r["status_code"], 503);
            assert_eq!(r["headers"]["retry-after"], "1");
            assert_eq!(r["body"]["error"]["code"], "OVERFLOW");
            assert_eq!(r["body"]["error"]["error_id"], "abc123");
            assert!(!r["body"].to_string().contains("6e2e"));
        }
    }
}
