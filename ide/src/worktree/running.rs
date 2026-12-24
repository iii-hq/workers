//! What still runs in a worktree. Without its folder a build or a server
//! breaks half-way, and what it writes is lost.

use std::path::{Path, PathBuf};

use super::list::real;
use crate::jobs;
use crate::pty::PtyManager;

/// As the rest of a sentence that starts with "it". `folder` as [`real`]
/// gives it.
pub async fn running(folder: &Path, terminals: Option<&PtyManager>) -> Option<String> {
    let inside = |dir: &PathBuf| real(dir).starts_with(folder);
    if jobs::live_folders().await.iter().any(inside) {
        return Some("has a background job running in it".into());
    }
    if let Some(terminals) = terminals
        && terminals.live_folders().await.iter().any(inside)
    {
        return Some("has a terminal open in it".into());
    }
    process_in(folder).map(|process| format!("has a process running in it, {process}"))
}

/// A process of the same user that works in `folder`. One whose folder cannot
/// be read is not counted.
#[cfg(target_os = "linux")]
fn process_in(folder: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: takes nothing, touches nothing and cannot fail.
    let me = unsafe { libc::geteuid() };
    let processes = std::fs::read_dir("/proc").ok()?.flatten();
    processes.map(|entry| entry.path()).find_map(|process| {
        let pid = process.file_name()?.to_str()?;
        if !pid.bytes().all(|b| b.is_ascii_digit()) || process.metadata().ok()?.uid() != me {
            return None;
        }
        if !process.join("cwd").read_link().ok()?.starts_with(folder) {
            return None;
        }
        let name = std::fs::read_to_string(process.join("comm")).unwrap_or_default();
        Some(format!("{} ({pid})", name.trim()))
    })
}

#[cfg(not(target_os = "linux"))]
fn process_in(_: &Path) -> Option<String> {
    None
}
