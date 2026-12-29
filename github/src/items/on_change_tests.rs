//! What an observer of `github::items::on-change` hears, and what its looks
//! cost beside a list. `tests/items_on_change.rs` has it on an engine.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::Instant;

use super::again_tests::{FAR, far_is};
use super::can_tests::item;
use super::change::Change;
use super::format::Kind;
use super::list::list;
use super::looks::Looks;
use super::on_change::{At, By, Checks, ItemsChanged, OnChangeArgs, gather};
use super::read_tests::PULL;
use super::seen;
use super::tests::{TWO_MINUTES, later, listed, plenty, reset, spent};
use crate::config::Config;
use crate::reads::demo::{Day, asked};
use crate::reads::item::{self, Asks};

/// How often it looks at a list. At what was closed, half as often.
pub(super) const PACE: Duration = Duration::from_secs(120);

pub(super) fn args(places: Value, kinds: Value) -> OnChangeArgs {
    asked(json!({ "places": places, "kinds": kinds }))
}

pub(super) fn shop(kind: &str) -> OnChangeArgs {
    let shop = json!([{ "host": "github.com", "scope": "acme/shop" }]);
    args(shop, json!([kind]))
}

/// What a round told, and how long it waits for the next.
pub(super) async fn round(
    looks: &mut Looks,
    cfg: &Config,
    args: &[OnChangeArgs],
) -> (Vec<ItemsChanged>, Duration) {
    let (told, mut events) = unbounded_channel();
    let wait = looks
        .round(&Arc::new(cfg.clone()), args, &told, false)
        .await;
    let events = std::iter::from_fn(|| events.try_recv().ok());
    (events.collect(), wait)
}

/// The ids of what a look brought.
pub(super) async fn look(looks: &mut Looks, day: &Day, args: &[OnChangeArgs]) -> Vec<String> {
    let (events, _) = round(looks, &day.cfg, args).await;
    assert!(events.iter().all(|e| e.by == By::Service));
    events.into_iter().flat_map(|e| e.items).collect()
}

#[test]
fn an_observer_gets_the_places_and_kinds_it_chose() {
    let event = |items: Value, scope: &str| -> ItemsChanged {
        asked(
            json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "items": items, "by": "worker",
            "places": [{ "host": "github.com", "scope": scope }] }),
        )
    };
    let pull = event(json!([PULL]), "acme/shop");
    assert!(shop("pull_request").wants(&pull) && !shop("issue").wants(&pull));
    assert!(OnChangeArgs::default().wants(&pull));
    let elsewhere = event(json!(["issue:github.com/acme/docs#1"]), "acme/docs");
    assert!(!shop("issue").wants(&elsewhere));
    let other_case = event(json!([PULL]), "Acme/Shop");
    assert!(shop("pull_request").wants(&other_case));
    // Which one it was is not known: it may be any of the repository.
    assert!(shop("issue").wants(&event(json!([]), "acme/shop")));
    let mut nowhere = event(json!([]), "acme/shop");
    nowhere.places = Vec::<At>::new();
    assert!(shop("issue").wants(&nowhere));
}

/// Whoever has items open and no list hears of those alone.
#[test]
fn an_observer_of_an_item_hears_of_no_list() {
    let event = |items: Value, places: Value| -> ItemsChanged {
        asked(
            json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "items": items, "by": "service",
            "places": places }),
        )
    };
    let shop = json!([{ "host": "github.com", "scope": "acme/shop" }]);
    let other = event(
        json!(["pull_request:github.com/acme/shop#470"]),
        shop.clone(),
    );
    let own = event(json!([PULL]), shop.clone());
    let open: OnChangeArgs = asked(json!({ "ids": [PULL] }));
    assert!(open.wants(&own) && !open.wants(&other) && !open.has_lists());
    for more in [
        json!({ "places": shop }),
        json!({ "kinds": ["pull_request"] }),
    ] {
        let mut both = more;
        both["ids"] = json!(["issue:github.com/acme/docs#1"]);
        let both: OnChangeArgs = asked(both);
        assert!(both.wants(&own) && both.wants(&other) && both.has_lists());
        // What is only for those who have it open.
        assert!(!both.has_open(&own));
    }
    let none: OnChangeArgs = asked(json!({ "ids": [] }));
    assert!(!none.wants(&own) && !none.has_lists());
}

#[tokio::test]
async fn no_list_is_asked_for_when_only_items_are_open() {
    let day = Day::new().await;
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    let before = spent(&day);
    let open: [OnChangeArgs; 1] = [asked(json!({ "ids": [PULL] }))];
    let mut looks = Looks::default();
    for _ in 0..3 {
        assert!(look(&mut looks, &day, &open).await.is_empty());
        later(PACE * 2).await;
    }
    assert_eq!(spent(&day), before);
}

#[tokio::test]
async fn a_look_tells_what_changed_since_the_last() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let args = [shop("pull_request"), shop("issue")];
    assert!(look(&mut looks, &day, &args).await.is_empty());
    later(PACE).await;
    assert!(look(&mut looks, &day, &args).await.is_empty());
    // On github.com one is commented on, one merged, and one closed.
    day.change(|state| {
        for item in state["items"].as_array_mut().unwrap() {
            match item["number"].as_u64() {
                Some(482) => item["updatedAt"] = json!("2026-12-18T17:25:59Z"),
                Some(463) => item["state"] = json!("MERGED"),
                Some(478) => item["state"] = json!("CLOSED"),
                _ => {}
            }
        }
    });
    assert!(
        look(&mut looks, &day, &args).await.is_empty(),
        "not asked before it is due"
    );
    later(PACE).await;
    let mut changed = look(&mut looks, &day, &args).await;
    changed.sort();
    assert_eq!(
        changed,
        [
            "issue:github.com/acme/shop#478",
            "pull_request:github.com/acme/shop#463",
            PULL,
        ]
    );
    later(PACE).await;
    assert!(look(&mut looks, &day, &args).await.is_empty(), "told once");
}

