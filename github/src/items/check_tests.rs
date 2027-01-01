//! What can be done with one check, and which of them the branch requires.
//! Against `tests/fixtures/demo-gh.py`.

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::can::Action;
use super::can_tests::{day, item, opened};
use super::read::{Check, CheckState, ReadResponse};
use super::read_tests::{PULL, action};
use super::tests::spent;
use crate::functions::{actions, rerun};
use crate::reads::demo::{Day, asked};
use crate::reads::failed_log::{FailedStep, failed_log};

/// The job that fails on this day: `e2e phone`, the last of run 482001.
const JOB: u64 = 4_820_014;

fn check(got: &ReadResponse, id: u64) -> &Check {
    let id = id.to_string();
    let mut all = got.checks.iter().flatten();
    all.find(|check| check.id == id).unwrap()
}

fn names(check: &Check) -> Vec<&str> {
    let all = check.can.iter().flatten();
    all.map(|action| action.action.as_str()).collect()
}

fn checks(state: &mut Value) -> &mut Vec<Value> {
    item(state, 482)["checks"].as_array_mut().unwrap()
}

async fn log(day: &Day, request: Value) -> Result<Vec<FailedStep>, Error> {
    let got = failed_log(&day.cfg, &asked(request)).await;
    got.map(|got| got.steps)
}

fn of(job: u64) -> Value {
    json!({ "repo": "acme/shop", "job_id": job })
}

fn code(refused: Result<Vec<FailedStep>, Error>) -> String {
    match refused {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_job_that_failed_has_its_log_and_can_run_again() {
    let day = Day::new().await;
    let got = opened(&day, PULL).await;
    let [log_of, again]: &[Action; 2] =
        check(&got, JOB).can.as_deref().unwrap().try_into().unwrap();
    assert_eq!(
        (log_of.action.as_str(), log_of.function_id.as_str()),
        ("log", "github::run::failed-log")
    );
    assert_eq!(
        Value::Object(log_of.input.clone()),
        json!({ "repo": "acme/shop", "job_id": JOB, "lines": 400 })
    );
    assert!(!log_of.asks && log_of.blocked.is_none());
    assert_eq!(
        (again.action.as_str(), again.function_id.as_str()),
        ("rerun_check", "github::run::rerun")
    );
    assert_eq!(Value::Object(again.input.clone()), of(JOB));
    assert!(again.asks && again.blocked.is_none());
    // The others passed. All that failed can still run again together.
    let others = got.checks.iter().flatten().filter(|c| c.can.is_none());
    assert_eq!(others.count(), 4);
    assert_eq!(action(&got, "rerun").input["run_id"], 482_001);

    // As a page sends them.
    let steps = log(&day, Value::Object(log_of.input.clone()))
        .await
        .unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].step.as_deref(), Some("Run the tests"));
    assert_eq!((steps[0].errors.len(), steps[0].left_out), (2, 0));
    let last = steps[0].lines.last().map(String::as_str);
    assert_eq!(last, Some("Process completed with exit code 1."));
}

// Prevents: the log of a neighbour with the same name, which is what
// `gh run view --job` finds in the archive of the run.
#[tokio::test]
async fn a_job_has_its_own_log_and_not_that_of_its_namesake() {
    let day = day(|state| {
        let mut other = checks(state)[4].clone();
        other["log"] = json!("Out of memory\n##[error]Killed");
        checks(state).push(other);
    })
    .await;
    let first = log(&day, of(JOB)).await.unwrap();
    let second = log(&day, of(JOB + 1)).await.unwrap();
    assert_eq!((first.len(), second.len()), (1, 1));
    assert_eq!(first[0].job, second[0].job);
    assert!(!first[0].errors.contains(&"Killed".to_string()));
    assert_eq!(second[0].errors, ["Killed"]);
    assert_eq!(second[0].lines, ["Out of memory", "Killed"]);
}

#[tokio::test]
async fn a_log_that_is_not_there_is_empty_and_a_wrong_job_is_refused() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    // One that passed.
    assert!(log(&day, of(JOB - 1)).await.unwrap().is_empty());
    // None with this number, and one of another repository.
    assert_eq!(code(log(&day, of(7)).await), "not_found");
    let elsewhere = json!({ "repo": "acme/mailer", "job_id": JOB });
    assert_eq!(code(log(&day, elsewhere).await), "not_found");
    // Of another run, or of none: a job alone says of which.
    for wrong in [
        json!({ "repo": "acme/shop", "job_id": JOB, "run_id": 1 }),
        json!({ "repo": "acme/shop" }),
    ] {
        assert_eq!(code(log(&day, wrong).await), "invalid_request");
    }
    day.change(|state| state["no_logs"] = json!(true));
    assert!(log(&day, of(JOB)).await.unwrap().is_empty());
    day.change(|state| {
        state["no_logs"] = json!(false);
        checks(state)[4]["seconds"] = json!(1_000_000);
    });
    assert!(log(&day, of(JOB)).await.unwrap().is_empty());
}

