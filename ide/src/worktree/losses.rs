// The checks follow T3 Code's storage clean-up. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! What would be lost with a worktree. Whatever cannot be told counts as a
//! loss, or is an error: both keep the worktree.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::Path;

use super::elsewhere::{Known, left_behind, only_here, stash};
use super::git::{At, LOOK_LIMIT, QUICK, git, look};
use super::ignored::ignored;
use super::list::{Listed, gone, listed, real};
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

/// Lists untracked files even where `status.showUntrackedFiles=no`. A submodule
/// that is checked out keeps the worktree whatever is in it, see [`in_folder`].
const STATUS: [&str; 4] = ["status", "--porcelain", "-z", "--untracked-files=normal"];

/// Each as the rest of a sentence that starts with "it". Empty when nothing
/// gets lost. `all` are the repository's worktrees, `admin` is git's own
/// folder for this one.
pub async fn losses(
    repo: At<'_>,
    all: &[Listed],
    wt: &Listed,
    admin: &Path,
    remotes: &Known<'_>,
) -> Result<Vec<String>, FsError> {
    let folder = real(&wt.path);
    let mut lost = Vec::new();
    // Not as it was when `all` was read.
    if !gone(&admin.join("locked")) {
        lost.push("is locked".to_string());
    }
    lost.extend(at_work(admin));
    lost.extend(inside(all, &folder, &folder));
    let twin = |other: &&Listed| other.branch.is_some() && other.branch == wt.branch;
    if let Some(other) = all.iter().filter(|o| o.path != wt.path).find(twin) {
        lost.push(format!(
            "has its branch checked out in another worktree too, {}",
            other.path.display()
        ));
    }
    let Some(head) = &wt.head else {
        lost.push("has no commit checked out, so nobody can tell what it held".into());
        return Ok(lost);
    };
    if gone(&wt.path) {
        lost.extend(without_folder(repo, &folder, admin).await?);
        lost.extend(submodule_kept(admin));
    } else {
        let worktree = At {
            dir: &wt.path,
            ..repo
        };
        lost.extend(in_folder(worktree, repo.dir, admin).await?);
    }
    let commits = match only_here(repo, head, remotes).await? {
        0 => None,
        1 => Some("a commit that is".to_string()),
        n => Some(format!("{n} commits that are")),
    };
    if let Some(commits) = commits {
        let mut asides = Vec::new();
        for (names, why) in [
            (remotes.silent(repo).await?, "did not answer"),
            (
                remotes.not_asked(repo).await?,
                "not asked, as this worktree was made without them or with another address",
            ),
        ] {
            if !names.is_empty() {
                asides.push(format!("{why}: {}", names.join(", ")));
            }
        }
        let not_asked = match asides.is_empty() {
            true => String::new(),
            false => format!(" ({})", asides.join("; ")),
        };
        lost.push(format!(
            "has {commits} neither on a remote{not_asked} nor on the default branch"
        ));
    }
    lost.extend(left_behind(repo, admin, remotes).await?);
    lost.extend(stash(repo, wt.branch.as_deref(), remotes).await?);
    Ok(lost)
}

/// What can have changed since [`losses`] looked, now that the folder is at
/// `place` and nobody finds it any more.
pub async fn last_look(
    repo: At<'_>,
    wt: &Listed,
    admin: &Path,
    place: &Path,
    remotes: &Known<'_>,
) -> Result<Vec<String>, FsError> {
    let worktree = At { dir: place, ..repo };
    let mut lost = at_work(admin);
    // Git lists one that came into it by the folder's old name.
    lost.extend(inside(&listed(repo).await?, &real(&wt.path), place));
    lost.extend(in_folder(worktree, repo.dir, admin).await?);
    let head = git(worktree, &["rev-parse", "--verify", "HEAD"], QUICK).await?;
    if head.line() != wt.head.as_deref() {
        lost.push("has another commit checked out than a moment ago".into());
    }
    // Or had one meanwhile, that only its log knows now.
    lost.extend(left_behind(repo, admin, remotes).await?);
    lost.extend(stash(repo, wt.branch.as_deref(), remotes).await?);
    Ok(lost)
}

/// Another worktree inside `folder`, which is at `place` now.
pub fn inside(all: &[Listed], folder: &Path, place: &Path) -> Option<String> {
    let is_in = |other: &&Listed| {
        let path = real(&other.path);
        let within = path.strip_prefix(folder).ok();
        within.is_some_and(|rest| !rest.as_os_str().is_empty() && !gone(&place.join(rest)))
    };
    let other = all.iter().find(is_in)?.path.display();
    Some(format!("has another worktree inside it, {other}"))
}

/// What git has begun there and not ended.
pub fn at_work(admin: &Path) -> Vec<String> {
    let mut lost = Vec::new();
    if let Some((_, what)) = UNFINISHED.iter().find(|(file, _)| !gone(&admin.join(file))) {
        lost.push(format!("has a {what} in progress"));
    }
    if !gone(&admin.join("index.lock")) {
        lost.push("is being changed by another git".into());
    }
    lost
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
    let staged = !look(repo, &args, LOOK_LIMIT).await?.yes()?;
    Ok(staged.then(|| "has staged changes, although its folder is gone".into()))
}

