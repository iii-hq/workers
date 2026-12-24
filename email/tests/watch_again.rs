//! `email::message::watch` with the id of a watch that has ended: it starts
//! again, whatever ended it, unless the reply has arrived, and names once what
//! no event told.

#[path = "common/imap.rs"]
mod imap;
#[path = "common/watched.rs"]
mod watched;

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

use chrono::Duration;
use email::watch::event::StoppedBecause;
use email::watch::record::Status;
use serde_json::json;
use watched::{ANNA, ASKED, World, code, uids};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

fn ended(world: &World) -> Option<StoppedBecause> {
    world.status().stopped_because
}

#[tokio::test]
async fn it_names_what_was_never_told_and_tells_the_mail_that_came_since() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.observe(false);
    world.deliver(1, ANNA, &[]);
    world.pass(62 * MINUTE).await;
    assert_eq!(ended(&world), Some(StoppedBecause::NoObserver));
    let named = world.status().untold;
    assert_eq!(uids(&named), vec![1]);
    assert_eq!(world.status().untold, named, "looking does not take it");
    world.restart().await;
    world.deliver(2, ANNA, &[]);

    world.observe(true);
    let again = world.watch(json!({})).await;
    assert_eq!(
        (again.status, again.stopped_because),
        (Status::Active, None)
    );
    assert_eq!(again.untold, named, "with the ids it had");
    assert!(world.watch(json!({})).await.untold.is_empty(), "named once");
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![2]]);
}

#[tokio::test]
async fn an_expired_one_takes_the_new_end_and_names_the_event_that_waited() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.observe(false);
    world.deliver(1, ANNA, &[]);
    world.now += Duration::days(3);
    world.pass(MINUTE).await;
    assert_eq!(world.status().status, Status::Expired);
    assert!(
        world.status().untold.is_empty(),
        "it still waits to be told"
    );

    let until = world.now + Duration::days(1);
    let again = world.watch(json!({ "expires_at": until })).await;
    assert_eq!((again.status, again.expires_at), (Status::Active, until));
    assert_eq!(uids(&again.untold), vec![1]);
    world.observe(true);
    world.pass(2 * MINUTE).await;
    assert!(world.events().is_empty(), "no event follows for it");
    world.deliver(2, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![2]]);
    assert!(!world.events()[0].final_event);
}

#[tokio::test]
async fn an_unreadable_one_starts_only_when_the_server_lets_it() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.server.folder().refuses = Some(("SELECT", "[NONEXISTENT] Unknown folder"));
    world.pass(3 * HOUR).await;
    assert_eq!(ended(&world), Some(StoppedBecause::Unreadable));

    let refused = world.ask("w", json!({})).await.unwrap_err();
    assert_eq!(code(refused), "E619");
    assert_eq!(world.status().status, Status::Stopped);
    assert_eq!(ended(&world), Some(StoppedBecause::Unreadable));

    world.server.folder().refuses = None;
    world.deliver(1, ANNA, &[]);
    let again = world.watch(json!({})).await;
    assert_eq!(again.status, Status::Active);
    assert_eq!(
        (again.health.refused_looks, again.health.last_error),
        (0, None)
    );
    world.pass(2 * MINUTE).await;
    assert_eq!(world.uids(), vec![vec![], vec![1]]);
}

#[tokio::test]
async fn one_that_made_no_progress_counts_anew_and_uses_no_id_twice() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    let automatic = &["Auto-Submitted: auto-replied"];
    for uid in 1..=10 {
        world.deliver(uid, ANNA, automatic);
        world.pass(2 * MINUTE).await;
    }
    assert_eq!(ended(&world), Some(StoppedBecause::NoProgress));
    assert_eq!(world.watch(json!({})).await.status, Status::Active);
    world.deliver(11, ANNA, automatic);
    world.pass(2 * MINUTE).await;
    assert_eq!(world.status().status, Status::Active);

    // Stopped by somebody, and started again at the newest message.
    world.watches.unwatch("w").await.unwrap();
    world.deliver(12, ANNA, &[]);
    world.watch(json!({})).await;
    world.deliver(13, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    let events = world.events();
    assert_eq!(world.uids()[10..], [vec![11], vec![13]]);
    let ids = events.iter().map(|event| &event.event_id);
    let items = events.iter().flat_map(|event| &event.items);
    let all: BTreeSet<&String> = ids.chain(items.map(|item| &item.event_id)).collect();
    assert_eq!(all.len(), 24, "{all:?}");
}