/// Somebody merges it on github.com.
fn merge(day: &Day, number: u64) {
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let pull = items.iter_mut().find(|i| i["number"] == number).unwrap();
        pull["state"] = json!("MERGED");
    });
}

/// The repositories of all observers are one question, and another one when a
/// page opens or closes. What happened before that is told all the same.
#[tokio::test]
async fn another_observer_costs_nobody_a_change() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let docs = args(docs, json!(["pull_request"]));
    let shop = shop("pull_request");
    let alone = std::slice::from_ref(&shop);
    assert!(look(&mut looks, &day, alone).await.is_empty());
    later(Duration::from_secs(60)).await;
    merge(&day, 463);
    later(Duration::from_secs(30)).await;
    // A second page opens. Of its own repository nothing is news yet.
    let both = [shop.clone(), docs];
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &both).await, [gone]);
    merge(&day, 474);
    later(TWO_MINUTES).await;
    // And closes again.
    let gone = "pull_request:github.com/acme/shop#474";
    assert_eq!(look(&mut looks, &day, alone).await, [gone]);
}

/// More are open than one page has. An older one that is closed is told, also
/// when it was pushed off the page by what somebody else observes.
#[tokio::test]
async fn an_old_one_that_is_closed_is_told_behind_a_full_page() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let both = [shop("pull_request"), args(docs, json!(["pull_request"]))];
    assert!(look(&mut looks, &day, &both[..1]).await.is_empty());
    let close = |number: u64| {
        day.change(|state| {
            let items = state["items"].as_array_mut().unwrap();
            let pull = items.iter_mut().find(|i| i["number"] == number).unwrap();
            pull["state"] = json!("CLOSED");
        });
    };
    close(470);
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let mut pull = items.iter().find(|i| i["number"] == 58).unwrap().clone();
        pull["updatedAt"] = json!("2026-12-18T17:20:00Z");
        items.extend((0..120).map(|n| {
            let mut pull = pull.clone();
            pull["number"] = json!(2000 + n);
            pull
        }));
    });
    later(Duration::from_secs(30)).await;
    let gone = "pull_request:github.com/acme/shop#470";
    assert_eq!(look(&mut looks, &day, &both).await, [gone]);
    // From now on it was never on the page.
    close(463);
    later(PACE * 2).await;
    let before = spent(&day);
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &both).await, [gone]);
    assert_eq!(spent(&day), (before.0 + 2, before.1 + 2));
    later(PACE * 2).await;
    assert!(look(&mut looks, &day, &both).await.is_empty(), "told once");
}

/// A server is silent, and the round is not over: what happened on github.com
/// is told already.
#[tokio::test]
async fn a_host_that_is_silent_keeps_back_no_news_of_another() {
    let mut day = Day::new().await;
    day.cfg.allowed_hosts = vec![FAR.into()];
    let mut looks = Looks::default();
    let args = [args(Value::Null, json!(["pull_request"]))];
    assert!(look(&mut looks, &day, &args).await.is_empty());
    merge(&day, 477);
    far_is(&day, "waits");
    later(PACE).await;
    let (told, mut events) = unbounded_channel();
    let cfg = Arc::new(day.cfg.clone());
    let mut round = Box::pin(looks.round(&cfg, &args, &told, false));
    let event = tokio::select! {
        biased;
        _ = &mut round => panic!("it waited for the other host"),
        event = events.recv() => event.unwrap(),
    };
    assert_eq!(event.items, ["pull_request:github.com/acme/shop#477"]);
    far_is(&day, "down");
    round.await;
}

/// gh cannot say for a while which host its own is. What is known of it stays.
#[tokio::test]
async fn while_nobody_is_signed_in_nothing_is_forgotten() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    assert!(look(&mut looks, &day, &shop).await.is_empty());
    merge(&day, 463);
    let nobody = Config {
        gh_executable: "/usr/bin/false".into(),
        token: String::new(),
        ..day.cfg.clone()
    };
    later(PACE).await;
    let (events, wait) = round(&mut looks, &nobody, &shop).await;
    assert!(is_again(&events), "{events:?}");
    assert!(wait <= Duration::from_secs(60), "{wait:?}");
    later(Duration::from_secs(60)).await;
    assert!(round(&mut looks, &nobody, &shop).await.0.is_empty(), "once");
    later(Duration::from_secs(60)).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events[..1]), "{events:?}");
    let ids: Vec<String> = events.into_iter().flat_map(|e| e.items).collect();
    assert_eq!(ids, ["pull_request:github.com/acme/shop#463"]);
}

/// The question that a look asks too.
fn whole_shop() -> Value {
    json!({ "kind": "pull_request", "places": ["acme/shop"], "limit": 100 })
}

/// One call that says no more than to read again.
fn is_again(events: &[ItemsChanged]) -> bool {
    matches!(events, [one] if one.items.is_empty() && one.by == By::Service)
}

