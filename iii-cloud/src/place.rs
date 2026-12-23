//! An environment by its id, whichever project is in use: the screens name the environment in
//! every call (decision D9). Its team, and its project's folder on this machine when it has one.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::check::{Selected, selected, selected_for};
use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::secret::Written;
use crate::types::{ConnStatus, EnvironmentBrief, LocalOutcome, WorkspaceMode};

/// An environment one of the person's teams has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub team: String,
    pub environment: String,
}

impl Place {
    /// The route `rest` of the environment.
    pub fn route(&self, rest: &str) -> String {
        format!(
            "/teams/{}/environments/{}{rest}",
            self.team, self.environment
        )
    }
}

/// Letters, digits, `-` and `_`: an id that is safe in a path.
pub fn plain(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// `id` as it goes into a path, or a refusal that names the field.
pub fn id<'a>(field: &str, id: &'a str) -> Res<&'a str> {
    if plain(id) {
        Ok(id)
    } else {
        Err(CloudError::invalid(format!("{field} is not an id")))
    }
}

/// Where `environment_id` is: among what this machine knows, else in the person's teams.
pub async fn find(ctx: &Ctx, environment_id: &str) -> Res<Place> {
    let environment = id("environment_id", environment_id)?;
    let (known, teams) = ctx.store.read(|s| {
        let conn = s
            .connection
            .as_ref()
            .filter(|c| c.status == ConnStatus::Connected);
        let key = conn.and_then(|c| c.api_key.as_ref());
        let here = s.project.as_ref().filter(|p| {
            p.environments.iter().any(|e| e.id == environment)
                || p.environment.as_ref().is_some_and(|e| e.id == environment)
        });
        let known = here
            .and_then(|p| p.team.as_ref().map(|t| t.id.clone()))
            .or_else(|| {
                s.recent_projects
                    .iter()
                    .find(|r| r.environment_id.as_deref() == Some(environment))
                    .and_then(|r| r.team_id.clone())
            })
            .or_else(|| {
                key.filter(|k| k.environment_id == environment)
                    .map(|k| k.team_id.clone())
            })
            .or_else(|| {
                let mut worked = s.handoffs.iter().rev();
                worked
                    .find(|h| h.environment_id == environment)
                    .map(|h| h.team_id.clone())
            })
            .filter(|team| plain(team));
        let mut teams: Vec<String> = Vec::new();
        let mine = conn.into_iter().flat_map(|c| c.teams.iter().map(|t| &t.id));
        let recent = s.recent_projects.iter().filter_map(|r| r.team_id.as_ref());
        for team in mine.chain(key.map(|k| &k.team_id)).chain(recent) {
            if plain(team) && !teams.contains(team) {
                teams.push(team.clone());
            }
        }
        (known, teams)
    });
    let at = |team: String| Place {
        team,
        environment: environment.to_string(),
    };
    if let Some(team) = known {
        return Ok(at(team));
    }
    for team in teams {
        let place = at(team);
        match ctx.call(&Req::get(place.route(""))).await {
            Ok(_) => return Ok(place),
            // Another team's, or none of the person's: ask the next.
            Err(e) if matches!(e.status, Some(403 | 404)) => {}
            Err(e) => return Err(owner(e)),
        }
    }
    // Signed out, no team was asked: say that, not that the environment isn't there.
    ctx.credential().await?;
    Err(no_environment())
}

fn unreadable() -> CloudError {
    CloudError::new(
        "CLOUD_UNREADABLE",
        "iii cloud's answer about that environment can't be read.",
    )
}

fn no_environment() -> CloudError {
    CloudError::new("NO_ENVIRONMENT", "None of your teams has that environment.")
}

/// The environment as iii cloud has it now. One that is gone, or of a team the person left, is
/// `NO_ENVIRONMENT`: what this machine remembers of it is old.
pub async fn environment(ctx: &Ctx, place: &Place) -> Res<Value> {
    match ctx.call(&Req::get(place.route(""))).await.map_err(owner) {
        Ok(found) if crate::project::is_removed(&found) => Err(no_environment()),
        // Another one's answer is none.
        Ok(found)
            if found
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id != place.environment) =>
        {
            Err(unreadable())
        }
        Err(e) if matches!(e.status, Some(403 | 404)) => Err(no_environment()),
        answer => answer,
    }
}

// ── The environment a call acts on ──────────────────────────────────────────────────────────────

/// What a call acts on: the environment it names, else the one in use, which stays in use.
pub struct Chosen {
    /// Its `workspace` is empty when nothing here runs this environment: no `.env` is written then.
    pub sel: Selected,
    /// The project's folder here, when it has one.
    pub folder: Option<PathBuf>,
    /// The project's environments; null when iii cloud has to be asked ([`Chosen::environments`]).
    known: Option<Vec<EnvironmentBrief>>,
    project: Option<String>,
    /// It is the one in use.
    pub in_use: bool,
}

