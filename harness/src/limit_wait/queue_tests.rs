//! The queue of a chat another harness runs, over the stand-ins of the
//! parent's `tests.rs`. iii's own loop is in
//! `functions/held_queue_tests.rs`.
use std::collections::HashMap;

use super::super::run::pass;
use super::super::tests::{
    HOUR, TURN, agent, at_limit, came, end, hit, set_carry_on, state, stored,
};
use super::super::{DontWaitRequest, dont_wait, setting_changed};
use super::*;
use crate::functions::ext_turn::tests::{Stack, report_req, request, start, stop_req};
use crate::functions::ext_turn::{delegate, report, swap_record};
use crate::functions::harnesses::{Route, resolve_route};
use crate::functions::hold_queued::{self, HoldQueuedRequest};
use crate::functions::send::StartOutcome;
use crate::held_queue::{ResumeQueuedRequest, resume};
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;
use serde_json::{Value, json};

/// The person writes into `s1`.
async fn says(stack: &Stack, text: &str) {
    let req = json!({ "session_id": "s1", "message": text, "idempotency_key": text });
    crate::functions::send::handle_call(&stack.deps, request(req))
        .await
        .unwrap();
}

/// An observer tells `s1` something.
async fn notified(stack: &Stack, entry_id: &str) -> StartOutcome {
    let message = AgentMessage::user_text("[notification] done");
    let origin = json!({ "notification": true });
    crate::functions::send::inject(&stack.deps, "s1", message, Some(entry_id), Some(&origin))
        .await
        .unwrap()
}

/// What waits, in order, and why it is held.
async fn rows(stack: &Stack) -> Vec<(String, Option<HeldFor>)> {
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000).await;
    let rows = rows.unwrap().into_iter();
    rows.map(|row| (row.entry_id, row.held_for.filter(|_| row.held)))
        .collect()
}

fn held(entries: &[&str], reason: HeldFor) -> Vec<(String, Option<HeldFor>)> {
    let row = |entry: &&str| (entry.to_string(), Some(reason));
    entries.iter().map(row).collect()
}

/// The person opens the message `entry_id` to edit it, or is done. Whether it is held now.
async fn editing(stack: &Stack, entry_id: &str, held: bool) -> bool {
    let req = HoldQueuedRequest {
        session_id: "s1".into(),
        entry_id: entry_id.into(),
        held,
        editor: None,
    };
    hold_queued::handle(&stack.deps, req).await.unwrap().held
}

/// The entries the turns so far were started with; none for a retry.
fn started_with(stack: &Stack) -> Vec<Value> {
    let turns = stack.calls(TURN);
    turns.iter().map(|t| t["user_entry_id"].clone()).collect()
}

/// `s1` hit its limit with two messages behind the answer.
async fn hit_with_a_queue() -> Stack {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    says(&stack, "second").await;
    says(&stack, "third").await;
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
    stack
}

/// The time has come, and the loop looks.
async fn carries_on(stack: &Stack) -> String {
    came(stack, "s1", 0).await;
    pass(&stack.deps, &mut HashMap::new()).await;
    stack.record("s1").await.turn_id
}

/// The answer got through, and the harness goes down before it does more.
async fn completes_unnoted(stack: &Stack) {
    let running = stack.record("s1").await;
    let mut done = running.clone();
    done.status = TurnStatus::Completed;
    done.ended_at = Some(AgentMessage::now_ms());
    let swapped = swap_record(&stack.deps, Some(&running), Some(&done)).await;
    assert!(swapped.unwrap());
}

const BOTH: [&str; 2] = ["e_idem_second", "e_idem_third"];

// Prevents: a queue that runs message by message into the same limit, and one
// that never goes on after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_waits_along_and_goes_on_after_the_answer() {
    let stack = hit_with_a_queue().await;
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
    assert_eq!(stack.calls(TURN).len(), 1);

    // The limit still holds.
    let turn = carries_on(&stack).await;
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
    assert_eq!(stack.calls(TURN).len(), 2);

    let turn = carries_on(&stack).await;
    end(&stack, "s1", &turn, json!({})).await;
    assert_eq!(started_with(&stack)[3], BOTH[0]);
    let second = stack.record("s1").await.turn_id;
    end(&stack, "s1", &second, json!({})).await;
    assert_eq!(started_with(&stack)[4], BOTH[1]);
    assert!(rows(&stack).await.is_empty());
}

