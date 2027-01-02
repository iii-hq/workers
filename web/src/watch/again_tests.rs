//! `watch` with the id of a watch that has ended.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering::SeqCst;

use chrono::TimeDelta;
use serde_json::json;
use wiremock::ResponseTemplate;

use super::super::service::Failure;
use super::super::types::{ChangeKind, PageChange, StoppedBecause, WatchState};
use super::Try;

const DONE: (WatchState, Option<StoppedBecause>) =
    (WatchState::Completed, Some(StoppedBecause::Done));
const LEFT_ALONE: (WatchState, Option<StoppedBecause>) =
    (WatchState::Stopped, Some(StoppedBecause::NoObserver));

/// The kinds and the lines that came.
fn came(items: &[PageChange]) -> Vec<(ChangeKind, String)> {
    items
        .iter()
        .map(|item| (item.kind, item.added.lines.join("|")))
        .collect()
}

#[tokio::test]
async fn it_starts_again_and_names_what_nobody_was_told() {
    let mut t = Try::new().await;
    t.shows("<p>one</p>").await;
    t.watch(json!({})).await.unwrap();
    t.observed(false);
    t.shows("<p>two</p>").await;
    t.round().await;
    t.runs(TimeDelta::minutes(61)).await;
    assert_eq!(t.state().await, LEFT_ALONE);
    t.restart().await;

    t.shows("<p>three</p>").await;
    t.watches.bus.state.down.store(true, SeqCst);
    let failed = t.watch(json!({})).await;
    assert!(matches!(failed, Err(Failure::Store(_))), "{failed:?}");
    t.watches.bus.state.down.store(false, SeqCst);
    let again = t.watch(json!({ "every_minutes": 30 })).await.unwrap();
    assert_eq!(
        (again.status, again.every_minutes),
        (WatchState::Active, 30)
    );
    assert_eq!(again.stopped_because, None);
    assert_eq!(again.snapshot.beginning, "three");
    assert_eq!(
        came(&again.untold),
        [(ChangeKind::Changed, "two".to_string())]
    );
    assert_eq!(again.untold[0].removed.lines, ["one"]);

    let running = t.watch(json!({})).await.unwrap();
    assert!(running.untold.is_empty(), "named once");
    t.first_looks().await;
    assert!(t.told().is_empty(), "and not told again");

    t.shows("<p>four</p>").await;
    t.after(TimeDelta::minutes(15)).await;
    t.round().await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].removed.lines, ["three"]);
    let ids = BTreeSet::from([
        &again.untold[0].event_id,
        &told[0].event_id,
        &told[0].items[0].event_id,
    ]);
    assert_eq!(ids.len(), 3, "no id twice: {ids:?}");
}

#[tokio::test]
async fn an_event_that_reached_nobody_is_named_with_the_id_it_had() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.shows("<p>On sale</p>").await;
    t.after(TimeDelta::minutes(15)).await;
    t.after(TimeDelta::seconds(30)).await;
    t.watches.bus.leaves.store(true, SeqCst);
    t.after(TimeDelta::seconds(90)).await;
    let stored = t.watches.bus.state.watches.lock().unwrap()["w1"]["outbox"].clone();
    assert!(stored.is_object(), "stored, and nobody was there: {stored}");
    t.shows("<p>Few left</p>").await;
    t.round().await;
    t.runs(TimeDelta::minutes(61)).await;
    assert_eq!(t.state().await, LEFT_ALONE);
    assert!(t.told().is_empty());

    t.observed(true);
    let again = t.watch(json!({})).await.unwrap();
    let expected = [
        (ChangeKind::Changed, "On sale".to_string()),
        (ChangeKind::Changed, "Few left".to_string()),
    ];
    assert_eq!(came(&again.untold), expected);
    assert_eq!(json!(again.untold[0]), stored["items"][0]);
    assert_ne!(again.untold[0].event_id, again.untold[1].event_id);
}

#[tokio::test]
async fn a_page_that_is_still_gone_stays_done_and_one_that_is_back_starts() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.answers(ResponseTemplate::new(404)).await;
    for _ in 0..3 {
        t.after(TimeDelta::minutes(15)).await;
    }
    assert_eq!(t.told().len(), 1);
    t.restart().await;
    for status in [404, 410] {
        t.answers(ResponseTemplate::new(status)).await;
        let answer = t.watch(json!({})).await.unwrap();
        assert_eq!((answer.status, answer.stopped_because), DONE);
        assert!(answer.untold.is_empty(), "it was told");
    }
    t.round().await;
    assert!(t.told().is_empty());
    assert_eq!(t.requests().await, 1, "nothing started");
    // An error says nothing about the page.
    t.answers(ResponseTemplate::new(503)).await;
    let unclear = t.watch(json!({})).await;
    assert!(
        matches!(unclear, Err(Failure::Unreadable(_))),
        "{unclear:?}"
    );

    t.shows("<p>x is back</p>").await;
    let back = t.watch(json!({})).await.unwrap();
    assert_eq!(
        (back.status, back.stopped_because),
        (WatchState::Active, None)
    );
    assert_eq!(back.snapshot.beginning, "x is back");
}

