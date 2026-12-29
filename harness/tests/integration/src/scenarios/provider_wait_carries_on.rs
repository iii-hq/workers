//! INT-099 — a message nobody sits in front of waits for a new sign-in, and its
//! failed answer runs again by itself once somebody has signed in.
//!
//! The send says `options.carry_on`. Its turn fails because the provider wants a
//! new sign-in, so the conversation waits instead of ending there: its completion
//! is not the last one, and `harness::status` and the list of waits say what for.
//! Then llm-router says that the provider is there again. Nobody sends or presses
//! anything: the harness runs the failed answer again, long before the two minutes
//! until its next try are over, and the same user message gets its reply.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;
use crate::types::frames::ErrorKind;

const MESSAGE: &str = "Sort the new issues.";
const REPLY: &str = "Three issues sorted.";
/// llm-router's event, which the scripted router doesn't have.
const PROVIDER_CHANGED: &str = "router::provider::on-changed";
/// When it would try again without the event.
const NEXT_TRY_MS: u64 = 120_000;

fn request() -> Request {
    Request::new()
        .turn_request_step(0)
        .system_prompt_sha256("{{system_prompt_sha256}}")
        .messages_exact([Message::user(MESSAGE)])
        .without_tools()
}

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-099";
    let model = Model::scripted("fixture-model");
    let provider = model.provider.clone();
    Scenario::new(
        ID,
        "provider-wait-carries-on",
        "A message sent with `carry_on` whose provider wants a new sign-in waits, says so, and \
         runs its failed answer again by itself, once, when the provider is there again.",
        ScenarioDriver::Direct,
        model,
    )
    .stand_in_function(
        PROVIDER_CHANGED,
        json!({ "provider": provider, "op": "available" }),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-099")
            .carry_on(),
    )
    .terminal_turn_statuses(["failed", "completed"])
    .parked_completions(1)
    .generation(
        Generation::new(1)
            .expect(request())
            .respond(Response::startup_error(
                "the sign-in ran out",
                ErrorKind::AuthExpired,
            )),
    )
    .probe_after_parked_matching(
        1,
        "harness::status",
        json!({ "session_id": "{{session_id}}" }),
        json!({
            "status": "failed",
            "observing": true,
            "waiting_for_provider": { "reason": "signed_out", "tries": 0 },
        }),
    )
    .probe_after_parked_matching(
        1,
        "harness::usage-limits::list",
        json!({ "session_id": "{{session_id}}" }),
        json!({
            "waits": [],
            "provider_waits": [{ "state": "waiting", "by": "send", "reason": "signed_out" }],
        }),
    )
    .probe_after_parked(1, PROVIDER_CHANGED, json!({}))
    .generation(
        Generation::new(2)
            .expect(request())
            .respond(Response::text(REPLY, 12, 6)),
    )
    // Woken while its last step still ends, it looks again a minute later.
    .scenario_timeout_ms(150_000)
    .expect_traces(2)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([REPLY])?;
    // One user message: the answer is run again, the message is not sent again.
    let (users, _, _) = run.message_counts();
    anyhow::ensure!(users == 1, "expected one user message, found {users}");
    run.expect_no_duplicate_messages()?;
    let errors: Vec<_> = run
        .transcript
        .iter()
        .filter(|item| item["custom"]["custom_type"] == "error")
        .map(|item| &item["custom"]["data"]["code"])
        .collect();
    anyhow::ensure!(
        errors == ["auth_expired"],
        "expected one turn that failed at the sign-in: {errors:?}"
    );
    let asked = run.traces.spans_named("execute router::chat");
    let mut asked_at_ms: Vec<_> = asked
        .iter()
        .map(|span| span.start_time_unix_nano / 1_000_000)
        .collect();
    asked_at_ms.sort_unstable();
    let [first, second] = asked_at_ms[..] else {
        anyhow::bail!("the model was asked {} times", asked_at_ms.len())
    };
    anyhow::ensure!(
        second - first < NEXT_TRY_MS,
        "it waited for its next try, {} ms, not for the sign-in",
        second - first
    );
    anyhow::ensure!(
        run.status["status"] == "completed" && run.status["waiting_for_provider"].is_null(),
        "the conversation still waits: {}",
        run.status
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_send_says_that_nobody_is_there_and_nobody_sends_again() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_turn_statuses, ["failed", "completed"]);
        assert_eq!(fixture.stand_in_functions.len(), 1);
        let actions: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.after_parked, action.function_id.as_str()))
            .collect();
        assert_eq!(
            actions,
            [
                (Some(1), "harness::status"),
                (Some(1), "harness::usage-limits::list"),
                (Some(1), PROVIDER_CHANGED),
            ]
        );
    }
}
