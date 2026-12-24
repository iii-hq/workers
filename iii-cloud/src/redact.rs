//! Hide secret values and URL passwords in text that reaches a log, a kept copy or the agent.

use aho_corasick::Anchored;
use aho_corasick::automaton::Automaton;
use aho_corasick::nfa::contiguous::NFA;

/// What stands where a secret was.
pub const HIDDEN: &str = "[redacted]";

/// Hide the password of every `scheme://user:password@host` in `text`.
pub fn redact_urls(text: &str) -> String {
    hide(text, passwords(text))
}

/// Where the passwords of a text's addresses are.
fn passwords(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("://") {
        let start = from + at + 3;
        let end = text[start..]
            .find(|c: char| c.is_whitespace() || c == '/' || c == '"' || c == '\'')
            .map_or(text.len(), |n| start + n);
        let authority = &text[start..end];
        if let (Some(a), Some(c)) = (authority.rfind('@'), authority.find(':'))
            && c < a
        {
            found.push((start + c + 1, start + a));
        }
        from = end;
    }
    found
}

/// `text` with each `%XX` undone, once.
pub fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let hex = |at: usize| (*bytes.get(at)? as char).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (one, ..) => {
                out.push(one);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` with the signature of every signed link hidden: without it the link opens nothing. `None` when it has none.
pub fn redact_signatures(text: &str) -> Option<String> {
    let spans = signatures(text);
    (!spans.is_empty()).then(|| hide(text, spans))
}

/// Where the signatures of a text's links are: `X-Amz-Signature`, `X-Goog-Signature`, `Signature`, `sig`.
fn signatures(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    if !text.contains("://") {
        return found;
    }
    // The same length: its places are the text's.
    let low = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = low[from..].find("://") {
        let start = from + at + 3;
        let end = low[start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .map_or(low.len(), |n| start + n);
        let mut asked = low[start..end].find('?').map_or(end, |n| start + n);
        while let Some(at) = low[asked..end].find("sig") {
            let name = asked + at;
            asked = name + 3;
            let rest = &low[asked..end];
            let rest = match rest.strip_prefix("nature") {
                Some(rest) => rest,
                // `sig` alone, never the end of another word.
                None if low[..name].ends_with(['?', '&', ';']) => rest,
                None => continue,
            };
            let Some(value) = rest.strip_prefix('=').or_else(|| rest.strip_prefix("%3d")) else {
                continue;
            };
            let value = end - value.len();
            let stop = low[value..end]
                .find(['&', ';', '#', '\\'])
                .into_iter()
                .chain(low[value..end].find("%26"))
                .min()
                .map_or(end, |n| value + n);
            if stop > value {
                found.push((value, stop));
            }
            asked = stop;
        }
        from = end;
    }
    found
}

/// `text` with each of `spans` (in order, apart from each other) hidden.
fn hide(text: &str, spans: Vec<(usize, usize)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (start, end) in spans {
        out.push_str(&text[from..start]);
        out.push_str(HIDDEN);
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// A text with its secrets hidden, and where each of them was: it may say of itself that something is hidden, which is
/// no secret of it.
pub struct Veiled {
    pub text: String,
    /// Where each secret's marker begins, in order.
    marks: Vec<usize>,
}

impl Veiled {
    /// `text` with each of `spans` (in order, apart from each other) hidden.
    pub fn new(text: &str, spans: &[(usize, usize)]) -> Self {
        let plain = Veiled {
            text: text.into(),
            marks: Vec::new(),
        };
        plain.and(spans)
    }

    /// With more of it hidden. A marker that one of `spans` has a part of goes with it.
    pub fn and(self, spans: &[(usize, usize)]) -> Self {
        let mut marks = Vec::with_capacity(self.marks.len() + spans.len());
        let mut before = self.marks.into_iter().peekable();
        // What was taken out so far, and what stands there.
        let (mut out, mut put) = (0, 0);
        for &(start, end) in spans {
            while let Some(mark) = before.next_if(|mark| *mark + HIDDEN.len() <= start) {
                marks.push(mark - out + put);
            }
            while before.next_if(|mark| *mark < end).is_some() {}
            marks.push(start - out + put);
            out += end - start;
            put += HIDDEN.len();
        }
        marks.extend(before.map(|mark| mark - out + put));
        Veiled {
            text: hide(&self.text, spans.to_vec()),
            marks,
        }
    }

    /// How many secrets are hidden in its first `len` bytes. One whose marker is cut there isn't told.
    pub fn hidden(&self, len: usize) -> usize {
        let whole = |mark: &&usize| **mark + HIDDEN.len() <= len;
        self.marks.iter().take_while(whole).count()
    }
}

/// The secrets of a call, looked for in one pass however many they are: each line of a log is read
/// alone, so what a visitor wrote in one hides nothing of the next. A value is caught in the forms
/// `redact` knows, and two that overlap are hidden together.
pub struct Hider {
    search: Search,
    /// Bytes of the longest form.
    pub longest: usize,
}

enum Search {
    Nothing,
    For(Box<NFA>),
    /// More values than can be looked for: no text is shown.
    TooMany,
}

impl Hider {
    pub fn new(secrets: &[String]) -> Self {
        let mut all: Vec<String> = secrets.iter().flat_map(|s| forms(s)).collect();
        all.sort();
        all.dedup();
        let longest = all.iter().map(String::len).max().unwrap_or(0);
        let search = match NFA::new(&all) {
            _ if all.is_empty() => Search::Nothing,
            Ok(search) => Search::For(Box::new(search)),
            Err(_) => Search::TooMany,
        };
        Hider { search, longest }
    }

    /// `text` with no secret, and no password of an address.
    pub fn hide(&self, text: &str) -> String {
        match self.search {
            Search::TooMany => HIDDEN.into(),
            _ => hide(text, self.spans(text)),
        }
    }

    /// Where the secrets of `text` are, and the passwords of its addresses.
    pub fn spans(&self, text: &str) -> Vec<(usize, usize)> {
        let spans = passwords(text);
        match &self.search {
            Search::Nothing => spans,
            Search::For(search) => match found(search, text.as_bytes()) {
                secrets if secrets.is_empty() => spans,
                secrets => joined(spans, secrets),
            },
            Search::TooMany => vec![(0, text.len())],
        }
    }
}

/// Where the values `search` looks for are in `text`: those that overlap, as one.
fn found(search: &NFA, text: &[u8]) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let Ok(mut state) = search.start_state(Anchored::No) else {
        return spans;
    };
    for (i, byte) in text.iter().enumerate() {
        state = search.next_state(Anchored::No, state, *byte);
        if search.is_special(state) && search.is_match(state) {
            // The longest of those that end here comes first.
            let len = search.pattern_len(search.match_pattern(state, 0));
            add(&mut spans, (i + 1 - len, i + 1));
        }
    }
    spans
}

/// One more span, which ends after all the others.
fn add(spans: &mut Vec<(usize, usize)>, (mut start, end): (usize, usize)) {
    while let Some(last) = spans.last().filter(|last| last.1 > start) {
        start = start.min(last.0);
        spans.pop();
    }
    spans.push((start, end));
}

fn joined(mut a: Vec<(usize, usize)>, b: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    a.extend(b);
    a.sort_by_key(|span| (span.1, std::cmp::Reverse(span.0)));
    let mut out = Vec::with_capacity(a.len());
    for span in a {
        add(&mut out, span);
    }
    out
}

/// A value as a writer may have written it: as it is, JSON-escaped (a `/` too), YAML single-quoted, as in an address, and
/// each line of 8 characters or more of a value of several.
fn forms(value: &str) -> Vec<String> {
    let json = serde_json::to_string(value).unwrap_or_default();
    let json = json
        .strip_prefix('"')
        .and_then(|j| j.strip_suffix('"'))
        .unwrap_or("");
    let mut forms = vec![
        value.to_string(),
        json.to_string(),
        value.replace('\'', "''"),
    ];
    forms.extend(["\\/", "\\u002f", "\\u002F", "%2F", "%2f"].map(|slash| json.replace('/', slash)));
    let coded = value.bytes().map(|byte| match byte {
        b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
        _ if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
        _ => format!("%{byte:02X}"),
    });
    let coded: String = coded.collect();
    forms.extend([coded.replace("%20", "+"), coded]);
    if value.contains('\n') {
        let lines = value.lines().map(str::trim).filter(|l| l.len() >= 8);
        forms.extend(lines.map(str::to_string));
    }
    // One or two characters would turn the log into noise.
    forms.retain(|f| f.len() >= 3 && value.len() >= 3);
    forms
}

/// Replace every secret value (3 characters or more) with `[redacted]`. The longest value goes
/// first, so a short one that sits inside a longer secret (`test` in `sk_test_51N…`) cannot
/// leave the rest of that secret in the clear. A value is also caught as a writer may have
/// written it: JSON-escaped, YAML single-quoted (`'` doubled), and, when it has several lines,
/// each line of 8 characters or more (a block scalar indents them).
pub fn redact(text: &str, secrets: &[String]) -> String {
    redact_named(
        text,
        &secrets
            .iter()
            .map(|s| (None, s.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// `redact`, where a value that came from a named variable is replaced by `[redacted:NAME]`
/// (the first name given for a value wins). Used for the kept copies only: there the agent
/// needs to tell an ordinary value (`LOG_LEVEL=info`) from a secret to apply a file again.
pub fn redact_named(text: &str, secrets: &[(Option<&str>, &str)]) -> String {
    // Every non-empty value, so `s3cret` goes too; only 1-2 characters would turn the log into
    // noise.
    let mut needles: Vec<(String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // A "name" that is not a variable name (a pasted `postgres://u:pw@db/x?a=b` line splits at its
    // first `=`) is never shown in a marker: its text is itself a value to replace.
    let is_name = |n: &str| {
        n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut all: Vec<(Option<&str>, &str)> = Vec::new();
    for &(name, value) in secrets {
        match name {
            Some(n) if !is_name(n) => all.extend([(None, value), (None, n)]),
            _ => all.push((name, value)),
        }
    }
    for (name, value) in all.into_iter().filter(|(_, v)| v.len() >= 3) {
        let marker = match name {
            Some(n) => format!("[redacted:{n}]"),
            None => "[redacted]".to_string(),
        };
        for f in forms(value) {
            if seen.insert(f.clone()) {
                needles.push((f, marker.clone()));
            }
        }
    }
    needles.sort_by_key(|n| std::cmp::Reverse(n.0.len()));
    needles
        .into_iter()
        .fold(text.to_string(), |acc, (n, m)| acc.replace(&n, &m))
}
#[cfg(test)]
mod tests {
    use super::{Hider, Veiled, redact, redact_named};
    use crate::bounded::{alone, worked};

    /// Hidden by its look first, then by its value, as a file is; and cut where the answer ends.
    #[test]
    fn a_marker_the_text_has_already_is_no_secret_of_it() {
        for (text, told, count) in [
            ("abc[redacted]x", "[redacted][redacted]x", 1),
            ("[redacted]abc x", "[redacted][redacted] x", 1),
            ("abc[redacted]", "[redacted][redacted]", 1),
            ("[redacted]", "[redacted]", 0),
            ("[redacted][redacted]x", "[redacted][redacted]x", 0),
            ("abc[redacted]abc", "[redacted][redacted][redacted]", 2),
            ("abc abc", "[redacted] [redacted]", 2),
            // A secret that has one in it, and an answer that ends in one.
            ("a[redacted]c x", "[redacted] x", 1),
            ("k [redacted] and more", "k [redac", 0),
            ("k abc and more", "k [redac", 0),
            ("k abc, [redacted] and more", "k [redacted], [reda", 1),
            (
                "abc, [redacted] and abc",
                "[redacted], [redacted] and [reda",
                1,
            ),
            ("[] abc", "[] [redacted]", 1),
            // One further on than the answer goes.
            ("abcabc more [redacted]", "[redacted][redacted]", 2),
            ("abc[redacted]abc", "[redacted][redacted]", 1),
            // Hidden by its look, alone or in more that is hidden by its value.
            ("xyz abc [redacted]", "[redacted] [redacted] [redacted]", 2),
            ("wxyz abc", "[redacted] [redacted]", 2),
            ("xyzabc", "[redacted][redacted]", 2),
        ] {
            let looks: Vec<_> = text
                .find("xyz")
                .map(|at| (at, at + 3))
                .into_iter()
                .collect();
            let first = Veiled::new(text, &looks);
            let values = ["abc", "a[redacted]c", "w[redacted]"].map(str::to_string);
            let spans = Hider::new(&values).spans(&first.text);
            let all = first.and(&spans);
            assert!(all.text.starts_with(told), "{text}: {}", all.text);
            assert_eq!(all.hidden(told.len()), count, "{text}");
        }
        // One that was hidden before is as far on as what stands before it got longer, and as far back as it got shorter.
        for (text, count) in [
            ("abc, xyz", 2),
            ("a[redacted]c, xyz", 2),
            ("abc, xyz, abc", 3),
        ] {
            let at = text.find("xyz").unwrap();
            let first = Veiled::new(text, &[(at, at + 3)]);
            let values = ["abc", "a[redacted]c"].map(str::to_string);
            let spans = Hider::new(&values).spans(&first.text);
            let all = first.and(&spans);
            assert_eq!(all.text, vec!["[redacted]"; count].join(", "));
            assert_eq!((all.hidden(21), all.hidden(22)), (1, 2), "{text}");
        }
        // A value that is a part of the marker breaks it: one is left to be seen.
        let first = Veiled::new("xyz, abc", &[(0, 3)]);
        let spans = Hider::new(&["red".to_string(), "abc".to_string()]).spans(&first.text);
        let all = first.and(&spans);
        let seen = all.text.matches("[redacted]").count();
        assert_eq!((all.hidden(all.text.len()), seen), (2, 2), "{}", all.text);
    }

    #[test]
    fn a_name_that_is_not_a_name_is_replaced_not_shown() {
        let line = "postgres://app:Hunter2pw@db/app?sslmode";
        let named = [(Some(line), "require")];
        assert_eq!(
            redact_named(&format!("sslmode: require\nurl: {line}=require"), &named),
            "sslmode: [redacted]\nurl: [redacted]=[redacted]"
        );
    }

    #[test]
    fn a_blank_line_of_a_multi_line_value_is_no_needle() {
        let value = "{\n        \n  \"key\": \"abcdefgh\"\n}";
        let out = redact_named("services:\n        api:\n", &[(None, value)]);
        assert_eq!(out, "services:\n        api:\n");
    }

    #[test]
    fn a_value_is_caught_as_a_writer_may_have_written_it() {
        let pem = "-----BEGIN KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQ\nsecondlineofthekey==\n-----END KEY-----";
        let quoted = "it's-a-secret-v4lue";
        let secrets = vec![pem.to_string(), quoted.to_string()];
        let block = "key: |-\n  -----BEGIN KEY-----\n  MIIEvQIBADANBgkqhkiG9w0BAQ\n  secondlineofthekey==\n  -----END KEY-----\n";
        let out = redact(block, &secrets);
        assert!(
            !out.contains("MIIEvQ") && !out.contains("secondline"),
            "{out}"
        );
        let yaml = "pw: 'it''s-a-secret-v4lue'\n";
        assert_eq!(redact(yaml, &secrets), "pw: '[redacted]'\n");
        let json = format!("{{\"pem\":{}}}", serde_json::to_string(pem).unwrap());
        assert_eq!(redact(&json, &secrets), "{\"pem\":\"[redacted]\"}");
    }

    #[test]
    fn a_hider_hides_what_redact_does_and_what_overlaps() {
        let hider = |secrets: &[&str]| {
            Hider::new(&secrets.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        let all = hider(&[
            "test",
            "sk_test_51N",
            "it's-v4lue",
            "abcd",
            "cdef-9",
            "ab",
            "",
            "a\"b-c",
        ]);
        for (text, hidden) in [
            ("key sk_test_51N of test", "key [redacted] of [redacted]"),
            ("'it''s-v4lue' it's-v4lue", "'[redacted]' [redacted]"),
            // Two values that overlap: neither leaves a piece.
            ("abcdef-9", "[redacted]"),
            ("abcdabcd", "[redacted][redacted]"),
            ("ab stays", "ab stays"),
            (r#"{"v":"a\"b-c"}"#, r#"{"v":"[redacted]"}"#),
            ("終abcd終", "終[redacted]終"),
            (
                "redis://ana:pw@cache:6379 x://a:b",
                "redis://ana:[redacted]@cache:6379 x://a:b",
            ),
            // A value inside an address, and an address that is one.
            ("redis://ana:abcd-1@cache", "redis://ana:[redacted]@cache"),
            (
                "redis://abcd:pw@cache",
                "redis://[redacted]:[redacted]@cache",
            ),
        ] {
            assert_eq!(all.hide(text), hidden, "{text}");
        }
        // As JSON or an address may have it.
        let slashes = hider(&["a/b+c/d=="]);
        for coded in [
            r"a/b+c/d==",
            r"a\/b+c\/d==",
            r"a\u002fb+c\u002fd==",
            r"a%2Fb%2Bc%2Fd%3D%3D",
            r"a%2fb+c%2fd==",
        ] {
            assert_eq!(
                slashes.hide(&format!("at {coded}.")),
                "at [redacted].",
                "{coded}"
            );
        }
        let spaces = hider(&["ab gh&ij"]);
        assert_eq!(
            spaces.hide("ab%20gh%26ij, ab+gh%26ij"),
            "[redacted], [redacted]"
        );
        let whole = hider(&["redis://ana:pw@cache"]);
        assert_eq!(whole.hide("at redis://ana:pw@cache/0"), "at [redacted]/0");
        assert_eq!(hider(&[]).hide("x://a:b"), "x://a:b");
        assert_eq!((all.longest, hider(&["ab"]).longest), (12, 0));
    }

    /// Values that begin with each other, in a text made of them: still one pass.
    #[test]
    fn many_values_cost_what_one_does() {
        let _alone = alone();
        let secrets: Vec<String> = (3..600).map(|n| "a".repeat(n)).collect();
        let many = Hider::new(&secrets);
        let one = Hider::new(&secrets[..1]);
        let text = "a".repeat(1 << 20);
        let cost = |hider: &Hider| {
            let once = || {
                let started = worked();
                assert_eq!(hider.hide(&text), "[redacted]");
                worked() - started
            };
            (0..3).map(|_| once()).fold(f64::MAX, f64::min)
        };
        let (many, one) = (cost(&many), cost(&one));
        assert!(many < 20.0 * one, "{many} s, and {one} s for one value");
    }
}
