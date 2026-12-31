use std::sync::atomic::Ordering;

use serde_json::Value;

use super::record::{Checked, Goal, is_same};
use super::store::read;
use super::turns::{start_next, turn_ended};
use super::*;
use crate::deps::Deps;
use crate::functions::ext_turn::tests::{Stack, request};
use crate::functions::send::{self, SendResponse};
use crate::functions::stop::{self, StopRequest};
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnFailure, TurnFailureDetails, TurnRecord, TurnStatus};

const TIMEOUT: u64 = 1_000;

#[test]
fn what_follows_the_command_says_what_to_do() {
    for (text, command) in [
        ("/goal", Command::Show),
        (" /Goal\n", Command::Show),
        ("/goal Clear", Command::Clear),
        ("/GOAL pause", Command::Pause),
        ("/goal  resume ", Command::Resume),
        (
            "/goal\nAll tests pass",
            Command::Set("All tests pass".into()),
        ),
        // Not alone, so it is part of what to reach.
        (
            "/goal clear the table",
            Command::Set("clear the table".into()),
        ),
    ] {
        assert_eq!(parse(text), Some(command), "{text}");
    }
    for text in [
        "/goals",
        "please /goal",
        "/goalkeeper x",
        "goal",
        "",
        "/ goal x",
    ] {
        assert_eq!(parse(text), None, "{text}");
    }
}

#[test]
fn a_reason_said_in_other_words_is_the_same() {
    for (one, other) in [
        (
            "The test empty_input still fails.",
            "the test empty_input still FAILS",
        ),
        (
            "The test empty_input still fails.",
            "Test empty_input still fails",
        ),
        (
            "The text shows no output of the tests.",
            "The text shows no test output, no output of the tests.",
        ),
        ("登录页还缺少", "登录页还缺少。"),
    ] {
        assert!(is_same(one, other), "{one} / {other}");
    }
    for (one, other) in [
        // Progress.
        ("3 tests still fail.", "2 tests still fail."),
        (
            "The login page is missing.",
            "The settings page has no title.",
        ),
        (
            "The test empty_input still fails.",
            "The test long_input still fails.",
        ),
        ("", ""),
    ] {
        assert!(!is_same(one, other), "{one} / {other}");
    }
}

fn goal() -> Goal {
    serde_json::from_value(json!({
        "id": "goal_1", "session_id": "s1", "objective": "All tests pass", "status": "active",
        "turn": 1, "max_turns": 25, "started_at": 10, "asked_at": 10, "set_at": 10,
        "checks": 0, "same_reason": 0, "failed_checks": 0, "cost_micros": 0, "revision": 1,
        "run": 1, "process": "p"
    }))
    .unwrap()
}

fn says(met: Option<bool>, reason: &str) -> Result<Checked, String> {
    Ok(Checked {
        met,
        asks: false,
        reason: reason.into(),
        cost_micros: 2,
    })
}

#[test]
fn met_is_only_said_with_the_models_reason() {
    let met = goal().after_check(&says(Some(true), "The output shows 12 passed"), 5);
    assert_eq!((met.status, met.checks), (GoalStatus::Met, 1));
    assert_eq!(
        met.message.as_deref(),
        Some("The model says the goal is met: The output shows 12 passed.")
    );
    // A claim that nothing shows is not met, and no failed check either.
    let open = goal().after_check(&says(None, "No output is shown."), 5);
    assert_eq!((open.status, open.failed_checks), (GoalStatus::Active, 0));
    assert_eq!(open.last_check.unwrap().met, None);
}

#[test]
fn three_checks_with_the_same_reason_pause_it() {
    let reasons = [
        "The page is missing.",
        "the page is missing",
        "Page is missing!",
    ];
    let mut now = goal();
    for reason in reasons {
        assert_eq!(now.status, GoalStatus::Active);
        now = now.after_check(&says(Some(false), reason), 5);
    }
    assert_eq!(now.why, Some(GoalWhy::SameReason));
    assert_eq!((now.checks, now.view().cost_usd), (3, 0.000_006));

    let mut now = goal();
    for reason in [
        reasons[0],
        reasons[1],
        "The tests fail.",
        reasons[0],
        reasons[1],
    ] {
        now = now.after_check(&says(Some(false), reason), 5);
        assert_eq!(now.status, GoalStatus::Active, "{reason}");
    }
}

#[test]
fn a_question_waits_for_the_person_unless_the_goal_is_met() {
    let asks = |met| {
        let checked = says(met, "It asks which name to use").unwrap();
        Ok(Checked {
            asks: true,
            ..checked
        })
    };
    // Also in the last turn, and when it is the same for the third time.
    let last = Goal {
        turn: 25,
        same_reason: 2,
        last_check: Some(GoalCheck {
            met: Some(false),
            reason: "It asks which name to use".into(),
            at: 4,
        }),
        ..goal()
    };
    for now in [goal(), last] {
        for met in [Some(false), None] {
            let waits = now.after_check(&asks(met), 5);
            assert_eq!(
                (waits.status, waits.why),
                (GoalStatus::Waiting, Some(GoalWhy::Question))
            );
            assert_eq!(waits.turn, now.turn);
        }
        assert_eq!(
            now.after_check(&asks(Some(true)), 5).status,
            GoalStatus::Met
        );
    }
}

#[test]
fn the_last_turn_is_checked_and_then_it_pauses() {
    let last = Goal { turn: 25, ..goal() };
    let paused = last.after_check(&says(Some(false), "The page is missing"), 5);
    assert_eq!(
        (paused.status, paused.why),
        (GoalStatus::Paused, Some(GoalWhy::TurnLimit))
    );
    let message = paused.message.unwrap();
    assert!(message.contains("25 turns") && message.contains("The page is missing."));
    let met = last.after_check(&says(Some(true), "It is there"), 5);
    assert_eq!(met.status, GoalStatus::Met);
}

