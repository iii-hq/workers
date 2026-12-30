//! The form a result has without its output, and what it keeps of it.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::readers::is_reader;
use super::{removable, returned_values};
use crate::reading::human_size;
use crate::types::{AgentMessage, ContentBlock, RawJson};

/// The key a cut result's `details` holds, and only that.
pub const OUTPUT_REMOVED: &str = "output_removed";

/// `result` without its output, or `None` when these rules keep it. Whether
/// its chat and its age let it go is [`Plan::judge`](super::Plan::judge)'s to
/// say.
///
/// `content` becomes one line that says so. `details` becomes
/// `{ "output_removed": { original_bytes, at, … } }`, with what others still
/// need of the output, each only when it was there:
///
/// - `exit_code`: 0, as any other keeps its output;
/// - `pull_requests`: the links in it, for the chat's pull requests;
/// - `accounts`: whose data it was. The call names an account only when it
///   did not use the default one, and a chat that used an account must be
///   found when that account is gone.
pub fn cut_output(result: &AgentMessage, now: i64) -> Option<AgentMessage> {
    let AgentMessage::FunctionResult {
        function_call_id,
        function_id,
        content,
        details,
        is_error,
        timestamp,
    } = result
    else {
        return None;
    };
    if !is_reader(function_id) {
        return None;
    }
    let original_bytes = removable(content, details, *is_error)?;
    let returned = returned_values(content, details)?;

    let mut removed = json!({ "original_bytes": original_bytes, "at": now });
    let exit_code = |value: &Value| value.get("exit_code").and_then(Value::as_i64);
    if returned.iter().find_map(exit_code) == Some(0) {
        removed["exit_code"] = json!(0);
    }
    let pull_requests = pull_requests(content, details);
    if !pull_requests.is_empty() {
        removed["pull_requests"] = json!(pull_requests);
    }
    let accounts = accounts(&returned);
    if !accounts.is_empty() {
        removed["accounts"] = json!(accounts);
    }

    let size = human_size(original_bytes);
    Some(AgentMessage::FunctionResult {
        function_call_id: function_call_id.clone(),
        function_id: function_id.clone(),
        content: vec![ContentBlock::Text {
            text: format!("[Output of {function_id} removed to save disk space: was {size}]"),
        }],
        details: RawJson::from_value(&json!({ (OUTPUT_REMOVED): removed })).ok()?,
        is_error: *is_error,
        timestamp: *timestamp,
    })
}

/// The fields that name the account a result came from.
const ACCOUNT_FIELDS: [&str; 5] = [
    "account",
    "accountEmail",
    "accountId",
    "account_email",
    "account_id",
];
/// A result that names more accounts is a list of them: it stays whole rather
/// than lose one.
pub(super) const MAX_ACCOUNTS: usize = 20;

