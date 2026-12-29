//! The items that somebody has open, and whose clock is here. Against
//! `tests/fixtures/demo-gh.py`; `tests/items_on_change.rs` has it on an engine.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;

use super::again_tests::{FAR, far_is};
use super::can_tests::{item, opened};
use super::format::{Category, Problem, ProblemCode};
use super::given::{self, MOST, News};
use super::open::{AT_ONCE, Clocks, MOST_OPEN, look, observed};
use super::read::read;
use super::read_tests::PULL;
use super::tests::{later, plenty, reset, spent};
use crate::configuration::config_cell;
use crate::reads::demo::{Day, asked};

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);
/// One that nothing happens to is due by then.
const DUE: Duration = Duration::from_secs(121);

/// The ids of everything that was told since the last time.
fn told(news: &mut Receiver<News>) -> Vec<Vec<String>> {
    std::iter::from_fn(|| news.try_recv().ok())
        .map(|one| one.ids)
        .collect()
}

/// Looks as long as this takes, each time when it said that it is due.
async fn looks(day: &Day, id: &str, during: Duration) {
    let mut passed = Duration::ZERO;
    while passed < during {
        let wait = look(&day.cfg, id, 1).await;
        assert!(!wait.is_zero());
        passed += wait;
        later(wait).await;
    }
}

#[tokio::test]
async fn an_item_that_is_open_for_an_hour_stays_within_its_share() {
    // Nothing runs, and checks that run all the time.
    for (now, share) in [("17:26", 28..=32), ("16:50", 57..=60)] {
        let day = Day::new().await;
        opened(&day, PULL).await;
        day.change(|state| state["now"] = json!(format!("2026-12-18T{now}:00Z")));
        later(MINUTE).await;
        opened(&day, PULL).await;
        let mut news = given::news();
        let before = spent(&day).1;
        looks(&day, PULL, HOUR).await;
        let points = spent(&day).1 - before;
        assert!(share.contains(&points), "{now}: {points}");
        assert!(told(&mut news).is_empty(), "nothing happened");
    }
}

/// Whichever comes first, a page or the worker: it is one read.
#[tokio::test]
async fn a_page_and_the_clock_are_one_request() {
    let day = Day::new().await;
    look(&day.cfg, PULL, 1).await;
    let before = spent(&day).0;
    let other_case = PULL.replace("acme/shop", "Acme/Shop");
    let wait = look(&day.cfg, &other_case, 1).await;
    opened(&day, PULL).await;
    opened(&day, &other_case).await;
    assert_eq!(spent(&day).0, before);
    later(wait).await;
    opened(&day, PULL).await;
    assert_eq!(spent(&day).0, before + 1);
    // The page read it, so it is not due any more.
    assert!(look(&day.cfg, PULL, 1).await > MINUTE);
    assert_eq!(spent(&day).0, before + 1);
}

#[tokio::test]
async fn what_changed_is_told_once() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    let checks = |state: &mut Value| {
        let check = &mut item(state, 482)["checks"][4];
        check["conclusion"] = json!("SUCCESS");
    };
    let comment = |state: &mut Value| {
        let talk = item(state, 482)["talk"].as_array_mut().unwrap();
        let said = |one: &&Value| one["__typename"] == "IssueComment";
        let mut one = talk.iter().find(said).unwrap().clone();
        one["fullDatabaseId"] = json!("4242");
        one["body"] = json!("One more thing.");
        talk.push(one);
    };
    let review = |state: &mut Value| {
        let talk = item(state, 482)["talk"].as_array_mut().unwrap();
        let gave = |one: &&mut Value| one["state"] == "APPROVED";
        let given = talk.iter_mut().find(gave).unwrap();
        given["state"] = json!("CHANGES_REQUESTED");
    };
    type Change<'a> = &'a dyn Fn(&mut Value);
    let changes: [(&str, Change); 8] = [
        ("checks", &checks),
        ("comment", &comment),
        ("review", &review),
        ("title", &|state| item(state, 482)["title"] = json!("Other")),
        ("conflict", &|state| {
            item(state, 482)["conflicts"] = json!(true)
        }),
        ("queue", &|state| item(state, 482)["queue"] = json!(3)),
        ("auto-merge", &|state| {
            item(state, 482)["auto"] = json!("SQUASH")
        }),
        ("state", &|state| {
            item(state, 482)["state"] = json!("CLOSED")
        }),
    ];
    for (name, change) in changes {
        day.change(change);
        assert!(look(&day.cfg, PULL, 1).await <= DUE);
        assert!(told(&mut news).is_empty(), "{name}: it is not due");
        later(DUE).await;
        look(&day.cfg, PULL, 1).await;
        assert_eq!(told(&mut news), [[PULL]], "{name}");
        // The page reads again, and gets what was told of.
        let before = spent(&day).0;
        opened(&day, PULL).await;
        assert_eq!(spent(&day).0, before, "{name}");
        assert!(told(&mut news).is_empty(), "{name}: told once");
    }
    assert_eq!(
        opened(&day, PULL).await.item.state.category,
        Category::Closed
    );
    // It is done with.
    assert!(look(&day.cfg, PULL, 1).await > MINUTE * 10);
}

