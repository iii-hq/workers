//! Hide secret values and URL passwords in text that reaches a log, a kept copy or the agent.

use aho_corasick::Anchored;
use aho_corasick::automaton::Automaton;
use aho_corasick::nfa::contiguous::NFA;
use memchr::{memchr, memchr2, memmem};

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

/// How a writer may have written a text: as JSON has it, or as an address has it, or a form in one.
#[derive(Clone, Copy, PartialEq)]
enum Coded {
    Json,
    Address,
    /// An address whose spaces are `+`.
    Form,
}

/// A text without the escapes of its writer.
struct Undone {
    bytes: Vec<u8>,
    /// Each escape: where its signs begin here and how many they are, and the same in the text it was written in.
    escapes: Vec<[usize; 4]>,
}

impl Undone {
    /// None: `text` has no such escape.
    fn new(text: &[u8], how: Coded) -> Option<Self> {
        let next = |from: usize| {
            let found = match how {
                Coded::Json => memchr(b'\\', &text[from..]),
                Coded::Address => memchr(b'%', &text[from..]),
                Coded::Form => memchr2(b'%', b'+', &text[from..]),
            };
            found.map(|at| from + at)
        };
        let mut out = Undone {
            bytes: Vec::new(),
            escapes: Vec::new(),
        };
        let (mut from, mut look) = (0, 0);
        while let Some(at) = next(look) {
            let escape = match how {
                Coded::Json => in_json(&text[at..]),
                _ => in_an_address(&text[at..]),
            };
            let Some((sign, long)) = escape else {
                look = at + 1;
                continue;
            };
            out.bytes.extend(&text[from..at]);
            out.escapes.push([out.bytes.len(), sign.len(), at, long]);
            out.bytes.extend(sign);
            (from, look) = (at + long, at + long);
        }
        out.bytes.extend(&text[from..]);
        (!out.escapes.is_empty()).then_some(out)
    }

    /// Where a part of it is in the text: an escape goes whole.
    fn place(&self, (start, end): (usize, usize)) -> (usize, usize) {
        let of = |n: usize| {
            let before = self.escapes.partition_point(|escape| escape[0] <= n);
            let Some(&[here, signs, at, long]) = before.checked_sub(1).map(|e| &self.escapes[e])
            else {
                return (n, n + 1);
            };
            match n < here + signs {
                true => (at, at + long),
                false => (
                    at + long + n - here - signs,
                    at + long + n - here - signs + 1,
                ),
            }
        };
        (of(start).0, of(end - 1).1)
    }
}

/// What the escape that `text` begins with stands for, and how long it is: `\/`, `\u003d`, two of them for a sign that
/// takes two.
fn in_json(text: &[u8]) -> Option<(Vec<u8>, usize)> {
    let unit = |at: usize| {
        let hex = text.get(at..at + 6)?.strip_prefix(b"\\u")?;
        let mut digits = hex.iter().map(|c| (*c as char).to_digit(16));
        digits.try_fold(0, |all, digit| Some(all * 16 + digit?))
    };
    let one = match *text.get(1)? {
        c @ (b'"' | b'\\' | b'/' | b'\'') => c,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'b' => 8,
        b'f' => 12,
        b'u' => {
            let first = unit(0)?;
            let (code, long) = match unit(6) {
                Some(second @ 0xDC00..0xE000) if (0xD800..0xDC00).contains(&first) => {
                    (0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00), 12)
                }
                _ => (first, 6),
            };
            return Some((char::from_u32(code)?.to_string().into_bytes(), long));
        }
        _ => return None,
    };
    Some((vec![one], 2))
}

/// The same of an address: `%3D`, `%3d`, and the `+` of a form.
fn in_an_address(text: &[u8]) -> Option<(Vec<u8>, usize)> {
    if text[0] == b'+' {
        return Some((vec![b' '], 1));
    }
    let digit = |at: usize| (*text.get(at)? as char).to_digit(16);
    Some((vec![(digit(1)? * 16 + digit(2)?) as u8], 3))
}

/// How often one writer may have written over another: JSON in JSON, an address in JSON.
const OVER: usize = 2;
/// The most that one sign of a value takes then (`%5Cu003d`).
const WIDEST: usize = 8;

/// Where in a text something is.
type Find<'a> = &'a dyn Fn(&[u8]) -> Vec<(usize, usize)>;

/// Where `find` finds something in a text as who reads it has it: in it without its escapes, and those under them.
/// `spaces`: a `+` may be one.
fn under(text: &[u8], spaces: bool, over: usize, find: Find) -> Vec<(usize, usize)> {
    let mut all = Vec::new();
    for how in [Coded::Json, Coded::Address, Coded::Form] {
        if how == Coded::Form && (!spaces || memchr(b'+', text).is_none()) {
            continue;
        }
        let Some(undone) = Undone::new(text, how) else {
            continue;
        };
        let mut found = find(&undone.bytes);
        if over > 1 {
            found.extend(under(&undone.bytes, spaces, over - 1, find));
        }
        all.extend(found.into_iter().map(|span| undone.place(span)));
    }
    all
}

