//! `iii-cloud::project::resolve` and `::use` (spec §3).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::bounded::{self, Bounds};
use crate::cloud::Req;
use crate::ctx::{Ctx, now};
use crate::error::{CloudError, Res};
use crate::handoff::FIX_PREFIX;
use crate::tool::{self, git};
use crate::types::*;

/// The person's words for a failed `git worktree` step; git's first line is the `fix`, for the
/// agent (the page shows its own words for the code).
fn worktree_failed(e: CloudError) -> CloudError {
    tracing::warn!(error = %e.message, "git worktree step failed");
    let lines: Vec<&str> = e
        .message
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    // `git worktree add` prints a progress line first; the reason is the `fatal:` line.
    let why = lines
        .iter()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or(lines.last());
    CloudError::new(
        "WORKTREE_FAILED",
        "Couldn't make your agent's copy of the code. Check that the folder is a clean git repository with room on disk, then try again.",
    )
    .with_fix(why.map(|l| crate::error::cut(l, 300)))
}

/// `owner/name` of a GitHub origin: `https`, `http`, `ssh`, `git` or `git+ssh` URLs (with `user[:password]@` and
/// `:port` when there are any) and the scp-like `[user@]host:owner/name`. The host is `github.com` or `www.github.com`
/// in any case, or an SSH alias named the usual way (`github.com-work`, `github-work`).
pub fn parse_remote(url: &str) -> Option<String> {
    let url = url.trim();
    // An SSH alias (`github.com-work` in ~/.ssh/config) exists only where SSH reads the host.
    let (host, path, ssh) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let scheme = scheme.to_ascii_lowercase();
            if !["https", "http", "ssh", "git", "git+ssh"].contains(&scheme.as_str()) {
                return None;
            }
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            let (host, port) = host.split_once(':').unwrap_or((host, ""));
            if !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (host, path, scheme.ends_with("ssh"))
        }
        None => {
            let (left, path) = url.split_once(':')?;
            (left.rsplit_once('@').map_or(left, |(_, h)| h), path, true)
        }
    };
    let host = host.to_ascii_lowercase();
    let github = host == "github.com"
        || host == "www.github.com"
        // GitHub's own, on the port that a network lets through.
        || ssh && host == "ssh.github.com"
        || (ssh && (host.starts_with("github.com-") || host.starts_with("github-")));
    if !github {
        return None;
    }
    let rest = path.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let ok = |s: &str| !s.is_empty() && !s.contains('/') && !s.contains(char::is_whitespace);
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

/// The origin URL with any `user:password@` removed, for a message.
fn without_credentials(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            format!("{scheme}://{host}/{path}")
        }
        None => url.to_string(),
    }
}

/// At most this many folders in one listing.
const FOLDERS_MAX: usize = 300;

/// `iii-cloud::folders`: the folders of one folder under the home folder, each read as a git
/// repository (its GitHub repository and branch) when it is one. Any folder the person can read is listed: a
/// project on an external disk, or behind a link, is as much theirs as one in home (an agent has a shell anyway).
pub async fn folders(ctx: &Ctx, request: FoldersRequest) -> Res<Folders> {
    let home = std::env::var_os("HOME").ok_or_else(|| CloudError::invalid("no home folder"))?;
    folders_under(ctx, Path::new(&home), request).await
}

/// `folders`, with `home` as the home folder.
pub async fn folders_under(ctx: &Ctx, home: &Path, request: FoldersRequest) -> Res<Folders> {
    let home = home
        .canonicalize()
        .map_err(|_| CloudError::invalid("no home folder"))?;
    let asked = match request.path.as_deref().map(str::trim) {
        Some(p) => under_home(&home, p),
        None => {
            let in_use = ctx.store.read(|s| {
                s.project
                    .as_ref()
                    .and_then(|p| Path::new(&p.path).parent().map(Path::to_path_buf))
            });
            // The project in use's folder, else ~/workspaces.
            in_use
                .and_then(|p| p.canonicalize().ok())
                .filter(|p| p.is_dir())
                .unwrap_or_else(|| {
                    Some(home.join("workspaces"))
                        .filter(|p| p.is_dir())
                        .unwrap_or(home.clone())
                })
        }
    };
    // A link resolves to its folder. The page words "no such file" as "There is no folder at …".
    let dir = asked
        .canonicalize()
        .ok()
        .filter(|d| d.is_dir())
        .ok_or_else(|| {
            CloudError::invalid(format!("{}: no such file or directory", asked.display()))
        })?;
    let mut names: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map_err(|e| CloudError::invalid(format!("can't read {}: {e}", dir.display())))?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (!name.starts_with('.')).then(|| (name, e.path()))
        })
        .collect();
    names.sort_by_key(|(n, _)| n.to_lowercase());
    names.truncate(FOLDERS_MAX);
    // Read side by side: a folder of many repositories answers in one git round, not one per folder.
    let read = names.into_iter().map(|(name, path)| async move {
        let dot_git = path.join(".git");
        let git_dir = dot_git.exists();
        let (repository, branch) = if git_dir {
            let (url, head) = tokio::join!(
                git(&path, &["config", "--get", "remote.origin.url"]),
                git(&path, &["symbolic-ref", "--short", "-q", "HEAD"]),
            );
            (
                url.ok().and_then(|u| parse_remote(&u)),
                head.ok()
                    .map(|h| h.trim().to_string())
                    .filter(|h| !h.is_empty()),
            )
        } else {
            (None, None)
        };
        Folder {
            name,
            path: path.to_string_lossy().into_owned(),
            git: git_dir,
            worktree: dot_git.is_file(),
            repository,
            branch,
        }
    });
    let folders = futures_util::future::join_all(read).await;
    Ok(Folders {
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        path: dir.to_string_lossy().into_owned(),
        folders,
    })
}

/// `iii-cloud::clone`: `git clone https://github.com/<repository> <path>`, the command the page
/// shows under "Not cloned yet?", into a new folder under the home folder. With a cloud project, the folder is
/// remembered as that project's.
pub async fn clone(ctx: &Ctx, request: CloneRequest) -> Res<Cloned> {
    let home = std::env::var_os("HOME").ok_or_else(|| CloudError::invalid("no home folder"))?;
    clone_for(ctx, Path::new(&home), request, CLONE).await
}

/// `clone`, with `home` as the home folder, given up past `limit`.
pub async fn clone_for(
    ctx: &Ctx,
    home: &Path,
    request: CloneRequest,
    limit: Bounds,
) -> Res<Cloned> {
    let Some(id) = request.cloud_project_id.clone() else {
        return clone_within(home, request, limit).await;
    };
    let (repository, dest) = new_folder(home, &request)?;
    // Before anything is on the disk: a folder of one project is never another's.
    let (team, project) = crate::place::project(ctx, &id).await?;
    let name = str_of(&project, "name").unwrap_or_else(|| repository.clone());
    let built_from = project
        .pointer("/repository/full_name")
        .and_then(Value::as_str);
    if !built_from.is_some_and(|r| r.eq_ignore_ascii_case(&repository)) {
        let built_from = match built_from {
            Some(other) => format!("is built from {other}"),
            None => "has no repository in iii cloud".into(),
        };
        return Err(CloudError::new(
            "REPOSITORY_MISMATCH",
            format!("{name} {built_from}, not from {repository}."),
        ));
    }
    let cloned = match code_at(ctx, &dest, &repository).await? {
        Some(path) => Cloned {
            path: path.to_string_lossy().into_owned(),
            already_there: true,
        },
        None => clone_within(home, request, limit).await?,
    };
    ctx.store.update(|s| {
        let team_name = (s.connection.iter().flat_map(|c| &c.teams))
            .find(|t| t.id == team)
            .map(|t| t.name.clone());
        // Taken up before: the environment and the way the person chose stay. Else no environment is said to run
        // here, and an agent works in a copy.
        let before = (s.recent_projects.iter())
            .find(|r| r.path == cloned.path && r.cloud_project_id == id)
            .cloned();
        let (environment_id, environment_name, mode) = match before {
            Some(r) => (r.environment_id, r.environment_name, r.mode),
            None => (None, None, WorkspaceMode::Worktree),
        };
        s.remember_project(RecentProject {
            path: cloned.path.clone(),
            repository,
            cloud_project_id: id,
            cloud_project_name: name,
            team_id: Some(team),
            team_name,
            environment_id,
            environment_name,
            mode,
            used_at: now(),
            missing: false,
        });
    });
    Ok(cloned)
}

/// The folder, when it is the top of a git work tree whose `origin` is this repository. It is only read. An agent's
/// own copy is refused.
async fn code_at(ctx: &Ctx, dir: &Path, repository: &str) -> Res<Option<PathBuf>> {
    if !crate::home::has_repository(dir, repository).await {
        return Ok(None);
    }
    let top = ["rev-parse", "--show-toplevel"];
    let Ok(top) = crate::bounded::git_text(dir, &top, crate::bounded::READ).await else {
        return Ok(None);
    };
    // A folder inside a repository has its `origin` too.
    let top = Path::new(top.trim_end_matches('\n')).canonicalize().ok();
    let Some(top) = top.filter(|t| Some(t) == dir.canonicalize().ok().as_ref()) else {
        return Ok(None);
    };
    refuse_agent_copy(ctx, &top.to_string_lossy()).await?;
    Ok(Some(top))
}

/// A big repository on a slow line; the caller waits for it.
const CLONE: Bounds = Bounds {
    limit: std::time::Duration::from_secs(10 * 60),
    max_out: 64 << 10,
};

/// `clone`, with `home` as the home folder.
pub async fn clone_under(home: &Path, request: CloneRequest) -> Res<Cloned> {
    clone_within(home, request, CLONE).await
}

/// The repository a clone is of, and the new folder it goes into.
fn new_folder(home: &Path, request: &CloneRequest) -> Res<(String, PathBuf)> {
    let repository = parse_remote(&format!("https://github.com/{}", request.repository.trim()))
        .ok_or_else(|| CloudError::invalid("repository must be owner/name"))?;
    let home = home
        .canonicalize()
        .map_err(|_| CloudError::invalid("no home folder"))?;
    let asked = under_home(&home, request.path.trim().trim_end_matches('/'));
    // The folder is new, so only its parent can be resolved: that one must be under home.
    let name = asked
        .file_name()
        .filter(|n| *n != "." && *n != "..")
        .ok_or_else(|| CloudError::invalid("path must name a new folder"))?;
    let dest = asked
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with(&home) && p.is_dir())
        .ok_or_else(|| {
            CloudError::invalid("path must be a new folder inside a folder under your home folder")
        })?
        .join(name);
    // git writes through a link, to wherever it points.
    if dest.is_symlink() {
        return Err(CloudError::invalid(
            "path is a link to another folder. Pick the name of a new folder.",
        ));
    }
    Ok((repository, dest))
}

/// `clone_under`, given up past `limit`.
pub async fn clone_within(home: &Path, request: CloneRequest, limit: Bounds) -> Res<Cloned> {
    let (repository, dest) = new_folder(home, &request)?;
    let url = format!("https://github.com/{repository}");
    let dest_arg = dest.to_string_lossy().into_owned();
    // Given up past the limit, git takes the half-made folder back.
    let out = crate::bounded::git_remote(None, &["clone", "--", &url, &dest_arg], limit)
        .await
        .map_err(|e| {
            if e.code == "TOOL_TIMEOUT" {
                CloudError::new(
                    "CLONE_FAILED",
                    format!("Cloning {repository} took too long and was stopped. Run the command in a terminal."),
                )
            } else {
                e
            }
        })?;
    if !out.ok() {
        let why = out.why().to_string();
        tracing::warn!(error = %why, "git clone failed");
        let message = if why.contains("already exists") {
            format!("There is already a folder at {dest_arg}. Use it, or pick another path.")
        } else if why.contains("could not read Username")
            || why.contains("Authentication failed")
            || why.contains("not found")
        {
            format!(
                "git could not read {repository} from GitHub. Sign git in to GitHub (for example `gh auth setup-git`), or run the command in a terminal."
            )
        } else {
            format!("Couldn't clone {repository}. Run the command in a terminal to see why.")
        };
        return Err(
            CloudError::new("CLONE_FAILED", message).with_fix(Some(crate::error::cut(&why, 300)))
        );
    }
    Ok(Cloned {
        path: dest_arg,
        already_there: false,
    })
}

/// `~` and `~/x` as typed on the page, under `home`; any other path as it is.
fn under_home(home: &Path, path: &str) -> PathBuf {
    match path {
        "~" => home.to_path_buf(),
        p if p.starts_with("~/") => home.join(&p[2..]),
        p => PathBuf::from(p),
    }
}

pub async fn toplevel(path: &str) -> Res<PathBuf> {
    let dir = &match std::env::var_os("HOME") {
        Some(home) => under_home(Path::new(&home), path.trim()),
        None => PathBuf::from(path),
    };
    if !dir.is_dir() {
        return Err(CloudError::new(
            "NOT_A_GIT_REPO",
            "The folder does not exist. Pick another one.",
        ));
    }
    let out = tool::run(
        "git",
        &["rev-parse", "--show-toplevel"],
        Some(dir),
        None,
        "TOOL_MISSING",
    )
    .await?;
    if !out.ok() {
        return Err(CloudError::new(
            "NOT_A_GIT_REPO",
            "The folder is not inside a git repository. Pick the folder of your project's code, or run git init in this one and commit first.",
        ));
    }
    Ok(PathBuf::from(out.stdout.trim()))
}

/// The branch and the commit a folder is on, with nothing counted.
pub(crate) async fn head_of(dir: &Path) -> Res<(Option<String>, String)> {
    let branch = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .ok()
        .map(|b| b.trim().to_string())
        .filter(|b| b != "HEAD");
    // An unborn HEAD (no commit yet) is the person's to fix, not git's own words.
    let head = git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .await
        .map_err(|_| {
            CloudError::new(
                "NO_COMMITS",
                "This folder has no commits yet. Commit something, then pick the folder again.",
            )
        })?
        .trim()
        .to_string();
    Ok((branch, head))
}

