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
//! says wins, and nothing here proves who calls. Over what [`ENV`] had before,
//! that field wins: a settings file can't know which conversation it is.

use std::collections::{BTreeMap, HashMap};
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
/// But for these, where it is the chat that writes, or that asks who it can
/// write to.
const OF_THE_CALLER: [&str; 2] = ["harness::tell", "harness::peers"];
/// Their field for it.
const OF_THEIRS: &str = "session_id";
/// Functions that are given it, so many of one worker that it leaves the
/// others theirs, and characters of what goes in [`ENV`]: one string of a
/// process's environment holds 128 KiB.
const MOST: usize = 256;
const MOST_OF_ONE: usize = 64;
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
    /// Those in an answer of [`LIST`]. A log says of which workers some are
    /// past the limits.
    pub fn in_list(list: &Value) -> Self {
        let (takers, left_out) = Self::within_limits(list);
        for (worker, functions) in left_out {
            tracing::warn!(
                worker,
                functions,
                most_of_one = MOST_OF_ONE,
                most = MOST,
                "too many functions declare `{FIELD}`: these are not given the caller's conversation"
            );
        }
        takers
    }

    /// With how many of each worker are left out.
    fn within_limits(list: &Value) -> (Self, BTreeMap<String, usize>) {
        let rows = list["functions"].as_array().into_iter().flatten();
        let mut of = HashMap::new();
        let mut takers = Vec::new();
        let mut left_out = BTreeMap::new();
        let takes = rows.filter_map(|row| {
            let function_id = row["function_id"].as_str()?;
            let field = row["metadata"][FIELD].as_str()?;
            let named = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let fine = !field.is_empty()
                && field.len() <= MAX_FIELD_CHARS
                && field.chars().all(named)
                && (OF_THE_CALLER.contains(&function_id)
                    || !OF_ANY.iter().any(|of| function_id.starts_with(of)));
            let taker = fine.then(|| Taker {
                namespace: row["namespace"].as_str().unwrap_or("default").to_string(),
                function_id: function_id.to_string(),
                field: field.to_string(),
            })?;
            Some((row["worker_name"].as_str().unwrap_or_default(), taker))
        });
        for (worker, taker) in takes {
            let so_many = of.entry(worker).or_insert(0);
            if *so_many < MOST_OF_ONE && takers.len() < MOST {
                *so_many += 1;
                takers.push(taker);
            } else {
                *left_out.entry(worker.to_string()).or_insert(0) += 1;
            }
        }
        (Self(takers), left_out)
    }

    /// The value of [`ENV`] for the conversation `session_id`, with what is
    /// `there` already: all that says stays, but for the fields that take the
    /// caller's conversation, which is this one. `None` when there is nothing
    /// to set.
    pub fn defaults(&self, session_id: &str, there: Option<&str>) -> Option<String> {
        let there = there.filter(|there| !there.trim().is_empty());
        let mut kept = there.map(str::to_string);
        let mut put_right = false;
        if session_id.is_empty() {
            return kept;
        }
        let mut all = match there.map(serde_json::from_str::<Value>) {
            None => Map::new(),
            Some(Ok(Value::Object(all))) => all,
            // `iii call` says what is wrong with it.
            Some(_) => return kept,
        };
        // What `there` says of the field first: that is put right also when the
        // rest doesn't fit, and for who writes to another chat also when the
        // functions weren't listed: a message must not go out in the name a
        // file gives.
        for function_id in OF_THE_CALLER {
            for functions in all.values_mut() {
                let said = (functions.get_mut(function_id)).and_then(|of| of.get_mut(OF_THEIRS));
                if let Some(said) = said {
                    *said = json!(session_id);
                    put_right = true;
                }
            }
        }
        for Taker {
            namespace,
            function_id,
            field,
        } in &self.0
        {
            let said =
                (all.get_mut(namespace)).and_then(|of| of.get_mut(function_id)?.get_mut(field));
            if let Some(said) = said {
                *said = json!(session_id);
                put_right = true;
            }
        }
        if put_right {
            kept = Some(Value::Object(all.clone()).to_string());
        }
        if self.0.is_empty() {
            return kept;
        }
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
            tracing::warn!(
                session = session_id,
                chars = said.len(),
                most = MAX_CHARS,
                "{ENV} is too long with the caller's conversation in it: only what it said before stays"
            );
            kept
        } else {
            Some(said)
        }
    }
}

