//! What a watch does while its observer is away: what it holds, for whom, for
//! how long, and that nothing it found is lost or told to nobody.

#[path = "common/imap.rs"]
mod imap;
#[path = "common/watched.rs"]
mod watched;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration as Wait;

use chrono::Duration;
use email::config::Limits;
use email::watch::event::StoppedBecause;
use email::watch::functions::WaitsFor;
use email::watch::record::Status;
use serde_json::json;
use watched::{ANNA, ASKED, World};

const MINUTE: i64 = 60;

#[tokio::test]
async fn an_observer_of_every_watch_does_not_take_the_chats_news() {
    let mut world = World::new().await;
    world
        .watch(json!({ "reply_to": "asked@example.com" }))
        .await;
    world.observe(false);
    world.told.others.store(true, Ordering::SeqCst);
    world.deliver(1, ANNA, &[ASKED]);
    world.pass(10 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![1]], "it gets it at once, and once");
    let status = world.status();
    assert_eq!(status.status, Status::Completed);
    assert_eq!((status.snapshot.told, status.snapshot.waiting), (0, 1));
    assert_eq!(status.health.waits_for, Some(WaitsFor::Observer));

    // The chat observes again.
    world.observe(true);
    world.pass(10 * MINUTE).await;
    let events = world.events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], events[1], "one event, with one id");
    let status = world.status();
    assert_eq!((status.snapshot.told, status.snapshot.waiting), (1, 0));
}

#[tokio::test]
async fn mail_from_while_the_worker_was_away_is_told_with_the_catch_up_off() {
    let limits = Limits::default();
    assert_eq!(limits.max_catch_up_messages, 0, "what the world runs with");
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.pass(MINUTE).await;
    world.deliver(1, ANNA, &[]);
    world.now += Duration::hours(2);
    world.restart().await;
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![1]]);

    // Nobody observes, and then the worker is away as well.
    world.observe(false);
    world.pass(20).await;
    world.deliver(2, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    world.deliver(3, ANNA, &[]);
    world.now += Duration::hours(2);
    world.restart().await;
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![1]], "held");
    world.observe(true);
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![1], vec![2, 3]]);
}

#[tokio::test]
async fn an_observer_of_every_watch_does_not_keep_one_going() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.observe(false);
    world.told.others.store(true, Ordering::SeqCst);
    world.pass(62 * MINUTE).await;
    let because = world.status().stopped_because;
    assert_eq!(because, Some(StoppedBecause::NoObserver));
}

#[tokio::test]
async fn only_time_in_which_the_worker_runs_counts_as_absence() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.observe(false);
    world.pass(MINUTE).await;
    // The laptop sleeps.
    world.now += Duration::hours(5);
    world.pass(50 * MINUTE).await;
    assert_eq!(world.status().status, Status::Active);

    // A return ends the absence, however short it is.
    world.observe(true);
    world.pass(5).await;
    world.observe(false);
    world.pass(50 * MINUTE).await;
    assert_eq!(world.status().status, Status::Active);
    world.pass(12 * MINUTE).await;
    assert_eq!(world.status().status, Status::Stopped);
}

#[tokio::test]
async fn an_event_that_grew_keeps_the_ids_of_the_items_it_had() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.observe(false);
    world.told.others.store(true, Ordering::SeqCst);
    world.deliver(1, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    world.deliver(2, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    world.restart().await;
    world.observe(true);
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![1], vec![1, 2], vec![1, 2]]);
    let events = world.events();
    assert_ne!(events[0].event_id, events[1].event_id, "it grew");
    assert_eq!(events[1], events[2], "the same event again");
    assert_eq!(events[0].items[0], events[1].items[0], "the same item");
    assert_ne!(events[1].items[0].event_id, events[1].items[1].event_id);
}

#[tokio::test]
async fn what_came_during_an_event_waits_until_its_observer_is_gone() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.told.fails.store(true, Ordering::SeqCst);
    world.deliver(1, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    world.deliver(2, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    world.told.fails.store(false, Ordering::SeqCst);

    let start = world.now + Duration::seconds(1);
    world.watches.settle(start).await;
    assert_eq!(world.uids(), vec![vec![1]]);
    // The harness may take a moment to remove an observer that is used up.
    world.watches.settle(start + Duration::seconds(1)).await;
    assert_eq!(world.uids(), vec![vec![1]], "not to the same one");
    world.watches.settle(start + Duration::seconds(6)).await;
    assert_eq!(world.uids(), vec![vec![1], vec![2]]);
}

#[tokio::test]
async fn an_observer_that_leaves_while_the_event_is_saved_gets_it_later() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.pass(30).await;
    world.deliver(1, ANNA, &[]);
    world.watches.arrived("support", "INBOX");
    // Found and saved; the burst is not over yet.
    let place = world.watches.due(world.now).remove(0);
    world.watches.look(&place, world.now).await;
    let told = world.told.clone();
    let leaves: Box<dyn FnOnce() + Send> =
        Box::new(move || told.observed.store(false, Ordering::SeqCst));
    *world.state.meanwhile.lock().unwrap() = Some(leaves);
    world.pass(MINUTE).await;
    assert!(world.state.meanwhile.lock().unwrap().is_none(), "it left");
    assert!(world.events().is_empty(), "nobody is there");

    world.observe(true);
    world.pass(MINUTE).await;
    assert_eq!(world.uids(), vec![vec![1]]);
}

#[tokio::test]
async fn an_event_that_a_narrower_observer_refuses_does_not_hold_up_the_rest() {
    for others in [false, true] {
        let mut world = World::new().await;
        world
            .watch(json!({ "reply_to": "asked@example.com" }))
            .await;
        world.told.others.store(others, Ordering::SeqCst);
        world.told.fails.store(true, Ordering::SeqCst);
        world.deliver(1, ANNA, &[ASKED, "Auto-Submitted: auto-replied"]);
        world.pass(2 * MINUTE).await;
        assert!(world.watches.get("w").unwrap().telling.is_some());
        assert_eq!(world.status().snapshot.waiting, 1, "it is not told yet");

        // The chat observes again, for the last event only.
        world.told.fails.store(false, Ordering::SeqCst);
        world.told.only_last.store(true, Ordering::SeqCst);
        world.pass(MINUTE).await;
        assert_eq!(world.status().snapshot.waiting, 1);
        world.deliver(2, ANNA, &[ASKED]);
        world.pass(2 * MINUTE).await;
        let mut expected = vec![vec![1, 2]];
        if others {
            expected.insert(0, vec![1]);
        }
        assert_eq!(world.uids(), expected, "others: {others}");
        assert!(world.events().last().unwrap().final_event);
        let snapshot = world.status().snapshot;
        assert_eq!((snapshot.told, snapshot.waiting), (2, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_process_that_has_the_function_runs_the_watches() {
    let world = World::new().await;
    world.watch(json!({})).await;
    let copy = World::process(&world.told, &world.mailbox, &world.state);
    let hosted = Arc::new(AtomicBool::new(false));
    let asked = hosted.clone();
    let running = tokio::spawn(copy.clone().run(move || asked.load(Ordering::SeqCst)));
    tokio::time::sleep(Wait::from_secs(60)).await;
    assert!(!copy.loaded());
    hosted.store(true, Ordering::SeqCst);
    tokio::time::sleep(Wait::from_secs(1)).await;
    assert!(copy.get("w").is_some());
    running.abort();
}
