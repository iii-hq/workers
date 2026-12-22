//! Value redaction, applied on capture.
//!
//! Dropping attributes whose *key* looks sensitive does not protect what
//! lives inside `exception.message`, a `status_description`, a log body or a
//! `db.statement`: a connection string in a failure message would cross to a
//! model provider intact. So every text value the worker captures passes
//! through here **before the first insert** — the raw value is never stored,
//! and the fingerprint is computed from the redacted form, which has the
//! useful side effect that a per-request token stops splitting one failure
//! into a thousand groups.
//!
//! Two kinds of thing are taken: a value whose *shape* is a secret's (a key
//! with a known prefix, a PEM block, credentials in an address), and a value
//! whose *name* says it is one (`DB_PASSWORD=…`, `"accessToken": "…"`).
//!
//! This is a denylist, and a denylist is never complete: a secret in an
//! unknown format, under a name that says nothing, passes.
//! `status.ingest.redactions` shows the redactor working,
//! `redaction.patterns` takes the shapes a particular deployment knows about,
//! and the investigation's system prompt still forbids reproducing
//! credentials — three layers, none of them a guarantee.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// Attribute-key fragments whose value is dropped outright. Shared with the
/// evidence filter so both halves agree on what "sensitive" means.
pub const SENSITIVE_KEY_FRAGMENTS: [&str; 8] = [
    "authorization",
    "token",
    "secret",
    "api_key",
    "apikey",
    "password",
    "passwd",
    "private_key",
];

/// The names whose value goes in a sentence too: `password: expired`. A group
/// is known by its redacted message, and these always read like that.
macro_rules! always_names {
    () => {
        r"authorization|api[_-]?key|access[_-]?key|secret[_-]?key|client[_-]?secret|private[_-]?key|password|passwd|pwd|token"
    };
}

static ALWAYS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(r"(?i)(?:^|-)(?:", always_names!(), ")$")).expect("static pattern")
});

#[derive(Debug)]
enum Rule {
    /// A value known by its shape, and what is written in its place.
    Shape {
        pattern: Regex,
        replacement: String,
        /// Whether the first redactor had it: a group is known by what that
        /// one left of a sentence.
        first: bool,
    },
    /// A value known by the name it is assigned to.
    Named { assignment: Regex },
    /// A value after a command's flag that names a secret: `--password x`.
    Flag { flag: Regex },
    /// What an older version left standing after its own mark.
    LeftBehind,
}

/// One thing to take out of a text, and what is written in its place.
type Find = (Range<usize>, String);

impl Rule {
    /// In the order of the text, and never overlapping. In `prose` a colon
    /// may begin a sentence; in a file it assigns.
    fn finds(&self, text: &str, prose: bool) -> Vec<Find> {
        match self {
            Self::Shape {
                pattern,
                replacement,
                first,
            } => {
                let marks = marks(text);
                let mut finds: Vec<Find> = Vec::new();
                for found in pattern.captures_iter(text) {
                    let mut written = String::new();
                    found.expand(replacement, &mut written);
                    let range = found.get(0).expect("the whole match").range();
                    // A mark an earlier pass left can match its own shape
                    // again, and hold a match of an operator's: `[0-9]+` is in
                    // `[redacted:custom:0]`.
                    let mark = marks.partition_point(|mark| mark.end < range.end);
                    let inside = marks
                        .get(mark)
                        .is_some_and(|mark| mark.start <= range.start);
                    if inside || text[range.clone()] == written {
                        continue;
                    }
                    match finds.last_mut() {
                        Some((last, _)) if range.start < last.end => {
                            if range.end > last.end {
                                last.end =
                                    and_what_it_names(text, last.start..range.end, prose, *first);
                            }
                        }
                        _ => {
                            let end = and_what_it_names(text, range.clone(), prose, *first);
                            finds.push((range.start..end, written));
                        }
                    }
                }
                finds
            }
            Self::Flag { flag } => flag_values(flag, text),
            Self::Named { assignment } => named_values(assignment, prose, text),
            Self::LeftBehind => left_behind(text),
        }
    }
}

/// Where the marks of earlier rules and passes stand.
fn marks(text: &str) -> Vec<Range<usize>> {
    const LONGEST: usize = 40;
    let end = |at: usize| {
        let mut bytes = text.as_bytes()[at..].iter().take(LONGEST);
        bytes.position(|byte| *byte == b']')
    };
    text.match_indices("[redacted:")
        .filter_map(|(at, _)| Some(at..at + end(at)? + 1))
        .collect()
}

