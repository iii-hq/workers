//! Message normalization — the step that turns a thousand occurrences into
//! one group.
//!
//! The rules run in a fixed order and the order is load-bearing: masking
//! numbers before hex would eat the first digits of every hash and leave
//! `<n>bc1d…` behind. Identity numbers are protected before anything else
//! runs, because `HTTP 429` and `HTTP 500` are different failures and must
//! never collapse into one group — that protection has to survive the hex
//! rule too, not just the number rule.
//!
//! Changing these rules changes the fingerprint of every existing group, so
//! the fixtures under `tests/fixtures/normalize/` are versioned and
//! [`NORMALIZER_VERSION`] moves with them.

use std::sync::OnceLock;

use regex::{Captures, Regex};

/// Bump with any rule change, and add a matching fixture file. Groups
/// created under an older version keep their raw `message_sample`, which is
/// what a fingerprint migration replays.
pub const NORMALIZER_VERSION: u32 = 2;

/// Upper bound on a normalized message, in characters.
const MAX_CHARS: usize = 200;

/// Placeholder alphabet: deliberately outside `[0-9a-f]` so a protected span
/// cannot be re-matched by the hex rule, and outside quotes and slashes so
/// the string and path rules skip it too.
const ALPHABET: &[u8] = b"ghijklmnopqrstuvwxyz";
const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

pub struct Normalizer {
    /// Identity markers followed by a number, e.g. `HTTP 429`, `code=17`.
    identity: Option<Regex>,
}

impl Normalizer {
    /// Build from the configured identity markers. Invalid or empty markers
    /// are skipped rather than failing: a bad marker must not stop grouping.
    pub fn new(identity_numbers: &[String]) -> Self {
        let markers: Vec<String> = identity_numbers
            .iter()
            .map(|marker| marker.trim())
            .filter(|marker| !marker.is_empty())
            .map(regex::escape)
            .collect();
        let identity = (!markers.is_empty())
            .then(|| {
                Regex::new(&format!(
                    r"(?i)\b(?:{})\b[\s:=#-]*\d+(?:\.\d+)?",
                    markers.join("|")
                ))
                .ok()
            })
            .flatten();
        Self { identity }
    }

    /// The grouping form of a message.
    pub fn normalize(&self, message: &str) -> String {
        let (protected, spans) = self.protect_identity(message);

        let masked = mask_ids(uuid_re(), &protected, "<id>");
        let masked = mask_ids(ulid_re(), &masked, "<id>");
        let masked = mask_ids(hex_re(), &masked, "<hex>");
        let masked = path_re().replace_all(&masked, "<path>");
        let masked = quoted_re().replace_all(&masked, "<str>");
        let masked = number_re().replace_all(&masked, "<n>");

        let restored = restore(&masked, &spans);
        truncate_chars(&collapse_whitespace(&restored), MAX_CHARS)
    }

    /// Replace `HTTP 429` and friends with placeholders so no later rule can
    /// touch the number inside them.
    fn protect_identity<'a>(&self, message: &'a str) -> (std::borrow::Cow<'a, str>, Vec<String>) {
        let Some(identity) = &self.identity else {
            return (std::borrow::Cow::Borrowed(message), Vec::new());
        };
        let mut spans = Vec::new();
        let replaced = identity.replace_all(message, |caps: &Captures| {
            let placeholder = placeholder(spans.len());
            spans.push(caps[0].to_string());
            placeholder
        });
        (replaced, spans)
    }
}

/// `<exception_type>: <message>`, or the function id when there is no type.
/// Truncated to 120 characters, which is what a list row can show.
pub fn title(exception_type: Option<&str>, function_id: Option<&str>, normalized: &str) -> String {
    let prefix = exception_type
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or_else(|| function_id.map(str::trim).filter(|value| !value.is_empty()));
    let title = match prefix {
        Some(prefix) if normalized.is_empty() => prefix.to_string(),
        Some(prefix) => format!("{prefix}: {normalized}"),
        None => normalized.to_string(),
    };
    truncate_chars(&title, TITLE_CHARS)
}

const TITLE_CHARS: usize = 120;

/// A title for a person. `<n>` and the like, which stand where the errors of a
/// group differ, and what was taken out for being a secret become an ellipsis;
/// a type that is only `Error` goes. The iii app has the same rule
/// (`titleText`), so a conversation is called what its page is.
pub fn readable(title: &str) -> String {
    // One as long as that was cut, in the middle of a word or of a mark.
    let whole = shorten(title, TITLE_CHARS - 1);
    let whole = torn_re().replace(&whole, "…");
    let said = whole.strip_prefix("Error: ").unwrap_or(&whole);
    let said = without_preamble(said);
    let said = mark_re().replace_all(&said, "…");
    ellipses_re().replace_all(&said, "…").trim().to_string()
}

