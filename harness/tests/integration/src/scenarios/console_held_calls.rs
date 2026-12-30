//! UI-013 and UI-014 — a call the approval gate holds, answered on another
//! device and in the Console.
//!
//! Driven by Playwright (`ade/web/e2e/approval-gate.spec.ts`), which starts
//! the real approval-gate beside the stack: with its shipped rules and mode
//! `manual` it holds every call. Each turn calls the controlled `water`
//! function once and waits; Playwright answers with `approval::resolve`
//! (UI-013), then in the Console (the second turn of UI-014, whose call has
//! the id of the first turn's finished one). Without the gate the calls run
//! by themselves and the trace count does not match.
//!
//! `verify` counts what the page cannot see: `water` ran once per approval,
//! each time with its own turn's arguments.

use serde_json::{Value, json};

use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use super::{ScenarioDriver, VerifyFn};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

/// The same in every turn: some models count their calls anew in each.
const CALL_ID: &str = "call_0";
const RESULT: &str = "watered";

struct Turn {
    message: &'static str,
    bed: &'static str,
    reply: &'static str,
}

impl Turn {
    fn arguments(&self) -> Value {
        json!({ "bed": self.bed })
    }
}

static TURNS: [Turn; 2] = [
    Turn {
        message: "Please water the tomatoes in the garden and tell me when it is done.",
        bed: "tomatoes",
        reply: "The tomatoes are watered.",
    },
    Turn {
        message: "Now please water the beans in the garden as well.",
        bed: "beans",
        reply: "The beans are watered.",
    },
];

pub(super) fn scenarios() -> [ScenarioFixture; 2] {
    [
        scenario(
            "UI-013",
            "console-held-call",
            "A call the approval gate holds is approved by another client: it runs once, the turn \
             completes, and the Console shows it once, finished, also after a reload.",
            &TURNS[..1],
            |run| verify(run, &TURNS[..1]),
        ),
        scenario(
            "UI-014",
            "console-held-call-same-id",
            "A second turn's held call has the id of the first turn's finished call: the Console \
             asks for the second one, and each approval runs its own call once.",
            &TURNS,
            |run| verify(run, &TURNS),
        ),
    ]
}

fn scenario(
    id: &str,
    slug: &str,
    description: &str,
    turns: &[Turn],
    verify: VerifyFn,
) -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let water = ControlledFunction::new("{{run_id}}::water", "Water one garden bed.")
        .request_schema(json!({
            "type": "object",
            "additionalProperties": false,
            "properties": { "bed": { "type": "string" } },
            "required": ["bed"]
        }))
        .returns_text(RESULT);
    let request = |step: u64, history: &[Value]| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .messages_exact(history.iter().cloned())
            .tools_exact_after_controls([TODO], [water.tool()])
    };

    let mut scenario = Scenario::new(
        id,
        slug,
        description,
        ScenarioDriver::Playground,
        model.clone(),
    )
    .send(
        Send::message(turns[0].message)
            .idempotency_key(&format!("{{{{run_id}}}}:{}", id.to_ascii_lowercase()))
            .allow_function(&water),
    )
    .function(water.clone())
    .terminal_turns(turns.len())
    // Per turn the send's trace, and the approval's, which runs the call and
    // the rest of the turn.
    .expect_traces(2 * turns.len())
    // Playwright waits for the page between the turns and reloads it after.
    .scenario_timeout_ms(120_000)
    .verify(verify);

    let mut history = Vec::new();
    for (index, turn) in (0u64..).zip(turns) {
        history.push(Message::user(turn.message));
        scenario = scenario.generation(
            Generation::new(2 * index + 1)
                .expect(request(0, &history))
                .respond(Response::function_call(
                    CALL_ID,
                    &water,
                    turn.arguments(),
                    8,
                    4,
                )),
        );
        history.extend([
            Message::function_call(CALL_ID, &water, turn.arguments(), &model, 8, 4),
            Message::function_result(CALL_ID, &water, RESULT),
        ]);
        scenario = scenario.generation(
            Generation::new(2 * index + 2)
                .expect(request(1, &history))
                .respond(Response::text(turn.reply, 18, 5)),
        );
        history.push(Message::assistant_text(turn.reply, &model, 18, 5));
    }
    scenario.build()
}

fn verify(run: &RunEvidence, turns: &[Turn]) -> anyhow::Result<()> {
    let count = turns.len() as u64;
    run.expect_assistant_texts(turns.iter().map(|turn| turn.reply))?;
    run.expect_message_counts(count, 2 * count, count)?;
    run.expect_target_calls(turns.len())?;
    let ran: Vec<_> = run
        .calls("water")
        .into_iter()
        .filter_map(|call| call.payload)
        .collect();
    let approved: Vec<_> = turns.iter().map(Turn::arguments).collect();
    anyhow::ensure!(
        ran == approved,
        "water ran with {ran:?}, approved were {approved:?}"
    );
    run.expect_no_duplicate_messages()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_one_held_call_per_turn_with_the_same_id() {
        for (fixture, turns) in scenarios().iter().zip([1, 2]) {
            fixture.validate().unwrap();
            assert_eq!(fixture.driver, ScenarioDriver::Playground);
            assert_eq!(fixture.expected_terminal_turns, turns);
            assert_eq!(fixture.expected_traces(), 2 * turns);
            assert_eq!(fixture.script.generations.len(), 2 * turns);
            for call in fixture.script.generations.iter().step_by(2) {
                let response = serde_json::to_string(&call.response).unwrap();
                assert!(response.contains(CALL_ID), "{response}");
            }
        }
    }
}
