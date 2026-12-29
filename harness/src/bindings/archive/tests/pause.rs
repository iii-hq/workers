//! Past the undo time: what an archive pauses, and what an unarchive brings
//! back, however late.
use super::*;
use crate::child_report::Mode;
use crate::child_report::tests::report_binding;

// Prevents: a call already on its way when the conversation was archived, or
// an archive no event told of, starting a turn in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_to_an_archived_conversation_pauses_the_observer_and_starts_no_turn() {
    for owner in ["s1", "sub", "side"] {
        let stack = stack(true).await;
        store(&stack, &observer("sub_1", owner));

        let result = deliver(&stack, "sub_1").await;

        assert!(!result.delivered, "{owner}: {result:?}");
        assert_eq!(result.gate.as_deref(), Some("archived"), "{owner}");
        let kick = stack.deps.kicks.bindings.notified();
        tokio::time::timeout(Duration::from_secs(5), kick)
            .await
            .expect("the pass runs");
        sweep(&stack).await;
        assert!(read(&stack, "sub_1").await.paused_at.is_some(), "{owner}");
        let result = deliver(&stack, "sub_1").await;
        assert_eq!(result.gate.as_deref(), Some("archived"), "{owner}");
        assert!(messages(&stack, owner).is_empty(), "{owner}");
        assert_eq!(turn(&stack, owner)["turn_id"], "t_last", "{owner}");
    }
}

// Prevents: a schedule lost with the first start after the update, or with an
// unarchive that comes late: the record is the same afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unarchive_brings_the_observer_back_as_it_was() {
    let stack = stack(true).await;
    let mut binding = observer("sub_1", "s1");
    binding.observer_id = Some("sub_1".into());
    binding.lifecycle.max_fires = Some(5);
    binding.fires = 2;
    binding.source.as_mut().unwrap().filters = Some(json!({ "input.n": { "$eq": 1 } }));
    store(&stack, &binding);

    sweep(&stack).await;
    sweep(&stack).await;

    let record = read(&stack, "sub_1").await;
    assert!(record.paused_at.is_some());
    assert_eq!(record.observer_id, None, "nothing is left to do");
    assert_eq!(stack.calls(crate::bindings::OBSERVERS_DISPOSE_ID).len(), 1);
    assert!(!stack.deps.observer_handles.contains("sub_1"));

    unarchive(&stack).await;
    sweep(&stack).await;

    wait_for("the observer", || {
        stack.deps.observer_handles.contains("sub_1")
    })
    .await;
    wait_for("the message", || {
        told_of_gap(&stack, "s1", "which paused its observers")
    })
    .await;
    for _ in 0..500 {
        if read(&stack, "sub_1").await == binding {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(read(&stack, "sub_1").await, binding);
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last", "starts no turn");

    let result = deliver(&stack, "sub_1").await;
    assert!(result.delivered, "{result:?}");
    assert_eq!(read(&stack, "sub_1").await.fires, 3);
}

// Prevents: pausing what the archived conversation does not observe to notify
// itself, or another conversation's observers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pass_pauses_only_what_notifies_the_archived_conversation() {
    let stack = stack(true).await;
    let mut call = observer("call", "s1");
    call.target = BindingTarget::new("state::set");
    let mut elsewhere = observer("elsewhere", "s1");
    elsewhere.target.payload = Some(json!({ "session_id": "other" }));
    let mut claimed = once("claimed", "s1");
    claimed.fires = 1;
    let kept = vec![
        call,
        elsewhere,
        claimed,
        report_binding("cr_report", "s1", "sub", Mode::All),
        observer("other", "other"),
    ];
    let mut all = vec![
        observer("root", "s1"),
        observer("sub", "sub"),
        observer("side", "side"),
    ];
    all.extend(kept.clone());
    for binding in &all {
        store(&stack, binding);
    }

    assert_eq!(settle(&stack.deps, all.clone()).await, kept);

    for binding in &all {
        let paused = read(&stack, &binding.id).await.paused_at.is_some();
        assert_eq!(paused, !kept.contains(binding), "{}", binding.id);
    }
}

