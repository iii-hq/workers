//! What is attached to a pull request, against `tests/fixtures/demo-gh.py`.

use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::can_tests::{day, item, opened};
use super::changes_tests::code;
use super::format::ProblemCode;
use super::read::read;
use super::read_tests::PULL;
use super::reports::{ReportKind, ReportResponse, ReportsResponse, report, reports};
use super::tests::{later, reset, spent};
use crate::reads::artifacts;
use crate::reads::demo::{Day, asked};

const HEAD: &str = "9f2c1ab000000000000000000000000000000000";
const NEWER: &str = "eeeeeee000000000000000000000000000000000";
const PAGE: &str = "https://github.com/acme/shop/pull/482/artifacts/1";

fn of(more: Value) -> Value {
    let mut request = json!({ "id": PULL });
    let more = more.as_object().unwrap().clone();
    request.as_object_mut().unwrap().extend(more);
    request
}

async fn list(day: &Day, more: Value) -> Result<ReportsResponse, Error> {
    reports(&day.cfg, &asked(of(more))).await
}

async fn one(day: &Day, more: Value) -> Result<ReportResponse, Error> {
    report(&day.cfg, &asked(of(more))).await
}

#[tokio::test]
async fn a_list_says_what_is_attached_and_how_old_it_is() {
    let day = day(|_| {}).await;
    let got = list(&day, json!({})).await.unwrap();
    assert!(got.available && got.why.is_none());
    assert!(got.problems.is_empty() && got.late.is_none());
    assert_eq!(got.head_sha.as_deref(), Some(HEAD));
    let ids: Vec<_> = got.reports.iter().map(|r| r.report.as_str()).collect();
    assert_eq!(ids, ["1", "3", "2"]);
    let first = &got.reports[0];
    assert_eq!((first.kind, first.url.as_str()), (ReportKind::Report, PAGE));
    // The whole id, which `github::items::files` takes as a `commit`.
    assert_eq!(
        (first.commit.as_deref(), first.behind),
        (Some(HEAD), Some(0))
    );
    assert!(first.pictures.is_some_and(|n| n > 0) && first.videos.is_some());
    assert!(first.excerpt.is_some());
    // Nobody looked into the page, so nothing says that it has no pictures.
    let page = serde_json::to_value(&got.reports[2]).unwrap();
    assert_eq!(
        (&page["kind"], &page["behind"]),
        (&json!("page"), &json!(1))
    );
    for field in ["pictures", "videos", "excerpt"] {
        assert!(page.get(field).is_none(), "{field}");
    }

    // The read of `github::pr::artifacts` is this one.
    let before = spent(&day);
    let by_number = asked(json!({ "repo": "Acme/Shop", "number": 482 }));
    artifacts::artifacts(&day.cfg, &by_number).await.unwrap();
    assert_eq!(spent(&day), before);
}

#[tokio::test]
async fn a_report_has_its_text_and_a_page_has_none() {
    let day = day(|_| {}).await;
    let got = one(&day, json!({ "report": "1" })).await.unwrap();
    let versions: Vec<_> = got.versions.iter().map(|v| v.version.as_str()).collect();
    assert_eq!((got.version.as_str(), versions), ("3", vec!["1", "2", "3"]));
    assert_eq!(got.versions[2].commit.as_deref(), Some(HEAD));
    let text = got.text.unwrap();
    assert!(text.value.starts_with("Recorded on staging"));
    assert_eq!(
        (text.markup.as_str(), text.base_url.as_deref(), text.cut),
        ("markdown", Some(PAGE), None)
    );
    let old = json!({ "report": "1", "version": "1" });
    let old = one(&day, old).await.unwrap();
    assert!(old.text.unwrap().value.starts_with("The first try."));

    let page = one(&day, json!({ "report": "2" })).await.unwrap();
    let page = serde_json::to_value(page).unwrap();
    assert_eq!(
        (&page["kind"], &page["text"]),
        (&json!("page"), &Value::Null)
    );
    assert!(page.as_object().unwrap().contains_key("text"));
}

