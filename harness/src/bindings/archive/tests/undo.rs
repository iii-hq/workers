//! The time in which an archive can be undone, the reports and deadlines that
//! meet an archive, and what a pass reads.
use std::time::Duration;

use super::*;
use crate::bindings::expiry;
use crate::child_report::Mode;
use crate::child_report::tests::report_binding;

/// More of the undo time than any of these tests takes. One that needs its end
/// says so ([`undo_time_ends`]).
const LEFT_MS: i64 = 50_000;

fn archive_just_now(stack: &Stack) {
    archive_with(stack, LEFT_MS);
}

/// The report of `sub` to `s1`, without its deadline, and the child's end.
fn report_of_an_ended_child(stack: &Stack) -> Value {
    let mut report = report_binding("cr_1", "s1", "sub", Mode::All);
    report.lifecycle.expires_at = None;
    store(stack, &report);
    let mut data = stack.data.lock().unwrap();
    let child = data
        .state
        .get_mut(&(TURN_SCOPE.to_string(), "sub".to_string()))
        .unwrap();
    child["display_parent_session_id"] = json!("s1");
    child["updated_at"] = json!(2_000);
    json!({
        "session_id": "sub", "parent_session_id": "s1", "turn_id": "t_last", "ended_at": 2_000,
    })
}

// Prevents: a conversation archived by mistake and brought back with Undo
// losing an observer, or what happened in between.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_undone_archive_keeps_the_observers_and_what_they_observed() {
    for binding in [observer("sub_1", "s1"), once("sub_1", "s1")] {
        let stack = stack(false).await;
        store(&stack, &binding);
        archive_just_now(&stack);

        let result = deliver(&stack, "sub_1").await;

        assert_eq!(result.gate.as_deref(), Some("archived"), "{result:?}");
        assert_eq!(stored(&stack).await, ["sub_1"]);
        assert!(messages(&stack, "s1").is_empty());
        assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");

        unarchive(&stack).await;
        wait_for("the held delivery", || !messages(&stack, "s1").is_empty()).await;
        assert_eq!(messages(&stack, "s1"), ["e_fire_sub_1_1"]);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_delivery_starts_no_turn_when_the_archive_stays() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));
    archive_just_now(&stack);

    deliver(&stack, "sub_1").await;
    undo_time_ends(&stack);

    wait_for("the end of the queue", || {
        !stack.deps.archive.held.contains("sub_1")
    })
    .await;
    sweep(&stack).await;
    assert!(messages(&stack, "s1").is_empty());
    assert!(read(&stack, "sub_1").await.paused_at.is_some());
    assert_eq!(turn(&stack, "s1")["turn_id"], "t_last");
}

// Prevents: a pass that pauses observers while the archive can be undone, one
// that never comes back for them, and a timer for every pass. It reads all it
// needs from the sessions, so the pass at boot sets the timer again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pass_waits_for_the_undo_time_with_one_timer() {
    let stack = stack(false).await;
    let all = vec![observer("root", "s1"), observer("sub", "sub")];
    for binding in &all {
        store(&stack, binding);
    }
    archive_just_now(&stack);

    for _ in 0..3 {
        assert!(settle(&stack.deps, all.clone()).await.is_empty());
    }

    for binding in &all {
        assert_eq!(&read(&stack, &binding.id).await, binding);
    }
    assert_eq!(stack.deps.archive.timer.len(), 1);
    // Its end brings the next pass. On a machine so slow that the time is over
    // before the first look, that look pauses them already.
    archive_with(&stack, 300);
    loop {
        assert!(settle(&stack.deps, all.clone()).await.is_empty());
        if read(&stack, "root").await.paused_at.is_some() {
            break;
        }
        let kick = stack.deps.kicks.bindings.notified();
        tokio::time::timeout(Duration::from_secs(10), kick)
            .await
            .expect("the pass runs again");
    }
    assert!(read(&stack, "sub").await.paused_at.is_some());
}

// Prevents: an orchestrator that hands out its work in rounds going on after
// its conversation was archived, each child's report starting the next round.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_report_starts_no_turn_in_an_archived_conversation() {
    for archived in [true, false] {
        let stack = stack(archived).await;
        let event = report_of_an_ended_child(&stack);

        let result = deliver_event(&stack, "cr_1", event).await;

        assert_eq!(result.delivered, !archived, "{result:?}");
        assert!(stored(&stack).await.is_empty());
        let parent = turn(&stack, "s1");
        assert_eq!(parent["turn_id"] == "t_last", archived);
        assert_eq!(messages(&stack, "s1").is_empty(), archived);
        if archived {
            assert_eq!(parent["status"], "cancelled", "nothing waits on it");
            assert_eq!(turn(&stack, "sub")["status"], "completed");
        }
    }
}