#[test]
fn two_failed_checks_in_a_row_pause_it() {
    let failed = || Err("no model could answer".to_string());
    let once = goal().after_check(&failed(), 5);
    assert_eq!((once.status, once.checks), (GoalStatus::Active, 0));
    let answered = once.after_check(&says(Some(false), "The page is missing"), 5);
    assert_eq!(
        answered.after_check(&failed(), 5).status,
        GoalStatus::Active
    );
    let twice = once.after_check(&failed(), 5);
    assert_eq!(twice.why, Some(GoalWhy::CheckFailed));
    assert!(twice.message.unwrap().contains("nobody could check"));
}

/// A chat of iii's own loop whose last turn, `t_old`, ended.
async fn chat() -> Stack {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().patch_meta = true;
    let mut last = crate::types::turn::tests::record();
    last.session_id = "s1".into();
    last.turn_id = "t_old".into();
    last.status = TurnStatus::Completed;
    put(&stack.deps, &last).await;
    stack
}

async fn put(deps: &Deps, turn: &TurnRecord) {
    crate::state::put_turn(&deps.iii, turn, TIMEOUT)
        .await
        .unwrap();
}

async fn turn(stack: &Stack) -> TurnRecord {
    let turn = crate::state::get_turn(&stack.deps.iii, "s1", TIMEOUT).await;
    turn.unwrap().unwrap()
}

async fn stored(stack: &Stack) -> Goal {
    read(&stack.deps, "s1").await.unwrap().unwrap()
}

/// The person types `text`.
async fn types(stack: &Stack, text: &str) -> Result<SendResponse, HarnessError> {
    let asked_at = stack.deps.cancels.tick(None);
    let typed = json!({ "session_id": "s1", "message": text,
        "idempotency_key": format!("k{asked_at}") });
    send_typed(stack, typed, Some(asked_at)).await
}

async fn send_typed(
    stack: &Stack,
    typed: Value,
    asked_at: Option<i64>,
) -> Result<SendResponse, HarnessError> {
    let req = request(typed.clone());
    let command = parse(typed["message"].as_str().unwrap()).unwrap();
    let chat = stack.deps.session().await.stored("s1").await?;
    handle(&stack.deps, req, command, chat, asked_at).await
}

fn verdict(met: Value, reason: &str) -> Value {
    json!({ "met": met, "reason": reason, "model": "p::small",
        "usage": { "input": 10, "output": 2, "cost_usd": 0.001 } })
}

/// The next checks answer these.
fn will_say(stack: &Stack, verdicts: &[(Value, &str)]) {
    let verdicts = verdicts
        .iter()
        .map(|(met, reason)| verdict(met.clone(), reason));
    stack.data.lock().unwrap().checks = verdicts.collect();
}

/// The chat's turn is stored as completed with `reply`.
async fn completes(stack: &Stack, reply: &str) -> TurnRecord {
    let mut turn = turn(stack).await;
    turn.status = TurnStatus::Completed;
    turn.result = Some(json!(reply));
    put(&stack.deps, &turn).await;
    turn
}

/// The turns the goal started, by the messages it wrote for them.
fn next_messages(stack: &Stack) -> Vec<Value> {
    let mut entries = stack.appended("s1");
    entries.retain(|entry| entry["origin"][ORIGIN_KEY].is_object());
    entries
}

/// What the chat says about its goal, in order.
fn said(stack: &Stack) -> Vec<String> {
    let entries = stack.appended("s1");
    let notices = entries
        .iter()
        .filter(|entry| entry["custom"]["custom_type"] == "notice")
        .map(|entry| &entry["custom"]["data"]);
    notices
        .filter(|data| data["reason"] == "goal")
        .map(|data| data["message"].as_str().unwrap().to_string())
        .collect()
}

fn mirrored(stack: &Stack) -> Value {
    stack.data.lock().unwrap().metadata[METADATA_KEY].clone()
}

