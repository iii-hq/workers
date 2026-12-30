//! Finding a private value in what a worker answers, and cutting it out.
//!
//! A mark recognises a value without holding it: its length, a keyed hash of
//! its last bytes and a keyed hash of the whole. Marks live in this process
//! only, so a value erased from the disk is not on it in any form, and its
//! marks stay until the process ends, for a worker that repeats it after it
//! was used.
//!
//! A value is looked for as it was typed and in the forms a program gives
//! text on its way out: escaped in JSON (once or twice), in an address, in
//! HTML, in base64 at any offset and in hexadecimal; a phone number by its
//! digits, an address and a key file also by their lines. Letters match in
//! either case. A value cut in pieces, turned around or shortened is not
//! found, and neither is one too short, or too common a word, to be told
//! from the text around it.
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;

use super::{Field, FieldKind};
use crate::secret::SecretString;

/// What stands where a value was.
pub const CUT: &str = "[private]";
/// Text this long is matched anywhere; shorter text only as a whole word.
const ANYWHERE: usize = 8;
/// Shorter text is not looked for.
const SHORTEST: usize = 4;
/// The digits that make a number worth recognising however it is written.
const DIGITS: usize = 8;
/// A key file's line, or an address's, that says something by itself.
const KEY_LINE: usize = 16;
const MAX_LINES: usize = 256;

/// Words people do use as the password of a database on their own machine.
/// Cutting them out would break every answer that names one, and hide
/// nothing.
const COMMON: [&str; 26] = [
    "admin",
    "administrator",
    "changeme",
    "database",
    "default",
    "development",
    "example",
    "guest",
    "letmein",
    "localhost",
    "master",
    "mysql",
    "nothing",
    "pass",
    "password",
    "postgres",
    "postgresql",
    "private",
    "public",
    "qwerty",
    "root",
    "secret",
    "test",
    "testing",
    "user",
    "welcome",
];

#[derive(Debug, PartialEq, Eq)]
struct Mark {
    len: usize,
    mac: [u8; 32],
}

/// Everything this process recognises.
pub struct Marks {
    key: [u8; 32],
    hasher: RandomState,
    /// By the hash of a mark's last [`ANYWHERE`] bytes.
    long: HashMap<u64, Vec<Mark>>,
    /// By the hash of a mark's last [`SHORTEST`] bytes: whole words.
    short: HashMap<u64, Vec<Mark>>,
    /// By the hash of a number's last [`DIGITS`] digits.
    digits: HashMap<u64, Vec<Mark>>,
}

