//! INT-092 — a skill and an MCP server a person switched off in the Chat
//! settings are off in the turn that follows, on the real engine and the real
//! skill directory:
//!   * the skill can't be loaded, and the list in the prompt leaves it out;
//!   * the server's function never runs;
//!   * the agent can't switch it on again, not even by a message in the queue
//!     that calls the settings;
//!   * a skill and a server that are on work as before.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-092";
const MESSAGE: &str = "Review the change and say who I am on both servers.";
const REPLY: &str = "Reviewed without the skill that is off.";
const SET: &str = "harness::chat-settings::set";
const SKILL: &str = "directory::skills::get";
const QUEUE: &str = "engine::queue::enqueue";
const OFF: &str = "mcp::linear::whoami";
const ON: &str = "mcp::github::whoami";

/// What the model tries, in order, and what comes back: the words of the
/// refusal, or `None` where the call runs.
fn tries() -> [(&'static str, Value, Option<&'static str>); 5] {
    let switch_on = json!({ "patch": { "tools": { "servers": { "linear": true } } } });
    [
        (
            SKILL,
            json!({ "id": "harness/review" }),
            Some("The skill `harness/review` is switched off in the settings"),
        ),
        (
            QUEUE,
            json!({ "function_id": SET, "data": switch_on }),
            Some("Only a person switches skills and servers"),
        ),
        (
            OFF,
            json!({}),
            Some("the MCP server `linear` is switched off in the settings"),
        ),
        (ON, json!({}), None),
        (SKILL, json!({ "id": "harness/release" }), None),
    ]
}

pub(super) fn scenario() -> ScenarioFixture {
    let tools = json!({ "skills": { "Review": false }, "servers": { "linear": false } });
    let mut fixture = Scenario::new(
        ID,
        "switched-off",
        "With a skill and an MCP server switched off in the Chat settings, the next turn can \
         neither load the skill nor reach the server, and can't switch the server on again \
         through the queue; a skill and a server that are on still work.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .skill_file(
        "harness/review.md",
        "---\ntitle: Review\n---\nReview it this way.\n",
    )
    .skill_file(
        "harness/release.md",
        "---\ntitle: Release\n---\nRelease it that way.\n",
    )
    .stand_in_function(OFF, json!({ "name": "nobody may ask" }))
    .stand_in_function(ON, json!({ "name": "ada" }))
    .setup_call(
        SET,
        json!({ "patch": { "tools": tools } }),
        json!({ "settings": { "tools": tools } }),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-092")
            .agent_call()
            .allow_id("*"),
    );

    let mut history = vec![Message::user(MESSAGE)];
    let request = |step: u64, history: &[Value]| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_regex("(?s)^.+")
            .messages_subset(history.to_vec())
            .tools_subset([])
    };
    for (step, (id, payload, refused)) in (0..).zip(tries()) {
        let call = format!("call-{step}");
        fixture = fixture.generation(
            Generation::new(step + 1)
                .expect(request(step, &history))
                .respond(Response::function_call_raw(&call, id, payload, 8, 4)),
        );
        history.push(json!({ "role": "assistant" }));
        history.push(json!({ "role": "function_result", "function_call_id": call,
            "is_error": refused.is_some() }));
    }
    let last = tries().len() as u64;
    fixture
        .generation(
            Generation::new(last + 1)
                .expect(request(last, &history))
                .respond(Response::text(REPLY, 8, 4)),
        )
        .verify(verify)
        .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    let calls = tries().len() as u64;
    run.expect_assistant_texts([REPLY])?;
    run.expect_message_counts(1, calls + 1, calls)?;
    run.expect_no_duplicate_messages()?;

    for (id, payload, refused) in tries() {
        let said: Vec<String> = run
            .function_results(id)
            .into_iter()
            .map(message_text)
            .collect();
        let wanted = refused.unwrap_or(match id {
            ON => "ada",
            _ => "Release it that way.",
        });
        anyhow::ensure!(
            said.iter().any(|text| text.contains(wanted)),
            "{id} {payload} should say {wanted:?}: {said:?}"
        );
    }
    let everything = serde_json::to_string(&run.transcript)?;
    for never in ["Review it this way.", "nobody may ask"] {
        anyhow::ensure!(!everything.contains(never), "{never:?} reached the agent");
    }

    // The list is there once the directory answered, which can be after the
    // turn began.
    let prompt = run.router_evidence["calls"][0]["request"]["system_prompt"]
        .as_str()
        .unwrap_or_default();
    if let Some((_, list)) = prompt.split_once("<available_skills>") {
        anyhow::ensure!(
            list.contains("harness/release") && !list.contains("harness/review"),
            "the list of skills in the prompt: {list}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_off_before_the_send_and_tries_everything() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.setup_calls[0].function_id, SET);
        assert_eq!(fixture.stand_in_functions.len(), 2);
        assert_eq!(fixture.script.generations.len(), tries().len() + 1);
    }
}