/// GitHub stops answering and answers again: a page that has no timer hears of
/// both, once each, and shows the list as late in between.
#[tokio::test]
async fn a_list_hears_when_github_answers_again() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    let offline = json!("error connecting to api.github.com");
    let fails = |how: Value| day.change(|state| state["fails"] = how);
    assert!(round(&mut looks, &day.cfg, &shop).await.0.is_empty());
    for _ in 0..2 {
        fails(offline.clone());
        later(PACE).await;
        let (events, wait) = round(&mut looks, &day.cfg, &shop).await;
        assert!(is_again(&events), "{events:?}");
        assert_eq!(events[0].places[0].scope, "acme/shop");
        assert!(wait <= Duration::from_secs(60));
        let late = listed(&day, whole_shop()).await;
        assert!(late.unwrap().late.is_some());
        later(wait).await;
        assert!(round(&mut looks, &day.cfg, &shop).await.0.is_empty());
        fails(Value::Null);
        later(wait).await;
        let (events, _) = round(&mut looks, &day.cfg, &shop).await;
        assert!(is_again(&events), "{events:?}");
        later(PACE).await;
        assert!(round(&mut looks, &day.cfg, &shop).await.0.is_empty());
    }
}

/// The observer came while GitHub was silent already: nothing was ever read.
#[tokio::test]
async fn a_list_that_was_never_read_hears_it_too() {
    let day = Day::new().await;
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    let (events, wait) = round(&mut looks, &day.cfg, &shop).await;
    assert!(events.is_empty(), "its own read said so");
    day.change(|state| state["fails"] = Value::Null);
    later(wait).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
}

/// The last tenth of the hour is for what a person does.
#[tokio::test]
async fn a_look_at_a_list_leaves_the_last_tenth_alone() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    round(&mut looks, &day.cfg, &shop).await;
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 500, "resetAt": reset });
    });
    later(PACE).await;
    let (_, mut wait) = round(&mut looks, &day.cfg, &shop).await;
    let before = spent(&day);
    let (mut waited, mut told) = (Duration::ZERO, 0);
    while waited + wait < Duration::from_secs(39 * 60) {
        waited += wait;
        later(wait).await;
        let (events, next) = round(&mut looks, &day.cfg, &shop).await;
        (wait, told) = (next, told + events.len());
    }
    assert_eq!(spent(&day), before, "GitHub was asked");
    assert_eq!(told, 1, "that it waits");
    day.change(|state| state["rate"]["remaining"] = json!(4990));
    later(Duration::from_secs(41 * 60)).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
}

/// Nothing of these moves `updatedAt`, and no page asks by itself.
#[tokio::test]
async fn what_a_row_shows_is_told_also_when_github_moves_no_time() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    look(&mut looks, &day, &shop).await;
    for (field, value) in [
        ("conflicts", json!(true)),
        ("queue", json!(3)),
        ("queue", json!(2)),
        ("auto", json!("SQUASH")),
    ] {
        day.change(|state| item(state, 482)[field] = value.clone());
        later(PACE).await;
        let told = look(&mut looks, &day, &shop).await;
        assert_eq!(told, [PULL], "{field}: {value}");
        later(PACE).await;
        assert!(look(&mut looks, &day, &shop).await.is_empty(), "{field}");
    }
}

/// While checks run the one word of a row stays, and its numbers move. The
/// read that finds it is the one the list has.
#[tokio::test]
async fn the_checks_of_a_list_on_screen_are_told_while_they_run() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    let list = || async {
        let got = listed(&day, whole_shop()).await.unwrap();
        got.items[0].checks.clone().unwrap()
    };
    list().await;
    let at = |time: &str| {
        day.change(|state| {
            state["now"] = json!(format!("2026-12-18T{time}Z"));
            let checks = item(state, 482)["checks"].as_array_mut().unwrap();
            for (n, check) in checks.iter_mut().enumerate() {
                *check = json!({ "name": format!("Job {n}"), "run": 482_009, "seconds": 60 + 300 * n,
                    "startedAt": "2026-12-18T16:00:00Z", "conclusion": "SUCCESS" });
            }
        });
    };
    at("16:00:30");
    later(PACE).await;
    look(&mut looks, &day, &shop).await;
    let none = list().await;
    assert_eq!((none.passed, none.running), (0, 5));
    later(PACE).await;
    look(&mut looks, &day, &shop).await;
    at("16:02:00");
    later(PACE).await;
    let before = spent(&day).0;
    let mut ids = Vec::new();
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert_eq!(events[0].items, [PULL]);
    ids.extend(events.into_iter().map(|event| event.event_id));
    assert_eq!(spent(&day).0, before + 2, "the page and its checks");
    let one = list().await;
    assert_eq!((one.passed, one.running), (1, 4));
    assert_eq!(spent(&day).0, before + 2, "it is the same read");
    later(PACE).await;
    assert!(look(&mut looks, &day, &shop).await.is_empty(), "told once");
    // One more is done: another event, although nothing else of it moved.
    at("16:07:00");
    later(PACE).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert_eq!(events[0].items, [PULL]);
    ids.extend(events.into_iter().map(|event| event.event_id));
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
}

/// A list with a filter was read a moment before the look. It does not have the
/// change, so it is read again.
#[tokio::test]
async fn whoever_reads_again_does_not_get_what_was_before() {
    let day = Day::new().await;
    let cfg = Arc::new(day.cfg.clone());
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    look(&mut looks, &day, &shop).await;
    later(PACE - Duration::from_secs(30)).await;
    let filters = json!({ "labels": ["release 2.4"] });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
    let listed = || async {
        let got = list(&cfg, &asked(request.clone())).await.unwrap();
        got.items.iter().any(|item| item.label == "#470")
    };
    assert!(listed().await);
    merge(&day, 470);
    later(Duration::from_secs(30)).await;
    let gone = "pull_request:github.com/acme/shop#470";
    assert_eq!(look(&mut looks, &day, &shop).await, [gone]);
    assert!(!listed().await);
}

