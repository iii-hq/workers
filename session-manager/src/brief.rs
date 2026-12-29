//! What the closed row of a long tool result needs of it.
//!
//! A reader that shows a result as one line (its exit code, "42 results", an
//! error's words) does not need 200 kB of output for it. A [`ResultBrief`]
//! has the shape of the result, with long texts cut to their first and last
//! line and long lists to their first items, so what reads the line out of a
//! result reads it out of its brief too. Whoever opens the row reads the
//! whole result through `session::messages-range`.
//!
//! Made when a result is read; nothing stored changes. A failed result has no
//! brief: its reader wants to see why.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::types::AgentMessage;

/// Results up to this size (JSON bytes of `content` and `details`) are sent
/// whole. Half of the tool results of coding agents are.
const WHOLE_UP_TO: usize = 2_048;
/// A text longer than this keeps so much of its first and of its last line.
const LINE_CHARS: usize = 160;
/// So many items of a list are kept, and after them so many that failed.
const ITEMS: usize = 20;
/// Deeper than this nothing is read for a line.
const MAX_DEPTH: usize = 8;

/// A result with its long parts cut. Never a result that was this small.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResultBrief {
    /// JSON bytes of the whole `content` and `details`.
    pub bytes: usize,
    /// The result's `content`: a text over 320 characters is its first line,
    /// `…` and its last line; an image has no `data`.
    pub content: Vec<Value>,
    /// The result's `details`, texts cut in the same way. A list keeps its
    /// length: past the first 20 items only failed ones are kept, the others
    /// are null.
    pub details: Value,
}

/// The brief of `message`, when it is a tool result that did not fail, is
/// long, and gets much shorter that way.
pub(crate) fn of(message: &AgentMessage) -> Option<ResultBrief> {
    let AgentMessage::FunctionResult {
        content,
        details,
        is_error: false,
        ..
    } = message
    else {
        return None;
    };
    let details = details.to_value().ok()?;
    let content = content
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let bytes = size(&content, &details);
    // Also when a part of it does, as in `{ job: { exit_code: 1 } }`.
    let parts = details.as_object();
    // Cutting a long status can turn it into a short label the row would show.
    let status = details.get("status").and_then(Value::as_str);
    if bytes <= WHOLE_UP_TO
        || failed(&details)
        || parts.is_some_and(|parts| parts.values().any(failed))
        || status.is_some_and(|text| text.chars().nth(2 * LINE_CHARS).is_some())
        || has_picture(&details, 0)
    {
        return None;
    }
    let content: Vec<Value> = content.iter().map(|block| cut(block, 0)).collect();
    let details = cut(&details, 0);
    (size(&content, &details) * 2 <= bytes).then_some(ResultBrief {
        bytes,
        content,
        details,
    })
}

fn size(content: &[Value], details: &Value) -> usize {
    content
        .iter()
        .chain([details])
        .map(|value| value.to_string().len())
        .sum()
}

/// Whether `value` says of itself that it failed, in one of the ways tools do.
fn failed(value: &Value) -> bool {
    let is = |key: &str, says: bool| value.get(key).and_then(Value::as_bool) == Some(says);
    let error = value.get("error").is_some_and(|error| match error {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        _ => true,
    });
    // Killed, or not over: there is no exit code.
    let code = value.get("exit_code").or_else(|| value.get("exitCode"));
    let status = value.get("status").and_then(Value::as_str);
    error
        || is("is_error", true)
        || is("success", false)
        || is("ok", false)
        || is("timed_out", true)
        || code.is_some_and(|code| code.as_i64() != Some(0))
        || matches!(status, Some("failed" | "error" | "timeout" | "denied"))
}

/// A batch can carry pictures inside its results, even past the list cut.
/// Unlike content blocks, these have no separate attachment to fetch.
fn has_picture(value: &Value, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match value {
        Value::String(text) => text.starts_with("data:image/"),
        Value::Array(items) => items.iter().any(|item| has_picture(item, depth + 1)),
        Value::Object(fields) => {
            (fields.get("type").and_then(Value::as_str) == Some("image")
                && fields.get("data").is_some_and(Value::is_string))
                || fields.values().any(|field| has_picture(field, depth + 1))
        }
        _ => false,
    }
}