/// The accounts named in `values`, at any depth.
pub(super) fn accounts(values: &[Value]) -> BTreeSet<String> {
    fn collect(value: &Value, found: &mut BTreeSet<String>) {
        match value {
            Value::Array(items) => items.iter().for_each(|item| collect(item, found)),
            Value::Object(map) => {
                for (key, value) in map {
                    if ACCOUNT_FIELDS.contains(&key.as_str()) {
                        let names = match value {
                            Value::Object(account) => [account.get("id"), account.get("email")],
                            other => [Some(other), None],
                        };
                        found.extend(names.into_iter().flatten().filter_map(name));
                    }
                    collect(value, found);
                }
            }
            _ => {}
        }
    }
    fn name(value: &Value) -> Option<String> {
        match value {
            Value::String(name) if !name.is_empty() => Some(name.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        }
    }
    let mut found = BTreeSet::new();
    for value in values {
        collect(value, &mut found);
    }
    found
}

const GITHUB: &str = "https://github.com/";

/// The links to pull requests in a result, cut after the number.
fn pull_requests(content: &[ContentBlock], details: &RawJson) -> BTreeSet<String> {
    let texts = content.iter().filter_map(|block| match block {
        ContentBlock::Text { text } => Some(text.as_str()),
        _ => None,
    });
    texts
        .chain([details.as_str()])
        .flat_map(|text| {
            text.match_indices(GITHUB)
                .filter_map(move |(at, _)| pull_request(&text[at + GITHUB.len()..]))
        })
        .collect()
}

/// The pull request `path` (what follows [`GITHUB`]) starts with.
fn pull_request(path: &str) -> Option<String> {
    let mut parts = path.splitn(4, '/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    let is_name = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    if !is_name(owner) || !is_name(repo) || parts.next()? != "pull" {
        return None;
    }
    let number: String = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!number.is_empty()).then(|| format!("{GITHUB}{owner}/{repo}/pull/{number}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 8_640_000_000;

    fn words() -> String {
        "word ".repeat(1_000)
    }

    fn output(function_id: &str, details: Value) -> Value {
        json!({ "role": "function_result", "function_call_id": "c", "function_id": function_id,
            "content": [{ "type": "text", "text": words() }], "details": details,
            "is_error": false, "timestamp": 0 })
    }

    fn plain() -> Value {
        output("shell::exec", json!({ "exit_code": 0, "timed_out": false }))
    }

    /// `message` cut at [`NOW`], as JSON.
    fn cut_form(message: Value) -> Option<Value> {
        let result: AgentMessage = serde_json::from_value(message).expect("a result");
        let cut = cut_output(&result, NOW)?;
        Some(serde_json::to_value(cut).expect("serializes"))
    }

    #[test]
    fn a_cut_result_keeps_its_place_and_says_what_was_removed() {
        let cut = cut_form(plain()).expect("cut");
        let bytes = &cut["details"]["output_removed"]["original_bytes"];
        assert!(bytes.as_u64().is_some_and(|bytes| bytes > 5_000), "{bytes}");
        assert_eq!(
            cut,
            json!({ "role": "function_result", "function_call_id": "c",
                "function_id": "shell::exec", "is_error": false, "timestamp": 0,
                "content": [{ "type": "text",
                    "text": "[Output of shell::exec removed to save disk space: was 4.9 KB]" }],
                "details": { "output_removed": {
                    "original_bytes": bytes, "at": NOW, "exit_code": 0 } } })
        );
    }

    #[test]
    fn a_result_is_cut_once_and_only_when_its_output_may_go() {
        let mut failed = plain();
        failed["is_error"] = json!(true);
        assert_eq!(cut_form(failed), None);
        assert_eq!(cut_form(output("harness::ask", Value::Null)), None);

        // Large enough to be cut again, were it not for its details.
        let mut cut = cut_form(plain()).expect("cut");
        cut["content"][0]["text"] = json!(words());
        assert_eq!(cut_form(cut), None);
    }

    /// What the cut form of a result with `details` keeps besides its size.
    fn kept(function_id: &str, details: Value) -> Value {
        let mut cut = cut_form(output(function_id, details)).expect("cut");
        let mut removed = cut["details"]["output_removed"].take();
        let fields = removed.as_object_mut().expect("an object");
        fields.remove("original_bytes");
        fields.remove("at");
        removed
    }

    #[test]
    fn a_cut_result_keeps_its_pull_requests() {
        let mut message = output(
            "shell::exec",
            json!([{ "url": "https://github.com/o/r.x/pull/7/files" }]),
        );
        let text = format!(
            "see https://github.com/o/r/pull/12, https://github.com/o/r/pull/12#x, \
             https://github.com/o/r/pull/new, https://github.com/o/r/issues/3 {}",
            words()
        );
        message["content"][0]["text"] = json!(text);
        assert_eq!(
            cut_form(message).expect("cut")["details"]["output_removed"]["pull_requests"],
            json!([
                "https://github.com/o/r.x/pull/7",
                "https://github.com/o/r/pull/12"
            ])
        );
    }

    /// Prevents: a chat that read from an account's default no longer being
    /// found by that account.
    #[test]
    fn a_cut_result_keeps_the_accounts_it_came_from() {
        let details = json!({ "account": { "id": "a1", "email": "me@example.com" },
            "rows": [{ "account_id": 7 }, { "account": "" }, { "account": "a1" }] });
        assert_eq!(
            kept("browser::dynamic-fetch", details),
            json!({ "accounts": ["7", "a1", "me@example.com"] })
        );

        // Some agents leave the return only in the text.
        let mut message = output("claude-code::Bash", Value::Null);
        let returned = json!({ "account": "work", "rows": words() });
        message["content"][0]["text"] = json!(returned.to_string());
        assert_eq!(
            cut_form(message).expect("cut")["details"]["output_removed"]["accounts"],
            json!(["work"])
        );
    }

    #[test]
    fn a_result_that_names_many_accounts_stays() {
        let rows =
            |count: usize| -> Value { (0..count).map(|id| json!({ "account_id": id })).collect() };
        let list = |count: usize| cut_form(output("coder::read-file", rows(count)));
        assert!(list(MAX_ACCOUNTS).is_some());
        assert_eq!(list(MAX_ACCOUNTS + 1), None);
    }
}
