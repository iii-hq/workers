//! Checks that the branch requires and that never reported.
use super::tests::{Fake, ask_for_all_passed, check, items, set_checks, waiting};
use super::*;
use crate::webhooks::standing::{ALL_PASSED, CONFLICTING, NOT_REPORTED};
use std::time::Duration;

fn passed(id: u64, name: &str) -> Value {
    check(id, name, Some("SUCCESS"))
}
/// `tests` has passed, and GitHub blocks the merge.
fn blocked(fake: &Fake) {
    fake.pr(|pr| {
        pr["mergeable"] = json!("MERGEABLE");
        pr["mergeStateStatus"] = json!("BLOCKED");
        set_checks(pr, json!([passed(7, "tests")]));
    });
}
/// The branch protection requires `tests`, and a ruleset `lint` and `ci/build`.
fn required(fake: &Fake) {
    let checks = json!([{ "context": "lint" }, { "context": "ci/build" }]);
    let base = json!({
        "refUpdateRule": { "requiredStatusCheckContexts": ["tests"] },
        "rules": { "nodes": [{ "parameters": {} }, { "parameters": null },
            { "parameters": { "requiredStatusChecks": checks } }] },
    });
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": base }));
}
/// All three have reported.
fn complete(fake: &Fake) {
    let status = json!({ "__typename": "StatusContext", "context": "ci/build", "state": "SUCCESS",
        "targetUrl": null, "createdAt": "2026-01-01T00:09:00Z", "updatedAt": "2026-01-01T00:09:00Z" });
    fake.pr(|pr| {
        set_checks(
            pr,
            json!([passed(7, "tests"), passed(8, "lint"), status.clone()]),
        )
    });
}
/// `ci/build` as GitHub lists it before it has reported.
fn expected() -> Value {
    json!({ "__typename": "StatusContext", "context": "ci/build", "state": "EXPECTED",
        "targetUrl": null, "createdAt": "2026-01-01T00:00:00Z", "updatedAt": null })
}
/// How often the worker asked which checks are required.
fn asked(fake: &Fake) -> usize {
    let calls = fake.calls();
    let of_rules = |call: &&Value| call["variables"].get("number").is_some();
    calls.iter().filter(of_rules).count()
}
/// The commit was first seen that much earlier.
fn later(fake: &Fake, minutes: i64) {
    fake.change(|d| {
        let standing = &mut d.watches.get_mut("w1").unwrap().standing;
        standing.since.as_mut().unwrap().1 -= chrono::Duration::minutes(minutes);
    });
}
async fn look(fake: &Fake) -> Vec<String> {
    fake.s.poll(true).await.unwrap();
    waiting(fake)
}
const NONE: [&str; 0] = [];

// Prevents: "all passed" while GitHub waits for a check that never reported.
#[tokio::test]
async fn a_required_check_that_is_missing_holds_all_passed_back() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    required(&fake);
    blocked(&fake);
    assert_eq!(look(&fake).await, NONE);
    assert_eq!(asked(&fake), 1);
    // It is said which, once.
    later(&fake, 15);
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    let text = items(&fake)[0].detail.clone().unwrap().body.unwrap();
    assert!(text.ends_with(":\nci/build\nlint"), "{text}");
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    complete(&fake);
    assert_eq!(look(&fake).await, [NOT_REPORTED, ALL_PASSED]);
    look(&fake).await;
    assert_eq!(asked(&fake), 1, "the answer is kept for later looks");
}

// Prevents: "all passed" right after a push, before GitHub knows whether it can
// be merged, or on a draft, a branch that is behind or one with conflicts.
#[tokio::test]
async fn a_missing_check_counts_whatever_else_holds_the_merge_back() {
    for state in ["UNKNOWN", "DRAFT", "BEHIND", "DIRTY"] {
        let fake = Fake::started().await;
        ask_for_all_passed(&fake);
        required(&fake);
        blocked(&fake);
        fake.pr(|pr| pr["mergeStateStatus"] = json!(state));
        let told = look(&fake).await;
        assert!(!told.iter().any(|kind| kind == ALL_PASSED), "{state}");
        assert_eq!(asked(&fake), 1, "{state}");
        complete(&fake);
        let told = look(&fake).await;
        assert!(told.iter().any(|kind| kind == ALL_PASSED), "{state}");
    }
}

