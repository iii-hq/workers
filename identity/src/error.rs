//! Typed failures. The engine hands the message of a refused sign-in to the
//! client, so none of them carries a token, a claim or whether somebody is
//! known here; what an operator needs is logged instead.
use std::fmt;

/// Wire error codes (`Error::Remote.code`).
pub mod codes {
    /// The payload does not match the function's request schema.
    pub const INVALID_REQUEST: &str = "INVALID_REQUEST";
    /// No bearer token came with the connection.
    pub const TOKEN_MISSING: &str = "TOKEN_MISSING";
    /// The token is not one this worker accepts.
    pub const TOKEN_REFUSED: &str = "TOKEN_REFUSED";
    /// A token of the right provider for this listener, but expired or issued
    /// too long ago.
    pub const TOKEN_TOO_OLD: &str = "TOKEN_TOO_OLD";
    /// The provider vouches for the person, and they may not come in.
    pub const NOT_ADMITTED: &str = "NOT_ADMITTED";
    /// The settings are incomplete or wrong: nobody is let in.
    pub const NOT_READY: &str = "NOT_READY";
    /// The provider could not be asked for its keys.
    pub const PROVIDER_UNAVAILABLE: &str = "PROVIDER_UNAVAILABLE";
    /// `people.json` cannot be read or written: nobody is let in.
    pub const PEOPLE_UNAVAILABLE: &str = "PEOPLE_UNAVAILABLE";
    pub const PERSON_NOT_FOUND: &str = "PERSON_NOT_FOUND";
    /// The manager token is missing or wrong.
    pub const FORBIDDEN: &str = "FORBIDDEN";
}

#[derive(Clone, PartialEq, Eq)]
pub struct IdentityError {
    pub code: &'static str,
    pub message: String,
}

impl IdentityError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl fmt::Debug for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for IdentityError {}

impl From<IdentityError> for iii_sdk::errors::Error {
    fn from(error: IdentityError) -> Self {
        iii_sdk::errors::Error::Remote {
            code: error.code.to_string(),
            message: error.message,
            stacktrace: None,
        }
    }
}
