//! Names to choose from, against `tests/fixtures/demo-gh.py`.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::can_tests::day;
use super::changes_tests::code;
use super::choices::{ChoicesResponse, choices};
use super::format::ProblemCode;
use super::read_tests::PULL;
use super::tests::{later, listed, spent};
use crate::reads::demo::{Day, asked};

const OF_LEO: &str = "pull_request:github.com/acme/shop#481";

async fn found(day: &Day, field: &str, more: Value) -> Result<ChoicesResponse, Error> {
    let mut request = json!({ "kind": "pull_request", "field": field });
    let more = more.as_object().unwrap().clone();
    request.as_object_mut().unwrap().extend(more);
    choices(&day.cfg, &asked(request)).await
}

fn ids(got: &ChoicesResponse) -> Vec<&str> {
    got.choices.iter().map(|name| name.id.as_str()).collect()
}

#[tokio::test]
async fn what_can_be_set_on_an_item() {
    let day = day(|_| {}).await;
    let (_, before) = spent(&day);
    let got = found(&day, "assignee", json!({ "id": OF_LEO })).await;
    let got = got.unwrap();
    assert_eq!(ids(&got), ["ana", "leo", "mira"]);
    assert_eq!((got.more, got.problems.len()), (None, 0));
    let first = serde_json::to_value(&got.choices[0]).unwrap();
    let avatar = "https://avatars.githubusercontent.com/ana";
    assert_eq!(
        first,
        json!({ "id": "ana", "name": "Ana", "avatar_url": avatar })
    );
    // GitHub refuses the whole request when its author is among them.
    let got = found(&day, "reviewer", json!({ "id": OF_LEO })).await;
    assert_eq!(ids(&got.unwrap()), ["ana", "mira"]);
    let got = found(&day, "milestone", json!({ "id": PULL })).await;
    assert!(ids(&got.unwrap()).contains(&"Release 2.4"));
    let got = found(&day, "label", json!({ "id": PULL })).await.unwrap();
    assert_eq!(got.choices[0].color.as_deref(), Some("#d73a4a"));
    assert_eq!(spent(&day).1, before + 4);

    for (field, more) in [
        ("author", json!({ "id": PULL })),
        (
            "reviewer",
            json!({ "id": "issue:github.com/acme/shop#478" }),
        ),
        ("reviewer", json!({ "kind": "issue" })),
        ("label", json!({ "id": PULL, "places": ["acme/shop"] })),
        ("label", json!({ "places": vec!["acme/shop"; 11] })),
        ("label", json!({ "search": "x".repeat(101) })),
        ("label", json!({ "id": "issue:evil.test/acme/shop#1" })),
    ] {
        let refused = found(&day, field, more.clone()).await;
        assert_eq!(code(refused), "invalid", "{field} {more}");
    }
}

/// Every letter is a call, and seldom a question to GitHub.
#[tokio::test]
async fn letters_cost_nothing_once_all_names_are_known() {
    let day = day(|state| state["crowd"] = json!(300)).await;
    let (_, before) = spent(&day);
    for (search, wants, asks) in [
        ("", 10, 1),
        ("B", 1, 1),
        ("bu", 1, 1),
        ("bug ", 1, 1),
        // In no name. GitHub may still find it, and says no once.
        ("bugs", 0, 2),
        ("bugsy", 0, 2),
        // It has the label `checkout` by its description.
        ("payment", 1, 3),
    ] {
        let ask = json!({ "id": PULL, "search": search });
        let got = found(&day, "label", ask).await.unwrap();
        assert_eq!(got.choices.len(), wants, "{search}: {:?}", ids(&got));
        assert_eq!(got.more, None);
        assert_eq!(spent(&day).1, before + asks, "{search}");
    }

    // 303 people. The first hundred hold not all of them, those with c2 do.
    let (_, before) = spent(&day);
    for (search, wants, more, asks) in [
        ("", 50, Some(true), 1),
        ("c", 50, Some(true), 2),
        ("c2", 50, Some(true), 3),
        ("c21", 10, None, 3),
        ("c217", 1, None, 3),
        ("c21", 10, None, 3),
    ] {
        let ask = json!({ "id": PULL, "search": search });
        let got = found(&day, "assignee", ask).await.unwrap();
        assert_eq!((got.choices.len(), got.more), (wants, more), "{search}");
        assert_eq!(spent(&day).1, before + asks, "{search}");
    }
    // Some minutes later they are read again.
    later(Duration::from_secs(6 * 60)).await;
    let ask = json!({ "id": PULL, "search": "c21" });
    found(&day, "assignee", ask).await.unwrap();
    assert_eq!(spent(&day).1, before + 4);
}