/// A moment that a message begins with, or an address, an id, a date or an
/// hour set before it, says nothing masked: `<n>-<n>-<n>T<n>:<n>:<n>Z no route`,
/// `[<id>] no route`. A number does, and so does any of them in the sentence:
/// `<n> seconds without an answer`, `<n>-<n>-<n> is not a valid date`.
fn without_preamble(title: &str) -> String {
    match preamble_re().captures(title) {
        Some(at) if at[0].len() < title.len() => format!("{}{}", &at[1], &title[at[0].len()..]),
        _ => title.to_string(),
    }
}

/// The longest that a cut leaves out to end at a word. More than that is a
/// language that puts no spaces between them, or one long name.
const WORD_CHARS: usize = 24;

/// Cut with an ellipsis when it is longer than `max` characters, at a word
/// where there is one.
pub fn shorten(text: &str, max: usize) -> String {
    let Some((end, _)) = text.char_indices().nth(max) else {
        return text.to_string();
    };
    let head = &text[..end];
    let head = match head.rfind(char::is_whitespace) {
        Some(space)
            if !text[end..].starts_with(char::is_whitespace)
                && head[space..].chars().count() <= WORD_CHARS + 1 =>
        {
            &head[..space]
        }
        _ => head,
    };
    let said = head.trim_end_matches(|c: char| c.is_whitespace() || ",:;.…".contains(c));
    format!("{said}…")
}

fn placeholder(index: usize) -> String {
    let mut encoded = String::new();
    let mut value = index;
    loop {
        encoded.push(ALPHABET[value % ALPHABET.len()] as char);
        value /= ALPHABET.len();
        if value == 0 {
            break;
        }
    }
    format!("{OPEN}{encoded}{CLOSE}")
}

fn restore(message: &str, spans: &[String]) -> String {
    if spans.is_empty() {
        return message.to_string();
    }
    let mut restored = message.to_string();
    for (index, original) in spans.iter().enumerate() {
        restored = restored.replace(&placeholder(index), original);
    }
    restored
}

fn collapse_whitespace(message: &str) -> String {
    message.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(value: &str, max: usize) -> String {
    match value.char_indices().nth(max) {
        Some((offset, _)) => value[..offset].to_string(),
        None => value.to_string(),
    }
}

/// What may sit right before an identifier: a word boundary, or the `_` of
/// a prefixed id (`s_<hex>`, `inv_<hex>`). `_` is a word character, so `\b`
/// alone never fires there and every session would be a group of its own.
/// Captured so the replacement can keep it.
const ID_START: &str = r"(\b|_)";

/// What may sit right after an identifier: the same, so `s_<hex>_retry`
/// groups with `s_<hex>`. Captured and kept, like [`ID_START`].
const ID_END: &str = r"(\b|_)";

/// Mask every identifier `re` finds, keeping the delimiters around it.
/// Between two ids (`s_<a>_<b>`) one `_` both ends the first and starts the
/// second; a match consumes it, so the second id only masks on a second pass.
fn mask_ids(re: &Regex, message: &str, placeholder: &str) -> String {
    let replacement = format!("${{1}}{placeholder}${{2}}");
    let once = re.replace_all(message, replacement.as_str());
    re.replace_all(&once, replacement.as_str()).into_owned()
}

fn uuid_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"(?i){ID_START}[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}{ID_END}"
        ))
        .expect("uuid pattern compiles")
    })
}

fn ulid_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Crockford base32, 26 characters, no I/L/O/U.
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"{ID_START}[0-7][0-9ABCDEFGHJKMNPQRSTVWXYZ]{{25}}{ID_END}"
        ))
        .expect("ulid pattern compiles")
    })
}

fn hex_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(r"(?i){ID_START}[0-9a-f]{{8,}}{ID_END}")).expect("hex pattern compiles")
    })
}

fn path_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:[A-Za-z]:\\[^\s\x01\x02]*|/[^\s\x01\x02:]*(?:/[^\s\x01\x02:]*)+)")
            .expect("path pattern compiles")
    })
}

fn quoted_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"'[^']*'|"[^"]*""#).expect("quoted pattern compiles"))
}

