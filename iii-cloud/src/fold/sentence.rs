//! One log line as a sentence: its words, and the values that change from one time to the next
//! taken out of it (`Order 57 accepted` is `Order {0} accepted`). One pass over the bytes, no
//! regular expression: the lines are strangers' text.

use sha2::{Digest, Sha256};

use super::words;

/// Where a value was, in a template. Input never holds it: control characters are dropped.
pub const MARK: char = '\u{1}';
/// Bytes of a line read at all.
const READ: usize = 16 << 10;
/// Bytes of a sentence; what follows is one value, and the codes in it.
const HEAD: usize = 2_000;
/// Values told apart in one line; what follows them is one value, and the codes in it.
const HOLES: usize = 40;
/// Codes told of what follows; more of them are one word made of all.
const CODES: usize = 12;
/// Bytes of the fields of a JSON line; more of them are one word made of all.
const FIELDS: usize = 1_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Number,
    Duration,
    Size,
    Time,
    Id,
    Address,
    Email,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub kind: Kind,
    pub value: String,
    /// The value as a number: a duration in milliseconds, a size in bytes.
    pub n: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sentence {
    pub template: String,
    pub holes: Vec<Hole>,
}

/// What a field of a JSON line says.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// A status, a code, a name the code has: a word, whatever it looks like.
    Code(String),
    /// Read as any text.
    Text(String),
    Value(Kind, String, Option<f64>),
}

impl Sentence {
    /// `other` after this one.
    pub fn join(&mut self, between: &str, other: Sentence) {
        if !self.template.is_empty() {
            self.template.push_str(between);
        }
        self.template.push_str(&other.template);
        self.holes.extend(other.holes);
    }

    /// The fields after what was said: ` status=404 cause="no weight"`.
    pub fn fields(&mut self, fields: &[(String, Said)], failing: bool) {
        let mut size = 0;
        let mut left = Hash::default();
        for (key, said) in fields {
            let mut one = Sentence {
                template: format!("{key}="),
                holes: Vec::new(),
            };
            match said {
                Said::Code(word) => one.template.push_str(word),
                Said::Text(text) => {
                    let read = sentence_of(text, failing);
                    let quote = if read.template.contains(' ') {
                        "\""
                    } else {
                        ""
                    };
                    one.template.push_str(quote);
                    one.join_raw(read);
                    one.template.push_str(quote);
                }
                Said::Value(kind, value, n) => {
                    one.template.push(MARK);
                    one.holes.push(Hole {
                        kind: *kind,
                        value: short(value),
                        n: *n,
                    });
                }
            }
            size += one.template.len();
            if size > FIELDS || self.holes.len() + one.holes.len() > 2 * HOLES {
                left.add(&one.template);
            } else {
                self.join(" ", one);
            }
        }
        if let Some(word) = left.word() {
            self.template.push_str(&word);
        }
    }

    fn join_raw(&mut self, other: Sentence) {
        self.template.push_str(&other.template);
        self.holes.extend(other.holes);
    }

    /// The template with its values named: `{0}`, `{1}`.
    pub fn say(template: &str) -> String {
        let mut out = String::with_capacity(template.len() + 8);
        let mut n = 0;
        for c in template.chars() {
            if c == MARK {
                out.push_str(&format!("{{{n}}}"));
                n += 1;
            } else {
                out.push(c);
            }
        }
        out
    }
}

/// Words too many to be told, as one word: other words give another.
#[derive(Default)]
struct Hash(Option<Sha256>);

impl Hash {
    fn add(&mut self, word: &str) {
        let hash = self.0.get_or_insert_with(Sha256::new);
        hash.update(word.as_bytes());
        hash.update([0]);
    }

    fn word(self) -> Option<String> {
        self.0
            .map(|hash| format!(" …{}", hex::encode(&hash.finalize()[..4])))
    }
}

