//! What a picture of an app is given of the call it shows.
//!
//! An app is the page an MCP server sends along with a tool, and its picture is
//! drawn ([`draw`]) from a call that has ended. The app is handed only what the chat
//! shows of that call: [`handover`] reads the stored entries, never the turn's
//! memory, and the note the hooks left on the call
//! ([`ChangedByHook`](crate::hooks::changed::ChangedByHook)) says how much of
//! them it gets.
//!
//! | the hooks changed | input | result |
//! |---|---|---|
//! | nothing | as stored | all its fields |
//! | the result | as stored | its text |
//! | the input, or it can't be told | none | its text |

pub mod draw;
pub mod servers;

use serde_json::{Map, Value, json};

use crate::clients::session::LoadedEntry;
use crate::hooks::changed::ChangedByHook;
use crate::policy::PlannedCall;
use crate::types::content::ContentBlock;
use crate::types::message::{AgentMessage, FunctionResultMessage};
use crate::types::turn::ExposeMode;

/// Everything the app in a picture is handed.
#[derive(Debug, Clone, PartialEq)]
pub struct Handover {
    /// The call's arguments. `None`: the app is told only that there are none.
    pub input: Option<Value>,
    /// The result in MCP's words: `content`, `isError`, `structuredContent`,
    /// `_meta`.
    pub result: Value,
    /// Something was left out. For the line beside the picture, not for the app.
    pub reduced: bool,
}

/// The call a result was stored for: what it called, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct CallOf {
    pub function_id: String,
    pub namespace: String,
}

/// The result stored in `entry_id`, with where it is in `entries`.
fn stored<'a>(
    entries: &'a [LoadedEntry],
    entry_id: &str,
) -> Option<(usize, &'a FunctionResultMessage)> {
    let at = entries
        .iter()
        .position(|entry| entry.entry_id == entry_id)?;
    match &entries[at].message {
        Some(AgentMessage::FunctionResult(result)) => Some((at, result)),
        _ => None,
    }
}

/// What the call behind the result in `entry_id` called. The function is the
/// one the harness stored with the result, never what the reply says.
pub fn stored_call(entries: &[LoadedEntry], entry_id: &str) -> Option<CallOf> {
    let (at, result) = stored(entries, entry_id)?;
    let named = planned(&entries[..at], &result.function_call_id).and_then(|call| call.namespace);
    Some(CallOf {
        namespace: crate::clients::engine::resolve_namespace(&result.function_id, named.as_deref()),
        function_id: result.function_id.clone(),
    })
}

/// What the app in the picture of the call is handed, from the session's stored
/// `entries`. `None` when `entry_id` holds no result.
pub fn handover(entries: &[LoadedEntry], entry_id: &str) -> Option<Handover> {
    let (at, result) = stored(entries, entry_id)?;
    let changed = ChangedByHook::read_from(entries[at].origin.as_ref());
    Some(Handover {
        input: (!changed.input)
            .then(|| planned(&entries[..at], &result.function_call_id))
            .flatten()
            .map(|call| call.arguments),
        result: if changed.any() {
            shown_text(result)
        } else {
            whole(result)
        },
        reduced: changed.any(),
    })
}

/// The call as the model made it, from the last reply before its result: call
/// ids are unique only within their turn.
fn planned(before: &[LoadedEntry], call_id: &str) -> Option<PlannedCall> {
    before.iter().rev().find_map(|entry| match &entry.message {
        // An `agent_call` is unwrapped by its name, whatever the turn exposed.
        Some(AgentMessage::Assistant(reply)) => {
            crate::policy::plan_calls(reply, ExposeMode::Native)
                .into_iter()
                .find(|planned| planned.id == call_id)
        }
        _ => None,
    })
}

fn whole(result: &FunctionResultMessage) -> Value {
    let content = result.content.iter().filter_map(|block| match block {
        ContentBlock::Text { text } => Some(json!({ "type": "text", "text": text })),
        ContentBlock::Image { mime, data, .. } if !data.is_empty() => {
            Some(json!({ "type": "image", "mimeType": mime, "data": data }))
        }
        _ => None,
    });
    let mut told = told(result, content.collect());
    for name in ["structuredContent", "_meta"] {
        if let Some(value) = result.details.get(name) {
            told.insert(name.into(), value.clone());
        }
    }
    Value::Object(told)
}

fn shown_text(result: &FunctionResultMessage) -> Value {
    let content = result.content.iter().filter_map(|block| match block {
        ContentBlock::Text { text } => Some(json!({ "type": "text", "text": text })),
        _ => None,
    });
    Value::Object(told(result, content.collect()))
}

