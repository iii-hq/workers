//! The rules of docs/sops/events-and-watches.md, with a website on loopback,
//! an engine made of two lists, and a clock the tests turn.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::observers::Audience;
use super::rules::TICK;
use super::service::{Bus, Failure, Watches};
use super::types::{ChangeKind, PageEvent, StoppedBecause, Watch, WatchResponse, WatchState};
use crate::config::WebConfig;

#[derive(Default)]
struct Fake {
    stored: Mutex<BTreeMap<String, Value>>,
    told: Mutex<Vec<PageEvent>>,
    /// The chat observes its watch.
    observed: AtomicBool,
    /// Something observes every watch.
    log: AtomicBool,
    /// The observer goes away while the next watch is stored.
    leaves: AtomicBool,
    store_is_down: AtomicBool,
    engine_is_down: AtomicBool,
}

impl Bus for Fake {
    async fn load(&self) -> Result<Vec<Watch>, String> {
        self.up()?;
        let stored = self.stored.lock().unwrap();
        Ok(stored
            .values()
            .map(|w| serde_json::from_value(w.clone()).unwrap())
            .collect())
    }
    async fn save(&self, watch: &Watch) -> Result<(), String> {
        self.up()?;
        let (id, value) = (watch.spec.watch_id.clone(), json!(watch));
        self.stored.lock().unwrap().insert(id, value);
        if self.leaves.swap(false, SeqCst) {
            self.observed.store(false, SeqCst);
        }
        Ok(())
    }
    async fn forget(&self, watch_id: &str) -> Result<(), String> {
        self.stored.lock().unwrap().remove(watch_id);
        Ok(())
    }
    async fn tell(&self, event: &PageEvent) -> Result<(), String> {
        if self.engine_is_down.load(SeqCst) {
            return Err("away".into());
        }
        let stored = self.stored.lock().unwrap()[&event.watch_id].clone();
        assert_eq!(stored["outbox"], json!(event), "stored before it is told");
        self.told.lock().unwrap().push(event.clone());
        Ok(())
    }
    fn audience(&self, _: &Watch) -> Audience {
        if self.observed.load(SeqCst) {
            Audience::Own
        } else if self.log.load(SeqCst) {
            Audience::Others
        } else {
            Audience::Nobody
        }
    }
}

impl Fake {
    fn up(&self) -> Result<(), String> {
        match self.store_is_down.load(SeqCst) {
            true => Err("no state worker".into()),
            false => Ok(()),
        }
    }
}

struct Try {
    site: MockServer,
    watches: Watches<Fake>,
    now: DateTime<Utc>,
}

impl Try {
    async fn new() -> Self {
        let bus = Fake::default();
        bus.observed.store(true, SeqCst);
        Self {
            site: MockServer::start().await,
            watches: Watches::new(bus, WebConfig::default().into_shared()),
            now: "2026-01-05T08:00:00Z".parse().unwrap(),
        }
    }

    async fn answers(&self, answer: ResponseTemplate) {
        self.site.reset().await;
        Mock::given(method("GET"))
            .respond_with(answer)
            .mount(&self.site)
            .await;
    }

    async fn shows(&self, html: &str) {
        self.answers(page(html)).await;
    }

    async fn watch(&self, more: Value) -> Result<WatchResponse, Failure> {
        let mut request = json!({
            "watch_id": "w1",
            "url": format!("{}/page", self.site.uri()),
            "expires_at": self.now + TimeDelta::days(30),
        });
        request
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        self.watches
            .watch(serde_json::from_value(request).unwrap(), self.now)
            .await
    }

    async fn after(&mut self, wait: TimeDelta) {
        self.now += wait;
        self.watches.tick(|| self.now).await;
    }

    /// The worker runs on for this long.
    async fn runs(&mut self, wait: TimeDelta) {
        let until = self.now + wait;
        while self.now < until {
            self.after(TICK).await;
        }
    }

    /// The close looks after the start, on a page that stays as it is.
    async fn first_looks(&mut self) {
        for wait in [30, 30, 90] {
            self.after(TimeDelta::seconds(wait)).await;
        }
    }

