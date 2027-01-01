//! INT-060 — an observer hears only the calls the approval gate allows, asked
//! with each call's own arguments, by the real gate.
//!
//! The gate runs beside the stack with a rule that allows `mail::search` only
//! while a call names no `account`. So the agent may observe the function (it
//! is asked about without arguments), a search without an account notifies it,
//! and one with an account is held back: no turn starts, the timeline says so
//! once, and the observer stays for the next search.
//!
//! The gate reads the session's settings with `state::get` each time it
//! answers. The agent observes that function too: the probe's read notifies it
//! and the gate's own reads never do, or each answer would lead to the next
//! question.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const SEARCH: &str = "mail::search";
/// What the gate calls to read a session's settings.
const STATE_GET: &str = "state::get";
/// The scope it keeps them in.
const GATE_SETTINGS: &str = "approval_settings";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-060";

    let request = |step| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .messages_subset([json!({ "role": "user" })])
            .tools_subset([])
    };
    let observe = |function_id: &str, label: &str| json!({ "function_id": function_id, "once": false, "label": label });
    let says = |ordinal, step, text: &str| {
        Generation::new(ordinal)
            .expect(request(step))
            .respond(Response::text(text, 10, 2))
    };

    Scenario::new(
        ID,
        "observer-real-approval-gate",
        "With the real approval gate, an observer hears a call only when a rule allows it with \
         that call's own arguments, and never the gate's own calls.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message("Watch the searches and the reads.")
            .idempotency_key("{{run_id}}:integration-060")
            .allow_id(OBSERVE)
            .allow_id(SEARCH)
            .allow_id(STATE_GET),
    )
    .stand_in_function(SEARCH, json!({ "found": 2 }))
    .approval_rules(json!([
        OBSERVE,
        STATE_GET,
        { "function": SEARCH, "action": "allow", "args": { "account": { "equals": null } } }
    ]))
    // The observe turn, then one notified turn per call that is heard.
    .terminal_turn_statuses(["completed"; 4])
    .expect_traces(4)
    .probe_after(1, SEARCH, json!({ "query": "invoice" }))
    .probe_after(2, SEARCH, json!({ "query": "invoice", "account": "work" }))
    .probe_after(2, SEARCH, json!({ "query": "report", "account": "work" }))
    .probe_after(2, SEARCH, json!({ "query": "report" }))
    .probe_after(3, STATE_GET, json!({ "scope": "int-060", "key": "note" }))
    .generation(
        Generation::new(1)
            .expect(request(0))
            .respond(Response::function_calls_raw(
                vec![
                    ("call-searches", OBSERVE, observe(SEARCH, "searches")),
                    ("call-reads", OBSERVE, observe(STATE_GET, "reads")),
                ],
                8,
                4,
            )),
    )
    .generation(says(2, 1, "observing"))
    .generation(says(3, 0, "heard a search"))
    .generation(says(4, 0, "heard another search"))
    .generation(says(5, 0, "heard a read"))
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([
        "observing",
        "heard a search",
        "heard another search",
        "heard a read",
    ])?;
    let observed = run.function_results(OBSERVE);
    anyhow::ensure!(
        observed.len() == 2 && observed.iter().all(|result| result["is_error"] == false),
        "the gate must allow both observers: {observed:?}"
    );
    let notifications = run.notifications();
    anyhow::ensure!(
        notifications.len() == 3,
        "expected 3 notifications, got {notifications:?}"
    );

    let (held, heard): (Vec<&Value>, Vec<&Value>) = run
        .transcript
        .iter()
        .filter_map(|item| item.get("custom"))
        .filter(|custom| custom["custom_type"] == "observer_fired")
        .map(|custom| &custom["data"])
        .partition(|data| data["outcome"] == "skipped");
    let heard: Vec<&Value> = heard.iter().map(|data| &data["label"]).collect();
    anyhow::ensure!(
        heard == ["searches", "searches", "reads"],
        "calls the agent heard: {heard:?}"
    );
    let [held] = held[..] else {
        anyhow::bail!("two calls held back leave one entry, got {held:?}");
    };
    anyhow::ensure!(
        held["label"] == "searches"
            && held["retired"] == false
            && held["note"]
                .as_str()
                .is_some_and(|note| note.contains("is `needs_approval` for this session")),
        "the entry must say why, and that the observer stays: {held}"
    );
    // The gate did read them while the agent observed that function, and of all the
    // reads only the probe's was heard. A delivery's own span keeps no payload.
    let gate_read = run
        .spans_named(&format!("execute {STATE_GET}"))
        .into_iter()
        .filter_map(|span| span.invocation_input())
        .any(|read| read["scope"] == GATE_SETTINGS);
    anyhow::ensure!(
        gate_read,
        "the gate must read the session's settings through `{STATE_GET}`"
    );
    run.expect_no_duplicate_messages()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_searches_held_back_come_between_two_that_are_heard() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let with_account: Vec<bool> = fixture
            .probe_actions
            .iter()
            .filter(|action| action.function_id == SEARCH)
            .map(|action| action.payload.get("account").is_some())
            .collect();
        assert_eq!(with_account, [false, true, true, false]);
        assert_eq!(
            fixture.approval_rules.unwrap()[2]["args"],
            json!({ "account": { "equals": null } })
        );
    }
}
