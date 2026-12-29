//! The queue of one binding while the archive of its conversation can be
//! undone.
use std::time::Duration;

use super::*;
use crate::bindings::archive::held::{HELD_MAX, hold};
use crate::bindings::{ConditionSpec, expiry};
use crate::child_report::Mode;
use crate::child_report::tests::report_binding;
use crate::state::QUEUE_SCOPE;

/// More of the undo time than any of these tests takes: what is delivered,
/// the unarchive brought and not the end of the time.
const LEFT_MS: i64 = 50_000;

pub(super) async fn tick(stack: &Stack, n: usize) -> DeliverResult {
    deliver_event(stack, "sub_1", json!({ "tick": n })).await
}

/// What `s1` was sent, in order: a message for a running turn waits in the
/// session's queue, any other is appended.
pub(super) fn told(stack: &Stack) -> Vec<String> {
    let data = stack.data.lock().unwrap();
    data.calls
        .iter()
        .filter_map(|(function, call)| {
            let sent = match function.as_str() {
                "session::append" => call,
                "state::set" if call["scope"] == QUEUE_SCOPE => &call["value"],
                _ => return None,
            };
            let text = sent["message"]["content"][0]["text"].as_str()?;
            Some(format!("{} {text}", sent["entry_id"].as_str()?))
        })
        .collect()
}

/// [`told`] when the events `ticks` arrived in this order, and nothing else.
pub(super) fn ticks(ticks: impl IntoIterator<Item = usize>) -> Vec<String> {
    ticks
        .into_iter()
        .enumerate()
        .map(|(at, n)| {
            let fire = at + 1;
            format!("e_fire_sub_1_{fire} [notification] every hour: {{\"tick\":{n}}}")
        })
        .collect()
}

/// The ticks that wait, taken out of the queue.
fn waiting(stack: &Stack) -> Vec<u64> {
    std::iter::from_fn(|| stack.deps.archive.held.take("sub_1").ok())
        .map(|waiting| waiting.event["tick"].as_u64().unwrap())
        .collect()
}

pub(super) async fn queue_ends(stack: &Stack) {
    wait_for("the end of the queue", || {
        !stack.deps.archive.held.contains("sub_1")
    })
    .await;
}

// Prevents: the events of a busy source claiming their observer all at once
// after an Undo, which loses some and tells the conversation that its store is
// broken, and events that arrive in any order or only when the time is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn held_events_arrive_in_order_as_soon_as_the_archive_is_undone() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    let over = AgentMessage::now_ms() + LEFT_MS;

    for n in 1..=20 {
        assert_eq!(tick(&stack, n).await.gate.as_deref(), Some("archived"));
    }
    assert!(told(&stack).is_empty());

    unarchive(&stack).await;
    queue_ends(&stack).await;
    assert_eq!(told(&stack), ticks(1..=20), "and no e_claimfail_");
    assert!(AgentMessage::now_ms() < over, "not only at the end");
    assert_eq!(stored(&stack).await, ["sub_1"]);
}

// Prevents: a conversation that reads "approved" before the older "changes
// requested".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_event_does_not_overtake_a_held_one() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;
    tick(&stack, 2).await;

    unarchive(&stack).await;
    tick(&stack, 3).await;
    queue_ends(&stack).await;
    assert_eq!(told(&stack), ticks(1..=3));

    assert!(tick(&stack, 4).await.delivered, "at once again");
    assert_eq!(told(&stack), ticks(1..=4));
}

// Prevents: a queue that ends with the first Undo, or lets a second archive
// through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_archive_holds_events_again() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    for n in 1..=2 {
        archive_with(&stack, LEFT_MS);
        assert_eq!(tick(&stack, n).await.gate.as_deref(), Some("archived"));
        assert_eq!(told(&stack), ticks(1..n));

        unarchive(&stack).await;
        queue_ends(&stack).await;
        assert_eq!(told(&stack), ticks(1..=n));
    }
}

// Prevents: a busy source filling the memory while an archive can be undone,
// and events that are gone without the conversation knowing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_drops_the_newest_events_past_its_limit_and_says_so() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);

    for n in 1..=HELD_MAX + 5 {
        let event = json!({ "tick": n });
        assert!(hold(&stack.deps, &binding, &event, None, true));
    }
    assert_eq!(stack.deps.archive.waiting("sub_1"), HELD_MAX);
    // All but the newest it kept, which would take long to deliver.
    for n in 1..HELD_MAX {
        let waiting = stack.deps.archive.held.take("sub_1").ok().unwrap();
        assert_eq!(waiting.event["tick"], n);
    }

    unarchive(&stack).await;
    queue_ends(&stack).await;
    assert_eq!(told(&stack), ticks([HELD_MAX]));
    sweep(&stack).await;
    wait_for("the notice", || told(&stack).len() == 2).await;
    let notice = &told(&stack)[1];
    assert!(notice.starts_with("e_gap_"), "{notice}");
    assert!(notice.contains("(every hour, 5 events)"), "{notice}");
}

