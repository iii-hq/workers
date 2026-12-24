//! `shell::worktree::remove`, and what it shares with the clean-up.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::base::default_branch;
use super::create::allowed;
use super::elsewhere::Remotes;
use super::git::{At, git, hold};
use super::ignored::ignored;
use super::list::{Listed, cannot, drop_branch, gone, listed, real, refuse};
use super::losses::losses;
use super::mark::{self, Marked};
use super::running::running;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::functions::workspace::{WorkspaceValidateRequest, handle_validate};
use crate::pty::PtyManager;

pub const REMOVE_FN_ID: &str = "shell::worktree::remove";

/// Deleting a large checkout with its build folders.
const REMOVE_LIMIT: Duration = Duration::from_secs(600);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RemoveRequest {
    /// The worktree's own folder.
    pub path: String,
    /// Only say what would happen. Remotes can be fetched for that.
    #[serde(default)]
    pub dry_run: bool,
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
pub(super) struct Order<'a> {
    pub remotes: &'a Remotes,
    pub terminals: Option<&'a PtyManager>,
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
    let all = listed(at(&from)).await?;
    let main = all
        .first()
        .ok_or_else(|| cannot(format!("{} is not in a git repository", from.display())))?;
    let shown = folder.display();
    if real(&main.path) == folder {
        return Err(refuse(format!(
            "{shown} is the repository's main checkout, not a worktree of it"
        )));
    }
    let Some(wt) = all.iter().find(|wt| real(&wt.path) == folder) else {
        return Err(refuse(format!("{shown} is not a worktree's own folder")));
    };
    let repo = at(&main.path);
    let Some(marked) = mark::of(&mark::common_dir(repo).await?, &folder) else {
        return Err(refuse(format!(
            "{shown} was not made by this worker's shell::worktree::create; remove it with git worktree remove"
        )));
    };
    let order = Order {
        remotes: &Remotes::default(),
        terminals: terminals.as_ref(),
        dry_run: req.dry_run,
    };
    match take_away(repo, &all, wt, &marked, &order).await? {
        Fate::Goes(removed) => Ok(removed),
        Fate::Stays(why) => Err(FsError::new("S224", format!("{shown} stays: {why}"))),
    }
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

/// Removes a worktree when nothing gets lost with it. The caller holds its
/// folder and read `all` and `marked` after that.
pub(super) async fn take_away(
    repo: At<'_>,
    all: &[Listed],
    wt: &Listed,
    marked: &Marked,
    order: &Order<'_>,
) -> Result<Fate, FsError> {
    allowed(&wt.path, repo.cfg)?;
    let folder = real(&wt.path);
    let mut lost = losses(repo, all, wt, &marked.admin, order.remotes).await?;
    lost.extend(running(&folder, order.terminals).await);
    if let Some((last, others)) = lost.split_last() {
        let why = match others {
            [] => last.clone(),
            others => format!("{} and {last}", others.join(", ")),
        };
        return Ok(Fate::Stays(format!("it {why}")));
    }
    let path = wt.path.to_string_lossy().into_owned();
    let mut branch = own_branch(repo, wt, marked).await?;
    if !order.dry_run {
        // Once more, as the checks above can take a while. Without --force git
        // does the same for all but these two.
        let worktree = At {
            dir: &wt.path,
            ..repo
        };
        let mut late = running(&folder, order.terminals).await;
        if late.is_none() && !gone(&wt.path) {
            late = ignored(worktree, repo.dir).await?;
        }
        if let Some(why) = late {
            return Ok(Fate::Stays(format!("it {why}")));
        }
        let args = [
            "--no-optional-locks",
            "-c",
            "status.showUntrackedFiles=normal",
            "worktree",
            "remove",
            "--",
            &path,
        ];
        let out = git(repo, &args, REMOVE_LIMIT).await?;
        if !out.ok() {
            let detail = out.stderr.trim();
            return Err(FsError::new(
                "S216",
                format!("git worktree remove failed: {detail}"),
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
