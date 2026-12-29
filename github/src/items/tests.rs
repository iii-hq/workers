//! The items against `tests/fixtures/demo-gh.py`, a gh that carries out the
//! queries over one day of a company that does not exist, and counts what
//! GitHub would charge for each.

use std::sync::Arc;
use std::time::Duration;

use chrono::{SecondsFormat, TimeDelta, Utc};
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::format::{MergeState, ProblemCode, ReviewState};
use super::list::{ListResponse, list};
use super::sources::sources;
use crate::reads::demo::{Day, asked};
use crate::reads::gh::args;

/// What GitHub was asked, as gh was run for it, and the points of all of it.
pub(super) fn spent(day: &Day) -> (usize, u64) {
    let points = day.state()["points"].as_array().cloned();
    let points = points.unwrap_or_default();
    (points.len(), points.iter().filter_map(Value::as_u64).sum())
}

pub(super) async fn listed(day: &Day, request: Value) -> Result<ListResponse, Error> {
    list(&Arc::new(day.cfg.clone()), &asked(request)).await
}

pub(super) fn labels(list: &ListResponse) -> Vec<&str> {
    list.items.iter().map(|item| item.label.as_str()).collect()
}

/// The clock goes on, and gh runs at its own pace.
pub(super) async fn later(by: Duration) {
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
}

pub(super) const TWO_MINUTES: Duration = Duration::from_secs(120);

/// There are points again, sooner than GitHub had said.
pub(super) fn plenty(day: &Day) {
    let rate = json!({ "limit": 5000, "remaining": 4990, "resetAt": reset() });
    day.change(|state| state["rate"] = rate.clone());
    crate::reads::limit::saw(&day.cfg, None, &json!({ "rateLimit": rate }));
}

/// When the hour starts over, in GitHub's words: 40 minutes from now.
pub(super) fn reset() -> String {
    let at = Utc::now() + TimeDelta::minutes(40);
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[tokio::test]
async fn what_is_mine_is_one_request_and_each_item_is_there_once() {
    let day = Day::new().await;
    let got = listed(&day, json!({ "kind": "pull_request" })).await;
    let got = got.unwrap();
    // By ana, assigned to ana, or waiting for ana's review; the last first.
    assert_eq!(labels(&got), ["#482", "#96", "#212", "#477"]);
    assert!(got.problems.is_empty() && got.late.is_none() && got.next.is_none());
    assert_eq!(got.total, None, "two of the searches can find one");
    // Who gh is, the page, and what its rows have.
    assert_eq!(spent(&day), (3, 3));

    let first = serde_json::to_value(&got.items[0]).unwrap();
    assert_eq!(first["id"], "pull_request:github.com/acme/shop#482");
    assert_eq!(
        (&first["host"], &first["account"], &first["private"]),
        (&json!("github.com"), &json!("ana"), &json!(true))
    );
    assert_eq!(
        first["checks"],
        json!({ "total": 5, "passed": 4, "failed": 1, "running": 0 })
    );
    assert_eq!(first["assignees"][0]["id"], "ana");
    assert_eq!(first["labels"][0]["color"], "#006b75");
    assert_eq!(first["branch"]["head"], "warehouse-backoff");
    assert_eq!(first["branch"]["head_sha"].as_str().unwrap().len(), 40);
    assert_eq!(
        first["fields"],
        json!([{ "name": "milestone", "value": "Release 2.4" }])
    );
    let review = |n: usize| got.items[n].review.clone().unwrap();
    assert_eq!(review(0).state, ReviewState::Approved);
    assert_eq!(review(2).wants_me, Some(true));
}

/// 1 point every two minutes: GitHub counts connections, and the page has none
/// but the searches themselves.
#[tokio::test]
async fn an_open_list_costs_little_while_nothing_happens() {
    // Who gh is, the first page and its rows, and the page 29 times. One of the
    // pull requests has a check that failed: every ten minutes it is read again.
    for (request, asked) in [
        (json!({ "kind": "pull_request" }), 32 + 5),
        (
            json!({ "kind": "issue", "places": ["acme/shop", "acme/billing", "acme/mailer", "acme/docs"] }),
            32,
        ),
    ] {
        let day = Day::new().await;
        for _ in 0..30 {
            listed(&day, request.clone()).await.unwrap();
            later(TWO_MINUTES).await;
        }
        let (requests, points) = spent(&day);
        assert_eq!((requests as u64, points), (asked, asked), "{request}");
        assert!(points <= 60);
    }
}

#[tokio::test]
async fn a_full_page_costs_five_points_at_first() {
    let day = Day::new().await;
    // It becomes the day with the first question.
    sources(&day.cfg).await.unwrap();
    let pull = day.state()["items"][0].clone();
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        items.extend((0..60).map(|n| {
            let mut pull = pull.clone();
            pull["number"] = json!(1000 + n);
            pull
        }));
        state["points"] = json!([]);
    });
    let request = json!({ "kind": "pull_request", "places": ["acme/shop"] });
    let got = listed(&day, request).await.unwrap();
    assert_eq!((got.items.len(), got.total), (50, Some(66)));
    assert!(got.next.is_some());
    // The page, and what 50 new rows have, in two parts.
    assert_eq!(spent(&day), (3, 5));
}

