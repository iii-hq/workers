//! Messages held over a restart ([`crate::held_queue`]) in a session another
//! harness runs, which takes one message per turn.
use super::*;
use crate::functions::stop_and_hold::{self, StopAndHoldRequest};
use crate::held_queue::{HeldFor, ResumeQueuedRequest, after_restart, hold_at_boot, resume};

const TURN: &str = "acp-fake::harness::turn";

async fn write(stack: &Stack, text: &str, key: &str) -> SendResponse {
    try_write(stack, text, key).await.unwrap()
}

async fn try_write(stack: &Stack, text: &str, key: &str) -> Result<SendResponse, HarnessError> {
    let req = request(
        json!({ "session_id": "s1", "message": text, "idempotency_key": key,
        "options": { "hold_on_restart": true } }),
    );
    crate::functions::send::handle_call(&stack.deps, req).await
}

async fn held(stack: &Stack) -> usize {
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000);
    let rows = rows.await.unwrap();
    rows.iter().filter(|row| row.held).count()
}

/// The running turn ends; answers what the harness was given since.
async fn end(stack: &Stack) {
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    let done = serde_json::from_value(done).unwrap();
    assert!(report(&stack.deps, done).await.unwrap().ok);
}

fn given(stack: &Stack) -> Vec<String> {
    let calls = stack.calls(TURN);
    let id = |call: &Value| call["user_entry_id"].as_str().unwrap().to_string();
    calls.iter().map(id).collect()
}

/// Two messages wait behind a running turn, the harness starts again, and the
/// turn ends.
async fn restarted() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    for (text, key) in [("running", "k0"), ("first", "k1"), ("second", "k2")] {
        write(&stack, text, key).await;
    }
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 2);
    end(&stack).await;
    stack
}

// Prevents: the end of the turn the restart cut starting what was queued.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_turn_starts_no_held_message() {
    let stack = restarted().await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_starts_the_first_and_the_next_follows() {
    let stack = restarted().await;
    let request = || ResumeQueuedRequest {
        session_id: "s1".into(),
    };

    assert_eq!(resume(&stack.deps, request()).await.unwrap().resumed, 2);

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    assert_eq!(resume(&stack.deps, request()).await.unwrap().resumed, 0);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1", "e_idem_k2"]);
}

// Prevents: Resume writing the messages into the chat as failed when the
// other harness has not come back yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_without_the_other_harness_changes_nothing() {
    let stack = restarted()
        .await
        .with_registry(&["acp-fake::harness::describe"])
        .await;
    let session_id = "s1".into();

    let refused = resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap_err();

    assert_eq!(
        refused.rejected_code().as_deref(),
        Some("harness_unavailable")
    );
    assert_eq!(held(&stack).await, 2);
    assert_eq!(stack.appended("s1").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_next_message_starts_at_once_and_they_follow() {
    let stack = restarted().await;

    write(&stack, "something else first", "k3").await;

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k3"]);
    assert_eq!(held(&stack).await, 0);
    end(&stack).await;
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: the end of a stopped turn starting the queue, or a message on its
// way at the Stop starting a turn or releasing the held ones.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_the_queue_and_what_was_on_its_way() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    let req = StopAndHoldRequest {
        session_id: "s1".into(),
        on_their_way: vec!["e_idem_k2".into()],
    };

    assert!(
        stop_and_hold::handle(&stack.deps, req)
            .await
            .unwrap()
            .stopping
    );
    end(&stack).await;
    write(&stack, "second", "k2").await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
}

// Prevents: a Stop pressed right after a new message sending the paused ones,
// which that message was about to take along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_right_after_a_message_keeps_the_others_held() {
    let stack = restarted().await;
    let written_at = stack.deps.cancels.tick(None);
    let stop = StopAndHoldRequest {
        session_id: "s1".into(),
        on_their_way: Vec::new(),
    };
    // The turn is over already; the Stop counts all the same.
    assert!(
        !stop_and_hold::handle(&stack.deps, stop)
            .await
            .unwrap()
            .stopping
    );

    crate::held_queue::follow(&stack.deps, "s1", "new", written_at)
        .await
        .unwrap();

    assert_eq!(held(&stack).await, 2);
    assert_eq!(given(&stack), ["e_idem_k0"]);
    // One written after the Stop takes them along.
    let later = stack.deps.cancels.tick(None);
    crate::held_queue::follow(&stack.deps, "s1", "new", later)
        .await
        .unwrap();
    assert_eq!(held(&stack).await, 0);
}

// Prevents: a Stop in another tab, which cannot name a message that still
// waits for the harness, letting it start the next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_from_elsewhere_holds_what_waits_for_the_harness() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    let guard = stack.deps.locks.guard("s1").await;
    let stop = async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let asked_at = stack.deps.cancels.tick(None);
        // As `stop_and_hold` does, before it waits for anything.
        stack.deps.expected_held.note("s1", &[], asked_at);
        stack.deps.cancels.note_stop("s1", asked_at, None);
        drop(guard);
    };

    tokio::join!(write(&stack, "first", "k1"), stop);

    assert_eq!(held(&stack).await, 1);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0"]);
}

