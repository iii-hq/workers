//! UI-009 — the Cron page's button releases the calls it asked for, and no
//! other.
//!
//! Driven by Playwright (`ade/web/e2e/cron-schedule-calls.spec.ts`), which also
//! runs the approval gate beside this stack: with its defaults the gate holds
//! every call the agent makes here. Two turns of the run's chat, then two of a
//! chat the page makes and one of another it makes:
//!
//! 1. The manifest's `send`: nobody pressed a button, so the agent's
//!    `harness::observe` waits for the person, who approves its card.
//! 2. "Replace" on the Cron page, with the old schedule's end asked for too
//!    early, twice. First between two new observers whose expression the cron
//!    worker refuses: the page releases both, and the `harness::unobserve` of the
//!    old one waits for the person, who denies it. Then before the new observer
//!    the cron worker takes: the page releases that one, and the
//!    `harness::unobserve` runs after it. The calls of a step are all held before
//!    one runs, so only the engine's event can bring that release. Between the
//!    two come a `state::set`, an observer that calls `state::set` and one that
//!    asks it as a condition, which stay with the person: the page has seen them
//!    by the time the old observer is gone. The second step starts once the
//!    person answered the first, so the page can only learn of its calls from the
//!    gate's event. Not shown here: that a new schedule the harness lists and the
//!    cron worker has not taken yet is not enough. It lasts milliseconds on this
//!    stack, so the page's unit test (`cron/ui/src/lib/api.test.ts`) has it.
//! 3. A new schedule from the Cron page, in a chat of its own: the page
//!    releases its observer.
//! 4. The person's own message in that chat, once that turn ended: the same
//!    call waits like any other.
//! 5. The page's form, with a time and a function to call, in another chat of its
//!    own. The agent asks for a schedule at another time, for one that calls
//!    another function and, last, for the form's: by what the gate reports of each,
//!    the page releases the last alone, and has seen the other two by the time that
//!    schedule is there. The person denies them. First the person lets agents run
//!    the form's function without asking: the harness makes no schedule that calls
//!    a function the gate would hold.
//!
//! `verify` reads what ran in the run's chat: a call the person denied has an
//! error result. The spec reads the other chats.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const UNOBSERVE: &str = "harness::unobserve";
const ON_TICK: &str = "cron::on-tick";
const STATE_SET: &str = "state::set";

