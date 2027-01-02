//! INT-084 — the context snapshot has the provider's own token counts.
//!
//! What a model call billed is the exact total. Which part of it is the
//! system prompt and which are the functions, the harness asks the provider's
//! counter (`router::count_tokens`), in the background and once for the same
//! content: the first step keeps its estimates, later ones are exact. A
//! stand-in counts one token for four characters of the system prompt, 500 for
//! each function and 7 for the message that every count needs.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{ControlledFunction, Generation, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-084";
const COUNT: &str = "router::count_tokens";
const MESSAGES: [&str; 3] = ["Count this.", "And this.", "And this too."];
const TEXTS: [&str; 3] = ["One.", "Two.", "Three."];
/// What each turn's step billed: more than its prompt and its functions.
const BILLED: u64 = 24_000;
const PER_FUNCTION: u64 = 500;
const PROBE: u64 = 7;

fn count(request: &Value) -> Value {
    let prompt = request["system_prompt"]
        .as_str()
        .map_or(0, |text| text.chars().count() as u64 / 4);
    let functions = request["tools"].as_array().map_or(0, Vec::len) as u64;
    json!({ "tokens": PROBE + prompt + functions * PER_FUNCTION, "estimator": "scripted-counter" })
}

pub(super) fn scenario() -> ScenarioFixture {
    let function = ControlledFunction::new("{{run_id}}::lookup", "Looks something up.")
        .request_schema(json!({ "type": "object" }))
        .returns_text("unused");
    let send = |turn: usize| {
        json!({
            "session_id": "{{session_id}}",
            "message": MESSAGES[turn],
            "idempotency_key": format!("{{{{run_id}}}}:integration-084-{turn}")
        })
    };
    let mut scenario = Scenario::new(
        ID,
        "exact-token-counts",
        "The step after the first one shows the provider's counts in the context snapshot: the \
         billed input as the total, the system prompt and the functions as the provider counts \
         them, and the messages as the rest.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .function(function.clone())
    .stand_in_answering(COUNT, count)
    .send(
        Send::message(MESSAGES[0])
            .idempotency_key("{{run_id}}:integration-084")
            .allow_function(&function),
    )
    .terminal_turns(3)
    .expect_traces(3)
    .probe_after(1, "harness::send", send(1))
    .probe_after(2, "harness::send", send(2));
    for (at, text) in TEXTS.iter().enumerate() {
        scenario = scenario.generation(
            Generation::new(at as u64 + 1)
                .expect(
                    Request::new()
                        .turn_request_step(0)
                        .system_prompt_regex("(?s).+")
                        .messages_subset([json!({ "role": "user" })])
                        .tools_subset([json!({ "name": super::dsl::TODO })]),
                )
                .respond(Response::text(text, BILLED, 9)),
        );
    }
    scenario.verify(verify).build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts(TEXTS)?;
    let requests = run.step_zero_requests();
    let last = requests
        .last()
        .ok_or_else(|| anyhow::anyhow!("no model call"))?;
    let counted = count(last)["tokens"].as_u64().unwrap_or_default() - PROBE;
    let functions = last["tools"].as_array().map_or(0, Vec::len) as u64 * PER_FUNCTION;

    let context = &run.status["context"];
    let of = |path: &str| {
        context["categories"]
            .pointer(path)
            .and_then(Value::as_u64)
            .unwrap_or_default()
    };
    let messages = of("/messages/user")
        + of("/messages/assistant")
        + of("/messages/function_result")
        + of("/messages/custom");
    anyhow::ensure!(
        context["total"] == BILLED
            && context["estimator"] == "scripted-counter"
            && of("/tools") == functions
            && of("/system_prompt") + of("/skills") + of("/summary") == counted - functions
            && messages == BILLED - counted
            && of("/overhead") == 0
            && context["free"]
                == context["usable"]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_sub(BILLED),
        "the snapshot is not the provider's: {context}"
    );
    anyhow::ensure!(
        of("/messages/user") > 0 && of("/messages/assistant") > 0,
        "the messages are not spread over who wrote them: {context}"
    );

    // Each part was counted once, whatever the number of turns.
    let parts: Vec<String> = run
        .stand_in_calls
        .iter()
        .map(|call| format!("{}{}", call.payload["system_prompt"], call.payload["tools"]))
        .collect();
    let mut once = parts.clone();
    once.sort();
    once.dedup();
    anyhow::ensure!(
        parts.len() == once.len() && parts.len() >= 3,
        "{} counts of {} parts",
        parts.len(),
        once.len()
    );
    Ok(())
}
