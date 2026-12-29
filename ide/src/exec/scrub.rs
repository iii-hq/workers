//! Takes the values of `secret_env` out of what commands print: those of the
//! command's own call, and those of every other program that runs meanwhile,
//! whose environment a command could show.
//!
//! It works on the raw bytes, before the output is cut to its limit, decoded,
//! stored or returned. Every place a value (or one of its usual disguises)
//! covers is replaced by `[VAR]`, also when it arrives in pieces: a piece that
//! may still become a value is held back until the next bytes decide.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, PoisonError, RwLock};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};

/// Characters a value or a line of it needs to be looked for in disguise.
/// Shorter ones, encoded, would match ordinary output.
const MIN_PART: usize = 8;

/// The command's own stream that ends inside a value (the command was killed, or
/// reading stopped) loses that beginning too, from this many bytes on.
const MIN_BEGINNING: usize = 4;

/// Patterns at least this long are found by their first bytes.
const KEY: usize = 8;

struct Pattern {
    bytes: Vec<u8>,
    /// Single line breaks between the bytes still match: `base64` wraps.
    wraps: bool,
    /// Index into [`Scrubber::labels`].
    label: usize,
}

enum Fit {
    No,
    /// The text ends before the pattern does.
    Beginning,
    /// The pattern covers this many bytes of the text.
    Whole(usize),
}

/// The length of the line break `text` starts with, 0 without one.
fn line_break(text: &[u8]) -> usize {
    if text.starts_with(b"\r\n") {
        2
    } else {
        usize::from(text.starts_with(b"\n"))
    }
}

/// `text` ends in the middle of a possible `\r\n`.
fn half_line_break(text: &[u8]) -> bool {
    text == b"\r"
}

impl Pattern {
    fn fit(&self, text: &[u8]) -> Fit {
        if !self.wraps {
            let both = text.len().min(self.bytes.len());
            return if text[..both] != self.bytes[..both] {
                Fit::No
            } else if both < self.bytes.len() {
                Fit::Beginning
            } else {
                Fit::Whole(both)
            };
        }
        let mut at = 0;
        for (index, want) in self.bytes.iter().enumerate() {
            if index > 0 {
                at += line_break(&text[at..]);
                if half_line_break(&text[at..]) {
                    return Fit::Beginning;
                }
            }
            match text.get(at) {
                None => return Fit::Beginning,
                Some(got) if got == want => at += 1,
                Some(_) => return Fit::No,
            }
        }
        Fit::Whole(at)
    }
}

/// The first [`KEY`] bytes of `text` without its line breaks, `None` when it
/// ends before that.
fn unwrapped_key(text: &[u8]) -> Option<[u8; KEY]> {
    let mut key = [0; KEY];
    let mut at = 0;
    for byte in &mut key {
        at += line_break(&text[at..]);
        if half_line_break(&text[at..]) {
            return None;
        }
        *byte = *text.get(at)?;
        at += 1;
    }
    Some(key)
}

/// What starts at one position of a text.
#[derive(Default)]
struct Found<'a> {
    /// Bytes the longest pattern there covers, 0 for none.
    covers: usize,
    label: &'a [u8],
    /// The label of a pattern the text ends inside of.
    beginning: Option<&'a [u8]>,
}

impl Found<'_> {
    /// Both, with the longer one's label; `self` wins a tie.
    fn or(self, other: Self) -> Self {
        let beginning = self.beginning.or(other.beginning);
        let longer = if other.covers > self.covers {
            other
        } else {
            self
        };
        Self {
            beginning,
            ..longer
        }
    }
}

/// Whose output is scrubbed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// That of the command the values were entered for: of everything.
    Own,
    /// That of the other commands: only of what isn't likely to be ordinary
    /// text, so values and lines of [`MIN_PART`] characters and no lines like
    /// `-----BEGIN PRIVATE KEY-----`.
    Others,
}

