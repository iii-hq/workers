//! How each provider answer becomes a [`Verdict`]: an [`Outcome`] for the
//! caller, or [`Verdict::Setup`], a refusal of this worker's own setup that
//! the send answers as the error `SETUP_INVALID`. Pure functions, so the
//! whole table is tested without a network.
//!
//! APNs (status, `reason`):
//!
//! | Answer | Verdict |
//! |---|---|
//! | 200 | `sent` |
//! | 410 (`Unregistered`, `ExpiredToken`) | `unregistered` |
//! | 400 `IdleTimeout`, 403 `ExpiredProviderToken` (after the one refresh), 429, 5xx | `retry` |
//! | any other 403 (`InvalidProviderToken`, `MissingProviderToken`, `UnrelatedKeyIdInToken`, `BadCertificate`, `BadCertificateEnvironment`, `Forbidden`), 400 `TopicDisallowed` | setup error |
//! | 400 `BadDeviceToken`, 400 `DeviceTokenNotForTopic`, 413 and any other 4xx | `rejected` |
//!
//! FCM (status, `FcmError.errorCode`, else `error.status`):
//!
//! | Answer | Verdict |
//! |---|---|
//! | 200 | `sent` |
//! | `UNREGISTERED` | `unregistered` |
//! | `INVALID_ARGUMENT` naming the token (`message.token`) | `unregistered` |
//! | `QUOTA_EXCEEDED`, `UNAVAILABLE`, `INTERNAL`, 429, 5xx, 401 (after the one refresh) | `retry` |
//! | `THIRD_PARTY_AUTH_ERROR`, `SENDER_ID_MISMATCH`, any other 403, a 404 without `UNREGISTERED` | setup error |
//! | any other `INVALID_ARGUMENT` and any other 4xx | `rejected` |
//!
//! Only the provider's word that a token is gone makes it `unregistered`:
//! APNs `410`, FCM `UNREGISTERED` or an `INVALID_ARGUMENT` on the token
//! itself. `BadDeviceToken` and `DeviceTokenNotForTopic` are `rejected`,
//! since the environment and topic come from the caller and may be the
//! wrong ones; a caller may still decide a token is dead after repeated
//! ones. Answers about the account (a wrong key, team, project, role or
//! sender) are setup errors, so a configuration mistake never marks every
//! device dead and never drops every message.

use reqwest::header::{HeaderMap, RETRY_AFTER};
use serde_json::Value;

use crate::types::Outcome;

/// A `Retry-After` longer than a day is taken as a day.
const MAX_RETRY_AFTER_S: u64 = 86_400;

/// What a provider answer means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Outcome(Outcome),
    /// The provider refused this worker's setup: the send answers the error
    /// `SETUP_INVALID`, so a queue keeps the message.
    Setup,
}

/// The verdict on an APNs answer other than a network failure.
pub fn apns(status: u16, reason: Option<&str>) -> Verdict {
    let outcome = match (status, reason.unwrap_or_default()) {
        (200, _) => Outcome::Sent,
        (410, _) => Outcome::Unregistered,
        (400, "IdleTimeout") | (403, "ExpiredProviderToken") => Outcome::Retry,
        (403, _) | (400, "TopicDisallowed") => return Verdict::Setup,
        (429, _) | (500..=599, _) => Outcome::Retry,
        _ => Outcome::Rejected,
    };
    Verdict::Outcome(outcome)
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

    /// The FCM code or Google's status is `wanted`.
    pub fn says(&self, wanted: &str) -> bool {
        self.code.as_deref() == Some(wanted) || self.status.as_deref() == Some(wanted)
    }

    /// A 401 that a new OAuth token may fix (not FCM's word that the APNs or
    /// web push credentials in the Firebase project are wrong).
    pub fn is_stale_oauth(&self, status: u16) -> bool {
        status == 401 && !self.says("THIRD_PARTY_AUTH_ERROR")
    }
}

