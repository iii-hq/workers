//! How each provider answer becomes an [`Outcome`]. Pure functions, so the
//! whole table is tested without a network.
//!
//! APNs (status, `reason`):
//!
//! | Answer | Outcome |
//! |---|---|
//! | 200 | `sent` |
//! | 410 (`Unregistered`, `ExpiredToken`) | `unregistered` |
//! | 400 `BadDeviceToken`, 400 `DeviceTokenNotForTopic` | `unregistered` |
//! | 400 `IdleTimeout`, 403 `ExpiredProviderToken` (after the one refresh), 429, 5xx | `retry` |
//! | 413 and any other 4xx | `rejected` |
//!
//! FCM (status, `FcmError.errorCode`, else `error.status`):
//!
//! | Answer | Outcome |
//! |---|---|
//! | 200 | `sent` |
//! | `UNREGISTERED`, `SENDER_ID_MISMATCH` | `unregistered` |
//! | `INVALID_ARGUMENT` naming the token (`message.token`) | `unregistered` |
//! | `QUOTA_EXCEEDED`, `UNAVAILABLE`, `INTERNAL`, 429, 5xx, 401 (after the one refresh) | `retry` |
//! | `THIRD_PARTY_AUTH_ERROR`, any other `INVALID_ARGUMENT` and any other 4xx | `rejected` |
//!
//! Only an explicit `UNREGISTERED` code kills an FCM token: a bare 404 or 403
//! (a wrong project id, a missing role) is `rejected`, so a configuration
//! mistake never marks every device dead.

use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde_json::Value;

use crate::types::Outcome;

/// A `Retry-After` longer than a day is taken as a day.
const MAX_RETRY_AFTER_S: u64 = 86_400;

/// The outcome of an APNs answer other than a network failure.
pub fn apns(status: u16, reason: Option<&str>) -> Outcome {
    match (status, reason.unwrap_or_default()) {
        (200, _) => Outcome::Sent,
        (410, _) => Outcome::Unregistered,
        (400, "BadDeviceToken" | "DeviceTokenNotForTopic") => Outcome::Unregistered,
        (400, "IdleTimeout") | (403, "ExpiredProviderToken") => Outcome::Retry,
        (429, _) | (500..=599, _) => Outcome::Retry,
        _ => Outcome::Rejected,
    }
}

/// `reason` from an APNs error body (`{"reason": "...", "timestamp": ...}`).
pub fn apns_reason(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    value.get("reason")?.as_str().map(short)
}

/// What an FCM error body says: Google's `error.status`, the FCM error code
/// from `details`, and whether a field violation or the message names the
/// registration token.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FcmError {
    pub status: Option<String>,
    pub code: Option<String>,
    pub names_token: bool,
}

impl FcmError {
    pub fn parse(body: &[u8]) -> Self {
        let Ok(value) = serde_json::from_slice::<Value>(body) else {
            return Self::default();
        };
        let error = &value["error"];
        let details = error["details"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let code = details
            .iter()
            .filter(|detail| {
                detail["@type"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("google.firebase.fcm.v1.FcmError"))
            })
            .find_map(|detail| detail["errorCode"].as_str())
            .map(short);
        let violation = details.iter().any(|detail| {
            detail["fieldViolations"]
                .as_array()
                .is_some_and(|violations| {
                    violations
                        .iter()
                        .any(|v| v["field"].as_str().is_some_and(|f| f == "message.token"))
                })
        });
        let message_names_token = error["message"]
            .as_str()
            .is_some_and(|m| m.to_ascii_lowercase().contains("registration token"));
        Self {
            status: error["status"].as_str().map(short),
            code,
            names_token: violation || message_names_token,
        }
    }

    /// The reason a result carries: the FCM code, else Google's status.
    pub fn reason(&self) -> Option<String> {
        self.code.clone().or_else(|| self.status.clone())
    }

    fn says(&self, wanted: &str) -> bool {
        self.code.as_deref() == Some(wanted) || self.status.as_deref() == Some(wanted)
    }

    /// A 401 that a new OAuth token may fix (not FCM's word that the APNs or
    /// web push credentials in the Firebase project are wrong).
    pub fn is_stale_oauth(&self, status: u16) -> bool {
        status == 401 && !self.says("THIRD_PARTY_AUTH_ERROR")
    }
}

/// The outcome of an FCM answer other than a network failure.
pub fn fcm(status: u16, error: &FcmError) -> Outcome {
    if status == 200 {
        return Outcome::Sent;
    }
    if error.code.as_deref() == Some("UNREGISTERED")
        || error.code.as_deref() == Some("SENDER_ID_MISMATCH")
    {
        return Outcome::Unregistered;
    }
    if error.says("INVALID_ARGUMENT") {
        return if error.names_token {
            Outcome::Unregistered
        } else {
            Outcome::Rejected
        };
    }
    if error.says("THIRD_PARTY_AUTH_ERROR") {
        return Outcome::Rejected;
    }
    if error.says("QUOTA_EXCEEDED")
        || error.says("UNAVAILABLE")
        || error.says("INTERNAL")
        || status == 401
        || status == 429
        || (500..=599).contains(&status)
    {
        return Outcome::Retry;
    }
    Outcome::Rejected
}

/// `Retry-After` in seconds (the delta-seconds form; APNs and FCM use it).
pub fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    value.parse::<u64>().ok().map(|s| s.min(MAX_RETRY_AFTER_S))
}

