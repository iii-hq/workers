//! What a pull request as a whole came to: a conflict, a needed rebase, all
//! checks passed. No delivery says so. It is read from the stored state after
//! each change, by webhooks and by looking alike, and told once per commit. That
//! checks never reported, or that only the required ones passed, is told by
//! looking alone.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use super::normalize::make_event;
use super::notifications::outcome;
use super::types::{Category, CiEntity, PrEvent, Snapshot, Watch};

pub const CONFLICTING: &str = "pull_request:conflicting";
pub const NEEDS_REBASE: &str = "pull_request:needs_rebase";
pub const ALL_PASSED: &str = "ci:all_passed";
pub const REQUIRED_PASSED: &str = "ci:required_passed";
pub const NOT_REPORTED: &str = "ci:not_reported";

/// How long the checks of a commit have to report: some start late.
const TIME_TO_REPORT: Duration = Duration::minutes(15);
/// Checks named in one event, and how much of each name.
const NAMED: usize = 20;
const NAME_CHARS: usize = 200;

/// The commit each was last told of, and how often this watch had such news.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    conflicting: Option<String>,
    needs_rebase: Option<String>,
    all_passed: Option<String>,
    required_passed: Option<RequiredPassed>,
    not_reported: Option<String>,
    /// The newest commit, and when a look first saw it.
    pub(super) since: Option<(String, DateTime<Utc>)>,
    times: u64,
}

/// That the required checks have passed is told: by itself, or because all had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct RequiredPassed {
    sha: String,
    /// The branch it is to go into: another one can require others.
    base: String,
    /// Which were required, in small letters: when one of them fails it can be told
    /// again, and GitHub is not asked for them until then. `None`: not known yet.
    names: Option<BTreeSet<String>>,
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
    matches!(
        kind,
        CONFLICTING | NEEDS_REBASE | ALL_PASSED | REQUIRED_PASSED | NOT_REPORTED
    )
}

/// What came to be since the last call. On a watch's first state the caller
/// drops it: that is where the watch starts from. `all_read`: no check is known
/// to be missing or kept back from the login, or nobody could say that all have
/// passed.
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

/// `snapshot` without the statuses in `expected`: GitHub lists those, and they
/// have not reported.
fn reported(snapshot: &Snapshot, expected: &[String]) -> Snapshot {
    let expected: BTreeSet<String> = expected.iter().map(|n| n.to_lowercase()).collect();
    let waits = |key: &str| {
        let status = key.strip_prefix("status:");
        status.is_some_and(|name| expected.contains(&name.to_lowercase()))
    };
    let mut reported = snapshot.clone();
    reported.ci.retain(|key, _| !waits(key));
    reported
}

/// Whether every check that has reported passed, and nobody was told so yet. With
/// only statuses that are `expected`, none has reported, and none stands against it.
pub(super) fn passed_untold(w: &Watch, expected: &[String]) -> bool {
    let reported = reported(&w.snapshot, expected);
    let passed = match of_newest(&reported).next() {
        Some(_) => checks(&reported) == Checks::Passed,
        None => !expected.is_empty(),
    };
    w.live() && w.standing.all_passed != w.snapshot.head_sha && passed
}

/// Whether some check has passed and another has not, and only the names of those
/// that `base` requires say what that comes to.
pub(super) fn some_passed_untold(w: &Watch, base: &str) -> bool {
    let head = w.snapshot.head_sha.as_ref();
    let told =
        w.standing.required_passed.as_ref().is_some_and(|told| {
            told.names.is_some() && Some(&told.sha) == head && told.base == base
        });
    let all = newest(&w.snapshot);
    let passed = |c: &Newest| c.kind != "workflow_run" && came_to(c.ci) == Checks::Passed;
    w.live()
        && !told
        && w.standing.all_passed.as_ref() != head
        && all.iter().any(passed)
        && !not_passed(&all).is_empty()
}