#[tokio::test]
async fn a_reply_that_has_arrived_stays_done_and_is_named_once() {
    let mut world = World::new().await;
    let reply = json!({ "reply_to": "asked@example.com" });
    world.watch(reply.clone()).await;
    world.observe(false);
    world.deliver(1, ANNA, &[ASKED]);
    world.pass(2 * MINUTE).await;
    let looks = world.mailbox.looks.load(Ordering::SeqCst);

    // An answer that cannot be saved names nothing, and the event still waits.
    world.state.down.store(true, Ordering::SeqCst);
    let unsaved = world.ask("w", reply.clone()).await.unwrap_err();
    assert_eq!(code(unsaved), "E630");
    world.state.down.store(false, Ordering::SeqCst);
    assert_eq!(world.status().snapshot.waiting, 1);

    let done = (Status::Completed, Some(StoppedBecause::Done));
    let again = world.watch(reply.clone()).await;
    assert_eq!((again.status, again.stopped_because), done);
    assert_eq!(uids(&again.untold), vec![1]);
    world.restart().await;
    world.observe(true);
    let third = world.watch(reply).await;
    assert_eq!((third.status, third.stopped_because), done);
    assert!(third.untold.is_empty(), "named once");
    world.pass(5 * MINUTE).await;
    assert!(world.events().is_empty(), "no event follows");
    assert_eq!(world.mailbox.looks.load(Ordering::SeqCst), looks);
}

#[tokio::test]
async fn mail_of_an_event_that_was_never_called_is_named() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.told.fails.store(true, Ordering::SeqCst);
    world.deliver(1, ANNA, &[]);
    world.pass(2 * MINUTE).await;
    let telling = world.watches.get("w").unwrap().telling.unwrap();
    world.observe(false);
    world.pass(62 * MINUTE).await;
    assert_eq!(ended(&world), Some(StoppedBecause::NoObserver));
    assert_eq!(world.status().untold, telling.items);
    assert_eq!(world.watch(json!({})).await.untold, telling.items);
}

#[tokio::test]
async fn after_unwatch_nothing_is_untold() {
    for ends_first in [false, true] {
        let mut world = World::new().await;
        world.watch(json!({})).await;
        world.observe(false);
        world.deliver(1, ANNA, &[]);
        world.pass(2 * MINUTE).await;
        if ends_first {
            world.pass(62 * MINUTE).await;
            assert_eq!(ended(&world), Some(StoppedBecause::NoObserver));
        }
        let stopped = world.watches.unwatch("w").await.unwrap();
        assert!(stopped.untold.is_empty());
        world.observe(true);
        let again = world.watch(json!({})).await;
        assert_eq!(again.status, Status::Active);
        assert!(again.untold.is_empty(), "ends first: {ends_first}");
        world.pass(2 * MINUTE).await;
        assert!(world.events().is_empty());
    }
}

#[tokio::test]
async fn a_renumbered_folder_names_no_uid_of_the_old_numbering() {
    let mut world = World::new().await;
    world.watch(json!({})).await;
    world.observe(false);
    world.deliver(1, ANNA, &[]);
    world.pass(62 * MINUTE).await;
    assert_eq!(uids(&world.status().untold), vec![1]);
    world.server.folder().uid_validity = 8;
    let again = world.watch(json!({})).await;
    assert_eq!(again.snapshot.uid_validity, Some(8));
    assert!(again.untold.is_empty());
}
