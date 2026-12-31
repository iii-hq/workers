//! Finding a private value in what a worker answers, and cutting it out.
//!
//! A mark recognises a value without holding it: its length, a keyed hash of
//! its last bytes and a keyed hash of the whole. Marks live in this process
//! only, so a value erased from the disk is not on it in any form, and its
//! marks stay until the process ends, for a worker that repeats it after it
//! was used.
//!
//! A value is looked for as it was typed and in the forms a program gives
//! text on its way out: escaped for JSON, for an address or for HTML, up to
//! three times over ([`Reading`]); in base64 at any offset, in hexadecimal and
//! as a list of its bytes; broken over lines; a phone number by its digits, an
//! address and a key file also by their lines. Letters match in either case. A
//! value cut in pieces, turned around, shortened or compressed is not found,
//! and neither is one too short, or too common a word, to be told from the
//! text around it.
//!
//! Cutting answers a question: who has a worker repeat guesses reads which one
//! is missing. What is read for cutting is counted for that at the same time
//! ([`lists`](super::lists)), so that nothing is read by one and not by the
//! other.
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::ops::Range;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;

use super::lists::{Count, Lists};
use super::{Field, FieldKind};
use crate::secret::SecretString;

/// What stands where a value was.
pub const CUT: &str = "[private]";
/// Text this long is matched anywhere; shorter text only as a whole word.
pub(super) const ANYWHERE: usize = 8;
/// Shorter text is not looked for.
pub(super) const SHORTEST: usize = 4;
/// The digits that make a number worth recognising however it is written.
const DIGITS: usize = 8;
/// A key file's line, or an address's, that says something by itself.
const KEY_LINE: usize = 16;
const MAX_LINES: usize = 256;
/// How many times text is unescaped, one escape inside another.
const ESCAPES: usize = 3;

/// Words people do use as the password of a database on their own machine, and
/// words the answers of workers are made of. Cutting them out would break
/// every answer that has one, and hide nothing: a word everybody knows, gone
/// from its place, is told by its place.
const COMMON: [&str; 51] = [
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
    "array",
    "assistant",
    "boolean",
    "content",
    "data",
    "details",
    "error",
    "false",
    "file",
    "image",
    "input",
    "integer",
    "message",
    "name",
    "null",
    "number",
    "object",
    "output",
    "result",
    "status",
    "string",
    "success",
    "text",
    "true",
    "type",
];

#[derive(Debug, PartialEq, Eq)]
struct Mark {
    len: usize,
    mac: [u8; 32],
    of: Of,
}

/// What a mark is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Of {
    /// A key or a password.
    secret: bool,
    /// Its kind in [`Lists`].
    kind: Option<usize>,
}

/// What cutting found in one answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The places that were cut.
    pub cut: usize,
    /// How many of them held a key or a password.
    pub secrets: usize,
    /// A value stood among so many like it that the answer may be a list of
    /// guesses: what is missing from it says what the value is.
    pub many: bool,
    /// The answer is a list of things like some value known here, whether one
    /// is in it or not: the same is said of the same list with and without.
    pub list: bool,
}