impl Chosen {
    /// Its project's id in iii cloud.
    pub fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// Where its compose file is read: where it runs, else the person's folder.
    pub fn compose_dir(&self) -> Option<&Path> {
        let run = Some(self.sel.workspace.as_path()).filter(|w| !w.as_os_str().is_empty());
        run.or(self.folder.as_deref())
    }

    /// What a write did, as it is told: that the project has no folder here, when it hasn't.
    pub fn told(&self, mut written: Written) -> Written {
        if self.folder.is_none() {
            written.local = LocalOutcome::NoFolder;
            written.skipped = None;
        }
        written
    }

    /// The one in use (or a hand-off's), of the project in use.
    pub fn in_use(ctx: &Ctx, sel: Selected) -> Res<Chosen> {
        let project = ctx
            .store
            .read(|s| s.project.clone())
            .ok_or_else(CloudError::no_project)?;
        Ok(Chosen {
            sel,
            folder: Some(PathBuf::from(project.path)),
            known: Some(project.environments),
            project: project.cloud_project.map(|p| p.id),
            in_use: true,
        })
    }

    /// The environments of its project, this one included.
    pub async fn environments(&self, ctx: &Ctx) -> Res<Vec<EnvironmentBrief>> {
        if let Some(known) = &self.known {
            return Ok(known.clone());
        }
        let Some(project) = &self.project else {
            return Ok(Vec::new());
        };
        let found = crate::project::read_environments(ctx, &self.sel.team_id, project)
            .await
            .map_err(owner)?;
        let brief = |e: crate::types::EnvironmentInfo| EnvironmentBrief {
            id: e.id,
            name: e.name,
            production: e.production,
            branch: e.branch,
        };
        Ok(found.into_iter().map(brief).collect())
    }
}

/// The environment `environment_id` names, as iii cloud has it now; without one, or when it is the
/// one in use, what is in use.
pub async fn chosen(ctx: &Ctx, environment_id: Option<&str>) -> Res<Chosen> {
    let here = selected(ctx);
    let named = match (environment_id, here) {
        (None, here) => return Chosen::in_use(ctx, here?),
        (Some(id), Ok(here)) if id == here.env.id => return Chosen::in_use(ctx, here),
        (Some(id), _) => id,
    };
    let place = find(ctx, named).await?;
    let mut found = environment(ctx, &place).await?;
    // One that is deployed from uploads has no branch.
    if found.get("branch").is_none_or(Value::is_null) {
        found["branch"] = Value::from("");
    }
    let env = crate::project::env_info(&found).ok_or_else(unreadable)?;
    let project = found
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|p| plain(p))
        .map(str::to_owned);
    let folder = project.as_deref().and_then(|p| folder(ctx, p));
    let workspace = match &folder {
        Some(folder) => run_of(ctx, named, folder).await.unwrap_or_default(),
        None => PathBuf::new(),
    };
    Ok(Chosen {
        sel: Selected {
            workspace,
            env,
            team_id: place.team,
        },
        folder,
        known: None,
        project,
        in_use: false,
    })
}

/// Where this machine runs an environment that isn't in use: its hand-off's worktree, else the
/// person's own folder when they chose to work in it for this environment. A folder used for another
/// environment is not one: production's key would replace the one the person develops with.
async fn run_of(ctx: &Ctx, environment: &str, folder: &Path) -> Option<PathBuf> {
    let handoff = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().rev();
        all.find(|h| h.environment_id == environment && !h.workspace_path.is_empty())
            .map(|h| h.id.clone())
    });
    if let Some(id) = handoff
        && let Ok(sel) = selected_for(ctx, Some(&id)).await
        && sel.env.id == environment
        && sel.workspace.is_dir()
    {
        return Some(sel.workspace);
    }
    let path = folder.to_string_lossy();
    let own = ctx.store.read(|s| {
        s.recent_projects.iter().any(|r| {
            r.environment_id.as_deref() == Some(environment)
                && r.mode == WorkspaceMode::Checkout
                && r.path == path
        })
    });
    own.then(|| folder.to_path_buf())
}

/// The folder of a cloud project on this machine: the one in use, else the last one used that is
/// still there.
pub fn folder(ctx: &Ctx, cloud_project_id: &str) -> Option<PathBuf> {
    let folders: Vec<String> = ctx.store.read(|s| {
        let here = s
            .project
            .as_ref()
            .filter(|p| {
                p.cloud_project
                    .as_ref()
                    .is_some_and(|c| c.id == cloud_project_id)
            })
            .map(|p| p.path.clone());
        let recent = s
            .recent_projects
            .iter()
            .filter(|r| r.cloud_project_id == cloud_project_id && !r.missing)
            .map(|r| r.path.clone());
        here.into_iter().chain(recent).collect()
    });
    folders
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.join(".git").exists())
}