fn cut(value: &Value, depth: usize) -> Value {
    match value {
        Value::String(text) => Value::String(cut_text(text)),
        Value::Array(_) | Value::Object(_) if depth == MAX_DEPTH => Value::Null,
        Value::Array(items) => {
            let mut more = ITEMS;
            let kept = items.iter().enumerate().map(|(i, item)| {
                let keep = i < ITEMS || (more > 0 && failed(item));
                if i >= ITEMS && keep {
                    more -= 1;
                }
                if keep {
                    cut(item, depth + 1)
                } else {
                    Value::Null
                }
            });
            Value::Array(kept.collect())
        }
        Value::Object(fields) => {
            let image = fields.get("type").and_then(Value::as_str) == Some("image");
            let kept = fields.iter().map(|(key, field)| {
                let field = if image && key == "data" {
                    Value::String(String::new())
                } else {
                    cut(field, depth + 1)
                };
                (key.clone(), field)
            });
            Value::Object(kept.collect::<Map<_, _>>())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
    }
}

fn cut_text(text: &str) -> String {
    if text.chars().nth(2 * LINE_CHARS).is_none() {
        return text.to_string();
    }
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first: String = lines
        .next()
        .unwrap_or_default()
        .chars()
        .take(LINE_CHARS)
        .collect();
    match lines.next_back() {
        Some(last) => {
            let last: String = last.chars().take(LINE_CHARS).collect();
            format!("{first}\n…\n{last}")
        }
        None => format!("{first}…"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result(content: Value, details: Value) -> Value {
        json!({ "role": "function_result", "function_call_id": "c", "function_id": "shell::exec",
            "content": content, "details": details, "is_error": false, "timestamp": 1 })
    }

    fn brief(message: Value) -> Option<ResultBrief> {
        of(&serde_json::from_value(message).unwrap())
    }

    fn text(text: &str) -> Value {
        json!([{ "type": "text", "text": text }])
    }

    #[test]
    fn a_long_output_keeps_its_numbers_and_its_first_and_last_line() {
        let output = format!(
            "Compiling\n{}\n\nFinished in 3 s\n",
            "a line\n".repeat(2_000)
        );
        let whole = result(
            text(&output),
            json!({ "exit_code": 0, "stdout": output, "timed_out": false }),
        );
        let brief = brief(whole).expect("a brief");
        assert_eq!(
            brief.content,
            [json!({ "type": "text", "text": "Compiling\n…\nFinished in 3 s" })]
        );
        assert_eq!(
            brief.details,
            json!({ "exit_code": 0, "stdout": "Compiling\n…\nFinished in 3 s", "timed_out": false })
        );
        assert!(brief.bytes > 2 * output.len());
    }

    #[test]
    fn a_short_and_a_failed_result_have_none() {
        let long = "x".repeat(5_000);
        assert_eq!(brief(result(text("ok"), json!({ "exit_code": 0 }))), None);
        assert_eq!(brief(result(text(&long), json!({ "exit_code": 1 }))), None);
        for details in [
            json!({ "error": { "message": "no" } }),
            json!({ "success": false }),
            json!({ "status": "failed" }),
            json!({ "exit_code": null, "timed_out": true }),
            json!({ "job": { "exitCode": 2 } }),
        ] {
            assert_eq!(brief(result(text(&long), details)), None);
        }
        let mut error = result(text(&long), Value::Null);
        error["is_error"] = json!(true);
        assert_eq!(brief(error), None);
        assert!(brief(result(text(&long), Value::Null)).is_some());
    }

    #[test]
    fn a_list_keeps_its_length_and_what_failed_in_it() {
        let item = |n: usize| json!({ "path": format!("src/a_rather_long_name_{n}.rs"), "success": n != 90, "text": "y".repeat(200) });
        let brief = brief(result(
            json!([]),
            json!({ "results": (0..100).map(item).collect::<Vec<_>>() }),
        ))
        .expect("a brief");
        let results = brief.details["results"].as_array().unwrap();
        assert_eq!(results.len(), 100);
        assert_eq!(results[19], item(19));
        assert_eq!(results[20], Value::Null);
        assert_eq!(results[90], item(90));
    }

    /// Thousands of short items: the nulls alone would weigh as much.
    #[test]
    fn what_does_not_get_shorter_stays_whole() {
        let numbers: Vec<usize> = (0..5_000).collect();
        assert_eq!(brief(result(json!([]), json!({ "rows": numbers }))), None);
    }

    #[test]
    fn an_image_has_no_bytes_and_a_text_without_lines_only_its_start() {
        let brief = brief(result(
            json!([{ "type": "image", "data": "A".repeat(9_000), "mime": "image/png" }]),
            json!({ "copy": "👋".repeat(1_000) }),
        ))
        .expect("a brief");
        assert_eq!(brief.content[0]["type"], "image");
        assert_eq!(brief.content[0]["data"], "");
        assert_eq!(brief.details["copy"], format!("{}…", "👋".repeat(160)));
    }

    /// Worker pages test their rows with the same cut in JavaScript
    /// (`packages/console-ui/result-brief.mjs`), checked against this file.
    #[test]
    fn the_briefs_are_those_the_pages_are_tested_with() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../tests/golden/result-briefs.json")).unwrap();
        for case in cases {
            let made = brief(result(case["content"].clone(), case["details"].clone()));
            assert_eq!(json!(made), case["brief"], "{}", case["name"]);
        }
    }
}
