//! INT-105 — one child asks twice. Its parent answers the first question and
//! passes the second to the person. Only the child's final reply is a report.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::evidence_data::RunEvidence;
use crate::fixtures::{GATE_ACTION, OBSERVE_ACTION, ScenarioFixture};

const SPAWN: &str = "harness::spawn";
const ASK: &str = "harness::ask";
const REPLY: &str = "harness::ask::reply-to-child";
const LIST: &str = "harness::ask::list";
const CHILD: &str = "int-105-reader";
const INITIAL: &str = "Have the reader review the guide. Choose the format with me.";
const TASK: &str = "Review the requested document. Ask which document and which format.";
const FIRST: &str = "call-ask-1";
const SECOND: &str = "call-ask-2";
const AGENT_ANSWER: &str =
    "Document: Guide\n(answered by the agent that started you, not by the user)";
const PERSON_ANSWER: &str = "Format: Outline";
const RESULT: &str = "Guide outline complete";

pub(super) fn scenario() -> ScenarioFixture {
    let record = ControlledFunction::new("{{run_id}}::record", "Record child turns and questions.")
        .request_schema(json!({ "type": "object" }))
        .returns_text("recorded");
    let ask = |id: &str, header: &str, options: [&str; 2]| {
        Response::function_call_raw(
            id,
            ASK,
            json!({
                "about": { "class": "scope" },
                "questions": [{
                    "header": header, "question": format!("Which {header}?"),
                    "options": options.map(|label| json!({ "label": label }))
                }]
            }),
            10,
            4,
        )
    };
    let called = |id: &str, function: &str| {
        json!({ "role": "assistant", "content": [
            { "type": "function_call", "id": id, "function_id": function }
        ] })
    };
    let result = |id: &str, details: Value| {
        json!({ "role": "function_result", "function_call_id": id,
                "is_error": false, "details": details })
    };
    // Each request checks a prefix of its own session's history.
    let child_history = [
        Message::user(TASK),
        called(FIRST, ASK),
        result(FIRST, json!({ "question_id": FIRST })),
        Message::user(AGENT_ANSWER),
        called(SECOND, ASK),
        result(SECOND, json!({ "question_id": SECOND })),
        Message::user(PERSON_ANSWER),
    ];
    let child = |count: usize| {
        Request::new()
            .turn_request_step(0)
            .system_prompt_regex("You are an iii agent")
            .messages_subset(child_history[..count].iter().cloned())
            .tools_subset([])
    };
    let waiting = |id: &str, question: &str| {
        result(
            id,
            json!({ "entries": [{
                "question_id": question, "state": "open", "waits_on": "agent",
                "about": { "class": "scope" }
            }] }),
        )
    };
    let list_open = |id: &str| {
        Response::function_call_raw(
            id,
            LIST,
            json!({ "session_id": CHILD, "state": "open" }),
            12,
            3,
        )
    };
    let parent_history = [
        Message::user(INITIAL),
        called("spawn", SPAWN),
        result("spawn", json!({ "child_session_id": CHILD })),
        json!({ "role": "assistant" }),
        json!({ "role": "user" }),
        called("first-open", LIST),
        waiting("first-open", FIRST),
        called("answer", REPLY),
        result(
            "answer",
            json!({ "question_id": FIRST, "outcome": "answered" }),
        ),
        json!({ "role": "assistant" }),
        json!({ "role": "user" }),
        called("second-open", LIST),
        waiting("second-open", SECOND),
        called("pass", REPLY),
        result(
            "pass",
            json!({ "question_id": SECOND, "outcome": "passed_to_user" }),
        ),
        called("list", LIST),
        result(
            "list",
            json!({ "entries": [
                { "question_id": FIRST, "state": "answered", "by": { "channel": "agent" },
                  "answer_text": AGENT_ANSWER },
                { "question_id": SECOND, "state": "open", "about": { "class": "scope" } }
            ] }),
        ),
        json!({ "role": "assistant" }),
        json!({ "role": "user" }),
    ];
    let parent = |step, count: usize| {
        Request::new()
            .turn_request_step(step)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .messages_subset(parent_history[..count].iter().cloned())
            .tools_subset([])
    };

    Scenario::new(
        "INT-105",
        "ask-sub-agent",
        "A parent answers one scope question, passes another to the person and hears of the \
         child's end once, after both answers.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(INITIAL)
            .idempotency_key("{{run_id}}:integration-105")
            .allow_id(SPAWN)
            .allow_id(ASK)
            .allow_id(REPLY)
            .allow_id(LIST),
    )
    .match_any_dispatch()
    // The parent parks after spawning and after each reply. Each question starts
    // a separate trace, as do the initial send and the person's answer.
    .terminal_turn_statuses(["completed"; 4])
    .parked_completions(3)
    .expect_traces(4)
    .probe_after(
        0,
        OBSERVE_ACTION,
        json!({
            "function_id": "harness::on-turn-completed",
            "filters": { "input.session_id": { "$eq": CHILD } },
            "target": record.id()
        }),
    )
    .probe_observe_after(0, "harness::on-ask", json!({}), record.id())
    .function(record)
    .await_target_calls(4)
    // Each question waits for an idle parent. Each reply waits for the child
    // to finish the turn that asked, so neither answer joins a running turn.
    .release_gate_after_parked(1, "first-question")
    .probe_after_target_calls(1, GATE_ACTION, json!({ "gate": "answer" }))
    .release_gate_after_parked(2, "second-question")
    .probe_after_target_calls(2, GATE_ACTION, json!({ "gate": "pass" }))
    // The person must be asked while the parent is still running. Ending the
    // turn without a reply would otherwise pass the question on automatically.
    .probe_after_target_calls(3, GATE_ACTION, json!({ "gate": "passed" }))
    .probe_after_matching(
        0,
        "session::get-message",
        json!({
            "session_id": CHILD,
            "entry_id": harness::ids::idem_user_entry_id(&format!("ask:{CHILD}/{FIRST}"))
        }),
        json!({ "entry": { "origin": { "parent_answer": { "question_id": FIRST } } } }),
    )
    .probe_after_matching(
        0,
        "harness::status",
        json!({ "session_id": CHILD }),
        json!({ "status": "completed", "observing": true, "open_asks": 1 }),
    )
    .probe_after_matching(
        0,
        "harness::ask::answer",
        json!({
            "session_id": CHILD, "question_id": SECOND,
            "answers": [{ "header": "Format", "choice": "Outline" }],
            "by": { "channel": "chat" }
        }),
        json!({ "question_id": SECOND, "state": "answered", "answer_text": PERSON_ANSWER,
                "by": { "channel": "chat" } }),
    )
    .release_gate_after_parked(3, "finish")
    .generation(
        Generation::new(1)
            .expect(parent(0, 1))
            .respond(Response::function_call_raw(
                "spawn",
                SPAWN,
                json!({ "task": TASK, "session_id": CHILD, "display": { "name": "Reader" } }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(child(1))
            .gate("first-question")
            .respond(ask(FIRST, "Document", ["Guide", "Index"])),
    )
    .generation(
        Generation::new(3)
            .expect(parent(1, 3))
            .respond(Response::text("Reader started", 10, 2)),
    )
    .generation(
        Generation::new(4)
            .expect(parent(0, 5))
            .gate("answer")
            .respond(list_open("first-open")),
    )
    .generation(
        Generation::new(5)
            .expect(parent(1, 7))
            .respond(Response::function_call_raw(
                "answer",
                REPLY,
                json!({ "child_session_id": CHILD, "question_id": FIRST,
                        "answers": [{ "header": "Document", "choice": "Guide" }] }),
                14,
                4,
            )),
    )
    .generation(
        Generation::new(6)
            .expect(child(4))
            .gate("second-question")
            .respond(ask(SECOND, "Format", ["Outline", "Table"])),
    )
    .generation(
        Generation::new(7)
            .expect(parent(2, 9))
            .respond(Response::text("Guide selected", 18, 2)),
    )
    .generation(
        Generation::new(8)
            .expect(parent(0, 11))
            .gate("pass")
            .respond(list_open("second-open")),
    )
    .generation(
        Generation::new(9)
            .expect(parent(1, 13))
            .respond(Response::function_call_raw(
                "pass",
                REPLY,
                json!({ "child_session_id": CHILD, "question_id": SECOND, "ask_user": true }),
                22,
                4,
            )),
    )
    .generation(
        Generation::new(10)
            .expect(parent(2, 15))
            .respond(Response::function_call_raw(
                "list",
                LIST,
                json!({ "session_id": CHILD }),
                24,
                3,
            )),
    )
    .generation(
        Generation::new(11)
            .expect(parent(3, 17))
            .gate("passed")
            .respond(Response::text("Format requested", 26, 2)),
    )
    .generation(
        Generation::new(12)
            .expect(child(7))
            .gate("finish")
            .respond(Response::text(RESULT, 20, 3)),
    )
    .generation(
        Generation::new(13)
            .expect(parent(0, 19))
            .respond(Response::text("Review complete", 30, 2)),
    )
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_target_calls(4)?;
    let events = run
        .target_calls
        .iter()
        .map(|call| &call["input"])
        .collect::<Vec<_>>();
    for (index, terminal, open) in [(0, false, 1), (1, false, 1), (3, true, 0)] {
        let turn = events[index];
        anyhow::ensure!(
            turn["session_id"] == CHILD
                && turn["status"] == "completed"
                && turn["terminal"] == terminal
                && turn["open_asks"] == open,
            "only the child's last turn may finish the task: {turn}"
        );
    }
    // A subset matcher can require the open entry but cannot check an absent field.
    let lists = run.function_results(LIST);
    anyhow::ensure!(
        lists.len() == 3,
        "expected both questions and the handoff: {lists:?}"
    );
    let listed = &lists[2]["details"]["entries"][1];
    let shown = events[2];
    anyhow::ensure!(
        shown["session_id"] == CHILD
            && shown["parent_session_id"] == run.session_id
            && shown["question_id"] == SECOND
            && shown["state"] == "open"
            && shown.get("waits_on").is_none()
            && listed["question_id"] == SECOND
            && listed.get("waits_on").is_none(),
        "only the second question goes to the person, with no agent left to answer: {shown}, {listed}"
    );

    let notices: Vec<_> = run
        .transcript
        .iter()
        .filter(|item| item["origin"]["notification"] == true)
        .collect();
    let texts = run.notifications();
    anyhow::ensure!(
        notices.len() == 3 && texts.len() == 3,
        "expected two questions and one report: {texts:?}"
    );
    for (index, id, header) in [(0, FIRST, "Document"), (1, SECOND, "Format")] {
        let question = &notices[index]["origin"]["child_question"];
        anyhow::ensure!(
            question["session_id"] == CHILD
                && question["question_id"] == id
                && texts[index].contains(header)
                && texts[index].contains(id),
            "the parent must receive the child's {header} question: {}",
            notices[index]
        );
    }
    let report = &notices[2]["origin"]["child_report"];
    anyhow::ensure!(
        report["child_session_id"] == CHILD
            && report["status"] == "done"
            && texts[2].contains(RESULT)
            && run.status["observing"] == false,
        "the final reply must end the parent's wait: {}",
        notices[2]
    );
    let fired: Vec<_> = run
        .transcript
        .iter()
        .filter(|item| item["custom"]["custom_type"] == "observer_fired")
        .map(|item| &item["custom"]["data"])
        .collect();
    anyhow::ensure!(
        fired.len() == 1
            && fired[0]["function_id"] == "harness::child-report"
            && fired[0]["outcome"] == "delivered"
            && fired[0]["retired"] == true,
        "the child's report must fire once and retire: {fired:?}"
    );
    run.expect_no_duplicate_messages()
}
