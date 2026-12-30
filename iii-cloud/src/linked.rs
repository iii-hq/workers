//! `iii-cloud::project::status`: which iii cloud projects some folders of this machine belong
//! to, and how the work in them compares with what is live. The control plane asks it for every
//! project of the machine, often, and for folders nobody selected on the page. So it only reads:
//! no record but whether there is any project here (`State::has_projects`), no event, no selection. A folder that git is slow in does not hold the others.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;

use crate::alerts::Place;
use crate::cloud::Req;
use crate::ctx::{Ctx, now};
use crate::error::{CloudError, Res};
use crate::tool::{self, git};
use crate::types::*;

/// Folders in one call, and projects of one folder.
const FOLDERS_MAX: usize = 20;
const PROJECTS_MAX: usize = 10;
/// Folders read at the same time.
const AT_ONCE: usize = 10;
/// What git may take in a folder. A `fetch` that needs longer goes on, for the next call.
const FOLDER_WAIT: Duration = Duration::from_secs(5);
/// How long what iii cloud said is kept. An event of an environment drops it before.
const CLOUD_TTL: Duration = Duration::from_secs(60);
/// How long a link is this machine's after the control plane last told it, which it does every minute.
const HERE_TTL: Duration = Duration::from_secs(600);
const VERSION_TTL: Duration = Duration::from_secs(300);
/// How long until a fetch or a question to GitHub that failed is tried again.
const RETRY: Duration = Duration::from_secs(600);
/// How far back a commit made here still says who made it.
const BORN_MS: i64 = 14 * 24 * 3_600_000;
const BORN_MAX: usize = 500;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An iii cloud project, as the board of its team has it.
#[derive(Clone)]
struct Seen {
    team: TeamRef,
    id: String,
    name: String,
    slug: String,
    /// `owner/name`, in lowercase.
    repository: Option<String>,
    environments: Vec<LinkedEnvironment>,
}

fn place(p: &Seen, e: &LinkedEnvironment) -> Place {
    Place {
        environment_id: e.id.clone(),
        cloud_project_id: Some(p.id.clone()),
        project: p.name.clone(),
        environment: e.name.clone(),
    }
}

/// What iii cloud last said to this account.
#[derive(Clone, Default)]
struct Read {
    projects: Vec<Seen>,
    read_at: Option<String>,
}

/// An answer that is asked for once, however many wait for it.
type Once = Arc<OnceCell<Option<String>>>;

/// In memory only.
#[derive(Default)]
pub struct Cache {
    /// The last answer, with the account it was given to.
    cloud: Mutex<Option<(String, Read)>>,
    /// Until when that answer is not asked for again; `None` when something changed.
    fresh: Mutex<Option<Instant>>,
    /// One reader of iii cloud at a time: the others take its answer.
    reading: tokio::sync::Mutex<()>,
    /// The manifests of a project's environments, by project, for a folder inside a repository.
    manifests: Mutex<HashMap<String, (Instant, Vec<String>)>>,
    version: Mutex<Option<(Instant, Option<String>)>>,
    /// The links of this machine, by the folder that was asked for and the project.
    here: Mutex<BTreeMap<(String, String), (Instant, LinkedHere)>>,
    /// Commits asked of `origin` and pull requests asked of GitHub, by what was asked.
    asked: Mutex<HashMap<String, (Instant, Once)>>,
}

impl Cache {
    /// Something changed in iii cloud, or in who asks: the next call reads it again.
    pub fn forget(&self) {
        *lock(&self.fresh) = None;
        lock(&self.manifests).clear();
    }

    /// The projects linked to the folders of this machine, once for each folder.
    pub fn here(&self) -> Vec<LinkedHere> {
        let mut out: Vec<LinkedHere> = vec![];
        for (at, link) in lock(&self.here).values() {
            if at.elapsed() < HERE_TTL && !out.contains(link) {
                out.push(link.clone());
            }
        }
        out
    }

    /// The environments of those projects with their team, as iii cloud last said them: the one that went live
    /// last first.
    pub(crate) fn environments(&self) -> Vec<(String, Place)> {
        self.each(|p, e| Some((p.team.id.clone(), place(p, e))))
    }

    /// The ones whose newest deployment failed, with its id and its number.
    pub(crate) fn failed(&self) -> Vec<(Place, String, u32)> {
        self.each(|p, e| {
            let failed = e.latest.as_ref().filter(|d| d.status == "failed")?;
            Some((place(p, e), failed.id.clone(), failed.number))
        })
    }

    fn each<T>(&self, of: impl Fn(&Seen, &LinkedEnvironment) -> Option<T>) -> Vec<T> {
        let here = self.here();
        let cloud = lock(&self.cloud);
        let all = cloud.iter().flat_map(|(_, read)| &read.projects);
        let linked = all.filter(|p| here.iter().any(|link| link.cloud_project_id == p.id));
        let mut out: Vec<_> = linked
            .flat_map(|p| p.environments.iter().map(move |e| (p, e)))
            .collect();
        out.sort_by_key(|(_, e)| {
            std::cmp::Reverse(e.current.as_ref().and_then(|live| live.finished_at.clone()))
        });
        out.into_iter().filter_map(|(p, e)| of(p, e)).collect()
    }

    /// What a folder is linked to now.
    fn keep(&self, folder: &FolderStatus, cloud: &[Seen], removed: &[String]) {
        let mut here = lock(&self.here);
        if folder.root.is_some() {
            here.retain(|(asked, _), _| *asked != folder.folder);
        }
        let repository = folder.repository.as_ref().map(|r| r.to_lowercase());
        for p in folder.projects.iter().filter(|p| !removed.contains(&p.id)) {
            let Some(seen) = cloud.iter().find(|s| s.id == p.id) else {
                continue;
            };
            let link = LinkedHere {
                path: folder.root.clone(),
                repository: folder.repository.clone(),
                cloud_project_id: p.id.clone(),
                cloud_project_name: p.name.clone(),
                cloud_project_slug: p.slug.clone(),
                team_id: p.team_id.clone(),
                team_name: seen.team.name.clone(),
                other_repository: seen.repository != repository,
            };
            // Without a root (git was slow, or there is no folder) what was known of it stays.
            let kept = here
                .entry((folder.folder.clone(), p.id.clone()))
                .or_insert((Instant::now(), link));
            kept.0 = Instant::now();
        }
    }
}

