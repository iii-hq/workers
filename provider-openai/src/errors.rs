//! Upstream failure → shared ErrorKind taxonomy (spec § provider protocol
//! rule 5: five providers MUST NOT invent five taxonomies).
use iii_sdk::errors::Error;
use llm_router::types::events::{ErrorDetails, ErrorKind, UsageWindow};
use serde_json::Value;

/// Map an OpenAI HTTP status + error body to the shared taxonomy.
/// `None` status = the request never got a response (connect/read failure).
pub fn classify(status: Option<u16>, message: &str) -> ErrorKind {
    if let Ok(v) = serde_json::from_str::<Value>(message)
        && let Some(kind) = classify_openai_value(&v, status)
    {
        return kind;
    }
    match status {
        Some(401) | Some(403) => ErrorKind::AuthExpired,
        Some(429) => ErrorKind::RateLimited,
        Some(413) => ErrorKind::ContextOverflow,
        Some(s) if s >= 500 => ErrorKind::Transient,
        Some(_) if is_context_overflow_message(message) => ErrorKind::ContextOverflow,
        Some(_) => ErrorKind::Permanent,
        None => ErrorKind::Transient,
    }
}

/// The message of a usage-limit error frame (see [`usage_limit_details`]).
pub const USAGE_LIMIT_REACHED: &str = "This OpenAI account has reached its usage limit.";

/// A 429 that asks to wait this long is no busy moment: retries within one
/// answer cannot outlast it.
const LONG_PAUSE_MS: u64 = 120_000;

/// The details of a 429 that waiting solves, or nothing for any other error
/// body; the caller reads it on a 429 only. The ChatGPT backend
/// (the one Codex signs in to) answers a used-up plan with a 429 whose body
/// is `{"error":{"type":"usage_limit_reached","resets_at":<unix s>,"resets_in_seconds":<s>,…}}`;
/// this provider sees it when its `api_url` points at a gateway that forwards
/// a subscription account's answer. The reset is `resets_at`, else
/// `resets_in_seconds` from `now_ms`, and `limit_window_minutes` the window.
///
/// A gateway that shares several accounts and has none left answers a 429 of
/// its own (`{"error":{"code":"model_cooldown","reset_seconds":<s>,…}}`). Its
/// `Retry-After`, `retry_after` here, is when the first account is back, so it
/// counts before any other time, and a 429 that asks for [`LONG_PAUSE_MS`] or
/// more is a limit too. An empty balance or a spend cap is none, whatever it
/// asks for.
pub fn usage_limit_details(
    body: &str,
    retry_after: Option<&str>,
    now_ms: i64,
) -> Option<ErrorDetails> {
    if classify(Some(429), body) != ErrorKind::RateLimited {
        return None;
    }
    let v = serde_json::from_str::<Value>(body).unwrap_or_default();
    let err = &v["error"];
    let positive_ms = |seconds: f64| {
        (seconds.is_finite() && seconds > 0.0).then(|| (seconds * 1000.0).round() as u64)
    };
    let named = |key: &str| err[key].as_f64().and_then(positive_ms);
    let back_in = |pause: u64| u64::try_from(now_ms).ok()?.checked_add(pause);
    // In seconds: no known gateway sends the date form.
    let pause = retry_after
        .and_then(|value| value.trim().parse::<f64>().ok())
        .and_then(positive_ms);
    if err["type"] == "usage_limit_reached" {
        let resets_at_ms = pause
            .and_then(back_in)
            .or_else(|| named("resets_at"))
            .or_else(|| named("resets_in_seconds").and_then(back_in));
        let window = match err["limit_window_minutes"].as_u64() {
            Some(300) => Some(UsageWindow::FiveHour),
            Some(10_080) => Some(UsageWindow::Week),
            _ => None,
        };
        return Some(ErrorDetails::usage_limit(window, resets_at_ms));
    }
    let cooldown = err["code"] == "model_cooldown";
    let pause = pause
        .or_else(|| named("reset_seconds").filter(|_| cooldown))
        .filter(|pause| *pause >= LONG_PAUSE_MS)?;
    Some(ErrorDetails::usage_limit(None, back_in(pause)))
}

/// Map router bus errors surfaced through `router::provider::resolve`.
pub fn classify_bus_error(err: &Error) -> ErrorKind {
    match err {
        Error::Remote { code, .. } if code == "router/registration_rejected" => {
            ErrorKind::Permanent
        }
        _ => ErrorKind::Transient,
    }
}