// Prevents: an observer, another agent or a page that starts a chat into the
// limit it waits for, or whose message is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_no_person_sent_waits_along() {
    let stack = agent().await;
    let failed = hit(&stack).await;

    for _ in 0..2 {
        let outcome = notified(&stack, "e_fire").await;
        assert!(outcome.queued);
        assert_eq!(outcome.turn_id, failed);
    }
    assert_eq!(start(&stack, "from an agent").await, failed);
    let waiting = rows(&stack).await;
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    assert!(waiting.iter().all(|row| row.1 == Some(HeldFor::Limit)));
    assert_eq!(stack.calls(TURN).len(), 1);

    let turn = carries_on(&stack).await;
    end(&stack, "s1", &turn, json!({})).await;
    assert_eq!(started_with(&stack)[2], "e_fire");
}

/// A schedule writes into `s1`: nobody sits in front of it.
async fn scheduled(stack: &Stack) {
    let req = json!({ "session_id": "s1", "message": "every night",
        "options": { "carry_on": true } });
    crate::functions::send::handle(&stack.deps, request(req))
        .await
        .unwrap();
}

async fn waits_by(stack: &Stack) -> AskedBy {
    stored(stack, "s1").await.unwrap().shown.by
}

// Prevents: a schedule's message paused for good with nobody told, because the chat waits
// by the setting alone, which gives up after its third try.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_goes_on_trying_for_a_send_that_asked_for_it() {
    for came_during_the_turn in [true, false] {
        let stack = agent().await;
        let turn = start(&stack, "hello").await;
        if came_during_the_turn {
            scheduled(&stack).await;
        }
        end(&stack, "s1", &turn, at_limit(0)).await;
        if !came_during_the_turn {
            scheduled(&stack).await;
        }
        assert_eq!(waits_by(&stack).await, AskedBy::Send);
        let waiting = rows(&stack).await;
        assert_eq!(waiting.len(), 1, "{waiting:?}");
        for _ in 0..5 {
            let turn = carries_on(&stack).await;
            end(&stack, "s1", &turn, at_limit(0)).await;
            assert_eq!(state(&stack).await, Some(WaitState::Waiting));
            assert_eq!(rows(&stack).await, waiting);
        }
        let turn = carries_on(&stack).await;
        end(&stack, "s1", &turn, json!({})).await;
        assert_eq!(started_with(&stack).last().unwrap(), &json!(waiting[0].0));
    }
}

// Prevents: news in the queue that makes a wait of the setting one a send asked for, which
// switching the setting off no longer ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn news_in_the_queue_leaves_the_wait_as_it_was() {
    for came_during_the_turn in [true, false] {
        let stack = agent().await;
        let turn = start(&stack, "hello").await;
        if came_during_the_turn {
            notified(&stack, "e_fire").await;
        }
        end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
        if !came_during_the_turn {
            notified(&stack, "e_fire").await;
        }
        assert_eq!(rows(&stack).await, held(&["e_fire"], HeldFor::Limit));
        assert_eq!(waits_by(&stack).await, AskedBy::Setting);

        set_carry_on(&stack.deps, false).await;
        setting_changed(&stack.deps, false).await.unwrap();
        assert_eq!(state(&stack).await, Some(WaitState::Off));
        // It stands in sight, paused, with a Resume.
        assert_eq!(rows(&stack).await, held(&["e_fire"], HeldFor::Stop));
        assert_eq!(stack.calls(TURN).len(), 1);
    }
}

