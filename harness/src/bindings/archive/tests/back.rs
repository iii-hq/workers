//! The way back after an unarchive, when something is in its way.
use super::cut_off::until_read;
use super::*;
use crate::functions::delete_session_tree::GUARDS;

async fn observed(stack: &Stack, id: &str) {
    wait_for("the observer", || stack.deps.observer_handles.contains(id)).await;
}

/// `binding`, active and observed, with its source's refusal on the way.
async fn refused(stack: &Stack, binding: &Binding) {
    let mut binding = binding.clone();
    binding.observer_id = Some(binding.id.clone());
    store(stack, &binding);
    stack.data.lock().unwrap().refuse_observers = true;
    let handle = crate::bindings::observe_binding(&stack.deps, &binding).unwrap();
    tokio::spawn(watch_over(stack.deps.clone(), binding, handle));
}

// Prevents: a return that waits until the tools of a running turn are done:
// what happens meanwhile is lost, and an agent that observes the same again in
// that turn gets a twin, so that every event is told twice. And a message
// written while the turn ends, which would start the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_step_does_not_hold_up_the_return() {
    let stack = stack(false).await;
    let request = json!({ "function_id": CRON });
    let mut binding = paused(observer("sub_1", "s1"));
    binding.dedup_key = Some(request.clone());
    store(&stack, &binding);
    let bindings = stack.deps.bindings().await;
    let standing = || bindings.find_duplicate("s1", &request);
    assert_eq!(standing().await.unwrap().as_deref(), Some("sub_1"));

    put_turn(&stack, "s1", "running");
    let step = stack.deps.locks.guard("s1").await;
    sweep(&stack).await;

    assert!(stack.deps.observer_handles.contains("sub_1"));
    assert_eq!(read(&stack, "sub_1").await.paused_at, None);
    assert_eq!(standing().await.unwrap().as_deref(), Some("sub_1"));
    let waiting = || {
        let data = stack.data.lock().unwrap();
        let mut rows = data.state.keys().map(|(scope, _)| scope);
        rows.any(|scope| scope == crate::state::QUEUE_SCOPE)
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting(), "not while the step may be the turn's last");
    drop(step);
    wait_for("the message, for the turn's next step", waiting).await;
    assert!(
        messages(&stack, "s1").is_empty(),
        "the turn reads it itself"
    );
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
}

// Prevents: an observer that works on in the engine for a conversation that
// was archived again while its return was under way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_archive_during_the_return_leaves_no_observer() {
    let stack = stack(false).await;
    store(&stack, &paused(observer("sub_1", "s1")));
    sweep(&stack).await;
    assert!(stack.deps.observer_handles.contains("sub_1"));

    set_archived(&stack, json!({ "archived_at": 5 }));
    sweep(&stack).await;

    assert!(!stack.deps.observer_handles.contains("sub_1"));
    let record = read(&stack, "sub_1").await;
    assert!(record.paused_at.is_some());
    assert_eq!(record.observer_id, None);
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
}

// Prevents: an observer that is dead without the conversation knowing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_source_that_refuses_the_observer_is_told() {
    let stack = stack(false).await;
    stack.data.lock().unwrap().refuse_observers = true;
    store(&stack, &paused(observer("sub_1", "s1")));

    sweep(&stack).await;

    let told = || messages(&stack, "s1").contains(&"e_expire_sub_1".to_string());
    wait_for("the notice", told).await;
    assert!(stored(&stack).await.is_empty());
    let entries = json!(stack.appended("s1")).to_string();
    assert!(
        entries.contains("NOT_OBSERVABLE: nobody may observe it"),
        "{entries}"
    );
}

// Prevents: the notice about a refused observer starting a turn in a
// conversation that was archived again, and the observer lost unseen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_in_an_archived_conversation_waits_for_its_return() {
    for left_ms in [50_000, -1] {
        let stack = stack(false).await;
        archive_with(&stack, left_ms);
        let binding = observer("sub_1", "s1");
        store(&stack, &binding);

        give_up(&stack.deps, "sub_1", "refused").await.unwrap();

        assert_eq!(read(&stack, "sub_1").await, binding);
        assert!(messages(&stack, "s1").is_empty());
        set_archived(&stack, json!({}));
        give_up(&stack.deps, "sub_1", "refused").await.unwrap();
        assert_eq!(messages(&stack, "s1"), ["e_expire_sub_1"]);
        assert!(stored(&stack).await.is_empty());
    }
}