/// `iii --version` here, asked at most every five minutes.
pub async fn iii_version(ctx: &Ctx) -> Option<String> {
    if let Some((at, version)) = lock(&ctx.linked.version).clone()
        && at.elapsed() < VERSION_TTL
    {
        return version;
    }
    let version = crate::check::local_iii_version(&ctx.config().await.iii_bin).await;
    *lock(&ctx.linked.version) = Some((Instant::now(), version.clone()));
    version
}

/// `iii-cloud::project::status`.
pub async fn status(ctx: &Arc<Ctx>, request: ProjectStatusRequest) -> Res<ProjectStatus> {
    if request.folders.len() > FOLDERS_MAX {
        return Err(CloudError::invalid("at most 20 folders in one call"));
    }
    let told = compared(ctx, request.folders, &request.chosen, FOLDER_WAIT);
    let ((account, cloud, mut folders, fixes), iii_version) = tokio::join!(told, iii_version(ctx));
    for folder in &folders {
        ctx.linked.keep(folder, &cloud.projects, &request.removed);
    }
    // Signed out, or with iii cloud away, nobody says that they are gone: a push still goes live there.
    let has = !crate::heard::begins_in(ctx).is_empty();
    let is_known = has || account == AccountState::Connected;
    if is_known && ctx.store.read(|s| s.has_projects) != has {
        ctx.store.update(|s| s.has_projects = has);
    }
    crate::publish::hide_secrets(ctx, &mut folders);
    // What happens in them is told as it happens, as in the project the page has open.
    crate::alerts::reconcile(ctx);
    Ok(ProjectStatus {
        account,
        read_at: cloud.read_at,
        iii_version,
        folders,
        fixes,
    })
}

/// The projects of these folders with what is live and what is not, and every fix with the commits it takes: what the
/// screens show, and what a conversation says of the person's commits. `None`: iii cloud does not answer now.
pub(crate) async fn of_folders(
    ctx: &Arc<Ctx>,
    folders: Vec<String>,
    wait: Duration,
) -> Option<(Vec<FolderStatus>, Vec<FixStatus>)> {
    let (account, _, folders, fixes) = compared(ctx, folders, &[], wait).await;
    (account == AccountState::Connected).then_some((folders, fixes))
}

/// `wait`: how long a folder may take.
async fn compared(
    ctx: &Arc<Ctx>,
    folders: Vec<String>,
    chosen: &[String],
    wait: Duration,
) -> (AccountState, Read, Vec<FolderStatus>, Vec<FixStatus>) {
    let (account, cloud) = read_cloud(ctx).await;
    let mut fixes = crate::fix::list(ctx).await;
    let known = account == AccountState::Connected || cloud.read_at.is_some();
    let read =
        |folder, chosen| read_folder(ctx, folder, &cloud.projects, chosen, (known, wait), &fixes);
    let asked = folders.len();
    let also = of_ready(ctx, &fixes, &folders);
    let mut all: Vec<_> = folders
        .into_iter()
        .map(|folder| read(folder, chosen))
        .collect();
    all.extend(also.into_iter().map(|folder| read(folder, &[])));
    let mut folders: Vec<FolderStatus> = futures_util::stream::iter(all)
        .buffered(AT_ONCE)
        .collect()
        .await;
    for fix in fixes.iter_mut().filter(|f| f.state == FixState::Ready) {
        if is_going(fix) && is_up_already(&folders, fix).await {
            (fix.state, fix.why) = (FixState::Stopped, Some("already_live".into()));
        } else {
            (fix.commits, fix.leaves_out) = of_theirs(ctx, &folders, fix).await.unwrap_or_default();
        }
    }
    folders.truncate(asked);
    (account, cloud, folders, fixes)
}

/// The folders of what is ready, but the ones that were `asked` about: what it takes is read in its own, and one that
/// is not read would say that it takes nothing (D-274).
fn of_ready(ctx: &Ctx, fixes: &[FixStatus], asked: &[String]) -> BTreeSet<String> {
    let ready = fixes.iter().filter(|f| f.state == FixState::Ready);
    ctx.store.read(|s| {
        let all = s.handoffs.iter().chain(&s.ready_fixes);
        let all = all.filter(|h| ready.clone().any(|f| f.handoff_id == h.id));
        let folders = all.filter_map(|h| Some(&h.fix.as_ref()?.project.path));
        let folders = folders.filter(|folder| !asked.contains(folder));
        folders.cloned().collect()
    })
}

/// One iii cloud project, and every one of its repository.
pub struct Found {
    pub team: TeamRef,
    pub project: CloudProject,
    /// `owner/name`, in lowercase.
    pub repository: Option<String>,
    pub of_repository: Vec<CloudProjectInfo>,
}

