//! UI-012 — a page that goes away in the middle of a send or of an edit in the
//! queue loses nothing, and nothing is sent twice.
//!
//! Driven by Playwright (`ade/web/e2e/kept-over-a-reload.spec.ts`). The first
//! generation stands still until the spec answers `LET_GO`, a function it
//! registers itself, so the queue waits for as long as the browser needs. The
//! second request must hold the words of the edit that a reload brought back,
//! and nothing of the message it brought back into the message box. The third is
//! a message whose answer never reached the page.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::{GATE_ACTION, ScenarioFixture};

const MESSAGE: &str = "Start on the orchard.";
const EDITED: &str = "The ripe berries";
const LOST_ANSWER: &str = "And the pears";
const TEXTS: [&str; 3] = ["orchard started", "berries picked", "pears picked"];
const GATE: &str = "kept-over-a-reload";
const LET_GO: &str = "console-e2e::let-go";

/// The turn's step `step`. Which prompt and tools it has is for other scenarios.
fn request(step: u64) -> Request {
    Request::new()
        .turn_request_step(step)
        .system_prompt_regex(".")
        .tools_subset([])
}

pub(super) fn scenario() -> ScenarioFixture {
    Scenario::new(
        "UI-012",
        "console-kept-over-a-reload",
        "The Console reloads while a queued message is edited, while a file uploads and while a \
         send has no answer yet: the edit and the unsent message come back, and what arrived is \
         not sent again.",
        ScenarioDriver::Playground,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:ui-012")
            .without_functions(),
    )
    .probe_after(
        0,
        GATE_ACTION,
        json!({ "gate": GATE, "call": { "function_id": LET_GO, "payload": {} } }),
    )
    .terminal_turns(2)
    .generation(
        Generation::new(1)
            .expect(request(0).messages_exact([Message::user(MESSAGE)]))
            .gate(GATE)
            .respond(Response::text(TEXTS[0], 10, 3)),
    )
    .generation(
        Generation::new(2)
            .expect(request(1).messages_subset([
                Message::user(MESSAGE),
                json!({ "role": "assistant" }),
                Message::user(EDITED),
            ]))
            .respond(Response::text(TEXTS[1], 14, 3)),
    )
    .generation(
        Generation::new(3)
            .expect(request(0).messages_subset([
                Message::user(MESSAGE),
                json!({ "role": "assistant" }),
                Message::user(EDITED),
                json!({ "role": "assistant" }),
                Message::user(LOST_ANSWER),
            ]))
            .respond(Response::text(TEXTS[2], 18, 3)),
    )
    // The page is loaded four times while the run waits.
    .scenario_timeout_ms(120_000)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts(TEXTS)?;
    run.expect_no_duplicate_messages()?;
    let said = run
        .transcript
        .iter()
        .filter_map(|item| item.get("message"))
        .filter(|message| message["role"] == "user")
        .map(message_text)
        .collect::<Vec<_>>();
    anyhow::ensure!(
        said == [MESSAGE, EDITED, LOST_ANSWER],
        "each message goes out once, as it was last written: {said:?}"
    );
    Ok(())
}
