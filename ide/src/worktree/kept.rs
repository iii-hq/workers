//! What is left of a worktree that was removed, so that it can come back: a ref
//! `refs/iii/worktrees/<folder>/<branch>` at its last commit. The removal takes
//! the branch too, and a commit that only a deleted remote branch had would be
//! gone after git's next clean-up. No branch list shows such a ref, and a plain
//! push or fetch leaves it alone.

use std::path::Path;

use super::fast_checkout::digest;
use super::git::{At, QUICK, git};
use crate::fs::error::FsError;

const PREFIX: &str = "refs/iii/worktrees";

#[derive(Debug, PartialEq, Eq)]
pub struct Kept {
    pub branch: String,
    pub commit: String,
}

/// Any text as one part of a ref's name, where `/`, `..` and more are not
/// allowed. Letters of any language stay as they are: a file's name has room
/// for 255 bytes.
fn part(text: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let mut part = String::new();
    for c in text.chars() {
        if plain(c) {
            part.push(c);
        } else {
            let mut bytes = [0; 4];
            let coded = c
                .encode_utf8(&mut bytes)
                .bytes()
                .map(|b| format!("%{b:02X}"));
            part.extend(coded);
        }
    }
    part
}

fn text(part: &str) -> Option<String> {
    let mut rest = part.as_bytes();
    let mut text = Vec::new();
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        if first != b'%' {
            text.push(first);
            continue;
        }
        let (code, after) = rest.split_at_checked(2)?;
        text.push(u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok()?);
        rest = after;
    }
    String::from_utf8(text).ok()
}

/// All of one folder's: its main checkout is always the one beside it.
fn prefix(folder: &Path) -> Option<String> {
    let name = part(folder.file_name()?.to_str()?);
    // Only looked up and never read, so a digest does as well.
    let name = match name.len() {
        0..=200 => name,
        _ => digest([name.as_bytes()]),
    };
    Some(format!("{PREFIX}/{name}"))
}

/// Notes what the worktree at `folder` is, in place of what was there before.
pub async fn keep(repo: At<'_>, folder: &Path, branch: &str, commit: &str) -> Result<(), FsError> {
    let Some(prefix) = prefix(folder) else {
        return Err(FsError::new("S216", "the folder has no name git can take"));
    };
    let full = format!("{prefix}/{}", part(branch));
    let out = git(repo, &["update-ref", &full, commit], QUICK).await?;
    if !out.ok() {
        return Err(out.failure());
    }
    for (name, old) in refs(repo, folder).await? {
        if name != full {
            git(repo, &["update-ref", "-d", &name, &old], QUICK).await?;
        }
    }
    // An older one that would not go hides this one, and on some disks two
    // names are one file.
    let found = of(repo, folder).await?;
    if found.is_some_and(|kept| kept.branch == branch && kept.commit == commit) {
        Ok(())
    } else {
        Err(FsError::new("S216", "the note could not be read back"))
    }
}

async fn refs(repo: At<'_>, folder: &Path) -> Result<Vec<(String, String)>, FsError> {
    let Some(prefix) = prefix(folder) else {
        return Ok(Vec::new());
    };
    let args = ["for-each-ref", "--format=%(objectname) %(refname)", &prefix];
    let out = git(repo, &args, QUICK).await?;
    let lines = out.all()?.lines();
    let pairs = lines.filter_map(|line| line.split_once(' '));
    Ok(pairs
        .map(|(commit, name)| (name.to_string(), commit.to_string()))
        .collect())
}

/// What the worktree at `folder` was when it was removed.
pub async fn of(repo: At<'_>, folder: &Path) -> Result<Option<Kept>, FsError> {
    let refs = refs(repo, folder).await?;
    let [(name, commit)] = refs.as_slice() else {
        return Ok(None);
    };
    let branch = name.rsplit('/').next().and_then(text);
    Ok(branch.map(|branch| Kept {
        branch,
        commit: commit.clone(),
    }))
}

pub async fn forget(repo: At<'_>, folder: &Path) -> Result<(), FsError> {
    for (name, commit) in refs(repo, folder).await? {
        git(repo, &["update-ref", "-d", &name, &commit], QUICK).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_name_is_one_part_of_a_ref_and_comes_back() {
        for name in [
            "a",
            "feat/a.lock",
            "../x y",
            "%2F",
            "käse~1^{}",
            "@",
            "ветка",
        ] {
            let part = part(name);
            assert!(!part.contains(['/', '.', ' ', '~', '^', '@']), "{part}");
            assert_eq!(text(&part).as_deref(), Some(name));
        }
        assert_eq!(part("ветка"), "ветка");
        assert_eq!(text("%"), None);
        assert_eq!(text("%zz"), None);
    }
}