// Prevents: a person who knows better than the clock made to wait, and a queue
// that goes along into the limit when they were wrong.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_message_is_tried_at_once_and_ahead_of_the_queue() {
    let stack = hit_with_a_queue().await;

    says(&stack, "now").await;

    assert_eq!(started_with(&stack)[1], "e_idem_now");
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
    let turn = stack.record("s1").await.turn_id;
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));

    says(&stack, "again").await;
    let turn = stack.record("s1").await.turn_id;
    end(&stack, "s1", &turn, json!({})).await;
    assert_eq!(started_with(&stack)[3], BOTH[0]);
}

// Prevents: a Resume that is refused because the chat waits, that uses up one of its
// tries, or that ends the wait and leaves the queue behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_tries_at_once_and_a_refused_one_waits_on() {
    use crate::functions::resume::{WhyNot, get, resume};
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    says(&stack, "second").await;
    says(&stack, "third").await;
    // The provider names no time: the chat's own tries count.
    end(&stack, "s1", &turn, at_limit(0)).await;
    let wait = store::get(&stack.deps, "s1").await.unwrap().unwrap().shown;
    let ask = json!({ "session_id": "s1" });

    let seen = get(&stack.deps, serde_json::from_value(ask.clone()).unwrap());
    let seen = seen.await.unwrap();
    assert_eq!((seen.how, seen.why_not), (None, Some(WhyNot::Limit)));
    assert_eq!((seen.until_ms, seen.held), (wait.due_at_ms, 2));

    let click = || resume(&stack.deps, serde_json::from_value(ask.clone()).unwrap());
    let went_on = click().await.unwrap();
    assert_eq!((went_on.released, went_on.already), (0, false));
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
    assert_eq!(stack.calls(TURN).len(), 2);
    end(&stack, "s1", &went_on.turn_id.unwrap(), at_limit(0)).await;
    let after = store::get(&stack.deps, "s1").await.unwrap().unwrap().shown;
    assert_eq!((after.state, after.step), (WaitState::Waiting, wait.step));
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
    assert_eq!(stack.calls(TURN).len(), 2);

    let went_on = click().await.unwrap();
    end(&stack, "s1", &went_on.turn_id.unwrap(), json!({})).await;
    assert_eq!(state(&stack).await, None);
    assert_eq!(started_with(&stack)[3], BOTH[0]);
}

/// An agent that can start afresh, whose answer is about to meet the limit.
async fn clearable() -> (Stack, String) {
    let release = "agent::harness::release";
    let stack = Stack::new()
        .await
        .with_registry(&["agent::harness::describe", TURN, release])
        .await;
    let can = json!({ "stop": true, "retry": true, "clear": true });
    super::super::tests::describe(&stack, can);
    set_carry_on(&stack.deps, true).await;
    let turn = start(&stack, "hello").await;
    (stack, turn)
}

async fn clears(stack: &Stack) -> crate::functions::send::SendResponse {
    let req = json!({ "session_id": "s1", "message": "/clear", "idempotency_key": "clear" });
    crate::functions::send::handle_call(&stack.deps, request(req))
        .await
        .unwrap()
}

// Prevents: another harness's queue going on in the old session after the limit, or its
// `/clear` run before what waits ahead of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clear_waits_along_in_its_place() {
    let (stack, turn) = clearable().await;
    let released = || stack.calls("agent::harness::release").len();
    says(&stack, "second").await;
    assert_eq!(clears(&stack).await.queued, Some(true));
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    says(&stack, "now").await;
    let tried = stack.record("s1").await.turn_id;
    let waiting = ["e_idem_second", "e_idem_clear"];
    assert_eq!(rows(&stack).await, held(&waiting, HeldFor::Limit));

    end(&stack, "s1", &tried, json!({})).await;
    assert_eq!(
        (started_with(&stack)[2].as_str(), released()),
        (Some("e_idem_second"), 0)
    );
    let second = stack.record("s1").await.turn_id;
    end(&stack, "s1", &second, json!({})).await;

    // Once the agent's worker has the answer to its report.
    let gone_on = async {
        while !rows(&stack).await.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    let gone_on = tokio::time::timeout(std::time::Duration::from_secs(5), gone_on);
    gone_on.await.expect("the queue goes on");
    assert_eq!(released(), 1);
    assert_eq!(state(&stack).await, None);
    assert_eq!(stack.calls(TURN).len(), 3);
}

