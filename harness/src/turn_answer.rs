//! What a turn answered, for `harness::status { answer: true }`.
//!
//! `result` is what iii's own agent said last, and a turn of another harness
//! has none. Neither says whether that was the whole answer: a message that
//! waits when the agent has answered joins the same turn, and the result is
//! then the answer to that one. So it is read from the session, the same way
//! for every harness, and left out unless the turn took in one message, ended
//! by itself and said one thing.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::session::SessionClient;
use crate::description::is_bookkeeping;
use crate::policy::is_agent_call_name;
use crate::window::OWN_MESSAGE_MARKS;

/// The one answer of a turn to the one message it took in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnAnswer {
    /// The words of the message it answers.
    pub asked: String,
    /// All the agent said to it after its work.
    pub text: String,
}

/// How far back a turn is read: another harness writes each step on its own.
/// One that is longer has no answer here.
const TAIL: usize = 500;

/// What the completed turn `turn_id`, the last of `session_id`, answered.
/// `None` also when it cannot be read.
pub async fn read(session: &SessionClient, session_id: &str, turn_id: &str) -> Option<TurnAnswer> {
    let tail = session
        .call_raw(
            "session::messages-tail",
            json!({ "session_id": session_id, "limit": TAIL, "include_image_data": false }),
        )
        .await
        .inspect_err(|error| tracing::warn!(session_id, %error, "turn answer unreadable"))
        .ok()?;
    let entries = tail["messages"].as_array()?;
    // Its message has to be seen with what stands before it.
    let whole = tail["has_more"] == false;
    in_entries(entries, turn_id, whole)
}

fn blocks(entry: &Value) -> impl Iterator<Item = &Value> {
    entry["message"]["content"].as_array().into_iter().flatten()
}

fn texts(entry: &Value) -> Vec<&str> {
    blocks(entry)
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .filter(|text| !text.trim().is_empty())
        .collect()
}

/// Whether the block is a call that is work: anything but what the agent notes
/// beside its last words, also through the wrapper.
fn is_work(block: &Value) -> bool {
    let id = block["function_id"].as_str().unwrap_or_default();
    let called = block["arguments"]["function"]
        .as_str()
        .filter(|_| is_agent_call_name(id));
    block["type"] == "function_call" && !is_bookkeeping(called.unwrap_or(id))
}

/// What providers call an ending of the model's own.
const OWN_ENDINGS: [&str; 4] = ["stop", "end_turn", "stop_sequence", "completed"];

/// Whether the reply came to its own end. Most providers' `end` also covers
/// what they have no other word for, such as a reply cut by a content filter.
fn is_whole(message: &Value) -> bool {
    message["native_stop_reason"]
        .as_str()
        .is_none_or(|native| OWN_ENDINGS.contains(&native))
}

/// Whether the agent ended its turn with this entry: not cut off, and nothing
/// called but what it notes beside its last words.
fn ends_the_turn(entry: &Value) -> bool {
    match entry["message"]["stop_reason"].as_str() {
        Some("end") => is_whole(&entry["message"]),
        Some("function_call") => blocks(entry).any(|block| block["type"] == "function_call"),
        _ => false,
    }
}

/// Whether the agent was told this, by whomever.
fn is_a_message_to_it(entry: &Value) -> bool {
    matches!(entry["message"]["role"].as_str(), Some("user" | "custom"))
}

/// Whether the harness wrote this user message, and nobody sent it.
fn is_the_harness_s_own(entry: &Value) -> bool {
    let origin = &entry["origin"];
    origin["notification"] == true
        || !origin["deletion_operation_id"].is_null()
        || OWN_MESSAGE_MARKS.iter().any(|mark| origin[*mark] == true)
}