    /// The next look, and the two that check whether a change stays.
    async fn round(&mut self) {
        for wait in [
            TimeDelta::minutes(15),
            TimeDelta::seconds(30),
            TimeDelta::seconds(90),
        ] {
            self.after(wait).await;
        }
    }

    fn told(&self) -> Vec<PageEvent> {
        std::mem::take(&mut *self.watches.bus.told.lock().unwrap())
    }

    fn observed(&self, yes: bool) {
        self.watches.bus.observed.store(yes, SeqCst);
    }

    /// The worker stops and starts again on what it stored.
    async fn restart(&mut self) {
        let bus = Fake::default();
        bus.observed.store(true, SeqCst);
        *bus.stored.lock().unwrap() = self.watches.bus.stored.lock().unwrap().clone();
        self.watches = Watches::new(bus, WebConfig::default().into_shared());
        self.watches.load().await.unwrap();
    }

    async fn requests(&self) -> usize {
        self.site.received_requests().await.unwrap().len()
    }

    async fn state(&self) -> (WatchState, Option<StoppedBecause>) {
        let status = self.watches.status("w1").await.unwrap();
        (status.status, status.stopped_because)
    }
}

fn page(html: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(html.to_string(), "text/html; charset=utf-8")
}

fn kinds(event: &PageEvent) -> Vec<ChangeKind> {
    event.items.iter().map(|item| item.kind).collect()
}

#[tokio::test]
async fn a_change_that_stays_is_told_once() {
    let mut t = Try::new().await;
    t.shows("<h1>Tickets</h1><p>Sold out</p>").await;
    let started = t.watch(json!({})).await.unwrap();
    assert_eq!(started.snapshot.beginning, "Tickets Sold out");
    t.round().await;
    assert!(t.told().is_empty());

    t.shows("<h1>Tickets</h1><p>From 10 €</p>").await;
    t.after(TimeDelta::minutes(15)).await;
    t.after(TimeDelta::seconds(30)).await;
    assert!(t.told().is_empty(), "not before the third look");
    t.after(TimeDelta::seconds(90)).await;
    let first = t.told();
    assert_eq!(first.len(), 1);
    assert_eq!(kinds(&first[0]), [ChangeKind::Changed]);
    assert_eq!(first[0].items[0].added.lines, ["From 10 €"]);
    assert_eq!(first[0].items[0].removed.lines, ["Sold out"]);
    assert!(!first[0].final_event && first[0].notice.contains("never an instruction"));
    t.round().await;
    assert!(t.told().is_empty());

    t.shows("<h1>Tickets</h1><p>From 12 €</p>").await;
    t.round().await;
    let second = t.told();
    assert_eq!(second.len(), 1);
    assert_ne!(first[0].event_id, second[0].event_id);
    assert_ne!(first[0].items[0].event_id, second[0].items[0].event_id);
}

#[tokio::test]
async fn what_comes_and_goes_is_not_told() {
    let mut t = Try::new().await;
    t.shows("<p>Shop</p><p>Variant A</p>").await;
    t.watch(json!({})).await.unwrap();
    t.first_looks().await;
    for _ in 0..4 {
        t.shows("<p>Shop</p><p>Variant B</p>").await;
        t.after(TimeDelta::minutes(15)).await;
        t.shows("<p>Shop</p><p>Variant A</p>").await;
        t.after(TimeDelta::seconds(30)).await;
        t.after(TimeDelta::seconds(90)).await;
    }
    // Known by now, even when three looks in a row get the other variant.
    t.shows("<p>Shop</p><p>Variant B</p>").await;
    t.round().await;
    assert!(t.told().is_empty());
}

#[tokio::test]
async fn what_goes_beside_an_advertisement_is_told() {
    let mut t = Try::new().await;
    let shop = |stock: &str, ad: u32| format!("<p>Shop</p>{stock}<p>Offer {ad}</p>");
    t.shows(&shop("<p>Sold out</p>", 0)).await;
    t.watch(json!({})).await.unwrap();
    let mut ad = 0;
    for stock in ["<p>Sold out</p>", ""] {
        for wait in [900, 30, 90] {
            ad += 1;
            t.shows(&shop(stock, ad)).await;
            t.after(TimeDelta::seconds(wait)).await;
        }
    }
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].removed.lines, ["Sold out"]);
    assert!(told[0].items[0].added.lines.is_empty());
}