/// Provider strings that end up in results and logs are short tokens; cap
/// anything else.
fn short(value: &str) -> String {
    value.chars().take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;
    use serde_json::json;

    #[test]
    fn every_apns_reason_maps() {
        let table: &[(u16, &str, Outcome)] = &[
            (200, "", Outcome::Sent),
            (400, "BadCollapseId", Outcome::Rejected),
            (400, "BadDeviceToken", Outcome::Unregistered),
            (400, "BadExpirationDate", Outcome::Rejected),
            (400, "BadMessageId", Outcome::Rejected),
            (400, "BadPriority", Outcome::Rejected),
            (400, "BadTopic", Outcome::Rejected),
            (400, "DeviceTokenNotForTopic", Outcome::Unregistered),
            (400, "DuplicateHeaders", Outcome::Rejected),
            (400, "IdleTimeout", Outcome::Retry),
            (400, "InvalidPushType", Outcome::Rejected),
            (400, "MissingDeviceToken", Outcome::Rejected),
            (400, "MissingTopic", Outcome::Rejected),
            (400, "PayloadEmpty", Outcome::Rejected),
            (400, "TopicDisallowed", Outcome::Rejected),
            (403, "BadCertificate", Outcome::Rejected),
            (403, "BadCertificateEnvironment", Outcome::Rejected),
            (403, "ExpiredProviderToken", Outcome::Retry),
            (403, "Forbidden", Outcome::Rejected),
            (403, "InvalidProviderToken", Outcome::Rejected),
            (403, "MissingProviderToken", Outcome::Rejected),
            (403, "UnrelatedKeyIdInToken", Outcome::Rejected),
            (404, "BadPath", Outcome::Rejected),
            (405, "MethodNotAllowed", Outcome::Rejected),
            (410, "ExpiredToken", Outcome::Unregistered),
            (410, "Unregistered", Outcome::Unregistered),
            (413, "PayloadTooLarge", Outcome::Rejected),
            (429, "TooManyProviderTokenUpdates", Outcome::Retry),
            (429, "TooManyRequests", Outcome::Retry),
            (500, "InternalServerError", Outcome::Retry),
            (503, "ServiceUnavailable", Outcome::Retry),
            (503, "Shutdown", Outcome::Retry),
        ];
        for (status, reason, outcome) in table {
            assert_eq!(apns(*status, Some(reason)), *outcome, "{status} {reason}");
        }
        assert_eq!(apns(502, None), Outcome::Retry);
        assert_eq!(apns(400, None), Outcome::Rejected);
    }

    #[test]
    fn apns_reason_reads_the_body() {
        assert_eq!(
            apns_reason(br#"{"reason":"Unregistered","timestamp":1765630000000}"#).as_deref(),
            Some("Unregistered")
        );
        assert_eq!(apns_reason(b"not json"), None);
        assert_eq!(apns_reason(b""), None);
    }

    fn fcm_body(status: &str, code: Option<&str>, message: &str, token_field: bool) -> Vec<u8> {
        let mut details = vec![];
        if let Some(code) = code {
            details.push(json!({"@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": code}));
        }
        if token_field {
            details.push(json!({"@type": "type.googleapis.com/google.rpc.BadRequest",
                "fieldViolations": [{"field": "message.token", "description": "Invalid registration token"}]}));
        }
        serde_json::to_vec(&json!({"error": {"code": 400, "message": message, "status": status, "details": details}}))
            .unwrap()
    }

    /// Status, Google status, FCM code, message, token field, outcome.
    type FcmCase = (
        u16,
        &'static str,
        Option<&'static str>,
        &'static str,
        bool,
        Outcome,
    );

    #[test]
    fn every_fcm_code_maps() {
        let table: &[FcmCase] = &[
            (
                404,
                "NOT_FOUND",
                Some("UNREGISTERED"),
                "Requested entity was not found.",
                false,
                Outcome::Unregistered,
            ),
            (
                403,
                "PERMISSION_DENIED",
                Some("SENDER_ID_MISMATCH"),
                "SenderId mismatch",
                false,
                Outcome::Unregistered,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                Some("INVALID_ARGUMENT"),
                "The registration token is not a valid FCM registration token",
                false,
                Outcome::Unregistered,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                Some("INVALID_ARGUMENT"),
                "Invalid value",
                true,
                Outcome::Unregistered,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                Some("INVALID_ARGUMENT"),
                "Invalid JSON payload received.",
                false,
                Outcome::Rejected,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                None,
                "Message is too big",
                false,
                Outcome::Rejected,
            ),
            (
                429,
                "RESOURCE_EXHAUSTED",
                Some("QUOTA_EXCEEDED"),
                "Quota exceeded",
                false,
                Outcome::Retry,
            ),
            (
                503,
                "UNAVAILABLE",
                Some("UNAVAILABLE"),
                "The service is unavailable",
                false,
                Outcome::Retry,
            ),
            (
                500,
                "INTERNAL",
                Some("INTERNAL"),
                "Internal error",
                false,
                Outcome::Retry,
            ),
            (
                401,
                "UNAUTHENTICATED",
                Some("THIRD_PARTY_AUTH_ERROR"),
                "Auth error from APNS",
                false,
                Outcome::Rejected,
            ),
            (
                401,
                "UNAUTHENTICATED",
                None,
                "Request had invalid authentication credentials.",
                false,
                Outcome::Retry,
            ),
            (
                404,
                "NOT_FOUND",
                None,
                "Requested entity was not found.",
                false,
                Outcome::Rejected,
            ),
            (
                403,
                "PERMISSION_DENIED",
                None,
                "Permission denied",
                false,
                Outcome::Rejected,
            ),
            (
                400,
                "FAILED_PRECONDITION",
                Some("UNSPECIFIED_ERROR"),
                "",
                false,
                Outcome::Rejected,
            ),
            (502, "", None, "", false, Outcome::Retry),
        ];
        for (status, google, code, message, token_field, outcome) in table {
            let error = FcmError::parse(&fcm_body(google, *code, message, *token_field));
            assert_eq!(
                fcm(*status, &error),
                *outcome,
                "{status} {google} {code:?} {message}"
            );
        }
        assert_eq!(fcm(200, &FcmError::default()), Outcome::Sent);
        assert_eq!(fcm(503, &FcmError::parse(b"<html>")), Outcome::Retry);
    }

    #[test]
    fn fcm_reason_prefers_the_fcm_code() {
        let error = FcmError::parse(&fcm_body("NOT_FOUND", Some("UNREGISTERED"), "x", false));
        assert_eq!(error.reason().as_deref(), Some("UNREGISTERED"));
        let error = FcmError::parse(&fcm_body("PERMISSION_DENIED", None, "x", false));
        assert_eq!(error.reason().as_deref(), Some("PERMISSION_DENIED"));
        assert_eq!(FcmError::parse(b"").reason(), None);
    }

    #[test]
    fn only_a_plain_401_asks_for_a_new_oauth_token() {
        let plain = FcmError::parse(&fcm_body("UNAUTHENTICATED", None, "x", false));
        assert!(plain.is_stale_oauth(401));
        assert!(!plain.is_stale_oauth(403));
        let apns = FcmError::parse(&fcm_body(
            "UNAUTHENTICATED",
            Some("THIRD_PARTY_AUTH_ERROR"),
            "x",
            false,
        ));
        assert!(!apns.is_stale_oauth(401));
    }

    #[test]
    fn retry_after_reads_seconds_and_caps_them() {
        let mut headers = HeaderMap::new();
        assert_eq!(retry_after(&headers), None);
        headers.insert(RETRY_AFTER, HeaderValue::from_static(" 30 "));
        assert_eq!(retry_after(&headers), Some(30));
        headers.insert(RETRY_AFTER, HeaderValue::from_static("999999"));
        assert_eq!(retry_after(&headers), Some(86_400));
        headers.insert(
            RETRY_AFTER,
            HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"),
        );
        assert_eq!(retry_after(&headers), None);
    }
}
