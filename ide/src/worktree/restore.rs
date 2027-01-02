//! `shell::worktree::restore`: a worktree whose folder is gone, made again in
//! the same place and on its branch, so that its chat can go on.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;

use super::aside::{Back, Filling, bring_back};
use super::base::{self, Remote, Start};
use super::beside::repositories_beside;
use super::create::{CHECKOUT_LIMIT, CreateResponse, add, allowed, folder_for, post_checkout};
use super::elsewhere;
use super::fast_checkout::CheckoutCache;
use super::git::{At, QUICK, git, hold};
use super::hooks::hooks_of;
use super::kept;
use super::list::{cannot, gone, holder, real, refuse};
use super::mark::{self, Mark};
use super::named::{Named, named};
use super::unfinished::{begin_filling, end_filling};
use crate::config::ShellConfig;
use crate::fs::error::FsError;

pub const RESTORE_FN_ID: &str = "shell::worktree::restore";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RestoreRequest {
    /// The worktree's folder, or one that was inside it.
    pub path: String,
    /// Only say what would happen.
    #[serde(default)]
    pub dry_run: bool,
}

/// What the worktree is made of again.
enum Source {
    /// Git still lists it, with what was staged there: only its folder was
    /// deleted, by hand. Git's own folder for it.
    Entry(PathBuf),
    Branch,
    /// The branch went with the worktree. The commit it was at.
    Commit(String),
}

struct Lost {
    main: PathBuf,
    branch: String,
    from: Source,
}

/// The highest folder of `path` that is not there: the worktree's own, when it
/// was beside its repository.
fn first_gone(path: &Path) -> Option<PathBuf> {
    let missing = path.ancestors().take_while(|dir| gone(dir));
    missing.last().map(Path::to_path_buf)
}

fn answer(folder: &Path, asked: &Path, branch: String, created: bool) -> CreateResponse {
    // The subfolder that was asked for, unless the branch has none like it.
    let inside = asked.canonicalize().ok();
    let inside = inside.filter(|dir| dir.is_dir() && dir.starts_with(folder));
    CreateResponse {
        path: folder.to_string_lossy().into_owned(),
        folder: inside
            .unwrap_or_else(|| folder.to_path_buf())
            .to_string_lossy()
            .into_owned(),
        branch,
        created,
        base: None,
        commit: None,
        note: None,
        disk: None,
    }
}

pub async fn restore(
    req: RestoreRequest,
    cfg: Arc<ShellConfig>,
    cache: Option<Arc<CheckoutCache>>,
) -> Result<CreateResponse, FsError> {
    let path = Path::new(&req.path);
    if !path.is_absolute() {
        return Err(refuse(format!("{} is not an absolute path", req.path)));
    }
    let asked = real(path);
    let shown = asked.display();
    let Some(folder) = first_gone(&asked) else {
        return Err(refuse(format!("{shown} is there")));
    };
    allowed(&folder, &cfg)?;
    let _one_at_a_time = hold(&folder).await;
    let mut repositories = Vec::new();
    if gone(&folder) {
        repositories = repositories_beside(&folder, &cfg).await;
    } else {
        // Somebody else brought it back while this waited.
        repositories.push(named(&folder.to_string_lossy(), &cfg).await?);
    }
    let lost = match entry(&repositories, &folder, &cfg).await? {
        Some(Entry::Back(branch)) => return Ok(answer(&folder, &asked, branch, false)),
        Some(Entry::Lost(lost)) => Some(lost),
        None => branch_of(&repositories, &folder, &cfg).await?,
    };
    let Some(Lost { main, branch, from }) = lost else {
        return Err(cannot(format!(
            "{shown} is not a worktree that can be made again"
        )));
    };
    if req.dry_run {
        return Ok(answer(&folder, &asked, branch, true));
    }
    let repo = At {
        dir: &main,
        cfg: &cfg,
    };
    // As for a new one: without them no remote is asked later.
    let remotes = elsewhere::digests(repo).await.unwrap_or_default();
    let (start, note) = match from {
        Source::Entry(admin) => (None, refill(repo, &folder, &admin).await?),
        Source::Branch => {
            let note = add(repo, repo, &folder, &branch, None, cache.as_deref(), None)
                .await?
                .hook_note;
            mark::write(
                At {
                    dir: &folder,
                    cfg: &cfg,
                },
                &Mark::new(branch.clone(), None, remotes),
            )
            .await;
            (None, note)
        }
        Source::Commit(commit) => {
            let start = Start {
                rev: commit.clone(),
                name: branch.clone(),
                commit: commit.clone(),
                note: None,
                remote: Remote::NotAsked,
            };
            let note = add(
                repo,
                repo,
                &folder,
                &branch,
                Some(&start),
                cache.as_deref(),
                None,
            )
            .await?
            .hook_note;
            // The branch is this worker's again, so it may go with the worktree.
            let made = Mark::new(branch.clone(), Some(commit.clone()), remotes);
            mark::write(
                At {
                    dir: &folder,
                    cfg: &cfg,
                },
                &made,
            )
            .await;
            (Some(commit), note)
        }
    };
    let at = At {
        dir: &folder,
        cfg: &cfg,
    };
    if let Err(error) = forget(repo, at).await {
        let error = error.message;
        tracing::warn!(%error, "the note of a worktree that came back is still there");
    }
    let mut answer = answer(&folder, &asked, branch, true);
    answer.commit = start;
    answer.note = note;
    Ok(answer)
}

