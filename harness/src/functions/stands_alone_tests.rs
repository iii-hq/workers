//! `/clear` in the queue of iii's own loop ([`crate::stands_alone`]).
use super::after_a_stop::{self, step, turn};
use super::*;
use crate::functions::stop_and_hold::{StopAndHoldRequest, handle as stop_and_hold};
use crate::held_queue::{ResumeQueuedRequest, resume};
use crate::state::{QueuedMessage, list_queued};
use crate::turn_loop::{end_turn, end_turn_as};

async fn write(stack: &Stack, text: &str, key: &str) -> SendResponse {
    let mut req = request("s", text, Some(key), None);
    req.options.as_mut().unwrap().hold_on_restart = true;
    Box::pin(handle_call(&stack.deps, req)).await.unwrap()
}

async fn rows(stack: &Stack) -> Vec<QueuedMessage> {
    list_queued(&stack.deps.iii, "s", 1000).await.unwrap()
}

/// The queue: the last letters of each key, a held one in brackets.
async fn queue(stack: &Stack) -> Vec<String> {
    let name = |row: QueuedMessage| {
        let key = row.entry_id.trim_start_matches("e_idem_").to_string();
        if row.held { format!("[{key}]") } else { key }
    };
    rows(stack).await.into_iter().map(name).collect()
}

fn transcript(stack: &Stack) -> Vec<String> {
    let data = stack.data.lock().unwrap();
    let entries = data.messages.get("s").cloned().unwrap_or_default();
    let id = |entry: Value| entry["entry_id"].as_str().unwrap().replace("e_idem_", "");
    entries.into_iter().map(id).collect()
}

/// `texts` wait behind a turn that runs, each under its key, in a chat where
/// something was said.
async fn waiting(texts: &[(&str, &str)]) -> Stack {
    let stack = after_a_stop::running().await;
    let said = json!({ "entry_id": "old", "message": { "role": "user",
        "content": [{ "type": "text", "text": "Old secret" }], "timestamp": 1 } });
    let messages = |data: &mut Data| data.messages.insert("s".into(), vec![said]);
    messages(&mut stack.data.lock().unwrap());
    for (text, key) in texts {
        assert_eq!(write(&stack, text, key).await.queued, Some(true), "{key}");
    }
    stack
}

async fn resumed(stack: &Stack) {
    let session_id = "s".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();
}

// Prevents: `/clear` read by the running agent, and a message written for the new
// session read in the old one (C7, C8).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_waits_its_turn_and_the_queue_keeps_its_order() {
    let stack = waiting(&[("before", "a"), ("/clear", "clear"), ("after", "b")]).await;

    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack), ["old", "a"]);
    assert_eq!(queue(&stack).await, ["clear", "b"]);
    let first = turn(&stack).await;
    assert_eq!(first.status, TurnStatus::Running);

    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack), ["old", "a", "clear", "b"]);
    assert!(queue(&stack).await.is_empty());
    let second = turn(&stack).await;
    assert_eq!(second.status, TurnStatus::Running);
    assert_ne!(second.turn_id, first.turn_id);
}

// Prevents: a turn with nothing to answer after a bare `/clear`, and a chat that says it
// goes on for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn alone_it_starts_no_turn() {
    let stack = waiting(&[("/clear", "clear")]).await;

    end_turn(&stack.deps, "s").await;

    assert_eq!(transcript(&stack), ["old", "clear"]);
    assert!(after_a_stop::started(&stack).is_empty());
    let ended = turn(&stack).await;
    assert_eq!(ended.status, TurnStatus::Completed);
    assert!(!ended.continues && !ended.queue_next && !ended.owes_completion);
}

// Prevents: `/clear` waking a paused queue, or running before what waits ahead of it (C9).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_a_paused_queue_it_waits_with_the_others() {
    let stack = waiting(&[("before", "a")]).await;
    let stop = json!({ "session_id": "s" });
    let stop: StopAndHoldRequest = serde_json::from_value(stop).unwrap();
    assert!(stop_and_hold(&stack.deps, stop).await.unwrap().held);
    step(&stack, after_a_stop::FIRST).await;

    assert_eq!(write(&stack, "/clear", "clear").await.queued, Some(true));
    assert_eq!(queue(&stack).await, ["[a]", "[clear]"]);
    assert!(after_a_stop::started(&stack).is_empty());

    resumed(&stack).await;
    assert!(!transcript(&stack).contains(&"clear".to_string()));
    assert_eq!(queue(&stack).await, ["clear"]);
    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack).last().unwrap(), "clear");
    assert!(queue(&stack).await.is_empty());
}

