//! Where a new worktree's branch starts: the newest commit the remote has of
//! the base branch, or the local one.

use std::time::Duration;

use super::git::{At, QUICK, git, git_for, hold_for};
use super::setup::{Setup, cancelled};
use crate::fs::error::FsError;

/// A remote that does not answer by then is treated as unreachable.
pub const FETCH_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq, Eq)]
pub struct Start {
    /// What `git worktree add` gets: a commit, or the name as it was given.
    pub rev: String,
    /// The ref it stands for, such as `origin/main`.
    pub name: String,
    pub commit: String,
    /// Something the person should know about this start, in one sentence.
    pub note: Option<String>,
    pub remote: Remote,
}

/// What became of asking the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remote {
    /// This is its newest commit.
    Fetched,
    /// It could not be asked, or does not have the branch.
    Missed,
    /// Nobody asked: not wanted, or there is none.
    NotAsked,
}

struct Tracking {
    remote: String,
    branch: String,
}

/// What asking the remote for a branch gave.
enum Fetched {
    Start(Start),
    /// Why there is none, as the beginning of a sentence.
    Missed(String),
}

/// The branch `origin/HEAD` names (`origin/<name>` while there is no local
/// one), or the first local one of `init.defaultBranch`, `main` and `master`.
/// Never just what is checked out: that can be any side branch.
pub async fn default_branch(repo: At<'_>) -> Result<Option<String>, FsError> {
    const REMOTE_HEAD: &str = "refs/remotes/origin/HEAD";
    let args = ["symbolic-ref", "--quiet", "--short", REMOTE_HEAD];
    let head = git(repo, &args, QUICK).await?;
    if let Some(remote) = head.line()
        && let Some(name) = remote.strip_prefix("origin/")
        && exists(repo, &format!("refs/remotes/{remote}")).await?
    {
        let local = exists(repo, &format!("refs/heads/{name}")).await?;
        return Ok(Some(if local { name } else { remote }.to_string()));
    }
    let init = git(repo, &["config", "init.defaultBranch"], QUICK).await?;
    let names = [init.line(), Some("main"), Some("master")];
    for name in names.into_iter().flatten() {
        if exists(repo, &format!("refs/heads/{name}")).await? {
            return Ok(Some(name.to_string()));
        }
    }
    Ok(None)
}

pub async fn exists(repo: At<'_>, full_ref: &str) -> Result<bool, FsError> {
    let out = git(repo, &["show-ref", "--verify", "--quiet", full_ref], QUICK).await?;
    out.yes()
}

pub async fn commit_of(repo: At<'_>, rev: &str) -> Result<Option<String>, FsError> {
    let spec = format!("{rev}^{{commit}}");
    let args = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &spec,
    ];
    let out = git(repo, &args, QUICK).await?;
    Ok(out.yes()?.then(|| out.stdout.trim().to_string()))
}

/// The remote branch `name` stands for: the one a local branch tracks, the
/// same name on `origin`, or `<remote>/<branch>` spelled out. `None` for a
/// tag, a commit, an expression such as `origin/main~2`, or a branch that
/// tracks another local one.
async fn tracking(repo: At<'_>, name: &str) -> Result<Option<Tracking>, FsError> {
    let remotes = git(repo, &["remote"], QUICK).await?.stdout;
    if exists(repo, &format!("refs/heads/{name}")).await? {
        let key = |what: &str| format!("branch.{name}.{what}");
        let remote = git(repo, &["config", &key("remote")], QUICK).await?;
        let merge = git(repo, &["config", &key("merge")], QUICK).await?;
        return Ok(match (remote.line(), merge.line()) {
            (Some("."), _) => None,
            (Some(remote), Some(merge)) if remotes.lines().any(|r| r == remote) => {
                merge.strip_prefix("refs/heads/").map(|branch| Tracking {
                    remote: remote.to_string(),
                    branch: branch.to_string(),
                })
            }
            _ => remotes.lines().any(|r| r == "origin").then(|| Tracking {
                remote: "origin".to_string(),
                branch: name.to_string(),
            }),
        });
    }
    let full = format!("refs/heads/{name}");
    if !git(repo, &["check-ref-format", &full], QUICK)
        .await?
        .yes()?
    {
        return Ok(None);
    }
    // Remote names may hold slashes, so the longest one that fits wins.
    let spelled_out = remotes
        .lines()
        .filter_map(|remote| {
            let branch = name.strip_prefix(remote)?.strip_prefix('/')?;
            (!branch.is_empty()).then(|| Tracking {
                remote: remote.to_string(),
                branch: branch.to_string(),
            })
        })
        .max_by_key(|t| t.remote.len());
    if spelled_out.is_some() || commit_of(repo, name).await?.is_some() {
        return Ok(spelled_out);
    }
    // Nothing here has this name: a branch only the remote has.
    Ok(remotes.lines().any(|r| r == "origin").then(|| Tracking {
        remote: "origin".to_string(),
        branch: name.to_string(),
    }))
}

