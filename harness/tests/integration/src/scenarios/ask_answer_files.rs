//! INT-086 — an answer with a file and a picture just under the limit crosses a
//! real engine: it arrives as the blocks of one message, and the listing after
//! it still fits a frame, without the picture's bytes.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const ASK: &str = "harness::ask";
const ANSWER: &str = "harness::ask::answer";
const LIST: &str = "harness::ask::list";
const QUESTION_ID: &str = "call-ask";
const INITIAL: &str = "Ask which approach to use.";
const ANSWER_TEXT: &str = "Approach: Continue (attached: plan.pdf, image)";
/// Base64 of a PNG's first bytes; what follows is filler.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAA";
/// `ask_store::MAX_ANSWER_IMAGE_BYTES`, less a little.
const PICTURE_BYTES: usize = 6 * 1024 * 1024 - 1024;

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-086";

    let model = Model::scripted("fixture-model");
    let ask = json!({
        "questions": [{
            "header": "Approach",
            "question": "Should I continue the independent checks?",
            "options": [{ "label": "Continue" }, { "label": "Pause" }]
        }]
    });
    let file = json!({ "type": "file", "attachment_id": "a_plan", "name": "plan.pdf",
        "mime": "application/pdf", "size": 1234 });
    let picture = format!("{PNG}{}", "A".repeat(PICTURE_BYTES - PNG.len()));
    let image = |data: &str| json!({ "type": "image", "mime": "image/png", "data": data });
    // Subset arrays are positional prefixes of the full conversation.
    let history = [
        Message::user(INITIAL),
        json!({ "role": "assistant",
                "content": [{ "type": "function_call", "id": QUESTION_ID, "function_id": ASK }] }),
        json!({ "role": "function_result", "function_call_id": QUESTION_ID, "is_error": false }),
        Message::user(ANSWER_TEXT),
    ];

    Scenario::new(
        ID,
        "ask-answer-files",
        "An answer with a file and a picture just under the limit arrives as one message with \
         both, and the question is listed after it without the picture's bytes.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(INITIAL)
            .idempotency_key("{{run_id}}:integration-086")
            .allow_id(ASK),
    )
    .terminal_turns(2)
    .expect_traces(2)
    .probe_after_matching(
        1,
        ANSWER,
        json!({
            "session_id": "{{session_id}}",
            "question_id": QUESTION_ID,
            "answers": [{ "header": "Approach", "choice": "Continue",
                "attachments": [file, image(&picture)] }],
            "by": { "channel": "chat" }
        }),
        json!({
            "question_id": QUESTION_ID,
            "state": "answered",
            "answer_text": ANSWER_TEXT,
            "answers": [{ "attachments": [file, image("")] }]
        }),
    )
    .probe_after_matching(
        2,
        LIST,
        json!({ "session_id": "{{session_id}}" }),
        json!({ "entries": [{
            "question_id": QUESTION_ID,
            "state": "answered",
            "answers": [{ "attachments": [file, image("")] }]
        }] }),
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
            .respond(Response::function_call_raw(QUESTION_ID, ASK, ask, 8, 4)),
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
    .verify(move |run| {
        run.expect_assistant_texts(["answer received"])?;
        let delivered: Vec<_> = run
            .transcript
            .iter()
            .filter_map(|item| item.get("message"))
            .filter(|message| {
                message["role"] == "user" && message["content"][0]["text"] == ANSWER_TEXT
            })
            .collect();
        anyhow::ensure!(
            delivered.len() == 1,
            "the answer was delivered {} times",
            delivered.len()
        );
        let blocks = &delivered[0]["content"];
        anyhow::ensure!(
            blocks[1]["type"] == "file" && blocks[1]["attachment_id"] == "a_plan",
            "the file is not the message's second block: {}",
            blocks[1]
        );
        anyhow::ensure!(
            blocks[2]["type"] == "image" && blocks[2]["mime"] == "image/png",
            "the picture is not the message's third block: type {}",
            blocks[2]["type"]
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_is_just_under_the_harness_limit() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let answer = &fixture.probe_actions[0].payload["answers"][0]["attachments"][1];
        let bytes = answer["data"].as_str().unwrap().len();
        assert_eq!(bytes, PICTURE_BYTES);
        assert!(bytes.is_multiple_of(4) && bytes < 6 * 1024 * 1024);
    }
}
