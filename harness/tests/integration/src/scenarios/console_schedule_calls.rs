//! UI-009 — the Cron page's button releases the calls it asked for, and no
//! other.
//!
//! Driven by Playwright (`ade/web/e2e/cron-schedule-calls.spec.ts`), which also
//! runs the approval gate beside this stack: with its defaults the gate holds
//! every call the agent makes here. Two turns of the run's chat, then two of a
//! chat the page makes:
//!
//! 1. The manifest's `send`: nobody pressed a button, so the agent's
//!    `harness::observe` waits for the person, who approves its card.
//! 2. "Replace" on the Cron page, in the two steps its instruction asks for.
//!    The new observer, which the page releases; then the `harness::unobserve`
//!    of the old one, which it releases too, with a `state::set`, an observer
//!    that calls `state::set` and one that asks it as a condition, which stay
//!    with the person. The second step starts once the page released the first,
//!    so the page can only learn of its calls from the gate's event. The three
//!    not asked for come first, so the page has seen them by the time the old
//!    observer is gone.
//! 3. A new schedule from the Cron page, in a chat of its own: the page
//!    releases its observer.
//! 4. The person's own message in that chat, once that turn ended: the same
//!    call waits like any other.
//!
//! `verify` reads what ran in the run's chat: a call the person denied has an
//! error result. The spec reads the other chat.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const UNOBSERVE: &str = "harness::unobserve";
const ON_TICK: &str = "cron::on-tick";
const STATE_SET: &str = "state::set";

const FIRST: &str = "call-first";
const REPLACEMENT: &str = "call-replacement";
const OTHER_FUNCTION: &str = "call-other-function";
const OTHER_TARGET: &str = "call-other-target";
const CONDITIONED: &str = "call-conditioned";
const RETIRE: &str = "call-retire";

const SCHEDULED: &str = "daily report scheduled";
const REPLACED: &str = "daily report replaced";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "UI-009";
    const MESSAGE: &str = "Schedule the daily report.";

    // The year keeps the schedule from firing during a run.
    let schedule = |label: &str| {
        json!({
            "function_id": ON_TICK,
            "args": { "expression": "0 0 9 1 1 * 2099" },
            "label": label,
            "once": false
        })
    };
    let mut other_target = schedule("Other target");
    other_target["target"] = json!({
        "function_id": STATE_SET,
        "payload": { "scope": "ui-009", "key": "other-target", "value": true }
    });
    let mut conditioned = schedule("Conditioned");
    conditioned["conditions"] = json!([{ "function_id": STATE_SET }]);
    let request = |step| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_regex("(?s).+")
            .messages_subset([json!({ "role": "user" })])
            .tools_subset([])
    };
    let observes = |ordinal, call: &str, label: &str| {
        Generation::new(ordinal)
            .expect(request(0))
            .respond(Response::function_call_raw(
                call,
                OBSERVE,
                schedule(label),
                8,
                4,
            ))
    };
    let says = |ordinal, step, text: &str| {
        Generation::new(ordinal)
            .expect(request(step))
            .respond(Response::text(text, 10, 2))
    };

    Scenario::new(
        ID,
        "console-schedule-calls",
        "With the approval gate running, the Cron page's button releases the calls it asked for; \
         another function, another target, a condition and a later turn's call wait for the \
         person.",
        ScenarioDriver::Playground,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:ui-009")
            .allow_id(OBSERVE)
            .allow_id(UNOBSERVE)
            .allow_id(ON_TICK)
            .allow_id(STATE_SET),
    )
    .terminal_turns(2)
    // Each turn's send, and the answer to each step's last held call, which
    // resumes the turn.
    .expect_traces(5)
    .generation(observes(1, FIRST, "Daily report"))
    .generation(says(2, 1, SCHEDULED))
    .generation(
        observes(3, REPLACEMENT, "Weekly report")
            // The page's instruction names the schedule it replaces.
            .capture("replaced", r"Replace scheduled task (\S+) for this"),
    )
    .generation(
        Generation::new(4)
            .expect(request(1))
            .respond(Response::function_calls_raw(
                vec![
                    (
                        OTHER_FUNCTION,
                        STATE_SET,
                        json!({ "scope": "ui-009", "key": "other-function", "value": true }),
                    ),
                    (OTHER_TARGET, OBSERVE, other_target),
                    (CONDITIONED, OBSERVE, conditioned),
                    (RETIRE, UNOBSERVE, json!({ "id": "[[cap:replaced]]" })),
                ],
                12,
                8,
            )),
    )
    .generation(says(5, 2, REPLACED))
    .generation(observes(6, "call-created", "Monthly report"))
    .generation(says(7, 1, "monthly report scheduled"))
    .generation(observes(8, "call-later", "Later report"))
    .generation(says(9, 1, "left as it was"))
    // The page's own chat is not the tracked session: its turns complete where
    // no observer of the run listens, so the run waits on the router instead.
    .await_generations()
    .scenario_timeout_ms(90_000)
    .verify(|run| {
        run.expect_assistant_texts([SCHEDULED, REPLACED])?;
        let mut ran: Vec<(&str, bool)> = [OBSERVE, UNOBSERVE, STATE_SET]
            .into_iter()
            .flat_map(|function_id| run.function_results(function_id))
            .map(|result| {
                (
                    result["function_call_id"].as_str().unwrap_or_default(),
                    result["is_error"] == json!(false),
                )
            })
            .collect();
        ran.sort_unstable();
        let mut expected = vec![
            (FIRST, true),
            (REPLACEMENT, true),
            (OTHER_FUNCTION, false),
            (OTHER_TARGET, false),
            (CONDITIONED, false),
            (RETIRE, true),
        ];
        expected.sort_unstable();
        anyhow::ensure!(ran == expected, "calls that ran {ran:?} != {expected:?}");
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_the_calls_not_asked_for_before_the_one_the_page_releases() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.driver, ScenarioDriver::Playground);
        assert_eq!(fixture.expected_terminal_turns, 2);
        assert!(fixture.await_generations);
        let steps: Vec<String> = fixture.script.generations[2..4]
            .iter()
            .map(|generation| serde_json::to_string(&generation.frames).unwrap())
            .collect();
        assert!(steps[0].contains(REPLACEMENT), "{}", steps[0]);
        let at = |call: &str| steps[1].find(call).unwrap_or_else(|| panic!("{call}"));
        assert!(at(OTHER_FUNCTION) < at(RETIRE));
        assert!(at(OTHER_TARGET) < at(RETIRE));
        assert!(at(CONDITIONED) < at(RETIRE));
        assert!(steps[1].contains("[[cap:replaced]]"), "{}", steps[1]);
    }
}
