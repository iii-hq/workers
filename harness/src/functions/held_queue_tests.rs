//! Messages held over a restart ([`crate::held_queue`]) in iii's own loop. A
//! restart is `hold_at_boot` on the stored queue: that is all a new process
//! has of it.
use super::*;
use crate::held_queue::{
    HeldFor, Release, ResumeQueuedRequest, after_restart, hold_at_boot, hold_session, release,
    resume,
};
use crate::state::{QueuedMessage, list_queued};

/// The person writes in a client that shows held messages.
async fn write(stack: &Stack, text: &str, key: &str) -> SendResponse {
    let mut req = request("s", text, Some(key), None);
    req.options.as_mut().unwrap().hold_on_restart = true;
    handle_call(&stack.deps, req).await.unwrap()
}

async fn rows(stack: &Stack) -> Vec<QueuedMessage> {
    list_queued(&stack.deps.iii, "s", 1000).await.unwrap()
}

async fn held(stack: &Stack) -> Vec<String> {
    let held = rows(stack).await.into_iter().filter(|row| row.held);
    held.map(|row| row.entry_id).collect()
}

async fn resumed(stack: &Stack) -> Result<usize, HarnessError> {
    let session_id = "s".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .map(|answer| answer.resumed)
}

async fn turn(stack: &Stack) -> crate::types::turn::TurnRecord {
    crate::state::get_turn(&stack.deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap()
}

fn transcript(stack: &Stack) -> Vec<String> {
    let data = stack.data.lock().unwrap();
    let entries = data.messages.get("s").cloned().unwrap_or_default();
    let id = |entry: Value| entry["entry_id"].as_str().unwrap().to_string();
    entries.into_iter().map(id).collect()
}

/// Two messages wait behind a running turn, and the harness starts again. The
/// turn ends as `after` says.
async fn restarted(after: TurnStatus) -> Stack {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    write(&stack, "first", "k1").await;
    write(&stack, "second", "k2").await;
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 2);
    stack.reset("s", after).await;
    stack
}

// Prevents: what a person queued sending itself after a restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_goes_on_after_a_restart_leaves_the_queue_alone() {
    let stack = restarted(TurnStatus::Running).await;

    assert_eq!(stack.drain("s").await, 0);

    assert!(transcript(&stack).is_empty());
    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: a message stuck for good because nobody can release it: from a
// client that does not ask for it, an agent, an observer, or a voice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_message_whose_client_asked_for_it_is_held() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    let mut from_agent = request("s", "agent", None, None);
    from_agent.options.as_mut().unwrap().hold_on_restart = true;
    let mut spoken = request("s", "spoken", Some("k3"), None);
    let options = spoken.options.as_mut().unwrap();
    options.hold_on_restart = true;
    options.voice = Some(Default::default());
    for req in [
        request("s", "other client", Some("k1"), None),
        from_agent,
        spoken,
    ] {
        handle_call(&stack.deps, req).await.unwrap();
    }

    assert!(hold_at_boot(&stack.deps).await.unwrap().is_empty());

    assert_eq!(stack.drain("s").await, 3);
}

// Prevents: a restart right after the first losing what is held, or a hold
// that a second start undoes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_restart_keeps_them_held() {
    let stack = restarted(TurnStatus::Completed).await;

    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 2);

    assert_eq!(held(&stack).await.len(), 2);
}

// Prevents: Resume that releases the queue with no turn to read it, or a
// second press that starts a second turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_starts_one_turn_in_an_idle_chat() {
    let stack = restarted(TurnStatus::Completed).await;

    assert_eq!(resumed(&stack).await.unwrap(), 2);

    let started = turn(&stack).await;
    assert_ne!(started.turn_id, "t-s");
    assert_eq!(started.status, TurnStatus::Running);
    assert_eq!(resumed(&stack).await.unwrap(), 0);
    assert_eq!(turn(&stack).await.turn_id, started.turn_id);
    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: messages that joined a turn told from it, or those that started one shown as joined,
// when the person's next message takes along what was held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_next_message_takes_along_joins_the_turn_that_waits() {
    let all = ["e_idem_k1", "e_idem_k2", "e_idem_k3"];
    for (status, joined) in [
        (TurnStatus::AwaitingFunctions, &all[..]),
        (TurnStatus::Completed, &[]),
    ] {
        let stack = restarted(status).await;

        write(&stack, "third", "k3").await;

        assert_eq!(transcript(&stack), all, "{status:?}");
        let marks = crate::steered::list(&stack.deps, "s", None).await;
        let marked: Vec<_> = marks.into_iter().map(|row| row.entry_id).collect();
        assert_eq!(marked, joined, "{status:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_gives_them_to_the_turn_that_runs() {
    let stack = restarted(TurnStatus::Running).await;

    assert_eq!(resumed(&stack).await.unwrap(), 2);

    assert_eq!(turn(&stack).await.turn_id, "t-s");
    assert_eq!(stack.drain("s").await, 2);
}

// Prevents: a Resume whose turn cannot start losing the messages, or leaving
// them released with no turn to read them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_whose_turn_cannot_start_fails_in_the_chat() {
    let stack = restarted(TurnStatus::Completed).await;
    stack.data.lock().unwrap().fail_enqueues = 100;

    assert!(resumed(&stack).await.is_err());

    assert_eq!(transcript(&stack)[..2], ["e_idem_k1", "e_idem_k2"]);
    assert_eq!(turn(&stack).await.status, TurnStatus::Failed);
    assert!(rows(&stack).await.is_empty());
}

// Prevents: a release that broke off leaving a message neither held nor read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_that_cannot_write_holds_them_again() {
    let stack = restarted(TurnStatus::Completed).await;
    stack.data.lock().unwrap().fail_appends = 1;

    assert!(resumed(&stack).await.is_err());

    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
    let last = turn(&stack).await;
    assert_eq!((&*last.turn_id, last.continues), ("t-s", false));
    assert_eq!(resumed(&stack).await.unwrap(), 2);
}

// Prevents: a message in the chat that nobody answers, because it was written
// and only the store's answer was lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_written_without_an_answer_from_the_store_gets_its_turn() {
    let stack = restarted(TurnStatus::Completed).await;
    let row = rows(&stack).await.remove(0);
    let lands: Meanwhile = Box::new(move |data| {
        let entry = json!({"entry_id": row.entry_id, "message": row.message});
        data.messages.entry("s".into()).or_default().push(entry);
        data.fail_appends = 1;
    });
    stack.data.lock().unwrap().meanwhile = Some(("session::append", lands));

    assert_eq!(resumed(&stack).await.unwrap(), 2);

    assert_ne!(turn(&stack).await.turn_id, "t-s");
    stack.drain("s").await;
    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: the same when the harness dies before the turn is there: the
