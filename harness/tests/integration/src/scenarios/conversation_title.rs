//! INT-083 — the harness names a conversation after its first turn.
//!
//! The conversation starts with the provisional title that a client gave it
//! (`title_by: "client"`). When its first turn is over, the harness asks the
//! turn's model once, in the background, for a title and a description, and
//! writes both with its marks. A stand-in answers `router::complete`, with
//! words around the JSON object, and with quotes and a period to drop.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-083";
const COMPLETE: &str = "router::complete";
const MESSAGE: &str = "The login form loses the password when I press back.";
const REPLY: &str = "The form now keeps its fields in the session.";
const TITLE: &str = "Keep the login form on back";
const DESCRIPTION: &str = "The login form lost its fields when the person went back.";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let named = json!({ "title": format!("\"{TITLE}.\""), "description": DESCRIPTION });
    Scenario::new(
        ID,
        "conversation-title",
        "After the first turn of a conversation with a client's provisional title, one \
         router::complete on the turn's model reads the first message and the reply, and its title \
         and description are written to the conversation with the harness's marks.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .stand_in_function(
        COMPLETE,
        json!({
            "message": {
                "role": "assistant",
                "content": [{ "type": "text", "text": format!("Here it is: {named}") }],
                "stop_reason": "end",
                "model": model.id,
                "provider": model.provider,
                "timestamp": 1
            },
            "usage": { "input": 120, "output": 24 }
        }),
    )
    .setup_call(
        "session::ensure",
        json!({
            "session_id": "{{session_id}}",
            "title": "The login form loses the…",
            "metadata": { "title_by": "client" }
        }),
        json!({}),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-083")
            .without_functions(),
    )
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .without_tools(),
            )
            .respond(Response::text(REPLY, 12, 6)),
    )
    .await_meta_update(json!({ "metadata": { "title_by": "harness" } }))
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([REPLY])?;
    run.expect_message_counts(1, 1, 0)?;

    let [asked] = run.stand_in_calls.as_slice() else {
        anyhow::bail!("expected one {COMPLETE}, found {:?}", run.stand_in_calls)
    };
    let request = &asked.payload;
    let text = message_text(&request["messages"][0]);
    anyhow::ensure!(
        request["model"] == "fixture-model"
            && request["provider"] == "scripted"
            && request["session_id"] == run.session_id.as_str()
            && request["max_output_tokens"] == 300
            && request.get("thinking_level").is_none()
            && request["messages"]
                .as_array()
                .is_some_and(|all| all.len() == 1)
            && text
                == format!(
                    "First message:\n<<<\n{MESSAGE}\n>>>\n\nFinal reply:\n<<<\n{REPLY}\n>>>"
                ),
        "unexpected {COMPLETE} request: {request}"
    );

    let update = run
        .meta_updates
        .iter()
        .find(|update| update["metadata"]["title_by"] == "harness")
        .ok_or_else(|| anyhow::anyhow!("the conversation was not named"))?;
    let metadata = &update["metadata"];
    anyhow::ensure!(
        update["title"] == TITLE
            && update["description"] == DESCRIPTION
            && metadata["description_by"] == "agent"
            && metadata["description_at_ms"].is_i64()
            && metadata["harness_description_at_ms"] == metadata["description_at_ms"],
        "unexpected metadata: {update}"
    );
    Ok(())
}