/// While GitHub does not answer, what is compared with stays.
#[tokio::test]
async fn a_look_that_fails_loses_nothing() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let shop = [shop("pull_request")];
    look(&mut looks, &day, &shop).await;
    merge(&day, 463);
    day.change(|state| state["fails"] = json!("gh: HTTP 500"));
    for _ in 0..3 {
        later(PACE).await;
        assert!(look(&mut looks, &day, &shop).await.is_empty());
    }
    day.change(|state| state["fails"] = Value::Null);
    later(PACE).await;
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &shop).await, [gone]);
}

/// The one who observes knows the repository by the name it had before.
#[tokio::test]
async fn a_repository_that_was_renamed_is_there_by_both_names() {
    let day = Day::new().await;
    day.change(|state| state["renamed"] = json!({ "first-shop": "shop" }));
    let places = json!([{ "host": "github.com", "scope": "acme/first-shop" }]);
    let args = [args(places, json!(["pull_request"]))];
    let mut looks = Looks::default();
    assert!(look(&mut looks, &day, &args).await.is_empty());
    merge(&day, 463);
    later(PACE).await;
    let (events, _) = round(&mut looks, &day.cfg, &args).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].places[0].scope, "acme/shop");
    assert!(args[0].wants(&events[0]), "{:?}", events[0].places);
}

/// A page has a list open for an hour and nothing happens. It read once, and the
/// worker looks as often as the list said.
#[tokio::test]
async fn an_open_list_is_looked_at_within_an_hours_share() {
    let filters = json!({ "labels": ["checkout"] });
    for request in [
        json!({ "kind": "pull_request", "places": ["acme/shop"] }),
        // It asks something else than its observer does.
        json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters }),
    ] {
        let day = Day::new().await;
        let (mut looks, args) = (Looks::default(), [shop("pull_request")]);
        let got = listed(&day, request.clone()).await.unwrap();
        assert!((100_000..=120_000).contains(&got.refresh_after_ms));
        let hour = Duration::from_secs(60 * 60);
        let (mut passed, mut rounds) = (Duration::ZERO, 0);
        // One with a filter was read before the first look, which cannot tell
        // what it does not have.
        let (events, wait) = round(&mut looks, &day.cfg, &args).await;
        if request["filters"].is_null() {
            assert!(events.is_empty(), "{events:?}");
        } else {
            assert!(is_again(&events), "{events:?}");
            listed(&day, request.clone()).await.unwrap();
        }
        (passed, rounds) = (passed + wait, rounds + 1);
        later(wait).await;
        while passed < hour {
            let (events, wait) = round(&mut looks, &day.cfg, &args).await;
            assert!(events.is_empty(), "{events:?}");
            (passed, rounds) = (passed + wait, rounds + 1);
            later(wait).await;
        }
        assert!((29..=31).contains(&rounds), "{rounds}");
        let (_, points) = spent(&day);
        assert!((30..=60).contains(&points), "{points}");
    }
}

fn has(list: &super::list::ListResponse, label: &str) -> bool {
    list.items.iter().any(|item| item.label == label)
}

/// A page reads its list, its tab is hidden, and nobody observes for a while.
/// Something changes, and the tab is back: it gets the list that was kept, and
/// the first look has the change already.
#[tokio::test]
async fn a_tab_that_comes_back_hears_what_its_list_does_not_have() {
    let second = Duration::from_secs(1);
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let list = || {
        listed(
            &day,
            json!({ "kind": "pull_request", "places": ["acme/shop"] }),
        )
    };
    let mut looks = Looks::default();
    assert!(look(&mut looks, &day, &shop).await.is_empty());
    later(second * 60).await;
    assert!(has(&list().await.unwrap(), "#463"));
    // The tab is hidden, and the worker forgets its looks.
    later(second * 60).await;
    looks = Looks::default();
    later(second * 10).await;
    merge(&day, 463);
    later(second * 20).await;
    let kept = list().await.unwrap();
    assert!(has(&kept, "#463"), "it is the list of before");
    let told = look(&mut looks, &day, &shop).await;
    assert_eq!(told, ["pull_request:github.com/acme/shop#463"]);
    assert!(!has(&list().await.unwrap(), "#463"));
    assert!(look(&mut looks, &day, &shop).await.is_empty(), "told once");
}

/// The same with as many rows as a look has: they share the answer, so the
/// first look has no news, and the next one does.
#[tokio::test]
async fn a_page_of_a_hundred_rows_hears_it_too() {
    let second = Duration::from_secs(1);
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    listed(&day, whole_shop()).await.unwrap();
    later(second * 70).await;
    merge(&day, 463);
    later(second * 20).await;
    let before = spent(&day).0;
    assert!(has(&listed(&day, whole_shop()).await.unwrap(), "#463"));
    let mut looks = Looks::default();
    let (events, wait) = round(&mut looks, &day.cfg, &shop).await;
    assert!(events.is_empty());
    assert_eq!(spent(&day).0, before, "it is one answer");
    later(wait).await;
    let told = look(&mut looks, &day, &shop).await;
    assert_eq!(told, ["pull_request:github.com/acme/shop#463"]);
    assert!(!has(&listed(&day, whole_shop()).await.unwrap(), "#463"));
}