// Prevents: a harness that was down for the unarchive leaving the observers
// paused, and the boot replay observing for an archived conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_without_an_event_brings_them_back_and_the_boot_replay_does_not() {
    let stack = stack(true).await;
    store(&stack, &paused(observer("sub_1", "s1")));
    crate::bindings::gc::run(&stack.deps).await;
    assert!(!stack.deps.observer_handles.contains("sub_1"));

    set_archived(&stack, json!({}));
    sweep(&stack).await;
    wait_for("the observer", || {
        stack.deps.observer_handles.contains("sub_1")
    })
    .await;
}

// Prevents: every renamed conversation running the binding pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_archive_and_an_unarchive_run_the_pass() {
    async fn runs(stack: &Stack) -> bool {
        meta_updated(stack).await;
        let kick = stack.deps.kicks.bindings.notified();
        tokio::time::timeout(Duration::from_millis(50), kick)
            .await
            .is_ok()
    }
    let stack = stack(false).await;
    assert!(!runs(&stack).await, "never archived");
    set_archived(&stack, json!({ "archived_at": 5 }));
    assert!(runs(&stack).await, "archived");
    set_archived(&stack, json!({}));
    assert!(runs(&stack).await, "unarchived");
    assert!(!runs(&stack).await, "renamed");
}

// Prevents: a deadline of an archived conversation starting a turn in it, and
// one that passed meanwhile staying silent after the unarchive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_that_passed_meanwhile_is_told_at_the_return() {
    let stack = stack(true).await;
    let mut overdue = once("sub_1", "s1");
    overdue.lifecycle.expires_at = Some(1);
    store(&stack, &overdue);

    sweep(&stack).await;
    sweep(&stack).await;
    assert!(read(&stack, "sub_1").await.paused_at.is_some());
    assert!(messages(&stack, "s1").is_empty());
    wait_for("the end of the exchange", || {
        turn(&stack, "s1")["exchange_finished"] == true
    })
    .await;

    unarchive(&stack).await;
    sweep(&stack).await;
    wait_for("the notice", || !messages(&stack, "s1").is_empty()).await;
    assert_eq!(messages(&stack, "s1"), ["e_expire_sub_1"]);
    assert!(stored(&stack).await.is_empty());
}

// Prevents: a conversation that waited on its observer staying unfinished for
// good, and with it whoever waits for its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exchange_that_waits_on_a_paused_observer_ends_and_the_observer_stays() {
    let stack = stack(true).await;
    store(&stack, &once("sub_1", "s1"));

    sweep(&stack).await;

    wait_for("the end of the exchange", || {
        turn(&stack, "s1")["exchange_finished"] == true
    })
    .await;
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
    assert_eq!(turn(&stack, "s1")["status"], "cancelled");
    assert!(
        !recorded(&stack, "s1", "e_t_last_stopped"),
        "no person stopped it"
    );

    unarchive(&stack).await;
    sweep(&stack).await;
    let result = deliver(&stack, "sub_1").await;
    assert!(result.delivered, "{result:?}");
    assert_ne!(turn(&stack, "s1")["turn_id"], "t_last");
}

