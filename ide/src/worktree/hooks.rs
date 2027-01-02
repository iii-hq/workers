//! The repository's own hooks around a new worktree: whose they are, and starting
//! one where git is not to do it.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(not(unix))]
use super::git::git_for;
use super::git::{At, Output, QUICK, git};
#[cfg(unix)]
use super::git::{started_in, watch};
use super::setup::Setup;
use crate::fs::error::FsError;

/// The repository's hooks, as its main checkout has them.
pub struct Hooks {
    /// `None` while they are turned off.
    folder: Option<PathBuf>,
    /// `core.hooksPath` is relative, often a folder in the repository itself.
    /// Git looks it up in the checkout it works in, so a new worktree's hooks
    /// would come from the branch it starts from.
    relative: bool,
}

impl Hooks {
    /// For a git that makes a worktree. Where git finds the hooks by itself it
    /// gets no setting at all: whatever `-c` says also holds for every git a hook
    /// starts, in other repositories and submodules too. A relative folder is
    /// turned off, and [`post_checkout`](super::create::post_checkout) starts
    /// the main checkout's hook afterwards.
    pub fn settings(&self) -> &'static [&'static str] {
        if self.relative {
            &["-c", "core.hooksPath=/dev/null"]
        } else {
            &[]
        }
    }

    /// Git is not to run `post-checkout` itself.
    pub fn relative(&self) -> bool {
        self.relative
    }

    /// Where the hook of this name would be.
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        self.folder.as_ref().map(|folder| folder.join(name))
    }
}

pub async fn hooks_of(repo: At<'_>) -> Result<Hooks, FsError> {
    let end = ['\r', '\n'];
    // As a path: `~/hooks` is not a relative one.
    let args = ["config", "--type=path", "core.hooksPath"];
    let set = git(repo, &args, QUICK).await?;
    let relative = match set.code {
        Some(0) => {
            let folder = set.stdout.trim_end_matches(end);
            if folder.is_empty() {
                let (folder, relative) = (None, false);
                return Ok(Hooks { folder, relative });
            }
            !Path::new(folder).is_absolute()
        }
        Some(1) => false,
        _ => return Err(set.failure()),
    };
    let args = ["rev-parse", "--path-format=absolute", "--git-path", "hooks"];
    let out = git(repo, &args, QUICK).await?;
    // Only the end of the line goes: a folder's name can end in a space.
    let folder = out.stdout.trim_end_matches(end);
    if !out.ok() || folder.is_empty() {
        return Err(out.failure());
    }
    Ok(Hooks {
        folder: Some(folder.into()),
        relative,
    })
}

/// Starts a hook in the worktree `at`, as `git worktree add` starts its
/// `post-checkout`: without a word about which repository this is, as the hook can
/// run git in another one. `None` when there is no such hook, or it is not
/// executable.
#[cfg(unix)]
pub async fn run_hook(
    at: At<'_>,
    hook: &Path,
    args: &[&str],
    limit: Duration,
    setup: Option<&Setup>,
) -> Result<Option<Output>, FsError> {
    use std::os::unix::fs::PermissionsExt;
    let runs = |file: std::fs::Metadata| file.is_file() && file.permissions().mode() & 0o111 != 0;
    if !hook.metadata().is_ok_and(runs) {
        return Ok(None);
    }
    let hook = hook.to_string_lossy();
    let start = |program: &[&str]| -> Result<_, FsError> {
        let argv: Vec<String> = program.iter().chain(args).map(|a| a.to_string()).collect();
        let mut cmd = started_in(at, &argv)?;
        // Nobody reads what it says, and it can say a lot.
        cmd.env_remove("GIT_CONFIG_PARAMETERS")
            .stdout(std::process::Stdio::null());
        Ok(cmd.spawn())
    };
    let child = match start(&[&hook])? {
        // A script without its first line: git gives it to `sh`, too.
        Err(e) if e.raw_os_error() == Some(libc::ENOEXEC) => start(&["/bin/sh", &hook])?,
        child => child,
    };
    let child = child.map_err(|e| FsError::new("S216", format!("{hook} failed to start: {e}")))?;
    watch(child, limit, setup, None).await.map(Some)
}

/// Only git knows how to start a script here.
#[cfg(not(unix))]
pub async fn run_hook(
    at: At<'_>,
    hook: &Path,
    args: &[&str],
    limit: Duration,
    setup: Option<&Setup>,
) -> Result<Option<Output>, FsError> {
    let (Some(folder), Some(name)) = (hook.parent(), hook.file_name()) else {
        return Ok(None);
    };
    let folder = format!("core.hooksPath={}", folder.display());
    let name = name.to_string_lossy();
    let run = [
        "-c",
        &folder,
        "hook",
        "run",
        "--ignore-missing",
        &name,
        "--",
    ];
    let all = [&run[..], args].concat();
    git_for(at, &all, limit, setup, None).await.map(Some)
}
