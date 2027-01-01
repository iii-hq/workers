//! What went wrong in a turn, by what Claude Code's result says. Many failures
//! come as `subtype: "success"`.

use serde_json::Value;

/// What a person can do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The plan's limit: wait for it, or go on elsewhere.
    Limit,
    /// Sign in again.
    SignIn,
    /// The conversation no longer fits: compact it or start a new one.
    ContextFull,
    /// The provider has too much to do: try again soon.
    Busy,
    /// Claude Code ended in the middle.
    Gone,
    /// Anything else, in its own words.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: Kind,
    /// Claude Code's own words.
    pub words: String,
}

impl Failure {
    pub fn gone() -> Self {
        Self {
            kind: Kind::Gone,
            words: "Claude Code ended in the middle of its answer.".into(),
        }
    }
}

/// The failure a `result` reports, if it does. `error` is what the turn's last
/// reply said was wrong, `at_limit` whether the provider last said that the
/// plan's limit is reached.
pub fn failure(result: &Value, error: Option<&str>, at_limit: bool) -> Option<Failure> {
    let status = result["api_error_status"].as_u64();
    let subtype = result["subtype"].as_str().unwrap_or_default();
    let failed = result["is_error"] == true || subtype != "success" || status.is_some();
    if !failed {
        return None;
    }
    let reason = result["terminal_reason"].as_str().unwrap_or_default();
    let kind = match (reason, status, error.unwrap_or_default()) {
        ("prompt_too_long", ..) => Kind::ContextFull,
        ("five_hour_line_reached", ..) => Kind::Limit,
        ("blocking_limit", ..) if !at_limit => Kind::ContextFull,
        ("blocking_limit", ..) | (_, Some(429), _) | (_, _, "rate_limit") if at_limit => {
            Kind::Limit
        }
        // Another 403 has a reason that signing in does not change.
        (_, Some(401), _) | (_, _, "authentication_failed") => Kind::SignIn,
        (_, Some(429 | 503 | 529), _) | (_, _, "rate_limit" | "overloaded") => Kind::Busy,
        _ => Kind::Other,
    };
    Some(Failure {
        kind,
        words: words(result, reason, subtype),
    })
}

fn words(result: &Value, reason: &str, subtype: &str) -> String {
    let said = result["result"].as_str().map(str::trim).unwrap_or_default();
    if !said.is_empty() {
        return said.into();
    }
    // A stack trace follows the first line, and notes for Anthropic's own
    // people come in between.
    let errors = result["errors"].as_array().into_iter().flatten();
    let first = errors
        .filter_map(|error| error.as_str()?.lines().next())
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("[ede_diagnostic]"));
    match first {
        Some(line) => line.into(),
        None => {
            let why = [reason, subtype].into_iter().find(|why| !why.is_empty());
            let why = why.unwrap_or("unknown").replace('_', " ");
            format!("Claude Code stopped with an error: {why}.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kind(result: Value, error: Option<&str>, at_limit: bool) -> Option<Kind> {
        failure(&result, error, at_limit).map(|failure| failure.kind)
    }

    // Prevents: a failed answer that counts as a good one, as its subtype says
    // `success`.
    #[test]
    fn a_failure_is_told_apart_from_its_success() {
        let result = |status: Value, reason: &str| {
            json!({ "subtype": "success", "is_error": true, "api_error_status": status,
                "terminal_reason": reason, "result": "words" })
        };
        let api = |status: u64| result(json!(status), "api_error");
        assert_eq!(kind(api(429), None, false), Some(Kind::Busy));
        assert_eq!(kind(api(429), None, true), Some(Kind::Limit));
        assert_eq!(kind(api(529), None, true), Some(Kind::Busy));
        assert_eq!(kind(api(401), None, false), Some(Kind::SignIn));
        assert_eq!(kind(api(403), None, false), Some(Kind::Other));
        let no_status = result(Value::Null, "completed");
        let signed_out = Some("authentication_failed");
        assert_eq!(kind(no_status, signed_out, false), Some(Kind::SignIn));
        let long = result(Value::Null, "prompt_too_long");
        assert_eq!(kind(long, None, true), Some(Kind::ContextFull));
        let blocked = || result(Value::Null, "blocking_limit");
        assert_eq!(kind(blocked(), None, false), Some(Kind::ContextFull));
        assert_eq!(kind(blocked(), None, true), Some(Kind::Limit));
        let fine = json!({ "subtype": "success", "is_error": false, "result": "ok" });
        assert_eq!(kind(fine, None, true), None);
    }

    // Prevents: a path of the person's computer, from a stack trace, in the chat.
    #[test]
    fn the_words_are_claudes_first_line() {
        let result = json!({ "subtype": "error_during_execution", "is_error": true, "errors": [
            "[ede_diagnostic] result_type=user", "Error: aborted.\n    at x (/home/ada/cli.js:1)" ] });
        assert_eq!(
            failure(&result, None, false).unwrap().words,
            "Error: aborted."
        );
        let mute = json!({ "subtype": "error_max_turns", "is_error": true });
        let words = failure(&mute, None, false).unwrap().words;
        assert_eq!(words, "Claude Code stopped with an error: error max turns.");
    }
}