#[tokio::test]
async fn a_wrong_question_is_refused_and_asks_nothing() {
    let day = day(|_| {}).await;
    let before = spent(&day);
    for wrong in [
        "",
        "x",
        "0",
        "1/../2",
        "1?x=y",
        "https://stranger.example/1",
    ] {
        for more in [
            json!({ "report": wrong }),
            json!({ "report": "1", "version": wrong }),
        ] {
            assert_eq!(code(one(&day, more).await), "invalid", "{wrong}");
        }
    }
    let issue = json!({ "id": "issue:github.com/acme/shop#478" });
    assert_eq!(code(list(&day, issue).await), "invalid");
    let leo = json!({ "account": "leo" });
    assert_eq!(code(list(&day, leo).await), "invalid");
    assert_eq!(spent(&day), before);

    let ana = json!({ "account": "ana" });
    assert_eq!(list(&day, ana).await.unwrap().reports.len(), 3);
    for gone in [
        json!({ "report": "9" }),
        json!({ "report": "1", "version": "9" }),
    ] {
        match one(&day, gone).await {
            Err(Error::Remote { code, message, .. }) => {
                assert_eq!(code, "not_found");
                assert!(message.contains("of acme/shop#482"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn no_such_tab_is_an_answer_and_a_failure_is_a_problem() {
    let day = day(|state| state["no_artifacts"] = json!(true)).await;
    let got = list(&day, json!({})).await.unwrap();
    assert!(!got.available && got.why.is_some());
    assert!(got.reports.is_empty() && got.problems.is_empty());

    // A pull request that is not there is no tab that is not there.
    let gone = json!({ "id": "pull_request:github.com/acme/shop#9999" });
    let got = list(&day, gone).await.unwrap();
    assert!(got.available && got.head_sha.is_none());
    assert_eq!(got.problems[0].code, ProblemCode::NotFound);

    let reset = reset();
    day.change(|state| {
        state["no_artifacts"] = json!(false);
        state["fails"] = json!("gh: API rate limit exceeded for user ID 1. (HTTP 403)");
        state["rate"] = json!({ "limit": 5000, "remaining": 0, "resetAt": reset });
    });
    let other = json!({ "id": "pull_request:github.com/acme/shop#481" });
    let got = list(&day, other).await.unwrap();
    assert!(got.available && got.reports.is_empty() && got.late.is_none());
    assert_eq!(got.problems[0].code, ProblemCode::RateLimited);
    assert_eq!(got.problems[0].retry_at.as_ref(), Some(&reset));
}

#[tokio::test]
async fn an_older_list_stays_and_says_that_it_is_one() {
    let day = day(|_| {}).await;
    let before = list(&day, json!({})).await.unwrap();
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    later(Duration::from_secs(30)).await;
    let got = list(&day, json!({})).await.unwrap();
    assert_eq!(got.reports, before.reports);
    let late = got.late.unwrap();
    assert_eq!(late.since, before.read_at);
    assert_eq!(late.problem.code, ProblemCode::Unavailable);
}

// Prevents: a later version is in the list, and its text is that of the one
// before it, which a page then keeps as the new one.
#[tokio::test]
async fn after_a_newer_list_a_report_is_not_the_version_from_before_it() {
    let day = day(|_| {}).await;
    list(&day, json!({})).await.unwrap();
    let first = json!({ "report": "1" });
    assert_eq!(one(&day, first.clone()).await.unwrap().version, "3");
    // Nobody pushed.
    day.change(|state| {
        let versions = &mut item(state, 482)["artifacts"][0]["versions"];
        let next = json!(["2026-12-18T17:20:00Z", "9f2c1ab", "The fourth try."]);
        versions.as_array_mut().unwrap().push(next);
    });
    later(Duration::from_secs(5)).await;
    let got = list(&day, json!({ "fresh": true })).await.unwrap();
    assert_eq!(got.reports[0].updated_at, "2026-12-18T17:20:00Z");
    let got = one(&day, first.clone()).await.unwrap();
    assert_eq!(got.version, "4");
    assert_eq!(got.text.unwrap().value, "The fourth try.");

    // An older list says nothing of what came since.
    day.change(|state| state["fails"] = json!("error connecting to api.github.com"));
    later(Duration::from_secs(5)).await;
    let got = list(&day, json!({ "fresh": true })).await.unwrap();
    assert!(got.late.is_some());
    assert!(one(&day, first.clone()).await.unwrap().late.is_none());
    // The place is the item, as in every problem.
    later(Duration::from_secs(30)).await;
    let late = one(&day, first).await.unwrap().late.unwrap();
    assert_eq!(late.problem.place.as_deref(), Some("acme/shop#482"));
}

/// Somebody pushes to #482.
fn push(state: &mut Value) {
    let pull = item(state, 482);
    pull["sha"] = json!("eeeeeee");
    let talk = pull["talk"].as_array_mut().unwrap();
    let last = talk
        .iter()
        .rfind(|entry| entry["__typename"] == "PullRequestCommit");
    let mut pushed = last.unwrap().clone();
    pushed["commit"]["oid"] = json!(NEWER);
    pushed["commit"]["abbreviatedOid"] = json!("eeeeeee");
    talk.push(pushed);
}

/// The list was read before anybody opened the pull request.
#[tokio::test]
async fn the_first_read_of_an_item_makes_an_older_list_old() {
    let day = Day::new().await;
    let before = list(&day, json!({})).await.unwrap();
    assert_eq!(before.head_sha.as_deref(), Some(HEAD));
    day.change(push);
    later(Duration::from_secs(5)).await;
    opened(&day, PULL).await;
    let got = list(&day, json!({})).await.unwrap();
    assert_eq!(got.head_sha.as_deref(), Some(NEWER));
}

// Prevents: a page sees a new commit and asks for the reports again, and gets the
// list from a moment before, in which the old pictures are of the newest commit.
#[tokio::test]
async fn after_a_new_commit_nobody_gets_the_list_from_before_it() {
    let day = day(|_| {}).await;
    opened(&day, PULL).await;
    let before = list(&day, json!({})).await.unwrap();
    assert_eq!(before.reports[0].behind, Some(0));
    day.change(push);
    later(Duration::from_secs(5)).await;
    let now = asked(json!({ "id": PULL, "fresh": true }));
    let now = read(&day.cfg, &now).await.unwrap();
    assert_eq!(now.item.branch.unwrap().head_sha, NEWER);
    let got = list(&day, json!({})).await.unwrap();
    assert_eq!(got.head_sha.as_deref(), Some(NEWER));
    assert_eq!(got.reports[0].behind, Some(1));
}
