//! Where a hand-off is at home: the project of its environment, and the folder that has its code here. Which
//! environment an id names is `place`'s to say. The page's selection is only the default, and nothing here changes it.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::pipe::Look;
use crate::place::{chosen, plain};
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

impl Home {
    pub fn of(p: &Project) -> Self {
        let known = |t: &String| Some(t.clone()).filter(|t| !t.is_empty());
        Self {
            cloud_project_id: p.cloud_project.as_ref().map(|c| c.id.clone()),
            project: p.cloud_project.as_ref().map(|c| c.name.clone()),
            project_slug: p.cloud_project.as_ref().and_then(|c| known(&c.slug)),
            repository: known(&p.repository),
            checkout: known(&p.path),
        }
    }
}

/// An environment, its team and its project.
#[derive(Debug, Clone)]
pub struct Site {
    pub team_id: String,
    pub env: EnvironmentInfo,
    pub home: Home,
    /// It is the environment the page has selected.
    pub selected: bool,
}

impl Site {
    /// Where it is on this machine.
    pub fn here(&self, ctx: &Ctx) -> crate::place::Here {
        let known = crate::place::here_known(ctx, &self.env.id);
        let folder = self.home.checkout.as_deref().map(PathBuf::from);
        let manifest = self.env.manifest.clone();
        crate::place::Here {
            folder: folder.or(known.folder),
            manifest: manifest.or(known.manifest),
            ..known
        }
    }
}

/// The environment asked for, else the selected one, with its project.
pub async fn of(ctx: &Ctx, environment_id: Option<&str>) -> Res<Site> {
    let found = chosen(ctx, environment_id).await.map_err(|e| {
        // iii cloud did not answer: that is no word about the environment.
        let lost = matches!(e.code.as_str(), "CLOUD_ERROR" | "CLOUD_UNREACHABLE")
            && !matches!(e.status, Some(400..=499));
        if lost {
            unreadable("that environment")
        } else {
            e
        }
    })?;
    let env = found.sel.env.clone();
    let home = match selected(ctx, &env.id).filter(|_| found.in_use) {
        Some(home) => home,
        None => read(ctx, &found.sel.team_id, found.project()).await?,
    };
    Ok(Site {
        team_id: found.sel.team_id,
        env,
        home,
        selected: found.in_use,
    })
}

