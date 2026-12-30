//! What a caller can act on: retry later, give up, or fix the call.
use iii_sdk::errors::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritingError {
    /// Nothing could write right now: no model, a provider that is down, a
    /// used-up limit, a timeout. The same call may work later.
    NoModel(String),
    /// A model answered, but with nothing usable. Asking again won't help.
    BadAnswer(String),
    /// The call itself is wrong.
    InvalidRequest(String),
    /// No running worker brings this kind of text.
    UnknownKind(String),
}

impl WritingError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoModel(_) => "writing/no_model",
            Self::BadAnswer(_) => "writing/bad_answer",
            Self::InvalidRequest(_) => "writing/invalid_request",
            Self::UnknownKind(_) => "writing/unknown_kind",
        }
    }
}

impl From<WritingError> for Error {
    fn from(error: WritingError) -> Self {
        let code = error.code().to_string();
        let (WritingError::NoModel(message)
        | WritingError::BadAnswer(message)
        | WritingError::InvalidRequest(message)
        | WritingError::UnknownKind(message)) = error;
        Error::Remote {
            code,
            message,
            stacktrace: None,
        }
    }
}