/// What [`Marks::scrub`] finds on its way.
#[derive(Default)]
struct Finds {
    cut: usize,
    secrets: usize,
    kinds: Vec<usize>,
    count: Count,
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
    lists: Lists,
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
            lists: Lists::default(),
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
        let secret = field.kind == FieldKind::Secret;
        self.mark_text(value, secret);
        if matches!(field.kind, FieldKind::Phone | FieldKind::Text) {
            self.mark_number(value);
        }
        match field.kind {
            FieldKind::Address => self.mark_parts(value, secret, |part| {
                part.len() >= ANYWHERE && part.bytes().any(|b| b.is_ascii_digit())
            }),
            FieldKind::Secret => {
                if value.contains('\n') {
                    self.mark_parts(value, secret, |part| {
                        part.len() >= KEY_LINE && !part.starts_with("-----")
                    });
                }
                for password in passwords_in(value) {
                    if password.len() >= SHORTEST
                        && !COMMON.contains(&password.to_lowercase().as_str())
                    {
                        self.mark_text(&password, secret);
                    }
                }
            }
            _ => {}
        }
    }

    fn mark_parts(&mut self, value: &str, secret: bool, keep: impl Fn(&str) -> bool) {
        let parts: Vec<&str> = value
            .split(['\n', '\r', ','])
            .map(str::trim)
            .filter(|part| *part != value && keep(part))
            .take(MAX_LINES)
            .collect();
        for part in parts {
            self.mark_text(part, secret);
        }
    }

    /// `text` however a program writes it.
    fn mark_text(&mut self, text: &str, secret: bool) {
        let kind = self.lists.add(text, secret);
        for form in spellings(text) {
            self.mark(form.as_bytes(), Of { secret, kind });
        }
    }

    /// A number is the same number with other separators, and without the
    /// code of its country.
    fn mark_number(&mut self, value: &str) {
        let of = Of {
            secret: false,
            kind: self.lists.add(value, false),
        };
        for form in digits_of(value) {
            let at = self.hasher.hash_one(tail::<DIGITS>(&form));
            let mark = Mark {
                len: form.len(),
                mac: self.mac(&form),
                of,
            };
            remember(&mut self.digits, at, mark);
        }
    }

    fn mark(&mut self, text: &[u8], of: Of) {
        let text = text.to_ascii_lowercase();
        if text.len() < SHORTEST {
            return;
        }
        let mark = Mark {
            len: text.len(),
            mac: self.mac(&text),
            of,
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

    /// `value` without any private value, and what was found.
    pub fn scrub(&self, value: Value) -> (Value, Found) {
        if self.is_empty() {
            return (value, Found::default());
        }
        let mut finds = Finds::default();
        let value = self.walk(value, &mut finds);
        let found = Found {
            cut: finds.cut,
            secrets: finds.secrets,
            many: finds
                .kinds
                .iter()
                .any(|kind| self.lists.is_list(&finds.count, *kind)),
            list: self.lists.is_any_list(&finds.count),
        };
        (value, found)
    }

    fn walk(&self, value: Value, finds: &mut Finds) -> Value {
        match value {
            Value::String(text) => Value::String(self.cut(text, finds)),
            Value::Number(number) => {
                let before = finds.cut;
                let text = self.cut(number.to_string(), finds);
                match finds.cut == before {
                    true => Value::Number(number),
                    false => Value::String(text),
                }
            }
            Value::Array(items) => {
                if let Some(bytes) = bytes_of(&items) {
                    let before = finds.cut;
                    self.cut(String::from_utf8_lossy(&bytes).into_owned(), finds);
                    if finds.cut != before {
                        return Value::String(CUT.into());
                    }
                }
                Value::Array(
                    items
                        .into_iter()
                        .map(|item| self.walk(item, finds))
                        .collect(),
                )
            }
            Value::Object(fields) => {
                let mut out = serde_json::Map::with_capacity(fields.len());
                for (key, item) in fields {
                    // A plain word is the name of a field, not a value.
                    let mut key = match key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                        true => key,
                        false => self.cut(key, finds),
                    };
                    while out.contains_key(&key) {
                        key.push('_');
                    }
                    let item = self.walk(item, finds);
                    out.insert(key, item);
                }
                Value::Object(out)
            }
            other => other,
        }
    }

    /// `text` without any private value.
    pub fn text(&self, text: String) -> String {
        self.cut(text, &mut Finds::default())
    }

    fn cut(&self, text: String, finds: &mut Finds) -> String {
        let mut spans = Vec::new();
        let mut alike = self.lists.count(&mut finds.count, &self.hasher);
        Reading::each(&text, |reading| {
            self.spans(reading, &mut spans, &mut finds.kinds);
            alike.read(&reading.bytes, reading.joined, &mut finds.count);
        });
        alike.done(&mut finds.count);
        if spans.is_empty() {
            return text;
        }
        spans.sort_unstable();
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        let mut spans = spans.into_iter().peekable();
        while let Some((start, mut end, mut secret)) = spans.next() {
            while let Some((_, next, also)) = spans.next_if(|(next, _, _)| *next <= end) {
                end = end.max(next);
                secret |= also;
            }
            let start = floor(&text, start).max(from);
            let end = ceil(&text, end);
            out.push_str(&text[from..start]);
            out.push_str(CUT);
            from = end;
            finds.cut += 1;
            finds.secrets += usize::from(secret);
        }
        out.push_str(&text[from..]);
        out
    }

    fn spans(
        &self,
        reading: &Reading,
        spans: &mut Vec<(usize, usize, bool)>,
        kinds: &mut Vec<usize>,
    ) {
        let bytes = &reading.bytes;
        let mut found = |start, end, of: Of| {
            let (from, to) = reading.place(start, end);
            spans.push((from, to, of.secret));
            kinds.extend(of.kind.filter(|kind| !kinds.contains(kind)));
        };
        self.find::<ANYWHERE>(&self.long, bytes, &mut found);
        self.find::<SHORTEST>(&self.short, bytes, |start, end, of| {
            if is_a_word(bytes, start, end) {
                found(start, end, of);
            }
        });
        if !self.digits.is_empty() {
            each_number(bytes, |digits, at| {
                self.find::<DIGITS>(&self.digits, digits, |start, end, of| {
                    found(at[start], at[end - 1] + 1, of);
                });
            });
        }
    }

    fn find<const TAIL: usize>(
        &self,
        marks: &HashMap<u64, Vec<Mark>>,
        bytes: &[u8],
        mut found: impl FnMut(usize, usize, Of),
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
                    found(start, end, mark.of);
                }
            }
        }
    }
}