/// The values to look for. No `Debug`: it holds them.
pub struct Scrubber {
    patterns: Vec<Pattern>,
    labels: Vec<Vec<u8>>,
    /// Patterns shorter than [`KEY`].
    short: Vec<usize>,
    by_key: HashMap<[u8; KEY], Vec<usize>>,
    first_bytes: [bool; 256],
}

impl Scrubber {
    /// For `(variable, value)` pairs.
    pub fn new(secrets: &[(String, String)], output: Output) -> Self {
        let mut scrubber = Self {
            patterns: Vec::new(),
            labels: Vec::new(),
            short: Vec::new(),
            by_key: HashMap::new(),
            first_bytes: [false; 256],
        };
        for (name, value) in secrets {
            let label = scrubber.labels.len();
            scrubber.labels.push(format!("[{name}]").into_bytes());
            for (bytes, wraps) in forms(value, output) {
                let index = scrubber.patterns.len();
                scrubber.first_bytes[usize::from(bytes[0])] = true;
                match bytes.first_chunk::<KEY>() {
                    Some(key) => scrubber.by_key.entry(*key).or_default().push(index),
                    None => scrubber.short.push(index),
                }
                scrubber.patterns.push(Pattern {
                    bytes,
                    wraps,
                    label,
                });
            }
        }
        scrubber
    }

    /// What starts at the first byte of `text`, which is not empty.
    fn find(&self, text: &[u8]) -> Found<'_> {
        let mut found = Found::default();
        if !self.first_bytes[usize::from(text[0])] {
            return found;
        }
        let mut consider = |index: usize| {
            let pattern = &self.patterns[index];
            let label = self.labels[pattern.label].as_slice();
            match pattern.fit(text) {
                Fit::Whole(covers) if covers > found.covers => {
                    found.covers = covers;
                    found.label = label;
                }
                Fit::Beginning => found.beginning = Some(label),
                _ => {}
            }
        };
        let unwrapped = unwrapped_key(text);
        match (text.first_chunk::<KEY>(), &unwrapped) {
            (Some(key), Some(unwrapped)) => {
                self.short.iter().copied().for_each(&mut consider);
                let keyed = |key: &[u8; KEY]| self.by_key.get(key).into_iter().flatten().copied();
                keyed(key).for_each(&mut consider);
                if key != unwrapped {
                    keyed(unwrapped).for_each(&mut consider);
                }
            }
            // Too near the end for a key: look at every pattern.
            _ => (0..self.patterns.len()).for_each(&mut consider),
        }
        found
    }
}

/// Every form `value` is looked for in, and whether line breaks may split it.
fn forms(value: &str, output: Output) -> BTreeSet<(Vec<u8>, bool)> {
    let mut forms = BTreeSet::new();
    let long = |part: &str| part.chars().count() >= MIN_PART;
    let trimmed = value.trim();
    if output == Output::Own {
        for exact in [value, trimmed] {
            if !exact.is_empty() {
                forms.insert((exact.as_bytes().to_vec(), false));
            }
        }
    }
    if !long(value) {
        return forms;
    }
    let lines = value
        .lines()
        .map(str::trim)
        .filter(|line| output == Output::Own || !line.starts_with("-----"));
    for part in [value, trimmed].into_iter().chain(lines) {
        if long(part) {
            forms.insert((part.as_bytes().to_vec(), false));
            add_json(part, &mut forms);
            add_percent(part, &mut forms);
            add_base64(part, &mut forms);
        }
    }
    forms
}

/// Encoders differ in what they write as `\uXXXX` on top of what they must (`&`,
/// `<` and `>`, or all that isn't ASCII), in the case of its hex digits, and in
/// whether they escape the slash.
fn add_json(part: &str, forms: &mut BTreeSet<(Vec<u8>, bool)>) {
    let quoted = serde_json::Value::from(part).to_string();
    let escaped = &quoted[1..quoted.len() - 1];
    for (html, not_ascii) in [(false, false), (true, false), (false, true), (true, true)] {
        for upper in [false, true] {
            let mut form = String::new();
            for c in escaped.chars() {
                let is_html = matches!(c, '&' | '<' | '>' | '\u{2028}' | '\u{2029}');
                if !((html && is_html) || (not_ascii && c > '~')) {
                    form.push(c);
                    continue;
                }
                for unit in c.encode_utf16(&mut [0; 2]) {
                    if upper {
                        form.push_str(&format!("\\u{unit:04X}"));
                    } else {
                        form.push_str(&format!("\\u{unit:04x}"));
                    }
                }
            }
            forms.insert((form.replace('/', "\\/").into_bytes(), false));
            forms.insert((form.into_bytes(), false));
        }
    }
}