// Prevents: another harness's fresh session that carries on with the answer from before
// it, or offers to.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clear_with_nothing_before_it_ends_the_wait() {
    use crate::functions::resume::{WhyNot, get};
    let (stack, turn) = clearable().await;
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    assert_eq!(state(&stack).await, Some(WaitState::Waiting));

    assert_eq!(clears(&stack).await.cleared, Some(true));

    let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
    let ends: Vec<_> = ends
        .iter()
        .map(|end| (&end["turn_id"], &end["terminal"]))
        .collect();
    assert_eq!(
        ends,
        [(&json!(turn), &json!(false)), (&json!(turn), &json!(true))]
    );
    assert_eq!(state(&stack).await, None);
    pass(&stack.deps, &mut HashMap::new()).await;
    assert_eq!(stack.calls(TURN).len(), 1);
    let asked = serde_json::from_value(json!({ "session_id": "s1" })).unwrap();
    let seen = get(&stack.deps, asked).await.unwrap();
    assert_eq!((seen.how, seen.why_not), (None, Some(WhyNot::Nothing)));
}

// Prevents: "Don't wait" that sends the whole queue off, or leaves it held for
// a limit nobody waits for any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_that_ends_without_an_answer_leaves_the_queue_paused() {
    for way in ["dont-wait", "stop", "setting", "late"] {
        let stack = hit_with_a_queue().await;
        let deps = &stack.deps;
        let session_id = "s1".to_string();
        // One of them is open to edit meanwhile.
        assert!(editing(&stack, BOTH[1], true).await);
        match way {
            "dont-wait" => {
                let by = None;
                dont_wait(deps, DontWaitRequest { session_id, by })
                    .await
                    .unwrap();
            }
            "stop" => {
                crate::functions::stop::handle(deps, stop_req(None))
                    .await
                    .unwrap();
            }
            "setting" => {
                set_carry_on(deps, false).await;
                setting_changed(deps, false).await.unwrap();
            }
            _ => {
                came(&stack, "s1", 25 * HOUR).await;
                pass(deps, &mut HashMap::new()).await;
            }
        }
        assert_ne!(state(&stack).await, Some(WaitState::Waiting), "{way}");
        assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop), "{way}");
        assert!(editing(&stack, BOTH[1], false).await, "{way}");
        assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop), "{way}");
        assert_eq!(stack.calls(TURN).len(), 1, "{way}");
    }
}

// Prevents: a message that goes out into the limit because the person closed its edit, and
// one that the end of the limit sends while they still change it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_open_to_edit_waits_for_the_person_and_for_the_limit() {
    let stack = hit_with_a_queue().await;
    assert!(editing(&stack, BOTH[0], true).await);
    assert!(editing(&stack, BOTH[0], false).await);
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
    assert_eq!(stack.calls(TURN).len(), 1);

    assert!(editing(&stack, BOTH[1], true).await);
    crate::held_queue::release_after_limit(&stack.deps, "s1")
        .await
        .unwrap();
    let still = rows(&stack).await.into_iter().find(|(id, _)| id == BOTH[1]);
    assert_eq!(still, Some((BOTH[1].to_string(), Some(HeldFor::Edit))));
}

// Prevents: what the person writes after stopping a try held for the limit they no
// longer wait for, with nothing that ever starts it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_after_stopping_a_try_goes_on_with_the_queue() {
    // Also when the Stop could not note that the wait is over: the turn's end does.
    for noted in [true, false] {
        let stack = hit_with_a_queue().await;
        let turn = carries_on(&stack).await;
        stack.data.lock().unwrap().fail_limit_swap = !noted;
        crate::functions::stop::handle(&stack.deps, stop_req(None))
            .await
            .unwrap();
        stack.data.lock().unwrap().fail_limit_swap = false;
        assert_eq!(state(&stack).await != Some(WaitState::Waiting), noted);
        assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop));

        // Its agent has not stopped yet.
        says(&stack, "instead").await;
        end(&stack, "s1", &turn, json!({ "status": "cancelled" })).await;
        assert_ne!(state(&stack).await, Some(WaitState::Waiting));

        // As after any Stop: their next message takes what waited along, before it.
        assert_eq!(started_with(&stack)[2], BOTH[0]);
        let left = [(BOTH[1].to_string(), None), ("e_idem_instead".into(), None)];
        assert_eq!(rows(&stack).await, left, "noted: {noted}");
    }
}

