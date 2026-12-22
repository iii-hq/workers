//! What iii cloud runs of a project, said to the person (§6.5): the Console's line in the
//! briefing, and what a message's brief and draft know of it. It is read from the memory of
//! [`crate::federation::cloud`]; nothing here asks the `iii-cloud` worker, and without that
//! worker nothing here says anything.

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use crate::federation::cloud::{Commit, Environment, Project, Status};

/// iii cloud projects of one project of the machine.
const PROJECTS_MAX: usize = 10;

/// What iii cloud runs of a project of the machine.
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Linked {
    /// `connected`; `unreachable` when iii cloud did not answer, and this is what `read_at` knew.
    pub account: String,
    /// When iii cloud last answered.
    pub read_at: Option<String>,
    /// The iii cloud projects it is linked to, the ones the person chose first. Never empty.
    pub projects: Vec<LinkedProject>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct LinkedProject {
    pub id: String,
    pub name: String,
    pub team_slug: String,
    pub slug: String,
    /// `chosen`, `used` or `repository`.
    pub how: String,
    /// Its production; `null` when it has none.
    pub environment: Option<Production>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Production {
    pub id: String,
    pub name: String,
    pub branch: Option<String>,
    pub url: Option<String>,
    pub status: String,
    pub health: Option<String>,
    /// What waits for a person there, by kind.
    pub needs: Vec<Need>,
    /// What serves it; `null` before the first deployment.
    pub live: Option<Live>,
    /// The newest deployment, when it is not the one that is live.
    pub latest: Option<Latest>,
    /// The commits of this machine it does not serve; `null` when they could not be counted.
    pub not_live: Option<NotLive>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Need {
    pub kind: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Live {
    pub number: u32,
    pub at: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Latest {
    pub number: u32,
    pub status: String,
    /// The stage it is in, or where it failed.
    pub stage: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct NotLive {
    pub count: u32,
    /// How many of them are on GitHub already.
    pub on_github: u32,
}

/// The iii cloud projects of a project of the machine, each once. Two folders may say the same
/// one: what git could not tell in the first comes from the next.
///
/// Without the account there is none, though the memory keeps those of a folder git was slow in.
pub(crate) fn projects(status: &Status) -> Vec<Project> {
    let mut all: Vec<Project> = vec![];
    if matches!(status.account.as_str(), "signed_out" | "api_key") {
        return all;
    }
    for project in status.folders.iter().flat_map(|f| &f.projects) {
        let Some(known) = all.iter_mut().find(|p| p.id == project.id) else {
            if all.len() < PROJECTS_MAX {
                all.push(project.clone());
            }
            continue;
        };
        for environment in &mut known.environments {
            let Some(again) = project.environments.iter().find(|e| e.id == environment.id) else {
                continue;
            };
            if environment.not_live.is_none() {
                environment.not_live.clone_from(&again.not_live);
            }
            if let (Some(live), Some(other)) = (&mut environment.current, &again.current) {
                if live.commits.is_empty() {
                    live.commits.clone_from(&other.commits);
                }
                if live.made.is_none() {
                    live.made.clone_from(&other.made);
                }
            }
        }
    }
    all
}

/// The line of a project, or why there is none: the code of the first folder that says one, else
/// the state of the account (`signed_out`, `api_key`, `unreachable`), else nothing is known.
pub fn line(status: &Status) -> Result<Linked, Option<String>> {
    let projects = projects(status);
    if projects.is_empty() {
        let folder = status.folders.iter().find_map(|f| f.why.clone());
        return Err(folder.or_else(|| {
            Some(status.account.clone()).filter(|a| !a.is_empty() && a != "connected")
        }));
    }
    Ok(Linked {
        account: status.account.clone(),
        read_at: status.read_at.clone(),
        projects: projects
            .into_iter()
            .map(|p| LinkedProject {
                environment: p.environments.into_iter().find(|e| e.production).map(said),
                id: p.id,
                name: p.name,
                team_slug: p.team_slug,
                slug: p.slug,
                how: p.how,
            })
            .collect(),
    })
}

fn said(environment: Environment) -> Production {
    Production {
        id: environment.id,
        name: environment.name,
        branch: environment.branch,
        url: environment.url,
        status: environment.status,
        health: environment.health,
        needs: environment
            .needs
            .into_iter()
            .map(|n| Need {
                kind: n.kind,
                count: n.count,
            })
            .collect(),
        live: environment.current.map(|d| Live {
            number: d.number,
            at: d.finished_at,
        }),
        latest: environment.latest.map(|d| Latest {
            number: d.number,
            status: d.status,
            stage: d.stage,
        }),
        not_live: environment.not_live.map(|n| NotLive {
            count: n.count,
            on_github: n.on_github,
        }),
    }
}

// --- in a message (§6.5.1) -----------------------------------------------------------------------

/// Environments in a message's request, and subjects of commits in each list.
const ENVIRONMENTS_MAX: usize = 10;
const SUBJECTS_MAX: usize = 10;
/// Older than this, what iii cloud said is not an answer about now.
pub(crate) const FRESH_MS: i64 = 10 * 60_000;
/// Facts of the code's own in one brief.
const FACTS_MAX: usize = 6;

/// The hour an RFC 3339 text says, in ms.
pub(crate) fn moment(conn: &rusqlite::Connection, text: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT CAST(strftime('%s', ?1) AS INTEGER) * 1000",
        [text],
        |r| r.get(0),
    )
}

/// What a message's request says of iii cloud: each environment, production first. `base` is the
/// address of iii cloud. Only what is listed here goes: the draft is for another person, so
/// never a line of a log, a variable, or why a deployment failed. What git could not tell is
/// `null`. `None`: the project is linked to nothing.
pub(crate) fn for_message(status: &Status, base: Option<&str>) -> Option<Vec<Value>> {
    let projects = projects(status);
    let mut all: Vec<(&Project, &Environment)> = projects
        .iter()
        .flat_map(|p| p.environments.iter().map(move |e| (p, e)))
        .collect();
    all.sort_by_key(|(_, e)| !e.production);
    all.truncate(ENVIRONMENTS_MAX);
    (!projects.is_empty()).then(|| {
        all.into_iter()
            .map(|(project, e)| {
                let newest = |is: &[&str]| {
                    e.latest
                        .as_ref()
                        .filter(|d| is.contains(&d.status.as_str()))
                };
                json!({
                    "project": project.name,
                    "environment": e.name,
                    "production": e.production,
                    "url": e.url,
                    "health": e.health,
                    "live": e.current.as_ref().map(|d| json!({
                        "deployment": d.number, "at": d.finished_at, "changes": subjects(&d.commits),
                    })),
                    "moving": newest(&["queued", "in_progress", "needs_action"])
                        .map(|d| json!({ "deployment": d.number, "stage": d.stage })),
                    "last_failed": newest(&["failed"]).map(|d| json!({ "deployment": d.number })),
                    "not_live": e.not_live.as_ref().map(|n| subjects(&n.commits)),
                    "not_live_count": e.not_live.as_ref().map(|n| n.count),
                    "read_at": status.read_at,
                    "page": base
                        .filter(|_| !project.team_slug.is_empty() && !project.slug.is_empty())
                        .map(|base| format!(
                            "{}/{}/{}/{}",
                            base.trim_end_matches('/'), project.team_slug, project.slug, e.name
                        )),
                })
            })
            .collect()
    })
}

fn subjects(commits: &[Commit]) -> Vec<String> {
    commits
        .iter()
        .filter_map(|c| {
            let line: String = c.message.lines().next()?.chars().take(120).collect();
            Some(line.trim().to_owned()).filter(|line| !line.is_empty())
        })
        .take(SUBJECTS_MAX)
        .collect()
}

/// Where some work's commits, each with when it was made, are live: the deployment that has them,
/// `false` when they are not up, and `None` when it is not known, which is never said as a yes or
/// a no. The newest commit decides. An older one that seems not to be up may have gone up in a
/// squash of before, whose pull request nobody knows any more: then it is not known.
pub(crate) fn has(status: &Status, commits: &[(String, i64)]) -> Option<Value> {
    let newest = commits.iter().map(|(_, at)| *at).max()?;
    let mut verdicts: Vec<Value> = vec![];
    for project in projects(status) {
        for environment in project.environments.iter().filter(|e| e.production) {
            let Some(live) = &environment.current else {
                continue;
            };
            let made = live.made.as_ref();
            let served: HashSet<&str> = live
                .commits
                .iter()
                .map(|c| c.sha.as_str())
                .chain(live.sha.as_deref())
                .chain(live.pull_head.as_deref())
                .chain(made.into_iter().flat_map(|m| &m.live).map(String::as_str))
                .collect();
            let missing: HashSet<&str> = environment
                .not_live
                .iter()
                .flat_map(|n| &n.commits)
                .map(|c| c.sha.as_str())
                .chain(
                    made.into_iter()
                        .flat_map(|m| &m.not_live)
                        .map(String::as_str),
                )
                .filter(|sha| !served.contains(sha))
                .collect();
            let all = |among: &HashSet<&str>, from: i64| {
                commits
                    .iter()
                    .filter(|(_, at)| *at >= from)
                    .all(|(sha, _)| among.contains(sha.as_str()))
            };
            let up = all(&served, newest)
                && !commits.iter().any(|(sha, _)| missing.contains(sha.as_str()))
                // What an amend or a rebase left behind is in no list; without the lists of
                // `made`, neither is a commit of a branch nobody sent.
                && (made.is_some() || all(&served, i64::MIN));
            if up {
                verdicts.push(json!({ "project": project.name, "deployment": live.number }));
            } else if all(&missing, newest) {
                verdicts.push(json!(false));
            } else {
                return None;
            }
        }
    }
    // Up in one project of iii cloud and not in another is neither.
    let first = verdicts.first()?.clone();
    verdicts
        .iter()
        .all(|v| v.is_object() == first.is_object())
        .then_some(first)
}

/// The facts "What iii cloud knows" of a brief, from the `cloud` of its context: live, on its way,
/// or still on this machine. The code writes them, never the model.
pub(crate) fn facts(cloud: &Value) -> Vec<Value> {
    let mut facts = vec![];
    for e in cloud
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["production"] == json!(true))
    {
        let project = e["project"].as_str().unwrap_or_default();
        let mut fact = |state: &str, label: String, deployment: &Value, more: Value| {
            let page = e["page"].as_str().map(|page| match deployment.as_u64() {
                Some(number) => format!("{page}/deployments/{number}"),
                None => page.to_owned(),
            });
            let mut fact = json!({
                "kind": "deploy",
                "ref": page.unwrap_or_default(),
                "label": label,
                "state": state,
                "project": project,
                "environment": e["environment"],
                "deployment": deployment,
            });
            if let (Some(fact), Value::Object(more)) = (fact.as_object_mut(), more) {
                fact.extend(more);
            }
            facts.push(fact);
        };
        let number = |d: &Value| d["deployment"].as_u64().unwrap_or_default();
        if e["live"].is_object() {
            let live = &e["live"];
            fact(
                "live",
                format!("{project} #{} is live", number(live)),
                &live["deployment"],
                json!({ "at": live["at"], "url": e["url"] }),
            );
        }
        if e["moving"].is_object() {
            let moving = &e["moving"];
            fact(
                "moving",
                format!("{project} #{} is on its way", number(moving)),
                &moving["deployment"],
                json!({ "stage": moving["stage"] }),
            );
        }
        if let Some(count) = e["not_live_count"].as_u64().filter(|n| *n > 0) {
            let commits = if count == 1 {
                "commit is"
            } else {
                "commits are"
            };
            fact(
                "not_live",
                format!("{project}: {count} {commits} not live yet"),
                &Value::Null,
                json!({ "count": count }),
            );
        }
    }
    facts.truncate(FACTS_MAX);
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::federation::cloud::MadeHere;

    fn status(value: Value) -> Status {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_project_says_each_linked_one_once_with_its_production() {
        let shop = |not_live: Value| {
            json!({ "id": "shop", "name": "Shop", "team_slug": "acme", "slug": "shop", "how": "chosen",
                "environments": [
                    { "id": "e2", "name": "preview", "production": false },
                    { "id": "e1", "name": "production", "production": true, "branch": "main",
                      "url": "https://shop.example", "status": "active", "health": "healthy",
                      "needs": [{ "kind": "deployment_failed", "count": 1 }],
                      "current": { "id": "d41", "number": 41, "sha": "abc", "finished_at": "2026-12-22T09:00:00Z" },
                      "latest": { "id": "d42", "number": 42, "status": "failed", "stage": "build" },
                      "not_live": not_live },
                ] })
        };
        let said = line(&status(json!({
            "account": "connected", "read_at": "2026-12-22T10:00:00Z",
            "folders": [
                { "folder": "/a", "projects": [shop(Value::Null)] },
                { "folder": "/b", "why": null, "projects": [
                    shop(json!({ "served": "abc", "count": 3, "on_github": 1, "commits": [] })),
                    { "id": "docs", "name": "Docs", "how": "repository", "environments": [] },
                ] },
                { "folder": "/c", "why": "no_git" },
            ],
        })))
        .unwrap();
        assert_eq!(
            serde_json::to_value(said).unwrap(),
            json!({ "account": "connected", "read_at": "2026-12-22T10:00:00Z", "projects": [
                { "id": "shop", "name": "Shop", "team_slug": "acme", "slug": "shop", "how": "chosen",
                  "environment": {
                    "id": "e1", "name": "production", "branch": "main", "url": "https://shop.example",
                    "status": "active", "health": "healthy",
                    "needs": [{ "kind": "deployment_failed", "count": 1 }],
                    "live": { "number": 41, "at": "2026-12-22T09:00:00Z" },
                    "latest": { "number": 42, "status": "failed", "stage": "build" },
                    "not_live": { "count": 3, "on_github": 1 },
                  } },
                { "id": "docs", "name": "Docs", "team_slug": "", "slug": "", "how": "repository", "environment": null },
            ] })
        );
    }

    #[test]
    fn without_a_link_it_says_why_and_never_makes_one_up() {
        let why = |account: &str, folders: Value| {
            line(&status(json!({ "account": account, "folders": folders }))).unwrap_err()
        };
        let silent = json!({ "folder": "/a" });
        assert_eq!(
            why(
                "connected",
                json!([silent, { "folder": "/b", "why": "no_github" }, { "folder": "/c", "why": "no_git" }])
            ),
            Some("no_github".into())
        );
        assert_eq!(
            why("signed_out", json!([silent])),
            Some("signed_out".into())
        );
        assert_eq!(why("unreachable", json!([])), Some("unreachable".into()));
        let kept = json!({ "folder": "/a", "projects": [{ "id": "shop", "name": "Shop" }] });
        assert_eq!(why("api_key", json!([kept])), Some("api_key".into()));
        // Git took too long: nobody knows why.
        assert_eq!(why("connected", json!([silent])), None);
    }

    /// A production serving #41, with #42 broken, one commit to send, and a squashed pull request.
    fn shop() -> Status {
        status(json!({
            "account": "connected", "read_at": "2026-12-22T10:00:00Z",
            "folders": [{ "folder": "/a", "projects": [{
                "id": "shop", "name": "Shop", "team_slug": "acme", "slug": "shop", "how": "chosen",
                "environments": [
                    { "id": "e2", "name": "preview", "production": false },
                    { "id": "e1", "name": "production", "production": true, "url": "https://shop.example",
                      "status": "active", "health": "healthy",
                      "current": { "id": "d41", "number": 41, "sha": "squash", "pull_head": "head",
                        "finished_at": "2026-12-22T09:00:00Z", "commits": [
                          { "sha": "squash", "message": "Fix login (#7)\n\nTOKEN=secret" },
                          { "sha": "older", "message": "Add cart" } ] },
                      "latest": { "id": "d42", "number": 42, "status": "failed", "stage": "build",
                                  "reason": "error: TOKEN=secret" },
                      "not_live": { "served": "squash", "count": 1, "on_github": 0,
                        "commits": [{ "sha": "new", "message": "Add coupons" }] } },
                ] }] }],
        }))
    }

    #[test]
    fn a_message_is_told_what_is_live_and_nothing_of_why_a_deployment_failed() {
        let cloud = json!(for_message(&shop(), Some("https://cloud.example/")).unwrap());
        assert_eq!(
            cloud[0],
            json!({
                "project": "Shop", "environment": "production", "production": true,
                "url": "https://shop.example", "health": "healthy",
                "live": { "deployment": 41, "at": "2026-12-22T09:00:00Z",
                          "changes": ["Fix login (#7)", "Add cart"] },
                "moving": null, "last_failed": { "deployment": 42 },
                "not_live": ["Add coupons"], "not_live_count": 1,
                "read_at": "2026-12-22T10:00:00Z",
                "page": "https://cloud.example/acme/shop/production",
            })
        );
        assert_eq!(cloud[1]["environment"], "preview");
        assert_eq!(cloud[1]["not_live"], Value::Null, "git could not tell");
        assert!(!cloud.to_string().contains("secret"), "{cloud}");
        let nothing = status(json!({ "account": "connected", "folders": [{ "folder": "/a" }] }));
        assert_eq!(for_message(&nothing, None), None);
    }

    #[test]
    fn work_is_live_or_not_only_when_its_commits_say_so() {
        // The commits in the order they were made.
        let has = |status: &Status, commits: &[&str]| {
            let commits: Vec<_> = (1..).zip(commits).map(|(at, &c)| (c.into(), at)).collect();
            has(status, &commits)
        };
        let live = Some(json!({ "project": "Shop", "deployment": 41 }));
        let (no, unknown) = (Some(json!(false)), None);
        let blind = shop();
        assert_eq!(has(&blind, &["older"]), live);
        assert_eq!(
            has(&blind, &["head"]),
            live,
            "the squash of its pull request"
        );
        assert_eq!(has(&blind, &["older", "new"]), no, "the last of it");
        assert_eq!(has(&blind, &["amended", "older"]), unknown);
        assert_eq!(has(&blind, &["older", "elsewhere"]), unknown);
        assert_eq!(has(&blind, &["elsewhere"]), unknown);
        assert_eq!(has(&blind, &[]), unknown);

        // With what git says of every commit made here, in any worktree.
        let mut seen = shop();
        let production = &mut seen.folders[0].projects[0].environments[1];
        production.current.as_mut().unwrap().made = Some(MadeHere {
            live: vec!["first".into()],
            not_live: vec!["branch".into(), "before".into()],
        });
        assert_eq!(has(&seen, &["first", "head"]), live);
        assert_eq!(has(&seen, &["amended", "older"]), live, "only a leftover");
        assert_eq!(has(&seen, &["branch"]), no, "in a worktree");
        // Its pull request was squashed before the one that is live: git can't tell.
        assert_eq!(has(&seen, &["before", "older"]), unknown);

        // A second project of iii cloud that does not have it.
        let mut two = shop();
        let mut other = two.folders[0].projects[0].clone();
        other.id = "docs".into();
        let current = other.environments[1].current.as_mut().unwrap();
        (current.sha, current.commits) = (None, vec![]);
        other.environments[1].not_live.as_mut().unwrap().commits = vec![Commit {
            sha: "older".into(),
            ..Commit::default()
        }];
        two.folders[0].projects.push(other);
        assert_eq!(has(&two, &["older"]), unknown);
        assert_eq!(has(&two, &["head"]), live);
    }

    #[test]
    fn the_facts_say_live_on_its_way_and_not_up_with_the_page_in_iii_cloud() {
        let mut cloud = json!(for_message(&shop(), Some("https://cloud.example")).unwrap());
        cloud[0]["moving"] = json!({ "deployment": 43, "stage": "build" });
        let facts = facts(&cloud);
        let page = "https://cloud.example/acme/shop/production";
        assert_eq!(
            facts,
            [
                json!({ "kind": "deploy", "state": "live", "label": "Shop #41 is live",
                    "ref": format!("{page}/deployments/41"), "project": "Shop",
                    "environment": "production", "deployment": 41,
                    "at": "2026-12-22T09:00:00Z", "url": "https://shop.example" }),
                json!({ "kind": "deploy", "state": "moving", "label": "Shop #43 is on its way",
                    "ref": format!("{page}/deployments/43"), "project": "Shop",
                    "environment": "production", "deployment": 43, "stage": "build" }),
                json!({ "kind": "deploy", "state": "not_live", "label": "Shop: 1 commit is not live yet",
                    "ref": page, "project": "Shop", "environment": "production",
                    "deployment": null, "count": 1 }),
            ]
        );
        assert!(super::facts(&Value::Null).is_empty());
    }

    #[test]
    fn the_hour_iii_cloud_answered_is_read_in_utc() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let at = |text: &str| moment(&conn, text).unwrap();
        assert_eq!(at("1970-01-02T00:00:00Z"), Some(86_400_000));
        assert_eq!(at("1970-01-01T21:00:00.250-03:00"), Some(86_400_000));
        assert_eq!(at("yesterday"), None);
    }
}