/// The clock runs while somebody has it open, and costs nothing after that.
#[tokio::test]
async fn nothing_is_read_once_nobody_has_it_open() {
    let day = Day::new().await;
    // Until the clock has read it: the answer is given out by then.
    let is_read = async || {
        let most = std::time::Instant::now() + Duration::from_secs(30);
        while given::left(PULL, 1).is_none() {
            assert!(std::time::Instant::now() < most, "it was not read");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        spent(&day).0
    };
    opened(&day, PULL).await;
    let before = spent(&day).0;
    let mut clocks = Clocks::new(config_cell(day.cfg.clone()));
    let open = || [PULL.to_string()].into_iter().collect();
    clocks.follow(open());
    // It was read a moment ago, and is due in two minutes.
    for _ in 0..2 {
        tokio::task::yield_now().await;
        later(MINUTE + Duration::from_secs(1)).await;
    }
    let read = is_read().await;
    assert_eq!(read, before + 1);
    clocks.follow(std::collections::BTreeSet::new());
    for _ in 0..5 {
        later(HOUR).await;
        tokio::task::yield_now().await;
    }
    assert_eq!(spent(&day).0, read, "nobody has it open");
    clocks.follow(open());
    assert_eq!(is_read().await, read + 1);
}

/// It changes after a page has read it and before anybody observes it.
#[tokio::test]
async fn a_change_before_the_observer_came_is_not_lost() {
    let day = Day::new().await;
    let mut news = given::news();
    opened(&day, PULL).await;
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(MINUTE * 3 / 2).await;
    // Only now somebody observes it. A read of its own would have the change.
    let wait = look(&day.cfg, PULL, 1).await;
    assert!(wait < MINUTE, "{wait:?}");
    later(wait).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
}

/// Another window reads it and gets the change. The first one hears of it too.
#[tokio::test]
async fn what_another_window_got_is_told_as_well() {
    let day = Day::new().await;
    let mut news = given::news();
    opened(&day, PULL).await;
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(MINUTE).await;
    assert_eq!(opened(&day, PULL).await.item.title, "Other");
    assert_eq!(told(&mut news), [[PULL]]);
    // An older part of the conversation is no other answer.
    let part = json!({ "id": PULL, "before": "2" });
    let _ = read(&day.cfg, &asked(part)).await;
    // Neither is it that somebody named another account.
    let other = json!({ "id": PULL, "account": "leo" });
    assert!(read(&day.cfg, &asked(other)).await.is_err());
    assert!(told(&mut news).is_empty());
}

#[tokio::test]
async fn when_github_answers_again_it_is_told_once() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    for fails in [
        "error connecting to api.github.com",
        "gh: HTTP 502",
        "gh: You have exceeded a secondary rate limit. (HTTP 403)",
    ] {
        day.change(|state| state["fails"] = json!(fails));
        later(DUE).await;
        look(&day.cfg, PULL, 1).await;
        // A page can say so, and since when.
        assert_eq!(told(&mut news), [[PULL]], "{fails}");
        assert!(opened(&day, PULL).await.late.is_some());
        later(DUE).await;
        look(&day.cfg, PULL, 1).await;
        assert!(told(&mut news).is_empty(), "{fails}: it is known");
        day.change(|state| state["fails"] = Value::Null);
        later(DUE).await;
        look(&day.cfg, PULL, 1).await;
        assert_eq!(told(&mut news), [[PULL]], "{fails}: it is over");
        assert!(opened(&day, PULL).await.late.is_none());
        later(DUE).await;
        look(&day.cfg, PULL, 1).await;
        assert!(told(&mut news).is_empty(), "{fails}");
    }
}

