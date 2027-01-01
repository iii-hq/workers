//! Of many watches only those are looked at of which something moved. Against
//! `tests/fixtures/graph-gh.py`.
use super::again_tests::watched;
use super::budget_tests::{MINUTE, later, watches};
use super::edits_tests::{age, told};
use super::tests::{Fake, ask_for_all_passed, check, comment, set_checks, waiting};
use super::*;
use crate::webhooks::standing::{ALL_PASSED, CONFLICTING, NOT_REPORTED, REQUIRED_PASSED};

const NONE: [&str; 0] = [];

/// As many that a glance at them costs less than reading them.
async fn eight() -> Fake {
    let fake = Fake::new().await;
    watches(&fake, 1..=8).await;
    fake
}

fn edit(fake: &Fake, number: u64, f: impl FnOnce(&mut Value)) {
    fake.edit(|state| f(&mut state["nodes"][format!("owner/repo#{number}")]));
}

/// The next turn: whether it began with a glance, and which numbers were read as
/// a whole.
async fn turn(fake: &Fake) -> (bool, Vec<u64>) {
    later(2 * MINUTE).await;
    let asked = fake.calls().len();
    fake.s.look_by_itself(false).await.unwrap();
    read(fake.calls().split_off(asked))
}
/// Half a minute later: the checks that run, and nothing else.
async fn at_the_checks(fake: &Fake) {
    later(MINUTE / 2).await;
    let asked = fake.calls().len();
    fake.s.look_by_itself(false).await.unwrap();
    assert_eq!(read(fake.calls().split_off(asked)), (false, vec![]));
}
fn read(calls: Vec<Value>) -> (bool, Vec<u64>) {
    let glanced = calls.iter().any(|call| call["glance"] == true);
    let whole = calls.iter().filter(|call| call["whole"] == true);
    let numbers = whole.flat_map(|call| {
        let vars = call["variables"].as_object().unwrap().iter();
        vars.filter(|(name, _)| name.starts_with('p'))
            .filter_map(|(_, number)| number.as_u64())
    });
    let mut numbers: Vec<u64> = numbers.collect();
    numbers.sort_unstable();
    (glanced, numbers)
}

// Prevents: every watched pull request read as a whole because one of them moved,
// and a change that a glance sees told later than by a look.
#[tokio::test]
async fn only_what_moved_is_read_as_a_whole() {
    type Move = fn(&mut Value);
    let moves: [(&str, Move); 4] = [
        ("issue_comment:created", |pr| {
            pr["updatedAt"] = json!("2026-01-01T01:00:00Z");
            pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "hi")]);
        }),
        ("check_run:completed", |pr| {
            set_checks(pr, json!([check(3, "tests", Some("FAILURE"))]));
        }),
        ("pull_request:converted_to_draft", |pr| {
            pr["isDraft"] = json!(true)
        }),
        ("pull_request:synchronize", |pr| {
            pr["headRefOid"] = json!("head-2");
            set_checks(pr, json!([]));
        }),
    ];
    for (kind, moves) in moves {
        let fake = eight().await;
        assert_eq!(turn(&fake).await, (true, vec![]), "{kind}");
        edit(&fake, 3, moves);
        assert_eq!(turn(&fake).await, (true, vec![3]), "{kind}");
        assert_eq!(fake.kinds(), [kind]);
        assert_eq!(turn(&fake).await, (true, vec![]), "{kind}");
        assert_eq!(fake.kinds(), NONE);
    }
    // One that is gone says so, as without a glance.
    let fake = eight().await;
    fake.edit(|state| {
        let nodes = state["nodes"].as_object_mut().unwrap();
        nodes.remove("owner/repo#4");
    });
    assert_eq!(turn(&fake).await, (true, vec![4]));
    let error = fake.s.status("w4").unwrap().health.last_error.unwrap();
    assert!(error.contains("not_found"), "{error}");
    assert_eq!(fake.s.status("w5").unwrap().health.last_error, None);
}