/// The project the page has selected, while this is its environment.
fn selected(ctx: &Ctx, environment: &str) -> Option<Home> {
    ctx.store.read(|s| {
        let p = s.project.as_ref()?;
        if p.environment.as_ref()?.id != environment {
            return None;
        }
        Some(Home {
            cloud_project_id: p.cloud_project.as_ref().map(|c| c.id.clone()),
            project: p.cloud_project.as_ref().map(|c| c.name.clone()),
            project_slug: p.cloud_project.as_ref().map(|c| c.slug.clone()),
            repository: Some(p.repository.clone()).filter(|r| !r.is_empty()),
            checkout: Some(p.path.clone()).filter(|p| !p.is_empty()),
        })
    })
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

/// The project as iii cloud has it now, with its folder here.
async fn read(ctx: &Ctx, team: &str, project_id: Option<&str>) -> Res<Home> {
    let Some(id) = project_id.filter(|p| plain(p)).map(str::to_owned) else {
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
        Some(repository) => checkout(ctx, &id, repository).await,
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
/// same repository. Its `origin` says so now: an agent works, pushes and deploys from it, so a folder that became
/// something else is not it (`place::folder` only reads).
async fn checkout(ctx: &Ctx, project_id: &str, repository: &str) -> Option<String> {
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
pub fn checkout_of(ctx: &Ctx, workspace: &Path) -> Option<PathBuf> {
    ctx.store.read(|s| {
        s.handoffs
            .iter()
            .filter(|h| !h.workspace_path.is_empty() && Path::new(&h.workspace_path) == workspace)
            .find_map(|h| h.live.home.as_ref()?.checkout.clone())
            .or_else(|| {
                let is_its = |p: &&Project| {
                    let copy = p.workspace.as_ref();
                    copy.is_some_and(|w| Path::new(&w.path) == workspace)
                };
                s.projects_in_use().find(is_its).map(|p| p.path.clone())
            })
            .or_else(|| s.project.as_ref().map(|p| p.path.clone()))
            .map(PathBuf::from)
    })
}

/// `check::selected_for`, for a read of iii cloud: a question about a project whose code is not here reads its
/// deployments too. Its workspace is then empty, and nothing may use it.
pub async fn to_read(ctx: &Ctx, handoff_id: Option<&str>) -> Res<crate::check::Selected> {
    let nowhere = |h: &&Handoff| h.live.home.is_some() && h.workspace_path.is_empty();
    let own = handoff_id.and_then(|id| {
        let of = |s: &crate::store::State| s.handoffs.iter().find(|h| h.is(id)).cloned();
        ctx.store.read(of).filter(|h| nowhere(&h))
    });
    match own.as_ref().and_then(|h| Some((h, h.env.clone()?))) {
        Some((h, env)) => Ok(crate::check::Selected {
            workspace: PathBuf::new(),
            env,
            team_id: h.team_id.clone(),
            project: project_of(ctx, h).map(Box::new),
        }),
        None => crate::check::selected_for(ctx, handoff_id).await,
    }
}

/// The project a hand-off is of, as a selection has it: the one it was asked for with, the page's while that is its
/// own, else one of what its `Home` keeps. Never another project than its own.
pub fn project_of(ctx: &Ctx, h: &Handoff) -> Option<Project> {
    if let Some(fix) = &h.fix {
        return Some(fix.project.clone());
    }
    ctx.store.read(|s| {
        let page = s.project.as_ref();
        let Some(home) = &h.live.home else {
            return page.cloned();
        };
        let path = home.checkout.clone().unwrap_or_default();
        let is_its = |p: &&Project| {
            p.cloud_project.as_ref().map(|c| &c.id) == home.cloud_project_id.as_ref()
                && (path.is_empty() || p.path == path)
        };
        if let Some(p) = page.filter(is_its) {
            return Some(p.clone());
        }
        let repository = home.repository.clone().unwrap_or_default();
        let origin = origin(s, h)?;
        let teams = s.connection.iter().flat_map(|c| &c.teams);
        Some(Project {
            // Another project's default branch says nothing about this one's.
            default_branch: page
                .filter(|p| p.repository.eq_ignore_ascii_case(&repository))
                .and_then(|p| p.default_branch.clone()),
            team: origin.team_slug.map(|slug| TeamRef {
                id: h.team_id.clone(),
                name: teams
                    .filter(|t| t.id == h.team_id)
                    .map(|t| t.name.clone())
                    .next()
                    .unwrap_or_default(),
                slug,
            }),
            cloud_project: home.cloud_project_id.clone().map(|id| CloudProject {
                id,
                name: home.project.clone().unwrap_or_default(),
                slug: home.project_slug.clone().unwrap_or_default(),
                created_at: None,
                last_deployment_at: None,
            }),
            path,
            repository,
            checkout: Checkout {
                branch: None,
                head: String::new(),
                changed_files: vec![],
                ahead: 0,
                not_served: None,
                live_as_another: vec![],
                unsent: None,
                branches: vec![],
            },
            teams: vec![],
            cloud_projects: vec![],
            other_cloud_projects: vec![],
            environment: h.env.clone(),
            environments: vec![],
            importable: None,
            github_access: None,
            workspace: None,
            fell_back_from: None,
        })
    })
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

/// The values those folders' `.env` files hold, with `env_values`: what is taken out of a text an agent gets about
/// this place. All of them, also the ordinary ones `place::secrets` leaves readable. Somebody asked for that text.
pub fn secrets(ctx: &Ctx, dirs: &[PathBuf]) -> Vec<String> {
    let look = Look::to_hide();
    let files: Vec<PathBuf> = dirs.iter().map(|dir| dir.join(".env")).collect();
    crate::pipe::read_all(&files, look);
    let own = dirs.iter().flat_map(|dir| env_of(dir, look));
    let mut out: Vec<String> = own.map(|(_, value)| value).collect();
    out.extend(crate::handoff::env_values(ctx));
    out
}

/// Each line of the `.env` in `dir`, and of what it held before when it is a pipe: for what is hidden.
pub(crate) fn env_of(dir: &Path, look: Look) -> Vec<(String, String)> {
    use crate::bounded::{LONG, Own, held, plain};
    // A long one too, and one that isn't all text: the agent can write there.
    let read = |path: &Path, max: u64| match plain(path, max) {
        Ok(text) => Own::Bytes(text, false),
        Err(_) => Own::Unread,
    };
    let (now, before) = held(&dir.join(".env"), LONG, look, read);
    let mut out = Vec::new();
    let mut add = |text: &[u8]| out.extend(crate::local::parse_env(&String::from_utf8_lossy(text)));
    if let Own::Bytes(text, _) = now {
        add(&text);
    }
    before.iter().for_each(|text| add(text));
    out
}
