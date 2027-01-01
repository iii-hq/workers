//! The words of a notification. An agent may have written them, after reading
//! a page or a mail that somebody else wrote, and they reach the person outside
//! of the chat. So they are short, one line, without what cannot be seen, and
//! without what looks like a key.

use std::sync::LazyLock;

use regex::Regex;

pub const MAX_TITLE: usize = 80;
pub const MAX_TEXT: usize = 240;
/// What stands where a key was.
const HIDDEN: &str = "(hidden)";

/// Characters that are read at all: what is longer is cut anyway.
const MOST_READ: usize = 4_000;

/// `text` on one line, without what cannot be seen, and of up to `most`
/// characters: what is longer ends in "…".
pub fn line(text: &str, most: usize) -> String {
    let seen = seen(text);
    let words: Vec<_> = seen
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let line = words.join(" ");
    if line.chars().count() <= most {
        return line;
    }
    let start: String = line.chars().take(most.saturating_sub(1)).collect();
    format!("{}…", start.trim_end())
}

/// [`line`] for a notification: keys are taken out first, so that none is cut
/// in half and passes for something else.
pub fn told(text: &str, most: usize) -> String {
    // Without what cannot be seen, or a key with such a letter in it stays.
    line(&hide(&line(text, usize::MAX)), most)
}

/// What Unicode says shows nothing: what is to be ignored, formats and marks of
/// direction, and what has a meaning only for some programs.
static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{Default_Ignorable_Code_Point}\p{Cf}\p{Co}]").expect("a set of characters")
});

fn shows_nothing(letter: char) -> bool {
    !letter.is_ascii() && UNSEEN.is_match(letter.encode_utf8(&mut [0; 4]))
}

/// `text` without the characters that show nothing. The ones that join the
/// letters of some scripts, and the parts of an emoji, stay where they do.
fn seen(text: &str) -> String {
    let mut seen = String::new();
    let mut letters = text.chars().take(MOST_READ).peekable();
    while let Some(letter) = letters.next() {
        let before = seen.chars().next_back();
        let joins = |c: char| !c.is_ascii() && !c.is_whitespace();
        let stays = match letter {
            '\u{200C}' | '\u{200D}' => {
                before.is_some_and(joins)
                    && letters
                        .peek()
                        .is_some_and(|c| joins(*c) && !shows_nothing(*c))
            }
            // Which shape an emoji takes. After a digit only of a keycap.
            '\u{FE0E}' | '\u{FE0F}' => {
                let keycap = letters.peek() == Some(&'\u{20E3}');
                before.is_some_and(|c| keycap || joins(c) && !shows_nothing(c))
            }
            _ => !shows_nothing(letter),
        };
        if stays {
            seen.push(letter);
        }
    }
    seen
}

/// What keys look like: the ones with a known beginning, a password in an
/// address, `key=value`, and long runs of mixed letters and digits. It cannot
/// know every one; that a locked screen and a way show no words of their own
/// accord is what holds.
static KEYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"-----BEGIN [A-Z ]*PRIVATE KEY.*",
        r"(?i)[a-z][a-z0-9+.\-]*://[^/@\s]*:[^@\s]+@\S*",
        r"\b(?:sk|pk|rk)[-_][A-Za-z0-9_\-]{16,}",
        r"\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bglpat-[A-Za-z0-9_\-]{16,}|\bxox[abeoprs]-[A-Za-z0-9\-]{10,}",
        r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b|\bAIza[A-Za-z0-9_\-]{30,}",
        r"\beyJ[A-Za-z0-9_\-]{8,}\.[A-Za-z0-9_\-]{8,}(?:\.[A-Za-z0-9_\-]*)?",
        r"(?i)\bbearer\s+[A-Za-z0-9._~+/=\-]{12,}",
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("a pattern of this file"))
    .collect()
});
/// `key=value`, also as JSON has it.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"(?i)(?:api[_-]?key|access[_-]?key|secret|token|passwor[dt]|passwd|passcode)"#,
        r#"["']?\s*[=:]\s*(\S+)"#,
    ))
    .expect("a pattern of this file")
});

/// Whether a value holds a key and does not only speak of one: "password: reset
/// link sent" is none, and neither is a number of tokens.
fn is_a_value(named: &str, value: &str) -> bool {
    let digit = value.bytes().any(|b| b.is_ascii_digit());
    let sign = value.bytes().any(|b| b"!@#%^*+=~$&<>?".contains(&b));
    let number = value
        .trim_matches(['"', '\'', ',', '.', '}'])
        .bytes()
        .all(|b| b.is_ascii_digit());
    (digit || sign) && !(number && named.to_ascii_lowercase().starts_with("token"))
}

/// Whether there is a key in an address.
pub fn holds_a_key(link: &str) -> bool {
    NAMED.is_match(link) || KEYS.iter().any(|key| key.is_match(link))
}

