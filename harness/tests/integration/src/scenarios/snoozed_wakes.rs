//! INT-091 — a snoozed conversation comes back by itself when it needs the
//! person.
//!
//! The run holds the model's only answer at a gate, puts the conversation to
//! sleep through the real `session::snooze`, and lets the model go on. It asks
//! the person something: the harness ends the snooze with `session::unsnooze`,
//! and nobody else does. Both changes reach whoever observes
//! `session::on-meta-updated`; the second one no longer carries
//! `metadata.snoozed`, which is what the lists go by.
//!
//! The snooze has no `until`, so no time that came can explain the wake.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;

const ASK: &str = "harness::ask";
const SNOOZE: &str = "session::snooze";
const ON_META_UPDATED: &str = "session::on-meta-updated";
const GATE: &str = "asleep-hold";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-091";
    const MESSAGE: &str = "Ask me which approach to take.";

    let model = Model::scripted("fixture-model");
    let record =
        ControlledFunction::new("{{run_id}}::record", "Record a change of the conversation.")
            .request_schema(json!({ "type": "object" }))
            .returns_text("recorded");
    let arguments = json!({ "questions": [ {
        "header": "Approach",
        "question": "Which approach should I take?",
        "options": [ { "label": "The small one" }, { "label": "The thorough one" } ]
    } ] });

    Scenario::new(
        ID,
        "snoozed-wakes",
        "A snoozed conversation whose agent asks the person something is awake again: the harness \
         ends the snooze through session::unsnooze.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-091")
            .allow_id(ASK),
    )
    .function(record.clone())
    // It takes no args; the run has no other conversation.
    .probe_observe_after(0, ON_META_UPDATED, Value::Null, record.id())
    .call_at_gate_after_parked(0, GATE, SNOOZE, json!({ "session_id": "{{session_id}}" }))
    // Asleep, then awake: the harness wakes it in the background.
    .await_target_calls(2)
    // Neither the observer nor the snooze makes a turn.
    .expect_traces(1)
    .generation(
        Generation::new(1)
            .gate(GATE)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-ask", ASK, arguments, 8, 4,
            )),
    )
    .verify(|run| {
        run.expect_target_calls(2)?;
        let changes: Vec<&Value> = run.target_calls.iter().map(|call| &call["input"]).collect();
        let asleep = |change: &Value| change["metadata"].get("snoozed").is_some();
        anyhow::ensure!(
            changes
                .iter()
                .all(|change| change["session_id"] == run.session_id),
            "a change of another conversation: {changes:?}"
        );
        anyhow::ensure!(
            changes[0]["metadata"]["snoozed"]["at"].is_i64() && asleep(changes[0]),
            "the conversation was not put to sleep first: {changes:?}"
        );
        anyhow::ensure!(
            changes[1]["metadata"].is_object() && !asleep(changes[1]),
            "the question did not wake the conversation: {changes:?}"
        );
        anyhow::ensure!(
            run.status["open_asks"] == 1,
            "the question that woke it must still be open: {}",
            run.status
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_it_to_sleep_while_the_only_answer_is_held() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 1);
        assert_eq!(fixture.await_target_calls, Some(2));
        assert_eq!(fixture.expected_traces(), 1);
        assert_eq!(fixture.probe_actions.len(), 2);
        assert_eq!(fixture.probe_actions[1].payload["gate"], GATE);
        assert_eq!(
            fixture.probe_actions[1].payload["call"]["function_id"],
            SNOOZE
        );
    }
}
