//! Typed failures. None of them carries a token or a claim: `identity` hands
//! the message of a refusal on to the other machine. What an operator needs is
//! logged instead.
use std::fmt;

/// Wire error codes (`Error::Remote.code`). The first two are `identity`'s
/// words for a provider; any other code means to it that nobody can say now.
pub mod codes {
    /// The token was looked at, and the answer is no.
    pub const NOT_A_MEMBER: &str = "NOT_A_MEMBER";
    /// The person of this machine has to sign in at the provider.
    pub const SIGN_IN_REQUIRED: &str = "SIGN_IN_REQUIRED";
    /// The payload does not match the function's request schema.
    pub const INVALID_REQUEST: &str = "INVALID_REQUEST";
    /// Somebody else than the `identity` worker asked.
    pub const NOT_ALLOWED: &str = "NOT_ALLOWED";
    /// The engine did not say who called, which counts as a no.
    pub const CALLER_LOOKUP_FAILED: &str = "CALLER_LOOKUP_FAILED";
    /// The settings are incomplete or wrong: nobody is let in.
    pub const NOT_READY: &str = "NOT_READY";
    /// The provider could not be asked for its keys, or not again so soon.
    pub const PROVIDER_UNAVAILABLE: &str = "PROVIDER_UNAVAILABLE";
    /// An agent asked for what only a person does.
    pub const PERSON_ONLY: &str = "PERSON_ONLY";
    /// The `secrets` worker did not take this machine's key.
    pub const CANNOT_KEEP: &str = "CANNOT_KEEP_KEY";
    /// The `oauth` worker, which signs in here, gave no answer.
    pub const OAUTH_UNAVAILABLE: &str = "OAUTH_UNAVAILABLE";
}

#[derive(Clone, PartialEq, Eq)]
pub struct OidcError {
    pub code: &'static str,
    pub message: String,
}

impl OidcError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for OidcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl fmt::Debug for OidcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for OidcError {}

impl From<OidcError> for iii_sdk::errors::Error {
    fn from(error: OidcError) -> Self {
        iii_sdk::errors::Error::Remote {
            code: error.code.to_string(),
            message: error.message,
            stacktrace: None,
        }
    }
}
