//! What this worker answers when it does not do something: a code for
//! programs, and a sentence that says what to do.

use iii_sdk::errors::Error;
use serde_json::Value;

use crate::dashboard::words;

pub const UNKNOWN_VIEW: &str = "COCKPIT_UNKNOWN_VIEW";
pub const UNKNOWN_WIDGET: &str = "COCKPIT_UNKNOWN_WIDGET";
pub const UNKNOWN_KIND: &str = "COCKPIT_UNKNOWN_KIND";
pub const BAD_SIZE: &str = "COCKPIT_BAD_SIZE";
pub const BAD_PARAMS: &str = "COCKPIT_BAD_PARAMS";
pub const BAD_OP: &str = "COCKPIT_BAD_OP";
pub const LIMIT: &str = "COCKPIT_LIMIT";
pub const LAST_VIEW: &str = "COCKPIT_LAST_VIEW";
pub const STALE: &str = "COCKPIT_STALE";
pub const NOTHING_TO_UNDO: &str = "COCKPIT_NOTHING_TO_UNDO";
/// Only a device, or whoever holds one, does it.
pub const PERSON_ONLY: &str = "COCKPIT_PERSON_ONLY";
pub const STATE_UNAVAILABLE: &str = "COCKPIT_STATE_UNAVAILABLE";
/// The Dashboard's chat cannot be that.
pub const BAD_CHOICE: &str = "COCKPIT_BAD_CHOICE";
pub const HARNESS_UNAVAILABLE: &str = "COCKPIT_HARNESS_UNAVAILABLE";
/// Nobody can talk here: without the voice worker, and with an older one.
pub const TALK_MISSING: &str = "COCKPIT_TALK_MISSING";
pub const TALK_OLD: &str = "COCKPIT_TALK_OLD";

/// Not for whoever calls, whatever they ask.
pub const FORBIDDEN: &str = "COCKPIT_FORBIDDEN";
/// `cockpit::open`: the address is none, or names what is not there.
pub const BAD_ADDRESS: &str = "COCKPIT_BAD_ADDRESS";
pub const UNKNOWN_WORKER: &str = "COCKPIT_UNKNOWN_WORKER";
pub const UNKNOWN_CHAT: &str = "COCKPIT_UNKNOWN_CHAT";
pub const UNKNOWN_DEVICE: &str = "COCKPIT_UNKNOWN_DEVICE";
/// The app in front does not know how to open that.
pub const APP_TOO_OLD: &str = "COCKPIT_APP_TOO_OLD";

/// `cockpit::sidebar`: no device has brought its bar yet.
pub const NO_SIDEBAR: &str = "COCKPIT_NO_SIDEBAR";
/// The worker is there, and the app has nothing to open of it.
pub const NO_PAGE: &str = "COCKPIT_NO_PAGE";
/// It is not taken off, by nobody or not by an agent.
pub const STAYS: &str = "COCKPIT_STAYS";
pub const ALREADY_THERE: &str = "COCKPIT_ALREADY_THERE";
/// Only in `skipped`: somebody took it off, so it does not come by itself.
pub const TAKEN_OFF: &str = "COCKPIT_TAKEN_OFF";

/// Characters in a message: the names of 24 views fit in it.
const MAX_MESSAGE: usize = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
    /// What the message speaks of, for a program.
    pub data: Option<Value>,
    /// Whether the message ends in a line with `data`.
    pub data_in_message: bool,
}

impl Refusal {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
            data_in_message: false,
        }
    }

    /// For an agent: of an error, a harness hands a model the message alone.
    pub fn to_agent(self) -> Self {
        Self {
            data_in_message: true,
            ..self
        }
    }
}

pub fn bad_op(message: impl Into<String>) -> Refusal {
    Refusal::new(BAD_OP, message)
}

impl Refusal {
    /// The message for whoever called: it names views, widgets and settings that
    /// others wrote.
    pub fn said(&self) -> String {
        words::line(&self.message, MAX_MESSAGE)
    }
}

/// An error on the wire is a code, a message and a `stacktrace`: the last is
/// the one place for data, as JSON.
impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        let mut message = refusal.said();
        let data = refusal.data.map(|data| data.to_string());
        if let Some(data) = data.as_ref().filter(|_| refusal.data_in_message) {
            message = format!("{message}\n{data}");
        }
        Error::Remote {
            code: refusal.code.to_string(),
            message,
            stacktrace: data,
        }
    }
}

/// `"a", "b" and "c"`, for a sentence. "none" for an empty list.
pub fn quoted<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    joined(names.into_iter().map(|name| format!("\"{name}\"")))
}

/// `a, b and c`.
pub fn joined(words: impl IntoIterator<Item = String>) -> String {
    let words: Vec<_> = words.into_iter().collect();
    match words.as_slice() {
        [] => "none".to_string(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}