/// The iii cloud project `id`, when the account of this machine sees it.
pub async fn find(ctx: &Arc<Ctx>, id: &str) -> Res<Found> {
    let mut found = None;
    // One made a moment ago is not in what was read before.
    for again in [false, true] {
        if again {
            ctx.linked.forget();
        }
        let (account, read) = read_cloud(ctx).await;
        if let Some(p) = read.projects.iter().find(|p| p.id == id) {
            found = Some((p.clone(), read.projects));
            break;
        }
        match account {
            AccountState::Connected => {}
            AccountState::SignedOut => return Err(CloudError::not_connected()),
            AccountState::ApiKey => {
                return Err(CloudError::new(
                    "NEEDS_BROWSER_SIGN_IN",
                    "An API key reads one environment. Sign in to iii cloud with the browser on this machine.",
                ));
            }
            AccountState::Unreachable => {
                return Err(CloudError::new(
                    "CLOUD_UNREACHABLE",
                    "iii cloud is unreachable: its projects could not be read from this machine.",
                ));
            }
            AccountState::Error => {
                return Err(CloudError::new(
                    "CLOUD_ERROR",
                    "iii cloud answered with an error when its projects were read. Try again in a moment.",
                ));
            }
        }
    }
    let (p, all) = found.ok_or_else(|| {
        CloudError::new(
            "NOT_FOUND",
            "The account signed in on this machine has no such project.",
        )
    })?;
    Ok(Found {
        of_repository: all
            .into_iter()
            .filter(|x| x.repository.is_some() && x.repository == p.repository)
            .map(info)
            .collect(),
        team: p.team,
        project: CloudProject {
            id: p.id,
            name: p.name,
            slug: p.slug,
            created_at: None,
            last_deployment_at: None,
        },
        repository: p.repository,
    })
}

fn info(p: Seen) -> CloudProjectInfo {
    CloudProjectInfo {
        id: p.id,
        name: p.name,
        slug: p.slug,
        team: TeamName {
            id: p.team.id,
            name: p.team.name,
        },
        environments: p
            .environments
            .into_iter()
            .map(|e| EnvironmentFull {
                id: e.id,
                name: e.name,
                branch: e.branch.unwrap_or_default(),
                manifest: None,
                production: e.production,
                head: None,
            })
            .collect(),
        created_at: None,
        last_deployment_at: None,
    }
}

// --- iii cloud -----------------------------------------------------------------------------

/// Every project of the account's teams. An iii cloud that does not answer leaves what it said
/// before, to the same account.
async fn read_cloud(ctx: &Arc<Ctx>) -> (AccountState, Read) {
    let conn = ctx.conn().await;
    if conn.status != ConnStatus::Connected {
        return (AccountState::SignedOut, Read::default());
    }
    if conn.method == Some(Method::ApiKey) {
        return (AccountState::ApiKey, Read::default());
    }
    let account = format!(
        "{}\n{}",
        conn.cloud_url,
        conn.user.as_ref().map_or("", |u| u.id.as_str())
    );
    let _one = ctx.linked.reading.lock().await;
    let kept = lock(&ctx.linked.cloud)
        .clone()
        .filter(|(whose, _)| *whose == account)
        .map(|(_, read)| read);
    if let Some(read) = &kept
        && lock(&ctx.linked.fresh).is_some_and(|until| Instant::now() < until)
    {
        return (AccountState::Connected, read.clone());
    }
    // Before the read: what changes during it is read by the next call.
    *lock(&ctx.linked.fresh) = Some(Instant::now() + CLOUD_TTL);
    match read_teams(ctx).await {
        Ok(projects) => {
            let read = Read {
                projects,
                read_at: Some(now()),
            };
            *lock(&ctx.linked.cloud) = Some((account, read.clone()));
            (AccountState::Connected, read)
        }
        Err(error) => {
            *lock(&ctx.linked.fresh) = None;
            let account = if ctx.conn().await.status != ConnStatus::Connected {
                AccountState::SignedOut
            } else if error.no_answer() {
                tracing::debug!(code = %error.code, "the projects of iii cloud were not read");
                AccountState::Unreachable
            } else {
                tracing::warn!(status = error.status, message = %error.message, "iii cloud refused to say its projects");
                AccountState::Error
            };
            (account, kept.unwrap_or_default())
        }
    }
}

async fn read_teams(ctx: &Arc<Ctx>) -> Res<Vec<Seen>> {
    let me = ctx.call(&Req::get("/me")).await?;
    let mut projects = vec![];
    for team in crate::project::teams_of(&me) {
        // The bars of requests are not read here: the shortest period is the lightest.
        let board = ctx
            .call(&Req::get(format!("/teams/{}/projects/summary", team.id)).query("period", "1h"))
            .await?;
        projects.extend(
            list(&board, "projects")
                .filter(|p| !crate::project::is_removed(p))
                .filter_map(|p| seen(&team, p)),
        );
    }
    Ok(projects)
}

fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}

fn text(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(str::to_owned)
}

fn seen(team: &TeamRef, p: &Value) -> Option<Seen> {
    Some(Seen {
        team: team.clone(),
        id: text(p, "id")?,
        name: text(p, "name")?,
        slug: text(p, "endpoint_slug").unwrap_or_default(),
        repository: text(&p["repository"], "full_name").map(|n| n.to_lowercase()),
        environments: list(p, "environments")
            .filter(|e| !crate::project::is_removed(e))
            .filter_map(environment)
            .collect(),
    })
}

/// iii cloud answers `down` of an environment that it has not looked at yet too, as of a moment before what
/// is live went live: that says nothing of it (D-205).
fn health(e: &Value) -> Option<String> {
    let at = |v: &Value| chrono::DateTime::parse_from_rfc3339(v.as_str()?).ok();
    let looked = at(&e["health"]["checked_at"]);
    let live = at(&e["current"]["finished_at"]);
    let before = looked.zip(live).is_some_and(|(looked, live)| looked < live);
    text(&e["health"], "status").filter(|status| status != "down" || !before)
}

