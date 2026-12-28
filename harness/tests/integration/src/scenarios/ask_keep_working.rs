//! INT-063 — a `harness::ask` with `keep_working` leaves the turn running.
//!
//! The turn that asks goes on to a generation the router holds. The person
//! answers meanwhile, so the answer waits in the running turn's queue, and the
//! generation after the held one reads it as step 2 of the same turn. That step
//! asks a second question, and the turn ends with it open: the session then
//! reads "awaiting answer", and the second answer starts one new turn.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::message_text;
use crate::fixtures::{GATE_ACTION, ScenarioFixture};

const ASK: &str = "harness::ask";
const ANSWER: &str = "harness::ask::answer";
const GATE: &str = "ask-keep-working-held";
const FIRST_ASK: &str = "call-ask-1";
const SECOND_ASK: &str = "call-ask-2";
const INITIAL: &str = "Ask what you need to know, and keep working meanwhile.";
const STARTED: &str = "independent checks started";
const DONE: &str = "nothing is left without the second answer";
const FINAL: &str = "both answers received";
const FIRST_ANSWER: &str = "Approach: Continue";
const SECOND_ANSWER: &str = "Runner: Shared";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let ask = |header: &str, options: [&str; 2]| {
        json!({
            "keep_working": true,
            "questions": [{
                "header": header,
                "question": "Which one?",
                "options": options.map(|label| json!({ "label": label }))
            }]
        })
    };
    let answer = |question_id: &str, header: &str, choice: &str| {
        json!({
            "session_id": "{{session_id}}",
            "question_id": question_id,
            "answers": [{ "header": header, "choice": choice }],
            "by": { "channel": "chat" }
        })
    };
    let asked = |id: &str| {
        json!({
            "role": "assistant",
            "content": [{ "type": "function_call", "id": id, "function_id": ASK }]
        })
    };
    let shown = |id: &str| {
        json!({
            "role": "function_result", "function_call_id": id, "is_error": false,
            "details": { "question_id": id, "keep_working": true }
        })
    };
    // Subset arrays are positional prefixes of the full conversation.
    let history = [
        Message::user(INITIAL),
        asked(FIRST_ASK),
        shown(FIRST_ASK),
        Message::assistant_text(STARTED, &model, 10, 2),
        Message::user(FIRST_ANSWER),
        asked(SECOND_ASK),
        shown(SECOND_ASK),
        Message::assistant_text(DONE, &model, 20, 3),
        Message::user(SECOND_ANSWER),
    ];
    let step = |step: u64, messages: usize| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .messages_subset(history[..messages].iter().cloned())
            .tools_subset([])
    };

    Scenario::new(
        "INT-063",
        "ask-keep-working",
        "An ask with keep_working leaves the turn running: an answer joins it, and one that \
         comes after it ended starts a new turn.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(INITIAL)
            .idempotency_key("{{run_id}}:integration-060")
            .allow_id(ASK),
    )
    .terminal_turns(2)
    // The first answer joins the first turn, so it has no trace of its own.
    .expect_traces(2)
    // At no completion: once the second generation is held.
    .probe_after(
        0,
        GATE_ACTION,
        json!({
            "gate": GATE,
            "call": {
                "function_id": ANSWER,
                "payload": answer(FIRST_ASK, "Approach", "Continue")
            }
        }),
    )
    .probe_after_matching(
        1,
        "harness::ask::list",
        json!({ "session_id": "{{session_id}}" }),
        json!({
            "entries": [
                { "question_id": FIRST_ASK, "state": "answered", "answer_text": FIRST_ANSWER },
                { "question_id": SECOND_ASK, "state": "open", "keep_working": true }
            ]
        }),
    )
    .probe_after_matching(
        1,
        "harness::status",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "status": "completed", "open_asks": 1 }),
    )
    .probe_after_matching(
        1,
        "session::get",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "meta": { "status": "done", "status_reason": "awaiting answer" } }),
    )
    .probe_after_matching(
        1,
        ANSWER,
        answer(SECOND_ASK, "Runner", "Shared"),
        json!({ "state": "answered", "answer_text": SECOND_ANSWER }),
    )
    .generation(
        Generation::new(1)
            .expect(step(0, 1))
            .respond(Response::function_call_raw(
                FIRST_ASK,
                ASK,
                ask("Approach", ["Continue", "Pause"]),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(step(1, 3))
            .gate(GATE)
            .respond(Response::text(STARTED, 10, 2)),
    )
    .generation(
        Generation::new(3)
            .expect(step(2, 5))
            .respond(Response::function_call_raw(
                SECOND_ASK,
                ASK,
                ask("Runner", ["Shared", "Own"]),
                16,
                4,
            )),
    )
    .generation(
        Generation::new(4)
            .expect(step(3, 7))
            .respond(Response::text(DONE, 20, 3)),
    )
    .generation(
        Generation::new(5)
            .expect(step(0, 9))
            .respond(Response::text(FINAL, 24, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts([STARTED, DONE, FINAL])?;
        run.expect_message_counts(3, 5, 2)?;
        run.expect_no_duplicate_messages()?;
        let messages = |role: &'static str| {
            run.transcript
                .iter()
                .filter(|item| item["origin"]["skill_update"] != true)
                .filter(move |item| item["message"]["role"] == role)
        };
        let said: Vec<String> = messages("user")
            .map(|item| message_text(&item["message"]))
            .collect();
        anyhow::ensure!(
            said == [INITIAL, FIRST_ANSWER, SECOND_ANSWER],
            "each answer must arrive once, as the person's message: {said:?}"
        );
        let turns: Vec<&Value> = messages("assistant")
            .map(|item| &item["origin"]["turn_id"])
            .collect();
        anyhow::ensure!(
            turns[0].is_string()
                && turns[..4].iter().all(|turn| *turn == turns[0])
                && turns[4] != turns[0],
            "the first answer must join the turn, the second start one: {turns:?}"
        );
        anyhow::ensure!(
            run.status["open_asks"] == 0,
            "no question is open at the end: {}",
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
    fn fixture_answers_at_the_gate_and_again_after_the_turn() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.slug, "ask-keep-working");
        assert_eq!(fixture.expected_terminal_turns, 2);
        assert_eq!(fixture.expected_traces(), 2);
        assert_eq!(fixture.script.generations.len(), 5);
        assert_eq!(fixture.probe_actions.len(), 5);
        assert_eq!(fixture.probe_actions[0].function_id, GATE_ACTION);
        assert_eq!(fixture.probe_actions[0].after_turns, 0);
        assert_eq!(fixture.probe_actions[4].function_id, ANSWER);
    }
}