fn rewrite(text: &str, finds: Vec<Find>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, written) in finds {
        out.push_str(&text[from..range.start]);
        out.push_str(&written);
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

/// As much of a text as is kept: many times what a screen or a prompt shows of
/// one, and little enough that no text makes the rules work for long.
const LONGEST: usize = 64 * 1024;
/// What says that a text went on.
const CUT: &str = "…";
/// How far back from there a word is looked for that ends.
const LAST_WORD: usize = 16 * 1024;

/// The beginning of a text that is too long, up to a word that ends: half a
/// secret, without what comes after it, doesn't read like one. Where none
/// ends, all of it, and the rules' last [`LAST_WORD`] of it go.
fn beginning(text: &str, longest: usize) -> Option<(&str, bool)> {
    if text.len() <= longest {
        return None;
    }
    let from = text.floor_char_boundary(longest - LAST_WORD);
    let longest = text.floor_char_boundary(longest - CUT.len());
    let last = &text[from..longest];
    // A document without a space in it has quotes.
    let end = last
        .rfind(char::is_whitespace)
        .or_else(|| last.rfind(QUOTES));
    Some(match end {
        Some(end) => (&text[..from + end], true),
        None => (&text[..longest], false),
    })
}

#[derive(Debug)]
pub struct Redactor {
    rules: Vec<Rule>,
    longest: usize,
}

impl Default for Redactor {
    fn default() -> Self {
        Self::new(&[]).expect("the built-in patterns compile")
    }
}

impl Redactor {
    /// Built-in shapes plus the operator's own. An invalid extra pattern is
    /// an error the caller reports; the built-ins always run.
    pub fn new(extra_patterns: &[String]) -> Result<Self, String> {
        let mut rules = Vec::new();
        for (kind, pattern, replacement) in builtin_rules() {
            let pattern = Regex::new(pattern)
                .map_err(|error| format!("built-in pattern {kind} is invalid: {error}"))?;
            rules.push(if kind == FLAG {
                Rule::Flag { flag: pattern }
            } else if kind == NAMED {
                Rule::Named {
                    assignment: pattern,
                }
            } else {
                Rule::Shape {
                    pattern,
                    replacement: replacement.to_string(),
                    first: [
                        "pem",
                        "url_credentials",
                        "bearer",
                        "jwt",
                        "api_key",
                        "key_value",
                        "email",
                    ]
                    .contains(&kind),
                }
            });
        }
        for (index, pattern) in extra_patterns.iter().enumerate() {
            rules.push(Rule::Shape {
                pattern: Regex::new(pattern)
                    .map_err(|error| format!("redaction.patterns[{index}] is invalid: {error}"))?,
                replacement: format!("[redacted:custom:{index}]"),
                first: true,
            });
        }
        Ok(Self {
            rules,
            longest: LONGEST,
        })
    }

    /// The built-in rules, for what an older version stored: a value it took
    /// only the beginning of goes whole, and nothing of a text is cut.
    pub fn for_stored() -> Self {
        let mut redactor = Self::default();
        redactor.rules.insert(0, Rule::LeftBehind);
        redactor.longest = usize::MAX;
        redactor
    }

    /// Redact one string, reporting how many values were rewritten. One that
    /// is too long is cut first.
    pub fn redact(&self, value: &str) -> (String, u64) {
        let cut = beginning(value, self.longest);
        let mut current = cut.map_or(value, |(text, _)| text).to_string();
        let mut hits = 0;
        for rule in &self.rules {
            let finds = rule.finds(&current, true);
            if finds.is_empty() {
                continue;
            }
            hits += finds.len() as u64;
            current = rewrite(&current, finds);
        }
        if let Some((_, whole_words)) = cut {
            if !whole_words {
                let kept = current.len().saturating_sub(LAST_WORD);
                current.truncate(current.floor_char_boundary(kept));
            }
            current.push_str(CUT);
        }
        (current, hits)
    }

    /// Source reads need whole-file context before selecting a line window.
    /// Preserve newline positions even when a multiline secret is removed.
    pub fn redact_source(&self, value: &str) -> Result<(String, u64), String> {
        let markers = Regex::new(r"----+(BEGIN|END) ([A-Z ]*PRIVATE KEY(?: BLOCK)?)-*")
            .expect("static marker regex");
        let mut opened: Option<String> = None;
        for captures in markers.captures_iter(value) {
            let full = captures.get(0).unwrap().as_str();
            let expected = format!("-----{} {}-----", &captures[1], &captures[2]);
            if full != expected {
                return Err("source_unavailable: incomplete PEM delimiter".into());
            }
            match &captures[1] {
                "BEGIN" if opened.is_none() => opened = Some(captures[2].to_string()),
                "END" if opened.as_deref() == Some(&captures[2]) => opened = None,
                _ => return Err("source_unavailable: unmatched PEM delimiter".into()),
            }
        }
        if opened.is_some() {
            return Err("source_unavailable: incomplete PEM block".into());
        }
        let mut current = value.to_string();
        let mut hits = 0;
        for rule in &self.rules {
            let mut finds = rule.finds(&current, false);
            hits += finds.len() as u64;
            for (range, written) in &mut finds {
                // A source excerpt needs the position of each original line,
                // not what a rule would write in its place.
                *written = current[range.clone()]
                    .split('\n')
                    .map(|line| {
                        if line.is_empty() {
                            ""
                        } else {
                            "[redacted:source]"
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            current = rewrite(&current, finds);
        }
        Ok((current, hits))
    }

    /// Redact in place, for the common case of a field being overwritten.
    pub fn redact_in_place(&self, value: &mut String) -> u64 {
        let (redacted, hits) = self.redact(value);
        *value = redacted;
        hits
    }

    /// Redact every string in a JSON document: the names stay, the values are
    /// rewritten, and what is kept under the name of a secret goes whole. This
    /// is what the read-only trace and log proxies apply to an engine response
    /// before the agent sees it.
    pub fn redact_json(&self, value: &mut Value) -> u64 {
        match value {
            Value::String(text) => self.redact_in_place(text),
            // An attribute, the way the engine writes one: `[name, value]`. Any
            // list of two reads the same, so its name is a text as well.
            Value::Array(pair) if matches!(pair.as_slice(), [Value::String(name), _] if Self::is_sensitive_key(name)) => {
                self.redact_json(&mut pair[0]) + blank(&mut pair[1])
            }
            Value::Array(items) => items.iter_mut().map(|item| self.redact_json(item)).sum(),
            Value::Object(fields) => {
                // `{"name": "DB_PASSWORD", "value": "…"}`.
                let described = fields.iter().any(|(key, name)| {
                    describes(key) && name.as_str().is_some_and(Self::is_sensitive_key)
                });
                fields
                    .iter_mut()
                    .map(|(name, field)| {
                        if Self::is_sensitive_key(name) || described && is_the_value(name) {
                            blank(field)
                        } else {
                            self.redact_json(field)
                        }
                    })
                    .sum()
            }
            _ => 0,
        }
    }

    /// Whether an attribute key is sensitive enough that its value is dropped
    /// rather than redacted.
    pub fn is_sensitive_key(key: &str) -> bool {
        let lowered = key.to_ascii_lowercase();
        SENSITIVE_KEY_FRAGMENTS
            .iter()
            .any(|fragment| lowered.contains(fragment))
            || names_a_secret(key)
            // A web session's own value, not `iii.session.id`.
            || words(key).last().is_some_and(|word| word == "session")
    }
}

/// Whether `key` holds the name of a thing whose value stands beside it, as
/// Kubernetes writes one, and Go and AWS with a capital.
fn describes(key: &str) -> bool {
    key.eq_ignore_ascii_case("name") || key.eq_ignore_ascii_case("key")
}

fn is_the_value(key: &str) -> bool {
    key.eq_ignore_ascii_case("value")
}

/// Every text under the name of a secret.
fn blank(value: &mut Value) -> u64 {
    match value {
        Value::String(text) if text.is_empty() || is_a_mark(text) => 0,
        Value::String(text) => {
            *text = "[redacted:key_value]".into();
            1
        }
        Value::Array(items) => items.iter_mut().map(blank).sum(),
        Value::Object(fields) => fields.iter_mut().map(|(_, field)| blank(field)).sum(),
        _ => 0,
    }
}

/// Whether `text` is a mark and nothing else. One with something behind it was
/// written by whoever wrote the text, or left by a rule that took less.
fn is_a_mark(text: &str) -> bool {
    text.strip_prefix("[redacted:")
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|kind| {
            kind.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
        })
}

/// Whether a rule writes `[redacted:<kind>]`.
fn is_a_kind(kind: &str) -> bool {
    let mark = format!("[redacted:{kind}]");
    let mut rules = builtin_rules().into_iter();
    rules.any(|(_, _, written)| written.contains(&mark))
}

/// A word of a name that ends like one of these names a secret: `PGPASSWORD`
/// and `authToken` do.
const SECRET_WORDS: [&str; 19] = [
    "authorization",
    "token",
    "secret",
    "secrets",
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "passcode",
    "credential",
    "credentials",
    "cookie",
    "cookies",
    "dsn",
    "jwt",
    "apikey",
    "accesskey",
    "secretkey",
    "privatekey",
];

/// Two words that only together name one.
const SECRET_PAIRS: [(&str, &str); 14] = [
    ("api", "key"),
    ("access", "key"),
    ("secret", "key"),
    ("private", "key"),
    ("signing", "key"),
    ("encryption", "key"),
    ("master", "key"),
    ("account", "key"),
    ("session", "key"),
    ("service", "key"),
    ("connection", "string"),
    ("webhook", "url"),
    ("amz", "signature"),
    ("access", "signature"),
];

/// What a name says about a token without holding it: `token_count`.
const ABOUT_A_TOKEN: [&str; 14] = [
    "count",
    "counts",
    "type",
    "limit",
    "usage",
    "budget",
    "length",
    "size",
    "index",
    "expires",
    "expiry",
    "expiration",
    "ttl",
    "endpoint",
];

/// What a name that holds no secret ends in: it says what went wrong
/// (`TokenExpiredError: jwt expired` assigns nothing) or where the secret is
/// (`DB_PASSWORD_FILE=/run/secrets/db`).
const NO_SECRET_ITSELF: [&str; 12] = [
    "error",
    "errors",
    "exception",
    "failed",
    "failure",
    "fault",
    "file",
    "path",
    "dir",
    "name",
    "id",
    "version",
];

/// `AWS_SECRET_ACCESS_KEY`, `accessToken` and `x-api-key` as words.
fn words(name: &str) -> Vec<String> {
    words_at(name).into_iter().map(|(_, word)| word).collect()
}

/// The same, each with where it begins.
fn words_at(name: &str) -> Vec<(usize, String)> {
    let mut words = vec![(0, String::new())];
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    for (at, (offset, c)) in chars.iter().enumerate() {
        if !c.is_ascii_alphanumeric() {
            words.push((offset + c.len_utf8(), String::new()));
            continue;
        }
        let hump = c.is_ascii_uppercase()
            && at > 0
            && (!chars[at - 1].1.is_ascii_uppercase()
                || chars
                    .get(at + 1)
                    .is_some_and(|(_, next)| next.is_ascii_lowercase()));
        if hump {
            words.push((*offset, String::new()));
        }
        let (_, word) = words.last_mut().expect("never empty");
        word.push(c.to_ascii_lowercase());
    }
    words.retain(|(_, word)| !word.is_empty());
    words
}

/// Whether what is assigned to `name` is a secret.
fn names_a_secret(name: &str) -> bool {
    secret_word(name).is_some()
}

/// Where the last word begins that makes `name` the name of a secret: any end
/// of the name that holds it names one too.
fn secret_word(name: &str) -> Option<usize> {
    let words = words_at(name);
    let (last_at, last) = words.last()?;
    if NO_SECRET_ITSELF.contains(&last.as_str()) {
        return None;
    }
    // `DB_PASS`, and neither `bypass` nor `first_pass_turn`.
    if last == "pass" {
        return Some(*last_at);
    }
    let at = words.iter().enumerate().rposition(|(at, (_, word))| {
        let next = words.get(at + 1).map_or("", |(_, next)| next.as_str());
        let secret = SECRET_WORDS.iter().any(|secret| word.ends_with(secret));
        (secret && !(word.ends_with("token") && ABOUT_A_TOKEN.contains(&next)))
            || SECRET_PAIRS.contains(&(word.as_str(), next))
    })?;
    Some(words[at].0)
}

/// Where what is taken from `range` on ends. A rule can take the name of the
/// next secret for a part of this one, as in `basic password=x`, and nothing
/// says any more what `x` is: it goes along.
///
/// In `prose` a colon may begin a sentence. The first redactor left the one in
/// `Invalid bearer token: expired`, where one of its rules took the name.
fn and_what_it_names(text: &str, range: Range<usize>, prose: bool, first: bool) -> usize {
    static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:(?P<name>[A-Za-z0-9_\-]+)",
            r#"(?:\\*["'`])?\]?\s*(?P<sign>=>|:=|[:=])(?P<gap>\s*)"#,
            r"|(?i:bearer)\s+[A-Za-z0-9\-._~+/]+=*)",
        ))
        .expect("static pattern")
    });
    let mut end = range.end;
    loop {
        let taken = text[range.start..end].trim_end_matches(|c: char| {
            c.is_whitespace() || matches!(c, ':' | '=' | '>' | ']' | '\\') || is_quote(&c)
        });
        let name =
            taken.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
        let mut at = range.start + name.len();
        // `x-bearer`, too: a scheme is no part of a name.
        let scheme = taken.len().saturating_sub("bearer".len()).max(name.len());
        if taken
            .get(scheme..)
            .is_some_and(|word| word.eq_ignore_ascii_case("bearer"))
        {
            at = range.start + scheme;
        }
        let rest = &text[end..];
        let next = if rest.starts_with("://") {
            // The scheme of an address was taken, and its password comes after.
            let ends = rest.find(|c: char| c.is_whitespace() || is_quote(&c));
            Some(end + ends.unwrap_or(rest.len()))
        } else if let Some(found) = ASSIGNED.captures(&text[at..]) {
            let value = at + found.get(0).expect("the whole match").end();
            match (found.name("name"), found.name("sign")) {
                // The one quote that seemed to close this value can be the one
                // that opens the next.
                (Some(name), Some(sign))
                    if names_a_secret(name.as_str())
                        && !text[value.min(end)..end].contains(char::is_alphanumeric) =>
                {
                    // That one took up to a space, a sign or a quote, and read
                    // on from there.
                    let left = first && end == range.end;
                    let before = text[range.start..at].trim_start_matches(['\\', '"']);
                    let before = match before.get(.."bearer".len()) {
                        Some(word) if word.eq_ignore_ascii_case("bearer") => {
                            before[word.len()..].trim_start()
                        }
                        _ => before,
                    };
                    let one_word = !before.contains(|c: char| {
                        c.is_whitespace() || matches!(c, ',' | ';' | '&' | '[') || is_quote(&c)
                    });
                    let sentence = prose
                        && sign.as_str() == ":"
                        && !found["gap"].is_empty()
                        && (left && one_word || !ALWAYS.is_match(name.as_str()));
                    value_end(text, value, &words(name.as_str()), sentence)
                }
                (Some(_), _) => None,
                _ => Some(value),
            }
        } else {
            None
        };
        match next {
            Some(next) if next > end => end = next,
            _ => return end,
        }
    }
}