#[tokio::test]
async fn the_same_list_in_several_windows_is_one_request() {
    let day = Day::new().await;
    let ask = || listed(&day, json!({ "kind": "issue", "places": ["acme/shop"] }));
    let (a, b, c) = tokio::join!(ask(), ask(), ask());
    assert_eq!(labels(&a.unwrap()), labels(&b.unwrap()));
    assert!(!c.unwrap().items.is_empty());
    assert_eq!(spent(&day).0, 3);
    later(Duration::from_secs(60)).await;
    let again = ask().await.unwrap();
    assert_eq!(spent(&day).0, 3, "it stands until it is time to ask again");
    assert!((1000..=120_000).contains(&again.refresh_after_ms));
}

#[tokio::test]
async fn only_what_changed_is_read_again() {
    let day = Day::new().await;
    let ask = || listed(&day, json!({ "kind": "issue", "places": ["acme/shop"] }));
    ask().await.unwrap();
    let before = spent(&day).0;
    // Somebody writes on github.com.
    day.change(|state| {
        let items = state["items"].as_array_mut().unwrap();
        let issue = items.iter_mut().find(|i| i["number"] == 484).unwrap();
        issue["labels"] = json!(["checkout"]);
        issue["updatedAt"] = json!("2026-12-18T17:25:59Z");
    });
    later(TWO_MINUTES).await;
    let got = ask().await.unwrap();
    assert_eq!(got.items[0].label, "#484");
    let names: Vec<_> = got.items[0].labels.iter().flatten().collect();
    assert_eq!((names.len(), names[0].name.as_str()), (1, "checkout"));
    assert_eq!(spent(&day).0, before + 2);
    let calls = day.state()["points"].as_array().unwrap().clone();
    assert_eq!(calls.last(), Some(&json!(1)));
}

#[tokio::test]
async fn every_page_is_reached_and_nothing_comes_twice() {
    let day = Day::new().await;
    let mut all: Vec<String> = Vec::new();
    let mut cursor = None;
    let mut pages = 0;
    loop {
        let request = json!({ "kind": "pull_request", "limit": 1, "cursor": cursor });
        let page = listed(&day, request).await.unwrap();
        all.extend(page.items.into_iter().map(|item| item.label));
        pages += 1;
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
        assert!(pages < 20, "{all:?}");
    }
    let mut once = all.clone();
    once.sort();
    once.dedup();
    assert_eq!(once, ["#212", "#477", "#482", "#96"]);
    // A cursor of another list.
    let first = json!({ "kind": "issue", "places": ["acme/shop"], "limit": 2 });
    let next = listed(&day, first).await.unwrap().next;
    let other = json!({ "kind": "issue", "places": ["acme/docs"], "limit": 2, "cursor": next });
    let Err(Error::Remote { code, .. }) = listed(&day, other).await else {
        panic!("it went on in another list");
    };
    assert_eq!(code, "invalid");
}

