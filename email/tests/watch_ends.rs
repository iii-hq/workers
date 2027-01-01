//! How each watch ends, once, and that a restart, a server or a `state` that is
//! away loses and repeats nothing.

#[path = "common/imap.rs"]
mod imap;
#[path = "common/watched.rs"]
mod watched;

use std::sync::atomic::Ordering;

use chrono::Duration;
use email::watch::event::StoppedBecause;
use email::watch::record::Status;
use serde_json::json;
use watched::{ANNA, World, code};

#[tokio::test]
async fn a_watch_nobody_observes_ends_without_an_event() {
    let mut world = World::new().await;
    world.observe(false);
    world.watch(json!({})).await;
    world.deliver(1, ANNA, &[]);
    world.pass(59 * 60).await;
    assert_eq!(world.status().status, Status::Active);
    world.pass(120).await;
    let status = world.status();
    assert_eq!(status.status, Status::Stopped);
    assert_eq!(status.stopped_because, Some(StoppedBecause::NoObserver));
    world.observe(true);
    world.pass(300).await;
    assert!(world.events().is_empty());
}

#[tokio::test]
async fn it_expires_with_one_last_event() {
    let mut world = World::new().await;
    world.watch(json!({ "subject": "Offer" })).await;
    world.now += Duration::days(2);
    world.pass(300).await;
    let events = world.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].stopped_because, Some(StoppedBecause::Expired));
    assert!(events[0].final_event && events[0].items.is_empty());
    assert_eq!(world.status().status, Status::Expired);
    world.pass(300).await;
    assert_eq!(world.events().len(), 1);
    // Known for a week, then forgotten in `state` too.
    world.now += Duration::days(8);
    world.pass(10).await;
    assert!(world.watches.get("w").is_none());
    assert!(world.state.values.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unwatch_ends_it_without_an_event() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.deliver(1, ANNA, &[]);
    let ended = world.watches.unwatch("w").await.unwrap();
    assert_eq!(ended.status, Status::Stopped);
    assert_eq!(ended.stopped_because, Some(StoppedBecause::Unwatched));
    world.pass(300).await;
    assert!(world.events().is_empty());
    let unknown = world.watches.unwatch("other").await.unwrap_err();
    assert_eq!(code(unknown), "watch_not_found");
}

#[tokio::test]
async fn a_folder_the_server_keeps_refusing_ends_it_and_one_failure_does_not() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().down = true;
    world.deliver(1, ANNA, &[]);
    world.pass(120).await;
    assert_eq!(world.status().status, Status::Active);
    assert_eq!(world.status().health.last_error.as_deref(), Some("E614"));
    world.server.folder().down = false;
    world.pass(600).await;
    assert_eq!(world.uids(), vec![vec![1]], "nothing is lost");
    assert_eq!(world.status().health.failed_looks, 0);

    world.server.folder().refuses = Some(("SELECT", "[NONEXISTENT] Unknown folder"));
    world.pass(3 * 60 * 60).await;
    let last = world.events().pop().unwrap();
    assert_eq!(last.stopped_because, Some(StoppedBecause::Unreadable));
    assert_eq!(world.events().len(), 2);
}

#[tokio::test]
async fn a_message_that_ends_every_look_is_passed_over() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().close_on_fetch = Some(2);
    for uid in 1..=3 {
        world.deliver(uid, ANNA, &[]);
    }
    world.pass(30 * 60).await;
    assert_eq!(world.uids(), vec![vec![1], vec![3]]);
    assert_eq!(world.status().status, Status::Active);
}

#[tokio::test]
async fn two_machines_that_answer_each_other_end_it() {
    let mut world = World::new().await;
    world.watch(json!({ "from": "anna@example.com" })).await;
    let automatic = &["Auto-Submitted: auto-replied"];
    for uid in 1..=9 {
        world.deliver(uid, ANNA, automatic);
        world.pass(120).await;
    }
    // A person's mail starts the count over.
    world.deliver(10, ANNA, &[]);
    world.pass(120).await;
    for uid in 11..=25 {
        world.deliver(uid, ANNA, automatic);
        world.pass(120).await;
    }
    let events = world.events();
    assert_eq!(events.len(), 20);
    assert!(events[..19].iter().all(|event| !event.final_event));
    assert_eq!(events[19].stopped_because, Some(StoppedBecause::NoProgress));
    assert_eq!(world.status().status, Status::Stopped);
}