// Prevents: a stop that is not the console's, as `/stop` in a terminal or a bot,
// starting the next message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn any_stop_holds_whatever_waits() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    // Its client knows nothing of held messages.
    let first = request(json!({ "session_id": "s1", "message": "first", "idempotency_key": "k1" }));
    let first = crate::functions::send::handle_call(&stack.deps, first).await;
    assert_eq!(first.unwrap().queued, Some(true));

    let stopped = crate::functions::stop::handle(&stack.deps, stop_req(None)).await;

    assert!(stopped.unwrap().stopping);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 1);
    // The person goes on, and nothing is lost.
    write(&stack, "second", "k2").await;
    end(&stack).await;
    assert_eq!(given(&stack)[1..], ["e_idem_k2", "e_idem_k1"]);
}

/// What went back to those who said it, once there are `count`.
async fn given_back(stack: &Stack, count: usize) -> Vec<Value> {
    for _ in 0..400 {
        let told = stack.calls(crate::events::ON_MESSAGE_RETURNED_FN);
        if told.len() >= count {
            return told.iter().map(|event| event["entry_id"].clone()).collect();
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("nobody was told");
}

// Prevents: a "yes, go ahead" said before the Stop that goes out with what the person
// writes later, or that the end of the stopped turn starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_gives_back_what_was_said_aloud() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    let aloud = |key: &str| {
        request(
            json!({ "session_id": "s1", "message": "Yes, go ahead", "idempotency_key": key,
            "options": { "voice": { "returnable": true } } }),
        )
    };
    let said = crate::functions::send::handle_call(&stack.deps, aloud("k1")).await;
    assert_eq!(said.unwrap().queued, Some(true));
    write(&stack, "typed", "k2").await;
    let before = stack.deps.cancels.tick(None);

    let stopped = crate::functions::stop::handle(&stack.deps, stop_req(None)).await;

    assert!(stopped.unwrap().stopping);
    assert_eq!(given_back(&stack, 1).await, ["e_idem_k1"]);
    assert_eq!(held(&stack).await, 1);
    // Said before the Stop too, and only here now.
    deliver_late(&stack, aloud("k3"), before).await;
    assert_eq!(given_back(&stack, 2).await, ["e_idem_k1", "e_idem_k3"]);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0"]);
    write(&stack, "second", "k4").await;
    end(&stack).await;
    end(&stack).await;
    assert_eq!(given(&stack)[1..], ["e_idem_k4", "e_idem_k2"]);
}

/// A message a person wrote at `written_at` that took until now to get here.
async fn arrives_late(stack: &Stack, text: &str, key: &str, written_at: i64) -> SendResponse {
    let req = request(json!({ "session_id": "s1", "message": text, "idempotency_key": key }));
    deliver_late(stack, req, written_at).await
}

async fn deliver_late(stack: &Stack, req: SendRequest, written_at: i64) -> SendResponse {
    use crate::functions::harnesses::{Route, resolve_route};
    let (route, stored) = resolve_route(&stack.deps, None, Some("s1")).await.unwrap();
    let Route::Foreign(target) = route else {
        panic!("another harness runs it");
    };
    crate::functions::ext_turn::send(
        &stack.deps,
        req,
        target,
        stored,
        true,
        Some(written_at),
        None,
        None,
    )
    .await
    .unwrap()
}

// Prevents: a message from before the stop that comes after it starting the next turn,
// and one from after the stop waiting for the person to write again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_tells_apart_what_came_before_and_after_it() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    let tick = || stack.deps.cancels.tick(None);
    let (before, asked_at, after) = (tick(), tick(), tick());
    // Written after the stop, and in the queue before the stop gets there.
    arrives_late(&stack, "after", "k2", after).await;

    let stopped = stop_within(&stack.deps, &stop_req(None), asked_at, None, 60_000).await;
    assert!(stopped.unwrap().unwrap().stopping);
    arrives_late(&stack, "before", "k1", before).await;

    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000);
    let rows = rows.await.unwrap();
    let held: Vec<_> = rows.iter().filter(|row| row.held).collect();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].entry_id, "e_idem_k1");
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k2"]);
}

// Prevents: the same when the turn it stops only starts while the stop waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_waits_for_the_start_holds_what_came_before_it() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "earlier", "k0").await;
    let target = stack.record("s1").await.target();
    end(&stack).await;
    let tick = || stack.deps.cancels.tick(None);
    let (before, asked_at) = (tick(), tick());
    let guard = stack.deps.locks.guard("s1").await;
    let starts = async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let message = AgentMessage::user_text("running");
        let (entry, opts) = ("e_idem_k1".to_string(), Default::default());
        start_turn_locked(
            &stack.deps,
            &target,
            "s1",
            message,
            entry,
            opts,
            Marks::default(),
        )
        .await
        .unwrap();
        drop(guard);
    };

    let request = stop_req(None);
    let stop = stop_within(&stack.deps, &request, asked_at, None, 60_000);
    let (stopped, ()) = tokio::join!(stop, starts);
    assert!(stopped.unwrap().unwrap().stopping);
    arrives_late(&stack, "before", "k2", before).await;

    assert_eq!(held(&stack).await, 1);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: a notice that is told again going out although a stop held it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_notice_that_is_told_again_stays_held() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);
    let stopped = crate::functions::stop::handle(&stack.deps, stop_req(None)).await;
    assert!(stopped.unwrap().stopping);

    // While the turn stops, and in the idle chat after it.
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);
    end(&stack).await;
    assert!(notice(&stack, "e_condfail_sub_1").await.queued);

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 1);
}