/// Values assigned to the name of a secret, with the part of the name that
/// says so.
fn named_values(assignment: &Regex, prose: bool, text: &str) -> Vec<Find> {
    let mut finds = Vec::new();
    let mut from = 0;
    let mut described = None;
    while let Some(found) = assignment.captures_at(text, from) {
        let whole = found.get(0).expect("the whole match");
        // Only the name and its sign are read: a value may hold the next name.
        from = whole.end();
        let name = found.name("name").expect("always there");
        let sign = found.name("sign").expect("always there");
        let colon = sign.as_str() == ":";
        let gap = sign.end() < whole.end();
        let beside = if is_the_value(name.as_str()) {
            described.take()
        } else {
            None
        };
        // Fields may stand between the two, and not the end of what has them.
        let beside = beside.filter(|(at, _)| !text[*at..whole.start()].contains(['{', '}']));
        if let Some((_, name)) = beside {
            // `{"name":"DB_PASSWORD","value":"…"}`: the name is there already.
            let ends = |c: char| c.is_whitespace() || matches!(c, ',' | '}' | ']');
            let word = text[whole.end()..].split(ends).next().unwrap_or_default();
            let end = value_end(text, whole.end(), &words(name), false);
            if let Some(end) = end.filter(|_| !says_nothing(word)) {
                let end = and_what_it_names(text, whole.end()..end, prose, false);
                finds.push((whole.end()..end, "[redacted:key_value]".to_string()));
                from = end;
            }
            continue;
        }
        if describes(name.as_str()) {
            let name = text[whole.end()..].trim_start_matches(|c| c == '\\' || is_quote(&c));
            let end = name
                .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.' | '/'));
            let name = &name[..end.unwrap_or(name.len())];
            described = names_a_secret(name).then_some((whole.end(), name));
        }
        let always = ALWAYS.is_match(name.as_str());
        // `acme::secret::read`, and `arn:aws:secretsmanager:…:secret:db-main`.
        let path = colon
            && (text[whole.end()..].starts_with(':')
                || prose
                    && !always
                    && !gap
                    && whole.start() == name.start()
                    && text[..whole.start()].ends_with(':'));
        let secret = secret_word(name.as_str()).filter(|_| !path);
        let Some(secret) = secret else {
            continue;
        };
        let parts = words(name.as_str());
        // `refresh token: connection reset` and `password: hunter2` look the
        // same: a colon and a space begin a sentence as well as a value.
        // And so does a mark of ours: `[redacted:api_key]: expired`.
        let mark = text[..name.start()].ends_with("[redacted:")
            && text[name.end()..].starts_with(']')
            && is_a_kind(name.as_str());
        let sentence = colon && gap && prose && (!always || mark);
        let Some(end) = value_end(text, whole.end(), &parts, sentence) else {
            continue;
        };
        // The shortest end of the name that still names a secret goes with
        // the value: `DB_` stays, and says which password it was. A
        // `client_secret` goes whole: that is how a group already reads.
        let start = name.as_str()[..secret]
            .match_indices(['-', '_'])
            .rfind(|(at, _)| !ends_with_word(&name.as_str()[..*at], "client"))
            .map(|(at, _)| name.start() + at + 1)
            .unwrap_or(whole.start());
        let start = if mark { whole.end() } else { start };
        let end = and_what_it_names(text, whole.end()..end, prose, always);
        finds.push((start..end, "[redacted:key_value]".to_string()));
        from = end;
    }
    finds
}

