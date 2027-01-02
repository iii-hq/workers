//! Real repositories in temp folders, for the tests here.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::create::{CreateRequest, create};
use super::remove::{RemoveRequest, Removed, remove};
use crate::config::ShellConfig;

/// Git in `cwd`, as nobody in particular.
pub fn git_in(cwd: &Path) -> std::process::Command {
    let mut git = std::process::Command::new("git");
    // A hook that starts these tests has some, and they name its repository.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    git.args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        // Git tidies up in the background after a commit, and that would be a
        // process at work in the folder.
        .args(["-c", "commit.gpgsign=false", "-c", "maintenance.auto=false"])
        .current_dir(cwd);
    git
}

pub fn sh(cwd: &Path, args: &[&str]) -> String {
    let out = git_in(cwd).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn commit(cwd: &Path, file: &str, message: &str) -> String {
    std::fs::write(cwd.join(file), message).unwrap();
    sh(cwd, &["add", file]);
    sh(cwd, &["commit", "-q", "-m", message]);
    sh(cwd, &["rev-parse", "HEAD"])
}

/// A remote with one commit on `main`, and a clone of it.
pub struct Repos {
    pub dir: tempfile::TempDir,
    pub remote: PathBuf,
    pub repo: PathBuf,
}

pub fn repos() -> Repos {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let (remote, repo) = (top.join("remote"), top.join("repo"));
    std::fs::create_dir(&remote).unwrap();
    sh(&remote, &["init", "-q", "-b", "main"]);
    commit(&remote, "base.txt", "base");
    sh(&top, &["clone", "-q", "remote", "repo"]);
    Repos { dir, remote, repo }
}

pub fn cfg() -> Arc<ShellConfig> {
    let mut cfg = ShellConfig::default();
    cfg.fs.allow_unjailed = true;
    // It asks git in the background, and these tests look for what runs in a
    // worktree. `packages_tests` has its own.
    cfg.worktrees.packages = false;
    // Nobody knows how full the disk is a test runs on.
    cfg.worktrees.keep_free_mb = 0;
    Arc::new(cfg)
}

/// Only what is in `roots` is allowed.
pub fn inside(roots: &[&Path]) -> Arc<ShellConfig> {
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.host_roots = roots.iter().map(|root| root.to_path_buf()).collect();
    Arc::new(cfg)
}

/// What a call could change without a word: the branches and what else git keeps,
/// the worktrees, and the folders beside the repository.
pub fn state(r: &Repos) -> (String, String, Vec<PathBuf>) {
    let beside = std::fs::read_dir(r.repo.parent().unwrap()).unwrap();
    let mut beside: Vec<PathBuf> = beside.map(|entry| entry.unwrap().path()).collect();
    beside.sort();
    let refs = sh(&r.repo, &["for-each-ref"]);
    (refs, sh(&r.repo, &["worktree", "list"]), beside)
}

pub fn ask(path: &Path, branch: Option<&str>) -> CreateRequest {
    CreateRequest {
        path: path.to_string_lossy().into_owned(),
        branch: branch.map(str::to_string),
        base: None,
        from_remote: true,
        setup: None,
    }
}

/// A new worktree for `branch`, made by the worker.
pub async fn made(r: &Repos, branch: &str) -> PathBuf {
    let made = create(ask(&r.repo, Some(branch)), cfg(), None, None);
    PathBuf::from(made.await.unwrap().path)
}

/// As Cargo writes it into `target`.
pub const CACHE_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n# Made by cargo.\n";

/// A file with its folders.
pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn take(folder: &Path, dry_run: bool) -> RemoveRequest {
    RemoveRequest {
        path: folder.to_string_lossy().into_owned(),
        dry_run,
        nobody_there: true,
    }
}

pub async fn goes(folder: &Path) -> Removed {
    let removed = remove(take(folder, false), cfg(), None).await.unwrap();
    assert!(!folder.exists(), "{}", folder.display());
    removed
}

/// Refused for what would be lost, with all of it still there. The code tells
/// it from a refusal by git itself, which is only the second line.
pub async fn stays(folder: &Path, why: &str) {
    let err = remove(take(folder, false), cfg(), None).await.unwrap_err();
    assert_eq!(err.code, "S224", "{}", err.message);
    assert!(err.message.contains(why), "{why}: {}", err.message);
    assert!(folder.join(".git").exists(), "{why}");
}

pub fn branches(repo: &Path) -> String {
    sh(
        repo,
        &["branch", "--sort=refname", "--format=%(refname:short)"],
    )
}

/// Ignored in every worktree of the repository.
pub fn ignore(r: &Repos, what: &str) {
    fs::create_dir_all(r.repo.join(".git/info")).unwrap();
    fs::write(r.repo.join(".git/info/exclude"), what).unwrap();
}

pub fn admin(folder: &Path) -> PathBuf {
    PathBuf::from(sh(folder, &["rev-parse", "--absolute-git-dir"]))
}
