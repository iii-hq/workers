//! Where a hand-off is: an environment of any project the person can open, and the folder that has its code
//! here. The page's selection is only the default, and nothing in this file changes it.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::types::*;

/// The project a hand-off's environment is of, as it was when the hand-off was made. Kept with the hand-off:
/// what it opens, merges and deploys is this project's, whatever the person selects later.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Home {
    pub cloud_project_id: Option<String>,
    pub project: Option<String>,
    /// The console's `$project` URL segment.
    pub project_slug: Option<String>,
    /// `owner/name`; none for a project whose code comes from its CI.
    pub repository: Option<String>,
    /// The person's own folder of that code on this machine; none when it is not here.
    pub checkout: Option<String>,
}

/// An environment, its team and its project.
#[derive(Debug, Clone)]
pub struct Place {
    pub team_id: String,
    pub env: EnvironmentInfo,
    pub home: Home,
    /// It is the environment the page has selected.
    pub selected: bool,
}

/// An id as iii cloud makes them. It goes into a request's path, so nothing else passes.
pub fn plain_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The environment asked for, else the selected one.
pub async fn of(ctx: &Ctx, environment_id: Option<&str>) -> Res<Place> {
    match (crate::check::selected(ctx), environment_id) {
        (Ok(sel), id) if id.is_none_or(|id| id == sel.env.id) => Ok(selected(ctx, sel)),
        (Err(e), None) => Err(e),
        (_, id) => find(ctx, id.unwrap_or_default()).await,
    }
}

fn selected(ctx: &Ctx, sel: crate::check::Selected) -> Place {
    let home = ctx.store.read(|s| {
        s.project
            .as_ref()
            .map(|p| Home {
                cloud_project_id: p.cloud_project.as_ref().map(|c| c.id.clone()),
                project: p.cloud_project.as_ref().map(|c| c.name.clone()),
                project_slug: p.cloud_project.as_ref().map(|c| c.slug.clone()),
                repository: Some(p.repository.clone()).filter(|r| !r.is_empty()),
                checkout: Some(p.path.clone()).filter(|p| !p.is_empty()),
            })
            .unwrap_or_default()
    });
    Place {
        team_id: sel.team_id,
        env: sel.env,
        home,
        selected: true,
    }
}

/// The teams that may own an environment, the likeliest first.
fn teams(s: &crate::store::State, env: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut add = |t: Option<&str>| {
        if let Some(t) = t.filter(|t| plain_id(t))
            && !out.iter().any(|x| x == t)
        {
            out.push(t.to_string());
        }
    };
    for h in s.handoffs.iter().filter(|h| h.environment_id == env) {
        add(Some(&h.team_id));
    }
    for r in &s.recent_projects {
        if r.environment_id.as_deref() == Some(env) {
            add(r.team_id.as_deref());
        }
    }
    add(s
        .project
        .as_ref()
        .and_then(|p| p.team.as_ref())
        .map(|t| t.id.as_str()));
    if let Some(c) = &s.connection {
        add(c.api_key.as_ref().map(|k| k.team_id.as_str()));
        for t in &c.teams {
            add(Some(&t.id));
        }
    }
    for r in &s.recent_projects {
        add(r.team_id.as_deref());
    }
    out
}

/// iii cloud did not say how something is now: nothing is decided from an older answer.
pub fn unreadable(what: &str) -> CloudError {
    CloudError::new(
        "CLOUD_UNREADABLE",
        format!("Can't read {what} from iii cloud right now. Try again."),
    )
}

/// The person is signed out: said as it is, not as an environment that can't be read.
fn signed_out(e: &CloudError) -> bool {
    matches!(
        e.code.as_str(),
        "NOT_CONNECTED" | "KEY_REJECTED" | "NEEDS_BROWSER_SIGN_IN"
    )
}

/// An environment as `project::env_info`, or with no branch when iii cloud says it has none yet.
fn env_of(body: &Value, id: &str) -> Option<EnvironmentInfo> {
    let mut body = body.clone();
    if body.get("branch").is_none_or(Value::is_null) {
        body["branch"] = Value::from("");
    }
    crate::project::env_info(&body).filter(|e| e.id == id)
}

