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

/// Waits until the chat is through with its queue.
async fn over(stack: &Stack) {
    until("the chat is done", async || {
        let turn = turn(stack).await;
        !turn.continues && !turn.owes_completion
    })
    .await;
}

async fn starts_a_turn(stack: &Stack) {
    until("the next turn starts", async || {
        !after_a_stop::started(stack).is_empty()
    })
    .await;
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
    starts_a_turn(&stack).await;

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
    over(&stack).await;

    assert_eq!(said(&stack), ["old", "compact", "started", "outcome"]);
    assert!(after_a_stop::started(&stack).is_empty());
    let ended = turn(&stack).await;
    assert_eq!(ended.status, TurnStatus::Completed);
    assert!(!ended.queue_next && ended.compacting.is_none());
}

// Prevents: a `/compact` that never runs and says nothing, because the answer to its removal
// from the queue was lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_runs_also_when_nobody_says_that_it_left_the_queue() {
    let stack = waiting(&[("/compact", "compact")]).await;
    let lost: Meanwhile = Box::new(|data| {
        let (_, row) = data.calls.last().unwrap();
        let key = row["key"].as_str().unwrap().to_string();
        let scope = crate::state::QUEUE_SCOPE.to_string();
        data.state.remove(&(scope, key)).unwrap();
        data.down = Some("state::delete");
    });
    stack.data.lock().unwrap().meanwhile = Some(("state::delete", lost));

    end_turn(&stack.deps, "s").await;
    over(&stack).await;

    assert_eq!(said(&stack), ["old", "compact", "started", "outcome"]);
}

// Prevents: a chat that goes on, or ends, before it says that its `/compact` came to nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_holds_the_queue_until_its_end_is_in_the_chat() {
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<bool>>>;
    fn look(compactions: crate::compaction::Compactions, seen: Seen) -> Meanwhile {
        Box::new(move |data| {
            let (_, row) = data.calls.last().unwrap();
            if row["entry_id"].as_str().unwrap().ends_with("_outcome") {
                seen.lock().unwrap().push(compactions.holds_the_queue("s"));
            }
            data.meanwhile = Some(("session::append", look(compactions, seen)));
        })
    }
    let stack = waiting(&[("/compact", "compact")]).await;
    let seen = Seen::default();
    let look = look(stack.deps.compactions.clone(), seen.clone());
    stack.data.lock().unwrap().meanwhile = Some(("session::append", look));

    end_turn(&stack.deps, "s").await;
    over(&stack).await;

    assert_eq!(*seen.lock().unwrap(), [true]);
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
    over(&stack).await;

    assert_eq!(said(&stack).last().unwrap(), "outcome");
    assert_eq!(queue(&stack).await, ["[b]", "[c]"]);
    // It had its answer: nothing is left to go on with.
    assert_eq!(turn(&stack).await.status, TurnStatus::Completed);
    assert!(after_a_stop::started(&stack).is_empty());

    stack.data.lock().unwrap().unanswered = None;
    resumed(&stack).await;
    starts_a_turn(&stack).await;
    assert!(queue(&stack).await.is_empty());
}

// Prevents: a message in an idle chat that nothing starts and nobody can resume, because it
// came between a Stop and the end of the compaction it was about.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_person_writes_after_that_stop_goes_on() {
    let stack = waiting(&[("/compact", "compact"), ("after", "b")]).await;
    compacts_for_long(&stack).await;
    let asked_at = stack.deps.cancels.tick(None);
    assert_eq!(write(&stack, "never mind", "c").await.queued, Some(true));

    let req = crate::functions::stop::StopRequest {
        session_id: "s".into(),
        ..Default::default()
    };
    let stop = crate::functions::stop::stop_one_at(&stack.deps, req, asked_at, None);
    assert!(Box::pin(stop).await.unwrap().stopping);
    starts_a_turn(&stack).await;

    assert_eq!(said(&stack).last().unwrap(), "c");
    assert_eq!(queue(&stack).await, ["[b]"]);
    assert!(!turn(&stack).await.abort);
}