pub async fn checkout_facts(dir: &Path) -> Res<Checkout> {
    let (branch, head) = head_of(dir).await?;
    let changed_files = git(dir, &["status", "--porcelain"])
        .await?
        .lines()
        .filter(|l| l.len() > 3)
        .map(|l| l[3..].to_string())
        .collect();
    let ahead = git(dir, &["rev-list", "--count", "@{u}..HEAD"])
        .await
        .ok()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    Ok(Checkout {
        branch,
        head,
        changed_files,
        ahead,
        not_served: None,
        live_as_another: vec![],
        unsent: None,
        branches: vec![],
    })
}

fn str_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

pub fn env_info(v: &Value) -> Option<EnvironmentInfo> {
    Some(EnvironmentInfo {
        id: str_of(v, "id")?,
        name: str_of(v, "name")?,
        // An environment whose `production` can't be read counts as production: the
        // worker pushes to a branch only for one it knows is not.
        production: v.get("production").and_then(Value::as_bool).unwrap_or(true),
        branch: str_of(v, "branch")?,
        manifest: str_of(v, "manifest"),
        url: str_of(v, "url"),
    })
}

pub fn brief(e: &EnvironmentInfo) -> EnvironmentBrief {
    EnvironmentBrief {
        id: e.id.clone(),
        name: e.name.clone(),
        production: e.production,
        branch: e.branch.clone(),
    }
}

/// The cloud soft-deletes projects and environments: `delete_after` is set, or
/// the status says deleting or deleted. Such a one is not offered.
pub fn is_removed(v: &Value) -> bool {
    v.get("delete_after").is_some_and(|d| !d.is_null())
        || matches!(
            v.get("status").and_then(Value::as_str),
            Some("deleting" | "deleted")
        )
}

/// The default environment: production, else the repository's default branch.
pub fn default_environment<'a>(
    envs: &'a [EnvironmentInfo],
    default_branch: &str,
) -> Option<&'a EnvironmentInfo> {
    envs.iter()
        .find(|e| e.production)
        .or_else(|| envs.iter().find(|e| e.branch == default_branch))
        .or(envs.first())
}

/// `iii-cloud::project::resolve`: read the folder, then keep it as the
/// selection, or as `candidate` while another project with a workspace is selected.
pub async fn resolve(ctx: &Arc<Ctx>, request: ResolveRequest) -> Res<Project> {
    let project = read_project(ctx, request).await?;
    store_project(ctx, &project);
    Ok(project)
}

/// A folder that is a git worktree this worker made for the agent (a linked worktree on an `iii-cloud/` branch,
/// or one it recorded) is never the person's folder: `AGENT_COPY`, with the main checkout's path in `fix`.
async fn refuse_agent_copy(ctx: &Ctx, path: &str) -> Res<()> {
    let top = toplevel(path).await?;
    // Both, as canonical paths (no `--path-format`: git before 2.31 lacks it; the
    // answers may be relative to the folder).
    let dirs = git(&top, &["rev-parse", "--git-dir", "--git-common-dir"]).await?;
    let mut lines = dirs.lines();
    let (Some(dir), Some(common)) = (lines.next(), lines.next()) else {
        return Ok(());
    };
    let canon = |p: &str| std::fs::canonicalize(top.join(p)).unwrap_or_else(|_| top.join(p));
    let (dir, common) = (canon(dir), canon(common));
    if dir == common {
        return Ok(());
    }
    let top_s = top.to_string_lossy().into_owned();
    let branch = git(&top, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .unwrap_or_default();
    let made = ctx.store.read(|s| worktrees_made(s).contains(&top_s));
    if !made && !branch.trim().starts_with("iii-cloud/") {
        return Ok(());
    }
    let common = common.as_path();
    let main = match common.file_name() {
        Some(n) if n == ".git" => common.parent().unwrap_or(common),
        _ => common,
    };
    Err(CloudError::new(
        "AGENT_COPY",
        format!(
            "This is the copy your agent works in. Pick your own folder: {}",
            main.display()
        ),
    )
    .with_fix(Some(main.to_string_lossy().into_owned())))
}

/// The folder, its repository and what iii cloud has for it; stores nothing.
async fn read_project(ctx: &Arc<Ctx>, request: ResolveRequest) -> Res<Project> {
    // Every read of a folder (`resolve`, `use`) refuses the agent's own copy.
    refuse_agent_copy(ctx, &request.path).await?;
    let top = toplevel(&request.path).await?;
    let remote = tool::run(
        "git",
        &["config", "--get", "remote.origin.url"],
        Some(&top),
        None,
        "TOOL_MISSING",
    )
    .await?;
    let origin = remote.ok().then(|| remote.stdout.trim().to_string());
    let repository = origin
        .as_deref()
        .and_then(parse_remote)
        .ok_or_else(|| match origin.as_deref().filter(|o| !o.is_empty()) {
            Some(o) => CloudError::new(
                "NO_GITHUB_REMOTE",
                format!(
                    "This folder's origin remote is {}, which is not on GitHub. iii cloud builds from GitHub.",
                    without_credentials(o)
                ),
            ),
            None => CloudError::new(
                "NO_GITHUB_REMOTE",
                "This folder has no origin remote. Add one (git remote add origin <url>) and pick the folder again.",
            ),
        })?;
    let checkout = checkout_facts(&top).await?;
    let mut project = Project {
        path: top.to_string_lossy().into_owned(),
        repository: repository.clone(),
        checkout,
        team: None,
        teams: vec![],
        cloud_project: None,
        environment: None,
        environments: vec![],
        importable: None,
        github_access: None,
        cloud_projects: vec![],
        other_cloud_projects: vec![],
        default_branch: None,
        workspace: None,
        fell_back_from: None,
    };
    let cfg = ctx.config().await;
    let conn = ctx.connection(&cfg);
    ctx.credential().await?;
    if conn.method == Some(Method::ApiKey) {
        if let Some(key) = conn.api_key {
            let body = ctx
                .call(&Req::get(format!(
                    "/teams/{}/environments/{}",
                    key.team_id, key.environment_id
                )))
                .await?;
            if let Some(info) = env_info(&body) {
                project.environments = vec![brief(&info)];
                project.environment = Some(info);
            }
        }
    } else {
        resolve_cloud(
            ctx,
            &mut project,
            request.team_id.as_deref(),
            request.cloud_project_id.as_deref(),
            None,
        )
        .await?;
    }
    if project.default_branch.is_none() {
        project.default_branch = default_branch_of(&top, None).await;
    }
    Ok(project)
}

/// The environments of a project that follow a branch, as iii cloud has them
/// now (the store's list may be older than a console edit): the ones the push
/// webhook deploys, so not one that is deleting or whose destroy failed.
pub async fn live_environments(
    ctx: &Ctx,
    team_id: &str,
    project_id: &str,
) -> Res<Vec<EnvironmentInfo>> {
    let envs = ctx
        .call(&Req::get(format!(
            "/teams/{team_id}/projects/{project_id}/environments"
        )))
        .await?;
    Ok(envs
        .get("environments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| !is_removed(e))
        .filter(|e| e.get("status").and_then(Value::as_str) != Some("destroy_failed"))
        .filter_map(env_info)
        .collect())
}

/// The repository's default branch as origin has it now (`ls-remote --symref`).
pub async fn live_default_branch(ws: &Path) -> Res<String> {
    let out = git(ws, &["ls-remote", "--symref", "origin", "HEAD"]).await?;
    out.lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/"))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .ok_or_else(|| CloudError::new("GIT_FAILED", "origin did not name its default branch."))
}

/// The project's environments, as the cloud has them now.
pub async fn read_environments(
    ctx: &Ctx,
    team_id: &str,
    project_id: &str,
) -> Res<Vec<EnvironmentInfo>> {
    let envs = ctx
        .call(&Req::get(format!(
            "/teams/{team_id}/projects/{project_id}/environments"
        )))
        .await?;
    Ok(envs
        .get("environments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|e| !is_removed(e))
        .filter_map(env_info)
        .collect())
}

/// A cloud project of the repository, with its team and environments.
#[derive(Clone)]
struct Candidate {
    team: TeamRef,
    info: CloudProjectInfo,
    default_branch: String,
    envs: Vec<EnvironmentInfo>,
}

/// The teams in the answer of `/me`.
pub fn teams_of(me: &Value) -> Vec<TeamRef> {
    me.get("teams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(TeamRef {
                id: str_of(t, "id")?,
                name: str_of(t, "name")?,
                slug: str_of(t, "slug")?,
            })
        })
        .collect()
}

/// Every cloud project that uses `repository` (lowercase `owner/name`), across
/// the teams, each with its environments as the cloud has them now.
async fn read_cloud_projects(
    ctx: &Ctx,
    teams: &[TeamRef],
    repository: &str,
) -> Res<(Vec<Candidate>, Vec<OtherCloudProject>)> {
    let mut out = vec![];
    let mut others = vec![];
    for team in teams {
        let list = ctx
            .call(&Req::get(format!("/teams/{}/projects", team.id)))
            .await?;
        for p in list
            .get("projects")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let named = p.pointer("/repository/full_name").and_then(Value::as_str);
            if is_removed(p) {
                continue;
            }
            if !named.is_some_and(|n| n.to_lowercase() == repository) {
                others.push(OtherCloudProject {
                    id: str_of(p, "id").unwrap_or_default(),
                    name: str_of(p, "name").unwrap_or_default(),
                    team: TeamName {
                        id: team.id.clone(),
                        name: team.name.clone(),
                    },
                    repository: named.unwrap_or_default().to_string(),
                });
                continue;
            }
            let id = str_of(p, "id").unwrap_or_default();
            let envs = read_environments(ctx, &team.id, &id).await?;
            out.push(Candidate {
                team: team.clone(),
                default_branch: p
                    .pointer("/repository/default_branch")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                info: CloudProjectInfo {
                    id,
                    name: str_of(p, "name").unwrap_or_default(),
                    slug: str_of(p, "endpoint_slug").unwrap_or_default(),
                    created_at: str_of(p, "created_at"),
                    last_deployment_at: None,
                    team: TeamName {
                        id: team.id.clone(),
                        name: team.name.clone(),
                    },
                    environments: envs
                        .iter()
                        .map(|e| EnvironmentFull {
                            id: e.id.clone(),
                            name: e.name.clone(),
                            branch: e.branch.clone(),
                            manifest: e.manifest.clone(),
                            production: e.production,
                            head: None,
                        })
                        .collect(),
                },
                envs,
            });
        }
    }
    Ok((out, others))
}

/// Re-read the cloud projects of the stored project's repository (a refresh).
pub async fn refresh_cloud_projects(ctx: &Ctx) {
    let Some(project) = ctx.store.read(|s| s.project.clone()) else {
        return;
    };
    // The default branch is known without the cloud: fill it on refresh too.
    if project.default_branch.is_none()
        && let Some(d) = default_branch_of(Path::new(&project.path), None).await
    {
        ctx.store.update(|s| {
            if let Some(p) = s.project.as_mut() {
                p.default_branch.get_or_insert(d);
            }
        });
    }
    if ctx.conn().await.method == Some(Method::ApiKey) {
        return;
    }
    let Ok(me) = ctx.call(&Req::get("/me")).await else {
        return;
    };
    let teams = teams_of(&me);
    let Ok((found, others)) =
        read_cloud_projects(ctx, &teams, &project.repository.to_lowercase()).await
    else {
        return;
    };
    let infos: Vec<CloudProjectInfo> = found.into_iter().map(|c| c.info).collect();
    ctx.store.update(|s| {
        if let Some(p) = s.project.as_mut() {
            // The selected project is gone from the list: the cloud removed it.
            // Only when the account is in the project's team: after a switch to an account outside it,
            // the list can't have the project, and that is "not in the team", not "removed".
            let gone = p.cloud_project.as_ref().is_some_and(|c| {
                p.team
                    .as_ref()
                    .is_some_and(|pt| teams.iter().any(|t| t.id == pt.id))
                    && !infos.iter().any(|i| i.id == c.id)
            });
            p.cloud_projects = infos;
            p.other_cloud_projects = others;
            s.project_deleted = gone;
        }
    });
}

/// The newest deployment time across a project's environments.
pub async fn last_deployment_at(ctx: &Ctx, team_id: &str, project_id: &str) -> Option<String> {
    let envs = read_environments(ctx, team_id, project_id).await.ok()?;
    let mut newest: Option<String> = None;
    for env in envs {
        let list = ctx
            .call(&Req::get(format!(
                "/teams/{team_id}/environments/{}/deployments",
                env.id
            )))
            .await
            .ok()?;
        for d in list
            .get("deployments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let at = str_of(d, "created_at");
            if at > newest {
                newest = at;
            }
        }
    }
    newest
}