#[tokio::test]
async fn a_page_that_went_while_nobody_observed_is_named_once() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.observed(false);
    t.shows("<p>y</p>").await;
    t.round().await;
    t.answers(ResponseTemplate::new(404)).await;
    for _ in 0..3 {
        t.after(TimeDelta::minutes(15)).await;
    }
    t.runs(TimeDelta::minutes(61)).await;
    assert_eq!(t.state().await, DONE);
    t.restart().await;
    let answer = t.watch(json!({})).await.unwrap();
    assert_eq!((answer.status, answer.stopped_because), DONE);
    let expected = [
        (ChangeKind::Changed, "y".to_string()),
        (ChangeKind::PageGone, String::new()),
    ];
    assert_eq!(came(&answer.untold), expected);
    t.restart().await;
    assert!(t.watch(json!({})).await.unwrap().untold.is_empty());
    t.after(TimeDelta::seconds(5)).await;
    assert!(t.told().is_empty(), "no event follows");
}

#[tokio::test]
async fn news_of_an_ended_watch_is_named_also_when_the_page_is_gone_since() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.observed(false);
    t.shows("<p>On sale</p>").await;
    t.round().await;
    t.runs(TimeDelta::minutes(61)).await;
    assert_eq!(t.state().await, LEFT_ALONE);

    t.answers(ResponseTemplate::new(404)).await;
    let answer = t.watch(json!({})).await.unwrap();
    assert_eq!((answer.status, answer.stopped_because), DONE);
    let expected = [(ChangeKind::Changed, "On sale".to_string())];
    assert_eq!(came(&answer.untold), expected);
    assert!(answer.health.last_error.unwrap().contains("404"));
    t.restart().await;
    assert_eq!(t.state().await, DONE);
    assert!(t.watch(json!({})).await.unwrap().untold.is_empty());
    t.shows("<p>On sale</p>").await;
    let back = t.watch(json!({})).await.unwrap();
    assert_eq!(back.status, WatchState::Active);
}

#[tokio::test]
async fn the_status_of_an_expired_watch_names_what_nobody_was_told() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({ "expires_at": t.now + TimeDelta::minutes(30) }))
        .await
        .unwrap();
    t.observed(false);
    t.shows("<p>On sale</p>").await;
    t.round().await;
    t.runs(TimeDelta::minutes(61)).await;
    assert_eq!(
        t.state().await,
        (WatchState::Expired, Some(StoppedBecause::Expired))
    );
    let expected = [(ChangeKind::Changed, "On sale".to_string())];
    for _ in 0..2 {
        let status = t.watches.status("w1").await.unwrap();
        assert_eq!(came(&status.untold), expected, "looking does not take it");
    }
    t.watches.unwatch("w1", t.now).await.unwrap();
    let status = t.watches.status("w1").await.unwrap();
    assert!(status.untold.is_empty());
}

#[tokio::test]
async fn the_first_change_is_not_the_page_being_done() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({ "stop_on": "change" })).await.unwrap();
    t.shows("<p>y</p>").await;
    t.round().await;
    assert_eq!((t.told().len(), t.state().await), (1, DONE));
    t.answers(ResponseTemplate::new(404)).await;
    let gone = t.watch(json!({})).await.unwrap();
    assert_eq!((gone.status, gone.stopped_because), DONE);
    t.shows("<p>y</p>").await;
    let again = t.watch(json!({ "stop_on": "change" })).await.unwrap();
    assert_eq!(again.status, WatchState::Active);
    t.shows("<p>z</p>").await;
    t.round().await;
    assert_eq!((t.told().len(), t.state().await), (1, DONE));
}

#[tokio::test]
async fn after_unwatch_nothing_is_untold() {
    for ends_first in [false, true] {
        let mut t = Try::new().await;
        t.shows("<p>one</p>").await;
        t.watch(json!({})).await.unwrap();
        t.observed(false);
        t.shows("<p>two</p>").await;
        t.round().await;
        if ends_first {
            t.runs(TimeDelta::minutes(61)).await;
            assert_eq!(t.state().await, LEFT_ALONE);
        }
        t.watches.unwatch("w1", t.now).await.unwrap();
        t.observed(true);
        let again = t.watch(json!({})).await.unwrap();
        assert_eq!(again.status, WatchState::Active);
        assert!(again.untold.is_empty(), "ends first: {ends_first}");
    }
}