/// `text` on one line: no colors, no control or invisible characters, one space for any run of them.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max));
    let mut chars = text.chars().peekable();
    let mut space = false;
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence: `ESC [ … letter`.
            if chars.next_if_eq(&'[').is_some() {
                while chars
                    .next_if(|c| !('\u{40}'..='\u{7e}').contains(c))
                    .is_some()
                {}
                chars.next();
            }
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            space = true;
            continue;
        }
        if invisible(c) {
            continue;
        }
        if out.len() + c.len_utf8() >= max {
            break;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

/// Characters that draw nothing, or turn the text around.
pub fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// The sentence of one line.
pub fn sentence(line: &str) -> Sentence {
    sentence_of(line, false)
}

/// The sentence of a text. `failing`: it is known to be about a failure, though its words may not
/// say so, and what may be a code in it is one.
pub fn sentence_of(line: &str, failing: bool) -> Sentence {
    let text = clean(line, READ);
    let mut scan = Scan::new(&text[skip_clock(&text)..]);
    scan.errorish = failing.then_some(true);
    scan.run();
    Sentence {
        template: scan.out,
        holes: scan.holes,
    }
}

/// The codes in a text that is not told: each once, in order.
pub fn codes(text: &str, failing: bool) -> String {
    let mut scan = Scan::new(text);
    scan.errorish = failing.then_some(true);
    scan.codes = Some(Vec::new());
    scan.read();
    scan.told()
}

/// The time a logger puts first says nothing the line's own time doesn't: `[…]`, `time=…` too.
fn skip_clock(text: &str) -> usize {
    let b = text.as_bytes();
    // `E1223 10:05:03.123456`: the level's letter, the month and the day, then the time.
    if matches!(b.first(), Some(b'I' | b'W' | b'E' | b'F')) && b.get(5) == Some(&b' ') {
        let day = run(b, 1, u8::is_ascii_digit);
        if let Some(end) = time(b, 6).filter(|end| day == 5 && b.get(*end) == Some(&b' ')) {
            return end + 1;
        }
    }
    let mut i = 0;
    for key in ["time=", "ts=", "timestamp=", "at="] {
        if text.starts_with(key) {
            i = key.len();
        }
    }
    let open = b
        .get(i)
        .filter(|c| matches!(c, b'[' | b'"' | b'('))
        .copied();
    i += usize::from(open.is_some());
    let clock = date(b, i).or_else(|| epoch(b, i));
    let Some(mut end) = clock.or_else(|| named_date(b, i)) else {
        return 0;
    };
    if let Some(open) = open {
        let close = match open {
            b'[' => b']',
            b'(' => b')',
            q => q,
        };
        if b.get(end) != Some(&close) {
            return 0;
        }
        end += 1;
    }
    // A time followed by nothing is the whole line; by a letter, it is part of a word.
    let rest = &b[end.min(b.len())..];
    let gap = rest
        .iter()
        .take_while(|c| matches!(c, b' ' | b'-' | b'|' | b':' | b','))
        .count();
    if gap == 0 && open.is_none() || rest.len() == gap {
        return 0;
    }
    end + gap
}

/// Seconds, or milliseconds, since 1970, as `ts=1766484000.123` writes them.
fn epoch(b: &[u8], i: usize) -> Option<usize> {
    let end = i + b[i.min(b.len())..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    ((end - i == 10 || end - i == 13) && b[i] == b'1').then(|| fraction(b, end))
}

struct Scan<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    out: String,
    holes: Vec<Hole>,
    /// The last three words, when nothing but punctuation stands between them and here; of
    /// several articles, only the last.
    word: &'a str,
    before: &'a str,
    third: &'a str,
    /// The text is about a failure: known, or by its words; asked once.
    errorish: Option<bool>,
    /// By its words alone.
    fails: Option<bool>,
    /// It is a database's query; asked once.
    sql: Option<bool>,
    /// A method and an address were read, and no status yet.
    request: bool,
    /// The status stood before the method: `404 GET /orders/57`.
    answered: bool,
    /// No closing quote of this kind from here on.
    unclosed: Vec<char>,
    /// The quoted texts being read as words: until its end, a quote of the same kind opens nothing.
    closing: Vec<(char, usize)>,
    /// Set while what is read is told no more, but for the codes in it.
    codes: Option<Vec<&'a str>>,
    /// The ends of the runs already found to hold no email address, and no id of mixed letters.
    no_email: usize,
    no_mixed: usize,
    /// The last value is a list of several.
    list: bool,
}

impl<'a> Scan<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s,
            b: s.as_bytes(),
            i: 0,
            out: String::with_capacity(s.len()),
            holes: Vec::new(),
            word: "",
            before: "",
            third: "",
            errorish: None,
            fails: None,
            sql: None,
            request: false,
            answered: false,
            unclosed: Vec::new(),
            closing: Vec::new(),
            codes: None,
            no_email: 0,
            no_mixed: 0,
            list: false,
        }
    }

    fn at(&self, i: usize) -> u8 {
        self.b.get(i).copied().unwrap_or(0)
    }

    fn query(&mut self) -> bool {
        *self.sql.get_or_insert_with(|| words::sql(self.s))
    }

    fn failing(&mut self) -> bool {
        self.errorish == Some(true) || self.fails()
    }

    /// The words say so, not only the level: what a number may be a status by.
    fn fails(&mut self) -> bool {
        *self.fails.get_or_insert_with(|| words::errorish(self.s))
    }

    fn hole(&mut self, end: usize, kind: Kind, n: Option<f64>) {
        let value = &self.s[self.i..end];
        self.i = end;
        self.word = "";
        self.before = "";
        if self.codes.is_some() {
            return self.out.push(MARK);
        }
        // `[1, 2, 3]` is one list, whatever its length; `Order 57, 3 items` is not.
        let tail = self.out.trim_end_matches(' ');
        if let Some(last) = self.holes.last_mut()
            && last.kind == kind
            && let Some(list) = tail.strip_suffix(',').and_then(|t| t.strip_suffix(MARK))
            && (self.list || list.ends_with(['[', '(']) || matches!(self.b.get(end), Some(b',')))
        {
            let keep = list.len() + MARK.len_utf8();
            self.list = true;
            if last.value.len() < VALUE {
                last.value.push_str(", ");
                last.value.push_str(&short(value));
            }
            last.n = None;
            self.out.truncate(keep);
            return;
        }
        self.list = false;
        self.holes.push(Hole {
            kind,
            value: short(value),
            n,
        });
        self.out.push(MARK);
    }

    fn words(&mut self, end: usize) {
        self.out.push_str(&self.s[self.i..end]);
        self.i = end;
    }

    /// `self.i..end` is a word, kept as it is.
    fn keep(&mut self, end: usize) {
        let word = &self.s[self.i..end];
        if !words::article(self.word) {
            self.third = self.before;
            self.before = self.word;
        }
        self.word = word;
        self.words(end);
    }

    /// `self.i..end` is a code: told also when nothing else is.
    fn code(&mut self, end: usize) {
        let word = &self.s[self.i..end];
        if let Some(codes) = &mut self.codes
            && !codes.contains(&word)
            && codes.len() < 200
        {
            codes.push(word);
        }
        self.keep(end);
    }

    fn run(&mut self) {
        self.read();
        let from = self.i;
        if self.s[from..].trim().is_empty() {
            return;
        }
        // Words enough: the rest is one value, and its codes.
        let (out, holes) = (self.out.clone(), self.holes.clone());
        self.codes = Some(Vec::new());
        self.read();
        let codes = self.told();
        (self.out, self.holes) = (out, holes);
        self.holes.push(Hole {
            kind: Kind::Text,
            value: short(self.s[from..].trim_start()),
            n: None,
        });
        if !self.out.is_empty() && !self.out.ends_with(' ') {
            self.out.push(' ');
        }
        self.out.push(MARK);
        self.out.push_str(&codes);
    }

    /// The codes read, each after a space.
    fn told(&mut self) -> String {
        let codes = self.codes.take().unwrap_or_default();
        let mut out = String::new();
        for code in codes.iter().take(CODES) {
            out.push(' ');
            out.push_str(code);
        }
        let mut left = Hash::default();
        codes.iter().skip(CODES).for_each(|code| left.add(code));
        out.push_str(&left.word().unwrap_or_default());
        out
    }

    /// Words and values from here on, until there are enough.
    fn read(&mut self) {
        let mut prev = self.s[..self.i].chars().next_back().unwrap_or(' ');
        while self.i < self.b.len() {
            if self.codes.is_none() && (self.holes.len() >= HOLES || self.out.len() >= HEAD) {
                return;
            }
            let from = self.i;
            let c = self.at(from);
            if c.is_ascii() {
                self.ascii(c, prev);
            } else {
                self.wide(prev);
            }
            debug_assert!(self.i > from);
            prev = self.s[..self.i].chars().next_back().unwrap_or(' ');
        }
    }

    fn ascii(&mut self, c: u8, prev: char) {
        let boundary = !prev.is_ascii_alphanumeric() && !latin(prev);
        match c {
            b'0'..=b'9' if boundary => self.digits(),
            b'+' | b'-' if self.at(self.i + 1).is_ascii_digit() && signs(prev) => self.digits(),
            b'a'..=b'z' | b'A'..=b'Z' if boundary => self.letters(),
            b'"' | b'\'' if c == b'"' || boundary => self.quoted(char::from(c), char::from(c)),
            b'-' if self.out == "\u{1} - " && self.b[self.i..].starts_with(b"- [") => {
                self.hole(self.i + 1, Kind::Text, None);
            }
            b'/' if signs(prev) || prev == '"' => self.path(self.i),
            b'$' if self.at(self.i + 1).is_ascii_digit() && boundary => {
                // A statement's parameter; `$12.50` is an amount.
                let end = run(self.b, self.i + 1, u8::is_ascii_digit);
                if self.at(end) == b'.' || self.at(end) == b',' && self.at(end + 1).is_ascii_digit()
                {
                    self.words(self.i + 1);
                } else {
                    self.hole(end, Kind::Number, None);
                }
            }
            b'=' if self.out.ends_with(')') && self.at(self.i + 1) == b'(' => self.pair(),
            b'=' => self.assigned(),
            b':' if boundary && self.at(self.i + 1) == b':' => {
                if !self.address6_from(self.i) {
                    self.words(self.i + 2);
                }
            }
            b'[' if self.bracketed6() => {}
            _ => self.words(self.i + 1),
        }
    }

    /// Anything outside ASCII: other quotes, other digits, letters with accents.
    fn wide(&mut self, prev: char) {
        let c = self.s[self.i..].chars().next().unwrap_or(' ');
        let end = self.i + c.len_utf8();
        let close = match c {
            '“' | '„' => '”',
            '‘' => '’',
            '«' => '»',
            '「' => '」',
            '『' => '』',
            _ => '\0',
        };
        if close != '\0' {
            return self.quoted(c, close);
        }
        if latin(c) && !prev.is_ascii_alphanumeric() && !latin(prev) {
            return self.letters();
        }
        if c.is_numeric() {
            let len: usize = self.s[self.i..]
                .chars()
                .take_while(|c| !c.is_ascii() && c.is_numeric())
                .map(char::len_utf8)
                .sum();
            return self.hole(self.i + len, Kind::Number, None);
        }
        // 終了コード 134: the words of a language without spaces, whole.
        let len: usize = self.s[self.i..]
            .chars()
            .take_while(|c| !c.is_ascii() && c.is_alphabetic() && !latin(*c))
            .map(char::len_utf8)
            .sum();
        if len > 0 {
            self.keep(self.i + len);
        } else {
            self.words(end);
        }
    }

    // ── Numbers ────────────────────────────────────────────────────────────────────────────

    fn digits(&mut self) {
        let from = self.i;
        let signed = usize::from(!self.at(from).is_ascii_digit());
        // `main.rs:10:15` is a line and a column; `labels/12/23/57.pdf` a path.
        if !self.out.ends_with([':', '/'])
            && let Some(end) = date(self.b, from)
        {
            return self.hole(end, Kind::Time, None);
        }
        if let Some(end) = ip4(self.b, from) {
            return self.hole(end, Kind::Address, None);
        }
        if self.address6_from(from) || self.email(from) {
            return;
        }
        if signed == 0
            && let Some(end) = self.long_id(from, self.b.len())
        {
            return self.hole(end, Kind::Id, None);
        }
        let first = from + signed;
        let whole = run(self.b, first, u8::is_ascii_digit);
        // An id that begins with a digit, or a word that does (`2fa`, `5xx`).
        let token = run(self.b, first, |c| c.is_ascii_alphanumeric());
        if signed == 0 && token > whole {
            if let Some((end, kind, n)) = measure(self.s, from) {
                return self.hole(end, kind, n);
            }
            // `12kg` is `12`, and what it is of; so is `1.5kg`.
            if words::weight(&self.s[whole..token]) {
                let n = self.s[from..whole].parse().ok();
                return self.hole(whole, Kind::Number, n);
            }
            // `3e8`.
            let (end, n, _) = number(self.b, from);
            if end >= token && !self.b[from..token].starts_with(b"0") {
                return self.hole(end, Kind::Number, n);
            }
            return self.letters();
        }
        if self.literal_number(from, whole) {
            return self.code(whole);
        }
        if let Some((end, kind, n)) = measure(self.s, from) {
            return self.hole(end, kind, n);
        }
        let (end, n, version) = number(self.b, from);
        // `550 5.1.1`: the second says why.
        if version && self.word.len() == 3 && enhanced(self.word.as_bytes()[0], &self.s[from..end])
        {
            return self.code(end);
        }
        self.hole(end, if version { Kind::Id } else { Kind::Number }, n);
    }

    /// The digits at `from..end` are a word: an exit code, an HTTP status, an error's number.
    /// Where it can't be told, they are: a sentence too many is seen, one too few hides a failure.
    fn literal_number(&mut self, from: usize, end: usize) -> bool {
        let next = self.at(end);
        let len = end - from - usize::from(!self.b[from].is_ascii_digit());
        // `{0}` in a line would read as one of our own values.
        if next == b'}' && self.out.ends_with('{') {
            return false;
        }
        if len > 10 || next == b'.' && self.at(end + 1).is_ascii_digit() || next == b'%' {
            return false;
        }
        let (word, before) = (self.word, self.before);
        if words::before_number_code(word) && len <= 5 {
            return !words::code_of_a_thing(before);
        }
        // `código de retorno 404`.
        if words::of_a_program(word) && words::before_number_code(before) && len <= 5 {
            return true;
        }
        // `the code was 1006`.
        if words::link(word) && words::before_number_code(before) && len <= 5 {
            return !words::code_of_a_thing(self.third);
        }
        let error = word.eq_ignore_ascii_case("error");
        if error && before.eq_ignore_ascii_case("os") {
            return true;
        }
        let goes = &self.s[end..];
        // `ERROR 1062 (23000)`.
        if error && len == 4 && goes.starts_with(" (") {
            return true;
        }
        if len == 5 && next == b')' && self.out.ends_with('(') && self.after_code() {
            return true;
        }
        // `SQLSTATE[HY000] [2002]`, `NOT_LEADER (6)`, `curl: (6)`, `(1045, "Access denied")`.
        if len <= 5
            && (next == b']' && self.out.ends_with("] [") && before == "SQLSTATE"
                || next == b')'
                    && self.out.ends_with('(')
                    && !word.is_empty()
                    && !words::thing(word)
                    && self.fails()
                || len >= 4
                    && self.out.ends_with('(')
                    && !self.query()
                    && goes.starts_with(',')
                    && goes.get(1..3).is_some_and(|g| matches!(g, " \"" | " '"))
                || next == b')' && self.out.ends_with(": (") && !words::thing(word)
                || next == b')'
                    && self.out.ends_with('(')
                    && word.len() >= 3
                    && word.bytes().all(|c| c.is_ascii_uppercase())
                    && !words::thing(word))
        {
            return true;
        }
        // "returned 503 rows" counts something.
        let counts = next == b' '
            && self.at(end + 1).is_ascii_lowercase()
            && !words::after_status(first_word(&goes[1..]));
        let alone = matches!(
            next,
            0 | b' ' | b':' | b')' | b']' | b',' | b';' | b'.' | b'"' | b'\''
        ) && !(next == b' ' && unit(self.s, end + 1, true).is_some())
            || next >= 0x80;
        if alone && self.ends(&self.s[from..end], len, counts, goes) {
            return true;
        }
        if len != 3 || !(b'1'..=b'5').contains(&self.b[from]) {
            return false;
        }
        let digits = &self.s[from..end];
        // `404 GET /orders/57`, `[404] GET …`: before what was asked.
        let asked = goes.trim_start_matches([' ', ']', ')', '-', '|', ':', ',']);
        let method = first_word(asked);
        if words::method(method) && asked[method.len()..].starts_with([' ', '"']) {
            self.answered = true;
            return true;
        }
        if goes
            .get(1..)
            .is_some_and(|g| enhanced(self.b[from], first_word_of_digits(g)))
        {
            return true;
        }
        let after = goes.trim_start_matches([' ', ':', ',', '-']);
        let speaks = word.is_empty() || words::before_status(word) || words::link(word);
        if words::reason(digits, after, speaks) {
            self.request = false;
            return true;
        }
        let bad = self.b[from] >= b'4';
        let piped = self.out.ends_with("| ") && goes.starts_with(" |");
        let named = words::before_status(word) || words::link(word) && words::before_status(before);
        // `500 internal server error` counts nothing; `500 orders` does.
        let goes_on = counts;
        let counts = counts
            && !error
            && !(bad && (words::protocol(word) || !words::counted(first_word(&goes[1..]))));
        let literal = piped
            || named
                && !counts
                && (bad
                    || next == b':' && word == "failed"
                    || !matches!(
                        word,
                        "got" | "received" | "returned" | "failed" | "completed"
                    ))
            || self.request && !counts && (word.is_empty() || words::link(word))
            || bad && alone && !counts && self.may_be_a_status(digits, goes_on, goes);
        if literal {
            self.request = false;
        }
        literal
    }

    /// An error's number, or how something ended: `MySQL error 1213`, `exited with 137`, `closed: 1006`.
    fn ends(&self, digits: &str, len: usize, counts: bool, goes: &str) -> bool {
        let (word, before) = (self.word, self.before);
        // `ERROR 57 --- [main]`, `ERROR [57]`: the process that wrote it.
        if words::before_error_number(word)
            || words::link(word) && words::before_error_number(before)
        {
            let many = counts && (len < 4 || self.out.ends_with(": "));
            return !many && !goes.starts_with(" ---") && !self.out.ends_with('[');
        }
        if len > 5 || counts {
            return false;
        }
        // A socket's own numbers begin at 1000.
        let tied = self.out.ends_with(['(', ':', '='])
            || self.out.ends_with(": ")
            || word.eq_ignore_ascii_case("exited")
            || len == 4 && digits.starts_with("10");
        words::ended(word) && tied
            || words::link(word) && words::ended(before)
            || word == "returned" && words::program(before)
            || word == "alert" && matches!(before, "SSL" | "TLS")
    }

    /// A number from 400 to 599 where nothing says what it is: a status, if something failed and
    /// the word before it isn't one that numbers have.
    /// `goes_on`: a word that may be what it counts comes next (`wanted 503 left 3`).
    fn may_be_a_status(&mut self, digits: &str, goes_on: bool, goes: &str) -> bool {
        let next = goes.bytes().next().unwrap_or(0);
        // `redis:443`, `main.rs:450`; `[2026-12-23 10:05:03] [450] [ERROR]`: its process.
        if self.out.ends_with(':')
            || self.out == "[" && goes.starts_with("] [")
            || words::thing(self.word)
            || words::names_one(self.word)
        {
            return false;
        }
        words::before_status(self.before)
            || next == b')' && self.out.ends_with('(') && !self.word.is_empty()
            || next == b':' && self.out.is_empty()
            || self.failing()
                && (self.fails() || !goes_on)
                && digits.parse().is_ok_and(words::failed_status)
    }

    fn after_code(&self) -> bool {
        self.word.len() == 4 && self.word.bytes().all(|c| c.is_ascii_digit())
    }

    // ── Words, and ids that look like them ─────────────────────────────────────────────────

    fn letters(&mut self) {
        let from = self.i;
        if let Some(end) = named_date(self.b, from) {
            return self.hole(end, Kind::Time, None);
        }
        if self.email(from) || self.address6_from(from) {
            return;
        }
        let end = word_end(self.s, from);
        if self.b[end..].starts_with(b"://")
            && self.b[from..end].iter().all(u8::is_ascii_alphanumeric)
        {
            return self.url(end);
        }
        let token = &self.s[from..end];
        if token.starts_with("eyJ") && token.len() > 16 {
            // A signed token: its three parts are one value.
            let end = run(self.b, from, |c| {
                c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')
            });
            return self.hole(end, Kind::Id, None);
        }
        // `HTTP/1.1`, `TLSv1.3`: the version of a protocol is part of its name.
        if matches!(token, "HTTP" | "TLSv1" | "TLS" | "SSH") {
            let version = run(self.b, end, |c| {
                c.is_ascii_digit() || matches!(c, b'/' | b'.')
            });
            if version > end + 1 && self.b[version - 1].is_ascii_digit() {
                let end = version;
                self.before = self.word;
                self.word = token;
                return self.words(end);
            }
        }
        if let Some(end) = self
            .long_id(from, self.b.len())
            .or_else(|| version_named(self.b, from))
            .or_else(|| base64(self.b, from))
            .or_else(|| self.label(from))
        {
            return self.hole(end, Kind::Id, None);
        }
        // Who asked, in an access log: `10.0.0.7 - ana [23/Dec/2026…`; `-` when nobody said.
        if self.out == "\u{1} - " && self.b[end..].starts_with(b" [") {
            return self.hole(end, Kind::Text, None);
        }
        let next = self.at(end);
        // `sha-256`, `ORA-01555`.
        if next == b'-' && self.at(end + 1).is_ascii_digit() {
            let digits = run(self.b, end + 1, u8::is_ascii_digit);
            if words::dashed_tech(token) || words::dashed_code(token) {
                let digits = if token == "CVE" || token == "RUSTSEC" {
                    run(self.b, digits, |c| c.is_ascii_digit() || *c == b'-')
                } else {
                    digits
                };
                return if words::dashed_code(token) {
                    self.code(digits)
                } else {
                    self.keep(digits)
                };
            }
        }
        if words::method(token) && next == b' ' {
            self.keep(end);
            let from = self.i + 1;
            if self.at(from) == b'/' {
                self.words(from);
                self.path(from);
                self.request = !self.answered;
            } else if self.s[from..].starts_with("http") || self.at(from) == b'"' {
                self.request = !self.answered;
            }
            return;
        }
        match self.shape(token) {
            Shape::Word if words::says_why(token) || token.starts_with("0x") => self.code(end),
            Shape::Word => self.keep(end),
            Shape::Id => self.hole(self.pod(end), Kind::Id, None),
            Shape::Numbered(letters) => {
                self.words(from + letters);
                let n = self.s[self.i..end].parse().ok();
                self.hole(end, Kind::Number, n);
            }
        }
    }

    /// `7d9f8b6c5d-x2x4z`: the end of a pod's name, whose letters are never a word's (it has no
    /// vowel), belongs to the id before it.
    fn pod(&self, end: usize) -> usize {
        let last = run(self.b, end + 1, |c| {
            matches!(c, b'b'..=b'z' | b'2' | b'4'..=b'9')
                && !matches!(c, b'e' | b'i' | b'o' | b'u' | b'y')
        });
        let pod = self.at(end) == b'-'
            && last == end + 6
            && !self.at(last).is_ascii_alphanumeric()
            && !matches!(self.at(last), b'-' | b'_');
        if pod { last } else { end }
    }

    fn shape(&mut self, token: &str) -> Shape {
        if !token.bytes().any(|c| c.is_ascii_digit()) {
            return if random(token.as_bytes()) || self.lettered(token) {
                Shape::Id
            } else {
                Shape::Word
            };
        }
        if words::tech(token) || words::known_code(token) {
            return Shape::Word;
        }
        if words::code_shape(token) && self.code_here(token) {
            return Shape::Word;
        }
        // `failed with 0xC0000005`: Windows' own statuses begin with 8 or C.
        let b = token.as_bytes();
        if b.len() == 10
            && token.starts_with("0x")
            && matches!(b[2] | 0x20, b'8' | b'c')
            && hex(b)
            && (words::before_code(self.word)
                || words::before_number_code(self.word)
                || matches!(self.word, "hr" | "HRESULT")
                || self.failing())
        {
            return Shape::Word;
        }
        let (mut turns, mut digits, mut longest, mut letters) = (0, 0, 0, 0);
        for (i, c) in b.iter().enumerate() {
            let digit = c.is_ascii_digit();
            digits += usize::from(digit);
            letters = if digit { 0 } else { letters + 1 };
            longest = longest.max(letters);
            turns += usize::from(i > 0 && digit != b[i - 1].is_ascii_digit());
        }
        let first = b.iter().take_while(|c| !c.is_ascii_digit()).count();
        if hex(b) || random(b) {
            return Shape::Id;
        }
        match turns {
            1 if first >= 3 && self.lettered(&token[..first]) => Shape::Id,
            1 if first >= 3 => Shape::Numbered(first),
            // `OrderV2Handler`, `S3Client`; `base64encoded`. Capitals alone with a digit among them are an id.
            1 | 2
                if first > 0
                    && digits <= 2
                    && longest >= 4
                    && b.iter().any(u8::is_ascii_lowercase)
                    && words::cased(&token[..first])
                    && words::cased(&token[first + digits..])
                    && !(self.of_a_kind() && b.iter().any(u8::is_ascii_uppercase))
                    && (matches!(b[first - 1], b'V' | b'v')
                        || !words::thing(self.word) && !words::names_one(self.word)
                        || words::tech(&token[..first + digits]))
                    && (b[first + digits..]
                        .first()
                        .is_none_or(u8::is_ascii_uppercase)
                        || words::tech(&token[..first + digits])) =>
            {
                Shape::Word
            }
            _ => Shape::Id,
        }
    }

    /// After `sess_`: a word there is written in small letters too.
    fn of_a_kind(&self) -> bool {
        self.out.strip_suffix('_').is_some_and(|out| {
            let kind = out.bytes().rev().take_while(u8::is_ascii_lowercase).count();
            (2..=6).contains(&kind)
        })
    }

    /// An id that has no digit by chance: `sess_OjCEFBWX`, `order KQXMPR`.
    fn lettered(&self, token: &str) -> bool {
        if !(5..=40).contains(&token.len()) || !token.bytes().all(|c| c.is_ascii_alphabetic()) {
            return false;
        }
        let capitals = token.bytes().filter(u8::is_ascii_uppercase).count();
        if capitals > 0 && capitals < token.len() {
            let kind = self.of_a_kind();
            let first = token.as_bytes()[0].is_ascii_uppercase();
            return !words::cased(token)
                || kind && capitals > usize::from(first) && !words::named(token);
        }
        // Of one case it may be a word nobody can say, where the name of one of many stands.
        (words::thing(self.word) || words::names_one(self.word))
            && !words::loud_code(token)
            && words::unspoken(token, if capitals > 0 { 3 } else { 4 })
    }

    /// `P2002` where an error's code stands; `parcel P1001` is a parcel.
    fn code_here(&mut self, token: &str) -> bool {
        if words::before_code(self.word)
            || words::ended(self.word)
            || words::link(self.word)
                && (words::ended(self.before) || words::before_code(self.before))
        {
            return !words::code_of_a_thing(self.before);
        }
        let end = self.i + token.len();
        let start = self.out.is_empty();
        let alone = self.out.ends_with(['(', '[', '"', '\''])
            && matches!(self.at(end), b')' | b']' | b'"' | b'\'');
        // `src/a.ts(5,7): error TS2345: …` has it after the word; `E11000 duplicate key` first.
        (start || alone) && self.failing()
    }

    /// `ZX-81Q-7`, `QGH-4F21`: capitals and digits, in parts of which one has both.
    fn label(&self, from: usize) -> Option<usize> {
        let part = |from: usize| {
            run(self.b, from, |c| {
                c.is_ascii_uppercase() || c.is_ascii_digit()
            }) - from
        };
        let first = part(from);
        if first == 0 || self.at(from + first) != b'-' {
            return None;
        }
        let named = &self.s[from..from + first];
        if words::dashed_code(named) || words::before_code(named) || words::before_code(self.word) {
            return None;
        }
        let (mut at, mut mixes) = (from, false);
        for _ in 0..8 {
            let len = part(at);
            if len == 0 || len > 12 {
                return None;
            }
            let text = &self.b[at..at + len];
            let digits = text.iter().filter(|c| c.is_ascii_digit()).count();
            if digits > 0 && digits < len {
                if words::tech(&self.s[at..at + len]) {
                    return None;
                }
                mixes = true;
            }
            at += len;
            if self.at(at) != b'-' || part(at + 1) == 0 {
                break;
            }
            at += 1;
        }
        let ends = !self.at(at).is_ascii_alphanumeric() && !matches!(self.at(at), b'-' | b'_');
        (mixes && ends).then_some(at)
    }

    /// A UUID before `to`; or, where a run of letters, digits and dashes begins, an id made of all of it.
    fn long_id(&mut self, from: usize, to: usize) -> Option<usize> {
        let b = &self.b[..to];
        if let Some(end) = uuid(b, from) {
            return Some(end);
        }
        if from < self.no_mixed {
            return None;
        }
        // `cus_9s6XKzkNRiz8i3`: what the id is of stays a word.
        let kind = run(b, from, u8::is_ascii_lowercase);
        if (2..=6).contains(&(kind - from)) && self.at(kind) == b'_' {
            self.no_mixed = kind;
            return None;
        }
        let end = mixed(b, from);
        if end.is_err_and(|run| {
            self.no_mixed = run;
            true
        }) {
            return None;
        }
        end.ok()
    }

    fn email(&mut self, from: usize) -> bool {
        if from < self.no_email {
            return false;
        }
        let local = run(self.b, from, |c| {
            c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'%' | b'+' | b'-')
        });
        if self.at(local) != b'@' {
            self.no_email = local;
            return false;
        }
        let end = run(self.b, local + 1, |c| {
            c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-')
        });
        let host = self.s[local + 1..end].trim_end_matches(['.', '-']);
        let top = host.rsplit_once('.').map_or("", |(_, t)| t);
        if top.len() < 2 || !top.bytes().all(|c| c.is_ascii_alphabetic()) {
            self.no_email = local;
            return false;
        }
        self.hole(local + 1 + host.len(), Kind::Email, None);
        true
    }

    // ── Addresses ──────────────────────────────────────────────────────────────────────────

    /// `scheme` ends where `://` begins.
    fn url(&mut self, scheme: usize) {
        let web = self.s[self.i..scheme].starts_with("http");
        self.words(scheme + 3);
        let from = self.i;
        let end = run(self.b, from, |c| address_char(*c));
        let host = from
            + self.b[from..end]
                .iter()
                .take_while(|c| !matches!(c, b'/' | b'?' | b'#'))
                .count();
        if let Some(ip) = ip4(self.b, from).filter(|e| *e <= host) {
            self.hole(ip, Kind::Address, None);
        } else if self.at(from) == b'[' {
            let close = run(&self.b[..host], from, |c| *c != b']');
            let end = run(self.b, close + 1, |c| c.is_ascii_digit() || *c == b':').min(host);
            if close < host {
                self.hole(end, Kind::Address, None);
            }
        }
        self.pieces(host, false);
        self.path(from);
        // `fetch http://shop/57: 502`.
        self.request = web && !self.answered;
    }

    /// From here to the end of the address: `/orders/57?page=2`.
    fn path(&mut self, from: usize) {
        let mut end = run(self.b, self.i.max(from), |c| address_char(*c));
        // The sentence's own full stop, or the bracket it stands in.
        while end > self.i && matches!(self.b[end - 1], b'.' | b',' | b':' | b';' | b')' | b']') {
            end -= 1;
        }
        let query = self.i
            + self.b[self.i..end]
                .iter()
                .take_while(|c| **c != b'?')
                .count();
        self.pieces(query, true);
        while self.i < end {
            // `?page=`, `&sort=`: the names stay, the values go.
            let asked = &self.b[..end];
            let name = run(asked, (self.i + 1).min(end), |c| {
                !matches!(c, b'=' | b'&' | b'#')
            });
            self.words(name);
            if self.at(name) == b'=' && name < end {
                self.words(name + 1);
                let value = run(asked, name + 1, |c| !matches!(c, b'&' | b'#'));
                if value > self.i {
                    let kind = kind_of(&self.s[self.i..value]).0;
                    self.hole(value, kind, None);
                }
            }
        }
        self.word = "";
        self.before = "";
    }

    /// The parts of a host or of a path, up to `end`: an id among them is a value.
    fn pieces(&mut self, end: usize, path: bool) {
        // Where the segment being read ends: found once, however many words it has.
        let mut part = self.i;
        while self.i < end {
            if !self.at(self.i).is_ascii_alphanumeric() && self.at(self.i) != b'%' {
                self.words(self.i + char_len(self.b, self.i));
                continue;
            }
            if self.i >= part {
                part = run(&self.b[..end], self.i, |c| {
                    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'%' | b'~' | b'+')
                });
                if self.b[self.i..part].contains(&b'%') {
                    self.hole(part, Kind::Text, None);
                    continue;
                }
            }
            if let Some(id) = self.long_id(self.i, part) {
                self.hole(id, Kind::Id, None);
            } else {
                let word = run(self.b, self.i, |c| c.is_ascii_alphanumeric()).min(part);
                if word == self.i {
                    self.words(self.i + 1);
                    continue;
                }
                let token = &self.s[self.i..word];
                if token.bytes().all(|c| c.is_ascii_digit()) {
                    let kind = if path { Kind::Id } else { Kind::Number };
                    self.hole(word, kind, None);
                    continue;
                }
                match self.shape(token) {
                    Shape::Word => self.words(word),
                    Shape::Id => self.hole(word, Kind::Id, None),
                    Shape::Numbered(letters) => {
                        self.words(self.i + letters);
                        self.hole(word, if path { Kind::Id } else { Kind::Number }, None);
                    }
                }
            }
        }
    }

    /// `[2001:db8::57]:443`.
    fn bracketed6(&mut self) -> bool {
        let near = &self.b[..self.b.len().min(self.i + 48)];
        let close = run(near, self.i + 1, |c| {
            c.is_ascii_hexdigit() || matches!(c, b':' | b'.')
        });
        if self.at(close) != b']'
            || self.s[self.i + 1..close]
                .parse::<std::net::Ipv6Addr>()
                .is_err()
        {
            return false;
        }
        let port = run(self.b, close + 2, u8::is_ascii_digit);
        let port = self.at(close + 1) == b':' && port > close + 2;
        let end = if port {
            run(self.b, close + 2, u8::is_ascii_digit)
        } else {
            close + 1
        };
        self.hole(end, Kind::Address, None);
        true
    }

    /// An IPv6 or a hardware address.
    fn address6_from(&mut self, from: usize) -> bool {
        // Cheap first: a colon within its first five characters.
        if !self.b[from..self.b.len().min(from + 5)].contains(&b':') {
            return false;
        }
        let near = &self.b[..self.b.len().min(from + 48)];
        let end = run(near, from, |c| {
            c.is_ascii_hexdigit() || matches!(c, b':' | b'.')
        });
        let text = self.s[from..end].trim_end_matches('.');
        let end = from + text.len();
        let next = self.at(end);
        if text.len() > 45 || next.is_ascii_alphanumeric() || next == b'_' {
            return false;
        }
        let mac = text.len() == 17
            && text.split(':').all(|p| p.len() == 2)
            && text.matches(':').count() == 5;
        if !mac && text.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        // `db::add` is a name.
        if !text.bytes().any(|c| c.is_ascii_digit()) && text.matches(':').count() < 4 {
            return false;
        }
        self.hole(end, Kind::Address, None);
        true
    }

    // ── Values in quotes, and after an equals sign ─────────────────────────────────────────

    fn quoted(&mut self, open: char, close: char) {
        let from = self.i + open.len_utf8();
        let inside = |(c, end): &(char, usize)| *c == close && self.i <= *end;
        if self.unclosed.contains(&close) || self.closing.iter().any(inside) {
            return self.words(from);
        }
        let mut end = from;
        loop {
            let Some(at) = self.s[end..].find(close) else {
                self.unclosed.push(close);
                return self.words(from);
            };
            end += at;
            let escaped = self.b[end - 1] == b'\\' && end > from;
            // An apostrophe inside a word closes nothing: 'can't connect'.
            let inside = close == '\'' && self.at(end + 1).is_ascii_alphanumeric();
            if !escaped && !inside {
                break;
            }
            end += close.len_utf8();
        }
        let text = &self.s[from..end];
        let after = end + close.len_utf8();
        if !text.is_empty() && self.reads(text, after) {
            self.words(from);
            self.closing.retain(|(c, _)| *c != close);
            self.closing.push((close, end));
            return;
        }
        // `'a', 'b', 'c'` is one list.
        let quote = &self.s[self.i..from];
        let list = self
            .out
            .trim_end_matches(' ')
            .strip_suffix(',')
            .filter(|o| {
                o.strip_suffix(close)
                    .and_then(|o| o.strip_suffix(MARK))
                    .is_some_and(|o| o.ends_with(quote))
            });
        if let Some(list) = list {
            let keep = list.len();
            self.out.truncate(keep);
            if let Some(last) = self.holes.last_mut() {
                if last.value.len() < VALUE {
                    last.value.push_str(", ");
                    last.value.push_str(&short(text));
                }
                last.kind = Kind::Text;
                last.n = None;
            }
            self.i = after;
            return;
        }
        self.list = false;
        let (kind, n) = kind_of(text);
        self.words(from);
        self.holes.push(Hole {
            kind,
            value: short(text),
            n,
        });
        self.out.push(MARK);
        self.i = end;
        self.words(after);
        self.word = "";
        self.before = "";
    }

    /// The quoted text says what happened, so it is read as words; else it is a value.
    fn reads(&mut self, text: &str, after: usize) -> bool {
        let next = self.s[after..].trim_start_matches(' ');
        let spaced = text.contains(' ');
        let key = next.starts_with([':', '=']) && !spaced;
        // `Error: 'Ana' not found` goes on after it: a value.
        let whole = next.is_empty()
            || next.starts_with([',', '}', ')', ']', ';'])
            // `key=` comes next, whatever its value.
            || next.bytes().take(64).take_while(|c| *c != b' ').any(|c| c == b'=');
        // `msg="ready"`, `Error: "the van is gone"`; `KeyError: 'weight'` names a value.
        let said = whole
            && (self.out.ends_with(['=', ':']) || spaced && self.out.ends_with(": "))
            && words::before_text(self.word);
        let word = !spaced
            && !text.bytes().any(|c| c.is_ascii_digit())
            && (words::before_word(self.word)
                || words::link(self.word) && words::before_word(self.before));
        let request = words::method(first_word(text)) && text.contains(" /");
        // `column "weight"`, `KeyError: 'weight'`, `'AccessDenied'`: a name the code has.
        let named = !spaced
            && words::name(text)
            && !self.query()
            && (words::before_name(self.word)
                || words::state(text)
                || next.starts_with("object ")
                || self.word == "name" && next.starts_with("is not defined")
                || whole && self.out.ends_with(": ") && words::before_code(self.word)
                || words::camel(text) && !words::names_one(self.word) && !words::thing(self.word));
        key || said
            || named
            || word
            || request
            || !spaced && (text.starts_with('/') || text.contains("://"))
            // A query is its words; so are the names it quotes.
            || spaced && words::sql(text)
            || !spaced && self.b[after - 1] == b'"' && self.query()
            || !text.contains(char::is_alphanumeric)
            || words::loud_code(text)
            || words::code_shape(text) && self.failing()
            || spaced && (words::errorish(text) || text.split(' ').any(words::loud_code))
    }

    /// Postgres: `Key (email)=(ana@acme.test) already exists.`
    fn pair(&mut self) {
        let from = self.i + 2;
        let close = self.s[from..].find(')').map(|n| from + n);
        self.words(from);
        if let Some(close) = close.filter(|c| *c > from) {
            let (kind, n) = kind_of(&self.s[from..close]);
            self.hole(close, kind, n);
        }
    }

    /// `user=ana`: after a key that names someone or something, a bare word is a value.
    fn assigned(&mut self) {
        let key = self.word;
        self.words(self.i + 1);
        let c = self.at(self.i);
        let bare = c != 0
            && !c.is_ascii_whitespace()
            && !matches!(c, b'"' | b'\'' | b'{' | b'[' | b'(' | b'=' | b'>');
        if !bare || !words::names_one(key) {
            return;
        }
        let end = run(self.b, self.i, |c| {
            !c.is_ascii_whitespace() && !matches!(c, b',' | b';' | b')' | b']' | b'}' | b'&' | b'"')
        });
        if end > self.i {
            let (kind, n) = kind_of(&self.s[self.i..end]);
            self.hole(end, kind, n);
        }
    }
}

