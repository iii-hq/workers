//! `shell::worktree::remove`, and what it shares with the clean-up.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::aside::{Aside, UNDER_WAY, bring_back, is_under_way};
use super::base::default_branch;
use super::create::allowed;
use super::elsewhere::{Known, Remotes};
use super::git::{At, QUICK, git, hold};
use super::list::{Listed, Repository, drop_branch, gone, listed, real, refuse};
use super::losses::{last_look, losses};
use super::mark::{self, Marked};
use super::running::running;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::functions::workspace::{WorkspaceValidateRequest, handle_validate};
use crate::pty::PtyManager;

pub const REMOVE_FN_ID: &str = "shell::worktree::remove";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveRequest {
    /// The worktree's own folder.
    pub path: String,
    /// Only say what would happen.
    #[serde(default)]
    pub dry_run: bool,
    /// Nobody works in it any more, says who asks. Only counts on a system that
    /// does not tell what runs in a folder (neither Linux nor macOS): there it
    /// stays without this.
    #[serde(default)]
    pub nobody_there: bool,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Removed {
    /// The worktree's folder.
    pub path: String,
    /// The branch that went with it. Left out when its branch stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

pub(super) enum Fate {
    Goes(Removed),
    /// Why, as a sentence that starts with "it".
    Stays(String),
}

/// What a removal goes by, besides the worktree itself.
pub struct Order<'a> {
    pub remotes: &'a Remotes,
    pub terminals: Option<&'a PtyManager>,
    /// See [`RemoveRequest::nobody_there`].
    pub nobody_there: bool,
    pub dry_run: bool,
}

/// With `terminals`, one that is open in the worktree keeps it.
pub async fn remove(
    req: RemoveRequest,
    cfg: Arc<ShellConfig>,
    terminals: Option<PtyManager>,
) -> Result<Removed, FsError> {
    let folder = real(Path::new(&req.path));
    let _one_at_a_time = hold(&folder).await;
    let request = WorkspaceValidateRequest { path: req.path };
    let from = match handle_validate(request, cfg.clone()).await {
        Ok(found) => PathBuf::from(found.path),
        Err(e) => main_beside(&folder, &cfg).await.ok_or(e)?,
    };
    let at = |dir| At { dir, cfg: &cfg };
    let repository = Repository::of(at(&from)).await?;
    let (wt, marked) = marked_at(&repository, &folder)?;
    let shown = folder.display();
    if !req.dry_run {
        set_right(&folder, &marked)?;
    } else if is_under_way(&marked.admin) {
        let why = format!("{shown} stays: {UNDER_WAY}");
        return Err(FsError::new("S224", why));
    }
    let (repo, all) = (at(&repository.main), &repository.all);
    let order = Order {
        remotes: &Remotes::default(),
        terminals: terminals.as_ref(),
        nobody_there: req.nobody_there,
        dry_run: req.dry_run,
    };
    match take_away(repo, all, wt, &marked, &order).await? {
        Fate::Goes(removed) => Ok(removed),
        Fate::Stays(why) => Err(FsError::new("S224", format!("{shown} stays: {why}"))),
    }
}

/// The worktree at `folder` (as [`real`] gives it), when `create` made it.
pub(super) fn marked_at<'a>(
    repository: &'a Repository,
    folder: &Path,
) -> Result<(&'a Listed, Marked), FsError> {
    let shown = folder.display();
    if real(&repository.main) == folder {
        return Err(refuse(format!(
            "{shown} is the repository's main checkout, not a worktree of it"
        )));
    }
    let mut all = repository.all.iter();
    let Some(wt) = all.find(|wt| real(&wt.path) == folder) else {
        return Err(refuse(format!("{shown} is not a worktree's own folder")));
    };
    let Some(marked) = mark::of(&repository.common, folder) else {
        return Err(refuse(format!(
            "{shown} was not made by this worker's shell::worktree::create; remove it with git worktree remove"
        )));
    };
    Ok((wt, marked))
}

/// The repository of a worktree whose folder is gone: `<repo>` or `<repo>.git`
/// beside `<repo>.<branch>`, when it still lists that folder.
async fn main_beside(folder: &Path, cfg: &Arc<ShellConfig>) -> Option<PathBuf> {
    if !folder.is_absolute() || !gone(folder) {
        return None;
    }
    let name = folder.file_name()?.to_str()?;
    // A name that starts with a dot has no `<repo>` before it.
    let dots = name.match_indices('.').map(|(dot, _)| dot);
    let dots: Vec<usize> = dots.filter(|dot| *dot > 0).collect();
    for dot in dots {
        for end in ["", ".git"] {
            let dir = folder.with_file_name(format!("{}{end}", &name[..dot]));
            let path = dir.to_string_lossy().into_owned();
            let request = WorkspaceValidateRequest { path };
            if handle_validate(request, cfg.clone()).await.is_ok()
                && let Ok(all) = listed(At { dir: &dir, cfg }).await
                && all.iter().any(|wt| real(&wt.path) == folder)
            {
                return Some(dir);
            }
        }
    }
    None
}

