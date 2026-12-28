use std::fs;

use super::super::clone_dir::probe;
use super::super::overview::{ListRequest, list};
use super::super::testing::*;
use super::*;

const MB: u64 = 1 << 20;

/// A megabyte that is really on the disk, and what it takes there.
fn megabyte(path: &Path) -> u64 {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![7_u8; MB as usize]).unwrap();
    fs::File::open(path).unwrap().sync_all().unwrap();
    OnDisk::of(&path.symlink_metadata().unwrap()).bytes
}

async fn of(folder: &Path) -> Result<UsageResponse, FsError> {
    let path = folder.to_string_lossy().into_owned();
    usage(UsageRequest { path }, cfg()).await
}

#[tokio::test]
async fn only_what_is_nowhere_else_is_freed() {
    let r = repos();
    let folder = made(&r, "a").await;
    let empty = of(&folder).await.unwrap();
    assert!(empty.complete && empty.frees_bytes > 0, "{empty:?}");
    assert_eq!(empty.linked_bytes, 0);

    // A file of its own, and one with two names that are both in here.
    let own = megabyte(&folder.join("target/own"));
    let twice = megabyte(&folder.join("target/twice"));
    fs::hard_link(folder.join("target/twice"), folder.join("again")).unwrap();
    // A package manager's store, and a link to something large.
    let store = r.repo.with_file_name("store");
    let stored = megabyte(&store.join("package"));
    fs::create_dir(folder.join("node_modules")).unwrap();
    fs::hard_link(store.join("package"), folder.join("node_modules/package")).unwrap();
    std::os::unix::fs::symlink(&store, folder.join("node_modules/store")).unwrap();

    let full = of(&folder).await.unwrap();
    assert!(full.complete, "{full:?}");
    assert_eq!(full.linked_bytes, stored);
    let more = full.frees_bytes - empty.frees_bytes;
    // The two folders and the link take a little themselves.
    let most = own + twice + MB / 2;
    assert!((own + twice..most).contains(&more), "{more}: {full:?}");
}

#[test]
fn a_file_with_a_hole_counts_what_it_takes() {
    let dir = tempfile::tempdir().unwrap();
    let file = fs::File::create(dir.path().join("sparse")).unwrap();
    file.set_len(64 * MB).unwrap();
    let there = OnDisk::of(&file.metadata().unwrap()).bytes;
    let usage = measure(dir.path(), LIMIT);
    assert!(usage.frees_bytes < there + MB, "{usage:?}");
}

#[test]
fn a_disk_that_shares_files_gives_only_a_limit() {
    let dir = tempfile::tempdir().unwrap();
    let can_share = probe(dir.path()).is_some();
    let usage = measure(dir.path(), LIMIT);
    assert!(usage.at_most || !can_share, "{usage:?}");
}

#[test]
fn it_stops_when_it_takes_too_long() {
    let dir = tempfile::tempdir().unwrap();
    megabyte(&dir.path().join("a/large"));
    let usage = measure(dir.path(), Duration::ZERO);
    assert!(!usage.complete && usage.frees_bytes < MB, "{usage:?}");
    assert!(!measure(&dir.path().join("none"), LIMIT).complete);
}

#[tokio::test]
async fn only_a_marked_worktree_is_measured() {
    let r = repos();
    let folder = made(&r, "a").await;
    fs::create_dir(folder.join("web")).unwrap();
    for other in [&r.repo, &folder.join("web")] {
        assert_eq!(of(other).await.unwrap_err().code, "S210");
    }
    let mut cfg = ShellConfig::clone(&cfg());
    cfg.fs.host_roots = vec![r.repo.clone()];
    let path = folder.to_string_lossy().into_owned();
    let err = usage(UsageRequest { path }, Arc::new(cfg)).await;
    assert_eq!(err.unwrap_err().code, "S215");
}

#[tokio::test]
async fn the_list_has_every_marked_worktree() {
    let r = repos();
    let (a, b) = (made(&r, "a").await, made(&r, "feat/b").await);
    let by_hand = r.repo.with_file_name("by-hand");
    let path = by_hand.to_string_lossy();
    sh(&r.repo, &["worktree", "add", "-q", "-b", "mine", &path]);
    sh(&a, &["switch", "-q", "--detach"]);
    fs::remove_dir_all(&b).unwrap();

    // Asked from one of them.
    let path = a.to_string_lossy().into_owned();
    let answer = list(ListRequest { path }, cfg()).await.unwrap();
    let mut answer = serde_json::to_value(answer).unwrap();
    let worktrees = answer["worktrees"].as_array_mut().unwrap();
    let now = crate::jobs::now_ms();
    for worktree in worktrees.iter_mut() {
        let used = worktree["last_used_at"].take().as_u64().unwrap();
        assert!(used.abs_diff(now) < 3_600_000, "{used} {now}");
    }
    worktrees.sort_by_key(|worktree| worktree["path"].to_string());
    let expected = serde_json::json!([
        { "path": a, "last_used_at": null },
        { "path": b, "branch": "feat/b", "last_used_at": null, "folder_gone": true },
    ]);
    assert_eq!(serde_json::json!(worktrees), expected);
}

/// The folder that is named and the main checkout both count.
#[tokio::test]
async fn nothing_is_said_of_a_repository_outside_the_host_roots() {
    let r = repos();
    let folder = made(&r, "a").await;
    let path = folder.to_string_lossy().into_owned();
    // The worktree is inside, its repository is not; or nothing of it is.
    for roots in [&folder, &r.remote] {
        let cfg = inside(&[roots]);
        let listed = list(ListRequest { path: path.clone() }, cfg.clone()).await;
        assert_eq!(listed.unwrap_err().code, "S215");
        let used = usage(UsageRequest { path: path.clone() }, cfg).await;
        assert_eq!(used.unwrap_err().code, "S215");
    }
    let both = inside(&[&folder, &r.repo]);
    let listed = list(ListRequest { path }, both).await.unwrap();
    assert_eq!(listed.worktrees.len(), 1);
}
