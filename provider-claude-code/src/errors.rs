//! Upstream failure → shared ErrorKind taxonomy (spec § provider protocol
//! rule 5: five providers MUST NOT invent five taxonomies).
use iii_sdk::errors::Error;
use llm_router::types::events::ErrorKind;
use serde_json::Value;

/// Map an Anthropic HTTP status + error body to the shared taxonomy.
/// `None` status = the request never got a response (connect/read failure).
pub fn classify(status: Option<u16>, message: &str) -> ErrorKind {
    if let Ok(v) = serde_json::from_str::<Value>(message)
        && let Some(kind) = classify_anthropic_value(&v, status)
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

/// Map router bus errors surfaced through `router::provider::resolve`.
pub fn classify_bus_error(err: &Error) -> ErrorKind {
    match err {
        Error::Remote { code, .. } if code == "router/registration_rejected" => {
            ErrorKind::Permanent
        }
        _ => ErrorKind::Transient,
    }
}

fn classify_anthropic_value(v: &Value, status: Option<u16>) -> Option<ErrorKind> {
    let err_type = v
        .pointer("/error/type")
        .and_then(Value::as_str)
        .or_else(|| v.get("type").and_then(Value::as_str))?;
    let msg = v
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("");
    match err_type {
        "authentication_error" | "permission_error" => Some(ErrorKind::AuthExpired),
        "rate_limit_error" => Some(ErrorKind::RateLimited),
        "invalid_request_error" => {
            if status == Some(413) || is_context_overflow_message(msg) {
                Some(ErrorKind::ContextOverflow)
            } else {
                Some(ErrorKind::Permanent)
            }
        }
        "overloaded_error" | "api_error" => Some(ErrorKind::Transient),
        _ => None,
    }
}

fn is_context_overflow_message(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("too many tokens")
        || m.contains("too large")
        || m.contains("prompt is too long")
        || m.contains("exceeds context")
        || m.contains("context window")
        || m.contains("context length")
}

/// The sign-in this provider read without the tmux worker (the vault, or
/// `~/.claude`) expired; this provider never renews it. Claude Code's
/// sign-ins are managed from the apps' Claude Code accounts, which need the
/// tmux worker: never a `claude` or `/login` to run.
pub const SIGN_IN_EXPIRED: &str = "Your Claude Code sign-in has expired. Claude Code's sign-ins are managed from Claude Code accounts in the iii app or the ADE, which need the tmux worker on this engine: sign the account in again there, then try again.";

/// Anthropic turned the OAuth token down (revoked, replaced, or corrupted),
/// on the sign-in read without the tmux worker.
pub const SIGN_IN_REJECTED: &str = "Claude Code rejected the current sign-in. Claude Code's sign-ins are managed from Claude Code accounts in the iii app or the ADE, which need the tmux worker on this engine: sign the account in again there, then try again.";

/// Anthropic accepted the token but refused this request (403): signing in
/// again does not change that.
pub const REQUEST_REFUSED: &str =
    "Anthropic refused this request for the current Claude Code sign-in.";

/// Anthropic answered 429 with the account's usage limit reached
/// (`limits::is_usage_limit`): waiting a moment does not help.
pub const USAGE_LIMIT_REACHED: &str = "This Claude Code account has reached its usage limit.";

/// A sign-in that cannot be used, as `provider/auth_expired`: the setup wizard
/// reads that code as "sign in again" instead of waiting for models.
pub fn auth_expired(message: impl Into<String>) -> Error {
    Error::Remote {
        code: "provider/auth_expired".to_string(),
        message: message.into(),
        stacktrace: None,
    }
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

    // Prevents: a sign-in this provider read without tmux sending the
    // person to Claude Code's own `/login` instead of the apps' accounts.
    #[test]
    fn the_sign_in_errors_point_to_the_accounts_never_to_claude() {
        let not_configured = crate::config::ConfigError::NotConfigured.to_string();
        for message in [SIGN_IN_EXPIRED, SIGN_IN_REJECTED, not_configured.as_str()] {
            assert!(
                message.contains("Claude Code accounts in the iii app or the ADE"),
                "{message}"
            );
            assert!(message.contains("tmux worker"), "{message}");
            assert!(
                !message.contains("/login") && !message.contains("`claude`"),
                "{message}"
            );
        }
    }

    #[test]
    fn status_codes_map_to_the_shared_taxonomy() {
        assert_eq!(classify(Some(401), ""), ErrorKind::AuthExpired);
        assert_eq!(classify(Some(403), ""), ErrorKind::AuthExpired);
        assert_eq!(classify(Some(429), ""), ErrorKind::RateLimited);
        assert_eq!(classify(Some(413), ""), ErrorKind::ContextOverflow);
        assert_eq!(classify(Some(500), ""), ErrorKind::Transient);
        assert_eq!(classify(Some(529), ""), ErrorKind::Transient);
        assert_eq!(classify(Some(400), "bad request"), ErrorKind::Permanent);
        assert_eq!(classify(None, "connect refused"), ErrorKind::Transient);
    }

    #[test]
    fn context_overflow_detected_from_message_on_4xx() {
        assert_eq!(
            classify(Some(400), "prompt is too large: exceeds context window"),
            ErrorKind::ContextOverflow
        );
        assert_eq!(
            classify(Some(400), "too many tokens"),
            ErrorKind::ContextOverflow
        );
        // generic "context" in tool validation must not false-positive
        assert_eq!(
            classify(Some(400), r#"tool_use_id "ctx-1" not found in context"#),
            ErrorKind::Permanent
        );
        // 5xx wins over message sniffing
        assert_eq!(classify(Some(500), "context blah"), ErrorKind::Transient);
    }

    #[test]
    fn anthropic_envelope_types_are_honored() {
        let body =
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid key"}}"#;
        assert_eq!(classify(None, body), ErrorKind::AuthExpired);
        let body = r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert_eq!(classify(None, body), ErrorKind::Transient);
    }

    #[test]
    fn registration_rejected_is_permanent_on_the_bus() {
        let err = Error::Remote {
            code: "router/registration_rejected".into(),
            message: "bad token".into(),
            stacktrace: None,
        };
        assert_eq!(classify_bus_error(&err), ErrorKind::Permanent);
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
