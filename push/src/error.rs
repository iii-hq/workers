//! Errors a send answers with instead of an outcome: the message never
//! reached the provider because this worker's own configuration or
//! credentials are missing or wrong. A caller with a queue retries them; they
//! are never the message's fault, so they are not `rejected`.

use std::fmt;

/// Live mode, and the provider's section is missing from the configuration.
pub const NOT_CONFIGURED: &str = "NOT_CONFIGURED";
/// A `secret://` or `env://` reference did not resolve (not set, `push` not
/// among its consumers, the `secrets` worker not running or not answering).
pub const CREDENTIALS_UNAVAILABLE: &str = "CREDENTIALS_UNAVAILABLE";
/// The APNs key or the FCM service account does not parse, or Google's token
/// endpoint refused the service account.
pub const CREDENTIALS_INVALID: &str = "CREDENTIALS_INVALID";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushError {
    pub code: &'static str,
    pub message: String,
}

impl PushError {
    pub fn not_configured(message: impl Into<String>) -> Self {
        Self {
            code: NOT_CONFIGURED,
            message: message.into(),
        }
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self {
            code: CREDENTIALS_UNAVAILABLE,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: CREDENTIALS_INVALID,
            message: message.into(),
        }
    }
}

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for PushError {}

impl From<PushError> for iii_sdk::Error {
    fn from(error: PushError) -> Self {
        iii_sdk::Error::Remote {
            code: error.code.to_string(),
            message: error.message,
            stacktrace: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn becomes_a_remote_error_with_its_code() {
        let error: iii_sdk::Error = PushError::not_configured("apns is not configured").into();
        assert_eq!(error.code(), Some(NOT_CONFIGURED));
        assert!(error.to_string().contains("apns is not configured"));
    }
}
