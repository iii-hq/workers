//! What this worker answers when it does not do something: a code for programs,
//! and a sentence that says what to do.

use iii_sdk::errors::Error;

pub const BAD_REQUEST: &str = "NOTIFICATIONS_BAD_REQUEST";
/// Only the person, or an agent with their yes.
pub const PERSON_ONLY: &str = "NOTIFICATIONS_PERSON_ONLY";
/// Nothing was done, and the same call may be made again.
pub const UNAVAILABLE: &str = "NOTIFICATIONS_UNAVAILABLE";

/// Nobody can say whether it was done.
pub const UNKNOWN: &str = "NOTIFICATIONS_UNKNOWN";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

pub fn bad(message: impl Into<String>) -> Refusal {
    Refusal::new(BAD_REQUEST, message)
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        Error::Remote {
            code: refusal.code.to_string(),
            message: refusal.message,
            stacktrace: None,
        }
    }
}