/// The answer meets a usage limit, and the chat waits for it.
async fn meets_its_limit(stack: &Stack) {
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.limits.carry_on = true;
    *stack.deps.config.write().await = std::sync::Arc::new(cfg);
    end_turn_as(&stack.deps, "s", true).await;
    assert!(crate::limit_wait::queue::still_waits(&stack.deps, "s").await);
}

// Prevents: `/clear` behind messages that wait for a usage limit left there for the
// person, or the chat cleared before they were read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn behind_what_waits_for_a_limit_it_waits_along() {
    let stack = waiting(&[("before", "a")]).await;
    meets_its_limit(&stack).await;

    assert_eq!(write(&stack, "/clear", "clear").await.queued, Some(true));
    let limit = Some(crate::held_queue::HeldFor::Limit);
    assert!(rows(&stack).await.iter().all(|row| row.held_for == limit));
    assert_eq!(queue(&stack).await, ["[a]", "[clear]"]);

    // Tried at once, ahead of both; then an answer gets through.
    write(&stack, "Try again", "now").await;
    assert_eq!(queue(&stack).await, ["[a]", "[clear]"]);
    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack).last().unwrap(), "a");
    assert_eq!(queue(&stack).await, ["clear"]);
    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack).last().unwrap(), "clear");
    assert!(queue(&stack).await.is_empty());
}

/// How often the run was told as over because its wait is. This stand-in hears no
/// events; the session's status is told with them.
fn told_over(stack: &Stack) -> usize {
    let data = stack.data.lock().unwrap();
    let is_told = |(id, status): &&(String, Value)| {
        id == "session::set-status" && status["reason"] == "no longer waits for its usage limit"
    };
    data.calls.iter().filter(is_told).count()
}

async fn stands_at_a_limit(stack: &Stack) -> bool {
    let asked = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
    let list = crate::limit_wait::list(&stack.deps, asked).await.unwrap();
    !list.waits.is_empty()
}

// Prevents: a `/clear` queued for after an answer clearing the chat because that answer
// met a usage limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_first_it_waits_for_the_answer_that_met_a_limit() {
    let stack = waiting(&[("/clear", "clear"), ("after", "b")]).await;

    meets_its_limit(&stack).await;

    assert_eq!(queue(&stack).await, ["[clear]", "[b]"]);
    write(&stack, "Try again", "now").await;
    end_turn(&stack.deps, "s").await;
    let said = transcript(&stack);
    assert_eq!(said[said.len() - 2..], ["clear", "b"]);
    assert!(queue(&stack).await.is_empty());
}

// Prevents: a fresh chat that stands at the limit of the answer above its line, so that it
// starts by itself later, or holds what agents and observers send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_one_leaves_no_limit_behind() {
    // Without the setting nothing waits, and the queue goes on after the failure.
    let stack = waiting(&[("/clear", "clear")]).await;
    end_turn_as(&stack.deps, "s", true).await;
    assert_eq!(transcript(&stack).last().unwrap(), "clear");
    assert!(!stands_at_a_limit(&stack).await);

    // With it, but the person said not to wait.
    let stack = waiting(&[]).await;
    meets_its_limit(&stack).await;
    let session_id = "s".to_string();
    crate::limit_wait::dont_wait(
        &stack.deps,
        crate::limit_wait::DontWaitRequest {
            session_id,
            by: None,
        },
    )
    .await
    .unwrap();
    write(&stack, "Try again", "now").await;
    assert_eq!(write(&stack, "/clear", "clear").await.queued, Some(true));
    end_turn_as(&stack.deps, "s", true).await;
    assert_eq!(transcript(&stack).last().unwrap(), "clear");
    assert!(!stands_at_a_limit(&stack).await);
}

// Prevents: a chat that carries on with an answer from before the fresh session, or
// offers to, once the limit is back, and a run nobody hears the end of.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_session_ends_the_wait_for_a_limit() {
    use crate::functions::resume::{WhyNot, get};
    let stack = waiting(&[]).await;
    meets_its_limit(&stack).await;
    assert_eq!(told_over(&stack), 0);

    assert_eq!(write(&stack, "/clear", "clear").await.cleared, Some(true));
    assert_eq!(told_over(&stack), 1);

    assert!(!crate::limit_wait::queue::still_waits(&stack.deps, "s").await);
    let asked = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
    let seen = get(&stack.deps, asked).await.unwrap();
    assert_eq!((seen.how, seen.why_not), (None, Some(WhyNot::Nothing)));
}