/// The OpenAI error envelope: `{ "error": { "message", "type", "code" } }`.
/// `code` is the precise signal; `type` and the message text are fallbacks.
fn classify_openai_value(v: &Value, status: Option<u16>) -> Option<ErrorKind> {
    let err = v.get("error")?;
    let code = err.get("code").and_then(Value::as_str).unwrap_or("");
    let err_type = err.get("type").and_then(Value::as_str).unwrap_or("");
    let msg = err.get("message").and_then(Value::as_str).unwrap_or("");
    match code {
        "context_length_exceeded" => return Some(ErrorKind::ContextOverflow),
        // 429 with insufficient_quota is a billing wall, not a rate limit:
        // the router's retry/backoff cannot fix it.
        "insufficient_quota" | "credit_balance_exhausted" => {
            return Some(ErrorKind::Permanent);
        }
        // Nor what a workspace, an organization or a project may spend.
        "spend_limit_reached"
        | "organization_spend_limit_exceeded"
        | "project_spend_limit_exceeded"
        | "organization_usage_limit_exceeded" => return Some(ErrorKind::Permanent),
        "invalid_api_key" | "account_deactivated" => return Some(ErrorKind::AuthExpired),
        _ => {}
    }
    match err_type {
        "authentication_error" | "permission_error" => Some(ErrorKind::AuthExpired),
        "rate_limit_error" => Some(ErrorKind::RateLimited),
        "insufficient_quota" => Some(ErrorKind::Permanent),
        "server_error" => Some(ErrorKind::Transient),
        "invalid_request_error" => {
            if status == Some(413) || is_context_overflow_message(msg) {
                Some(ErrorKind::ContextOverflow)
            } else {
                Some(ErrorKind::Permanent)
            }
        }
        _ => None,
    }
}

fn is_context_overflow_message(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("context length")
        || m.contains("maximum context")
        || m.contains("too many tokens")
        || m.contains("exceeds context")
        || m.contains("context window")
}

/// Invalid handler input surfaced on the bus in the `{ code, message }`
/// convention (same shape RouterError uses on the router side).
pub fn invalid_request(message: impl Into<String>) -> Error {
    Error::Remote {
        code: "provider/invalid_request".to_string(),
        message: message.into(),
        stacktrace: None,
    }
}

/// Map a serde deserialization failure to the provider's stable
/// `invalid_request` wire error. The shared typed registration adapter keeps
/// schemas emitted while preserving `provider/invalid_request`.
pub fn invalid_request_from_serde(e: serde_json::Error) -> Error {
    invalid_request(format!("bad ProviderStreamInput: {e}"))
}