enum Shape {
    Word,
    Id,
    /// Letters, then a number: `worker12`.
    Numbered(usize),
}

/// Bytes of a value kept.
pub const VALUE: usize = 120;

fn short(value: &str) -> String {
    if value.len() <= VALUE {
        return value.to_string();
    }
    format!("{}…", &value[..between(value, VALUE)])
}

/// Where to cut `text`, at `at` or a little before: between two words. Half a secret is told from no word, and a longer
/// half is known by how it begins.
pub fn between(text: &str, at: usize) -> usize {
    let at = text.floor_char_boundary(at);
    let near = text.floor_char_boundary(at.saturating_sub(100));
    if text[at..].starts_with(char::is_whitespace) {
        return at;
    }
    text[near..at]
        .rfind(char::is_whitespace)
        .map_or(at, |n| near + n)
}

/// What a value is, when the whole of it is one thing.
pub(super) fn kind_of(text: &str) -> (Kind, Option<f64>) {
    if text.len() > 80 {
        return (Kind::Text, None);
    }
    let mut scan = Scan::new(text);
    // Read alone: a quote or an equals sign in it is only text.
    if text.bytes().any(|c| matches!(c, b'"' | b'\'' | b'=')) {
        return (Kind::Text, None);
    }
    scan.run();
    match (scan.out.as_str(), scan.holes.as_slice()) {
        ("\u{1}", [hole]) => (hole.kind, hole.n),
        _ => (Kind::Text, None),
    }
}