// Prevents: "stopped by user." in a conversation that waited for a sub-agent
// whose own wait the archive ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_child_says_that_its_parent_was_archived() {
    for archived in [true, false] {
        let stack = stack(archived).await;
        let event = report_of_an_ended_child(&stack);
        let key = (TURN_SCOPE.to_string(), "sub".to_string());
        stack.data.lock().unwrap().state.get_mut(&key).unwrap()["status"] = json!("cancelled");

        let result = deliver_event(&stack, "cr_1", event).await;

        assert!(!result.delivered, "{result:?}");
        assert!(stored(&stack).await.is_empty());
        assert_eq!(turn(&stack, "s1")["exchange_finished"], true);
        assert_eq!(recorded(&stack, "s1", "e_t_last_stopped"), !archived);
        let reason = if archived {
            "the conversation was archived"
        } else {
            "cancelled by user"
        };
        assert_eq!(completion(&stack), reason);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_report_waits_for_the_undo_time() {
    let stack = stack(false).await;
    let event = report_of_an_ended_child(&stack);
    archive_just_now(&stack);

    let result = deliver_event(&stack, "cr_1", event).await;

    assert_eq!(result.gate.as_deref(), Some("archived"), "{result:?}");
    assert_eq!(stored(&stack).await, ["cr_1"]);
    unarchive(&stack).await;
    wait_for("the held report", || !messages(&stack, "s1").is_empty()).await;
    assert_eq!(messages(&stack, "s1"), ["e_fire_cr_1_1"]);
}

// Prevents: a report that starts a turn in a parent nobody can read, and one
// that is lost with the read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_report_waits_while_its_parent_cannot_be_read() {
    let stack = stack(false).await;
    let event = report_of_an_ended_child(&stack);
    stack.data.lock().unwrap().fail_session_get = true;

    let result = deliver_event(&stack, "cr_1", event).await;

    assert_eq!(result.gate.as_deref(), Some("unreadable"), "{result:?}");
    assert_eq!(stored(&stack).await, ["cr_1"]);
    assert!(messages(&stack, "s1").is_empty());
    stack.data.lock().unwrap().fail_session_get = false;
    wait_for("the held report", || !messages(&stack, "s1").is_empty()).await;
    assert_eq!(messages(&stack, "s1"), ["e_fire_cr_1_1"]);
}

// Prevents: the deadline of an observer or of a child report, or its removal,
// starting a turn in an archived conversation, or leaving it waiting for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_observer_of_an_archived_conversation_gets_the_record_only() {
    for removed in [true, false] {
        for binding in [
            once("sub_1", "s1"),
            report_binding("sub_1", "s1", "sub", Mode::All),
        ] {
            let stack = stack(true).await;

            if removed {
                let cause = ObserverLost::Unregistered { by: "other" };
                expiry::report_observer_lost(&stack.deps, &binding, cause).await;
            } else {
                expiry::report_expired_retirement(&stack.deps, &binding).await;
            }

            assert!(recorded(&stack, "s1", "e_obsexpired_sub_1"));
            assert!(messages(&stack, "s1").is_empty());
            let parent = turn(&stack, "s1");
            assert_eq!(parent["turn_id"], "t_last");
            assert_eq!(parent["status"], "cancelled");
            assert_eq!(parent["exchange_finished"], true);
        }
    }
}

// Prevents: a deadline inside the undo time closing a conversation that comes
// back a moment later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_waits_for_the_undo_time() {
    let stack = stack(false).await;
    let mut overdue = once("sub_1", "s1");
    overdue.lifecycle.expires_at = Some(1);
    store(&stack, &overdue);
    archive_just_now(&stack);

    assert!(!expiry::retire_due(&stack.deps, "sub_1", 1).await);

    assert_eq!(stored(&stack).await, ["sub_1"]);
    assert_eq!(turn(&stack, "s1")["status"], "completed");
    unarchive(&stack).await;
    sweep(&stack).await;
    wait_for("the expiry notice", || !messages(&stack, "s1").is_empty()).await;
    assert_eq!(messages(&stack, "s1"), ["e_expire_sub_1"]);
}

// Prevents: one session that cannot be read keeping the observers of every
// archived conversation behind it, however many sub-agents it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_session_does_not_stop_the_others() {
    let stack = stack(true).await;
    let mut all = Vec::new();
    {
        let mut data = stack.data.lock().unwrap();
        data.sessions.insert("bad".into(), json!("not a session"));
        for child in ["c1", "c2", "c3", "c4"] {
            let metadata = json!({ "parent_session_id": "bad" });
            data.sessions.insert(
                child.into(),
                json!({ "session_id": child, "metadata": metadata }),
            );
            all.push(observer(child, child));
        }
    }
    let unreadable = all.clone();
    all.push(observer("root", "s1"));
    for binding in &all {
        store(&stack, binding);
    }

    assert_eq!(settle(&stack.deps, all).await, unreadable);
    assert!(read(&stack, "root").await.paused_at.is_some());
}

/// `broken` sessions nobody can read, which come first in a pass, and their
/// observers.
fn broken_sessions(stack: &Stack, broken: usize) -> Vec<Binding> {
    let mut data = stack.data.lock().unwrap();
    (0..broken)
        .map(|n| {
            let id = format!("broken_{n:02}");
            data.sessions.insert(id.clone(), json!("not a session"));
            observer(&id, &id)
        })
        .collect()
}

// Prevents: three broken sessions in a row keeping the observers of every
// conversation behind them, in each pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn broken_sessions_in_a_row_do_not_hide_the_others() {
    let stack = stack(true).await;
    let mut all = broken_sessions(&stack, 4);
    let unreadable = all.clone();
    all.push(observer("root", "s1"));
    for binding in &all {
        store(&stack, binding);
    }

    assert_eq!(settle(&stack.deps, all).await, unreadable);
    assert!(read(&stack, "root").await.paused_at.is_some());
}

// Prevents: hundreds of calls to a session-manager whose store is away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_soon_stops_asking_when_nothing_can_be_read() {
    let stack = stack(false).await;
    let all = broken_sessions(&stack, 30);

    assert_eq!(settle(&stack.deps, all.clone()).await, all);

    assert_eq!(stack.calls("session::archived").len(), 4);
}

// Prevents: a call for every conversation, sub-agent and side chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_asks_once_for_all_its_conversations() {
    let stack = stack(false).await;
    let all = vec![
        observer("side", "side"),
        observer("sub", "sub"),
        observer("root", "s1"),
        observer("root_2", "s1"),
    ];

    assert_eq!(settle(&stack.deps, all.clone()).await, all);

    let asked = stack.calls("session::archived");
    assert_eq!(asked, [json!({ "session_ids": ["s1", "side", "sub"] })]);
}