// Prevents: a session store that is briefly away costing a conversation its
// observers, starting them in an archived one, or starting a turn on a guess.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_session_changes_nothing() {
    let stack = stack(true).await;
    let (active, paused) = (observer("sub_1", "s1"), paused(observer("sub_2", "s1")));
    store(&stack, &active);
    store(&stack, &paused);
    stack.data.lock().unwrap().fail_session_get = true;

    let stopped = stops_delivery(&stack.deps, &active, &json!({ "tick": 1 }), None, true).await;
    assert_eq!(stopped.unwrap().gate.as_deref(), Some("unreadable"));
    let all = vec![active.clone(), paused.clone()];
    assert_eq!(settle(&stack.deps, all).await, vec![active.clone()]);
    // But for the note that an event waits, which its own task writes.
    wait_for("the note", || {
        let key = (BINDING_SCOPE.to_string(), "sub_1".to_string());
        !stack.data.lock().unwrap().state[&key]["gap"].is_null()
    })
    .await;
    let mut now = read(&stack, "sub_1").await;
    now.gap = None;
    assert_eq!(now, active);
    assert_eq!(read(&stack, "sub_2").await, paused);
}

// Prevents: a delivery on its way at the pause that still starts a turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_that_comes_after_the_pause_gets_nothing() {
    let stack = stack(true).await;
    let binding = observer("sub_1", "s1");
    store(&stack, &binding);
    sweep(&stack).await;

    let claimed = stack.deps.bindings().await.claim_fire(&binding, None).await;

    assert!(
        matches!(claimed, Ok(crate::bindings::ClaimOutcome::Gone)),
        "{claimed:?}"
    );
}

// Prevents: a paused observer that cannot be removed, or whose removal starts
// a turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_observer_is_listed_as_paused_and_can_be_removed() {
    use crate::functions::observers_list::{dispose, list, waiting};
    let stack = stack(true).await;
    store(&stack, &paused(once("sub_1", "s1")));
    let request = json!({ "session_id": "s1", "observer_id": "sub_1" });

    let listed = list(
        &stack.deps,
        serde_json::from_value(request.clone()).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(listed.observers[0].paused_at, Some(7));
    let waiting = waiting(&stack.deps, Default::default()).await.unwrap();
    assert!(waiting.sessions.is_empty(), "it notifies nobody now");

    let removed = dispose(&stack.deps, serde_json::from_value(request).unwrap())
        .await
        .unwrap();
    assert!(removed.removed);
    assert!(stored(&stack).await.is_empty());
    assert!(messages(&stack, "s1").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_harnesss_conversation_gets_no_message() {
    let stack = stack(false).await;
    stack.data.lock().unwrap().sessions.get_mut("s1").unwrap()["harness"] = json!("acp-fake");
    store(&stack, &paused(observer("sub_1", "s1")));

    sweep(&stack).await;

    for _ in 0..500 {
        if read(&stack, "sub_1").await.gap.is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(read(&stack, "sub_1").await.gap, None);
    assert!(messages(&stack, "s1").is_empty());
}

// Prevents: a harness that pauses nothing, or everything, because its
// session-manager is older and cannot say what is archived.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_an_older_session_manager_everything_goes_on_as_before() {
    let stack = stack(true).await;
    stack.data.lock().unwrap().old_session_manager = true;
    store(&stack, &observer("sub_1", "s1"));

    sweep(&stack).await;

    assert_eq!(read(&stack, "sub_1").await.paused_at, None);
    assert!(deliver(&stack, "sub_1").await.delivered);
    // Not there and not readable either: it is starting, not old.
    stack.data.lock().unwrap().fail_session_get = true;
    let result = deliver(&stack, "sub_1").await;
    assert_eq!(result.gate.as_deref(), Some("unreadable"), "{result:?}");
}

#[test]
fn the_messages_name_the_observers_and_what_is_missing() {
    let mut unlabeled = observer("sub_2", "s1");
    unlabeled.target.payload = None;
    let mut full = observer("sub_1", "s1");
    full.gap = Some(Gap {
        since: 1,
        lost: true,
        dropped: 5,
    });
    let text = gap_text(true, &[full, unlabeled.clone()]);
    assert!(
        text.contains("`cron::on-tick` (every hour, 5 events), `cron::on-tick`."),
        "{text}"
    );
    let text = gap_text(false, &[unlabeled]);
    assert!(
        text.contains("What happened in between may not have reached"),
        "{text}"
    );
}
