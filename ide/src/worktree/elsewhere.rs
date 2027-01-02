//! Whether a commit is anywhere but in its worktree.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use tokio::sync::{Mutex, OnceCell};

use super::base::{FETCH_LIMIT, default_branch, exists};
use super::clone_dir::is_hex;
use super::fast_checkout::digest;
use super::git::{At, LOOK_LIMIT, QUICK, git, look};
use crate::fs::error::FsError;

/// The commits each remote has a branch at, right now, by the digest of its
/// address: a name can stand for another one by the next worktree. `None` when
/// it did not answer. One is asked once, and only when a commit is not on the
/// default branch.
#[derive(Default)]
pub struct Remotes(Mutex<HashMap<String, Option<BTreeSet<String>>>>);

/// The remotes one worktree was made with. Only those are asked, and only while
/// their address is the same: another one is another remote.
pub struct Known<'a> {
    remotes: &'a Remotes,
    noted: &'a BTreeMap<String, String>,
    commits: OnceCell<BTreeSet<String>>,
}

impl<'a> Known<'a> {
    pub fn new(remotes: &'a Remotes, noted: &'a BTreeMap<String, String>) -> Self {
        Self {
            remotes,
            noted,
            commits: OnceCell::new(),
        }
    }

    /// The commits the remote-tracking branches here are at and such a remote
    /// has a branch at too. A branch that was deleted there stays here until
    /// somebody prunes it, and then what only it had is gone.
    ///
    /// Asks and does not fetch: that would change the person's branches and run
    /// their hooks. One that moved on there is at another commit, and does not
    /// count until the person fetches it. Nor does a remote that does not
    /// answer.
    async fn commits(&self, repo: At<'_>) -> Result<&BTreeSet<String>, FsError> {
        self.commits.get_or_try_init(|| self.look(repo)).await
    }

    async fn look(&self, repo: At<'_>) -> Result<BTreeSet<String>, FsError> {
        let args = ["for-each-ref", "--format=%(objectname)", "refs/remotes"];
        let here = git(repo, &args, QUICK).await?;
        let here: BTreeSet<&str> = here.all()?.lines().collect();
        let mut both = BTreeSet::new();
        if here.is_empty() {
            return Ok(both);
        }
        for (name, address) in digests(repo).await? {
            if self.noted.get(&name) != Some(&address) {
                continue;
            }
            let mut asked = self.remotes.0.lock().await;
            if !asked.contains_key(&address) {
                let args = ["ls-remote", "--heads", "--quiet", "--", &name];
                let there = git(repo, &args, FETCH_LIMIT).await?;
                // `<commit> TAB <branch>`
                let commit = |line: &str| line.split('\t').next().map(str::to_string);
                let there = there.all().ok().map(|all| all.lines().filter_map(commit));
                asked.insert(address.clone(), there.map(Iterator::collect));
            }
            let there = asked.get(&address).into_iter().flatten().flatten();
            both.extend(there.filter(|c| here.contains(c.as_str())).cloned());
        }
        Ok(both)
    }

    /// The remotes that were asked and did not answer.
    pub async fn silent(&self, repo: At<'_>) -> Result<Vec<String>, FsError> {
        let all = digests(repo).await?.into_iter();
        let asked = self.remotes.0.lock().await;
        let silent = all.filter(|(name, address)| {
            self.noted.get(name) == Some(address) && matches!(asked.get(address), Some(None))
        });
        Ok(silent.map(|(name, _)| name).collect())
    }

    /// The remotes that were not asked: added since, or at another address.
    pub async fn not_asked(&self, repo: At<'_>) -> Result<Vec<String>, FsError> {
        let all = digests(repo).await?.into_iter();
        let other = all.filter(|(name, address)| self.noted.get(name) != Some(address));
        Ok(other.map(|(name, _)| name).collect())
    }
}