/// The page was opened while GitHub was silent, and has nothing to show.
#[tokio::test]
async fn one_that_was_never_read_is_told_when_it_can_be() {
    let day = Day::new().await;
    opened(&day, "issue:github.com/acme/shop#478").await;
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    let mut news = given::news();
    assert!(read(&day.cfg, &asked(json!({ "id": PULL }))).await.is_err());
    let wait = look(&day.cfg, PULL, 1).await;
    assert!(told(&mut news).is_empty() && wait < DUE);
    day.change(|state| state["fails"] = Value::Null);
    later(wait).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
}

/// The last tenth of the hour is a person's: opening one goes on, and a look
/// does not, however long ago it was read.
#[tokio::test]
async fn a_look_leaves_the_last_tenth_alone() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 100, "resetAt": reset });
    });
    later(DUE).await;
    let wait = look(&day.cfg, PULL, 1).await;
    assert!(wait > crate::reads::item::OPEN, "it goes slower: {wait:?}");
    let before = spent(&day);
    later(wait).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(spent(&day), before, "GitHub was asked");
    assert_eq!(told(&mut news), [[PULL]], "that it waits");
    opened(&day, "issue:github.com/acme/shop#478").await;
    assert_eq!(spent(&day).0, before.0 + 1, "a person opened one");
    // One that nobody ever read, and nobody pressed anything.
    let before = spent(&day);
    look(&day.cfg, "issue:github.com/acme/shop#480", 1).await;
    assert_eq!(spent(&day), before);
    // The hour is over.
    day.change(|state| state["rate"]["remaining"] = json!(4990));
    later(MINUTE * 41).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    assert!(opened(&day, PULL).await.late.is_none());
}

/// The looks have used what they may: whoever has the item open hears that it
/// waits, a page's own read goes on, and the first look after the hour tells what
/// changed.
#[tokio::test]
async fn a_look_waits_when_the_looks_have_used_their_points() {
    let mut day = Day::new().await;
    day.cfg.max_look_points_per_hour = 1;
    opened(&day, PULL).await;
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    let mut news = given::news();
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(DUE).await;
    let before = spent(&day).0;
    look(&day.cfg, PULL, 1).await;
    given::follow(&[PULL.to_string()].into_iter().collect());
    given::heard(&news.try_recv().unwrap().event(), true);
    let late = opened(&day, PULL).await.late.unwrap().problem;
    assert!(
        late.message.contains("max_look_points_per_hour"),
        "{late:?}"
    );
    assert!(late.retry_at.is_some());
    assert_eq!(spent(&day).0, before, "GitHub was asked");
    // GitHub's own refusal of a call at that time has its own words.
    let host = super::me::Host::unnamed().asked(None);
    let refused = Problem::said(&day.cfg, &host, "rate_limited", "HTTP 429", None);
    assert!(!refused.message.contains("max_look_points_per_hour"));
    // Later nobody reads because of that any more.
    later(Duration::from_secs(10)).await;
    let got = opened(&day, PULL).await;
    assert!(got.late.is_none() && got.item.title == "Other");
    assert_eq!(spent(&day).0, before + 1, "a page asked");
    day.change(|state| item(state, 482)["title"] = json!("Another"));
    told(&mut news);
    later(HOUR).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    assert_eq!(opened(&day, PULL).await.item.title, "Another");
}