/// The verdict on an FCM answer other than a network failure.
pub fn fcm(status: u16, error: &FcmError) -> Verdict {
    if status == 200 {
        return Verdict::Outcome(Outcome::Sent);
    }
    if error.code.as_deref() == Some("UNREGISTERED") {
        return Verdict::Outcome(Outcome::Unregistered);
    }
    if error.says("SENDER_ID_MISMATCH") || error.says("THIRD_PARTY_AUTH_ERROR") {
        return Verdict::Setup;
    }
    if error.says("INVALID_ARGUMENT") {
        return Verdict::Outcome(if error.names_token {
            Outcome::Unregistered
        } else {
            Outcome::Rejected
        });
    }
    if error.says("QUOTA_EXCEEDED")
        || error.says("UNAVAILABLE")
        || error.says("INTERNAL")
        || status == 401
        || status == 429
        || (500..=599).contains(&status)
    {
        return Verdict::Outcome(Outcome::Retry);
    }
    // A 403 without a code: the service account lacks the role. A 404
    // without UNREGISTERED: the project does not exist.
    if matches!(status, 403 | 404) {
        return Verdict::Setup;
    }
    Verdict::Outcome(Outcome::Rejected)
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

    const SENT: Verdict = Verdict::Outcome(Outcome::Sent);
    const UNREGISTERED: Verdict = Verdict::Outcome(Outcome::Unregistered);
    const RETRY: Verdict = Verdict::Outcome(Outcome::Retry);
    const REJECTED: Verdict = Verdict::Outcome(Outcome::Rejected);
    const SETUP: Verdict = Verdict::Setup;

    #[test]
    fn every_apns_reason_maps() {
        let table: &[(u16, &str, Verdict)] = &[
            (200, "", SENT),
            (400, "BadCollapseId", REJECTED),
            (400, "BadDeviceToken", REJECTED),
            (400, "BadExpirationDate", REJECTED),
            (400, "BadMessageId", REJECTED),
            (400, "BadPriority", REJECTED),
            (400, "BadTopic", REJECTED),
            (400, "DeviceTokenNotForTopic", REJECTED),
            (400, "DuplicateHeaders", REJECTED),
            (400, "IdleTimeout", RETRY),
            (400, "InvalidPushType", REJECTED),
            (400, "MissingDeviceToken", REJECTED),
            (400, "MissingTopic", REJECTED),
            (400, "PayloadEmpty", REJECTED),
            (400, "TopicDisallowed", SETUP),
            (403, "BadCertificate", SETUP),
            (403, "BadCertificateEnvironment", SETUP),
            (403, "ExpiredProviderToken", RETRY),
            (403, "Forbidden", SETUP),
            (403, "InvalidProviderToken", SETUP),
            (403, "MissingProviderToken", SETUP),
            (403, "UnrelatedKeyIdInToken", SETUP),
            (404, "BadPath", REJECTED),
            (405, "MethodNotAllowed", REJECTED),
            (410, "ExpiredToken", UNREGISTERED),
            (410, "Unregistered", UNREGISTERED),
            (413, "PayloadTooLarge", REJECTED),
            (429, "TooManyProviderTokenUpdates", RETRY),
            (429, "TooManyRequests", RETRY),
            (500, "InternalServerError", RETRY),
            (503, "ServiceUnavailable", RETRY),
            (503, "Shutdown", RETRY),
        ];
        for (status, reason, verdict) in table {
            assert_eq!(apns(*status, Some(reason)), *verdict, "{status} {reason}");
        }
        assert_eq!(apns(502, None), RETRY);
        assert_eq!(apns(400, None), REJECTED);
        assert_eq!(apns(403, None), SETUP, "any 403 but an expired token");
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

    /// Status, Google status, FCM code, message, token field, verdict.
    type FcmCase = (
        u16,
        &'static str,
        Option<&'static str>,
        &'static str,
        bool,
        Verdict,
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
                UNREGISTERED,
            ),
            (
                403,
                "PERMISSION_DENIED",
                Some("SENDER_ID_MISMATCH"),
                "SenderId mismatch",
                false,
                SETUP,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                Some("INVALID_ARGUMENT"),
                "The registration token is not a valid FCM registration token",
                false,
                UNREGISTERED,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                Some("INVALID_ARGUMENT"),
                "Invalid value",
                true,
                UNREGISTERED,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                Some("INVALID_ARGUMENT"),
                "Invalid JSON payload received.",
                false,
                REJECTED,
            ),
            (
                400,
                "INVALID_ARGUMENT",
                None,
                "Message is too big",
                false,
                REJECTED,
            ),
            (
                429,
                "RESOURCE_EXHAUSTED",
                Some("QUOTA_EXCEEDED"),
                "Quota exceeded",
                false,
                RETRY,
            ),
            (
                503,
                "UNAVAILABLE",
                Some("UNAVAILABLE"),
                "The service is unavailable",
                false,
                RETRY,
            ),
            (
                500,
                "INTERNAL",
                Some("INTERNAL"),
                "Internal error",
                false,
                RETRY,
            ),
            (
                401,
                "UNAUTHENTICATED",
                Some("THIRD_PARTY_AUTH_ERROR"),
                "Auth error from APNS",
                false,
                SETUP,
            ),
            (
                401,
                "UNAUTHENTICATED",
                None,
                "Request had invalid authentication credentials.",
                false,
                RETRY,
            ),
            (
                404,
                "NOT_FOUND",
                None,
                "Requested entity was not found.",
                false,
                SETUP,
            ),
            (
                403,
                "PERMISSION_DENIED",
                None,
                "Permission denied",
                false,
                SETUP,
            ),
            (
                400,
                "FAILED_PRECONDITION",
                Some("UNSPECIFIED_ERROR"),
                "",
                false,
                REJECTED,
            ),
            (502, "", None, "", false, RETRY),
        ];
        for (status, google, code, message, token_field, outcome) in table {
            let error = FcmError::parse(&fcm_body(google, *code, message, *token_field));
            assert_eq!(
                fcm(*status, &error),
                *outcome,
                "{status} {google} {code:?} {message}"
            );
        }
        assert_eq!(fcm(200, &FcmError::default()), SENT);
        assert_eq!(fcm(503, &FcmError::parse(b"<html>")), RETRY);
        assert_eq!(fcm(403, &FcmError::parse(b"")), SETUP, "a missing role");
        assert_eq!(fcm(400, &FcmError::parse(b"")), REJECTED);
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