// Prevents: news that nobody hears because all is again as the last whole look had
// it, although a look at the checks saw something else in between.
#[tokio::test]
async fn what_came_back_has_moved() {
    // It failed, ran again and failed again.
    let fake = eight().await;
    let tests = |id: u64, conclusion: Option<&str>| {
        edit(&fake, 1, |pr| {
            set_checks(
                pr,
                json!([check(id, "tests", conclusion), check(9, "docs", None)]),
            );
        });
    };
    tests(7, Some("FAILURE"));
    assert_eq!(turn(&fake).await, (true, vec![1]));
    fake.told();
    tests(17, None);
    at_the_checks(&fake).await;
    assert_eq!(fake.kinds(), ["check_run:created"]);
    tests(17, Some("FAILURE"));
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(fake.kinds(), ["check_run:completed"]);

    // A conflict that went is told again when it is back.
    let fake = eight().await;
    ask_for_all_passed(&fake);
    let is = |mergeable: &str, state: &str| {
        edit(&fake, 1, |pr| {
            pr["mergeable"] = json!(mergeable);
            pr["mergeStateStatus"] = json!(state);
            set_checks(pr, json!([check(9, "docs", None)]));
        });
    };
    is("MERGEABLE", "CLEAN");
    assert_eq!(turn(&fake).await, (true, vec![1]));
    is("CONFLICTING", "DIRTY");
    at_the_checks(&fake).await;
    assert_eq!(waiting(&fake), [CONFLICTING]);
    fake.told();
    is("MERGEABLE", "CLEAN");
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), NONE);
    is("CONFLICTING", "DIRTY");
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), [CONFLICTING]);
}

// Prevents: a run of a fork that waits for approval, or one that could not start,
// told a quarter of an hour late: neither has a check.
#[tokio::test]
async fn a_run_without_a_job_is_seen() {
    for conclusion in ["ACTION_REQUIRED", "STARTUP_FAILURE"] {
        let fake = eight().await;
        assert_eq!(turn(&fake).await, (true, vec![]));
        edit(&fake, 3, |pr| {
            let run = json!({ "databaseId": 5, "runAttempt": 1, "event": "pull_request",
                "url": "https://github.com/owner/repo/actions/runs/5", "workflow": { "name": "CI" } });
            pr["commits"]["nodes"][0]["commit"]["checkSuites"] = json!({ "nodes": [{
                "status": "COMPLETED", "conclusion": conclusion, "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:01:00Z", "workflowRun": run }] });
        });
        assert_eq!(turn(&fake).await, (true, vec![3]), "{conclusion}");
        assert_eq!(fake.kinds(), ["workflow_run:completed"], "{conclusion}");
        assert_eq!(turn(&fake).await, (true, vec![]), "{conclusion}");
    }
}

// Prevents: one check that failed told late because another one passed in its place.
#[tokio::test]
async fn two_checks_that_change_places_are_seen() {
    let fake = eight().await;
    let are = |ids: [u64; 2], [tests, lint]: [&str; 2], at: &str| {
        edit(&fake, 3, |pr| {
            let tests = check(ids[0], "tests", Some(tests));
            set_checks(pr, json!([tests, check(ids[1], "lint", Some(lint))]));
            pr["commits"]["nodes"][0]["commit"]["checkSuites"] = json!({ "nodes": [{
                "status": "COMPLETED", "conclusion": "FAILURE", "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": at, "workflowRun": null }] });
        });
    };
    are([7, 8], ["FAILURE", "SUCCESS"], "2026-01-01T00:05:00Z");
    assert_eq!(turn(&fake).await, (true, vec![3]));
    fake.told();
    are([17, 18], ["SUCCESS", "FAILURE"], "2026-01-01T00:09:00Z");
    assert_eq!(turn(&fake).await, (true, vec![3]));
    let twice = ["check_run:completed", "check_run:completed"];
    assert_eq!(fake.kinds(), twice);
    assert_eq!(turn(&fake).await, (true, vec![]));
}

