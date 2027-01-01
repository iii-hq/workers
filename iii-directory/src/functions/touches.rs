//! What the functions in a search result touch, as the engine knows it: one
//! `engine::fx::check` for all of them. An agent that chooses between two
//! functions sees which one only reads.

use std::collections::BTreeMap;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use super::search::SearchWorker;

/// The most calls that the engine takes in one check.
const MAX_CALLS: usize = 256;
/// The engine looks its own graph up. A search does not wait for more.
const TIMEOUT_MS: u64 = 500;
/// A hint for a choice; the contract has the whole list.
const MAX_BYTES: usize = 160;

/// Fills in `touches` where the engine knows it. An engine that does not
/// answer, or does not know the question, leaves the result as it is.
pub(crate) async fn describe(iii: &IIIClient, workers: &mut [SearchWorker]) {
    let calls: Vec<Value> = workers
        .iter()
        .flat_map(|worker| &worker.functions)
        .take(MAX_CALLS)
        .map(|function| {
            let mut call = json!({ "function_id": function.function_id });
            if let Some(namespace) = function.namespaces.first() {
                call["namespace"] = json!(namespace);
            }
            call
        })
        .collect();
    if calls.is_empty() {
        return;
    }
    let asked = iii.call(CallRequest {
        function_id: "engine::fx::check".to_string(),
        payload: json!({ "calls": calls, "touches": true }),
        action: None,
        timeout_ms: Some(TIMEOUT_MS),
    });
    if let Ok(answer) = asked.await {
        fill(&answer, workers);
    }
}

fn fill(answer: &Value, workers: &mut [SearchWorker]) {
    let decisions = answer.get("decisions").and_then(Value::as_array);
    let known: BTreeMap<&str, String> = decisions
        .into_iter()
        .flatten()
        .filter_map(|decision| {
            let id = decision.get("function_id")?.as_str()?;
            Some((id, short(decision.get("touches")?.as_array()?)?))
        })
        .collect();
    for function in workers.iter_mut().flat_map(|worker| &mut worker.functions) {
        function.touches = known.get(function.function_id.as_str()).cloned();
    }
}

/// The touches in one line, or `None` when nobody knows all of them: a list
/// with a hole would read as harmless.
fn short(touches: &[Value]) -> Option<String> {
    let text = |touch: &Value, key| touch.get(key).and_then(Value::as_str).map(str::to_owned);
    if touches
        .iter()
        .any(|t| text(t, "kind").as_deref() == Some("unknown"))
    {
        return None;
    }
    if touches.is_empty() {
        return Some("nothing outside itself".into());
    }
    let mut out = String::new();
    for (index, touch) in touches.iter().enumerate() {
        let next = text(touch, "text")?;
        if !out.is_empty() && out.len() + next.len() + 2 > MAX_BYTES {
            out.push_str(&format!("; and {} more", touches.len() - index));
            break;
        }
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(&next);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::search::FunctionCandidate;

    #[test]
    fn a_candidate_says_what_it_touches_only_when_all_of_it_is_known() {
        let candidate = |id: &str| FunctionCandidate {
            function_id: id.into(),
            description: String::new(),
            namespaces: Vec::new(),
            touches: None,
        };
        let mut workers = vec![SearchWorker {
            worker: "state".into(),
            functions: ["state::set", "state::odd", "fp::pick", "old::one"]
                .map(candidate)
                .into(),
        }];
        let long = "x".repeat(150);
        fill(
            &json!({ "decisions": [
                { "function_id": "state::set", "allowed": true, "touches": [
                    { "kind": "write", "text": "changes Entry of state" },
                    { "kind": "read", "text": long },
                    { "kind": "read", "text": "reads Entry of state" }
                ]},
                { "function_id": "state::odd", "allowed": true, "touches": [
                    { "kind": "read", "text": "reads Entry of state" },
                    { "kind": "unknown", "text": "calls a::b, and nobody says what that does" }
                ]},
                { "function_id": "fp::pick", "allowed": true, "touches": [] },
                { "function_id": "old::one", "allowed": true }
            ]}),
            &mut workers,
        );
        let said: Vec<Option<&str>> = workers[0]
            .functions
            .iter()
            .map(|f| f.touches.as_deref())
            .collect();
        assert_eq!(
            said,
            [
                Some("changes Entry of state; and 2 more"),
                None,
                Some("nothing outside itself"),
                None
            ]
        );
    }
}
