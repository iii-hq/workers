//! Antigravity sends a tool call for each revision of the plan. Only a
//! recognized checklist takes the place of a tool card.

use std::collections::HashSet;

use serde_json::{Value, json};

#[derive(Debug, Default)]
pub(crate) struct Checklist {
    /// Calls that already supplied a plan. Their last update often has only an id and status.
    calls: Option<HashSet<String>>,
}

impl Checklist {
    pub(crate) fn new(update_steps: bool) -> Self {
        Self {
            calls: update_steps.then(HashSet::new),
        }
    }

    pub(crate) fn read(&mut self, update: Value) -> Option<Value> {
        let Some(calls) = &mut self.calls else {
            return Some(update);
        };
        let Some("tool_call" | "tool_call_update") = update["sessionUpdate"].as_str() else {
            return Some(update);
        };
        let Some(id) = update["toolCallId"].as_str() else {
            return Some(update);
        };
        let ended = matches!(update["status"].as_str(), Some("completed" | "failed"));
        // A new call may reuse an earlier turn's id.
        let known = if update["sessionUpdate"] == "tool_call" {
            calls.remove(id);
            false
        } else if ended {
            calls.remove(id)
        } else {
            calls.contains(id)
        };
        if known && update["rawInput"].is_null() {
            return None;
        }
        // A forwarded sub-agent call must never replace the parent's plan.
        if !known
            && (update["title"] != "Run update_steps"
                || !update["kind"].is_null() && update["kind"] != "other"
                || id
                    .split_once(':')
                    .is_some_and(|(prefix, _)| crate::launch::is_uuid(prefix)))
        {
            return Some(update);
        }
        let Some(entries) = entries(&update["rawInput"]) else {
            calls.remove(id);
            return Some(update);
        };
        if !ended && !known {
            calls.insert(id.to_string());
        }
        Some(json!({"sessionUpdate": "plan", "entries": entries}))
    }
}

fn entries(input: &Value) -> Option<Vec<Value>> {
    input["steps"]
        .as_array()?
        .iter()
        .map(|step| {
            let title = step["title"].as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let status = match step.get("status") {
                None => "pending",
                Some(value) => match value.as_str()? {
                    "done" => "completed",
                    status @ ("pending" | "in_progress" | "completed") => status,
                    _ => return None,
                },
            };
            Some(json!({"content": title, "status": status, "priority": "medium"}))
        })
        .collect()
}