/// Nobody can say what a list with a filter would have by now, so it is read
/// again: here a check failed, which moves no time of the pull request.
#[tokio::test]
async fn a_list_with_a_filter_is_read_again_when_its_page_is_back() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let filters = json!({ "checks": "failed" });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
    let list = || listed(&day, request.clone());
    assert!(!has(&list().await.unwrap(), "#470"));
    day.change(|state| {
        let failed = item(state, 482)["checks"].clone();
        item(state, 470)["checks"] = failed;
    });
    later(Duration::from_secs(30)).await;
    assert!(!has(&list().await.unwrap(), "#470"), "it is kept");
    let mut looks = Looks::default();
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
    assert_eq!(events[0].places[0].scope, "acme/shop");
    assert!(has(&list().await.unwrap(), "#470"));
    later(PACE).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(events.is_empty(), "once");
}

/// With fewer points left a list is kept for four minutes. The tab is back after
/// three, observes first, and would get the one of before. Whether another window
/// had something else on screen meanwhile is all the same.
#[tokio::test]
async fn a_tab_that_comes_back_late_hears_of_a_list_that_is_still_kept() {
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let docs = args(docs, json!(["pull_request"]));
    for another in [false, true] {
        let day = Day::new().await;
        listed(&day, json!({ "kind": "issue" })).await.unwrap();
        let reset = reset();
        day.change(|state| {
            state["rate"] = json!({ "limit": 5000, "remaining": 1500, "resetAt": reset });
        });
        let filters = json!({ "checks": "failed" });
        let request =
            json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
        let list = || listed(&day, request.clone());
        let mut looks = Looks::default();
        let mut open = Vec::new();
        if another {
            open.push(docs.clone());
            look(&mut looks, &day, &open).await;
        }
        assert!(!has(&list().await.unwrap(), "#470"));
        day.change(|state| {
            let failed = item(state, 482)["checks"].clone();
            item(state, 470)["checks"] = failed;
        });
        later(Duration::from_secs(150)).await;
        if another {
            look(&mut looks, &day, &open).await;
        }
        later(Duration::from_secs(30)).await;
        let before = spent(&day).0;
        open.push(shop("pull_request"));
        let (told, mut events) = unbounded_channel();
        looks
            .round(&Arc::new(day.cfg.clone()), &open, &told, true)
            .await;
        let events: Vec<ItemsChanged> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        assert!(is_again(&events), "{another}: {events:?}");
        assert!(has(&list().await.unwrap(), "#470"), "{another}");
        // The look, the list once more, and the checks of its two rows.
        assert_eq!(spent(&day).0, before + 3, "{another}");
        list().await.unwrap();
        assert_eq!(spent(&day).0, before + 3, "{another}: once");
    }
}

/// The base moves between a page's list and the first look, so that nobody knows
/// what can go in. The page has the word of before.
#[tokio::test]
async fn a_conflict_is_told_though_the_first_look_did_not_know() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"] });
    listed(&day, request).await.unwrap();
    day.change(|state| state["unsettled"] = json!(99));
    let mut looks = Looks::default();
    assert!(look(&mut looks, &day, &shop).await.is_empty());
    day.change(|state| {
        state["unsettled"] = json!(0);
        item(state, 482)["conflicts"] = json!(true);
    });
    later(PACE).await;
    assert_eq!(look(&mut looks, &day, &shop).await, [PULL]);
}

/// Another login has points, or the computer slept until the hour was over.
#[tokio::test]
async fn a_list_notices_within_a_minute_that_the_limit_ended_early() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 500, "resetAt": reset });
    });
    later(PACE).await;
    let (_, wait) = round(&mut looks, &day.cfg, &shop).await;
    later(wait).await;
    let (events, wait) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
    assert!(wait <= Duration::from_secs(60), "{wait:?}");
    plenty(&day);
    later(wait).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
}

/// Another page observed already and was told, while this one had read its list
/// and was about to observe.
#[tokio::test]
async fn whoever_comes_right_after_a_change_was_told_hears_it_too() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    later(PACE - Duration::from_secs(10)).await;
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"] });
    listed(&day, request).await.unwrap();
    merge(&day, 463);
    later(Duration::from_secs(10)).await;
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &shop).await, [gone]);
    let cfg = Arc::new(day.cfg.clone());
    let (told, mut events) = unbounded_channel();
    looks.round(&cfg, &shop, &told, true).await;
    assert_eq!(events.try_recv().unwrap().items, [gone]);
    later(PACE * 2).await;
    while events.try_recv().is_ok() {}
    looks.round(&cfg, &shop, &told, true).await;
    assert!(events.try_recv().is_err(), "nobody has that list by now");
}

/// GitHub gives no answer to the question of the page, and one to the look's.
#[tokio::test]
async fn a_list_that_failed_by_itself_is_read_again() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    day.change(|state| state["fails_on"] = json!("label:"));
    let filters = json!({ "labels": ["checkout"] });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
    let got = listed(&day, request.clone()).await.unwrap();
    assert_eq!(got.problems.len(), 1);
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(events.is_empty(), "no look has said that it is over");
    day.change(|state| state["fails_on"] = Value::Null);
    later(PACE).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
    assert!(listed(&day, request).await.unwrap().problems.is_empty());
    later(PACE).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(events.is_empty(), "once");
}