// Prevents: the next message going out after somebody stopped the agent in its own
// terminal, and the queue standing still because its worker changed the account.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_stopped_outside_iii_holds_the_queue() {
    for (by, goes_on) in [
        // A worker from before the field.
        (None, true),
        (Some("person"), false),
        // One from after this harness.
        (Some("somebody"), false),
        (Some("switch"), true),
        (Some("agent"), true),
    ] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        write(&stack, "running", "k0").await;
        write(&stack, "first", "k1").await;

        let turn_id = stack.record("s1").await.turn_id;
        let ended = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed",
            "status": "cancelled", "stopped_by": by });
        assert!(report(&stack.deps, report_req(ended)).await.unwrap().ok);

        assert_eq!(given(&stack).len(), if goes_on { 2 } else { 1 }, "{by:?}");
        assert_eq!(held(&stack).await, usize::from(!goes_on), "{by:?}");
    }
}

// Prevents: the next message going out right after the person's no, because the agent
// ended its turn for it as any other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ended_at_the_persons_no_holds_the_queue() {
    for (by, goes_on) in [(None, true), (Some("agent"), true), (Some("person"), false)] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        write(&stack, "running", "k0").await;
        write(&stack, "first", "k1").await;

        ended(&stack, json!({ "status": "completed", "stopped_by": by })).await;

        assert_eq!(given(&stack).len(), if goes_on { 2 } else { 1 }, "{by:?}");
        assert_eq!(held(&stack).await, usize::from(!goes_on), "{by:?}");
    }
}

// Prevents: the next message going out after the person's no because the queue could not be
// held just then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_no_whose_queue_cannot_be_held_starts_nothing() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    stack.data.lock().unwrap().fail_queue_set = true;

    ended(
        &stack,
        json!({ "status": "completed", "stopped_by": "person" }),
    )
    .await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert!(stack.record("s1").await.unheld_since.is_some());
}

// Prevents: a message from before the person's no that comes after it taking along what
// the no held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_from_before_the_no_lets_nothing_go() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    let before = stack.deps.cancels.tick(None);
    ended(
        &stack,
        json!({ "status": "completed", "stopped_by": "person" }),
    )
    .await;

    arrives_late(&stack, "second", "k2", before).await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
}

// Prevents: an agent whose own work shows no turn any more, because its worker's
// notice of it was held and nobody knows to release it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_leaves_what_the_agents_own_worker_queued() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000).await;
    let mut wake = rows.unwrap().remove(0);
    wake.id = "wake".into();
    wake.entry_id = "e_wake".into();
    wake.origin = Some(json!({ OWN_WORKER: true }));
    crate::state::enqueue_message(&stack.deps.iii, &wake, 1000)
        .await
        .unwrap();

    let stopped = crate::functions::stop::handle(&stack.deps, stop_req(None)).await;
    assert!(stopped.unwrap().stopping);
    end(&stack).await;

    assert_eq!(given(&stack), ["e_idem_k0", "e_wake"]);
    assert_eq!(held(&stack).await, 1);
    let in_chat = stack.appended("s1").pop().unwrap();
    assert_eq!(in_chat["entry_id"], "e_wake");
    assert!(in_chat["origin"].is_null(), "{in_chat}");
}

async fn go_on(stack: &Stack) -> crate::functions::resume::ResumeResponse {
    let turn_id = stack.record("s1").await.turn_id;
    let req = json!({ "session_id": "s1", "turn_id": turn_id });
    let req = serde_json::from_value(req).unwrap();
    crate::functions::resume::resume(&stack.deps, req)
        .await
        .unwrap()
}

async fn ended(stack: &Stack, more: Value) {
    let turn_id = stack.record("s1").await.turn_id;
    let mut done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    let more = more.as_object().unwrap().clone();
    done.as_object_mut().unwrap().extend(more);
    let done = serde_json::from_value(done).unwrap();
    assert!(report(&stack.deps, done).await.unwrap().ok);
}

// Prevents: Codex and every other agent whose harness knows no `retry` that cannot go on
// after a stop, and the sentence it gets shown as the person's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_harness_knows_no_retry_is_told_to_go_on() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    hold_at_boot(&stack.deps).await.unwrap();
    ended(&stack, json!({ "status": "cancelled" })).await;
    let appended = stack.appended("s1").len();

    let went_on = go_on(&stack).await;

    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(json!(went_on.turn_id), turns[1]["turn_id"]);
    let told = &turns[1]["message"]["content"][0]["text"];
    assert_eq!(told, crate::functions::resume::GO_ON);
    assert_eq!(stack.appended("s1").len(), appended, "nothing appended");
    // What waited comes after it.
    assert_eq!((went_on.released, held(&stack).await), (1, 0));
    assert!(go_on(&stack).await.already);
    end(&stack).await;
    assert_eq!(given(&stack).last().unwrap(), "e_idem_k1");
}

