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
    std::iter::from_fn(|| stack.deps.archive.held.take_next("sub_1").ok())
        .map(|(_, event)| event["tick"].as_u64().unwrap())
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
        let (_, event) = stack.deps.archive.held.take_next("sub_1").unwrap();
        assert_eq!(event["tick"], n);
    }

    unarchive(&stack).await;
    queue_ends(&stack).await;
    wait_for("the notice", || told(&stack).len() == 2).await;
    let told = told(&stack);
    assert_eq!(told[..1], ticks([HELD_MAX]));
    assert!(told[1].starts_with("e_dropped_sub_1_"), "{told:?}");
    assert!(told[1].contains("5 more events came"), "{told:?}");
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

// Prevents: "expired without firing" about an observer that fired in time, and
// a standing one retired with its events still waiting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_event_held_before_the_deadline_is_delivered_after_it() {
    for mut binding in [observer("sub_1", "s1"), once("sub_1", "s1")] {
        let stack = stack(false).await;
        let due = AgentMessage::now_ms() + 2_000;
        binding.lifecycle.expires_at = Some(due);
        store(&stack, &binding);
        archive_with(&stack, LEFT_MS);

        tick(&stack, 1).await;
        let left = (due - AgentMessage::now_ms()).max(0) as u64;
        tokio::time::sleep(Duration::from_millis(left + 10)).await;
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
