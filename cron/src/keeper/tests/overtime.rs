//! A run whose time is up while its agent goes on, waiting for a permission
//! for instance.

use super::*;

const SEND: &str = "harness::send";
const STATUS: &str = "harness::status";

fn stands(world: &World, status: &str) {
    let status = json!({ "status": status, "turn_id": "t-1" });
    world.serves(STATUS, Duration::ZERO, Ok(status));
}

fn sent(world: &World) -> usize {
    world.calls_of(SEND).len()
}

/// Each second, for a second at most.
fn asking() -> Wanted {
    let agent = json!({ "agent": { "prompt": "Look", "model": "acme::small" } });
    Wanted {
        target: Some(serde_json::from_value(agent).unwrap()),
        timeout_ms: Some(1000),
        ..wanted(EVERY_SECOND)
    }
}

/// Its agent waits for a permission, and the run is over.
async fn one_that_outlasts(world: &Arc<World>, wanted: Wanted) -> (Worker, String) {
    let sent = json!({ "accepted": true, "turn_id": "t-1" });
    world.serves(SEND, Duration::ZERO, Ok(sent));
    stands(world, "awaiting_functions");
    let keeper = start(world).await;
    let id = create(&keeper, wanted).await;
    until("its time is up", || log(&keeper, &id).totals.failed >= 1).await;
    (keeper, id)
}

/// Prevents: a prompt for each of its times, all of which the agent finds once
/// somebody gives the permission.
#[tokio::test(flavor = "multi_thread")]
async fn no_prompt_is_added_while_the_agent_of_the_last_run_goes_on() {
    let world = World::new();
    let (keeper, id) = one_that_outlasts(&world, asking()).await;
    let skipped = log(&keeper, &id).totals.skipped;
    until("its times are skipped", || {
        log(&keeper, &id).totals.skipped >= skipped + 3
    })
    .await;
    assert_eq!((sent(&world), log(&keeper, &id).fired), (1, 1));

    // Also by a worker that started anew.
    keeper.kill();
    let keeper = start(&world).await;
    let skipped = log(&keeper, &id).totals.skipped;
    until("they still are", || {
        log(&keeper, &id).totals.skipped >= skipped + 2
    })
    .await;
    assert_eq!(sent(&world), 1);

    // By hand it runs: somebody asks for just that.
    // One of its times may have the turn at just that moment.
    while keeper.run_now(&id, None).await.is_err() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    until("it is sent", || sent(&world) == 2).await;

    stands(&world, "completed");
    until("it goes on by itself", || sent(&world) >= 3).await;
    keeper.shutdown();
}

/// Six seconds one after the other, in a moment, and none after them today.
async fn six_seconds() -> String {
    use chrono::Timelike;
    let now = Utc::now().second();
    if now + 9 >= 60 {
        tokio::time::sleep(Duration::from_secs(u64::from(60 - now))).await;
    }
    let from = Utc::now() + TimeDelta::seconds(2);
    let (first, last) = (from.second(), from.second() + 5);
    format!("{first}-{last} {} {} * * *", from.minute(), from.hour())
}

/// Prevents: the one prompt that `run_once` makes up with, added behind the
/// agent all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_run_waits_until_the_agent_is_done() {
    let world = World::new();
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        expression: Some(six_seconds().await),
        ..asking()
    };
    let (keeper, id) = one_that_outlasts(&world, once).await;
    keeper.kill();
    // The rest of its times pass meanwhile.
    tokio::time::sleep(Duration::from_secs(6)).await;
    let keeper = start(&world).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!((sent(&world), log(&keeper, &id).fired), (1, 1));
    stands(&world, "completed");
    until("it makes up for them", || sent(&world) >= 2).await;
    let log = log(&keeper, &id);
    let late = log.active.iter().chain(&log.runs).chain(&log.latest);
    assert!(late.into_iter().any(|run| run.late), "{log:?}");
    keeper.shutdown();
}

/// Who wants each of its times to have a prompt says so. In a chat somebody
/// chose another may be at work, and a harness that does not answer says
/// nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_queue_a_chosen_chat_and_a_silent_harness_keep_nothing_back() {
    let agent = json!({ "agent": { "prompt": "Look", "session_id": "main" } });
    let chosen = Wanted {
        target: Some(serde_json::from_value(agent).unwrap()),
        ..asking()
    };
    let queued = Wanted {
        overlap: Some(Overlap::Queue),
        ..asking()
    };
    for wanted in [chosen, queued] {
        let world = World::new();
        let (keeper, _) = one_that_outlasts(&world, wanted).await;
        until("the next is sent", || sent(&world) >= 2).await;
        keeper.shutdown();
    }

    let world = World::new();
    let (keeper, _) = one_that_outlasts(&world, asking()).await;
    world.serves(STATUS, Duration::ZERO, Err(("internal", "no")));
    until("the next is sent", || sent(&world) >= 2).await;
    keeper.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_or_deleting_stops_the_late_runs_status_checks() {
    for delete in [false, true] {
        let world = World::new();
        stands(&world, "awaiting_functions");
        world.serves(SEND, Duration::ZERO, Ok(Value::Null));
        let once = Wanted {
            missed: Some(Missed::RunOnce),
            expression: Some(HOURLY.into()),
            ..asking()
        };
        let id = left_behind(&world, once, TimeDelta::hours(2), None);
        tamper(&world, &runs_of(&id), &id, |record| {
            record["latest"] =
                json!({"id": "old", "status": "failed", "session_id": format!("cron-{id}")});
        });
        let keeper = start(&world).await;
        let entry = keeper.entry(&id).unwrap();
        until("the late run asks", || !world.calls_of(STATUS).is_empty()).await;
        if delete {
            keeper.delete(&id).await.unwrap();
        } else {
            keeper.pause(&id).await.unwrap();
        }
        // The wait ends without sleeping until the next poll.
        tokio::time::timeout(
            Duration::from_secs(2),
            until("the wait ends", || lock(&entry.late).is_none()),
        )
        .await
        .unwrap();
        assert_eq!(sent(&world), 0);
        keeper.shutdown();
    }
}

#[tokio::test(start_paused = true)]
async fn a_restart_checks_at_once_and_a_late_run_hears_when_to_ask_again() {
    let world = World::new();
    stands(&world, "running");
    world.serves(SEND, Duration::ZERO, Ok(Value::Null));
    let once = Wanted {
        missed: Some(Missed::RunOnce),
        expression: Some(HOURLY.into()),
        ..asking()
    };
    let id = left_behind(&world, once, TimeDelta::hours(2), None);
    let chat = format!("cron-{id}");
    tamper(&world, &runs_of(&id), &id, |record| {
        record["latest"] = json!({"id": "old", "status": "failed", "session_id": chat});
    });
    let from = tokio::time::Instant::now();
    let keeper = start(&world).await;
    until("the first look", || !world.calls_of(STATUS).is_empty()).await;
    keeper
        .bus
        .chat_changes()
        .signal(&chat, crate::chats::TURN_COMPLETED);
    until("it asks again", || world.calls_of(STATUS).len() == 2).await;
    assert_eq!(sent(&world), 0);
    stands(&world, "completed");
    keeper
        .bus
        .chat_changes()
        .signal(&chat, crate::chats::TURN_COMPLETED);
    until("it sends the late prompt", || sent(&world) == 1).await;
    assert!(from.elapsed() < Duration::from_secs(5));
    keeper.shutdown();
}
