//! What went wrong, in the words of the format and for a person.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;
use tokio::time::Instant;

use super::format::{Problem, ProblemCode};
use crate::config::Config;
use crate::functions::writes::{BASE_MOVED, HEAD_MOVED};
use crate::reads::gh;
use crate::reads::{budget, limit};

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

/// A host that is silent is said this often, however often it is asked.
const EVERY: Duration = Duration::from_secs(10 * 60);

/// Whether this was not said of this source a moment ago. There is a source for
/// each host that is configured, and few codes.
fn is_news(source: &str, code: &str) -> bool {
    static SAID: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
        LazyLock::new(Mutex::default);
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    said.retain(|_, at| at.elapsed() < EVERY);
    let about = (source.to_string(), code.to_string());
    let is_new = !said.contains_key(&about);
    said.entry(about).or_insert_with(Instant::now);
    is_new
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
        let hold = hold.map(|hold| (hold.until, hold.in_words())).or_else(|| {
            // Not for a refusal of GitHub's that has nothing to do with the looks.
            let looks = budget::used_up(cfg, asked.host.as_deref());
            let looks = looks.filter(|looks| looks.in_words() == message)?;
            Some((looks.until, looks.in_words()))
        });
        // Only the first line: a second one can carry an address.
        let first = message.lines().next().unwrap_or_default().trim();
        let who = asked.account.as_deref().unwrap_or("this login");
        let words = match (kind, &hold) {
            (ProblemCode::NotSignedIn, _) => format!(
                "gh is not signed in to {}, or its token is no longer valid. Run `gh auth login`, or set `token` in the github configuration.",
                asked.name
            ),
            (ProblemCode::NotFound, _) => format!(
                "{} was not found, or {who} can't see it.",
                place.unwrap_or("It")
            ),
            (ProblemCode::RateLimited, Some((_, words))) => words.clone(),
            (ProblemCode::RateLimited, None) => "GitHub allows no more for the moment.".into(),
            (ProblemCode::Timeout, _) => "GitHub took too long to answer.".into(),
            (ProblemCode::Unavailable, _) => {
                if !first.is_empty() && is_news(&asked.source, code) {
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
                .map(|(until, _)| moment(until)),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An outage in the night: the worker asks for each open item every minute.
    #[tokio::test(start_paused = true)]
    async fn an_outage_is_said_once_in_ten_minutes() {
        let mut said = 0;
        for _ in 0..60 {
            for _item in 0..20 {
                said += u32::from(is_news("github:night.test", "offline"));
            }
            tokio::time::advance(Duration::from_secs(60)).await;
        }
        assert_eq!(said, 6);
        assert!(is_news("github:other.test", "offline"));
    }
}