/// Values after a flag. "the --token flag is missing" is a sentence too, so
/// only what is quoted or looks like a secret is one.
fn flag_values(flag: &Regex, text: &str) -> Vec<Find> {
    let mut finds = Vec::new();
    let mut from = 0;
    while let Some(found) = flag.captures_at(text, from) {
        let name = found.name("name").expect("always there").as_str();
        let value = found.name("value").expect("always there").start();
        // The value may be followed by the next flag, and be no value at all.
        from = value;
        if names_a_secret(name)
            && let Some(end) = value_end(text, value, &words(name), true)
        {
            let end = and_what_it_names(text, value..end, true, false);
            finds.push((value..end, "[redacted:key_value]".to_string()));
            from = end;
        }
    }
    finds
}

/// Where the value that starts at `at` ends, or `None` when there is nothing
/// left in it to hide. Where it may be a `sentence` instead, only what is
/// quoted or looks like a secret is a value.
fn value_end(text: &str, at: usize, name: &[String], sentence: bool) -> Option<usize> {
    let named = |word: &str| name.iter().any(|part| part == word);
    let (value, end) = if let Some((inner, end)) = quoted(text, at) {
        (&text[inner], end)
    } else {
        // The first word is read only as far as it takes: many values can stand
        // in it, and each would read it to its end.
        let rest = &text[at..];
        let begins = |word: &str| {
            rest.get(..word.len())
                .is_some_and(|first| first.eq_ignore_ascii_case(word))
                && !rest[word.len()..].starts_with(|c: char| !c.is_whitespace())
        };
        let scheme = named("authorization")
            .then(|| {
                [
                    "basic",
                    "bearer",
                    "digest",
                    "negotiate",
                    "ntlm",
                    "token",
                    "apikey",
                    "key",
                ]
                .into_iter()
                .chain(SIGNED_SCHEMES)
                .find(|scheme| begins(scheme))
            })
            .flatten();
        // A cookie is a list, and some schemes sign with one: `a=1; b=2`.
        let cookies = (named("cookie") || named("cookies"))
            && rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ',' | ';' | '&'))
                .any(|c| c == '=');
        let list = cookies || scheme.is_some_and(|scheme| SIGNED_SCHEMES.contains(&scheme));
        let end = if list {
            unquoted_end(text, at, Upto::Line)
        } else if let Some(scheme) = scheme {
            let after = at + scheme.len();
            let gap = text[after..].len() - text[after..].trim_start_matches([' ', '\t']).len();
            unquoted_end(text, after + gap, Upto::Word)
        } else {
            // No further than it takes to tell: the next name stands behind a
            // value that isn't one.
            let end = unquoted_end(text, at, Upto::Quote);
            let first = &text[at..end];
            let (sentence, inside) = match first.split_once('(') {
                // `api_key: Some("…")` holds a value, `token: Ident("…")` a word.
                Some((wrapper, inside))
                    if inside.contains(QUOTES) && !looks_like_a_secret(wrapper) =>
                {
                    (wrapper != "Some", inside)
                }
                _ => (sentence, first),
            };
            if sentence && !looks_like_a_secret(inside) {
                return None;
            }
            unquoted_end(text, at, Upto::Word)
        };
        (&text[at..end], end)
    };
    // What another rule took already, and the full stop after it.
    let left = inner_left(value);
    // `pass=14 fail=2` counts, and `pass=yes` answers.
    let counts = name.len() == 1
        && named("pass")
        && (left.len() < 4 || left.len() < 6 && left.chars().all(|c| c.is_ascii_digit()));
    (!says_nothing(left) && !counts).then_some(end)
}