#[tokio::test]
async fn states_filters_and_order() {
    let day = Day::new().await;
    let of = |more: Value| {
        let mut request = json!({ "kind": "pull_request", "places": ["acme/shop"] });
        for (name, value) in more.as_object().unwrap() {
            request[name] = value.clone();
        }
        let day = &day;
        async move {
            let got = listed(day, request).await.unwrap();
            labels(&got).join(" ")
        }
    };
    assert_eq!(of(json!({ "state": "merged" })).await, "#475 #471");
    assert_eq!(of(json!({ "state": "closed" })).await, "");
    assert_eq!(of(json!({ "filters": { "draft": true } })).await, "#474");
    assert_eq!(of(json!({ "search": "#470" })).await, "#470");
    let filters = json!({ "filters": { "labels": ["release 2.4"], "not_labels": ["inventory"] } });
    assert_eq!(of(filters).await, "#470");
    let failed = json!({ "filters": { "checks": "failed" }, "sort": "oldest" });
    assert_eq!(of(failed).await, "#482");
    assert_eq!(
        of(json!({ "filters": { "author": "app/acme-agent" }, "sort": "oldest" })).await,
        "#474 #482"
    );
    // A place that somebody wrote among the words is none. GitHub takes it for
    // one more, and what it brings from there is left out.
    let sly = json!({ "search": "repo:acme/billing" });
    let own = of(json!({})).await;
    assert!(!own.is_empty() && !own.contains("#209"), "{own}");
    assert_eq!(of(sly.clone()).await, own);
    // GitHub counts it all the same, so nobody is told how many there are.
    let mut counted = json!({ "kind": "pull_request", "places": ["acme/shop"] });
    assert!(listed(&day, counted.clone()).await.unwrap().total.is_some());
    counted["search"] = sly["search"].clone();
    assert_eq!(listed(&day, counted).await.unwrap().total, None);

    let issue = json!({ "kind": "issue", "filters": { "draft": true } });
    let got = listed(&day, issue).await.unwrap();
    assert_eq!(got.unsupported, ["draft"]);
    assert!(got.items.is_empty());
}

#[tokio::test]
async fn a_repository_that_is_not_there_is_named() {
    let day = Day::new().await;
    let request = json!({ "kind": "pull_request", "places": ["acme/docs", "acme/gone"] });
    let got = listed(&day, request).await.unwrap();
    assert_eq!(labels(&got), ["#58"]);
    let [problem] = &got.problems[..] else {
        panic!("{:?}", got.problems);
    };
    assert_eq!(problem.code, ProblemCode::NotFound);
    assert_eq!(problem.place.as_deref(), Some("acme/gone"));
    assert_eq!(problem.account.as_deref(), Some("ana"));
    assert_eq!(
        problem.message,
        "acme/gone was not found, or ana can't see it."
    );
}

/// At the last tenth of the hour's points a list says what it last knew, until
/// when it waits, and leaves the rest to the person.
#[tokio::test]
async fn at_the_limit_a_list_keeps_what_it_knew() {
    let day = Day::new().await;
    let ask = |kind: &str| listed(&day, json!({ "kind": kind, "places": ["acme/shop"] }));
    let before = ask("pull_request").await.unwrap();
    let reset = reset();
    day.change(|state| {
        state["rate"] = json!({ "limit": 5000, "remaining": 500, "resetAt": reset });
    });
    later(TWO_MINUTES).await;
    // This answer says that only a tenth is left.
    assert!(ask("pull_request").await.unwrap().late.is_none());
    let requests = spent(&day).0;
    later(TWO_MINUTES * 5).await;
    let got = ask("pull_request").await.unwrap();
    assert_eq!(labels(&got), labels(&before));
    let late = got.late.unwrap();
    assert_eq!(late.problem.code, ProblemCode::RateLimited);
    assert_eq!(late.problem.retry_at.as_ref(), Some(&reset));
    let at = format!("go on at {} UTC", &reset[11..16]);
    assert!(late.problem.message.contains(&at));
    assert!(got.refresh_after_ms > 30 * 60_000);
    // One that was never read has nothing to show: it says why and until when,
    // and is no empty list.
    let got = ask("issue").await.unwrap();
    assert!(got.items.is_empty() && got.next.is_none() && got.late.is_none());
    let [problem] = &got.problems[..] else {
        panic!("{:?}", got.problems);
    };
    assert_eq!(problem.code, ProblemCode::RateLimited);
    assert_eq!(problem.retry_at.as_ref(), Some(&reset));
    assert!(problem.message.contains(&at));
    assert!(got.refresh_after_ms > 30 * 60_000);
    assert_eq!(spent(&day).0, requests, "GitHub was not asked again");
}

