//! INT-081 — a policy that asks holds a call until the person says yes.
//!
//! `record` is in the policy's `ask` list and `state::get` in `ask_each`:
//!
//!   1. the first `record` opens a permission card; the person picks "Always
//!      allow this here" and the held call runs;
//!   2. the second `record` runs with no card;
//!   3. `state::get` opens a card that offers no "always"; the person says no
//!      and the model is told so.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{ControlledFunction, Generation, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const MESSAGE: &str = "Record two values and look at the state.";
const REPLY: &str = "Recorded both; the state stays unread.";
const LOOK: &str = "state::get";

pub(super) fn scenario() -> ScenarioFixture {
    let record = ControlledFunction::new("{{run_id}}::record", "Record one value.")
        .request_schema(json!({
            "type": "object",
            "properties": { "value": { "type": "string" } },
            "required": ["value"]
        }))
        .returns_text("recorded");
    let any = || {
        Request::new()
            .turn_request()
            .system_prompt_regex("(?s).*")
            .messages_subset([])
            .tools_subset([])
    };

    Scenario::new(
        "INT-081",
        "limits-ask-the-person",
        "A call the policy asks about waits for the person's card: always allowing it lets the \
         next one run, and a no goes back to the model.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(Send::message(MESSAGE).ask_id(record.id()).ask_each_id(LOOK))
    .function(record.clone())
    .answer_cards(&["Always allow this here", "Deny"])
    // Each answer of the person is a trace of its own.
    .expect_traces(3)
    .generation(
        Generation::new(1)
            .expect(any())
            .respond(Response::function_call(
                "call-1",
                &record,
                json!({ "value": "one" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(any())
            .respond(Response::function_call(
                "call-2",
                &record,
                json!({ "value": "two" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(3)
            .expect(any())
            .respond(Response::function_call_raw(
                "call-3",
                LOOK,
                json!({ "scope": "fixture", "key": "x" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(4)
            .expect(any())
            .respond(Response::text(REPLY, 12, 4)),
    )
    .scenario_timeout_ms(60_000)
    .verify(|run| {
        let labels = |card: usize| -> Vec<&str> {
            run.control["cards"][card]["questions"][0]["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|option| option["label"].as_str())
                .collect()
        };
        anyhow::ensure!(
            labels(0) == ["Allow once", "Always allow this here", "Deny"],
            "the first card offers {:?}",
            labels(0)
        );
        anyhow::ensure!(
            labels(1) == ["Allow once", "Deny"],
            "a function asked about every time offers {:?}",
            labels(1)
        );
        run.expect_target_calls(2)?;
        let told = run.function_results(LOOK);
        anyhow::ensure!(
            told.len() == 1 && told[0]["details"]["error"] == "denied_by_person",
            "the model was not told of the person's no: {told:?}"
        );
        run.expect_assistant_texts([REPLY])
    })
    .build()
}
