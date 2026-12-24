//! A run of an agent that found nothing: how the agent is told to say so, and
//! how its answer is read.
//!
//! The agent answers with a fixed sentence rather than with nothing: not every
//! model can end a turn without a word, and a person who opens the chat reads
//! what happened. Any other answer is a finding, the sentence with something
//! around it included: one message too many is better than a lost one.

use serde_json::Value;

const SAID: &str = "Nothing to report.";

/// `prompt`, and how to answer when there is nothing.
pub fn asked(prompt: &str) -> String {
    format!(
        "{prompt}\n\n(This is a scheduled run. If it finds nothing the person has to know or \
         decide, answer with this sentence only, in English: {SAID} If you could not look, say \
         that instead.)"
    )
}

/// iii's own agent makes these beside its last words, which end its turn all
/// the same.
const BESIDE_AN_ANSWER: [&str; 2] = ["harness::set-description", "harness::todo"];
/// The sub-agents of other harnesses, which may find something after the
/// answer. Those of iii's own agent are in the chat's status.
const SUB_AGENTS: [&str; 4] = [
    "agent::subagent",
    "claude-code::Agent",
    "claude-code::Task",
    "claude-code::Workflow",
];

/// What a `function_call` block calls, also through the harness's wrapper.
fn called(call: &Value) -> &str {
    call["arguments"]["function"]
        .as_str()
        .filter(|_| call["function_id"] == "agent_call")
        .or_else(|| call["function_id"].as_str())
        .unwrap_or_default()
}