/// The runs of digits of `bytes`, separated or not, with where each stands.
pub(super) fn each_number(bytes: &[u8], mut run: impl FnMut(&[u8], &[usize])) {
    let (mut digits, mut at) = (Vec::new(), Vec::new());
    let mut gap = 0;
    let mut index = 0;
    while index <= bytes.len() {
        let hard_space = bytes[index..].starts_with(&[0xc2, 0xa0]);
        match bytes.get(index) {
            Some(byte) if byte.is_ascii_digit() => {
                digits.push(*byte);
                at.push(index);
                gap = 0;
            }
            Some(byte) if gap < 3 && (hard_space || separator(char::from(*byte))) => gap += 1,
            _ => {
                if !digits.is_empty() {
                    run(&digits, &at);
                }
                digits.clear();
                at.clear();
                gap = 0;
            }
        }
        index += 1 + usize::from(hard_space);
    }
}

/// Whether no letter and no digit touches `bytes[start..end]`.
pub(super) fn is_a_word(bytes: &[u8], start: usize, end: usize) -> bool {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let before = &bytes[start.saturating_sub(4)..start];
    let after = &bytes[end..bytes.len().min(end + 4)];
    !word(String::from_utf8_lossy(before).chars().next_back())
        && !word(String::from_utf8_lossy(after).chars().next())
}

/// The bytes a list of numbers is, when it can be one.
fn bytes_of(items: &[Value]) -> Option<Vec<u8>> {
    if items.len() < SHORTEST {
        return None;
    }
    items
        .iter()
        .map(|item| item.as_u64().and_then(|n| u8::try_from(n).ok()))
        .collect()
}

/// The digits of a number that is worth recognising however it is written,
/// and without the code of its country.
pub(super) fn digits_of(value: &str) -> Vec<Vec<u8>> {
    let number = |c: char| c.is_ascii_digit() || c == '+' || separator(c);
    let digits: Vec<u8> = value.bytes().filter(u8::is_ascii_digit).collect();
    if !value.chars().all(number) || digits.len() < DIGITS {
        return Vec::new();
    }
    let mut forms = vec![digits.clone()];
    if value.trim_start().starts_with('+') && digits.len() > 9 {
        forms.push(digits[digits.len() - 9..].to_vec());
    }
    forms
}

fn remember(marks: &mut HashMap<u64, Vec<Mark>>, at: u64, mark: Mark) {
    let marks = marks.entry(at).or_default();
    if !marks.contains(&mark) {
        marks.push(mark);
    }
}

/// Text as somebody who undoes what a program did to it reads it, in small
/// letters, with the place of each byte in the text it comes from.
struct Reading {
    bytes: Vec<u8>,
    /// Where each byte begins and ends; `None` when it is the text itself.
    at: Option<Vec<(usize, usize)>>,
    /// Its broken lines are joined, so what stood in two may be one.
    joined: bool,
}