// Prevents: a turn in the IDE's list called "Continue where you left off. Yo".
#[test]
fn a_turn_that_goes_on_is_not_named_after_the_sentence_it_gets() {
    let message = crate::types::message::AgentMessage::user_text("Plant the pear tree");
    let named = preview(&message, "e_idem_k0");
    assert_eq!(named.as_deref(), Some("Plant the pear tree"));
    assert_eq!(preview(&message, &format!("e_t1{GO_ON_SUFFIX}")), None);
}

// Prevents: "go on" said to an agent that never got the message it is about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_agent_never_got_is_handed_over() {
    for status in ["failed", "cancelled"] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        write(&stack, "running", "k0").await;
        ended(&stack, json!({ "status": status, "undelivered": true })).await;
        // A stop says so in the chat.
        let appended = stack.appended("s1").len();

        go_on(&stack).await;

        assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k0"], "{status}");
        assert_eq!(stack.appended("s1").len(), appended, "{status}");
    }
}

// Prevents: an effort the newly picked model may not have, kept from the last turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_goes_on_without_the_effort_when_the_default_was_picked() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let high = json!({ "session_id": "s1", "message": "running", "idempotency_key": "k0",
        "options": { "thinking_level": "high" } });
    let sent = crate::functions::send::handle_call(&stack.deps, request(high));
    sent.await.unwrap();
    ended(&stack, json!({ "status": "cancelled" })).await;
    let turn_id = stack.record("s1").await.turn_id;
    let req = json!({ "session_id": "s1", "turn_id": turn_id, "provider_options": {} });
    let req = serde_json::from_value(req).unwrap();
    crate::functions::resume::resume(&stack.deps, req)
        .await
        .unwrap();

    let turns = stack.calls(TURN);
    assert_eq!(turns[0]["thinking_level"], "high");
    assert!(turns[1]["thinking_level"].is_null(), "{}", turns[1]);
}

// Prevents: a harness that goes on by itself being told by a message, and a Resume on a
// turn that ended well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_that_knows_retry_gets_it_also_after_a_stop() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    write(&stack, "running", "k0").await;
    ended(&stack, json!({ "status": "cancelled" })).await;

    go_on(&stack).await;

    let turns = stack.calls("cc-fake::harness::turn");
    assert_eq!(turns[1]["retry"], true);
    assert!(turns[1].get("message").is_none(), "{}", turns[1]);
    ended(&stack, json!({})).await;
    let turn_id = stack.record("s1").await.turn_id;
    let req = serde_json::from_value(json!({ "session_id": "s1", "turn_id": turn_id })).unwrap();
    let refused = crate::functions::resume::resume(&stack.deps, req).await;
    let code = refused.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("nothing_to_resume"));
}

// Prevents: a held message that starts in the place of one its worker refused again, whose
// only trace that turn is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waited_stays_held_when_going_on_is_refused() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    hold_at_boot(&stack.deps).await.unwrap();
    ended(&stack, json!({ "status": "failed", "undelivered": true })).await;
    stack.data.lock().unwrap().fail_turn = true;

    let went_on = go_on(&stack).await;

    assert_eq!((went_on.released, held(&stack).await), (0, 1));
    let last = stack.record("s1").await;
    assert_eq!(last.status, TurnStatus::Failed);
    assert_eq!(last.undelivered_entry_id.as_deref(), Some("e_idem_k0"));
}

// Prevents: a message queued hours ago that starts by itself because the worker was
// updated, and Resume that forgets it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workers_restart_holds_what_waits() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;

    let cut = json!({ "status": "failed", "error_kind": "worker_restarted" });
    ended(&stack, cut).await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 1);
    assert_eq!(go_on(&stack).await.released, 1);
    end(&stack).await;
    assert_eq!(given(&stack).last().unwrap(), "e_idem_k1");
}

// Prevents: every queued message written into the chat as failed, one after the other,
// while the worker is away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_stays_away_leaves_the_queue_alone() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    worker_present(&stack, false);

    // Gone longer than it may be: no grace.
    liveness_pass(&stack.deps, AgentMessage::now_ms(), 0).await;

    assert_eq!(stack.record("s1").await.status, TurnStatus::Failed);
    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 1);
}

/// What goes on once the agent's worker has the answer to its report has happened.
async fn until(stack: &Stack, happened: impl AsyncFn(&Stack) -> bool) {
    let looks = async {
        while !happened(stack).await {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    };
    let limit = std::time::Duration::from_secs(5);
    tokio::time::timeout(limit, looks)
        .await
        .expect("the queue goes on");
}

/// A chat of an agent that can start afresh, with a turn that runs.
async fn clearable() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let described = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake",
        "state": "ready", "capabilities": { "clear": true } });
    let describe = |data: &mut Data| data.describe.insert("acp-fake".into(), described);
    describe(&mut stack.data.lock().unwrap());
    write(&stack, "running", "k0").await;
    stack
}