/// The remotes by name, with a digest of the address git asks: with the
/// person's `insteadOf`, that is another than the one in the settings.
pub async fn digests(repo: At<'_>) -> Result<BTreeMap<String, String>, FsError> {
    let mut all = BTreeMap::new();
    let remotes = git(repo, &["remote"], QUICK).await?;
    for name in remotes.all()?.lines() {
        let address = git(repo, &["remote", "get-url", "--", name], QUICK).await?;
        if let Some(address) = address.line() {
            all.insert(name.to_string(), digest([address.as_bytes()]));
        }
    }
    Ok(all)
}

/// How many commits of `tip` neither the default branch nor a branch of a
/// remote has. 0 as well when the default branch, here or as last fetched, has
/// all their changes: a squash-merged pull request.
pub async fn only_here(repo: At<'_>, tip: &str, remotes: &Known<'_>) -> Result<u64, FsError> {
    let mut elsewhere = default_refs(repo).await?;
    let count = missing(repo, tip, &elsewhere).await?;
    if count == 0 {
        return Ok(0);
    }
    for default in &elsewhere {
        if merged(repo, default, tip).await? {
            return Ok(0);
        }
    }
    let commits = remotes.commits(repo).await?;
    if commits.is_empty() {
        return Ok(count);
    }
    elsewhere.extend(commits.iter().cloned());
    missing(repo, tip, &elsewhere).await
}

/// How many commits of `tip` are on none of `elsewhere`.
async fn missing(repo: At<'_>, tip: &str, elsewhere: &[String]) -> Result<u64, FsError> {
    let mut args = vec!["rev-list", "--count", tip, "--not"];
    args.extend(elsewhere.iter().map(String::as_str));
    // In a bare repository `refs/heads/main` is a file as well.
    args.push("--");
    let out = look(repo, &args, LOOK_LIMIT).await?;
    let count = out.line().and_then(|count| count.parse().ok());
    count.ok_or_else(|| out.failure())
}

/// A commit made on no branch, however HEAD moved away from it. A
/// branch's own log also knows its old tips after an amend, reset or rebase.
pub async fn left_behind(
    repo: At<'_>,
    admin: &Path,
    remotes: &Known<'_>,
) -> Result<Option<String>, FsError> {
    let git_dir = format!("--git-dir={}", admin.display());
    let args = [
        git_dir.as_str(),
        "log",
        "--walk-reflogs",
        "--no-show-signature",
        "--format=%H%x09%gs",
        "HEAD",
        "--",
    ];
    let log = look(repo, &args, LOOK_LIMIT).await?;
    let mut left = BTreeSet::new();
    let mut amended = false;
    for line in log.all()?.lines() {
        let Some((id, action)) = line.split_once('\t') else {
            return Err(FsError::new("S216", "git's log could not be read"));
        };
        // The log comes newest first. A rebase writes intermediate versions
        // on no branch, but the commit just before it can be somebody's work.
        let step =
            (action.starts_with("rebase") || action.starts_with("pull ")) && action.contains(" (");
        if !amended && !step && (is_hex(id, 40) || is_hex(id, 64)) {
            left.insert(id);
        }
        amended = action.starts_with("commit (amend):");
    }
    let args = [
        "log",
        "--walk-reflogs",
        "--no-show-signature",
        "--format=%H",
        "--branches",
        "--",
    ];
    let branches = look(repo, &args, LOOK_LIMIT).await?;
    for id in branches.all()?.lines() {
        left.remove(id);
    }
    for commit in left {
        if !look(repo, &["cat-file", "-e", commit], QUICK)
            .await?
            .yes()?
        {
            continue;
        }
        let args = [
            git_dir.as_str(),
            "rev-list",
            "--count",
            commit,
            "--not",
            "HEAD",
            "--branches",
            "--tags",
            "--",
        ];
        let out = look(repo, &args, LOOK_LIMIT).await?;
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
    remotes: &Known<'_>,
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
    let out = look(repo, &args, QUICK).await?;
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
                let format = "--format=%(refname) %(objectname)";
                let args = [
                    "for-each-ref",
                    &contains,
                    format,
                    "refs/heads",
                    "refs/remotes",
                ];
                let there = look(repo, &args, LOOK_LIMIT).await?;
                let commits = remotes.commits(repo).await?;
                let holds = |line: &str| match line.split_once(' ') {
                    Some((name, commit)) => {
                        name.starts_with("refs/heads/") || commits.contains(commit)
                    }
                    None => false,
                };
                !there.all()?.lines().any(holds)
            }
        };
        if from_here {
            return Ok(Some(format!("has a stash made on it, \"{message}\"")));
        }
    }
    Ok(None)
}

