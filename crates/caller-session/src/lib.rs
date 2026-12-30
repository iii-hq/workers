//! The conversation an agent calls from, for the functions that ask for it.
//!
//! A function that does something for the conversation it is called from (a
//! ticket keeps which one wrote it) takes that conversation's id in a field of
//! its payload, and says which in its metadata: `caller_session_field`. Of a
//! call that iii's own agent makes, the harness tells the conversation by
//! itself. An agent with a shell of its own (Claude Code, Codex) calls with
//! `iii call`, which since iii 0.27 takes the base of a payload from [`ENV`]:
//! the worker that runs the agent puts there, for each of those functions,
//! that field with the id of the conversation it starts.
//!
//! It is what the agent could write itself, no more: a field that the call
//! says wins, and nothing here proves who calls.

use std::time::Duration;

use serde_json::{Map, Value, json};

/// The metadata of a function that takes the caller's conversation: the name
/// of the field.
pub const FIELD: &str = "caller_session_field";
/// What `iii call` reads the base of each payload from:
/// `{"<namespace>": {"<function id>": {<payload>}}}`.
pub const ENV: &str = "III_CALL_DEFAULTS";
/// What lists the functions, asked with [`request`].
pub const LIST: &str = "engine::functions::list";
/// How long a conversation's start waits for the list. Past it, it starts
/// without the defaults.
pub const WITHIN: Duration = Duration::from_secs(1);

/// Their functions speak of whichever conversation the payload names: one
/// that isn't said is a mistake to answer, never the caller's own.
const OF_ANY: [&str; 3] = ["harness::", "session::", "engine::"];
/// Functions that are given it, and characters of what goes in [`ENV`]: one
/// string of a process's environment holds 128 KiB.
const MOST: usize = 256;
const MAX_CHARS: usize = 64 * 1024;
const MAX_FIELD_CHARS: usize = 64;

pub fn request() -> Value {
    json!({})
}

/// The functions that take the caller's conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Takers(Vec<Taker>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Taker {
    namespace: String,
    function_id: String,
    field: String,
}

impl Takers {
    /// Those in an answer of [`LIST`].
    pub fn in_list(list: &Value) -> Self {
        let rows = list["functions"].as_array().into_iter().flatten();
        let takes = rows.filter_map(|row| {
            let function_id = row["function_id"].as_str()?;
            let field = row["metadata"][FIELD].as_str()?;
            let named = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let fine = !field.is_empty()
                && field.len() <= MAX_FIELD_CHARS
                && field.chars().all(named)
                && !OF_ANY.iter().any(|of| function_id.starts_with(of));
            fine.then(|| Taker {
                namespace: row["namespace"].as_str().unwrap_or("default").to_string(),
                function_id: function_id.to_string(),
                field: field.to_string(),
            })
        });
        Self(takes.take(MOST).collect())
    }

