//! "Send now" ([`crate::functions::send_queued`]) and messages that wait for the end of
//! the turn, in a session another harness runs.
use super::*;
use crate::functions::send_queued::{self, SendQueuedRequest, Sent};
use crate::held_queue::{HeldFor, ResumeQueuedRequest, resume};

async fn later(stack: &Stack, text: &str, key: &str) -> SendResponse {
    let req = request(
        json!({ "session_id": "s1", "message": text, "idempotency_key": key,
        "options": { "hold_on_restart": true, "after_turn": true } }),
    );
    crate::functions::send::handle_call(&stack.deps, req)
        .await
        .unwrap()
}

async fn send_now(stack: &Stack, key: &str) -> Sent {
    let req = SendQueuedRequest {
        session_id: "s1".into(),
        entry_id: format!("e_idem_{key}"),
    };
    send_queued::handle(&stack.deps, req).await.unwrap().sent
}

async fn keys(stack: &Stack) -> Vec<String> {
    let key = |row: QueuedMessage| row.entry_id.replace("e_idem_", "");
    queued(stack).await.into_iter().map(key).collect()
}

fn written(stack: &Stack) -> Vec<String> {
    let id = |entry: &Value| entry["entry_id"].as_str().unwrap().replace("e_idem_", "");
    stack.appended("s1").iter().map(id).collect()
}

/// A running turn, with two messages waiting for its end.
async fn running() -> Stack {
    let stack = steering_harness().await;
    send_text(&stack, "read the files", "k0").await;
    for key in ["k1", "k2"] {
        assert_eq!(later(&stack, key, key).await.queued, Some(true));
    }
    assert!(stack.calls(STEER).is_empty());
    stack
}

// Prevents: one waiting message making every later one wait too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_joins_passes_those_that_wait() {
    let stack = running().await;

    assert_eq!(send_text(&stack, "now", "k3").await.merged, Some(true));

    assert_eq!(written(&stack), ["k0", "k3"]);
    assert_eq!(keys(&stack).await, ["k1", "k2"]);
}

// Prevents: "Send now" that only changes the order, or sends a message twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_now_steers_exactly_that_one() {
    let stack = running().await;

    assert_eq!(send_now(&stack, "k2").await, Sent::Joined);
    assert_eq!(send_now(&stack, "k2").await, Sent::Gone);

    assert_eq!(stack.calls(STEER).len(), 1);
    assert_eq!(stack.calls(STEER)[0]["user_entry_id"], "e_idem_k2");
    assert_eq!(written(&stack), ["k0", "k2"]);
    assert_eq!(keys(&stack).await, ["k1"]);
}

// Prevents: a refused message that is lost, or written into the chat unread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refused_it_goes_first_after_the_turn() {
    let stack = running().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });

    assert_eq!(send_now(&stack, "k2").await, Sent::Next);

    assert_eq!(written(&stack), ["k0"]);
    assert_eq!(keys(&stack).await, ["k2", "k1"]);
    assert!(queued(&stack).await.iter().all(|row| !row.held));
}

// Prevents: somebody else's message that counts as the person's once they sent it at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_own_message_keeps_their_stamp() {
    let stack = running().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    let theirs = QueuedMessage {
        written_at: None,
        ..queued(&stack).await.remove(1)
    };
    crate::state::enqueue_message(&stack.deps.iii, &theirs, 1000)
        .await
        .unwrap();

    for key in ["k1", "k2"] {
        assert_eq!(send_now(&stack, key).await, Sent::Next, "{key}");
    }

    let rows = queued(&stack).await;
    let stamp = |key: &str| {
        let row = rows.iter().find(|row| row.entry_id == key).unwrap();
        row.written_at
    };
    assert!(stamp("e_idem_k1").is_some());
    assert_eq!(stamp("e_idem_k2"), None);
}

// Prevents: a command typed into the running turn as if it were words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_goes_first_after_the_turn() {
    let stack = running().await;
    later(&stack, "/review", "k3").await;

    assert_eq!(send_now(&stack, "k3").await, Sent::Next);

    assert!(stack.calls(STEER).is_empty());
    assert_eq!(keys(&stack).await, ["k3", "k1", "k2"]);
}

// Prevents: a message the agent may have, sent once more by itself: by the end of the
// turn, or with the person's next message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_an_answer_only_resume_sends_it_again() {
    for answer in ["hang", "error"] {
        let stack = running().await;
        stack.data.lock().unwrap().steer = json!(answer);

        assert_eq!(send_now(&stack, "k1").await, Sent::Unconfirmed, "{answer}");
        stack.data.lock().unwrap().steer = Value::Null;
        send_text(&stack, "go on", "k3").await;

        let rows = queued(&stack).await;
        let row = rows.iter().find(|row| row.entry_id == "e_idem_k1").unwrap();
        assert!(row.held, "{answer}");
        assert_eq!(row.held_for, Some(HeldFor::Unconfirmed));
        assert_eq!(written(&stack), ["k0", "k3"]);

        let session_id = "s1".into();
        resume(&stack.deps, ResumeQueuedRequest { session_id })
            .await
            .unwrap();
        assert!(queued(&stack).await.iter().all(|row| !row.held));
    }
}

