//! INT-064 — `harness::ask::secret` without a `secrets` worker opens no card.
//!
//! Nothing in the stack could take what the person types. The first call also
//! carries a value of its own: it is refused for that, without the refusal
//! repeating it. The second is a proper request and is refused because there is
//! nothing to take the secret. Neither ends the turn, no question is left open,
//! and the agent is told not to ask in the chat.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const ASK: &str = "harness::ask::secret";
const MESSAGE: &str = "Publish the package.";
const BLOCKED: &str = "blocked: the package registry needs a token";
const MADE_UP: &str = "made-up-value-one-two-three";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let request = json!({
        "label": "registry token",
        "reason": "To publish the package.",
        "command": { "command": "npm", "args": ["publish"], "cwd": "/work/app" },
        "fields": [{ "name": "NPM_TOKEN", "label": "Token" }]
    });
    let mut with_value = request.clone();
    with_value["value"] = json!(MADE_UP);
    let refused =
        |id: &str| json!({ "role": "function_result", "function_call_id": id, "is_error": true });
    let called = |id: &str| {
        json!({
            "role": "assistant",
            "content": [{ "type": "function_call", "id": id, "function_id": ASK }]
        })
    };
    // Subset arrays are positional prefixes of the full conversation.
    let history = [
        Message::user(MESSAGE),
        called("call-value"),
        refused("call-value"),
        called("call-ask"),
        refused("call-ask"),
    ];
    let step = |step: u64, messages: usize| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .messages_subset(history[..messages].iter().cloned())
            .tools_subset([])
    };

    Scenario::new(
        "INT-064",
        "ask-secret-unavailable",
        "A request for a secret that nothing could save opens no card, and one that carries a \
         value is refused without repeating it.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-064")
            .allow_id(ASK),
    )
    .generation(
        Generation::new(1)
            .expect(step(0, 1))
            .respond(Response::function_call_raw(
                "call-value",
                ASK,
                with_value,
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(step(1, 3))
            .respond(Response::function_call_raw("call-ask", ASK, request, 12, 4)),
    )
    .generation(
        Generation::new(3)
            .expect(step(2, 5))
            .respond(Response::text(BLOCKED, 16, 3)),
    )
    .verify(|run| {
        run.expect_assistant_texts([BLOCKED])?;
        run.expect_no_duplicate_messages()?;
        let results = run.function_results(ASK);
        anyhow::ensure!(results.len() == 2, "two refusals, got {}", results.len());
        let text = |result: &Value| result["content"].to_string();
        anyhow::ensure!(
            text(results[0]).contains("unknown field"),
            "the value's field is refused: {}",
            results[0]
        );
        anyhow::ensure!(
            !results[0].to_string().contains(MADE_UP),
            "the refusal repeats the value: {}",
            results[0]
        );
        anyhow::ensure!(
            text(results[1]).contains("cannot be asked for here")
                && text(results[1]).contains("Do not ask for it in the chat"),
            "the agent must learn that it cannot ask here: {}",
            results[1]
        );
        anyhow::ensure!(
            run.status["open_asks"] == 0,
            "no question is open: {}",
            run.status
        );
        Ok(())
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_two_refused_requests_and_a_reply() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 3);
        let script = serde_json::to_string(&fixture.script.generations[0]).unwrap();
        assert!(script.contains(MADE_UP), "{script}");
    }
}
