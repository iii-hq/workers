//! The shapes a secret has in text: the keys of known providers, private keys,
//! passwords in an address, and a credential assigned to its name. `memory`
//! hides them in what it keeps, and `iii-cloud` refuses to send them to
//! GitHub, so the two know the same ones.
//!
//! A denylist of shapes, never complete: a secret in an unknown format passes.
//! Secrets only, no PII.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// One shape of a secret.
pub struct Shape {
    pub label: &'static str,
    pattern: Regex,
    /// Capture group that holds the secret (0 = the whole match), so a URL keeps
    /// its scheme and host and an assignment keeps its key.
    group: usize,
    /// The match must not touch an ASCII word character on either side
    /// (Rust's regex has no lookaround; `\b` also fails beside CJK text).
    token: bool,
    /// Extra test on the secret, against ordinary prose.
    accept: fn(&str) -> bool,
}

fn any(_: &str) -> bool {
    true
}

/// Values that NAME a secret instead of holding one: an env or config
/// reference (`$VAR`, `<your-key>`, `OPENAI_API_KEY`, `config.api_key`,
/// `process.env.X`), a code path or type (`Token::String`, `Option<String>`,
/// `Token::new()`), or a location (a path; `secret://NAME`, `env://NAME`, a
/// URL — a credentialed URL is url_credentials' job). Where a secret lives
/// is a fact worth keeping.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(?:",
        r"\$[A-Za-z_][A-Za-z0-9_]*",       // $VAR
        r"|<[^>]*>",                       // <your-key>
        r"|[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+", // OPENAI_API_KEY
        r"|[A-Za-z_][A-Za-z0-9_]*(?:(?:\.|::)[A-Za-z_][A-Za-z0-9_]*)+(?:\(\))?", // a.b, A::b()
        r"|[A-Za-z_][A-Za-z0-9_:]*<[^>]*>", // Option<String>
        r"|[A-Za-z_][A-Za-z0-9_:]*\(\)",   // new()
        r"|~?\.{0,2}/[^+=]*",              // /path, ~/x, ./x
        r"|[A-Za-z][A-Za-z0-9+.\-]*://.*", // scheme://...
        r")$",
    ))
    .expect("reference pattern compiles")
});

/// An assigned value that looks like a credential rather than a word, a
/// number, or a reference: not a [`REFERENCE`], not all digits
/// (`max_token=128000`), and a digit or a symbol in it. `_ - . /` are not
/// symbols (identifiers, kebab names, paths); a letters-only passphrase
/// passes, the price of keeping type and resource names.
fn credential_like(value: &str) -> bool {
    // A leading `:` means the key was a `token::`/`secret::` code path, not
    // an assignment.
    !value.starts_with(':')
        && !REFERENCE.is_match(value)
        && !value.bytes().all(|b| b.is_ascii_digit())
        && value
            .bytes()
            .any(|b| b.is_ascii_digit() || b"!@#%^*+=~$&<>?".contains(&b))
}

/// A bearer token carries a digit; "Bearer authentication-middleware" does
/// not.
fn has_digit(value: &str) -> bool {
    value.bytes().any(|b| b.is_ascii_digit())
}

fn rule(
    label: &'static str,
    pattern: &str,
    group: usize,
    token: bool,
    accept: fn(&str) -> bool,
) -> Shape {
    Shape {
        label,
        pattern: Regex::new(pattern).expect("built-in patterns compile"),
        group,
        token,
        accept,
    }
}

/// Prefix-anchored provider key: taken whole, word-bounded.
fn key(label: &'static str, pattern: &str) -> Shape {
    rule(label, pattern, 0, true, any)
}

/// The keys of a `key=value` credential. `(?:\b|_)`: `\b` never matches
/// after `_` (`DB_PASSWORD=`), and `password` needs no left edge at all
/// (`PGPASSWORD=`). ASCII `\b`: Unicode sees no edge between CJK and ASCII.
const CREDENTIAL_KEYS: &str = r#"(?:(?:(?-u:\b)|_)(?:api[_-]?key|access[_-]?key|secret[_-]?key|client[_-]?secret|private[_-]?key|auth[_-]?token|access[_-]?token|refresh[_-]?token|token|secret)|password|passwd)(?-u:\b)"#;