// Prevents: `/clear` steered into another harness's running turn or refused there, and
// the message behind it given to the old session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_clear_starts_the_fresh_session_before_the_next_message() {
    let stack = clearable().await;
    assert_eq!(
        write(&stack, "/clear", "clear").await.queued,
        Some(true),
        "it waits"
    );
    write(&stack, "New topic", "k1").await;
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    // As a worker does that still waits for the answer to its report.
    let busy = json!({ "status": "busy", "reason": "turn" });
    stack.data.lock().unwrap().release = busy;

    end(&stack).await;
    until(&stack, async |stack| {
        !stack.calls("acp-fake::harness::release").is_empty()
    })
    .await;
    assert_eq!(given(&stack), ["e_idem_k0"]);
    stack.data.lock().unwrap().release = Value::Null;

    until(&stack, async |stack| given(stack).len() == 2).await;
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    assert_eq!(held(&stack).await, 0);
    let said = stack.appended("s1");
    let place = |id: &str| said.iter().position(|entry| entry["entry_id"] == id);
    assert!(place("e_idem_clear").unwrap() < place("e_idem_k1").unwrap());
}

// Prevents: the queue going on in the old session when the agent does not let go of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clear_the_agent_refuses_holds_the_queue() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    write(&stack, "New topic", "k1").await;
    let busy = json!({ "status": "busy", "reason": "background" });
    stack.data.lock().unwrap().release = busy;

    end(&stack).await;
    until(&stack, async |stack| held(stack).await == 2).await;
    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);

    // Tried again with Resume, once it has let go.
    stack.data.lock().unwrap().release = Value::Null;
    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: messages that look as if they wait, and nothing starts them, because
// something failed right after the turn's report.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_cannot_go_on_behind_a_clear_is_held() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    write(&stack, "New topic", "k1").await;
    stack.data.lock().unwrap().fail_append_of = Some("e_idem_k1");

    end(&stack).await;
    until(&stack, async |stack| held(stack).await == 1).await;
    assert_eq!(given(&stack), ["e_idem_k0"]);

    stack.data.lock().unwrap().fail_append_of = None;
    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
}

// Prevents: a message written after a pause given to the old session, ahead of a `/clear`
// that waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_goes_behind_a_held_clear() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0"]);

    write(&stack, "New topic", "k1").await;

    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: a message handed to the running turn of the old session, ahead of a held
// `/clear`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_is_not_steered_past_a_held_clear() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let described = json!({ "id": "acp-fake", "name": "Fake", "worker": "fake",
        "state": "ready", "capabilities": { "clear": true, "steer": true } });
    let describe = |data: &mut Data| data.describe.insert("acp-fake".into(), described);
    describe(&mut stack.data.lock().unwrap());
    write(&stack, "running", "k0").await;
    assert!(stack.record("s1").await.steer);
    write(&stack, "/clear", "clear").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);

    write(&stack, "New topic", "k1").await;
    assert!(stack.calls("acp-fake::harness::steer").is_empty());
    end(&stack).await;
    until(&stack, async |stack| given(stack).len() == 2).await;

    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: the next message given to the old session, ahead of a held `/clear`, because
// the turn before it failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_goes_behind_a_held_clear_after_a_failed_turn_too() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    let turn_id = stack.record("s1").await.turn_id;
    let failed = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed",
        "status": "failed", "reason": "no agent" });
    assert!(report(&stack.deps, report_req(failed)).await.unwrap().ok);

    write(&stack, "New topic", "k1").await;

    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: words said aloud that wait behind a held `/clear`, where nothing starts them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spoken_message_does_not_wait_behind_a_held_clear() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    end(&stack).await;

    let spoken = json!({ "session_id": "s1", "message": "And the weather?",
        "idempotency_key": "k1", "options": { "voice": {} } });
    crate::functions::send::handle_call(&stack.deps, request(spoken))
        .await
        .unwrap();

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    assert_eq!(held(&stack).await, 1);
}

// Prevents: an agent that is busy asked twice to let go, for one message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_clear_is_tried_once_for_a_message() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    end(&stack).await;
    stack.data.lock().unwrap().release = json!({ "status": "busy", "reason": "background" });

    write(&stack, "New topic", "k1").await;

    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
}

// Prevents: a message given to the old session, ahead of a held `/clear`, because a Stop
// from elsewhere came while it was on its way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_from_before_a_stop_waits_with_a_held_clear() {
    let stack = clearable().await;
    write(&stack, "/clear", "clear").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    end(&stack).await;
    let written_at = stack.deps.cancels.tick(None);
    let asked_at = stack.deps.cancels.tick(None);
    stack.deps.cancels.note_stop("s1", asked_at, None);

    arrives_late(&stack, "New topic", "k1", written_at).await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
}

// Prevents: paused messages left behind when the person's next one is typed in the agent's
// own terminal while a turn runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_typed_in_the_agents_terminal_takes_them_along_too() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    let caller = iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "i".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some("provider-claude-code".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };

    let typed = json!({ "session_id": "s1", "message": "second", "idempotency_key": "cc_typed" });
    let typed = crate::functions::send::handle_call(&stack.deps, request(typed));
    let typed = iii_sdk::scope(caller, Box::pin(typed)).await.unwrap();

    assert_eq!(typed.queued, Some(true));
    assert_eq!(held(&stack).await, 0);
}