/// Whether what is assigned holds nothing to hide: no letter and no digit, a
/// word for nothing, or a number too short to be a secret.
fn says_nothing(value: &str) -> bool {
    !value.contains(char::is_alphanumeric)
        || ["true", "false", "null", "none", "nil", "undefined"]
            .iter()
            .any(|word| value.eq_ignore_ascii_case(word))
        || value.len() <= 3 && value.chars().all(|c| c.is_ascii_digit())
}

/// Whether a word looks made up by a machine or chosen as a password, rather
/// than written in a sentence: letters among digits, capitals where no word
/// has them, a sign inside it, or no end to it.
fn looks_like_a_secret(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    let (letters, digits) = word.chars().fold((0, 0), |(letters, digits), c| {
        (
            letters + usize::from(c.is_alphabetic()),
            digits + usize::from(c.is_ascii_digit()),
        )
    });
    // An address or a path says where a secret is, and no key has both signs.
    if word.contains("://") || word.starts_with("arn:") || word.contains('/') && word.contains('.')
    {
        return false;
    }
    if digits > 0 {
        return letters + digits >= 6;
    }
    if word.contains(['!', '@', '#', '$', '%', '^', '*', '+', '=']) {
        return letters >= 4;
    }
    let runs = word.split(|c: char| !c.is_alphabetic());
    runs.map(|run| (run.len(), words(run).len()))
        .any(|(length, humps)| length >= 24 && humps == 1 || length >= 8 && length < humps * 3)
}

const MARK: &str = "[redacted:key_value]";

/// What stands after a mark and belongs to the value it was left for. The
/// older redactor took a value up to its first space, comma or quote, with
/// its name, so all there is to go by is how the rest looks.
fn left_behind(text: &str) -> Vec<Find> {
    let mut finds = Vec::new();
    let mut start = 0;
    for line in text.split(['\r', '\n']) {
        left_in_a_line(line, start, &mut finds);
        start += line.len() + 1;
    }
    finds
}

/// The line begins at `start`. Evidence is one line of JSON with any number of
/// marks in it, so none of them may read it from end to end.
fn left_in_a_line(text: &str, start: usize, finds: &mut Vec<Find>) {
    let mut quotes = Quotes::of(text);
    let mut from = 0;
    while let Some(at) = text[from..].find(MARK) {
        let at = from + at;
        let after = at + MARK.len();
        from = after;
        let (before, rest) = (&text[..at], &text[after..]);
        // One cookie of several: with a name again, the list goes whole.
        if rest.starts_with(';') && ends_with_word(before.trim_end(), "cookie:") {
            finds.push((start + at..start + after, "token=x".to_string()));
            continue;
        }
        let length = rest_of_the_value(before, rest, &mut quotes);
        // `Authorization: Basic …==` keeps its name today, and a failure has to
        // read the same to be the same.
        if let Some(length) = basic(rest).filter(|basic| {
            let more = rest.get(*basic..length).unwrap_or_default();
            !more.contains(char::is_alphanumeric)
        }) {
            let written = if before.trim_end().ends_with(['{', ',']) {
                r#""authorization":"[redacted:basic]"#
            } else {
                "Authorization: [redacted:basic]"
            };
            from = after + length;
            finds.push((start + at..start + from, written.to_string()));
            continue;
        }
        if length > 0 {
            from = after + length;
            finds.push((start + at..start + from, MARK.to_string()));
        }
    }
}

/// The quotes of a line, read once however many marks ask for them, each
/// behind the one before.
struct Quotes<'a> {
    line: &'a str,
    /// How many there are up to `read`, by the backslashes in front.
    passed: BTreeMap<usize, usize>,
    read: usize,
    next: usize,
}

impl<'a> Quotes<'a> {
    fn of(line: &'a str) -> Self {
        Self {
            line,
            passed: BTreeMap::new(),
            read: 0,
            next: 0,
        }
    }

    /// How many with `escapes` backslashes stand before `at`.
    fn before(&mut self, at: usize, escapes: usize) -> usize {
        for (quote, _) in self.line[self.read..at].match_indices('"') {
            let run = backslashes_before(&self.line[..self.read + quote]);
            *self.passed.entry(run).or_default() += 1;
        }
        self.read = at;
        self.passed.get(&escapes).copied().unwrap_or_default()
    }

    /// Where the first one behind `at` stands.
    fn after(&mut self, at: usize) -> Option<usize> {
        if self.next < at {
            let quote = self.line[at..].find('"');
            self.next = quote.map_or(self.line.len(), |quote| at + quote);
        }
        (self.next < self.line.len()).then_some(self.next)
    }
}

fn backslashes_before(text: &str) -> usize {
    text.len() - text.trim_end_matches('\\').len()
}

fn ends_with_word(text: &str, word: &str) -> bool {
    let at = text.len().checked_sub(word.len());
    at.and_then(|at| text.get(at..))
        .is_some_and(|end| end.eq_ignore_ascii_case(word))
}

/// More than any one word has that stands in a pair of quotes: what is longer
/// is taken whole, and not read again for every mark in it.
const LONGEST_WORD: usize = 512;