// Prevents: checks that the login may read again, and nobody looks.
#[tokio::test]
async fn while_checks_are_kept_back_it_is_read_at_each_turn() {
    let fake = eight().await;
    let passed = check(7, "tests", Some("SUCCESS"));
    fake.edit(|state| state["kept"]["owner/repo#3"] = json!("not accessible"));
    edit(&fake, 3, |pr| set_checks(pr, json!([null, passed])));
    for _ in 0..2 {
        assert_eq!(turn(&fake).await, (true, vec![3]));
        let error = fake.s.status("w3").unwrap().health.last_error;
        assert!(error.unwrap().contains("not accessible"));
    }
    fake.edit(|state| state["kept"] = json!({}));
    edit(&fake, 3, |pr| set_checks(pr, json!([passed])));
    assert_eq!(turn(&fake).await, (true, vec![3]));
    assert_eq!(turn(&fake).await, (true, vec![]));
    assert_eq!(fake.s.status("w3").unwrap().health.last_error, None);
}

// Prevents: a rule that was taken away and still holds "all passed" back after all of
// it was read again.
#[tokio::test]
async fn a_whole_look_sees_a_rule_that_changed() {
    let fake = eight().await;
    ask_for_all_passed(&fake);
    let requires = |names: Value| {
        let rule = json!({ "refUpdateRule": { "requiredStatusCheckContexts": names },
            "rules": { "nodes": [] } });
        fake.edit(|state| state["rules"] = json!({ "owner/repo#1": rule }));
    };
    requires(json!(["lint"]));
    edit(&fake, 1, |pr| {
        pr["mergeable"] = json!("MERGEABLE");
        pr["mergeStateStatus"] = json!("BLOCKED");
        set_checks(pr, json!([check(7, "tests", Some("SUCCESS"))]));
    });
    assert_eq!(turn(&fake).await, (true, vec![1]));
    requires(json!([]));
    assert_eq!(turn(&fake).await, (true, vec![]));
    assert_eq!(waiting(&fake), NONE);
    for _ in 0..6 {
        turn(&fake).await;
    }
    assert_eq!(waiting(&fake), [ALL_PASSED]);
}

// Prevents: a changed comment that is never told, since nothing else moved.
#[tokio::test]
async fn all_of_it_is_read_once_in_fifteen_minutes() {
    let fake = eight().await;
    edit(&fake, 3, |pr| {
        pr["comments"]["nodes"] = json!([comment(1, "2026-01-01T01:00:00Z", "hi")]);
    });
    for _ in 0..6 {
        assert_eq!(turn(&fake).await, (true, vec![]));
    }
    assert_eq!(fake.kinds(), NONE);
    assert_eq!(turn(&fake).await, (false, (1..=8).collect()));
    assert_eq!(fake.kinds(), ["issue_comment:created"]);
}

// Prevents: a run that ends right after its last check and is seen to run until
// all of it is read again. "All checks passed" would wait for that.
#[tokio::test]
async fn a_run_between_its_jobs_is_looked_at() {
    let fake = eight().await;
    ask_for_all_passed(&fake);
    let run = |status: &str, conclusion: Value| {
        json!({ "nodes": [{ "status": status, "conclusion": conclusion, "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:06:00Z", "workflowRun": { "databaseId": 5, "runAttempt": 1,
                "url": "https://github.com/owner/repo/actions/runs/5", "event": "push", "workflow": { "name": "CI" } } }] })
    };
    edit(&fake, 1, |pr| {
        set_checks(pr, json!([check(7, "tests", Some("SUCCESS"))]));
        pr["commits"]["nodes"][0]["commit"]["checkSuites"] = run("IN_PROGRESS", Value::Null);
    });
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), NONE);
    edit(&fake, 1, |pr| {
        pr["commits"]["nodes"][0]["commit"]["checkSuites"] = run("COMPLETED", json!("SUCCESS"));
    });
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), [ALL_PASSED]);
    assert_eq!(turn(&fake).await, (true, vec![]));
    // The check of another app runs beside it all the time.
    let mut job = check(8, "tests", Some("SUCCESS"));
    job["detailsUrl"] = json!("https://github.com/owner/repo/actions/runs/5/job/8");
    edit(&fake, 2, |pr| {
        set_checks(pr, json!([job, check(9, "docs", None)]));
        pr["commits"]["nodes"][0]["commit"]["checkSuites"] = run("IN_PROGRESS", Value::Null);
    });
    assert_eq!(turn(&fake).await, (true, vec![2]));
    edit(&fake, 2, |pr| {
        pr["commits"]["nodes"][0]["commit"]["checkSuites"] = run("COMPLETED", json!("SUCCESS"));
    });
    assert_eq!(turn(&fake).await, (true, vec![2]));
    let ci = fake.s.status("w2").unwrap().snapshot.ci;
    assert_eq!(ci["workflow_run:5"].status, "completed");
    assert_eq!(turn(&fake).await, (true, vec![]));
}