    /// The value of [`ENV`] for the conversation `session_id`, under the one
    /// that is `there` already: whatever that says stays. `None` when there is
    /// nothing to set.
    pub fn defaults(&self, session_id: &str, there: Option<&str>) -> Option<String> {
        let there = there.filter(|there| !there.trim().is_empty());
        let kept = there.map(str::to_string);
        if self.0.is_empty() || session_id.is_empty() {
            return kept;
        }
        let mut all = match there.map(serde_json::from_str::<Value>) {
            None => Map::new(),
            Some(Ok(Value::Object(all))) => all,
            // `iii call` says what is wrong with it.
            Some(_) => return kept,
        };
        for taker in &self.0 {
            let empty = || Value::Object(Map::new());
            let functions = all.entry(&taker.namespace).or_insert_with(empty);
            let Some(functions) = functions.as_object_mut() else {
                continue;
            };
            let payload = functions.entry(&taker.function_id).or_insert_with(empty);
            if let Some(payload) = payload.as_object_mut() {
                payload
                    .entry(&taker.field)
                    .or_insert_with(|| json!(session_id));
            }
        }
        let said = Value::Object(all).to_string();
        if said.len() > MAX_CHARS {
            kept
        } else {
            Some(said)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn takes(function_id: &str, field: Value) -> Value {
        json!({ "function_id": function_id, "namespace": "default",
            "metadata": { "title": "Whatever", FIELD: field } })
    }

    fn list(rows: impl IntoIterator<Item = Value>) -> Takers {
        Takers::in_list(&json!({ "functions": rows.into_iter().collect::<Vec<_>>() }))
    }

    fn said(takers: &Takers, there: Option<&str>) -> Value {
        serde_json::from_str(&takers.defaults("s-1", there).unwrap()).unwrap()
    }

    #[test]
    fn who_declares_the_field_is_given_it_and_nobody_else() {
        let mut orders = takes("shop::refund", json!("chat"));
        orders["namespace"] = json!("orders");
        let takers = list([
            takes("board::ticket::move", json!("session_id")),
            orders,
            json!({ "function_id": "board::ticket::get", "namespace": "default",
                "metadata": { "title": "Read a ticket" } }),
            json!({ "function_id": "board::plain" }),
        ]);
        assert_eq!(
            said(&takers, None),
            json!({
                "default": { "board::ticket::move": { "session_id": "s-1" } },
                "orders": { "shop::refund": { "chat": "s-1" } },
            })
        );
    }

    /// There, `session_id` is the conversation that is spoken of: given the
    /// caller's own, a call that forgot it would stop or delete that one.
    #[test]
    fn what_speaks_of_any_conversation_is_never_given_the_callers() {
        let takers = list(
            [
                "harness::send",
                "harness::stop",
                "harness::observe",
                "harness::delete-session-tree",
                "harness::accounts::pin",
                "session::delete",
                "session::messages",
                "session::set_status",
                "engine::functions::info",
            ]
            .map(|id| takes(id, json!("session_id"))),
        );
        assert_eq!(takers, Takers::default());
        assert_eq!(takers.defaults("s-1", None), None);
    }

    #[test]
    fn what_is_no_name_of_a_field_is_left_out() {
        let wrong = [
            json!(""),
            json!(true),
            json!("a b"),
            json!("$.a"),
            json!("a".repeat(65)),
        ];
        assert_eq!(
            list(wrong.map(|field| takes("a::b", field))),
            Takers::default()
        );
        for list in [json!(null), json!([]), json!({ "functions": 3 })] {
            assert_eq!(Takers::in_list(&list), Takers::default());
        }
    }

    #[test]
    fn what_is_there_already_stays_and_ours_goes_under_it() {
        let takers = list(["a::b", "a::c"].map(|id| takes(id, json!("session_id"))));
        let there = r#"{"default":{"a::b":{"session_id":"mine","x":1},"z::z":{"y":2}},"other":{}}"#;
        assert_eq!(
            said(&takers, Some(there)),
            json!({
                "default": {
                    "a::b": { "session_id": "mine", "x": 1 },
                    "a::c": { "session_id": "s-1" },
                    "z::z": { "y": 2 },
                },
                "other": {},
            })
        );
        // One that isn't what `iii call` takes is the person's to put right.
        for odd in ["{", "[]", "7"] {
            assert_eq!(takers.defaults("s-1", Some(odd)).as_deref(), Some(odd));
        }
        let odd = r#"{"default":[]}"#;
        assert_eq!(said(&takers, Some(odd)), json!({ "default": [] }));
        // With nobody to give it to, and with no conversation.
        assert_eq!(
            Takers::default().defaults("s-1", Some(there)).as_deref(),
            Some(there)
        );
        assert_eq!(takers.defaults("", Some(" ")), None);
    }

    #[test]
    fn it_fits_in_an_environment() {
        let many = list((0..1_000).map(|n| takes(&format!("a::{n:0>40}"), json!("session_id"))));
        assert_eq!(many.0.len(), MOST);
        assert!(many.defaults(&"s".repeat(64), None).unwrap().len() < MAX_CHARS);
        let there = json!({ "default": { "b::b": { "x": "y".repeat(MAX_CHARS) } } }).to_string();
        assert_eq!(many.defaults("s-1", Some(&there)), Some(there));
    }
}