#[tokio::test]
async fn a_filter_offers_who_is_in_the_lists_first() {
    let day = day(|_| {}).await;
    let places = json!(["acme/shop", "acme/mailer", "acme/gone"]);
    // Nobody read a list yet, and nothing is asked for it.
    let (_, before) = spent(&day);
    let got = found(&day, "author", json!({})).await.unwrap();
    assert_eq!((got.choices.len(), got.more), (0, Some(true)));
    assert_eq!(spent(&day).1, before);

    let list = json!({ "kind": "pull_request", "places": ["acme/shop", "acme/mailer"] });
    listed(&day, list).await.unwrap();
    let (_, before) = spent(&day);
    let got = found(&day, "author", json!({ "places": places })).await;
    let got = got.unwrap();
    let all = ids(&got);
    // The app is in no list of people that GitHub has. Zoe wrote nothing yet.
    assert!(all.contains(&"app/acme-agent"), "{all:?}");
    assert_eq!(all.last(), Some(&"zoe"));
    assert_eq!(got.more, Some(true), "nor does it know every author");
    let once: std::collections::BTreeSet<_> = all.iter().collect();
    assert_eq!(once.len(), all.len());
    let problem = &got.problems[0];
    assert_eq!(problem.code, ProblemCode::NotFound);
    assert_eq!(problem.place.as_deref(), Some("acme/gone"));
    // However many places, it is one request.
    assert_eq!(spent(&day).1, before + 1);
    let got = found(&day, "reviewer", json!({ "places": places })).await;
    assert!(!ids(&got.unwrap()).contains(&"app/acme-agent"));

    // Without a place: what the lists had, and no question.
    let (_, before) = spent(&day);
    let got = found(&day, "label", json!({ "search": "inv" })).await;
    let got = got.unwrap();
    assert_eq!(ids(&got), ["inventory"]);
    assert_eq!(got.choices[0].color.as_deref(), Some("#006b75"));
    assert_eq!((got.more, spent(&day).1), (Some(true), before));
}

/// No names and no word about it would look like nobody is there.
#[tokio::test]
async fn names_that_cannot_be_read_are_a_problem() {
    let day = day(|state| {
        let said = "gh: API rate limit exceeded for user ID 1. (HTTP 403)";
        state["fails"] = json!(said);
    })
    .await;
    for more in [json!({ "id": PULL }), json!({ "places": ["acme/shop"] })] {
        let got = found(&day, "label", more).await.unwrap();
        assert!(got.choices.is_empty());
        assert_eq!(got.problems[0].code, ProblemCode::RateLimited);
        assert!(got.problems[0].retry_at.is_some());
    }
}

/// An old list of names would say that they are still there to see.
#[tokio::test]
async fn names_go_with_the_access_and_with_the_time() {
    let day = day(|_| {}).await;
    let list = json!({ "kind": "pull_request", "places": ["acme/shop", "acme/mailer"] });
    listed(&day, list.clone()).await.unwrap();
    let known = || found(&day, "label", json!({}));
    assert!(ids(&known().await.unwrap()).contains(&"inventory"));
    // The shop is no longer there for this account.
    let shop = day.state()["repos"]["shop"].clone();
    day.change(|state| {
        state["repos"].as_object_mut().unwrap().remove("shop");
    });
    let got = found(&day, "label", json!({ "places": ["acme/shop"] })).await;
    let got = got.unwrap();
    assert!(got.choices.is_empty(), "{:?}", ids(&got));
    assert_eq!(got.problems[0].code, ProblemCode::NotFound);
    assert_eq!(got.more, Some(true), "what there is nobody could read");
    let left = known().await.unwrap();
    assert!(!ids(&left).contains(&"inventory") && !left.choices.is_empty());

    // It is again, and that is seen soon.
    day.change(|state| state["repos"]["shop"] = shop);
    later(Duration::from_secs(21)).await;
    let got = found(&day, "label", json!({ "places": ["acme/shop"] })).await;
    assert!(got.unwrap().problems.is_empty());
    // Nobody read a list for an hour.
    listed(&day, list).await.unwrap();
    assert!(!known().await.unwrap().choices.is_empty());
    later(Duration::from_secs(61 * 60)).await;
    assert!(known().await.unwrap().choices.is_empty());
}