async fn find(ctx: &Ctx, id: &str) -> Res<Place> {
    if !plain_id(id) {
        return Err(CloudError::invalid(
            "environment_id is not an environment's id",
        ));
    }
    ctx.credential().await?;
    let mut unread = false;
    for team in ctx.store.read(|s| teams(s, id)) {
        let body = match ctx
            .call(&Req::get(format!("/teams/{team}/environments/{id}")))
            .await
        {
            Ok(body) => body,
            // Not this team's, or not the person's to open.
            Err(e) if matches!(e.status, Some(403 | 404)) => continue,
            Err(e) if signed_out(&e) => return Err(e),
            Err(_) => {
                unread = true;
                continue;
            }
        };
        let Some(env) = env_of(&body, id) else {
            unread = true;
            continue;
        };
        if crate::project::is_removed(&body) {
            return Err(CloudError::invalid(format!(
                "{} is being deleted in iii cloud.",
                env.name
            )));
        }
        let project_id = body
            .get("project_id")
            .and_then(Value::as_str)
            .filter(|p| plain_id(p))
            .map(str::to_owned);
        let home = home(ctx, &team, project_id).await?;
        return Ok(Place {
            team_id: team,
            env,
            home,
            selected: false,
        });
    }
    Err(if unread {
        unreadable("that environment")
    } else {
        CloudError::invalid("iii cloud has no environment with that id that you can open.")
    })
}