/// How long the credentials are of a `Basic` whose name went.
fn basic(rest: &str) -> Option<usize> {
    let word = rest
        .strip_prefix(' ')?
        .split([' ', '\t', '"', '\'', '\\', ',', ';'])
        .next()?
        .trim_end_matches('.');
    padded(word).then_some(1 + word.len())
}

/// How much of `rest`, the line after a mark, is still the value.
fn rest_of_the_value(before: &str, rest: &str, quotes: &mut Quotes) -> usize {
    let after = before.len() + MARK.len();
    let quote = quotes.after(after).map(|quote| quote - after);
    let inside = rest[..quote.unwrap_or(rest.len())].trim_end_matches('\\');
    let behind = quote.map_or("", |quote| &rest[quote + 1..]);
    // It went up to the quote that opens the value: `Some("…")`, `=>"…"`, and
    // `\"…\"` in a JSON text.
    if rest.starts_with(char::is_alphanumeric) {
        let wrapped =
            behind.starts_with(')') && inside.len() <= LONGEST_WORD && !inside.contains(' ');
        let phrase = || inside.matches('-').count() > 1;
        return match quote {
            // `token: Ident("foo")` reads like that today as well.
            Some(quote) if !wrapped || phrase() || looks_like_a_secret(inside) => {
                quote + 1 + usize::from(wrapped && inside.len() == quote)
            }
            _ => 0,
        };
    }
    // A quote that closes here and opened nowhere: `"correct horse"`.
    if let Some(quote) = quote
        && opened_with_the_value(before, quote - inside.len(), quotes)
        && inside
            .chars()
            .last()
            .is_some_and(|c| !c.is_whitespace() && !",:([{".contains(c))
        && (!inside.ends_with('=') || padded(inside))
        && behind
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || ",;)]}\\\"".contains(c))
    {
        return quote + 1;
    }
    // `a,b` is one value, and `a, b` two, as `a,"b"` is.
    let next = rest.chars().nth(1).unwrap_or(' ');
    if rest.starts_with([',', ';', '&', '[', '\'']) && !"\"\\".contains(next) {
        return unquoted_end(rest, 0, Upto::Word);
    }
    let word = rest.trim_start_matches([' ', '\t']);
    let gap = rest.len() - word.len();
    if gap == 0 {
        return 0;
    }
    // `Authorization: Digest username="…", …`: the scheme went, its list not.
    let begins = |name: &str| {
        word.get(..name.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(name))
            && word[name.len()..].starts_with('=')
    };
    if SIGNED_WITH.iter().any(|name| begins(name)) {
        return gap + unquoted_end(word, 0, Upto::Line);
    }
    // `Authorization: token …`.
    let word = &word[..unquoted_end(word, 0, Upto::Word)];
    let word = word.split(['"', '\\']).next().unwrap_or_default();
    if stands_for_a_key(word) {
        return gap + word.len();
    }
    0
}

/// Whether an unquoted word right behind an old mark can only be the rest of
/// a value. The next word of the sentence stands there as often, and one taken
/// for a rest opens a problem people know a second time: `E11000`, `node18`,
/// `us-east-1`, `pod/pay-7f9c` and `usr_01HV3` stay, and so does a short rest.
fn stands_for_a_key(word: &str) -> bool {
    let word = word.trim_end_matches('.');
    // `PaymentIntentService2` is a name with a number.
    let name = word.trim_end_matches(|c: char| c.is_ascii_digit());
    word.len() >= 16
        && !word.contains(['-', '_', '/', '.', ':'])
        && !word.trim_end_matches('=').contains('=')
        && !name.is_empty()
        && looks_like_a_secret(if name.contains(|c: char| c.is_ascii_digit()) {
            word
        } else {
            name
        })
}

/// Whether the `=` at the end pads a value, and names none: `user="…"`.
fn padded(text: &str) -> bool {
    let Some(value) = text.strip_suffix('=') else {
        return false;
    };
    if value.ends_with('=') {
        return true;
    }
    let ends = value.len().saturating_sub(LONGEST_WORD);
    let word = value
        .char_indices()
        .rev()
        .take_while(|(at, c)| *at >= ends && ![' ', ',', ';'].contains(c));
    let word = word.last().map_or("", |(at, _)| &value[at..]);
    word.len() > 14 && looks_like_a_secret(word)
}

/// Whether a quote behind this many backslashes is closed `before` a mark, so
/// that the next one closes the value. The mark also took the quote before
/// the name, which in `{"error":"password: …"}` opened the text around it.
fn opened_with_the_value(before: &str, escapes: usize, quotes: &mut Quotes) -> bool {
    let run = backslashes_before;
    let quotes = quotes.before(before.len(), escapes);
    let named = before.trim_end_matches('\\').trim_end();
    let around = match named.strip_suffix(':').map(str::trim_end) {
        // Only a key of a document: `refused by "norte": password=…` is prose.
        Some(key) => key.strip_suffix('"').is_some_and(|key| {
            let opens = key.rfind('"').map_or("", |at| &key[..at]);
            run(key) == escapes
                && opens
                    .trim_end_matches('\\')
                    .trim_end()
                    .ends_with(['{', ','])
        }),
        None => named.ends_with('=') && run(before) == escapes,
    };
    (quotes + usize::from(around)).is_multiple_of(2)
}

/// The parameters such a list begins with.
const SIGNED_WITH: [&str; 8] = [
    "username",
    "realm",
    "nonce",
    "credential",
    "keyid",
    "algorithm",
    "signature",
    "response",
];

/// Schemes of an `Authorization` header that carry a list of parameters.
const SIGNED_SCHEMES: [&str; 4] = ["digest", "aws4-hmac-sha256", "hmac", "signature"];

/// `value` without the mark another rule left, when nothing but punctuation
/// follows it.
fn inner_left(value: &str) -> &str {
    let mark = value.find(']').map_or(0, |at| at + 1);
    let left = is_a_mark(&value[..mark]) && !value[mark..].contains(char::is_alphanumeric);
    if left { "" } else { value }
}

/// A quoted value, escaped any number of times: what is in it, and where its
/// closing quote ends. A quote that never closes was cut, and holds the rest
/// of its line.
fn quoted(text: &str, at: usize) -> Option<(Range<usize>, usize)> {
    let rest = &text[at..];
    let escapes = rest.len() - rest.trim_start_matches('\\').len();
    let quote = rest[escapes..].chars().next().filter(is_quote)?;
    let inner = at + escapes + 1;
    let mut before = 0;
    for (offset, c) in text[inner..].char_indices() {
        let closes = if escapes == 0 {
            before % 2 == 0
        } else {
            before == escapes
        };
        if c == quote && closes {
            let end = inner + offset;
            return Some((inner..end - before.min(escapes), end + 1));
        }
        if c == '\n' {
            return Some((inner..inner + offset, inner + offset));
        }
        before = if c == '\\' { before + 1 } else { 0 };
    }
    Some((inner..text.len(), text.len()))
}