// Prevents: a lost connection taken for "nothing is required".
#[tokio::test]
async fn trouble_that_passes_is_no_answer() {
    for trouble in [
        json!("error connecting to api.github.com"),
        json!("gh: API rate limit exceeded for user ID 1. (HTTP 403)"),
        // Of the rules alone, beside an answer.
        json!({ "failed": "Something went wrong while executing your query." }),
    ] {
        let fake = Fake::started().await;
        ask_for_all_passed(&fake);
        blocked(&fake);
        fake.edit(|state| state["rules"] = json!({ "owner/repo#1": trouble }));
        assert_eq!(look(&fake).await, NONE, "{trouble}");
        let nothing = json!({ "refUpdateRule": null, "rules": { "nodes": [] } });
        fake.edit(|state| state["rules"] = json!({ "owner/repo#1": nothing }));
        assert_eq!(look(&fake).await, [ALL_PASSED], "{trouble}");
        assert_eq!(asked(&fake), 2);
    }
}

// Prevents: a request at every look, and an answer that is kept for good.
#[tokio::test]
async fn the_answer_is_kept_for_a_while_for_one_commit() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    required(&fake);
    blocked(&fake);
    look(&fake).await;
    look(&fake).await;
    // Nor does the same call for the running watch ask again.
    fake.watch("w1", 1).await.unwrap();
    assert_eq!(asked(&fake), 1);
    let thing: Thing = (Topic::PullRequest, "owner/repo".into(), 1);
    let about = |head: &str, base: &str| (head.to_owned(), base.to_owned());
    let now = Instant::now();
    let kept = fake.s.clock.lock().await.required.clone();
    assert!(kept.names(&thing, &about("head-1", "main"), now).is_some());
    let later = now + Duration::from_secs(15 * 60);
    assert_eq!(kept.names(&thing, &about("head-1", "main"), later), None);
    fake.pr(|pr| pr["headRefOid"] = json!("head-2"));
    blocked(&fake);
    look(&fake).await;
    assert_eq!(asked(&fake), 2);
    // Another branch has its own rules.
    fake.pr(|pr| pr["baseRefName"] = json!("release"));
    look(&fake).await;
    assert_eq!(asked(&fake), 3);
    // Nobody watches it any more.
    let request = serde_json::from_value(json!({ "watch_id": "w1" })).unwrap();
    fake.s.unwatch(request).await.unwrap();
    fake.s.poll(true).await.unwrap();
    let kept = fake.s.clock.lock().await.required.clone();
    assert_eq!(
        kept.names(&thing, &about("head-2", "release"), Instant::now()),
        None
    );
}

// Prevents: silence about a required status because GitHub lists it as expected.
#[tokio::test]
async fn a_status_that_is_only_expected_has_not_reported() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    blocked(&fake);
    let expected = expected();
    // Another one still runs: that is why it is not over.
    fake.pr(|pr| set_checks(pr, json!([check(7, "tests", None), expected])));
    look(&fake).await;
    later(&fake, 15);
    assert_eq!(look(&fake).await, NONE);
    fake.pr(|pr| set_checks(pr, json!([passed(7, "tests"), expected])));
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    let text = items(&fake)[0].detail.clone().unwrap().body.unwrap();
    assert!(text.ends_with(":\nci/build"), "{text}");
    complete(&fake);
    assert_eq!(look(&fake).await, [NOT_REPORTED, ALL_PASSED]);
}

