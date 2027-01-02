//! What a watch holds back, for how long, and how much of it.

use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::TimeDelta;
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, Request};

use super::super::reading::MAX_TEXT_BYTES;
use super::super::types::{StoppedBecause, Watch, WatchState};
use super::{Try, page};

#[tokio::test]
async fn an_observer_that_leaves_right_before_it_is_told_loses_nothing() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.shows("<p>On sale</p>").await;
    t.after(TimeDelta::minutes(15)).await;
    t.after(TimeDelta::seconds(30)).await;
    t.watches.bus.leaves.store(true, SeqCst);
    t.after(TimeDelta::seconds(90)).await;
    assert!(t.told().is_empty(), "nobody was there");
    t.after(TimeDelta::seconds(5)).await;
    assert!(t.told().is_empty());
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].added.lines, ["On sale"]);
}

#[tokio::test]
async fn a_change_that_waits_is_told_also_when_its_line_flickered_since() {
    let mut t = Try::new().await;
    let (old, new) = ("<p>Shop</p>", "<p>Shop</p><p>Sale</p>");
    t.shows(old).await;
    t.watch(json!({ "every_minutes": 5 })).await.unwrap();
    t.first_looks().await;
    t.observed(false);
    let twice = [(300, old), (30, new), (300, old), (30, new)];
    for (wait, html) in [(300, new), (30, new), (90, new)].into_iter().chain(twice) {
        t.shows(html).await;
        t.after(TimeDelta::seconds(wait)).await;
    }
    assert!(t.told().is_empty());
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].added.lines, ["Sale"]);
}

/// A log that observes every watch is told whatever is told, but never in place
/// of the chat, also after a restart.
#[tokio::test]
async fn an_observer_of_every_watch_does_not_take_the_chats_news() {
    let mut t = Try::new().await;
    t.shows("<p>one</p>").await;
    t.watch(json!({})).await.unwrap();
    t.restart().await;
    t.observed(false);
    t.watches.bus.log.store(true, SeqCst);
    t.shows("<p>two</p>").await;
    t.round().await;
    assert!(t.told().is_empty());
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    assert_eq!(t.told().len(), 1);

    // Nor does it keep the watch of a chat that is gone for good.
    t.observed(false);
    t.runs(TimeDelta::minutes(61)).await;
    let ended = (WatchState::Stopped, Some(StoppedBecause::NoObserver));
    assert_eq!(t.state().await, ended);
}

#[tokio::test]
async fn a_watch_nobody_named_tells_whoever_observes() {
    let mut t = Try::new().await;
    t.observed(false);
    t.watches.bus.log.store(true, SeqCst);
    t.shows("<p>one</p>").await;
    t.watch(json!({})).await.unwrap();
    t.shows("<p>two</p>").await;
    t.round().await;
    assert_eq!(t.told().len(), 1);
}

#[tokio::test]
async fn a_slow_website_does_not_bunch_the_looks() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.now += TimeDelta::minutes(15);
    let clock = Arc::new(Mutex::new(t.now));
    let hands = Arc::clone(&clock);
    t.site.reset().await;
    Mock::given(method("GET"))
        .respond_with(move |_: &Request| {
            *hands.lock().unwrap() += TimeDelta::minutes(2);
            page("<p>On sale</p>")
        })
        .mount(&t.site)
        .await;
    t.watches.tick(|| *clock.lock().unwrap()).await;
    let health = t.watches.status("w1").await.unwrap().health;
    let after = *clock.lock().unwrap();
    assert_eq!(after, t.now + TimeDelta::minutes(2), "one look");
    assert_eq!(health.next_look_at, Some(after + TimeDelta::seconds(30)));
}

// Prevents: a page that was asked for before a watch was stopped and started
// again, taken for a look of the new one.
#[tokio::test]
async fn a_look_that_was_under_way_is_not_the_new_watchs() {
    let mut t = Try::new().await;
    let slow = page("<p>Sold out</p>").set_delay(Duration::from_secs(1));
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.now += TimeDelta::seconds(30);
    t.answers(slow).await;
    let started_again = async {
        while t.requests().await == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        t.watches.unwatch("w1", t.now).await.unwrap();
        t.shows("<p>On sale</p>").await;
        t.watch(json!({})).await.unwrap()
    };
    let (_, started) = tokio::join!(t.watches.tick(|| t.now), started_again);
    assert_eq!(started.snapshot.beginning, "On sale");
    let now = t.watches.status("w1").await.unwrap();
    assert_eq!(now.snapshot.beginning, "On sale");
}

/// A message to `state` or from it takes 16 MiB. A write carries a watch twice,
/// as it was and as it is, and several of the longest don't fit into one.
// Prevents: long watches that are stored and can't be read back at the start.
#[tokio::test]
async fn the_longest_watches_fit_into_state() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    let stored = t.watches.bus.state.watches.lock().unwrap()["w1"].clone();
    let mut watch: Watch = serde_json::from_value(stored).unwrap();
    // A quotation mark takes two bytes in JSON.
    let page = vec!["\"".repeat(MAX_TEXT_BYTES)];
    (watch.told, watch.seen) = (page.clone(), Some(page));
    let restless = (0..600).map(|n| format!("{n:03}{}", "😀".repeat(497)));
    watch.restless.remember(restless.collect(), &[]);
    let bytes = serde_json::to_vec(&watch).unwrap().len();
    assert!(bytes > 4 * MAX_TEXT_BYTES + 900_000, "{bytes}");
    assert!(bytes < 3_000_000, "{bytes}");

    let ids: Vec<String> = (1..8).map(|n| format!("w{n}")).collect();
    for id in ids.iter().chain(&ids[..1]) {
        watch.spec.watch_id.clone_from(id);
        watch.ids += 1;
        t.watches.bus.store.save(&watch).await.unwrap();
    }
    t.restart().await;
    for id in &ids {
        assert!(t.watches.status(id).await.is_ok(), "{id}");
    }
}
