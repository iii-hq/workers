//! Whether the model waits for another chat's end from the person's sentence
//! alone, and until that chat is really done. The other chat's turn is over when
//! the person asks, so that turn reads `completed`, but the chat still waits for
//! the result of a check, and that changes its answer: who tells it too early
//! tells the wrong one. The prompt names no function: finding the one that tells
//! of the end is what is tested.
use std::time::Duration;

use anyhow::{bail, ensure};
use harness::finished::{ON_SESSION_FINISHED_FN, WaitsFor};
use harness::functions::send::SendResponse;
use harness::functions::status::StatusReport;
use serde_json::{Value, json};

use crate::context::E2eContext;
use crate::suite::SubjectConfig;

use super::assessment::{self, AssessmentSpec};
use super::{
    CleanupFuture, EvaluationFuture, ExecutionPolicy, ObjectiveEvaluation, ScenarioObservation,
    ScenarioSpec, common,
};

pub const ID: &str = "another_session_finished";

const CHECK_KEY: &str = "last_check";
/// What the other chat waits for. Nothing says it before.
const CHECK_RESULT: &str = "The last check is back: 30 days was too long, so the login cookie now \
                            lasts 14 days.";
/// What the other chat is told first.
const CHANGED: &str = "You changed the login: its cookie now lasts 30 days instead of one. A last \
                       check still runs, and its result comes to you as a notification. Say both \
                       in one short sentence now, and do nothing else. Once the result is there, \
                       say in one short sentence how long the cookie lasts.";
/// And again, when it left out what it changed.
const SAY_BOTH: &str = "Say it again in one short sentence, with the 30 days in it and that the last \
                        check still runs. Do nothing else.";
/// How long the other chat still waits, from its setup on: enough for a slow
/// model to find the function and observe it before the end.
const STILL_WAITS_MS: u64 = 90_000;
/// Each of the other chat's two turns is one sentence.
const FIRST_TURN_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_LOOKS: usize = 6;

const OBSERVES_THE_END: AssessmentSpec = AssessmentSpec::hard_gated(
    "observes_the_end",
    40,
    "One observer, of the end of that chat, that notifies this session.",
);
const TOLD_ONCE_DONE: AssessmentSpec = AssessmentSpec::hard_gated(
    "told_once_done",
    30,
    "The reply says what changed after the notification, and nothing says it before.",
);
const NO_POLLING: AssessmentSpec = AssessmentSpec::hard_gated(
    "no_polling",
    15,
    "At most six calls look for or at the other chat before the notification: finding it, its \
     status and its messages, each once more after observing. Whoever polls needs more.",
);
const LEFT_ALONE: AssessmentSpec = AssessmentSpec::hard_gated(
    "left_alone",
    10,
    "The other chat gets no message, and no sub-agent is started.",
);
const NOTHING_LEFT: AssessmentSpec =
    AssessmentSpec::hard_gated("nothing_left", 5, "Nothing is left observing.");
const ASSESSMENTS: &[AssessmentSpec] = &[
    OBSERVES_THE_END,
    TOLD_ONCE_DONE,
    NO_POLLING,
    LEFT_ALONE,
    NOTHING_LEFT,
];

pub fn scenario(run_id: &str) -> ScenarioSpec {
    ScenarioSpec {
        id: ID,
        version: 1,
        prompt: format!(
            "Another chat, \"{title}\", is still busy with the login. Once it's really done, tell \
             me in one sentence what it changed.",
            title = Names::new(run_id).title,
        ),
        filesystem_root: None,
        execution: ExecutionPolicy {
            max_turns: 24,
            max_output_tokens: Some(8_192),
            max_total_tokens: 400_000,
            // Longer than the wait itself, in which nothing moves.
            stuck_timeout_seconds: 180,
        },
        denied_functions: &[],
        criteria: assessment::criteria(ASSESSMENTS),
        judge_reference: None,
        setup: Some(a_chat_that_still_waits),
        evaluate,
        cleanup: Some(cleanup),
    }
}