enum Entry {
    /// The folder is there again, on this branch.
    Back(String),
    Lost(Lost),
}

/// The worktree at `folder`, when a repository still lists it.
async fn entry(
    repositories: &[Named],
    folder: &Path,
    cfg: &ShellConfig,
) -> Result<Option<Entry>, FsError> {
    for Named {
        folder: main, all, ..
    } in repositories
    {
        let Some(wt) = all.iter().find(|wt| real(&wt.path) == folder) else {
            continue;
        };
        let common = mark::common_dir(At { dir: main, cfg }).await?;
        let Some(admin) = mark::admin_of(&common, folder) else {
            continue;
        };
        let shown = folder.display();
        // A worker that died while it removed this one left the folder aside.
        let back = bring_back(folder, &admin)
            .map_err(|e| FsError::new("S216", format!("{shown} could not go back: {e}")))?;
        // It is being removed, or filled again, by a worker of another engine.
        if back == Back::Busy {
            return Err(refuse(format!("{shown} is locked")));
        }
        let Some(branch) = wt.branch.clone() else {
            let why = "was on no branch when its folder went";
            return Err(refuse(format!("{shown} {why}")));
        };
        if folder.is_dir() {
            mark::touch(At { dir: folder, cfg }).await;
            return Ok(Some(Entry::Back(branch)));
        }
        // By a person.
        if !gone(&admin.join("locked")) {
            return Err(refuse(format!("{shown} is locked")));
        }
        let (main, from) = (main.clone(), Source::Entry(admin));
        return Ok(Some(Entry::Lost(Lost { main, branch, from })));
    }
    Ok(None)
}

/// The branch of a worktree that no repository lists any more. What a removal
/// noted comes first, in all of them; then the one branch a folder of this
/// name is made for, as it was removed by hand or by an older worker.
async fn branch_of(
    repositories: &[Named],
    folder: &Path,
    cfg: &ShellConfig,
) -> Result<Option<Lost>, FsError> {
    // Only a repository's main checkout has its worktrees beside it.
    let is_main = |found: &&Named| real(&found.main) == real(&found.folder);
    let mains = || repositories.iter().filter(is_main).map(|found| &found.main);
    for main in mains() {
        let repo = At { dir: main, cfg };
        if let Some(kept) = kept::of(repo, folder).await? {
            return on_branch(repo, kept.branch, Some(kept.commit)).await;
        }
    }
    for main in mains() {
        let repo = At { dir: main, cfg };
        if let Some(branch) = branch_for(repo, folder).await? {
            return on_branch(repo, branch, None).await;
        }
    }
    Ok(None)
}