// Prevents: a whole look at all of a repository after each merge into its branch,
// when GitHub works out again whether the others can be merged.
#[tokio::test]
async fn that_github_works_it_out_again_is_nothing_that_moved() {
    let fake = eight().await;
    ask_for_all_passed(&fake);
    let is = |mergeable: &str, state: &str| {
        edit(&fake, 1, |pr| {
            pr["mergeable"] = json!(mergeable);
            pr["mergeStateStatus"] = json!(state);
        });
    };
    is("MERGEABLE", "CLEAN");
    assert_eq!(turn(&fake).await, (true, vec![1]));
    is("UNKNOWN", "UNKNOWN");
    assert_eq!(turn(&fake).await, (true, vec![]));
    is("MERGEABLE", "CLEAN");
    assert_eq!(turn(&fake).await, (true, vec![]));
    // One of the two words can be there before the other.
    is("CONFLICTING", "UNKNOWN");
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), [CONFLICTING]);
}

// Prevents: news that a look holds back until it knows more, and that waits for
// something to move.
#[tokio::test]
async fn what_a_look_could_not_tell_yet_is_looked_at_again() {
    let fake = eight().await;
    ask_for_all_passed(&fake);
    // Nobody can say yet which checks are required.
    let trouble = json!("error connecting to api.github.com");
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": trouble }));
    edit(&fake, 1, |pr| {
        pr["mergeable"] = json!("MERGEABLE");
        pr["mergeStateStatus"] = json!("BLOCKED");
        set_checks(pr, json!([check(7, "tests", Some("SUCCESS"))]));
    });
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), NONE);
    let nothing = json!({ "refUpdateRule": null, "rules": { "nodes": [] } });
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": nothing }));
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), [ALL_PASSED]);

    // The same for the required ones, while another one runs all the time.
    let fake = eight().await;
    ask_for_all_passed(&fake);
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": trouble }));
    edit(&fake, 1, |pr| {
        let checks = [check(7, "tests", Some("SUCCESS")), check(9, "docs", None)];
        set_checks(pr, json!(checks));
    });
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), NONE);
    let tests = json!({ "refUpdateRule": { "requiredStatusCheckContexts": ["tests"] },
        "rules": { "nodes": [] } });
    fake.edit(|state| state["rules"] = json!({ "owner/repo#1": tests }));
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), [REQUIRED_PASSED]);
    assert_eq!(turn(&fake).await, (true, vec![]));

    // The checks of a commit have 15 minutes, which end between two looks.
    let fake = eight().await;
    ask_for_all_passed(&fake);
    assert_eq!(turn(&fake).await, (true, vec![]));
    fake.change(|d| {
        let standing = &mut d.watches.get_mut("w1").unwrap().standing;
        standing.since.as_mut().unwrap().1 -= chrono::Duration::minutes(15);
    });
    assert_eq!(turn(&fake).await, (true, vec![1]));
    assert_eq!(waiting(&fake), [NOT_REPORTED]);
}

// Prevents: an outage that `health` goes on telling of, or that brings a whole
// look at everything.
#[tokio::test]
async fn an_outage_is_over_with_the_next_glance() {
    let fake = eight().await;
    let error = || fake.s.status("w1").unwrap().health.last_error;
    fake.edit(|state| state["fail"] = json!("error connecting to api.github.com"));
    later(2 * MINUTE).await;
    assert!(fake.s.look_by_itself(false).await.is_err());
    assert!(error().unwrap().contains("offline"));
    fake.edit(|state| state["fail"] = Value::Null);
    assert_eq!(turn(&fake).await, (true, vec![]));
    assert_eq!(error(), None);
}