/// So many more pull requests are open there, all updated last.
fn crowd(day: &Day, repo: &str, many: u64) {
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let mut pull = items.iter().find(|i| i["number"] == 58).unwrap().clone();
        pull["updatedAt"] = json!("2026-12-18T17:20:00Z");
        pull["repo"] = json!(repo);
        items.extend((0..many).map(|n| {
            let mut pull = pull.clone();
            pull["number"] = json!(2000 + n);
            pull
        }));
    });
}

const OLD: &str = "pull_request:github.com/acme/shop#470";

/// Another window has a list of a busy repository, and its rows are all that a
/// look has. What this one shows is asked for by id.
#[tokio::test]
async fn a_busy_repository_beside_it_hides_no_change() {
    let day = Day::new().await;
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    crowd(&day, "docs", 150);
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let both = [shop("pull_request"), args(docs, json!(["pull_request"]))];
    let mut looks = Looks::default();
    listed(&day, whole_shop()).await.unwrap();
    assert!(look(&mut looks, &day, &both).await.is_empty());
    later(PACE).await;
    assert!(look(&mut looks, &day, &both).await.is_empty());
    day.change(|state| item(state, 470)["conflicts"] = json!(false));
    later(PACE).await;
    assert_eq!(look(&mut looks, &day, &both).await, [OLD]);
    listed(&day, whole_shop()).await.unwrap();
    // A check of it fails.
    day.change(|state| {
        let failed = item(state, 482)["checks"].clone();
        item(state, 470)["checks"] = failed;
    });
    later(PACE).await;
    assert_eq!(look(&mut looks, &day, &both).await, [OLD]);
    listed(&day, whole_shop()).await.unwrap();

    // One that is deleted is told, and keeps back nothing of the others.
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        items.retain(|i| i["number"] != 470);
        item(state, 463)["queue"] = json!(1);
    });
    later(PACE).await;
    let mut told = look(&mut looks, &day, &both).await;
    told.sort();
    assert_eq!(told, ["pull_request:github.com/acme/shop#463", OLD]);
    later(PACE).await;
    assert!(look(&mut looks, &day, &both).await.is_empty(), "told once");

    // An hour in which nothing happens.
    let before = spent(&day).1;
    let mut passed = Duration::ZERO;
    while passed < Duration::from_secs(60 * 60) {
        later(PACE).await;
        passed += round(&mut looks, &day.cfg, &both).await.1;
    }
    let points = spent(&day).1 - before;
    assert!((55..=68).contains(&points), "{points}");
}

/// A list goes on past the first hundred: what its later page shows is looked at
/// too.
#[tokio::test]
async fn a_later_page_hears_of_its_rows() {
    let day = Day::new().await;
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    crowd(&day, "shop", 120);
    let shop = [shop("pull_request")];
    let first = listed(&day, whole_shop()).await.unwrap();
    assert!(!has(&first, "#470"));
    let mut more = whole_shop();
    more["cursor"] = json!(first.next);
    let mut looks = Looks::default();
    round(&mut looks, &day.cfg, &shop).await;
    // It is read while GitHub works out what can go in, and is owed the word.
    day.change(|state| state["unsettled"] = json!(99));
    assert!(has(&listed(&day, more).await.unwrap(), "#470"));
    day.change(|state| state["unsettled"] = json!(0));
    later(PACE).await;
    let told = look(&mut looks, &day, &shop).await;
    assert!(told.contains(&OLD.to_string()), "{told:?}");
    later(PACE).await;
    assert!(look(&mut looks, &day, &shop).await.is_empty(), "told once");
    day.change(|state| item(state, 470)["queue"] = json!(4));
    later(PACE).await;
    assert_eq!(look(&mut looks, &day, &shop).await, [OLD]);
    later(PACE).await;
    assert!(look(&mut looks, &day, &shop).await.is_empty(), "told once");
}

/// Lists show more rows beyond the look than one question takes. Those that
/// waited longest are asked for first, so none is left out.
#[tokio::test]
async fn the_rows_that_waited_longest_come_first() {
    let day = Day::new().await;
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    crowd(&day, "shop", 220);
    let shop = [shop("pull_request")];
    let (mut request, mut all) = (whole_shop(), BTreeSet::new());
    loop {
        let page = listed(&day, request.clone()).await.unwrap();
        all.extend(page.items.into_iter().map(|item| item.id));
        let Some(next) = page.next else { break };
        request["cursor"] = json!(next);
    }
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    day.change(|state| {
        for item in state["items"].as_array_mut().unwrap() {
            if item["repo"] == "shop" && item["kind"] == "pr" {
                item["queue"] = json!(1);
            }
        }
    });
    let mut told = BTreeSet::new();
    for _ in 0..2 {
        later(PACE).await;
        told.extend(look(&mut looks, &day, &shop).await);
    }
    assert!(all.len() > 200);
    assert_eq!(all.difference(&told).count(), 0, "of {}", all.len());
}

/// Another page was told of a row beyond the look, while this one had read its
/// list and was about to observe.
#[tokio::test]
async fn whoever_comes_late_hears_of_a_row_beyond_the_look() {
    let day = Day::new().await;
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    crowd(&day, "docs", 150);
    let docs = json!([{ "host": "github.com", "scope": "acme/docs" }]);
    let both = [shop("pull_request"), args(docs, json!(["pull_request"]))];
    let mut looks = Looks::default();
    look(&mut looks, &day, &both).await;
    later(PACE - Duration::from_secs(10)).await;
    listed(&day, whole_shop()).await.unwrap();
    day.change(|state| item(state, 470)["queue"] = json!(1));
    later(Duration::from_secs(10)).await;
    assert_eq!(look(&mut looks, &day, &both).await, [OLD]);
    let (told, mut events) = unbounded_channel();
    let cfg = Arc::new(day.cfg.clone());
    looks.round(&cfg, &both, &told, true).await;
    assert_eq!(events.try_recv().unwrap().items, [OLD]);
}