/// That each of the `required` checks has passed while another one has not. After
/// `news`, which tells it when all have. `required`: by `base`; empty when nothing
/// is, when nobody knows and when nobody asks.
pub(super) fn required_passed(w: &mut Watch, base: &str, required: &[String]) -> Option<PrEvent> {
    let head = w.snapshot.head_sha.clone()?;
    let all = newest(&w.snapshot);
    let names: BTreeSet<String> = required.iter().map(|n| n.to_lowercase()).collect();
    let told = &mut w.standing.required_passed;
    let of_another = |told: &RequiredPassed| told.sha != head || told.base != base;
    if told.as_ref().is_some_and(of_another) {
        *told = None;
    }
    if w.standing.all_passed.as_ref() == Some(&head) {
        told.get_or_insert_with(|| RequiredPassed {
            sha: head.clone(),
            base: base.to_owned(),
            names: None,
        });
    }
    if let Some(known) = told {
        if known.names.is_none() && !names.is_empty() {
            known.names = Some(names);
        }
        let names = known.names.as_ref();
        if names.is_some_and(|names| of_required(&all, names) == Checks::Failed) {
            *told = None;
        }
        return None;
    }
    let others = not_passed(&all);
    if !w.live() || of_required(&all, &names) != Checks::Passed || others.is_empty() {
        return None;
    }
    let others = listed(&others, |c| format!("{}: {}", cut(c.name), outcome(c.ci)));
    w.standing.required_passed = Some(RequiredPassed {
        sha: head,
        base: base.to_owned(),
        names: Some(names),
    });
    w.standing.times += 1;
    let mut event = make_event(w, Category::Ci, REQUIRED_PASSED, "standing", 0, false);
    event.detail.body = Some(format!(
        "Every check that the branch requires has passed for this commit. These others have not:\n{others}"
    ));
    Some(event)
}

fn cut(name: &str) -> String {
    name.chars().take(NAME_CHARS).collect()
}

/// The first of `all`, a line each, and how many more there are.
fn listed<T>(all: &[T], line: impl Fn(&T) -> String) -> String {
    let mut lines: Vec<String> = all.iter().take(NAMED).map(line).collect();
    if all.len() > NAMED {
        lines.push(format!("and {} more", all.len() - NAMED));
    }
    lines.join("\n")
}

/// Which of the `required` and `expected` checks the newest commit has neither
/// as a check nor as a status that has reported. One that was cancelled in a run
/// that a newer one replaced is missing too: no other check speaks for it. GitHub
/// does not mind the case.
pub(super) fn missing(
    snapshot: &Snapshot,
    required: &[String],
    expected: &[String],
) -> Vec<String> {
    let mut known: BTreeSet<String> = newest(&reported(snapshot, expected))
        .iter()
        .filter(|c| c.kind != "workflow_run")
        .map(|c| c.name.to_lowercase())
        .collect();
    let all = required.iter().chain(expected);
    all.filter(|name| known.insert(name.to_lowercase()))
        .cloned()
        .collect()
}

/// That the newest commit still lacks checks a while after a look first saw it:
/// the required ones in `missing`, or any at all. `None` there: nobody asks, or
/// the look could not tell. GitHub starts none while there are conflicts.
pub(super) fn not_reported(
    w: &mut Watch,
    missing: Option<&[String]>,
    now: DateTime<Utc>,
) -> Option<PrEvent> {
    let head = w.snapshot.head_sha.clone()?;
    let since = match &w.standing.since {
        Some((sha, at)) if *sha == head => *at,
        _ => now,
    };
    w.standing.since = Some((head.clone(), since));
    let missing = missing?;
    let waits = w.live()
        && w.snapshot.state.as_deref() == Some("open")
        && w.snapshot.conflicting != Some(true);
    if !waits || now - since < TIME_TO_REPORT || w.standing.not_reported.as_ref() == Some(&head) {
        return None;
    }
    let reported = reported(&w.snapshot, missing);
    let passed = of_newest(&reported).next().is_none() || checks(&reported) == Checks::Passed;
    let text = if of_newest(&w.snapshot).next().is_none() {
        "No check at all has reported for this commit after 15 minutes.".to_owned()
    } else if missing.is_empty() || !passed {
        return None;
    } else {
        format!(
            "The branch requires these checks, and they have not reported for this commit after 15 minutes:\n{}",
            listed(missing, |name| cut(name))
        )
    };
    w.standing.not_reported = Some(head);
    w.standing.times += 1;
    let mut event = make_event(w, Category::Ci, NOT_REPORTED, "standing", 0, false);
    event.detail.body = Some(text);
    Some(event)
}