/// The secrets of a call, looked for in one pass however many they are: each line of a log is read
/// alone, so what a visitor wrote in one hides nothing of the next. A value is caught however its writer
/// escaped it, and two that overlap are hidden together.
pub struct Hider {
    search: Search,
    /// Bytes of the longest one, as it may be written.
    pub longest: usize,
    /// One has a space in it.
    spaces: bool,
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
        let written = all.iter().map(String::len).max().unwrap_or(0);
        let longest = secrets.iter().map(String::len).filter(|len| *len >= LEAST);
        let longest = written.max(longest.max().unwrap_or(0) * WIDEST);
        let search = match NFA::new(&all) {
            _ if all.is_empty() => Search::Nothing,
            Ok(search) => Search::For(Box::new(search)),
            Err(_) => Search::TooMany,
        };
        Hider {
            search,
            longest,
            spaces: secrets.iter().any(|s| s.contains(' ')),
        }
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
            Search::For(search) => {
                let find = |text: &[u8]| found(search, text);
                let mut secrets = find(text.as_bytes());
                secrets.extend(under(text.as_bytes(), self.spaces, OVER, &find));
                match secrets.is_empty() {
                    true => spans,
                    false => joined(spans, secrets),
                }
            }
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

/// One or two characters would turn the log into noise.
const LEAST: usize = 3;

/// Each line of 8 characters or more of a value of several.
fn lines(value: &str) -> impl Iterator<Item = String> {
    let several = value.contains('\n').then(|| value.lines());
    let lines = several.into_iter().flatten().map(str::trim);
    lines.filter(|l| l.len() >= 8).map(str::to_string)
}

/// A value as a writer may have written it: as it is, JSON-escaped (a `/` too), YAML single-quoted, as in an address, and
/// its `lines`.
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
    forms.extend(lines(value));
    forms.retain(|f| f.len() >= LEAST && value.len() >= LEAST);
    forms
}

/// Replace every secret value (3 characters or more) with `[redacted]`: what `Hider` hides, but for the passwords of
/// addresses. Two that overlap go together, so a short one that sits inside a longer secret (`test` in `sk_test_51N…`)
/// cannot leave the rest of that secret in the clear.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let find = |text: &[u8], values: &[String]| -> Vec<(usize, usize)> {
        let one = |value: &String| {
            let len = value.len();
            let found = memmem::find_iter(text, value).map(move |at| (at, at + len));
            found.collect::<Vec<_>>()
        };
        values.iter().flat_map(one).collect()
    };
    let of = |forms: fn(&String) -> Vec<String>| -> Vec<String> {
        let secrets = secrets.iter().filter(|s| s.len() >= LEAST);
        secrets.flat_map(forms).collect()
    };
    let mut found = find(text.as_bytes(), &of(|s| forms(s)));
    if memchr2(b'\\', b'%', text.as_bytes()).is_some() {
        let plain = of(|s| std::iter::once(s.clone()).chain(lines(s)).collect());
        let spaces = secrets.iter().any(|s| s.contains(' '));
        let under = under(text.as_bytes(), spaces, OVER, &|text| find(text, &plain));
        found.extend(under);
    }
    hide(text, joined(Vec::new(), found))
}