async fn resolve_cloud(
    ctx: &Arc<Ctx>,
    project: &mut Project,
    only_team: Option<&str>,
    cloud_project_id: Option<&str>,
    environment_id: Option<&str>,
) -> Res<()> {
    let me = ctx.call(&Req::get("/me")).await?;
    let teams: Vec<TeamRef> = teams_of(&me)
        .into_iter()
        .filter(|t| only_team.is_none_or(|id| id == t.id))
        .collect();
    let want = project.repository.to_lowercase();
    let (mut candidates, others) = read_cloud_projects(ctx, &teams, &want).await?;
    project.other_cloud_projects = others;
    // A project of another repository can't be used with this folder.
    if let Some(other) =
        cloud_project_id.and_then(|id| project.other_cloud_projects.iter().find(|o| o.id == id))
    {
        return Err(CloudError::new(
            "REPOSITORY_MISMATCH",
            format!(
                "This folder is {}. {} is built from {}: pick a folder of that repository.",
                project.repository, other.name, other.repository
            ),
        ));
    }
    // Asked for by id and listed by no team any more. Gone when the person is
    // still in the team that owned it (its Recent entries go too); out of that
    // team, the entry stays; with no team known, it stays as well.
    if let Some(id) = cloud_project_id
        && only_team.is_none()
        && !candidates.iter().any(|c| c.info.id == id)
    {
        let recent = ctx.store.read(|s| {
            s.recent_projects
                .iter()
                .find(|r| r.cloud_project_id == id)
                .cloned()
        });
        let name = recent
            .as_ref()
            .map(|r| r.cloud_project_name.clone())
            .unwrap_or_else(|| "That cloud project".into());
        match recent.and_then(|r| r.team_id) {
            Some(team) if !teams.iter().any(|t| t.id == team) => {
                return Err(CloudError::new(
                    "NO_ACCESS",
                    format!("You're no longer in the team that owns {name}."),
                ));
            }
            Some(_) => ctx
                .store
                .update(|s| s.recent_projects.retain(|r| r.cloud_project_id != id)),
            None => {}
        }
        return Err(CloudError::new(
            "PROJECT_DELETED",
            format!("{name} no longer exists in iii cloud."),
        ));
    }
    if !candidates.is_empty() {
        // Several projects use the repository: never silently take the first.
        if candidates.len() > 1 {
            for c in candidates.iter_mut() {
                c.info.last_deployment_at = last_deployment_at(ctx, &c.team.id, &c.info.id).await;
            }
        }
        let by_env = |env_id: &str, c: &Candidate| c.envs.iter().any(|e| e.id == env_id);
        let chosen = match (cloud_project_id, environment_id) {
            (Some(id), _) => candidates.iter().position(|c| c.info.id == id),
            // Only an environment: the project it belongs to.
            (None, Some(env)) => candidates.iter().position(|c| by_env(env, c)),
            // The most recent deployment, else the newest project.
            (None, None) => (0..candidates.len()).max_by(|&a, &b| {
                let key = |i: usize| {
                    (
                        candidates[i].info.last_deployment_at.clone(),
                        candidates[i].info.created_at.clone(),
                    )
                };
                key(a).cmp(&key(b))
            }),
        }
        .ok_or_else(|| {
            CloudError::invalid("no such cloud project (or environment) for this repository")
        })?;
        let c = candidates[chosen].clone();
        project.cloud_projects = candidates.iter().map(|c| c.info.clone()).collect();
        project.cloud_project = Some(CloudProject {
            id: c.info.id.clone(),
            name: c.info.name.clone(),
            slug: c.info.slug.clone(),
            created_at: c.info.created_at.clone(),
            last_deployment_at: c.info.last_deployment_at.clone(),
        });
        project.team = Some(c.team.clone());
        project.github_access = Some(true);
        if !c.default_branch.is_empty() {
            project.default_branch = Some(c.default_branch.clone());
        }
        project.environment = default_environment(&c.envs, &c.default_branch).cloned();
        project.environments = c.envs.iter().map(brief).collect();
        return Ok(());
    }
    // Not imported: which team's GitHub App can see the repository?
    let mut access = None;
    for team in &teams {
        let (status, body) = ctx
            // One repository's compose files, not every repository's: the whole list takes the
            // cloud a round trip to GitHub per repository (25 s for a team of 71).
            .raw(
                &Req::get(format!("/teams/{}/github/repositories", team.id))
                    .query("full_name", &want),
            )
            .await?;
        if status != 200 {
            continue;
        }
        access.get_or_insert(false);
        let repo = body
            .get("repositories")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|r| {
                r.get("full_name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.to_lowercase() == want)
            });
        if let Some(r) = repo {
            access = Some(true);
            project.team = Some(team.clone());
            project.importable = Some(Importable {
                team_id: team.id.clone(),
                repository_id: r.get("id").and_then(Value::as_i64).ok_or_else(|| {
                    CloudError::new(
                        "CLOUD_ERROR",
                        "iii cloud sent the repository without an id.",
                    )
                })?,
                manifests: r
                    .get("manifests")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|m| {
                        let path = str_of(m, "path")?;
                        let (workers, has_cloud_block) =
                            crate::local::compose_facts(Path::new(&project.path), &path);
                        Some(ImportableManifest {
                            // Not in this checkout: the cloud's list, of the default branch.
                            workers: workers.or_else(|| {
                                m.get("workers")
                                    .and_then(Value::as_array)
                                    .map(|w| w.len() as u32)
                            }),
                            has_cloud_block,
                            choosable: m.get("choosable").and_then(Value::as_bool).unwrap_or(false),
                            suggested_environment: str_of(m, "suggested_environment"),
                            issue: str_of(m, "issue"),
                            path,
                        })
                    })
                    .collect(),
            });
            break;
        }
    }
    project.github_access = access;
    if project.team.is_none() {
        match teams.as_slice() {
            [only] => project.team = Some(only.clone()),
            _ => project.teams = teams,
        }
    }
    Ok(())
}

/// A selected project with a workspace is never replaced by a resolve, whatever
/// the folder: the resolved one becomes the candidate. Otherwise it is the selection.
/// Of the machine, from whatever screen it is asked.
fn store_project(ctx: &Ctx, project: &Project) {
    let store = |s: &mut crate::store::State| {
        if s.project.as_ref().is_some_and(|p| p.workspace.is_some()) {
            s.candidate = Some(project.clone());
            return false;
        }
        s.project = Some(project.clone());
        s.candidate = None;
        true
    };
    if crate::in_use::of_the_machine(|| ctx.store.update(store)) {
        ctx.emit(
            EventKind::Project,
            "current",
            true,
            format!("project {}", project.repository),
            project,
        );
    }
}

#[derive(Debug)]
struct WorktreeEntry {
    path: String,
    branch: Option<String>,
}

fn parse_worktrees(porcelain: &str) -> Vec<WorktreeEntry> {
    let mut entries = vec![];
    for block in porcelain.split("\n\n") {
        let mut path = None;
        let mut branch = None;
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                path = Some(p.to_string());
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                branch = Some(b.to_string());
            }
        }
        if let Some(path) = path {
            entries.push(WorktreeEntry { path, branch });
        }
    }
    entries
}

/// `use_project`, as it is called from outside: an agent that made its copy works there with no question asked.
pub async fn use_from_a_chat(ctx: &Arc<Ctx>, request: UseRequest) -> Res<Project> {
    let project = use_project(ctx, request).await?;
    open_to_its_chat(ctx, &project).await;
    Ok(project)
}

/// The person gave a chat its folder, and the copy of the project in it has the same commits: it is open to that chat
/// too. The copy of a project elsewhere is asked about, as any folder outside the chat's own is.
async fn open_to_its_chat(ctx: &Ctx, project: &Project) {
    let crate::power::Caller::Agent(Some(session)) = crate::power::Caller::now() else {
        return;
    };
    let copy = project.workspace.as_ref();
    let Some(copy) = copy.filter(|w| w.mode == WorkspaceMode::Worktree) else {
        return;
    };
    let chat = json!({ "session_id": session });
    let Ok(chat) = ctx.plat.call("session::get", chat).await else {
        return;
    };
    let root = chat.pointer("/meta/metadata/fs_scope/root");
    let real = |path: &str| Path::new(path).canonicalize().ok();
    let is_in = |root: PathBuf| real(&project.path).is_some_and(|p| p.starts_with(root));
    if !root
        .and_then(Value::as_str)
        .and_then(real)
        .is_some_and(is_in)
    {
        return;
    }
    let open = json!({ "session_id": session, "root": copy.path });
    if let Err(e) = ctx.plat.call("harness::filesystem::grant", open).await {
        tracing::debug!(error = %e, "the copy was not opened to its chat: its first call there asks");
    }
}

pub async fn use_project(ctx: &Arc<Ctx>, request: UseRequest) -> Res<Project> {
    if let Some(e) = &request.environment_id {
        uuid::Uuid::parse_str(e)
            .map_err(|_| CloudError::invalid("environment_id must be a UUID"))?;
    }
    // A recent project whose folder moved or was deleted: say so, not "not a git repository".
    let folder = match std::env::var_os("HOME") {
        Some(home) => under_home(Path::new(&home), request.path.trim()),
        None => PathBuf::from(&request.path),
    };
    if !folder.exists() {
        return Err(CloudError::new(
            "FOLDER_MISSING",
            format!(
                "The folder is no longer at {}: put it back, or remove the project from this list.",
                request.path
            ),
        ));
    }
    // Nothing is stored before the end: a `use` that fails leaves the selection as it was.
    let mut project = read_project(
        ctx,
        ResolveRequest {
            path: request.path.clone(),
            team_id: None,
            cloud_project_id: request.cloud_project_id.clone(),
        },
    )
    .await?;
    // Either one: an environment alone names its project, a project alone its default
    // environment, and an environment must belong to the project.
    let mut environment_id = request.environment_id.clone();
    let mut fell_back_from = None;
    if project.cloud_project.is_some()
        && let Some(env) = &request.environment_id
        && !project.environments.iter().any(|e| e.id == *env)
    {
        let owner = project
            .cloud_projects
            .iter()
            .find(|c| c.environments.iter().any(|e| e.id == *env))
            .map(|c| c.id.clone());
        match (owner, &request.cloud_project_id) {
            (Some(id), None) => {
                project = read_project(
                    ctx,
                    ResolveRequest {
                        path: request.path.clone(),
                        team_id: None,
                        cloud_project_id: Some(id),
                    },
                )
                .await?;
            }
            // Listed nowhere any more (a Recent entry's environment was removed): the project's default.
            (None, Some(_)) => {
                fell_back_from = environment_id.take();
            }
            _ => {
                return Err(CloudError::invalid(
                    "the environment does not belong to that cloud project",
                ));
            }
        }
    }
    let environment_id = match (&environment_id, project.environment.as_ref()) {
        (Some(e), _) => e.clone(),
        (None, Some(default)) => default.id.clone(),
        (None, None) if project.cloud_project.is_some() => {
            return Err(CloudError::new(
                "NO_ENVIRONMENT",
                "This project has no environment yet. Create one first.",
            ));
        }
        (None, None) => {
            return Err(CloudError::invalid(
                "environment_id (or a cloud_project_id with environments) is required",
            ));
        }
    };
    let cfg = ctx.config().await;
    let conn = ctx.connection(&cfg);
    let team_id = project
        .team
        .as_ref()
        .map(|t| t.id.clone())
        .or_else(|| conn.api_key.as_ref().map(|k| k.team_id.clone()))
        .ok_or_else(|| {
            CloudError::invalid("the team is not known; pass team_id to project::resolve first")
        })?;
    let body = ctx
        .call(&Req::get(format!(
            "/teams/{team_id}/environments/{environment_id}"
        )))
        .await?;
    if is_removed(&body) {
        return Err(CloudError::new(
            "ENVIRONMENT_DELETED",
            "This environment was removed in iii cloud; choose another.",
        ));
    }
    let env = env_info(&body).ok_or_else(|| {
        CloudError::new(
            "CLOUD_ERROR",
            "iii cloud sent an environment without a branch.",
        )
    })?;
    if !project.environments.iter().any(|e| e.id == env.id) {
        project.environments.push(brief(&env));
    }
    let from_checkout = request.from == Some(UseFrom::Checkout);
    if request.source.is_some() && !from_checkout {
        return Err(CloudError::invalid("source is for from: checkout"));
    }
    if from_checkout && env.production {
        return Err(CloudError::invalid(
            "production deploys through a pull request: use from: environment",
        ));
    }
    let top = PathBuf::from(&project.path);
    // Before any file comes over: the run's files and `.env` stay out of git.
    exclude_run_files(&top).await?;
    let mut start = Start::Reused;
    // A local run uses its copy's files: a use never changes them under it (the environment's
    // worktree is the one this use takes). The run is stopped first, on the page.
    let busy = ctx
        .runs
        .lock()
        .unwrap()
        .values()
        .find(|a| a.env_id == env.id)
        .map(|a| a.id.clone());
    if let Some(id) = busy {
        return Err(crate::run::busy_error(ctx, &id, &env.id));
    }
    let workspace = match request.mode {
        WorkspaceMode::Checkout => Workspace {
            mode: WorkspaceMode::Checkout,
            path: project.path.clone(),
            branch: project
                .checkout
                .branch
                .clone()
                .unwrap_or_else(|| "HEAD".into()),
            from_head: None,
            source: None,
            source_sha: None,
        },
        WorkspaceMode::Worktree => {
            let (workspace, how) = Box::pin(prepare_worktree(
                ctx,
                &top,
                &env,
                &project
                    .environments
                    .iter()
                    .map(|e| e.branch.clone())
                    .collect::<Vec<_>>(),
                project.default_branch.as_deref(),
                &request,
                After::default(),
            ))
            .await?;
            start = how;
            workspace
        }
    };
    let mut workspace = workspace;
    // A reused worktree keeps what it took from the checkout; a fresh or
    // resumed one has only what it took now.
    if start == Start::Reused {
        restore_taken(ctx, &mut workspace);
    }
    let base = match start == Start::Fresh {
        true => {
            let label = workspace
                .source
                .clone()
                .or_else(|| project.checkout.branch.clone())
                .unwrap_or_else(|| "HEAD".into());
            fresh_base(&top, &workspace, label, &env.branch).await
        }
        false => None,
    };
    project.environment = Some(env.clone());
    project.workspace = Some(workspace);
    let commits = crate::status::folder_commits(ctx, &project, true).await;
    commits.put(&mut project.checkout);
    ctx.store.update(|s| {
        // An API-key session has no cloud project to switch back to: not kept.
        if let Some(cp) = &project.cloud_project {
            s.remember_project(RecentProject {
                path: project.path.clone(),
                repository: project.repository.clone(),
                cloud_project_id: cp.id.clone(),
                cloud_project_name: cp.name.clone(),
                team_id: project.team.as_ref().map(|t| t.id.clone()),
                team_name: project.team.as_ref().map(|t| t.name.clone()),
                environment_id: Some(env.id.clone()),
                environment_name: Some(env.name.clone()),
                mode: request.mode,
                used_at: now(),
                missing: false,
            });
        }
        s.note_compose_file(&env.id, env.manifest.as_deref());
        s.leaves_for(&env.id);
        s.project = Some(project.clone());
        s.candidate = None;
        s.project_deleted = false;
        s.environment_deleted = false;
        // The checks stay across folders: the environment's latest is its check again.
        s.check = s
            .checks
            .iter()
            .find(|c| c.environment_id == env.id)
            .cloned();
        // What belonged to the environment left behind is not shown for the new one.
        s.pr = None;
        s.pr_error = None;
        s.variables.clear();
        if let Some(w) = project.workspace.as_ref() {
            remember_worktree(s, w, start, base.clone());
        }
    });
    ctx.emit(
        EventKind::Project,
        "current",
        true,
        format!("project {} on {}", project.repository, env.name),
        &project,
    );
    crate::watch::resume(ctx);
    // The environment's recent deployments, console deploys included: its page lists them as they arrive (each
    // is recorded and emitted). Until now only the page's full refresh read them, and a fresh machine knows none.
    if let Some(team) = project.team.as_ref() {
        let (ctx, team, env) = (ctx.clone(), team.id.clone(), env.clone());
        let its = env.id.clone();
        tokio::spawn(crate::in_use::about(&its, async move {
            crate::watch::refresh_recent(&ctx, &team, &env.id, &env.name).await;
        }));
    }
    project.fell_back_from = fell_back_from;
    Ok(project)
}

