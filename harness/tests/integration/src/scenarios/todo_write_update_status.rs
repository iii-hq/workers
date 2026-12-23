//! INT-056 — `harness::todo` writes the session's list, a later call replaces
//! it, and `harness::status` returns the stored list.
//!
//! The send allows only a recorder the model never calls, so the turn is
//! offered `harness::todo` without its allow list naming it. Each call keeps
//! an item open, so the turn goes on to the next generation; the first label
//! carries a newline the harness folds into one line.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::evidence_data::message_text;
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-056";
const MESSAGE: &str = "Plan the hero rework, then report.";
const REPLY: &str = "The hero rework is under way.";

fn first_list() -> Value {
    json!({ "items": [
        { "label": "Redraw\nhero grids", "status": "in_progress", "group": "Rework" },
        { "label": "Extend contact sheet", "status": "pending" },
    ] })
}

fn second_list() -> Value {
    json!({ "items": [
        { "label": "Redraw hero grids", "status": "completed", "group": "Rework" },
        { "label": "Extend contact sheet", "status": "in_progress" },
    ] })
}

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let record = ControlledFunction::new(
        "{{run_id}}::record",
        "Record one integration fixture value.",
    )
    .request_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "properties": { "value": { "type": "string" } },
        "required": ["value"]
    }))
    .returns_text("recorded");
    let request = |messages: Request| {
        messages
            .turn_request()
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .tools_exact_after_controls([TODO], [record.tool()])
    };

    Scenario::new(
        ID,
        "todo-write-update-status",
        "harness::todo is offered beside an allow list that does not name it; two calls write \
         and replace the session's list, and harness::status returns the second one.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-056")
            .allow_function(&record),
    )
    .function(record.clone())
    .generation(
        Generation::new(1)
            .expect(request(
                Request::new().messages_exact([Message::user(MESSAGE)]),
            ))
            .respond(Response::function_call_raw(
                "call-todo-1",
                TODO,
                first_list(),
                8,
                6,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(request(
                Request::new().messages_subset([Message::user(MESSAGE)]),
            ))
            .respond(Response::function_call_raw(
                "call-todo-2",
                TODO,
                second_list(),
                8,
                6,
            )),
    )
    .generation(
        Generation::new(3)
            .expect(request(
                Request::new().messages_subset([Message::user(MESSAGE)]),
            ))
            .respond(Response::text(REPLY, 12, 4)),
    )
    .verify(|run| {
        anyhow::ensure!(
            run.generations_consumed == 3,
            "expected three router calls, got {}",
            run.generations_consumed
        );
        let results = run.function_results(TODO);
        anyhow::ensure!(
            results.len() == 2,
            "expected two harness::todo results, got {}",
            results.len()
        );
        for result in &results {
            anyhow::ensure!(
                result["is_error"] == json!(false),
                "a harness::todo call failed: {result}"
            );
        }
        let first = message_text(results[0]);
        anyhow::ensure!(
            first.contains("In progress: Redraw hero grids."),
            "the first result does not name the folded label: {first}"
        );
        let todo = &run.status["todo"];
        anyhow::ensure!(
            todo["items"] == second_list()["items"],
            "harness::status does not hold the second list: {todo}"
        );
        anyhow::ensure!(
            todo["updated_at_ms"].is_u64(),
            "updated_at_ms is not an integer: {todo}"
        );
        run.expect_target_calls(0)?;
        run.expect_assistant_texts([REPLY])
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_two_list_calls_then_a_reply() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.script.generations.len(), 3);
        let script = serde_json::to_string(&fixture.script.generations).unwrap();
        assert!(script.contains("call-todo-1"), "{script}");
        assert!(script.contains("call-todo-2"), "{script}");
        assert!(script.contains("Redraw\\nhero grids"), "{script}");
        assert_eq!(
            second_list()["items"][0]["label"],
            json!("Redraw hero grids")
        );
    }
}
