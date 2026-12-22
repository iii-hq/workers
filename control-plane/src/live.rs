//! What iii cloud runs of a project, said to the person (§6.5): the Console's line in the
//! briefing. It is read from the memory of [`crate::federation::cloud`]; nothing here asks the
//! `iii-cloud` worker, and without that worker nothing here says anything.

use schemars::JsonSchema;
use serde::Serialize;

use crate::federation::cloud::{Environment, Project, Status};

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
            if let (Some(live), Some(other)) = (&mut environment.current, &again.current)
                && live.commits.is_empty()
            {
                live.commits.clone_from(&other.commits);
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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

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
}