/// GitHub itself refuses: when it goes on is asked for, which costs nothing.
#[tokio::test]
async fn a_refusal_says_until_when() {
    let day = Day::new().await;
    let ask = || listed(&day, json!({ "kind": "pull_request" }));
    let before = ask().await.unwrap();
    let reset = reset();
    day.change(|state| {
        state["fails"] = json!("gh: API rate limit exceeded for user ID 1. (HTTP 403)");
        state["rate"] = json!({ "limit": 5000, "remaining": 0, "resetAt": reset });
    });
    later(TWO_MINUTES).await;
    let got = ask().await.unwrap();
    assert_eq!(labels(&got), labels(&before));
    let late = got.late.unwrap();
    assert_eq!(late.problem.retry_at.as_ref(), Some(&reset));
}

/// There are points left: it is not the hour that is used up.
#[tokio::test]
async fn a_secondary_limit_is_called_one() {
    let day = Day::new().await;
    let ask = || listed(&day, json!({ "kind": "pull_request" }));
    ask().await.unwrap();
    day.change(|state| {
        state["fails"] = json!("gh: You have exceeded a secondary rate limit. (HTTP 403)");
    });
    later(TWO_MINUTES).await;
    let got = ask().await.unwrap();
    let late = got.late.unwrap();
    assert_eq!(late.problem.code, ProblemCode::RateLimited);
    assert!(late.problem.message.contains("its secondary limit"));
    assert!(late.problem.retry_at.is_some());
    assert!(got.refresh_after_ms <= 60_000);
}

#[tokio::test]
async fn the_sources_say_what_they_take_and_what_is_wrong() {
    let mut day = Day::new().await;
    let got = sources(&day.cfg).await.unwrap();
    let [source] = &got.sources[..] else {
        panic!("{:?}", got.sources);
    };
    assert_eq!(source.id, "github:default");
    assert_eq!(
        (source.host.as_str(), source.account.as_deref()),
        ("github.com", Some("ana"))
    );
    assert_eq!(source.me.as_deref(), Some("ana"));
    assert!(source.problem.is_none() && source.reports);
    sources(&day.cfg).await.unwrap();
    assert_eq!(spent(&day), (1, 1), "who somebody is stays");

    // A second host is a source of its own, and gh's own is not there twice.
    day.cfg.allowed_hosts = vec!["github.com".into(), "GHE.example.com".into()];
    let got = sources(&day.cfg).await.unwrap().sources;
    let ids: Vec<_> = got.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["github:default", "github:ghe.example.com"]);
    assert_eq!(got[1].host, "ghe.example.com");

    // Nobody is signed in: it is there, and says what to do.
    day.cfg.allowed_hosts.clear();
    day.cfg.gh_executable = "/usr/bin/false".into();
    day.cfg.token.clear();
    let got = sources(&day.cfg).await.unwrap();
    let problem = got.sources[0].problem.as_ref().unwrap();
    assert_eq!(problem.code, ProblemCode::NotSignedIn);
    let sign_in = Some("https://github.com/settings/tokens");
    assert_eq!(problem.sign_in_url.as_deref(), sign_in);
    assert_eq!(got.sources[0].me, None);
    // A list says the same, and only a wrong question fails.
    let got = listed(&day, json!({ "kind": "issue" })).await.unwrap();
    assert!(got.items.is_empty());
    assert_eq!(got.problems[0].code, ProblemCode::NotSignedIn);
    assert_eq!(got.problems[0].sign_in_url.as_deref(), sign_in);
    let wrong = json!({ "kind": "issue", "filters": { "author": "a b" } });
    assert!(listed(&day, wrong).await.is_err());
}