impl Reading {
    /// Read `text` as it is, unescaped, with its broken lines joined, and the
    /// lists of bytes in it as what they spell.
    fn each(text: &str, mut read: impl FnMut(&Self)) {
        let mut reading = Self {
            bytes: text.to_ascii_lowercase().into_bytes(),
            at: None,
            joined: false,
        };
        for turn in 0..=ESCAPES {
            read(&reading);
            if reading.bytes.contains(&b'\n') {
                read(&reading.joined(None));
                read(&reading.joined(Some(b' ')));
            }
            for list in [reading.listed(b",", 10), reading.listed(b" :", 16)] {
                if !list.bytes.is_empty() {
                    read(&list);
                }
            }
            let next = (turn < ESCAPES).then(|| reading.unescaped()).flatten();
            let Some(next) = next else { return };
            reading = next;
        }
    }

    /// The part of the text that `bytes[start..end]` comes from.
    fn place(&self, start: usize, end: usize) -> (usize, usize) {
        match &self.at {
            Some(at) => (at[start].0, at[end - 1].1),
            None => (start, end),
        }
    }

    fn empty() -> Self {
        Self {
            bytes: Vec::new(),
            at: Some(Vec::new()),
            joined: false,
        }
    }

    /// Add `bytes`, which stand for `from[start..end]`.
    fn push(&mut self, bytes: &[u8], from: &Self, start: usize, end: usize) {
        let place = from.place(start, end);
        for byte in bytes {
            self.bytes.push(byte.to_ascii_lowercase());
            self.at.get_or_insert_default().push(place);
        }
    }

    /// `None` when nothing in it is escaped.
    fn unescaped(&self) -> Option<Self> {
        if !self.bytes.iter().any(|b| b"%\\&".contains(b)) {
            return None;
        }
        let mut out = Self::empty();
        let mut at = 0;
        let mut changed = false;
        while at < self.bytes.len() {
            let (bytes, len) = match unescape(&self.bytes[at..]) {
                Some(found) => {
                    changed = true;
                    found
                }
                None => (vec![self.bytes[at]], 1),
            };
            out.push(&bytes, self, at, at + len);
            at += len;
        }
        changed.then_some(out)
    }

    /// Without its line breaks and the indents after them: long base64 and
    /// long headers are written so. With `space`, that stands for each.
    fn joined(&self, space: Option<u8>) -> Self {
        let mut out = Self {
            joined: space.is_none(),
            ..Self::empty()
        };
        let mut at = 0;
        while at < self.bytes.len() {
            let blank = self.bytes[at..]
                .iter()
                .take_while(|b| b" \t\r\n".contains(b))
                .count();
            if self.bytes[at..at + blank].contains(&b'\n') {
                out.push(space.as_slice(), self, at, at + blank);
                at += blank;
            } else {
                out.push(&self.bytes[at..=at], self, at, at + 1);
                at += 1;
            }
        }
        out
    }

    /// What its lists of bytes spell, each after a byte no text has: numbers
    /// in `radix` with one of `between` and maybe a space between them.
    fn listed(&self, between: &[u8], radix: u32) -> Self {
        let mut out = Self::empty();
        let mut at = 0;
        while at < self.bytes.len() {
            let first = at == 0 || !self.bytes[at - 1].is_ascii_alphanumeric();
            let Some((mut byte, mut len)) =
                first.then(|| byte_in(&self.bytes[at..], radix)).flatten()
            else {
                at += 1;
                continue;
            };
            let mut items = Vec::new();
            loop {
                items.push((byte, at, at + len));
                at += len;
                if !self.bytes.get(at).is_some_and(|b| between.contains(b)) {
                    break;
                }
                let blank = self.bytes[at + 1..]
                    .iter()
                    .take_while(|b| b" \n\r\t".contains(b))
                    .count();
                let Some(next) = byte_in(&self.bytes[at + 1 + blank..], radix) else {
                    break;
                };
                at += 1 + blank;
                (byte, len) = next;
            }
            if items.len() >= SHORTEST {
                let start = items[0].1;
                out.push(&[0], self, start, start + 1);
                for (byte, start, end) in items {
                    out.push(&[byte], self, start, end);
                }
            }
            at += 1;
        }
        out
    }
}