// Prevents: events of a conversation that is back lost behind a slow condition.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_limit_ends_with_the_archive() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    assert_eq!(tick(&stack, 1).await.gate.as_deref(), Some("archived"));

    // As after an Undo, with the first event still on its way.
    let all = HELD_MAX + 5;
    for n in 2..=all {
        assert!(hold(
            &stack.deps,
            &binding,
            &json!({ "tick": n }),
            None,
            false
        ));
    }

    assert_eq!(waiting(&stack), Vec::from_iter(1..=all as u64));
}

// Prevents: copies of events a once observer never delivers, and one whose
// first event is refused losing the one it waits for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_once_observer_holds_its_first_event_unless_that_can_be_refused() {
    let mut conditional = once("sub_1", "s1");
    conditional.conditions = vec![ConditionSpec {
        function_id: "test::decide".into(),
        config: None,
    }];
    let report = report_binding("sub_1", "s1", "sub", Mode::All);
    for (binding, held) in [
        (once("sub_1", "s1"), vec![1]),
        (conditional, vec![1, 2, 3]),
        (report, vec![1, 2, 3]),
    ] {
        let stack = stack(false).await;
        store(&stack, &binding);
        archive_with(&stack, LEFT_MS);
        for n in 1..=3 {
            assert_eq!(tick(&stack, n).await.gate.as_deref(), Some("archived"));
        }
        assert_eq!(waiting(&stack), held);
    }
}

/// The deadline of `sub_1` passes now: after every event that came, before any
/// that comes. Said here, not waited for.
async fn deadline_passes(stack: &Stack) -> i64 {
    let a_moment = Duration::from_millis(5);
    tokio::time::sleep(a_moment).await;
    let due = AgentMessage::now_ms();
    {
        let mut data = stack.data.lock().unwrap();
        let key = (BINDING_SCOPE.to_string(), "sub_1".to_string());
        data.state.get_mut(&key).unwrap()["lifecycle"]["expires_at"] = json!(due);
    }
    tokio::time::sleep(a_moment).await;
    due
}

// Prevents: "expired without firing" about an observer that fired in time, and
// a standing one retired with its events still waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_event_held_before_the_deadline_is_delivered_after_it() {
    for mut binding in [observer("sub_1", "s1"), once("sub_1", "s1")] {
        let stack = stack(false).await;
        binding.lifecycle.expires_at = Some(AgentMessage::now_ms() + LEFT_MS);
        store(&stack, &binding);
        archive_with(&stack, LEFT_MS);

        tick(&stack, 1).await;
        let due = deadline_passes(&stack).await;
        tick(&stack, 2).await;
        assert!(!expiry::retire_due(&stack.deps, "sub_1", due).await);
        assert_eq!(stored(&stack).await, ["sub_1"]);

        unarchive(&stack).await;
        queue_ends(&stack).await;
        assert_eq!(told(&stack), ticks([1]), "the second came too late");
        sweep(&stack).await;
        assert!(stored(&stack).await.is_empty(), "overdue, or used up");
    }
}

// Prevents: events of a removed observer that arrive all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_ends_with_its_binding() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;
    assert!(stack.deps.archive.held.contains("sub_1"));

    let bindings = stack.deps.bindings().await;
    assert!(bindings.delete_if_unchanged(&binding).await.unwrap());
    unarchive(&stack).await;

    queue_ends(&stack).await;
    assert!(told(&stack).is_empty());
}

// Prevents: a session store that is briefly away starting a turn in the
// archived conversation, or costing it what was held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_read_neither_delivers_nor_loses_a_held_event() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;

    stack.data.lock().unwrap().fail_session_get = true;
    let reads = stack.calls("session::get").len();
    stack.deps.archive.undone.send_replace(());
    wait_for("a failed look", || {
        stack.calls("session::get").len() > reads
    })
    .await;
    assert!(told(&stack).is_empty());
    assert!(stack.deps.archive.held.contains("sub_1"));

    stack.data.lock().unwrap().fail_session_get = false;
    unarchive(&stack).await;
    queue_ends(&stack).await;
    assert_eq!(told(&stack), ticks([1]));
}

// Prevents: "approved" before "changes requested" because the engine's
// deliveries overlap and the later one got here first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_wait_in_the_order_of_their_calls() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);

    for n in [5, 3, 4, 1, 2] {
        let event = json!({ "tick": n });
        assert!(hold(&stack.deps, &binding, &event, Some(n), true));
    }

    assert_eq!(waiting(&stack), [1, 2, 3, 4, 5]);
}

// Prevents: a once observer that delivers the later of two calls, because the
// engine's deliveries overlap and that one got here first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_once_observer_keeps_the_event_whose_call_was_first() {
    let stack = stack(false).await;
    let binding = once("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);

    for n in [200, 100, 300] {
        let event = json!({ "tick": n });
        assert!(hold(&stack.deps, &binding, &event, Some(n), true));
    }

    assert_eq!(waiting(&stack), [100]);
}