// next start must find that one is owed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_is_promised_before_anything_is_written() {
    for writes in [false, true] {
        let stack = restarted(TurnStatus::Completed).await;
        let promised = Arc::new(Mutex::new(None));
        let seen = promised.clone();
        let look: Meanwhile = Box::new(move |data| {
            *seen.lock().unwrap() = Some(data.get(crate::state::TURN_SCOPE, "s"));
        });
        stack.data.lock().unwrap().meanwhile = Some(("session::append", look));

        if writes {
            write(&stack, "third", "k3").await;
        } else {
            resumed(&stack).await.unwrap();
        }

        let record = promised.lock().unwrap().take().unwrap();
        assert_eq!(record["turn_id"], "t-s", "{writes}");
        assert_eq!(record["status"], "completed", "{writes}");
        assert_eq!(record["continues"], true, "{writes}");
        let next = turn(&stack).await;
        assert_ne!(next.turn_id, "t-s", "{writes}");
        assert!(!next.continues, "{writes}");
    }
}

// Prevents: a promised turn that comes although nothing was written for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_whose_held_ones_cannot_be_written_promises_nothing() {
    let stack = restarted(TurnStatus::Completed).await;
    stack.data.lock().unwrap().fail_appends = 1;
    let mut req = request("s", "third", Some("k3"), None);
    req.options.as_mut().unwrap().hold_on_restart = true;

    assert!(handle_call(&stack.deps, req).await.is_err());

    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
    let last = turn(&stack).await;
    assert_eq!((&*last.turn_id, last.continues), ("t-s", false));
}

// Prevents: a message whose turn was stopped, sent again because nobody confirmed it, being
// taken for answered because others were held.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_message_sent_again_gets_its_turn_with_the_held_ones() {
    use crate::types::turn::IdemRecord;
    let stack = restarted(TurnStatus::Cancelled).await;
    let text = AgentMessage::user_text("stopped");
    let mut stopped = turn(&stack).await;
    stopped.stopped_at = Some(stack.deps.cancels.tick(None));
    stopped.sends = vec![IdemRecord::of("s", "t-s", "e_idem_k0", &text, true)];
    crate::state::put_turn(&stack.deps.iii, &stopped, 1000)
        .await
        .unwrap();

    let again = write(&stack, "stopped", "k0").await;

    assert_ne!(again.deduplicated, Some(true));
    assert_ne!(turn(&stack).await.turn_id, "t-s");
    assert!(held(&stack).await.is_empty());
}

// Prevents: a message edited just as it is released staying behind, and the one after it
// going first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_edited_during_the_release_keeps_its_place() {
    let stack = restarted(TurnStatus::Running).await;
    let edited: Meanwhile = Box::new(|data| {
        let rows = data.state.iter_mut();
        let mut rows = rows.filter(|((scope, _), _)| scope == crate::state::QUEUE_SCOPE);
        let first = rows.find(|(_, row)| row["entry_id"] == "e_idem_k1");
        first.unwrap().1["message"] = json!(AgentMessage::user_text("edited"));
    });
    // The first row is read once more before it is written.
    stack.data.lock().unwrap().meanwhile = Some(("state::get", edited));
    let at = stack.deps.cancels.tick(None);

    let released = release(&stack.deps, "s", Release::Resume, at)
        .await
        .unwrap();

    let ids: Vec<_> = released.iter().map(|row| &*row.entry_id).collect();
    assert_eq!(ids, ["e_idem_k1", "e_idem_k2"]);
    assert_eq!(json!(released[0].message)["content"][0]["text"], "edited");
    assert!(held(&stack).await.is_empty());
}

// Prevents: a Stop that leaves the second of two messages from before a restart that set
// the clock back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_all_from_before_the_clock_was_set_back() {
    let stack = waiting().await;
    let ahead = AgentMessage::now_ms() + 3_600_000;
    for (at, row) in rows(&stack).await.into_iter().enumerate() {
        let row = QueuedMessage {
            written_at: Some(ahead + at as i64),
            ..row
        };
        crate::state::enqueue_message(&stack.deps.iii, &row, 1000)
            .await
            .unwrap();
    }

    let asked_at = stack.deps.cancels.tick(None);
    hold_session(&stack.deps, "s", asked_at).await.unwrap();

    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: words said aloud in a chat that is no side chat sending what is paused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_said_aloud_leave_them_held() {
    for after in [TurnStatus::Completed, TurnStatus::Running] {
        let stack = restarted(after).await;
        let mut said = request("s", "What about the hedge?", Some("k3"), None);
        said.options.as_mut().unwrap().voice = Some(Default::default());

        handle_call(&stack.deps, said).await.unwrap();

        let still = held(&stack).await;
        assert_eq!(still, ["e_idem_k1", "e_idem_k2"], "{after:?}");
    }
}

// Prevents: messages stranded when the turn ends just as they are released.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ends_during_resume_is_followed_by_theirs() {
    let stack = restarted(TurnStatus::Running).await;
    let ends: Meanwhile = Box::new(|data| {
        let key = (crate::state::TURN_SCOPE.to_string(), "s".to_string());
        data.state.get_mut(&key).unwrap()["status"] = json!("completed");
    });
    // The first row released is the first write.
    stack.data.lock().unwrap().meanwhile = Some(("state::set", ends));

    assert_eq!(resumed(&stack).await.unwrap(), 2);

    assert_ne!(turn(&stack).await.turn_id, "t-s");
    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: a message that is edited while the queue is written into the chat landing
// behind the one after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_edited_while_the_queue_is_written_keeps_its_place() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    write(&stack, "first", "k1").await;
    write(&stack, "second", "k2").await;
    let read_before = rows(&stack).await;
    {
        let mut data = stack.data.lock().unwrap();
        let first = (data.state.iter_mut())
            .find(|((scope, _), row)| {
                scope == crate::state::QUEUE_SCOPE && row["entry_id"] == "e_idem_k1"
            })
            .unwrap();
        first.1["message"]["content"] = json!([{ "type": "text", "text": "edited" }]);
    }
    let session = stack.deps.session().await;
    let mut delivered = Vec::new();

    crate::turn_loop::drain_these(
        &stack.deps,
        &session,
        "s",
        "t-s",
        None,
        read_before,
        &mut delivered,
    )
    .await
    .unwrap();

    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"]);
    let first = &stack.data.lock().unwrap().messages["s"][0];
    assert!(first.to_string().contains("edited"), "{first}");
}