async fn on_branch(
    repo: At<'_>,
    branch: String,
    commit: Option<String>,
) -> Result<Option<Lost>, FsError> {
    if let Some(place) = holder(repo, &branch).await? {
        return Err(refuse(format!(
            "its branch {branch} is checked out at {} now",
            place.display()
        )));
    }
    let main = repo.dir.to_path_buf();
    let from = if base::exists(repo, &format!("refs/heads/{branch}")).await? {
        Source::Branch
    } else if let Some(commit) = commit {
        Source::Commit(commit)
    } else {
        return Ok(None);
    };
    Ok(Some(Lost { main, branch, from }))
}

/// Drops the note once all it kept is there again. Somebody can have made
/// another branch of that name since.
async fn forget(repo: At<'_>, worktree: At<'_>) -> Result<(), FsError> {
    let Some(kept) = kept::of(repo, worktree.dir).await? else {
        return Ok(());
    };
    let args = ["merge-base", "--is-ancestor", &kept.commit, "HEAD"];
    if git(worktree, &args, QUICK).await?.yes()? {
        kept::forget(repo, worktree.dir).await?;
    }
    Ok(())
}

/// The branch `create` would make `folder` for. Two can share a folder's name
/// (`a/b` and `a-b`), and then nobody can tell.
async fn branch_for(repo: At<'_>, folder: &Path) -> Result<Option<String>, FsError> {
    let args = ["for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"];
    let out = git(repo, &args, QUICK).await?;
    let main = real(repo.dir);
    let mut fits = out
        .all()?
        .lines()
        .filter(|b| folder_for(&main, b) == folder);
    Ok(match (fits.next(), fits.next()) {
        (Some(branch), None) => Some(branch.to_string()),
        _ => None,
    })
}

const UNMERGED: &str = "A merge was not finished there, and the files with conflicts are not \
     back. `git status` names them; `git checkout -m -- <file>` makes one again, or with `--ours` \
     or `--theirs` where one side had deleted it.";

/// Makes the folder again for the entry git still has, with everything that
/// was staged. On failure the folder goes again. Should the worker die in the
/// middle, the next `create` goes on from there.
pub(super) async fn refill(
    repo: At<'_>,
    folder: &Path,
    admin: &Path,
) -> Result<Option<String>, FsError> {
    let failed = |e| FsError::from_io(&folder.to_string_lossy(), e);
    let at = At {
        dir: folder,
        ..repo
    };
    let filling = Filling::begin(folder, admin)
        .map_err(|why| refuse(format!("{} {why}", folder.display())))?;
    begin_filling(admin).map_err(failed)?;
    if let Err(e) = std::fs::create_dir(folder) {
        end_filling(admin);
        return Err(failed(e));
    }
    let link = format!("gitdir: {}\n", admin.display());
    let filled = async {
        std::fs::write(folder.join(".git"), link).map_err(failed)?;
        // Without the index's own file times, which would need its lock. By
        // force, since two names can be one file on this disk.
        let out = git(at, &["checkout-index", "--all", "--force"], CHECKOUT_LIMIT).await?;
        if !out.ok() {
            return Err(out.failure());
        }
        // It leaves those out without a word.
        let unmerged = git(at, &["ls-files", "--unmerged"], QUICK).await?;
        Ok(!unmerged.all()?.is_empty())
    };
    let unmerged = match filled.await {
        Ok(unmerged) => unmerged,
        Err(e) => {
            // Nothing in it is anybody's: this very call made it.
            let _ = std::fs::remove_dir_all(folder);
            end_filling(admin);
            return Err(e);
        }
    };
    end_filling(admin);
    drop(filling);
    mark::touch(at).await;
    let hook = post_checkout(at, &hooks_of(repo).await?, None).await;
    let notes = [unmerged.then(|| UNMERGED.to_string()), hook];
    let notes: Vec<String> = notes.into_iter().flatten().collect();
    Ok((!notes.is_empty()).then(|| notes.join(" ")))
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