// Prevents: an event that comes after a look, and is forgotten with what that
// look found.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_look_found_says_nothing_about_events_that_came_since() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    let held = &stack.deps.archive.held;
    let event = json!({ "tick": 1 });
    assert!(hold(&stack.deps, &binding, &event, None, true));
    tokio::time::sleep(Duration::from_millis(5)).await;
    let looked_at = AgentMessage::now_ms();
    let event = json!({ "tick": 2 });
    assert!(hold(&stack.deps, &binding, &event, None, true));

    assert!(!held.discard("sub_1", looked_at));
    assert_eq!(waiting(&stack), [2]);
    assert!(held.discard("sub_1", looked_at));
    assert!(!held.contains("sub_1"));
}

// Prevents: an event whose call was first but which came after the deadline
// taking the observer away from one that came in time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_event_does_not_retire_the_observer_under_one_in_time() {
    let stack = stack(false).await;
    let mut binding = observer("sub_1", "s1");
    binding.lifecycle.expires_at = Some(AgentMessage::now_ms() + LEFT_MS);
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    let hold = |n: i64| {
        let event = json!({ "tick": n });
        assert!(hold(&stack.deps, &binding, &event, Some(n), true));
    };

    hold(20);
    deadline_passes(&stack).await;
    hold(10);
    unarchive(&stack).await;
    queue_ends(&stack).await;

    assert_eq!(told(&stack), ticks([20]));
    sweep(&stack).await;
    assert!(stored(&stack).await.is_empty(), "the pass retires it");
}

// Prevents: a held event that is lost, with a false alarm, when the store fails
// just as it is delivered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_event_stays_until_its_claim_works() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;

    let claims = || stack.calls("harness::state::compare-and-set").len();
    stack.data.lock().unwrap().fail_binding_swap = true;
    let before = claims();
    unarchive(&stack).await;
    wait_for("a claim that fails", || claims() > before).await;
    assert!(told(&stack).is_empty());
    stack.data.lock().unwrap().fail_binding_swap = false;
    queue_ends(&stack).await;

    assert_eq!(told(&stack), ticks([1]));
}

// Prevents: "approved" before "changes requested" when both came in the same
// millisecond and the first could not be delivered at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_claim_does_not_swap_events_of_the_same_moment() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    for n in 1..=2 {
        let event = json!({ "tick": n });
        assert!(hold(&stack.deps, &binding, &event, Some(1), true));
    }
    until_noted(&stack).await;

    let claims = || stack.calls("harness::state::compare-and-set").len();
    stack.data.lock().unwrap().fail_binding_swap = true;
    let before = claims();
    unarchive(&stack).await;
    wait_for("a claim that fails", || claims() > before).await;
    stack.data.lock().unwrap().fail_binding_swap = false;
    queue_ends(&stack).await;

    assert_eq!(told(&stack), ticks(1..=2));
}

async fn until_noted(stack: &Stack) {
    wait_for("the note that events wait", || {
        let data = stack.data.lock().unwrap();
        !data.state[&(BINDING_SCOPE.to_string(), "sub_1".to_string())]["gap"].is_null()
    })
    .await;
}

// Prevents: a conversation told of lost events although all arrived, because
// the answer to a write got lost, or the note could not be taken off at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_takes_its_note_off_whatever_fails() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    stack.data.lock().unwrap().lose_binding_swap = true;
    tick(&stack, 1).await;
    until_noted(&stack).await;
    // Another look while the archive stands, which notes it again.
    let looks = || stack.calls("session::archived").len();
    let before = looks();
    stack.deps.archive.undone.send_replace(());
    wait_for("another look", || looks() > before).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // As if it were delivered, so the next write is the one that ends it.
    assert_eq!(waiting(&stack), [1]);

    let writes = || stack.calls("harness::state::compare-and-set").len();
    stack.data.lock().unwrap().fail_binding_swap = true;
    let before = writes();
    unarchive(&stack).await;
    wait_for("a write that fails", || writes() > before).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(stack.deps.archive.held.contains("sub_1"), "it tries again");
    stack.data.lock().unwrap().fail_binding_swap = false;
    queue_ends(&stack).await;

    assert_eq!(read(&stack, "sub_1").await.gap, None);
}

// Prevents: a return nobody hears of, because a queue that outlived the pause
// took the return's gap for its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_leaves_the_gap_of_a_return() {
    let stack = stack(false).await;
    let mut binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;
    until_noted(&stack).await;
    binding.gap = Some(Gap {
        since: 7,
        lost: false,
        dropped: 0,
    });
    store(&stack, &binding);
    assert_eq!(waiting(&stack), [1]);

    unarchive(&stack).await;
    queue_ends(&stack).await;

    assert_eq!(read(&stack, "sub_1").await, binding);
}

// Prevents: a queue that asks again and again whether the archive was undone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_reads_nothing_while_it_waits() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let calls = stack.data.lock().unwrap().calls.len();
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(stack.data.lock().unwrap().calls.len(), calls);
}
