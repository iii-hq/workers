//! The filter an agent may open Traces with, for its own conversation.
//!
//! Named fields only, checked here. A page acts on what it is handed, so
//! nothing free-form goes from an agent to a page: this one is values for the
//! filter fields a person sees and can change. The console shows that the
//! agent set them for as long as any of them counts
//! (`web/src/pages/TracesV2/`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MAX_TEXT: usize = 200;
const MAX_MINUTES: u32 = 7 * 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TraceStatus {
    Ok,
    Error,
    Unset,
}

/// What Traces shows. Every field is optional; texts are matched as text, at
/// most 200 characters.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TracesFilter {
    /// The page's search field: text in the name of any operation in a trace,
    /// not in what was passed to it. Not together with `operation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// `error`: traces in which anything failed, also when the rest went well;
    /// `ok`: only those in which nothing did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TraceStatus>,
    /// An operation anywhere in a trace, usually a function id; `database::`
    /// finds every trace that calls one of that worker's functions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    /// Only the last so many minutes, up to 7 days (10080).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_minutes: Option<u32>,
    /// Open this one trace: 32 hex digits. For when the person asks for one
    /// certain message, or the one in which something happened: look its id up
    /// first, with `engine::traces::list`. A filter that leaves another trace
    /// beside it doesn't show them that one. To show several, leave it out and
    /// filter for what they have in common.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_id: Option<String>,
}

impl TracesFilter {
    /// The filter as it is stored, or what is wrong with it.
    pub fn checked(self) -> Result<Self, String> {
        let filter = Self {
            search: text("search", self.search)?,
            operation: text("operation", self.operation)?,
            status: self.status,
            last_minutes: self.last_minutes,
            trace_id: self.trace_id.map(|id| id.trim().to_ascii_lowercase()),
        };
        if let Some(minutes) = filter.last_minutes
            && !(1..=MAX_MINUTES).contains(&minutes)
        {
            return Err(format!(
                "`traces.last_minutes` is 1 to {MAX_MINUTES} (7 days)"
            ));
        }
        if let Some(id) = &filter.trace_id
            && !(id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        {
            return Err("`traces.trace_id` is a trace's id, 32 hex digits".to_string());
        }
        // The page searches for one text at a time, and takes the operation.
        if filter.search.is_some() && filter.operation.is_some() {
            return Err("`traces` takes `search` or `operation`, not both".to_string());
        }
        // The page reads a `*` in it as "anything".
        if filter
            .operation
            .as_deref()
            .is_some_and(|name| name.contains('*'))
        {
            return Err(
                "`traces.operation` is matched as text anywhere in the name; leave out the `*`"
                    .to_string(),
            );
        }
        if filter == Self::default() {
            return Err("`traces` names no filter; leave it out to open Traces as it is".into());
        }
        Ok(filter)
    }
}

/// `value` trimmed, `None` when nothing is left.
fn text(name: &str, value: Option<String>) -> Result<Option<String>, String> {
    let Some(value) = value.map(|value| value.trim().to_string()) else {
        return Ok(None);
    };
    if value.is_empty() {
        return Ok(None);
    }
    if value.chars().count() > MAX_TEXT {
        return Err(format!("`traces.{name}` is at most {MAX_TEXT} characters"));
    }
    if value.chars().any(is_unseen) || has_piled_marks(&value) {
        return Err(format!(
            "`traces.{name}` has characters that can't be seen or that cover others; send the \
             plain text"
        ));
    }
    Ok(Some(value))
}

/// Characters a person can't see in a field, or that change how the ones
/// around them are shown: the field would say something else than it filters by.
fn is_unseen(c: char) -> bool {
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c,
            '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}'
            | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{2800}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// Marks piled on one letter, which paint over what stands around it: at least
/// every one of Unicode's script "Inherited", which the page counts
/// (`web/src/lib/traces-ask.ts`), or it would drop a filter accepted here.
fn has_piled_marks(text: &str) -> bool {
    let mut piled = 0;
    text.chars().any(|c| {
        let is_mark = matches!(c,
            '\u{0300}'..='\u{036f}' | '\u{0483}'..='\u{0489}' | '\u{064b}'..='\u{0655}' | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}'
            | '\u{0670}' | '\u{0951}'..='\u{0954}' | '\u{1cd0}'..='\u{1cf9}'
            | '\u{302a}'..='\u{302d}' | '\u{3099}'..='\u{309a}'
            | '\u{101fd}' | '\u{102e0}' | '\u{1133b}' | '\u{1cf00}'..='\u{1cf46}'
            | '\u{1d167}'..='\u{1d169}' | '\u{1d17b}'..='\u{1d18b}'
            | '\u{1d1aa}'..='\u{1d1ad}');
        piled = if is_mark { piled + 1 } else { 0 };
        piled > 3
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn checked(value: serde_json::Value) -> Result<serde_json::Value, String> {
        serde_json::from_value::<TracesFilter>(value)
            .map_err(|error| error.to_string())?
            .checked()
            .map(|filter| json!(filter))
    }

    #[test]
    fn keeps_what_it_is_asked_for() {
        let id = "0123456789ABCDEF0123456789abcdef";
        assert_eq!(
            checked(
                json!({ "search": " login ", "status": "error", "operation": "",
                "last_minutes": 60, "trace_id": id })
            ),
            Ok(
                json!({ "search": "login", "status": "error", "last_minutes": 60,
                "trace_id": id.to_lowercase() })
            )
        );
        // A language written the other way is text like any other.
        assert!(checked(json!({ "search": "\u{05e9}\u{05dc}\u{05d5}\u{05dd}" })).is_ok());
        assert!(checked(json!({ "operation": "a".repeat(200) })).is_ok());
    }

    #[test]
    fn refuses_what_a_person_could_not_check() {
        for value in [
            json!({}),
            json!({ "search": "  " }),
            json!({ "search": "a".repeat(201) }),
            json!({ "search": "a\nb" }),
            json!({ "operation": "pay\u{200b}ments" }),
            json!({ "operation": "\u{202e}ko" }),
            json!({ "search": "x\u{e0041}" }),
            json!({ "operation": "shop\u{2800}" }),
            json!({ "search": "a\u{a0}b" }),
            json!({ "search": format!("a{}", "\u{0336}".repeat(4)) }),
            json!({ "search": format!("a{}", "\u{3099}".repeat(4)) }),
            json!({ "status": "fine" }),
            json!({ "search": "login", "operation": "shop::checkout" }),
            json!({ "operation": "shop::*" }),
            json!({ "operation": "*" }),
            // The engine compares it with the first worker of a trace only: in a
            // chat that is always the harness.
            json!({ "worker": "shop" }),
            json!({ "last_minutes": 0 }),
            json!({ "last_minutes": 10081 }),
            json!({ "trace_id": "0123" }),
            json!({ "trace_id": "g".repeat(32) }),
            json!({ "context": { "command": "ls" } }),
        ] {
            assert!(checked(value.clone()).is_err(), "{value}");
        }
    }
}