/// The same chat in another harness process on the same engine.
fn another_harness(stack: &Stack) -> Deps {
    let mut deps = stack.deps.clone();
    deps.locks = crate::locks::SessionLocks::new();
    deps.cancels = crate::locks::TurnCancels::new();
    deps.arriving = crate::inflight::InflightSteps::new();
    deps.goals = Goals::default();
    deps
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_goal_starts_with_the_persons_words() {
    let stack = chat().await;
    let answer = types(&stack, "/Goal All tests pass").await.unwrap();
    let goal = answer.goal.unwrap();
    assert_eq!(
        (goal.status, goal.turn, goal.max_turns),
        (GoalStatus::Active, 1, 25)
    );
    assert_eq!(mirrored(&stack), json!(goal));
    let turn = turn(&stack).await;
    assert_eq!(
        (turn.turn_id, turn.status),
        (answer.turn_id, TurnStatus::Running)
    );

    let entries = stack.appended("s1");
    let message = entries
        .iter()
        .find(|e| e["message"]["role"] == "user")
        .unwrap();
    assert_eq!(message["message"]["content"][0]["text"], "All tests pass");
    assert!(message["origin"].is_null());
    let told = |e: &&Value| e["custom"]["custom_type"] == crate::window::MODEL_NOTICE;
    assert_eq!(entries.iter().filter(told).count(), 1);
    assert_eq!(said(&stack).len(), 1);

    let shown = types(&stack, "/goal").await.unwrap().goal.unwrap();
    assert_eq!(shown, goal);
    assert_eq!(said(&stack).len(), 1);
}

/// A client puts lines out of a file behind the words, as a text of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_comes_with_the_words_is_no_part_of_the_goal() {
    let stack = chat().await;
    let lines = "<attached-file path=\"a.rs\">fn main() {}</attached-file>";
    let content = json!([{ "type": "text", "text": "/goal Fix a.rs" },
        { "type": "text", "text": lines }]);
    let req = request(json!({ "session_id": "s1", "idempotency_key": "k",
        "message": { "role": "user", "content": content, "timestamp": 1 } }));
    let command = send::goal_command(&req.message).unwrap();
    let chat = stack.deps.session().await.stored("s1").await.unwrap();
    let asked_at = Some(stack.deps.cancels.tick(None));
    let answer = handle(&stack.deps, req, command, chat, asked_at).await;
    assert_eq!(answer.unwrap().goal.unwrap().objective, "Fix a.rs");

    let entries = stack.appended("s1");
    let message = entries.iter().find(|e| e["message"]["role"] == "user");
    let content = &message.unwrap()["message"]["content"];
    assert_eq!(
        (&content[0]["text"], &content[1]["text"]),
        (&json!("Fix a.rs"), &json!(lines))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_send_sets_the_goal_once() {
    let stack = chat().await;
    let typed = json!({ "session_id": "s1", "message": "/goal All tests pass",
        "idempotency_key": "k" });
    let asked_at = Some(stack.deps.cancels.tick(None));
    let first = send_typed(&stack, typed.clone(), asked_at).await.unwrap();
    let later = Some(stack.deps.cancels.tick(None));
    let again = send_typed(&stack, typed.clone(), later).await.unwrap();
    assert_eq!(
        (again.deduplicated, &again.turn_id),
        (Some(true), &first.turn_id)
    );
    // Its idempotency record was lost.
    let idem = |(scope, _): &(String, String)| scope == crate::state::IDEM_SCOPE;
    stack.data.lock().unwrap().state.retain(|key, _| !idem(key));
    let later = Some(stack.deps.cancels.tick(None));
    let again = send_typed(&stack, typed, later).await.unwrap();
    assert_eq!(
        (again.deduplicated, &again.turn_id),
        (Some(true), &first.turn_id)
    );
    assert_eq!(again.goal, first.goal);
    assert_eq!(said(&stack).len(), 1);
}

/// A new chat: the first step can't run before the agent's note is in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_can_start_with_a_goal() {
    let stack = Stack::new().await;
    let asked_at = stack.deps.cancels.tick(None);
    let req = request(json!({ "message": "/goal All tests pass", "model": "m",
        "idempotency_key": "k" }));
    let command = parse("/goal All tests pass").unwrap();
    let answer = handle(&stack.deps, req, command, None, Some(asked_at)).await;
    let answer = answer.unwrap();
    let goal = read(&stack.deps, &answer.session_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((goal.id, goal.turn), (answer.goal.unwrap().id, 1));
    assert_eq!(stack.appended(&answer.session_id).len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_turn_follows_another_until_the_model_says_it_is_met() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(
        &stack,
        &[
            (Value::Null, "No output of the tests is shown"),
            (json!(true), "The output shows 12 passed"),
        ],
    );
    let first = completes(&stack, "Done, all tests pass.").await;
    turn_ended(&stack.deps, &first, true).await;
    let next = next_messages(&stack);
    assert_eq!(next.len(), 1);
    let text = next[0]["message"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("No output of the tests is shown."), "{text}");
    assert!(text.contains("All tests pass") && text.contains("turn 2 of 25"));
    let second = turn(&stack).await;
    assert_eq!(second.status, TurnStatus::Running);
    assert_eq!(second.written_at, None, "it is no person's message");
    assert_eq!(mirrored(&stack)["turn"], 2);

    let second = completes(&stack, "12 passed, 0 failed").await;
    turn_ended(&stack.deps, &second, true).await;
    assert_eq!(next_messages(&stack).len(), 1);
    assert_eq!(turn(&stack).await.turn_id, second.turn_id);
    let shown = mirrored(&stack);
    assert_eq!(
        (&shown["status"], &shown["checks"]),
        (&json!("met"), &json!(2))
    );
    assert_eq!(shown["cost_usd"], 0.002);
    assert_eq!(
        said(&stack).last().unwrap(),
        "The model says the goal is met: The output shows 12 passed."
    );
    // Only what the check takes: any other field is refused.
    let checks = stack.calls("router::goal-check");
    assert_eq!(
        checks[0],
        json!({ "goal": "All tests pass", "text": "Done, all tests pass." })
    );
}

/// A goal lets the chat work longer, never with more than it was given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn its_turns_may_call_what_the_last_one_could() {
    let stack = chat().await;
    let mut last = turn(&stack).await;
    let policy = crate::types::turn::FunctionPolicy {
        allow: vec!["session::messages".into()],
        deny: vec!["shell::*".into()],
        ..Default::default()
    };
    last.options.functions = Some(policy);
    put(&stack.deps, &last).await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(false), "No test ran")]);
    let first = completes(&stack, "Not yet.").await;
    turn_ended(&stack.deps, &first, true).await;
    let next = turn(&stack).await;
    assert_ne!(next.turn_id, first.turn_id);
    assert_eq!(next.options.functions, last.options.functions);
    assert_eq!(first.options.functions, last.options.functions);
}

