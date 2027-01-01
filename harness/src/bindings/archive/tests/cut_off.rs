//! What a pass, a delivery or the whole harness leaves unfinished is on the
//! record, and the next pass finishes it.
use super::held::{queue_ends, tick, told};
use super::*;
use crate::bindings::expiry;

/// More of the undo time than any of these tests takes.
const LEFT_MS: i64 = 50_000;

/// `binding` as a pass leaves it that was cut off right after its first write.
fn cut_off(mut binding: Binding) -> Binding {
    binding.observer_id = Some(binding.id.clone());
    binding.paused_at = Some(7);
    binding
}

pub(super) async fn until_read(stack: &Stack, what: &str, done: impl Fn(&Binding) -> bool) {
    for _ in 0..1_000 {
        if done(&read(stack, "sub_1").await) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

// Prevents: whoever waits for a sub-agent or a workflow step waiting for good,
// because the harness ended between the pause and the end of the exchange.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_that_was_cut_off_still_ends_the_exchange() {
    let stack = stack(true).await;
    store(&stack, &cut_off(once("sub_1", "s1")));

    sweep(&stack).await;

    assert_eq!(turn(&stack, "s1")["exchange_finished"], true);
    assert_eq!(turn(&stack, "s1")["status"], "cancelled");
    assert_eq!(completion(&stack), "the conversation was archived");
    assert!(!recorded(&stack, "s1", "e_t_last_stopped"));
    assert_eq!(read(&stack, "sub_1").await.observer_id, None);
    let passes = stack.calls(crate::events::ON_TURN_COMPLETED_FN).len();
    sweep(&stack).await;
    let again = stack.calls(crate::events::ON_TURN_COMPLETED_FN).len();
    assert_eq!(again, passes, "once");
}

// Prevents: a chat whose step runs long holding up the pass for all others,
// once for each of its observers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_conversation_is_waited_for_once_in_a_pass() {
    let stack = stack(true).await;
    let ids = ["sub_1", "sub_2", "sub_3"];
    for id in ids {
        store(&stack, &observer(id, "s1"));
    }
    let step = stack.deps.locks.guard("s1").await;

    let limit = EXCHANGE_WAIT + Duration::from_secs(8);
    tokio::time::timeout(limit, sweep(&stack))
        .await
        .expect("one wait, not three");

    for id in ids {
        let record = read(&stack, id).await;
        assert!(record.paused_at.is_some(), "no turn starts meanwhile");
        assert!(record.observer_id.is_some(), "the next pass goes on");
    }
    assert!(is_retry_set(&stack.deps));
    drop(step);
    sweep(&stack).await;
    for id in ids {
        assert_eq!(read(&stack, id).await.observer_id, None);
    }
}

// Prevents: "stopped by user." in a conversation that is back before its
// exchange has ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exchange_an_archive_ends_never_says_a_person_stopped_it() {
    let stack = stack(false).await;
    let waited_on = [once("sub_1", "s1")];

    crate::child_report::try_close_parked(&stack.deps, "s1", &waited_on, ExchangeEnd::Archived)
        .await
        .unwrap();

    assert_eq!(turn(&stack, "s1")["status"], "cancelled");
    assert_eq!(completion(&stack), "the conversation was archived");
    assert!(!recorded(&stack, "s1", "e_t_last_stopped"));
}

// Prevents: a stop that vanishes from the transcript because the conversation
// was archived before its exchange had ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_archive_after_a_stop_leaves_it_the_persons_stop() {
    let stack = stack(true).await;
    let key = (TURN_SCOPE.to_string(), "s1".to_string());
    stack.data.lock().unwrap().state.get_mut(&key).unwrap()["abort"] = json!(true);
    store(&stack, &once("sub_1", "s1"));

    sweep(&stack).await;

    assert_eq!(turn(&stack, "s1")["exchange_finished"], true);
    assert_eq!(completion(&stack), "cancelled by user");
    assert!(recorded(&stack, "s1", "e_t_last_stopped"));
}

// Prevents: an engine observer that works on for an archived conversation
// because disposing it failed once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_that_could_not_be_disposed_is_disposed_later() {
    let stack = stack(true).await;
    store(&stack, &observer("sub_1", "s1"));
    stack.data.lock().unwrap().fail_dispose = true;

    sweep(&stack).await;

    let record = read(&stack, "sub_1").await;
    assert!(record.paused_at.is_some());
    assert_eq!(record.observer_id.as_deref(), Some("sub_1"));
    assert!(is_retry_set(&stack.deps));
    stack.data.lock().unwrap().fail_dispose = false;
    sweep(&stack).await;
    assert_eq!(read(&stack, "sub_1").await.observer_id, None);
    assert!(!is_retry_set(&stack.deps));
}

