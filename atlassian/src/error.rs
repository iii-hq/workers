//! What can go wrong. Every text is fixed, apart from names out of the settings and Jira's own sentences, which come
//! shortened and without the person's email address ([`Failure::refused`]).
use std::fmt;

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

/// `text` without `email`, in whatever case, and without line breaks and characters nobody can see.
fn without(text: &str, email: &str) -> String {
    let visible: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !is_hidden(*c))
        .collect();
    // Lower case only where that keeps every byte's place.
    let (lower, email) = (visible.to_ascii_lowercase(), email.to_ascii_lowercase());
    if email.is_empty() {
        return visible;
    }
    let (mut clean, mut from) = (String::new(), 0);
    for (at, found) in lower.match_indices(&email) {
        clean.push_str(&visible[from..at]);
        clean.push_str("[email]");
        from = at + found.len();
    }
    clean + &visible[from..]
}

/// Zero width, direction marks, tag characters and the like: they show nothing and can carry a text.
pub fn is_hidden(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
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
        let long = Failure::refused(codes::REFUSED, &"ä".repeat(5_000), "");
        assert_eq!(
            long.message.chars().count(),
            "Jira says: ".len() + MOST_CHARS + 1
        );
    }
}
