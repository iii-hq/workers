//! What one message says: a JSON line's own words, or the message as it is.

use std::borrow::Cow;

use serde_json::{Map, Value};

/// Fields read from a JSON line that has no message of its own.
const FIELDS: usize = 24;

/// A message, and the stack it carries inside a field.
pub struct Head<'a> {
    pub text: Cow<'a, str>,
    pub stack: Option<String>,
}

/// The words of `message`.
pub fn head(message: &str) -> Head<'_> {
    let plain = message.trim();
    if plain.starts_with('{')
        && plain.ends_with('}')
        && let Ok(Value::Object(line)) = serde_json::from_str::<Value>(plain)
        && let Some((text, stack)) = spoken(&line)
    {
        return Head {
            text: Cow::Owned(text),
            stack,
        };
    }
    Head {
        text: Cow::Borrowed(message),
        stack: None,
    }
}

fn string<'v>(line: &'v Map<String, Value>, names: &[&str]) -> Option<&'v str> {
    names
        .iter()
        .filter_map(|n| line.get(*n)?.as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}

fn object<'v>(line: &'v Map<String, Value>, names: &[&str]) -> Option<&'v Map<String, Value>> {
    names.iter().find_map(|n| line.get(*n)?.as_object())
}

/// A JSON line as a sentence: its message, the request it is about, the error, and the fields
/// that say what happened. Fields that only say which one, or when, are left out: their values
/// are in the line itself.
fn spoken(line: &Map<String, Value>) -> Option<(String, Option<String>)> {
    // Rust's `tracing` puts what was said under `fields`.
    if let Some(inner) = object(line, &["fields"]) {
        let mut flat = line.clone();
        flat.remove("fields");
        for (key, value) in inner {
            flat.entry(key).or_insert_with(|| value.clone());
        }
        return spoken(&flat);
    }
    let message = string(line, &["msg", "message", "text", "log", "body", "@m"]);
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
                    "error.stack_trace",
                    "exception",
                ],
            )
        })
        .filter(|s| s.contains('\n'))
        .map(str::to_owned);
    // A whole trace as the error's text: its frames are the body.
    let failure = failure.map(|f| f.lines().next().unwrap_or(f));
    let mut out = String::new();
    if let Some(message) = message {
        out.push_str(message);
    }
    let request = object(line, &["req", "request", "http"]).unwrap_or(line);
    let answer = object(line, &["res", "response", "http"]).unwrap_or(line);
    let method = string(request, &["method", "http_method", "httpMethod"]);
    let path = string(request, &["url", "path", "uri", "route"]);
    let status = ["statusCode", "status_code", "status", "http_status"]
        .iter()
        .find_map(|n| answer.get(*n)?.as_u64());
    if let (Some(method), Some(path)) = (method, path) {
        let status = status.map(|s| format!(" {s}")).unwrap_or_default();
        let request = format!("{} {path}{status}", method.to_uppercase());
        if out.is_empty() {
            out = request;
        } else {
            out.push_str(&format!(" ({request})"));
        }
    } else if let Some(status) = status.filter(|_| !out.is_empty()) {
        out.push_str(&format!(" status={status}"));
    }
    if let Some(failure) = failure.filter(|f| !out.contains(f)) {
        if !out.is_empty() {
            out.push_str(": ");
        }
        out.push_str(failure);
    }
    if out.is_empty() {
        fields(line, &mut out);
        return (!out.is_empty()).then_some((out, stack));
    }
    let mut said: Vec<(&str, String)> = Vec::new();
    for source in [Some(line), error].into_iter().flatten() {
        for (key, value) in source {
            if says_what(key) && !said.iter().any(|(k, _)| *k == key) {
                match value {
                    Value::String(s) if !s.is_empty() && s.len() <= 60 => {
                        said.push((key, s.clone()));
                    }
                    Value::Number(n) if key.ends_with("ode") => said.push((key, n.to_string())),
                    _ => {}
                }
            }
        }
    }
    // An error's own class adds nothing to its message.
    said.retain(|(k, v)| !(*k == "type" && matches!(v.as_str(), "Error" | "error")));
    said.sort();
    for (key, value) in said {
        out.push_str(&format!(" {key}={}", quoted(&value)));
    }
    Some((out, stack))
}

/// A field whose value is a word that says what happened.
fn says_what(key: &str) -> bool {
    matches!(
        key,
        "action"
            | "code"
            | "component"
            | "errorCode"
            | "error_code"
            | "event"
            | "job"
            | "module"
            | "operation"
            | "queue"
            | "reason"
            | "stage"
            | "state"
            | "step"
            | "topic"
            | "type"
    )
}

/// When, where from and how loud: every line has them.
fn envelope(key: &str) -> bool {
    matches!(
        key,
        "@timestamp"
            | "caller"
            | "date"
            | "datetime"
            | "hostname"
            | "level"
            | "lvl"
            | "pid"
            | "request_id"
            | "requestId"
            | "severity"
            | "span_id"
            | "spanId"
            | "time"
            | "timestamp"
            | "trace_id"
            | "traceId"
            | "ts"
            | "v"
    )
}

/// A line of fields alone: all of them, in the order of their names.
fn fields(line: &Map<String, Value>, out: &mut String) {
    let mut names: Vec<&String> = line.keys().filter(|k| !envelope(k)).collect();
    names.sort();
    for key in names.into_iter().take(FIELDS) {
        let value = match &line[key] {
            Value::Null => continue,
            Value::String(s) => quoted(s),
            other => other.to_string(),
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("{key}={value}"));
    }
}

fn quoted(value: &str) -> String {
    if value.is_empty() || value.contains([' ', '"', '=']) {
        format!("\"{}\"", value.replace('"', "'"))
    } else {
        value.to_string()
    }
}
