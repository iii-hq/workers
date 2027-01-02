//! Why something was refused: a code a program can act on, and words a person
//! or an agent can.

use iii_sdk::errors::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

pub type Res<T> = Result<T, Refusal>;

/// The codes, told apart by what the caller can do about each.
pub mod codes {
    /// No such widget, version, bundle or conversation.
    pub const NOT_FOUND: &str = "not_found";
    /// The request says something that can't be: the message says what.
    pub const BAD_REQUEST: &str = "bad_request";
    /// The source doesn't compile. Each line of the message is a place in it,
    /// with what to do.
    pub const WONT_COMPILE: &str = "wont_compile";
    /// Past a limit, in bytes or in number.
    pub const TOO_BIG: &str = "too_big";
    /// Too many calls in a second.
    pub const TOO_OFTEN: &str = "too_often";
    /// Somebody wrote the widget since the caller read it.
    pub const CHANGED: &str = "changed_meanwhile";
    /// The widget is another conversation's.
    pub const NOT_YOURS: &str = "not_yours";
    /// It is to be drawn on the Dashboard, and isn't there.
    pub const NOT_KEPT: &str = "not_kept";
    /// Not for an agent.
    pub const FORBIDDEN: &str = "forbidden";
    /// The conversation is one in which a widget can't call or observe.
    pub const NOT_HERE: &str = "not_here";
    /// Another worker this needs isn't here, or failed.
    pub const OFFLINE: &str = "offline";
    /// The harness there lets an agent's call come here as the person's.
    pub const HARNESS_OUTDATED: &str = "harness_outdated";
    /// The machine's disk said no.
    pub const DISK: &str = "disk";
}

pub fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

pub fn not_found(message: impl Into<String>) -> Refusal {
    refuse(codes::NOT_FOUND, message)
}

pub fn bad(message: impl Into<String>) -> Refusal {
    refuse(codes::BAD_REQUEST, message)
}

/// What the disk said, with the place it said it about.
pub fn disk(what: &str) -> impl FnOnce(std::io::Error) -> Refusal + '_ {
    move |error| refuse(codes::DISK, format!("{what}: {error}"))
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Refusal {}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        Error::Remote {
            code: refusal.code.to_string(),
            message: refusal.message,
            stacktrace: None,
        }
    }
}
