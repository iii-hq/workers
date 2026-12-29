//! UI-081 — one question to two models, each in a chat and a git worktree of
//! its own.
//!
//! Driven by Playwright (`ade/web/e2e/several-models.spec.ts`), which makes the
//! repository, chooses both models in the picker of a new chat and sends once.
//! Only the models are scripted: the real `ide` worker makes the worktrees, and
//! the real `approval-gate` keeps the mode of every chat. The gate's mode for new
//! chats is Full, the person's is Manual.

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const ID: &str = "UI-081";
const MESSAGE: &str = "Which of you is better?";
/// The scenario's own model and the other one, with what each answers.
const FIRST: (&str, &str) = ("fixture-model", "The first is.");
const SECOND: (&str, &str) = ("second-model", "The second is.");

pub(super) fn scenario() -> ScenarioFixture {
    let answer = |ordinal: u64, (model, text): (&str, &str)| {
        Generation::new(ordinal)
            .by(Model::scripted(model))
            .expect(
                Request::new()
                    .turn_request_step(0)
                    // The runtime context names the worktree.
                    .system_prompt_regex("(?s).+")
                    .messages_subset([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::text(text, 9, 3))
    };
    Scenario::new(
        ID,
        "console-several-models",
        "One question that the Console sends to two models starts a chat for each, in a git \
         worktree of its own, both from one commit and in the permission mode of the chat it was \
         written in; in a folder without git none starts.",
        ScenarioDriver::Playground,
        Model::scripted(FIRST.0),
    )
    .other_model(Model::scripted(SECOND.0))
    .shell()
    .approval_gate()
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:ui-081")
            .without_functions(),
    )
    .generation(answer(1, FIRST))
    .generation(answer(2, SECOND))
    // Both chats start at once: whichever asks first gets its own answer.
    .match_any_dispatch()
    // The browser makes the repository and walks through two folders; Playwright
    // bounds each of its steps, and the test, by itself.
    .scenario_timeout_ms(120_000)
    // The chats are the Console's own and the run's gets no turn, so this never
    // runs under Playwright, whose expectations are the proof.
    .verify(|run| run.expect_no_duplicate_messages())
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::script::RouterDispatchV1;

    #[test]
    fn scripts_an_answer_for_each_of_the_two_models() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.driver, ScenarioDriver::Playground);
        assert!(fixture.shell && fixture.approval_gate);
        assert_eq!(fixture.script.dispatch, RouterDispatchV1::MatchAny);
        assert_eq!(fixture.script.model.id, FIRST.0);
        let others: Vec<_> = fixture.script.other_models.iter().map(|m| &m.id).collect();
        assert_eq!(others, [SECOND.0]);
        for (generation, (model, text)) in fixture.script.generations.iter().zip([FIRST, SECOND]) {
            let asked = serde_json::to_string(&generation.match_.model).unwrap();
            assert!(asked.contains(model), "{asked}");
            let said = serde_json::to_string(&generation.frames).unwrap();
            assert!(said.contains(text), "{said}");
        }
    }
}