// Prevents: the notice about a refused observer starting the turn a stop ruled
// out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_in_a_stopped_conversation_gets_the_record_only() {
    let stack = stack(false).await;
    let key = (TURN_SCOPE.to_string(), "s1".to_string());
    stack.data.lock().unwrap().state.get_mut(&key).unwrap()["abort"] = json!(true);

    refused(&stack, &observer("sub_1", "s1")).await;

    wait_for("the record", || {
        recorded(&stack, "s1", "e_obsexpired_sub_1")
    })
    .await;
    assert!(stored(&stack).await.is_empty());
    assert!(messages(&stack, "s1").is_empty());
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
}

// Prevents: an observer deleted because its worker starts later than the
// harness, and one that never comes back missing its own deadline.
#[tokio::test]
async fn an_observer_whose_function_nobody_has_yet_stays_until_its_deadline() {
    /// Move the clock of this test, not the SDK's, which has its own thread.
    async fn pass(minutes: u64) {
        // A timer reads the clock when its task first runs: that comes first.
        tokio::time::sleep(Duration::from_millis(50)).await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(minutes * 60)).await;
        tokio::time::resume();
        // Whatever that set off gets the time to finish.
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let stack = stack(false).await;
    let mut binding = once("sub_1", "s1");
    binding.lifecycle.expires_at = Some(AgentMessage::now_ms() + 2 * 60 * 60 * 1_000);
    store(&stack, &paused(binding));

    sweep(&stack).await;
    wait_for("the message", || !messages(&stack, "s1").is_empty()).await;
    let told = || messages(&stack, "s1").contains(&"e_expire_sub_1".to_string());

    pass(60).await;
    let handle = stack.deps.observer_handles.get("sub_1").unwrap();
    assert_eq!(handle.state(), ObserverState::Pending);
    assert_eq!(read(&stack, "sub_1").await.paused_at, None);
    assert!(!told());

    pass(61).await;
    wait_for("the deadline's notice", told).await;
    assert!(stored(&stack).await.is_empty());
}

// Prevents: a session store that is briefly away at a refusal ending the
// exchange of a conversation nobody archived.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_changes_nothing_while_the_session_cannot_be_read() {
    let stack = stack(false).await;
    let binding = once("sub_1", "s1");
    store(&stack, &binding);
    stack.data.lock().unwrap().fail_session_get = true;

    assert!(give_up(&stack.deps, "sub_1", "refused").await.is_err());

    assert_eq!(read(&stack, "sub_1").await, binding);
    assert_eq!(turn(&stack, "s1")["status"], "completed");
    assert_ne!(turn(&stack, "s1")["exchange_finished"], true);
    stack.data.lock().unwrap().fail_session_get = false;
    give_up(&stack.deps, "sub_1", "refused").await.unwrap();
    assert_eq!(messages(&stack, "s1"), ["e_expire_sub_1"]);
}

// Prevents: a pass every 30 seconds for good for one observer that cannot come
// back, and an hour's wait after a moment in which many passes failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retries_wait_longer_each_time_until_a_pass_is_clean() {
    let minutes = |retries| retry_wait(retries) as f64 / 60_000.0;
    assert_eq!([0, 1, 2, 6].map(minutes), [0.5, 1.0, 2.0, 32.0]);
    assert_eq!([7, 8, u32::MAX].map(minutes), [60.0; 3]);

    let stack = stack(false).await;
    let retries = || stack.deps.archive.retries.load(Ordering::Relaxed);
    store(&stack, &paused(observer("sub_1", "s1")));
    stack.data.lock().unwrap().fail_session_get = true;
    for _ in 0..3 {
        sweep(&stack).await;
        assert_eq!(retries(), 1, "one retry is set, however many passes fail");
    }
    // As when it ran.
    assert!(stack.deps.archive.timer.cancel(RETRY_TIMER));
    sweep(&stack).await;
    assert_eq!(retries(), 2);

    stack.data.lock().unwrap().fail_session_get = false;
    sweep(&stack).await;
    // The message about the return is part of it.
    until_read(&stack, "the end of the gap", |binding| {
        binding.gap.is_none()
    })
    .await;
    sweep(&stack).await;
    assert_eq!(retries(), 0);
    assert!(stack.deps.archive.timer.is_empty());
}