// Prevents: the last message first in the chat, because those before it changed places while
// the queue was written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn those_moved_while_the_queue_is_written_go_in_their_new_order() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    for (text, key) in [("first", "k1"), ("second", "k2"), ("third", "k3")] {
        write(&stack, text, key).await;
    }
    let read_before = rows(&stack).await;
    let to_the_front = json!({ "session_id": "s", "entry_id": "e_idem_k2",
        "before_entry_id": "e_idem_k1" });
    let to_the_front = serde_json::from_value(to_the_front).unwrap();
    let moved = crate::functions::send::move_queued(&stack.deps, to_the_front).await;
    assert!(moved.unwrap().moved);
    let session = stack.deps.session().await;
    let mut delivered = Vec::new();

    crate::turn_loop::drain_these(
        &stack.deps,
        &session,
        "s",
        "t-s",
        None,
        read_before,
        &mut delivered,
    )
    .await
    .unwrap();

    assert_eq!(transcript(&stack), ["e_idem_k2", "e_idem_k1", "e_idem_k3"]);
}

// Prevents: a message edited into `/clear` while the queue is written into the chat
// landing there as words, and what waits behind it read in the old session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_edited_into_a_clear_meanwhile_ends_what_the_turn_reads() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    write(&stack, "first", "k1").await;
    write(&stack, "second", "k2").await;
    let read_before = rows(&stack).await;
    {
        let mut data = stack.data.lock().unwrap();
        let first = (data.state.iter_mut())
            .find(|((scope, _), row)| {
                scope == crate::state::QUEUE_SCOPE && row["entry_id"] == "e_idem_k1"
            })
            .unwrap();
        first.1["alone"] = json!(crate::stands_alone::Alone::CLEAR);
    }
    let session = stack.deps.session().await;
    let mut delivered = Vec::new();

    crate::turn_loop::drain_these(
        &stack.deps,
        &session,
        "s",
        "t-s",
        None,
        read_before,
        &mut delivered,
    )
    .await
    .unwrap();

    assert!(transcript(&stack).is_empty());
    assert_eq!(rows(&stack).await.len(), 2);
}

// Prevents: the second message before the first in the chat, when two Resumes overlap or
// the person writes during one: the first had released it and was not done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_another_resume_is_releasing_goes_first() {
    for writes in [false, true] {
        let stack = restarted(TurnStatus::Completed).await;
        let first = rows(&stack).await.remove(0);
        let released = QueuedMessage {
            held: false,
            ..first.clone()
        };
        let swapped = crate::state::swap_queued(&stack.deps.iii, &first, Some(&released), 1000);
        assert!(swapped.await.unwrap());

        if writes {
            write(&stack, "third", "k3").await;
        } else {
            resumed(&stack).await.unwrap();
        }

        assert_eq!(transcript(&stack)[..2], ["e_idem_k1", "e_idem_k2"]);
    }
}

// Prevents: a chat that waits for the orphan pass, because the message this send took
// along that did get into the chat was one another Resume had released.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_another_resume_released_gets_its_turn_when_the_rest_fails() {
    let stack = restarted(TurnStatus::Completed).await;
    let first = rows(&stack).await.remove(0);
    let released = QueuedMessage {
        held: false,
        ..first.clone()
    };
    let swapped = crate::state::swap_queued(&stack.deps.iii, &first, Some(&released), 1000);
    assert!(swapped.await.unwrap());
    // Once the first is in the chat and leaves the queue.
    let fails: Meanwhile = Box::new(|data| data.fail_appends = 1);
    stack.data.lock().unwrap().meanwhile = Some(("state::delete", fails));
    let mut req = request("s", "third", Some("k3"), None);
    req.options.as_mut().unwrap().hold_on_restart = true;

    assert!(handle_call(&stack.deps, req).await.is_err());

    assert_eq!(transcript(&stack), ["e_idem_k1"]);
    assert_eq!(held(&stack).await, ["e_idem_k2"]);
    assert_ne!(turn(&stack).await.turn_id, "t-s");
}

// Prevents: a second answer to a message whose row had outlived its delivery, because the
// next message could not be written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_fails_gives_no_turn_to_one_answered_before() {
    let stack = restarted(TurnStatus::Completed).await;
    let mut waiting = rows(&stack).await;
    let second = waiting.remove(1);
    let gone = crate::state::swap_queued(&stack.deps.iii, &second, None, 1000);
    assert!(gone.await.unwrap());
    let session = stack.deps.session().await;
    let first = &waiting[0];
    session
        .append("s", &first.message, Some(&first.entry_id), None, None)
        .await
        .unwrap();
    stack.data.lock().unwrap().fail_appends = 1;
    let mut req = request("s", "third", Some("k3"), None);
    req.options.as_mut().unwrap().hold_on_restart = true;

    assert!(handle_call(&stack.deps, req).await.is_err());

    assert_eq!(turn(&stack).await.turn_id, "t-s");
    assert!(rows(&stack).await.is_empty());
}

// Prevents: the person's correction read before what it corrects, and an
// answer to the old messages alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_next_message_takes_them_along_and_comes_last() {
    let stack = restarted(TurnStatus::Completed).await;

    write(&stack, "forget the second one", "k3").await;

    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2", "e_idem_k3"]);
    assert!(rows(&stack).await.is_empty());
    assert_eq!(turn(&stack).await.status, TurnStatus::Running);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_into_the_turn_that_runs_takes_them_along_too() {
    let stack = restarted(TurnStatus::Running).await;

    let sent = write(&stack, "forget the second one", "k3").await;

    assert_eq!(sent.queued, Some(true));
    assert_eq!(stack.drain("s").await, 3);
    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2", "e_idem_k3"]);
}

// Prevents: an agent, an observer or the retry of a send the person made
// before the restart sending what the person has not released.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_else_releases_them() {
    let stack = restarted(TurnStatus::Completed).await;
    handle_call(&stack.deps, request("s", "agent", None, None))
        .await
        .unwrap();
    let fired = AgentMessage::user_text("[notification] fired");
    let origin = json!({"notification": true, "binding": "b"});
    inject(&stack.deps, "s", fired, Some("e_fire_b_1"), Some(&origin))
        .await
        .unwrap();
    assert_eq!(held(&stack).await.len(), 2);

    let again = write(&stack, "first", "k1").await;

    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(held(&stack).await.len(), 2);
}

// Prevents: a message answered twice, when the last run died between writing
// it to the transcript and taking it out of the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_was_delivered_before_the_restart_is_not_sent_again() {
    let stack = restarted(TurnStatus::Completed).await;
    let row = rows(&stack).await.remove(0);
    let session = stack.deps.session().await;
    session
        .append("s", &row.message, Some(&row.entry_id), None, None)
        .await
        .unwrap();

    assert_eq!(resumed(&stack).await.unwrap(), 1);

    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: Resume right after Stop writing the messages into the chat with
// no answer, because they are older than the stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_after_a_stop_gets_them_an_answer() {
    let stack = restarted(TurnStatus::Running).await;
    assert!(after_a_stop::stop(&stack).await);

    assert_eq!(resumed(&stack).await.unwrap(), 2);

    after_a_stop::step(&stack, after_a_stop::FIRST).await;
    let next = turn(&stack).await;
    assert_eq!(after_a_stop::started(&stack), [next.turn_id.as_str()]);
    assert!(!next.abort);
}