/// The folder of the project `environment_id` belongs to, from what this machine knows.
pub fn folder_of(ctx: &Ctx, environment_id: &str) -> Option<PathBuf> {
    let project = ctx.store.read(|s| {
        let here = s.project.as_ref().filter(|p| {
            p.environments.iter().any(|e| e.id == environment_id)
                || p.environment
                    .as_ref()
                    .is_some_and(|e| e.id == environment_id)
        });
        here.and_then(|p| p.cloud_project.as_ref().map(|c| c.id.clone()))
            .or_else(|| {
                s.recent_projects
                    .iter()
                    .find(|r| r.environment_id.as_deref() == Some(environment_id))
                    .map(|r| r.cloud_project_id.clone())
            })
    })?;
    folder(ctx, &project)
}

/// The values never shown in a line or a file of the environment: the ones the person gave, and
/// those of the project's `.env` files, but for the ordinary ones (`LOG_LEVEL=info`), which would
/// hide the words of half the lines.
pub fn secrets(ctx: &Ctx, folder: Option<&Path>) -> Vec<String> {
    let mut found = crate::handoff::env_pairs(ctx);
    if let Some(folder) = folder {
        let nested = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir());
        for dir in std::iter::once(folder.to_path_buf()).chain(nested.take(100)) {
            if let Ok(text) = std::fs::read_to_string(dir.join(".env")) {
                let pairs = crate::local::parse_env(&text).into_iter();
                found.extend(pairs.map(|(n, v)| (Some(n), v)));
            }
        }
    }
    let mut out: Vec<String> = found
        .into_iter()
        .filter(|(name, value)| !name.as_deref().is_some_and(|n| ordinary(n, value)))
        .map(|(_, value)| value)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A value that is no secret: neither its name nor its shape says so.
fn ordinary(name: &str, value: &str) -> bool {
    const SIGNS: [&str; 5] = ["PASS", "PWD", "AUTH", "DSN", "SALT"];
    let name = name.to_uppercase();
    !crate::console::secret_key(&name)
        && !SIGNS.iter().any(|s| name.contains(s))
        && value.len() <= 24
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_./:".contains(&c))
        && !crate::console::credential_like(&Value::String(value.to_string()))
}

/// The code of an answer about the team's account.
pub const ASK_AN_OWNER: &str = "ASK_AN_OWNER";

/// iii cloud's refusal as the person may read it: one about the team's account is for an owner of
/// the team, and says nothing more.
pub fn owner(e: CloudError) -> CloudError {
    const CODES: [&str; 5] = [
        "BILLING_FROZEN",
        "LIMIT_EXCEEDED",
        "PLAN_LIMIT_REACHED",
        "TEAM_SUSPENDED",
        "TRIAL_ENDED",
    ];
    const WORDS: [&str; 12] = [
        "billing",
        "invoice",
        "past due",
        "payment",
        "plan limit",
        "pricing",
        "subscription",
        "suspended",
        "team's plan",
        "trial",
        "upgrade",
        "your plan",
    ];
    let text = e.message.to_lowercase();
    let about = e.status == Some(402)
        || CODES.iter().any(|c| e.message.contains(c))
        || WORDS.iter().any(|w| text.contains(w));
    if about && e.status.is_some() {
        let mut asked = CloudError::new(ASK_AN_OWNER, "Ask an owner of the team.");
        asked.status = None;
        asked
    } else {
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_never_a_path() {
        for bad in ["", "..", "a/b", "a?b", "a%2fb", "é", &"a".repeat(65)] {
            assert!(!plain(bad), "{bad}");
        }
        assert!(plain("22222222-2222-4222-8222-222222222222"));
    }

    #[test]
    fn an_answer_about_the_account_is_for_an_owner_without_the_reason() {
        let cloud = |status, message: &str| {
            owner(CloudError::new("CLOUD_ERROR", message).with_status(status))
        };
        for (status, message) in [
            (402, "No."),
            (409, "Reached (PLAN_LIMIT_REACHED)"),
            (403, "This team is suspended. (TEAM_SUSPENDED)"),
        ] {
            let e = cloud(status, message);
            assert_eq!(
                (e.code.as_str(), e.message.as_str()),
                ("ASK_AN_OWNER", "Ask an owner of the team.")
            );
            assert_eq!((e.status, e.fix), (None, None));
        }
        let e = cloud(404, "Not found. (NOT_FOUND)");
        assert_eq!((e.code.as_str(), e.status), ("CLOUD_ERROR", Some(404)));
    }

    #[test]
    fn an_ordinary_value_stays_a_word() {
        assert!(ordinary("LOG_LEVEL", "info") && ordinary("PORT", "8080"));
        for (name, value) in [
            ("API_KEY", "abc"),
            ("DB_PASS", "hunter2"),
            ("DATABASE_URL", "postgres://a:b@db/x"),
            ("NOTE", "two words"),
            ("THING", "ghp_0123456789"),
        ] {
            assert!(!ordinary(name, value), "{name}");
        }
    }
}