async fn in_folder(worktree: At<'_>, main: &Path, admin: &Path) -> Result<Vec<String>, FsError> {
    if let Some(why) = is_another(worktree, admin).await? {
        return Ok(vec![why]);
    }
    let mut lost = Vec::new();
    let status = look(worktree, &STATUS, LOOK_LIMIT).await?;
    let mut files = status.all()?.split_terminator('\0');
    let mut changed = files.clone().filter(|file| !file.starts_with("?? "));
    if changed.clone().next().is_some() {
        let unwritten = filtered_unwritten(worktree).await?;
        let only_its_filter = |file: &str| {
            let path = file.strip_prefix(" M ");
            path.is_some_and(|path| unwritten.contains(path))
        };
        if !changed.all(only_its_filter) {
            lost.push("has uncommitted changes".to_string());
        }
    }
    if files.any(|file| file.starts_with("?? ")) {
        lost.push("has untracked files".into());
    }
    lost.extend(ignored(worktree, main).await?);

    let index = look(worktree, &["ls-files", "--stage", "-v", "-z"], LOOK_LIMIT).await?;
    let (mut hidden, mut submodule) = (None, None);
    let mut checked = HashSet::new();
    let mut nested = None;
    for (info, name) in index
        .all()?
        .split_terminator('\0')
        .filter_map(|entry| entry.split_once('\t'))
    {
        // Git leaves .git out of status even in a folder of tracked files.
        // The index already names all their parents. Look once per folder.
        if nested.is_none() {
            for (slash, _) in name.match_indices('/') {
                let dir = &name[..slash];
                if checked.insert(dir)
                    && (dir.contains(char::REPLACEMENT_CHARACTER)
                        || !gone(&worktree.dir.join(dir).join(".git")))
                {
                    nested = Some(dir);
                    break;
                }
            }
        }
        // A name that is not UTF-8 cannot be looked up.
        let unclear = name.contains(char::REPLACEMENT_CHARACTER);
        if info.contains(" 160000 ") {
            if unclear || !empty(&worktree.dir.join(name)) {
                submodule = submodule.or(Some(name));
            }
        } else if info.starts_with(|tag: char| tag == 'S' || tag.is_ascii_lowercase())
            && (unclear || !gone(&worktree.dir.join(name)))
        {
            hidden = hidden.or(Some(name));
        }
    }
    if let Some(dir) = nested {
        lost.push(format!("may have another git repository inside it, {dir}"));
    }
    // `git worktree remove` deletes these without a word.
    if let Some(name) = hidden {
        lost.push(format!(
            "has files whose changes git was told not to show, such as {name}"
        ));
    }
    if let Some(name) = submodule {
        lost.push(format!("has a submodule checked out, {name}"));
    } else {
        lost.extend(submodule_kept(admin));
    }
    Ok(lost)
}

/// The files git takes for modified only because their filter is off, as with
/// Git LFS: it compares a file again that was written in the second its index
/// was. The size and times the index has for it, to the nanosecond, say that
/// nobody wrote it since. The worktree worker's status does the same.
#[cfg(unix)]
async fn filtered_unwritten(worktree: At<'_>) -> Result<HashSet<String>, FsError> {
    use std::os::unix::fs::MetadataExt;
    let with_filter = ":(exclude,attr:!filter)";
    let args = ["ls-files", "-m", "--debug", "-z", "--", with_filter];
    let out = look(worktree, &args, LOOK_LIMIT).await?;
    let mut unwritten = HashSet::new();
    // An older git does not know the pathspec: then they count as changed.
    let mut rest = out.all().unwrap_or_default();
    // After each path come five lines: ctime, mtime, two more, and the size.
    while let Some((path, noted)) = rest.split_once('\0') {
        let lines: Vec<&str> = noted.splitn(6, '\n').collect();
        let [ctime, mtime, _, _, size, next] = lines[..] else {
            break;
        };
        rest = next;
        let Ok(file) = worktree.dir.join(path).symlink_metadata() else {
            continue;
        };
        let same = file.is_file()
            && ctime == format!("  ctime: {}:{}", file.ctime(), file.ctime_nsec())
            && mtime == format!("  mtime: {}:{}", file.mtime(), file.mtime_nsec())
            && size.starts_with(&format!("  size: {}\t", file.size()));
        if same {
            unwritten.insert(path.to_string());
        }
    }
    Ok(unwritten)
}

/// The index has no such times there: a filtered file can keep the worktree.
#[cfg(not(unix))]
async fn filtered_unwritten(_: At<'_>) -> Result<HashSet<String>, FsError> {
    Ok(HashSet::new())
}

/// Whether git works on another folder than this one, whatever the reason: then
/// what it says is not about the files in here.
pub async fn is_another(worktree: At<'_>, admin: &Path) -> Result<Option<String>, FsError> {
    let other = || Ok(Some("is no longer the folder git made for it".to_string()));
    // Not through a link: git would empty the folder behind it.
    if !worktree.dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return other();
    }
    let own = git(worktree, &["rev-parse", "--absolute-git-dir"], QUICK).await?;
    if own.line().map(|dir| real(Path::new(dir))) != Some(real(admin)) {
        return other();
    }
    // With a `core.worktree` of its own git looks at another folder, and says
    // nothing of what is in this one.
    let looks_at = git(worktree, &["rev-parse", "--show-toplevel"], QUICK).await?;
    let looks_at = looks_at.stdout.trim_end_matches(['\r', '\n']);
    if looks_at.is_empty() || real(Path::new(looks_at)) != real(worktree.dir) {
        let why = "has a core.worktree setting, so git does not look at its files";
        return Ok(Some(why.to_string()));
    }
    Ok(None)
}

/// Outlives the submodule's files, and can hold commits.
fn submodule_kept(admin: &Path) -> Option<String> {
    let kept = !gone(&admin.join("modules"));
    kept.then(|| "has the repository of a submodule".into())
}

/// No such folder, or nothing in it: a submodule that is not checked out.
fn empty(dir: &Path) -> bool {
    match dir.read_dir() {
        Ok(mut entries) => entries.next().is_none(),
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}