const QUOTES: [char; 3] = ['"', '\'', '`'];

fn is_quote(c: &char) -> bool {
    QUOTES.contains(c)
}

/// How far a value with no quote around it is read.
#[derive(Clone, Copy, PartialEq)]
enum Upto {
    /// To the end of the first quote that opens in it, if one does.
    Quote,
    Word,
    /// A list runs to the end of its line.
    Line,
}

/// Where a value with no quote around it ends: at a space, at a quote that
/// was open before it, or at a `,`, `;` or `&` that another assignment
/// follows.
fn unquoted_end(text: &str, at: usize, upto: Upto) -> usize {
    let mut end = at;
    while let Some(c) = text[end..].chars().next() {
        let opens = matches!(text[at..end].chars().last(), Some('(' | '='));
        // Read once: no backslash of a run begins a quote when the first does
        // not.
        let escapes = text[end..].bytes().take_while(|b| *b == b'\\').count();
        if escapes > 0 && !text[end + escapes..].starts_with(QUOTES) {
            end += escapes;
            continue;
        }
        // One in the middle of a word closes nothing.
        let inside = c == '`' && !opens && text[end + 1..].starts_with(char::is_alphanumeric);
        if let Some((_, closed)) = quoted(text, end).filter(|_| !inside) {
            // `Some("…")` and `realm="…"` hold a quote of their own.
            if !opens {
                break;
            }
            end = closed;
            if upto == Upto::Quote {
                break;
            }
            continue;
        }
        let ends = match c {
            '\n' | '\r' => true,
            _ if upto == Upto::Line => false,
            ',' | ';' | '&' => {
                let next: &str = text[end + 1..]
                    .split(|c: char| {
                        c.is_whitespace() || matches!(c, ',' | ';' | '&') || is_quote(&c)
                    })
                    .next()
                    .unwrap_or_default();
                next.is_empty() || next.contains(['=', ':'])
            }
            c => c.is_whitespace(),
        };
        if ends {
            break;
        }
        end += c.len_utf8();
    }
    end
}

/// The rules that read names; the others are patterns alone.
const NAMED: &str = "named";
const FLAG: &str = "flag";

