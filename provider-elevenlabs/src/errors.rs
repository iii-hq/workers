//! Upstream failures mapped to stable `provider/<code>` prefixes so callers
//! branch on the code, never the prose.
use iii_sdk::errors::Error;
use llm_router::types::events::ErrorKind;

use crate::answers::said;

/// Map router bus errors surfaced through `router::provider::resolve`.
pub fn classify_bus_error(err: &Error) -> ErrorKind {
    match err {
        Error::Remote { code, .. } if code == "router/registration_rejected" => {
            ErrorKind::Permanent
        }
        _ => ErrorKind::Transient,
    }
}

/// What ElevenLabs answered, as its public error page and changelog name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The key itself: unknown, expired or not sent.
    Key,
    /// The key is fine and lacks this permission.
    Permission,
    Credits,
    /// The key is fine and the account's plan does not include this.
    Plan,
    /// The key is fine and the account has no access to this voice or model.
    Access,
    Voice,
    Other,
}

/// By `detail.code` (`detail.status` in older answers), then by status: the
/// code tells apart what one status covers.
pub fn refusal(status: u16, body: &str) -> Refusal {
    let json = serde_json::from_str::<serde_json::Value>(body).unwrap_or_default();
    let named = ["/detail/code", "/detail/status"].map(|p| json.pointer(p).cloned());
    let is = |names: &[&str]| {
        named
            .iter()
            .flatten()
            .filter_map(|n| n.as_str())
            .any(|n| names.contains(&n))
    };
    if is(&["insufficient_credits", "quota_exceeded"]) {
        Refusal::Credits
    } else if is(&["subscription_required", "feature_not_available"]) {
        Refusal::Plan
    } else if is(&["voice_access_denied", "model_access_denied"]) {
        Refusal::Access
    } else if is(&["voice_not_found"]) {
        Refusal::Voice
    } else if is(&["missing_permissions", "insufficient_permissions"]) {
        Refusal::Permission
    } else if is(&["invalid_api_key", "missing_api_key"]) {
        Refusal::Key
    } else {
        match status {
            401 => Refusal::Key,
            402 => Refusal::Credits,
            _ => Refusal::Other,
        }
    }
}

/// An HTTP failure from the ElevenLabs API as a coded handler error. The
/// body excerpt carries ElevenLabs' `detail.message` when it has one, and
/// never the key, should the service repeat it.
pub fn upstream_status(status: u16, body: &str, credential: &str) -> Error {
    let json = serde_json::from_str::<serde_json::Value>(body).unwrap_or_default();
    let text = |pointer: &str| json.pointer(pointer).and_then(|d| d.as_str());
    let detail = text("/detail/message")
        .or_else(|| text("/detail"))
        .unwrap_or(body);
    let detail = said(detail, credential);
    let code = match (refusal(status, body), status) {
        (Refusal::Credits, _) => "provider/quota_exceeded",
        (Refusal::Plan | Refusal::Access, _) => "provider/plan_denied",
        (Refusal::Voice, _) => "provider/voice_not_found",
        (Refusal::Permission, _) => "provider/permission_denied",
        (Refusal::Key, _) | (_, 403) => "provider/auth_expired",
        (_, 422) => "provider/invalid_input",
        (_, 429) => "provider/rate_limited",
        (_, s) if s >= 500 => "provider/upstream_transient",
        _ => "provider/upstream_status",
    };
    Error::Handler(format!("{code}: HTTP {status}: {detail}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_codes_map_to_stable_prefixes() {
        let auth = upstream_status(
            401,
            r#"{"detail":{"status":"invalid_api_key","message":"bad key"}}"#,
            "test-key",
        );
        assert!(auth.to_string().contains("provider/auth_expired"));
        assert!(auth.to_string().contains("bad key"));
        assert!(
            upstream_status(429, "slow down", "test-key")
                .to_string()
                .contains("provider/rate_limited")
        );
        assert!(
            upstream_status(503, "", "test-key")
                .to_string()
                .contains("provider/upstream_transient")
        );
        // Credits that ran out come with a 401 too, and the key is fine.
        for (status, body, code) in [
            (
                401,
                r#"{"detail":{"status":"quota_exceeded","message":"m"}}"#,
                "provider/quota_exceeded",
            ),
            (
                402,
                r#"{"detail":{"code":"insufficient_credits","message":"m"}}"#,
                "provider/quota_exceeded",
            ),
            (
                404,
                r#"{"detail":{"code":"voice_not_found","message":"m"}}"#,
                "provider/voice_not_found",
            ),
            (
                401,
                r#"{"detail":{"status":"missing_permissions","message":"m"}}"#,
                "provider/permission_denied",
            ),
            (
                403,
                r#"{"detail":{"code":"insufficient_permissions","message":"m"}}"#,
                "provider/permission_denied",
            ),
            (
                400,
                r#"{"detail":{"code":"invalid_api_key","message":"m"}}"#,
                "provider/auth_expired",
            ),
            (
                403,
                r#"{"detail":{"code":"subscription_required","message":"m"}}"#,
                "provider/plan_denied",
            ),
            (
                403,
                r#"{"detail":{"code":"feature_not_available","message":"m"}}"#,
                "provider/plan_denied",
            ),
            (
                403,
                r#"{"detail":{"code":"voice_access_denied","message":"m"}}"#,
                "provider/plan_denied",
            ),
            (
                403,
                r#"{"detail":{"code":"model_access_denied","message":"m"}}"#,
                "provider/plan_denied",
            ),
            (403, "not from the list", "provider/auth_expired"),
            (404, "not json", "provider/upstream_status"),
        ] {
            let error = upstream_status(status, body, "test-key").to_string();
            assert!(error.contains(code), "{error}");
        }
    }

    #[test]
    fn a_key_the_service_repeats_does_not_get_into_the_error() {
        for body in [
            r#"{"detail":{"code":"invalid_api_key","message":"test-key is not a key"}}"#.into(),
            r#"{"detail":"test-key is not a key"}"#.into(),
            "<p>xi-api-key: test-key</p>".into(),
            // Not even its beginning, where the excerpt is cut.
            format!("{}test-key", "x".repeat(296)),
        ] {
            let body: String = body;
            let error = upstream_status(401, &body, "test-key").to_string();
            assert!(!error.contains("test"), "{error}");
        }
    }
}