/// The project as iii cloud has it now, with its folder here.
async fn home(ctx: &Ctx, team: &str, project_id: Option<String>) -> Res<Home> {
    let Some(id) = project_id else {
        return Err(unreadable("that environment's project"));
    };
    let body = ctx
        .call(&Req::get(format!("/teams/{team}/projects/{id}")))
        .await
        .map_err(|e| match signed_out(&e) {
            true => e,
            false => unreadable("that environment's project"),
        })?;
    let text = |p: &str| {
        body.pointer(p)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let repository = text("/repository/full_name").filter(|r| repository_name(r));
    let checkout = match &repository {
        Some(repository) => folder(ctx, &id, repository).await,
        None => None,
    };
    Ok(Home {
        cloud_project_id: Some(id),
        project: text("/name"),
        project_slug: text("/endpoint_slug"),
        repository,
        checkout,
    })
}

/// `owner/name` as GitHub writes them. It is handed to `gh` and named to the person, so nothing else passes.
fn repository_name(r: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with('-')
            && p.len() <= 100
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    r.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// The folder on this machine that has the repository: the project's own first, then one of another project of the
/// same repository. Its `origin` says so now: a folder that became something else is not it.
async fn folder(ctx: &Ctx, project_id: &str, repository: &str) -> Option<String> {
    let mut known: Vec<(bool, String)> = ctx.store.read(|s| {
        let here = s.project.iter().map(|p| {
            let same = p.cloud_project.as_ref().is_some_and(|c| c.id == project_id);
            (same, p.path.clone(), p.repository.clone())
        });
        let recent = s.recent_projects.iter().map(|r| {
            (
                r.cloud_project_id == project_id,
                r.path.clone(),
                r.repository.clone(),
            )
        });
        here.chain(recent)
            .filter(|(same, _, r)| *same || r.eq_ignore_ascii_case(repository))
            .map(|(same, path, _)| (same, path))
            .collect()
    });
    known.sort_by_key(|(same, _)| !same);
    for (_, path) in known {
        if has_repository(Path::new(&path), repository).await {
            return Some(path);
        }
    }
    None
}

/// The folder's `origin` is this GitHub repository.
pub async fn has_repository(dir: &Path, repository: &str) -> bool {
    if !dir.is_dir() {
        return false;
    }
    crate::tool::git(dir, &["config", "--get", "remote.origin.url"])
        .await
        .ok()
        .and_then(|url| crate::project::parse_remote(&url))
        .is_some_and(|r| r.eq_ignore_ascii_case(repository))
}

/// The code a fix needs is not on this machine. It names the repository, so that a screen can offer to clone it.
pub fn no_folder(home: &Home) -> CloudError {
    match &home.repository {
        Some(r) => CloudError::new(
            "NO_FOLDER",
            format!("The code of {r} is not on this machine."),
        )
        .with_fix(Some(format!(
            "Clone {r} here, or add the folder that has it, then start again. A question needs no folder."
        ))),
        None => CloudError::new(
            "NO_FOLDER",
            "This project has no repository in iii cloud, so there is no code here to fix.",
        )
        .with_fix(Some(
            "Link its repository in the project's settings, then add its folder. A question needs no folder.".into(),
        )),
    }
}

/// The person's own folder of the project a workspace is a copy of: its hand-off's, else the selected project's. The
/// run takes values from that folder's `.env`, so another project's is never it.
pub fn folder_of(ctx: &Ctx, workspace: &Path) -> Option<PathBuf> {
    ctx.store.read(|s| {
        s.handoffs
            .iter()
            .filter(|h| !h.workspace_path.is_empty() && Path::new(&h.workspace_path) == workspace)
            .find_map(|h| h.live.home.as_ref()?.checkout.clone())
            .or_else(|| s.project.as_ref().map(|p| p.path.clone()))
            .map(PathBuf::from)
    })
}

/// `check::selected_for`, for a read of iii cloud: a question about a project whose code is not here reads its
/// deployments too. Its workspace is then empty, and nothing may use it.
pub async fn to_read(ctx: &Ctx, handoff_id: Option<&str>) -> Res<crate::check::Selected> {
    let own = handoff_id.and_then(|id| {
        ctx.store.read(|s| {
            let h = s.handoffs.iter().find(|h| h.is(id))?;
            if h.live.home.is_none() || !h.workspace_path.is_empty() {
                return None;
            }
            Some(crate::check::Selected {
                workspace: PathBuf::new(),
                env: h.env.clone()?,
                team_id: h.team_id.clone(),
            })
        })
    });
    match own {
        Some(sel) => Ok(sel),
        None => crate::check::selected_for(ctx, handoff_id).await,
    }
}

/// Where a hand-off's deployment is made from: its own project, as its links and its follower need it.
pub fn origin(s: &crate::store::State, h: &Handoff) -> Option<DeployOrigin> {
    let home = h.live.home.as_ref()?;
    Some(DeployOrigin {
        team_id: h.team_id.clone(),
        team_slug: s
            .project
            .iter()
            .filter_map(|p| p.team.as_ref())
            .find(|t| t.id == h.team_id)
            .map(|t| t.slug.clone())
            .or_else(|| {
                let teams = &s.connection.as_ref()?.teams;
                Some(teams.iter().find(|t| t.id == h.team_id)?.slug.clone())
            }),
        cloud_project_id: home.cloud_project_id.clone(),
        project_slug: home.project_slug.clone(),
        project_name: home.project.clone(),
        repository: home.repository.clone().unwrap_or_default(),
        environment_name: h.env.as_ref().map(|e| e.name.clone()).unwrap_or_default(),
        path: home.checkout.clone().unwrap_or_default(),
    })
}

/// The GitHub repository a hand-off's deploys are of: its own project's, else the selected one's.
pub fn repository(ctx: &Ctx, handoff_id: Option<&str>) -> Option<String> {
    ctx.store.read(|s| {
        let own = handoff_id
            .and_then(|id| s.handoffs.iter().find(|h| h.is(id)))
            .and_then(|h| h.live.home.as_ref());
        match own {
            Some(home) => home.repository.clone(),
            None => s.project.as_ref().map(|p| p.repository.clone()),
        }
    })
}

/// Remember it for a deployment nobody placed yet.
pub fn keep_origin(ctx: &Ctx, handoff_id: Option<&str>, deployment_id: &str) {
    let Some(id) = handoff_id else { return };
    let origin = ctx.store.read(|s| {
        if s.deploy_origins.contains_key(deployment_id) {
            return None;
        }
        origin(s, s.handoffs.iter().find(|h| h.is(id))?)
    });
    if let Some(origin) = origin {
        ctx.store.update(|s| {
            s.deploy_origins.insert(deployment_id.to_string(), origin);
        });
    }
}

/// The folders whose `.env` a hand-off's texts may quote: its own copy of the code and the person's, at the root and
/// where the environment's compose file is.
pub fn env_dirs(h: &Handoff) -> Vec<PathBuf> {
    dirs_of(
        &[
            Some(h.workspace_path.as_str()),
            h.live.home.as_ref().and_then(|p| p.checkout.as_deref()),
        ],
        h.env.as_ref().and_then(|e| e.manifest.as_deref()),
    )
}

pub fn dirs_of(roots: &[Option<&str>], manifest: Option<&str>) -> Vec<PathBuf> {
    let sub = manifest
        .and_then(crate::local::confined)
        .and_then(|m| Path::new(m).parent())
        .unwrap_or(Path::new(""));
    let mut out: Vec<PathBuf> = vec![];
    for root in roots.iter().flatten().filter(|r| !r.is_empty()) {
        for dir in [PathBuf::from(root), Path::new(root).join(sub)] {
            if !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out
}

/// The values those folders' `.env` files hold, with `env_values`: what is taken out of a text about this place.
pub fn secrets(ctx: &Ctx, dirs: &[PathBuf]) -> Vec<String> {
    let mut out = crate::handoff::env_values(ctx);
    for dir in dirs {
        if let Ok(text) = std::fs::read_to_string(dir.join(".env")) {
            out.extend(crate::local::parse_env(&text).into_iter().map(|(_, v)| v));
        }
    }
    out
}
