//! Finding the repository of a worktree whose folder is gone.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::git::At;
use super::list::{Listed, gone, listed};
use crate::config::ShellConfig;
use crate::functions::workspace::{WorkspaceValidateRequest, handle_validate};

/// Every repository `folder` can have been a worktree of, with its worktrees:
/// `<repo>` or `<repo>.git` beside `<repo>.<branch>`. None while the folder is
/// there.
pub async fn repositories_beside(
    folder: &Path,
    cfg: &Arc<ShellConfig>,
) -> Vec<(PathBuf, Vec<Listed>)> {
    let mut found = Vec::new();
    let Some(name) = folder.file_name().and_then(|name| name.to_str()) else {
        return found;
    };
    if !folder.is_absolute() || !gone(folder) {
        return found;
    }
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
            {
                found.push((dir, all));
            }
        }
    }
    found
}
