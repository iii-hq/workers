//! Where a call begins: at a folder somebody names, in some repository.

use std::path::PathBuf;
use std::sync::Arc;

use super::create::allowed;
use super::git::At;
use super::list::{Listed, cannot, listed};
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::functions::workspace::{WorkspaceValidateRequest, handle_validate};

/// A folder and the worktrees of its repository, the main checkout first. Git
/// works in the folder and in the main checkout, so both are [`allowed`].
pub struct Named {
    pub folder: PathBuf,
    pub main: PathBuf,
    pub all: Vec<Listed>,
}

/// Every call that is given a path starts here.
pub async fn named(path: &str, cfg: &Arc<ShellConfig>) -> Result<Named, FsError> {
    let request = WorkspaceValidateRequest { path: path.into() };
    let folder = PathBuf::from(handle_validate(request, cfg.clone()).await?.path);
    allowed(&folder, cfg)?;
    let all = listed(At { dir: &folder, cfg }).await?;
    let main = all
        .first()
        .ok_or_else(|| cannot(format!("{} is not in a git repository", folder.display())))?;
    let main = main.path.clone();
    allowed(&main, cfg)?;
    Ok(Named { folder, main, all })
}