// Prevents: a paused message left behind when the ones after it wait for an account and
// then go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_behind_a_refused_one_takes_them_along_too() {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 1);
    end(&stack).await;
    stack.data.lock().unwrap().tmux = json!("down");
    write(&stack, "second", "k2").await;
    assert!(holds_queue(&stack.record("s1").await));
    assert_eq!(held(&stack).await, 1);

    assert_eq!(write(&stack, "third", "k3").await.queued, Some(true));

    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000);
    let rows = rows.await.unwrap();
    let ids: Vec<_> = rows.iter().map(|row| (&*row.entry_id, row.held)).collect();
    assert_eq!(ids, [("e_idem_k1", false), ("e_idem_k3", false)]);
}

// Prevents: a Resume that waited for the harness starting a message after a Stop that
// came later and is over by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_after_resume_wins_while_resume_waits() {
    let stack = restarted().await;
    let guard = stack.deps.locks.guard("s1").await;
    let session_id = "s1".into();
    let stop = async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        stack
            .deps
            .cancels
            .note_stop("s1", stack.deps.cancels.tick(None), None);
        drop(guard);
    };

    let (answer, ()) = tokio::join!(
        resume(&stack.deps, ResumeQueuedRequest { session_id }),
        stop
    );

    assert_eq!(answer.unwrap().resumed, 0);
    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
}

// Prevents: the same when the Stop comes after the release, also for a notice, which has
// no stamp of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_released_starts_after_a_later_stop() {
    let stack = restarted().await;
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000).await;
    let first = rows.unwrap().remove(0);
    let mut notice = first.clone();
    notice.written_at = None;
    assert!(
        crate::state::swap_queued(&stack.deps.iii, &first, Some(&notice), 1000)
            .await
            .unwrap()
    );
    let at = stack.deps.cancels.tick(None);
    let released =
        crate::held_queue::release(&stack.deps, "s1", crate::held_queue::Release::Resume, at).await;
    let released = released.unwrap();
    assert_eq!(released.len(), 2);
    stack
        .deps
        .cancels
        .note_stop("s1", stack.deps.cancels.tick(None), None);

    let last = stack.record("s1").await;
    start_queued(&stack.deps, &last, released, false, Some(at))
        .await
        .unwrap();

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
}

// Prevents: a message in the chat that no turn answers and Resume cannot find, because
// its turn could not be recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_whose_turn_cannot_be_recorded_can_be_pressed_again() {
    let stack = restarted().await;
    let press = || {
        let session_id = "s1".into();
        resume(&stack.deps, ResumeQueuedRequest { session_id })
    };
    stack.data.lock().unwrap().fail_record_swap = true;
    assert!(press().await.is_err());
    stack.data.lock().unwrap().fail_record_swap = false;
    assert_eq!(held(&stack).await, 2);
    // In the chat it would look sent, and nobody could take it out any more.
    assert_eq!(stack.appended("s1").len(), 1);

    assert_eq!(press().await.unwrap().resumed, 2);

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k2"]);
    assert_eq!(stack.appended("s1").len(), 3);
}

/// Waits until the worker was given `count` messages in all.
async fn given_in_time(stack: &Stack, count: usize) -> Vec<String> {
    for _ in 0..1_000 {
        if given(stack).len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    given(stack)
}

fn stored_status(stack: &Stack) -> Value {
    stack.data.lock().unwrap().state[&(SCOPE.to_string(), "s1".to_string())]["status"].clone()
}

// Prevents: a chat that runs for ever and a message Resume releases into nothing, because
// the turn was recorded, nobody could tell, and no worker got it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_no_worker_has_ends_by_itself() {
    for (undo_fails, pressed_early) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let case = format!("undo fails: {undo_fails}, pressed early: {pressed_early}");
        let stack = restarted().await;
        let press = || {
            let session_id = "s1".into();
            resume(&stack.deps, ResumeQueuedRequest { session_id })
        };
        let broken = |on: bool| {
            let mut data = stack.data.lock().unwrap();
            data.lose_record_swap = on && !undo_fails;
            data.record_lost = false;
            data.fail_record_undo = on && undo_fails;
            data.fail_append = on && undo_fails;
        };
        broken(true);
        assert!(press().await.is_err(), "{case}");
        assert_eq!(stored_status(&stack), "running", "{case}");
        broken(false);
        assert_eq!(given(&stack), ["e_idem_k0"], "{case}");

        if pressed_early {
            press().await.unwrap();
        } else {
            for _ in 0..1_000 {
                if stored_status(&stack) != "running" {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(stored_status(&stack), "failed", "{case}");
            assert_eq!(held(&stack).await, 2, "{case}");
            assert_eq!(press().await.unwrap().resumed, 2, "{case}");
        }

        let given_now = given_in_time(&stack, 2).await;
        assert_eq!(given_now, ["e_idem_k0", "e_idem_k1"], "{case}");
        end(&stack).await;
        assert_eq!(given(&stack)[2..], ["e_idem_k2"], "{case}");
        let mut in_chat = stack.appended("s1");
        in_chat.retain(|entry| !entry["message"].is_null());
        assert_eq!(in_chat.len(), 3, "{case}");
    }
}

// Prevents: what waits behind such a turn waiting for good, because the answer to the
// write that ended it was lost too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_goes_on_when_that_end_loses_its_answer_too() {
    let stack = restarted().await;
    stack.data.lock().unwrap().lose_record_swap = true;
    let session_id = "s1".into();
    let pressed = resume(&stack.deps, ResumeQueuedRequest { session_id }).await;
    assert!(pressed.is_err());
    // As a second press does while the turn looks like a running one.
    let at = stack.deps.cancels.tick(None);
    let released =
        crate::held_queue::release(&stack.deps, "s1", crate::held_queue::Release::Resume, at).await;
    assert_eq!(released.unwrap().len(), 2);

    stack.data.lock().unwrap().record_lost = false;
    for _ in 0..1_000 {
        if stored_status(&stack) != "running" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(stored_status(&stack), "failed");
    assert_eq!(given(&stack), ["e_idem_k0"]);
    {
        let mut data = stack.data.lock().unwrap();
        (data.lose_record_swap, data.record_lost) = (false, false);
    }

    assert_eq!(given_in_time(&stack, 2).await, ["e_idem_k0", "e_idem_k1"]);
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k2"]);
}

// Prevents: the same in the first turn of a chat: what was sent behind it waits for good,
// and the message sent again counts as taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_turn_no_worker_has_lets_the_next_message_go() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().lose_record_swap = true;
    assert!(try_write(&stack, "first", "k0").await.is_err());
    assert_eq!(stored_status(&stack), "running");
    {
        let mut data = stack.data.lock().unwrap();
        (data.lose_record_swap, data.record_lost) = (false, false);
    }

    write(&stack, "second", "k1").await;

    assert_eq!(given_in_time(&stack, 1).await, ["e_idem_k1"]);
    write(&stack, "first", "k0").await;
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k1", "e_idem_k0"]);
}