/// Whether the time that the newest commit's checks have to report was over at
/// `now`, and not yet at `before`: a look between them could not tell it.
pub(super) fn time_is_up(w: &Watch, before: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let since = w.standing.since.as_ref();
    let up = since.map(|(_, at)| *at + TIME_TO_REPORT);
    up.is_some_and(|up| before < up && up <= now)
}

/// The checks of the newest commit by their key, in every run.
fn of_newest(snapshot: &Snapshot) -> impl Iterator<Item = (&String, &CiEntity)> {
    let head = snapshot.head_sha.as_deref();
    let all = snapshot.ci.iter();
    all.filter(move |(_, ci)| head == Some(ci.sha.as_str()))
}

/// How a check stands, or several: the last of these that one of them has.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Checks {
    Passed,
    /// Some run, wait or are not there yet.
    Open,
    Failed,
}
fn came_to(ci: &CiEntity) -> Checks {
    match outcome(ci) {
        "success" | "skipped" | "neutral" => Checks::Passed,
        "failure" | "error" | "timed_out" | "startup_failure" | "cancelled" => Checks::Failed,
        _ => Checks::Open,
    }
}
fn together<'a>(all: impl Iterator<Item = &'a Newest<'a>>) -> Checks {
    let each = all.map(|c| match came_to(c.ci) {
        Checks::Passed if c.comes_again => Checks::Open,
        state => state,
    });
    each.max().unwrap_or(Checks::Open)
}
fn checks(snapshot: &Snapshot) -> Checks {
    together(newest(snapshot).iter())
}
/// How the checks with these names stand, whichever app or workflow each is of. A
/// name that none of them has is open.
fn of_required(all: &[Newest], names: &BTreeSet<String>) -> Checks {
    let each = names.iter().map(|name| {
        let checks = all.iter().filter(|c| c.kind != "workflow_run");
        together(checks.filter(|c| c.name.to_lowercase() == *name))
    });
    each.max().unwrap_or(Checks::Open)
}

/// Those of `all` that have not passed. A run in progress is none of them: its
/// jobs are, and after the last one it takes a moment to end. Nor is a run with a
/// job among them.
fn not_passed<'a>(all: &[Newest<'a>]) -> Vec<Newest<'a>> {
    let mut others = all.to_vec();
    others.retain(|c| came_to(c.ci) != Checks::Passed);
    let jobs = others.iter().filter(|c| c.kind != "workflow_run");
    let jobs: BTreeSet<u64> = jobs.map(|c| c.run).collect();
    others.retain(|c| {
        c.kind != "workflow_run" || (outcome(c.ci) != "in_progress" && !jobs.contains(&c.run))
    });
    others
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

/// Whose a check is, by a number: the workflow of its run, or the app of one that
/// Actions did not make. `None`: not known.
pub(super) fn whose(snapshot: &Snapshot, key: &str, ci: &CiEntity) -> Option<u64> {
    let (kind, entity) = key.split_once(':').unwrap_or((key, key));
    match run_of(kind, entity, ci) {
        0 => ci.source,
        run => snapshot.ci.get(&format!("workflow_run:{run}"))?.source,
    }
}

/// A check, a status or a run of a workflow.
#[derive(Clone, Copy)]
struct Newest<'a> {
    kind: &'a str,
    name: &'a str,
    /// As in [`run_of`].
    run: u64,
    ci: &'a CiEntity,
    /// Only a run that a newer one replaced has it, and the newer one goes on: it
    /// can still bring it.
    comes_again: bool,
}