/// The answer of `turn_id` at the end of `entries`, oldest first. Every
/// harness writes the turn on what its agent says, so another branch's reply,
/// or the one of a turn that has started since, is none. `whole`: nothing
/// stands before the first of the entries.
fn in_entries(entries: &[Value], turn_id: &str, whole: bool) -> Option<TurnAnswer> {
    let of_this_turn = |entry: &Value| entry["origin"]["turn_id"] == turn_id;
    let noted: Vec<&Value> = entries
        .iter()
        .flat_map(blocks)
        .filter(|block| block["type"] == "function_call" && !is_work(block))
        .map(|call| &call["id"])
        .collect();
    let mut said: Vec<&str> = Vec::new();
    // What it says between its calls is no answer yet.
    let mut at_work = false;
    for (at, entry) in entries.iter().enumerate().rev() {
        if is_the_harness_s_own(entry) {
            return None;
        }
        let message = &entry["message"];
        match message["role"].as_str() {
            Some("user") => {
                let [text] = said[..] else { return None };
                if at == 0 && !whole {
                    return None;
                }
                let mut before = entries[..at].iter().rev();
                // It took this one in while it worked, or together with another.
                let joined = before.clone().any(of_this_turn)
                    || before
                        .find(|entry| entry["message"].is_object())
                        .is_some_and(is_a_message_to_it);
                return (!joined).then(|| TurnAnswer {
                    asked: texts(entry).join("\n"),
                    text: text.to_string(),
                });
            }
            // An action in an app, or what woke it: also a message to it.
            Some("custom") => return None,
            Some("function_result") => at_work |= !noted.contains(&&message["function_call_id"]),
            Some("assistant") => {
                if message["streaming"] == true || !of_this_turn(entry) {
                    return None;
                }
                let texts = texts(entry);
                if blocks(entry).any(is_work) {
                    at_work = true;
                } else if texts.is_empty() {
                    continue;
                } else if at_work {
                    // It had ended here, and something had it go on.
                    if message["stop_reason"] != "function_call" {
                        return None;
                    }
                } else if ends_the_turn(entry) {
                    said.extend(texts);
                } else {
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURN: &str = "t-2";

    fn entry(role: &str, blocks: Value) -> Value {
        json!({ "entry_id": "e", "message": { "role": role, "content": blocks } })
    }

    fn told(text: &str) -> Value {
        entry("user", json!([{ "type": "text", "text": text }]))
    }

    /// An entry of the agent's, in `turn`.
    fn agent(turn: &str, stop: &str, blocks: Value) -> Value {
        let mut entry = entry("assistant", blocks);
        entry["message"]["stop_reason"] = json!(stop);
        entry["origin"] = json!({ "turn_id": turn });
        entry
    }

    fn says(stop: &str, text: &str) -> Value {
        agent(TURN, stop, json!([{ "type": "text", "text": text }]))
    }

    fn calls(text: &str, function: &str, arguments: Value) -> Value {
        let call = json!({
            "type": "function_call", "id": "c-9", "function_id": function,
            "arguments": arguments,
        });
        let text = json!({ "type": "text", "text": text });
        agent(TURN, "function_call", json!([text, call]))
    }

    fn work() -> [Value; 2] {
        [calls("", "ci::list", json!({})), result()]
    }

    fn result() -> Value {
        json!({ "entry_id": "e", "message": {
            "role": "function_result", "function_call_id": "c-9", "content": [],
        } })
    }

    fn marked(mut entry: Value, origin: Value) -> Value {
        entry["origin"] = origin;
        entry
    }

    fn answer(asked: &str, text: &str) -> Option<TurnAnswer> {
        Some(TurnAnswer {
            asked: asked.into(),
            text: text.into(),
        })
    }

    #[test]
    fn what_the_agent_notes_beside_its_answer_is_no_work() {
        for (function, arguments, answers) in [
            ("harness::set-description", json!({}), true),
            ("harness::todo", json!({}), true),
            ("agent_call", json!({ "function": "harness::todo" }), true),
            ("agent_call", json!({ "function": "ci::list" }), false),
            ("ci::list", json!({ "function": "harness::todo" }), false),
        ] {
            let entries = [
                told("Look"),
                calls("All green.", function, arguments),
                result(),
            ];
            let want = answer("Look", "All green.").filter(|_| answers);
            assert_eq!(in_entries(&entries, TURN, true), want, "{function}");
        }
    }

    #[test]
    fn the_answer_is_what_comes_after_the_work() {
        let words = json!([{ "type": "text", "text": "It is full." }]);
        let entries = [
            told("Look at the disk"),
            agent("t-1", "end", words),
            told("Look at the builds"),
            // Another harness may write what it says and what it calls apart.
            says("function_call", "Let me see."),
            calls("The builds first.", "ci::list", json!({})),
            result(),
            json!({ "entry_id": "e", "custom": { "custom_type": "compaction" } }),
            agent(
                TURN,
                "end",
                json!([
                    { "type": "thinking", "text": "All green." },
                    { "type": "text", "text": "Nothing to report." },
                ]),
            ),
        ];
        let last = answer("Look at the builds", "Nothing to report.");
        assert_eq!(in_entries(&entries, TURN, true), last);
        let first = answer("Look at the disk", "It is full.");
        assert_eq!(in_entries(&entries[..2], "t-1", true), first);
        // The message is the first of what was read, and more stands before it.
        assert_eq!(in_entries(&entries[2..], TURN, true), last);
        assert_eq!(in_entries(&entries[2..], TURN, false), None);
        // Not answered yet, or the message is further back than what was read.
        for part in [
            &entries[..7],
            &entries[..4],
            &entries[..3],
            &entries[3..],
            &[],
        ] {
            assert_eq!(in_entries(part, TURN, true), None, "{part:?}");
        }
    }

    /// Prevents: an answer passed off as the whole one, when the same turn had
    /// taken in something else.
    #[test]
    fn a_turn_that_took_in_more_has_no_single_answer() {
        let found = says("end", "The disk is full.");
        let nothing = says("end", "Nothing to report.");
        let mut action = told("Pressed Buy.");
        action["message"]["role"] = json!("custom");
        let own = |mark: &str| marked(told("Go on."), json!({ mark: true }));
        let deleted = marked(
            told("One is gone."),
            json!({ "deletion_operation_id": "d" }),
        );
        let [call, done] = work();
        for between in [
            vec![found.clone(), own("notification")],
            vec![found.clone(), action.clone()],
            vec![action],
            vec![own("skill_update")],
            vec![found.clone(), own("validation")],
            vec![says("length", "The disk is"), own("resume")],
            vec![deleted],
            // A person wrote while it worked, after it had answered, or twice.
            vec![call.clone(), done.clone(), told("And the mail?")],
            vec![found.clone(), told("And the mail?")],
            vec![told("And the mail?")],
            // It had ended, and something the session does not show had it go on.
            vec![found.clone(), call.clone(), done.clone()],
            vec![says("length", "The disk is"), call, done],
            vec![found],
        ] {
            let entries = [vec![told("Look")], between, vec![nothing.clone()]].concat();
            assert_eq!(in_entries(&entries, TURN, true), None, "{entries:?}");
        }
    }

    /// Prevents: half a reply, or another turn's, taken for the answer.
    #[test]
    fn only_a_reply_this_turn_ended_with_is_its_answer() {
        let words = || json!([{ "type": "text", "text": "All green." }]);
        let mut half = says("end", "All green.");
        half["message"]["streaming"] = json!(true);
        for last in [
            says("length", "All gre"),
            says("function_call", "Let me see."),
            agent("t-3", "end", words()),
            marked(says("end", "Spoken since."), json!({ "said": true })),
            half,
        ] {
            assert_eq!(in_entries(&[told("Look"), last], TURN, true), None);
        }
        for (native, answers) in [
            (None, true),
            (Some("stop"), true),
            (Some("end_turn"), true),
            (Some("completed"), true),
            // These come as `end` too.
            (Some("content_filter"), false),
            (Some("refusal"), false),
            (Some("model_context_window_exceeded"), false),
        ] {
            let mut last = agent(TURN, "end", words());
            last["message"]["native_stop_reason"] = json!(native);
            let want = answer("Look", "All green.").filter(|_| answers);
            assert_eq!(
                in_entries(&[told("Look"), last], TURN, true),
                want,
                "{native:?}"
            );
        }
    }
}