/// A window was told while the observer of another, which had just read it, was
/// on its way.
#[tokio::test]
async fn whoever_comes_right_after_it_was_told_hears_it_too() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let ids = [PULL.to_string()];
    let mut news = given::news();
    given::arrived(&ids);
    assert!(told(&mut news).is_empty(), "nothing happened");
    later(DUE - MINUTE / 2).await;
    // It is watched by no one else, so this page has the answer of before.
    opened(&day, PULL).await;
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    given::arrived(&ids);
    assert_eq!(
        told(&mut news),
        Vec::<Vec<String>>::new(),
        "it was read long ago"
    );
    opened(&day, PULL).await;
    day.change(|state| item(state, 482)["title"] = json!("Another"));
    later(MINUTE).await;
    // Another window brings it to light.
    opened(&day, PULL).await;
    assert_eq!(told(&mut news), [[PULL]]);
    given::arrived(&ids);
    assert_eq!(told(&mut news), [[PULL]], "it can have the one before");
    later(MINUTE * 3).await;
    given::arrived(&ids);
    assert!(told(&mut news).is_empty(), "nobody has that one by now");
}

/// It is deleted, or this login can't see it any more.
#[tokio::test]
async fn one_that_is_gone_is_told_once_and_asked_for_seldom() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        items.retain(|item| item["number"] != 482);
    });
    later(DUE).await;
    let before = spent(&day).0;
    looks(&day, PULL, HOUR).await;
    assert_eq!(told(&mut news), [[PULL]]);
    assert!(spent(&day).0 - before <= 5, "{}", spent(&day).0 - before);
}

/// It is asked for by the name the repository had before, and is told by both.
#[tokio::test]
async fn a_repository_that_was_renamed_is_told_by_the_id_that_was_asked_for() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    day.change(|state| state["renamed"] = json!({ "first-shop": "shop" }));
    let old = "pull_request:github.com/acme/first-shop#482";
    assert_eq!(opened(&day, old).await.item.id, PULL);
    let mut news = given::news();
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(DUE).await;
    look(&day.cfg, old, 1).await;
    let event = news.try_recv().unwrap().event();
    assert_eq!(event.items, [PULL, old]);
    let places: Vec<&str> = event.places.iter().map(|at| at.scope.as_str()).collect();
    assert_eq!(places[0], "acme/shop");
    // The names are kept for the whole process: another test may have added one.
    assert!(places.contains(&"acme/first-shop"), "{places:?}");
}

/// More than count: each waits longer, and together they cost no more.
#[tokio::test]
async fn many_that_are_open_share_what_the_most_may_take() {
    let day = Day::new().await;
    let alone = look(&day.cfg, PULL, 1).await;
    let most = look(&day.cfg, PULL, MOST).await;
    assert!(
        alone.abs_diff(most) < Duration::from_secs(5),
        "{alone:?} {most:?}"
    );
    let many = look(&day.cfg, PULL, MOST * 3).await;
    assert!(
        many.abs_diff(alone * 3) < Duration::from_secs(10),
        "{alone:?} {many:?}"
    );
    let before = spent(&day).0;
    later(alone).await;
    look(&day.cfg, PULL, MOST * 3).await;
    assert_eq!(spent(&day).0, before);
    later(many - alone).await;
    look(&day.cfg, PULL, MOST * 3).await;
    assert_eq!(spent(&day).0, before + 1);
}

/// A page writes the name as GitHub shows it, and the clock in lower case.
#[tokio::test]
async fn a_capital_letter_is_no_change() {
    let day = Day::new().await;
    let shown = PULL.replace("acme/shop", "Acme/Shop");
    let mut news = given::news();
    opened(&day, &shown).await;
    for _ in 0..2 {
        later(DUE).await;
        look(&day.cfg, PULL, 1).await;
        later(MINUTE).await;
        opened(&day, &shown).await;
    }
    assert!(told(&mut news).is_empty(), "nothing happened");
}

/// One window has the name of before, another the one of now.
#[tokio::test]
async fn a_repository_open_under_two_names_does_not_ring_itself() {
    let day = Day::new().await;
    let old = "pull_request:github.com/acme/first-shop#482";
    opened(&day, PULL).await;
    day.change(|state| state["renamed"] = json!({ "first-shop": "shop" }));
    opened(&day, old).await;
    let mut news = given::news();
    for _ in 0..3 {
        later(DUE).await;
        look(&day.cfg, PULL, 2).await;
        look(&day.cfg, old, 2).await;
    }
    assert!(told(&mut news).is_empty(), "nothing happened");
}