/// Every check of the newest commit, each in its newest run.
///
/// One commit can have several runs of a workflow, as when a draft becomes ready
/// for review. A job counts in the newest of those that the same thing started,
/// and what was cancelled in a run that a newer one replaced does not count:
/// it is seldom repeated under the same name. What was skipped replaces nothing:
/// a new label can start a run whose jobs all pass it by.
fn newest(snapshot: &Snapshot) -> Vec<Newest<'_>> {
    let of_head = || {
        of_newest(snapshot).map(|(key, ci)| {
            let (kind, entity) = key.split_once(':').unwrap_or((key, key));
            (kind, entity, run_of(kind, entity, ci), ci)
        })
    };
    // What an older version stored has no source: its name stands for it.
    let mut sources = BTreeMap::new();
    for (kind, _, _, ci) in of_head() {
        if let (Some(name), Some(source)) = (&ci.name, ci.source) {
            sources.insert((kind, name.as_str()), source);
        }
    }
    let source_of = |kind: &str, ci: &CiEntity| {
        let by_name = || sources.get(&(kind, ci.name.as_deref()?)).copied();
        ci.source.or_else(by_name).unwrap_or(0)
    };
    let mut workflows = BTreeMap::new();
    let mut last = BTreeMap::new();
    let mut jobs = BTreeSet::new();
    for (kind, entity, run, ci) in of_head() {
        if kind == "check_run" {
            jobs.insert((run, ci.name.as_deref().unwrap_or(entity)));
        }
        if let ("workflow_run", Some(name), Some(trigger)) = (kind, &ci.name, &ci.trigger) {
            let workflow = (name.as_str(), trigger.as_str(), source_of(kind, ci));
            workflows.insert(run, workflow);
            if outcome(ci) != "skipped" {
                let last = last.entry(workflow).or_insert((run, ci));
                if run > last.0 {
                    *last = (run, ci);
                }
            }
        }
    }
    // The run that replaced this one.
    let newer = |run: u64| {
        let last = last.get(workflows.get(&run)?);
        last.filter(|(last, _)| *last > run)
    };
    let mut newest = BTreeMap::new();
    for (kind, entity, run, ci) in of_head() {
        let workflow = workflows.get(&run).filter(|_| outcome(ci) != "skipped");
        if newer(run).is_some() && outcome(ci) == "cancelled" {
            continue;
        }
        // Two workflows can have a job of one name, and two apps a check; a job
        // that ran again keeps its run. The name in a status delivery is the
        // repository's.
        let name = match (kind, workflow) {
            ("status", _) => (kind, entity, "", "", 0),
            (_, Some((workflow, trigger, source))) => {
                let name = ci.name.as_deref().unwrap_or(entity);
                (kind, name, *workflow, *trigger, *source)
            }
            _ => {
                let url = ci.html_url.as_deref().unwrap_or("");
                let run = url.split_once("/job/").map_or("", |(run, _)| run);
                let name = ci.name.as_deref().unwrap_or(entity);
                (kind, name, run, "", source_of(kind, ci))
            }
        };
        let (old_run, old) = newest.entry(name).or_insert((run, ci));
        if (run, &ci.updated_at, ci.attempt) > (*old_run, &old.updated_at, old.attempt) {
            (*old_run, *old) = (run, ci);
        }
    }
    let all = newest.into_iter();
    all.map(|((kind, name, ..), (run, ci))| Newest {
        kind,
        name,
        run,
        ci,
        comes_again: newer(run).is_some_and(|(newer, of_run)| {
            came_to(of_run) == Checks::Open && !jobs.contains(&(*newer, name))
        }),
    })
    .collect()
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
                source: None,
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

    // Prevents: a wall of names, or two entries for one commit after a restart.
    #[test]
    fn missing_checks_are_told_once_per_commit_and_not_all_by_name() {
        let mut w = watch();
        let passed = json!({ "name": "test", "sha": "a", "status": "completed",
            "conclusion": "success", "attempt": 1, "updated_at": "" });
        let passed = serde_json::from_value(passed).unwrap();
        w.snapshot.ci.insert("check_run:1".into(), passed);
        let mut required: Vec<String> = (0..22)
            .map(|n| format!("{n:02}{}", "ü".repeat(300)))
            .collect();
        // GitHub does not mind the case.
        required.push("TEST".into());
        let missing = missing(&w.snapshot, &required, &[]);
        assert_eq!(missing, required[..22]);
        let start = Utc::now();
        let at = |w: &mut Watch, minutes: i64| {
            let told = not_reported(w, Some(&missing), start + Duration::minutes(minutes));
            told.map(|event| event.detail.body.unwrap())
        };
        assert_eq!(at(&mut w, 0), None);
        assert_eq!(at(&mut w, 14), None);
        let mut w: Watch = serde_json::from_value(serde_json::to_value(&w).unwrap()).unwrap();
        let text = at(&mut w, 15).unwrap();
        let names: Vec<_> = text.lines().skip(1).collect();
        assert_eq!((names.len(), names[20]), (21, "and 2 more"));
        assert!(names[..20].iter().all(|name| name.chars().count() == 200));
        let mut w: Watch = serde_json::from_value(serde_json::to_value(&w).unwrap()).unwrap();
        assert_eq!(at(&mut w, 40), None);
    }

    // Prevents: one check named twice, or in letters the rule does not have.
    #[test]
    fn a_missing_check_is_named_once_and_as_the_rule_writes_it() {
        let mut w = watch();
        let pending = json!({ "name": "ci/build", "sha": "a", "status": "pending",
            "conclusion": null, "attempt": 1, "updated_at": "" });
        let pending = serde_json::from_value(pending).unwrap();
        w.snapshot.ci.insert("status:ci/build".into(), pending);
        let (rule, listed) = (["CI/Build".to_owned()], ["ci/build".to_owned()]);
        assert_eq!(missing(&w.snapshot, &rule, &listed), rule);
        // One that runs has reported.
        assert_eq!(missing(&w.snapshot, &rule, &[]), NONE);
    }

    // Prevents: a watch stored by an older version that cannot be read.
    #[test]
    fn what_was_stored_before_is_still_read() {
        let old =
            json!({ "conflicting": null, "needs_rebase": null, "all_passed": "a", "times": 2 });
        let standing: Standing = serde_json::from_value(old).unwrap();
        assert_eq!((standing.times, standing.since), (2, None));
    }

    /// A commit's workflow runs, `(id, name, trigger, conclusion)`, and their jobs,
    /// `(run, name, conclusion)`; no conclusion is one that still goes on.
    fn commit(
        runs: &[(u64, &str, &str, Option<&str>)],
        jobs: &[(u64, &str, Option<&str>)],
    ) -> Checks {
        checks(&watched(runs, jobs).snapshot)
    }
    fn watched(
        runs: &[(u64, &str, &str, Option<&str>)],
        jobs: &[(u64, &str, Option<&str>)],
    ) -> Watch {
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
                source: None,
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
        w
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

    // Prevents: "all passed" because a workflow with the name of the one that failed
    // has passed.
    #[test]
    fn two_workflows_of_one_name_are_told_apart() {
        let runs = [
            (9, "CI", "pull_request", FAILED),
            (10, "CI", "pull_request", PASSED),
        ];
        let jobs = [(9, "test", FAILED), (10, "test", PASSED)];
        let with = |first: Option<u64>, second: Option<u64>| {
            let mut w = watched(&runs, &jobs);
            for (run, source) in [(9, first), (10, second)] {
                let run = w.snapshot.ci.get_mut(&format!("workflow_run:{run}"));
                run.unwrap().source = source;
            }
            checks(&w.snapshot)
        };
        assert_eq!(with(Some(1), Some(2)), Checks::Failed);
        assert_eq!(with(Some(1), Some(1)), Checks::Passed);
        // The first was stored by a version that did not know its workflow.
        assert_eq!(with(None, Some(1)), Checks::Passed);
    }

    // Prevents: the same with the checks of two apps.
    #[test]
    fn two_apps_with_a_check_of_one_name_are_told_apart() {
        let with = |first: Option<u64>, second: Option<u64>| {
            let mut w = watch();
            for (id, conclusion, source) in [(1, "failure", first), (2, "success", second)] {
                let ci = json!({ "name": "build", "sha": "a", "status": "completed", "attempt": 1,
                    "conclusion": conclusion, "updated_at": format!("2026-01-01T00:00:0{id}Z"),
                    "source": source });
                let ci = serde_json::from_value(ci).unwrap();
                w.snapshot.ci.insert(format!("check_run:{id}"), ci);
            }
            checks(&w.snapshot)
        };
        assert_eq!(with(Some(5), Some(6)), Checks::Failed);
        assert_eq!(with(Some(5), Some(5)), Checks::Passed);
        assert_eq!(with(None, Some(5)), Checks::Passed);
    }

    // Prevents: a turn for a run that is about to end, one job named twice, or a wall
    // of names.
    #[test]
    fn the_others_are_named_with_their_state() {
        let others = |runs: &[(u64, &str, &str, Option<&str>)],
                      jobs: &[(u64, &str, Option<&str>)]| {
            let mut w = watched(runs, jobs);
            let event = required_passed(&mut w, "main", &["Test".to_owned()])?;
            let text = event.detail.body.unwrap();
            Some(text.lines().skip(1).map(str::to_owned).collect::<Vec<_>>())
        };
        let ci = |conclusion| (9, "CI", "pull_request", conclusion);
        let test = (9, "test", PASSED);
        // Its last job is over, and the run is not yet.
        assert_eq!(others(&[ci(None)], &[test]), None);
        let named = others(&[ci(None)], &[test, (9, "docs", None)]);
        assert_eq!(named.unwrap(), ["docs: in_progress"]);
        let named = others(&[ci(FAILED)], &[test, (9, "docs", FAILED)]);
        assert_eq!(named.unwrap(), ["docs: failure"]);
        // A run that waits for approval has no job yet.
        let held = (10, "Deploy", "pull_request", Some("action_required"));
        let named = others(&[ci(PASSED), held], &[test]);
        assert_eq!(named.unwrap(), ["Deploy: action_required"]);
        let names: Vec<String> = (0..22)
            .map(|n| format!("{n:02}{}", "ü".repeat(300)))
            .collect();
        let mut jobs = vec![test];
        jobs.extend(names.iter().map(|name| (9, name.as_str(), None)));
        let named = others(&[ci(None)], &jobs).unwrap();
        assert_eq!((named.len(), named[20].as_str()), (21, "and 2 more"));
        let whole = |line: &String| line.ends_with("ü: in_progress") && line.chars().count() == 213;
        assert!(named[..20].iter().all(whole));
    }

    // Prevents: "the required ones have passed" between two jobs of a run, because the
    // one that has not begun was passed by, cancelled or green in the run before.
    #[test]
    fn a_required_check_that_only_a_replaced_run_has_is_open() {
        let required = ["lint".to_owned(), "test".to_owned()];
        for first in [CANCELLED, Some("skipped"), PASSED] {
            let runs = [
                (9, "CI", "pull_request", first),
                (10, "CI", "pull_request", None),
            ];
            let told = |jobs: &[(u64, &str, Option<&str>)]| {
                required_passed(&mut watched(&runs, jobs), "main", &required).is_some()
            };
            let mut jobs = vec![
                (9, "test", first),
                (10, "lint", PASSED),
                (10, "build", None),
            ];
            assert!(!told(&jobs), "{first:?}");
            jobs.push((10, "test", PASSED));
            assert!(told(&jobs), "{first:?}");
        }
    }
}