/// A check the person starts on the page is of what they committed: when the folder's HEAD (or the branch the copy
/// took, `source`) is not what the copy took last, the copy takes it now (`use {from: checkout}`). Never for
/// production (a pull request), the folder itself (`checkout` mode), or a copy an agent is in a turn in (one that
/// waits gets the commits with the check that notifies it).
pub async fn follow_checkout(ctx: &Arc<Ctx>, expected_environment_id: Option<&str>) -> Res<()> {
    let (environment_id, follow) = ctx.store.read(|s| {
        let Some(p) = s.project.as_ref() else {
            return (None, None);
        };
        let environment_id = p.environment.as_ref().map(|e| e.id.clone());
        let Some(env) = p.environment.clone().filter(|e| !e.production) else {
            return (environment_id, None);
        };
        let busy = s.handoffs.iter().any(|h| {
            h.environment_id == env.id
                // One in a copy of its own is in nobody's way here.
                && !crate::live::of_a_moment(h)
                && h.agent.session_id.is_some()
                && (h.agent.approval.is_some()
                    || matches!(
                        h.agent.state,
                        AgentPhase::Starting | AgentPhase::Working | AgentPhase::Stalled
                    ))
        });
        if busy {
            return (environment_id, None);
        }
        let Some(ws) = p
            .workspace
            .clone()
            .filter(|w| w.mode == WorkspaceMode::Worktree)
        else {
            return (environment_id, None);
        };
        let follow = (
            p.path.clone(),
            env,
            ws,
            p.cloud_project.as_ref().map(|c| c.id.clone()),
        );
        (environment_id, Some(follow))
    });
    if expected_environment_id.is_some_and(|expected| environment_id.as_deref() != Some(expected)) {
        return Err(CloudError::new(
            "ENVIRONMENT_CHANGED",
            "Another environment is selected now: read it again.",
        ));
    }
    let Some((path, env, ws, cp)) = follow else {
        return Ok(());
    };
    // A local run uses the copy's files: never changed under one (the check then waits for it or says it's busy).
    if ctx.runs.lock().unwrap().contains_key(&ws.path) {
        return Ok(());
    }
    let top = Path::new(&path);
    let tip = match &ws.source {
        Some(s) => source_commit(top, s).await?,
        None => git(top, &["rev-parse", "HEAD"]).await?.trim().to_string(),
    };
    if ws.source_sha.as_deref() == Some(tip.as_str()) {
        return Ok(());
    }
    use_project(
        ctx,
        UseRequest {
            path,
            environment_id: Some(env.id),
            mode: WorkspaceMode::Worktree,
            cloud_project_id: cp,
            from: Some(UseFrom::Checkout),
            source: ws.source,
        },
    )
    .await
    .map(|_| ())
}

/// The paths of the worktrees this worker made: the ones it recorded something about.
fn worktrees_made(s: &crate::store::State) -> Vec<String> {
    s.worktree_started
        .keys()
        .filter_map(|k| k.split('\n').next())
        .map(str::to_owned)
        .chain(s.worktree_base.keys().cloned())
        .chain(s.worktree_from_head.keys().cloned())
        .collect()
}

/// The branches this worker worked on, each with the folder of its worktree.
fn branches_made(s: &crate::store::State) -> Vec<(String, String)> {
    let started = s.worktree_started.keys().filter_map(|k| k.split_once('\n'));
    let hand_offs = s
        .handoffs
        .iter()
        .chain(&s.ready_fixes)
        .map(|h| (h.workspace_path.as_str(), h.branch.as_str()));
    let selected = s.projects_in_use().filter_map(|p| p.workspace.as_ref());
    started
        .chain(hand_offs)
        .chain(selected.map(|w| (w.path.as_str(), w.branch.as_str())))
        .map(|(path, branch)| (path.to_owned(), branch.to_owned()))
        .collect()
}

/// A reused worktree keeps what it took from the checkout, and from which branch.
fn restore_taken(ctx: &Ctx, w: &mut Workspace) {
    if w.from_head.is_none() {
        (w.from_head, w.source, w.source_sha) = ctx.store.read(|s| {
            (
                s.worktree_from_head.get(&w.path).cloned(),
                s.worktree_source.get(&w.path).cloned(),
                s.worktree_source_sha.get(&w.path).cloned(),
            )
        });
    }
}

/// Where a fresh worktree started, for "start again from the base": the
/// commit it took from the person (named `label`), else the environment's head.
async fn fresh_base(
    top: &Path,
    w: &Workspace,
    label: String,
    env_branch: &str,
) -> Option<(String, String)> {
    match &w.from_head {
        Some(sha) => Some((label, sha.clone())),
        None => git(
            top,
            &["rev-parse", &format!("refs/remotes/origin/{env_branch}")],
        )
        .await
        .ok()
        .map(|s| (env_branch.to_string(), s.trim().to_string())),
    }
}

/// What the worker keeps about a worktree it prepared.
fn remember_worktree(
    s: &mut crate::store::State,
    w: &Workspace,
    start: Start,
    base: Option<(String, String)>,
) {
    match &w.from_head {
        Some(head) => s.worktree_from_head.insert(w.path.clone(), head.clone()),
        None => s.worktree_from_head.remove(&w.path),
    };
    match &w.source {
        Some(source) => s.worktree_source.insert(w.path.clone(), source.clone()),
        None => s.worktree_source.remove(&w.path),
    };
    match &w.source_sha {
        Some(sha) => s.worktree_source_sha.insert(w.path.clone(), sha.clone()),
        None => s.worktree_source_sha.remove(&w.path),
    };
    // A resumed branch's commits are the agent's: what an earlier worktree in
    // this folder started from is not its start.
    if start == Start::Resumed {
        let key = format!("{}\n", w.path);
        s.worktree_started.retain(|k, _| !k.starts_with(&key));
        s.worktree_base.remove(&w.path);
    }
    if start == Start::Fresh {
        // What an earlier run left in a worktree at this path is not this one's.
        s.run_wrote.remove(&w.path);
        s.run_unrecorded.remove(&w.path);
        s.worktree_started
            .insert(format!("{}\n{}", w.path, w.branch), now());
        if let Some(base) = base {
            s.worktree_base.insert(w.path.clone(), base);
        }
    }
}

/// The repository's main checkout (the first `git worktree list` entry), from any of its worktrees.
pub async fn main_checkout(dir: &Path) -> Res<PathBuf> {
    parse_worktrees(&git(dir, &["worktree", "list", "--porcelain"]).await?)
        .into_iter()
        .next()
        .map(|w| PathBuf::from(w.path))
        .ok_or_else(|| CloudError::new("GIT_FAILED", "git lists no worktree here."))
}

/// A hand-off's own worktree, by the same rules as `use {mode: worktree, from:
/// checkout}` (with `source`, the selection's): the
/// worker's worktree for `env` when there is one, else a new one. When the
/// person's commits conflict with the environment's branch, the worktree stays
/// at the base and `conflict` tells the agent to merge them. Never changes the
/// selection. Without `from`, and with `after`, as in `worktree_for`.
pub async fn handoff_worktree(
    ctx: &Ctx,
    top: &Path,
    env: &EnvironmentInfo,
    from: Option<UseFrom>,
    source: Option<String>,
    after: After<'_>,
) -> Res<HandoffWorktree> {
    let in_use = ctx.store.read(|s| s.project.clone());
    let (branches, default) = match in_use {
        Some(p) if same_path(Path::new(&p.path), top) => (
            p.environments.into_iter().map(|e| e.branch).collect(),
            p.default_branch,
        ),
        _ => (vec![env.branch.clone()], None),
    };
    worktree_for(ctx, top, env, (branches, default), from, source, after).await
}

/// What was there before a hand-off, as its worktree has to know it.
#[derive(Debug, Clone, Copy, Default)]
pub struct After<'a> {
    /// The branch of a ready fix, which stays as it is: a worktree on it goes on from there on another
    /// branch.
    pub ready: Option<&'a str>,
    /// It is a fix of something new: what an earlier one sent is not its work, and stays on the branch
    /// it was sent to, whoever made it.
    pub anew: bool,
}

/// `handoff_worktree` for a project the page may not show: `env_branches` and `default_branch` are
/// its own. Without `from`, it starts from what the environment deploys, and the person's commits
/// that were never pushed stay in their folder.
pub async fn worktree_for(
    ctx: &Ctx,
    top: &Path,
    env: &EnvironmentInfo,
    (env_branches, default_branch): (Vec<String>, Option<String>),
    from: Option<UseFrom>,
    source: Option<String>,
    after: After<'_>,
) -> Res<HandoffWorktree> {
    let before = parse_worktrees(&git(top, &["worktree", "list", "--porcelain"]).await?);
    exclude_run_files(top).await?;
    let label = match &source {
        Some(s) => s.clone(),
        None => checkout_branch(top).await,
    };
    let request = UseRequest {
        path: top.to_string_lossy().into_owned(),
        environment_id: Some(env.id.clone()),
        mode: WorkspaceMode::Worktree,
        cloud_project_id: None,
        from,
        source,
    };
    let (env_branches, default_branch) = (&env_branches, default_branch.as_deref());
    let prepare = |r: UseRequest| async move {
        // On the heap: what calls this is deep already.
        let made = prepare_worktree(ctx, top, env, env_branches, default_branch, &r, after);
        Box::pin(made).await
    };
    let (mut w, start, conflict) = match prepare(request.clone()).await {
        Ok((w, start)) => (w, start, None),
        Err(e) if e.code == "MERGE_CONFLICT" => {
            let plain = UseRequest {
                from: None,
                source: None,
                ..request
            };
            let (w, start) = prepare(plain).await?;
            let note = format!(
                "{label} did not come in ({}). In {}, run `git merge {label}`, resolve the conflicts, commit, then check.",
                e.message.trim_end_matches('.'),
                w.path
            );
            (w, start, Some(note))
        }
        Err(e) => return Err(e),
    };
    let created = !before
        .iter()
        .any(|b| same_path(Path::new(&b.path), Path::new(&w.path)));
    // A worktree made now from the base is a fresh start; one resumed on an
    // earlier fix branch is not.
    let start = match start {
        Start::Reused if created => Start::Fresh,
        other => other,
    };
    if start == Start::Reused {
        restore_taken(ctx, &mut w);
    }
    let base = match start == Start::Fresh {
        true => fresh_base(top, &w, label.clone(), &env.branch).await,
        false => None,
    };
    ctx.store.update(|s| remember_worktree(s, &w, start, base));
    let base = ctx.store.read(|s| s.worktree_base.get(&w.path).cloned());
    Ok(HandoffWorktree {
        merged_from: (conflict.is_none() && w.from_head.is_some()).then_some(label),
        path: w.path,
        branch: w.branch,
        base: base.map(|(branch, sha)| BriefBase { branch, sha }),
        created,
        conflict,
    })
}

/// The worktree of work about what runs now: it starts at the head of the environment's branch on origin, and has
/// nothing else in it. Never the person's own commits (`handoff_worktree` takes them) and never an earlier try's: what
/// it changes may go live by itself. Its branch is its own (`tag`); its folder is the environment's, used again while
/// nothing in it is uncommitted.
pub async fn live_worktree(
    ctx: &Ctx,
    top: &Path,
    env: &EnvironmentInfo,
    tag: &str,
) -> Res<HandoffWorktree> {
    if env.branch.is_empty() {
        return Err(CloudError::invalid(format!(
            "{} has no branch in iii cloud yet, so there is no code to start from.",
            env.name
        )));
    }
    let tracking = format!("refs/remotes/origin/{}", env.branch);
    git(
        top,
        &[
            "fetch",
            "origin",
            &format!("+refs/heads/{}:{tracking}", env.branch),
        ],
    )
    .await?;
    let base = git(
        top,
        &["rev-parse", "--verify", &format!("{tracking}^{{commit}}")],
    )
    .await?
    .trim()
    .to_string();
    exclude_run_files(top).await?;
    let _ = git(top, &["worktree", "prune"]).await;
    let list = parse_worktrees(&git(top, &["worktree", "list", "--porcelain"]).await?);
    let branch = format!("{LIVE_PREFIX}{tag}");
    let folder = top
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repo".into());
    // The environment's name is iii cloud's: only a plain one names a folder.
    let plain = !env.name.is_empty()
        && env
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    let name = match plain {
        true => format!("{folder}-iii-cloud-live-{}", env.name),
        false => format!("{folder}-iii-cloud-live"),
    };
    let parent = top.parent().unwrap_or(top);
    let mut n = 1;
    let (path, created) = loop {
        let path = match n {
            1 => parent.join(&name),
            n => parent.join(format!("{name}-{n}")),
        };
        n += 1;
        let ours = list.iter().find(|w| {
            same_path(Path::new(&w.path), &path)
                && w.branch
                    .as_deref()
                    .is_some_and(|b| b.starts_with(LIVE_PREFIX))
        });
        if ours.is_some() {
            let busy = ctx
                .runs
                .lock()
                .unwrap()
                .contains_key(&path.to_string_lossy().into_owned());
            let clean = git(&path, &["status", "--porcelain"])
                .await
                .is_ok_and(|s| s.trim().is_empty());
            if clean && !busy {
                break (path, false);
            }
        } else if !path.exists() {
            break (path, true);
        }
        if n > 20 {
            return Err(worktree_failed(CloudError::new(
                "GIT_FAILED",
                format!(
                    "{} and the ones after it are in use.",
                    parent.join(&name).display()
                ),
            )));
        }
    };
    let target = path.to_string_lossy().into_owned();
    if created {
        git(
            top,
            &[
                "worktree",
                "add",
                "--no-track",
                "-b",
                &branch,
                &target,
                &base,
            ],
        )
        .await
        .map_err(worktree_failed)?;
    } else {
        git(
            &path,
            &["checkout", "--no-track", "-q", "-b", &branch, &base],
        )
        .await
        .map_err(worktree_failed)?;
    }
    let base = (env.branch.clone(), base);
    ctx.store.update(|s| {
        let w = Workspace {
            mode: WorkspaceMode::Worktree,
            path: target.clone(),
            branch: branch.clone(),
            from_head: None,
            source: None,
            source_sha: None,
        };
        remember_worktree(s, &w, Start::Fresh, Some(base.clone()));
    });
    Ok(HandoffWorktree {
        path: target,
        branch,
        base: Some(BriefBase {
            branch: base.0,
            sha: base.1,
        }),
        created,
        merged_from: None,
        conflict: None,
    })
}

