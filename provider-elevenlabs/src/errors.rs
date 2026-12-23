//! Upstream failures mapped to stable `provider/<code>` prefixes so callers
//! branch on the code, never the prose.
use iii_sdk::errors::Error;
use llm_router::types::events::ErrorKind;

/// Map router bus errors surfaced through `router::provider::resolve`.
pub fn classify_bus_error(err: &Error) -> ErrorKind {
    match err {
        Error::Remote { code, .. } if code == "router/registration_rejected" => {
            ErrorKind::Permanent
        }
        _ => ErrorKind::Transient,
    }
}

/// An HTTP failure from the ElevenLabs API as a coded handler error. The
/// body excerpt carries ElevenLabs' `detail.message` when it has one. Its
/// `detail.code` (`detail.status` in older answers) wins over the status
/// where the two tell a person different things.
pub fn upstream_status(status: u16, body: &str) -> Error {
    let json = serde_json::from_str::<serde_json::Value>(body).unwrap_or_default();
    let text = |pointer: &str| json.pointer(pointer).and_then(|d| d.as_str());
    let detail = text("/detail/message")
        .or_else(|| text("/detail"))
        .map(str::to_string)
        .unwrap_or_else(|| body.chars().take(300).collect());
    let named = [text("/detail/code"), text("/detail/status")];
    let is = |names: &[&str]| named.iter().flatten().any(|n| names.contains(n));
    let code = match status {
        _ if is(&["insufficient_credits", "quota_exceeded"]) => "provider/quota_exceeded",
        _ if is(&["voice_not_found"]) => "provider/voice_not_found",
        401 | 403 => "provider/auth_expired",
        402 => "provider/quota_exceeded",
        422 => "provider/invalid_input",
        429 => "provider/rate_limited",
        s if s >= 500 => "provider/upstream_transient",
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
        );
        assert!(auth.to_string().contains("provider/auth_expired"));
        assert!(auth.to_string().contains("bad key"));
        assert!(
            upstream_status(429, "slow down")
                .to_string()
                .contains("provider/rate_limited")
        );
        assert!(
            upstream_status(503, "")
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
            (404, "not json", "provider/upstream_status"),
        ] {
            let error = upstream_status(status, body).to_string();
            assert!(error.contains(code), "{error}");
        }
    }
}