// Prevents: a stop that comes after Resume not being about what it started.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_after_resume_stops_them() {
    let stack = restarted(TurnStatus::Completed).await;
    resumed(&stack).await.unwrap();
    let started = turn(&stack).await.turn_id;

    assert!(after_a_stop::stop(&stack).await);
    after_a_stop::step(&stack, &started).await;

    let ended = turn(&stack).await;
    assert_eq!(ended.turn_id, started);
    assert_eq!(ended.status, TurnStatus::Cancelled);
}

// Prevents: Resume waiting for a long function call, which holds the session
// lock, until the client gives up and says it failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_does_not_wait_for_the_step_that_runs() {
    let stack = restarted(TurnStatus::Running).await;
    let _step = stack.deps.locks.guard("s").await;

    let resumed = tokio::time::timeout(std::time::Duration::from_secs(5), resumed(&stack));

    assert_eq!(resumed.await.expect("does not wait").unwrap(), 2);
}

async fn stop_and_hold(stack: &Stack, on_their_way: &[&str]) -> bool {
    use crate::functions::stop_and_hold::{StopAndHoldRequest, handle};
    let req = StopAndHoldRequest {
        session_id: "s".into(),
        on_their_way: on_their_way.iter().map(|id| id.to_string()).collect(),
    };
    handle(&stack.deps, req).await.unwrap().stopping
}

/// Two messages wait behind a turn that runs.
async fn waiting() -> Stack {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    write(&stack, "first", "k1").await;
    write(&stack, "second", "k2").await;
    stack
}

// Prevents: a Stop writing what waits into the chat, where nothing answers it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_leaves_the_queue_where_it_is() {
    let stack = waiting().await;

    assert!(stop_and_hold(&stack, &[]).await);
    after_a_stop::step(&stack, after_a_stop::FIRST).await;

    assert_eq!(turn(&stack).await.status, TurnStatus::Cancelled);
    assert!(after_a_stop::started(&stack).is_empty());
    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
    // Pressed again, or its answer was lost and it is sent twice.
    assert!(!stop_and_hold(&stack, &[]).await);
    assert_eq!(held(&stack).await.len(), 2);
    assert_eq!(resumed(&stack).await.unwrap(), 2);
}

// Prevents: a stop that is not the console's, as `/stop` in a terminal or a parent's,
// writing what waits into the chat, where the person takes it for sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_stop_leaves_it_there_too() {
    let stack = waiting().await;
    // Its client could not release it: it goes into the chat, as before.
    let other = request("s", "other client", Some("k3"), None);
    handle_call(&stack.deps, other).await.unwrap();

    assert!(after_a_stop::stop(&stack).await);
    // This one had reached the harness, and only gets to the queue now.
    let before = stack.deps.cancels.stopped_at(after_a_stop::FIRST).unwrap() - 1;
    let mut late = request("s", "late", Some("k4"), None);
    late.options.as_mut().unwrap().hold_on_restart = true;
    let (direct, at) = (DeliveryChannel::Direct, Some(before));
    let late = handle_with_delivery_lock(&stack.deps, late, false, direct, None, false, at, None);
    Box::pin(late).await.unwrap();
    after_a_stop::step(&stack, after_a_stop::FIRST).await;

    assert!(after_a_stop::started(&stack).is_empty());
    let all = ["e_idem_k1", "e_idem_k2", "e_idem_k4"];
    assert_eq!(held(&stack).await, all);
    let in_chat = transcript(&stack);
    assert!(in_chat.contains(&"e_idem_k3".to_string()), "{in_chat:?}");
    assert!(
        !all.iter().any(|id| in_chat.contains(&id.to_string())),
        "{in_chat:?}"
    );
}

// Prevents: a turn that fails before it sees the stop, which only its signal tells of,
// writing what waits into the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_fails_after_a_stop_leaves_it_there_too() {
    let stack = waiting().await;
    let running = turn(&stack).await;
    crate::held_queue::hold_at_end(&stack.deps, &running).await;
    assert!(held(&stack).await.is_empty(), "nobody stopped it");

    let asked_at = stack.deps.cancels.tick(None);
    stack.deps.cancels.stop(after_a_stop::FIRST, asked_at, None);
    crate::held_queue::hold_at_end(&stack.deps, &running).await;

    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: what a person wrote after a plain stop waiting with the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_after_a_plain_stop_takes_the_others_along() {
    let stack = waiting().await;
    assert!(after_a_stop::stop(&stack).await);
    write(&stack, "third", "k3").await;

    after_a_stop::step(&stack, after_a_stop::FIRST).await;

    assert!(held(&stack).await.is_empty());
    assert_eq!(after_a_stop::started(&stack).len(), 1);
    assert_eq!(
        transcript(&stack)[1..],
        ["e_idem_k1", "e_idem_k2", "e_idem_k3"]
    );
}

// Prevents: the queue going out after all, because the turn had just ended by
// itself when the Stop came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_the_queue_of_a_turn_that_has_ended() {
    let stack = waiting().await;
    stack.reset("s", TurnStatus::Completed).await;

    assert!(!stop_and_hold(&stack, &[]).await);

    assert_eq!(held(&stack).await.len(), 2);
}

// Prevents: a message sent just before the Stop arriving after it and starting
// a turn, or taking the held ones along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_on_its_way_at_the_stop_is_held_too() {
    for after in [TurnStatus::Running, TurnStatus::Cancelled] {
        let stack = waiting().await;
        stop_and_hold(&stack, &["e_idem_k3"]).await;
        stack.reset("s", after).await;

        let late = write(&stack, "third", "k3").await;

        assert_eq!(late.queued, Some(true), "{after:?}");
        let all = ["e_idem_k1", "e_idem_k2", "e_idem_k3"];
        assert_eq!(held(&stack).await, all, "{after:?}");
        assert_eq!(turn(&stack).await.turn_id, "t-s");
        // One written after the Stop takes them all along, as ever.
        write(&stack, "fourth", "k4").await;
        assert!(held(&stack).await.is_empty(), "{after:?}");
    }
}

// Prevents: a Stop that could not hold the queue answering as if it had.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_says_when_it_could_not_hold_the_queue() {
    use crate::functions::stop_and_hold::{StopAndHoldRequest, handle};
    let stack = waiting().await;
    let stop = || StopAndHoldRequest {
        session_id: "s".into(),
        on_their_way: Vec::new(),
    };
    stack.data.lock().unwrap().down = Some("state::list");
    let failed = handle(&stack.deps, stop()).await.unwrap();
    stack.data.lock().unwrap().down = None;

    assert_eq!((failed.stopping, failed.held), (true, false));
    assert!(turn(&stack).await.abort, "stopped all the same");
    assert!(handle(&stack.deps, stop()).await.unwrap().held);
}

