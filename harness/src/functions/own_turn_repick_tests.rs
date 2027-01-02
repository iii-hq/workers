//! Another model picked while messages wait ([`crate::functions::repick_queued`]), in iii's
//! own loop.
use super::*;
use crate::functions::repick_queued::{self, RepickQueuedRequest};
use crate::stands_alone::Picks;
use crate::types::model::ThinkingLevel;

/// A message that waits for the end of the turn, sent on the model `slow`. `follows`: that
/// is the conversation's, not its own.
async fn on_slow(stack: &Stack, key: &str, follows: bool) {
    let mut req = request("s", key, Some(key), None);
    (req.model, req.provider) = (Some("slow".into()), Some("old".into()));
    req.options = serde_json::from_value(json!({
        "after_turn": true, "model_follows": follows, "carry_on": true,
        "thinking_level": "high", "provider_options": { "old": { "speed": "fast" } },
        "functions": { "allow": ["files::read"] },
        "metadata": { "fs_scope": { "root": "/repo" } },
    }))
    .unwrap();
    let sent = Box::pin(handle_call(&stack.deps, req)).await.unwrap();
    assert_eq!(sent.queued, Some(true), "{key}");
}

/// The person picks something in the composer.
async fn pick(stack: &Stack, picked: Value) -> Result<usize, HarnessError> {
    let mut req = picked;
    req["session_id"] = json!("s");
    let req: RepickQueuedRequest = serde_json::from_value(req).unwrap();
    let answer = Box::pin(repick_queued::handle(&stack.deps, req)).await;
    answer.map(|answer| answer.changed)
}

fn quick() -> Value {
    json!({ "model": "quick", "provider": "new", "thinking_level": "low", "provider_options": {} })
}

// Prevents: a waiting message that runs on the model the person has left, one with a model
// of its own that loses it, and a pick that changes the folder or what a message may call.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_follows_runs_on_the_model_picked_since() {
    let stack = waiting(&[]).await;
    on_slow(&stack, "a", true).await;
    on_slow(&stack, "b", false).await;
    let before = rows(&stack).await;

    assert_eq!(pick(&stack, quick()).await.unwrap(), 1);

    let picks = Picks {
        model: "quick".into(),
        provider: Some("new".into()),
        thinking_level: Some(ThinkingLevel::Low),
        provider_options: None,
        ..before[0].picks.clone().unwrap()
    };
    let follows = QueuedMessage {
        picks: Some(picks),
        ..before[0].clone()
    };
    assert_eq!(rows(&stack).await, [follows, before[1].clone()]);
    assert_eq!(pick(&stack, quick()).await.unwrap(), 0, "it is there");

    end_turn(&stack.deps, "s").await;
    let first = turn(&stack).await.options;
    assert_eq!(first.model, "quick");
    assert_eq!(first.provider.as_deref(), Some("new"));
    assert_eq!(first.thinking_level, Some(ThinkingLevel::Low));
    assert_eq!(first.filesystem_root(), Some("/repo"));
    assert_eq!(first.functions.unwrap().allow, ["files::read"]);
    end_turn(&stack.deps, "s").await;
    let second = turn(&stack).await.options;
    assert_eq!(second.model, "slow");
    assert_eq!(second.thinking_level, Some(ThinkingLevel::High));
}

// Prevents: an effort that is lost with another model, or a model with another effort.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_what_was_picked_changes() {
    let stack = waiting(&[]).await;
    on_slow(&stack, "a", true).await;

    let picked = json!({ "model": "quick", "provider": "new" });
    assert_eq!(pick(&stack, picked).await.unwrap(), 1);
    let picks = rows(&stack).await.remove(0).picks.unwrap();
    assert_eq!(picks.model, "quick");
    assert_eq!(picks.thinking_level, Some(ThinkingLevel::High));

    let picked = json!({ "provider_options": { "new": { "speed": "fast" } } });
    assert_eq!(pick(&stack, picked.clone()).await.unwrap(), 1);
    let picks = rows(&stack).await.remove(0).picks.unwrap();
    assert_eq!(picks.model, "quick");
    assert_eq!(picks.thinking_level, None);
    assert_eq!(json!(picks.provider_options), picked["provider_options"]);
}