/// #482 is open, and its last answer says that only a fiftieth of the hour's
/// points is left. How long that answer stands.
async fn at_the_limit(day: &Day) -> Duration {
    given::follow(&[PULL.to_string()].into_iter().collect());
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 100, "resetAt": reset });
    });
    later(DUE).await;
    look(&day.cfg, PULL, 1).await
}

/// Something else was written or told since, so the kept answer is no longer
/// good. That is no reason to ask at the limit: whoever has it open gets it as
/// the old one that it is.
#[tokio::test]
async fn a_forgotten_answer_spends_nothing_at_the_last_tenth() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    let wait = at_the_limit(&day).await;
    let before = spent(&day);
    crate::reads::item::KEPT.forget();
    later(wait).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(spent(&day), before, "the look asked");
    given::heard(&news.try_recv().unwrap().event(), true);
    for fresh in [false, true] {
        let request = json!({ "id": PULL, "fresh": fresh });
        let got = read(&day.cfg, &asked(request)).await.unwrap();
        assert!(got.late.is_some(), "it says until when");
    }
    assert_eq!(spent(&day), before, "the page asked");
    assert!(told(&mut news).is_empty(), "it goes round");
}

/// Somebody presses a button. What came of it is worth a point at the limit too.
#[tokio::test]
async fn a_page_sees_its_own_write_at_the_last_tenth() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    at_the_limit(&day).await;
    let before = spent(&day).0;
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    let event = json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "items": [PULL], "by": "worker",
        "places": [{ "host": "github.com", "scope": "acme/shop" }] });
    crate::reads::forget();
    given::heard(&asked(event), false);
    let got = opened(&day, PULL).await;
    assert!(got.late.is_none());
    assert_eq!(got.item.title, "Other");
    assert_eq!(spent(&day).0, before + 1);
}

/// A change is told of one that nobody has open. Whoever opens it right then is
/// a person all the same.
#[tokio::test]
async fn opening_one_goes_on_at_the_limit_whatever_was_told() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let wait = at_the_limit(&day).await;
    given::follow(&std::collections::BTreeSet::new());
    later(wait).await;
    let event = json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "items": [PULL], "by": "service",
        "places": [{ "host": "github.com", "scope": "acme/shop" }] });
    given::heard(&asked(event), true);
    assert!(opened(&day, PULL).await.late.is_none());
}

/// Somebody presses "refresh" a moment after a change was told, and there are
/// points enough.
#[tokio::test]
async fn whoever_wants_it_now_gets_it_now() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    given::follow(&[PULL.to_string()].into_iter().collect());
    let event = json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "items": [PULL], "by": "service",
        "places": [{ "host": "github.com", "scope": "acme/shop" }] });
    given::heard(&asked(event), true);
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(Duration::from_secs(3)).await;
    assert_ne!(opened(&day, PULL).await.item.title, "Other", "it is kept");
    let fresh = json!({ "id": PULL, "fresh": true });
    let got = read(&day.cfg, &asked(fresh)).await.unwrap();
    assert_eq!(got.item.title, "Other");
}

/// Another login has points, or the computer slept until the hour was over. It
/// was to wait for another half an hour.
#[tokio::test]
async fn a_limit_that_ends_early_is_noticed_within_a_minute() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    let wait = at_the_limit(&day).await;
    let before = spent(&day);
    later(wait).await;
    let wait = look(&day.cfg, PULL, 1).await;
    assert!(wait < MINUTE + Duration::from_secs(1), "{wait:?}");
    assert_eq!(told(&mut news), [[PULL]]);
    looks(&day, PULL, MINUTE * 3).await;
    assert_eq!(spent(&day), before, "GitHub was asked");
    assert!(told(&mut news).is_empty(), "it is known");
    plenty(&day);
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    assert!(opened(&day, PULL).await.late.is_none());
}

/// Hosts come and go with the items that are open.
#[tokio::test]
async fn a_host_that_nothing_is_open_of_is_forgotten() {
    let day = Day::new().await;
    let mut clocks = Clocks::new(config_cell(day.cfg.clone()));
    let on = |host: u64| {
        [format!("issue:h{host}.test/acme/shop#1")]
            .into_iter()
            .collect()
    };
    // None of these clocks gets as far as asking anybody.
    for host in 0..20 {
        clocks.follow(on(host));
    }
    assert!(clocks.hosts() > 0);
    clocks.follow(std::collections::BTreeSet::new());
    for _ in 0..3 {
        tokio::task::yield_now().await;
    }
    clocks.follow(std::collections::BTreeSet::new());
    assert_eq!(clocks.hosts(), 0);
}