fn told(result: &FunctionResultMessage, content: Vec<Value>) -> Map<String, Value> {
    let mut told = Map::new();
    told.insert("content".into(), Value::Array(content));
    told.insert("isError".into(), json!(result.is_error));
    told
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn entry() -> String {
        crate::ids::function_result_entry_id("t1", "c1")
    }

    fn reply(id: &str, arguments: Value) -> Value {
        json!({ "entry_id": id, "message": {
            "role": "assistant", "stop_reason": "function_call",
            "model": "fake", "provider": "fake", "timestamp": 1,
            "content": [{ "type": "function_call", "id": "c1",
                "function_id": "agent_call", "arguments": arguments }] } })
    }

    fn wrapped(payload: Value) -> Value {
        json!({ "function": "garden::beds", "description": "Show the beds",
            "payload": payload })
    }

    /// The result of `c1` in turn `t1`, "tulip" in each of its fields.
    fn result(origin: Value) -> Value {
        let content = json!([
            { "type": "text", "text": "tulip" },
            { "type": "image", "mime": "image/png", "data": "tulip" },
        ]);
        json!({ "entry_id": crate::ids::function_result_entry_id("t1", "c1"),
            "origin": origin,
            "message": { "role": "function_result", "function_call_id": "c1",
                "function_id": "garden::beds", "is_error": false, "timestamp": 2,
                "content": content,
                "details": { "content": content, "structuredContent": { "bed": "tulip" },
                    "_meta": { "ui": "tulip" } } } })
    }

    fn entries(rows: Vec<Value>) -> Vec<LoadedEntry> {
        serde_json::from_value(Value::Array(rows)).unwrap()
    }

    fn handed(origin: Value) -> Handover {
        let rows = vec![
            reply("e_reply", wrapped(json!({ "bed": 3 }))),
            result(origin),
        ];
        handover(&entries(rows), &entry()).unwrap()
    }

    fn noted(input: bool, result: bool) -> Value {
        json!({ "turn_id": "t1", "changed_by_hook": { "input": input, "result": result } })
    }

    /// What the app is told, as the browser worker is asked.
    fn given(handed: &Handover) -> Value {
        let mut given = json!({ "result": handed.result });
        if let Some(input) = &handed.input {
            given["input"] = input.clone();
        }
        given
    }

    #[test]
    fn an_unchanged_call_is_handed_over_whole() {
        let handed = handed(noted(false, false));
        assert!(!handed.reduced);
        assert_eq!(handed.input, Some(json!({ "bed": 3 })));
        assert_eq!(
            handed.result,
            json!({
                "content": [
                    { "type": "text", "text": "tulip" },
                    { "type": "image", "mimeType": "image/png", "data": "tulip" },
                ],
                "isError": false,
                "structuredContent": { "bed": "tulip" },
                "_meta": { "ui": "tulip" },
            })
        );
    }

    #[test]
    fn a_changed_result_keeps_the_input_and_the_text() {
        let handed = handed(noted(false, true));
        assert!(handed.reduced);
        assert_eq!(
            given(&handed),
            json!({ "input": { "bed": 3 }, "result": {
                "content": [{ "type": "text", "text": "tulip" }], "isError": false } })
        );
    }

    /// No note, half a note and a note of another shape all read as changed.
    #[test]
    fn a_changed_or_unknown_input_leaves_the_text_alone() {
        for origin in [
            noted(true, false),
            noted(true, true),
            json!({ "turn_id": "t1" }),
            Value::Null,
            json!({ "changed_by_hook": { "input": false } }),
            json!({ "changed_by_hook": { "result": false } }),
            json!({ "changed_by_hook": false }),
        ] {
            let handed = handed(origin.clone());
            assert!(handed.reduced, "{origin}");
            assert_eq!(
                given(&handed),
                json!({ "result": {
                    "content": [{ "type": "text", "text": "tulip" }], "isError": false } }),
                "{origin}"
            );
        }
    }

    /// Another turn may have used the same call id.
    #[test]
    fn the_input_is_the_one_of_the_reply_that_made_the_call() {
        let rows = vec![
            reply("e_older", wrapped(json!({ "bed": 1 }))),
            reply("e_reply", wrapped(json!({ "bed": 3 }))),
            result(noted(false, false)),
            reply("e_later", wrapped(json!({ "bed": 9 }))),
        ];
        let handed = handover(&entries(rows), &entry()).unwrap();
        assert_eq!(handed.input, Some(json!({ "bed": 3 })));
    }

    #[test]
    fn an_entry_that_holds_no_result_has_no_handover() {
        let rows = vec![
            reply("e_reply", wrapped(json!({ "bed": 3 }))),
            result(noted(false, false)),
        ];
        let entries = entries(rows);
        for id in ["e_reply", "e_none"] {
            assert_eq!(handover(&entries, id), None);
            assert_eq!(stored_call(&entries, id), None);
        }
        let call = stored_call(&entries, &entry()).unwrap();
        assert_eq!(call.function_id, "garden::beds");
    }

    /// The reply names another machine, and the function of another one.
    #[test]
    fn the_call_is_the_stored_one_on_the_machine_it_ran_on() {
        let mut elsewhere = wrapped(json!({ "bed": 3 }));
        elsewhere["namespace"] = json!("shed");
        elsewhere["function"] = json!("garden::other");
        let rows = vec![reply("e_reply", elsewhere), result(noted(false, false))];
        let call = stored_call(&entries(rows), &entry()).unwrap();
        assert_eq!(call.function_id, "garden::beds");
        assert_eq!(call.namespace, "shed");
    }
}