/// A step delivered again, and two harnesses on one engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_turn_is_followed_by_exactly_one() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(
        &stack,
        &[
            (json!(false), "A"),
            (json!(false), "B"),
            (json!(false), "C"),
        ],
    );
    let first = completes(&stack, "Not yet.").await;
    let other = another_harness(&stack);
    other.goals.recovered.store(true, Ordering::Release);
    tokio::join!(
        turn_ended(&stack.deps, &first, true),
        turn_ended(&stack.deps, &first, true),
        turn_ended(&other, &first, true),
    );
    turn_ended(&other, &first, true).await;
    assert_eq!(stack.calls("router::goal-check").len(), 1);
    assert_eq!(next_messages(&stack).len(), 1);
    assert_eq!(stored(&stack).await.turn, 2);

    // Both go on from the same state, past the check.
    completes(&stack, "Not yet.").await;
    let goal = stored(&stack).await;
    let (here, there) = tokio::join!(
        start_next(&stack.deps, &goal, None),
        start_next(&other, &goal, None)
    );
    here.unwrap();
    there.unwrap();
    assert_eq!(next_messages(&stack).len(), 2);
    assert_eq!(stored(&stack).await.turn, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_of_the_person_goes_first() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(false), "The page is missing")]);
    let first = completes(&stack, "Not yet.").await;
    let arriving = stack.deps.arriving.enter("s1");
    let deps = stack.deps.clone();
    let ended = first.clone();
    let job = tokio::spawn(async move { turn_ended(&deps, &ended, true).await });
    while stack.calls("router::goal-check").is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    // Its turn is seeded under the chat's lock, before the message counts as arrived.
    let mut theirs = first;
    theirs.turn_id = "t_person".into();
    theirs.status = TurnStatus::Running;
    let seeding = stack.deps.locks.guard("s1").await;
    put(&stack.deps, &theirs).await;
    drop(seeding);
    drop(arriving);
    job.await.unwrap();
    assert!(next_messages(&stack).is_empty());
    assert_eq!(turn(&stack).await.turn_id, "t_person");
    let goal = stored(&stack).await;
    assert_eq!((goal.status, goal.turn), (GoalStatus::Active, 1));

    will_say(&stack, &[(json!(false), "The tests fail")]);
    let theirs = completes(&stack, "Here you are.").await;
    turn_ended(&stack.deps, &theirs, true).await;
    assert_eq!(next_messages(&stack).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_it_is_paused_until_a_person_resumes_it() {
    let mut stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let first = completes(&stack, "Not yet.").await;
    will_say(&stack, &[(json!(false), "A"), (json!(false), "B")]);

    // The harness starts again, and a step is delivered before it has looked
    // through the goals.
    stack.deps.goals = Goals::default();
    turn_ended(&stack.deps, &first, true).await;
    let goal = stored(&stack).await;
    assert_eq!(
        (goal.status, goal.why),
        (GoalStatus::Paused, Some(GoalWhy::Restart))
    );
    recover_at_boot(&stack.deps).await;
    turn_ended(&stack.deps, &first, true).await;
    assert!(next_messages(&stack).is_empty());
    assert!(stack.calls("router::goal-check").is_empty());
    assert_eq!(mirrored(&stack)["why"], "restart");
    let restarted = "The goal is paused because the harness restarted. Resume it to go on.";
    assert_eq!(said(&stack)[1..], [restarted]);

    let resumed = types(&stack, "/goal resume").await.unwrap().goal.unwrap();
    assert_eq!(resumed.status, GoalStatus::Active);
    settled(&stack, |stack| next_messages(stack).len() == 1).await;
    // Another restart finds it running again.
    stack.deps.goals = Goals::default();
    recover_at_boot(&stack.deps).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Paused);
}

/// Waits for a job in the background.
async fn settled(stack: &Stack, done: impl Fn(&Stack) -> bool) {
    let looks = async {
        while !done(stack) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    let limit = std::time::Duration::from_secs(5);
    tokio::time::timeout(limit, looks)
        .await
        .expect("the job ended");
}

fn row(key: &str) -> (String, String) {
    (SCOPE.to_string(), key.to_string())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_it_for_good() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let first = completes(&stack, "Not yet.").await;
    let stop = StopRequest {
        session_id: "s1".into(),
        ..Default::default()
    };
    stop::handle(&stack.deps, stop).await.unwrap();
    turn_ended(&stack.deps, &first, true).await;
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
    settled(&stack, |stack| mirrored(stack).is_null()).await;
    assert_eq!(
        said(&stack)[1..],
        ["The goal ended because the chat was stopped."]
    );
    assert!(next_messages(&stack).is_empty());
    let error = types(&stack, "/goal resume").await.unwrap_err();
    assert!(error.to_string().contains("no_goal"), "{error}");
}

/// Prevents: a turn that starts by itself after the person stopped the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_during_the_check_or_right_before_the_next_turn_counts() {
    // While the check runs.
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(false), "The page is missing")]);
    let first = completes(&stack, "Not yet.").await;
    let ended = ("router::goal-check", row("s1"), Value::Null);
    stack.data.lock().unwrap().during = Some(ended);
    turn_ended(&stack.deps, &first, true).await;
    assert!(next_messages(&stack).is_empty());
    assert_eq!(turn(&stack).await.turn_id, first.turn_id);

    // After the turn was counted, while its message is written.
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(false), "The page is missing")]);
    let first = completes(&stack, "Not yet.").await;
    let ended = ("session::append", row("s1"), Value::Null);
    stack.data.lock().unwrap().during = Some(ended);
    turn_ended(&stack.deps, &first, true).await;
    let started = turn(&stack).await;
    assert_ne!(started.turn_id, first.turn_id);
    assert!(
        started.abort,
        "its first step ends it before the agent runs"
    );
    assert!(stack.deps.cancels.is_fired(&started.turn_id));

    // Said, but not yet written.
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(false), "The page is missing")]);
    let first = completes(&stack, "Not yet.").await;
    let asked_at = stack.deps.cancels.tick(None);
    stack.deps.cancels.note_stop("s1", asked_at);
    turn_ended(&stack.deps, &first, true).await;
    assert!(next_messages(&stack).is_empty());
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_from_before_leaves_a_new_goal_alone() {
    let stack = chat().await;
    let stopped_at = stack.deps.cancels.tick(None);
    types(&stack, "/goal All tests pass").await.unwrap();
    let mut old = turn(&stack).await;
    old.status = TurnStatus::Cancelled;
    old.stopped_at = Some(stopped_at);
    turn_ended(&stack.deps, &old, true).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Active);
    old.stopped_at = Some(stack.deps.cancels.tick(None));
    turn_ended(&stack.deps, &old, true).await;
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
}