/// The page asks as for a person each time that it is told. At the last tenth
/// that would bring a new answer, which is told, and an old one again after it.
#[tokio::test]
async fn at_the_last_tenth_a_page_that_was_told_spends_nothing() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    let wait = at_the_limit(&day).await;
    let before = spent(&day);
    later(wait).await;
    look(&day.cfg, PULL, 1).await;
    let event = news.try_recv().unwrap().event();
    given::heard(&event, true);
    later(Duration::from_millis(300)).await;
    let fresh = json!({ "id": PULL, "fresh": true });
    let got = read(&day.cfg, &asked(fresh.clone())).await.unwrap();
    assert!(got.late.is_some(), "it says until when");
    assert_eq!(spent(&day), before);
    assert!(told(&mut news).is_empty(), "it goes round");
    // A person who presses is another thing.
    later(MINUTE).await;
    let got = read(&day.cfg, &asked(fresh)).await.unwrap();
    assert!(got.late.is_none());
}

/// Somebody merged into the base, and GitHub works out again whether this one
/// can go in.
#[tokio::test]
async fn that_nobody_knows_yet_is_no_change() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    let unsettled = |more: u64| day.change(|state| state["unsettled"] = json!(more));
    unsettled(99);
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    unsettled(0);
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert!(told(&mut news).is_empty(), "it is as before");
    // A page that shows that nobody knows is owed the word, also the old one.
    unsettled(99);
    later(DUE).await;
    opened(&day, PULL).await;
    unsettled(0);
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    // Something else changes meanwhile, and that is told.
    unsettled(99);
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    // The page shows now that nobody knows, and is owed the word.
    opened(&day, PULL).await;
    unsettled(0);
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
    // With another word it is one change.
    unsettled(99);
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    day.change(|state| {
        state["unsettled"] = json!(0);
        item(state, 482)["conflicts"] = json!(true);
    });
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
}

/// Many that are open are looked at less often. That somebody signed in again
/// is seen as soon as ever: that asks GitHub nothing.
#[tokio::test]
async fn many_that_are_open_wait_no_longer_for_a_sign_in() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let nobody = crate::config::Config {
        gh_executable: "/usr/bin/false".into(),
        token: String::new(),
        ..day.cfg.clone()
    };
    later(DUE * 10).await;
    let wait = look(&nobody, PULL, MOST * 5).await;
    assert!(wait < DUE, "{wait:?}");
}

/// The same when an outage is over.
#[tokio::test]
async fn many_that_are_open_wait_no_longer_for_an_answer() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    later(DUE * 10).await;
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    let wait = look(&day.cfg, PULL, MOST * 5).await;
    assert!(wait < DUE, "{wait:?}");
}

/// However many observers there are: not all that they name is looked at.
#[test]
fn no_more_than_two_hundred_are_looked_at() {
    let id = |number: u64| format!("issue:github.com/Acme/Docs#{number}");
    let observer =
        |from: u64| asked(json!({ "ids": (from..from + 50).map(id).collect::<Vec<_>>() }));
    let few = observed([1, 1, 26].into_iter().map(observer));
    assert_eq!(few.len(), 75, "each once");
    assert!(few.contains("issue:github.com/acme/docs#75"));
    let many = observed((0..5).map(|n| observer(n * 50 + 1)));
    assert_eq!(many.len(), MOST_OPEN);
}

