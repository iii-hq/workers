//! INT-052 — a spawned child reports back: the parent spawns a reply-only
//! child and parks on nothing it observes itself; when the child ends, its final
//! reply notifies the parent once, as `[notification] child <name> finished: …`,
//! through one engine activation of the report observer on
//! `harness::child-report`, for the parent.
//!
//! The child is held at a gate until the parent parked, so the report always
//! notifies a parked turn rather than being drained into a running one.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const SPAWN: &str = "harness::spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";
const TASK: &str = "Reply with the number 42.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-052";
    const MESSAGE: &str = "Ask the reader for the number.";

    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "child-report-notifies-parent",
        "A parent that spawns a reply-only child parks on its report and is notified once with \
         the child's final reply.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-052")
            .allow_id(SPAWN),
    )
    .match_any_dispatch()
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    .expect_traces(1)
    .release_gate_after_parked(1, "reader-hold")
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-spawn",
                SPAWN,
                json!({
                    "task": TASK,
                    "session_id": "{{run_id}}-reader",
                    "display": { "name": "Reader" }
                }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user", "content": [{ "type": "text", "text": TASK }] }),
                    ])
                    .tools_subset([]),
            )
            .gate("reader-hold")
            .respond(Response::text("child result 42", 10, 2)),
    )
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("spawned the reader", 10, 2)),
    )
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("the reader says 42", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["spawned the reader", "the reader says 42"])?;
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 1
                && notifications[0].starts_with("[notification] child Reader finished: session ")
                && notifications[0].contains("status=completed")
                && notifications[0].contains("child result 42"),
            "the child's report must notify the parent once with its final reply: {notifications:?}"
        );
        let spawned =
            Value::Array(run.function_results(SPAWN).into_iter().cloned().collect()).to_string();
        anyhow::ensure!(
            spawned.contains("When it ends, its final reply notifies you"),
            "the spawn result must say the reply notifies the parent: {spawned}"
        );
        let fired: Vec<&Value> = run
            .transcript
            .iter()
            .filter(|item| item.pointer("/custom/custom_type") == Some(&json!("observer_fired")))
            .filter_map(|item| item.pointer("/custom/data"))
            .collect();
        anyhow::ensure!(
            fired.len() == 1
                && fired[0]["function_id"] == json!("harness::child-report")
                && fired[0]["observer_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("cr_"))
                && fired[0]["outcome"] == json!("delivered")
                && fired[0]["retired"] == json!(true),
            "one retiring record of the report expected: {fired:?}"
        );
        // The engine itself delivered the report: one observer activation under
        // the execution of `harness::child-report` that named the parent. The
        // harness's catch-up calls the hop in-process and leaves no such span.
        let reports: Vec<_> = run
            .spans_named("execute harness::child-report")
            .into_iter()
            .filter(|span| {
                span.invocation_input()
                    .is_some_and(|input| input["parent_session_id"] == json!(run.session_id))
            })
            .collect();
        let activations: Vec<_> = run
            .spans_named("execute harness::observer::deliver")
            .into_iter()
            .filter(|hop| {
                reports
                    .iter()
                    .any(|report| hop.parent_span_id.as_ref() == Some(&report.span_id))
            })
            .collect();
        anyhow::ensure!(
            activations.len() == 1 && activations[0].status == "ok",
            "one engine activation of the report observer, for the parent: {activations:?}"
        );
        // What it brings is what a worker answered, before any private value
        // is cut out of it: the trace has the hop and not its payloads.
        anyhow::ensure!(
            activations[0].invocation_input().is_none()
                && activations[0].invocation_output().is_none(),
            "the hop's payloads must stay out of the trace: {activations:?}"
        );
        anyhow::ensure!(
            run.status.get("observing").and_then(Value::as_bool) == Some(false),
            "the delivered report must leave the parent no longer observing: {}",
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
    fn fixture_parks_on_the_report_and_releases_the_child_after_the_park() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.expected_traces(), 1);
        assert_eq!(fixture.script.generations.len(), 4);
        assert_eq!(fixture.probe_actions.len(), 1);
        assert_eq!(fixture.probe_actions[0].after_parked, Some(1));
        assert_eq!(
            fixture.probe_actions[0].function_id,
            crate::fixtures::GATE_ACTION
        );
    }
}
