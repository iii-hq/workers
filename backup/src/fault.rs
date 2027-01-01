//! What a failure tells the operator. An error from a library or a program can
//! quote what it was reading, so only text written here leaves the worker,
//! with the kind of the error behind it.
use anyhow::{Error, Result};
use std::{fmt, io};

/// `message` says what failed and what to do about it. `code` stays the same
/// when the wording changes.
#[derive(Clone, Debug)]
pub struct Fault {
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for Fault {}

impl Fault {
    /// For a place that has no field for the code.
    pub fn with_code(&self) -> String {
        format!("{} [{}]", self.message, self.code)
    }
}

pub fn fault(code: &'static str, message: impl Into<String>) -> Error {
    Fault {
        code,
        message: message.into(),
    }
    .into()
}

pub trait Explain<T> {
    /// Say what an error means here. One that says so already keeps its text.
    fn explain(self, code: &'static str, message: impl FnOnce() -> String) -> Result<T>;
}

impl<T, E: Into<Error>> Explain<T> for std::result::Result<T, E> {
    fn explain(self, code: &'static str, message: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|error| {
            let error = error.into();
            if error.is::<Fault>() {
                return error;
            }
            let message = match kind(&error) {
                Some(kind) => format!("{} ({kind})", message()),
                None => message(),
            };
            error.context(Fault { code, message })
        })
    }
}

/// The kind of the error, without its text.
fn kind(error: &Error) -> Option<String> {
    error.chain().find_map(|cause| {
        if let Some(e) = cause.downcast_ref::<io::Error>() {
            return Some(e.kind().to_string());
        }
        match cause.downcast_ref::<rusqlite::Error>()? {
            rusqlite::Error::SqliteFailure(e, _) => {
                Some(rusqlite::ffi::code_to_str(e.extended_code).to_owned())
            }
            _ => Some("SQLite".into()),
        }
    })
}

pub fn describe(error: &Error) -> Fault {
    error.downcast_ref().cloned().unwrap_or_else(|| Fault {
        code: "INTERNAL",
        message: match kind(error) {
            Some(kind) => format!("an unexpected error in the backup worker ({kind})"),
            None => "an unexpected error in the backup worker".into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_told_by_its_kind_and_the_first_explanation_stays() {
        let secret = io::Error::new(io::ErrorKind::PermissionDenied, "hunter2");
        let error = Err::<(), _>(secret)
            .explain("INNER", || "cannot read a".into())
            .explain("OUTER", || "cannot copy".into())
            .unwrap_err();
        let told = describe(&error);
        assert_eq!(told.code, "INNER");
        assert_eq!(told.message, "cannot read a (permission denied)");

        let unknown = describe(&anyhow::anyhow!("hunter2"));
        assert_eq!(unknown.code, "INTERNAL");
        assert!(!unknown.message.contains("hunter2"));
    }
}