// Prevents: what came during the last try sent into the limit, because the harness
// went down between giving up and holding it, and tells of the turn's end again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_last_try_told_again_still_holds_what_came_during_it() {
    let stack = agent().await;
    hit(&stack).await;
    let turn = carries_on(&stack).await;
    notified(&stack, "e_fire").await;
    assert_eq!(rows(&stack).await, [("e_fire".to_string(), None)]);
    let running = stack.record("s1").await;
    let mut failed = running.clone();
    failed.status = TurnStatus::Failed;
    failed.ended_at = Some(AgentMessage::now_ms());
    failed.failure = Some(super::super::tests::limit_failure(None));
    let swapped = swap_record(&stack.deps, Some(&running), Some(&failed)).await;
    assert!(swapped.unwrap());
    store::update(&stack.deps, "s1", |wait| {
        let mut wait = wait.cloned().unwrap();
        wait.shown.turn_id = turn.clone();
        wait.shown.trying = None;
        super::super::decide::end_wait(&mut wait, WaitState::GaveUp);
        Ok(Some(wait))
    })
    .await
    .unwrap();

    super::super::foreign_turn_ended(&stack.deps, &failed).await;
    assert_eq!(state(&stack).await, Some(WaitState::GaveUp));
    assert_eq!(rows(&stack).await, held(&["e_fire"], HeldFor::Stop));
}

// Prevents: a chat that gave up and then sends what came meanwhile into the
// limit it gave up on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_gives_up_leaves_its_queue_paused() {
    // Refused each time, or cut off with nobody able to say whether it got through.
    let cut_off = json!({ "status": "failed", "reason": "cut off",
        "failure": { "code": "router/provider_transient", "retryable": true } });
    for (how, left) in [(at_limit(0), Some(WaitState::GaveUp)), (cut_off, None)] {
        let stack = agent().await;
        let turn = start(&stack, "hello").await;
        end(&stack, "s1", &turn, at_limit(0)).await;
        while state(&stack).await == Some(WaitState::Waiting) {
            let turn = carries_on(&stack).await;
            if stack.calls(TURN).len() == 4 {
                says(&stack, "second").await;
                says(&stack, "third").await;
                assert!(editing(&stack, BOTH[1], true).await);
            }
            end(&stack, "s1", &turn, how.clone()).await;
            assert!(stack.calls(TURN).len() <= 4);
        }
        assert_eq!(state(&stack).await, left);
        assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop));
        // What was open to edit does not go out either once the person is done.
        assert!(editing(&stack, BOTH[1], false).await);
        assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop));
        assert_eq!(stack.calls(TURN).len(), 4);
    }
}

// Prevents: a queue released with nobody to start it, because the harness went
// down between the answer and noting it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_nobody_noted_still_lets_the_queue_go() {
    let stack = hit_with_a_queue().await;
    carries_on(&stack).await;
    completes_unnoted(&stack).await;

    carries_on(&stack).await;

    assert_eq!(started_with(&stack)[2], BOTH[0]);
    assert_eq!(rows(&stack).await, [(BOTH[1].to_string(), None)]);
}

// Prevents: the same queue left with nobody who looks at it, when its first message
// can't start then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_that_cannot_start_after_an_answer_nobody_noted_is_paused() {
    let stack = hit_with_a_queue().await;
    carries_on(&stack).await;
    completes_unnoted(&stack).await;
    stack.data.lock().unwrap().fail_append = true;

    carries_on(&stack).await;

    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop));
    assert_eq!(stack.calls(TURN).len(), 2);
}