// Prevents: a pass that read an archive which is over, pauses for it, and takes
// the events with it that wait for the undo of the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_for_an_archive_that_is_over_loses_no_event() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;

    // What the pass read was the archive before this one.
    let binding = read(&stack, "sub_1").await;
    pause(&stack.deps, binding, &mut HashSet::new())
        .await
        .unwrap();
    assert!(read(&stack, "sub_1").await.paused_at.is_some());
    tick(&stack, 2).await;
    sweep(&stack).await;

    assert_eq!(read(&stack, "sub_1").await.paused_at, None);
    assert_eq!(stack.deps.archive.waiting("sub_1"), 2);
    unarchive(&stack).await;
    queue_ends(&stack).await;
    assert_eq!(told(&stack).len(), 2);
}

// Prevents: events that vanish with a restart of the harness, without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_a_restart_lost_are_told_once() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;
    let waits = |binding: &Binding| binding.gap.as_ref().is_some_and(|gap| gap.lost);
    until_read(&stack, "the note that events wait", waits).await;
    // Another harness, which has the record and not the events.
    let mut restarted = stack.deps.clone();
    restarted.archive = Archive::default();
    set_archived(&stack, json!({}));

    expiry::sweep(&restarted).await;

    let words = "came while this conversation was archived";
    wait_for("the notice", || told_of_gap(&stack, "s1", words)).await;
    // It may wait for one of them. The turn begins after its message is there.
    wait_for("a turn for the notice", || {
        turn(&stack, "s1")["turn_id"] != "t_last"
    })
    .await;
}

// Prevents: a conversation told of events that were lost although all arrived.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_that_arrive_leave_no_gap() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_with(&stack, LEFT_MS);
    tick(&stack, 1).await;
    until_read(&stack, "the note that events wait", |binding| {
        binding.gap.is_some()
    })
    .await;

    unarchive(&stack).await;
    queue_ends(&stack).await;

    assert_eq!(read(&stack, "sub_1").await.gap, None);
    sweep(&stack).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(told(&stack).len(), 1);
}

// Prevents: a conversation whose observers are back and that never hears of
// the gap, because the message could not be written at that moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_is_told_until_it_is_in_the_transcript() {
    let stack = stack(false).await;
    store(&stack, &paused(observer("sub_1", "s1")));
    stack.data.lock().unwrap().fail_append = true;

    sweep(&stack).await;
    wait_for("the retry", || is_retry_set(&stack.deps)).await;

    let record = read(&stack, "sub_1").await;
    assert_eq!((record.paused_at, record.gap.is_some()), (None, true));
    stack.data.lock().unwrap().fail_append = false;
    sweep(&stack).await;
    until_read(&stack, "the end of the gap", |binding| {
        binding.gap.is_none()
    })
    .await;
    sweep(&stack).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(messages(&stack, "s1").len(), 1, "once");
}

// Prevents: a false alarm, in a turn that is paid, because the events arrived
// after the pass had read the record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_that_closed_since_the_pass_read_it_is_not_told() {
    let stack = stack(false).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);

    for id in ["sub_1", "gone"] {
        let stale = with_lost_events(observer(id, "s1"));
        tell(&stack.deps, "s1", true, &[stale]).await.unwrap();
    }

    assert!(told(&stack).is_empty());
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
    assert_eq!(read(&stack, "sub_1").await, binding);
}

// Prevents: a paid turn in a conversation that was archived between the pass
// and the message, and one that never hears of its lost events for that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_is_not_told_in_a_conversation_archived_meanwhile() {
    for left_ms in [LEFT_MS, -1] {
        let stack = stack(false).await;
        let binding = with_lost_events(observer("sub_1", "s1"));
        store(&stack, &binding);
        archive_with(&stack, left_ms);

        let bindings = [binding.clone()];
        tell(&stack.deps, "s1", true, &bindings).await.unwrap();

        assert!(told(&stack).is_empty());
        assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
        assert_eq!(read(&stack, "sub_1").await, binding);
        set_archived(&stack, json!({}));
        tell(&stack.deps, "s1", true, &bindings).await.unwrap();
        assert_eq!(told(&stack).len(), 1);
    }
}

