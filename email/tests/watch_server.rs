//! A watch and a mail server that is away, slow, refuses, or sends some mail
//! and not other: what ends the watch, and that no mail is lost.

#[path = "common/imap.rs"]
mod imap;
#[path = "common/watched.rs"]
mod watched;

use std::sync::atomic::Ordering;
use std::time::Duration as Wait;

use chrono::Duration;
use email::watch::event::StoppedBecause;
use email::watch::record::Status;
use serde_json::json;
use watched::{ANNA, ASKED, World, code};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

#[tokio::test]
async fn a_server_that_is_away_is_asked_less_often_and_ends_nothing() {
    for refuses in [None, Some(("SELECT", "[UNAVAILABLE] Try later"))] {
        let mut world = World::new().await;
        world.watch(json!({})).await;
        world.server.folder().down = refuses.is_none();
        world.server.folder().refuses = refuses;
        world.deliver(1, ANNA, &[]);
        world.pass(12 * HOUR).await;
        let status = world.status();
        assert_eq!(status.status, Status::Active, "{refuses:?}");
        assert_eq!(status.health.refused_looks, 0);
        assert!(status.health.failed_looks > 8);
        let looks = world.mailbox.looks.load(Ordering::SeqCst);
        assert!(looks < 35, "{looks} looks");

        world.server.folder().down = false;
        world.server.folder().refuses = None;
        world.pass(HOUR).await;
        assert_eq!(world.uids(), vec![vec![1]], "{refuses:?}");
    }
}

#[tokio::test]
async fn calling_watch_does_not_count_against_the_others() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().refuses = Some(("SELECT", "[NONEXISTENT] Unknown folder"));
    for _ in 0..10 {
        assert!(world.ask("new", json!({})).await.is_err());
    }
    world.pass(5).await;
    let status = world.status();
    assert_eq!(status.status, Status::Active);
    assert!(status.health.refused_looks <= 1, "{:?}", status.health);
}

#[tokio::test]
async fn a_refused_search_for_replies_does_not_look_like_no_reply() {
    let mut world = World::new().await;
    world.deliver(1, ANNA, &[ASKED]);
    for uid in 2..60 {
        world.deliver(uid, ANNA, &[]);
    }
    let reply = json!({ "reply_to": "asked@example.com" });
    world.server.folder().refuses = Some(("UID SEARCH OR", "Try again later"));
    let refused = world.ask("w", reply.clone()).await.unwrap_err();
    assert_eq!(code(refused), "E619");
    assert!(world.watches.get("w").is_none());

    world.server.folder().refuses = None;
    world.watch(reply).await;
    world.pass(20).await;
    assert_eq!(world.uids(), vec![vec![1]]);
}

#[tokio::test]
async fn a_restart_does_not_bring_back_failures_that_are_over() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().refuses = Some(("UID SEARCH", "Not now"));
    world.deliver(1, ANNA, &[]);
    world.pass(HOUR).await;
    assert!(world.status().health.refused_looks > 3);
    // The mail is gone again: the look that succeeds moves nothing.
    world.server.folder().refuses = None;
    world.server.folder().mails.clear();
    world.server.folder().uid_next = 1;
    world.pass(HOUR).await;
    assert_eq!(world.status().health.refused_looks, 0);
    world.restart().await;
    assert_eq!(world.status().health.refused_looks, 0);
    assert_eq!(world.status().health.last_error, None);
}

#[tokio::test]
async fn it_looks_once_more_before_it_expires() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.pass(MINUTE).await;
    world.deliver(1, ANNA, &[]);
    // The laptop sleeps past the end.
    world.now += Duration::days(3);
    world.pass(MINUTE).await;
    let events = world.events();
    assert_eq!(world.uids(), vec![vec![1]]);
    assert_eq!(events[0].stopped_because, Some(StoppedBecause::Expired));
    assert!(events[0].final_event);

    // With a server that is away it does not wait for ever.
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().down = true;
    world.now += Duration::days(3);
    world.pass(MINUTE).await;
    assert_eq!(world.status().status, Status::Active, "it tries again");
    world.pass(HOUR).await;
    assert_eq!(world.status().status, Status::Expired);
    assert_eq!(world.events().len(), 1);
}

#[tokio::test]
async fn a_server_that_sends_no_mail_for_a_while_loses_none() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().no_fetch = true;
    for uid in 1..=3 {
        world.deliver(uid, ANNA, &[]);
    }
    world.pass(6 * HOUR).await;
    assert!(world.events().is_empty());
    assert_eq!(world.status().status, Status::Active);
    world.server.folder().no_fetch = false;
    world.pass(HOUR).await;
    assert_eq!(world.uids(), vec![vec![1, 2, 3]]);
}

#[tokio::test(start_paused = true)]
async fn a_message_the_server_never_answers_for_does_not_hold_up_the_rest() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().hangs_on_fetch = Some(2);
    for uid in 1..=3 {
        world.deliver(uid, ANNA, &[]);
    }
    world.pass(HOUR).await;
    assert_eq!(world.uids(), vec![vec![1], vec![3]]);
}

#[tokio::test(start_paused = true)]
async fn a_slow_server_is_read_in_parts() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().fetch_takes = Wait::from_secs(1);
    for uid in 1..=150 {
        world.deliver(uid, ANNA, &[]);
    }
    world.pass(70).await;
    let first = world.status().snapshot.read_to_uid.unwrap();
    assert!((50..100).contains(&first), "read to {first}");
    world.pass(10 * MINUTE).await;
    let told: Vec<u32> = world.uids().concat();
    assert_eq!(told, (1..=150).collect::<Vec<u32>>());
}