// Prevents: a message stuck for a client that has no Resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_nothing_of_a_client_that_cannot_resume() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    let other = request("s", "other client", Some("k1"), None);
    handle_call(&stack.deps, other).await.unwrap();

    stop_and_hold(&stack, &[]).await;

    assert!(held(&stack).await.is_empty());
}

// Prevents: a message that passed the check just before the Stop named it
// going out, and taking the held ones along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_written_as_the_stop_comes_is_held_with_the_rest() {
    let stack = waiting().await;
    let asked_at = stack.deps.cancels.tick(None);
    hold_session(&stack.deps, "s", asked_at).await.unwrap();
    let expected = stack.deps.expected_held.clone();
    let stop: Meanwhile = Box::new(move |_| {
        expected.note("s", &["e_idem_k3".into()], AgentMessage::now_ms());
    });
    // The first write is the release of the held ones.
    stack.data.lock().unwrap().meanwhile = Some(("state::set", stop));

    write(&stack, "third", "k3").await;

    let all = ["e_idem_k1", "e_idem_k2", "e_idem_k3"];
    assert_eq!(held(&stack).await, all);
}

// Prevents: a Stop in another tab, which cannot name a message this one is
// still sending, letting it go out or into the chat unanswered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_from_elsewhere_holds_what_had_reached_the_harness() {
    let stack = waiting().await;
    let (expected, clock) = (stack.deps.expected_held.clone(), stack.deps.cancels.clone());
    let stop: Meanwhile = Box::new(move |_| expected.note("s", &[], clock.tick(None)));
    stack.data.lock().unwrap().meanwhile = Some(("state::set", stop));

    write(&stack, "third", "k3").await;

    assert!(held(&stack).await.contains(&"e_idem_k3".to_string()));
    // One written after the Stop is not.
    write(&stack, "fourth", "k4").await;
    assert!(held(&stack).await.is_empty());
}

// Prevents: the same, when the stopped turn is over before the message is
// looked at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_of_a_turn_stopped_meanwhile_is_held() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Cancelled).await;
    let stopped_at = stack.deps.cancels.tick(None) + 60_000;
    let mut stopped = turn(&stack).await;
    stopped.stopped_at = Some(stopped_at);
    crate::state::put_turn(&stack.deps.iii, &stopped, 1000)
        .await
        .unwrap();
    stack.deps.expected_held.note("s", &[], stopped_at);

    write(&stack, "late", "k1").await;

    assert_eq!(held(&stack).await, ["e_idem_k1"]);
    assert_eq!(turn(&stack).await.turn_id, "t-s");
}

// Prevents: the first message of an idle chat landing in the queue when its
// own turn is stopped at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_right_after_the_first_message_of_an_idle_chat_queues_nothing() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Completed).await;
    let later = stack.deps.cancels.tick(None) + 60_000;
    stack.deps.expected_held.note("s", &[], later);

    write(&stack, "hello", "k1").await;

    assert!(rows(&stack).await.is_empty());
    assert!(transcript(&stack).contains(&"e_idem_k1".to_string()));
}

// Prevents: held messages in the chat that nobody answers and Resume does not
// find, because the message that took them along could not be written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_cannot_be_written_leaves_the_held_ones_an_answer() {
    // A folder is checked before the held ones are written.
    for folder in [None, Some("/tmp")] {
        let stack = restarted(TurnStatus::Completed).await;
        stack.data.lock().unwrap().fail_append_of = Some("e_idem_k3");
        let mut req = request("s", "third", Some("k3"), None);
        let options = req.options.as_mut().unwrap();
        options.hold_on_restart = true;
        options.metadata = folder.map(|root| json!({ "fs_scope": { "root": root } }));

        assert!(handle_call(&stack.deps, req).await.is_err(), "{folder:?}");

        assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"], "{folder:?}");
        assert!(rows(&stack).await.is_empty(), "{folder:?}");
        let answering = turn(&stack).await;
        assert_ne!(answering.turn_id, "t-s", "{folder:?}");
        assert_eq!(answering.status, TurnStatus::Running, "{folder:?}");
        // Sent again, it joins the turn that answers them.
        stack.data.lock().unwrap().fail_append_of = None;
        write(&stack, "third", "k3").await;
        assert_eq!(turn(&stack).await.turn_id, answering.turn_id, "{folder:?}");
    }
}

// Prevents: the answer to a card, sent as a message, sending what is paused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_to_a_card_leaves_them_held() {
    for after in [TurnStatus::Completed, TurnStatus::Running] {
        let stack = restarted(after).await;
        let card = serde_json::from_value(json!({ "questions": [{
            "header": "Tree", "question": "Which tree should go by the gate?",
            "options": [{ "label": "Pear" }, { "label": "Plum" }],
        }] }));
        crate::ask_store::accept_with(&stack.deps, "s", "t-s", "q1", &card.unwrap(), None)
            .await
            .unwrap();

        write(&stack, "Tree: a quince, please", "k3").await;

        let still = held(&stack).await;
        assert_eq!(still, ["e_idem_k1", "e_idem_k2"], "{after:?}");
        // Any other message takes them along.
        write(&stack, "What about the hedge?", "k4").await;
        assert!(held(&stack).await.is_empty(), "{after:?}");
    }
}

// Prevents: what is paused sending itself because the open card the message may answer
// cannot be read. One of another chat, or one that is closed, says nothing here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_open_card_leaves_them_held() {
    for (session, state, stays) in [
        ("s", "open", true),
        ("s", "answered", false),
        ("other", "open", false),
    ] {
        let stack = restarted(TurnStatus::Completed).await;
        let broken = json!({ "session_id": session, "state": state, "questions": "?" });
        let key = (crate::ask_store::SCOPE.to_string(), "broken".to_string());
        stack.data.lock().unwrap().state.insert(key, broken);

        write(&stack, "What about the hedge?", "k3").await;

        let still = held(&stack).await.len();
        assert_eq!(still, if stays { 2 } else { 0 }, "{session} {state}");
    }
}

// Prevents: a Stop right after Resume (or after a new message) finding the
// queue still held, and the release that follows it writing the messages into
// the chat of a stopped turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_during_a_release_leaves_them_held() {
    for (after, writes) in [
        (TurnStatus::Running, false),
        (TurnStatus::Completed, false),
        (TurnStatus::Completed, true),
    ] {
        let stack = restarted(after).await;
        let clock = stack.deps.cancels.clone();
        let stop: Meanwhile = Box::new(move |_| clock.note_stop("s", clock.tick(None), None));
        stack.data.lock().unwrap().meanwhile = Some(("state::set", stop));

        if writes {
            write(&stack, "third", "k3").await;
        } else {
            resumed(&stack).await.unwrap();
        }

        let still = held(&stack).await;
        assert_eq!(still, ["e_idem_k1", "e_idem_k2"], "{after:?} {writes}");
        let written = transcript(&stack);
        assert!(!written.contains(&"e_idem_k1".to_string()), "{written:?}");
    }
}