/// The end of the run of bytes that `is` accepts.
fn run(b: &[u8], from: usize, is: impl Fn(&u8) -> bool) -> usize {
    let from = from.min(b.len());
    from + b[from..].iter().take_while(|c| is(c)).count()
}

fn char_len(b: &[u8], i: usize) -> usize {
    match b[i] {
        0..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// A letter with an accent: part of a word, unlike the letters of a language without spaces.
fn latin(c: char) -> bool {
    ('\u{c0}'..='\u{24f}').contains(&c) && c.is_alphabetic()
}

/// Letters (accents too) and digits from `from`.
fn word_end(s: &str, from: usize) -> usize {
    let b = s.as_bytes();
    let mut i = from;
    loop {
        i = run(b, i, |c| c.is_ascii_alphanumeric());
        match s[i..].chars().next() {
            Some(c) if latin(c) => i += c.len_utf8(),
            _ => return i,
        }
    }
}

/// What may stand before a sign or a path.
fn signs(prev: char) -> bool {
    matches!(
        prev,
        ' ' | '=' | ':' | '(' | '[' | ',' | '>' | '<' | '|' | '\'' | '{'
    ) || !prev.is_ascii() && !latin(prev)
}

/// `5.1.1` after a status that begins alike: mail's own code for why.
fn enhanced(status: u8, text: &str) -> bool {
    let mut parts = text.split('.');
    let mut part = || {
        parts
            .next()
            .is_some_and(|p| (1..=3).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit()))
    };
    matches!(status, b'2' | b'4' | b'5')
        && text.as_bytes().first() == Some(&status)
        && text.as_bytes().get(1) == Some(&b'.')
        && part()
        && part()
        && part()
        && !part()
}

/// Digits and dots from the start of `text`, at most eleven of them.
fn first_word_of_digits(text: &str) -> &str {
    let end = run(&text.as_bytes()[..text.len().min(11)], 0, |c| {
        c.is_ascii_digit() || *c == b'.'
    });
    &text[..end]
}

/// The first word of `text`, looked for in its first forty bytes.
fn first_word(text: &str) -> &str {
    let near = &text.as_bytes()[..text.len().min(40)];
    let ends = |c: &u8| matches!(c, b' ' | b',' | b';' | b':' | b'.' | b')' | b'"');
    let mut end = near.iter().position(ends).unwrap_or(near.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn address_char(c: u8) -> bool {
    !c.is_ascii_whitespace()
        && !matches!(
            c,
            b'"' | b'\'' | b'<' | b'>' | b'`' | b'|' | b'\\' | b'{' | b'}' | 1
        )
}

/// Seven or more hexadecimal digits with a letter and a digit among them, or `0x…`.
fn hex(b: &[u8]) -> bool {
    if b.len() > 2 && b[0] == b'0' && b[1] | 0x20 == b'x' {
        return b[2..].iter().all(u8::is_ascii_hexdigit);
    }
    b.len() >= 7
        && b.iter().all(u8::is_ascii_hexdigit)
        && (b.iter().any(u8::is_ascii_digit)
            || matches!(b.len(), 8 | 12 | 16 | 20 | 24 | 32 | 40 | 64))
}

/// Nobody wrote it as a word: letters, cases and digits change too often.
pub fn random(b: &[u8]) -> bool {
    let digits = b.iter().any(u8::is_ascii_digit);
    if b.len() < if digits { 10 } else { 16 } || !b.is_ascii() {
        return false;
    }
    run_length(b) < if digits { 3.2 } else { 2.5 }
}

/// How long letters of one case, or digits, go on for: a word's are long, an id's are short.
fn run_length(b: &[u8]) -> f64 {
    let class = |c: &u8| match c {
        b'0'..=b'9' => 0,
        b'A'..=b'Z' => 1,
        b'a'..=b'z' => 2,
        _ => 3,
    };
    let mut runs = 1;
    for (i, pair) in b.windows(2).enumerate() {
        let (a, z) = (class(&pair[0]), class(&pair[1]));
        // `Order`: a capital begins its word.
        let begins = a == 1 && z == 2 && (i == 0 || class(&b[i - 1]) != 1);
        runs += usize::from(a != z && !begins);
    }
    b.len() as f64 / runs as f64
}

fn uuid(b: &[u8], from: usize) -> Option<usize> {
    let end = from + 36;
    let text = b.get(from..end)?;
    let dashed = text.iter().enumerate().all(|(i, c)| {
        if matches!(i, 8 | 13 | 18 | 23) {
            *c == b'-'
        } else {
            c.is_ascii_hexdigit()
        }
    });
    (dashed && !b.get(end).is_some_and(u8::is_ascii_alphanumeric)).then_some(end)
}

/// An id of mixed cases and digits with dashes, underscores, or Base64's own signs in it
/// (`V1StGXR8_Z5jdHi6B-myT`): its end, or the end of the run that isn't one.
fn mixed(b: &[u8], from: usize) -> Result<usize, usize> {
    let end = run(b, from, |c| {
        c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'+' | b'/')
    });
    // The dashes it may end with are the sentence's.
    let text = b[from..end].trim_ascii_end();
    let any = |is: fn(&u8) -> bool| text.iter().any(is);
    let id = text.len() >= 16
        && any(u8::is_ascii_digit)
        && any(u8::is_ascii_lowercase)
        && any(u8::is_ascii_uppercase)
        && run_length(text) < 2.4;
    if id {
        Ok(run(b, end, |c| *c == b'='))
    } else {
        Err(end)
    }
}

/// `aZ9/x+Q==`: what ends in `==` was written in Base64.
fn base64(b: &[u8], from: usize) -> Option<usize> {
    let near = &b[..b.len().min(from + 200)];
    let end = run(near, from, |c| {
        c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/')
    });
    let ends = |c: Option<&u8>| {
        c.is_none_or(|c| {
            !c.is_ascii_alphanumeric() && !matches!(c, b'=' | b'"' | b'\'' | b'(' | b'$')
        })
    };
    let id = end - from >= 6
        && b[end..].starts_with(b"==")
        && ends(b.get(end + 2))
        && b[from..end].iter().any(|c| !c.is_ascii_lowercase());
    id.then_some(end + 2)
}

/// `v1.4.2`, `v2.1-rc1`.
fn version_named(b: &[u8], from: usize) -> Option<usize> {
    if b[from] | 0x20 != b'v' || !b.get(from + 1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let (end, _, _) = number(b, from + 1);
    b[from..end].contains(&b'.').then_some(end)
}

// ── Numbers with a unit ─────────────────────────────────────────────────────────────────────────

fn fraction(b: &[u8], end: usize) -> usize {
    if matches!(b.get(end), Some(b'.' | b',')) && b.get(end + 1).is_some_and(u8::is_ascii_digit) {
        run(b, end + 1, u8::is_ascii_digit)
    } else {
        end
    }
}

/// `12,099`, `1.234,56`, `-0.5`, `3e8`, `97%`: its end, its value, and whether it is a version (`1.4.2`).
fn number(b: &[u8], from: usize) -> (usize, Option<f64>, bool) {
    let signed = usize::from(!b[from].is_ascii_digit());
    let first = from + signed;
    let mut end = run(b, first, u8::is_ascii_digit);
    let mut groups = vec![(b' ', first, end)];
    while matches!(b.get(end), Some(b'.' | b',' | b'_'))
        && b.get(end + 1).is_some_and(u8::is_ascii_digit)
    {
        let next = run(b, end + 1, u8::is_ascii_digit);
        // `1, 2` has a space; `1,2,3` is a list, unless its groups have three digits.
        if b[end] != b'.' && next - end - 1 != 3 && !(b[end] == b',' && groups.len() <= 2) {
            break;
        }
        groups.push((b[end], end + 1, next));
        end = next;
    }
    let dots = groups.iter().filter(|g| g.0 == b'.').count();
    let threes = groups[1..].iter().all(|g| g.2 - g.1 == 3) && groups[0].2 - groups[0].1 <= 3;
    if dots >= 2 && !threes && groups[1..].iter().all(|g| g.0 == b'.') {
        // `1.4.2-rc.1+57` too.
        let more = if matches!(b.get(end), Some(b'-' | b'+')) {
            // No version is longer; one after another would each be read to the end of them all.
            run(&b[..b.len().min(end + 80)], end, |c| {
                c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.')
            })
        } else {
            end
        };
        let more = more - b[..more].iter().rev().take_while(|c| **c == b'.').count();
        return (more, None, true);
    }
    // The last separator begins the decimals, unless it only groups thousands.
    let decimals = match groups.last() {
        Some((b'.', a, z)) if groups.len() > 1 => dots == 1 && (z - a != 3 || groups.len() == 2),
        Some((b',', a, z)) if groups.len() > 1 => {
            z - a != 3 && groups[..groups.len() - 1].iter().all(|g| g.0 != b',')
        }
        _ => false,
    };
    let mut text = String::with_capacity(end - from);
    if b[from] == b'-' {
        text.push('-');
    }
    for (i, g) in groups.iter().enumerate() {
        if i > 0 && i == groups.len() - 1 && decimals {
            text.push('.');
        }
        text.push_str(std::str::from_utf8(&b[g.1..g.2]).unwrap_or(""));
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let sign = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let exponent = run(b, sign, u8::is_ascii_digit);
        if exponent > sign && !b.get(exponent).is_some_and(u8::is_ascii_alphanumeric) {
            text.push_str(std::str::from_utf8(&b[end..exponent]).unwrap_or(""));
            end = exponent;
        }
    }
    let n = text.parse().ok().filter(|n: &f64| n.is_finite());
    if b.get(end) == Some(&b'%') {
        end += 1;
    }
    (end, n, false)
}

/// Milliseconds, or bytes, in one of a unit. `apart`: the unit may stand after a space.
const UNITS: &[(&str, Kind, f64, bool)] = &[
    ("ms", Kind::Duration, 1.0, true),
    ("s", Kind::Duration, 1e3, true),
    ("µs", Kind::Duration, 1e-3, true),
    ("μs", Kind::Duration, 1e-3, true),
    ("us", Kind::Duration, 1e-3, false),
    ("ns", Kind::Duration, 1e-6, true),
    ("m", Kind::Duration, 6e4, false),
    ("h", Kind::Duration, 3.6e6, false),
    ("d", Kind::Duration, 8.64e7, false),
    ("sec", Kind::Duration, 1e3, true),
    ("secs", Kind::Duration, 1e3, true),
    ("second", Kind::Duration, 1e3, true),
    ("seconds", Kind::Duration, 1e3, true),
    ("millisecond", Kind::Duration, 1.0, true),
    ("milliseconds", Kind::Duration, 1.0, true),
    ("min", Kind::Duration, 6e4, true),
    ("mins", Kind::Duration, 6e4, true),
    ("minute", Kind::Duration, 6e4, true),
    ("minutes", Kind::Duration, 6e4, true),
    ("hour", Kind::Duration, 3.6e6, true),
    ("hours", Kind::Duration, 3.6e6, true),
    ("day", Kind::Duration, 8.64e7, true),
    ("days", Kind::Duration, 8.64e7, true),
    ("segundo", Kind::Duration, 1e3, true),
    ("segundos", Kind::Duration, 1e3, true),
    ("milissegundos", Kind::Duration, 1.0, true),
    ("minuto", Kind::Duration, 6e4, true),
    ("minutos", Kind::Duration, 6e4, true),
    ("hora", Kind::Duration, 3.6e6, true),
    ("horas", Kind::Duration, 3.6e6, true),
    ("dia", Kind::Duration, 8.64e7, true),
    ("dias", Kind::Duration, 8.64e7, true),
    ("ミリ秒", Kind::Duration, 1.0, true),
    ("秒", Kind::Duration, 1e3, true),
    ("分", Kind::Duration, 6e4, true),
    ("時間", Kind::Duration, 3.6e6, true),
    ("日間", Kind::Duration, 8.64e7, true),
    ("B", Kind::Size, 1.0, true),
    ("byte", Kind::Size, 1.0, true),
    ("bytes", Kind::Size, 1.0, true),
    ("kB", Kind::Size, 1e3, true),
    ("KB", Kind::Size, 1e3, true),
    ("kb", Kind::Size, 1e3, true),
    ("MB", Kind::Size, 1e6, true),
    ("mb", Kind::Size, 1e6, true),
    ("GB", Kind::Size, 1e9, true),
    ("gb", Kind::Size, 1e9, true),
    ("TB", Kind::Size, 1e12, true),
    ("KiB", Kind::Size, 1024.0, true),
    ("MiB", Kind::Size, 1048576.0, true),
    ("GiB", Kind::Size, 1073741824.0, true),
    ("TiB", Kind::Size, 1099511627776.0, true),
    ("K", Kind::Size, 1024.0, false),
    ("M", Kind::Size, 1048576.0, false),
    ("G", Kind::Size, 1073741824.0, false),
    ("Ki", Kind::Size, 1024.0, false),
    ("Mi", Kind::Size, 1048576.0, false),
    ("Gi", Kind::Size, 1073741824.0, false),
    ("k", Kind::Number, 1e3, false),
    ("x", Kind::Number, 1.0, false),
    ("st", Kind::Number, 1.0, false),
    ("nd", Kind::Number, 1.0, false),
    ("rd", Kind::Number, 1.0, false),
    ("th", Kind::Number, 1.0, false),
];

/// The unit right at `i`: how long it is, what it measures.
fn unit(s: &str, i: usize, apart: bool) -> Option<(usize, Kind, f64)> {
    let rest = s.get(i..)?;
    let first = rest.chars().next()?;
    if first.is_ascii() {
        let word = word_end(s, i);
        // `1m30s`: the letters up to the next digit.
        let letters = run(s.as_bytes(), i, u8::is_ascii_alphabetic);
        if letters < word && !s.as_bytes()[letters].is_ascii_digit() {
            return None;
        }
        let name = &s[i..letters];
        return UNITS
            .iter()
            .find(|u| u.0 == name && (!apart || u.3))
            .map(|u| (name.len(), u.1, u.2));
    }
    UNITS
        .iter()
        .filter(|u| !u.0.is_ascii())
        .find(|u| {
            rest.strip_prefix(u.0).is_some_and(|r| {
                first != 'µ' && first != 'μ' || !r.starts_with(|c: char| c.is_alphanumeric())
            })
        })
        .map(|u| (u.0.len(), u.1, u.2))
}

/// `1.2s`, `1200 ms`, `1m30s`, `5 minutes`, `4.2 MB`: its end, its kind, and its size.
fn measure(s: &str, from: usize) -> Option<(usize, Kind, Option<f64>)> {
    let b = s.as_bytes();
    let mut i = from;
    // Its size, unless it is too large for a number: not told as the smallest there is.
    let mut found: Option<(usize, Kind, Option<f64>)> = None;
    // Days, hours, minutes, seconds and three smaller: a longer chain is none, and reading it from
    // each of its numbers would take forever.
    for _ in 0..7 {
        let (end, n, version) = number(b, i);
        if version || b[end - 1] == b'%' {
            break;
        }
        let adjacent = unit(s, end, false).map(|u| (end + u.0, u.1, u.2));
        let part = adjacent.or_else(|| {
            (b.get(end) == Some(&b' '))
                .then(|| unit(s, end + 1, true))
                .flatten()
                .map(|u| (end + 1 + u.0, u.1, u.2))
        });
        let Some((end, kind, scale)) = part else {
            break;
        };
        let n = n.map(|n| n * scale);
        found = match found {
            None => Some((end, kind, n)),
            Some((_, k, total)) if k == kind && kind == Kind::Duration => {
                Some((end, k, total.zip(n).map(|(total, n)| total + n)))
            }
            Some(_) => break,
        };
        if kind != Kind::Duration {
            break;
        }
        // `1m30s`, `1h 2m 3s`.
        i = end + usize::from(b.get(end) == Some(&b' '));
        if !b.get(i).is_some_and(u8::is_ascii_digit) {
            break;
        }
    }
    let (end, kind, n) = found?;
    // Not a unit after all when the word goes on: `5s3cret`.
    if s[end..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    // Rounded to what a double holds: 1.1 s is 1100 ms.
    let round = |n: f64| match n * 1e6 {
        large if large.is_finite() => large.round() / 1e6,
        _ => n,
    };
    Some((end, kind, n.map(round).filter(|n| n.is_finite())))
}

/// `10.0.0.7`, with its port or its mask.
fn ip4(b: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    for part in 0..4 {
        let end = run(b, i, u8::is_ascii_digit);
        if end == i || end - i > 3 {
            return None;
        }
        let n = b[i..end]
            .iter()
            .fold(0u32, |n, c| n * 10 + u32::from(c - b'0'));
        if n > 255 {
            return None;
        }
        i = end;
        if part < 3 {
            if b.get(i) != Some(&b'.') {
                return None;
            }
            i += 1;
        }
    }
    if matches!(b.get(i), Some(c) if c.is_ascii_alphanumeric())
        || b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit)
    {
        return None;
    }
    if matches!(b.get(i), Some(b':' | b'/')) {
        let end = run(b, i + 1, u8::is_ascii_digit);
        if end > i + 1 && end - i <= 6 && !b.get(end).is_some_and(u8::is_ascii_alphanumeric) {
            return Some(end);
        }
    }
    Some(i)
}

// ── Dates and times ─────────────────────────────────────────────────────────────────────────────

const MONTHS: &[&str] = &[
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const MONTHS_FULL: &[&str] = &[
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "janeiro",
    "fevereiro",
    "março",
    "marco",
    "abril",
    "maio",
    "junho",
    "julho",
    "agosto",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];
const DAYS: &[&str] = &[
    "mon",
    "tue",
    "wed",
    "thu",
    "fri",
    "sat",
    "sun",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// `at` digits, from one to `max`, whose value is within `low..=high`: the end.
fn part(b: &[u8], i: usize, min: usize, max: usize, low: u32, high: u32) -> Option<usize> {
    let end = run(b, i, u8::is_ascii_digit);
    let len = end - i.min(end);
    if len < min || len > max {
        return None;
    }
    let n = b[i..end]
        .iter()
        .fold(0u32, |n, c| n * 10 + u32::from(c - b'0'));
    (low..=high).contains(&n).then_some(end)
}

/// The word at `i`, for a month or a day: a longer one than any of them isn't read to its end.
fn word_at(b: &[u8], i: usize) -> &[u8] {
    let end = i.min(b.len())
        + b[i.min(b.len())..]
            .iter()
            .take(12)
            .take_while(|c| c.is_ascii_alphabetic() || **c >= 0x80)
            .count();
    &b[i.min(b.len())..end]
}

fn listed(word: &[u8], list: &[&str]) -> bool {
    word.len() >= 3 && list.iter().any(|w| word.eq_ignore_ascii_case(w.as_bytes()))
}

fn month(b: &[u8], i: usize) -> Option<usize> {
    let word = word_at(b, i);
    (listed(word, MONTHS) || listed(word, MONTHS_FULL)).then(|| i + word.len())
}

/// `10:05`, `10:05:03.123`, with `AM`, a zone and its name.
fn time(b: &[u8], i: usize) -> Option<usize> {
    let end = part(b, i, 1, 2, 0, 24)?;
    if b.get(end) != Some(&b':') {
        return None;
    }
    let mut end = part(b, end + 1, 2, 2, 0, 59)?;
    if b.get(end) == Some(&b':') {
        end = fraction(b, part(b, end + 1, 2, 2, 0, 60)?);
        // `10:00:00:123`.
        if b.get(end) == Some(&b':') {
            end = part(b, end + 1, 3, 9, 0, u32::MAX).unwrap_or(end);
        }
    }
    let half = end + usize::from(b.get(end) == Some(&b' '));
    if matches!(b.get(half..half + 2), Some(w) if w.eq_ignore_ascii_case(b"am") || w.eq_ignore_ascii_case(b"pm"))
        && !b.get(half + 2).is_some_and(u8::is_ascii_alphanumeric)
    {
        end = half + 2;
    }
    Some(zone(b, end))
}

/// `Z`, `+00:00`, ` UTC`, ` GMT-0300 (Brasilia Standard Time)`.
fn zone(b: &[u8], end: usize) -> usize {
    let mut at = end;
    if b.get(at) == Some(&b'Z') && !b.get(at + 1).is_some_and(u8::is_ascii_alphanumeric) {
        return at + 1;
    }
    let space = usize::from(b.get(at) == Some(&b' '));
    if matches!(
        b.get(at + space..at + space + 3),
        Some(b"UTC" | b"GMT" | b"BRT")
    ) {
        at += space + 3;
    }
    let space = usize::from(at == end && b.get(at) == Some(&b' '));
    if matches!(b.get(at + space), Some(b'+' | b'-')) {
        let hours = at + space + 1;
        let zone = part(b, hours, 4, 4, 0, 1400).or_else(|| {
            part(b, hours, 2, 2, 0, 14).map(|e| {
                if b.get(e) == Some(&b':') {
                    part(b, e + 1, 2, 2, 0, 59).unwrap_or(e)
                } else {
                    e
                }
            })
        });
        // `10:00 -57 rows` is no zone.
        if let Some(zone) = zone.filter(|z| space == 0 || z - hours == 4) {
            at = zone;
        }
    }
    if at > end && b.get(at..at + 2) == Some(b" (") {
        let close = run(b, at + 2, |c| c.is_ascii_alphabetic() || *c == b' ');
        if b.get(close) == Some(&b')') {
            return close + 1;
        }
    }
    at
}

/// The time after a date, when there is one: `T10:00`, ` 10:00`, `, 10:00`, ` às 10:00`.
fn then_time(b: &[u8], end: usize) -> usize {
    for gap in ["T", " ", ", ", ":", "_", " às ", " at ", " - "] {
        if b[end..].starts_with(gap.as_bytes())
            && let Some(end) = time(b, end + gap.len())
        {
            return end;
        }
    }
    end
}

/// A date, a time or both, written with digits first.
fn date(b: &[u8], from: usize) -> Option<usize> {
    let end = date_digits(b, from).or_else(|| time(b, from))?;
    // Part of something longer: `2026-12-23-rc1`, `10:00:00:ab`.
    let next = b.get(end).copied().unwrap_or(b' ');
    (!next.is_ascii_alphanumeric()
        && !(matches!(next, b'-' | b'/' | b':')
            && b.get(end + 1).is_some_and(u8::is_ascii_alphanumeric))
        && !(next == b'.' && b.get(end + 1).is_some_and(u8::is_ascii_digit)))
    .then_some(end)
}

fn date_digits(b: &[u8], i: usize) -> Option<usize> {
    let len = run(b, i, u8::is_ascii_digit) - i.min(b.len());
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    if len == 4 {
        let sep = at(i + 4);
        if matches!(sep, b'-' | b'/' | b'.') {
            let end = part(b, i, 4, 4, 1970, 2199).and_then(|_| part(b, i + 5, 1, 2, 1, 12))?;
            if at(end) != sep {
                return None;
            }
            return Some(then_time(b, part(b, end + 1, 1, 2, 1, 31)?));
        }
        // 2026年12月23日 10時05分03秒
        let mut end = part(b, i, 4, 4, 1900, 2199)?;
        for (mark, needed) in [("年", true), ("月", true), ("日", false)] {
            if !b[end..].starts_with(mark.as_bytes()) {
                return if needed { None } else { Some(end) };
            }
            end += mark.len();
            if mark != "日" {
                end = part(b, end, 1, 2, 1, 31)?;
            }
        }
        let clock = end + usize::from(at(end) == b' ');
        if let Some(e) = time(b, clock) {
            return Some(e);
        }
        let mut clock = clock;
        for mark in ["時", "分", "秒"] {
            let Some(e) =
                part(b, clock, 1, 2, 0, 60).filter(|e| b[*e..].starts_with(mark.as_bytes()))
            else {
                break;
            };
            clock = e + mark.len();
            end = clock;
        }
        return Some(end);
    }
    if len == 8 && matches!(at(i + 8), b'T' | b'_' | b'-') {
        // 20261223T100500Z
        part(b, i, 8, 8, 19_700_101, 21_991_231)?;
        let end = part(b, i + 9, 6, 6, 0, 235_960).or_else(|| part(b, i + 9, 4, 4, 0, 2_359))?;
        return Some(zone(b, end));
    }
    if len == 0 || len > 2 {
        return None;
    }
    let day = part(b, i, 1, 2, 1, 31)?;
    match at(day) {
        sep @ (b'/' | b'-' | b'.') => {
            // 23/Dec/2026:10:05:03 +0000, 23-Dec-2026
            if let Some(end) = month(b, day + 1) {
                return (at(end) == sep)
                    .then(|| part(b, end + 1, 4, 4, 1900, 2199))
                    .flatten()
                    .map(|e| then_time(b, e));
            }
            let end = part(b, day + 1, 1, 2, 1, 31)?;
            if at(end) != sep {
                return None;
            }
            let year = part(b, end + 1, 4, 4, 1900, 2199).or_else(|| {
                (sep == b'/')
                    .then(|| part(b, end + 1, 2, 2, 0, 99))
                    .flatten()
            })?;
            Some(then_time(b, year))
        }
        b' ' => {
            // 23 Dec 2026, 23 de dezembro de 2026
            let de = |i: usize| {
                if b[i.min(b.len())..].starts_with(b"de ") {
                    i + 3
                } else {
                    i
                }
            };
            let end = month(b, de(day + 1))?;
            let year = (at(end) == b' ')
                .then(|| part(b, de(end + 1), 4, 4, 1900, 2199))
                .flatten();
            // `5 may fail` is no date.
            if year.is_none() && de(day + 1) == day + 1 {
                return None;
            }
            Some(then_time(b, year.unwrap_or(end)))
        }
        _ => None,
    }
}

/// A date that begins with a name: `Dec 23 10:05:03`, `Wed, 23 Dec 2026 10:05:03 GMT`, `December 23, 2026`.
fn named_date(b: &[u8], from: usize) -> Option<usize> {
    // A capital, as every logger writes them: `may 5` is not a date.
    if !b.get(from).is_some_and(u8::is_ascii_uppercase) {
        return None;
    }
    let word = word_at(b, from);
    if !(3..=9).contains(&word.len()) {
        return None;
    }
    let mut i = from;
    if listed(word, DAYS) {
        i += word.len();
        i += usize::from(b.get(i) == Some(&b','));
        if b.get(i) != Some(&b' ') {
            return None;
        }
        i += 1;
        if b.get(i).is_some_and(u8::is_ascii_digit) {
            return date_digits(b, i);
        }
    }
    let end = month(b, i)?;
    if b.get(end) != Some(&b' ') {
        return None;
    }
    let day = part(b, end + 1, 1, 2, 1, 31)?;
    // `May 5 requests` is no date; `Dec 23, 2026` and `Dec 23 10:05:03 2026` are.
    let comma = day + usize::from(b.get(day) == Some(&b','));
    if b.get(comma) == Some(&b' ')
        && let Some(year) = part(b, comma + 1, 4, 4, 1900, 2199)
    {
        return Some(then_time(b, year));
    }
    let clock = then_time(b, day);
    if clock == day {
        return None;
    }
    if b.get(clock) == Some(&b' ')
        && let Some(year) = part(b, clock + 1, 4, 4, 1900, 2199)
        && !b.get(year).is_some_and(u8::is_ascii_alphanumeric)
    {
        return Some(year);
    }
    Some(clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::fold::entry::{Entry, Level, Line, entries};

    fn entries_of(line: &str) -> Vec<Entry> {
        let (level, line) = match line.strip_prefix("! ") {
            Some(line) => (Level::Error, line),
            None => (Level::Info, line),
        };
        let line = match line.starts_with('{') {
            true => line.to_string(),
            false => line
                .replace("\\e", "\u{1b}")
                .replace("\\n", "\n")
                .replace("\\t", "\t"),
        };
        let line = Line {
            at: 0,
            source: "worker".into(),
            worker: None,
            group: None,
            deployment: None,
            level,
            raised: false,
            text: line,
            trace: None,
        };
        entries(&[line], true)
    }

    /// What a line of the log says, whatever it is written in.
    fn whole(line: &str) -> String {
        let said: Vec<String> = entries_of(line)
            .iter()
            .map(|e| Sentence::say(&e.sentence.template))
            .collect();
        said.join(" // ")
    }

    /// A size too large to be told is none: not the smallest there is.
    #[test]
    fn a_measure_too_large_for_a_number_has_no_size() {
        let size = |text: &str| {
            let entry = entries_of(&format!("took {text} today")).remove(0);
            assert_eq!(entry.sentence.holes.len(), 1, "{text}");
            entry.sentence.holes[0].n
        };
        for none in ["1e309 s", "1e308 min", "2 min 1e309 s"] {
            assert_eq!(size(none), None, "{none}");
        }
        for (text, n) in [
            ("1e3 s", 1e6),
            ("1.1 s", 1_100.0),
            ("1m30s", 90_000.0),
            ("0 s", 0.0),
            ("1e305 ms", 1e305),
        ] {
            assert_eq!(size(text), Some(n), "{text}");
        }
    }

    /// Every line of the corpus says its group's sentence, and no two groups say the same.
    #[test]
    fn the_corpus_reads_as_it_should() {
        let corpus = include_str!("../../tests/fixtures/logs/corpus.txt");
        let (mut want, mut lines, mut wrong) = ("", 0, Vec::new());
        let mut seen = std::collections::HashMap::new();
        for line in corpus
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            if let Some(next) = line.strip_prefix("= ") {
                want = next;
                assert_eq!(seen.insert(want, ()), None, "twice in the corpus: {want}");
                continue;
            }
            lines += 1;
            let got = whole(line);
            if got != want {
                wrong.push(format!("{line}\n  want {want}\n  got  {got}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {lines}:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
        assert!(lines >= 1_000, "{lines} lines");
    }

    /// Two lines are one sentence, or two, or one whose values tell them apart.
    #[test]
    fn the_pairs_are_one_sentence_or_two_as_they_should() {
        let pairs = include_str!("../../tests/fixtures/logs/pairs.txt");
        let (mut count, mut wrong) = (0, Vec::new());
        for pair in pairs
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let (want, lines) = pair.split_once(' ').unwrap();
            let (a, b) = lines.split_once(" ¦ ").unwrap();
            let (x, y) = (entries_of(a), entries_of(b));
            let said = |e: &[Entry]| -> Vec<String> {
                e.iter().map(|e| e.sentence.template.clone()).collect()
            };
            let values = |e: &[Entry]| -> Vec<String> {
                let holes = e.iter().flat_map(|e| &e.sentence.holes);
                holes.map(|h| h.value.clone()).collect()
            };
            let is = match (said(&x) == said(&y), values(&x) == values(&y)) {
                (false, _) => "D",
                (true, true) => "nothing",
                (true, false) => "S",
            };
            count += 1;
            let right = is == want || want == "V" && is == "S" || want == "S" && is == "nothing";
            if !right || x.is_empty() {
                wrong.push(format!(
                    "{want} {a}\n  {b}\n  -> {}\n  -> {}",
                    whole(a),
                    whole(b)
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {count}:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
        assert!(count >= 400, "{count} pairs");
    }
}
