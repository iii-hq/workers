//! Whether a commit is anywhere but in its worktree.

use std::collections::BTreeSet;
use std::path::Path;

use tokio::sync::OnceCell;

use super::base::{FETCH_LIMIT, default_branch, exists};
use super::clone_dir::is_hex;
use super::git::{At, LOOK_LIMIT, QUICK, git, hold};
use crate::fs::error::FsError;

/// The remotes of one repository whose branches are known here as they are
/// there now. One that was deleted there stays here until somebody prunes it,
/// and then what only it had is gone. Fetched once, and only when a commit is
/// not on the default branch.
#[derive(Default)]
pub struct Remotes(OnceCell<Vec<String>>);

impl Remotes {
    async fn fresh(&self, repo: At<'_>) -> Result<&[String], FsError> {
        let fresh = self.0.get_or_try_init(|| fetched(repo)).await?;
        Ok(fresh)
    }
}

/// Fetches and prunes every remote. One that fails is left out, and so is one
/// with other settings than `git clone` makes, where old branches can stay.
async fn fetched(repo: At<'_>) -> Result<Vec<String>, FsError> {
    let _one_at_a_time = hold(repo.dir).await;
    let mut fresh = Vec::new();
    let remotes = git(repo, &["remote"], QUICK).await?;
    for remote in remotes.all()?.lines() {
        let key = format!("remote.{remote}.fetch");
        let every_branch = format!("refs/heads/*:refs/remotes/{remote}/*");
        let set = git(repo, &["config", "--get-all", &key], QUICK).await?;
        let mut set = set.stdout.lines();
        if set.clone().any(|spec| spec.starts_with('^'))
            || !set.any(|spec| spec.trim_start_matches('+') == every_branch)
        {
            continue;
        }
        let args = [
            "fetch",
            "--quiet",
            "--prune",
            "--no-prune-tags",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--",
            remote,
        ];
        if git(repo, &args, FETCH_LIMIT).await?.ok() {
            fresh.push(remote.to_string());
        }
    }
    Ok(fresh)
}

/// How many commits of `tip` neither the default branch nor a branch of a
/// remote has. 0 as well when the default branch, here or on a remote, has
/// all their changes: a squash-merged pull request.
pub async fn only_here(repo: At<'_>, tip: &str, remotes: &Remotes) -> Result<u64, FsError> {
    let count = missing(repo, tip, &[]).await?;
    if count == 0 {
        return Ok(0);
    }
    let fresh = remotes.fresh(repo).await?;
    if fresh.is_empty() {
        return Ok(count);
    }
    let fresh: Vec<String> = fresh.iter().map(|r| format!("--remotes={r}")).collect();
    missing(repo, tip, &fresh).await
}

/// How many commits of `tip` are on none of `elsewhere`, nor on the default
/// branch.
async fn missing(repo: At<'_>, tip: &str, elsewhere: &[String]) -> Result<u64, FsError> {
    let defaults = default_refs(repo).await?;
    let mut args = vec!["rev-list", "--count", tip, "--not"];
    args.extend(elsewhere.iter().chain(&defaults).map(String::as_str));
    // In a bare repository `refs/heads/main` is a file as well.
    args.push("--");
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

/// A commit made while no branch was checked out, and left again: only the
/// worktree's own log knows it, and that goes too. The log also has every
/// commit that was amended or rebased since; those do not count.
pub async fn left_behind(
    repo: At<'_>,
    admin: &Path,
    remotes: &Remotes,
) -> Result<Option<String>, FsError> {
    let git_dir = format!("--git-dir={}", admin.display());
    let args = [
        git_dir.as_str(),
        "log",
        "--walk-reflogs",
        "--no-show-signature",
        "--format=%gs",
        "HEAD",
        "--",
    ];
    let log = git(repo, &args, LOOK_LIMIT).await?;
    // From a branch it has the branch's name there.
    let left = log.all()?.lines().filter_map(|entry| {
        let from = entry.strip_prefix("checkout: moving from ")?;
        let (from, _) = from.split_once(' ')?;
        (is_hex(from, 40) || is_hex(from, 64)).then_some(from)
    });
    let left: BTreeSet<&str> = left.collect();
    for commit in left {
        // Git deleted it already, a while after it was left.
        if !git(repo, &["cat-file", "-e", commit], QUICK).await?.yes()? {
            continue;
        }
        let args = ["rev-list", "--count", commit, "--not", "--branches", "--"];
        let out = git(repo, &args, LOOK_LIMIT).await?;
        if out.all()?.trim() != "0" && only_here(repo, commit, remotes).await? > 0 {
            let short = &commit[..10];
            return Ok(Some(format!(
                "has a commit in its log that is on no branch and no remote, {short}"
            )));
        }
    }
    Ok(None)
}

/// A stash belongs to the repository and stays, but it says which branch it
/// was made on, and that one goes. Made on no branch, it only says on which
/// commit: one no branch has can be from here.
pub async fn stash(
    repo: At<'_>,
    branch: Option<&str>,
    remotes: &Remotes,
) -> Result<Option<String>, FsError> {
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
                let remotes = remotes.fresh(repo).await?.iter();
                let remotes: Vec<String> = remotes.map(|r| format!("refs/remotes/{r}")).collect();
                let mut args = vec!["for-each-ref", "--count=1", &contains, "refs/heads"];
                args.extend(remotes.iter().map(String::as_str));
                git(repo, &args, LOOK_LIMIT).await?.all()?.is_empty()
            }
        };
        if from_here {
            return Ok(Some(format!("has a stash made on it, \"{message}\"")));
        }
    }
    Ok(None)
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

#[cfg(test)]
#[path = "elsewhere_tests.rs"]
mod tests;