/// The number at the start of `bytes`, when it stands alone and is a byte.
fn byte_in(bytes: &[u8], radix: u32) -> Option<(u8, usize)> {
    let len = bytes
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    let written = match radix {
        16 => len == 2,
        _ => (1..=3).contains(&len),
    };
    let text = std::str::from_utf8(bytes.get(..len)?).ok()?;
    let byte = u8::from_str_radix(text, radix).ok().filter(|_| written)?;
    Some((byte, len))
}

/// What the escape at the start of `bytes` stands for, and how long it is.
fn unescape(bytes: &[u8]) -> Option<(Vec<u8>, usize)> {
    let hex = |from: usize, to: usize| {
        let text = std::str::from_utf8(bytes.get(from..to)?).ok()?;
        let digits = text.bytes().all(|b| b.is_ascii_hexdigit());
        digits.then(|| u32::from_str_radix(text, 16).ok()).flatten()
    };
    let utf8 = |code: u32| char::from_u32(code).map(|c| c.to_string().into_bytes());
    match (bytes[0], bytes.get(1)?) {
        (b'%', _) => Some((vec![u8::try_from(hex(1, 3)?).ok()?], 3)),
        (b'\\', b'u') => {
            let unit = hex(2, 6)?;
            if (0xd800..0xdc00).contains(&unit) && bytes[6..].starts_with(b"\\u") {
                let low = hex(8, 12)?.checked_sub(0xdc00)?;
                return Some((utf8(0x10000 + ((unit - 0xd800) << 10) + low)?, 12));
            }
            Some((utf8(unit)?, 6))
        }
        (b'\\', b'x') => Some((vec![u8::try_from(hex(2, 4)?).ok()?], 4)),
        (b'\\', b'n') => Some((vec![b'\n'], 2)),
        (b'\\', b'r') => Some((vec![b'\r'], 2)),
        (b'\\', b't') => Some((vec![b'\t'], 2)),
        (b'\\', other @ (b'"' | b'\'' | b'\\' | b'/')) => Some((vec![*other], 2)),
        (b'&', _) => {
            let end = bytes.iter().take(10).position(|b| *b == b';')?;
            let name = std::str::from_utf8(&bytes[1..end]).ok()?;
            let code = match name {
                "amp" => u32::from(b'&'),
                "lt" => u32::from(b'<'),
                "gt" => u32::from(b'>'),
                "quot" => u32::from(b'"'),
                "apos" => u32::from(b'\''),
                "nbsp" => u32::from(b' '),
                _ => match name.strip_prefix('#')? {
                    number if number.starts_with('x') => {
                        u32::from_str_radix(&number[1..], 16).ok()?
                    }
                    number => number.parse().ok()?,
                },
            };
            Some((utf8(code)?, end + 1))
        }
        _ => None,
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
        for text in [
            STANDARD_NO_PAD.encode(&bytes),
            URL_SAFE_NO_PAD.encode(&bytes),
        ] {
            if let Some(core) = text.get(whole_base64(shift, value.len()))
                && core.len() >= ANYWHERE
            {
                add(core.to_owned());
            }
        }
    }
    out
}

