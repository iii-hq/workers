//! A chat may have changed agents or used entries no longer configured.
use std::{fs, io, path::Path};

use super::{ManagerOptions, chat_folder, profiles};
use crate::gateway::files;

pub(crate) async fn forget(options: &ManagerOptions, chat: &str) {
    let name = chat_folder(chat);
    let base = options
        .gateway_profiles
        .clone()
        .unwrap_or_else(|| iii_worker_paths::project_path("data"));
    let roots: Vec<_> = profiles()
        .filter(|kind| kind.per_chat)
        .map(|kind| kind.root(options))
        .collect();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        for root in roots {
            report(remove(&root, &base, &name));
        }
    })
    .await
    {
        tracing::warn!(%error, "could not finish cleaning up gateway folders");
    }
}

fn remove(root: &Path, base: &Path, name: &str) -> io::Result<()> {
    files::direct(root, base)?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            report(fs::remove_dir_all(entry.path().join(name)));
        }
    }
    Ok(())
}

fn report(result: io::Result<()>) {
    if let Err(error) = result
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, "could not remove a deleted chat's gateway folder");
    }
}