/// Discovery hit a transient upstream failure — caller keeps the old slice.
pub fn upstream_unavailable(message: impl Into<String>) -> Error {
    Error::Remote {
        code: "provider/upstream_unavailable".to_string(),
        message: message.into(),
        stacktrace: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_codes_map_to_the_shared_taxonomy() {
        assert_eq!(classify(Some(401), ""), ErrorKind::AuthExpired);
        assert_eq!(classify(Some(403), ""), ErrorKind::AuthExpired);
        assert_eq!(classify(Some(429), ""), ErrorKind::RateLimited);
        assert_eq!(classify(Some(413), ""), ErrorKind::ContextOverflow);
        assert_eq!(classify(Some(500), ""), ErrorKind::Transient);
        assert_eq!(classify(Some(503), ""), ErrorKind::Transient);
        assert_eq!(classify(Some(400), "bad request"), ErrorKind::Permanent);
        assert_eq!(classify(None, "connect refused"), ErrorKind::Transient);
    }

    #[test]
    fn openai_envelope_codes_are_honored() {
        let body = r#"{"error":{"message":"This model's maximum context length is 400000 tokens.","type":"invalid_request_error","code":"context_length_exceeded"}}"#;
        assert_eq!(classify(Some(400), body), ErrorKind::ContextOverflow);

        let body = r#"{"error":{"message":"You exceeded your current quota.","type":"insufficient_quota","code":"insufficient_quota"}}"#;
        assert_eq!(classify(Some(429), body), ErrorKind::Permanent);

        // Current Responses API billing envelope observed for project keys.
        let body = r#"{"error":{"message":"You have no credits remaining.","type":"insufficient_quota","code":"credit_balance_exhausted"}}"#;
        assert_eq!(classify(Some(429), body), ErrorKind::Permanent);
        assert_eq!(classify(None, body), ErrorKind::Permanent);

        let body = r#"{"error":{"message":"Incorrect API key provided.","type":"invalid_request_error","code":"invalid_api_key"}}"#;
        assert_eq!(classify(Some(401), body), ErrorKind::AuthExpired);
    }

    /// The ChatGPT backend's answer for a used-up plan.
    const USAGE_LIMIT_BODY: &str = r#"{"error":{"type":"usage_limit_reached","message":"The usage limit has been reached","plan_type":"pro","resets_at":1788773623,"eligible_promo":null,"resets_in_seconds":40037}}"#;

    #[test]
    fn a_usage_limit_body_has_its_reset() {
        assert_eq!(
            usage_limit_details(USAGE_LIMIT_BODY, None, 0),
            Some(ErrorDetails::usage_limit(None, Some(1_788_773_623_000)))
        );
        let body =
            r#"{"error":{"type":"usage_limit_reached","message":"x","resets_in_seconds":60}}"#;
        assert_eq!(
            usage_limit_details(body, None, 1_000),
            Some(ErrorDetails::usage_limit(None, Some(61_000)))
        );
        // No readable reset still reports the limit.
        let body =
            r#"{"error":{"type":"usage_limit_reached","resets_at":"soon","resets_in_seconds":-5}}"#;
        assert_eq!(
            usage_limit_details(body, None, 1_000),
            Some(ErrorDetails::usage_limit(None, None))
        );
    }

    #[test]
    fn other_error_bodies_are_not_a_usage_limit() {
        for body in [
            "",
            "not json",
            r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error"}}"#,
            r#"{"error":{"message":"You exceeded your current quota.","type":"insufficient_quota","code":"insufficient_quota"}}"#,
            // A gateway's cooldown that the router's own retries outlast.
            r#"{"error":{"code":"model_cooldown","message":"All credentials are cooling down","reset_seconds":60}}"#,
        ] {
            for retry_after in [None, Some("60"), Some("soon"), Some("-600")] {
                assert_eq!(usage_limit_details(body, retry_after, 0), None, "{body}");
            }
        }
        // Waiting fills no balance.
        for body in [
            r#"{"error":{"message":"You exceeded your current quota.","type":"insufficient_quota","code":"insufficient_quota"}}"#,
            r#"{"error":{"type":"usage_limit_reached","code":"spend_limit_reached","resets_at":1788773623}}"#,
            r#"{"error":{"code":"project_spend_limit_exceeded"}}"#,
        ] {
            assert_eq!(usage_limit_details(body, Some("3600"), 0), None, "{body}");
            assert_eq!(classify(Some(429), body), ErrorKind::Permanent, "{body}");
        }
    }

    #[test]
    fn a_usage_limit_names_the_windows_it_knows() {
        for (minutes, window) in [
            ("300", Some(UsageWindow::FiveHour)),
            ("10080", Some(UsageWindow::Week)),
            ("43200", None),
            ("null", None),
        ] {
            let body = format!(
                r#"{{"error":{{"type":"usage_limit_reached","limit_window_minutes":{minutes}}}}}"#
            );
            let limit = Some(ErrorDetails::usage_limit(window, None));
            assert_eq!(usage_limit_details(&body, None, 0), limit, "{minutes}");
        }
    }

    #[test]
    fn a_gateway_with_no_account_left_is_a_limit_until_the_first_is_back() {
        let cooldown = r#"{"error":{"code":"model_cooldown","message":"All credentials are cooling down","reset_seconds":600}}"#;
        let until = |body, retry_after| {
            let details = usage_limit_details(body, retry_after, 1_000)?;
            assert!(details.usage_limit);
            details.resets_at_ms
        };
        assert_eq!(until(cooldown, None), Some(601_000));
        assert_eq!(until(cooldown, Some("120")), Some(121_000));
        assert_eq!(until("busy", Some("120")), Some(121_000));
        assert_eq!(until("busy", Some("119")), None);
        // The body names another reason.
        let broken = r#"{"error":{"type":"server_error","message":"x"}}"#;
        assert_eq!(until(broken, Some("3600")), None);
        // Not the account's own reset, which is one of several.
        assert_eq!(until(USAGE_LIMIT_BODY, Some("30")), Some(31_000));
    }

    #[test]
    fn context_overflow_detected_from_message_on_4xx() {
        assert_eq!(
            classify(
                Some(400),
                "This model's maximum context length is 128000 tokens"
            ),
            ErrorKind::ContextOverflow
        );
        // generic "context" in tool validation must not false-positive
        assert_eq!(
            classify(Some(400), r#"tool_call_id "ctx-1" not found in context"#),
            ErrorKind::Permanent
        );
        // 5xx wins over message sniffing
        assert_eq!(classify(Some(500), "context blah"), ErrorKind::Transient);
    }

    #[test]
    fn registration_rejected_is_permanent_on_the_bus() {
        let err = Error::Remote {
            code: "router/registration_rejected".into(),
            message: "bad token".into(),
            stacktrace: None,
        };
        assert_eq!(classify_bus_error(&err), ErrorKind::Permanent);
        let err = Error::Remote {
            code: "engine/timeout".into(),
            message: "t".into(),
            stacktrace: None,
        };
        assert_eq!(classify_bus_error(&err), ErrorKind::Transient);
    }

    #[test]
    fn bus_error_codes_are_worker_prefixed() {
        match invalid_request("x") {
            Error::Remote { code, .. } => assert_eq!(code, "provider/invalid_request"),
            other => panic!("want Remote, got {other:?}"),
        }
        match upstream_unavailable("x") {
            Error::Remote { code, .. } => assert_eq!(code, "provider/upstream_unavailable"),
            other => panic!("want Remote, got {other:?}"),
        }
    }
}
