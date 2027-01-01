//! Every way a watch ends, once.

use super::super::service::Failure;
use super::super::types::{ChangeKind, StoppedBecause, WatchState};
use super::{Try, kinds};
use chrono::TimeDelta;
use serde_json::json;
use wiremock::ResponseTemplate;

#[tokio::test]
async fn it_expires() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({ "expires_at": t.now + TimeDelta::hours(1) }))
        .await
        .unwrap();
    t.after(TimeDelta::hours(1)).await;
    t.after(TimeDelta::hours(1)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert!(told[0].final_event && told[0].items.is_empty());
    assert_eq!(told[0].stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(
        t.state().await,
        (WatchState::Expired, Some(StoppedBecause::Expired))
    );
}

#[tokio::test]
async fn the_last_event_has_the_change_nobody_heard_of() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({ "expires_at": t.now + TimeDelta::hours(1) }))
        .await
        .unwrap();
    t.observed(false);
    t.shows("<p>y</p>").await;
    t.round().await;
    t.after(TimeDelta::hours(1)).await;
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].stopped_because, Some(StoppedBecause::Expired));
    assert_eq!(kinds(&told[0]), [ChangeKind::Changed]);
}

#[tokio::test]
async fn a_page_that_is_gone_is_done() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.answers(ResponseTemplate::new(404)).await;
    t.after(TimeDelta::minutes(15)).await;
    t.after(TimeDelta::minutes(15)).await;
    assert!(t.told().is_empty(), "two could be a deployment");
    t.after(TimeDelta::minutes(15)).await;
    t.after(TimeDelta::minutes(15)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(kinds(&told[0]), [ChangeKind::PageGone]);
    assert_eq!(told[0].stopped_because, Some(StoppedBecause::Done));
    assert!(told[0].final_event);
    assert_eq!(
        t.state().await,
        (WatchState::Completed, Some(StoppedBecause::Done))
    );
}

#[tokio::test]
async fn a_change_and_then_no_page_are_two_items_of_one_event() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.observed(false);
    t.shows("<p>y</p>").await;
    t.round().await;
    t.answers(ResponseTemplate::new(410)).await;
    for _ in 0..3 {
        t.after(TimeDelta::minutes(15)).await;
    }
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(
        kinds(&told[0]),
        [ChangeKind::Changed, ChangeKind::PageGone],
        "oldest first"
    );
    assert_ne!(told[0].items[0].event_id, told[0].items[1].event_id);
}

#[tokio::test]
async fn eight_answers_nobody_can_read_end_it_and_one_does_not() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.answers(ResponseTemplate::new(403)).await;
    for _ in 0..7 {
        t.after(TimeDelta::hours(6)).await;
    }
    assert_eq!(t.watches.status("w1").await.unwrap().health.failures, 7);
    t.shows("<p>x</p>").await;
    t.after(TimeDelta::hours(6)).await;
    assert_eq!(t.watches.status("w1").await.unwrap().health.failures, 0);
    assert!(t.told().is_empty());
    t.answers(ResponseTemplate::new(403)).await;
    for _ in 0..9 {
        t.after(TimeDelta::hours(6)).await;
    }
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert!(told[0].items.is_empty(), "it is no change");
    assert_eq!(told[0].stopped_because, Some(StoppedBecause::Unreadable));
    assert!(told[0].error.as_ref().unwrap().contains("403"));
    assert_eq!(
        t.state().await,
        (WatchState::Stopped, Some(StoppedBecause::Unreadable))
    );
}

#[tokio::test]
async fn a_website_that_is_down_for_days_does_not_end_it() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    let busy = ResponseTemplate::new(429).insert_header("retry-after", "3600");
    for answer in [ResponseTemplate::new(503), busy] {
        t.answers(answer).await;
        for _ in 0..12 {
            t.after(TimeDelta::hours(6)).await;
        }
    }
    let status = t.watches.status("w1").await.unwrap();
    assert_eq!(status.status, WatchState::Active);
    assert_eq!(status.health.failures, 0);
    assert!(status.health.last_error.unwrap().contains("429"));
    assert!(status.health.waiting_for.unwrap().contains("website"));
    assert!(t.told().is_empty());

    t.shows("<p>On sale</p>").await;
    t.after(TimeDelta::hours(6)).await;
    t.round().await;
    assert_eq!(t.told()[0].items[0].added.lines, ["On sale"]);
    assert_eq!(
        t.watches.status("w1").await.unwrap().health.last_error,
        None
    );
}