const FIRST: &str = "call-first";
const REFUSED: &str = "call-refused";
const EARLY_RETIRE: &str = "call-early-retire";
const REFUSED_AGAIN: &str = "call-refused-again";
const OTHER_FUNCTION: &str = "call-other-function";
const OTHER_TARGET: &str = "call-other-target";
const CONDITIONED: &str = "call-conditioned";
const RETIRE: &str = "call-retire";
const REPLACEMENT: &str = "call-replacement";
const FORM_OTHER_TIME: &str = "call-form-other-time";
const FORM_OTHER_TARGET: &str = "call-form-other-target";
const FORM: &str = "call-form";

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
    // A crontab's five fields: the worker wants the seconds first.
    let mut refused = schedule("Refused report");
    refused["args"] = json!({ "expression": "0 9 * * 1" });
    let retire = json!({ "id": "[[cap:replaced]]" });
    let mut other_target = schedule("Other target");
    other_target["target"] = json!({
        "function_id": STATE_SET,
        "payload": { "scope": "ui-009", "key": "other-target", "value": true }
    });
    let mut conditioned = schedule("Conditioned");
    conditioned["conditions"] = json!([{ "function_id": STATE_SET }]);
    // What the spec types into the page's form, written out and not read from
    // the instruction: the page has to find it in what the gate reports.
    let mut form = schedule("Yearly report");
    form["target"] = json!({
        "function_id": STATE_SET,
        "payload": {},
        "event_into": "/cron_event"
    });
    let mut form_other_time = form.clone();
    form_other_time["label"] = json!("Another time");
    form_other_time["args"]["expression"] = json!("0 0 10 1 1 * 2099");
    let mut form_other_target = form.clone();
    form_other_target["label"] = json!("Another target");
    form_other_target["target"]["function_id"] = json!("state::delete");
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
         another function, another target, another time than the form's, a condition and a later \
         turn's call wait for the person.",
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
        Generation::new(3)
            .expect(request(0))
            // The page's instruction names the schedule it replaces.
            .capture("replaced", r"Replace scheduled task (\S+) for this")
            .respond(Response::function_calls_raw(
                vec![
                    (REFUSED, OBSERVE, refused.clone()),
                    (EARLY_RETIRE, UNOBSERVE, retire.clone()),
                    (REFUSED_AGAIN, OBSERVE, refused),
                ],
                8,
                4,
            )),
    )
    .generation(
        Generation::new(4)
            .expect(request(1))
            .respond(Response::function_calls_raw(
                vec![
                    (RETIRE, UNOBSERVE, retire),
                    (
                        OTHER_FUNCTION,
                        STATE_SET,
                        json!({ "scope": "ui-009", "key": "other-function", "value": true }),
                    ),
                    (OTHER_TARGET, OBSERVE, other_target),
                    (CONDITIONED, OBSERVE, conditioned),
                    (REPLACEMENT, OBSERVE, schedule("Weekly report")),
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
    .generation(
        Generation::new(10)
            .expect(request(0))
            .respond(Response::function_calls_raw(
                vec![
                    (FORM_OTHER_TIME, OBSERVE, form_other_time),
                    (FORM_OTHER_TARGET, OBSERVE, form_other_target),
                    (FORM, OBSERVE, form),
                ],
                12,
                8,
            )),
    )
    .generation(says(11, 1, "yearly report scheduled"))
    // The page's own chats are not the tracked session: their turns complete where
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
            (REFUSED, false),
            (EARLY_RETIRE, false),
            (REFUSED_AGAIN, false),
            (RETIRE, true),
            (OTHER_FUNCTION, false),
            (OTHER_TARGET, false),
            (CONDITIONED, false),
            (REPLACEMENT, true),
        ];
        expected.sort_unstable();
        anyhow::ensure!(ran == expected, "calls that ran {ran:?} != {expected:?}");
        // The harness runs released calls one at a time: their results are in the
        // order they ran.
        let at = |call: &str| {
            run.transcript
                .iter()
                .position(|entry| entry["message"]["function_call_id"] == call)
        };
        anyhow::ensure!(
            at(REPLACEMENT) < at(RETIRE),
            "the old schedule went before there was a new one"
        );
        // Refused by the cron worker, after the harness had listed them.
        let refused = run
            .function_results(OBSERVE)
            .iter()
            .filter(|result| result.to_string().contains("INVALID_CRON_EXPRESSION"))
            .count();
        anyhow::ensure!(
            refused == 2,
            "the cron worker refused {refused} schedules, not 2"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_the_old_schedules_end_before_there_is_a_new_one() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.driver, ScenarioDriver::Playground);
        assert_eq!(fixture.expected_terminal_turns, 2);
        assert!(fixture.await_generations);
        let steps: Vec<String> = fixture.script.generations[2..4]
            .iter()
            .map(|generation| serde_json::to_string(&generation.frames).unwrap())
            .collect();
        for step in &steps {
            assert!(step.contains("[[cap:replaced]]"), "{step}");
        }
        let at = |step: &str, call: &str| step.find(call).unwrap_or_else(|| panic!("{call}"));
        assert!(at(&steps[0], REFUSED) < at(&steps[0], EARLY_RETIRE));
        assert!(at(&steps[0], EARLY_RETIRE) < at(&steps[0], REFUSED_AGAIN));
        // The calls not asked for, between the end and the new one that brings it.
        for call in [OTHER_FUNCTION, OTHER_TARGET, CONDITIONED] {
            assert!(at(&steps[1], RETIRE) < at(&steps[1], call));
            assert!(at(&steps[1], call) < at(&steps[1], REPLACEMENT));
        }
    }

    #[test]
    fn asks_for_the_forms_schedule_after_one_at_another_time_and_one_for_another_function() {
        let frames = serde_json::to_value(&scenario().script.generations[9].frames).unwrap();
        let calls = frames[0]["message"]["content"].as_array().unwrap();
        let asked: Vec<_> = calls
            .iter()
            .map(|call| {
                let arguments = &call["arguments"];
                (
                    call["id"].as_str().unwrap(),
                    arguments["args"]["expression"].as_str().unwrap(),
                    arguments["target"]["function_id"].as_str().unwrap(),
                )
            })
            .collect();
        // The last is what the spec types into the form. Each of the others differs
        // from it in the one thing it is there for.
        assert_eq!(
            asked,
            [
                (FORM_OTHER_TIME, "0 0 10 1 1 * 2099", STATE_SET),
                (FORM_OTHER_TARGET, "0 0 9 1 1 * 2099", "state::delete"),
                (FORM, "0 0 9 1 1 * 2099", STATE_SET),
            ]
        );
    }
}