/// The start of a new branch. With `from_remote`, the base branch is fetched
/// first and the remote's commit is used. When it starts from what is known
/// here instead, the note says why.
pub async fn resolve(
    repo: At<'_>,
    base: Option<&str>,
    from_remote: bool,
    setup: Option<&Setup>,
) -> Result<Start, FsError> {
    let known = match base {
        Some(base) => Some(base.to_string()),
        None => default_branch(repo).await?,
    };
    let mut missed = None;
    if from_remote && known.is_none() && git(repo, &["remote"], QUICK).await?.line().is_some() {
        missed = Some("No default branch is known here".to_string());
    }
    let name = known.unwrap_or_else(|| "HEAD".into());
    if name.starts_with('-') {
        return Err(FsError::new("S210", format!("{name} is not a commit")));
    }
    if from_remote && let Some(tracking) = tracking(repo, &name).await? {
        match fetched(repo, &name, &tracking, setup).await? {
            Fetched::Start(start) => return Ok(start),
            Fetched::Missed(why) => missed = Some(why),
        }
    }
    // Not fetched, a branch only the remote has goes by its name there.
    for name in [name.clone(), format!("origin/{name}")] {
        if let Some(commit) = commit_of(repo, &name).await? {
            let remote = match missed {
                Some(_) => Remote::Missed,
                None => Remote::NotAsked,
            };
            let note =
                missed.map(|why| format!("{why}, so this starts from {name} as it is here."));
            return Ok(Start {
                rev: name.clone(),
                name,
                commit,
                note,
                remote,
            });
        }
    }
    Err(match (base, missed) {
        (Some(_), Some(why)) => {
            FsError::new("S210", format!("{name} is not a commit here. {why}."))
        }
        (Some(_), None) => FsError::new("S210", format!("{name} is not a commit")),
        (None, _) => FsError::new("S223", "the repository has no commit yet"),
    })
}

async fn fetched(
    repo: At<'_>,
    name: &str,
    on: &Tracking,
    setup: Option<&Setup>,
) -> Result<Fetched, FsError> {
    let Tracking { remote, branch } = on;
    let tracking_ref = format!("refs/remotes/{remote}/{branch}");
    let refspec = format!("+refs/heads/{branch}:{tracking_ref}");
    let out = {
        // Chats started at once fetch the same branch, and one would trip
        // over the other's ref lock.
        let Some(_one_at_a_time) = hold_for(repo.dir, setup).await else {
            return Err(cancelled());
        };
        let args = ["fetch", "--quiet", "--no-tags", "--", remote, &refspec];
        git_for(repo, &args, FETCH_LIMIT, setup, None).await?
    };
    let reached = out.ok();
    // Gone on the remote: what is left of it here is old, the local branch counts.
    if !out.ok() && out.stderr.contains("couldn't find remote ref") {
        return Ok(Fetched::Missed(format!("{remote} has no branch {branch}")));
    }
    let Some(commit) = commit_of(repo, &tracking_ref).await? else {
        return Ok(Fetched::Missed(format!("Fetching from {remote} failed")));
    };
    let shown = format!("{remote}/{branch}");
    // Not git's own words: a remote's address can hold a password.
    let old = (!out.ok()).then(|| {
        format!(
            "Fetching from {remote} failed, so this starts from {shown} as it was last fetched."
        )
    });
    let left_out = unpushed(repo, name, &tracking_ref, &shown).await?;
    let notes: Vec<String> = [old, left_out].into_iter().flatten().collect();
    let note = (!notes.is_empty()).then(|| notes.join(" "));
    Ok(Fetched::Start(Start {
        rev: commit.clone(),
        name: shown,
        commit,
        note,
        remote: if reached {
            Remote::Fetched
        } else {
            Remote::Missed
        },
    }))
}

/// Commits of the local base branch the remote does not have stay out of the
/// new worktree; whoever made them should hear it.
async fn unpushed(
    repo: At<'_>,
    name: &str,
    tracking_ref: &str,
    shown: &str,
) -> Result<Option<String>, FsError> {
    let local = format!("refs/heads/{name}");
    if !exists(repo, &local).await? {
        return Ok(None);
    }
    let range = format!("{tracking_ref}..{local}");
    let out = git(repo, &["rev-list", "--count", &range], QUICK).await?;
    Ok(match out.line() {
        None | Some("0") => None,
        Some("1") => Some(format!(
            "{name} has a commit here that is not in {shown}; the new worktree does not have it."
        )),
        Some(n) => Some(format!(
            "{name} has {n} commits here that are not in {shown}; the new worktree does not have them."
        )),
    })
}