/// The client names the turn it shows, which ended just before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_of_the_turn_before_stops_the_one_that_followed() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(false), "The page is missing")]);
    let first = completes(&stack, "Not yet.").await;
    turn_ended(&stack.deps, &first, true).await;
    let stop = |turn_id: &str| StopRequest {
        session_id: "s1".into(),
        turn_id: Some(turn_id.into()),
        ..Default::default()
    };
    let unknown = stop::handle(&stack.deps, stop("t_old")).await.unwrap();
    assert!(!unknown.stopping);
    assert_eq!(stored(&stack).await.status, GoalStatus::Active);
    // The person's own message runs: the stop came too late for it.
    let shown = serde_json::to_value(stored(&stack).await).unwrap();
    let mut theirs = shown.clone();
    theirs["followed_turn"] = json!("t_older");
    stack.data.lock().unwrap().state.insert(row("s1"), theirs);
    let late = stop::handle(&stack.deps, stop(&first.turn_id)).await;
    assert!(!late.unwrap().stopping);
    assert!(!turn(&stack).await.abort);
    stack.data.lock().unwrap().state.insert(row("s1"), shown);
    let stopped = stop::handle(&stack.deps, stop(&first.turn_id))
        .await
        .unwrap();
    assert!(stopped.stopping);
    assert!(turn(&stack).await.abort);
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
}

