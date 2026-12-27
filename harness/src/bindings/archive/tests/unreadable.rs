//! A conversation of which nobody can say whether it is archived, because it
//! or a parent cannot be read: nothing starts a turn there on a guess, and
//! nothing is lost.
use super::held::{queue_ends, tick, ticks, told};
use super::*;
use crate::bindings::archive::held::look_again_in;
use crate::bindings::expiry;

fn unreadable(stack: &Stack, unreadable: bool) {
    stack.data.lock().unwrap().fail_session_get = unreadable;
}

/// `s1` as a broken store hands it out, which its sub-agent and its side chat
/// have as a parent.
fn break_the_parent(stack: &Stack) -> Value {
    let mut data = stack.data.lock().unwrap();
    let broken = json!("not a session");
    data.sessions.insert("s1".into(), broken).unwrap()
}

fn mend_the_parent(stack: &Stack, session: Value) {
    let mut data = stack.data.lock().unwrap();
    data.sessions.insert("s1".into(), session);
}

// Prevents: a restart of session-manager costing an ordinary conversation what
// its observers bring meanwhile, or mixing it up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_come_late_and_in_order_after_session_manager_was_away() {
    // Known to be live before, and not read since the harness started.
    for known in [true, false] {
        let stack = stack(false).await;
        store(&stack, &observer("sub_1", "s1"));
        let first = usize::from(!known);
        if known {
            assert!(tick(&stack, 0).await.delivered);
        }
        let before = told(&stack);

        unreadable(&stack, true);
        for n in 1..=3 {
            let result = tick(&stack, n).await;
            assert_eq!(result.gate.as_deref(), Some("unreadable"), "{result:?}");
        }
        assert_eq!(told(&stack), before);
        unreadable(&stack, false);
        queue_ends(&stack).await;

        assert_eq!(told(&stack), ticks(first..=3));
        assert_eq!(stored(&stack).await, ["sub_1"]);
    }
}

// Prevents: a paid turn in a sub-agent whose archived parent cannot be read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_that_cannot_be_read_holds_the_events_of_its_sub_agent() {
    for archived in [true, false] {
        let stack = stack(archived).await;
        store(&stack, &observer("sub_1", "sub"));
        let parent = break_the_parent(&stack);

        let result = tick(&stack, 1).await;

        assert_eq!(result.gate.as_deref(), Some("unreadable"), "{result:?}");
        assert_eq!(turn(&stack, "sub")["turn_id"], "t_last");
        mend_the_parent(&stack, parent);
        queue_ends(&stack).await;
        assert_eq!(told(&stack).is_empty(), archived);
        assert_eq!(turn(&stack, "sub")["turn_id"] == "t_last", archived);
        sweep(&stack).await;
        assert_eq!(read(&stack, "sub_1").await.paused_at.is_some(), archived);
    }
}

// Prevents: an agent told that it observes, while nobody knows whether the
// observer is paused right after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observing_is_refused_with_the_session_that_cannot_be_read() {
    let stack = stack(false).await;
    break_the_parent(&stack);
    let request = serde_json::from_value(json!({
        "session_id": "sub", "function_id": "state::on-changed",
    }))
    .unwrap();

    let error = crate::functions::observe::direct_observe(&stack.deps, request)
        .await
        .unwrap_err()
        .to_string();

    let why = "conversation sub or a parent cannot be read right now";
    assert!(error.contains(why), "{error}");
    assert!(error.contains("try again in a moment"), "{error}");
    assert!(stored(&stack).await.is_empty());
}

// Prevents: a deadline that starts a turn on a guess, and one nobody ever comes
// back to.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_waits_until_its_conversation_can_be_read() {
    let stack = stack(false).await;
    let mut overdue = once("sub_1", "s1");
    overdue.lifecycle.expires_at = Some(1);
    store(&stack, &overdue);
    unreadable(&stack, true);
    // As after some hours with another conversation that stays unreadable.
    stack.deps.archive.retries.store(7, Ordering::Relaxed);
    try_again(&stack.deps);

    assert!(!expiry::retire_due(&stack.deps, "sub_1", 1).await);

    assert_eq!(stored(&stack).await, ["sub_1"]);
    unreadable(&stack, false);
    soon("the notice", || !messages(&stack, "s1").is_empty()).await;
    assert_eq!(messages(&stack, "s1"), ["e_expire_sub_1"]);
}