/// Order matters: the widest, most structural shapes first, so a PEM block or
/// a credentialed URL is taken whole instead of being nibbled by the
/// key/value rule.
fn builtin_rules() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "pem",
            r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----",
            "[redacted:pem]",
        ),
        (
            // One that was cut before its end: the lines of the key that are
            // there, and not what is said about a key with none.
            "pem_cut",
            concat!(
                r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----",
                r"(?:(?:\s|\\+[rn])*(?:Proc-Type|DEK-Info):[^\r\n\\]*)*",
                r"(?:(?:\s|\\+[rn])+[A-Za-z0-9+/=]{16,})+",
                // The line it was cut in: a word there is prose again.
                r#"(?:(?:\r?\n|\\+[rn])+(?:[A-Za-z]*[0-9+/=][^\s\\"'`]*|[A-Za-z]+(?:\z|…|\.\.\.)))?"#,
            ),
            "[redacted:pem]",
        ),
        (
            "url_credentials",
            r#"(?i)\b([a-z][a-z0-9+.\-]*://)(?:[^:/@\s]*:(?:[^\s"'/]*|[^@\s]+)|[a-z0-9_.~%+\-]{16,})@"#,
            "${1}[redacted:url_credentials]@",
        ),
        (
            // Go's MySQL address: `user:password@tcp(host:3306)/db`.
            "address_credentials",
            r#"[^\s:/@"']+:[^\s@"']+@(tcp|unix)\("#,
            "[redacted:url_credentials]@${1}(",
        ),
        (
            // Azure, Google and CloudFront sign an address with one of these.
            "address_signature",
            r#"(?i)((?:[?&]|&amp;)(?:x-goog-)?sig(?:nature)?=)[^&\s"'`<>()\[\]]+"#,
            "${1}[redacted:signature]",
        ),
        (
            "webhook",
            r#"(?i)\b(hooks\.slack\.com/(?:services|workflows|triggers)/|discord(?:app)?\.com/api/webhooks/)[^\s"'`<>()\[\]]+"#,
            "${1}[redacted:webhook]",
        ),
        (
            "bearer",
            r"(?i)\bbearer\s+[A-Za-z0-9\-._~+/]+=*",
            "[redacted:bearer]",
        ),
        (
            // Only what is padded: "basic authentication" is prose.
            "basic",
            r"(?i)\bbasic\s+[a-z0-9+/]{4,}={1,2}",
            "[redacted:basic]",
        ),
        (
            "jwt",
            r"\beyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\b",
            "[redacted:jwt]",
        ),
        (
            "api_key",
            concat!(
                r"\b(?:sk-[A-Za-z0-9_\-]{8,}|gh[pousr]_[A-Za-z0-9]{16,}|xox[abprs]-[A-Za-z0-9\-]{10,}|AKIA[0-9A-Z]{16}",
                // Stripe, Google, GitHub fine-grained, GitLab, npm, Hugging
                // Face, Slack's app tokens and AWS's temporary ids.
                r"|(?:sk|rk|pk)_(?:live|test)_[A-Za-z0-9]{8,}|whsec_[A-Za-z0-9]{16,}",
                r"|AIza[A-Za-z0-9_\-]{16,}|ya29\.[A-Za-z0-9_\-]{16,}|GOCSPX-[A-Za-z0-9_\-]{16,}",
                r"|github_pat_[A-Za-z0-9_]{16,}|glpat-[A-Za-z0-9_\-]{16,}|npm_[A-Za-z0-9]{24,}",
                r"|hf_[A-Za-z0-9]{20,}|xapp-[A-Za-z0-9\-]{10,}|ASIA[0-9A-Z]{16}",
                // SendGrid, DigitalOcean, Shopify and Twilio.
                r"|SG\.[A-Za-z0-9_\-]{16,}\.[A-Za-z0-9_\-]{16,}|do[opr]_v1_[A-Za-z0-9]{16,}",
                r"|shp(?:at|ca|pa|ss)_[A-Za-z0-9]{16,}|SK[0-9a-f]{32})\b",
            ),
            "[redacted:api_key]",
        ),
        (
            "telegram",
            r"(\bbot|\b)[0-9]{8,10}:[A-Za-z0-9_\-]{32,}",
            "${1}[redacted:api_key]",
        ),
        (
            // `curl -u user:password`; `docker run -u 1000:1000` is no secret.
            "curl_user",
            r#"(?i)(\bcurl\b[^\r\n]*?\s(?:-u|--user)[\s=]*["']?[^\s:"']+:)[^\s"']+"#,
            "${1}[redacted:password]",
        ),
        (
            "mysql_password",
            r#"(?i)(\bmysql[a-z]*\b[^\r\n]*?\s-p)["']?[^\s"']+"#,
            "${1}[redacted:password]",
        ),
        (
            // `ALTER USER app PASSWORD '…'`, `IDENTIFIED BY '…'`.
            "sql_password",
            r"(?i)(\b(?:password|identified\s+by)\s+)'[^'\r\n]+'",
            "${1}[redacted:password]",
        ),
        (
            "element",
            r"(?i)(<[a-z0-9:._\-]*(?:password|passwd|passphrase|secret|token|api_?key)>)[^<]+</",
            "${1}[redacted:key_value]</",
        ),
        (
            NAMED,
            r#"(?:\\*["'`])?(?P<name>[A-Za-z0-9_\-]+)(?:\\*["'`])?\]?\s*(?P<sign>=>|:=|[:=])(?:\s|\\+[rn]\s)*"#,
            "[redacted:key_value]",
        ),
        (
            FLAG,
            r"(?:^|\s)--?(?P<name>[A-Za-z][A-Za-z0-9_\-]*)\s+(?P<value>)[^\s\-]",
            "[redacted:key_value]",
        ),
        (
            // What the rule above leaves to it: `password::reset`. Kept as it
            // was, since a group is known by its redacted message.
            "key_value",
            concat!(
                r#"(?i)"?\b(?:"#,
                always_names!(),
                r#")\b"?\s*[:=]\s*"?[^\s,;"'&\[]+"?"#
            ),
            "[redacted:key_value]",
        ),
        (
            "email",
            r"(?i)\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b",
            "[redacted:email]",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_bearer_token_never_survives_capture() {
        let (redacted, hits) = Redactor::default()
            .redact("upstream said 401 for Authorization: Bearer abc.def-ghi_jkl=");
        assert!(!redacted.contains("abc.def"), "{redacted}");
        assert_eq!(
            redacted, "upstream said 401 for Authorization: [redacted:bearer]",
            "the narrower rule wins and the wider one does not redact it again"
        );
        assert_eq!(hits, 1);
    }

    #[test]
    fn a_connection_string_keeps_its_shape_and_loses_its_credentials() {
        let (redacted, hits) =
            Redactor::default().redact("could not connect to postgres://admin:hunter2@db:5432/app");
        assert_eq!(
            redacted,
            "could not connect to postgres://[redacted:url_credentials]@db:5432/app"
        );
        assert_eq!(hits, 1);
    }

    #[test]
    fn prefixed_keys_jwts_and_pem_blocks_are_taken_whole() {
        let redactor = Redactor::default();
        for secret in [
            "sk-abcdefghijklmnop",
            "ghp_0123456789abcdefghij",
            "xoxb-1234567890-abcdef",
            "AKIAIOSFODNN7EXAMPLE",
            "eyJhbGciOi.eyJzdWIiOi.SflKxwRJSM",
        ] {
            let (redacted, hits) = redactor.redact(&format!("leaked {secret} here"));
            assert_eq!(hits, 1, "{secret} was not redacted: {redacted}");
            assert!(!redacted.contains(secret), "{redacted}");
        }

        let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEow==\n-----END RSA PRIVATE KEY-----";
        let (redacted, hits) = redactor.redact(&format!("key: {pem}"));
        assert_eq!(hits, 1);
        assert!(!redacted.contains("MIIEow"), "{redacted}");
    }

    #[test]
    fn a_sensitive_key_value_pair_is_redacted_in_prose_and_in_json() {
        let redactor = Redactor::default();
        let (redacted, _) = redactor.redact("failed with api_key=abcd1234 and password: hunter2");
        assert!(!redacted.contains("abcd1234"), "{redacted}");
        assert!(!redacted.contains("hunter2"), "{redacted}");

        let (redacted, _) = redactor.redact(r#"{"client_secret": "shhh"}"#);
        assert!(!redacted.contains("shhh"), "{redacted}");
    }

    #[test]
    fn json_redaction_walks_values_and_leaves_keys_alone() {
        let redactor = Redactor::default();
        let mut document = json!({
            "spans": [{
                "attributes": { "db.statement": "connect postgres://u:p@h/db" },
                "events": [{ "exception.message": "Bearer abc.def-ghi" }],
            }],
            "count": 3,
        });
        let hits = redactor.redact_json(&mut document);
        assert_eq!(hits, 2);
        let rendered = document.to_string();
        assert!(!rendered.contains("u:p@h"), "{rendered}");
        assert!(rendered.contains("db.statement"), "keys survive");
        assert_eq!(document["count"], 3, "non-strings are untouched");
    }

    #[test]
    fn an_ordinary_message_is_returned_unchanged_and_uncounted() {
        let (redacted, hits) =
            Redactor::default().redact("expected version 41, found 42 for session s_7a1");
        assert_eq!(redacted, "expected version 41, found 42 for session s_7a1");
        assert_eq!(hits, 0);
    }

    #[test]
    fn an_operator_pattern_runs_after_the_built_ins_and_is_named_for_its_slot() {
        let redactor = Redactor::new(&[r"CUST-\d{4}".to_string()]).expect("valid pattern");
        let (redacted, hits) = redactor.redact("order CUST-9182 failed");
        assert_eq!(redacted, "order [redacted:custom:0] failed");
        assert_eq!(hits, 1);
    }

    #[test]
    fn an_invalid_operator_pattern_names_its_slot() {
        let error = Redactor::new(&["([unclosed".to_string()]).expect_err("invalid pattern");
        assert!(error.contains("redaction.patterns[0]"), "{error}");
    }

    #[test]
    fn sensitive_keys_are_recognised_case_insensitively() {
        assert!(Redactor::is_sensitive_key("Authorization"));
        assert!(Redactor::is_sensitive_key("http.request.header.api_key"));
        assert!(!Redactor::is_sensitive_key("function_id"));
    }
}
