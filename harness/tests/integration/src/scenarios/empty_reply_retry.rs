//! INT-051: a reply that stops normally with nothing in it is retried.
//!
//! Seen live from more than one provider: the model's generation ends as a
//! normal stop with no text, thinking or function call. Completing on it ends
//! the turn on a blank message. The harness handles it as a transient
//! generation failure: it asks again with the same model input (the blank
//! reply is not sent back) and the turn completes on the real answer.
//! INT-045 covers the one blank reply that is an answer: the step after a
//! reply kept beside `harness::set-description`.

use serde_json::Value;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const MESSAGE: &str = "Say what the capital of France is.";
const ANSWER: &str = "Paris.";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let request = || {
        Request::new()
            .turn_request()
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .messages_exact([Message::user(MESSAGE)])
            .tools_subset([])
    };

    Scenario::new(
        "INT-051",
        "empty-reply-retry",
        "A reply that stops normally with no text, thinking or call is retried with the same \
         model input, and the turn completes on the next answer.",
        ScenarioDriver::Direct,
        model,
    )
    .send(Send::message(MESSAGE).idempotency_key("{{run_id}}:integration-050"))
    .generation(
        Generation::new(1)
            .expect(request())
            .respond(Response::text("", 8, 0)),
    )
    .generation(
        Generation::new(2)
            .expect(request())
            .respond(Response::text(ANSWER, 8, 2)),
    )
    .verify(|run| {
        // The blank reply stays in the log (it was billed); generation 2's
        // exact message list above proves it is not sent back to the model.
        run.expect_assistant_texts(["", ANSWER])?;
        run.expect_no_duplicate_messages()?;
        anyhow::ensure!(
            run.generations_consumed == 2,
            "expected one retry after the empty reply, got {} router calls",
            run.generations_consumed
        );
        anyhow::ensure!(run.status["transient_resumes"] == 1, "{}", run.status);
        let recovery = run
            .transcript
            .iter()
            .filter_map(|item| {
                (item.pointer("/custom/custom_type")?.as_str()? == "recovery")
                    .then_some(&item["custom"]["data"])
            })
            .collect::<Vec<_>>();
        anyhow::ensure!(
            recovery
                .iter()
                .filter_map(|data| data["status"].as_str())
                .collect::<Vec<_>>()
                == ["recovering", "recovered"],
            "unexpected recovery events: {recovery:?}"
        );
        anyhow::ensure!(
            recovery[0]["detail"]
                .as_str()
                .is_some_and(|detail| detail.contains("empty reply")),
            "the recovery notice does not name the empty reply: {}",
            recovery[0]
        );
        anyhow::ensure!(
            !run.transcript.iter().any(|item| item
                .pointer("/custom/custom_type")
                .and_then(Value::as_str)
                == Some("error")),
            "a recovered turn recorded a terminal error"
        );
        Ok(())
    })
    .scenario_timeout_ms(60_000)
    .build()
}