// Prevents: a run told as over while the queue goes on with its next message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_cleared_from_the_queue_is_over_only_when_nothing_follows() {
    for (behind, told) in [(None, 1), (Some(("after", "b")), 0)] {
        let texts: Vec<_> = [("/clear", "clear")].into_iter().chain(behind).collect();
        let stack = waiting(&texts).await;
        meets_its_limit(&stack).await;

        resumed(&stack).await;

        let gone_on = async {
            while !queue(&stack).await.is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        let gone_on = tokio::time::timeout(std::time::Duration::from_secs(5), gone_on);
        let gone_on = gone_on.await;
        gone_on.unwrap_or_else(|_| panic!("{behind:?}: the queue goes on"));
        assert!(!stands_at_a_limit(&stack).await, "{behind:?}");
        assert_eq!(told_over(&stack), told, "{behind:?}");
    }
}

// Prevents: the person's next message read in the old session, ahead of a held `/clear`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_message_goes_behind_a_held_one() {
    let stack = waiting(&[("/clear", "clear")]).await;
    assert!(after_a_stop::stop(&stack).await);
    step(&stack, after_a_stop::FIRST).await;
    assert_eq!(queue(&stack).await, ["[clear]"]);

    write(&stack, "New topic", "b").await;

    let said = transcript(&stack);
    assert_eq!(said[said.len() - 2..], ["clear", "b"]);
    assert!(queue(&stack).await.is_empty());
    assert_eq!(turn(&stack).await.status, TurnStatus::Running);
}

// Prevents: what the person set to be asked first being lost with a message that waits
// behind a held `/clear`, and runs with the options of the turn before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_that_asks_goes_with_the_message_behind_a_held_one() {
    let stack = waiting(&[("/clear", "clear")]).await;
    assert!(after_a_stop::stop(&stack).await);
    step(&stack, after_a_stop::FIRST).await;
    let policy = json!({ "allow": ["*"], "ask": ["shell::exec"] });
    let mut asks = request("s", "New topic", Some("b"), None);
    asks.options = serde_json::from_value(json!({ "functions": policy })).unwrap();

    Box::pin(handle_call(&stack.deps, asks)).await.unwrap();

    assert_eq!(transcript(&stack).last().unwrap(), "b");
    let running = turn(&stack).await;
    assert_eq!(running.status, TurnStatus::Running);
    let functions = running.options.functions.unwrap();
    assert_eq!(functions.ask, Some(vec!["shell::exec".to_string()]));
}

// Prevents: a stopped chat that clears itself, and what was meant for the new session
// written into the old one with nobody to answer it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_it_and_what_waits_behind_it() {
    let stack = waiting(&[("/clear", "clear"), ("after", "b")]).await;

    assert!(after_a_stop::stop(&stack).await);
    step(&stack, after_a_stop::FIRST).await;

    assert_eq!(queue(&stack).await, ["[clear]", "[b]"]);
    assert!(after_a_stop::started(&stack).is_empty());
    assert_eq!(turn(&stack).await.status, TurnStatus::Cancelled);
}

// Prevents: a "yes, go ahead" from before the Stop that waits behind the `/clear` and goes
// into the new session with what the person writes later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_gives_back_what_was_said_aloud_behind_it() {
    let stack = waiting(&[("/clear", "clear")]).await;
    let mut aloud = request("s", "Yes, go ahead", Some("said"), None);
    aloud.options = serde_json::from_value(json!({ "voice": { "returnable": true } })).unwrap();
    let sent = Box::pin(handle_call(&stack.deps, aloud)).await.unwrap();
    assert_eq!(sent.queued, Some(true));
    write(&stack, "after", "b").await;
    assert_eq!(queue(&stack).await, ["clear", "said", "b"]);

    assert!(after_a_stop::stop(&stack).await);
    step(&stack, after_a_stop::FIRST).await;

    assert_eq!(queue(&stack).await, ["[clear]", "[b]"]);
    assert!(!transcript(&stack).contains(&"said".to_string()));
}

