//! `shell::worktree::list`: the worktrees this worker made, for a page that
//! shows them.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::git::At;
use super::list::{Repository, gone, real};
use super::mark::Marks;
use super::sweep::last_use;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::functions::workspace::{WorkspaceValidateRequest, handle_validate};

pub const LIST_FN_ID: &str = "shell::worktree::list";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Any folder inside the repository, or inside one of its worktrees.
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ListResponse {
    /// Only those `shell::worktree::create` made.
    pub worktrees: Vec<MadeWorktree>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct MadeWorktree {
    /// The worktree's folder.
    pub path: String,
    /// The branch checked out there. Left out when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// When it was last used, in milliseconds since 1970, as
    /// `shell::worktree::sweep` counts it.
    pub last_used_at: u64,
    /// Its folder was deleted, and git still lists it. Left out otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folder_gone: bool,
}

/// Asks git once and looks at a few times per worktree, at none of its files.
pub async fn list(req: ListRequest, cfg: Arc<ShellConfig>) -> Result<ListResponse, FsError> {
    let request = WorkspaceValidateRequest { path: req.path };
    let from = PathBuf::from(handle_validate(request, cfg.clone()).await?.path);
    let repository = Repository::of(At {
        dir: &from,
        cfg: &cfg,
    })
    .await?;
    let marks = Marks::read(&repository.common);
    let made = repository.all.iter().filter_map(|wt| {
        let folder = real(&wt.path);
        let marked = marks.of(&folder)?;
        // Nothing left of it: it was removed at this very moment.
        let used = last_use(&folder, &marked.admin)?;
        Some(MadeWorktree {
            path: wt.path.to_string_lossy().into_owned(),
            branch: wt.branch.clone(),
            last_used_at: used.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64,
            folder_gone: gone(&wt.path),
        })
    });
    Ok(ListResponse {
        worktrees: made.collect(),
    })
}
