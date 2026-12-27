//! What went wrong, in the words of the format and for a person.

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;

use super::format::{Problem, ProblemCode};
use crate::config::Config;
use crate::functions::writes::{BASE_MOVED, HEAD_MOVED};
use crate::reads::gh;
use crate::reads::limit;

impl ProblemCode {
    fn name(self) -> &'static str {
        match self {
            Self::NotSignedIn => "not_signed_in",
            Self::Forbidden => "forbidden",
            Self::MissingScope => "missing_scope",
            Self::Saml => "saml",
            Self::NotFound => "not_found",
            Self::RateLimited => "rate_limited",
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::Unsupported => "unsupported",
            Self::Invalid => "invalid",
        }
    }

    /// It is over without anybody doing something about it.
    pub(super) fn passes(self) -> bool {
        matches!(self, Self::RateLimited | Self::Timeout | Self::Unavailable)
    }

    /// From the words of the other reads and of gh itself.
    fn of(code: &str) -> Self {
        match code {
            "not_signed_in"
            | "bad_token"
            | "token_not_found"
            | "token_forbidden"
            | "invalid_token_reference" => Self::NotSignedIn,
            "forbidden" => Self::Forbidden,
            "missing_scope" => Self::MissingScope,
            "saml" => Self::Saml,
            "not_found" => Self::NotFound,
            "rate_limited" => Self::RateLimited,
            "timeout" => Self::Timeout,
            "unsupported" => Self::Unsupported,
            code if code.starts_with("invalid") => Self::Invalid,
            _ => Self::Unavailable,
        }
    }
}

/// Where something was asked: what a problem names.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    /// The host as gh is told it: none for its own.
    pub host: Option<String>,
    /// The host as a person knows it.
    pub name: String,
    pub source: String,
    pub account: Option<String>,
}

/// What a page hears of a read that failed. That something moved it hears by
/// that name: it begins again with what is there now.
pub(crate) fn failed(cfg: &Config, asked: &Asked, error: Error, place: &str) -> Error {
    let moved = |code: &str| code == HEAD_MOVED || code == BASE_MOVED;
    if matches!(&error, Error::Remote { code, .. } if moved(code)) {
        return error;
    }
    Problem::of(cfg, asked, &error, Some(place)).into_error()
}

/// Nothing could be read. That is an answer too, with everything a problem says:
/// a call that fails has only a code and a sentence. It fails when the question
/// itself was wrong.
pub(crate) fn unless_wrong(problems: &[Problem]) -> Result<(), Error> {
    let wrong = |problem: &&Problem| problem.code == ProblemCode::Invalid;
    match problems.iter().find(wrong) {
        Some(problem) => Err(problem.clone().into_error()),
        None => Ok(()),
    }
}

/// What was asked for makes no sense. The words are for a person.
pub(crate) fn invalid(message: impl Into<String>) -> Error {
    gh::failure("invalid", message)
}

impl Problem {
    pub(crate) fn plain(code: ProblemCode, message: String) -> Self {
        Self {
            code,
            message,
            source: None,
            place: None,
            account: None,
            retry_at: None,
            sign_in_url: None,
        }
    }

    pub(crate) fn of(cfg: &Config, asked: &Asked, error: &Error, place: Option<&str>) -> Self {
        match error {
            Error::Remote { code, message, .. } => Self::said(cfg, asked, code, message, place),
            other => {
                tracing::warn!(error = %other, "a read of GitHub failed");
                Self::said(cfg, asked, "github_error", "", place)
            }
        }
    }

    /// `code` and `message` as the other reads have them.
    pub(crate) fn said(
        cfg: &Config,
        asked: &Asked,
        code: &str,
        message: &str,
        place: Option<&str>,
    ) -> Self {
        let kind = ProblemCode::of(code);
        let hold = limit::until(cfg, asked.host.as_deref());
        // Only the first line: a second one can carry an address.
        let first = message.lines().next().unwrap_or_default().trim();
        let who = asked.account.as_deref().unwrap_or("this login");
        let words = match (kind, hold) {
            (ProblemCode::NotSignedIn, _) => format!(
                "gh is not signed in to {}, or its token is no longer valid. Run `gh auth login`, or set `token` in the github configuration.",
                asked.name
            ),
            (ProblemCode::NotFound, _) => format!(
                "{} was not found, or {who} can't see it.",
                place.unwrap_or("It")
            ),
            (ProblemCode::RateLimited, Some(hold)) => hold.in_words(),
            (ProblemCode::RateLimited, None) => "GitHub allows no more for the moment.".into(),
            (ProblemCode::Timeout, _) => "GitHub took too long to answer.".into(),
            (ProblemCode::Unavailable, _) => {
                if !first.is_empty() {
                    tracing::warn!(code, "GitHub could not be read: {first}");
                }
                "GitHub could not be read just now.".into()
            }
            _ => first.to_string(),
        };
        let signs_in = matches!(
            kind,
            ProblemCode::NotSignedIn | ProblemCode::MissingScope | ProblemCode::Saml
        );
        Self {
            source: Some(asked.source.clone()),
            place: place.map(str::to_string),
            account: asked.account.clone(),
            retry_at: hold
                .filter(|_| kind == ProblemCode::RateLimited)
                .map(|hold| moment(hold.until)),
            sign_in_url: signs_in.then(|| format!("https://{}/settings/tokens", asked.name)),
            ..Self::plain(kind, words)
        }
    }

    pub(crate) fn into_error(self) -> Error {
        gh::failure(self.code.name(), self.message)
    }
}

pub(crate) fn moment(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}
