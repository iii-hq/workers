//! INT-051 — an observer of a plain function never receives another
//! session's calls of it.
//!
//! Every harness session's calls leave on the harness's one connection, so an
//! observer once received every session's calls of what it observes,
//! payloads included. Each call the harness makes for a session now names
//! the session in its call metadata, and delivery keeps a call for that
//! session and its ancestors.
//!
//! The session observes `{{run_id}}::record` with a standing notify binding.
//! A setup call stores a second session's turn record (a stranger: no parent,
//! a policy that allows the record function). After the observe turn the probe
//! calls the record function through `harness::function::call` first for the
//! stranger, then for the session itself: only the session's own call notifies
//! it, once. A leak shows as a second notification, a second
//! `observer_fired` record, or an unscripted turn.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const FUNCTION_CALL: &str = "harness::function::call";
const STRANGER: &str = "{{run_id}}-stranger";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-051";
    const MESSAGE: &str = "Watch the record function.";

    let model = Model::scripted("fixture-model");
    let record = ControlledFunction::new("{{run_id}}::record", "Record one value.")
        .request_schema(json!({
            "type": "object",
            "additionalProperties": false,
            "properties": { "value": { "type": "string" } },
            "required": ["value"]
        }))
        .returns_text("recorded");
    let call_for = |session: &str, value: &str| {
        json!({
            "session_id": session,
            "call": {
                "id": format!("call-{value}"),
                "function_id": record.id(),
                "arguments": { "value": value }
            }
        })
    };

    Scenario::new(
        ID,
        "cross-session-isolation",
        "An observer of a plain function notifies its session on its own session's call of it, never by \
         another session's.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-051")
            .allow_id(OBSERVE)
            .allow_function(&record),
    )
    .setup_call(
        "state::set",
        json!({
            "scope": "harness_turn",
            "key": STRANGER,
            "value": {
                "turn_id": "t-stranger", "session_id": STRANGER, "status": "completed",
                "step": 0, "turn_count": 1, "depth": 0,
                "options": {
                    "model": "fixture-model", "max_turns": 4,
                    "functions": { "allow": [record.id()] }
                },
                "created_at": 1, "updated_at": 1
            }
        }),
        json!({}),
    )
    // The observe turn, then one notified turn: the session's own call.
    .terminal_turn_statuses(["completed", "completed"])
    // Probe calls trip no turn of their own; only the notification adds a trace.
    .expect_traces(2)
    .probe_after(1, FUNCTION_CALL, call_for(STRANGER, "stranger"))
    .probe_after(1, FUNCTION_CALL, call_for("{{session_id}}", "own"))
    .function(record.clone())
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::function_call_raw(
                "call-observe",
                OBSERVE,
                json!({ "function_id": record.id(), "once": false, "label": "record" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-observe", "function_id": OBSERVE }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-observe",
                                "is_error": false }),
                    ])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::text("observing", 10, 2)),
    )
    .generation(
        Generation::new(3)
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
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::text("notified", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["observing", "notified"])?;
        let notifications = run
            .transcript
            .iter()
            .filter_map(|item| item.get("message"))
            .filter(|msg| msg.get("role").and_then(Value::as_str) == Some("user"))
            .filter(|msg| msg.to_string().contains("[notification]"))
            .count();
        anyhow::ensure!(
            notifications == 1,
            "only the session's own call may notify it, got {notifications} notifications"
        );
        let fired = run
            .transcript
            .iter()
            .filter(|item| {
                item.get("custom")
                    .and_then(|c| c.get("custom_type"))
                    .and_then(Value::as_str)
                    == Some("observer_fired")
            })
            .count();
        anyhow::ensure!(
            fired == 1,
            "a dropped call writes no observer_fired record, got {fired}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stranger_calls_before_the_session_and_both_after_the_arm_turn() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 2);
        assert_eq!(fixture.expected_traces(), 2);
        assert_eq!(fixture.setup_calls.len(), 1);
        let sessions: Vec<&str> = fixture
            .probe_actions
            .iter()
            .map(|p| {
                assert_eq!(p.after_turns, 1);
                assert_eq!(p.function_id, FUNCTION_CALL);
                p.payload["session_id"].as_str().unwrap()
            })
            .collect();
        assert_eq!(sessions, [STRANGER, "{{session_id}}"]);
    }
}