/// Letters in a run that can be a key.
const LONG_RUN: usize = 32;

fn hide(text: &str) -> String {
    let mut text = text.to_string();
    for key in KEYS.iter() {
        text = key.replace_all(&text, HIDDEN).into_owned();
    }
    let named = NAMED.replace_all(&text, |found: &regex::Captures| {
        match is_a_value(&found[0], &found[1]) {
            true => HIDDEN.to_string(),
            false => found[0].to_string(),
        }
    });
    text = named.into_owned();
    let words = text.split(' ').map(|word| match is_a_long_run(word) {
        true => HIDDEN,
        false => word,
    });
    words.collect::<Vec<_>>().join(" ")
}

/// A long word of letters and digits that are mixed: a key without a known
/// beginning, or a hash, which nobody reads in a notification either. A path or
/// an address is none.
fn is_a_long_run(word: &str) -> bool {
    let letters = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '=');
    word.split(|c| !letters(c)).any(|run| {
        run.len() >= LONG_RUN
            && run.bytes().filter(u8::is_ascii_digit).count() >= 4
            && run.bytes().any(|b| b.is_ascii_alphabetic())
            && run.split(['-', '_']).any(|part| part.len() >= 20)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_one_line_and_says_when_it_was_cut() {
        assert_eq!(told(" The build\n\tfailed ", 80), "The build failed");
        assert_eq!(told("abcdef", 4), "abc…");
        assert_eq!(told("", 80), "");
    }

    #[test]
    fn what_cannot_be_seen_is_not_there() {
        assert_eq!(told("a\u{202E}b\u{200B}c\u{E0041}", 80), "abc");
        // A family is four people and the joiners between them.
        let family = "👨\u{200D}👩\u{200D}👧";
        assert_eq!(told(family, 80), family);
        assert_eq!(told("❤\u{FE0F}", 80), "❤\u{FE0F}");
        // Between plain letters a joiner only hides something.
        assert_eq!(told("pay\u{200D}pal", 80), "paypal");
    }

    #[test]
    fn a_key_is_hidden_and_the_rest_stays() {
        for key in [
            concat!("sk", "-proj-abcdefghijklmnop0123"),
            concat!("gh", "p_abcdefghijklmnopqrstuvwxyz0123456789"),
            concat!("xo", "xb-1234567890-abcdefghij"),
            "AKIAIOSFODNN7EXAMPLE",
            "password: hunter2",
            "API_KEY=abc123",
            "{\"password\":\"hunter2\"}",
            "Bearer abcdefghijkl0123456789",
            "postgres://me:geheim@db.example/x",
            "0123456789abcdef0123456789abcdef01234567",
            "eyJhbGciOiJIUzI1.eyJzdWIiOiIxMjM0.c2lnbmF0dXJl",
        ] {
            let told = told(&format!("Deployed with {key} today"), 240);
            assert!(
                told.contains("(hidden)") && told.ends_with("today"),
                "{key}: {told}"
            );
            for part in ["hunter2", "abc123", "geheim", "0123", "1234", "EXAMPLE"] {
                assert!(!told.contains(part), "{key}: {told}");
            }
        }
    }

    #[test]
    fn a_key_with_a_letter_nobody_sees_is_hidden_too() {
        for unseen in ['\u{200B}', '\u{FE0F}', '\u{200D}', '\u{E0101}'] {
            let key = format!("gh{unseen}p_abcdefghijklmnopqrstuvwxyz01{unseen}23456789");
            assert_eq!(told(&key, 80), "(hidden)", "{unseen:?}");
        }
    }

    #[test]
    fn a_key_that_would_be_cut_is_hidden_first() {
        let text = format!(
            "{} ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "a".repeat(70)
        );
        assert!(!told(&text, 80).contains("ghp_"));
    }

    #[test]
    fn a_key_in_an_address_is_found_and_a_commit_is_none() {
        let token = concat!(
            "https://ci.example/run?token=gh",
            "p_abcdefghijklmnopqrstuvwxyz0123456789"
        );
        assert!(holds_a_key(token));
        assert!(holds_a_key("https://ci.example/run?api_key=abc"));
        let commit =
            "https://github.com/iii-hq/workers/commit/639efd37d0a1b2c3d4e5f60718293a4b5c6d7e8f";
        assert!(!holds_a_key(commit));
    }

    #[test]
    fn ordinary_words_stay() {
        for text in [
            "Pull request 3193 is merged",
            "The token limit is reached",
            "Access token: expired",
            "Forgot password: reset link sent",
            "Tokens: 128000 of 200000",
            "Press 1\u{FE0F}\u{20E3} to go on",
            "crates/device-contract/src/a_long_file_name_with_many_words_1234.rs is done",
            "feature-branch-for-the-2026-release-of-the-app is green",
            "Order 4711 from Zürich: 3 × 20 francs",
        ] {
            assert_eq!(told(text, 240), text);
        }
    }
}
