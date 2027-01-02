//! What a caller can act on: retry later, give up, or fix the call.
use iii_sdk::errors::Error;

use crate::types::errors::{RouterCode, RouterError};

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
    fn router_code(&self) -> RouterCode {
        match self {
            Self::NoModel(_) => RouterCode::NoModel,
            Self::BadAnswer(_) => RouterCode::BadAnswer,
            Self::InvalidRequest(_) => RouterCode::InvalidRequest,
            Self::UnknownKind(_) => RouterCode::UnknownKind,
        }
    }

    pub fn code(&self) -> &'static str {
        self.router_code().as_str()
    }
}

impl From<WritingError> for Error {
    fn from(error: WritingError) -> Self {
        let code = error.router_code();
        let (WritingError::NoModel(message)
        | WritingError::BadAnswer(message)
        | WritingError::InvalidRequest(message)
        | WritingError::UnknownKind(message)) = error;
        RouterError::new(code, message).into()
    }
}
