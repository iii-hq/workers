//! What an observer of `github::items::on-change` hears, and what its looks
//! cost beside a list. `tests/items_on_change.rs` has it on an engine.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::Instant;

use super::again_tests::{FAR, far_is};
use super::change::Change;
use super::format::Kind;
use super::list::list;
use super::looks::Looks;
use super::on_change::{At, By, Checks, ItemsChanged, OnChangeArgs, gather};
use super::read_tests::PULL;
use super::seen;
use super::tests::{TWO_MINUTES, later, spent};
use crate::config::Config;
use crate::reads::demo::{Day, asked};
use crate::reads::item;

/// How often it looks when no list shares the question.
pub(super) const ALONE: Duration = Duration::from_secs(240);

pub(super) fn args(places: Value, kinds: Value) -> OnChangeArgs {
    asked(json!({ "places": places, "kinds": kinds }))
}

pub(super) fn shop(kind: &str) -> OnChangeArgs {
    let shop = json!([{ "host": "github.com", "scope": "acme/shop" }]);
    args(shop, json!([kind]))
}

/// What a round told, and how long it waits for the next.
async fn round(
    looks: &mut Looks,
    cfg: &Config,
    args: &[OnChangeArgs],
) -> (Vec<ItemsChanged>, Duration) {
    let (told, mut events) = unbounded_channel();
    let wait = looks.round(&Arc::new(cfg.clone()), args, &told).await;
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

#[tokio::test]
async fn a_look_tells_what_changed_since_the_last() {
    let day = Day::new().await;
    let mut looks = Looks::default();
    let args = [shop("pull_request"), shop("issue")];
    assert!(look(&mut looks, &day, &args).await.is_empty());
    later(ALONE).await;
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
    later(ALONE).await;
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
    later(ALONE).await;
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
        items.extend((0..60).map(|n| {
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
    later(ALONE).await;
    let before = spent(&day);
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &both).await, [gone]);
    assert_eq!(spent(&day), (before.0 + 2, before.1 + 2));
    later(ALONE).await;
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
    later(ALONE).await;
    let (told, mut events) = unbounded_channel();
    let cfg = Arc::new(day.cfg.clone());
    let mut round = Box::pin(looks.round(&cfg, &args, &told));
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
    later(ALONE).await;
    let (events, wait) = round(&mut looks, &nobody, &shop).await;
    assert!(events.is_empty());
    assert!(wait <= Duration::from_secs(60), "{wait:?}");
    later(Duration::from_secs(60)).await;
    let gone = "pull_request:github.com/acme/shop#463";
    assert_eq!(look(&mut looks, &day, &shop).await, [gone]);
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
    later(ALONE - Duration::from_secs(30)).await;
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
        later(ALONE).await;
        assert!(look(&mut looks, &day, &shop).await.is_empty());
    }
    day.change(|state| state["fails"] = Value::Null);
    later(ALONE).await;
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
    later(ALONE).await;
    let (events, _) = round(&mut looks, &day.cfg, &args).await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].places[0].scope, "acme/shop");
    assert!(args[0].wants(&events[0]), "{:?}", events[0].places);
}

/// Pull requests are on screen, and the observer named no kinds: the issues,
/// which no list asks for, are looked at half as often.
#[tokio::test]
async fn what_no_list_shares_is_looked_at_half_as_often() {
    let day = Day::new().await;
    let cfg = Arc::new(day.cfg.clone());
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"] });
    let places = json!([{ "host": "github.com", "scope": "acme/Shop" }]);
    let (mut looks, args) = (Looks::default(), [args(places, Value::Null)]);
    for _ in 0..30 {
        list(&cfg, &asked(request.clone())).await.unwrap();
        round(&mut looks, &day.cfg, &args).await;
        later(TWO_MINUTES).await;
    }
    // Who gh is, the parts of the rows, 30 times the list, 15 the issues, and
    // the check that failed five times.
    assert_eq!(spent(&day), (52, 52));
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
            json!({ "kind": "pull_request" }),
            args(Value::Null, json!(["pull_request"])),
        ),
        (
            json!({ "kind": "pull_request", "places": ["acme/shop", "acme/docs"] }),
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

/// A list with filters asks something else than its observer: together they
/// stay within what an open page may cost.
#[tokio::test]
async fn a_filtered_list_and_its_observer_stay_within_an_hours_share() {
    let day = Day::new().await;
    let cfg = Arc::new(day.cfg.clone());
    let filters = json!({ "labels": ["checkout"] });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"], "filters": filters });
    let (mut looks, args) = (Looks::default(), [shop("pull_request")]);
    let minute = Duration::from_secs(60);
    let mut due = Duration::ZERO;
    for n in 0..60 {
        if n % 2 == 0 {
            list(&cfg, &asked(request.clone())).await.unwrap();
        }
        if minute * n >= due {
            due = minute * n + round(&mut looks, &day.cfg, &args).await.1;
        }
        later(minute).await;
    }
    let (_, points) = spent(&day);
    assert!((45..=60).contains(&points), "{points}");
}

/// While a watch looks at an item that is open on a page, the page asks GitHub
/// for it once in ten minutes.
#[tokio::test]
async fn what_a_watch_has_looked_at_is_not_read_again() {
    let day = Day::new().await;
    let minute = Duration::from_secs(60);
    let repo = crate::reads::gh::Repo::from(&"acme/shop".parse().unwrap());
    let open = || item::whole(&day.cfg, &repo, 482, None, false, Some(minute));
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