// Prevents: a Stop while the agent has not answered yet that turns the message into one the
// next words of the person send again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_meanwhile_leaves_it_unconfirmed() {
    let stack = running().await;
    stack.data.lock().unwrap().steer = json!("hang");
    let stop = async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let req = json!({ "session_id": "s1" });
        let req = serde_json::from_value(req).unwrap();
        crate::functions::stop_and_hold::handle(&stack.deps, req).await
    };

    let (sent, stopped) = tokio::join!(send_now(&stack, "k1"), stop);
    assert_eq!(sent, Sent::Unconfirmed);
    stopped.unwrap();

    let rows = queued(&stack).await;
    let row = rows.iter().find(|row| row.entry_id == "e_idem_k1").unwrap();
    assert!(row.held);
    assert_eq!(row.held_for, Some(HeldFor::Unconfirmed));
}

// Prevents: a message the agent has, sent again by Resume because only its row was left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_leaves_out_what_the_agent_already_has() {
    let stack = running().await;
    let mut left = queued(&stack).await.remove(0);
    assert_eq!(send_now(&stack, "k1").await, Sent::Joined);
    // As a crash between the two writes leaves it.
    left.held = true;
    left.held_for = Some(HeldFor::Unconfirmed);
    crate::state::enqueue_message(&stack.deps.iii, &left, 1000)
        .await
        .unwrap();

    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();

    assert_eq!(keys(&stack).await, ["k2"]);
}

// Prevents: a message that Resume sent again, taken for one the agent already has because it
// was unconfirmed once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sent_again_it_is_any_other_message() {
    let stack = running().await;
    stack.data.lock().unwrap().steer = json!("error");
    assert_eq!(send_now(&stack, "k1").await, Sent::Unconfirmed);

    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();

    let rows = queued(&stack).await;
    let row = rows.iter().find(|row| row.entry_id == "e_idem_k1").unwrap();
    assert!(!row.held);
    assert_eq!(row.held_for, None);
}

// Prevents: words said aloud typed into the turn as if they were written, or kept for later:
// a "yes, go ahead" is about its moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_said_aloud_are_never_handed_over_as_typed_ones() {
    let stack = running().await;
    stack.data.lock().unwrap().steer = json!({ "accepted": false });
    let aloud = request(
        json!({ "session_id": "s1", "message": "Yes, go ahead", "idempotency_key": "said",
        "options": { "voice": { "returnable": true } } }),
    );
    crate::functions::send::handle_call(&stack.deps, aloud)
        .await
        .unwrap();
    stack.data.lock().unwrap().steer = Value::Null;
    let before = stack.calls(STEER).len();

    assert_eq!(send_now(&stack, "said").await, Sent::Next);

    assert_eq!(stack.calls(STEER).len(), before);
    let rows = queued(&stack).await;
    let said = rows
        .iter()
        .find(|row| row.entry_id == "e_idem_said")
        .unwrap();
    assert!(said.voice.is_some());
    assert!(!said.after_turn && !said.held);
}

// Prevents: a chat that was made read-only taking a message all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_read_only_chat_sends_none_of_what_waits() {
    let stack = running().await;
    later(&stack, "third", "k3").await;
    let before = keys(&stack).await;
    stack.data.lock().unwrap().metadata = json!({ "read_only": true });

    let req = SendQueuedRequest {
        session_id: "s1".into(),
        entry_id: "e_idem_k3".into(),
    };
    let refused = send_queued::handle(&stack.deps, req).await;

    assert!(refused.unwrap_err().to_string().contains("read-only"));
    assert_eq!(keys(&stack).await, before);
}

// Prevents: a message in the agent's hands twice, because "Send now" was pressed in two tabs
// and its worker did not answer the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_press_meanwhile_sends_nothing_again() {
    let stack = running().await;
    stack.data.lock().unwrap().steer = json!("error");

    let sent = tokio::join!(send_now(&stack, "k1"), send_now(&stack, "k1"));

    assert_eq!(sent, (Sent::Unconfirmed, Sent::Unconfirmed));
    assert_eq!(stack.calls(STEER).len(), 1);
    // Who sees what became of it can send it again.
    stack.data.lock().unwrap().steer = Value::Null;
    assert_eq!(send_now(&stack, "k1").await, Sent::Joined);
}

// Prevents: a message handed over although the person had pressed Stop by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_waits_behind_it_comes_first() {
    let stack = running().await;
    let turn = stack.deps.locks.guard("s1").await;
    let wait = |ms| tokio::time::sleep(std::time::Duration::from_millis(ms));
    let stop = async {
        wait(50).await;
        crate::functions::stop::handle(&stack.deps, stop_req(None)).await
    };
    let goes_on = async {
        wait(100).await;
        drop(turn);
    };

    let (sent, stopped, ()) = tokio::join!(send_now(&stack, "k1"), stop, goes_on);

    assert!(stopped.unwrap().stopping);
    assert_eq!(sent, Sent::Held);
    assert!(stack.calls(STEER).is_empty());
    assert!(queued(&stack).await.iter().all(|row| row.held));
}