/// A worker that died while it removed this one left it aside.
pub(super) fn set_right(folder: &Path, marked: &Marked) -> Result<(), FsError> {
    match bring_back(folder, &marked.admin) {
        Ok(_) => Ok(()),
        Err(e) => Err(FsError::new(
            "S216",
            format!("it was being removed and could not go back: {e}"),
        )),
    }
}

/// Removes a worktree when nothing gets lost with it. The caller holds its
/// folder, set it right and read `all` and `marked` after that.
pub(super) async fn take_away(
    repo: At<'_>,
    all: &[Listed],
    wt: &Listed,
    marked: &Marked,
    order: &Order<'_>,
) -> Result<Fate, FsError> {
    allowed(&wt.path, repo.cfg)?;
    let folder = real(&wt.path);
    let remotes = Known::new(order.remotes, &marked.mark.remotes);
    let mut lost = losses(repo, all, wt, &marked.admin, &remotes).await?;
    lost.extend(running(&folder, &folder, order).await);
    let path = wt.path.to_string_lossy().into_owned();
    let mut branch = own_branch(repo, wt, marked).await?;
    if lost.is_empty() && !order.dry_run && !gone(&folder) {
        lost = delete(repo, wt, marked, order).await?;
    }
    if let Some((last, others)) = lost.split_last() {
        let why = match others {
            [] => last.clone(),
            others => format!("{} and {last}", others.join(", ")),
        };
        return Ok(Fate::Stays(format!("it {why}")));
    }
    if !order.dry_run {
        // The folder is gone by now, unless a server made it again: empty, or
        // git refuses. This takes git's entry away.
        let _ = std::fs::remove_dir(&folder);
        let out = git(repo, &["worktree", "remove", "--", &path], QUICK).await?;
        if !out.ok() {
            let detail = out.stderr.trim();
            return Err(FsError::new(
                "S216",
                format!("the folder of {path} is deleted, but git still lists it: {detail}"),
            ));
        }
        let dropped = match (&branch, &wt.head) {
            // A commit made since then keeps the branch.
            (Some(name), Some(tip)) => drop_branch(repo, name, tip).await.unwrap_or(false),
            _ => false,
        };
        if !dropped {
            branch = None;
        }
    }
    Ok(Fate::Goes(Removed { path, branch }))
}

/// Deletes the worktree's folder, unless something came into it since it was
/// looked at: then it stays, and this says what.
pub(super) async fn delete(
    repo: At<'_>,
    wt: &Listed,
    marked: &Marked,
    order: &Order<'_>,
) -> Result<Vec<String>, FsError> {
    let folder = real(&wt.path);
    let aside = match Aside::put(&folder, &marked.admin) {
        Ok(aside) => aside,
        Err(why) => return Ok(vec![why]),
    };
    let found = delete_unless(repo, wt, marked, order, &aside).await;
    if matches!(&found, Ok(lost) if lost.is_empty()) {
        aside
            .unlock()
            .map_err(|e| FsError::new("S216", format!("git's lock could not be taken off: {e}")))?;
    } else {
        aside.back()?;
    }
    found
}

async fn delete_unless(
    repo: At<'_>,
    wt: &Listed,
    marked: &Marked,
    order: &Order<'_>,
    aside: &Aside,
) -> Result<Vec<String>, FsError> {
    // Programs first: nobody new finds the folder, but one that is in it could
    // write something after the files were looked at, and end.
    let running = running(&real(&wt.path), &aside.place, order).await;
    let mut lost: Vec<String> = running.into_iter().collect();
    let remotes = Known::new(order.remotes, &marked.mark.remotes);
    lost.extend(last_look(repo, wt, &marked.admin, &aside.place, &remotes).await?);
    if lost.is_empty() {
        aside.delete().await?;
    }
    Ok(lost)
}

/// The branch the worker made for this worktree, while it still is the one
/// checked out there.
async fn own_branch(repo: At<'_>, wt: &Listed, marked: &Marked) -> Result<Option<String>, FsError> {
    let ours = Some(&marked.mark.branch);
    let goes = marked.mark.start.is_some()
        && wt.branch.as_ref() == ours
        && default_branch(repo).await?.as_ref() != ours;
    Ok(goes.then(|| marked.mark.branch.clone()))
}

#[cfg(test)]
#[path = "remove_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "kept_tests.rs"]
mod kept_tests;
