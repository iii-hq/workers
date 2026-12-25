//! Why something was refused: a code a program can act on, and words a person
//! can read.

use iii_sdk::errors::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

pub type Res<T> = Result<T, Refusal>;

/// The codes, told apart by what the caller can do about each.
pub mod codes {
    /// No such canvas, screen, note, round or file.
    pub const NOT_FOUND: &str = "not_found";
    /// The request says something that can't be: the message says what.
    pub const BAD_REQUEST: &str = "bad_request";
    /// Past a limit, in bytes, characters or pieces.
    pub const TOO_BIG: &str = "too_big";
    /// The canvases of one sender take all the room they may here. Once one of
    /// them is deleted, the same package can be taken in.
    pub const NO_ROOM: &str = "no_room";
    /// Bytes that are no page and no picture this worker keeps.
    pub const UNSUPPORTED: &str = "unsupported";
    /// Not for this caller.
    pub const FORBIDDEN: &str = "forbidden";
    /// Somebody changed the screen since the caller read it.
    pub const CHANGED: &str = "changed_meanwhile";
    /// The text to replace isn't there once.
    pub const NOT_ONCE: &str = "not_once";
    /// A round is being drawn, and this has to wait for its end.
    pub const ROUND_OPEN: &str = "round_open";
    /// Notes wait to be read before anything else begins.
    pub const NOTES_WAIT: &str = "notes_wait";
    /// The round has notes without an answer. Asked again, it closes.
    pub const UNANSWERED: &str = "unanswered";
    /// The canvas was given to another conversation.
    pub const NOT_YOURS: &str = "not_yours";
    /// The bytes of an old round were dropped.
    pub const DROPPED: &str = "dropped";
    /// `canvas.json`, or another file of the canvas, can't be read.
    pub const BROKEN: &str = "broken_canvas";
    /// What another engine sent isn't something this one can take in.
    pub const PACKAGE: &str = "bad_package";
    /// The machine's disk said no.
    pub const DISK: &str = "disk";
    /// Another worker this needs isn't here, or failed.
    pub const OFFLINE: &str = "offline";
    /// Try again soon.
    pub const BUSY: &str = "busy";
    /// No timezone has this name. As `cron` says it.
    pub const TIMEZONE: &str = "INVALID_TIMEZONE";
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