// Prevents: a fresh session that takes an open card with it, and the message behind a
// refused one read in the old session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_one_is_held_with_the_rest_and_says_why() {
    let stack = waiting(&[("/clear", "clear"), ("after", "b")]).await;
    let card = serde_json::from_value(json!({ "questions": [{
        "header": "Tree", "question": "Which tree should go by the gate?",
        "options": [{ "label": "Pear" }, { "label": "Plum" }],
    }] }));
    crate::ask_store::accept_with(&stack.deps, "s", "t-s", "q1", &card.unwrap(), None)
        .await
        .unwrap();

    end_turn(&stack.deps, "s").await;

    assert_eq!(queue(&stack).await, ["[clear]", "[b]"]);
    let said = transcript(&stack);
    assert!(said[1].starts_with("clear_refused_"), "{said:?}");
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(after_a_stop::started(&stack).is_empty());
    assert!(!turn(&stack).await.continues);
}

// Prevents: a queue that stands still because the harness died between the end of a
// turn and the fresh session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_after_the_turns_end_loses_nothing() {
    let stack = waiting(&[("/clear", "clear"), ("after", "b")]).await;
    let mut ended = turn(&stack).await;
    ended.status = TurnStatus::Completed;
    (ended.continues, ended.queue_next) = (true, true);
    crate::state::put_turn(&stack.deps.iii, &ended, 1000)
        .await
        .unwrap();

    step(&stack, after_a_stop::FIRST).await;

    assert_eq!(transcript(&stack), ["old", "clear", "b"]);
    assert_eq!(turn(&stack).await.status, TurnStatus::Running);
}

// Prevents: a `/clear` typed into a queued message sent to the model as a word, and a
// command edited back into words still clearing the chat (C32).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_makes_a_command_of_a_message_and_back() {
    let stack = waiting(&[("first", "a"), ("second", "b")]).await;
    let edit = async |message: &str| {
        let req = json!({ "session_id": "s", "entry_id": "e_idem_a", "message": message });
        let req = serde_json::from_value(req).unwrap();
        assert!(edit_queued(&stack.deps, req).await.unwrap().updated);
        rows(&stack).await[0].alone
    };

    let clear = Some(crate::stands_alone::Alone::CLEAR);
    assert_eq!(edit("/clear").await, clear);
    assert_eq!(edit("not that").await, None);
    assert_eq!(queue(&stack).await, ["a", "b"]);
}

/// Waits until a turn has taken what was next: the queue goes on in the background.
async fn went_on(stack: &Stack) {
    let running = async {
        while turn(stack).await.status != TurnStatus::Running {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    let running = tokio::time::timeout(std::time::Duration::from_secs(20), running);
    running.await.expect("the queue goes on");
}

/// The turn is over, and nobody has looked at the queue since.
async fn ended_unseen(stack: &Stack) {
    let mut ended = turn(stack).await;
    ended.status = TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &ended, 1000)
        .await
        .unwrap();
}

// Prevents: a message written for the new session read in the old one, because the turn
// waits for a function and takes messages in at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_comes_behind_it_waits_while_a_function_runs_too() {
    let stack = waiting(&[]).await;
    after_a_stop::waits_for_a_function(&stack).await;

    assert_eq!(write(&stack, "/clear", "clear").await.queued, Some(true));
    assert_eq!(write(&stack, "New topic", "b").await.queued, Some(true));

    assert_eq!(transcript(&stack), ["old"]);
    assert_eq!(queue(&stack).await, ["clear", "b"]);
}

// Prevents: a `/clear` that nobody carries out, because the turn had looked at the queue
// for the last time when it came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_comes_as_the_turn_ends_is_carried_out() {
    let stack = waiting(&[]).await;
    let ending = stack.deps.locks.guard("s").await;
    write(&stack, "/clear", "clear").await;
    write(&stack, "New topic", "b").await;
    ended_unseen(&stack).await;
    drop(ending);

    went_on(&stack).await;

    assert_eq!(transcript(&stack), ["old", "clear", "b"]);
}

// Prevents: a chat in which nothing starts any more, because an ordinary message stands
// before the `/clear` that everything waits behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ordinary_message_before_it_goes_on_too() {
    let stack = waiting(&[("before", "a")]).await;
    let ending = stack.deps.locks.guard("s").await;
    write(&stack, "/clear", "clear").await;
    ended_unseen(&stack).await;
    drop(ending);

    went_on(&stack).await;

    assert_eq!(transcript(&stack), ["old", "a"]);
    assert_eq!(queue(&stack).await, ["clear"]);
}

