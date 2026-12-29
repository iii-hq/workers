//! What git knows of a repository's worktrees, and taking a branch back.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::git::{At, QUICK, git};
use super::mark::common_dir;
use super::named::Named;
use crate::config::ShellConfig;
use crate::fs::error::FsError;

/// One entry of `git worktree list`; the first is the main checkout.
pub struct Listed {
    pub path: PathBuf,
    /// `None` while HEAD is detached, also in the middle of a rebase.
    pub branch: Option<String>,
    /// The commit checked out there, `None` when there is none.
    pub head: Option<String>,
    pub locked: bool,
    pub folder_gone: bool,
}

pub fn refuse(message: impl Into<String>) -> FsError {
    FsError::new("S210", message)
}

/// This folder has no worktrees, whatever else is asked for: a caller that
/// only prefers one goes on in the folder itself.
pub fn cannot(message: impl Into<String>) -> FsError {
    FsError::new("S223", message)
}

pub async fn listed(cwd: At<'_>) -> Result<Vec<Listed>, FsError> {
    let out = git(cwd, &["worktree", "list", "--porcelain", "-z"], QUICK).await?;
    if out.code == Some(129) {
        return Err(cannot("worktrees need git 2.36 or newer"));
    }
    // Only this one means that there is none. A repository git refuses or
    // cannot read, or a link to one that has moved ("not a git repository:
    // <path>"), is one all the same.
    if out.stderr.contains("not a git repository (or any") {
        return Err(cannot(format!(
            "{} is not in a git repository",
            cwd.dir.display()
        )));
    }
    if !out.ok() {
        return Err(out.failure());
    }
    let entries = out
        .stdout
        .split("\0\0")
        .filter(|e| !e.trim_matches('\0').is_empty());
    Ok(entries
        .filter_map(|entry| {
            let fields: Vec<&str> = entry.split('\0').collect();
            let field = |name: &str| fields.iter().find_map(|f| f.strip_prefix(name));
            Some(Listed {
                path: PathBuf::from(field("worktree ")?),
                branch: field("branch refs/heads/").map(str::to_string),
                // All zeros where nothing is checked out.
                head: field("HEAD ")
                    .filter(|commit| commit.bytes().any(|b| b != b'0'))
                    .map(str::to_string),
                locked: fields
                    .iter()
                    .any(|f| *f == "locked" || f.starts_with("locked ")),
                folder_gone: fields.iter().any(|f| f.starts_with("prunable")),
            })
        })
        .collect())
}

/// A repository with its worktrees.
pub struct Repository {
    /// The main checkout, or a bare repository's own folder.
    pub main: PathBuf,
    /// The repository's own folder, which all its worktrees share.
    pub common: PathBuf,
    pub all: Vec<Listed>,
}

impl Repository {
    /// Only out of [`named`](super::named::named): every call that is given a
    /// path starts there.
    pub async fn of(named: Named, cfg: &ShellConfig) -> Result<Self, FsError> {
        let Named { main, all, .. } = named;
        let common = common_dir(At { dir: &main, cfg }).await?;
        Ok(Self { main, common, all })
    }
}

/// The worktree that has `branch` checked out.
pub async fn holder(repo: At<'_>, branch: &str) -> Result<Option<PathBuf>, FsError> {
    let all = listed(repo).await?;
    let has = |wt: &Listed| wt.branch.as_deref() == Some(branch);
    Ok(all.into_iter().find(has).map(|wt| wt.path))
}

/// Deletes `branch` with its settings, but only while it still is at `commit`
/// and no worktree has it checked out. Whether it did.
pub async fn drop_branch(repo: At<'_>, branch: &str, commit: &str) -> Result<bool, FsError> {
    if holder(repo, branch).await?.is_some() {
        return Ok(false);
    }
    let full = format!("refs/heads/{branch}");
    // Never the branch it leads to, should it be a symbolic one.
    let args = ["update-ref", "--no-deref", "-d", &full, commit];
    if !git(repo, &args, QUICK).await?.ok() {
        return Ok(false);
    }
    // The upstream it got when it starts from a remote branch.
    let section = format!("branch.{branch}");
    git(repo, &["config", "--remove-section", &section], QUICK).await?;
    Ok(true)
}

/// `path` without links, also when its last parts are not there (any more).
pub fn real(path: &Path) -> PathBuf {
    for dir in path.ancestors() {
        if let (Ok(found), Ok(rest)) = (dir.canonicalize(), path.strip_prefix(dir)) {
            // Joined with nothing it would end in a `/`: equal as a path, but
            // not as the text a name is made of.
            let whole = rest.as_os_str().is_empty();
            return if whole { found } else { found.join(rest) };
        }
    }
    path.to_path_buf()
}

/// Nothing is there. A path that cannot be looked at is not gone.
pub fn gone(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound)
}
