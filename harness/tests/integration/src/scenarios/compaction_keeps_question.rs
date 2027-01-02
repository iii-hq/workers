//! INT-080 — a forced compaction keeps the person's last question, whatever
//! the harness told the model after it.
//!
//! Turn 2's question is the first whose language can be told, so the harness
//! logs a notice right behind it (the session context changed), a user
//! message to the model. The compaction must not take that notice for the
//! start of the last exchange: its summary covers turn 1 alone, and turn 3
//! sends the question, the notice and the answer as turn 2 had them. The
//! scripts match without the notice, which the router leaves out of its
//! comparison; `verify` reads the requests as they were sent.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;
use crate::scripted_router::without_today;

const ID: &str = "INT-080";
const FIRST: &str = "Ready?";
const FIRST_TEXT: &str = "ready";
const QUESTION: &str = "Please read the release plan once more and tell me which of its steps the team has not finished yet.";
const ANSWER: &str = "only the last step";
const NEXT: &str = "Thanks.";
const NEXT_TEXT: &str = "you are welcome";
const SUMMARY: &str = "The person asked whether the agent was ready, and it was.";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let send = |turn: usize, message: &str| {
        json!({
            "session_id": "{{session_id}}",
            "message": message,
            "idempotency_key": format!("{{{{run_id}}}}:integration-080-{turn}")
        })
    };
    let request = || {
        Request::new()
            .turn_request_step(0)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .without_tools()
    };

    Scenario::new(
        ID,
        "compaction-keeps-question",
        "A forced compaction keeps the last question although the harness logged a notice after it: only the turn before is summarised, and the next request has the question, the notice and the answer as they were sent.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(FIRST)
            .idempotency_key("{{run_id}}:integration-080")
            .without_functions(),
    )
    .terminal_turns(3)
    // The compaction is a call of its own, with no turn and so no trace.
    .expect_traces(3)
    .probe_after(1, "harness::send", send(2, QUESTION))
    .probe_after_matching(
        2,
        "harness::compact",
        json!({ "session_id": "{{session_id}}", "force": true }),
        json!({ "status": "ok" }),
    )
    .probe_after(2, "harness::send", send(3, NEXT))
    .generation(
        Generation::new(1)
            .expect(request().messages_exact([Message::user(FIRST)]))
            .respond(Response::text(FIRST_TEXT, 12, 2)),
    )
    .generation(
        Generation::new(2)
            .expect(request().messages_subset([
                Message::user(FIRST),
                json!({ "role": "assistant" }),
                Message::user(QUESTION),
            ]))
            .respond(Response::text(ANSWER, 40, 5)),
    )
    .generation(
        Generation::new(3)
            .expect(Request::summary())
            .respond(Response::text(SUMMARY, 40, 12)),
    )
    .generation(
        Generation::new(4)
            .expect(
                request()
                    .system_prompt_regex(&format!("(?s).+{SUMMARY}"))
                    .messages_subset([
                        Message::user(QUESTION),
                        json!({ "role": "assistant" }),
                        Message::user(NEXT),
                    ]),
            )
            .respond(Response::text(NEXT_TEXT, 20, 4)),
    )
    .verify(|run| {
        run.expect_assistant_texts([FIRST_TEXT, ANSWER, NEXT_TEXT])?;
        run.expect_no_duplicate_messages()?;
        run.expect_request_fingerprints()?;
        let requests = run.step_zero_requests();
        let (before, after) = (
            without_today(&requests[1]["messages"]),
            without_today(&requests[2]["messages"]),
        );
        let texts: Vec<&str> = after
            .iter()
            .filter_map(|message| message["content"][0]["text"].as_str())
            .collect();
        anyhow::ensure!(
            matches!(texts[..], [question, notice, answer, next]
                if question == QUESTION && notice.starts_with("NOTE: the session context changed")
                    && answer == ANSWER && next == NEXT),
            "turn 3 sent {texts:?}"
        );
        for kept in 0..2 {
            anyhow::ensure!(
                after[kept] == before[kept + 2],
                "the compaction changed what it kept: {}",
                after[kept]
            );
        }
        let calls = run.router_evidence["calls"].as_array();
        let heads: Vec<&str> = calls
            .into_iter()
            .flatten()
            .filter_map(|call| call["request"]["messages"][0]["content"][0]["text"].as_str())
            .filter(|text| text.contains("<conversation>"))
            .collect();
        anyhow::ensure!(
            matches!(heads[..], [head] if head.contains(FIRST_TEXT) && !head.contains(QUESTION)),
            "the summariser was given {heads:?}"
        );
        Ok(())
    })
    .build()
}