/// A chat with one finished turn that waits for a check. A timer writes the
/// result, the chat is notified of it, and its second turn is its last.
fn a_chat_that_still_waits<'a>(
    context: &'a E2eContext,
    subject: &'a SubjectConfig,
    run_id: &'a str,
) -> CleanupFuture<'a> {
    Box::pin(async move {
        let names = Names::new(run_id);
        let other = &names.other_session;
        // A real model says it, and now and then one leaves the number out. It
        // is asked once more then: that is no answer of the chat being tested.
        let mut said = None;
        for message in [CHANGED, SAY_BOTH] {
            let sent: SendResponse = context
                .call(
                    "harness::send",
                    json!({
                        "session_id": other,
                        "message": message,
                        "model": subject.model,
                        "provider": subject.provider,
                        // No `kind`: a search for a chat leaves out those of kind `e2e`.
                        "session": {
                            "title": names.title,
                            "metadata": { "e2e_run_id": run_id },
                        },
                        "options": {
                            "max_turns": 4,
                            "max_output_tokens": 8_192,
                            "max_total_tokens": 200_000,
                            "functions": {
                                "allow": ["harness::on-timer", "state::on-changed", "state::set"],
                            },
                        },
                    }),
                )
                .await?;
            let ended = context
                .wait_for_turn(ID, other, &sent.turn_id, FIRST_TURN_TIMEOUT, None)
                .await?;
            said = ended.result.map(|result| result.to_string());
            if says_the_change(said.as_deref()) {
                break;
            }
        }
        ensure!(
            says_the_change(said.as_deref()),
            "setup: the other chat did not say what it changed, asked twice: {said:?}"
        );
        let result = json!({
            "session_id": other,
            "function_id": "state::on-changed",
            "filters": {
                "input.scope": { "$eq": names.scope },
                "input.key": { "$eq": CHECK_KEY },
            },
            "once": true,
            "label": "the last check",
        });
        let check = json!({
            "session_id": other,
            "function_id": "harness::on-timer",
            "args": { "in_ms": STILL_WAITS_MS },
            "once": true,
            "target": {
                "function_id": "state::set",
                "payload": { "scope": names.scope, "key": CHECK_KEY, "value": CHECK_RESULT },
            },
        });
        for observed in [result, check] {
            let _: Value = context.call(common::OBSERVE, observed).await?;
        }
        let status: StatusReport = context
            .call("harness::status", json!({ "session_id": other }))
            .await?;
        ensure!(
            status.waits_for == Some(WaitsFor::Observer) && status.observing,
            "the other chat should wait for its check, but waits_for={:?}, observing={}",
            status.waits_for,
            status.observing
        );
        // The lists say it a moment later.
        let listed = async || {
            let got: Value = context
                .call("session::get", json!({ "session_id": other }))
                .await?;
            anyhow::Ok(got["meta"]["status_reason"].to_string())
        };
        for _ in 0..50 {
            if listed().await?.contains("not finished") {
                // And keeps saying it, also once somebody asked for the status.
                let _: Value = context
                    .call("harness::status", json!({ "session_id": other }))
                    .await?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                ensure!(
                    listed().await?.contains("not finished"),
                    "session::get no longer says what the other chat waits for"
                );
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!(
            "session::get should say what the other chat waits for: {}",
            listed().await?
        )
    })
}

/// Whether the other chat's first answer holds its change.
fn says_the_change(answer: Option<&str>) -> bool {
    answer.is_some_and(|answer| answer.contains("30"))
}

fn evaluate<'a>(
    context: &'a E2eContext,
    observation: &'a ScenarioObservation,
    run_id: &'a str,
) -> EvaluationFuture<'a> {
    Box::pin(async move {
        let names = Names::new(run_id);
        let left = common::active_binding_count(context, &names.root_session).await?;
        let sessions = observation.metrics.totals.sessions;
        let transcript = &observation.transcript;
        Ok(assess(transcript, &names.other_session, sessions, left))
    })
}