async fn go_on(stack: &Stack, turn_id: Option<&str>) -> crate::functions::resume::ResumeResponse {
    let req = json!({ "session_id": "s", "turn_id": turn_id, "model": "picked" });
    let req = serde_json::from_value(req).unwrap();
    crate::functions::resume::resume(&stack.deps, req)
        .await
        .unwrap()
}

// Prevents: a client that asks as soon as it hears of a turn's end being told that the
// turn still runs, with nothing to tell it otherwise later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_heard_of_the_end_is_not_told_that_it_runs() {
    use crate::functions::resume::{How, get};
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Cancelled).await;
    let mut ended = turn(&stack).await;
    ended.owes_completion = true;
    crate::state::put_turn(&stack.deps.iii, &ended, 1000)
        .await
        .unwrap();
    let ending = stack.deps.locks.guard("s").await;

    let request = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
    let asked = get(&stack.deps, request);
    let noted = async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        ended.owes_completion = false;
        crate::state::put_turn(&stack.deps.iii, &ended, 1000)
            .await
            .unwrap();
        drop(ending);
    };
    let (answer, ()) = tokio::join!(asked, noted);

    assert_eq!(answer.unwrap().how, Some(How::Continue));
}

// Prevents: a Resume after a Stop that is refused, starts a turn per click, sends the
// person's message again, or leaves behind what waited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_chat_goes_on_once_and_takes_what_waited_along() {
    let stack = waiting().await;
    assert!(stop_and_hold(&stack, &[]).await);
    after_a_stop::step(&stack, after_a_stop::FIRST).await;
    let stopped = turn(&stack).await;
    let before = transcript(&stack).len();

    let (one, two) = tokio::join!(
        go_on(&stack, Some(&stopped.turn_id)),
        go_on(&stack, Some(&stopped.turn_id))
    );

    let (went_on, other) = if one.already { (two, one) } else { (one, two) };
    assert!(other.already && !went_on.already);
    let now = turn(&stack).await;
    assert_eq!(went_on.turn_id.as_deref(), Some(&*now.turn_id));
    assert_eq!(now.status, TurnStatus::Running);
    assert_eq!(now.options.model, "picked");
    // Only what the agent reads: no client shows this entry.
    let nudge = format!("e_{}_transient_resume_0", now.turn_id);
    assert_eq!(transcript(&stack)[before..], [nudge]);
    assert_eq!(went_on.released, 2);
    assert!(held(&stack).await.is_empty());
    assert_eq!(stack.drain("s").await, 2);
}

// Prevents: a stop that was there before the click ending the turn it starts, and one
// that came after it being ignored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_after_the_click_wins() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Cancelled).await;
    let mut stopped = turn(&stack).await;
    stopped.turn_count = 0;
    crate::state::put_turn(&stack.deps.iii, &stopped, 1000)
        .await
        .unwrap();
    let picked = Default::default();
    let asked_at = stack.deps.cancels.tick(None);
    let stopped_at = stack.deps.cancels.tick(None);
    stack.deps.cancels.note_stop("s", stopped_at, None);

    let late = crate::accounts::go_on(&stack.deps, "s", "t-s", &picked, asked_at).await;
    assert_eq!(late.unwrap(), None);

    // A new click, after that stop. Nothing was said yet, so nothing is added.
    let went_on = go_on(&stack, Some("t-s")).await;
    assert!(went_on.turn_id.is_some());
    assert!(transcript(&stack).is_empty());
}

// Prevents: what is paused sending itself because the store could not say
// whether the message answers a card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_leaves_them_held_while_the_cards_cannot_be_read() {
    for after in [TurnStatus::Completed, TurnStatus::Running] {
        let stack = restarted(after).await;
        stack.data.lock().unwrap().unlisted = Some(crate::ask_store::SCOPE);

        write(&stack, "What about the hedge?", "k3").await;

        let still = held(&stack).await;
        assert_eq!(still, ["e_idem_k1", "e_idem_k2"], "{after:?}");
        // The next one takes them along.
        stack.data.lock().unwrap().unlisted = None;
        write(&stack, "And the gate?", "k4").await;
        assert!(held(&stack).await.is_empty(), "{after:?}");
    }
}

/// Its answer ended at a usage limit: `first` and `second` wait for it.
async fn at_the_limit() -> Stack {
    let stack = waiting().await;
    ends_at_the_limit(&stack).await;
    stack
}

/// The chat waits for it, as the setting says.
async fn ends_at_the_limit(stack: &Stack) {
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.limits.carry_on = true;
    *stack.deps.config.write().await = std::sync::Arc::new(cfg);
    crate::turn_loop::end_turn_as(&stack.deps, "s", true).await;
}

async fn reasons(stack: &Stack) -> Vec<Option<HeldFor>> {
    let held = rows(stack).await.into_iter().filter(|row| row.held);
    held.map(|row| row.held_for).collect()
}

// Prevents: a message typed at a usage limit sending the whole queue into it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_next_message_leaves_what_waits_for_a_limit() {
    let stack = at_the_limit().await;

    write(&stack, "try again now", "k3").await;

    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
    assert_ne!(turn(&stack).await.turn_id, "t-s", "tried at once");
    // Resume is about all of them.
    assert_eq!(resumed(&stack).await.unwrap(), 2);
}

// Prevents: what the person stopped, or a restart cut, going on by itself once
// the limit is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_and_a_restart_replace_the_limit() {
    let stack = at_the_limit().await;
    hold_session(&stack.deps, "s", stack.deps.cancels.tick(None))
        .await
        .unwrap();
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Stop); 2]);
    // The first reason stays otherwise.
    hold_at_boot(&stack.deps).await.unwrap();
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Stop); 2]);

    let stack = at_the_limit().await;
    hold_at_boot(&stack.deps).await.unwrap();
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Restart); 2]);
    // As ever: the next message takes those along.
    write(&stack, "third", "k3").await;
    assert!(held(&stack).await.is_empty());
}

// Prevents: what waited for a limit starting by itself, or going into the chat, after
// the person ended the wait with a fresh session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waited_for_a_limit_stays_held_when_the_wait_ends() {
    let stack = at_the_limit().await;
    let mut other = rows(&stack).await.remove(0);
    // Of a client that shows no held messages.
    (other.id, other.entry_id) = ("other".into(), "e_other".into());
    other.hold_on_restart = false;
    crate::state::enqueue_message(&stack.deps.iii, &other, 1000)
        .await
        .unwrap();
    // The caller has the session's lock.
    let _guard = stack.deps.locks.guard("s").await;

    let kept = crate::held_queue::keep_after_limit(&stack.deps, "s");
    let kept = tokio::time::timeout(std::time::Duration::from_secs(5), kept).await;

    kept.expect("waits for no lock").unwrap();
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Stop); 3]);
    assert_eq!(held(&stack).await.len(), 3);
}