/// Everybody hears of a write at once and reads again. What they get is not told
/// as one more change.
#[tokio::test]
async fn what_was_told_already_is_not_told_once_more() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let mut news = given::news();
    day.change(|state| item(state, 482)["title"] = json!("Other"));
    let event = json!({ "event_id": "1", "at": "2026-12-18T17:26:00Z", "items": [PULL], "by": "worker",
        "places": [{ "host": "github.com", "scope": "acme/shop" }] });
    crate::reads::forget();
    given::heard(&asked(event), false);
    assert_eq!(opened(&day, PULL).await.item.title, "Other");
    assert!(told(&mut news).is_empty());
    // Whoever had read it before that, and only comes now, hears it.
    given::arrived(&[PULL.to_string()]);
    assert_eq!(told(&mut news), [[PULL]]);
    // And what comes after is a change again.
    day.change(|state| item(state, 482)["title"] = json!("Another"));
    later(DUE).await;
    look(&day.cfg, PULL, 1).await;
    assert_eq!(told(&mut news), [[PULL]]);
}

/// A server is silent, and many items of it are open.
#[tokio::test]
async fn no_more_than_four_of_a_host_are_read_at_once() {
    let mut day = Day::new().await;
    day.cfg.allowed_hosts = vec![FAR.into()];
    let far = |number: u64| format!("pull_request:{FAR}/acme/shop#{number}");
    opened(&day, &far(482)).await;
    far_is(&day, "waits");
    let tries = || {
        let tried = std::fs::read_to_string(format!("{}.tried", day.cfg.token));
        tried.unwrap_or_default().lines().count()
    };
    let until = async |ready: &dyn Fn() -> bool| {
        let most = std::time::Instant::now() + Duration::from_secs(30);
        while !ready() {
            assert!(std::time::Instant::now() < most, "it did not come");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let mut clocks = Clocks::new(config_cell(day.cfg.clone()));
    let mut ids: std::collections::BTreeSet<String> = (463..=475).map(far).collect();
    clocks.follow(ids.clone());
    until(&|| tries() == AT_ONCE).await;
    // One that is somewhere else is read meanwhile, and no fifth of these.
    ids.insert(PULL.to_string());
    clocks.follow(ids);
    until(&|| given::left(PULL, 1).is_some()).await;
    assert_eq!(tries(), AT_ONCE);
    far_is(&day, "down");
}

/// However many were read: one that somebody has open is not forgotten.
#[tokio::test]
async fn an_item_that_is_open_is_never_dropped() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    given::follow(&[PULL.to_string()].into_iter().collect());
    let silent = crate::reads::gh::failure("unavailable", "x");
    for number in 1..=600 {
        let id = format!("issue:github.com/acme/docs#{number}");
        given::refused(&id, &silent, true);
    }
    assert!(given::left(PULL, 1).is_some());
}

/// A problem names the item as whoever asked wrote it, and its words say until
/// when: only another kind of problem is news.
#[tokio::test]
async fn a_problem_in_other_words_is_no_change() {
    let day = Day::new().await;
    let mut answer = opened(&day, PULL).await;
    let mut news = given::news();
    let mut says = |code: ProblemCode, words: &str, place: &str| {
        answer.problems = vec![Problem {
            place: Some(place.into()),
            ..Problem::plain(code, words.into())
        }];
        given::gave(PULL, &answer, crate::reads::kept::Order::next(), true);
        told(&mut news).len()
    };
    let limited = ProblemCode::RateLimited;
    assert_eq!(says(limited, "Until 17:00.", "acme/shop#482"), 1);
    assert_eq!(says(limited, "Until 17:00.", "Acme/Shop#482"), 0);
    assert_eq!(says(limited, "Until 18:00.", "Acme/Shop#482"), 0);
    assert_eq!(says(ProblemCode::Saml, "Until 18:00.", "Acme/Shop#482"), 1);
}

/// What moves by itself is no change: the times of reading, and the address of
/// a picture, which can have a key in it that runs out.
#[tokio::test]
async fn what_moves_by_itself_is_no_change() {
    let day = Day::new().await;
    let mut news = given::news();
    let mut answer = opened(&day, PULL).await;
    answer.read_at = "2026-12-18T18:00:00Z".into();
    answer.refresh_after_ms = 7;
    let author = answer.item.author.as_mut().unwrap();
    author.avatar_url = Some("https://avatars.test/1?token=2".into());
    given::gave(PULL, &answer, crate::reads::kept::Order::next(), true);
    assert!(told(&mut news).is_empty());
    answer.item.comments = Some(77);
    given::gave(PULL, &answer, crate::reads::kept::Order::next(), true);
    assert_eq!(told(&mut news), [[PULL]]);
}
