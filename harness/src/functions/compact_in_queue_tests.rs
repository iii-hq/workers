//! `/compact` in the queue of iii's own loop ([`crate::compact_command`]). Nothing on this
//! stack writes summaries, so a compaction that is not kept waiting ends at once with a
//! notice.
use super::*;
use crate::functions::send_queued::{self, SendQueuedRequest, Sent};
use crate::stands_alone::Alone;

const SUMMARY: &str = "context::compact";

/// The transcript as [`transcript`], a compaction's own rows without its id.
fn said(stack: &Stack) -> Vec<String> {
    let rows = transcript(stack).into_iter();
    rows.map(|id| match id.strip_prefix("e_cmp_") {
        Some(rest) => rest.split_once('_').unwrap().1.to_string(),
        None => id,
    })
    .collect()
}

fn asked_for_a_summary(stack: &Stack) -> bool {
    let data = stack.data.lock().unwrap();
    data.calls.iter().any(|(id, _)| id == SUMMARY)
}

/// Waits for what goes on in the background.
async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

/// The turn ends, and the summary the `/compact` behind it asks for never comes.
async fn compacts_for_long(stack: &Stack) {
    stack.data.lock().unwrap().unanswered = Some(SUMMARY);
    end_turn(&stack.deps, "s").await;
    until("asks for a summary", async || asked_for_a_summary(stack)).await;
}

// Prevents: a conversation compacted under the running turn's feet, and a message written
// to be read after it read before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_waits_its_turn_and_the_queue_goes_on_after_it() {
    let stack = waiting(&[("/compact keep the ids", "compact"), ("after", "b")]).await;
    assert_eq!(queue(&stack).await, ["compact", "b"]);
    assert_eq!(said(&stack), ["old"]);

    end_turn(&stack.deps, "s").await;
    until("the next turn starts", async || {
        !after_a_stop::started(&stack).is_empty()
    })
    .await;

    assert_eq!(said(&stack), ["old", "compact", "started", "outcome", "b"]);
    assert!(queue(&stack).await.is_empty());
    let next = turn(&stack).await;
    assert_eq!(next.status, TurnStatus::Running);
    assert_ne!(next.turn_id, after_a_stop::FIRST);
}

// Prevents: a chat that says it goes on for good after a `/compact` with nothing behind it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn alone_it_starts_no_turn() {
    let stack = waiting(&[("/compact", "compact")]).await;

    end_turn(&stack.deps, "s").await;
    until("the chat is done", async || !turn(&stack).await.continues).await;

    assert_eq!(said(&stack), ["old", "compact", "started", "outcome"]);
    assert!(after_a_stop::started(&stack).is_empty());
    let ended = turn(&stack).await;
    assert_eq!(ended.status, TurnStatus::Completed);
    assert!(!ended.queue_next && !ended.owes_completion);
}

// Prevents: a Stop that does nothing while the conversation is compacted, or after which
// the queue goes on by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_it_and_holds_what_waits_behind_it() {
    let stack = waiting(&[("/compact", "compact"), ("after", "b")]).await;
    compacts_for_long(&stack).await;

    assert_eq!(write(&stack, "later", "c").await.queued, Some(true));
    assert_eq!(queue(&stack).await, ["b", "c"]);
    assert!(after_a_stop::started(&stack).is_empty());

    assert!(after_a_stop::stop(&stack).await);
    until("it ends", async || {
        said(&stack).last().is_some_and(|row| row == "outcome")
    })
    .await;
    until("nothing compacts", async || {
        !stack.deps.compactions.is_running("s")
    })
    .await;

    assert_eq!(queue(&stack).await, ["[b]", "[c]"]);
    assert!(!turn(&stack).await.continues);
    assert!(after_a_stop::started(&stack).is_empty());

    stack.data.lock().unwrap().unanswered = None;
    resumed(&stack).await;
    until("the next turn starts", async || {
        !after_a_stop::started(&stack).is_empty()
    })
    .await;
    assert!(queue(&stack).await.is_empty());
}

// Prevents: a stopped chat that compacts itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_before_it_holds_it_too() {
    let stack = waiting(&[("/compact", "compact"), ("after", "b")]).await;

    assert!(after_a_stop::stop(&stack).await);
    after_a_stop::step(&stack, after_a_stop::FIRST).await;

    assert_eq!(queue(&stack).await, ["[compact]", "[b]"]);
    assert!(!asked_for_a_summary(&stack));

    resumed(&stack).await;
    until("the next turn starts", async || {
        !after_a_stop::started(&stack).is_empty()
    })
    .await;
    let said = said(&stack);
    assert_eq!(
        said[said.len() - 4..],
        ["compact", "started", "outcome", "b"]
    );
}

// Prevents: a long turn that nobody can compact until it is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_now_compacts_beside_the_turn() {
    let stack = waiting(&[("before", "a"), ("/compact", "compact")]).await;
    let req = SendQueuedRequest {
        session_id: "s".into(),
        entry_id: "e_idem_compact".into(),
    };
    let sent = Box::pin(send_queued::handle(&stack.deps, req)).await;
    assert_eq!(sent.unwrap().sent, Sent::Started);

    until("it ends", async || {
        said(&stack).last().is_some_and(|row| row == "outcome")
    })
    .await;
    assert_eq!(queue(&stack).await, ["a"]);
    let running = turn(&stack).await;
    assert_eq!(running.turn_id, after_a_stop::FIRST);
    assert_eq!(running.status, TurnStatus::Running);
}

// Prevents: a `/compact` in an idle chat that waits for nobody, and one no Stop ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_an_idle_chat_it_runs_at_once_and_a_stop_ends_it() {
    let stack = waiting(&[]).await;
    end_turn(&stack.deps, "s").await;
    stack.data.lock().unwrap().unanswered = Some(SUMMARY);

    let sent = write(&stack, "/compact", "compact").await;
    assert!(sent.queued.is_none() && sent.compaction.is_some());
    until("asks for a summary", async || asked_for_a_summary(&stack)).await;

    assert!(after_a_stop::stop(&stack).await);
    until("it ends", async || {
        said(&stack).last().is_some_and(|row| row == "outcome")
    })
    .await;
    let data = stack.data.lock().unwrap();
    let outcome = &data.messages["s"].last().unwrap()["custom"]["data"];
    assert_eq!(outcome["reason"], "compaction_cancelled");
}

// Prevents: a `/compact` typed into a queued message read by the model as words, and one
// edited back into words still compacting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_makes_one_of_a_message_and_back() {
    let stack = waiting(&[("first", "a"), ("second", "b")]).await;
    let edit = async |message: &str| {
        let req = json!({ "session_id": "s", "entry_id": "e_idem_a", "message": message });
        let req = serde_json::from_value(req).unwrap();
        assert!(edit_queued(&stack.deps, req).await.unwrap().updated);
        rows(&stack).await[0].alone
    };

    assert_eq!(edit("/compact keep the ids").await, Some(Alone::COMPACT));
    assert_eq!(edit("not that").await, None);
    assert_eq!(queue(&stack).await, ["a", "b"]);
}
