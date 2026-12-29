//! When a watch starts, and what it refuses.

use std::sync::atomic::Ordering::SeqCst;

use chrono::TimeDelta;
use serde_json::json;
use wiremock::ResponseTemplate;

use super::super::service::Failure;
use super::super::types::ChangeKind;
use super::{Try, kinds, page};

/// Seconds before each of the close looks after the start.
const FIRST: [i64; 3] = [30, 30, 90];
/// Before the next look of a watch that has done those, and its checks.
const NEXT: [i64; 3] = [900, 30, 90];

/// Look after each of `waits`. `html` gets a number that is new at every look.
async fn looks(t: &mut Try, waits: &[i64], html: impl Fn(i64) -> String) {
    for wait in waits.iter().map(|wait| TimeDelta::seconds(*wait)) {
        t.shows(&html((t.now + wait).timestamp())).await;
        t.after(wait).await;
    }
}

fn countdown(n: i64) -> String {
    format!("<p>Shop</p><p>Starts in {n}</p>")
}

#[tokio::test]
async fn it_does_not_start_on_a_page_it_cannot_read() {
    let t = Try::new().await;
    let private = ResponseTemplate::new(302).insert_header("location", "http://169.254.169.254/");
    for (answer, more, why) in [
        (ResponseTemplate::new(404), json!({}), "404"),
        (ResponseTemplate::new(503), json!({}), "503"),
        (page("<div id=root></div>"), json!({}), "scripts"),
        (
            page("<p>x</p>"),
            json!({ "selector": "#price" }),
            "selector",
        ),
        (private, json!({}), "blocked_host"),
    ] {
        t.answers(answer).await;
        match t.watch(more).await {
            Err(Failure::Unreadable(error)) => assert!(error.contains(why), "{error}"),
            other => panic!("{why}: {other:?}"),
        }
    }
    assert!(t.watches.bus.state.watches.lock().unwrap().is_empty());
    assert_eq!(t.watches.status("w1").await.unwrap_err(), Failure::NotFound);
}

#[tokio::test]
async fn a_request_is_checked_before_any_look() {
    let t = Try::new().await;
    let soon = t.now + TimeDelta::hours(1);
    for wrong in [
        json!({ "watch_id": "" }),
        json!({ "watch_id": "a b" }),
        json!({ "url": "ftp://site.test/" }),
        json!({ "url": "https://ada:secret@site.test/" }),
        json!({ "selector": "main > p" }),
        json!({ "ignore": ["a b"] }),
        json!({ "text_appears": " " }),
        json!({ "text_appears": "x", "text_disappears": "x" }),
        json!({ "every_minutes": 4 }),
        json!({ "expires_at": t.now }),
        json!({ "expires_at": t.now + TimeDelta::days(91) }),
    ] {
        let answer = t.watch(wrong.clone()).await;
        assert!(
            matches!(answer, Err(Failure::Invalid(_))),
            "{wrong}: {answer:?}"
        );
    }
    let past = t.watch(json!({ "expires_at": t.now })).await.unwrap_err();
    assert!(past.to_string().ends_with("it is 2026-01-05T08:00:00Z now"));
    assert_eq!(t.requests().await, 0);
    t.shows("<p>x</p>").await;
    t.watch(json!({ "expires_at": soon, "selector": "p", "every_minutes": 5 }))
        .await
        .unwrap();
}

#[tokio::test]
async fn an_id_is_one_page() {
    let t = Try::new().await;
    t.shows("<p>x</p>").await;
    let first = t.watch(json!({})).await.unwrap();
    let again = t.watch(json!({})).await.unwrap();
    assert_eq!(first.expires_at, again.expires_at);
    assert_eq!(t.requests().await, 1, "the running watch, without a look");
    let other = t.watch(json!({ "selector": "p" })).await;
    assert_eq!(other.unwrap_err(), Failure::Conflict);
}

// Prevents: a watch that seems to run and is gone after a restart.
#[tokio::test]
async fn without_the_state_worker_nothing_starts() {
    let t = Try::new().await;
    t.shows("<p>x</p>").await;
    let state = t.watches.bus.state.clone();
    for (problem, why) in [
        (&state.down, "not running, or older than 0.21.5"),
        (&state.old, "not running, or older than 0.21.5"),
        (&state.refuses, "no namespace of its own"),
    ] {
        problem.store(true, SeqCst);
        let refused = t.watch(json!({})).await.unwrap_err();
        assert!(matches!(refused, Failure::Store(_)), "{refused}");
        assert!(refused.to_string().contains(why), "{refused}");
        problem.store(false, SeqCst);
    }
    assert!(state.watches.lock().unwrap().is_empty());
    t.watch(json!({})).await.unwrap();
}

#[tokio::test]
async fn a_line_that_a_countdown_replaces_is_told() {
    let mut t = Try::new().await;
    t.shows("<p>Shop</p><p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.first_looks().await;
    assert!(t.told().is_empty());
    looks(&mut t, &NEXT, countdown).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].removed.lines, ["Sold out"]);
    assert!(told[0].items[0].added.lines.is_empty());
    looks(&mut t, &NEXT, countdown).await;
    assert!(t.told().is_empty(), "once");
}