/// Encoders differ in what they leave as it is, in the space and in the case
/// of the hex digits.
fn add_percent(part: &str, forms: &mut BTreeSet<(Vec<u8>, bool)>) {
    for (kept, space_as_plus) in [
        ("-._~", false),
        ("-._~/", false),
        ("-._~!*'()", false),
        ("-._~", true),
        ("*-._", true),
    ] {
        for upper in [true, false] {
            let mut encoded = String::new();
            for byte in part.bytes() {
                if byte.is_ascii_alphanumeric() || kept.as_bytes().contains(&byte) {
                    encoded.push(char::from(byte));
                } else if byte == b' ' && space_as_plus {
                    encoded.push('+');
                } else if upper {
                    encoded.push_str(&format!("%{byte:02X}"));
                } else {
                    encoded.push_str(&format!("%{byte:02x}"));
                }
            }
            forms.insert((encoded.into_bytes(), false));
        }
    }
}

/// Base64 of `part` on its own and inside longer data: with 0, 1 or 2 bytes
/// before it in its group of three. A character that also depends on the
/// bytes around it can't be known, so it isn't part of the form.
fn add_base64(part: &str, forms: &mut BTreeSet<(Vec<u8>, bool)>) {
    for engine in [&STANDARD_NO_PAD, &URL_SAFE_NO_PAD] {
        for before in 0..3_usize {
            let mut data = vec![0; before];
            data.extend_from_slice(part.as_bytes());
            let encoded = engine.encode(&data);
            let start = (before * 8).div_ceil(6);
            let known = data.len() * 8 / 6;
            // Something follows it, or it ends the data, with or without padding.
            forms.insert((encoded.as_bytes()[start..known].to_vec(), true));
            forms.insert((encoded.as_bytes()[start..].to_vec(), true));
            let padding = "=".repeat((4 - encoded.len() % 4) % 4);
            let padded = format!("{}{padding}", &encoded[start..]);
            forms.insert((padded.into_bytes(), true));
        }
    }
}

/// The values in the environment of programs that run now, for
/// [`Output::Others`].
static ACTIVE: RwLock<Vec<Arc<Scrubber>>> = RwLock::new(Vec::new());

/// Keeps the values of one call out of the other commands' output while it
/// lives, and has the scrubber for the call's own.
pub struct Active {
    own: Arc<Scrubber>,
    others: Arc<Scrubber>,
}

impl Active {
    /// For `(variable, value)` pairs: all of the call's, and those of them that
    /// are taken out of the other commands' output.
    pub fn new(all: &[(String, String)], hidden: &[(String, String)]) -> Self {
        let others = Arc::new(Scrubber::new(hidden, Output::Others));
        if !others.patterns.is_empty() {
            let mut active = ACTIVE.write().unwrap_or_else(PoisonError::into_inner);
            active.push(others.clone());
        }
        Self {
            own: Arc::new(Scrubber::new(all, Output::Own)),
            others,
        }
    }

    pub fn own(&self) -> Arc<Scrubber> {
        self.own.clone()
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let mut active = ACTIVE.write().unwrap_or_else(PoisonError::into_inner);
        active.retain(|scrubber| !Arc::ptr_eq(scrubber, &self.others));
    }
}