// Prevents: only some of the missing checks named, and the others never.
#[tokio::test]
async fn all_that_are_missing_are_named_or_none_yet() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    blocked(&fake);
    fake.pr(|pr| set_checks(pr, json!([expected()])));
    let trouble = "error connecting to api.github.com";
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": trouble }));
    look(&fake).await;
    later(&fake, 15);
    assert_eq!(look(&fake).await, NONE);
    required(&fake);
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    let text = items(&fake)[0].detail.clone().unwrap().body.unwrap();
    assert!(text.ends_with(":\nci/build\nlint\ntests"), "{text}");
    complete(&fake);
    assert_eq!(look(&fake).await, [NOT_REPORTED, ALL_PASSED]);
}

// Prevents: a watch that begins with a check missing taking "all passed" for
// where it started from, and never saying so.
#[tokio::test]
async fn a_watch_that_begins_with_one_missing_tells_when_it_is_there() {
    let fake = Fake::new().await;
    ask_for_all_passed(&fake);
    required(&fake);
    blocked(&fake);
    fake.watch("w1", 1).await.unwrap();
    assert_eq!(waiting(&fake), NONE);
    complete(&fake);
    assert_eq!(look(&fake).await, [ALL_PASSED]);
}

// Prevents: silence where the login may not read the rules, where an older
// server does not know them, or where a review is all that is missing.
#[tokio::test]
async fn without_a_missing_name_all_passed_is_told_as_before() {
    let old = json!("gh: Field 'rules' doesn't exist on type 'Ref'");
    let nothing = json!({ "refUpdateRule": null, "rules": { "nodes": [] } });
    for rules in [None, Some(old), Some(nothing)] {
        let fake = Fake::started().await;
        ask_for_all_passed(&fake);
        if let Some(rules) = &rules {
            fake.edit(|state| state["rules"] = json!({ "owner/repo#1": rules }));
        }
        blocked(&fake);
        assert_eq!(look(&fake).await, [ALL_PASSED], "{rules:?}");
        assert_eq!(asked(&fake), 1);
    }
}

// Prevents: a request with every look for something nobody wants to hear, and an
// observer that asks later never hearing it.
#[tokio::test]
async fn nobody_asks_nothing_is_asked_or_told() {
    let fake = Fake::started().await;
    required(&fake);
    blocked(&fake);
    look(&fake).await;
    later(&fake, 15);
    assert_eq!(look(&fake).await, NONE);
    assert!(
        fake.kinds()
            .iter()
            .all(|kind| kind == "check_run:completed")
    );
    assert_eq!(asked(&fake), 0);
    ask_for_all_passed(&fake);
    complete(&fake);
    assert_eq!(look(&fake).await, [ALL_PASSED]);
}

// Prevents: whoever waits for green waiting until the watch ends, because no
// check ever starts.
#[tokio::test]
async fn no_check_at_all_is_told_once_per_commit() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    assert_eq!(look(&fake).await, NONE);
    later(&fake, 14);
    assert_eq!(look(&fake).await, NONE);
    fake.restart().await;
    later(&fake, 1);
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    let text = items(&fake)[0].detail.clone().unwrap().body.unwrap();
    assert!(text.starts_with("No check at all"), "{text}");
    fake.restart().await;
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    // The next commit has its own 15 minutes.
    fake.pr(|pr| {
        pr["headRefOid"] = json!("head-2");
        set_checks(pr, json!([]));
    });
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    later(&fake, 15);
    assert_eq!(look(&fake).await, [NOT_REPORTED, NOT_REPORTED]);
    assert_eq!(asked(&fake), 0);
}

// Prevents: "no check has reported" where the conflict is why, or where the
// login may not read them.
#[tokio::test]
async fn what_explains_the_silence_is_not_told_as_missing_checks() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    fake.pr(|pr| {
        pr["mergeable"] = json!("CONFLICTING");
        pr["mergeStateStatus"] = json!("DIRTY");
    });
    look(&fake).await;
    later(&fake, 60);
    assert_eq!(look(&fake).await, [CONFLICTING]);
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    fake.edit(|state| state["kept"]["owner/repo#1"] = json!("not accessible"));
    look(&fake).await;
    later(&fake, 60);
    assert_eq!(look(&fake).await, NONE);
}