// Prevents: one failed read at the unarchive leaving an observer paused until
// some worker changes, perhaps days later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_read_at_the_return_is_tried_again() {
    let fail_sessions = |stack: &Stack, fail| stack.data.lock().unwrap().fail_session_get = fail;
    let fail_bindings = |stack: &Stack, fail| stack.data.lock().unwrap().fail_binding_list = fail;
    for fail in [
        &fail_sessions as &(dyn Fn(&Stack, bool) + Sync),
        &fail_bindings,
    ] {
        let stack = stack(false).await;
        let binding = paused(observer("sub_1", "sub"));
        store(&stack, &binding);
        fail(&stack, true);

        sweep(&stack).await;

        assert_eq!(stack.deps.archive.timer.len(), 1, "the pass runs again");
        assert_eq!(read(&stack, "sub_1").await, binding);
        fail(&stack, false);
        sweep(&stack).await;
        observed(&stack, "sub_1").await;
    }
}

// Prevents: a record that says the observer is back when nothing observes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_return_a_deletion_stops_leaves_the_observer_paused() {
    let stack = stack(false).await;
    let binding = paused(observer("sub_1", "s1"));
    store(&stack, &binding);
    let guard = (GUARDS.to_string(), "s1".to_string());
    let deletion = json!("deletion_1");
    stack
        .data
        .lock()
        .unwrap()
        .state
        .insert(guard.clone(), deletion);

    sweep(&stack).await;

    assert_eq!(read(&stack, "sub_1").await, binding);
    assert!(!stack.deps.observer_handles.contains("sub_1"));
    assert_eq!(stack.deps.archive.timer.len(), 1, "the pass runs again");
    stack.data.lock().unwrap().state.remove(&guard);
    sweep(&stack).await;
    observed(&stack, "sub_1").await;
}

/// A one-shot observer of a key that has been written meanwhile.
fn watching_a_written_key(stack: &Stack) -> Binding {
    let mut binding = once("sub_1", "s1");
    binding.source = Some(SourceSpec {
        function_id: crate::bindings::STATE_ON_CHANGED_FN.into(),
        namespace: None,
        args: None,
        filters: Some(json!({
            "input.scope": { "$eq": "builds" }, "input.key": { "$eq": "b1" },
        })),
    });
    assert_eq!(binding.state_watch(), (Some("builds"), Some("b1")));
    let mut data = stack.data.lock().unwrap();
    let written = ("builds".to_string(), "b1".to_string());
    data.state.insert(written, json!({ "status": "done" }));
    binding
}

async fn told_once(stack: &Stack) {
    let told = || {
        let messages = messages(stack, "s1");
        messages
            .iter()
            .filter(|id| id.starts_with("e_fire_"))
            .count()
    };
    wait_for("the value written meanwhile", || told() == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(told(), 1, "once");
}

// Prevents: a value written during the archive that nobody is told of, because
// the observer was still there at the return and so was not observed again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_that_was_still_there_is_caught_up_at_the_return() {
    let stack = stack(false).await;
    let binding = watching_a_written_key(&stack);
    crate::bindings::observe_binding(&stack.deps, &binding).unwrap();
    store(&stack, &paused(binding));
    sweep(&stack).await;
    assert_eq!(read(&stack, "sub_1").await.paused_at, None);
    told_once(&stack).await;
}

// Prevents: a harness that starts in the archive, finds the value, drops it and
// takes it for told, when the person unarchives before a pass has paused the
// observer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_value_found_at_boot_in_an_archive_is_told_after_an_unarchive_before_any_pass() {
    let stack = stack(true).await;
    let binding = watching_a_written_key(&stack);
    store(&stack, &binding);
    crate::bindings::gc::run(&stack.deps).await;
    assert!(messages(&stack, "s1").is_empty(), "archived");
    set_archived(&stack, json!({}));
    told_once(&stack).await;
}
