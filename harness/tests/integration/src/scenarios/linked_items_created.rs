//! INT-062 — a pull request the agent opens in a shell is linked to its chat
//! by itself, over the real engine and the real session worker: the harness
//! observes the results in every transcript with a filter only the engine
//! applies, and reads the command from the transcript.
//!
//! `shell::exec` is a stand-in that prints what `gh` does. The controlled
//! function observes the chat's metadata, before the first generation answers;
//! the last one is held until it was told of a link. So the link was there
//! while the turn still ran.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::{GATE_ACTION, OBSERVE_ACTION, ScenarioFixture};

const ID: &str = "INT-062";
const MESSAGE: &str = "Open a pull request for the till.";
const REPLY: &str = "The pull request is open.";
const EXEC: &str = "shell::exec";
const LINKS: &str = "harness::links";
const WATCHER: &str = "{{run_id}}::linked";
const PULL: &str = "https://github.com/acme/shop/pull/482";
const START: &str = "watching";
const LINKED: &str = "linked";

pub(super) fn scenario() -> ScenarioFixture {
    let request = |messages: Request| {
        messages
            .turn_request()
            .system_prompt_regex("(?s).+")
            .tools_subset([])
    };
    let watcher = ControlledFunction::new(WATCHER, "Hear that something was linked.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "ok": true }));
    Scenario::new(
        ID,
        "linked-items-created",
        "The pull request that the agent's gh pr create printed is linked to its chat as created, \
         while the turn still runs.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .stand_in_function(
        EXEC,
        json!({ "exit_code": 0, "stdout": format!("{PULL}\n"), "stderr": "", "duration_ms": 5,
                "timed_out": false, "stdout_truncated": false, "stderr_truncated": false,
                "output_open": false }),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-062")
            .allow_id(EXEC),
    )
    .function(watcher)
    .expect_traces(1)
    .probe_after(
        0,
        OBSERVE_ACTION,
        json!({
            "function_id": "session::on-meta-updated",
            "filters": {
                "input.session_id": { "$eq": "{{session_id}}" },
                "input.metadata.linked_items": { "$exists": true }
            },
            "target": WATCHER
        }),
    )
    .probe_after(0, GATE_ACTION, json!({ "gate": START }))
    .probe_after_target_calls(1, GATE_ACTION, json!({ "gate": LINKED }))
    .probe_after_matching(
        1,
        LINKS,
        json!({ "session_id": "{{session_id}}" }),
        json!({ "items": [{ "url": PULL, "source": "created" }] }),
    )
    .generation(
        Generation::new(1)
            .expect(request(
                Request::new().messages_exact([Message::user(MESSAGE)]),
            ))
            .gate(START)
            .respond(Response::function_call_raw(
                "call-1",
                EXEC,
                json!({ "command": "gh", "args": ["pr", "create", "--title", "Fix the till"] }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(request(
                Request::new().messages_subset([Message::user(MESSAGE)]),
            ))
            .gate(LINKED)
            .respond(Response::text(REPLY, 12, 3)),
    )
    .verify(|run| {
        run.expect_assistant_texts([REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chat_is_watched_before_the_first_answer() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.stand_in_functions.len(), 1);
        let steps: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| {
                (
                    action.function_id.as_str(),
                    action.after_turns,
                    action.after_target_calls,
                )
            })
            .collect();
        assert_eq!(
            steps,
            [
                (OBSERVE_ACTION, 0, None),
                (GATE_ACTION, 0, None),
                (GATE_ACTION, 0, Some(1)),
                (LINKS, 1, None)
            ]
        );
    }
}