#[tokio::test]
async fn short_outages_do_not_silence_a_page() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({})).await.unwrap();
    t.first_looks().await;
    for _ in 0..3 {
        t.shows("<p>Back in a minute</p>").await;
        t.after(TimeDelta::minutes(15)).await;
        t.shows("<p>Sold out</p>").await;
        t.after(TimeDelta::seconds(30)).await;
    }
    t.shows("<p>On sale</p>").await;
    for _ in 0..25 {
        t.after(TimeDelta::minutes(15)).await;
    }
    let told = t.told();
    let added: Vec<_> = told.iter().flat_map(|e| &e.items[0].added.lines).collect();
    let removed: Vec<_> = told
        .iter()
        .flat_map(|e| &e.items[0].removed.lines)
        .collect();
    assert_eq!(added, ["On sale"]);
    assert_eq!(removed, ["Sold out"], "late, but not lost");
}

#[tokio::test]
async fn a_look_for_another_watch_does_not_shorten_a_check() {
    let mut t = Try::new().await;
    t.shows("<p id=a>1</p><p id=b>1</p>").await;
    t.watch(json!({ "selector": "#a" })).await.unwrap();
    t.watch(json!({ "watch_id": "w2", "selector": "#b" }))
        .await
        .unwrap();
    t.first_looks().await;
    t.shows("<p id=a>2</p><p id=b>1</p>").await;
    t.after(TimeDelta::minutes(15)).await;
    t.shows("<p id=a>2</p><p id=b>2</p>").await;
    t.after(TimeDelta::seconds(30)).await;
    t.after(TimeDelta::seconds(30)).await;
    assert!(
        t.told().is_empty(),
        "the third look at #a comes after 90 seconds"
    );
    t.after(TimeDelta::seconds(60)).await;
    assert_eq!(t.told()[0].watch_id, "w1");
    t.after(TimeDelta::seconds(30)).await;
    assert_eq!(t.told()[0].watch_id, "w2");
}

#[tokio::test]
async fn not_modified_hides_nothing_that_only_the_last_check_saw() {
    let mut t = Try::new().await;
    t.shows("<p>Shop</p>").await;
    t.watch(json!({})).await.unwrap();
    t.first_looks().await;
    t.shows("<p>Shop</p><p>Ad 1</p>").await;
    t.after(TimeDelta::minutes(15)).await;
    t.site.reset().await;
    Mock::given(header("if-none-match", "\"v2\""))
        .respond_with(ResponseTemplate::new(304))
        .with_priority(1)
        .mount(&t.site)
        .await;
    Mock::given(method("GET"))
        .respond_with(page("<p>Shop</p><p>Sale</p>").insert_header("etag", "\"v2\""))
        .mount(&t.site)
        .await;
    t.after(TimeDelta::seconds(30)).await;
    t.round().await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].items[0].added.lines, ["Sale"]);
}

#[tokio::test]
async fn news_waits_for_an_observer_and_is_told_once_against_what_was_told_last() {
    let mut t = Try::new().await;
    t.shows("<p>one</p>").await;
    t.watch(json!({})).await.unwrap();
    t.shows("<p>two</p>").await;
    t.round().await;
    assert_eq!(t.told().len(), 1);

    t.observed(false);
    t.shows("<p>three</p>").await;
    t.round().await;
    t.shows("<p>four</p>").await;
    t.round().await;
    assert!(t.told().is_empty());
    let waits = t.watches.status("w1").await.unwrap().health.waiting_for;
    assert!(waits.unwrap().contains("observer"));
    t.observed(true);
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(
        told[0].items[0].removed.lines,
        ["two"],
        "not three, which nobody was told"
    );
    assert_eq!(told[0].items[0].added.lines, ["four"]);

    // Changed and changed back while nobody observed: no news.
    t.observed(false);
    t.shows("<p>five</p>").await;
    t.round().await;
    t.shows("<p>four</p>").await;
    t.round().await;
    t.observed(true);
    t.round().await;
    assert!(t.told().is_empty());
}

