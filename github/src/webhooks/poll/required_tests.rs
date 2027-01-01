//! Checks that the branch requires: they never reported, or only they passed.
use super::tests::{Fake, ask_for_all_passed, check, items, of_app, set_checks, waiting};
use super::*;
use crate::webhooks::standing::{ALL_PASSED, CONFLICTING, NOT_REPORTED, REQUIRED_PASSED};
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
    complete_beside(fake, vec![]);
}
/// They have, and there are `others`.
fn complete_beside(fake: &Fake, others: Vec<Value>) {
    let status = json!({ "__typename": "StatusContext", "context": "ci/build", "state": "SUCCESS",
        "targetUrl": null, "createdAt": "2026-01-01T00:09:00Z", "updatedAt": "2026-01-01T00:09:00Z" });
    let mut checks = vec![passed(7, "tests"), passed(8, "lint"), status];
    checks.extend(others);
    fake.pr(|pr| set_checks(pr, json!(checks)));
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

// Prevents: silence for as long as an optional check waits, runs or has failed.
#[tokio::test]
async fn the_required_ones_have_passed_although_another_has_not() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    required(&fake);
    // GitHub lets it in, and says that something else has not passed.
    fake.pr(|pr| pr["mergeStateStatus"] = json!("UNSTABLE"));
    // One of them is missing.
    let docs = check(9, "docs", None);
    fake.pr(|pr| set_checks(pr, json!([passed(7, "tests"), passed(8, "lint"), docs])));
    assert_eq!(look(&fake).await, NONE);
    complete_beside(&fake, vec![docs]);
    assert_eq!(look(&fake).await, [REQUIRED_PASSED]);
    let text = items(&fake)[0].detail.clone().unwrap().body.unwrap();
    assert!(text.ends_with(":\ndocs: in_progress"), "{text}");
    // Once, also when the other one then fails.
    fake.restart().await;
    complete_beside(&fake, vec![check(9, "docs", Some("FAILURE"))]);
    assert_eq!(look(&fake).await, [REQUIRED_PASSED, "ci.failed"]);
    assert_eq!(asked(&fake), 1);
    complete(&fake);
    let told = [REQUIRED_PASSED, "ci.failed", ALL_PASSED];
    assert_eq!(look(&fake).await, told);
}

// Prevents: silence about the repair of a required check that failed later.
#[tokio::test]
async fn after_a_required_one_failed_both_are_told_again() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    required(&fake);
    let docs = || vec![check(9, "docs", None)];
    complete_beside(&fake, docs());
    assert_eq!(look(&fake).await, [REQUIRED_PASSED]);
    complete(&fake);
    assert_eq!(look(&fake).await, [REQUIRED_PASSED, ALL_PASSED]);
    fake.restart().await;
    // It runs again beside the one that passed, which is no news yet.
    complete_beside(&fake, docs());
    assert_eq!(look(&fake).await, [REQUIRED_PASSED, ALL_PASSED]);
    let failed = check(10, "lint", Some("FAILURE"));
    fake.pr(|pr| set_checks(pr, json!([passed(7, "tests"), failed])));
    let mut told = vec![REQUIRED_PASSED, ALL_PASSED, "ci.failed"];
    assert_eq!(look(&fake).await, told);
    complete_beside(&fake, docs());
    told.push(REQUIRED_PASSED);
    assert_eq!(look(&fake).await, told);
    complete(&fake);
    told.push(ALL_PASSED);
    assert_eq!(look(&fake).await, told);
}

// Prevents: "the required ones have passed" where nobody knows them or there are
// none, and a request for a pull request where it cannot be so yet.
#[tokio::test]
async fn without_a_required_name_that_passed_nothing_is_told() {
    let trouble = json!("error connecting to api.github.com");
    let nothing = json!({ "refUpdateRule": null, "rules": { "nodes": [] } });
    for rules in [None, Some(trouble), Some(nothing)] {
        let fake = Fake::started().await;
        ask_for_all_passed(&fake);
        if let Some(rules) = &rules {
            fake.edit(|state| state["rules"] = json!({ "owner/repo#1": rules }));
        }
        complete_beside(&fake, vec![check(9, "docs", None)]);
        assert_eq!(look(&fake).await, NONE, "{rules:?}");
        assert_eq!(asked(&fake), 1);
    }
    let fake = Fake::started().await;
    required(&fake);
    complete_beside(&fake, vec![check(9, "docs", None)]);
    assert_eq!(look(&fake).await, NONE);
    assert_eq!(asked(&fake), 0, "nobody wants to hear it");
    ask_for_all_passed(&fake);
    // It ran again, under a new id.
    let running = json!([check(17, "tests", None), check(9, "docs", None)]);
    fake.pr(|pr| set_checks(pr, running));
    assert_eq!(look(&fake).await, NONE);
    assert_eq!(asked(&fake), 0, "nothing has passed");
}

// Prevents: a required check that counts as passed because another app has one of
// its name that has.
#[tokio::test]
async fn a_required_name_of_two_apps_has_passed_when_both_have() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    let rule = json!({ "refUpdateRule": { "requiredStatusCheckContexts": ["lint"] },
        "rules": { "nodes": [] } });
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": rule }));
    let first = of_app(5, passed(7, "lint"));
    let docs = check(9, "docs", None);
    let second = of_app(6, check(8, "lint", None));
    fake.pr(|pr| set_checks(pr, json!([first, second, docs])));
    assert_eq!(look(&fake).await, NONE);
    let second = of_app(6, passed(8, "lint"));
    fake.pr(|pr| set_checks(pr, json!([first, second, docs])));
    assert_eq!(look(&fake).await, [REQUIRED_PASSED]);
}