fn environment(e: &Value) -> Option<LinkedEnvironment> {
    let number = |d: &Value| d["number"].as_u64().map(|n| n as u32);
    Some(LinkedEnvironment {
        id: text(e, "id")?,
        name: text(e, "name")?,
        production: e["production"].as_bool().unwrap_or(false),
        branch: text(e, "branch"),
        url: text(e, "url"),
        status: text(e, "status").unwrap_or_default(),
        health: health(e),
        needs: list(e, "needs")
            .filter_map(|n| {
                Some(EnvironmentNeed {
                    kind: text(n, "kind")?,
                    count: n["count"].as_u64()? as u32,
                })
            })
            .collect(),
        current: number(&e["current"]).and_then(|number| {
            let d = &e["current"];
            Some(LiveDeployment {
                id: text(d, "id")?,
                number,
                rollback: d["rollback_of"].is_string(),
                sha: text(&d["commit"], "sha"),
                finished_at: text(d, "finished_at"),
                pull_head: None,
                commits: vec![],
                brought: None,
                made: None,
            })
        }),
        latest: number(&e["latest"]).and_then(|number| {
            let d = &e["latest"];
            Some(NewestDeployment {
                id: text(d, "id")?,
                number,
                status: text(d, "status")?,
                // Where it failed, else the stage it is in.
                stage: text(&d["error"], "stage").or_else(|| {
                    list(d, "stages")
                        .find(|s| s["status"] == "in_progress")
                        .and_then(|s| text(s, "name"))
                }),
                sha: text(&d["commit"], "sha"),
            })
        }),
        not_live: None,
    })
}

// --- a folder ------------------------------------------------------------------------------

/// What git says of a folder, before iii cloud is looked at.
struct Local {
    root: PathBuf,
    repository: Option<String>,
    checkout: Option<CheckoutBrief>,
}

async fn local(folder: &str) -> Result<Local, NoProject> {
    let root =
        crate::project::toplevel(folder)
            .await
            .map_err(|_| match Path::new(folder).is_dir() {
                true => NoProject::NoGit,
                false => NoProject::NoFolder,
            })?;
    let origin = git(&root, &["config", "--get", "remote.origin.url"]).await;
    let head = crate::project::head_of(&root).await;
    Ok(Local {
        repository: origin
            .ok()
            .and_then(|url| crate::project::parse_remote(&url)),
        checkout: head.ok().map(|(branch, head)| CheckoutBrief {
            branch,
            head,
            changed: 0,
            unpushed: 0,
            counted_at: None,
        }),
        root,
    })
}

/// The files that are in no commit, and the commits that are only here. `None`: git did not say.
async fn count(root: &Path) -> Option<(u32, u32)> {
    let files = ["status", "--porcelain", "--untracked-files=all"];
    let files = git(root, &files).await.ok()?.lines().count();
    let commits = match git(root, &["rev-list", "--count", "@{u}..HEAD"]).await {
        Ok(commits) => commits,
        // Never sent, or its branch on GitHub is gone.
        Err(_) => {
            let args = ["rev-list", "--count", "HEAD", "--not", "--remotes=origin"];
            git(root, &args).await.ok()?
        }
    };
    Some((files as u32, commits.trim().parse().ok()?))
}

async fn read_folder(
    ctx: &Arc<Ctx>,
    folder: String,
    cloud: &[Seen],
    chosen: &[String],
    (known, wait): (bool, Duration),
    fixes: &[FixStatus],
) -> FolderStatus {
    let until = Instant::now() + wait;
    let mut out = FolderStatus {
        folder: folder.clone(),
        root: None,
        repository: None,
        why: None,
        checkout: None,
        projects: vec![],
        commits: vec![],
    };
    let found = within(until, local(&folder)).await;
    let local = match found {
        Some(Ok(local)) => {
            out.root = Some(local.root.to_string_lossy().into_owned());
            out.repository = local.repository.clone();
            out.checkout = local.checkout.clone();
            Some(local)
        }
        Some(Err(why)) => {
            out.why = Some(why);
            None
        }
        // Git did not answer: nothing is said of the folder, and no reason is made up.
        None => None,
    };
    // Beside the rest: git takes long to count a big folder, and nothing else of it waits for that.
    let counted = async {
        let of = local.as_ref().filter(|l| l.checkout.is_some())?;
        within(until, count(&of.root)).await.flatten()
    };
    let rest = async {
        out.projects = linked(ctx, &folder, local.as_ref(), cloud, chosen, until).await;
        if let Some(local) = &local {
            if let Some(commits) = within(until, born(&local.root)).await {
                out.commits = commits;
            }
            compare(ctx, local, cloud, &mut out, until, fixes).await;
            if out.projects.is_empty() {
                out.why = if local.checkout.is_none() {
                    Some(NoProject::NoCommits)
                } else if local.repository.is_none() {
                    Some(NoProject::NoGithub)
                } else {
                    known.then_some(NoProject::NotInIiiCloud)
                };
            }
        } else if !out.projects.is_empty() {
            out.why = None;
        }
    };
    let (counted, ()) = tokio::join!(counted, rest);
    if let (Some(checkout), Some((changed, unpushed))) = (&mut out.checkout, counted) {
        (checkout.changed, checkout.unpushed) = (changed, unpushed);
        checkout.counted_at = Some(chrono::Utc::now().timestamp_millis());
    }
    out
}

/// `None` when it is not over by `until`; what it started is stopped.
async fn within<T>(until: Instant, what: impl Future<Output = T>) -> Option<T> {
    tokio::time::timeout_at(until.into(), what).await.ok()
}