/// Whether `asked` is the last thing a chat was told, and was answered with the
/// sentence. `messages` is the end of the chat, oldest first, as
/// `session::messages-tail` has it.
///
/// A message that waits when the agent has answered joins the same turn, and
/// the turn's result is then the answer to that one: what the agent found
/// before would be lost. So anything told after `asked` makes it a finding,
/// and so does an answer that work came after: something the chat does not
/// show asked for that.
pub fn answered(messages: &[Value], asked: &str) -> bool {
    let blocks = |entry: &Value| {
        let content = entry["message"]["content"].as_array();
        content.cloned().unwrap_or_default()
    };
    let is_call = |block: &Value| block["type"] == "function_call";
    let beside = |block: &Value| BESIDE_AN_ANSWER.contains(&called(block));
    let beside_an_answer: Vec<Value> = messages
        .iter()
        .flat_map(blocks)
        .filter(|block| is_call(block) && beside(block))
        .map(|call| call["id"].clone())
        .collect();
    let mut said: Vec<String> = Vec::new();
    // What it says between its calls is no answer yet.
    let mut at_work = false;
    for entry in messages.iter().rev() {
        if entry["origin"]["notification"] == true {
            return false;
        }
        let message = &entry["message"];
        let blocks = blocks(entry);
        let texts: Vec<String> = blocks
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string)
            .collect();
        match message["role"].as_str() {
            Some("user") => {
                return texts.join("\n").contains(asked.trim())
                    && matches!(&said[..], [only] if is_nothing(only));
            }
            Some("function_result") => {
                at_work |= !beside_an_answer.contains(&message["function_call_id"]);
            }
            Some("assistant") => {
                let mut calls = blocks.iter().filter(|block| is_call(block));
                if message["streaming"] == true
                    || calls.clone().any(|call| SUB_AGENTS.contains(&called(call)))
                {
                    return false;
                }
                if calls.any(|call| !beside(call)) {
                    at_work = true;
                } else if !at_work {
                    said.extend(texts);
                } else if message["stop_reason"] != "function_call" && !texts.is_empty() {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `answer` is the sentence and nothing else, but for how a model
/// sets one.
fn is_nothing(answer: &str) -> bool {
    let around = |c: char| c.is_whitespace() || matches!(c, '.' | '*' | '_' | '`' | '"' | '\'');
    answer
        .trim_matches(around)
        .eq_ignore_ascii_case(SAID.trim_matches(around))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_the_whole_sentence_is_nothing() {
        for nothing in [
            "Nothing to report.",
            "nothing to report",
            "\n**Nothing to report.**\n",
            "`Nothing to report`",
            "\"Nothing to report.\"",
        ] {
            assert!(is_nothing(nothing), "{nothing}");
        }
        for finding in [
            "",
            "Nothing",
            "Nothing to report. The disk is at 91 %, though.",
            "The backup failed.\n\nNothing to report.",
            "Nothing to report.\n\nNothing to report on the second server either, it is gone.",
            "I was asked to say \"Nothing to report.\", but two builds are red.",
            "Nichts zu berichten.",
        ] {
            assert!(!is_nothing(finding), "{finding}");
        }
    }

    fn entry(role: &str, blocks: Value) -> Value {
        json!({ "entry_id": "e", "message": { "role": role, "content": blocks } })
    }

    fn says(role: &str, text: &str) -> Value {
        entry(role, json!([{ "type": "text", "text": text }]))
    }

    fn result(call: &str) -> Value {
        json!({ "entry_id": "e", "message": {
            "role": "function_result", "function_call_id": call, "content": [],
        } })
    }

    fn with_call(text: &str, function: &str, arguments: &Value) -> Value {
        entry(
            "assistant",
            json!([
                { "type": "text", "text": text },
                {
                    "type": "function_call", "id": "c-9", "function_id": function,
                    "arguments": arguments,
                },
            ]),
        )
    }

    /// Prevents: a chat that is new each time, which its agent names as it
    /// answers, never being quiet.
    #[test]
    fn what_the_agent_notes_beside_its_answer_is_no_work() {
        let asked = asked("Look at the builds");
        let wrapped = json!({ "function": "harness::set-description" });
        for (function, arguments, quiet) in [
            ("harness::set-description", json!({}), true),
            ("harness::todo", json!({}), true),
            ("agent_call", wrapped, true),
            ("agent_call", json!({ "function": "ci::list" }), false),
            ("ci::list", json!({ "function": "harness::todo" }), false),
        ] {
            let chat = [
                says("user", &asked),
                with_call("Nothing to report.", function, &arguments),
                result("c-9"),
            ];
            assert_eq!(answered(&chat, &asked), quiet, "{function} {arguments}");
        }
        let found = [
            says("user", &asked),
            with_call("Two are red.", "harness::todo", &json!({})),
            result("c-9"),
        ];
        assert!(!answered(&found, &asked));
    }

    #[test]
    fn the_answer_is_what_comes_after_the_work() {
        let asked = asked("Look at the builds");
        let mut before_a_call = says("assistant", "Let me see.");
        before_a_call["message"]["stop_reason"] = json!("function_call");
        let call = json!([
            { "type": "text", "text": "I look at the builds first." },
            { "type": "function_call", "id": "c-1", "function_id": "ci::list" },
        ]);
        let chat = [
            says("user", "Look at the builds"),
            says("assistant", "Two builds are red."),
            says("user", &asked),
            // Another harness may write what it says and what it calls apart.
            before_a_call,
            entry("assistant", call),
            result("c-1"),
            json!({ "entry_id": "e", "custom": { "custom_type": "compaction" } }),
            entry(
                "assistant",
                json!([
                    { "type": "thinking", "text": "All green." },
                    { "type": "text", "text": "Nothing to report." },
                ]),
            ),
        ];
        assert!(answered(&chat, &asked));
        // Not answered yet, not asked for here, or nothing to read.
        assert!(!answered(&chat[..7], &asked));
        assert!(!answered(&chat[..3], &asked));
        assert!(!answered(&chat[3..], &asked));
        assert!(!answered(&chat, "Look at the disk"));
        assert!(!answered(&[], &asked));
    }

    /// Prevents: a finding lost because the same turn answered something else
    /// after it.
    #[test]
    fn what_came_after_the_prompt_makes_it_a_finding() {
        let asked = asked("Look at the disk");
        let found = says("assistant", "The disk is full.");
        let nothing = says("assistant", "Nothing to report.");
        let mut told = says("user", "A job has ended.");
        told["origin"] = json!({ "notification": true });
        let note = json!({
            "entry_id": "e", "origin": { "notification": true },
            "custom": { "custom_type": "notification" },
        });
        // It ended its turn with a finding, and something the chat does not
        // show had it go on.
        let stopped = |why: &str| {
            let mut found = found.clone();
            found["message"]["stop_reason"] = json!(why);
            found
        };
        let (ended, cut) = (stopped("end"), stopped("length"));
        let work = || with_call("", "ci::list", &json!({}));
        let helper = |function: &str| with_call("", function, &json!({}));
        let mut half = nothing.clone();
        half["message"]["streaming"] = json!(true);
        for after in [
            vec![
                found.clone(),
                says("user", "And the mail?"),
                nothing.clone(),
            ],
            vec![found.clone(), told, nothing.clone()],
            vec![found.clone(), note, nothing.clone()],
            vec![ended, work(), result("c-9"), nothing.clone()],
            vec![cut, work(), result("c-9"), nothing.clone()],
            vec![helper("claude-code::Task"), result("c-9"), nothing.clone()],
            vec![helper("agent::subagent"), result("c-9"), nothing.clone()],
            vec![found, nothing],
            vec![half],
        ] {
            let mut chat = vec![says("user", &asked)];
            chat.extend(after);
            assert!(!answered(&chat, &asked), "{chat:?}");
        }
    }

    #[test]
    fn the_prompt_comes_first_and_is_whole() {
        let asked = asked("Look at the builds");
        assert!(asked.starts_with("Look at the builds\n\n("), "{asked}");
        assert!(asked.contains(": Nothing to report. If"), "{asked}");
        assert!(!is_nothing(&asked));
    }
}