// Prevents: a second message, and a second paid step, when two passes find the
// same gaps or one of them could not be taken off the record at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_passes_tell_a_gap_once() {
    let stack = stack(false).await;
    let both = ["sub_1", "sub_2"].map(|id| with_lost_events(observer(id, "s1")));
    for binding in &both {
        store(&stack, binding);
    }
    stack.data.lock().unwrap().fail_binding_swap = true;
    let mend = async {
        wait_for("the message", || !told(&stack).is_empty()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        stack.data.lock().unwrap().fail_binding_swap = false;
    };

    let (first, second, ()) = tokio::join!(
        tell(&stack.deps, "s1", true, &both),
        tell(&stack.deps, "s1", true, &both),
        mend,
    );

    first.unwrap();
    second.unwrap();
    assert_eq!(told(&stack).len(), 1);
    for binding in &both {
        assert_eq!(read(&stack, &binding.id).await.gap, None);
    }
}

// Prevents: an observer whose deadline passed retired before its conversation
// has heard of the events that were lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_waits_until_the_gap_is_told() {
    let stack = stack(false).await;
    let mut overdue = with_lost_events(observer("sub_1", "s1"));
    overdue.lifecycle.expires_at = Some(1);
    store(&stack, &overdue);

    assert!(!expiry::retire_due(&stack.deps, "sub_1", 1).await);
    assert_eq!(stored(&stack).await, ["sub_1"]);
    sweep(&stack).await;

    let words = "did not reach it";
    wait_for("the notice", || told_of_gap(&stack, "s1", words)).await;
    until_read(&stack, "the end of the gap", |binding| {
        binding.gap.is_none()
    })
    .await;
    let kick = stack.deps.kicks.bindings.notified();
    tokio::time::timeout(Duration::from_secs(20), kick)
        .await
        .expect("the pass runs again");
    sweep(&stack).await;
    assert!(stored(&stack).await.is_empty());
}

// Prevents: a pass every 30 seconds for good for a message that is refused
// each time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_is_refused_each_time_is_tried_less_and_less() {
    let stack = stack(false).await;
    let mut binding = with_lost_events(observer("sub_1", "s1"));
    binding.gap.as_mut().unwrap().lost = false;
    store(&stack, &binding);
    stack.data.lock().unwrap().fail_append = true;

    for tries in 1..=3 {
        sweep(&stack).await;
        wait_for("the retry", || is_retry_set(&stack.deps)).await;
        assert_eq!(stack.deps.archive.retries.load(Ordering::Relaxed), tries);
        // As when it ran.
        assert!(stack.deps.archive.timer.cancel(RETRY_TIMER));
    }
}

// Prevents: a source that runs on for an archived conversation, because the
// record of a return could not be written and only the observer was created.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_archive_after_a_failed_return_leaves_no_observer() {
    let stack = stack(false).await;
    store(&stack, &paused(observer("sub_1", "s1")));
    stack.data.lock().unwrap().fail_binding_swap = true;
    sweep(&stack).await;
    assert!(stack.deps.observer_handles.contains("sub_1"));
    assert!(read(&stack, "sub_1").await.paused_at.is_some());

    stack.data.lock().unwrap().fail_binding_swap = false;
    set_archived(&stack, json!({ "archived_at": 5 }));
    sweep(&stack).await;

    assert!(!stack.deps.observer_handles.contains("sub_1"));
    assert_eq!(read(&stack, "sub_1").await.observer_id, None);
}

// Prevents: a deadline that waits for some other event, because the sessions
// could not be read for a while and then the store once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_outlasts_any_number_of_failed_reads() {
    let stack = stack(false).await;
    let mut overdue = once("sub_1", "s1");
    overdue.lifecycle.expires_at = Some(1);
    store(&stack, &overdue);
    stack.data.lock().unwrap().fail_binding_get = true;

    assert!(!expiry::retire_due_attempt(&stack.deps, "sub_1", 1, 9).await);

    assert!(stack.deps.expiry_timers.is_armed("sub_1"));
}

// Prevents: an observer nobody pauses, because the archive came between the
// refusal's check and the record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_archive_while_observing_runs_the_pass() {
    let stack = stack(false).await;
    stack.data.lock().unwrap().archive_during = Some("harness::state::compare-and-set".into());
    let request = serde_json::from_value(json!({
        "session_id": "s1", "function_id": "demo::on-event",
    }))
    .unwrap();
    let deps = stack.deps.clone();

    let observing =
        tokio::spawn(
            async move { crate::functions::observe::direct_observe(&deps, request).await },
        );

    let kick = stack.deps.kicks.bindings.notified();
    tokio::time::timeout(Duration::from_secs(20), kick)
        .await
        .expect("the pass runs");
    observing.await.unwrap().unwrap();
}