// Prevents: one pull request that GitHub gives up on, and all of them read as a
// whole because of it.
#[tokio::test]
async fn one_that_github_gives_up_on_is_told_from_the_others() {
    let fake = eight().await;
    fake.edit(|state| state["heavy"] = json!("owner/repo#4"));
    let (glanced, _) = turn(&fake).await;
    assert!(glanced);
    let whole = fake.calls().into_iter().rfind(|call| call["whole"] == true);
    assert_eq!(whole.unwrap()["variables"]["p0"], 4);
    assert!(fake.s.status("w4").unwrap().health.last_error.is_some());
    assert_eq!(fake.s.status("w5").unwrap().health.last_error, None);
}

// Prevents: somebody who asks for a whole look at the next turn and gets a glance.
#[tokio::test]
async fn a_whole_look_can_be_asked_for() {
    let fake = eight().await;
    fake.s.clock.lock().await.ask_whole("w3");
    assert_eq!(turn(&fake).await, (true, vec![3]));
    assert_eq!(turn(&fake).await, (true, vec![]));
}

// Prevents: checks of many that run, which are read each half a minute although
// none of them moved.
#[tokio::test]
async fn of_many_with_running_checks_only_those_that_moved_are_read() {
    let fake = Fake::new().await;
    watches(&fake, 1..=21).await;
    for number in 1..=21 {
        edit(&fake, number, |pr| {
            set_checks(pr, json!([check(number, "tests", None)]));
        });
    }
    turn(&fake).await;
    fake.told();
    edit(&fake, 3, |pr| {
        set_checks(pr, json!([check(3, "tests", Some("FAILURE"))]));
    });
    let asked = fake.calls().len();
    later(MINUTE / 2).await;
    fake.s.look_by_itself(false).await.unwrap();
    let calls = fake.calls().split_off(asked);
    assert_eq!(calls.len(), 2, "a glance, and the checks of one: {calls:?}");
    assert_eq!(
        (&calls[1]["whole"], &calls[1]["variables"]["p0"]),
        (&json!(false), &json!(3))
    );
    assert_eq!(fake.kinds(), ["check_run:completed"]);
}

// Prevents: the last text of a bot that waits until all of it is read again: that it
// stands still is nothing that a glance sees.
#[tokio::test]
async fn an_edit_that_waits_is_looked_at_again_at_the_next_turn() {
    // Not every edit moves the time of the pull request.
    for (moves, turns) in [(true, 2), (false, 7)] {
        let fake = watched().await;
        watches(&fake, 1..=25).await;
        let says = |minute: u32, words: &str, moves: bool| {
            let mut it = comment(7, "2026-01-01T02:00:00Z", words);
            it["author"] = json!({ "__typename": "Bot", "login": "coverage" });
            let at = json!(format!("2026-01-01T02:{minute:02}:00Z"));
            if minute > 0 {
                it["lastEditedAt"] = at.clone();
            }
            edit(&fake, 3, |pr| {
                pr["comments"]["nodes"] = json!([it]);
                if moves {
                    pr["updatedAt"] = at;
                }
            });
        };
        says(0, "running", true);
        assert_eq!(turn(&fake).await, (true, vec![3]));
        assert_eq!(told(&fake), ["running"]);
        says(1, "90 %", moves);
        let mut read = Vec::new();
        for _ in 1..turns {
            age(&fake, 2);
            read.push(turn(&fake).await.1);
            assert_eq!(told(&fake), NONE, "{moves}");
        }
        assert!(read.last().unwrap().contains(&3), "{read:?}");
        age(&fake, 2);
        assert_eq!(turn(&fake).await, (true, vec![3]), "{moves}");
        assert_eq!(told(&fake), ["90 %"], "{moves}");
        assert_eq!(turn(&fake).await, (true, vec![]), "{moves}");
    }
}
