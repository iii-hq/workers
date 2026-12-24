//! Real repositories in temp folders, for the tests here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::create::{CreateRequest, create};
use crate::config::ShellConfig;

pub fn sh(cwd: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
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
    Arc::new(cfg)
}

pub fn ask(path: &Path, branch: Option<&str>) -> CreateRequest {
    CreateRequest {
        path: path.to_string_lossy().into_owned(),
        branch: branch.map(str::to_string),
        base: None,
        from_remote: true,
    }
}

/// A new worktree for `branch`, made by the worker.
pub async fn made(r: &Repos, branch: &str) -> PathBuf {
    let made = create(ask(&r.repo, Some(branch)), cfg(), None);
    PathBuf::from(made.await.unwrap().path)
}
