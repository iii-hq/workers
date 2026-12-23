//! What one message says: a JSON line's own words and fields, or the message as it is.

use std::borrow::Cow;
use std::collections::HashSet;

use serde_json::{Map, Value};

use super::keys::{About, about, answers};
use super::sentence::{Kind, Said, clean, kind_of};
use super::words;

/// Fields read of one line; the codes among what follows still are.
const FIELDS: usize = 400;
/// The longest status or code: anything longer is read as a text.
const CODE: usize = 60;

/// A message, and what it carries inside its fields.
pub struct Head<'a> {
    pub text: Cow<'a, str>,
    /// What the fields of a JSON line add to its message.
    pub fields: Vec<(String, Said)>,
    /// The stack trace in one of them.
    pub stack: Option<String>,
    /// A JSON line says itself whether it is about a failure.
    pub failing: Option<bool>,
}

/// The words of `message`. `loud`: iii cloud says it is a warning or worse.
pub fn head(message: &str, loud: bool) -> Head<'_> {
    let plain = message.trim();
    if plain.starts_with('{')
        && plain.ends_with('}')
        && let Ok(Value::Object(line)) = serde_json::from_str::<Value>(plain)
        && let Some(head) = Spoken::of(&line, loud)
    {
        return head;
    }
    Head {
        text: Cow::Borrowed(message),
        fields: Vec::new(),
        stack: None,
        failing: None,
    }
}

/// The first of `names` with a text of its own.
fn string<'v>(line: &'v Map<String, Value>, names: &[&str]) -> Option<&'v Value> {
    names
        .iter()
        .filter_map(|n| line.get(*n))
        .find(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
}

fn object<'v>(line: &'v Map<String, Value>, names: &[&str]) -> Option<&'v Map<String, Value>> {
    names.iter().find_map(|n| line.get(*n)?.as_object())
}

/// `404`, or `"404"`.
fn status(value: &Value) -> Option<u64> {
    let n = match value {
        Value::String(s) if s.len() == 3 => s.parse().ok()?,
        other => other.as_u64()?,
    };
    (100..=999).contains(&n).then_some(n)
}

/// `0A000`: five digits and capitals.
fn sqlstate(text: &str) -> bool {
    text.len() == 5
        && text
            .bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
}

/// The level a line gives itself: a warning or worse. pino's are numbers.
fn loud(line: &Map<String, Value>) -> bool {
    ["level", "severity", "levelname", "lvl", "loglevel", "@l"]
        .iter()
        .filter_map(|n| line.get(*n))
        .any(|v| match v {
            Value::String(s) => {
                let s = s.to_lowercase();
                [
                    "warn", "err", "fatal", "crit", "alert", "emerg", "panic", "severe",
                ]
                .iter()
                .any(|w| s.starts_with(w))
            }
            other => other.as_u64().is_some_and(|n| (40..=60).contains(&n)),
        })
}

/// A JSON line being read as a sentence: its message, the request it is about, the error, and the
/// fields that say what happened and to which part. A field that only says which one of many, who,
/// when or how much is left out: its value is in the line itself. One whose key isn't known is never
/// left out.
struct Spoken<'v> {
    failing: bool,
    /// The line has no message: its fields are all it says.
    bare: bool,
    /// What was read already, by where it is.
    read: Vec<*const Value>,
    fields: Vec<(String, Said)>,
    /// The fields told, as they are.
    told: HashSet<String>,
    path: Vec<&'v str>,
}

