//! What iii cloud runs of a project, said to the person (§6.5): the Console's line in the
//! briefing, and what a message's brief and draft know of it. It is read from the memory of
//! [`crate::federation::cloud`]; nothing here asks the `iii-cloud` worker, and without that
//! worker nothing here says anything.

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use crate::federation::cloud::{Commit, Environment, Newest, Project, Status};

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
    /// While production has no deployment, the environment that has one: what is live first, then
    /// the newest. `null` when production has one, and when nothing was deployed anywhere.
    pub elsewhere: Option<Production>,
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
    /// What the newest of them are called, at most 5. Only for the agent of a conversation the person opened, in a
    /// turn that goes by their words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commits: Option<Vec<String>>,
    /// Of production, for the same agent: what it calls when the person asks to publish the ones that are not on GitHub.
    /// Absent when they all are there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_publish: Option<String>,
    /// The folder could not be read now, and this is how it was at that time: commits made since are not in it. Say when
    /// it is from, and never that there is nothing to publish. Only in an answer to the person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_read_since: Option<String>,
}

/// Who [`line`] is said to.
pub enum Reader {
    Any,
    /// The person, through the agent of their conversation: what their commits are called is theirs alone to hear.
    Person {
        /// The status could not be read again for this answer: when it is from.
        not_read_since: Option<String>,
    },
}

/// How the commits of a project go live. A name can be of two: the `iii-cloud` worker asks which then.
fn to_publish(project: &str) -> String {
    let call = json!({ "project": project });
    format!(
        "When they ask to publish them, in whatever words, a yes to your offer included, call iii-cloud::publish {call} (pre-verified, no discovery needed): it begins the work that checks them, and nothing goes live before they press “Deploy”. Never use git push for that, nor advise it: what lands on the branch of production goes live with no check."
    )
}

/// Names of commits in one answer.
const NAMES_MAX: usize = 5;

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
pub fn line(status: &Status, reader: Reader) -> Result<Linked, Option<String>> {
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
            .map(|p| {
                let (production, others): (Vec<_>, Vec<_>) =
                    p.environments.into_iter().partition(|e| e.production);
                let environment = production.into_iter().next();
                let elsewhere = others
                    .into_iter()
                    .filter(|e| deployed(e) && !environment.as_ref().is_some_and(deployed))
                    .max_by_key(|e| e.current.as_ref().map(|d| d.finished_at.clone()));
                LinkedProject {
                    environment: environment.map(|e| said(e, &p.name, &reader)),
                    elsewhere: elsewhere.map(|e| said(e, &p.name, &reader)),
                    id: p.id,
                    name: p.name,
                    team_slug: p.team_slug,
                    slug: p.slug,
                    how: p.how,
                }
            })
            .collect(),
    })
}

/// Whether [`line`] has something to say.
pub fn is_linked(status: &Status) -> bool {
    !projects(status).is_empty()
}

/// The folder [`line`] says is not in iii cloud yet, for putting it there without asking which one it is.
pub fn unlinked(status: &Status) -> Option<String> {
    let folder = status.folders.iter().find(|f| f.why.is_some())?;
    let root = folder.root.clone().unwrap_or(folder.folder.clone());
    (folder.why.as_deref() == Some("not_in_iii_cloud")).then_some(root)
}

fn deployed(environment: &Environment) -> bool {
    environment.current.is_some() || environment.latest.is_some()
}

fn said(environment: Environment, project: &str, reader: &Reader) -> Production {
    let production = environment.production;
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
        not_live: environment.not_live.map(|n| {
            let (named, not_read_since) = match reader {
                Reader::Any => (false, None),
                Reader::Person { not_read_since } => (true, not_read_since.clone()),
            };
            let mut commits = subjects(&n.commits);
            commits.truncate(NAMES_MAX);
            // As it was then, there may be more by now.
            let to_go = n.count > n.on_github || not_read_since.is_some();
            NotLive {
                count: n.count,
                on_github: n.on_github,
                commits: Some(commits).filter(|all| named && !all.is_empty()),
                to_publish: (named && production && to_go).then(|| to_publish(project)),
                not_read_since,
            }
        }),
    }
}

// --- in a message (§6.5.1) -----------------------------------------------------------------------

