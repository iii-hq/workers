// The checks follow T3 Code's storage clean-up. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! What would be lost with a worktree. Whatever cannot be told counts as a
//! loss, or is an error: both keep the worktree.

use std::io::ErrorKind;
use std::path::Path;

use super::base::{default_branch, exists};
use super::git::{At, LOOK_LIMIT, QUICK, git};
use super::ignored::ignored;
use super::list::{Listed, gone, real};
use crate::fs::error::FsError;

/// What git leaves in the worktree's own folder of it until it is done.
const UNFINISHED: [(&str, &str); 9] = [
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
    ("MERGE_HEAD", "merge"),
    // Edits a merge put aside: git's status does not show them.
    ("MERGE_AUTOSTASH", "merge"),
    ("CHERRY_PICK_HEAD", "cherry-pick"),
    ("REVERT_HEAD", "revert"),
    ("sequencer", "cherry-pick or revert"),
    ("BISECT_LOG", "bisect"),
    ("BISECT_START", "bisect"),
];

/// Lists untracked files even where `status.showUntrackedFiles=no`, asks the
/// disk and no file watcher, and leaves the index alone.
const STATUS: [&str; 8] = [
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "status",
    "--porcelain",
    "-z",
    "--untracked-files=normal",
    "--ignore-submodules=none",
];

/// Each as the rest of a sentence that starts with "it". Empty when nothing
/// gets lost. `all` are the repository's worktrees, `admin` is git's own
/// folder for this one.
pub async fn losses(
    repo: At<'_>,
    all: &[Listed],
    wt: &Listed,
    admin: &Path,
) -> Result<Vec<String>, FsError> {
    let folder = real(&wt.path);
    let mut lost = Vec::new();
    if wt.locked {
        lost.push("is locked".to_string());
    }
    if let Some((_, what)) = UNFINISHED.iter().find(|(file, _)| !gone(&admin.join(file))) {
        lost.push(format!("has a {what} in progress"));
    }
    if !gone(&admin.join("index.lock")) {
        lost.push("is being changed by another git".into());
    }
    let inside = |other: &&Listed| real(&other.path).starts_with(&folder) && !gone(&other.path);
    if let Some(other) = all.iter().filter(|o| o.path != wt.path).find(inside) {
        lost.push(format!(
            "has another worktree inside it, {}",
            other.path.display()
        ));
    }
    let Some(head) = &wt.head else {
        lost.push("has no commit checked out, so nobody can tell what it held".into());
        return Ok(lost);
    };
    if gone(&wt.path) {
        lost.extend(without_folder(repo, &folder, admin).await?);
    } else {
        let worktree = At {
            dir: &wt.path,
            ..repo
        };
        lost.extend(in_folder(worktree, repo.dir, admin).await?);
    }
    match only_here(repo, head).await? {
        0 => {}
        1 => lost.push("has a commit that is neither on a remote nor on the default branch".into()),
        n => lost.push(format!(
            "has {n} commits that are neither on a remote nor on the default branch"
        )),
    }
    lost.extend(stash(repo, wt.branch.as_deref()).await?);
    Ok(lost)
}

/// A stash belongs to the repository and stays, but it says which branch it
/// was made on, and that one goes. Made on no branch, it only says on which
/// commit: one no branch has can be from here.
async fn stash(repo: At<'_>, branch: Option<&str>) -> Result<Option<String>, FsError> {
    if !exists(repo, "refs/stash").await? {
        return Ok(None);
    }
    let args = [
        "rev-list",
        "--walk-reflogs",
        "--no-commit-header",
        "--format=%P%x09%s",
        "refs/stash",
        "--",
    ];
    let out = git(repo, &args, QUICK).await?;
    for line in out.all()?.lines() {
        let Some((parents, message)) = line.split_once('\t') else {
            continue;
        };
        let from_here = match branch {
            Some(branch) => {
                let on = message.strip_prefix("WIP on ");
                let on = on.or_else(|| message.strip_prefix("On "));
                on.and_then(|on| on.strip_prefix(branch))
                    .is_some_and(|rest| rest.starts_with(':'))
            }
            None => {
                let base = parents.split(' ').next().unwrap_or_default();
                let contains = format!("--contains={base}");
                let args = [
                    "for-each-ref",
                    "--count=1",
                    &contains,
                    "refs/heads",
                    "refs/remotes",
                ];
                git(repo, &args, LOOK_LIMIT).await?.all()?.is_empty()
            }
        };
        if from_here {
            return Ok(Some(format!("has a stash made on it, \"{message}\"")));
        }
    }
    Ok(None)
}

/// The folder was deleted by hand, but git still has what was staged there.
async fn without_folder(
    repo: At<'_>,
    folder: &Path,
    admin: &Path,
) -> Result<Option<String>, FsError> {
    // Beside the main checkout, where it was made, it is on the same disk.
    if folder.parent() != real(repo.dir).parent() {
        return Ok(Some(
            "has no folder here, and that may be on a disk that is not connected".into(),
        ));
    }
    let git_dir = format!("--git-dir={}", admin.display());
    let args = [
        git_dir.as_str(),
        "diff-index",
        "--cached",
        "--quiet",
        "HEAD",
        "--",
    ];
    let staged = !git(repo, &args, LOOK_LIMIT).await?.yes()?;
    Ok(staged.then(|| "has staged changes, although its folder is gone".into()))
}