impl<'v> Spoken<'v> {
    fn of(line: &'v Map<String, Value>, louder: bool) -> Option<Head<'static>> {
        // Rust's `tracing` puts what was said under `fields`.
        if let Some(inner) = object(line, &["fields"]) {
            let mut flat = line.clone();
            flat.remove("fields");
            // The module it was written in.
            flat.remove("target");
            for (key, value) in inner {
                flat.entry(key).or_insert_with(|| value.clone());
            }
            return Spoken::of(&flat, louder);
        }
        let message = string(
            line,
            &["msg", "message", "text", "log", "body", "@m", "@mt"],
        );
        let error = object(line, &["err", "error", "exception", "e"]);
        let failure = error
            .and_then(|e| string(e, &["message", "msg", "detail"]))
            .or_else(|| {
                string(
                    line,
                    &[
                        "err",
                        "error",
                        "exception",
                        "error_message",
                        "errorMessage",
                        "error.message",
                        "@x",
                    ],
                )
            });
        let stack = error
            .and_then(|e| string(e, &["stack", "stack_trace", "stacktrace", "trace"]))
            .or_else(|| {
                string(
                    line,
                    &[
                        "stack",
                        "stack_trace",
                        "stacktrace",
                        "exc_info",
                        "exc_text",
                        "error.stack_trace",
                        "error.stack",
                        "exception",
                        "@x",
                    ],
                )
            })
            .filter(|s| s.as_str().is_some_and(|s| s.contains('\n')));
        let request = object(line, &["req", "request", "http"]).unwrap_or(line);
        let answer = object(line, &["res", "response", "http"]).unwrap_or(line);
        let method = string(request, &["method", "http_method", "httpMethod"]);
        let path = string(request, &["url", "path", "uri", "route"]);
        let answered = [
            "statusCode",
            "status_code",
            "status",
            "http_status",
            "httpStatus",
        ]
        .iter()
        .find_map(|n| answer.get(*n).filter(|v| status(v).is_some()));

        let mut spoken = Spoken {
            failing: false,
            bare: false,
            read: Vec::new(),
            fields: Vec::new(),
            told: HashSet::new(),
            path: Vec::new(),
        };
        let mut say = |value: Option<&'v Value>| -> Option<&'v str> {
            spoken.read.extend(value.map(std::ptr::from_ref));
            value.and_then(Value::as_str).map(str::trim)
        };
        let mut text = say(message).unwrap_or("").to_string();
        let stack = say(stack);
        // A whole trace as the error's text is read as one.
        let failure = say(failure).filter(|f| Some(*f) != stack);
        let mut code = None;
        if let (Some(method), Some(path)) = (method, path) {
            let (method, path) = (say(Some(method))?, say(Some(path))?);
            code = answered.and_then(status);
            let code = code.map(|s| format!(" {s}")).unwrap_or_default();
            let request = format!("{} {path}{code}", method.to_uppercase());
            text = match text.as_str() {
                "" => request,
                said => format!("{said} ({request})"),
            };
        } else if let Some(answered) = answered.filter(|_| !text.is_empty()) {
            code = status(answered);
            text.push_str(&format!(" status={}", code?));
        }
        if code.is_some() {
            say(answered);
        }
        if let Some(failure) = failure.filter(|f| !text.contains(f)) {
            if !text.is_empty() {
                text.push_str(": ");
            }
            text.push_str(failure);
        }
        spoken.failing = louder
            || loud(line)
            || error.is_some()
            || failure.is_some()
            || stack.is_some()
            || code.is_some_and(|c| c >= 400)
            || words::errorish(&text);
        spoken.bare = text.is_empty();
        spoken.object(line, false);
        if text.is_empty() && stack.is_none() && spoken.fields.is_empty() {
            return None;
        }
        Some(Head {
            text: Cow::Owned(text),
            fields: spoken.fields,
            stack: stack.map(str::to_owned),
            failing: Some(spoken.failing),
        })
    }

    /// The fields of an object. `given`: it is about which one, so only a status or a code in it
    /// is said.
    fn object(&mut self, fields: &'v Map<String, Value>, given: bool) {
        for (key, value) in fields {
            if self.read.contains(&std::ptr::from_ref(value)) {
                continue;
            }
            let about = about(&self.path, key);
            if about == About::Nothing {
                continue;
            }
            self.path.push(key);
            self.value(value, about, given);
            self.path.pop();
        }
    }

    fn value(&mut self, value: &'v Value, about: About, given: bool) {
        match value {
            Value::Object(inner) => self.object(inner, given || about == About::Which),
            Value::Array(items) => {
                for item in items {
                    if !self.read.contains(&std::ptr::from_ref(item)) {
                        self.value(item, about, given);
                    }
                }
            }
            Value::Null => {}
            scalar => {
                if let Some(said) = self.scalar(scalar, about, given) {
                    self.push(said);
                }
            }
        }
    }

    /// One field is told once, whatever stands between it and the line.
    fn push(&mut self, said: Said) {
        if self.fields.len() >= FIELDS && !matches!(said, Said::Code(_)) {
            return;
        }
        let key = self.key();
        if self.told.insert(format!("{key}={said:?}")) {
            self.fields.push((key, said));
        }
    }

    /// The key as it is told: without the objects that only say it is about the error or the answer.
    fn key(&self) -> String {
        let mut path = self.path.as_slice();
        while let [first, _, ..] = path
            && matches!(
                *first,
                "err" | "error" | "exception" | "e" | "res" | "response" | "http"
            )
        {
            path = &path[1..];
        }
        while let [.., _, last] = path
            && matches!(*last, "message" | "msg")
        {
            path = &path[..path.len() - 1];
        }
        // At most the last three, each with nothing a sentence couldn't hold.
        let path = &path[path.len().saturating_sub(3)..];
        let mut key = String::new();
        for part in path {
            if !key.is_empty() {
                key.push('.');
            }
            key.extend(clean(part, 60).chars().map(|c| {
                if matches!(c, ' ' | '=' | '"' | '{' | '}') {
                    '_'
                } else {
                    c
                }
            }));
        }
        key
    }

    fn scalar(&self, value: &'v Value, about: About, given: bool) -> Option<Said> {
        let hole = |value: String, kind: Kind, n: Option<f64>| Some(Said::Value(kind, value, n));
        if about != About::Why && given {
            return None;
        }
        // Without a message, which one and how much are what the line says.
        if about == About::Which && !self.bare {
            return None;
        }
        match value {
            Value::Bool(is) => match about {
                About::Why => Some(Said::Code(is.to_string())),
                About::What | About::Unknown if self.failing => Some(Said::Code(is.to_string())),
                _ => hole(is.to_string(), Kind::Text, None),
            },
            Value::Number(n) => {
                let whole = n.as_i64();
                let code = match about {
                    About::Why => whole.is_some_and(|n| n.abs() < 1_000_000_000),
                    // A key nobody knows counts something.
                    About::Unknown => whole.is_some_and(|n| self.answers(n)),
                    _ => false,
                };
                if code {
                    Some(Said::Code(n.to_string()))
                } else {
                    hole(n.to_string(), Kind::Number, n.as_f64())
                }
            }
            Value::String(text) => self.text(text.trim(), about),
            _ => None,
        }
    }

    /// An HTTP status by its key (`upstream: 302`), or a failure's by its shape: `x: 503`.
    fn answers(&self, n: i64) -> bool {
        words::failed_status(n)
            || (100..=599).contains(&n) && self.path.last().is_some_and(|key| answers(key))
    }

    fn text(&self, text: &str, about: About) -> Option<Said> {
        if text.is_empty() || matches!(text, "Error" | "error") && about == About::Why {
            return None;
        }
        let hole = || {
            let (kind, n) = kind_of(text);
            Some(Said::Value(kind, text.to_string(), n))
        };
        // Several lines under an error are its trace: the first of them is read elsewhere.
        let word = text.len() <= CODE
            && text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c));
        let number =
            word && text.len() <= 9 && text.bytes().all(|c| c.is_ascii_digit() || c == b'-');
        match about {
            About::Why if number => Some(Said::Code(text.to_string())),
            // An id in the place of a code is an id.
            About::Why if word && !matches!(kind_of(text).0, Kind::Id | Kind::Time) => {
                Some(Said::Code(text.to_string()))
            }
            About::Why if word && (words::says_why(text) || sqlstate(text)) => {
                Some(Said::Code(text.to_string()))
            }
            About::Why | About::What => Some(Said::Text(text.to_string())),
            About::Unknown => {
                let says = words::state(text)
                    || words::loud_code(text)
                    || words::camel(text)
                    || words::errorish(text)
                    || number && text.parse().is_ok_and(|n| self.answers(n));
                if says && word {
                    Some(Said::Code(text.to_string()))
                } else if says || self.failing && !number {
                    Some(Said::Text(text.to_string()))
                } else {
                    hole()
                }
            }
            // `database: up` says how it is.
            About::Named if word && words::state(text) => Some(Said::Code(text.to_string())),
            About::Named | About::Which => hole(),
            About::Nothing => None,
        }
    }
}