/// The folder's projects: the ones the person chose, then the ones they used from it, then every
/// one of its repository.
async fn linked(
    ctx: &Arc<Ctx>,
    folder: &str,
    local: Option<&Local>,
    cloud: &[Seen],
    chosen: &[String],
    until: Instant,
) -> Vec<LinkedProject> {
    let root = local.map_or(Path::new(folder), |l| l.root.as_path());
    let used: Vec<String> = ctx.store.read(|s| {
        s.recent_projects
            .iter()
            .filter(|r| crate::project::same_path(Path::new(&r.path), root))
            .map(|r| r.cloud_project_id.clone())
            .collect()
    });
    // A repository without a commit is not the code of any project yet.
    let with_code = local.filter(|l| l.checkout.is_some());
    let of_repository =
        match with_code.and_then(|l| Some((l, l.repository.as_ref()?.to_lowercase()))) {
            Some((local, repository)) => {
                let all: Vec<&Seen> = cloud
                    .iter()
                    .filter(|p| p.repository.as_ref() == Some(&repository))
                    .collect();
                in_folder(ctx, folder, &local.root, all, until).await
            }
            None => vec![],
        };
    let by_id = |ids: &[String]| -> Vec<&Seen> {
        ids.iter()
            .filter_map(|id| cloud.iter().find(|p| p.id == *id))
            .collect()
    };
    let mut out: Vec<LinkedProject> = vec![];
    for (how, projects) in [
        (LinkedHow::Chosen, by_id(chosen)),
        (LinkedHow::Used, by_id(&used)),
        (LinkedHow::Repository, of_repository),
    ] {
        for p in projects {
            if out.len() < PROJECTS_MAX && !out.iter().any(|o| o.id == p.id) {
                out.push(LinkedProject {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    team_id: p.team.id.clone(),
                    team_slug: p.team.slug.clone(),
                    slug: p.slug.clone(),
                    how,
                    environments: p.environments.clone(),
                });
            }
        }
    }
    out
}

/// Of the projects of one repository, the ones whose manifest is inside the folder or above it;
/// all of them when none is, and at the top of the repository.
async fn in_folder<'a>(
    ctx: &Arc<Ctx>,
    folder: &str,
    root: &Path,
    all: Vec<&'a Seen>,
    until: Instant,
) -> Vec<&'a Seen> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let Some(inside) = real(Path::new(folder))
        .strip_prefix(real(root))
        .ok()
        .map(Path::to_owned)
        .filter(|p| !p.as_os_str().is_empty())
    else {
        return all;
    };
    if all.len() < 2 {
        return all;
    }
    let mut near = vec![];
    for project in &all {
        // The board does not say where the manifests are; one that could not be read is kept.
        let there = match within(until, manifests(ctx, project)).await.flatten() {
            Some(manifests) => manifests.iter().any(|m| {
                let at = Path::new(m).parent().unwrap_or(Path::new(""));
                at.starts_with(&inside) || inside.starts_with(at)
            }),
            None => return all,
        };
        if there {
            near.push(*project);
        }
    }
    if near.is_empty() { all } else { near }
}

async fn manifests(ctx: &Arc<Ctx>, project: &Seen) -> Option<Vec<String>> {
    if let Some((at, manifests)) = lock(&ctx.linked.manifests).get(&project.id)
        && at.elapsed() < CLOUD_TTL
    {
        return Some(manifests.clone());
    }
    let read: Vec<String> = crate::project::read_environments(ctx, &project.team.id, &project.id)
        .await
        .ok()?
        .into_iter()
        .filter_map(|e| e.manifest)
        .collect();
    lock(&ctx.linked.manifests).insert(project.id.clone(), (Instant::now(), read.clone()));
    Some(read)
}

// --- against what is live --------------------------------------------------------------------

/// Fills what only the folder's git knows of each environment.
async fn compare(
    ctx: &Arc<Ctx>,
    local: &Local,
    cloud: &[Seen],
    out: &mut FolderStatus,
    until: Instant,
    fixes: &[FixStatus],
) {
    let born: HashSet<&str> = out.commits.iter().map(|c| c.sha.as_str()).collect();
    let oldest = out.commits.iter().map(|c| c.at).min().unwrap_or_default();
    let branch = local.checkout.as_ref().and_then(|c| c.branch.clone());
    for project in &mut out.projects {
        // `origin` has the commits of its own repository only.
        let repository = local
            .repository
            .as_ref()
            .filter(|r| {
                let theirs = cloud.iter().find(|p| p.id == project.id);
                theirs.and_then(|p| p.repository.as_ref()) == Some(&r.to_lowercase())
            })
            .cloned();
        let sent = sent_from(ctx, &local.root, project);
        for env in &mut project.environments {
            let follows = env.branch.is_some() && env.branch == branch;
            // Of commits an agent has ready for another environment, the ones that go.
            let mut going = fixes
                .iter()
                .filter(|f| is_going(f) && f.environment_id == env.id);
            let going = going.next().and_then(|f| f.commit.as_deref());
            let going = going.filter(|_| !env.production && !follows);
            let compared = env.production || follows || going.is_some() || sent.contains(&env.id);
            let Some((current, served)) = env
                .current
                .as_mut()
                .and_then(|c| c.sha.clone().map(|sha| (c, sha)))
            else {
                continue;
            };
            let have = have(ctx, local, &served, repository.is_some() && compared, until).await;
            if let Some(repository) = &repository
                && !born.contains(served.as_str())
            {
                // GitHub gets half of what is left, so the counts below keep the other half.
                let left = until.saturating_duration_since(Instant::now());
                let half = Instant::now() + left / 2;
                current.pull_head = pull_head(ctx, local, repository, &served, half).await;
            }
            if have {
                let squashed = match &current.pull_head {
                    Some(head) if self::have(ctx, local, head, false, until).await => Some(head),
                    _ => None,
                };
                let up = ctx
                    .store
                    .read(|s| crate::status::sent_as_another(s, &env.id));
                // The commits of a squash before that one are live too: what is live has all they changed (D-237).
                let same = async {
                    if local.checkout.is_none() || !compared {
                        return vec![];
                    }
                    crate::check::in_other_commits(&local.root, &served, "HEAD", &up).await
                };
                let same = within(until, same).await.unwrap_or_default();
                let live: Vec<&str> = [Some(&served), squashed]
                    .into_iter()
                    .flatten()
                    .chain(&same)
                    .map(String::as_str)
                    .collect();
                let last = async {
                    let args = ["log", "--format=%H%x1f%s", "-n", "10", &served];
                    git(&local.root, &args).await.unwrap_or_default()
                };
                let last = within(until, last).await.unwrap_or_default();
                current.commits = crate::check::commit_lines(&last);
                if compared && local.checkout.is_some() {
                    let not_live = async {
                        // The person's own: what the folder and the checked commit both have.
                        let mut tip = "HEAD".to_owned();
                        if let Some(commit) = going {
                            let up = ["merge-base", "--is-ancestor", commit, &served];
                            if git(&local.root, &up).await.is_err() {
                                tip = git(&local.root, &["merge-base", "HEAD", commit])
                                    .await
                                    .ok()?;
                            }
                        }
                        let branch = env.branch.as_deref();
                        not_live(&local.root, tip.trim(), &live, branch, &up).await
                    };
                    env.not_live = within(until, not_live).await.flatten();
                }
                if env.production {
                    current.made = within(until, made_here(&local.root, &live, &born, oldest))
                        .await
                        .flatten();
                }
                // The last, for it asks iii cloud: once for each deployment, whose answer stays the same.
                let key = format!("brought\n{}\n{}", local.root.display(), current.id);
                let (asks, root) = (ctx.clone(), local.root.clone());
                let (team, id) = (project.team_id.clone(), env.id.clone());
                let number = u64::from(current.number);
                let brought = once(ctx, key, until, async move {
                    let before = crate::brought::before(&asks, &team, &id, number).await?;
                    let all = crate::brought::commits(&root, &before, &served, &up).await?;
                    serde_json::to_string(&all).ok()
                });
                let brought = brought.await;
                current.brought = brought.and_then(|all| serde_json::from_str(&all).ok());
            }
        }
    }
}

