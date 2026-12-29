//! INT-078 — a hook refuses a call that another harness's agent wants to make.
//!
//! Two stand-in harnesses, the real harness and a real observer of
//! `harness::hook::on-pre-call` that names one of them. That one's worker
//! reports a call before its agent runs it (`harness::hook::report`): the
//! hook is asked with the chat's own names and refuses it. The other one's
//! chat has no hook, so its call is let through and nobody is asked.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::evidence_data::RunEvidence;
use crate::fixtures::{OtherHarnessStep as Step, ScenarioFixture};

const ID: &str = "INT-078";
const MESSAGE: &str = "Return the fixture phrase.";
const TEXT: &str = "fixture complete";

const CODE: &str = "stand-in-code";
const REVIEW: &str = "stand-in-review";
const CODE_CHAT: &str = "s_hook_in_code";
const REVIEW_CHAT: &str = "s_hook_in_review";
const TASK: &str = "Push the branch.";
const REASON: &str = "Run the tests before you push.";

fn push(harness: &str) -> Value {
    json!({
        "id": "call-push",
        "function_id": format!("{harness}::Bash"),
        "arguments": { "command": "git push" },
    })
}

pub(super) fn scenario() -> ScenarioFixture {
    let gate = ControlledFunction::new("{{run_id}}::gate", "Refuses every call it is asked about.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "decision": "deny", "reason": REASON }));
    let send = |label, harness, chat| {
        Step::call(
            label,
            "harness::send",
            json!({ "session_id": chat, "harness": harness, "message": TASK }),
        )
    };
    Scenario::new(
        ID,
        "hook-refuses-other-harness",
        "An on-pre-call hook that names another harness refuses a call its agent wants to make, \
         and is not asked for a harness it does not name.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .stand_in_harness(CODE)
    .stand_in_harness(REVIEW)
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-078")
            .without_functions(),
    )
    .function(gate)
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .without_tools(),
            )
            .respond(Response::text(TEXT, 8, 2)),
    )
    .other_harness_steps([
        Step::observe(
            "harness::hook::on-pre-call",
            json!({ "harnesses": [CODE] }),
            "{{run_id}}::gate",
        ),
        send("sent", CODE, CODE_CHAT),
        Step::reports_call("refused", CODE, push(CODE)),
        Step::turn_completes(CODE, "The push was refused."),
        send("sent_there", REVIEW, REVIEW_CHAT),
        Step::reports_call("not_asked", REVIEW, push(REVIEW)),
        Step::turn_completes(REVIEW, "Pushed."),
    ])
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([TEXT])?;
    let expect = |what: &str, actual: &Value, expected: Value| {
        anyhow::ensure!(actual == &expected, "{what}: {actual} != {expected}");
        Ok(())
    };

    let refused = &run.control["refused"];
    expect("a hook covers it", &refused["observed"], json!(true))?;
    // Its worker refuses too when it cannot ask: pre-call hooks fail closed.
    expect("it must agree", &refused["must_answer"], json!(true))?;
    expect("its decision", &refused["decision"], json!("deny"))?;
    let reason = refused["reason"].as_str().unwrap_or_default();
    anyhow::ensure!(reason.contains(REASON), "why it is refused: {refused}");

    run.expect_target_calls(1)?;
    let asked = &run.target_calls[0];
    expect("the harness", &asked["harness"], json!(CODE))?;
    expect("the chat", &asked["session_id"], json!(CODE_CHAT))?;
    let turn = &run.control["turns"][CODE][0]["turn_id"];
    expect("the turn", &asked["turn_id"], turn.clone())?;
    let called = push(CODE);
    for key in ["id", "function_id", "arguments"] {
        expect(key, &asked["call"][key], called[key].clone())?;
    }

    let other = &run.control["not_asked"];
    expect("no hook covers it", &other["observed"], json!(false))?;
    expect("nothing must agree", &other["must_answer"], json!(false))?;
    expect("no decision", &other["decision"], Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hook_names_one_of_the_two_harnesses() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.stand_in_harnesses, [CODE, REVIEW]);
        assert_eq!(fixture.expected_traces(), 1);
    }
}