impl Default for Marks {
    fn default() -> Self {
        let mut key = [0u8; 32];
        // Without randomness the key only stops being secret from this
        // process's own memory.
        let _ = getrandom::getrandom(&mut key);
        Self {
            key,
            hasher: RandomState::new(),
            long: HashMap::new(),
            short: HashMap::new(),
            digits: HashMap::new(),
        }
    }
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.long.is_empty() && self.short.is_empty() && self.digits.is_empty()
    }

    /// Recognise what was typed in `field` from now on.
    pub fn add(&mut self, field: &Field, value: &SecretString) {
        let value = value.expose();
        // The agent wrote it, so it is in the conversation already.
        if field.suggested.as_deref() == Some(value) {
            return;
        }
        let plain = value.to_lowercase();
        if COMMON.contains(&plain.as_str()) || !worth_it(field.kind, value) {
            return;
        }
        for form in spellings(value) {
            self.mark(form.as_bytes());
        }
        if matches!(field.kind, FieldKind::Phone | FieldKind::Text) {
            self.mark_number(value);
        }
        match field.kind {
            FieldKind::Address => self.mark_parts(value, |part| {
                part.len() >= ANYWHERE && part.bytes().any(|b| b.is_ascii_digit())
            }),
            FieldKind::Secret => {
                if value.contains('\n') {
                    self.mark_parts(value, |part| {
                        part.len() >= KEY_LINE && !part.starts_with("-----")
                    });
                }
                for password in passwords_in(value) {
                    if password.len() >= SHORTEST
                        && !COMMON.contains(&password.to_lowercase().as_str())
                    {
                        for form in spellings(&password) {
                            self.mark(form.as_bytes());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn mark_parts(&mut self, value: &str, keep: impl Fn(&str) -> bool) {
        let parts: Vec<&str> = value
            .split(['\n', '\r', ','])
            .map(str::trim)
            .filter(|part| *part != value && keep(part))
            .take(MAX_LINES)
            .collect();
        for part in parts {
            for form in spellings(part) {
                self.mark(form.as_bytes());
            }
        }
    }

    /// A number is the same number with other separators, and without the
    /// code of its country.
    fn mark_number(&mut self, value: &str) {
        if !value
            .chars()
            .all(|c| c.is_ascii_digit() || c == '+' || separator(c))
        {
            return;
        }
        let digits: Vec<u8> = value.bytes().filter(u8::is_ascii_digit).collect();
        if digits.len() < DIGITS {
            return;
        }
        let mut forms = vec![digits.clone()];
        if value.trim_start().starts_with('+') && digits.len() > 9 {
            forms.push(digits[digits.len() - 9..].to_vec());
        }
        for form in forms {
            let at = self.hasher.hash_one(tail::<DIGITS>(&form));
            let mark = Mark {
                len: form.len(),
                mac: self.mac(&form),
            };
            remember(&mut self.digits, at, mark);
        }
    }

    fn mark(&mut self, text: &[u8]) {
        let text = text.to_ascii_lowercase();
        if text.len() < SHORTEST {
            return;
        }
        let mark = Mark {
            len: text.len(),
            mac: self.mac(&text),
        };
        if text.len() >= ANYWHERE {
            let at = self.hasher.hash_one(tail::<ANYWHERE>(&text));
            remember(&mut self.long, at, mark);
        } else {
            let at = self.hasher.hash_one(tail::<SHORTEST>(&text));
            remember(&mut self.short, at, mark);
        }
    }

    fn mac(&self, text: &[u8]) -> [u8; 32] {
        let mut mac =
            <Hmac<Sha256> as Mac>::new_from_slice(&self.key).expect("HMAC accepts any key length");
        mac.update(text);
        mac.finalize().into_bytes().into()
    }

    /// `value` without any private value, and how many places were cut.
    pub fn scrub(&self, value: Value) -> (Value, usize) {
        if self.is_empty() {
            return (value, 0);
        }
        let mut cut = 0;
        let value = self.walk(value, &mut cut);
        (value, cut)
    }

    fn walk(&self, value: Value, cut: &mut usize) -> Value {
        match value {
            Value::String(text) => Value::String(self.text(text, cut)),
            Value::Number(number) => {
                let mut found = 0;
                let text = self.text(number.to_string(), &mut found);
                *cut += found;
                match found {
                    0 => Value::Number(number),
                    _ => Value::String(text),
                }
            }
            Value::Array(items) => {
                Value::Array(items.into_iter().map(|item| self.walk(item, cut)).collect())
            }
            Value::Object(fields) => {
                let mut out = serde_json::Map::with_capacity(fields.len());
                for (key, item) in fields {
                    let mut key = self.text(key, cut);
                    while out.contains_key(&key) {
                        key.push('_');
                    }
                    let item = self.walk(item, cut);
                    out.insert(key, item);
                }
                Value::Object(out)
            }
            other => other,
        }
    }

    /// `text` without any private value.
    pub fn text(&self, text: String, cut: &mut usize) -> String {
        let mut spans = self.spans(&text);
        if spans.is_empty() {
            return text;
        }
        spans.sort_unstable();
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        let mut spans = spans.into_iter().peekable();
        while let Some((start, mut end)) = spans.next() {
            while let Some((_, next)) = spans.next_if(|(next, _)| *next <= end) {
                end = end.max(next);
            }
            let start = floor(&text, start).max(from);
            let end = ceil(&text, end);
            out.push_str(&text[from..start]);
            out.push_str(CUT);
            from = end;
            *cut += 1;
        }
        out.push_str(&text[from..]);
        out
    }

    fn spans(&self, text: &str) -> Vec<(usize, usize)> {
        let lower = text.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let mut spans = Vec::new();
        self.find::<ANYWHERE>(&self.long, bytes, |start, end| spans.push((start, end)));
        self.find::<SHORTEST>(&self.short, bytes, |start, end| {
            let word = |at: Option<char>| at.is_some_and(char::is_alphanumeric);
            if !word(lower.get(..start).and_then(|t| t.chars().next_back()))
                && !word(lower.get(end..).and_then(|t| t.chars().next()))
            {
                spans.push((start, end));
            }
        });
        if !self.digits.is_empty() {
            self.numbers(&lower, &mut spans);
        }
        spans
    }

    fn numbers(&self, text: &str, spans: &mut Vec<(usize, usize)>) {
        let mut run: Vec<u8> = Vec::new();
        let mut at: Vec<usize> = Vec::new();
        let mut gap = 0;
        for (index, c) in text.char_indices().chain([(text.len(), 'x')]) {
            if c.is_ascii_digit() {
                run.push(c as u8);
                at.push(index);
                gap = 0;
            } else if separator(c) && gap < 3 {
                gap += 1;
            } else {
                self.find::<DIGITS>(&self.digits, &run, |start, end| {
                    spans.push((at[start], at[end - 1] + 1));
                });
                run.clear();
                at.clear();
                gap = 0;
            }
        }
    }

    fn find<const TAIL: usize>(
        &self,
        marks: &HashMap<u64, Vec<Mark>>,
        bytes: &[u8],
        mut found: impl FnMut(usize, usize),
    ) {
        if marks.is_empty() || bytes.len() < TAIL {
            return;
        }
        for end in TAIL..=bytes.len() {
            let Some(marks) = marks.get(&self.hasher.hash_one(tail::<TAIL>(&bytes[..end]))) else {
                continue;
            };
            for mark in marks {
                if let Some(start) = end.checked_sub(mark.len)
                    && self.mac(&bytes[start..end]) == mark.mac
                {
                    found(start, end);
                }
            }
        }
    }
}

fn remember(marks: &mut HashMap<u64, Vec<Mark>>, at: u64, mark: Mark) {
    let marks = marks.entry(at).or_default();
    if !marks.contains(&mark) {
        marks.push(mark);
    }
}

/// The last `N` bytes of at least `N`.
fn tail<const N: usize>(bytes: &[u8]) -> [u8; N] {
    bytes[bytes.len() - N..]
        .try_into()
        .expect("the slice has N bytes")
}

fn separator(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '-' | '.' | '(' | ')' | '/')
}

/// A `text` field may hold the name of a server or a database, which every
/// other answer repeats. It is looked for when it says who somebody is: it
/// has a space or a digit in it, and some length.
fn worth_it(kind: FieldKind, value: &str) -> bool {
    match kind {
        FieldKind::Text => {
            value.len() >= ANYWHERE
                && value.contains(|c: char| c.is_whitespace() || c.is_ascii_digit())
        }
        _ => value.len() >= SHORTEST,
    }
}

/// `value` as a program may write it.
fn spellings(value: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![value.to_owned()];
    let mut add = |form: String| {
        if form.len() >= SHORTEST && !out.contains(&form) {
            out.push(form);
        }
    };
    if !value.is_ascii() {
        add(value.to_lowercase());
        add(value.to_uppercase());
        add(ascii_json(value));
    }
    let lines: Vec<&str> = value
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() > 1 {
        for join in [" ", ", ", "\r\n", "\\n", "<br>"] {
            add(lines.join(join));
        }
    }
    let once = json_inside(value);
    add(json_inside(&once));
    add(once);
    add(percent(value, false));
    add(percent(value, true));
    add(value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;"));
    add(value.bytes().map(|b| format!("{b:02x}")).collect());
    for shift in 0..3 {
        let mut bytes = vec![0u8; shift];
        bytes.extend_from_slice(value.as_bytes());
        // Only the characters this value alone decides: those shared with
        // the bytes before and after it are left out.
        let first = (shift * 8).div_ceil(6);
        let whole = bytes.len() * 8 / 6;
        for text in [
            STANDARD_NO_PAD.encode(&bytes),
            URL_SAFE_NO_PAD.encode(&bytes),
        ] {
            if let Some(core) = text.get(first..whole)
                && core.len() >= ANYWHERE
            {
                add(core.to_owned());
            }
        }
    }
    out
}

/// The inside of the JSON string for `value`.
fn json_inside(value: &str) -> String {
    let quoted = Value::from(value).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

/// The same, as a serialiser that keeps to ASCII writes it.
fn ascii_json(value: &str) -> String {
    let mut out = String::new();
    for c in json_inside(value).chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

fn percent(value: &str, form: bool) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' if form => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The password inside an address such as `postgres://user:password@host`,
/// as written and decoded.
fn passwords_in(value: &str) -> Vec<String> {
    let Some((_, rest)) = value.split_once("://") else {
        return Vec::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let Some((_, password)) = authority
        .rsplit_once('@')
        .and_then(|(user, _)| user.split_once(':'))
    else {
        return Vec::new();
    };
    let mut out = vec![password.to_owned()];
    let decoded = decode_percent(password);
    if decoded != password {
        out.push(decoded);
    }
    out
}

fn decode_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(hex.unwrap_or(bytes[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn ceil(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(kind: FieldKind) -> Field {
        Field {
            id: "x".into(),
            label: "X".into(),
            kind,
            hint: None,
            find_at: None,
            suggested: None,
        }
    }

    fn marks(kind: FieldKind, value: &str) -> Marks {
        let mut marks = Marks::default();
        marks.add(&field(kind), &SecretString::from(value));
        marks
    }

    fn cut(marks: &Marks, text: &str) -> String {
        marks.text(text.to_owned(), &mut 0)
    }

    const KEY: &str = "qy_live_canary/7Fd+9==&\"x";

    #[test]
    fn a_key_is_cut_however_a_program_writes_it() {
        let marks = marks(FieldKind::Secret, KEY);
        let json_in_json = json!(json!({ "key": KEY }).to_string()).to_string();
        for text in [
            format!("the key {KEY} is wrong"),
            format!("glued{KEY}glued"),
            KEY.to_uppercase(),
            json!({ "key": KEY }).to_string(),
            json_in_json,
            format!("https://quay.example/?key={}&a=1", percent(KEY, false)),
            format!(
                "<b>{}</b>",
                KEY.replace('&', "&amp;").replace('"', "&quot;")
            ),
            KEY.bytes().map(|b| format!("{b:02X}")).collect::<String>(),
            format!("Basic {}", STANDARD_NO_PAD.encode(format!("acme:{KEY}"))),
            format!("Basic {}", STANDARD_NO_PAD.encode(format!("me:{KEY}:x"))),
            format!("Basic {}", URL_SAFE_NO_PAD.encode(format!("m:{KEY}"))),
            STANDARD_NO_PAD.encode(KEY),
        ] {
            let out = cut(&marks, &text);
            assert!(out.contains(CUT), "{text} -> {out}");
            assert!(!out.contains("canary"), "{out}");
        }
        assert_eq!(cut(&marks, "qy_live_other"), "qy_live_other");
    }

    #[test]
    fn the_whole_answer_is_read_keys_and_numbers_included() {
        let mut marks = marks(FieldKind::Secret, "qy_live_canary_1");
        marks.add(&field(FieldKind::Secret), &SecretString::from("90210734"));
        let (out, cut) = marks.scrub(json!({
            "error": { "message": "bad key qy_live_canary_1, qy_live_canary_1" },
            "by_key": { "qy_live_canary_1": [1, 90210734, true, null] },
            "fine": "nothing here",
        }));
        assert_eq!(cut, 4);
        assert_eq!(
            out,
            json!({
                "error": { "message": "bad key [private], [private]" },
                "by_key": { "[private]": [1, "[private]", true, null] },
                "fine": "nothing here",
            })
        );
    }

    #[test]
    fn short_values_are_whole_words_and_common_ones_are_left() {
        let marks_ = marks(FieldKind::Secret, "h7x2");
        assert_eq!(cut(&marks_, "pin h7x2."), "pin [private].");
        assert_eq!(cut(&marks_, "ah7x2b"), "ah7x2b");
        assert!(marks(FieldKind::Secret, "postgres").is_empty());
        assert!(marks(FieldKind::Secret, "Password").is_empty());
        // A name of a server is in every other answer; a person's is not.
        assert!(marks(FieldKind::Text, "db.acme.example").is_empty());
        assert_eq!(
            cut(&marks(FieldKind::Text, "Leo Martins"), "for LEO MARTINS"),
            "for [private]"
        );
    }

    #[test]
    fn a_phone_is_its_digits() {
        let marks = marks(FieldKind::Phone, "+351 912 345 678");
        for text in [
            "+351912345678",
            "912-345-678",
            "(+351) 912.345.678",
            "912345678",
        ] {
            let out = cut(&marks, text);
            assert!(out.contains(CUT) && !out.contains("678"), "{text} -> {out}");
        }
        assert_eq!(marks.scrub(json!(912345678)).0, json!(CUT));
        assert_eq!(cut(&marks, "order 91234"), "order 91234");
    }

    #[test]
    fn an_address_is_also_its_lines() {
        let marks = marks(
            FieldKind::Address,
            "12 Harbour Street, Flat 3\n1200-045 Lisbon\nPortugal",
        );
        for text in [
            "12 Harbour Street, Flat 3, 1200-045 Lisbon, Portugal",
            "to 12 HARBOUR STREET",
            "zip: 1200-045 Lisbon",
        ] {
            assert!(cut(&marks, text).contains(CUT), "{text}");
        }
        assert_eq!(cut(&marks, "in Portugal"), "in Portugal");
    }

    #[test]
    fn a_key_file_and_an_address_with_a_password_are_known_by_their_parts() {
        let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC";
        let file = format!("-----BEGIN PRIVATE KEY-----\n{line}\n-----END PRIVATE KEY-----");
        let marks_ = marks(FieldKind::Secret, &file);
        assert_eq!(cut(&marks_, &format!("x {line} y")), "x [private] y");
        assert!(!cut(&marks_, &file).contains("MIIE"));
        let marks_ = marks(
            FieldKind::Secret,
            "postgres://acme:p%40ss-canary@db.acme.example/shop",
        );
        assert_eq!(
            cut(&marks_, "password p@ss-canary refused"),
            "password [private] refused"
        );
    }

    #[test]
    fn what_the_agent_suggested_is_no_secret() {
        let mut marks = Marks::default();
        let field = Field {
            suggested: Some("Leo Martins 1".into()),
            ..field(FieldKind::Text)
        };
        marks.add(&field, &SecretString::from("Leo Martins 1"));
        assert!(marks.is_empty());
        marks.add(&field, &SecretString::from("Ana Martins 2"));
        assert!(!marks.is_empty());
    }

    #[test]
    fn text_beside_a_cut_keeps_its_letters() {
        let marks = marks(FieldKind::Address, "Rua São João 12, Évora");
        assert_eq!(
            cut(&marks, "até RUA SÃO JOÃO 12, ÉVORA já"),
            "até [private] já"
        );
        let escaped = "\"Rua S\\u00e3o Jo\\u00e3o 12, \\u00c9vora\"";
        assert!(cut(&marks, escaped).contains(CUT));
    }

    #[test]
    fn a_long_answer_is_read_quickly() {
        let mut marks = marks(FieldKind::Secret, "qy_live_canary_1");
        for n in 0..50 {
            marks.add(
                &field(FieldKind::Secret),
                &SecretString::from(format!("qy_live_{n}_canary").as_str()),
            );
        }
        let text = "lorem ipsum dolor 1234567 ".repeat(40_000);
        let started = std::time::Instant::now();
        assert_eq!(cut(&marks, &text).len(), text.len());
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }
}