/// The branches of `live_worktree`: fix branches like the others (`iii-cloud/ready-`), one per hand-off.
const LIVE_PREFIX: &str = "iii-cloud/ready-live-";

/// The repository's default branch: the cloud's word, else what origin's HEAD points at.
pub async fn default_branch_of(top: &Path, known: Option<&str>) -> Option<String> {
    if let Some(k) = known.filter(|k| !k.is_empty()) {
        return Some(k.to_string());
    }
    git(
        top,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
    .ok()
    .map(|b| b.trim().trim_start_matches("origin/").to_string())
    .filter(|b| !b.is_empty())
}

/// How an environment gets a deploy: production by a pull request into its
/// branch; every other environment by an assisted deploy, which pushes the
/// checked commit to a branch only that environment follows (`own`: the branch
/// it moves to on its first deploy, when its current one is not its own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Way {
    PullRequest,
    /// `taken`: the branch it would push (`own`, else its own current one) is
    /// followed by another environment, so nothing may be pushed to it.
    Assisted {
        own: Option<String>,
        taken: bool,
    },
}

/// The branch an environment's assisted deploys push to.
pub fn own_branch(name: &str) -> String {
    format!("iii-cloud/{name}")
}

/// `others`: the branches the project's other environments follow. A branch
/// that is the default, shared, or whose default is unknown is never pushed:
/// the environment gets its own, and when another environment follows that one
/// too, nothing is pushed at all (`taken`). Mirrored by `deployWay` in `ui/src/model.ts`.
pub fn deploy_way(default: Option<&str>, env: &EnvironmentInfo, others: &[String]) -> Way {
    if env.production {
        return Way::PullRequest;
    }
    let own = own_branch(&env.name);
    let moves = env.branch != own
        && (default.is_none_or(|d| d == env.branch) || others.contains(&env.branch));
    let target = if moves { &own } else { &env.branch };
    Way::Assisted {
        taken: others.contains(target),
        own: moves.then_some(own),
    }
}

/// An environment that tracks a branch other than the default. Only the
/// worktree setup uses it, to start from the default branch while the
/// environment's own branch is not on origin yet.
pub fn tracks_other_branch(default: Option<&str>, env_branch: &str) -> bool {
    default.is_some_and(|d| d != env_branch)
}

/// The workspace, and whether this is a fresh start (a new worktree, or a reused
/// one that began again from the base).
async fn prepare_worktree(
    ctx: &Ctx,
    top: &Path,
    env: &EnvironmentInfo,
    env_branches: &[String],
    default_branch: Option<&str>,
    request: &UseRequest,
    after: After<'_>,
) -> Res<(Workspace, Start)> {
    let cfg = ctx.config().await;
    let gh_bin = &cfg.gh_bin;
    let (ours, branches, held) = ctx.store.read(|s| {
        let held: Vec<String> = s.ready_fixes.iter().map(|h| h.branch.clone()).collect();
        (worktrees_made(s), branches_made(s), held)
    });
    // The branch of a ready fix that waits for the person is nobody else's.
    let is_held = |branch: &str| held.iter().any(|b| b == branch);
    let from_checkout = request.from == Some(UseFrom::Checkout);
    let source = request.source.as_deref();
    // Forget remote branches that are gone, so an earlier try's branch is not mistaken for this one's.
    let _ = git(top, &["fetch", "--prune", "origin"]).await;
    let default = default_branch_of(top, default_branch).await;
    let direct = default
        .as_deref()
        .filter(|d| tracks_other_branch(Some(d), &env.branch));
    // The fix branch starts from the environment's branch; an environment's own
    // branch that is not on origin yet starts from the default branch.
    let origin = match (git(top, &["fetch", "origin", &env.branch]).await, direct) {
        (Ok(_), _) => format!("origin/{}", env.branch),
        (Err(_), Some(d)) => {
            git(top, &["fetch", "origin", d]).await?;
            format!("origin/{d}")
        }
        (Err(e), None) => return Err(e),
    };
    // `from: checkout`: the person's HEAD, only read; the worktree takes it below.
    let from = match (from_checkout, source) {
        (false, _) => None,
        (true, Some(source)) => Some(source_commit(top, source).await?),
        (true, None) => Some(git(top, &["rev-parse", "HEAD"]).await?.trim().to_string()),
    };
    let dir_name = top
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repo".into());
    let wanted = top
        .parent()
        .unwrap_or(top)
        .join(format!("{dir_name}-iii-cloud"));
    // A worktree folder deleted by hand still holds its branch until pruned.
    let _ = git(top, &["worktree", "prune"]).await;
    let list = parse_worktrees(&git(top, &["worktree", "list", "--porcelain"]).await?);
    // A worktree this worker made (it recorded it, or it has its name); never one the person made.
    let named = |p: &Path| {
        let parent = top.parent().unwrap_or(top);
        [
            format!("{dir_name}-iii-cloud"),
            format!("{dir_name}-iii-cloud-{}", env.name),
        ]
        .iter()
        .any(|n| same_path(p, &parent.join(n)))
    };
    let made_here = |p: &Path| named(p) || ours.iter().any(|o| same_path(Path::new(o), p));
    let has = |r: String| async move {
        git(top, &["rev-parse", "--verify", "--quiet", &r])
            .await
            .is_ok()
    };
    let on = |branch: &str| {
        let mut on = list.iter().filter(|w| w.branch.as_deref() == Some(branch));
        on.next().map(|w| PathBuf::from(&w.path))
    };
    // The first of `<base>`, `<base>-2`, ... that is free here. A name some environment tracks is
    // that environment's; one out in the person's checkout, or in a folder this worker did not
    // make, is theirs.
    let first_free = |base: &str| {
        let taken = |branch: &String| {
            env_branches.contains(branch)
                || is_held(branch)
                || on(branch).is_some_and(|p| same_path(top, &p) || !made_here(&p))
        };
        let names = (2..).map(|n| format!("{base}-{n}"));
        std::iter::once(base.to_string())
            .chain(names)
            .find(|branch| !taken(branch))
            .expect("the names never end")
    };
    // A fix branch has this machine in its name: on GitHub, a colleague's is another one. A
    // worktree of ours on it is reused; left without a worktree (here or on origin), it holds the
    // agent's earlier work and is resumed.
    let base_name = format!("iii-cloud/ready-{}", env.name);
    let own = format!(
        "{base_name}-{}",
        ctx.store.update(crate::store::State::branch_part)
    );
    let mut mine = first_free(&own);
    let is_own = |branch: &str| {
        let number = branch.strip_prefix(&own);
        number.is_some_and(|n| {
            n.is_empty() || (n.strip_prefix('-')).is_some_and(|n| n.parse::<u32>().is_ok())
        }) && !env_branches.iter().any(|b| b == branch)
    };
    // The worktree stays on the number it went on to while an earlier fix waited, or was over, also
    // once that one's name is free again; and with its folder gone, so does the work left there.
    if on(&mine).is_none() {
        let numbered = list.iter().find_map(|w| {
            let branch = w.branch.as_deref()?;
            let path = Path::new(&w.path);
            let ours = path.exists() && !same_path(top, path) && made_here(path);
            (is_own(branch) && ours).then(|| branch.to_owned())
        });
        let last = ctx.store.read(|s| {
            let h = s.in_line(&env.id)?;
            Some(h.branch.clone()).filter(|b| is_own(b) && !is_held(b) && on(b).is_none())
        });
        if let Some(numbered) = numbered {
            mine = numbered;
        } else if let Some(last) = last
            && (has(format!("refs/heads/{last}")).await
                || has(format!("refs/remotes/origin/{last}")).await)
        {
            mine = last;
        }
    }
    let mine = mine;
    let mut branch = mine.clone();
    let mut found = match on(&mine) {
        Some(path) => Found::Worktree(path),
        None => {
            let local = has(format!("refs/heads/{mine}")).await;
            let remote = has(format!("refs/remotes/origin/{mine}")).await;
            match local || remote {
                true => Found::Branch { local, remote },
                false => Found::New,
            }
        }
    };
    // The names of before had no machine in them. Only what this worker has here is known to be
    // its own: the same name on origin may be a colleague's, and is never taken from there.
    if matches!(found, Found::New) {
        let before = first_free(&base_name);
        let made = || {
            let mut made = branches.iter().filter(|(_, b)| *b == before);
            made.any(|(path, _)| named(Path::new(path)))
        };
        if let Some(path) = on(&before) {
            (found, branch) = (Found::Worktree(path), before);
        } else if made() && has(format!("refs/heads/{before}")).await {
            let (local, remote) = (true, false);
            (found, branch) = (Found::Branch { local, remote }, before);
        }
    }
    // An older worker put a direct environment's worktree on the environment's
    // own branch: it moves to the fix branch with its commits and changes (the
    // local environment branch keeps them too).
    let older = match (&found, direct) {
        (Found::New, Some(_)) => list
            .iter()
            .filter(|w| w.branch.as_deref() == Some(env.branch.as_str()))
            .map(|w| PathBuf::from(&w.path))
            .find(|p| p.exists() && !same_path(top, p) && made_here(p)),
        _ => None,
    };
    // `<dir>-iii-cloud` may be the worktree of another environment (a
    // switch): this environment gets its own, named after it.
    let new_path = || {
        let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let wanted = if list
            .iter()
            .any(|w| w.branch.is_some() && canon(Path::new(&w.path)) == canon(&wanted))
        {
            wanted.with_file_name(format!("{dir_name}-iii-cloud-{}", env.name))
        } else {
            wanted.clone()
        };
        if wanted.exists() {
            return Err(CloudError::new(
                "WORKTREE_PATH_TAKEN",
                format!(
                    "{} exists and is not a worktree on {branch}.",
                    wanted.display()
                ),
            ));
        }
        Ok(wanted)
    };
    let add = |args: Vec<String>| async move {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git(top, &args).await.map(|_| ()).map_err(worktree_failed)
    };
    // A name that nobody has, here or on origin.
    let free = async || {
        let mut names = std::iter::once(own.clone()).chain((2..).map(|n| format!("{own}-{n}")));
        loop {
            let next = names.next().expect("the names never end");
            if !env_branches.contains(&next)
                && !has(format!("refs/heads/{next}")).await
                && !has(format!("refs/remotes/origin/{next}")).await
            {
                break next;
            }
        }
    };
    // The worktree went from a branch to a new one, over the commits of `of`.
    let went_on = |path: &Path, branch: &str, next: &str, of: &str| {
        let path = path.to_string_lossy();
        ctx.store.update(|s| {
            // The commits it goes on from are of this try, not of an earlier one.
            if let Some(at) = s.worktree_started.get(&format!("{path}\n{of}")).cloned() {
                s.worktree_started.insert(format!("{path}\n{next}"), at);
            }
            selection_follows(s, &path, branch, next);
        });
    };
    // The branch of a ready fix stays as it was checked: the work goes on from it on a branch of its own.
    let go_on = async |path: &Path, branch: String| -> Res<String> {
        let ready = after.ready == Some(branch.as_str()) || is_held(&branch);
        // What the environment has already, whoever merged it, waits for nobody.
        if !ready || is_ancestor(path, "HEAD", &origin).await? {
            return Ok(branch);
        }
        let next = free().await;
        git(path, &["checkout", "-q", "-b", &next])
            .await
            .map_err(worktree_failed)?;
        went_on(path, &branch, &next, &branch);
        Ok(next)
    };
    // What an earlier fix sent stays on its branch, with whatever anybody added there: the next one has
    // a branch of its own, so its push has nothing to replace and nothing to ask about.
    let renew = async |path: &Path, branch: &mut String| -> Res<Option<Start>> {
        let sent = format!("refs/remotes/origin/{branch}");
        // So does what an earlier fix committed and never sent.
        let fix = ctx.store.read(|s| {
            let mut all = s.handoffs.iter().filter(|h| h.environment_id == env.id);
            let of = all.find(|h| h.branch == *branch && after.anew)?;
            of.fix.clone()
        });
        let left = match &fix {
            Some(fix) => !crate::fix::adds_nothing(path, fix, &origin, "HEAD").await,
            None => false,
        };
        if !left && (!has(sent.clone()).await || is_ancestor(path, &sent, &origin).await?) {
            return Ok(None);
        }
        // From what the environment deploys, or from the fix that is ready and waits for the person.
        crate::kept::let_go(ctx, env).await;
        let ready = crate::kept::newest(ctx, &env.id).await;
        let next = free().await;
        let from = ready.as_ref().map_or(origin.as_str(), |(_, at)| at);
        let new = ["checkout", "-q", "--no-track", "-b", &next, from];
        let (start, of) = match (git(path, &new).await, &ready) {
            (Ok(_), None) => (Start::Fresh, None),
            (Ok(_), Some((of, _))) => (Start::Reused, Some(of.clone())),
            // Files that are not committed are in the way: they stay, and so does what is under them.
            (Err(_), _) => match git(path, &["checkout", "-q", "-b", &next]).await {
                Ok(_) => (Start::Reused, Some(branch.clone())),
                Err(_) => return Ok(None),
            },
        };
        went_on(path, branch, &next, of.as_deref().unwrap_or_default());
        *branch = next;
        Ok(Some(start))
    };
    // The branch a worktree that was there works on from here, and how it starts when it begins again.
    let settle = async |path: &Path, branch: String| -> Res<(String, Option<Start>)> {
        // Work a merged pull request already carried (a squash leaves its head off the base): start again, never merge it in.
        let reset = refresh_merged_worktree(gh_bin, top, path, &branch, &origin).await;
        let mut branch = own_name(ctx, path, branch, mine.clone(), &origin).await;
        if !reset {
            branch = go_on(path, branch).await?;
        }
        // Not while its agent still writes there.
        let live = ctx.store.read(|s| {
            let mut all = s.handoffs.iter().filter(|h| h.environment_id == env.id);
            let ended =
                |h: &Handoff| matches!(h.agent.state, AgentPhase::Done | AgentPhase::Stopped);
            all.any(|h| h.branch == branch && h.went_up.is_some() && ended(h))
        });
        let renewed = match reset || live || after.anew {
            true => renew(path, &mut branch).await?,
            false => None,
        };
        Ok((branch, renewed.or(reset.then_some(Start::Fresh))))
    };
    let (path, start) = match (found, older) {
        (Found::Worktree(path), _) => {
            let start;
            (branch, start) = settle(&path, branch).await?;
            (path, start.unwrap_or(Start::Reused))
        }
        (Found::New, Some(path)) => {
            git(&path, &["checkout", "-b", &branch])
                .await
                .map_err(worktree_failed)?;
            // Not a fresh start: its commits are the agent's work, not an earlier try's.
            (path, Start::Reused)
        }
        (Found::Branch { local, remote }, _) => {
            let path = new_path()?;
            let target = path.to_string_lossy().into_owned();
            let theirs = format!("origin/{branch}");
            if local {
                add(vec![
                    "worktree".into(),
                    "add".into(),
                    target,
                    branch.clone(),
                ])
                .await?;
                // Pushed from elsewhere since: the local branch catches up when it can.
                if remote {
                    let _ = git(&path, &["merge", "--ff-only", "-q", &theirs]).await;
                }
            } else {
                add(vec![
                    "worktree".into(),
                    "add".into(),
                    "-b".into(),
                    branch.clone(),
                    target,
                    theirs,
                ])
                .await?;
            }
            let start;
            (branch, start) = settle(&path, branch).await?;
            if start == Some(Start::Fresh) {
                (path, Start::Fresh)
            } else {
                catch_up(&path, &branch, &origin, &env.branch).await?;
                (path, Start::Resumed)
            }
        }
        (Found::New, None) => {
            let path = new_path()?;
            let target = path.to_string_lossy().into_owned();
            add(vec![
                "worktree".into(),
                "add".into(),
                "-b".into(),
                branch.clone(),
                target,
                origin.clone(),
            ])
            .await?;
            (path, Start::Fresh)
        }
    };
    // A new fix begins in code that has what failed. With nothing of its own the worktree is what the
    // environment has now; else it takes that in, and what is open or in conflict stays as it was: that
    // is its agent's to bring together.
    let mut start = start;
    if after.anew && start != Start::Fresh && !same_path(top, &path) {
        let forward = ["merge", "--ff-only", "-q", &origin];
        if is_ancestor(&path, "HEAD", &origin).await? {
            if git(&path, &forward).await.is_ok() {
                start = Start::Fresh;
            }
        } else if !is_ancestor(&path, &origin, "HEAD").await? {
            let message = format!("Merge {} into {branch}", env.branch);
            let _ = merge_commit(&path, &origin, &message).await;
        }
    }
    // Never in the person's own checkout, even when it sits on this branch.
    if let Some(head) = &from
        && !same_path(top, &path)
    {
        let label = match source {
            Some(s) => s.to_string(),
            None => checkout_branch(top).await,
        };
        // All or nothing: what the worktree was on before anything touches it.
        let before = snapshot(&path).await.ok();
        if let Err(e) = take_checkout(&path, head, &label, &origin, &env.branch).await {
            return Err(put_back(&path, before.as_ref(), true, e).await);
        }
    }
    let from_head = match from {
        Some(_) => Some(git(&path, &["rev-parse", "HEAD"]).await?.trim().to_string()),
        None => None,
    };
    // What the source pointed at when it was taken: "moved since" compares with it.
    let source_sha = from;
    Ok((
        Workspace {
            mode: WorkspaceMode::Worktree,
            path: path.to_string_lossy().into_owned(),
            branch,
            from_head,
            source: source.filter(|_| from_checkout).map(str::to_owned),
            source_sha,
        },
        start,
    ))
}