/// Before any wait here would be over by itself.
async fn soon(what: &str, done: impl Fn() -> bool) {
    let limit = Duration::from_secs(15);
    let reached = tokio::time::timeout(limit, wait_for(what, done)).await;
    reached.unwrap_or_else(|_| panic!("too late: {what}"));
}

/// Another function in the registry, as when a worker registers its own.
async fn a_function_is_registered(stack: &Stack, id: &str) {
    let ids = Some(std::collections::BTreeSet::from([id.to_string()]));
    crate::discovery::apply_with_internal(&stack.deps.functions, vec![], ids).await;
}

fn looks(stack: &Stack) -> usize {
    stack.calls("session::get").len() + stack.calls("session::archived").len()
}

/// Let the queue look and fail until it waits a minute for the next look. Moves
/// the clock of the test; the SDK has its own.
async fn wait_long(stack: &Stack) {
    for failures in 0..6 {
        // The look before this one is over, and the queue waits.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let before = looks(stack);
        tokio::time::pause();
        let wait = look_again_in(failures) + Duration::from_secs(1);
        tokio::time::advance(wait).await;
        tokio::time::resume();
        soon("another look", || looks(stack) > before).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
}

// Prevents: events that arrive minutes after session-manager is back, because
// it was announced before its functions were there.
#[tokio::test]
async fn a_queue_looks_again_when_functions_are_registered() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    unreadable(&stack, true);
    tick(&stack, 1).await;
    wait_long(&stack).await;

    let before = looks(&stack);
    crate::engine_events::note_engine_change();
    soon("the look at its connect", || looks(&stack) > before).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    unreadable(&stack, false);
    a_function_is_registered(&stack, "session::get").await;

    soon("the event", || told(&stack) == ticks([1])).await;
}

// Prevents: a conversation that can be read again and still waits, with every
// new event behind the old ones.
#[tokio::test]
async fn an_event_that_finds_its_conversation_readable_wakes_the_queue() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    unreadable(&stack, true);
    tick(&stack, 1).await;
    wait_long(&stack).await;
    unreadable(&stack, false);

    let result = tick(&stack, 2).await;

    assert_eq!(result.gate.as_deref(), Some("waits"), "{result:?}");
    soon("both events", || told(&stack) == ticks([1, 2])).await;
}

// Prevents: an observer that comes back an hour after session-manager did, and
// a pass for every console that comes and goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_that_failed_runs_again_when_functions_are_registered() {
    let passes = |stack: &Stack| {
        let lists = |function| stack.calls(function).into_iter();
        lists("state::list")
            .chain(lists("harness::state::list"))
            .filter(|call| call["scope"] == BINDING_SCOPE)
            .count()
    };
    let stack = stack(false).await;
    store(&stack, &paused(observer("sub_1", "s1")));
    unreadable(&stack, true);
    stack.deps.archive.retries.store(7, Ordering::Relaxed);
    let running = tokio::spawn(expiry::run(std::sync::Arc::new(stack.deps.clone())));
    soon("a pass that fails", || is_retry_set(&stack.deps)).await;

    unreadable(&stack, false);
    a_function_is_registered(&stack, "session::get").await;
    soon("the observer", || {
        stack.deps.observer_handles.contains("sub_1") && !is_retry_set(&stack.deps)
    })
    .await;

    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = passes(&stack);
    a_function_is_registered(&stack, "console::one").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(passes(&stack), before);
    running.abort();
}

// Prevents: an observer that calls a function held up, though it starts no turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_with_a_target_does_not_wait() {
    let stack = stack(false).await;
    let mut call = observer("sub_1", "s1");
    call.target = BindingTarget::new("state::set");
    store(&stack, &call);
    unreadable(&stack, true);

    let event = json!({ "tick": 1 });
    let stopped = stops_delivery(&stack.deps, &call, &event, None, false).await;

    assert_eq!(stopped, None);
    assert!(!stack.deps.archive.held.contains("sub_1"));
}

#[test]
fn looks_get_rarer_up_to_five_minutes() {
    let seconds = |failures| look_again_in(failures).as_secs();
    assert_eq!([0, 1, 5, 8].map(seconds), [1, 2, 32, 256]);
    assert_eq!([9, u32::MAX].map(seconds), [300, 300]);
}
