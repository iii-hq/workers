//! `shell::worktree::name`: the branch `create` made for a chat before anybody
//! knew what it is about gets a name that says so. The folder keeps its own.

use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::base::exists;
use super::create::{allowed, is_for_now};
use super::git::{At, QUICK, git, hold};
use super::list::{Repository, gone, real};
use super::mark;
use super::named::named;
use super::remove::marked_at;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::repository::name::plain;

pub const NAME_FN_ID: &str = "shell::worktree::name";

/// So long a branch is still read at a glance.
const MOST: usize = 40;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NameRequest {
    /// The worktree's folder, or one in it.
    pub path: String,
    /// What the work in it is about, such as a chat's title.
    pub title: String,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct NameResponse {
    /// The branch that is checked out there now.
    pub branch: String,
    /// Whether this call gave it that name.
    pub renamed: bool,
}

/// Changes nothing, and says so, for any other branch than one `create` named
/// itself, that is checked out where it was made and is on no remote.
pub async fn name(req: NameRequest, cfg: Arc<ShellConfig>) -> Result<NameResponse, FsError> {
    let at = real(Path::new(&req.path));
    let repository = Repository::of(named(&req.path, &cfg).await?, &cfg).await?;
    let holds = |folder: &Path| at.starts_with(folder);
    // One can be inside another: the innermost is meant.
    let folders = repository.all.iter().map(|wt| real(&wt.path));
    let folder = folders.filter(|folder| holds(folder));
    let folder = folder.max_by_key(|folder| folder.as_os_str().len());
    let folder = folder.unwrap_or_else(|| real(&repository.main));
    let _one_at_a_time = hold(&folder).await;
    allowed(&folder, &cfg)?;
    let (_, marked) = marked_at(&repository, &folder)?;
    let worktree = At {
        dir: &folder,
        cfg: &cfg,
    };
    // Now, not as it was when the list was read.
    let head = git(
        worktree,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        QUICK,
    )
    .await?;
    let branch = head.line().unwrap_or_default().to_string();
    let as_it_was = || {
        Ok(NameResponse {
            branch: branch.clone(),
            renamed: false,
        })
    };
    let ours = marked.mark.start.is_some() && marked.mark.branch == branch;
    let busy = !gone(&marked.admin.join("locked")) || !gone(&marked.admin.join("index.lock"));
    if !ours || busy || !is_for_now(&branch) || is_on_a_remote(worktree, &branch).await? {
        return as_it_was();
    }
    let Some(new) = free_name(worktree, &req.title).await? else {
        return as_it_was();
    };
    let moved = git(worktree, &["branch", "--move", "--", &branch, &new], QUICK).await?;
    if !moved.ok() {
        return Err(moved.failure());
    }
    // Without it the branch would be somebody else's, and only stay.
    mark::renamed(&marked, &new);
    Ok(NameResponse {
        branch: new,
        renamed: true,
    })
}

/// Pushed, as far as is known here, or meant to go there.
async fn is_on_a_remote(repo: At<'_>, branch: &str) -> Result<bool, FsError> {
    let there = format!("refs/remotes/*/{branch}");
    let args = ["for-each-ref", "--count=1", "--format=%(refname)", &there];
    let known = git(repo, &args, QUICK).await?;
    if !known.all()?.is_empty() {
        return Ok(true);
    }
    let merge = format!("branch.{branch}.merge");
    let merge = git(repo, &["config", &merge], QUICK).await?;
    Ok(merge.line() == Some(&format!("refs/heads/{branch}")))
}

/// The title as a branch, with -2, -3 … when another has it. `None` when it says
/// nothing in letters a branch is written with.
async fn free_name(repo: At<'_>, title: &str) -> Result<Option<String>, FsError> {
    let Some(name) = plain(title).map(short) else {
        return Ok(None);
    };
    for number in 1..=9 {
        let name = match number {
            1 => name.clone(),
            n => format!("{name}-{n}"),
        };
        let taken = exists(repo, &format!("refs/heads/{name}")).await?;
        if !taken && !is_on_a_remote(repo, &name).await? {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// Whole words only, unless the first is longer than that.
fn short(name: String) -> String {
    if name.len() <= MOST {
        return name;
    }
    let cut = &name[..=MOST];
    let end = cut.rfind('-').filter(|end| *end > 0).unwrap_or(MOST);
    cut[..end].to_string()
}

#[cfg(test)]
#[path = "title_tests.rs"]
mod tests;
