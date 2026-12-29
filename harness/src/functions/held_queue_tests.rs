//! Messages held over a restart ([`crate::held_queue`]) in iii's own loop. A
//! restart is `hold_at_boot` on the stored queue: that is all a new process
//! has of it.
use super::*;
use crate::held_queue::{ResumeQueuedRequest, hold_at_boot, release, resume};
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

    let released = release(&stack.deps, "s", at).await.unwrap();

    let ids: Vec<_> = released.iter().map(|row| &*row.entry_id).collect();
    assert_eq!(ids, ["e_idem_k1", "e_idem_k2"]);
    assert_eq!(json!(released[0].message)["content"][0]["text"], "edited");
    assert!(held(&stack).await.is_empty());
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