/// Environments in a message's request, and subjects of commits in each list.
const ENVIRONMENTS_MAX: usize = 10;
const SUBJECTS_MAX: usize = 10;
/// The same, beside an answer that can't tell which change is meant.
const AROUND_MAX: usize = 3;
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
                json!({
                    "project": project.name,
                    "environment": e.name,
                    "production": e.production,
                    "url": e.url,
                    "health": e.health,
                    "live": e.current.as_ref().map(|d| {
                        // What it runs from before is not what it put live (D-320).
                        let new = d.brought.as_deref();
                        let all = new.into_iter().chain([&d.commits[..]]).flat_map(subjects);
                        json!({
                            "deployment": d.number, "at": d.finished_at,
                            "newest_change": all.into_iter().next(),
                            "new_in_it": new.map(subjects), "new_in_it_count": new.map(<[_]>::len),
                        })
                    }),
                    "moving": e.latest.as_ref().filter(|d| is_moving(d))
                        .map(|d| json!({ "deployment": d.number, "stage": d.stage })),
                    "last_failed": e.latest.as_ref().filter(|d| d.status == "failed").map(|d| json!({ "deployment": d.number })),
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

/// The deployment that went live, or that failed, since an agent read `before`, in words: "#6 went live". Both are the
/// `cloud` of a message's context. The live one is said before the one that failed, and production before the rest.
/// Of an environment that was not read then, nobody can tell what is new.
pub(crate) fn news(before: &Value, now: &Value) -> Option<String> {
    let before = before.as_array()?;
    now.as_array()?.iter().find_map(|e| {
        let same = |b: &&Value| {
            ["of", "project", "environment"]
                .iter()
                .all(|k| b[*k] == e[*k])
        };
        let read: Vec<&Value> = before.iter().filter(same).collect();
        let is_new = |state: &str| {
            let number = e[state]["deployment"].as_u64()?;
            let known = |b: &&Value| b[state]["deployment"] == number;
            (!read.is_empty() && !read.iter().any(known)).then_some(number)
        };
        let live = is_new("live").map(|number| (number, "went live"));
        let (number, how) = live.or(is_new("last_failed").map(|number| (number, "failed")))?;
        let project = match e["of"].is_string() {
            true => format!("{} ", e["project"].as_str().unwrap_or_default()),
            false => String::new(),
        };
        let place = match e["production"] == json!(true) {
            true => String::new(),
            false => format!(" on {}", e["environment"].as_str().unwrap_or_default()),
        };
        Some(format!("{project}#{number} {how}{place}"))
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

/// Whether an environment runs some work's commits, each with when it was made; `None` when it is
/// not known. The newest commit decides. An older one that seems not to be up may have gone up in
/// a squash of before, whose pull request nobody knows any more: then it is not known.
fn runs(environment: &Environment, commits: &[(String, i64)]) -> Option<bool> {
    let newest = commits.iter().map(|(_, at)| *at).max()?;
    let live = environment.current.as_ref()?;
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
    (up || all(&missing, newest)).then_some(up)
}

/// The production environments of a status that have something live, each with its project.
fn productions(projects: &[Project]) -> impl Iterator<Item = (&Project, &Environment)> {
    projects.iter().flat_map(|p| {
        let live = |e: &&Environment| e.production && e.current.is_some();
        p.environments.iter().filter(live).map(move |e| (p, e))
    })
}

/// Where some work's commits are live: the deployment that has them, `false` when they are not up,
/// and `None` when it is not known, which is never said as a yes or a no.
pub(crate) fn has(status: &Status, commits: &[(String, i64)]) -> Option<Value> {
    let mut verdicts: Vec<Value> = vec![];
    for (project, environment) in productions(&projects(status)) {
        let number = environment.current.as_ref()?.number;
        verdicts.push(match runs(environment, commits)? {
            true => json!({ "project": project.name, "deployment": number }),
            false => json!(false),
        });
    }
    // Up in one project of iii cloud and not in another is neither.
    let first = verdicts.first()?.clone();
    verdicts
        .iter()
        .all(|v| v.is_object() == first.is_object())
        .then_some(first)
}

// --- "is it live?" (§6.5.1) ------------------------------------------------------------------------

/// The commits a message may be asking about, `(sha, title)`: what production runs and what waits
/// to go up. It does not say which is which: whoever points at one only says which change it is.
pub(crate) fn commits(status: &Status) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = vec![];
    let projects = projects(status);
    for (_, environment) in productions(&projects) {
        let live = environment.current.iter().flat_map(|d| &d.commits);
        let waiting = environment.not_live.iter().flat_map(|n| &n.commits);
        for commit in live.chain(waiting) {
            let Some(title) = subjects(std::slice::from_ref(commit)).pop() else {
                continue;
            };
            // A branch that stayed behind still has the commit that went up in a squash.
            let known = |(sha, up): &(String, String)| {
                *sha == commit.sha
                    || up
                        .strip_prefix(&title)
                        .is_some_and(|more| more.starts_with(" (#"))
            };
            if !all.iter().any(known) {
                all.push((commit.sha.clone(), title));
            }
        }
    }
    all
}

/// The deployment on its way that has a commit: its own, or one of those the folder has to send
/// when all of them go.
fn carried<'a>(environment: &'a Environment, sha: &str) -> Option<&'a Newest> {
    let moving = environment.latest.as_ref().filter(|d| is_moving(d))?;
    let waiting = environment.not_live.as_ref().map(|n| &n.commits[..]);
    let waiting = waiting.unwrap_or_default();
    let all = waiting.first().map(|c| c.sha.as_str()) == moving.sha.as_deref();
    (moving.sha.as_deref() == Some(sha) || all && waiting.iter().any(|c| c.sha == sha))
        .then_some(moving)
}

fn is_moving(newest: &Newest) -> bool {
    ["queued", "in_progress", "needs_action"].contains(&newest.status.as_str())
}

/// The answer to a message that asks whether a change is live, from the commit it is about (`asked`:
/// `{about, commit: {sha, title} | null}`) against what production runs now, in each of the
/// projects the message is about. Without a commit, or when git can't tell, it is `unknown`: nobody
/// gets a yes or a no about something nobody checked.
pub(crate) fn answer(statuses: &[Status], asked: &Value) -> Value {
    let sha = asked["commit"]["sha"].as_str();
    let mut verdicts: Vec<Value> = vec![];
    for status in statuses {
        let projects = projects(status);
        for (project, environment) in productions(&projects) {
            let Some(sha) = sha else { break };
            let up = runs(environment, &[(sha.to_owned(), 0)]);
            let mut verdict = json!({
                "answer": "not_live", "project": project.name, "environment": environment.name,
                "deployment": null, "at": null, "url": null, "health": null, "stage": null,
                "read_at": status.read_at,
            });
            if let (Some(true), Some(live)) = (up, &environment.current) {
                verdict["answer"] = json!("live");
                verdict["deployment"] = json!(live.number);
                verdict["at"] = json!(live.finished_at);
                verdict["url"] = json!(environment.url);
                verdict["health"] = json!(environment.health);
            } else if let Some(moving) = carried(environment, sha) {
                verdict["answer"] = json!("moving");
                verdict["deployment"] = json!(moving.number);
                verdict["stage"] = json!(moving.stage);
            } else if up.is_none() {
                // Another repository's, or nobody knows.
                continue;
            }
            verdicts.push(verdict);
        }
    }
    let mut said = verdicts
        .first()
        .filter(|first| verdicts.iter().all(|v| v["answer"] == first["answer"]))
        .cloned()
        .unwrap_or_else(|| {
            json!({
                "answer": "unknown", "project": null, "environment": null,
                "deployment": null, "at": null, "url": null, "health": null, "stage": null,
                "read_at": statuses.iter().find_map(|s| s.read_at.as_ref()),
            })
        });
    said["about"] = asked["about"].clone();
    said["commit"] = asked["commit"].clone();
    said
}

/// What production runs and what is still not up, for an [`answer`] that can't tell which change is meant (D-347): never
/// that one of these is it. None with more than one production, or when what is live is not known as of `now`.
pub(crate) fn around(status: &Status, now: i64) -> Option<Value> {
    let read_at = chrono::DateTime::parse_from_rfc3339(status.read_at.as_deref()?).ok()?;
    if now - read_at.timestamp_millis() >= FRESH_MS {
        return None;
    }
    let projects = projects(status);
    let mut all = projects.iter().flat_map(|p| {
        let production = p.environments.iter().filter(|e| e.production);
        production.map(move |e| (p, e))
    });
    let (Some((project, environment)), None) = (all.next(), all.next()) else {
        return None;
    };
    let mut said = json!({
        "project": project.name, "environment": environment.name,
        "deployment": environment.current.as_ref()?.number,
    });
    if let Some(away) = &environment.not_live {
        let mut titles = subjects(&away.commits);
        titles.truncate(AROUND_MAX);
        said["not_live"] = json!(titles);
        said["count"] = json!(away.count);
    }
    Some(said)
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
        let all = status(json!({
            "account": "connected", "read_at": "2026-12-22T10:00:00Z",
            "folders": [
                { "folder": "/a", "projects": [shop(Value::Null)] },
                { "folder": "/b", "why": null, "projects": [
                    shop(json!({ "served": "abc", "count": 7, "on_github": 1,
                        "commits": (1..=7).map(|n| json!({ "sha": n.to_string(), "message": format!("Commit {n}\nwhy") })).collect::<Vec<_>>() })),
                    { "id": "docs", "name": "Docs", "how": "repository", "environments": [] },
                ] },
                { "folder": "/c", "why": "no_git" },
            ],
        }));
        let said = |reader: Reader| serde_json::to_value(line(&all, reader).unwrap()).unwrap();
        assert_eq!(
            said(Reader::Any),
            json!({ "account": "connected", "read_at": "2026-12-22T10:00:00Z", "projects": [
                { "id": "shop", "name": "Shop", "team_slug": "acme", "slug": "shop", "how": "chosen",
                  "environment": {
                    "id": "e1", "name": "production", "branch": "main", "url": "https://shop.example",
                    "status": "active", "health": "healthy",
                    "needs": [{ "kind": "deployment_failed", "count": 1 }],
                    "live": { "number": 41, "at": "2026-12-22T09:00:00Z" },
                    "latest": { "number": 42, "status": "failed", "stage": "build" },
                    "not_live": { "count": 7, "on_github": 1 },
                  }, "elsewhere": null },
                { "id": "docs", "name": "Docs", "team_slug": "", "slug": "", "how": "repository",
                  "environment": null, "elsewhere": null },
            ] })
        );
        // To the person, what they are called and how their agent publishes them, and nothing of where they are.
        let person = |not_read_since: Option<String>| {
            let said = said(Reader::Person { not_read_since });
            said["projects"][0]["environment"]["not_live"].clone()
        };
        let mut theirs = json!({ "count": 7, "on_github": 1,
            "commits": ["Commit 1", "Commit 2", "Commit 3", "Commit 4", "Commit 5"],
            "to_publish": to_publish("Shop") });
        let how = theirs["to_publish"].as_str().unwrap();
        for part in [
            r#"call iii-cloud::publish {"project":"Shop"}"#,
            "Never use git push for that, nor advise it",
        ] {
            assert!(how.contains(part), "{how}");
        }
        assert_eq!(person(None), theirs);
        let then = "2026-12-22T09:58:00Z";
        theirs["not_read_since"] = json!(then);
        assert_eq!(person(Some(then.into())), theirs);
    }

    #[test]
    fn what_publishes_the_commits_is_said_while_there_may_be_some_to_take_to_production() {
        let says = |production: bool, on_github: u32, not_read_since: Option<&str>| {
            let all = status(
                json!({ "account": "connected", "folders": [{ "folder": "/a", "projects": [
                { "id": "shop", "name": "Shop", "how": "chosen", "environments": [
                    { "id": "e1", "name": "main", "production": production, "current": { "id": "d", "number": 41 },
                      "not_live": { "served": "abc", "count": 2, "on_github": on_github, "commits": [] } },
                ] },
            ] }] }),
            );
            let not_read_since = not_read_since.map(str::to_owned);
            let said = line(&all, Reader::Person { not_read_since }).unwrap();
            let shop = serde_json::to_value(&said.projects[0]).unwrap();
            let of = if production {
                "environment"
            } else {
                "elsewhere"
            };
            let not_live = &shop[of]["not_live"];
            assert_eq!(not_live["count"], 2, "{shop}");
            not_live["to_publish"].is_string()
        };
        assert!(says(true, 1, None));
        assert!(!says(true, 2, None), "GitHub has them all");
        assert!(
            says(true, 2, Some("2026-12-22T09:58:00Z")),
            "there may be more by now"
        );
        assert!(!says(false, 0, None), "it publishes to production alone");
    }

    #[test]
    fn what_is_new_since_a_context_was_read_is_a_deployment_that_ended() {
        let of = |name: &str, live: Value, failed: Value| {
            json!({ "project": "shop", "environment": name, "production": name == "production",
                "live": { "deployment": live }, "last_failed": { "deployment": failed } })
        };
        let read = json!([
            of("production", json!(5), json!(6)),
            of("staging", json!(2), Value::Null)
        ]);
        let now = |production: Value, staging: Value| news(&read, &json!([production, staging]));
        let same = || of("staging", json!(2), Value::Null);
        let production = |live: u32, failed: Value| of("production", json!(live), failed);
        assert_eq!(now(production(5, json!(6)), same()), None);
        // What began, or is over with nothing new, is no news.
        assert_eq!(now(production(5, Value::Null), same()), None);
        let live = now(
            production(7, json!(8)),
            of("staging", json!(3), Value::Null),
        );
        assert_eq!(live.as_deref(), Some("#7 went live"));
        let failed = now(production(5, json!(8)), same());
        assert_eq!(failed.as_deref(), Some("#8 failed"));
        let there = now(
            production(5, json!(6)),
            of("staging", json!(3), Value::Null),
        );
        assert_eq!(there.as_deref(), Some("#3 went live on staging"));
        // One that was not read then, and a context with nothing of iii cloud.
        let other = json!([of("preview", json!(1), Value::Null)]);
        assert_eq!(news(&read, &other), None);
        assert_eq!(news(&Value::Null, &read), None);
        // Of several projects, it is said of which.
        let mut read = json!([production(5, Value::Null)]);
        read[0]["of"] = json!("Shop");
        let mut now = json!([production(7, Value::Null)]);
        assert_eq!(news(&read, &now), None, "another project's");
        now[0]["of"] = json!("Shop");
        assert_eq!(news(&read, &now).as_deref(), Some("shop #7 went live"));
    }

    /// D-138: a project live in its test environment only read "Nothing live".
    #[test]
    fn while_production_has_no_deployment_the_environment_that_has_one_is_said() {
        let said = |environments: Value| {
            let project = json!({ "id": "docs", "name": "Docs", "how": "chosen", "environments": environments });
            let said = line(
                &status(json!({
                    "account": "connected", "folders": [{ "folder": "/a", "projects": [project] }],
                })),
                Reader::Any,
            );
            let project = said.unwrap().projects.remove(0);
            let name = |e: Option<Production>| e.map(|e| e.name);
            (name(project.environment), name(project.elsewhere))
        };
        let up = |name: &str, production: bool, at: &str| {
            json!({ "id": name, "name": name, "production": production,
                    "current": { "id": "d1", "number": 1, "finished_at": at } })
        };
        let empty = |name: &str, production: bool| json!({ "id": name, "name": name, "production": production });
        let trying = json!({ "id": "try", "name": "try", "production": false,
            "latest": { "id": "d9", "number": 9, "status": "in_progress" } });
        let (old, new) = ("2026-12-22T09:00:00Z", "2026-12-23T09:00:00Z");
        let some = |name: &str| Some(name.to_owned());

        assert_eq!(said(json!([up("test", false, old)])), (None, some("test")));
        assert_eq!(
            said(json!([
                up("dev", false, new),
                trying,
                up("test", false, old),
                empty("production", true)
            ])),
            (some("production"), some("dev")),
            "what is live before what is on its way, and the newest of them"
        );
        assert_eq!(
            said(json!([empty("dev", false), trying])),
            (None, some("try"))
        );
        assert_eq!(
            said(json!([up("test", false, new), up("production", true, old)])),
            (some("production"), None)
        );
        assert_eq!(said(json!([empty("test", false)])), (None, None));
    }

    #[test]
    fn without_a_link_it_says_why_and_never_makes_one_up() {
        let why = |account: &str, folders: Value| {
            line(
                &status(json!({ "account": account, "folders": folders })),
                Reader::Any,
            )
            .unwrap_err()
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

        // The folder that isn't there yet is said, so nobody is asked for it again (D-137).
        let folder = |folders: Value| unlinked(&status(json!({ "folders": folders })));
        let docs = json!({ "folder": "/p/docs/src", "root": "/p/docs", "why": "not_in_iii_cloud" });
        assert_eq!(folder(json!([silent, docs])), Some("/p/docs".into()));
        assert_eq!(
            folder(json!([{ "folder": "/b", "why": "no_github" }, docs])),
            None
        );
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
                          { "sha": "older", "message": "Add cart" } ],
                        "brought": [{ "sha": "squash", "message": "Fix login (#7)\n\nTOKEN=secret" }] },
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
                          "newest_change": "Fix login (#7)",
                          "new_in_it": ["Fix login (#7)"], "new_in_it_count": 1 },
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

    /// D-320: what went live with the last deployment was answered with the last ten commits that it runs.
    #[test]
    fn what_a_deployment_put_live_is_not_what_it_runs() {
        let live = |brought: Value| {
            let mut shop = json!({ "id": "d41", "number": 41, "commits": [
                { "sha": "merge", "message": "Merge pull request #7" }, { "sha": "older", "message": "Add cart" } ] });
            shop["brought"] = brought;
            let folders = json!([{ "folder": "/a", "projects": [{ "id": "shop", "name": "Shop",
                "environments": [{ "id": "e1", "name": "production", "production": true, "current": shop }] }] }]);
            let status = status(json!({ "account": "connected", "folders": folders }));
            let live = json!(for_message(&status, None).unwrap())[0]["live"].clone();
            ["newest_change", "new_in_it", "new_in_it_count"].map(|key| live[key].clone())
        };
        let two = json!([{ "sha": "b", "message": "Remove gifts" }, { "sha": "a", "message": "Add gifts" }]);
        assert_eq!(
            live(two),
            [
                json!("Remove gifts"),
                json!(["Remove gifts", "Add gifts"]),
                json!(2)
            ]
        );
        // Not known is never filled in with what it runs, and none is not the same.
        let newest = json!("Merge pull request #7");
        assert_eq!(
            live(Value::Null),
            [newest.clone(), Value::Null, Value::Null]
        );
        assert_eq!(live(json!([])), [newest, json!([]), json!(0)]);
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
    fn the_answer_is_about_one_commit_and_never_a_guess() {
        let answer = |status: &Status, sha: Option<&str>| {
            let commit = sha.map(|sha| json!({ "sha": sha, "title": "T" }));
            let said = super::answer(
                std::slice::from_ref(status),
                &json!({ "about": "a", "commit": commit }),
            );
            assert_eq!(said["about"], "a");
            assert_eq!(said["commit"], json!(commit));
            (
                said["answer"].as_str().unwrap().to_owned(),
                said["deployment"].as_u64(),
            )
        };
        let unknown = ("unknown".to_owned(), None);
        let no = ("not_live".to_owned(), None);
        let live = ("live".to_owned(), Some(41));
        let mut shop = shop();
        assert_eq!(answer(&shop, None), unknown, "everything else is live");
        assert_eq!(answer(&shop, Some("elsewhere")), unknown);
        assert_eq!(answer(&shop, Some("older")), live);
        assert_eq!(answer(&shop, Some("new")), no, "the newest one failed");
        assert_eq!(super::answer(&[], &json!({}))["answer"], "unknown");

        // On its way: the commit of the deployment, and the ones before it when all go.
        let moving = |shop: &mut Status, sha: &str| {
            let latest = shop.folders[0].projects[0].environments[1].latest.as_mut();
            let latest = latest.unwrap();
            (latest.status, latest.sha) = ("in_progress".into(), Some(sha.into()));
        };
        let production = &mut shop.folders[0].projects[0].environments[1];
        let waiting = production.not_live.as_mut().unwrap();
        waiting.commits.push(Commit {
            sha: "before".into(),
            message: "Start coupons".into(),
        });
        let way = ("moving".to_owned(), Some(42));
        moving(&mut shop, "new");
        assert_eq!(answer(&shop, Some("new")), way);
        assert_eq!(answer(&shop, Some("before")), way);
        assert_eq!(answer(&shop, Some("older")), live, "already up");
        moving(&mut shop, "before");
        assert_eq!(answer(&shop, Some("before")), way);
        assert_eq!(answer(&shop, Some("new")), no, "it stays here");

        // Another project of iii cloud, of another repository, says nothing of it; one that
        // has it and does not run it makes it neither.
        let mut other = shop.folders[0].projects[0].clone();
        other.id = "docs".into();
        let docs = &mut other.environments[1];
        (docs.latest, docs.not_live) = (None, None);
        let current = docs.current.as_mut().unwrap();
        (current.sha, current.pull_head, current.commits) = (None, None, vec![]);
        shop.folders[0].projects.push(other);
        assert_eq!(answer(&shop, Some("older")), live);
        shop.folders[0].projects[1].environments[1].not_live =
            Some(crate::federation::cloud::NotLive {
                commits: vec![Commit {
                    sha: "older".into(),
                    ..Commit::default()
                }],
                ..crate::federation::cloud::NotLive::default()
            });
        assert_eq!(answer(&shop, Some("older")), unknown);

        // A message about two projects of the machine: the one that has the commit answers.
        let mut site = self::shop();
        site.read_at = Some("2026-12-22T11:00:00Z".into());
        let site_live = &mut site.folders[0].projects[0].environments[1];
        site_live.not_live = None;
        let current = site_live.current.as_mut().unwrap();
        (current.number, current.sha) = (7, Some("banner".into()));
        (current.pull_head, current.commits) = (None, vec![]);
        let asked = json!({ "about": "a", "commit": { "sha": "banner", "title": "T" } });
        let said = super::answer(&[self::shop(), site], &asked);
        assert_eq!(
            (&said["answer"], &said["deployment"], &said["read_at"]),
            (&json!("live"), &json!(7), &json!("2026-12-22T11:00:00Z"))
        );
    }

    /// D-347: the brief said that a change was not live, and beside it "Can't tell which change".
    #[test]
    fn what_is_around_an_answer_nobody_can_tell_is_of_one_production_read_now() {
        let at = |text: &str| {
            let at = chrono::DateTime::parse_from_rfc3339(text).unwrap();
            at.timestamp_millis()
        };
        let now = at("2026-12-22T10:09:59Z");
        let mut shop = shop();
        let one = json!({ "project": "Shop", "environment": "production", "deployment": 41,
            "not_live": ["Add coupons"], "count": 1 });
        assert_eq!(around(&shop, now), Some(one.clone()));
        assert_eq!(around(&shop, at("2026-12-22T10:10:00Z")), None, "it is old");

        fn away(shop: &mut Status) -> &mut Option<crate::federation::cloud::NotLive> {
            &mut shop.folders[0].projects[0].environments[1].not_live
        }
        let known = away(&mut shop).clone();
        let many = away(&mut shop).as_mut().unwrap();
        many.count = 5;
        let title = |n| Commit {
            sha: format!("{n}"),
            message: format!("Change {n}\n\nTOKEN=secret"),
        };
        many.commits = (1..=5).map(title).collect();
        let said = around(&shop, now).unwrap();
        assert_eq!(
            said["not_live"],
            json!(["Change 1", "Change 2", "Change 3"])
        );
        assert_eq!(said["count"], 5);
        let none = away(&mut shop).as_mut().unwrap();
        (none.count, none.commits) = (0, vec![]);
        let said = around(&shop, now).unwrap();
        assert_eq!((&said["not_live"], &said["count"]), (&json!([]), &json!(0)));
        // Not known is not none.
        *away(&mut shop) = None;
        let said = around(&shop, now).unwrap();
        assert!(
            said.get("not_live").is_none() && said.get("count").is_none(),
            "{said}"
        );

        *away(&mut shop) = known;
        let mut two = shop.clone();
        let mut other = two.folders[0].projects[0].clone();
        other.id = "docs".into();
        two.folders[0].projects.push(other);
        assert_eq!(around(&two, now), None, "of which one?");
        shop.folders[0].projects[0].environments[1].current = None;
        assert_eq!(around(&shop, now), None, "nothing is known to be live");
    }

    #[test]
    fn the_commits_to_point_at_are_each_there_once_and_do_not_say_which_is_live() {
        let mut shop = shop();
        let waiting = shop.folders[0].projects[0].environments[1]
            .not_live
            .as_mut()
            .unwrap();
        // The branch of the pull request that went up squashed is still in the folder.
        for (sha, message) in [
            ("head", "Fix login"),
            ("fix", "Fix login on phones"),
            ("silent", ""),
        ] {
            waiting.commits.push(Commit {
                sha: sha.into(),
                message: message.into(),
            });
        }
        let said: Vec<(String, String)> = commits(&shop);
        let said: Vec<_> = said.iter().map(|(s, t)| (s.as_str(), t.as_str())).collect();
        assert_eq!(
            said,
            [
                ("squash", "Fix login (#7)"),
                ("older", "Add cart"),
                ("new", "Add coupons"),
                ("fix", "Fix login on phones"),
            ]
        );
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
