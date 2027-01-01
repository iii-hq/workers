//! A picture the provider refuses is left out, and the same turn finishes.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::fixtures::ScenarioFixture;

const MESSAGE: &str = "Take a screenshot and say what it shows.";
const REFUSAL: &str = "messages.2.content.0.content.0.image: Could not process image";
const LEFT_OUT: &str =
    "[picture left out: the model's provider refused a request with it; if it matters, say so]";
const ANSWER: &str = "The screenshot could not be read.";
const CALL_ID: &str = "call-screenshot";
/// Base64 of a file that is no picture.
const DAMAGED: &str = "ZGFtYWdlZA==";

pub(super) fn scenario() -> ScenarioFixture {
    let mut model = Model::scripted("refused-picture-fixture");
    model.supports_vision = Some(true);
    let picture = json!([{ "type": "image", "mime": "image/png", "data": DAMAGED }]);
    let screenshot = ControlledFunction::new("{{run_id}}::screenshot", "Take a screenshot.")
        .request_schema(json!({ "type": "object", "properties": {} }))
        .returns_json(json!({ "content": picture, "is_error": false }));
    let request = || {
        Request::new()
            .turn_request()
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .tools_exact_after_controls([TODO], [screenshot.tool()])
    };
    let after_call = |content: Value| {
        let mut result = Message::function_result(CALL_ID, &screenshot, "");
        result["content"] = content;
        request().messages_exact([
            Message::user(MESSAGE),
            Message::function_call(CALL_ID, &screenshot, json!({}), &model, 8, 4),
            result,
        ])
    };

    Scenario::new(
        "INT-084",
        "provider-refused-picture",
        "A picture the provider refuses is left out, and the turn finishes and says so.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-084")
            .allow_function(&screenshot),
    )
    .function(screenshot.clone())
    .generation(
        Generation::new(1)
            .expect(request().messages_exact([Message::user(MESSAGE)]))
            .respond(Response::function_call(
                CALL_ID,
                &screenshot,
                json!({}),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(after_call(picture.clone()))
            .respond(Response::refused(REFUSAL)),
    )
    .generation(
        Generation::new(3)
            .expect(after_call(json!([{ "type": "text", "text": LEFT_OUT }])))
            .respond(Response::text(ANSWER, 18, 6)),
    )
    .verify(|run| {
        run.expect_assistant_texts([ANSWER])?;
        run.expect_function_calls("screenshot", 1)?;
        run.expect_no_duplicate_messages()?;
        let customs = |custom_type: &str| {
            run.transcript
                .iter()
                .filter(|item| {
                    item.pointer("/custom/custom_type").and_then(Value::as_str) == Some(custom_type)
                })
                .map(|item| &item["custom"]["data"])
                .collect::<Vec<_>>()
        };
        anyhow::ensure!(
            customs("error").is_empty(),
            "a finished turn recorded an error: {:?}",
            customs("error")
        );
        let notices = customs("notice");
        anyhow::ensure!(
            notices.len() == 1
                && notices[0]["reason"] == "pictures-left-out"
                && notices[0]["pictures"].as_array().map(Vec::len) == Some(1)
                && notices[0]["message"]
                    .as_str()
                    .is_some_and(|said| said.contains("Could not process image")),
            "expected one notice about one picture, with the provider's words: {notices:?}"
        );
        // The chat keeps the picture; only the model's copy went without it.
        anyhow::ensure!(
            run.transcript.iter().any(|item| {
                item.pointer("/message/content/0/data")
                    .and_then(Value::as_str)
                    == Some(DAMAGED)
            }),
            "the transcript lost the picture"
        );
        Ok(())
    })
    .scenario_timeout_ms(60_000)
    .build()
}