// Prevents: a number that is no job's sent to Actions.
#[tokio::test]
async fn what_is_no_job_of_actions_has_only_its_link() {
    let day = day(|state| {
        let failed = checks(state)[4].clone();
        let mut service = failed.clone();
        service["name"] = json!("Preview");
        service["service"] = json!(true);
        service["link"] = json!("https://preview.example/482");
        // Reported by a job, so it is of the same run.
        let mut report = failed;
        report["name"] = json!("Test report");
        report["link"] = json!("https://github.com/acme/shop/runs/4820016");
        checks(state).extend([service, report]);
    })
    .await;
    let got = opened(&day, PULL).await;
    for id in [JOB + 1, JOB + 2] {
        let check = check(&got, id);
        assert_eq!(check.state, CheckState::Failed);
        assert!(check.can.is_none() && check.url.is_some());
    }
}

#[tokio::test]
async fn a_job_waits_for_the_others_of_its_run() {
    let day = day(|state| {
        let mut other = checks(state)[0].clone();
        other["name"] = json!("Deploy");
        other["seconds"] = json!(1_000_000);
        checks(state).push(other);
    })
    .await;
    let got = opened(&day, PULL).await;
    let can = check(&got, JOB).can.as_ref().unwrap();
    // Its log is there already.
    assert!(can[0].blocked.is_none());
    let why = can[1].blocked.as_ref().map(|by| by.why.as_str());
    assert_eq!(why, Some("Other jobs of this run are not done yet."));
}

#[tokio::test]
async fn only_who_may_write_can_run_a_job_again() {
    let day = day(|state| state["permission"] = json!("READ")).await;
    assert_eq!(names(check(&opened(&day, PULL).await, JOB)), ["log"]);
}

/// Nobody has to read why, and it can run again.
#[tokio::test]
async fn a_job_that_was_cancelled_can_run_again() {
    let day = day(|state| checks(state)[4]["conclusion"] = json!("CANCELLED")).await;
    let got = opened(&day, PULL).await;
    assert_eq!(names(check(&got, JOB)), ["rerun_check"]);
}

#[tokio::test]
async fn an_archived_repository_runs_nothing_again() {
    let day = day(|state| state["repos"]["shop"]["archived"] = json!(true)).await;
    assert!(check(&opened(&day, PULL).await, JOB).can.is_none());
}

// Prevents: every failed job run again by the button of one.
#[tokio::test]
async fn only_that_job_runs_again() {
    let day = day(|state| checks(state)[0]["conclusion"] = json!("FAILURE")).await;
    let got = opened(&day, PULL).await;
    let input = check(&got, JOB).can.as_ref().unwrap()[1].input.clone();
    let args = actions::run_rerun_args(&asked(Value::Object(input)));
    assert_eq!(args.join(" "), "run rerun --job 4820014 -R acme/shop");
    day.gh(args).await;
    crate::reads::forget();
    let got = opened(&day, PULL).await;
    assert_eq!(check(&got, JOB).state, CheckState::Running);
    assert_eq!(check(&got, JOB - 4).state, CheckState::Failed);
}

// Prevents: everything read again from GitHub for a call that did nothing.
#[tokio::test]
async fn a_rerun_that_is_refused_has_written_nothing() {
    let day = Day::new().await;
    opened(&day, PULL).await;
    let before = spent(&day);
    for more in [
        json!({}),
        json!({ "job_id": JOB, "run_id": 482_001 }),
        json!({ "job_id": JOB, "failed": true }),
    ] {
        let mut wrong = more;
        wrong["repo"] = json!("acme/shop");
        assert!(rerun(&day.cfg, &asked(wrong)).await.is_err());
        opened(&day, PULL).await;
        assert_eq!(spent(&day), before);
    }
    rerun(&day.cfg, &asked(of(JOB))).await.unwrap();
    opened(&day, PULL).await;
    assert!(spent(&day) > before, "what was written is read back");
}

// Prevents: a page that shows all checks as done while the branch waits for one
// that never reported.
#[tokio::test]
async fn a_required_check_that_never_reported_is_named() {
    let day = day(|state| {
        item(state, 482)["required"] = json!(["lint", "E2E phone", "Security"]);
        // Merged without it: it waits for nothing any more.
        item(state, 475)["required"] = json!(["Security"]);
    })
    .await;
    let got = opened(&day, PULL).await;
    let all = got.checks.as_ref().unwrap();
    let required = all.iter().filter(|check| check.required.is_some());
    let required: Vec<_> = required.map(|check| check.name.as_str()).collect();
    assert_eq!(required, ["Lint", "e2e phone", "Security"]);
    let last = all.last().unwrap();
    assert_eq!((all.len(), last.state), (6, CheckState::Waiting));
    assert!(last.url.is_none() && last.can.is_none());
    // The numbers of the row are of those that reported.
    assert_eq!(got.item.checks.as_ref().unwrap().total, 5);
    let merged = opened(&day, "pull_request:github.com/acme/shop#475").await;
    let mut all = merged.checks.iter().flatten();
    assert!(all.all(|check| check.state != CheckState::Waiting));
}

/// Of those that were kept back nobody knows whether they reported.
#[tokio::test]
async fn a_required_check_is_not_missing_while_others_are_unread() {
    let day = day(|state| {
        item(state, 482)["required"] = json!(["Lint"]);
        state["checks_hidden"] = json!(true);
    })
    .await;
    let got = opened(&day, PULL).await;
    assert_eq!(got.checks.as_deref(), Some(&[][..]));
    assert_eq!(got.unread, ["checks"]);
}