/// Whether the folder has a commit, after a `fetch` of it when that is worth trying.
async fn have(ctx: &Arc<Ctx>, local: &Local, sha: &str, fetch: bool, until: Instant) -> bool {
    let commit = format!("{sha}^{{commit}}");
    let here = || async {
        let asked = async { git(&local.root, &["cat-file", "-e", &commit]).await.is_ok() };
        within(until, asked).await.unwrap_or(false)
    };
    if here().await {
        return true;
    }
    if !fetch || !is_sha(sha) {
        return false;
    }
    let (root, want) = (local.root.clone(), sha.to_owned());
    let key = format!("fetch\n{}\n{sha}", root.display());
    once(ctx, key, until, async move {
        tool::fetch_commit(&root, &want).await.ok().map(|_| want)
    })
    .await;
    here().await
}

/// A commit's name, and not an option or a ref that git would read as something else.
fn is_sha(text: &str) -> bool {
    text.len() >= 40 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Commits of the person's that an agent has ready, and that wait for their press.
fn is_going(fix: &FixStatus) -> bool {
    fix.state == FixState::Ready && fix.about == crate::fix::UNPUBLISHED
}

/// The environments of `project` that had a fix or a deployment from the folder at `root`: what stayed in it
/// is theirs to say too.
fn sent_from(ctx: &Ctx, root: &Path, project: &LinkedProject) -> HashSet<String> {
    let here = |path: &str| {
        let path = Path::new(path);
        path == root || path.canonicalize().is_ok_and(|p| p == root)
    };
    ctx.store.read(|s| {
        let fixes = s.handoffs.iter().chain(&s.ready_fixes).filter_map(|h| {
            let fix = h.fix.as_ref()?;
            here(&fix.project.path).then(|| h.environment_id.clone())
        });
        let mut sent: HashSet<String> = fixes.collect();
        let made = s.worker_deploys.iter();
        for from in made.filter_map(|id| s.deploy_origins.get(id)) {
            let theirs = from.cloud_project_id.as_ref() == Some(&project.id) && here(&from.path);
            let mut all = project.environments.iter();
            let env = all.find(|e| theirs && e.name == from.environment_name);
            sent.extend(env.map(|e| e.id.clone()));
        }
        sent
    })
}

/// The person's commits that go live with `fix`, and the ones that only their folder has and that stay behind.
async fn of_theirs(
    ctx: &Ctx,
    folders: &[FolderStatus],
    fix: &FixStatus,
) -> Option<(Vec<CommitLine>, Vec<CommitLine>)> {
    let mut all = folders.iter().flat_map(|f| &f.projects);
    let env = all.find_map(|p| p.environments.iter().find(|e| e.id == fix.environment_id))?;
    let commit = fix.commit.as_deref()?;
    let (copy, folder, tip, up) = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        let h = all.find(|h| h.id == fix.handoff_id)?;
        let project = &h.fix.as_ref()?.project;
        let source = project.workspace.as_ref().and_then(|w| w.source.clone());
        Some((
            h.workspace_path.clone(),
            project.path.clone(),
            source.unwrap_or_else(|| "HEAD".into()),
            crate::status::sent_as_another(s, &env.id),
        ))
    })?;
    let (copy, folder) = (Path::new(&copy), Path::new(&folder));
    let served = match &env.current {
        None => None,
        // Code that came with no commit: what is new over it is not known.
        Some(live) => Some(live.sha.as_deref()?),
    };
    let mut live: Vec<String> = served.map(str::to_owned).into_iter().collect();
    live.extend(env.current.as_ref().and_then(|c| c.pull_head.clone()));
    if let Some(served) = served {
        live.extend(crate::check::in_other_commits(copy, served, commit, &up).await);
    }
    // With nothing live all there is goes, and only the newest is news.
    let most = if live.is_empty() { 1 } else { 50 };
    // The fix of a failure is not named by them.
    let goes = match is_going(fix) {
        true => crate::check::theirs_in(ctx, copy, commit, &live, most).await?,
        false => vec![],
    };
    let branch = format!("origin/{}", env.branch.as_deref().unwrap_or("HEAD"));
    let on = [Some(&*branch), served, Some(commit)];
    let stays = crate::check::only_here(folder, &tip, &on, &up).await;
    let stays = crate::check::not_in_copy(copy, commit, stays.unwrap_or_default()).await;
    Some((goes, stays))
}