// Prevents: iii's own loop writing the queue into the chat at a limit, starting
// it into the same one, or leaving it there once an answer gets through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_a_limit_the_queue_waits_until_an_answer_gets_through() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    write(&stack, "first", "k1").await;

    ends_at_the_limit(&stack).await;

    let failed = turn(&stack).await;
    assert_eq!(
        (failed.turn_id.as_str(), failed.continues),
        ("t-s", false),
        "nothing follows it into the limit"
    );
    // What another agent sends waits along.
    let from_agent = request("s", "agent", None, None);
    let sent = handle_call(&stack.deps, from_agent).await.unwrap();
    assert_eq!((sent.turn_id.as_str(), sent.queued), ("t-s", Some(true)));
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Limit); 2]);

    // What the person writes is tried at once.
    write(&stack, "try again now", "k2").await;
    let tried = turn(&stack).await.turn_id;
    assert_ne!(tried, "t-s");
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Limit); 2]);

    crate::turn_loop::end_turn_as(&stack.deps, "s", false).await;

    assert!(rows(&stack).await.is_empty());
    let texts = transcript(&stack);
    let at = |id: &str| texts.iter().position(|entry| entry == id);
    assert!(at("e_idem_k2") < at("e_idem_k1"), "{texts:?}");
    let next = turn(&stack).await;
    assert_ne!(next.turn_id, tried, "a turn reads them");
    assert_eq!(next.status, TurnStatus::Running);
}

// Prevents: what the person set to be asked first being lost with a message that waits
// for the limit, which runs with the options of the turn before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_that_asks_holds_though_its_message_waits() {
    let stack = at_the_limit().await;
    let policy = json!({ "allow": ["*"], "ask": ["shell::exec"] });
    let mut asks = request("s", "agent", None, None);
    asks.options = serde_json::from_value(json!({ "functions": policy })).unwrap();

    let sent = handle_call(&stack.deps, asks).await.unwrap();

    assert_eq!(sent.queued, Some(true));
    let functions = turn(&stack).await.options.functions.unwrap();
    assert_eq!(functions.ask, Some(vec!["shell::exec".to_string()]));
}

// Prevents: a Resume that writes the queue into the chat before the provider has
// answered, where a refused try leaves it unanswered and nobody can edit it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_at_a_limit_leaves_the_queue_until_an_answer_gets_through() {
    let stack = at_the_limit().await;

    for at_limit in [true, false] {
        let went_on = go_on(&stack, None).await;
        assert_eq!((went_on.released, went_on.already), (0, false));
        assert_eq!(went_on.turn_id, Some(turn(&stack).await.turn_id));
        // What the new turn reads before it asks the provider.
        assert_eq!(stack.drain("s").await, 0);
        assert_eq!(reasons(&stack).await, [Some(HeldFor::Limit); 2]);

        crate::turn_loop::end_turn_as(&stack.deps, "s", at_limit).await;

        let left = if at_limit { 2 } else { 0 };
        assert_eq!(rows(&stack).await.len(), left);
    }
    let written = transcript(&stack);
    for entry in ["e_idem_k1", "e_idem_k2"] {
        assert!(written.contains(&entry.to_string()), "{written:?}");
    }
}

fn wait_key() -> (String, String) {
    (crate::limit_wait::SCOPE.into(), "s".into())
}

/// Another agent writes, and `happens` while its message goes into the queue.
async fn agent_writes_while(
    stack: &Stack,
    happens: impl FnOnce(&mut Data) + Send + 'static,
) -> SendResponse {
    let happens: Meanwhile = Box::new(happens);
    stack.data.lock().unwrap().meanwhile = Some(("state::set", happens));
    let sent = handle_call(&stack.deps, request("s", "agent", None, None)).await;
    assert!(stack.data.lock().unwrap().meanwhile.is_none());
    sent.unwrap()
}

// Prevents: a message that comes as the answer ends at the limit starting a turn
// into it, without the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_meets_the_end_at_the_limit_waits_along() {
    let (stack, ended) = just_before_the_limit().await;

    let sent = agent_writes_while(&stack, |data| data.state.extend(ended)).await;

    assert_eq!((sent.turn_id.as_str(), sent.queued), ("t-s", Some(true)));
    assert_eq!(turn(&stack).await.turn_id, "t-s", "nothing started");
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Limit)]);
}

// Prevents: one the person wrote for after the turn sent into the limit that turn ended at,
// ahead of those that wait for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_for_after_the_turn_that_meets_its_limit_waits_along() {
    let (stack, ended) = just_before_the_limit().await;
    let happens: Meanwhile = Box::new(|data| data.state.extend(ended));
    stack.data.lock().unwrap().meanwhile = Some(("state::set", happens));
    let mut req = request("s", "later", Some("k9"), None);
    req.options.as_mut().unwrap().hold_on_restart = true;
    req.options.as_mut().unwrap().after_turn = true;

    let sent = handle_call(&stack.deps, req).await.unwrap();

    assert_eq!((sent.turn_id.as_str(), sent.queued), ("t-s", Some(true)));
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Limit)]);
    // What it left to the background has the lock before this.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    drop(stack.deps.locks.guard("s").await);
    assert_eq!(turn(&stack).await.turn_id, "t-s", "nothing started");
}

/// A turn that runs, and what the store says once it has ended at its limit.
async fn just_before_the_limit() -> (Stack, [((String, String), Value); 2]) {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    ends_at_the_limit(&stack).await;
    let turn_key = (crate::state::TURN_SCOPE.to_string(), "s".to_string());
    let ended = {
        let mut data = stack.data.lock().unwrap();
        let turn = data.state[&turn_key].clone();
        let wait = data.state.remove(&wait_key()).unwrap();
        [(turn_key, turn), (wait_key(), wait)]
    };
    // The same turn, just before that.
    stack.reset("s", TurnStatus::Running).await;
    (stack, ended)
}

// Prevents: "Don't wait" pressed as an agent's message comes in, and the whole
// queue sent off with that message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_meets_the_end_of_the_wait_takes_nothing_along() {
    let stack = at_the_limit().await;

    // The press has written its record, and not reached the queue yet.
    agent_writes_while(&stack, |data| {
        data.state.get_mut(&wait_key()).unwrap()["state"] = json!("off");
    })
    .await;

    assert_eq!(held(&stack).await, ["e_idem_k1", "e_idem_k2"]);
    assert_ne!(turn(&stack).await.turn_id, "t-s", "it goes as any other");
}