/// The default branch here and, as last fetched, on every remote, as full refs. The local one
/// can be far behind the one a pull request was merged into.
async fn default_refs(repo: At<'_>) -> Result<Vec<String>, FsError> {
    let Some(name) = default_branch(repo).await? else {
        return Ok(Vec::new());
    };
    // Not of a local branch that is called so itself.
    let local = exists(repo, &format!("refs/heads/{name}")).await?;
    let remote = name.strip_prefix("origin/").filter(|_| !local);
    let name = remote.unwrap_or(&name);
    let (here, remote) = (
        format!("refs/heads/{name}"),
        format!("refs/remotes/*/{name}"),
    );
    let args = ["for-each-ref", "--format=%(refname)", &here, &remote];
    let out = look(repo, &args, QUICK).await?;
    if !out.ok() {
        return Err(out.failure());
    }
    Ok(out.stdout.lines().map(str::to_string).collect())
}

/// Merging `tip` into `target` would change nothing there. The page's
/// `integrated` asks the same. Any doubt is a no.
async fn merged(repo: At<'_>, target: &str, tip: &str) -> Result<bool, FsError> {
    // Only where git's own merge decides, and before it does: a driver such as
    // `merge=ours` drops the branch's side and would pass for merged.
    let bases = look(repo, &["merge-base", "--all", target, tip], QUICK).await?;
    // Several would be merged with each other first, other files than these.
    let Some(base) = bases.line().filter(|all| all.lines().count() == 1) else {
        return Ok(false);
    };
    let how = ["diff-tree", "-r", "--name-only", "-z", "--no-renames"];
    let changed = look(repo, &[&how[..], &[base, tip]].concat(), LOOK_LIMIT).await?;
    if !changed.ok() {
        return Ok(false);
    }
    let changed = changed.stdout;
    // Commits that change nothing between them are in no other branch.
    if !changed.ends_with('\0') || changed.contains(char::REPLACEMENT_CHARACTER) {
        return Ok(false);
    }
    let files: Vec<&str> = changed.split_terminator('\0').collect();
    // What git says of an attribute without a value, a driver can be called too.
    let called_so = "^merge\\.(set|unspecified)\\.";
    let ask = ["config", "--name-only", "--get-regexp", called_so];
    if git(repo, &ask, QUICK).await?.yes()? {
        return Ok(false);
    }
    // As many as fit on any system's command line.
    for files in files.chunks(100) {
        let ask = ["check-attr", "-z", "merge", "--"];
        let out = look(repo, &[&ask[..], files].concat(), QUICK).await?;
        // `<file> merge <value>`, for each file or it was not all read.
        let fields: Vec<&str> = out.stdout.split_terminator('\0').collect();
        let by_git = |value: &&str| matches!(*value, "unspecified" | "set");
        if !out.ok()
            || fields.len() != files.len() * 3
            || !fields.iter().skip(2).step_by(3).all(by_git)
        {
            return Ok(false);
        }
    }
    // `merge.default` is for files without the attribute. No driver may answer to
    // it, so git merges by itself. And a file that has another name in `target`
    // could have other attributes.
    let nobody = format!("merge.default=iii-{}", uuid::Uuid::new_v4().simple());
    let plain = [
        "-c",
        &nobody,
        "-c",
        "merge.renames=false",
        "merge-tree",
        "--write-tree",
    ];
    let merge = look(repo, &[&plain[..], &[target, tip]].concat(), LOOK_LIMIT).await?;
    let tree = format!("{target}^{{tree}}");
    let tree = look(repo, &["rev-parse", &tree], QUICK).await?;
    Ok(merge.ok() && tree.line().is_some() && merge.stdout.lines().next() == tree.line())
}

#[cfg(test)]
#[path = "elsewhere_tests.rs"]
mod tests;