/// What `fix` has is live by another way: in another commit, or in one after it. Its own commit says so by
/// itself, in `current`.
async fn is_up_already(folders: &[FolderStatus], fix: &FixStatus) -> bool {
    let of = folders.iter().find_map(|f| {
        let mut all = f.projects.iter().flat_map(|p| &p.environments);
        let env = all.find(|e| e.id == fix.environment_id)?;
        Some((Path::new(f.root.as_ref()?), env.current.as_ref()?))
    });
    let (Some((root, live)), Some(commit)) = (of, &fix.commit) else {
        return false;
    };
    let Some(served) = live.sha.as_ref().filter(|sha| is_sha(sha)) else {
        return false;
    };
    if live.commits.iter().any(|c| c.sha == *commit) || live.pull_head.as_ref() == Some(commit) {
        return false;
    }
    let same = ["diff", "--quiet", served, commit];
    let within = ["merge-base", "--is-ancestor", commit, served];
    git(root, &same).await.is_ok() || git(root, &within).await.is_ok()
}

/// The deployment that serves what this ready work has, which got there by another way.
pub(crate) async fn serves_already(
    ctx: &Arc<Ctx>,
    folder: String,
    fix: &FixStatus,
    wait: Duration,
) -> Option<u64> {
    if !is_going(fix) {
        return None;
    }
    let (_, _, folders, _) = compared(ctx, vec![folder], &[], wait).await;
    if !is_up_already(&folders, fix).await {
        return None;
    }
    let mut all = folders.iter().flat_map(|f| &f.projects);
    let its = |p: &LinkedProject| {
        let env = p.environments.iter().find(|e| e.id == fix.environment_id)?;
        Some(u64::from(env.current.as_ref()?.number))
    };
    all.find_map(its)
}

/// `live` is the commit that is served and, after a squash, the head of its pull request. `sent`: as in
/// [`crate::check::in_other_commits`].
async fn not_live(
    root: &Path,
    tip: &str,
    live: &[&str],
    branch: Option<&str>,
    sent: &[(String, String)],
) -> Option<NotLive> {
    let count = |args: Vec<String>| async move {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git(root, &args).await.ok()?.trim().parse::<u32>().ok()
    };
    let mut behind = vec![tip.to_owned()];
    behind.extend(live.iter().map(|sha| format!("^{sha}")));
    let base = [&["rev-list".to_owned(), "--count".into()], &behind[..]].concat();
    let total = count(base.clone()).await?;
    let on_github = match branch {
        Some(branch) if total > 0 => {
            let branch = format!("refs/remotes/origin/{branch}");
            // A squash has them there as another commit (D-272).
            let mut there = crate::check::in_other_commits(root, &branch, tip, sent).await;
            there.push(branch);
            let not = there.iter().map(|has| format!("^{has}"));
            // Without the branch on origin, none of them is there.
            let away = count(base.into_iter().chain(not).collect()).await;
            total - away.unwrap_or(total).min(total)
        }
        _ => 0,
    };
    let mut log = vec!["log", "--format=%H%x1f%s", "-n", "50"];
    log.extend(behind.iter().map(String::as_str));
    Some(NotLive {
        served: live[0].to_owned(),
        count: total,
        on_github,
        commits: crate::check::commit_lines(&git(root, &log).await.unwrap_or_default()),
    })
}

/// Which of the commits made here are live, and which a branch or a worktree still has and are not.
async fn made_here(
    root: &Path,
    live: &[&str],
    born: &HashSet<&str>,
    oldest_ms: i64,
) -> Option<MadeHere> {
    let of_ours = |out: String| -> Vec<String> {
        out.lines()
            .filter(|sha| born.contains(sha))
            .map(str::to_owned)
            .collect()
    };
    if born.is_empty() {
        return Some(MadeHere::default());
    }
    // A day of slack: a rebase keeps no date of its own, and clocks move.
    let since = format!("--max-age={}", oldest_ms / 1_000 - 86_400);
    let there = [&["rev-list", &since], live].concat();
    let without: Vec<String> = live.iter().map(|sha| format!("^{sha}")).collect();
    let mut away = vec!["rev-list", "--all"];
    away.extend(without.iter().map(String::as_str));
    let (there, away) = tokio::join!(git(root, &there), git(root, &away));
    Some(MadeHere {
        live: of_ours(there.ok()?),
        not_live: of_ours(away.ok()?),
    })
}

/// The head of the pull request that brought a commit GitHub made, asked of GitHub once.
async fn pull_head(
    ctx: &Arc<Ctx>,
    local: &Local,
    repository: &str,
    sha: &str,
    until: Instant,
) -> Option<String> {
    if !is_sha(sha) {
        return None;
    }
    let gh = ctx.config().await.gh_bin.clone();
    let root = local.root.clone();
    let path = format!("repos/{repository}/commits/{sha}/pulls");
    let key = format!("pulls\n{repository}\n{sha}");
    let made = sha.to_owned();
    once(ctx, key, until, async move {
        let answer = tool::gh(&gh, &root, &["api", &path]).await.ok()?;
        let pulls: Value = serde_json::from_str(&answer).ok()?;
        // An answer without a pull request is an answer: it is not asked again.
        let head = pulls
            .as_array()?
            .iter()
            .find(|p| p["merge_commit_sha"] == made)
            .and_then(|p| text(&p["head"], "sha"));
        Some(head.unwrap_or_default())
    })
    .await
    .filter(|head| !head.is_empty())
}