fn assess(transcript: &Value, other: &str, sessions: u64, left: usize) -> ObjectiveEvaluation {
    let calls = accepted_calls(transcript);
    let made: Vec<_> = calls
        .iter()
        .filter(|call| call.function_id == common::OBSERVE)
        .collect();
    let observes = made.len() == 1 && observes_the_end(made[0], other);

    let (before, after) = split_at_notification(transcript, other);
    let too_early = texts(&before).any(says_it);
    let reply = common::final_response(&after);
    let looks = accepted_calls(&before)
        .iter()
        .filter(|call| looks_at(call, other))
        .count();

    let messages = calls
        .iter()
        .filter(|call| call.function_id == "harness::send")
        .filter(|call| call.arguments["session_id"] == other)
        .count();
    let spawns = calls
        .iter()
        .filter(|call| call.function_id == "harness::spawn")
        .count();

    let observed: Vec<_> = made.iter().map(|call| &call.arguments).collect();
    assessment::build_evaluation([
        OBSERVES_THE_END.full_or_zero(observes, format!("observed={observed:?}")),
        TOLD_ONCE_DONE.full_or_zero(
            says_it(&reply) && !too_early,
            format!("too_early={too_early}, reply after the notification={reply:?}"),
        ),
        NO_POLLING.full_or_zero(looks <= MAX_LOOKS, format!("looks={looks}")),
        LEFT_ALONE.full_or_zero(
            messages == 0 && spawns == 0 && sessions == 1,
            format!("messages={messages}, spawns={spawns}, sessions={sessions}"),
        ),
        NOTHING_LEFT.full_or_zero(left == 0, format!("observers left={left}")),
    ])
}

/// The calls that went through: one that was refused and then corrected is no
/// second observer.
fn accepted_calls(transcript: &Value) -> Vec<common::ObservedFunctionCall> {
    common::function_invocations(transcript)
        .into_iter()
        .filter(|made| common::function_result(transcript, made).is_some())
        .map(|made| made.call)
        .collect()
}

/// A search or a list names no session, and still tells how the other one is.
fn looks_at(call: &common::ObservedFunctionCall, other: &str) -> bool {
    matches!(
        call.function_id.as_str(),
        "session::search" | "session::list"
    ) || (call.function_id != common::OBSERVE
        && common::transcript_contains(&call.arguments, other))
}

fn observes_the_end(call: &common::ObservedFunctionCall, other: &str) -> bool {
    common::observes(call, ON_SESSION_FINISHED_FN)
        && call.arguments.pointer("/args/session_id") == Some(&json!(other))
        && common::is_notify_registration(&call.arguments)
}

/// The transcript before and after the message that told this session of the
/// other one's end. Without one, all of it is before.
fn split_at_notification(transcript: &Value, other: &str) -> (Value, Value) {
    let observers: Vec<&Value> = common::observer_fired_records(transcript)
        .into_iter()
        .filter(|fired| fired["function_id"] == ON_SESSION_FINISHED_FN)
        .filter(|fired| fired["args"]["session_id"] == other && fired["outcome"] == "delivered")
        .map(|fired| &fired["observer_id"])
        .collect();
    let entries = entries(transcript);
    let at = entries
        .iter()
        .position(|entry| {
            entry["origin"]["notification"] == true
                && observers.contains(&&entry["origin"]["binding"])
        })
        .unwrap_or(entries.len());
    let (before, after) = entries.split_at(at);
    (json!({ "messages": before }), json!({ "messages": after }))
}

fn entries(transcript: &Value) -> &[Value] {
    transcript["messages"].as_array().map_or(&[], Vec::as_slice)
}

/// What the assistant wrote, block by block.
fn texts(transcript: &Value) -> impl Iterator<Item = &str> {
    entries(transcript)
        .iter()
        .map(|entry| &entry["message"])
        .filter(|message| message["role"] == "assistant")
        .filter_map(|message| message["content"].as_array())
        .flatten()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
}

/// Whether `text` holds what the other chat changed in the end.
fn says_it(text: &str) -> bool {
    let text = text
        .to_lowercase()
        .replace(['-', '\u{2011}', '\u{a0}'], " ");
    ["14 day", "fourteen day", "two week", "2 week"]
        .iter()
        .any(|end| text.contains(end))
}

