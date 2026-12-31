//! The disk is asked before a worktree is made. In a file of its own, as it
//! runs on Windows too, where the worker's other tests do not compile.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use ide::config::ShellConfig;
use ide::worktree::{CreateRequest, CreateResponse, create, free_bytes};

fn git(cwd: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    // A hook that starts these tests has some, and they name its repository.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    let out = git
        .args(who)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?}: {said}");
}

/// A repository with one file, in a folder of its own.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    fs::write(repo.join("base.txt"), "base").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    (dir, repo)
}

/// The worktree `repo.a`, while `keep_free_mb` has to stay free.
async fn made(repo: &Path, keep_free_mb: u64) -> Result<CreateResponse, &'static str> {
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.allow_unjailed = true;
    cfg.worktrees.keep_free_mb = keep_free_mb;
    let ask = CreateRequest {
        path: repo.to_string_lossy().into_owned(),
        branch: Some("a".into()),
        base: None,
        from_remote: false,
        setup: None,
    };
    create(ask, Arc::new(cfg), None, None)
        .await
        .map_err(|e| e.code)
}

#[test]
fn a_disk_says_what_is_free() {
    let (dir, repo) = repo();
    let free = free_bytes(&repo).unwrap();
    assert!(free > 0);
    assert_eq!(free_bytes(&dir.path().join("not-there")), None);
    #[cfg(windows)]
    {
        let script = "[IO.DriveInfo]::new((Get-Location).Drive.Name).AvailableFreeSpace";
        let mut ask = Command::new("powershell");
        let ask = ask
            .args(["-NoProfile", "-Command", script])
            .current_dir(&repo);
        let said = String::from_utf8(ask.output().unwrap().stdout).unwrap();
        let said: u64 = said.trim().parse().unwrap();
        // Something else can write meanwhile.
        assert!(free.abs_diff(said) < 1 << 30, "{free}, Windows says {said}");
    }
}

#[tokio::test]
async fn a_worktree_is_only_made_while_enough_stays_free() {
    let (_dir, repo) = repo();
    let folder = repo.with_file_name("repo.a");
    assert_eq!(made(&repo, u64::MAX).await.unwrap_err(), "S227");
    assert!(!folder.exists());
    let worktree = made(&repo, 1).await.unwrap();
    assert!(folder.join("base.txt").exists());
    assert_eq!(worktree.note, None);
}

#[tokio::test]
async fn a_size_nobody_can_tell_is_named() {
    let (_dir, repo) = repo();
    let bare = repo.with_file_name("bare.git");
    let to = bare.to_string_lossy();
    git(&repo, &["clone", "-q", "--bare", ".", &to]);
    let note = made(&bare, 1).await.unwrap().note.unwrap();
    assert!(note.contains("worktrees.keep_free_mb"), "{note}");
}
