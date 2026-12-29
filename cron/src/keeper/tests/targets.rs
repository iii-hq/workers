//! Where saved schedules only start agents.

use super::*;
use crate::definition::{Work, codes::INVALID_TARGET};

async fn limited(world: &Arc<World>) -> Worker {
    ready(Worker::with(world, SavedTargets::Agents)).await
}

fn an_agent() -> Option<Work> {
    let agent = json!({ "agent": { "prompt": "Look", "model": "acme::small" } });
    Some(serde_json::from_value(agent).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_schedule_that_starts_an_agent_is_saved() {
    let world = World::new();
    let keeper = limited(&world).await;
    let refused = keeper.create(None, wanted(HOURLY), "Acme".to_string());
    assert_eq!(code(refused.await), INVALID_TARGET);
    assert!(keeper.all().is_empty());
    let id = create(
        &keeper,
        Wanted {
            target: an_agent(),
            ..wanted(HOURLY)
        },
    )
    .await;
    let call = Wanted {
        target: calling(SYNC, json!({})),
        ..Wanted::default()
    };
    let refused = keeper.update(&id, None, call).await;
    assert_eq!(code(refused), INVALID_TARGET);
    let kept = keeper.get(&id).ok().unwrap().definition;
    assert_eq!(Some(&kept.target), an_agent().as_ref());
    keeper.shutdown();
}

/// Prevents: a schedule that calls its function although it was saved before
/// the limit, and one that stands still without a word.
#[tokio::test(flavor = "multi_thread")]
async fn one_saved_before_calls_nothing_and_says_why() {
    let world = World::new();
    world.serves(SYNC, Duration::ZERO, Ok(Value::Null));
    let before = start(&world).await;
    let id = create(&before, wanted(EVERY_SECOND)).await;
    until("it runs", || log(&before, &id).totals.ok > 0).await;
    before.kill();
    let called = world.calls_of(SYNC).len();

    let keeper = limited(&world).await;
    until("its times are blocked", || {
        log(&keeper, &id).totals.blocked >= 2
    })
    .await;
    let blocked = with_status(&log(&keeper, &id), RunStatus::Blocked).remove(0);
    let why = blocked.error.unwrap();
    assert!(why.contains("--saved-targets agents"), "{why}");
    assert!(why.contains(SYNC), "{why}");
    assert!(why.ends_with("the definition"), "not cut: {why}");
    assert_eq!(code(keeper.run_now(&id, None).await), INVALID_TARGET);

    // It can be put right, or away.
    let renamed = Wanted {
        name: Some("Old".to_string()),
        ..Wanted::default()
    };
    assert!(keeper.update(&id, None, renamed).await.is_ok());
    assert!(keeper.pause(&id).await.is_ok());
    assert_eq!(code(keeper.resume(&id, None).await), INVALID_TARGET);
    let on = Wanted {
        enabled: Some(true),
        ..Wanted::default()
    };
    assert_eq!(code(keeper.update(&id, None, on).await), INVALID_TARGET);
    let agent = Wanted {
        target: an_agent(),
        expression: Some(HOURLY.to_string()),
        ..Wanted::default()
    };
    assert!(keeper.update(&id, None, agent).await.is_ok());
    assert!(keeper.resume(&id, None).await.is_ok());
    assert!(keeper.delete(&id).await.is_ok());
    assert_eq!(world.calls_of(SYNC).len(), called, "nothing was called");
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_only_also_rules_out_a_function_before_the_agent() {
    let world = World::new();
    let checked = || Wanted {
        target: Some(
            serde_json::from_value(json!({ "agent": {
            "prompt": "Look", "model": "acme::small", "only_if": { "function_id": SYNC }
        } }))
            .unwrap(),
        ),
        ..wanted(EVERY_SECOND)
    };
    let before = start(&world).await;
    let id = create(&before, checked()).await;
    before.kill();
    let calls = world.calls_of(SYNC).len();
    let keeper = limited(&world).await;
    assert_eq!(
        code(keeper.create(None, checked(), "Acme".into()).await),
        INVALID_TARGET
    );
    until("its check is blocked", || {
        log(&keeper, &id).totals.blocked > 0
    })
    .await;
    assert_eq!(world.calls_of(SYNC).len(), calls);
    keeper.shutdown();
}