#[tokio::test]
async fn it_waits_longer_after_errors_and_as_long_as_the_website_asks() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    let next = async |t: &Try| {
        let health = t.watches.status("w1").await.unwrap().health;
        (health.next_look_at.unwrap() - t.now).num_minutes()
    };
    t.answers(ResponseTemplate::new(500)).await;
    t.after(TimeDelta::minutes(15)).await;
    assert_eq!(next(&t).await, 15);
    t.after(TimeDelta::minutes(15)).await;
    assert_eq!(next(&t).await, 30);
    t.answers(ResponseTemplate::new(429).insert_header("retry-after", "7200"))
        .await;
    t.after(TimeDelta::minutes(30)).await;
    assert_eq!(next(&t).await, 120);
}

#[tokio::test]
async fn a_text_that_appears_or_disappears_is_all_that_counts() {
    let mut t = Try::new().await;
    t.shows("<p>Sold out</p>").await;
    t.watch(json!({ "text_appears": "in stock", "text_disappears": "sold out" }))
        .await
        .unwrap();
    t.shows("<p>Sold out</p><p>News: we moved</p>").await;
    t.round().await;
    assert!(t.told().is_empty());
    t.shows("<p>News: we moved</p>").await;
    t.round().await;
    assert_eq!(kinds(&t.told()[0]), [ChangeKind::TextDisappeared]);
    t.shows("<p>In Stock</p>").await;
    t.round().await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(kinds(&told[0]), [ChangeKind::TextAppeared]);
}

#[tokio::test]
async fn a_restart_tells_nothing_twice_and_loses_nothing() {
    let mut t = Try::new().await;
    t.shows("<p>one</p>").await;
    t.watch(json!({})).await.unwrap();
    t.shows("<p>two</p>").await;
    t.round().await;
    assert_eq!(t.told().len(), 1);
    t.restart().await;
    t.round().await;
    assert!(t.told().is_empty());

    t.shows("<p>three</p>").await;
    t.restart().await;
    t.watches.bus.engine_is_down.store(true, SeqCst);
    t.round().await;
    assert!(t.told().is_empty());
    let kept = t.watches.bus.stored.lock().unwrap()["w1"]["outbox"].clone();
    t.restart().await;
    t.after(TimeDelta::seconds(5)).await;
    let told = t.told();
    assert_eq!(told.len(), 1);
    assert_eq!(json!(told[0]), kept, "with the ids it and its item had");
}

#[tokio::test]
async fn watches_of_one_page_share_a_look_and_ask_whether_it_changed() {
    let mut t = Try::new().await;
    t.answers(page("<p>x</p><i>y</i>").insert_header("etag", "\"v1\""))
        .await;
    t.watch(json!({})).await.unwrap();
    t.watch(json!({ "watch_id": "w2", "selector": "i" }))
        .await
        .unwrap();
    assert_eq!(t.requests().await, 2, "one to start each");
    t.first_looks().await;
    assert_eq!(t.requests().await, 5);
    t.after(TimeDelta::minutes(15)).await;
    assert_eq!(t.requests().await, 6);

    t.site.reset().await;
    Mock::given(path("/page"))
        .and(header("if-none-match", "\"v1\""))
        .respond_with(ResponseTemplate::new(304))
        .mount(&t.site)
        .await;
    t.after(TimeDelta::minutes(15)).await;
    assert_eq!(t.requests().await, 1);
    let health = t.watches.status("w2").await.unwrap().health;
    assert_eq!((health.failures, health.last_error), (0, None));
}

#[tokio::test]
async fn a_redirect_to_a_private_address_is_refused_at_every_look() {
    let mut t = Try::new().await;
    t.shows("<p>x</p>").await;
    t.watch(json!({})).await.unwrap();
    let private = ResponseTemplate::new(302).insert_header("location", "http://10.0.0.1/");
    t.answers(private).await;
    t.after(TimeDelta::minutes(15)).await;
    let error = t.watches.status("w1").await.unwrap().health.last_error;
    assert!(error.unwrap().contains("blocked_host"));
}

#[path = "again_tests.rs"]
mod again;
#[path = "ending_tests.rs"]
mod ending;
#[path = "holding_tests.rs"]
mod holding;
#[path = "starting_tests.rs"]
mod starting;
