//! What can go wrong. Every text is fixed, apart from names out of the settings and Jira's own sentences, which come
//! shortened and without the person's email address ([`Failure::refused`]).
use std::fmt;

use crate::text::{clean, plain};

/// The codes a caller sees.
pub mod codes {
    pub const INVALID_REQUEST: &str = "INVALID_REQUEST";
    pub const SETTINGS_INVALID: &str = "SETTINGS_INVALID";
    /// The settings have no site at all, or none of this name.
    pub const UNKNOWN_SITE: &str = "UNKNOWN_SITE";
    /// There are several, and the call names none.
    pub const SITE_NEEDED: &str = "SITE_NEEDED";
    pub const TOKEN_MISSING: &str = "TOKEN_MISSING";
    pub const TOKEN_REFUSED: &str = "TOKEN_REFUSED";
    pub const SCOPE_MISSING: &str = "SCOPE_MISSING";
    pub const ACCOUNT_LOCKED: &str = "ACCOUNT_LOCKED";
    pub const SECRETS_UNAVAILABLE: &str = "SECRETS_UNAVAILABLE";
    pub const RATE_LIMITED: &str = "RATE_LIMITED";
    pub const UNREACHABLE: &str = "ATLASSIAN_UNREACHABLE";
    pub const UNREADABLE: &str = "UNREADABLE_ANSWER";
    pub const NOT_FOUND: &str = "NOT_FOUND";
    /// The old text holds something the new one will not have, and the call doesn't say so.
    pub const WOULD_LOSE: &str = "WOULD_LOSE";
    /// A change was sent, and what became of it isn't known.
    pub const OUTCOME_UNKNOWN: &str = "OUTCOME_UNKNOWN";
    pub const REFUSED: &str = "JIRA_REFUSED";
}

/// The longest text of Jira's own that is passed on.
const MOST_CHARS: usize = 600;

#[derive(Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

pub type Res<T> = Result<T, Failure>;

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn token_refused() -> Self {
        Self::new(
            codes::TOKEN_REFUSED,
            "Atlassian doesn't take this site's API token: it has ended, was revoked, or belongs to another email address. Make a new one at https://id.atlassian.com/manage-profile/security/api-tokens and store it with secrets. The old one isn't tried again",
        )
    }

    pub fn locked() -> Self {
        Self::new(
            codes::ACCOUNT_LOCKED,
            "Jira wants a CAPTCHA after several failed sign-ins: the person signs in to Jira once in a browser. The API token isn't tried again for up to half an hour",
        )
    }

    pub fn scope_missing() -> Self {
        Self::new(
            codes::SCOPE_MISSING,
            "this site's API token doesn't have the scope for this: make one with the scopes the README lists",
        )
    }

    pub fn unreachable() -> Self {
        Self::new(codes::UNREACHABLE, "Atlassian didn't answer")
    }

    pub fn outcome_unknown() -> Self {
        Self::new(
            codes::OUTCOME_UNKNOWN,
            "Atlassian's answer to this change got lost, so it may have been made: look in Jira before trying again",
        )
    }

    pub fn unreadable(why: &str) -> Self {
        Self::new(codes::UNREADABLE, why)
    }

    pub fn rate_limited(seconds: Option<u64>) -> Self {
        let when = match seconds {
            Some(seconds) => format!("in {seconds} seconds"),
            None => "later".to_owned(),
        };
        Self::new(
            codes::RATE_LIMITED,
            format!("Atlassian had too many requests from this account: try again {when}"),
        )
    }

    /// Jira's own words for a no.
    pub fn refused(code: &'static str, said: &str, email: &str) -> Self {
        let text = without(said, email);
        let mut short: String = text.chars().take(MOST_CHARS).collect();
        if short.len() < text.len() {
            short.push('…');
        }
        Self::new(code, format!("Jira says: {short}"))
    }
}

/// `text` without `email`, in whatever case, and as plain as a name.
fn without(text: &str, email: &str) -> String {
    let visible = clean(text);
    if email.is_empty() {
        return plain(&visible);
    }
    // Lower case only where that keeps every byte's place.
    let (lower, email) = (visible.to_ascii_lowercase(), email.to_ascii_lowercase());
    let (mut without, mut from) = (String::new(), 0);
    for (at, found) in lower.match_indices(&email) {
        without.push_str(&visible[from..at]);
        without.push_str("[email]");
        from = at + found.len();
    }
    // Last, since what took the address's place begins with a bracket.
    plain(&(without + &visible[from..]))
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Failure {}

impl From<Failure> for iii_sdk::errors::Error {
    /// `Remote` keeps the code on the wire.
    fn from(failure: Failure) -> Self {
        iii_sdk::errors::Error::Remote {
            code: failure.code.to_owned(),
            message: failure.message,
            stacktrace: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a17d_jiras_words_come_short_and_without_the_email_address() {
        let said = "The user Ana@Example.com\nmay not do this.\u{200B}\u{E0041} ÄÖ ana@example.com";
        let failure = Failure::refused(codes::REFUSED, said, "ana@example.com");
        assert_eq!(
            failure.message,
            "Jira says: The user [email] may not do this. ÄÖ [email]"
        );
        let picture = Failure::refused(
            codes::REFUSED,
            "!ana@example.com(u) !\u{200B}[x](u)",
            "ana@example.com",
        );
        assert_eq!(picture.message, "Jira says: ! [email](u) ! [x](u)");
        let long = Failure::refused(codes::REFUSED, &"ä".repeat(5_000), "");
        assert_eq!(
            long.message.chars().count(),
            "Jira says: ".len() + MOST_CHARS + 1
        );
    }
}