// Prevents: a message that joins the running turn being given a model it never runs on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_joins_the_turn_has_no_model_to_change() {
    let stack = waiting(&[]).await;
    let mut req = request("s", "joins", Some("a"), None);
    req.model = Some("slow".into());
    req.options.as_mut().unwrap().model_follows = true;
    Box::pin(handle_call(&stack.deps, req)).await.unwrap();
    let before = rows(&stack).await;
    assert_eq!(before.len(), 1);

    assert_eq!(pick(&stack, quick()).await.unwrap(), 0);

    assert_eq!(rows(&stack).await, before);
}

// Prevents: a queue that waits paused, for a usage limit say, and goes back to the model at
// its limit with Resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_one_goes_on_with_it_after_resume() {
    let stack = waiting(&[]).await;
    on_slow(&stack, "a", true).await;
    stopped(&stack).await;
    assert_eq!(queue(&stack).await, ["[a]"]);

    assert_eq!(pick(&stack, quick()).await.unwrap(), 1);
    assert_eq!(queue(&stack).await, ["[a]"]);
    resumed(&stack).await;

    assert_eq!(transcript(&stack).last().unwrap(), "a");
    assert_eq!(turn(&stack).await.options.model, "quick");
}

// Prevents: a message the turn has just taken, written back into the queue by the pick.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_is_being_taken_is_left_alone() {
    let stack = waiting(&[]).await;
    on_slow(&stack, "a", true).await;
    let row = rows(&stack).await.remove(0);
    let claimed = crate::state::claim_queued(&stack.deps.iii, &row, 1000);
    let claimed = claimed.await.unwrap().unwrap();

    let taken = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        crate::state::delete_queued(&stack.deps.iii, "s", &row.id, 1000)
            .await
            .unwrap();
        drop(claimed);
    };
    let (changed, ()) = tokio::join!(pick(&stack, quick()), taken);

    assert_eq!(changed.unwrap(), 0);
    assert!(rows(&stack).await.is_empty());
}

// Prevents: a model that a send would be refused with, or another agent's, in a message that
// waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_that_is_refused_changes_nothing() {
    let stack = waiting(&[]).await;
    on_slow(&stack, "a", true).await;
    let before = rows(&stack).await;

    let mut elsewhere = quick();
    elsewhere["harness"] = json!("acp-fake");
    let refused = pick(&stack, elsewhere).await.unwrap_err();
    assert_eq!(refused.rejected_code().as_deref(), Some("harness_mismatch"));

    let lock = json!({ "session_id": "s", "parent_session_id": "main", "model": "slow",
        "provider": "old", "created_at_ms": 1, "source": "open" });
    let key = (crate::side_chat::LOCK_SCOPE.to_string(), "s".to_string());
    stack.data.lock().unwrap().state.insert(key, lock);
    let refused = pick(&stack, quick()).await.unwrap_err();
    assert_eq!(refused.rejected_code().as_deref(), Some("side_chat_locked"));

    assert_eq!(rows(&stack).await, before);
}

// Prevents: a waiting `/compact` that asks the model at its limit for the summary.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_compact_follows_too() {
    let stack = waiting(&[]).await;
    let mut req = request("s", "/compact", Some("compact"), None);
    req.model = Some("slow".into());
    req.options.as_mut().unwrap().model_follows = true;
    Box::pin(handle_call(&stack.deps, req)).await.unwrap();

    assert_eq!(pick(&stack, quick()).await.unwrap(), 1);

    let picks = rows(&stack).await.remove(0).picks.unwrap();
    assert_eq!(picks.model, "quick");
    assert_eq!(picks.thinking_level, None);
}