/// The characters of base64 that `len` bytes after `shift` others decide
/// alone: those shared with the bytes before and after them are left out.
pub(super) fn whole_base64(shift: usize, len: usize) -> Range<usize> {
    (shift * 8).div_ceil(6)..(shift + len) * 8 / 6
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
            destination: false,
            fixed_by: None,
        }
    }

    fn marks(kind: FieldKind, value: &str) -> Marks {
        let mut marks = Marks::default();
        marks.add(&field(kind), &SecretString::from(value));
        marks
    }

    fn cut(marks: &Marks, text: &str) -> String {
        marks.text(text.to_owned())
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
        let (out, found) = marks.scrub(json!({
            "error": { "message": "bad key qy_live_canary_1, qy_live_canary_1" },
            "by_key": { "qy_live_canary_1": [1, 90210734, true, null] },
            "fine": "nothing here",
        }));
        assert_eq!((found.cut, found.secrets, found.many), (4, 4, false));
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
    fn a_value_is_found_under_the_escapes_of_a_program() {
        let key = "qy_live_canary/7Fd+9==&\"x_and_some_more_of_it_so_that_it_is_long_enough";
        let marks = marks(FieldKind::Secret, key);
        let list = |write: fn(u8) -> String, between: &str| {
            key.bytes().map(write).collect::<Vec<_>>().join(between)
        };
        let lines = |text: &str, len: usize, between: &str| {
            text.as_bytes()
                .chunks(len)
                .map(|line| String::from_utf8_lossy(line).into_owned())
                .collect::<Vec<_>>()
                .join(between)
        };
        let base = STANDARD_NO_PAD.encode(key);
        let decimal = list(|b| b.to_string(), ",");
        let html = key.replace('&', "&amp;").replace('"', "&#x22;");
        for (what, text) in [
            (
                "a Buffer as JSON",
                format!("{{\"type\":\"Buffer\",\"data\":[{decimal}]}}"),
            ),
            ("bytes in lines", list(|b| b.to_string(), ",\n  ")),
            (
                "a Buffer as Node prints it",
                format!("<Buffer {}>", list(|b| format!("{b:02x}"), " ")),
            ),
            ("a dump", list(|b| format!("{b:02X}"), ":")),
            ("base64 in lines", lines(&base, 76, "\n")),
            (
                "base64 in lines, in JSON",
                json!(lines(&base, 64, "\r\n")).to_string(),
            ),
            ("percent twice", percent(&percent(key, false), false)),
            ("HTML by numbers", html.clone()),
            ("HTML twice", html.replace('&', "&amp;")),
            (
                "JSON of Go",
                key.replace('&', "\\u0026").replace('"', "\\\""),
            ),
            (
                "JSON three times",
                json!(json!(json!(key).to_string()).to_string()).to_string(),
            ),
            (
                "percent in JSON",
                json!(percent(key, false))
                    .to_string()
                    .replace('%', "\\u0025"),
            ),
            ("a folded header", lines(key, 40, "\r\n ")),
        ] {
            let out = cut(&marks, &format!("before {text} after"));
            assert!(
                out.starts_with("before") && out.ends_with("after"),
                "{what}: {out}"
            );
            assert!(out.contains(CUT) && out.len() < 50, "{what}: {out}");
        }
        // As the list of numbers it is in JSON, too.
        let buffer = json!({ "type": "Buffer", "data": key.as_bytes() });
        assert_eq!(
            marks.scrub(buffer).0,
            json!({ "type": "Buffer", "data": CUT })
        );
        let other = json!([1, 2, 3, 4, 200]);
        assert_eq!(marks.scrub(other.clone()).0, other);
    }

    #[test]
    fn a_value_broken_at_a_space_is_found() {
        let marks = marks(FieldKind::Address, "12 Harbour Street, Flat 3");
        assert_eq!(
            cut(&marks, "to 12 Harbour\r\n   Street now"),
            "to [private] now"
        );
    }

    /// An agent that has a worker repeat its guesses reads which is missing.
    #[test]
    fn a_value_among_many_like_it_is_told() {
        let many = |marks: &Marks, value: Value| {
            let (_, found) = marks.scrub(value);
            assert!(found.cut > 0);
            found.many
        };
        let pin = marks(FieldKind::Secret, "4831");
        let guesses: Vec<String> = (4000..5000).map(|n| n.to_string()).collect();
        assert!(many(&pin, json!(guesses.join(" "))));
        assert!(many(&pin, json!(guesses)));
        assert!(many(&pin, json!((4000..5000).collect::<Vec<_>>())));
        assert!(many(
            &pin,
            json!(
                (4000..5000)
                    .map(|n| (n.to_string(), json!(1)))
                    .collect::<serde_json::Map<_, _>>()
            )
        ));
        assert!(!many(&pin, json!("pin 4831, order 1200, 2026-12-30")));
        // Without the value nothing is held, whatever else is in it.
        assert_eq!(pin.scrub(json!("4000 4001 4002")).1, Found::default());

        let word = marks(FieldKind::Secret, "gaivotas");
        let guesses = "abacaxis bananeir cachorro dromedar elefante formigas girassol \
                       hipopota iguanari jacarezi gaivotas";
        assert!(many(&word, json!(guesses)));
        assert!(!many(&word, json!("password gaivotas refused")));

        // Eight digits, a number run together, and a phone.
        let postcode = marks(
            FieldKind::Address,
            "Rua das Gaivotas 1420\n88058-512\nFlorianopolis",
        );
        let guesses: Vec<String> = (0..1000).map(|n| format!("88058-{n:03}")).collect();
        assert!(many(&postcode, json!(guesses.join("\n"))));
        let phone = marks(FieldKind::Phone, "+351 912 345 678");
        let guesses: String = (0..200).map(|n| format!("912345{:03}", n + 500)).collect();
        assert!(many(&phone, json!(guesses)));

        // A page of customers is no list of guesses.
        let customers: Vec<Value> = (0..40)
            .map(
                |n| json!({ "name": format!("Ana {n}"), "phone": format!("9123456{:02}", n + 40) }),
            )
            .collect();
        assert!(!many(&phone, json!(customers)));
        let person = marks(FieldKind::Email, "leo@acme.example");
        let customers: Vec<String> = (0..500).map(|n| format!("l{n:02}@acme.example")).collect();
        assert!(!many(&person, json!([customers, ["leo@acme.example"]])));
    }

    /// A list that is held back says that the value is in it, if the same list
    /// without it goes through: by halves, fourteen lists say a number of four
    /// digits. So every half is a list, whichever has the value.
    #[test]
    fn a_list_is_one_with_the_value_and_without() {
        type Guess = fn(usize) -> String;
        let word: Guess = |n| {
            let names = [
                "gaivota", "lisboa", "verao", "benfica", "mariana", "tesouro", "girassol",
            ];
            let signs = ["", "!", "#", "@", "."];
            let (name, year) = (names[n % 7], 1900 + n / 7 % 200);
            format!("{name}{year}{}", signs[n / 1400 % 5])
        };
        let hex: Guess = |n| {
            format!("{n:04}")
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let base: Guess = |n| STANDARD_NO_PAD.encode(format!("me:73{n:04}"));
        let postcode: Guess = |n| format!("880{:02}-{:03}", n / 1000, n % 1000);
        let cases: [(&str, FieldKind, usize, Guess); 7] = [
            ("4831", FieldKind::Secret, 10_000, |n| format!("{n:04}")),
            ("4831", FieldKind::Secret, 10_000, hex),
            ("730514", FieldKind::Secret, 10_000, |n| format!("73{n:04}")),
            ("730514", FieldKind::Secret, 10_000, base),
            ("88058-512", FieldKind::Address, 60_000, postcode),
            ("+351 912 345 678", FieldKind::Phone, 1000, |n| {
                format!("912345{n:03}")
            }),
            (&word(5_123), FieldKind::Secret, 7_000, word),
        ];
        for (value, kind, all, write) in cases {
            let marks = marks(kind, value);
            let mut with = 0;
            for bit in 0..all.ilog2() + 1 {
                for half in [0, 1] {
                    let list: Vec<String> = (0..all)
                        .filter(|n| n >> bit & 1 == half)
                        .map(write)
                        .collect();
                    if list.len() < 400 {
                        continue;
                    }
                    let (_, found) = marks.scrub(json!(list.join(" ")));
                    assert!(found.list, "{value}, bit {bit}, half {half}");
                    assert_eq!(found.many, found.cut > 0, "{value}, bit {bit}, half {half}");
                    with += usize::from(found.many);
                }
            }
            assert!(with > 0, "{value} is in no list");
        }
    }

    /// What an agent that has guesses repeated still finds out, in calls. Each
    /// list that goes through says that the value is not in it, the first one
    /// that is held back closes the conversation to lists, and then nine at a
    /// time say the rest. The README and the contract have this number.
    #[test]
    fn a_pin_takes_sixty_seven_calls_at_worst() {
        let all: Vec<String> = (0..10_000).map(|n| format!("{n:04}")).collect();
        let calls = |pin: &str| -> usize {
            let marks = marks(FieldKind::Secret, pin);
            let mut calls = 0;
            // 300 is the best there is: 3 times the root of ten thousand.
            let held = all.chunks(300).find(|list| {
                calls += 1;
                let (_, found) = marks.scrub(json!(list));
                assert!(found.list, "any such list is held back after the first");
                found.many
            });
            for nine in held.unwrap().chunks(9) {
                calls += 1;
                let (_, found) = marks.scrub(json!(nine));
                assert!(!found.list && !found.many);
                if found.cut > 0 {
                    break;
                }
            }
            calls
        };
        assert_eq!(calls("9899"), 67);
        assert_eq!(calls("4831"), 21);
    }

    /// Nine different ones at a time, however they are written, and the tenth
    /// makes a list, with the value or without.
    #[test]
    fn nine_guesses_are_no_list_and_ten_are() {
        let pin = marks(FieldKind::Secret, "4831");
        let hex = |n: usize| -> String {
            (format!("{n:04}").bytes())
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        for from in [4825, 5000] {
            let plain = |many: usize| -> Vec<String> {
                (from..from + many).map(|n| n.to_string()).collect()
            };
            let bytes = |many: usize| -> Vec<Vec<u8>> {
                plain(many).into_iter().map(String::into_bytes).collect()
            };
            let names = |many: usize| -> serde_json::Map<String, Value> {
                (plain(many).iter())
                    .map(|n| n.bytes().map(|b| format!("%{b:02X}")).collect::<String>())
                    .map(|name| (name, json!(true)))
                    .collect()
            };
            for (what, nine, ten) in [
                ("words", json!(plain(9)), json!(plain(10))),
                (
                    "lines",
                    json!(plain(9).join("\n")),
                    json!(plain(10).join("\n")),
                ),
                ("bytes", json!(bytes(9)), json!(bytes(10))),
                (
                    "bytes in text",
                    json!(json!(bytes(9)).to_string()),
                    json!(json!(bytes(10)).to_string()),
                ),
                ("names", json!(names(9)), json!(names(10))),
                (
                    "some of each",
                    json!([plain(5), hex(from + 5), hex(from + 6)]),
                    json!([plain(5), bytes(8)[5..], hex(from + 8), hex(from + 9)]),
                ),
                // The same nine twice are nine.
                (
                    "twice",
                    json!([plain(9), json!(plain(9)).to_string()]),
                    json!([plain(9), plain(10)]),
                ),
            ] {
                assert!(!pin.scrub(nine).1.list, "{what} from {from}: nine");
                let found = pin.scrub(ten).1;
                assert!(found.list, "{what} from {from}: ten");
                assert_eq!(found.many, from == 4825, "{what} from {from}");
            }
        }
    }

    #[test]
    fn what_workers_answer_every_day_is_no_list() {
        let orders: Vec<Value> = (0..200)
            .map(|n| {
                json!({ "id": format!("ord_x{n:06}"), "total": n * 7 % 997, "at": 1_767_139_200_000u64 + n,
                    "customer": format!("Ana {n}"), "mail": format!("ana.{n}@acme.example") })
            })
            .collect();
        let prose = "The order was sent on Monday and the customer has it since Tuesday. \
                     Nothing else is open for it, and the invoice was paid by card."
            .repeat(20);
        for value in [
            "730514",
            "Gaivota-1987!",
            "gaivota1987",
            "h7x2",
            "qy_live_canary_71c2f09a",
        ] {
            let marks = marks(FieldKind::Secret, value);
            let (_, found) = marks.scrub(json!({ "orders": orders, "note": prose }));
            assert_eq!(found, Found::default(), "{value}");
        }
    }

    #[test]
    fn the_words_answers_are_made_of_are_not_cut() {
        for word in ["text", "Status", "true"] {
            assert!(marks(FieldKind::Secret, word).is_empty(), "{word}");
        }
        // A field's name is no value, whatever somebody took as a password.
        let marks = marks(FieldKind::Secret, "shipping");
        assert_eq!(
            marks.scrub(json!({ "shipping": "by shipping" })).0,
            json!({ "shipping": "by [private]" })
        );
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