/// Order matters: structural shapes first, so a PEM block or a credentialed
/// URL is taken whole before a key rule nibbles at it; specific prefixes
/// before the generic `sk-`.
pub static SHAPES: LazyLock<Vec<Shape>> = LazyLock::new(|| {
    vec![
        rule(
            "private_key",
            r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY( BLOCK)?-----.*?-----END [A-Z ]*PRIVATE KEY( BLOCK)?-----",
            0,
            false,
            any,
        ),
        // A truncated block (the 2000-char cap, a partial paste) has no END:
        // the header and the base64 body that follows it (after optional
        // `Proc-Type:`-style lines). A bare mention of the header is prose.
        rule(
            "private_key",
            r"-----BEGIN [A-Z ]*PRIVATE KEY( BLOCK)?-----\s*(?:[A-Za-z-]+:[^\n]*\n\s*)*[A-Za-z0-9+/=]{40}[A-Za-z0-9+/=\s]*",
            0,
            false,
            any,
        ),
        // The password runs to the LAST `@` before the path, query, or
        // fragment: an unescaped `@` in it (`u:p@ss@host`) must not leave
        // the rest visible.
        rule(
            "url_credentials",
            r"(?i)(?-u:\b)[a-z][a-z0-9+.\-]*://([^:/@\s]*:[^\s/?#]+)@",
            1,
            false,
            any,
        ),
        rule(
            "bearer_token",
            r"(?i)(?-u:\b)bearer\s+([A-Za-z0-9\-._~+/]{20,}=*)",
            1,
            false,
            has_digit,
        ),
        key(
            "jwt",
            r"eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
        ),
        rule(
            "aws_secret_key",
            r#"(?i)aws.{0,20}?(?:secret|private)?[\s_-]?access[\s_-]?key[\s_-]?[:=][\s"']*([A-Za-z0-9/+=]{40})"#,
            1,
            false,
            any,
        ),
        key("anthropic_key", r"sk-ant-[A-Za-z0-9_-]{20,}"),
        key(
            "openai_key",
            r"sk-(?:proj|svcacct|admin)-[A-Za-z0-9_-]{20,}",
        ),
        // The generic form has no hyphens: kebab words never match.
        key("openai_key", r"sk-[A-Za-z0-9]{32,}"),
        key("google_api_key", r"AIza[0-9A-Za-z_-]{35}"),
        key("google_oauth_token", r"ya29\.[0-9A-Za-z_-]{20,}"),
        key("google_client_secret", r"GOCSPX-[A-Za-z0-9_-]{20,}"),
        key("xai_key", r"xai-[A-Za-z0-9]{40,}"),
        key("groq_key", r"gsk_[A-Za-z0-9]{20,}"),
        key("huggingface_token", r"hf_[A-Za-z0-9]{30,}"),
        key("replicate_token", r"r8_[A-Za-z0-9]{30,}"),
        key("perplexity_key", r"pplx-[A-Za-z0-9]{40,}"),
        key("databricks_token", r"dapi[A-Za-z0-9]{32}"),
        key("aws_access_key", r"(?:AKIA|ASIA)[0-9A-Z]{16}"),
        key("digitalocean_token", r"dop_v1_[a-f0-9]{64}"),
        key("github_token", r"github_pat_[A-Za-z0-9_]{60,}"),
        key("github_token", r"gh[pousr]_[A-Za-z0-9]{36}"),
        key("gitlab_token", r"glpat-[A-Za-z0-9_-]{20,}"),
        key("npm_token", r"npm_[A-Za-z0-9]{30,}"),
        key("pypi_token", r"pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{20,}"),
        key("stripe_key", r"[sr]k_(?:live|test)_[A-Za-z0-9]{20,}"),
        key("stripe_webhook_secret", r"whsec_[A-Za-z0-9]{24,}"),
        key("square_token", r"sq0[a-z]{3}-[A-Za-z0-9_-]{22,}"),
        key("slack_token", r"xox[abprs]-[0-9A-Za-z-]{10,}"),
        key("slack_token", r"xapp-[0-9]-[0-9A-Za-z-]{20,}"),
        rule(
            "slack_webhook",
            r"https://hooks\.slack\.com/services/T[A-Za-z0-9_]{8,}/B[A-Za-z0-9_]{8,}/[A-Za-z0-9_]{20,}",
            0,
            false,
            any,
        ),
        key("sendgrid_key", r"SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}"),
        key(
            "discord_token",
            r"[MNO][A-Za-z0-9_-]{23,25}\.[A-Za-z0-9_-]{6}\.[A-Za-z0-9_-]{27,38}",
        ),
        key("telegram_token", r"[0-9]{8,10}:[A-Za-z0-9_-]{35}"),
        // In its API-URL form `/bot<id>:<token>` the `bot` prefix touches it.
        rule(
            "telegram_token",
            r"/bot([0-9]{8,10}:[A-Za-z0-9_-]{35})",
            1,
            false,
            any,
        ),
        key("shopify_token", r"shpat_[a-fA-F0-9]{32}"),
        key("iii_cloud_key", r"iii_[0-9a-f]{16}_[0-9a-f]{64}"),
        // `api_key: …`, `password=…`, `"token": "…"`: the key stays, the
        // value goes — when the value looks like a credential. A quoted
        // value is taken whole first (`password="hunter2 123secret"` would
        // otherwise leave the words after the space).
        rule(
            "credential",
            &format!(r#"(?i){CREDENTIAL_KEYS}"?\s*[:=]\s*"([^"\n]{{6,}})""#),
            1,
            false,
            credential_like,
        ),
        rule(
            "credential",
            &format!(r#"(?i){CREDENTIAL_KEYS}'?\s*[:=]\s*'([^'\n]{{6,}})'"#),
            1,
            false,
            credential_like,
        ),
        // Unquoted: the value may hold `$ & < >` (common in passwords);
        // `[ ] { } \`` end it, so `${VAR}` and a placeholder never match,
        // and a trailing `.` stays with the sentence. References are
        // `credential_like`'s.
        rule(
            "credential",
            &format!(
                r#"(?i){CREDENTIAL_KEYS}"?\s*[:=]\s*["']?([^\s,;"'\[\]{{}}`]{{5,}}[^\s,;"'\[\]{{}}`.])"#
            ),
            1,
            false,
            credential_like,
        ),
        // Prose: "my password is hunter2!".
        rule(
            "credential",
            r#"(?i)(?-u:\b)(?:password|passcode|passphrase)\s+(?:is|was)\s+["']?([^\s,;"'\[\]{}`]{5,}[^\s,;"'\[\]{}`.])"#,
            1,
            false,
            credential_like,
        ),
    ]
});

impl Shape {
    /// Where `text` holds a secret of this shape, in order.
    pub fn find(&self, text: &str) -> Vec<Range<usize>> {
        let mut spans = Vec::new();
        for caps in self.pattern.captures_iter(text) {
            let (Some(whole), Some(secret)) = (caps.get(0), caps.get(self.group)) else {
                continue;
            };
            let touches = is_word(text[..whole.start()].chars().next_back())
                || is_word(text[whole.end()..].chars().next());
            if (self.token && touches) || !(self.accept)(secret.as_str()) {
                continue;
            }
            spans.push(secret.range());
        }
        spans
    }
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(&'static str, &str)> {
        let of = |shape: &'static Shape| {
            let spans = shape.find(text).into_iter();
            spans.map(|span| (shape.label, &text[span]))
        };
        SHAPES.iter().flat_map(of).collect()
    }

    #[test]
    fn a_secret_is_found_where_it_is_and_the_text_around_it_is_not() {
        let key = format!("ghp_{}", "a1B2c3D4e5".repeat(4).get(..36).unwrap());
        assert_eq!(
            found(&format!("use {key}, please")),
            [("github_token", &*key)]
        );
        assert_eq!(found(&format!("X{key}")), []);
        let address = format!("{}://app:S3cr3tPass@db:5432/app", "postgres");
        assert_eq!(found(&address), [("url_credentials", "app:S3cr3tPass")]);
        assert_eq!(
            found("api_key: Zx81!kLm0Pq"),
            [("credential", "Zx81!kLm0Pq")]
        );
        assert_eq!(found("api_key: process.env.API_KEY"), []);
    }
}