/// One output stream on its way out.
#[derive(Default)]
pub struct ScrubStream {
    /// The values of the command's own call.
    own: Option<Arc<Scrubber>>,
    /// What is looked for now: `own` first, so that its names win.
    scrubbers: Vec<Arc<Scrubber>>,
    /// Bytes that may be the beginning of a value.
    pending: Vec<u8>,
    /// How many of the next bytes a value that was already found covers.
    covered: usize,
}

impl ScrubStream {
    pub fn new(own: Option<Arc<Scrubber>>) -> Self {
        Self {
            own,
            ..Self::default()
        }
    }

    /// Takes the next bytes, returns what is certain by now: `bytes` as they
    /// are while there is nothing to look for.
    pub fn push<'a>(&mut self, bytes: &'a [u8]) -> Cow<'a, [u8]> {
        self.update();
        if self.scrubbers.is_empty() {
            return Cow::Borrowed(bytes);
        }
        self.pending.extend_from_slice(bytes);
        Cow::Owned(self.advance(false))
    }

    fn update(&mut self) {
        // Inside of what may be a value, its program can end before the rest
        // of the value comes.
        if self.pending.is_empty() && self.covered == 0 {
            self.scrubbers.clear();
            self.scrubbers.extend(self.own.clone());
        }
        for active in ACTIVE.read().unwrap_or_else(PoisonError::into_inner).iter() {
            if !self
                .scrubbers
                .iter()
                .any(|known| Arc::ptr_eq(known, active))
            {
                self.scrubbers.push(active.clone());
            }
        }
    }

    /// The rest, once nothing more comes.
    pub fn finish(&mut self) -> Vec<u8> {
        self.advance(true)
    }

    /// What was pushed and isn't certain yet, for a view of the output so far.
    /// Nothing for a command with values of its own. Another command's output
    /// keeps a mere beginning of a value, so its view has it as well, but no whole
    /// value: one that is also the beginning of a longer one waits here too.
    pub fn undecided(&self) -> Vec<u8> {
        if self.own.is_some() {
            return Vec::new();
        }
        // As if the stream ended here, on a copy: it goes on.
        let mut view = Self {
            own: None,
            scrubbers: self.scrubbers.clone(),
            pending: self.pending.clone(),
            covered: self.covered,
        };
        view.advance(true)
    }

    /// Values can overlap, so every position is looked at and what any of them
    /// covers goes; one run of covered bytes becomes one label.
    fn advance(&mut self, ended: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pending.len());
        let mut at = 0;
        while at < self.pending.len() {
            let text = &self.pending[at..];
            let mut found = self
                .scrubbers
                .iter()
                .map(|scrubber| scrubber.find(text))
                .fold(Found::default(), Found::or);
            if !ended && found.beginning.is_some() {
                break;
            }
            // Only a value of the command's own may end with the stream.
            let own = self.own.as_ref().filter(|_| ended);
            if let Some(label) = own.and_then(|own| own.find(text).beginning) {
                let rest = text.len();
                if rest >= MIN_BEGINNING && rest > found.covers {
                    found.covers = rest;
                    found.label = label;
                }
            }
            if found.covers > 0 {
                if self.covered == 0 {
                    out.extend_from_slice(found.label);
                }
                self.covered = self.covered.max(found.covers);
            }
            if self.covered > 0 {
                self.covered -= 1;
            } else {
                out.push(self.pending[at]);
            }
            at += 1;
        }
        self.pending.drain(..at);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE};

    /// Made up; holds characters every encoding treats differently.
    const VALUE: &str = "mk_Zq7/Rt+42 x~\"Lw?>ub&Kd=9";

    fn scrubber(secrets: &[(&str, &str)]) -> Arc<Scrubber> {
        let secrets: Vec<(String, String)> = secrets
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        Arc::new(Scrubber::new(&secrets, Output::Own))
    }

    /// `text` in chunks of `size` bytes.
    fn scrub_in(scrubber: &Arc<Scrubber>, text: &[u8], size: usize) -> String {
        let mut stream = ScrubStream::new(Some(scrubber.clone()));
        let mut out = Vec::new();
        for chunk in text.chunks(size) {
            out.extend_from_slice(&stream.push(chunk));
        }
        out.extend(stream.finish());
        String::from_utf8_lossy(&out).into_owned()
    }

    fn scrub(secrets: &[(&str, &str)], text: &str) -> String {
        scrub_in(&scrubber(secrets), text.as_bytes(), usize::MAX)
    }

    #[test]
    fn a_value_becomes_the_name_of_its_variable() {
        assert_eq!(
            scrub(&[("TOKEN", VALUE)], &format!("a {VALUE} b{VALUE}{VALUE}\n")),
            "a [TOKEN] b[TOKEN][TOKEN]\n"
        );
        assert_eq!(scrub(&[("TOKEN", VALUE)], "nothing here"), "nothing here");
    }

    #[test]
    fn each_line_of_eight_characters_goes_on_its_own() {
        let key = "-----BEGIN KEY-----\nabcdefgh\r\n  indented-line\nshort\n";
        let secrets = [("KEY", key)];
        assert_eq!(scrub(&secrets, key), "[KEY]");
        assert_eq!(scrub(&secrets, "x abcdefgh y"), "x [KEY] y");
        assert_eq!(scrub(&secrets, "> indented-line"), "> [KEY]");
        assert_eq!(scrub(&secrets, "a short word"), "a short word");
    }

    #[test]
    fn base64_goes_at_every_alignment_in_both_alphabets() {
        let secrets = [("TOKEN", VALUE)];
        for before in ["", "u", "us", "use"] {
            for after in ["", "\n", "ab", "abc"] {
                let data = format!("{before}{VALUE}{after}");
                for encoded in [
                    STANDARD.encode(&data),
                    STANDARD_NO_PAD.encode(&data),
                    URL_SAFE.encode(&data),
                    URL_SAFE_NO_PAD.encode(&data),
                ] {
                    let clean = scrub(&secrets, &encoded);
                    assert!(clean.contains("[TOKEN]"), "{before:?} {after:?}: {clean}");
                    // Only what the neighbours share a character with is left.
                    let left = clean.replace("[TOKEN]", "");
                    assert!(left.len() <= 11, "{before:?} {after:?}: {clean}");
                }
            }
        }
        // On its own nothing is left, not even the padding.
        assert_eq!(scrub(&secrets, &STANDARD.encode(VALUE)), "[TOKEN]");
    }

    #[test]
    fn wrapped_base64_goes_too() {
        let encoded = STANDARD.encode(VALUE);
        for line_end in ["\n", "\r\n"] {
            for width in 1..encoded.len() {
                let wrapped: Vec<&str> = encoded
                    .as_bytes()
                    .chunks(width)
                    .map(|line| std::str::from_utf8(line).unwrap())
                    .collect();
                let text = wrapped.join(line_end);
                let scrubber = scrubber(&[("TOKEN", VALUE)]);
                for size in [1, 7, usize::MAX] {
                    assert_eq!(
                        scrub_in(&scrubber, text.as_bytes(), size),
                        "[TOKEN]",
                        "width {width}, chunks of {size}"
                    );
                }
            }
        }
    }

    #[test]
    fn percent_encoding_goes_in_its_usual_variants() {
        for encoded in [
            // encodeURIComponent, and with small hex digits
            "mk_Zq7%2FRt%2B42%20x~%22Lw%3F%3Eub%26Kd%3D9",
            "mk_Zq7%2fRt%2b42%20x~%22Lw%3f%3eub%26Kd%3d9",
            // a path keeps its slash
            "mk_Zq7/Rt%2B42%20x~%22Lw%3F%3Eub%26Kd%3D9",
            // a form writes the space as a plus
            "mk_Zq7%2FRt%2B42+x~%22Lw%3F%3Eub%26Kd%3D9",
            "mk_Zq7%2FRt%2B42+x%7E%22Lw%3F%3Eub%26Kd%3D9",
        ] {
            assert_eq!(
                scrub(&[("TOKEN", VALUE)], &format!("?t={encoded}&u=1")),
                "?t=[TOKEN]&u=1"
            );
        }
    }

    #[test]
    fn the_json_form_goes() {
        let value = "line one\nsays \"two\"/3";
        let secrets = [("TOKEN", value)];
        let json = serde_json::json!({ "t": value }).to_string();
        assert_eq!(scrub(&secrets, &json), r#"{"t":"[TOKEN]"}"#);
        assert_eq!(
            scrub(&secrets, &json.replace('/', "\\/")),
            r#"{"t":"[TOKEN]"}"#
        );
    }

    #[test]
    fn json_goes_with_more_escaped_than_needed() {
        let secrets = [("TOKEN", "a&b<c>d/\u{fc}\u{1f511}\"z")];
        for encoded in [
            // Go
            "a\\u0026b\\u003cc\\u003ed/\u{fc}\u{1f511}\\\"z",
            // Python, and PHP with its slash
            r#"a&b<c>d/\u00fc\ud83d\udd11\"z"#,
            r#"a&b<c>d\/\u00fc\ud83d\udd11\"z"#,
            // Both, in capitals
            r#"a\u0026b\u003Cc\u003Ed/\u00FC\uD83D\uDD11\"z"#,
        ] {
            assert_eq!(
                scrub(&secrets, &format!(r#"{{"t":"{encoded}"}}"#)),
                r#"{"t":"[TOKEN]"}"#,
                "{encoded}"
            );
        }
    }

    #[test]
    fn no_way_of_cutting_a_stream_lets_a_piece_through() {
        let scrubber = scrubber(&[("TOKEN", VALUE)]);
        let text = format!("start {VALUE} mk_Zq7 {} end", STANDARD.encode(VALUE));
        for size in 1..=text.len() {
            assert_eq!(
                scrub_in(&scrubber, text.as_bytes(), size),
                "start [TOKEN] mk_Zq7 [TOKEN] end",
                "chunks of {size}"
            );
        }
        // Nothing of a beginning is handed out before the next bytes decide.
        let mut stream = ScrubStream::new(Some(scrubber));
        assert_eq!(&*stream.push(b"a mk_Zq7/R"), b"a ");
        assert_eq!(&*stream.push(b"X"), b"mk_Zq7/RX");
    }

    /// Held by the tests that put values in use, which all streams see.
    static IN_USE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// What another command's stream makes of `text`.
    fn others(text: &str) -> String {
        let mut stream = ScrubStream::new(None);
        let mut out = stream.push(text.as_bytes()).into_owned();
        out.extend(stream.finish());
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn other_output_loses_only_what_is_no_ordinary_text() {
        let _alone = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        let key = "-----BEGIN KEY-----\nkm_4Rb8zQ1\n-----END KEY-----\n";
        let secrets = [("KEY", key), ("PIN", "jane"), ("PADDED", " bob        ")]
            .map(|(name, value)| (name.to_string(), value.to_string()));
        let active = Active::new(&secrets, &secrets);
        assert_eq!(others(&format!("<{key}>")), "<[KEY]>");
        assert_eq!(others("a km_4Rb8zQ1 b"), "a [KEY] b");
        for ordinary in [
            "-----BEGIN KEY-----\nanother\n-----END KEY-----\n",
            "/Users/jane/bob",
            // The beginning of a value, however long.
            "km_4",
            "km_4Rb8zQ",
        ] {
            assert_eq!(others(ordinary), ordinary);
        }
        let mut stream = ScrubStream::new(None);
        assert_eq!(&*stream.push(b"a km_4Rb8"), b"a ");
        assert_eq!(stream.undecided(), b"km_4Rb8");

        // The command's own output loses all of it.
        let mut own = ScrubStream::new(Some(active.own()));
        let printed = own.push(b"jane -----BEGIN KEY-----! km_4Rb8").into_owned();
        assert_eq!(printed, b"[PIN] [KEY]! ");
        assert!(own.undecided().is_empty());
        assert_eq!(own.finish(), b"[KEY]");
    }

    #[test]
    fn a_whole_value_never_waits_in_the_view() {
        let _alone = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        let secrets = [("SHORT", "vw_3Kp9Q"), ("LONG", "vw_3Kp9Q-more")]
            .map(|(name, value)| (name.to_string(), value.to_string()));
        let active = Active::new(&secrets, &secrets);
        let mut stream = ScrubStream::new(None);
        assert_eq!(&*stream.push(b"a vw_3Kp9Q"), b"a ");
        assert_eq!(stream.undecided(), b"[SHORT]");
        assert_eq!(&*stream.push(b"-mo"), b"");
        assert_eq!(stream.undecided(), b"[SHORT]-mo");
        assert_eq!(&*stream.push(b"re b"), b"[LONG] b");
        drop(active);
    }

    #[test]
    fn a_value_in_use_goes_from_every_stream() {
        let _alone = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        let value = "ou_5Wc1!Nf8-Hy";
        let secrets = [("OTHERS".to_string(), value.to_string())];
        let active = Active::new(&secrets, &secrets);
        let mut stream = ScrubStream::new(None);
        assert_eq!(&*stream.push(format!("{value} ").as_bytes()), b"[OTHERS] ");
        // Of two names for one value, the command's own is shown.
        let own = scrubber(&[("OWN", value)]);
        assert_eq!(scrub_in(&own, value.as_bytes(), usize::MAX), "[OWN]");

        // Its program ends between the two halves of the value.
        assert!(stream.push(&value.as_bytes()[..9]).is_empty());
        drop(active);
        assert_eq!(&*stream.push(&value.as_bytes()[9..]), b"[OTHERS]");
        // From here on nothing is looked for, and the bytes pass untouched.
        let passed = stream.push(value.as_bytes());
        assert!(matches!(passed, Cow::Borrowed(bytes) if bytes == value.as_bytes()));
        assert!(stream.finish().is_empty());
    }

    #[test]
    fn a_stream_that_ends_inside_a_value_loses_the_beginning_too() {
        let secrets = [("TOKEN", VALUE)];
        assert_eq!(scrub(&secrets, &format!("a {}", &VALUE[..12])), "a [TOKEN]");
        // From four characters on; three could be any word's end.
        assert_eq!(scrub(&secrets, "a mk_Z"), "a [TOKEN]");
        assert_eq!(scrub(&secrets, "a mk_"), "a mk_");
        let encoded = STANDARD.encode(VALUE);
        assert_eq!(
            scrub(&secrets, &format!("a {}", &encoded[..6])),
            "a [TOKEN]"
        );
    }

    #[test]
    fn overlapping_values_leave_nothing_of_either() {
        let secrets = [("ONE", "abcdefgh1234"), ("TWO", "1234wxyzwxyz")];
        assert_eq!(scrub(&secrets, "<abcdefgh1234wxyzwxyz>"), "<[ONE]>");
        // The longer of two that start together wins.
        let secrets = [("ONE", "abcdefgh"), ("TWO", "abcdefgh-and-more")];
        assert_eq!(scrub(&secrets, "abcdefgh-and-more abcdefgh"), "[TWO] [ONE]");
    }

    #[test]
    fn a_short_value_goes_only_as_it_is() {
        let secrets = [("PIN", "h7#k")];
        assert_eq!(scrub(&secrets, "pin h7#k."), "pin [PIN].");
        let encoded = STANDARD.encode("h7#k");
        assert_eq!(scrub(&secrets, &encoded), encoded);
    }

    #[test]
    fn bytes_that_are_not_utf8_pass_and_hide_nothing() {
        let scrubber = scrubber(&[("TOKEN", VALUE)]);
        let mut text = vec![0xff, 0xfe, b' '];
        text.extend_from_slice(VALUE.as_bytes());
        text.extend_from_slice(&[0xc3, 0x28]);
        for size in [1, 5, usize::MAX] {
            assert_eq!(
                scrub_in(&scrubber, &text, size),
                "\u{fffd}\u{fffd} [TOKEN]\u{fffd}("
            );
        }
    }
}
