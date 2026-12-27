//! What a pull request as a whole came to: a conflict, a needed rebase, all
//! checks passed. No delivery says so. It is read from the stored state after
//! each change, by webhooks and by looking alike, and told once per commit.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::normalize::make_event;
use super::types::{Category, PrEvent, Snapshot, Watch};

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

/// Every check of the newest commit, each in its newest run.
fn checks(snapshot: &Snapshot) -> Checks {
    let mut newest = BTreeMap::new();
    for (key, ci) in &snapshot.ci {
        if snapshot.head_sha.as_deref() != Some(ci.sha.as_str()) {
            continue;
        }
        let (kind, entity) = key.split_once(':').unwrap_or((key, key));
        // Two workflows can have a job of one name; a job that ran again keeps
        // its run. The name in a status delivery is the repository's.
        let name = match kind {
            "status" => (kind, entity, ""),
            _ => {
                let url = ci.html_url.as_deref().unwrap_or("");
                let run = url.split_once("/job/").map_or("", |(run, _)| run);
                (kind, ci.name.as_deref().unwrap_or(entity), run)
            }
        };
        let old = newest.entry(name).or_insert(ci);
        if (&ci.updated_at, ci.attempt) > (&old.updated_at, old.attempt) {
            *old = ci;
        }
    }
    let mut all = if newest.is_empty() {
        Checks::Open
    } else {
        Checks::Passed
    };
    for ci in newest.values() {
        match super::notifications::outcome(ci) {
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
    use crate::webhooks::types::{CiEntity, Data};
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
}