// Prevents: the same after an answer that was noted: held for a limit that is over, they
// would start by themselves after the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_that_cannot_start_after_the_answer_is_paused() {
    let stack = hit_with_a_queue().await;
    let turn = carries_on(&stack).await;
    stack.data.lock().unwrap().fail_append = true;

    let done = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    let ended = report(&stack.deps, report_req(done)).await;

    assert!(ended.is_err());
    assert!(stored(&stack, "s1").await.is_none());
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop));
}

// Prevents: a chat that says it tries its limit again when that try never began.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_that_could_not_start_is_no_try() {
    let stack = hit_with_a_queue().await;
    stack.data.lock().unwrap().fail_append = true;

    let session_id = "s1".into();
    let resumed = resume(&stack.deps, ResumeQueuedRequest { session_id }).await;

    assert!(resumed.is_err());
    let wait = stored(&stack, "s1").await.unwrap();
    assert_eq!(wait.shown.state, WaitState::Waiting);
    assert_eq!(wait.shown.trying, None);
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));
}

// Prevents: what the person writes read after the whole queue, because the message
// before it never reached the agent and goes first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn behind_a_message_handed_over_again_the_persons_next_goes_ahead_of_the_queue() {
    let stack = agent().await;
    let turn = start(&stack, "hello").await;
    says(&stack, "second").await;
    let mut refused = at_limit(AgentMessage::now_ms() + HOUR);
    refused["undelivered"] = json!(true);
    end(&stack, "s1", &turn, refused).await;

    says(&stack, "now").await;

    let order: Vec<String> = rows(&stack).await.into_iter().map(|row| row.0).collect();
    assert_eq!(order, ["e_idem_now", BOTH[0]]);
    let handed_over = stack.record("s1").await.turn_id;
    end(&stack, "s1", &handed_over, json!({})).await;
    assert_eq!(started_with(&stack)[2], "e_idem_now");
}

// Prevents: a parent that waits for hours for a task its sub-agent never began.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_that_waits_takes_no_new_task() {
    let stack = agent().await;
    hit(&stack).await;
    let route = resolve_route(&stack.deps, None, Some("s1")).await;
    let Route::Foreign(target) = route.unwrap().0 else {
        panic!("another harness runs it");
    };
    let task = AgentMessage::user_text("next task");
    let opts = Default::default();
    let refused = delegate(&stack.deps, &target, "s1", task, opts, true).await;
    let code = refused.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("child_waits_for_limit"));
    assert!(rows(&stack).await.is_empty());
    assert_eq!(stack.calls(TURN).len(), 1);
}

// Prevents: a change for whoever has not switched the setting on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_setting_off_the_queue_goes_on_as_before() {
    let stack = agent().await;
    set_carry_on(&stack.deps, false).await;
    let turn = start(&stack, "hello").await;
    says(&stack, "second").await;
    end(&stack, "s1", &turn, at_limit(AgentMessage::now_ms() + HOUR)).await;
    assert_eq!(started_with(&stack)[1], BOTH[0]);
    assert!(rows(&stack).await.is_empty());

    // And one that cannot start leaves the chat at the limit it met.
    let turn = stack.record("s1").await.turn_id;
    says(&stack, "third").await;
    stack.data.lock().unwrap().fail_append = true;
    let mut body = at_limit(AgentMessage::now_ms() + HOUR);
    body["session_id"] = json!("s1");
    body["turn_id"] = json!(turn);
    body["kind"] = json!("completed");
    let ended = crate::functions::ext_turn::report(&stack.deps, report_req(body)).await;
    assert!(ended.is_err());
    assert_eq!(state(&stack).await, Some(WaitState::Off));
}

// Prevents: messages held for good, because the harness went down between the
// end of a wait and its queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_pauses_what_is_held_for_a_limit_nobody_waits_for() {
    let stack = hit_with_a_queue().await;
    recover(&stack.deps).await.unwrap();
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Limit));

    store::update(&stack.deps, "s1", |_| Ok(None))
        .await
        .unwrap();
    recover(&stack.deps).await.unwrap();
    assert_eq!(rows(&stack).await, held(&BOTH, HeldFor::Stop));
}