// Prevents: a message that waits with no turn and no Resume, because the end of the turn
// before it could not write it into the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_end_of_a_turn_could_not_start_is_held() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    stack.data.lock().unwrap().fail_append = true;
    let ended = report(&stack.deps, report_req(done)).await;
    stack.data.lock().unwrap().fail_append = false;

    assert!(ended.is_err());
    assert_eq!(stack.record("s1").await.turn_id, turn_id);
    assert_eq!(held(&stack).await, 1);
    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: every further press of Stop putting off the end of a turn that does not stop,
// while the queue cannot be held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_stop_does_not_move_the_deadline() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    let stop = async |deadline_ms| {
        let asked_at = stack.deps.cancels.tick(None);
        stop_within(&stack.deps, &stop_req(None), asked_at, None, deadline_ms)
            .await
            .unwrap()
    };
    stack.data.lock().unwrap().fail_queue_set = true;
    stop(60_000).await;
    assert!(stack.record("s1").await.unheld_since.is_some());
    stack.data.lock().unwrap().fail_queue_set = false;

    stop(1).await;

    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let record = stack.record("s1").await;
    assert_eq!(record.status, TurnStatus::Running);
    assert!(record.unheld_since.is_none());
    assert_eq!(held(&stack).await, 1);
}

// Prevents: a message that went out twice because its row outlived its turn's start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_whose_turn_was_there_does_not_start_again() {
    let stack = restarted().await;
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000).await;
    let first = rows.unwrap().remove(0);
    let request = || ResumeQueuedRequest {
        session_id: "s1".into(),
    };
    resume(&stack.deps, request()).await.unwrap();
    // As if it could not be deleted then.
    let first = QueuedMessage {
        held: false,
        ..first
    };
    crate::state::enqueue_message(&stack.deps.iii, &first, 1000)
        .await
        .unwrap();

    end(&stack).await;

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1", "e_idem_k2"]);
    end(&stack).await;
    assert_eq!(given(&stack).len(), 3);
    assert!(queued_entries(&stack).await.is_empty());
}

// Prevents: a Stop that says the queue is held when a notice in it is not, and the end of
// the stopped turn starting that notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_could_not_hold_everything_says_so_and_starts_nothing() {
    for back_by_the_end in [true, false] {
        let stack = Stack::new().await.with_fake_worker().await;
        foreign_session(&stack);
        write(&stack, "running", "k0").await;
        assert!(notice(&stack, "e_condfail_sub_1").await.queued);
        stack.data.lock().unwrap().fail_queue_set = true;
        let req = StopAndHoldRequest {
            session_id: "s1".into(),
            on_their_way: Vec::new(),
        };

        let stopped = stop_and_hold::handle(&stack.deps, req).await.unwrap();

        assert_eq!((stopped.stopping, stopped.held), (true, false));
        stack.data.lock().unwrap().fail_queue_set = !back_by_the_end;
        end(&stack).await;
        assert_eq!(given(&stack), ["e_idem_k0"], "{back_by_the_end}");
        assert_eq!(held(&stack).await, usize::from(back_by_the_end));
    }
}

// Prevents: an agent that works on while its Stop waits for a slow queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_agent_hears_of_a_stop_before_the_queue_is_read() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    stack.data.lock().unwrap().calls.clear();
    let req = StopAndHoldRequest {
        session_id: "s1".into(),
        on_their_way: Vec::new(),
    };

    let stopped = stop_and_hold::handle(&stack.deps, req).await.unwrap();

    assert_eq!((stopped.stopping, stopped.held), (true, true));
    assert_eq!(held(&stack).await, 1);
    assert!(stack.record("s1").await.unheld_since.is_none());
    let calls = stack.data.lock().unwrap().calls.clone();
    let first = |what: &str, scope: &str| {
        calls
            .iter()
            .position(|(function, p)| function.ends_with(what) && p["scope"] == scope)
            .unwrap()
    };
    let (recorded, read) = (
        first("compare-and-set", SCOPE),
        first("state::list", crate::state::QUEUE_SCOPE),
    );
    assert!(recorded < read, "{recorded} {read}");
}