/// Somebody merges into the base, and GitHub works out for each that is open
/// whether it can go in.
#[tokio::test]
async fn that_nobody_knows_yet_is_no_change_of_a_list() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    listed(&day, whole_shop()).await.unwrap();
    look(&mut looks, &day, &shop).await;
    let unsettled = |more: u64| day.change(|state| state["unsettled"] = json!(more));
    for more in [99, 99, 0, 0] {
        unsettled(more);
        later(PACE).await;
        assert!(look(&mut looks, &day, &shop).await.is_empty(), "{more}");
    }
}

/// It is compared with the last word that was known, however long nobody knew.
#[tokio::test]
async fn a_conflict_is_told_after_nobody_knew() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    day.change(|state| state["unsettled"] = json!(99));
    for _ in 0..2 {
        later(PACE).await;
        look(&mut looks, &day, &shop).await;
    }
    day.change(|state| {
        state["unsettled"] = json!(0);
        item(state, 482)["conflicts"] = json!(true);
    });
    later(PACE).await;
    assert_eq!(look(&mut looks, &day, &shop).await, [PULL]);
}

/// A page reads its list in just that moment, between two looks that both know.
#[tokio::test]
async fn a_list_that_shows_that_nobody_knows_is_owed_the_word() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    later(PACE / 2).await;
    day.change(|state| state["unsettled"] = json!(99));
    let filters = json!({ "checks": "failed" });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
    let got = listed(&day, request).await.unwrap();
    assert_eq!(super::tests::labels(&got), ["#482"]);
    let merge = got.items[0].merge.as_ref().unwrap();
    assert_eq!(merge.state, super::format::MergeState::Unknown);
    day.change(|state| state["unsettled"] = json!(0));
    later(PACE / 2).await;
    assert_eq!(look(&mut looks, &day, &shop).await, [PULL]);
    later(PACE).await;
    assert!(look(&mut looks, &day, &shop).await.is_empty(), "told once");
}

/// The question of a page fails each time, and the look's does not. Its page is
/// told less and less often that it can ask again.
#[tokio::test]
async fn a_list_that_goes_on_failing_does_not_ring_for_ever() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    day.change(|state| state["fails_on"] = json!("label:"));
    let filters = json!({ "labels": ["checkout"] });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
    let mut rang = 0;
    listed(&day, request.clone()).await.unwrap();
    for _ in 0..30 {
        later(PACE).await;
        let (events, _) = round(&mut looks, &day.cfg, &shop).await;
        if !events.is_empty() {
            assert!(is_again(&events), "{events:?}");
            rang += 1;
            listed(&day, request.clone()).await.unwrap();
        }
    }
    assert!((4..=7).contains(&rang), "{rang} times in an hour");
}

/// The checks of a list can't be read, and that does not pass by itself: its page
/// says so, and nobody is told that it is over.
#[tokio::test]
async fn what_does_not_pass_by_itself_is_not_said_to_be_over() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    let mut looks = Looks::default();
    look(&mut looks, &day, &shop).await;
    day.change(|state| state["withheld"] = json!({ "rateLimit": ["NOT_FOUND", "x"] }));
    let got = listed(&day, whole_shop()).await.unwrap();
    assert_eq!(got.problems.len(), 1, "{:?}", got.problems);
    for _ in 0..3 {
        later(PACE).await;
        let (events, _) = round(&mut looks, &day.cfg, &shop).await;
        assert!(events.is_empty(), "{events:?}");
    }
}

/// A page has a good list, and GitHub is silent by the time of the first look.
#[tokio::test]
async fn an_outage_right_after_a_list_is_told() {
    let day = Day::new().await;
    let shop = [shop("pull_request")];
    listed(
        &day,
        json!({ "kind": "pull_request", "places": ["acme/shop"] }),
    )
    .await
    .unwrap();
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    let mut looks = Looks::default();
    let (events, wait) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
    later(wait).await;
    assert!(
        round(&mut looks, &day.cfg, &shop).await.0.is_empty(),
        "once"
    );
    day.change(|state| state["fails"] = Value::Null);
    later(wait).await;
    let (events, _) = round(&mut looks, &day.cfg, &shop).await;
    assert!(is_again(&events), "{events:?}");
}

/// With more than a page of them, what was closed is asked for too.
#[tokio::test]
async fn a_long_list_stays_within_an_hours_share_as_well() {
    let day = Day::new().await;
    let (mut looks, args) = (Looks::default(), [shop("pull_request")]);
    listed(&day, json!({ "kind": "issue" })).await.unwrap();
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let mut pull = items.iter().find(|i| i["number"] == 58).unwrap().clone();
        pull["repo"] = json!("shop");
        items.extend((0..120).map(|n| {
            let mut pull = pull.clone();
            pull["number"] = json!(2000 + n);
            pull
        }));
    });
    let before = spent(&day).1;
    let mut passed = Duration::ZERO;
    while passed < Duration::from_secs(60 * 60) {
        let (_, wait) = round(&mut looks, &day.cfg, &args).await;
        passed += wait;
        later(wait).await;
    }
    let points = spent(&day).1 - before;
    assert!((55..=62).contains(&points), "{points}");
}