#[tokio::test]
async fn two_hosts_are_one_list_and_each_row_says_where_it_is() {
    let mut day = Day::new().await;
    day.cfg.allowed_hosts = vec!["ghe.example.com".into()];
    let got = listed(&day, json!({ "kind": "pull_request" })).await;
    let got = got.unwrap();
    // The same four on either, by when they were updated.
    assert_eq!(got.items.len(), 8);
    let hosts: Vec<_> = got.items.iter().map(|i| i.host.as_str()).collect();
    assert_eq!(hosts.iter().filter(|h| **h == "github.com").count(), 4);
    let ids: std::collections::BTreeSet<_> = got.items.iter().map(|i| &i.id).collect();
    assert_eq!(ids.len(), 8);
    let one = json!({ "kind": "pull_request", "sources": ["github:ghe.example.com"] });
    let got = listed(&day, one).await.unwrap();
    assert!(got.items.iter().all(|i| i.host == "ghe.example.com"));
    let none = json!({ "kind": "issue", "sources": ["gitlab:x"] });
    assert!(listed(&day, none).await.is_err());
}

/// A page sends every service its places with the host.
#[tokio::test]
async fn a_place_can_have_its_host_before_it() {
    let mut day = Day::new().await;
    let ask = |places: Value| json!({ "kind": "pull_request", "places": places });
    let plain = listed(&day, ask(json!(["acme/shop"]))).await.unwrap();
    let before = spent(&day);
    let named = ask(json!(["GitHub.com/acme/shop", "acme/shop"]));
    let got = listed(&day, named).await.unwrap();
    assert!(got.problems.is_empty(), "{:?}", got.problems);
    assert!(!labels(&got).is_empty());
    assert_eq!(labels(&got), labels(&plain));
    assert_eq!(spent(&day), before, "it is the same question");

    // Each goes to its own host, and one that is connected and was not chosen
    // is not asked.
    day.cfg.allowed_hosts = vec!["ghe.example.com".into()];
    crate::repo::allow_hosts(&day.cfg.allowed_hosts);
    let both = json!(["github.com/acme/shop", "ghe.example.com/acme/shop"]);
    let got = listed(&day, ask(both.clone())).await.unwrap();
    let hosts: std::collections::BTreeSet<_> = got.items.iter().map(|i| &*i.host).collect();
    assert_eq!(hosts.len(), 2);
    let mut one = ask(both);
    one["sources"] = json!(["github:ghe.example.com"]);
    let got = listed(&day, one).await.unwrap();
    assert!(got.items.iter().all(|i| i.host == "ghe.example.com"));
    assert_eq!(got.problems[0].code, ProblemCode::Invalid);
    assert_eq!(
        got.problems[0].place.as_deref(),
        Some("github.com/acme/shop")
    );
}

#[tokio::test]
async fn a_write_makes_the_next_list_new() {
    let day = Day::new().await;
    let ask = || {
        listed(
            &day,
            json!({ "kind": "pull_request", "places": ["acme/shop"] }),
        )
    };
    let before = ask().await.unwrap();
    let ready = |list: &ListResponse| list.items[0].merge.as_ref().unwrap().state;
    assert_eq!(ready(&before), MergeState::Blocked);
    let more = ["pr", "comment", "474", "-R", "acme/shop", "--body", "Soon."];
    day.gh(args(more)).await;
    crate::reads::forget();
    let after = ask().await.unwrap();
    assert_eq!(after.items[0].label, "#474");
    assert_eq!(after.items[0].comments, Some(1));
}
