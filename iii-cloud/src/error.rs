//! Coded failures (spec §12). Every function fails with `Error::Remote
//! {code, message}`, as `secrets/src/error.rs` does. No message carries a token
//! or a secret value: callers build messages from fixed text, ids and stderr
//! of local tools, never from a credential.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A failure with a stable code.
#[derive(Clone, PartialEq, Eq)]
pub struct CloudError {
    pub code: String,
    pub message: String,
    /// The cloud's HTTP status, for `CLOUD_ERROR`.
    pub status: Option<u16>,
    pub fix: Option<String>,
}

pub type Res<T> = Result<T, CloudError>;

impl CloudError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            status: None,
            fix: None,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("INVALID_REQUEST", message)
    }

    pub fn not_connected() -> Self {
        Self::new(
            "NOT_CONNECTED",
            "Not signed in to iii cloud. Call iii-cloud::connect {method: \"browser\"}, give the person device.user_code, and wait for iii-cloud::on-change kind connection.",
        )
    }

    pub fn no_project() -> Self {
        Self::new("NO_PROJECT", "No environment is selected.")
            .with_fix(Some("Call iii-cloud::project::use.".into()))
    }

    /// iii cloud said nothing: it was not reached, or what stands before it answered for it. Any
    /// other error is iii cloud speaking, and says so.
    pub fn no_answer(&self) -> bool {
        self.code == "CLOUD_UNREACHABLE" || self.status.is_some_and(|s| s >= 500)
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    pub fn with_fix(mut self, fix: Option<String>) -> Self {
        self.fix = fix;
        self
    }

    /// The record form, for `Connection.error`, `Run.error` and friends.
    pub fn to_worker_error(&self) -> WorkerError {
        WorkerError {
            code: self.code.clone(),
            message: self.message.clone(),
            status: self.status,
            fix: self.fix.clone(),
        }
    }
}

/// `{code, message, status?, fix?}` inside records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl fmt::Display for CloudError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl fmt::Debug for CloudError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for CloudError {}

impl From<CloudError> for iii_sdk::errors::Error {
    fn from(error: CloudError) -> Self {
        // The agent reads only the message: the HTTP status and the fix go in it.
        let mut message = error.message;
        if let Some(status) = error.status {
            message = format!("{message} (HTTP {status})");
        }
        if let Some(fix) = &error.fix {
            message = format!("{message} Fix: {fix}");
        }
        iii_sdk::errors::Error::Remote {
            code: error.code,
            message,
            stacktrace: None,
        }
    }
}

/// Cut text to `max` bytes on a char boundary (local tool stderr: 2 KB).
pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

/// Up to `max` diagnostic lines, oldest first. Input is newest first.
///
/// Keep the oldest and newest error-shaped line from each source before filling
/// the remaining budget with the newest lines. A worker whose useful exception
/// precedes another worker's noise therefore still reaches the failure brief.
pub fn diagnostic_lines(lines: &[(Option<String>, String)], max: usize) -> Vec<String> {
    let says_failure = |line: &str| {
        let lower = line.to_ascii_lowercase();
        lower
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|word| {
                word.ends_with("error")
                    || word.ends_with("exception")
                    || matches!(word, "fatal" | "panic" | "failed" | "cannot" | "traceback")
            })
            || ["could not", "not found", "does not exist"]
                .iter()
                .any(|s| lower.contains(s))
    };
    // (source, newest match, oldest match), in source discovery order.
    let mut matches: Vec<(Option<&str>, usize, usize)> = vec![];
    for (index, (source, line)) in lines.iter().enumerate() {
        if !says_failure(line) {
            continue;
        }
        let source = source.as_deref();
        match matches.iter_mut().find(|(seen, _, _)| *seen == source) {
            Some((_, _, oldest)) => *oldest = index,
            None => matches.push((source, index, index)),
        }
    }
    let mut selected = vec![];
    for index in matches
        .iter()
        .map(|(_, _, oldest)| *oldest)
        .chain(matches.iter().map(|(_, newest, _)| *newest))
        .chain(0..lines.len())
    {
        if selected.len() == max {
            break;
        }
        if !selected.contains(&index) {
            selected.push(index);
        }
    }
    selected.sort_unstable_by(|a, b| b.cmp(a));
    selected
        .into_iter()
        .map(|index| lines[index].1.clone())
        .collect()
}