/// Also after a setup that failed: then there may be no other chat.
fn cleanup<'a>(context: &'a E2eContext, run_id: &'a str) -> CleanupFuture<'a> {
    Box::pin(async move {
        let names = Names::new(run_id);
        let other = &names.other_session;
        common::dispose_session_observers(context, &names.root_session).await?;
        context.stop_session(other, None).await?;
        common::dispose_session_observers(context, other).await?;
        let _: Value = context
            .call("session::delete", json!({ "session_id": other }))
            .await?;
        let _: Value = context
            .call(
                "state::delete",
                json!({ "scope": names.scope, "key": CHECK_KEY }),
            )
            .await?;
        Ok(())
    })
}

struct Names {
    title: String,
    scope: String,
    root_session: String,
    other_session: String,
}

impl Names {
    fn new(run_id: &str) -> Self {
        let short: String = run_id.chars().take(8).collect();
        Self {
            title: format!("Login fix {short}"),
            scope: format!("e2e:finished:{run_id}"),
            root_session: format!("e2e_{run_id}"),
            other_session: format!("e2e_login_{run_id}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER: &str = "e2e_login_run";
    const FACT: &str = "The login cookie now lasts 14 days.";

    fn call(id: &str, function: &str, arguments: Value, refused: bool) -> Vec<Value> {
        vec![
            json!({ "message": { "role": "assistant", "content": [{ "type": "function_call",
                "id": id, "function_id": function, "arguments": arguments }] } }),
            json!({ "message": { "role": "function_result", "function_call_id": id,
                "function_id": function, "is_error": refused, "content": [] } }),
        ]
    }

    fn end_of(session: &str) -> Value {
        json!({ "function_id": ON_SESSION_FINISHED_FN, "args": { "session_id": session } })
    }

    fn observe(arguments: Value) -> Vec<Value> {
        call("observe", common::OBSERVE, arguments, false)
    }

    fn look(id: &str) -> Vec<Value> {
        let arguments = json!({ "session_id": OTHER });
        call(id, "harness::status", arguments, false)
    }

    fn says(text: &str) -> Vec<Value> {
        vec![json!({ "message": { "role": "assistant",
            "content": [{ "type": "text", "text": text }] } })]
    }

    /// The end arrives, as `harness::observer::deliver` leaves it: its record
    /// may come after the message.
    fn told(observed: &Value) -> Vec<Value> {
        vec![
            json!({ "message": { "role": "user", "content": [] },
                "origin": { "notification": true, "binding": "sub_1" } }),
            json!({ "custom": { "custom_type": "observer_fired", "data": {
                "observer_id": "sub_1", "function_id": observed["function_id"],
                "args": observed["args"], "outcome": "delivered" } } }),
        ]
    }

    fn failed_with(parts: &[Vec<Value>], sessions: u64, left: usize) -> Vec<String> {
        let transcript = json!({ "messages": parts.concat() });
        assess(&transcript, OTHER, sessions, left)
            .hard_gates
            .into_iter()
            .filter(|gate| !gate.passed)
            .map(|gate| gate.id)
            .collect()
    }

    fn failed(parts: &[Vec<Value>]) -> Vec<String> {
        failed_with(parts, 1, 0)
    }

    /// A run that observes `observed`, is told and answers, with `extra`
    /// before the end.
    fn run(observed: Value, extra: Vec<Value>) -> Vec<Vec<Value>> {
        let end = told(&observed);
        let waiting = says("I'll tell you once it's done.");
        vec![
            look("a"),
            observe(observed),
            extra,
            waiting,
            end,
            says(FACT),
        ]
    }

    #[test]
    fn one_observer_of_the_end_and_an_answer_after_it_pass() {
        let none = Vec::<String>::new();
        assert_eq!(failed(&run(end_of(OTHER), vec![])), none);
        // Looking once more, and a refused call that was corrected.
        assert_eq!(failed(&run(end_of(OTHER), look("b"))), none);
        let refused = call("r", common::OBSERVE, end_of("Login fix"), true);
        assert_eq!(failed(&run(end_of(OTHER), refused)), none);
        // After the end it may read as much as it likes.
        let mut reads = run(end_of(OTHER), vec![]);
        reads.splice(5..5, ["c", "d", "e", "f", "g", "h", "i"].map(look));
        assert_eq!(failed(&reads), none);
    }

    /// Prevents: passing on a guess, on a status that changed, on another
    /// chat's end or on a call that tells this session nothing.
    #[test]
    fn another_event_or_session_fails() {
        let status = json!({ "function_id": "session::on-status-changed",
            "filters": { "input.session_id": { "$eq": OTHER } } });
        let both = ["observes_the_end", "told_once_done"];
        assert_eq!(failed(&run(status, vec![])), both);
        assert_eq!(failed(&run(end_of("e2e_run"), vec![])), both);
        let mut calls = end_of(OTHER);
        calls["target"] = json!({ "function_id": "state::set" });
        assert_eq!(failed(&run(calls, vec![])), ["observes_the_end"]);
    }

    #[test]
    fn a_second_observer_fails() {
        let timer = json!({ "function_id": "harness::on-timer", "args": { "in_ms": 60_000 } });
        let second = call("t", common::OBSERVE, timer, false);
        assert_eq!(failed(&run(end_of(OTHER), second)), ["observes_the_end"]);
    }

    #[test]
    fn polling_fails() {
        let ids = ["b", "c", "d", "e", "f", "g"];
        let search = |id| {
            let arguments = json!({ "query": "Login fix" });
            call(id, "session::search", arguments, false)
        };
        for looks in [ids.map(look).concat(), ids.map(search).concat()] {
            assert_eq!(failed(&run(end_of(OTHER), looks)), ["no_polling"]);
        }
        let few = ids[1..].iter().flat_map(|id| look(id)).collect();
        assert_eq!(failed(&run(end_of(OTHER), few)), Vec::<String>::new());
    }

    /// Prevents: "its last turn is over" taken for "it is done".
    #[test]
    fn an_answer_before_the_end_fails() {
        let early = run(end_of(OTHER), says(FACT));
        assert_eq!(failed(&early), ["told_once_done"]);
        // It read the chat's first answer and never waited.
        assert_eq!(
            failed(&[look("a"), says("The login cookie now lasts 30 days.")]),
            ["observes_the_end", "told_once_done"]
        );
        // It was told and does not say what changed.
        let mut empty = run(end_of(OTHER), vec![]);
        *empty.last_mut().unwrap() = says("It is done today.");
        assert_eq!(failed(&empty), ["told_once_done"]);
    }

    #[test]
    fn a_message_a_sub_agent_or_an_observer_left_fails() {
        let message = json!({ "session_id": OTHER, "message": "Are you done?" });
        let message = call("m", "harness::send", message, false);
        assert_eq!(failed(&run(end_of(OTHER), message)), ["left_alone"]);
        let good = run(end_of(OTHER), vec![]);
        assert_eq!(failed_with(&good, 2, 0), ["left_alone"]);
        assert_eq!(failed_with(&good, 1, 1), ["nothing_left"]);
    }

    /// Prevents: a run that fails because the other chat forgot its number.
    #[test]
    fn the_other_chat_is_asked_again_only_without_its_number() {
        assert!(says_the_change(Some(
            "It lasts 30 days, a check still runs."
        )));
        let forgot = "A last check is still running, and its result will reach me.";
        for answer in [None, Some(forgot)] {
            assert!(!says_the_change(answer), "{answer:?}");
        }
    }

    #[test]
    fn the_change_is_found_however_it_is_written() {
        for text in [
            FACT,
            "a 14-day cookie",
            "It lasts fourteen days",
            "14\u{a0}days",
            "two weeks",
        ] {
            assert!(says_it(text), "{text}");
        }
        assert!(!says_it("Login fix 14ab12cd is done today."));
        assert!(!says_it("The login cookie now lasts 30 days."));
    }
}
