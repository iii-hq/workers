//! The repository's own hooks around a new worktree: whose they are, and starting
//! one where git is not to do it.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(any(not(unix), test))]
use super::git::git_for;
use super::git::{At, Output, QUICK, git};
#[cfg(unix)]
use super::git::{LAST_CHANCE, started_in, watch};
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
    _relative: bool,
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
    watch(child, limit, LAST_CHANCE, setup, None)
        .await
        .map(Some)
}

#[cfg(not(unix))]
pub use run_with_git as run_hook;

/// Only git knows how to start a script on Windows. Give it the main
/// checkout's hooks folder only when it would look in the new one.
#[cfg(any(not(unix), test))]
pub async fn run_with_git(
    at: At<'_>,
    hook: &Path,
    relative: bool,
    args: &[&str],
    limit: Duration,
    setup: Option<&Setup>,
) -> Result<Option<Output>, FsError> {
    let (Some(folder), Some(name)) = (hook.parent(), hook.file_name()) else {
        return Ok(None);
    };
    let folder = format!("core.hooksPath={}", folder.display());
    let name = name.to_string_lossy();
    let mut run: Vec<&str> = Vec::new();
    if relative {
        run.extend(["-c", folder.as_str()]);
    }
    run.extend(["hook", "run", "--ignore-missing", name.as_ref(), "--"]);
    run.extend_from_slice(args);
    git_for(at, &run, limit, setup, None).await.map(Some)
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn git_only_passes_on_a_hooks_folder_when_it_needs_one() {
    use super::testing::{cfg, made, repos, sh, write};
    use std::os::unix::fs::PermissionsExt;

    let r = repos();
    let folder = made(&r, "a").await;
    let config = cfg();
    let at = |dir| At { dir, cfg: &config };
    let absolute = r.repo.with_file_name("hooks");
    for setting in [None, absolute.to_str(), Some(".hooks")] {
        if let Some(path) = setting {
            sh(&r.repo, &["config", "core.hooksPath", path]);
        }
        let hooks = hooks_of(at(&r.repo)).await.unwrap();
        let hook = hooks.file("post-checkout").unwrap();
        write(&hook, "#!/bin/sh\necho \"$GIT_CONFIG_PARAMETERS\" > seen\n");
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = run_with_git(at(&folder), &hook, hooks.relative(), &[], QUICK, None)
            .await
            .unwrap()
            .unwrap();
        assert!(out.ok(), "{}", out.stderr);
        let seen = folder.join("seen");
        let value = std::fs::read_to_string(&seen).unwrap();
        assert_eq!(
            value.contains("core.hooksPath"),
            setting == Some(".hooks"),
            "{value}"
        );
        std::fs::remove_file(seen).unwrap();
    }
}