/// Replace every secret value as a writer may have written it: JSON-escaped, YAML single-quoted (`'` doubled), and, when
/// it has several lines, each line of 8 characters or more (a block scalar indents them). The longest goes first. A value
/// that came from a named variable is replaced by `[redacted:NAME]` (the first name given for a value wins). Used for
/// the kept copies only: there the agent needs to tell an ordinary value (`LOG_LEVEL=info`) from a secret to apply a
/// file again.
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
        assert_eq!((all.longest, hider(&["ab"]).longest), (88, 0));
    }

    /// The same value as its writers have it: looked for as who reads it has it, and hidden where it is written.
    #[test]
    fn a_value_is_caught_however_its_signs_are_written() {
        let secrets = |of: &str| vec![of.to_string()];
        for (writer, value, written) in [
            ("Gson", "x2Lm9Kd3v==", r"x2Lm9Kd3v\u003d\u003d"),
            ("Python's quote", "q8Z/7tR+x2==", "q8Z/7tR%2Bx2%3D%3D"),
            (".NET's UrlEncode", "q8Z/7tR+x2==", "q8Z%2f7tR%2bx2%3d%3d"),
            (
                "Go's Marshal",
                "natal@w&z<9>",
                r"natal@w\u0026z\u003c9\u003e",
            ),
            ("encodeURIComponent", "Tr4v!l*r(9)'@b", "Tr4v!l*r(9)'%40b"),
            ("an address", "a@b c#d%", "a@b%20c%23d%25"),
            ("Python's json", "praça-São/9", r"pra\u00e7a-S\u00e3o/9"),
            ("PHP's json", "praça-São/9", r"pra\u00E7a-S\u00E3o\/9"),
            (
                "json, a sign of two",
                "sea-🌊-9431",
                r"sea-\ud83c\udf0a-9431",
            ),
            ("a form", "tide lamp/9431!", "tide+lamp%2F9431!"),
            (".NET's form", "tide lamp/9431é", "tide+lamp%2f9431%c3%a9"),
            (
                "json in json",
                "q8Z/7tR==\"",
                r#"q8Z\\/7tR\\u003d\\u003d\\\""#,
            ),
            ("an address in json", "q8Z/7tR&", r"q8Z%2f7tR\u002526"),
            ("an address in an address", "q8Z/7tR+", "q8Z%252F7tR%252B"),
            (
                "two lines",
                "tide-lamp\nq8Z==9431",
                r"tide-lamp\nq8Z\u003d\u003d9431",
            ),
            (
                "one of two lines",
                "tide-lamp\nq8Z==9431",
                r"q8Z\u003d\u003d9431",
            ),
        ] {
            for (before, after) in [
                ("", ""),
                ("k=", "&n=1"),
                ("São %zz \\d 100% é ", " é \\q %"),
            ] {
                let text = format!("{before}{written}{after}");
                let told = format!("{before}[redacted]{after}");
                assert_eq!(
                    Hider::new(&secrets(value)).hide(&text),
                    told,
                    "{writer}: {text}"
                );
                assert_eq!(redact(&text, &secrets(value)), told, "{writer}: {text}");
            }
        }
        // More than once in a line, one beside the other, and beside one as it is.
        let hider = Hider::new(&["a=b=c".to_string(), "w&z-9".to_string()]);
        let text = r"a\u003db=c a%3Db%3dcw%26z-9 a=b=c, w\u0026z-9";
        assert_eq!(
            hider.hide(text),
            "[redacted] [redacted][redacted] [redacted], [redacted]"
        );
        assert_eq!(
            redact(text, &["a=b=c".to_string(), "w&z-9".to_string()]),
            "[redacted] [redacted][redacted] [redacted], [redacted]"
        );
    }

    /// Only the value goes: not a line that has other escapes, nor one whose signs mean another thing.
    #[test]
    fn no_more_is_hidden_than_the_value() {
        let odd = [
            "a/b", "1+1", "n/a", "100%", "a b", "50%25", "\\d+", "C:\\new", "x=1", "tab\\t",
        ];
        for value in odd {
            let secrets = vec![value.to_string()];
            let hider = Hider::new(&secrets);
            for text in [
                r"C:\users\ana\tide",
                "50 % of 3%2C or 7%zz",
                r"\u00e7\u00zz \ud83c \x3d",
                "1 1 and 1-1",
                "a+c, a%20c, ab",
                "level=info x=2 n%2Fb",
                "São Paulo 終 🌊",
            ] {
                assert_eq!(hider.hide(text), text, "{value}");
                assert_eq!(redact(text, &secrets), text, "{value}");
            }
        }
    }

    /// A page of iii cloud's log is 1,000 lines: with many values and lines full of escapes it takes a few times what one
    /// with none does.
    #[test]
    fn a_page_of_escapes_costs_a_few_times_what_a_plain_one_does() {
        let _alone = alone();
        let secrets: Vec<String> = (0..1_000)
            .map(|n| format!("k{n:04}/tide+lamp {}==", n * 7919 % 9973))
            .collect();
        let hider = Hider::new(&secrets);
        let cost = |line: &str| {
            let line = line.repeat(500 / line.len() + 1);
            let once = || {
                let started = worked();
                for _ in 0..1_000 {
                    assert_eq!(hider.hide(&line).len(), line.len());
                }
                worked() - started
            };
            (0..3).map(|_| once()).fold(f64::MAX, f64::min)
        };
        let plain = cost("the store took order 57 of Ana in 12 ms; ");
        for escapes in [
            r#"{\"msg\":\"order 57\",\"at\":\"a\/b\u003d\"} "#,
            r#"{\\\"q\\\":\\\"%7B%22a%22%3A1%7D+x\\\"} "#,
        ] {
            let took = cost(escapes);
            println!("1,000 lines: {took} s, and {plain} s with none: {escapes}");
            assert!(took < 40.0 * plain, "{took} s, and {plain} s with none");
        }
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