async fn in_folder(worktree: At<'_>, main: &Path, admin: &Path) -> Result<Vec<String>, FsError> {
    let other = || Ok(vec!["is no longer the folder git made for it".to_string()]);
    // Not through a link: git would empty the folder behind it.
    if !worktree.dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return other();
    }
    let own = git(worktree, &["rev-parse", "--absolute-git-dir"], QUICK).await?;
    if own.line().map(|dir| real(Path::new(dir))) != Some(real(admin)) {
        return other();
    }

    let mut lost = Vec::new();
    let status = git(worktree, &STATUS, LOOK_LIMIT).await?;
    let mut files = status.all()?.split_terminator('\0');
    if files.clone().any(|file| !file.starts_with("?? ")) {
        lost.push("has uncommitted changes".to_string());
    }
    if files.any(|file| file.starts_with("?? ")) {
        lost.push("has untracked files".into());
    }
    lost.extend(ignored(worktree, main).await?);

    let index = git(worktree, &["ls-files", "--stage", "-v", "-z"], LOOK_LIMIT).await?;
    let (mut hidden, mut submodule) = (None, None);
    for (info, name) in index
        .all()?
        .split_terminator('\0')
        .filter_map(|entry| entry.split_once('\t'))
    {
        let file = worktree.dir.join(name);
        // A name that is not UTF-8 cannot be looked up.
        let unclear = name.contains(char::REPLACEMENT_CHARACTER);
        if info.contains(" 160000 ") {
            if unclear || !empty(&file) {
                submodule = submodule.or(Some(name));
            }
        } else if info.starts_with(|tag: char| tag == 'S' || tag.is_ascii_lowercase())
            && (unclear || !gone(&file))
        {
            hidden = hidden.or(Some(name));
        }
    }
    // `git worktree remove` deletes these without a word.
    if let Some(name) = hidden {
        lost.push(format!(
            "has files whose changes git was told not to show, such as {name}"
        ));
    }
    if let Some(name) = submodule {
        lost.push(format!("has a submodule checked out, {name}"));
    } else if !gone(&admin.join("modules")) {
        // Outlives the submodule's files, and can hold commits.
        lost.push("has the repository of a submodule".into());
    }
    Ok(lost)
}

/// No such folder, or nothing in it: a submodule that is not checked out.
fn empty(dir: &Path) -> bool {
    match dir.read_dir() {
        Ok(mut entries) => entries.next().is_none(),
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

/// How many commits of `tip` neither a remote-tracking branch nor the default
/// branch has. 0 as well when the default branch, here or on a remote, has
/// all their changes: a squash-merged pull request.
async fn only_here(repo: At<'_>, tip: &str) -> Result<u64, FsError> {
    let defaults = default_refs(repo).await?;
    let mut args = vec!["rev-list", "--count", tip, "--not", "--remotes"];
    args.extend(defaults.iter().map(String::as_str));
    let out = git(repo, &args, LOOK_LIMIT).await?;
    let count = out.line().and_then(|count| count.parse().ok());
    let count: u64 = count.ok_or_else(|| out.failure())?;
    if count > 0 {
        for default in &defaults {
            if merged(repo, default, tip).await? {
                return Ok(0);
            }
        }
    }
    Ok(count)
}

/// The default branch here and on every remote, as full refs. The local one
/// can be far behind the one a pull request was merged into.
async fn default_refs(repo: At<'_>) -> Result<Vec<String>, FsError> {
    let Some(name) = default_branch(repo).await? else {
        return Ok(Vec::new());
    };
    let name = name.strip_prefix("origin/").unwrap_or(&name);
    let (here, remote) = (
        format!("refs/heads/{name}"),
        format!("refs/remotes/*/{name}"),
    );
    let args = ["for-each-ref", "--format=%(refname)", &here, &remote];
    let out = git(repo, &args, QUICK).await?;
    if !out.ok() {
        return Err(out.failure());
    }
    Ok(out.stdout.lines().map(str::to_string).collect())
}

/// Merging `tip` into `target` would change nothing there. The page's
/// `integrated` asks the same. Any doubt is a no.
async fn merged(repo: At<'_>, target: &str, tip: &str) -> Result<bool, FsError> {
    // `merge.default` would name a driver for files without the attribute.
    let plain = ["-c", "merge.default=text", "merge-tree", "--write-tree"];
    let merge = git(repo, &[&plain[..], &[target, tip]].concat(), LOOK_LIMIT).await?;
    let tree = format!("{target}^{{tree}}");
    let tree = git(repo, &["rev-parse", &tree], QUICK).await?;
    if !merge.ok() || tree.line().is_none() || merge.stdout.lines().next() != tree.line() {
        return Ok(false);
    }
    // That only counts where git's own merge decided: a driver such as
    // `merge=ours` drops the branch's side and would pass for merged.
    let base = git(repo, &["merge-base", target, tip], QUICK).await?;
    let Some(base) = base.line() else {
        return Ok(false);
    };
    let how = ["diff-tree", "-r", "--name-only", "-z", "--no-renames"];
    let changed = git(repo, &[&how[..], &[base, tip]].concat(), LOOK_LIMIT).await?;
    if !changed.ok() {
        return Ok(false);
    }
    let changed = changed.stdout;
    // Commits that change nothing between them are in no other branch.
    if !changed.ends_with('\0') || changed.contains(char::REPLACEMENT_CHARACTER) {
        return Ok(false);
    }
    let files: Vec<&str> = changed.split_terminator('\0').collect();
    // As many as fit on any system's command line.
    for files in files.chunks(100) {
        let ask = ["check-attr", "-z", "merge", "--"];
        let out = git(repo, &[&ask[..], files].concat(), QUICK).await?;
        // `<file> merge <value>`, for each file or it was not all read.
        let fields: Vec<&str> = out.stdout.split_terminator('\0').collect();
        let by_git = |value: &&str| matches!(*value, "unspecified" | "set" | "text");
        if !out.ok()
            || fields.len() != files.len() * 3
            || !fields.iter().skip(2).step_by(3).all(by_git)
        {
            return Ok(false);
        }
    }
    Ok(true)
}