fn mark_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"<(?:n|id|hex|path|str)>|\[redacted:[^\]\s]*\]").expect("mark pattern compiles")
    })
}

/// A mark that a cut left without its end.
fn torn_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:<[a-z]*|\[[a-z_:]*)…$").expect("torn pattern compiles"))
}

/// The exception's type, then moments (a date with its time), and addresses,
/// ids, dates and hours that a sign sets apart from what follows.
fn preamble_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let time = r"(?:<n>-<n>-<n>[T ]<n>:<n>(?::<n>)?Z?)";
        let place = r"(?:<id>|<hex>|<n>\.<n>:<n>|<n>-<n>-<n>|<n>:<n>:<n>Z?)";
        Regex::new(&format!(
            r"^((?:[^\s:<\[(][^\s:]*(?:::[^\s:]+)*: )?)(?:[\[(]?{time}[\])]?[\s:;,|-]+|[\[(]{place}[\])][\s:;,|-]+|{place}\s*[:;,|-]\s+)+"
        ))
        .expect("preamble pattern compiles")
    })
}

fn ellipses_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"…(?:[\s.,:;/-]*…)+").expect("ellipses pattern compiles"))
}

fn number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\d+(?:\.\d+)?").expect("number pattern compiles"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FingerprintConfigV1;

    fn normalizer() -> Normalizer {
        Normalizer::new(&FingerprintConfigV1::default().identity_numbers)
    }

    #[test]
    fn http_statuses_stay_apart_while_ordinary_numbers_collapse() {
        let n = normalizer();
        assert_eq!(
            n.normalize("request failed: HTTP 429"),
            "request failed: HTTP 429"
        );
        assert_ne!(
            n.normalize("request failed: HTTP 429"),
            n.normalize("request failed: HTTP 500")
        );
        assert_eq!(
            n.normalize("retried 3 times"),
            n.normalize("retried 17 times")
        );
    }

    #[test]
    fn identity_numbers_survive_the_hex_rule_too() {
        let n = normalizer();
        // Eight digits would otherwise read as a hex blob and be masked
        // before the number rule ever sees them.
        assert_eq!(n.normalize("status 12345678"), "status 12345678");
        assert_eq!(n.normalize("blob 12345678"), "blob <hex>");
    }

    #[test]
    fn identifiers_hashes_paths_and_quoted_values_are_masked() {
        let n = normalizer();
        assert_eq!(
            n.normalize("session 0191f0c4-7b2a-7c3d-9e8f-1a2b3c4d5e6f lost"),
            "session <id> lost"
        );
        assert_eq!(
            n.normalize("ulid 01J8M2QK9ZC3TSVX4YB7HD5NEA seen"),
            "ulid <id> seen"
        );
        assert_eq!(
            n.normalize("commit 4662b0dfeed1 missing"),
            "commit <hex> missing"
        );
        assert_eq!(
            n.normalize("could not read /home/me/workspaces/workers/x.rs"),
            "could not read <path>"
        );
        assert_eq!(
            n.normalize(r"could not read C:\Users\me\x.rs"),
            "could not read <path>"
        );
        assert_eq!(
            n.normalize("page \"kanban\" is not registered"),
            "page <str> is not registered"
        );
        assert_eq!(
            n.normalize("page 'kanban' is not registered"),
            n.normalize("page 'security-scan' is not registered"),
            "a quoted value is data, not identity — the documented trade-off"
        );
    }

    #[test]
    fn whitespace_collapses_and_the_result_is_bounded() {
        let n = normalizer();
        assert_eq!(n.normalize("  too   many \n spaces "), "too many spaces");
        let long = "x".repeat(500);
        assert_eq!(n.normalize(&long).chars().count(), MAX_CHARS);
    }

    #[test]
    fn a_truncation_boundary_never_splits_a_character() {
        let n = normalizer();
        let wide = "ç".repeat(400);
        let normalized = n.normalize(&wide);
        assert_eq!(normalized.chars().count(), MAX_CHARS);
        assert!(normalized.chars().all(|c| c == 'ç'));
    }

    #[test]
    fn many_identity_numbers_in_one_message_all_survive() {
        let n = normalizer();
        // Enough markers to push the placeholder encoding past one letter,
        // and short enough to stay inside the 200-character bound.
        let message = (0..25)
            .map(|index| format!("code {index}"))
            .collect::<Vec<_>>()
            .join(" ");
        let normalized = n.normalize(&message);
        assert!(normalized.contains("code 20"), "{normalized}");
        assert!(normalized.contains("code 24"), "{normalized}");
        assert!(
            !normalized.contains('\u{1}'),
            "placeholders leaked: {normalized}"
        );
    }

    #[test]
    fn without_markers_every_number_is_masked() {
        let n = Normalizer::new(&[]);
        assert_eq!(n.normalize("HTTP 429"), "HTTP <n>");
    }

    #[test]
    fn titles_prefer_the_exception_type_and_fall_back_to_the_function() {
        assert_eq!(
            title(
                Some("CasMismatch"),
                Some("state::compare-and-set"),
                "expected <n>"
            ),
            "CasMismatch: expected <n>"
        );
        assert_eq!(
            title(None, Some("state::compare-and-set"), "expected <n>"),
            "state::compare-and-set: expected <n>"
        );
        assert_eq!(title(None, None, "expected <n>"), "expected <n>");
        assert_eq!(title(Some("CasMismatch"), None, ""), "CasMismatch");
        assert_eq!(
            title(Some("E"), None, &"x".repeat(200)).chars().count(),
            120
        );
    }

    #[test]
    fn a_title_reads_without_the_marks_of_the_worker() {
        for (title, said) in [
            (
                "Error: no reply in <n> s for <str>",
                "no reply in … s for …",
            ),
            (
                "TypeError: <str> is not a function",
                "TypeError: … is not a function",
            ),
            (
                "SmtpError: <n> <n>.<n> too many connections from <n>",
                "SmtpError: … too many connections from …",
            ),
            ("Error: too many connections", "too many connections"),
            (
                "<n> seconds without an answer",
                "… seconds without an answer",
            ),
            ("Error: <n>: no such mailbox", "…: no such mailbox"),
            ("<n> of <n> workers failed", "… of … workers failed"),
            ("DiskError: <n>% used", "DiskError: …% used"),
            ("[<n>:<n>:<n>] no route to host", "no route to host"),
            (
                "<n>-<n>-<n> <n>:<n>:<n> no route to host",
                "no route to host",
            ),
            ("<n>-<n>-<n> is not a valid date", "… is not a valid date"),
            ("<n>-<n>-<n> is taken", "… is taken"),
            ("<n>:<n>:<n> is not a time", "… is not a time"),
            (
                "<n>-<n>-<n>T<n>:<n>:<n>Z <n> of <n> failed",
                "… of … failed",
            ),
            (
                "DbError: [<id>] <n>.<n>:<n>: connection refused",
                "DbError: connection refused",
            ),
            (
                "<n>.<n>:<n> refused the connection",
                "… refused the connection",
            ),
            ("shop::pay: <hex>: not found", "shop::pay: not found"),
            ("<id> was not found", "… was not found"),
            ("<id>: ", "…:"),
            ("HttpError: <n>", "HttpError: …"),
            ("sent <n>, <n>-<n>. <n>: again", "sent …: again"),
            ("login of [redacted:email] failed", "login of … failed"),
            ("a <b> and [x]", "a <b> and [x]"),
        ] {
            assert_eq!(readable(title), said);
        }
        // The worker cuts one at 120 characters, here within a mark.
        let long = format!("E: {}", "word <id> ".repeat(20));
        let cut = title(None, None, &long);
        assert!(cut.ends_with("<i"), "{cut}");
        assert!(
            readable(&cut).ends_with("word … word…"),
            "{}",
            readable(&cut)
        );
        // Without spaces there is no word to cut at.
        let cut = title(Some("Error"), None, &"接続が多すぎます".repeat(20));
        assert_eq!(readable(&cut).chars().count(), 113);
        let cut = title(None, None, &format!("{}<path>", "x".repeat(116)));
        assert_eq!(readable(&cut), format!("{}…", "x".repeat(116)));
    }

    #[test]
    fn a_text_is_cut_at_a_word() {
        assert_eq!(shorten("too many connections", 20), "too many connections");
        assert_eq!(shorten("too many connections", 19), "too many…");
        assert_eq!(shorten("too many, connections", 9), "too many…");
        assert_eq!(shorten("too many connections", 8), "too many…");
        assert_eq!(shorten("connections", 4), "conn…");
        // Not at a space that far from the end.
        let long = format!("Error: {}", "接続".repeat(20));
        assert_eq!(shorten(&long, 37), format!("Error: {}…", "接続".repeat(15)));
        assert_eq!(shorten("ação longa demais", 10), "ação longa…");
    }
}