#[tokio::test]
async fn it_ends_without_a_word_an_hour_after_the_last_observer() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.observed(false);
    t.runs(TimeDelta::minutes(59)).await;
    assert_eq!(t.state().await.0, WatchState::Active);
    t.runs(TimeDelta::minutes(2)).await;
    assert_eq!(
        t.state().await,
        (WatchState::Stopped, Some(StoppedBecause::NoObserver))
    );
    t.observed(true);
    t.after(TimeDelta::minutes(1)).await;
    assert!(t.told().is_empty());
}

#[tokio::test]
async fn a_laptop_that_sleeps_in_the_middle_of_a_turn_does_not_end_it() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.observed(false);
    t.runs(TimeDelta::minutes(10)).await;
    t.shows("<p>On sale</p>").await;
    t.after(TimeDelta::hours(8)).await;
    t.runs(TimeDelta::minutes(40)).await;
    assert_eq!(t.state().await, (WatchState::Active, None));
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].added.lines, ["On sale"]);
}

#[tokio::test]
async fn unwatch_ends_it_without_an_event() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    let ended = t.watches.unwatch("w1", t.now).await.unwrap();
    assert_eq!(ended.stopped_because, Some(StoppedBecause::Unwatched));
    t.watches.unwatch("w1", t.now).await.unwrap();
    t.shows("<p>y</p>").await;
    t.round().await;
    assert!(t.told().is_empty());
    assert_eq!(t.requests().await, 0);
    t.after(TimeDelta::days(8)).await;
    assert_eq!(t.watches.status("w1").await.unwrap_err(), Failure::NotFound);
}

#[tokio::test]
async fn a_page_that_changes_at_every_look_ends_after_ten_events() {
    let mut t = Try::new().await;
    t.shows("<p>v0</p>").await;
    t.watch(json!({})).await.unwrap();
    for n in 1..=12 {
        t.shows(&format!("<p>v{n}</p>")).await;
        t.round().await;
    }
    let told = t.told();
    assert_eq!(told.len(), 10);
    let last = told.last().unwrap();
    assert_eq!(last.stopped_because, Some(StoppedBecause::NoProgress));
    assert_eq!(kinds(last), [ChangeKind::Changed]);
    assert_eq!(
        last.items[0].added.lines,
        ["v10"],
        "the last change is not lost"
    );
}

#[tokio::test]
async fn it_can_end_with_the_first_change() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({ "stop_on": "change" })).await.unwrap();
    t.shows("<p>y</p>").await;
    t.round().await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(kinds(&told[0]), [ChangeKind::Changed]);
    assert!(told[0].final_event);
    assert_eq!(
        t.state().await,
        (WatchState::Completed, Some(StoppedBecause::Done))
    );
}

#[tokio::test]
async fn a_page_that_changes_every_day_goes_on() {
    let mut t = Try::new().await;
    t.shows("<p>v0</p>").await;
    t.watch(json!({ "every_minutes": 1440 })).await.unwrap();
    for n in 1..=12 {
        t.shows(&format!("<p>v{n}</p>")).await;
        t.after(TimeDelta::days(1)).await;
        t.round().await;
    }
    assert_eq!(t.told().len(), 12);
    assert_eq!(t.state().await, (WatchState::Active, None));
}

// Prevents: a chat that hears only that the page changed, may not ask the website again, and
// can't say what changed.
#[tokio::test]
async fn the_status_still_says_what_the_latest_events_said() {
    let mut t = Try::new().await;
    t.shows("<p>none yet</p>").await;
    t.watch(json!({})).await.unwrap();
    assert!(t.watches.status("w1").await.unwrap().last_told.is_empty());
    let mut events = Vec::new();
    for nth in 1..=4 {
        t.shows(&format!("<p>{nth} tickets in hall {nth}</p>"))
            .await;
        t.round().await;
        events.extend(t.told().into_iter().flat_map(|event| event.items));
    }
    assert_eq!(events.len(), 4);
    let asked = t.requests().await;
    let status = t.watches.status("w1").await.unwrap();
    assert_eq!(
        status.last_told,
        events[1..],
        "the latest three, oldest first"
    );
    assert_eq!(status.last_told[2].added.lines, ["4 tickets in hall 4"]);
    assert_eq!(status.last_told[2].removed.lines, ["3 tickets in hall 3"]);
    let asked_since = t.requests().await;
    assert_eq!(asked_since, asked, "the website is not asked");
}