fn reason_of(error: &HarnessError) -> String {
    let error: Value = serde_json::from_str(&error.to_string()).unwrap();
    assert_eq!(error["code"], "goal_refused");
    error["reason"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_but_a_person_uses_the_command() {
    let stack = chat().await;
    let words = [
        "/goal All tests pass",
        "/goal resume",
        "/goal pause",
        "/goal clear",
        "/goal",
    ];
    for text in words {
        let req =
            || request(json!({ "session_id": "s1", "message": text, "idempotency_key": text }));
        // A call inside the harness, one the engine names no caller for, and
        // an agent's own.
        let error = send::handle(&stack.deps, req()).await.unwrap_err();
        assert_eq!(reason_of(&error), "not_a_person", "{text}");
        let error = send::handle_call(&stack.deps, req()).await.unwrap_err();
        assert_eq!(reason_of(&error), "not_a_person", "{text}");
        let sent = send::handle_from_invoke(&stack.deps, req(), "s_agent", false).await;
        assert_eq!(reason_of(&sent.unwrap_err()), "not_a_person", "{text}");
    }
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
    assert!(stack.appended("s1").is_empty());
    assert_eq!(turn(&stack).await.turn_id, "t_old");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_can_have_no_goal_says_why() {
    for (metadata, reason) in [
        (json!({ "read_only": true }), "read_only"),
        (json!({ "parent_session_id": "s0" }), "sub_agent"),
        (json!({ "side_chat_of": "s0" }), "side_chat"),
    ] {
        let stack = chat().await;
        stack.data.lock().unwrap().metadata = metadata;
        let error = types(&stack, "/goal All tests pass").await.unwrap_err();
        assert_eq!(reason_of(&error), reason);
        assert!(read(&stack.deps, "s1").await.unwrap().is_none());
    }
    let stack = chat().await;
    for text in ["/goal", "/goal clear", "/goal pause", "/goal resume"] {
        let error = types(&stack, text).await.unwrap_err();
        assert_eq!(reason_of(&error), "no_goal", "{text}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_cannot_be_sent_leaves_no_goal() {
    let stack = chat().await;
    stack.data.lock().unwrap().fail_append = true;
    types(&stack, "/goal All tests pass").await.unwrap_err();
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
    assert!(mirrored(&stack).is_null());

    // One it would have replaced is still there, and says that it waits.
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    completes(&stack, "Not yet.").await;
    stack.data.lock().unwrap().fail_append = true;
    types(&stack, "/goal Something else").await.unwrap_err();
    let goal = stored(&stack).await;
    assert_eq!(
        (goal.objective.as_str(), goal.status),
        ("All tests pass", GoalStatus::Paused)
    );
}

// Prevents: a goal for the night that stops after 25 turns whatever the person set.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_goal_runs_as_many_turns_as_the_settings_say() {
    let stack = chat().await;
    let set = async |turns: u32| {
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.goal_max_turns = turns;
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
    };
    set(5).await;
    let goal = types(&stack, "/goal All tests pass").await.unwrap().goal;
    assert_eq!(goal.unwrap().max_turns, 5);
    let mut used = serde_json::to_value(stored(&stack).await).unwrap();
    used["turn"] = json!(5);
    used["status"] = json!("paused");
    stack.data.lock().unwrap().state.insert(row("s1"), used);
    // 0 counts as 1.
    set(0).await;
    let resumed = types(&stack, "/goal resume").await.unwrap().goal.unwrap();
    assert_eq!((resumed.turn, resumed.max_turns), (5, 6));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_goal_waits_for_the_person() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let paused = types(&stack, "/goal pause").await.unwrap().goal.unwrap();
    assert_eq!(
        (paused.status, paused.why),
        (GoalStatus::Paused, Some(GoalWhy::Person))
    );
    let first = completes(&stack, "Not yet.").await;
    turn_ended(&stack.deps, &first, true).await;
    assert!(stack.calls("router::goal-check").is_empty());

    // It used its turns up, too.
    let mut used = serde_json::to_value(stored(&stack).await).unwrap();
    used["turn"] = json!(25);
    used["same_reason"] = json!(2);
    stack.data.lock().unwrap().state.insert(row("s1"), used);
    let resumed = types(&stack, "/goal resume").await.unwrap().goal.unwrap();
    assert_eq!((resumed.turn, resumed.max_turns), (25, 50));
    settled(&stack, |stack| next_messages(stack).len() == 1).await;
    let goal = stored(&stack).await;
    assert_eq!((goal.turn, goal.same_reason), (26, 0));

    let cleared = types(&stack, "/goal clear").await.unwrap().goal.unwrap();
    assert_eq!(
        (cleared.status, cleared.why),
        (GoalStatus::Ended, Some(GoalWhy::Cleared))
    );
    assert!(mirrored(&stack).is_null());
    assert_eq!(said(&stack).last().unwrap(), "The goal was cleared.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_makes_it_wait_and_costs_no_turn() {
    let stack = chat().await;
    let answer = types(&stack, "/goal All tests pass").await.unwrap();
    let ask = serde_json::from_value(json!({ "questions": [{ "header": "Builds",
        "question": "How?", "options": [{ "label": "Isolate" }, { "label": "Allow" }] }] }))
    .unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &answer.turn_id, "q1", &ask)
        .await
        .unwrap();
    let asked = completes(&stack, "How should I build?").await;
    turn_ended(&stack.deps, &asked, true).await;
    let goal = stored(&stack).await;
    assert_eq!(
        (goal.status, goal.why),
        (GoalStatus::Waiting, Some(GoalWhy::Question))
    );
    assert!(stack.calls("router::goal-check").is_empty());
    assert_eq!(
        said(&stack).last().unwrap(),
        "The goal waits for your answer."
    );
    // Another goal would leave the question standing.
    let error = types(&stack, "/goal Something else").await.unwrap_err();
    assert_eq!(reason_of(&error), "open_card");

    // The answer runs a turn of its own.
    let is_card = |(scope, _): &(String, String)| scope == crate::ask_store::SCOPE;
    stack
        .data
        .lock()
        .unwrap()
        .state
        .retain(|key, _| !is_card(key));
    will_say(&stack, &[(json!(false), "The page is missing")]);
    let mut answered = asked;
    answered.turn_id = "t_answer".into();
    put(&stack.deps, &answered).await;
    turn_ended(&stack.deps, &answered, true).await;
    assert_eq!(next_messages(&stack).len(), 1);
    assert_eq!(stored(&stack).await.turn, 2);
}

/// The person takes the message back that set it, or makes it another one,
/// before the running turn is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_goal_ends_with_its_waiting_message() {
    for edit in [false, true] {
        let stack = chat().await;
        let mut running = turn(&stack).await;
        running.status = TurnStatus::Running;
        put(&stack.deps, &running).await;
        types(&stack, "/goal All tests pass").await.unwrap();
        let entry_id = stored(&stack).await.message_id.unwrap();
        let rows = crate::state::list_queued(&stack.deps.iii, "s1", TIMEOUT).await;
        assert_eq!(rows.unwrap()[0].entry_id, entry_id);
        assert_eq!(mirrored(&stack)["message_id"], json!(entry_id));

        let other = send::UnqueueRequest {
            session_id: "s1".into(),
            entry_id: "e_idem_other".into(),
        };
        assert!(!send::unqueue(&stack.deps, other).await.unwrap().removed);
        assert_eq!(stored(&stack).await.status, GoalStatus::Active);

        if edit {
            let req = json!({ "session_id": "s1", "entry_id": entry_id, "message": "Look first" });
            let req = serde_json::from_value(req).unwrap();
            let edited = send::edit_queued(&stack.deps, req).await.unwrap();
            assert!(edited.updated);
        } else {
            let req = send::UnqueueRequest {
                session_id: "s1".into(),
                entry_id,
            };
            assert!(send::unqueue(&stack.deps, req).await.unwrap().removed);
        }
        assert!(read(&stack.deps, "s1").await.unwrap().is_none());
        assert!(said(&stack).last().unwrap().contains("taken back"));
    }
}

/// "Try again" pressed before the goal was told of the failure.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_goes_before_the_pause_it_answers() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let before = stored(&stack).await;
    let failed_turn = turn(&stack).await.turn_id;
    let asked_at = stack.deps.cancels.tick(None);
    let stopped_at = stack.deps.cancels.tick(None);
    after_retry(&stack.deps, "s1", &failed_turn, asked_at).await;
    let late = "The goal is paused because the turn failed.".to_string();
    super::ends::pause(&stack.deps, &before, GoalWhy::TurnFailed, late).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Active);
    // Setting it is all the chat was told.
    assert_eq!(said(&stack).len(), 1);

    // A stop pressed while the new turn was being started.
    assert!(stop(&stack.deps, "s1", stopped_at, None).await);
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_pauses_it_and_says_why() {
    let failure = |code: &str, usage_limit: bool| TurnFailure {
        code: code.into(),
        retryable: false,
        details: usage_limit.then(|| TurnFailureDetails {
            usage_limit: true,
            ..Default::default()
        }),
    };
    for (failure, why, says) in [
        (
            failure("llm.usage_limit", false),
            GoalWhy::UsageLimit,
            "usage limit",
        ),
        (failure("other", true), GoalWhy::UsageLimit, "usage limit"),
        (
            failure("harness.budget_exceeded", false),
            GoalWhy::Budget,
            "budget",
        ),
        (
            failure("router/provider_down", false),
            GoalWhy::TurnFailed,
            "The provider is down.",
        ),
    ] {
        let stack = chat().await;
        types(&stack, "/goal All tests pass").await.unwrap();
        let mut failed = turn(&stack).await;
        failed.status = TurnStatus::Failed;
        failed.result_error = Some("The provider is down".into());
        failed.failure = Some(failure);
        put(&stack.deps, &failed).await;
        turn_ended(&stack.deps, &failed, true).await;
        let goal = stored(&stack).await;
        assert_eq!((goal.status, goal.why), (GoalStatus::Paused, Some(why)));
        assert!(said(&stack).last().unwrap().contains(says), "{goal:?}");

        // The person's "Try again" lets it go on with that turn.
        let asked_at = stack.deps.cancels.tick(None);
        // Another one that failed since is none of the goal's.
        after_retry(&stack.deps, "s1", "t_later", asked_at).await;
        assert_eq!(stored(&stack).await.status, GoalStatus::Paused);
        after_retry(&stack.deps, "s1", &failed.turn_id, asked_at).await;
        assert_eq!(stored(&stack).await.status, GoalStatus::Active);
        types(&stack, "/goal pause").await.unwrap();
        after_retry(&stack.deps, "s1", &failed.turn_id, asked_at).await;
        assert_eq!(stored(&stack).await.status, GoalStatus::Paused);
    }
}

/// Nothing it waited for reports any more, and nobody stopped it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_cancelled_without_a_stop_pauses_it() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let mut ended = turn(&stack).await;
    ended.status = TurnStatus::Cancelled;
    put(&stack.deps, &ended).await;
    turn_ended(&stack.deps, &ended, true).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Paused);
}