/// Ten watched pull requests in CI: a look every half a minute finds that some
/// check began or ended.
#[test]
fn checks_are_told_together_every_two_minutes() {
    let start = Instant::now();
    let second = Duration::from_secs(1);
    let pull = |number| Change::noticed("acme/shop", (Kind::PullRequest, number), true);
    let mut checks = Checks::default();
    let mut told: Vec<(u64, Vec<u64>)> = Vec::new();
    for n in 0..=600 {
        let now = start + second * n;
        if checks.due.is_some_and(|due| due <= now) {
            let changes = checks.take(now);
            assert_eq!(changes.len(), 1, "one repository, one event");
            let numbers = changes[0].items.iter().map(|(_, number)| *number);
            told.push((u64::from(n), numbers.collect()));
        }
        if n % 30 == 0 {
            let which = u64::from(n / 30 % 10);
            checks.add(pull(which), now);
            checks.add(pull(which), now);
        }
    }
    let at: Vec<u64> = told.iter().map(|(at, _)| *at).collect();
    assert_eq!(at, [1, 121, 241, 361, 481]);
    assert_eq!(told[0].1, [0]);
    assert_eq!(told[1].1, [1, 2, 3, 4], "none is lost");
    assert!(checks.due.is_some(), "what came last waits for its turn");
}

fn numbers(batch: &[Change]) -> Vec<u64> {
    let items = batch.iter().flat_map(|change| &change.items);
    items.map(|(_, number)| *number).collect()
}

/// The same on the way from the watches to the pages. What is more than checks
/// does not wait.
#[tokio::test(start_paused = true)]
async fn only_checks_wait_for_others() {
    let (heard, changed) = broadcast::channel(256);
    let (told, mut batches) = unbounded_channel();
    tokio::spawn(gather(changed, told));
    let pull = |number, checks| Change::noticed("acme/shop", (Kind::PullRequest, number), checks);
    for number in 0..10 {
        heard.send(pull(number, true)).unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    for wants in [vec![0], vec![1, 2, 3, 4], vec![5, 6, 7, 8]] {
        assert_eq!(numbers(&batches.try_recv().unwrap()), wants);
    }
    assert!(batches.try_recv().is_err(), "the last one waits");
    heard.send(pull(77, false)).unwrap();
    assert_eq!(numbers(&batches.recv().await.unwrap()), [77]);
    assert_eq!(numbers(&batches.recv().await.unwrap()), [9]);
}

/// More came than there is room for: everybody reads again.
#[tokio::test]
async fn what_was_not_heard_may_be_about_anything() {
    let (heard, changed) = broadcast::channel(2);
    let (told, mut batches) = unbounded_channel();
    for number in 0..5 {
        let change = Change::noticed("acme/shop", (Kind::Issue, number), false);
        heard.send(change).unwrap();
    }
    tokio::spawn(gather(changed, told));
    assert_eq!(batches.recv().await.unwrap(), [Change::unknown()]);
    assert_eq!(numbers(&batches.recv().await.unwrap()), [3]);
}

/// A page observes the event and has a list open: the two are one question.
#[tokio::test]
async fn a_list_and_its_observer_are_one_request() {
    for (request, args) in [
        (
            json!({ "kind": "pull_request", "limit": 100 }),
            args(Value::Null, json!(["pull_request"])),
        ),
        (
            json!({ "kind": "pull_request", "places": ["acme/shop", "acme/docs"], "limit": 100 }),
            args(
                json!([{ "host": "github.com", "scope": "acme/docs" }, { "host": "github.com", "scope": "acme/shop" }]),
                json!(["pull_request"]),
            ),
        ),
    ] {
        let day = Day::new().await;
        let cfg = Arc::new(day.cfg.clone());
        let mut looks = Looks::default();
        for _ in 0..30 {
            list(&cfg, &asked(request.clone())).await.unwrap();
            assert!(
                look(&mut looks, &day, std::slice::from_ref(&args))
                    .await
                    .is_empty()
            );
            later(TWO_MINUTES).await;
        }
        // Who gh is, the parts of the first page, one for each time, and the
        // check that failed five times.
        assert_eq!(spent(&day), (37, 37), "{request}");
    }
}

/// While a watch looks at an item that is open on a page, the page asks GitHub
/// for it once in ten minutes.
#[tokio::test]
async fn what_a_watch_has_looked_at_is_not_read_again() {
    let day = Day::new().await;
    let minute = Duration::from_secs(60);
    let repo = crate::reads::gh::Repo::from(&"acme/shop".parse().unwrap());
    let open = || item::whole(&day.cfg, &repo, 482, None, Asks::Page(minute));
    let node = open().await.unwrap().value.node.clone();
    let before = spent(&day).0;
    let pull = Kind::PullRequest;
    for _ in 0..4 {
        later(TWO_MINUTES).await;
        seen::looked("acme/shop", pull, 482, &node, Utc::now());
        open().await.unwrap();
    }
    assert_eq!(spent(&day).0, before);
    later(TWO_MINUTES).await;
    seen::looked("acme/shop", pull, 482, &node, Utc::now());
    open().await.unwrap();
    assert_eq!(spent(&day).0, before + 1, "ten minutes are over");
    // The watch finds that something happened: at once, not after a minute.
    let mut other = node.clone();
    other["updatedAt"] = json!("2026-12-18T17:25:59Z");
    later(Duration::from_secs(5)).await;
    seen::looked("acme/shop", pull, 482, &other, Utc::now());
    open().await.unwrap();
    assert_eq!(spent(&day).0, before + 2);
}