/// What is in use names the branch its worktree is on: it goes where the worktree went.
pub(crate) fn selection_follows(s: &mut crate::store::State, path: &str, from: &str, to: &str) {
    let copies = s.projects_in_use_mut().filter_map(|p| p.workspace.as_mut());
    for w in copies.filter(|w| w.path == path && w.branch == from) {
        w.branch = to.to_owned();
    }
}

/// How `prepare_worktree` got its worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// Made from the base now (or reset to it): an earlier try's commits are not this one's.
    Fresh,
    /// A worktree of ours that was there, with its work.
    Reused,
    /// A new worktree on a fix branch left from before: its commits are the agent's work.
    Resumed,
}

/// What the fix branch is here.
enum Found {
    Worktree(PathBuf),
    Branch { local: bool, remote: bool },
    New,
}

/// Begins the copy at `wt` again without `old`, commits of an earlier request: its branch goes back to `origin`
/// and takes the person's commits (`theirs`) and the ones made since. What it was stays on a branch beside it.
/// False, with the copy as it was, when it has work that is not committed, GitHub has that branch already, or
/// the rest does not come together without them.
pub(crate) async fn without(
    wt: &Path,
    branch: &str,
    origin: &str,
    theirs: &[String],
    old: &[String],
) -> bool {
    let clean = git(wt, &["status", "--porcelain"]).await;
    let sent = format!("refs/remotes/origin/{branch}");
    let sent = git(wt, &["rev-parse", "--verify", "--quiet", &sent]).await;
    let Ok(before) = git(wt, &["rev-parse", "HEAD"]).await else {
        return false;
    };
    let before = before.trim();
    if sent.is_ok() || !clean.is_ok_and(|s| s.trim().is_empty()) {
        return false;
    }
    let mut since = vec![
        "rev-list",
        "--reverse",
        "--no-merges",
        "HEAD",
        "--not",
        origin,
    ];
    since.extend(theirs.iter().chain(old).map(String::as_str));
    let Ok(since) = git(wt, &since).await else {
        return false;
    };
    let kept = format!("{branch}-before-{}", &before[..7.min(before.len())]);
    let back = ["checkout", "-q", "--no-track", "-B", branch, origin];
    if git(wt, &["branch", "-f", &kept, before]).await.is_err() || git(wt, &back).await.is_err() {
        return false;
    }
    let again = async {
        for commit in theirs {
            let has = is_ancestor(wt, commit, "HEAD").await?;
            if !has
                && git(wt, &["merge", "--ff-only", "-q", commit])
                    .await
                    .is_err()
            {
                let message = format!("Merge your commits into {branch}");
                if merge_commit(wt, commit, &message).await?.is_err() {
                    return Ok(false);
                }
            }
        }
        let since: Vec<&str> = since.split_whitespace().collect();
        if since.is_empty() {
            return Ok(true);
        }
        Ok(git(wt, &[&["cherry-pick"][..], &since].concat())
            .await
            .is_ok())
    };
    let done: Res<bool> = again.await;
    if !matches!(done, Ok(true)) {
        let _ = git(wt, &["cherry-pick", "--abort"]).await;
        let _ = git(wt, &["checkout", "-q", "-f", "-B", branch, before]).await;
        let _ = git(wt, &["branch", "-D", &kept]).await;
        return false;
    }
    true
}

/// Who works in the worktree at `path`, on `from`, is on `to` from here on.
fn now_on(s: &mut crate::store::State, path: &str, from: &str, to: &str) {
    selection_follows(s, path, from, to);
    for h in s.handoffs.iter_mut() {
        if h.workspace_path == path && h.branch == from {
            h.branch = to.to_owned();
        }
        let copy = h.fix.as_mut().and_then(|f| f.project.workspace.as_mut());
        if let Some(w) = copy.filter(|w| w.path == path && w.branch == from) {
            w.branch = to.to_owned();
        }
    }
}

/// The branch this worker took the copy of a hand-off to since, for what the person has now. None: the copy is
/// where the hand-off left it, or somebody else took it elsewhere.
pub(crate) async fn taken_to(ctx: &Ctx, h: &Handoff) -> Option<String> {
    let path = &h.workspace_path;
    if path.is_empty() || !h.branch.starts_with(FIX_PREFIX) {
        return None;
    }
    let head = git(Path::new(path), &["rev-parse", "--abbrev-ref", "HEAD"]).await;
    let head = head.ok()?.trim().to_owned();
    let ours = ctx.store.read(|s| {
        let began = |branch: &str| s.worktree_started.get(&format!("{path}\n{branch}"));
        let mut shown = s.projects_in_use().filter_map(|p| p.workspace.as_ref());
        let kept = s.ready_fixes.iter().any(|k| k.branch == head);
        !kept
            && (shown.any(|w| w.path == *path && w.branch == head)
                || began(&head).is_some_and(|at| began(&h.branch).is_none_or(|was| at >= was)))
    });
    (ours && head != h.branch && head.starts_with(FIX_PREFIX)).then_some(head)
}

/// The agent of a hand-off works in its copy again, which is on another branch by now (`taken_to`): the hand-off
/// goes on there, where what it sends can go. What went live stays on the branch it went from.
pub(crate) async fn catches_up(ctx: &Ctx, h: Handoff) -> Handoff {
    let Some(branch) = taken_to(ctx, &h).await else {
        return h;
    };
    let at = git(Path::new(&h.workspace_path), &["rev-parse", "HEAD"]).await;
    let at = at.ok().map(|at| at.trim().to_owned());
    let now = ctx.store.update(|s| {
        now_on(s, &h.workspace_path, &h.branch, &branch);
        let x = s.handoffs.iter_mut().find(|x| x.id == h.id)?;
        if let Some(up) = &mut x.went_up {
            up.on = at;
        }
        Some(x.clone())
    });
    now.unwrap_or(h)
}

/// Gives a worktree on a name of before (`ready-<env>`, the same on every machine) this machine's
/// name, commits and all: a push to the old one would meet a colleague's. It keeps the old name only
/// while origin has unfinished work under it that is all here, since its pull request follows the
/// name. Answers the branch the worktree is on.
async fn own_name(ctx: &Ctx, wt: &Path, branch: String, mine: String, base: &str) -> String {
    if branch == mine {
        return branch;
    }
    let pushed = format!("refs/remotes/origin/{branch}");
    let all_here = is_ancestor(wt, &pushed, "HEAD").await.unwrap_or(false);
    let finished = is_ancestor(wt, &pushed, base).await.unwrap_or(false);
    if all_here && !finished {
        return branch;
    }
    if git(wt, &["branch", "-m", &mine]).await.is_err() {
        return branch;
    }
    // A plain `git push` would still go to the old name.
    let _ = git(wt, &["branch", "--unset-upstream"]).await;
    // Whoever works in this worktree is on the new name too.
    let path = wt.to_string_lossy().into_owned();
    ctx.store.update(|s| {
        if let Some(at) = s.worktree_started.remove(&format!("{path}\n{branch}")) {
            s.worktree_started.insert(format!("{path}\n{mine}"), at);
        }
        now_on(s, &path, &branch, &mine);
    });
    mine
}

/// The copy that a check of the person's is for takes what its environment has and it doesn't, by a commit of
/// git's own. False, with the copy as it was: it is their own folder, somebody works in it or has work there that
/// waits to go live, not all of it is committed, or the two conflict, which is an agent's to bring together.
pub(crate) async fn take_base(ctx: &Ctx, sel: &crate::check::Selected) -> bool {
    let wt = sel.workspace.as_path();
    let Ok(branch) = crate::check::fix_branch(sel).await else {
        return false;
    };
    let path = wt.to_string_lossy();
    let held = ctx.store.read(|s| {
        let mut here = s.handoffs.iter().chain(&s.ready_fixes);
        here.any(|h| {
            let waits = h.kind != HandoffKind::Ask && !crate::kept::is_live(h);
            h.workspace_path == path && (crate::fix::at_work(h) || h.branch == branch && waits)
        })
    });
    let running = ctx.runs.lock().unwrap().contains_key(&*path);
    let dirty = crate::snapshot::dirty_paths(ctx, wt).await;
    if held || running || same_path(&sel.checkout(), wt) || dirty.is_none_or(|p| !p.is_empty()) {
        return false;
    }
    if merging(wt).await {
        return false;
    }
    let gh_bin = ctx.config().await.gh_bin.clone();
    let origin = format!("origin/{}", sel.env.branch);
    if !refresh_merged_worktree(&gh_bin, &sel.checkout(), wt, &branch, &origin).await
        && let Err(e) = catch_up(wt, &branch, &origin, &sel.env.branch).await
    {
        tracing::info!(code = %e.code, "the copy did not take what its environment has");
        return false;
    }
    // The hand-off that is live there has no new work for it.
    let head = git(wt, &["rev-parse", "HEAD"]).await.unwrap_or_default();
    ctx.store.update(|s| {
        for h in s.handoffs.iter_mut().filter(|h| h.workspace_path == path) {
            if let Some(up) = &mut h.went_up {
                up.on = Some(head.trim().to_owned());
            }
        }
    });
    true
}