// Prevents: a message with no turn, behind a `/clear` that was carried out just before the
// harness died and is still in the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_behind_one_that_ran_before_a_crash_gets_its_turn() {
    let stack = waiting(&[]).await;
    let ending = stack.deps.locks.guard("s").await;
    write(&stack, "/clear", "clear").await;
    let line = json!({ "entry_id": "e_idem_clear",
        "custom": { "custom_type": "compaction", "data": crate::fresh::line(1) } });
    let chat = |data: &mut Data| data.messages.get_mut("s").unwrap().push(line);
    chat(&mut stack.data.lock().unwrap());
    ended_unseen(&stack).await;
    let held = crate::held_queue::hold_at_boot(&stack.deps).await;
    assert_eq!(held.unwrap().len(), 1);
    drop(ending);

    write(&stack, "New topic", "b").await;

    assert_eq!(transcript(&stack), ["old", "clear", "b"]);
    assert!(queue(&stack).await.is_empty());
    assert_eq!(turn(&stack).await.status, TurnStatus::Running);
}

// Prevents: the message written right after a Stop read in the old session, ahead of the
// `/clear` that waited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_right_after_a_stop_goes_behind_it() {
    let stack = waiting(&[("/clear", "clear")]).await;
    assert!(after_a_stop::stop(&stack).await);
    write(&stack, "New topic", "b").await;

    step(&stack, after_a_stop::FIRST).await;
    went_on(&stack).await;

    let said = transcript(&stack);
    assert_eq!(said[said.len() - 2..], ["clear", "b"], "{said:?}");
}

// Prevents: an edit that is told it worked while the chat is cleared all the same, and
// whose text nobody ever reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_that_came_first_wins() {
    let stack = waiting(&[("/clear", "clear")]).await;
    let row = rows(&stack).await.remove(0);
    let claimed = crate::state::claim_queued(&stack.deps.iii, &row, 1000);
    let claimed = claimed.await.unwrap().unwrap();

    let edit = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(transcript(&stack), ["old"]);
        let edited = QueuedMessage {
            message: AgentMessage::user_text("Do this instead"),
            alone: None,
            after_turn: false,
            picks: None,
            ..row.clone()
        };
        crate::state::enqueue_message(&stack.deps.iii, &edited, 1000)
            .await
            .unwrap();
        drop(claimed);
    };
    tokio::join!(end_turn(&stack.deps, "s"), edit);

    let data = stack.data.lock().unwrap();
    let last = data.messages["s"].last().unwrap();
    assert_eq!(last["message"]["content"][0]["text"], "Do this instead");
}

// Prevents: the person's next message read in the old session, ahead of a `/clear` that is
// not held itself but waits behind a message that is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_goes_behind_one_that_waits_behind_a_held_message() {
    let stack = waiting(&[("before", "a")]).await;
    let ending = stack.deps.locks.guard("s").await;
    // Its client knows nothing of held messages.
    let clear = request("s", "/clear", Some("clear"), None);
    Box::pin(handle_call(&stack.deps, clear)).await.unwrap();
    ended_unseen(&stack).await;
    let held = crate::held_queue::hold_at_boot(&stack.deps).await;
    assert_eq!(held.unwrap().len(), 1);
    drop(ending);
    assert_eq!(queue(&stack).await, ["[a]", "clear"]);

    write(&stack, "New topic", "b").await;

    assert_eq!(transcript(&stack), ["old", "a"]);
    assert_eq!(queue(&stack).await, ["clear", "b"]);
}

// Prevents: a sub-agent's queue that stands still for good, behind a `/clear` its chat
// always refuses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agents_queue_takes_none() {
    let stack = waiting(&[("before", "a")]).await;
    stack.data.lock().unwrap().metadata = json!({ "parent_session_id": "p" });

    let sent = request("s", "/clear", Some("clear"), None);
    let sent = Box::pin(handle_call(&stack.deps, sent)).await.unwrap_err();
    let edit = json!({ "session_id": "s", "entry_id": "e_idem_a", "message": "/clear" });
    let edited = edit_queued(&stack.deps, serde_json::from_value(edit).unwrap()).await;

    for error in [sent, edited.unwrap_err()] {
        assert!(error.to_string().contains("not_clearable"), "{error}");
    }
    assert_eq!(queue(&stack).await, ["a"]);
    assert_eq!(rows(&stack).await[0].alone, None);
}

