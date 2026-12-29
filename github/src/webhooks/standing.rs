//! What a pull request as a whole came to: a conflict, a needed rebase, all
//! checks passed. No delivery says so. It is read from the stored state after
//! each change, by webhooks and by looking alike, and told once per commit.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::normalize::make_event;
use super::notifications::outcome;
use super::types::{Category, CiEntity, PrEvent, Snapshot, Watch};

pub const CONFLICTING: &str = "pull_request:conflicting";
pub const NEEDS_REBASE: &str = "pull_request:needs_rebase";
pub const ALL_PASSED: &str = "ci:all_passed";

/// The commit each was last told of, and how often this watch had such news.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    conflicting: Option<String>,
    needs_rebase: Option<String>,
    all_passed: Option<String>,
    times: u64,
}

impl Standing {
    /// What tells news from the same news before it: a conflict that comes back
    /// can find the pull request exactly as it was. Stored with the watch, so
    /// the same change has the same one whenever it is processed.
    pub(super) fn source(&self) -> String {
        format!("standing:{}", self.times)
    }
}

pub fn is_standing(kind: &str) -> bool {
    matches!(kind, CONFLICTING | NEEDS_REBASE | ALL_PASSED)
}

/// What came to be since the last call. On a watch's first state the caller
/// drops it: that is where the watch starts from. `all_read`: no check was kept
/// back from the login, or nobody could say that all have passed.
pub(crate) fn news(w: &mut Watch, all_read: bool) -> Vec<PrEvent> {
    if !w.live() || w.snapshot.head_sha.is_none() {
        return Vec::new();
    }
    let head = w.snapshot.head_sha.clone();
    let mut kinds = Vec::new();
    let mut told = |told: &mut Option<String>, kind| {
        if *told != head {
            told.clone_from(&head);
            kinds.push(kind);
        }
    };
    match w.snapshot.conflicting {
        Some(true) => told(&mut w.standing.conflicting, CONFLICTING),
        Some(false) => w.standing.conflicting = None,
        None => {}
    }
    if w.snapshot.needs_rebase == Some(true) {
        told(&mut w.standing.needs_rebase, NEEDS_REBASE);
    }
    match checks(&w.snapshot) {
        Checks::Passed if !all_read => {}
        Checks::Passed => told(&mut w.standing.all_passed, ALL_PASSED),
        Checks::Failed => w.standing.all_passed = None,
        Checks::Open => {}
    }
    if !kinds.is_empty() {
        w.standing.times += 1;
    }
    kinds
        .into_iter()
        .map(|kind| {
            (
                kind,
                if kind == ALL_PASSED {
                    Category::Ci
                } else {
                    Category::Pr
                },
            )
        })
        .filter(|(_, category)| w.spec.events.contains(category))
        .map(|(kind, category)| make_event(w, category, kind, "standing", 0, false))
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Checks {
    /// Some run, wait or are not there yet.
    Open,
    Passed,
    Failed,
}

/// The number of the workflow run a check belongs to; 0 for one of another app.
fn run_of(kind: &str, entity: &str, ci: &CiEntity) -> u64 {
    let id = match kind {
        "workflow_run" => Some(entity),
        "check_run" => ci
            .html_url
            .as_deref()
            .and_then(|url| url.split_once("/actions/runs/")?.1.split_once("/job/"))
            .map(|(id, _)| id),
        _ => None,
    };
    id.and_then(|id| id.parse().ok()).unwrap_or(0)
}

/// Every check of the newest commit, each in its newest run.
///
/// One commit can have several runs of a workflow, as when a draft becomes ready
/// for review. A job counts in the newest of those that the same thing started,
/// and what was cancelled in a run that a newer one replaced does not count:
/// it is seldom repeated under the same name. What was skipped replaces nothing:
/// a new label can start a run whose jobs all pass it by.
fn checks(snapshot: &Snapshot) -> Checks {
    let of_head = || {
        snapshot
            .ci
            .iter()
            .filter(|(_, ci)| snapshot.head_sha.as_deref() == Some(ci.sha.as_str()))
            .map(|(key, ci)| {
                let (kind, entity) = key.split_once(':').unwrap_or((key, key));
                (kind, entity, run_of(kind, entity, ci), ci)
            })
    };
    let mut workflows = BTreeMap::new();
    let mut last = BTreeMap::new();
    for (kind, _, run, ci) in of_head() {
        if let ("workflow_run", Some(name), Some(trigger)) = (kind, &ci.name, &ci.trigger)
            && outcome(ci) != "skipped"
        {
            let workflow = (name.as_str(), trigger.as_str());
            workflows.insert(run, workflow);
            let last = last.entry(workflow).or_insert(run);
            *last = run.max(*last);
        }
    }
    let mut newest = BTreeMap::new();
    for (kind, entity, run, ci) in of_head() {
        let workflow = workflows.get(&run).filter(|_| outcome(ci) != "skipped");
        let replaced = workflow.is_some_and(|workflow| last[workflow] > run);
        if replaced && outcome(ci) == "cancelled" {
            continue;
        }
        // Two workflows can have a job of one name; a job that ran again keeps
        // its run. The name in a status delivery is the repository's.
        let name = match (kind, workflow) {
            ("status", _) => (kind, entity, "", ""),
            (_, Some((workflow, trigger))) => {
                let name = ci.name.as_deref().unwrap_or(entity);
                (kind, name, *workflow, *trigger)
            }
            _ => {
                let url = ci.html_url.as_deref().unwrap_or("");
                let run = url.split_once("/job/").map_or("", |(run, _)| run);
                (kind, ci.name.as_deref().unwrap_or(entity), run, "")
            }
        };
        let (old_run, old) = newest.entry(name).or_insert((run, ci));
        if (run, &ci.updated_at, ci.attempt) > (*old_run, &old.updated_at, old.attempt) {
            (*old_run, *old) = (run, ci);
        }
    }
    let mut all = if newest.is_empty() {
        Checks::Open
    } else {
        Checks::Passed
    };
    for (_, ci) in newest.values() {
        match outcome(ci) {
            "success" | "skipped" | "neutral" => {}
            "failure" | "error" | "timed_out" | "startup_failure" | "cancelled" => {
                return Checks::Failed;
            }
            _ => all = Checks::Open,
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhooks::normalize::{persist_standing, snapshot};
    use crate::webhooks::types::Data;
    use serde_json::{Value, json};

    fn watch() -> Watch {
        serde_json::from_value(json!({
            "spec": { "watch_id": "w", "repo": "owner/repo", "number": 1, "stop_on": "merged",
                "events": ["ci", "comments", "reviews", "pr"], "expires_at": "2099-01-01T00:00:00Z" },
            "status": "active", "lease_id": null, "error": null, "seen": [],
            "snapshot": { "head_sha": "a", "state": "open", "merged": false, "ci": {}, "updated_at": null },
        }))
        .unwrap()
    }
    fn kinds(w: &mut Watch) -> Vec<String> {
        news(w, true).into_iter().map(|e| e.kind).collect()
    }
    fn read(w: &mut Watch, sha: &str, mergeable: Value, state: &str) -> Vec<String> {
        let pr = json!({ "head": { "sha": sha }, "state": "open", "merged": false,
            "mergeable": mergeable, "mergeable_state": state });
        w.snapshot = snapshot(&pr, &w.snapshot).unwrap();
        kinds(w)
    }
    const NONE: [&str; 0] = [];

    #[test]
    fn a_conflict_is_told_once_per_commit_and_again_when_it_came_back() {
        let mut w = watch();
        assert_eq!(read(&mut w, "a", json!(true), "clean"), NONE);
        assert_eq!(read(&mut w, "a", json!(false), "dirty"), [CONFLICTING]);
        assert_eq!(read(&mut w, "a", json!(false), "dirty"), NONE);
        // GitHub is still working it out: neither news nor the end of it.
        assert_eq!(read(&mut w, "a", Value::Null, "unknown"), NONE);
        assert_eq!(read(&mut w, "a", json!(false), "dirty"), NONE);
        assert_eq!(read(&mut w, "b", Value::Null, "unknown"), NONE);
        assert_eq!(read(&mut w, "b", json!(false), "dirty"), [CONFLICTING]);
        assert_eq!(read(&mut w, "b", json!(true), "clean"), NONE);
        assert_eq!(read(&mut w, "b", json!(false), "dirty"), [CONFLICTING]);
    }

    /// Brings one look into the stored watch: the ids of the events it made.
    fn stored(d: &mut Data, mergeable: bool, state: &str) -> Vec<String> {
        let before: Vec<String> = d.event_history.keys().cloned().collect();
        let w = d.watches.get_mut("w").unwrap();
        let pr = json!({ "head": { "sha": "a" }, "state": "open", "merged": false,
            "mergeable": mergeable, "mergeable_state": state, "updated_at": "2026-01-01T00:00:00Z" });
        w.snapshot = snapshot(&pr, &w.snapshot).unwrap();
        let news = news(w, true);
        persist_standing(d, news, &Default::default());
        let ids = d.event_history.keys().cloned();
        ids.filter(|id| !before.contains(id)).collect()
    }

    #[test]
    fn the_same_conflict_has_one_id_whenever_it_is_processed_and_the_next_another() {
        let mut d = Data::default();
        d.watches.insert("w".into(), watch());
        assert_eq!(stored(&mut d, true, "clean"), NONE);
        let restarted = |d: &Data| -> Data {
            serde_json::from_value(serde_json::to_value(d).unwrap()).unwrap()
        };
        // It stopped before the first was stored, and did it again later.
        let mut again = restarted(&d);
        let first = stored(&mut d, false, "dirty");
        assert_eq!(first.len(), 1);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(stored(&mut again, false, "dirty"), first);
        // It stopped after: nothing new.
        let mut d = restarted(&d);
        assert_eq!(stored(&mut d, false, "dirty"), NONE);
        // It comes back at once, with nothing else changed.
        assert_eq!(stored(&mut d, true, "clean"), NONE);
        let second = stored(&mut d, false, "dirty");
        assert_eq!(second.len(), 1);
        assert_ne!(second, first);
        // A needed rebase goes the same way.
        let mut again = restarted(&d);
        let rebase = stored(&mut d, true, "behind");
        assert_eq!(rebase.len(), 1);
        assert_eq!(stored(&mut again, true, "behind"), rebase);
    }

    #[test]
    fn a_needed_rebase_is_told_once_per_commit() {
        let mut w = watch();
        assert_eq!(read(&mut w, "a", json!(true), "behind"), [NEEDS_REBASE]);
        assert_eq!(read(&mut w, "a", json!(true), "blocked"), NONE);
        assert_eq!(read(&mut w, "a", json!(true), "behind"), NONE);
        assert_eq!(read(&mut w, "b", json!(true), "behind"), [NEEDS_REBASE]);
    }

    #[test]
    fn all_checks_passed_is_told_when_the_last_one_has() {
        let mut w = watch();
        let set = |w: &mut Watch, key: &str, name: &str, run: u64, conclusion: Option<&str>| {
            let ci = CiEntity {
                name: Some(name.into()),
                html_url: Some(format!(
                    "https://github.com/owner/repo/actions/runs/{run}/job/{key}"
                )),
                sha: "a".into(),
                status: if conclusion.is_some() {
                    "completed"
                } else {
                    "in_progress"
                }
                .into(),
                conclusion: conclusion.map(str::to_owned),
                attempt: 1,
                updated_at: format!("2026-01-01T00:00:0{}Z", key.len()),
                trigger: None,
            };
            w.snapshot.ci.insert(format!("check_run:{key}"), ci);
            kinds(w)
        };
        assert_eq!(kinds(&mut w), NONE, "no checks is not all passed");
        assert_eq!(set(&mut w, "1", "test", 1, None), NONE);
        assert_eq!(set(&mut w, "2", "lint", 1, Some("skipped")), NONE);
        assert_eq!(set(&mut w, "1", "test", 1, Some("success")), [ALL_PASSED]);
        assert_eq!(set(&mut w, "1", "test", 1, Some("success")), NONE);
        // One name in two workflows: neither hides the other.
        assert_eq!(set(&mut w, "3", "test", 2, Some("failure")), NONE);
        // It ran again in the same run, under a new id.
        assert_eq!(set(&mut w, "44", "test", 2, Some("success")), [ALL_PASSED]);
    }
    /// A commit's workflow runs, `(id, name, trigger, conclusion)`, and their jobs,
    /// `(run, name, conclusion)`; no conclusion is one that still goes on.
    fn commit(
        runs: &[(u64, &str, &str, Option<&str>)],
        jobs: &[(u64, &str, Option<&str>)],
    ) -> Checks {
        let mut w = watch();
        let entity = |name: &str, url: String, conclusion: Option<&str>, trigger: Option<&str>| {
            let status = conclusion.map_or("in_progress", |_| "completed");
            CiEntity {
                name: Some(name.into()),
                html_url: Some(format!("https://github.com/owner/repo/actions/runs/{url}")),
                sha: "a".into(),
                status: status.into(),
                conclusion: conclusion.map(str::to_owned),
                attempt: 1,
                updated_at: "2026-01-01T00:00:00Z".into(),
                trigger: trigger.map(str::to_owned),
            }
        };
        for (id, name, trigger, conclusion) in runs {
            let run = entity(name, id.to_string(), *conclusion, Some(trigger));
            w.snapshot.ci.insert(format!("workflow_run:{id}"), run);
        }
        for (at, (run, name, conclusion)) in jobs.iter().enumerate() {
            let job = entity(name, format!("{run}/job/{at}"), *conclusion, None);
            w.snapshot.ci.insert(format!("check_run:{at}"), job);
        }
        checks(&w.snapshot)
    }
    const PASSED: Option<&str> = Some("success");
    const FAILED: Option<&str> = Some("failure");
    const CANCELLED: Option<&str> = Some("cancelled");

    // Prevents: a draft that becomes ready for review, whose first run is
    // cancelled for the second, never counting as passed.
    #[test]
    fn a_run_that_a_newer_one_replaced_no_longer_counts() {
        let second = |conclusion| (10, "CI", "pull_request", conclusion);
        // The name of a matrix job is not filled in when it is cancelled early.
        for first in [CANCELLED, FAILED] {
            let runs = [(9, "CI", "pull_request", first), second(PASSED)];
            let jobs = [
                (9, "test", first),
                (9, "test (${{ matrix.os }})", CANCELLED),
                (10, "test", PASSED),
            ];
            assert_eq!(commit(&runs, &jobs), Checks::Passed);
        }
        // The second still runs, or fails, or was cancelled itself.
        let first = (9, "CI", "pull_request", PASSED);
        for (conclusion, all) in [
            (None, Checks::Open),
            (FAILED, Checks::Failed),
            (CANCELLED, Checks::Failed),
        ] {
            let jobs = [(9, "test", PASSED), (10, "test", conclusion)];
            assert_eq!(commit(&[first, second(conclusion)], &jobs), all);
        }
    }

    // Prevents: "all passed" because somebody added a label, whose run passes the
    // job by that has failed or still goes on.
    #[test]
    fn what_was_skipped_replaces_nothing() {
        let skipped = Some("skipped");
        for (conclusion, all) in [(FAILED, Checks::Failed), (None, Checks::Open)] {
            let first = (9, "CI", "pull_request", conclusion);
            let jobs = [(9, "test", conclusion), (10, "test", skipped)];
            assert_eq!(
                commit(&[first, (10, "CI", "pull_request", skipped)], &jobs),
                all
            );
            // Another job of that run did pass.
            let mut jobs = jobs.to_vec();
            jobs.push((10, "label", PASSED));
            assert_eq!(
                commit(&[first, (10, "CI", "pull_request", PASSED)], &jobs),
                all
            );
        }
        // Alone it is no obstacle, as before.
        let runs = [(9, "CI", "pull_request", PASSED)];
        let jobs = [(9, "test", PASSED), (9, "deploy", skipped)];
        assert_eq!(commit(&runs, &jobs), Checks::Passed);
    }

    // Prevents: "all passed" while a run that nothing replaced has failed.
    #[test]
    fn a_failure_that_no_newer_run_repeats_still_counts() {
        // Another trigger, or another workflow, is no newer run of this one.
        for (name, trigger) in [("CI", "push"), ("Docs", "pull_request")] {
            for first in [FAILED, CANCELLED] {
                let runs = [
                    (9, name, trigger, first),
                    (10, "CI", "pull_request", PASSED),
                ];
                let jobs = [(9, "test", first), (10, "test", PASSED)];
                assert_eq!(commit(&runs, &jobs), Checks::Failed, "{name} {trigger}");
            }
        }
        // The newer run has no such job.
        let runs = [
            (9, "CI", "pull_request", FAILED),
            (10, "CI", "pull_request", PASSED),
        ];
        let jobs = [(9, "lint", FAILED), (10, "test", PASSED)];
        assert_eq!(commit(&runs, &jobs), Checks::Failed);
    }
}