#[tokio::test]
async fn a_line_that_rotates_from_the_start_is_no_news_and_hides_none() {
    let mut t = Try::new().await;
    let shop = |n: i64, stock: &str| format!("<p>Shop</p><p>Offer {n}</p><p>{stock}</p>");
    t.shows(&shop(0, "Sold out")).await;
    t.watch(json!({})).await.unwrap();
    for waits in [FIRST, NEXT] {
        looks(&mut t, &waits, |n| shop(n, "Sold out")).await;
        assert!(t.told().is_empty());
    }
    looks(&mut t, &NEXT, |n| shop(n, &format!("Starts in {n}"))).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].removed.lines, ["Sold out"]);
    assert!(told[0].items[0].added.lines.is_empty());
}

#[tokio::test]
async fn a_change_during_the_first_looks_is_told_once() {
    let on_sale = |_: i64| "<p>Shop</p><p>On sale</p>".to_string();
    // How many of the first looks still see the old page. A countdown before
    // the first of them could as well be a line that rotates.
    for (before, counts_down) in [(0, false), (1, false), (2, false), (1, true), (2, true)] {
        let changed = |n: i64| {
            if counts_down {
                countdown(n)
            } else {
                on_sale(n)
            }
        };
        let mut t = Try::new().await;
        t.shows("<p>Shop</p><p>Sold out</p>").await;
        t.watch(json!({})).await.unwrap();
        let (old, new) = FIRST.split_at(before);
        looks(&mut t, old, |_| "<p>Shop</p><p>Sold out</p>".into()).await;
        looks(&mut t, new, changed).await;
        let mut told = t.told();
        let all_saw_it = usize::from(before == 0);
        assert_eq!(told.len(), all_saw_it, "{before} {counts_down}");
        looks(&mut t, &NEXT, changed).await;
        told.extend(t.told());
        assert_eq!(told.len(), 1, "{before} {counts_down}");
        let item = &told[0].items[0];
        assert_eq!(item.removed.lines, ["Sold out"]);
        assert_eq!(item.added.lines.is_empty(), counts_down);
    }
}

#[tokio::test]
async fn a_line_that_one_of_the_first_looks_had_too_many_hides_nothing() {
    let (plain, more) = (
        "<p>Shop</p><p>Foot</p>",
        "<p>Shop</p><p>Offer</p><p>Foot</p>",
    );
    for with_more in 0..FIRST.len() {
        let mut t = Try::new().await;
        t.shows("<p>Shop</p><p>Sold out</p><p>Foot</p>").await;
        t.watch(json!({})).await.unwrap();
        for (look, wait) in FIRST.into_iter().enumerate() {
            t.shows(if look == with_more { more } else { plain }).await;
            t.after(TimeDelta::seconds(wait)).await;
        }
        let told = t.told();
        assert_eq!(told.len(), 1, "{with_more}");
        assert_eq!(told[0].items[0].removed.lines, ["Sold out"]);
        assert!(told[0].items[0].added.lines.is_empty());
    }
}

#[tokio::test]
async fn a_change_during_the_first_looks_does_not_name_a_line_that_rotates() {
    let mut t = Try::new().await;
    let shop = |n: i64, stock: &str| format!("<p>Offer {n}</p><p>Stock</p><p>{stock}</p>");
    t.shows(&shop(0, "Sold out")).await;
    t.watch(json!({})).await.unwrap();
    looks(&mut t, &FIRST, |n| shop(n, "On sale")).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].removed.lines, ["Sold out"]);
    assert_eq!(told[0].items[0].added.lines, ["On sale"]);
}

#[tokio::test]
async fn first_looks_that_were_interrupted_are_done_again() {
    let shop = |n: i64| format!("<p>Shop</p><p>Offer {n}</p><p>Sold out</p>");
    // `None`: the worker starts again.
    for interruption in [Some(500_u16), Some(403), Some(404), None] {
        let mut t = Try::new().await;
        t.shows(&shop(0)).await;
        t.watch(json!({})).await.unwrap();
        looks(&mut t, &[30], shop).await;
        if let Some(status) = interruption {
            t.answers(ResponseTemplate::new(status)).await;
            t.after(TimeDelta::seconds(30)).await;
        } else {
            t.restart().await;
        }
        looks(&mut t, &NEXT, shop).await;
        assert!(t.told().is_empty(), "the offer rotates: {interruption:?}");
        looks(&mut t, &NEXT, countdown).await;
        let told = t.told();
        assert_eq!(told.len(), 1, "{interruption:?}");
        assert_eq!(told[0].items[0].removed.lines, ["Sold out"]);
    }
}

#[tokio::test]
async fn a_look_for_another_watch_does_not_shorten_the_first_looks() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    t.first_looks().await;
    t.after(TimeDelta::seconds(890)).await;
    let first = t.now + TimeDelta::seconds(30);
    let started = t.watch(json!({ "watch_id": "w2" })).await.unwrap();
    assert_eq!(started.health.next_look_at, Some(first));
    assert!(started.health.waiting_for.unwrap().contains("first looks"));
    t.after(TimeDelta::seconds(10)).await;
    assert_eq!(t.requests().await, 6, "w1 looked again");
    let health = t.watches.status("w2").await.unwrap().health;
    assert_eq!(health.next_look_at, Some(first));
}

#[tokio::test]
async fn a_text_that_goes_right_after_the_start_is_told_beside_one_that_flickers() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({ "text_appears": "in stock", "text_disappears": "sold out" }))
        .await
        .unwrap();
    for (wait, html) in [
        (30, "<p>In stock</p>"),
        (30, "<p>Ask us</p>"),
        (90, "<p>In stock</p>"),
    ] {
        t.shows(html).await;
        t.after(TimeDelta::seconds(wait)).await;
    }
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(kinds(&told[0]), [ChangeKind::TextDisappeared]);
}