// Prevents: Resume that starts nothing, because the harness died during the automatic
// compaction of a turn that was stopped after that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mark_left_by_an_automatic_one_holds_nothing_up() {
    let stack = waiting(&[("/clear", "clear"), ("after", "b")]).await;
    let mut running = turn(&stack).await;
    running.compacting = Some("cmp_auto".into());
    crate::state::put_turn(&stack.deps.iii, &running, 1000)
        .await
        .unwrap();
    assert!(after_a_stop::stop(&stack).await);
    step(&stack, after_a_stop::FIRST).await;
    assert_eq!(queue(&stack).await, ["[clear]", "[b]"]);
    assert!(turn(&stack).await.compacting.is_some());

    resumed(&stack).await;
    starts_a_turn(&stack).await;

    assert_eq!(said(&stack).last().unwrap(), "b");
    assert!(queue(&stack).await.is_empty());
}

// Prevents: a second Stop that does nothing, because the one before ended the automatic
// compaction of the same turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_it_also_behind_an_automatic_one_that_was_stopped() {
    let stack = waiting(&[("/compact", "compact"), ("after", "b")]).await;
    let mut running = turn(&stack).await;
    running.compaction_stopped = true;
    crate::state::put_turn(&stack.deps.iii, &running, 1000)
        .await
        .unwrap();
    compacts_for_long(&stack).await;

    assert!(after_a_stop::stop(&stack).await);
    over(&stack).await;

    assert_eq!(queue(&stack).await, ["[b]"]);
    assert!(after_a_stop::started(&stack).is_empty());
}

// Prevents: a stopped chat that starts again because an observer it left behind expires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_quiets_the_chat_quiets_it_during_a_compaction_too() {
    let stack = waiting(&[("/compact", "compact")]).await;
    let observer = json!({
        "id": "sub_1", "observer_id": "sub_1", "owner": { "session_id": "s" },
        "target": { "function_id": "harness::send" }, "lifecycle": { "once": true },
        "created_at": 1,
    });
    let observer: crate::bindings::Binding = serde_json::from_value(observer).unwrap();
    crate::state::cas_binding(&stack.deps.iii, None, &observer, 1000)
        .await
        .unwrap();
    compacts_for_long(&stack).await;

    let stop = json!({ "session_id": "s" });
    let stop: StopAndHoldRequest = serde_json::from_value(stop).unwrap();
    assert!(stop_and_hold(&stack.deps, stop).await.unwrap().stopping);
    over(&stack).await;

    assert!(turn(&stack).await.abort);
}

// Prevents: a queue that stands still because the harness died during the compaction, or
// because the end of it went unheard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compaction_nobody_runs_any_more_holds_nothing_up() {
    let stack = waiting(&[("after", "b")]).await;
    let mut ended = turn(&stack).await;
    ended.status = TurnStatus::Completed;
    (ended.continues, ended.queue_next) = (true, true);
    ended.compacting = Some("compacting context".into());
    crate::state::put_turn(&stack.deps.iii, &ended, 1000)
        .await
        .unwrap();

    // Also the next message finds that out, long before the harness looks by itself.
    assert_eq!(write(&stack, "later", "c").await.queued, Some(true));
    starts_a_turn(&stack).await;

    assert_eq!(said(&stack), ["old", "b", "c"]);
    let next = turn(&stack).await;
    assert_eq!(next.status, TurnStatus::Running);
    assert!(next.compacting.is_none());
}

// Prevents: a `/compact` lost, and what stands behind it read too early, because the page
// was compacting the chat for something else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_compaction_holds_it_with_what_waits_behind_it() {
    let stack = waiting(&[("/compact keep the ids", "compact"), ("after", "b")]).await;
    let _other = stack.deps.compactions.begin("s", "cmp_other").unwrap();

    end_turn(&stack.deps, "s").await;

    assert_eq!(queue(&stack).await, ["[compact]", "[b]"]);
    assert!(said(&stack).last().unwrap().starts_with("compact_refused_"));
    assert!(after_a_stop::started(&stack).is_empty());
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
    starts_a_turn(&stack).await;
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