#[tokio::test]
async fn an_observer_of_every_watch_is_told_no_end_that_does_not_come() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    let automatic = &["Auto-Submitted: auto-replied"];
    for uid in 1..=9 {
        world.deliver(uid, ANNA, automatic);
        world.pass(120).await;
    }
    // The tenth would end it, but the chat is away.
    world.observe(false);
    world.told.others.store(true, Ordering::SeqCst);
    world.deliver(10, ANNA, automatic);
    world.pass(120).await;
    world.deliver(11, ANNA, &[]);
    world.pass(120).await;
    world.observe(true);
    world.pass(120).await;
    assert_eq!(
        world.uids()[9..],
        [vec![10], vec![10, 11], vec![10, 11]],
        "the others twice, then the chat"
    );
    assert!(world.events().iter().all(|event| !event.final_event));
    assert_eq!(world.status().status, Status::Active);
}

#[tokio::test]
async fn an_event_that_had_to_wait_counts_once_towards_no_progress() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    let automatic = &["Auto-Submitted: auto-replied"];
    world.told.fails.store(true, Ordering::SeqCst);
    world.deliver(1, ANNA, automatic);
    world.pass(120).await;
    // Its observer comes back, refuses it, and then takes everything.
    world.told.fails.store(false, Ordering::SeqCst);
    world.told.only_last.store(true, Ordering::SeqCst);
    world.pass(120).await;
    assert!(world.events().is_empty());
    world.told.only_last.store(false, Ordering::SeqCst);
    world.pass(120).await;
    for uid in 2..=10 {
        world.deliver(uid, ANNA, automatic);
        world.pass(120).await;
    }
    let events = world.events();
    assert_eq!(events.len(), 10);
    assert!(events[..9].iter().all(|event| !event.final_event));
    assert_eq!(events[9].stopped_because, Some(StoppedBecause::NoProgress));
}

#[tokio::test]
async fn a_watch_for_delivery_reports_goes_on() {
    let mut world = World::new().await;
    let daemon = "MAILER-DAEMON@mx.example.com";
    world.watch(json!({ "from": daemon })).await;
    for uid in 1..=12 {
        world.deliver(uid, daemon, &[]);
        world.pass(120).await;
    }
    assert_eq!(world.events().len(), 12);
    assert!(world.events().iter().all(|event| !event.final_event));
    assert_eq!(world.status().status, Status::Active);
}

#[tokio::test]
async fn a_restart_loses_nothing_and_repeats_nothing() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.deliver(1, ANNA, &[]);
    world.pass(120).await;
    world.restart().await;
    world.deliver(2, ANNA, &[]);
    world.pass(120).await;
    assert_eq!(world.uids(), vec![vec![1], vec![2]]);

    // Stopped before the call was made: the same event is told after.
    world.told.fails.store(true, Ordering::SeqCst);
    world.deliver(3, ANNA, &[]);
    world.pass(120).await;
    let before = world.watches.get("w").unwrap().telling.unwrap();
    world.restart().await;
    world.told.fails.store(false, Ordering::SeqCst);
    world.pass(120).await;
    assert_eq!(world.events().len(), 3);
    assert_eq!(world.events()[2], before);
}

#[tokio::test]
async fn state_that_is_away_is_written_later() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.state.down.store(true, Ordering::SeqCst);
    world.deliver(1, ANNA, &[]);
    world.pass(120).await;
    assert_eq!(world.uids(), vec![vec![1]]);
    assert_eq!(code(world.ask("new", json!({})).await.unwrap_err()), "E630");
    assert!(world.watches.get("new").is_none());
    world.state.down.store(false, Ordering::SeqCst);
    world.pass(120).await;
    world.restart().await;
    world.pass(120).await;
    assert_eq!(world.events().len(), 1);
}

#[tokio::test]
async fn a_renumbered_folder_starts_at_its_newest_message() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().uid_validity = 8;
    world.deliver(1, ANNA, &[]);
    world.pass(120).await;
    assert!(world.events().is_empty());
    world.deliver(2, ANNA, &[]);
    world.pass(120).await;
    assert_eq!(world.uids(), vec![vec![2]]);
    assert_eq!(world.events()[0].uid_validity, Some(8));
}

#[tokio::test]
async fn a_connection_that_ends_at_any_command_loses_no_mail() {
    for ends_at in 1..=12 {
        let mut world = World::new().await;
        world.deliver(1, ANNA, &[]);
        world.watch(json!({ "subject": "offer" })).await;
        world.deliver(2, ANNA, &[]);
        world.server.folder().ends_at = Some(ends_at);
        world.pass(600).await;
        assert_eq!(world.uids(), vec![vec![2]], "ended at command {ends_at}");
        assert_eq!(world.server.folder().ends_at, None, "it did end");
    }
}