// Prevents: a chat cleared after a Stop, by a `/clear` from another tab that was on its way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_sent_before_a_stop_that_comes_after_it_is_held() {
    let stack = waiting(&[]).await;
    let sent_at = stack.deps.cancels.tick(None);
    let stop = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
    assert!(stop_and_hold(&stack.deps, stop).await.unwrap().held);

    let late = request("s", "/clear", Some("clear"), None);
    let late = clear(&stack.deps, late, None, false, Some(sent_at), None).await;
    assert_eq!(late.unwrap().queued, Some(true));
    step(&stack, after_a_stop::FIRST).await;

    assert_eq!(queue(&stack).await, ["[clear]"]);
    assert!(!transcript(&stack).contains(&"clear".to_string()));
}

// Prevents: a notification behind a held `/clear` that nobody answers after Resume, because
// the Stop before it counts for its turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_follows_it_after_resume_gets_its_turn() {
    let stack = waiting(&[("/clear", "clear")]).await;
    let clear = rows(&stack).await.remove(0);
    let note = QueuedMessage {
        id: "note".into(),
        entry_id: "note".into(),
        message: AgentMessage::user_text("[notification] done"),
        channel: Some(DeliveryChannel::Notification),
        written_at: None,
        alone: None,
        after_turn: false,
        picks: None,
        queued_at: clear.queued_at + 1,
        ..clear
    };
    crate::state::enqueue_message(&stack.deps.iii, &note, 1000)
        .await
        .unwrap();
    assert!(after_a_stop::stop(&stack).await);
    step(&stack, after_a_stop::FIRST).await;
    assert_eq!(queue(&stack).await, ["[clear]", "[note]"]);

    resumed(&stack).await;

    let said = transcript(&stack);
    assert_eq!(said[said.len() - 2..], ["clear", "note"], "{said:?}");
    let next = turn(&stack).await;
    assert_eq!(next.status, TurnStatus::Running);
    assert!(!next.abort);
}

// Prevents: a fresh session that is given the answer to a question it never asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cards_answer_goes_to_the_session_that_asked() {
    for waits_for_a_function in [false, true] {
        let stack = waiting(&[]).await;
        if waits_for_a_function {
            after_a_stop::waits_for_a_function(&stack).await;
        }
        write(&stack, "/clear", "clear").await;

        let answer = json!({ "session_id": "s", "message": "Tree: Pear",
            "idempotency_key": "ask:s/q1", "options": { "require_existing_session": true } });
        let answer = serde_json::from_value(answer).unwrap();
        Box::pin(handle_ask(&stack.deps, answer)).await.unwrap();

        let is_answer = |id: &String| id.starts_with("ask");
        if waits_for_a_function {
            assert!(transcript(&stack).last().is_some_and(is_answer));
            assert_eq!(queue(&stack).await, ["clear"]);
        } else {
            let queue = queue(&stack).await;
            assert!(is_answer(&queue[0]) && queue[1..] == ["clear"], "{queue:?}");
        }
    }
}

// Prevents: an answer in the person's own words that waits behind a `/clear` its card
// refused, and reaches only the session that never asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_in_their_own_words_goes_to_the_session_that_asked() {
    let stack = waiting(&[("/clear", "clear")]).await;
    let card = serde_json::from_value(json!({ "questions": [{
        "header": "Tree", "question": "Which tree should go by the gate?",
        "options": [{ "label": "Pear" }, { "label": "Plum" }],
    }] }));
    crate::ask_store::accept_with(&stack.deps, "s", "t-s", "q1", &card.unwrap(), None)
        .await
        .unwrap();
    end_turn(&stack.deps, "s").await;
    assert_eq!(queue(&stack).await, ["[clear]"]);

    write(&stack, "The pear, please", "b").await;

    assert_eq!(transcript(&stack).last().unwrap(), "b");
    assert_eq!(queue(&stack).await, ["[clear]"]);
    assert_eq!(turn(&stack).await.status, TurnStatus::Running);
}

#[path = "compact_in_queue_tests.rs"]
mod compact_in_queue;
#[path = "own_turn_tests.rs"]
mod own_turn;