/// The person closed the card, and the agent hears nothing: no turn follows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_closed_without_an_answer_pauses_it() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    completes(&stack, "How should I build?").await;
    let mut waiting = serde_json::to_value(stored(&stack).await).unwrap();
    waiting["status"] = json!("waiting");
    waiting["why"] = json!("question");
    waiting["ended_turn"] = json!("t_before");
    stack
        .data
        .lock()
        .unwrap()
        .state
        .insert(row("s1"), waiting.clone());
    // The last turn is another one, such as an answer's: its end counts.
    unanswered(&stack.deps, "s1");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Waiting);
    waiting["ended_turn"] = json!(turn(&stack).await.turn_id);
    stack.data.lock().unwrap().state.insert(row("s1"), waiting);
    unanswered(&stack.deps, "s1");
    settled(&stack, |stack| mirrored(stack)["status"] == "paused").await;
}

/// Without a card, in the agent's own words: only the check can tell.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_question_in_plain_words_waits_for_what_the_person_writes() {
    let stack = chat().await;
    types(&stack, "/goal Rename the project").await.unwrap();
    will_say(&stack, &[(json!(false), "The package has its old name")]);
    stack.data.lock().unwrap().checks[0]["asks"] = json!(true);
    let asked = completes(&stack, "Shall I rename the public package too?").await;
    turn_ended(&stack.deps, &asked, true).await;
    let goal = stored(&stack).await;
    assert_eq!(
        (goal.status, goal.why),
        (GoalStatus::Waiting, Some(GoalWhy::Question))
    );
    assert_eq!(goal.last_check.unwrap().met, Some(false));
    assert!(next_messages(&stack).is_empty());
    assert_eq!(turn(&stack).await.turn_id, asked.turn_id);

    // Another worker's message starts a turn, and answers nothing.
    let mut others = asked.clone();
    others.turn_id = "t_others".into();
    others.written_at = None;
    put(&stack.deps, &others).await;
    turn_ended(&stack.deps, &others, true).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Waiting);
    assert_eq!(stack.calls("router::goal-check").len(), 1);

    // What the person writes starts a turn. The goal runs from then on, and
    // the end of that turn is checked.
    let answer = json!({ "session_id": "s1", "message": "Yes, that too", "idempotency_key": "a" });
    send::handle_call(&stack.deps, request(answer))
        .await
        .unwrap();
    settled(&stack, |stack| mirrored(stack)["status"] == "active").await;
    will_say(&stack, &[(json!(false), "The guide has its old name")]);
    let answered = completes(&stack, "The package is renamed.").await;
    assert_ne!(answered.turn_id, asked.turn_id);
    turn_ended(&stack.deps, &answered, true).await;
    let goal = stored(&stack).await;
    assert_eq!((goal.status, goal.turn), (GoalStatus::Active, 2));
    assert_eq!(next_messages(&stack).len(), 1);
}

/// It was paused when the turn asked, so no job took that turn's end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resumed_behind_a_question_it_waits_for_that_turn() {
    let stack = chat().await;
    let answer = types(&stack, "/goal All tests pass").await.unwrap();
    let ask = serde_json::from_value(json!({ "questions": [{ "header": "Builds",
        "question": "How?", "options": [{ "label": "Isolate" }, { "label": "Allow" }] }] }))
    .unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &answer.turn_id, "q1", &ask)
        .await
        .unwrap();
    types(&stack, "/goal pause").await.unwrap();
    completes(&stack, "How should I build?").await;
    types(&stack, "/goal resume").await.unwrap();
    settled(&stack, |stack| mirrored(stack)["status"] == "waiting").await;
    assert_eq!(stored(&stack).await.ended_turn, Some(answer.turn_id));
}