/// A resumed fix branch takes the environment's base (`origin`): reset to it
/// when the branch holds nothing beyond it (merged), else a fast-forward or a
/// merge commit. A conflict leaves the worktree as it was (`MERGE_CONFLICT`).
async fn catch_up(wt: &Path, branch: &str, origin: &str, env_branch: &str) -> Res<()> {
    if is_ancestor(wt, "HEAD", origin).await? {
        return git(wt, &["reset", "--hard", "-q", origin])
            .await
            .map(|_| ());
    }
    let message = format!("Merge {env_branch} into {branch}");
    match merge_commit(wt, origin, &message).await? {
        Ok(()) => Ok(()),
        Err(files) => Err(CloudError::new(
            "MERGE_CONFLICT",
            format!(
                "{branch} holds your agent's earlier work, and it conflicts with {env_branch}: your agent can run `git merge {origin}` in the worktree {} and resolve them. Conflicting files: {}.",
                wt.display(),
                files.join(", ")
            ),
        )),
    }
}

/// A merge commit of `what` in `wt`. A conflict aborts it and answers the
/// conflicting files; a merge git refused to begin is git's error.
async fn merge_commit(wt: &Path, what: &str, message: &str) -> Res<Result<(), Vec<String>>> {
    // The exit status, never git's words (any language): no identity, no merge commit.
    if !tool::run(
        "git",
        &["var", "GIT_COMMITTER_IDENT"],
        Some(wt),
        None,
        "TOOL_MISSING",
    )
    .await?
    .ok()
    {
        return Err(CloudError::new(
            "GIT_IDENTITY_MISSING",
            "Git here has no name and email, and the worktree needs a merge commit. Set them with git config --global user.name \"Your Name\" and git config --global user.email you@example.com, then retry.",
        ));
    }
    let Err(e) = git(
        wt,
        &["merge", "--no-ff", "--no-edit", "-q", "-m", message, what],
    )
    .await
    else {
        return Ok(Ok(()));
    };
    let files = git(wt, &["diff", "--name-only", "--diff-filter=U"])
        .await
        .unwrap_or_default();
    let files: Vec<String> = files
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    // There was no merge on entry: one now is this call's own.
    if merging(wt).await {
        let _ = git(wt, &["merge", "--abort"]).await;
    }
    // Refused before it began (changes in the way): git's own words.
    if files.is_empty() {
        return Err(e);
    }
    Ok(Err(files))
}

/// The newest commit of what the copy takes from the folder, when `commit` has it and the copy did not take it by
/// a `use`: an agent merged it there. "Moved since" is of commits that the checked one does not have (D-222).
pub(crate) async fn brought_in(
    ctx: &Ctx,
    sel: &crate::check::Selected,
    commit: &str,
) -> Option<String> {
    let copy = sel.workspace.to_string_lossy();
    let (source, took) = ctx.store.read(|s| {
        let took = s.worktree_source_sha.get(&*copy)?.clone();
        Some((s.worktree_source.get(&*copy).cloned(), took))
    })?;
    let folder = sel.checkout();
    let tip = match &source {
        Some(source) => source_commit(&folder, source).await.ok()?,
        None => git(&folder, &["rev-parse", "HEAD"]).await.ok()?,
    };
    let tip = tip.trim();
    let has = tip != took && crate::check::is_ancestor(&sel.workspace, tip, commit).await;
    has.then(|| tip.to_owned())
}

/// A branch `use {source}` names: local, else `origin/<name>` from origin's refs.
async fn source_commit(top: &Path, source: &str) -> Res<String> {
    let mut refs = vec![format!("refs/heads/{source}")];
    if source.starts_with("origin/") {
        refs.push(format!("refs/remotes/{source}"));
    }
    for r in refs {
        if let Ok(sha) = git(
            top,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{r}^{{commit}}"),
            ],
        )
        .await
        {
            return Ok(sha.trim().to_string());
        }
    }
    Err(CloudError::invalid(format!(
        "{source} is not a branch here: name one of checkout.branches"
    )))
}

/// Local branches and origin's, newest commit first, at most 30; a local
/// branch hides its origin twin. `ahead` counts what `origin/<env_branch>`
/// lacks. The refs as they are: no fetch.
pub async fn branches(dir: &Path, env_branch: &str) -> Vec<BranchRef> {
    let Ok(out) = git(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%1f%(objectname)%1f%(committerdate:iso-strict)",
            "refs/heads",
            "refs/remotes/origin",
        ],
    )
    .await
    else {
        return vec![];
    };
    let rows: Vec<(String, bool, &str, &str)> = out
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\x1f');
            let (r, sha, at) = (f.next()?, f.next()?, f.next()?);
            let (name, remote) = match r.strip_prefix("refs/heads/") {
                Some(n) => (n.to_string(), false),
                None => (r.strip_prefix("refs/remotes/")?.to_string(), true),
            };
            (name != "origin/HEAD").then_some((name, remote, sha, at))
        })
        .collect();
    let local: std::collections::HashSet<&str> =
        rows.iter().filter(|r| !r.1).map(|r| r.0.as_str()).collect();
    let base = format!("refs/remotes/origin/{env_branch}");
    let has_base = git(dir, &["rev-parse", "--verify", "--quiet", &base])
        .await
        .is_ok();
    let mut list = vec![];
    for (name, remote, sha, at) in rows
        .iter()
        .filter(|r| {
            !(r.1
                && r.0
                    .strip_prefix("origin/")
                    .is_some_and(|n| local.contains(n)))
        })
        .take(30)
    {
        let ahead = match has_base {
            true => git(dir, &["rev-list", "--count", &format!("{base}..{sha}")])
                .await
                .ok()
                .and_then(|n| n.trim().parse().ok()),
            false => None,
        };
        let short = match remote {
            true => name.strip_prefix("origin/").unwrap_or(name),
            false => name,
        };
        list.push(BranchRef {
            is_env_branch: short == env_branch,
            name: name.clone(),
            remote: *remote,
            sha: sha.to_string(),
            committed_at: at.to_string(),
            ahead,
        });
    }
    list
}

/// A reused worktree whose work was merged (a squash merge leaves its commits
/// off the base) starts again from the base, when it is clean.
pub fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

async fn refresh_merged_worktree(
    gh_bin: &str,
    top: &Path,
    wt: &Path,
    branch: &str,
    origin: &str,
) -> bool {
    // Never the person's own checkout, even when it sits on this branch.
    if same_path(top, wt) {
        return false;
    }
    let clean = git(wt, &["status", "--porcelain"])
        .await
        .is_ok_and(|s| s.trim().is_empty());
    let ahead = git(wt, &["rev-list", "--count", &format!("{origin}..HEAD")])
        .await
        .ok()
        .and_then(|n| n.trim().parse::<u32>().ok())
        .unwrap_or(0);
    if !clean || ahead == 0 {
        return false;
    }
    let Ok(head) = git(wt, &["rev-parse", "HEAD"]).await else {
        return false;
    };
    // Reset only when the merged pull request's head is exactly what this
    // worktree holds: local commits that were never pushed are never lost.
    if was_merged(gh_bin, top, branch, head.trim()).await {
        return git(wt, &["reset", "--hard", origin]).await.is_ok();
    }
    false
}

/// The pull requests of `branch` with exactly this head. None: `gh` does not say.
async fn pulls_at(
    gh_bin: &str,
    dir: &Path,
    branch: &str,
    head: &str,
    (state, fields): (&str, &str),
) -> Option<Vec<Value>> {
    let args = [
        "pr", "list", "--head", branch, "--state", state, "--json", fields, "--limit", "20",
    ];
    let out = tool::run(gh_bin, &args, Some(dir), None, "GH_FAILED").await;
    let out = out.ok().filter(|o| o.ok())?;
    let mut pulls: Vec<Value> = serde_json::from_str(&out.stdout).ok()?;
    pulls.retain(|p| p["headRefOid"] == head);
    Some(pulls)
}

/// A pull request of `branch` was merged with exactly this head. False when `gh` does not say.
pub(crate) async fn was_merged(gh_bin: &str, dir: &Path, branch: &str, head: &str) -> bool {
    merged_at(gh_bin, dir, branch, head).await == Some(true)
}

/// The same. None: `gh` does not say.
pub(crate) async fn merged_at(gh_bin: &str, dir: &Path, branch: &str, head: &str) -> Option<bool> {
    let what = ("merged", "number,headRefOid");
    let pulls = pulls_at(gh_bin, dir, branch, head, what).await?;
    Some(!pulls.is_empty())
}

/// The pull request of `branch` with exactly this head was merged or closed, and none is open with it.
/// False when `gh` does not say.
pub(crate) async fn was_closed(gh_bin: &str, dir: &Path, branch: &str, head: &str) -> bool {
    let what = ("all", "number,headRefOid,state");
    let pulls = pulls_at(gh_bin, dir, branch, head, what).await;
    let pulls = pulls.unwrap_or_default();
    let over = |p: &Value| p["state"] == "MERGED" || p["state"] == "CLOSED";
    !pulls.is_empty() && pulls.iter().all(over)
}

pub(crate) async fn is_ancestor(dir: &Path, a: &str, b: &str) -> Res<bool> {
    Ok(tool::run(
        "git",
        &["merge-base", "--is-ancestor", a, b],
        Some(dir),
        None,
        "TOOL_MISSING",
    )
    .await?
    .ok())
}

async fn checkout_branch(top: &Path) -> String {
    git(top, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .map(|b| b.trim().to_string())
        .unwrap_or_else(|_| "HEAD".into())
}

/// `from: checkout`: the worktree `wt` takes the person's `head` (the checkout's
/// HEAD, or the `source` branch, named `mine` in a merge) with what the environment has (`origin`), by fast-forward when it can, else by a merge
/// commit made in the worktree. The checkout is only read. A conflict leaves
/// the worktree as it was (`MERGE_CONFLICT`, the files in the message).
async fn take_checkout(
    wt: &Path,
    head: &str,
    mine: &str,
    origin: &str,
    env_branch: &str,
) -> Res<()> {
    // A merge someone started here and has not committed: never touched.
    if merging(wt).await {
        return Err(CloudError::new(
            "MERGE_IN_PROGRESS",
            format!(
                "Your agent started merging {mine} in {} and hasn't committed it; it can finish the merge (commit) and check again.",
                wt.display()
            ),
        ));
    }
    // A worktree that was there catches up with the environment when none of its own commits are in the way.
    let _ = git(wt, &["merge", "--ff-only", "-q", origin]).await;
    // Nothing of the person's that the environment lacks: the environment's head is the start.
    if is_ancestor(wt, head, origin).await?
        || git(wt, &["merge", "--ff-only", "-q", head]).await.is_ok()
    {
        return Ok(());
    }
    let message = format!("Merge {mine} into {env_branch} for the check");
    match merge_commit(wt, head, &message).await? {
        Ok(()) => Ok(()),
        Err(files) => Err(CloudError::new(
            "MERGE_CONFLICT",
            format!(
                "The commits of {mine} conflict with {env_branch}: your agent can merge {mine} in the worktree {} and resolve them. Conflicting files: {}.",
                wt.display(),
                files.join(", ")
            ),
        )),
    }
}

/// The worktree before the source is taken: its HEAD, its tracked changes as a stash
/// commit (`git stash create` moves nothing), and its untracked files.
struct Snapshot {
    head: String,
    branch: String,
    changes: Option<String>,
    /// The tracked changes could not be saved: a reset would lose them.
    unsaved: bool,
    untracked: std::collections::HashSet<String>,
}

async fn snapshot(wt: &Path) -> Res<Snapshot> {
    let head = git(wt, &["rev-parse", "HEAD"]).await?.trim().to_string();
    let branch = git(wt, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await?
        .trim()
        .to_string();
    let dirty = !git(wt, &["status", "--porcelain", "--untracked-files=no"])
        .await?
        .trim()
        .is_empty();
    let changes = match dirty {
        true => git(wt, &["stash", "create"])
            .await
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        false => None,
    };
    let untracked =
        nul_list(&git(wt, &["ls-files", "-z", "--others", "--exclude-standard"]).await?).collect();
    Ok(Snapshot {
        head,
        branch,
        unsaved: dirty && changes.is_none(),
        changes,
        untracked,
    })
}

/// Undo a take that failed half-way: the worktree's HEAD and tracked changes
/// as they were, and only the untracked files the take added go.
async fn restore(wt: &Path, before: &Snapshot) {
    // ponytail: without a saved copy of the agent's tracked changes (no git identity for `stash create`), the reset is skipped; a half-applied patch then stays.
    if !before.unsaved {
        let _ = git(wt, &["reset", "-q", "--hard", &before.head]).await;
        if let Some(changes) = &before.changes {
            let _ = git(wt, &["stash", "apply", "-q", changes]).await;
        }
    }
    let Ok(now) = git(wt, &["ls-files", "-z", "--others", "--exclude-standard"]).await else {
        return;
    };
    let added: Vec<String> = nul_list(&now)
        .filter(|f| !before.untracked.contains(f))
        .collect();
    if !added.is_empty() {
        let mut clean = vec!["--literal-pathspecs", "clean", "-fdq", "--"];
        clean.extend(added.iter().map(String::as_str));
        let _ = git(wt, &clean).await;
    }
}

/// Put the worktree back where `before` found it and hand `error` on. When it
/// cannot be put back, the error says so and names the worktree.
/// `only_if_moved`: leave it alone while HEAD and branch are where they were
/// (a refusal before anything changed, such as an agent's own merge in progress).
async fn put_back(
    wt: &Path,
    before: Option<&Snapshot>,
    only_if_moved: bool,
    error: CloudError,
) -> CloudError {
    let Some(before) = before else {
        return error;
    };
    let at = |wt: &Path| {
        let wt = wt.to_path_buf();
        async move {
            (
                git(&wt, &["rev-parse", "HEAD"]).await.ok(),
                git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]).await.ok(),
            )
        }
    };
    let (head, branch) = at(wt).await;
    let same = head.as_deref().map(str::trim) == Some(before.head.as_str())
        && branch.as_deref().map(str::trim) == Some(before.branch.as_str());
    if only_if_moved && same {
        return error;
    }
    restore(wt, before).await;
    let (head, branch) = at(wt).await;
    if head.as_deref().map(str::trim) == Some(before.head.as_str())
        && branch.as_deref().map(str::trim) == Some(before.branch.as_str())
    {
        return error;
    }
    CloudError::new(
        &error.code,
        format!(
            "{} The worktree {} could not be put back on {} ({}): look at it before using it.",
            error.message,
            wt.display(),
            before.branch,
            &before.head[..before.head.len().min(7)]
        ),
    )
}