/// Asks once for something slow and keeps the answer. Whoever does not get it by `until` leaves
/// without it, and the asking goes on for the next one. One that failed is asked again later.
async fn once(
    ctx: &Arc<Ctx>,
    key: String,
    until: Instant,
    ask: impl Future<Output = Option<String>> + Send + 'static,
) -> Option<String> {
    let cell: Once = {
        let mut asked = lock(&ctx.linked.asked);
        let failed = |(at, cell): &(Instant, Once)| {
            cell.get().is_some_and(Option::is_none) && at.elapsed() > RETRY
        };
        asked.retain(|_, one| !failed(one));
        match asked.get(&key) {
            Some((_, cell)) => cell.clone(),
            None => {
                let cell: Once = Arc::default();
                asked.insert(key, (Instant::now(), cell.clone()));
                let kept = cell.clone();
                tokio::spawn(async move { kept.get_or_init(|| ask).await.is_some() });
                cell
            }
        }
    };
    // Joins the asking that goes on; with none begun yet, this one waits for it all the same.
    within(until, async {
        while cell.get().is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        cell.get().cloned().flatten()
    })
    .await
    .flatten()
}

// --- the commits made here -------------------------------------------------------------------

/// The key the harness gives a session's folder (`workspace_key`).
fn folder_key(path: &Path) -> String {
    let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
    hex::encode(&digest[..8])
}

/// Whether a line of a reflog is of a commit that git made then, and not of a move to one that
/// was there: a fetch, a checkout, a reset or a fast-forward.
fn makes_a_commit(action: &str) -> bool {
    let word = action.split([':', ' ']).next().unwrap_or_default();
    ["commit", "cherry-pick", "revert", "am"].contains(&word)
        || ["(pick)", "(squash)", "(fixup)", "(reword)", "(continue)"]
            .iter()
            .any(|how| action.contains(how))
        || action.contains("Merge made by")
}

/// The commits of a reflog, newest first: `<old> <new> <who> <seconds> <zone>\t<action>` a line.
fn commits_in(reflog: &str, since_ms: i64, folder_key: &str) -> Vec<BornCommit> {
    reflog
        .lines()
        .rev()
        .map_while(|line| {
            let (head, action) = line.split_once('\t').unwrap_or((line, ""));
            let at = head.rsplit(' ').nth(1)?.parse::<i64>().ok()? * 1_000;
            (at >= since_ms).then_some((head, action, at))
        })
        .filter(|(_, action, _)| makes_a_commit(action))
        .filter_map(|(head, _, at)| {
            Some(BornCommit {
                sha: head.split(' ').nth(1).filter(|s| is_sha(s))?.to_owned(),
                at,
                folder_key: folder_key.to_owned(),
            })
        })
        .collect()
}

/// The commits made in any worktree of the repository, from each one's reflog. The files are
/// read: a repository may have dozens of worktrees, and this runs every minute.
/// ponytail: a repository with `reftable` refs has no such files, and says no commit; `git log -g`
/// in each worktree is the way for it.
async fn born(root: &Path) -> Vec<BornCommit> {
    let Ok(common) = git(root, &["rev-parse", "--git-common-dir"]).await else {
        return vec![];
    };
    let common = root.join(common.trim());
    let since = chrono::Utc::now().timestamp_millis() - BORN_MS;
    tokio::task::spawn_blocking(move || {
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        // The main worktree is the folder above `.git`; a bare repository has none.
        let mut logs: Vec<(PathBuf, PathBuf)> = real(&common)
            .parent()
            .filter(|_| common.ends_with(".git"))
            .map(|top| (common.join("logs/HEAD"), top.to_owned()))
            .into_iter()
            .collect();
        for entry in std::fs::read_dir(common.join("worktrees"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let dir = entry.path();
            if let Ok(dot_git) = std::fs::read_to_string(dir.join("gitdir"))
                && let Some(top) = Path::new(dot_git.trim()).parent()
            {
                logs.push((dir.join("logs/HEAD"), real(top)));
            }
        }
        let mut commits: Vec<BornCommit> = logs
            .iter()
            .filter_map(|(log, top)| Some((std::fs::read(log).ok()?, folder_key(top))))
            .flat_map(|(log, key)| commits_in(&String::from_utf8_lossy(&log), since, &key))
            .collect();
        commits.sort_by(|a, b| b.at.cmp(&a.at).then(a.sha.cmp(&b.sha)));
        let mut told = HashSet::new();
        commits.retain(|c| told.insert(c.sha.clone()));
        commits.truncate(BORN_MAX);
        commits
    })
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reflog_says_the_commits_made_here_and_not_the_ones_that_arrived() {
        let sha = |c: &str| c.repeat(40);
        let line = |new: &str, at: i64, action: &str| {
            format!("{} {} Ada <a@x> {at} -0300\t{action}", sha("0"), sha(new))
        };
        let log = [
            line("9", 10, "commit: too old"),
            line("a", 100, "commit (initial): first"),
            line("b", 101, "checkout: moving from main to x"),
            line("c", 102, "commit: Fix the (pick) button"),
            line("d", 103, "pull: Fast-forward"),
            line("e", 104, "merge x: Merge made by the 'ort' strategy."),
            line("f", 105, "rebase (pick): second"),
            line("1", 106, "rebase (finish): returning to refs/heads/x"),
            line("2", 107, "commit (amend): second"),
            line("3", 108, "reset: moving to HEAD~1"),
            line("4", 109, "cherry-pick: third"),
            line("5", 110, "clone: from github.com"),
        ]
        .join("\n");
        let found: Vec<String> = commits_in(&log, 100_000, "k")
            .into_iter()
            .map(|c| c.sha[..1].to_owned())
            .collect();
        assert_eq!(found, ["4", "2", "f", "e", "c", "a"]);
    }

    #[test]
    fn a_folder_has_the_key_the_harness_gives_it() {
        // The same as `harness::activity::record::folder_key`.
        assert_eq!(folder_key(Path::new("/home/a/work/app")).len(), 16);
        assert_eq!(
            folder_key(Path::new("/")),
            hex::encode(&Sha256::digest(b"/")[..8])
        );
    }
}
