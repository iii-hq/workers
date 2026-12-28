//! INT-065 — a question asked before ask entries were stored takes one answer.
//!
//! The conversation holds the call and the result an older harness recorded,
//! and the ask store has no entry. Two answers at once: one is delivered as
//! the next message, the other is refused.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::{ANSWER_RACE_ACTION, ScenarioFixture};

const ASK: &str = "harness::ask";
const APPEND: &str = "session::append";
const LIST: &str = "harness::ask::list";
const TURN_ID: &str = "t_earlier";
const QUESTION_ID: &str = "call-earlier";
const INITIAL: &str = "Say when you are ready.";
const ANSWER_TEXT: &str = "Approach: Continue";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-065";

    let model = Model::scripted("fixture-model");
    let questions = json!([{
        "header": "Approach",
        "question": "Should I continue the independent checks?",
        "options": [{ "label": "Continue" }, { "label": "Pause" }]
    }]);
    let mut call = Message::assistant_text("", &model, 8, 4);
    call["content"] = json!([{ "type": "function_call", "id": QUESTION_ID,
        "function_id": ASK, "arguments": { "questions": questions } }]);
    call["stop_reason"] = json!("function_call");
    call["timestamp"] = json!(1);
    let result = json!({
        "role": "function_result", "function_call_id": QUESTION_ID, "function_id": ASK,
        "content": [{ "type": "text", "text": "The user sees the question." }],
        "details": {
            "status": "awaiting_answer", "question_id": QUESTION_ID,
            "session_id": "{{session_id}}", "turn_id": TURN_ID, "questions": questions
        },
        "is_error": false, "timestamp": 2
    });
    // Subset arrays are positional prefixes of the full conversation.
    let history = [
        Message::user(INITIAL),
        Message::assistant_text("ready", &model, 10, 1),
        json!({ "role": "assistant",
                "content": [{ "type": "function_call", "id": QUESTION_ID, "function_id": ASK }] }),
        json!({ "role": "function_result", "function_call_id": QUESTION_ID, "is_error": false }),
        Message::user(ANSWER_TEXT),
    ];

    Scenario::new(
        ID,
        "ask-without-entry",
        "A question that stands only in the conversation takes the first of two answers sent at \
         once, delivered as one message, and refuses the other.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(INITIAL)
            .idempotency_key("{{run_id}}:integration-065")
            .allow_id(ASK),
    )
    .terminal_turns(2)
    .expect_traces(2)
    .probe_after(
        1,
        APPEND,
        json!({ "session_id": "{{session_id}}", "entry_id": "e_earlier_call", "message": call }),
    )
    .probe_after(
        1,
        APPEND,
        json!({
            "session_id": "{{session_id}}",
            // The deterministic id of the result, by turn and call.
            "entry_id": format!("e_{TURN_ID}_{QUESTION_ID}"),
            "message": result
        }),
    )
    .probe_after_matching(
        1,
        ANSWER_RACE_ACTION,
        json!({
            "session_id": "{{session_id}}",
            "question_id": QUESTION_ID,
            "turn_id": TURN_ID,
            "answers": [{ "header": "Approach", "choice": "Continue" }],
            "by": { "channel": "chat" }
        }),
        json!({
            "question_id": QUESTION_ID,
            "turn_id": TURN_ID,
            "state": "answered",
            "answer_text": ANSWER_TEXT,
            "by": { "channel": "chat" }
        }),
    )
    .probe_after_matching(
        2,
        LIST,
        json!({ "session_id": "{{session_id}}" }),
        json!({ "entries": [{ "question_id": QUESTION_ID, "state": "answered" }] }),
    )
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(INITIAL)])
                    .tools_subset([]),
            )
            .respond(Response::text("ready", 10, 1)),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(history)
                    .tools_subset([]),
            )
            .respond(Response::text("answer received", 20, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["ready", "answer received"])?;
        let delivered = run
            .transcript
            .iter()
            .filter_map(|item| item.get("message"))
            .filter(|message| {
                message["role"] == "user"
                    && serde_json::to_string(message).is_ok_and(|wire| wire.contains(ANSWER_TEXT))
            })
            .count();
        anyhow::ensure!(delivered == 1, "the answer was delivered {delivered} times");
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_earlier_result_stands_where_the_harness_looks_for_it() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 2);
        let functions: Vec<&str> = fixture
            .probe_actions
            .iter()
            .map(|probe| probe.function_id.as_str())
            .collect();
        assert_eq!(functions, [APPEND, APPEND, ANSWER_RACE_ACTION, LIST]);
        assert_eq!(
            fixture.probe_actions[1].payload["entry_id"],
            "e_t_earlier_call-earlier"
        );
    }
}