/// `lint` and `test` are required, both jobs of the workflow `CI`.
fn requires_two_jobs(fake: &Fake) {
    let rule = json!({ "refUpdateRule": { "requiredStatusCheckContexts": ["lint", "test"] },
        "rules": { "nodes": [] } });
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": rule }));
}
/// Runs of `CI` for the same trigger, with how each ended, and the jobs of each.
fn set_runs(fake: &Fake, runs: &[(u64, Option<&str>)], jobs: Vec<(u64, Value)>) {
    let url = |run: u64| format!("https://github.com/owner/repo/actions/runs/{run}");
    let jobs = jobs.into_iter().map(|(run, mut job)| {
        job["detailsUrl"] = json!(format!("{}/job/{}", url(run), job["databaseId"]));
        job
    });
    let jobs: Vec<Value> = jobs.collect();
    let suites = runs.iter().map(|(run, conclusion)| {
        json!({ "status": conclusion.map_or("IN_PROGRESS", |_| "COMPLETED"), "conclusion": conclusion,
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:06:00Z",
            "workflowRun": { "databaseId": run, "runAttempt": 1, "url": url(*run),
                "event": "pull_request", "workflow": { "databaseId": 1, "name": "CI" } } })
    });
    let suites: Vec<Value> = suites.collect();
    fake.pr(|pr| {
        set_checks(pr, json!(jobs));
        pr["commits"]["nodes"][0]["commit"]["checkSuites"] = json!({ "nodes": suites });
    });
}

// Prevents: "the required ones have passed" while one of them waits for another job
// of its run, because the run before that one had it.
#[tokio::test]
async fn a_required_job_of_a_replaced_run_has_not_passed() {
    for first in ["CANCELLED", "SKIPPED"] {
        let fake = Fake::started().await;
        ask_for_all_passed(&fake);
        requires_two_jobs(&fake);
        let runs = [(9, Some(first)), (10, None)];
        let jobs = |test: Option<Value>| {
            let mut jobs = vec![
                (9, check(1, "test", Some(first))),
                (10, passed(2, "lint")),
                (10, check(3, "build", None)),
            ];
            jobs.extend(test.map(|test| (10, test)));
            jobs
        };
        set_runs(&fake, &runs, jobs(None));
        assert_eq!(look(&fake).await, NONE, "{first}");
        set_runs(&fake, &runs, jobs(Some(check(4, "test", None))));
        assert_eq!(look(&fake).await, NONE, "{first}");
        set_runs(&fake, &runs, jobs(Some(passed(4, "test"))));
        assert_eq!(look(&fake).await, [REQUIRED_PASSED], "{first}");
    }
}

// Prevents: "all passed" while GitHub blocks the merge for a required job that was
// cancelled and that the newer run does not have.
#[tokio::test]
async fn a_required_job_that_was_cancelled_and_never_came_again_is_missing() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    requires_two_jobs(&fake);
    blocked(&fake);
    let jobs = vec![
        (9, check(1, "test", Some("CANCELLED"))),
        (10, passed(2, "lint")),
    ];
    let runs = [(9, Some("CANCELLED")), (10, Some("SUCCESS"))];
    set_runs(&fake, &runs, jobs);
    assert_eq!(look(&fake).await, NONE);
    later(&fake, 15);
    assert_eq!(look(&fake).await, [NOT_REPORTED]);
    let text = items(&fake)[0].detail.clone().unwrap().body.unwrap();
    assert!(text.ends_with(":\ntest"), "{text}");
}

// Prevents: "the required ones have passed" as news after "all passed", because an
// optional check then failed, and a request at every look to find that out.
#[tokio::test]
async fn after_all_passed_only_a_required_failure_starts_over() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    required(&fake);
    complete(&fake);
    assert_eq!(look(&fake).await, [ALL_PASSED]);
    fake.restart().await;
    complete_beside(&fake, vec![check(9, "docs", Some("FAILURE"))]);
    let mut told = vec![ALL_PASSED, "ci.failed"];
    assert_eq!(look(&fake).await, told);
    fake.restart().await;
    assert_eq!(look(&fake).await, told);
    assert_eq!(asked(&fake), 1);
    let failed = check(10, "lint", Some("FAILURE"));
    fake.pr(|pr| set_checks(pr, json!([passed(7, "tests"), failed])));
    told.push("ci.failed");
    assert_eq!(look(&fake).await, told);
    complete_beside(&fake, vec![check(19, "docs", None)]);
    told.push(REQUIRED_PASSED);
    assert_eq!(look(&fake).await, told);
}

// Prevents: what one branch requires taken for what another one does.
#[tokio::test]
async fn another_base_branch_is_told_for_itself() {
    let fake = Fake::started().await;
    ask_for_all_passed(&fake);
    required(&fake);
    complete_beside(&fake, vec![check(9, "docs", None)]);
    assert_eq!(look(&fake).await, [REQUIRED_PASSED]);
    let rule = json!({ "refUpdateRule": { "requiredStatusCheckContexts": ["docs"] },
        "rules": { "nodes": [] } });
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": rule }));
    fake.pr(|pr| pr["baseRefName"] = json!("release"));
    assert_eq!(look(&fake).await, [REQUIRED_PASSED]);
    assert_eq!(asked(&fake), 2);
    let checks = json!([passed(9, "docs"), check(20, "lint", None)]);
    fake.pr(|pr| set_checks(pr, checks));
    assert_eq!(look(&fake).await, [REQUIRED_PASSED, REQUIRED_PASSED]);
}