/// Through the turn loop's own end of a turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_turn_loop_tells_a_goal_that_its_turn_failed() {
    let stack = chat().await;
    let answer = types(&stack, "/goal All tests pass").await.unwrap();
    crate::turn_loop::fail_turn(&stack.deps, "s1", &answer.turn_id, "it broke")
        .await
        .unwrap();
    settled(&stack, |stack| mirrored(stack)["status"] == "paused").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn when_nobody_can_check_it_pauses() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let first = completes(&stack, "Not yet.").await;
    turn_ended(&stack.deps, &first, true).await;
    assert_eq!(stack.calls("router::goal-check").len(), 2);
    assert_eq!(stored(&stack).await.why, Some(GoalWhy::CheckFailed));
    assert!(next_messages(&stack).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_check_gets_only_the_end_of_the_reply() {
    let stack = chat().await;
    stack.data.lock().unwrap().metadata = json!({ "project_id": "prj_1" });
    types(&stack, "/goal All tests pass").await.unwrap();
    will_say(&stack, &[(json!(true), "It says so")]);
    let long = format!("START{}END", "é".repeat(20_000));
    let first = completes(&stack, &long).await;
    turn_ended(&stack.deps, &first, true).await;
    let check = &stack.calls("router::goal-check")[0];
    let text = check["text"].as_str().unwrap();
    // More than it reads, or the text would look whole to the model.
    assert_eq!(text.chars().count(), 9_000);
    assert!(text.ends_with("END"));
    assert_eq!(check["scope"], json!(["project:prj_1"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_session_ends_it() {
    let stack = chat().await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let first = completes(&stack, "Not yet.").await;
    let clear = json!({ "session_id": "s1", "message": "/clear", "idempotency_key": "c" });
    let cleared = send::handle_call(&stack.deps, request(clear))
        .await
        .unwrap();
    assert_eq!(cleared.cleared, Some(true));
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
    assert_eq!(
        said(&stack).last().unwrap(),
        "The goal ended with the fresh session."
    );
    turn_ended(&stack.deps, &first, true).await;
    assert!(next_messages(&stack).is_empty());
}

// Prevents: `/clear`, then `/goal`: the goal gone before its first turn when the
// `/clear` ran, and after a Stop the command written to the agent as a message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_goal_set_behind_a_waiting_clear_is_the_new_sessions() {
    for stopped in [false, true] {
        let stack = chat().await;
        types(&stack, "/goal Old work").await.unwrap();
        let clear = json!({ "session_id": "s1", "message": "/clear",
            "idempotency_key": "clear", "options": { "hold_on_restart": true } });
        let clear = Box::pin(send::handle_call(&stack.deps, request(clear)));
        assert_eq!(clear.await.unwrap().queued, Some(true));
        if stopped {
            let hold = serde_json::from_value(json!({ "session_id": "s1" })).unwrap();
            let held = crate::functions::stop_and_hold::handle(&stack.deps, hold).await;
            assert!(held.unwrap().held);
            settled(&stack, |stack| said(stack).len() > 1).await;
            let mut last = turn(&stack).await;
            last.status = TurnStatus::Cancelled;
            last.continues = false;
            put(&stack.deps, &last).await;
        }
        let rows = crate::state::list_queued(&stack.deps.iii, "s1", TIMEOUT).await;
        assert_eq!(rows.unwrap()[0].held, stopped);

        types(&stack, "/goal All tests pass").await.unwrap();
        if !stopped {
            crate::turn_loop::end_turn(&stack.deps, "s1").await;
        }

        let goal = stored(&stack).await;
        assert_eq!(goal.objective, "All tests pass", "stopped: {stopped}");
        assert_eq!((goal.status, goal.turn), (GoalStatus::Active, 1));
        let entries = stack.appended("s1");
        let at = |id: &str| entries.iter().position(|entry| entry["entry_id"] == id);
        let line = at("e_idem_clear").expect("the line is drawn");
        assert_eq!(entries[line]["custom"]["custom_type"], "compaction");
        assert!(at(&goal.message_id.unwrap()).unwrap() > line);
        assert!(
            !said(&stack)
                .iter()
                .any(|text| text.contains("fresh session"))
        );
        assert_eq!(turn(&stack).await.status, TurnStatus::Running);
    }
}

// Prevents: a goal behind a held `/clear` met or paused by the old session's turn, such
// as the one that an answered card starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_before_its_message_says_nothing_about_a_goal() {
    let stack = chat().await;
    let mut running = turn(&stack).await;
    running.status = TurnStatus::Running;
    put(&stack.deps, &running).await;
    types(&stack, "/goal All tests pass").await.unwrap();
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", TIMEOUT).await;
    let row = rows.unwrap().remove(0);
    will_say(&stack, &[(json!(true), "The output shows 12 passed")]);

    let mut other = completes(&stack, "12 passed").await;
    other.created_at = AgentMessage::now_ms();
    turn_ended(&stack.deps, &other, true).await;
    other.status = TurnStatus::Failed;
    turn_ended(&stack.deps, &other, true).await;
    let goal = stored(&stack).await;
    assert_eq!((goal.status, goal.checks), (GoalStatus::Active, 0));

    // Its message is read: the same end counts.
    let taken = crate::state::delete_queued(&stack.deps.iii, "s1", &row.id, TIMEOUT).await;
    taken.unwrap();
    other.status = TurnStatus::Completed;
    turn_ended(&stack.deps, &other, true).await;
    assert_eq!(stored(&stack).await.status, GoalStatus::Met);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_without_a_goal_costs_one_read() {
    let stack = chat().await;
    let last = turn(&stack).await;
    let before = stack.data.lock().unwrap().calls.len();
    turn_ended(&stack.deps, &last, true).await;
    let mut calls = stack.data.lock().unwrap().calls[before..].to_vec();
    // The connection's own.
    calls.retain(|(function, _)| !function.starts_with("engine::"));
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].1["scope"], SCOPE);
}

/// `/goal` in a chat that `harness` runs, whose agent lists `commands`: what
/// its worker got, or why it was refused.
async fn sent_to(harness: &str, commands: Value) -> Result<Vec<Value>, HarnessError> {
    let id = |function: &str| format!("{harness}::harness::{function}");
    let ids = [id("describe"), id("turn"), id("commands")];
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let stack = Stack::new().await.with_registry(&ids).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.harness = json!(harness);
        data.commands = commands;
        let described = json!({ "id": harness, "name": "Agent", "worker": "agent",
            "state": "ready", "capabilities": { "goal": true } });
        data.describe.insert(harness.into(), described);
    }
    let req = json!({ "session_id": "s1", "message": "/goal All tests pass" });
    let sent = send::handle(&stack.deps, request(req)).await;
    assert!(read(&stack.deps, "s1").await.unwrap().is_none());
    sent.map(|_| stack.calls(&id("turn")))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_harness_keeps_its_own_command() {
    let turns = sent_to("claude-code", Value::Null).await.unwrap();
    let message = turns[0]["message"].to_string();
    assert!(message.contains("/goal All tests pass"), "{message}");
    let has = json!({ "commands": [{ "name": "goal" }] });
    assert_eq!(sent_to("acp-fake", has).await.unwrap().len(), 1);
    let lacks = json!({ "commands": [{ "name": "review" }] });
    let refused = sent_to("acp-fake", lacks).await.unwrap_err();
    assert_eq!(reason_of(&refused), "not_supported");
}

/// The time a goal is set decides which turns are about it.
#[test]
fn a_turn_that_ended_as_the_goal_was_set_says_nothing_about_it() {
    let goal = goal();
    let mut turn = crate::types::turn::tests::record();
    turn.created_at = 5;
    assert!(!goal.is_worked_on_by(&turn));
    turn.written_at = Some(10);
    assert!(goal.is_worked_on_by(&turn));
    turn.written_at = None;
    turn.created_at = AgentMessage::now_ms();
    assert!(goal.is_worked_on_by(&turn));
}