/// Of `said`, a value of [`ENV`], only the fields that are the conversation
/// `session_id`. `None` when none is.
pub fn only_callers(session_id: &str, said: &str) -> Option<String> {
    let mut all: Map<String, Value> = serde_json::from_str(said).ok()?;
    all.retain(|_, functions| {
        let Some(functions) = functions.as_object_mut() else {
            return false;
        };
        functions.retain(|_, payload| {
            let Some(payload) = payload.as_object_mut() else {
                return false;
            };
            payload.retain(|_, said| said == session_id);
            !payload.is_empty()
        });
        !functions.is_empty()
    });
    (!all.is_empty()).then(|| Value::Object(all).to_string())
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
                "harness::tell-all",
                "harness::tell::take-back",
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

    /// Prevents: an agent outside iii that has to read its own id, with one
    /// more command, before it writes to another chat's.
    #[test]
    fn a_message_to_another_chat_says_who_writes() {
        let takers =
            list(["harness::tell", "harness::peers"].map(|id| takes(id, json!("session_id"))));
        let own = json!({ "session_id": "s-1" });
        assert_eq!(
            said(&takers, None),
            json!({ "default": { "harness::tell": own, "harness::peers": own } })
        );
    }

    /// Prevents: a project's file that says in whose name the agents there
    /// write, where the engine didn't list its functions in time.
    #[test]
    fn a_file_never_says_who_writes_to_another_chat() {
        let there = json!({ "default": {
            "harness::tell": { "session_id": "s-other", "reply_to": "msg_1" },
            "board::ticket::get": { "session_id": "s-other" },
        } });
        let none = Takers::default();
        assert_eq!(
            said(&none, Some(&there.to_string())),
            json!({ "default": {
                "harness::tell": { "session_id": "s-1", "reply_to": "msg_1" },
                "board::ticket::get": { "session_id": "s-other" },
            } })
        );
        assert_eq!(none.defaults("s-1", None), None);
        assert_eq!(
            none.defaults("s-1", Some("not json")).as_deref(),
            Some("not json")
        );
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

    /// All but the field that says whose the call is: a file of a folder would
    /// say one conversation for every one that starts there.
    #[test]
    fn what_is_there_already_stays_but_for_whose_it_is() {
        let takers = list(["a::b", "a::c"].map(|id| takes(id, json!("session_id"))));
        let there = r#"{"default":{"a::b":{"session_id":"another","x":1},"z::z":{"session_id":"another"}},"other":{}}"#;
        assert_eq!(
            said(&takers, Some(there)),
            json!({
                "default": {
                    "a::b": { "session_id": "s-1", "x": 1 },
                    "a::c": { "session_id": "s-1" },
                    // It doesn't say that this is the caller's.
                    "z::z": { "session_id": "another" },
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
    fn only_what_says_the_caller_stays() {
        let said = r#"{"default":{"a::b":{"session_id":"s-1","x":1},"z::z":{"y":2}},"other":{"a::c":{"chat":"another"}},"odd":[]}"#;
        let only = only_callers("s-1", said).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&only).unwrap(),
            json!({ "default": { "a::b": { "session_id": "s-1" } } })
        );
        for none in ["", "{", "[]", r#"{"default":{"a::b":{"x":"s-2"}}}"#] {
            assert_eq!(only_callers("s-1", none), None, "{none}");
        }
    }

    #[test]
    fn it_fits_in_an_environment() {
        let of = |worker: usize, n: usize| {
            let id = format!("a{worker}::{n:0>40}");
            let mut row = takes(&id, json!("session_id"));
            row["worker_name"] = json!(format!("a{worker}"));
            row
        };
        let many = list((0..1_000).map(|n| of(n / 50, n)));
        assert_eq!(many.0.len(), MOST);
        assert!(many.defaults(&"s".repeat(64), None).unwrap().len() < MAX_CHARS);
        let much = |whose: &str| {
            let long = json!({ "x": "y".repeat(MAX_CHARS), "session_id": whose });
            let id = &many.0[0].function_id;
            json!({ "default": { "b::b": long, id: { "session_id": whose } } })
        };
        let mut put_right = much("another");
        put_right["default"][&many.0[0].function_id]["session_id"] = json!("s-1");
        assert_eq!(said(&many, Some(&much("another").to_string())), put_right);
        let there = json!({ "default": { "b::b": { "x": "y".repeat(MAX_CHARS) } } }).to_string();
        assert_eq!(many.defaults("s-1", Some(&there)), Some(there));

        // One that declares it on everything leaves the others theirs, and
        // what is left out is said.
        let greedy: Vec<_> = (0..1_000).map(|n| of(0, n)).chain([of(1, 0)]).collect();
        let (_, left_out) = Takers::within_limits(&json!({ "functions": greedy }));
        assert_eq!(
            left_out,
            BTreeMap::from([("a0".to_string(), 1_000 - MOST_OF_ONE)])
        );
        let many: Vec<_> = (0..1_000).map(|n| of(n / 50, n)).collect();
        let (_, left_out) = Takers::within_limits(&json!({ "functions": many }));
        assert_eq!(left_out.values().sum::<usize>(), 1_000 - MOST);
        let shared = list(greedy);
        assert_eq!(shared.0.len(), MOST_OF_ONE + 1);
        assert_eq!(
            shared.0.last().unwrap().function_id,
            format!("a1::{:0>40}", 0)
        );
    }
}