/// A merge is in progress in `wt` (`MERGE_HEAD` is there).
pub(crate) async fn merging(wt: &Path) -> bool {
    git(wt, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])
        .await
        .is_ok()
}

fn nul_list(out: &str) -> impl Iterator<Item = String> + '_ {
    out.split('\0').filter(|f| !f.is_empty()).map(str::to_owned)
}

/// Hide the run's own files in `info/exclude` (shared with the checkout).
async fn exclude_run_files(top: &Path) -> Res<()> {
    let rel = git(top, &["rev-parse", "--git-path", "info/exclude"]).await?;
    let file = top.join(rel.trim());
    let current = match bounded::plain(&file, bounded::WRITTEN) {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(CloudError::new("GIT_FAILED", e.to_string())),
    };
    let mut add = String::new();
    for pattern in [
        ".iii/",
        "*.iii-cloud-run.yaml",
        "*.iii-cloud-run.lock",
        // Config files the run's compose writes next to the manifest (config/iii-cloud-run-*.yaml).
        "iii-cloud-run-*.yaml",
        ".env",
    ] {
        if !current.lines().any(|l| l == pattern) {
            add.push_str(pattern);
            add.push('\n');
        }
    }
    if add.is_empty() {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| CloudError::new("GIT_FAILED", e.to_string()))?;
    }
    let sep = if current.is_empty() || current.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::write(&file, format!("{current}{sep}{add}"))
        .map_err(|e| CloudError::new("GIT_FAILED", e.to_string()))
}

/// The run patterns `exclude_run_files` adds that only iii-cloud uses. `.iii/` and `.env` stay: they may be the
/// person's own, and a `.env` must never show up to be committed.
const RUN_EXCLUDES: [&str; 3] = [
    "*.iii-cloud-run.yaml",
    "*.iii-cloud-run.lock",
    "iii-cloud-run-*.yaml",
];

/// The folders in the records that `which` holds for. It is asked with the records let go: it reads the disk, and
/// everything here waits for them.
fn known_folders(ctx: &Ctx, which: impl Fn(&Path) -> bool) -> std::collections::HashSet<String> {
    let mut all = ctx.store.read(crate::store::State::folders);
    all.retain(|p| which(Path::new(p)));
    all
}

/// `iii-cloud::project::forget`: take a project off this machine; only what is in iii cloud stays. Its row on Home
/// goes, with the worker's records of its environments (choices, checks, hand-offs, runs, plans), the worktrees this
/// worker made of the folder, its `iii-cloud/` branches and the run patterns in `info/exclude`. The person's
/// checkout stays. Without `confirm` nothing goes: the answer says what would, unsaved work included. The project in
/// use goes too (it may be the only one): nothing is selected afterwards, and Home starts over.
pub async fn forget(ctx: &Arc<Ctx>, request: ProjectForget) -> Res<ProjectForgotten> {
    let top = PathBuf::from(&request.path);
    let cp = request.cloud_project_id.as_str();
    let known = known_folders(ctx, |p| same_path(p, &top));
    let (row, shared, recorded) = ctx.store.read(|s| {
        let here = |p: &str| known.contains(p);
        (
            s.recent_projects
                .iter()
                .find(|r| here(&r.path) && r.cloud_project_id == cp)
                .cloned(),
            // The folder is another cloud project's too: its worktrees and branches may be that one's.
            s.recent_projects
                .iter()
                .any(|r| here(&r.path) && r.cloud_project_id != cp)
                || s.projects_in_use()
                    .any(|p| here(&p.path) && p.cloud_project.as_ref().is_none_or(|c| c.id != cp)),
            worktrees_made(s),
        )
    });
    let Some(row) = row else {
        return Ok(ProjectForgotten::default());
    };
    let mut envs: std::collections::BTreeSet<String> = row.environment_id.iter().cloned().collect();
    if let Some(team) = &row.team_id
        && let Ok(list) = read_environments(ctx, team, cp).await
    {
        envs.extend(list.into_iter().map(|e| e.id));
    }

    // The folder's own part: none when another project shares it or it is gone.
    let folder = !shared && top.is_dir();
    if folder {
        let _ = git(&top, &["worktree", "prune"]).await;
    }
    let list = match folder {
        true => git(&top, &["worktree", "list", "--porcelain"])
            .await
            .map(|o| parse_worktrees(&o))
            .unwrap_or_default(),
        false => vec![],
    };
    let dir_name = top
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // A folder this worker makes beside the checkout: `<dir>-iii-cloud`, `<dir>-iii-cloud-<env>`.
    let named = |p: &Path| {
        p.parent()
            .zip(top.parent())
            .is_some_and(|(a, b)| same_path(a, b))
            && p.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                n == format!("{dir_name}-iii-cloud")
                    || n.starts_with(&format!("{dir_name}-iii-cloud-"))
            })
    };
    let (made, kept): (Vec<_>, Vec<_>) = list.into_iter().partition(|w| {
        let p = Path::new(&w.path);
        !same_path(p, &top) && (named(p) || recorded.iter().any(|o| same_path(Path::new(o), p)))
    });
    let branches: Vec<String> = match folder {
        true => git(
            &top,
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/iii-cloud/",
            ],
        )
        .await
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        // Never the branch of a worktree that stays (the person's checkout, or one they made).
        .filter(|b| !kept.iter().any(|w| w.branch.as_deref() == Some(b.as_str())))
        .collect(),
        false => vec![],
    };
    let unpushed = |b: String| {
        let top = top.clone();
        async move {
            git(&top, &["rev-list", "--count", &b, "--not", "--remotes"])
                .await
                .ok()
                .and_then(|n| n.trim().parse::<usize>().ok())
                .unwrap_or(0)
        }
    };
    let mut unsaved = vec![];
    for w in &made {
        let files = git(Path::new(&w.path), &["status", "--porcelain"])
            .await
            .map(|o| o.lines().count())
            .unwrap_or(0);
        let commits = match &w.branch {
            Some(b) if branches.contains(b) => unpushed(b.clone()).await,
            _ => 0,
        };
        if files + commits > 0 {
            unsaved.push(UnsavedWork {
                place: w.path.clone(),
                files,
                commits,
            });
        }
    }
    for b in &branches {
        if made.iter().any(|w| w.branch.as_ref() == Some(b)) {
            continue;
        }
        let commits = unpushed(b.clone()).await;
        if commits > 0 {
            unsaved.push(UnsavedWork {
                place: b.clone(),
                files: 0,
                commits,
            });
        }
    }
    let working: Vec<String> = ctx.store.read(|s| {
        s.handoffs
            .iter()
            .filter(|h| envs.contains(&h.environment_id) && h.agent.session_id.is_some())
            // Still running or about to (it is observing): one waiting for the person has nothing
            // to stop, but a call that waits for their OK is in the middle of a turn.
            .filter(|h| {
                h.agent.approval.is_some()
                    || !matches!(
                        h.agent.state,
                        AgentPhase::WaitingForYou | AgentPhase::Done | AgentPhase::Stopped
                    )
            })
            .map(|h| h.id.clone())
            .collect()
    });
    let mut out = ProjectForgotten {
        removed: false,
        worktrees: made.iter().map(|w| w.path.clone()).collect(),
        branches: branches.clone(),
        unsaved,
        agent_working: !working.is_empty(),
    };
    if request.confirm != Some(true) {
        return Ok(out);
    }

    // What waits must not begin as the agent stops.
    ctx.store
        .update(|s| s.fix_queue.retain(|q| !envs.contains(&q.environment_id)));
    // The agent first: it must not write into a worktree being deleted.
    for id in working {
        let _ = crate::handoff::stop(ctx, HandoffStopRequest { id, waiting: None }).await;
    }
    // Then the local runs going in its folders (a run's slot is its folder), whose teardown (containers, ports,
    // set-aside files) ends before the worktrees go. ponytail: one 30 s deadline for all, so the page's call (60 s)
    // gets the answer; a teardown slower than that ends after the cleanup.
    let going: Vec<_> = ctx
        .runs
        .lock()
        .unwrap()
        .iter()
        .filter(|(slot, _)| {
            let slot = Path::new(slot.as_str());
            (folder && same_path(slot, &top))
                || made.iter().any(|w| same_path(Path::new(&w.path), slot))
        })
        .map(|(_, a)| {
            let _ = a.cancel.send(true);
            a.done.clone()
        })
        .collect();
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    for mut done in going {
        let _ = tokio::time::timeout_at(until, done.wait_for(|d| *d)).await;
    }
    for w in &made {
        git(&top, &["worktree", "remove", "--force", &w.path])
            .await
            .map_err(worktree_failed)?;
    }
    if !branches.is_empty() {
        let mut args = vec!["branch", "-D"];
        args.extend(branches.iter().map(String::as_str));
        git(&top, &args).await?;
    }
    if folder && let Ok(rel) = git(&top, &["rev-parse", "--git-path", "info/exclude"]).await {
        let file = top.join(rel.trim());
        if let Ok(text) = bounded::text(&file, bounded::WRITTEN) {
            let left: String = text
                .lines()
                .filter(|l| !RUN_EXCLUDES.contains(l))
                .map(|l| format!("{l}\n"))
                .collect();
            if left != text {
                let _ = std::fs::write(&file, left);
            }
        }
    }

    // The records: by environment, by check, and by folder (only when the folder is this project's alone).
    let here = known_folders(ctx, |p| same_path(p, &top));
    let ours = known_folders(ctx, |p| {
        !shared
            && (same_path(p, &top)
                || named(p)
                || made.iter().any(|w| same_path(Path::new(&w.path), p)))
    });
    let ours = |p: &str| ours.contains(p);
    let (runs, checks, in_use) = ctx.store.update(|s| {
        s.recent_projects
            .retain(|r| !(here.contains(&r.path) && r.cloud_project_id == cp));
        let (gone, kept): (Vec<Check>, Vec<Check>) = std::mem::take(&mut s.checks)
            .into_iter()
            .partition(|c| envs.contains(&c.environment_id));
        s.checks = kept;
        let checks: Vec<String> = gone.iter().map(|c| c.id.clone()).collect();
        let runs: Vec<String> = gone
            .iter()
            .filter_map(|c| c.run.as_ref())
            .map(|r| r.id.clone())
            .collect();
        s.check_sources.retain(|k, _| !checks.contains(k));
        s.run_keys.retain(|k, _| !runs.contains(k));
        s.merges.retain(|m| !checks.contains(&m.check_id));
        for all in [&mut s.handoffs, &mut s.ready_fixes] {
            all.retain(|h| !envs.contains(&h.environment_id) && !ours(&h.workspace_path));
        }
        s.pulls_left.retain(|p| !envs.contains(&p.environment_id));
        s.skipped_values.retain(|k, _| !envs.contains(k));
        s.auto_filled.retain(|k, _| !envs.contains(k));
        s.skipped_problems.retain(|k, _| !envs.contains(k));
        s.override_choices.retain(|k, _| !envs.contains(k));
        s.env_switched.retain(|k, _| !envs.contains(k));
        s.secrets.retain(|r| !envs.contains(&r.environment_id));
        s.dismissed_alerts
            .retain(|a| !envs.iter().any(|e| a.contains(e.as_str())));
        let origins: Vec<String> = s
            .deploy_origins
            .iter()
            .filter(|(_, o)| o.cloud_project_id.as_deref() == Some(cp) && here.contains(&o.path))
            .map(|(id, _)| id.clone())
            .collect();
        s.deploy_origins.retain(|id, _| !origins.contains(id));
        s.worker_deploys.retain(|id| !origins.contains(id));
        s.worktree_started
            .retain(|k, _| !ours(k.split('\n').next().unwrap_or_default()));
        s.worktree_base.retain(|k, _| !ours(k));
        s.worktree_from_head.retain(|k, _| !ours(k));
        s.worktree_source.retain(|k, _| !ours(k));
        s.worktree_source_sha.retain(|k, _| !ours(k));
        s.run_wrote.retain(|k, _| !ours(k));
        s.run_unrecorded.retain(|k| !ours(k));
        // The project in use, as it is now (a `use` may have landed meanwhile): nothing is selected any more, and
        // what the page showed for it goes with it. So does what a screen had of it.
        let is_it = |p: &Project| {
            here.contains(&p.path) && p.cloud_project.as_ref().is_some_and(|c| c.id == cp)
        };
        let screens = s.on_screen.len();
        (s.on_screen).retain(|_, kept| !kept.project.as_ref().is_some_and(is_it));
        let on_a_screen = s.on_screen.len() < screens;
        let in_use = s.project.as_ref().is_some_and(is_it);
        if in_use {
            s.project = None;
            s.check = None;
            s.pr = None;
            s.pr_error = None;
            s.variables.clear();
            s.deploys.retain(|d| !envs.contains(&d.environment_id));
            s.project_deleted = false;
            s.environment_deleted = false;
        }
        (runs, checks, in_use || on_a_screen)
    });
    if in_use {
        ctx.emit(
            EventKind::Project,
            "current",
            true,
            "no project in use".to_string(),
            &None::<Project>,
        );
    }
    let data = ctx.config().await.data_path();
    for id in runs {
        let _ = std::fs::remove_dir_all(data.join("runs").join(id));
    }
    for id in checks {
        let _ = std::fs::remove_file(crate::deploy::plan_file(ctx, &id));
    }
    // Its environments are watched no more.
    crate::alerts::reconcile(ctx);
    ctx.forget_pipes();
    out.removed = true;
    Ok(out)
}