// Prevents: a folder boundary or a cap a send asks for lost without a word,
// because the waiting chat reads it with the options it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_waiting_chat_could_not_keep_to_is_refused() {
    let stack = at_the_limit().await;
    for scope in [
        json!({ "root": "/work", "boundary": "workspace" }),
        json!({ "root": "/elsewhere" }),
    ] {
        let mut confined = request("s", "agent", None, None);
        confined.options.as_mut().unwrap().metadata = Some(json!({ "fs_scope": scope }));

        let refused = handle_call(&stack.deps, confined).await.unwrap_err();

        assert!(refused.to_string().contains("usage limit"), "{refused}");
        assert_eq!(rows(&stack).await.len(), 2);
    }
}

// Prevents: a parent that waits for a task its sub-agent never began, because the
// child came to its limit just as the task was sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_that_meets_the_limit_is_refused() {
    let stack = at_the_limit().await;
    let cfg = stack.deps.cfg().await;
    let task = AgentMessage::user_text("next task");
    let lineage = TurnLineage {
        display_parent_session_id: Some("above".into()),
        ..Default::default()
    };
    let options = turn(&stack).await.options;
    let sent = deliver(
        &stack.deps,
        &cfg,
        "s",
        options,
        Delivery {
            channel: DeliveryChannel::InvokedAgent,
            continuation_entry_id: None,
            message: &task,
            entry_id: None,
            origin: None,
            sender: None,
            lineage: &lineage,
            caller_holds_session_lock: false,
            skills_explicit: false,
            written_at: None,
            keyed: false,
            inherits_prompt: false,
            budget_ledger: None,
            voice: None,
            spoken: false,
            hold_on_restart: false,
            after_turn: false,
            model_follows: false,
        },
    )
    .await;

    let code = sent.err().and_then(|refused| refused.rejected_code());
    assert_eq!(code.as_deref(), Some("child_waits_for_limit"));
    assert_eq!(rows(&stack).await.len(), 2);
}

// Prevents: messages nobody but Resume can get at, because the end of a wait did
// not reach the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_left_held_for_no_limit_goes_with_the_persons_next_message() {
    let stack = at_the_limit().await;
    stack.data.lock().unwrap().state.remove(&wait_key());

    write(&stack, "third", "k3").await;

    assert!(held(&stack).await.is_empty());
}

/// `first` and `second` wait in a chat whose turn ended as `after`, and the harness starts
/// again with the setting `on` or not.
async fn restarted_with(on: bool, after: TurnStatus) -> Stack {
    let stack = Stack::new().await;
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.queue.go_on_after_restart = on;
    *stack.deps.config.write().await = std::sync::Arc::new(cfg);
    stack.reset("s", TurnStatus::Running).await;
    write(&stack, "first", "k1").await;
    write(&stack, "second", "k2").await;
    stack.reset("s", after).await;
    hold_at_boot(&stack.deps).await.unwrap();
    stack
}

fn router_is_there(stack: &Stack, provider: &Option<String>) {
    let there = json!([{ "id": provider, "available": true }]);
    stack.data.lock().unwrap().providers = there;
}

// Prevents: a queue that stands still after an update though the setting says it goes on,
// or that goes on though it does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_setting_says_whether_the_queue_goes_on_after_a_restart() {
    let stack = restarted_with(true, TurnStatus::Completed).await;
    let ended = turn(&stack).await.turn_id;
    let provider = turn(&stack).await.options.provider;
    // Nor before its model can answer.
    for away in [Value::Null, json!([{ "id": provider, "available": false }])] {
        stack.data.lock().unwrap().providers = away;
        after_restart::pass(&stack.deps).await;
        assert_eq!(reasons(&stack).await, [Some(HeldFor::GoesOn); 2]);
    }
    router_is_there(&stack, &provider);
    after_restart::pass(&stack.deps).await;
    assert_ne!(turn(&stack).await.turn_id, ended, "a turn reads them");
    assert_eq!(transcript(&stack), ["e_idem_k1", "e_idem_k2"]);

    let stack = restarted_with(false, TurnStatus::Completed).await;
    after_restart::pass(&stack.deps).await;
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Restart); 2]);
    assert_eq!(turn(&stack).await.turn_id, ended);
}

// Prevents: a message that is gone from the queue when somebody goes back to a harness that
// does not know that it goes on by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_harness_reads_that_it_waits_since_a_restart() {
    let stack = restarted_with(true, TurnStatus::Completed).await;
    let row = rows(&stack).await.remove(0);
    assert_eq!(row.held_for, Some(HeldFor::GoesOn));

    let mut stored = serde_json::to_value(&row).unwrap();

    assert_eq!(stored["held_for"], "restart");
    assert_eq!(stored["goes_on"], true);
    // It writes back what it knows.
    stored.as_object_mut().unwrap().remove("goes_on");
    let back: QueuedMessage = serde_json::from_value(stored).unwrap();
    assert_eq!(back.held_for, Some(HeldFor::Restart));
    let free = QueuedMessage {
        held_for: None,
        ..row
    };
    let stored = serde_json::to_value(&free).unwrap();
    assert!(stored.get("held_for").is_none() && stored.get("goes_on").is_none());
    assert_eq!(
        serde_json::from_value::<QueuedMessage>(stored).unwrap(),
        free
    );
}

// Prevents: a chat that had failed before the restart starting because of it, and one that
// runs on losing its queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_starts_nothing_that_stood_still_before_it() {
    let stack = restarted_with(true, TurnStatus::Failed).await;
    router_is_there(&stack, &turn(&stack).await.options.provider);
    after_restart::pass(&stack.deps).await;
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Restart); 2]);

    let stack = restarted_with(true, TurnStatus::Running).await;
    assert!(held(&stack).await.is_empty());
    assert_eq!(stack.drain("s").await, 2);
}

// Prevents: a message going out from under the person's hands, or half changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_open_to_edit_does_not_go_on() {
    use crate::functions::hold_queued::{HoldQueuedRequest, handle};
    let edit = |entry_id: &str| HoldQueuedRequest {
        session_id: "s".into(),
        entry_id: entry_id.into(),
        held: true,
        editor: None,
    };
    let stack = restarted_with(true, TurnStatus::Completed).await;
    handle(&stack.deps, edit("e_idem_k1")).await.unwrap();
    assert_eq!(
        reasons(&stack).await,
        [Some(HeldFor::Edit), Some(HeldFor::GoesOn)]
    );

    hold_at_boot(&stack.deps).await.unwrap();
    router_is_there(&stack, &turn(&stack).await.options.provider);
    after_restart::pass(&stack.deps).await;

    assert_eq!(held(&stack).await, ["e_idem_k1"]);
    assert_eq!(reasons(&stack).await, [Some(HeldFor::Restart)]);
}