// Prevents: a chat that was made read-only going on by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_only_chat_is_not_resumed() {
    let stack = restarted().await;
    stack.data.lock().unwrap().metadata = json!({ "read_only": true });
    let session_id = "s1".into();

    let refused = resume(&stack.deps, ResumeQueuedRequest { session_id }).await;

    assert!(refused.unwrap_err().to_string().contains("read-only"));
    assert_eq!(held(&stack).await, 2);
    assert_eq!(given(&stack), ["e_idem_k0"]);
}

/// The setting lets the queue go on after a restart.
async fn lets_it_go_on(stack: &Stack) {
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.queue.go_on_after_restart = true;
    *stack.deps.config.write().await = std::sync::Arc::new(cfg);
}

async fn reasons(stack: &Stack) -> Vec<Option<HeldFor>> {
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000);
    let held = rows.await.unwrap().into_iter().filter(|row| row.held);
    held.map(|row| row.held_for).collect()
}

/// "first" and "second" wait behind a turn, with the setting.
async fn waiting_with_the_setting() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    lets_it_go_on(&stack).await;
    for (text, key) in [("running", "k0"), ("first", "k1"), ("second", "k2")] {
        write(&stack, text, key).await;
    }
    stack
}

async fn cut_by_its_worker(stack: &Stack) {
    let cut = json!({ "status": "failed", "error_kind": "worker_restarted" });
    ended(stack, cut).await;
}

// Prevents: work queued for the night that stands still after an update, though the
// setting says it goes on; and the next message started on half of the work before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_setting_a_cut_turn_and_its_queue_go_on() {
    let stack = waiting_with_the_setting().await;

    cut_by_its_worker(&stack).await;
    assert_eq!(reasons(&stack).await, [Some(HeldFor::GoesOn); 2]);
    after_restart::pass(&stack.deps).await;

    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 2, "{turns:?}");
    let told = &turns[1]["message"]["content"][0]["text"];
    assert_eq!(told, crate::functions::resume::GO_ON);
    assert_eq!(held(&stack).await, 0);
    after_restart::pass(&stack.deps).await;
    assert_eq!(stack.calls(TURN).len(), 2, "once");
    end(&stack).await;
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: the queue given up, or written into the chat as failed, because the harness was
// there before the worker of its agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_setting_it_waits_until_the_worker_is_there() {
    let stack = waiting_with_the_setting().await;
    cut_by_its_worker(&stack).await;
    let stack = stack.with_registry(&["acp-fake::harness::describe"]).await;

    after_restart::pass(&stack.deps).await;

    assert_eq!(stack.calls(TURN).len(), 1);
    assert_eq!(reasons(&stack).await, [Some(HeldFor::GoesOn); 2]);
    // Another restart meanwhile forgets nothing.
    hold_at_boot(&stack.deps).await.unwrap();
    let stack = stack.with_fake_worker().await;
    after_restart::pass(&stack.deps).await;
    assert_eq!((stack.calls(TURN).len(), held(&stack).await), (2, 0));
}

// Prevents: a turn that brings its worker down started again and again all night.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_cut_again_at_once_waits_for_the_person() {
    let stack = waiting_with_the_setting().await;
    cut_by_its_worker(&stack).await;
    after_restart::pass(&stack.deps).await;

    cut_by_its_worker(&stack).await;
    after_restart::pass(&stack.deps).await;

    assert_eq!(stack.calls(TURN).len(), 2);
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Restart); 2]);
    // Resume still works.
    assert_eq!(go_on(&stack).await.released, 2);
}

// Prevents: a start that its worker refuses tried with every worker that connects.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_is_refused_is_not_tried_again() {
    let stack = waiting_with_the_setting().await;
    cut_by_its_worker(&stack).await;
    stack.data.lock().unwrap().fail_turn = true;

    after_restart::pass(&stack.deps).await;
    let tried = stack.calls(TURN).len();
    after_restart::pass(&stack.deps).await;

    assert_eq!(stack.calls(TURN).len(), tried);
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Restart); 2]);
}

// Prevents: a queue held, or sent out of turn, because only the harness started again while
// the agent went on working.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_setting_the_queue_stays_behind_a_turn_that_runs_on() {
    let stack = waiting_with_the_setting().await;

    assert!(hold_at_boot(&stack.deps).await.unwrap().is_empty());
    after_restart::pass(&stack.deps).await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: a Stop between the restart and the going on that stops nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_keeps_what_would_go_on() {
    let stack = waiting_with_the_setting().await;
    cut_by_its_worker(&stack).await;
    let req = StopAndHoldRequest {
        session_id: "s1".into(),
        on_their_way: Vec::new(),
    };
    stop_and_hold::handle(&stack.deps, req).await.unwrap();

    after_restart::pass(&stack.deps).await;

    assert_eq!(stack.calls(TURN).len(), 1);
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Stop); 2]);
}
