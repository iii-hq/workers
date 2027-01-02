use std::sync::Arc;

use super::super::create::create;
use super::super::testing::*;
use super::*;

fn keeping(keep_free_mb: u64) -> Arc<ShellConfig> {
    let mut cfg = ShellConfig::clone(&cfg());
    cfg.worktrees.keep_free_mb = keep_free_mb;
    Arc::new(cfg)
}

#[test]
fn what_is_needed_and_what_has_to_stay_free_both_count() {
    assert_eq!(no_room(10 * GB, Some(4 * GB), 6 * GB), None);
    let why = no_room(10 * GB, Some(4 * GB + 1), 6 * GB).unwrap();
    for part in [
        "needs about 4.0 GB",
        "10.0 GB are free",
        "6.0 GB have to stay free",
        "worktrees.keep_free_mb",
        "Keep free (MB) under Worktrees in the IDE settings",
    ] {
        assert!(why.contains(part), "{part}: {why}");
    }
    // Unknown, or shared: the limit still holds.
    assert_eq!(no_room(6 * GB, None, 6 * GB), None);
    assert!(no_room(6 * GB - 1, None, 6 * GB).is_some());
    assert!(no_room(6 * GB - 1, Some(0), 6 * GB).is_some());
    // More than the whole disk, and turned off.
    assert!(no_room(GB, Some(u64::MAX), 1).is_some());
    assert_eq!(no_room(0, Some(GB), 0), None);
    assert_eq!(size(1), "1 MB");
}

// Prevents: a limit that is set and does nothing, without a word.
#[test]
fn a_disk_that_does_not_answer_is_named() {
    let note = room(None, Some(GB), GB).unwrap().unwrap();
    assert!(note.contains("worktrees.keep_free_mb"), "{note}");
    // Nobody asked for a limit, or the disk answers.
    assert_eq!(room(None, Some(GB), 0).unwrap(), None);
    assert_eq!(room(Some(4 * GB), Some(GB), GB).unwrap(), None);
    assert_eq!(room(Some(GB), Some(GB), GB).unwrap_err().code, "S227");
}

#[test]
fn a_size_nobody_can_tell_is_named() {
    let note = room(Some(4 * GB), None, GB).unwrap().unwrap();
    assert!(note.contains("not counted"), "{note}");
    assert_eq!(room(Some(4 * GB), None, 0).unwrap(), None);
    assert_eq!(room(Some(GB - 1), None, GB).unwrap_err().code, "S227");
}

#[test]
fn ten_gigabytes_stay_free_unless_somebody_says_otherwise() {
    assert_eq!(ShellConfig::default().worktrees.keep_free_mb, 10_240);
    let set = serde_json::json!({ "worktrees": { "fast_checkout": false } });
    let cfg: ShellConfig = serde_json::from_value(set).unwrap();
    assert_eq!(cfg.worktrees.keep_free_mb, 10_240);
}

#[tokio::test]
async fn the_index_tells_what_a_checkout_takes() {
    let r = repos();
    let (web, bare) = (r.repo.join("web"), r.repo.with_file_name("bare.git"));
    std::fs::create_dir(&web).unwrap();
    commit(&r.repo, "web/large.txt", &"x".repeat(5000));
    // Not in git, so not in the next worktree either.
    write(&r.repo.join("untracked.txt"), "x");
    let cfg = cfg();
    let of = |dir| checkout_bytes(At { dir, cfg: &cfg });
    // One block for `base.txt` and two for the large one, from any folder.
    assert_eq!(of(&r.repo).await, Some(3 * BLOCK));
    assert_eq!(of(&web).await, Some(3 * BLOCK));
    let to = bare.to_string_lossy();
    sh(&r.repo, &["clone", "-q", "--bare", ".", &to]);
    assert_eq!(of(&bare).await, None);
}

#[cfg(unix)]
#[tokio::test]
async fn without_room_nothing_is_fetched_or_written() {
    let r = repos();
    let there = made(&r, "there").await;
    let known = sh(&r.repo, &["rev-parse", "origin/main"]);
    commit(&r.remote, "new.txt", "new on the remote");
    let full = keeping(u64::MAX);
    let err = create(ask(&r.repo, Some("a")), full.clone(), None, None)
        .await
        .unwrap_err();
    assert_eq!(err.code, "S227", "{}", err.message);
    assert!(err.message.contains("about 1 MB"), "{}", err.message);
    assert!(!r.repo.with_file_name("repo.a").exists());
    assert_eq!(branches(&r.repo), "main\nthere");
    assert_eq!(sh(&r.repo, &["rev-parse", "origin/main"]), known);

    // One that is there takes nothing more.
    let again = create(ask(&r.repo, Some("there")), full.clone(), None, None)
        .await
        .unwrap();
    assert_eq!(Path::new(&again.path), there);
    assert_eq!(again.disk, None);

    let bare = r.repo.with_file_name("bare.git");
    let to = bare.to_string_lossy();
    sh(&r.remote, &["clone", "-q", "--bare", ".", &to]);
    let err = create(ask(&bare, Some("a")), full, None, None)
        .await
        .unwrap_err();
    assert_eq!(err.code, "S227", "{}", err.message);
    assert!(err.message.contains("nobody can tell"), "{}", err.message);

    // With room it goes on.
    create(ask(&r.repo, Some("a")), keeping(1), None, None)
        .await
        .unwrap();
}

/// Where the disk can share files the second worktree takes nothing, on any
/// other as much as the first. What is said before has to fit in both cases.
#[tokio::test]
async fn the_answer_says_what_the_files_take() {
    let r = repos();
    let cfg = cfg();
    let at = |dir| At { dir, cfg: &cfg };
    let beside = r.repo.parent().unwrap();
    let cache = Arc::new(CheckoutCache::new(beside.join("kept")));
    let ordinary = DiskUse {
        bytes: BLOCK,
        shared: false,
    };
    let before = need(at(&r.repo), at(&r.repo), beside, Some(&*cache)).await;
    assert_eq!(before, Some(BLOCK));
    let first = create(
        ask(&r.repo, Some("a")),
        cfg.clone(),
        Some(cache.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(first.disk, Some(ordinary));
    cache.remember(Path::new(&first.path), &cfg).await;

    let before = need(at(&r.repo), at(&r.repo), beside, Some(&*cache)).await;
    let second = create(ask(&r.repo, Some("b")), cfg.clone(), Some(cache), None)
        .await
        .unwrap();
    let disk = second.disk.unwrap();
    assert_eq!(disk.bytes, if disk.shared { 0 } else { BLOCK });
    assert_eq!(before, Some(disk.bytes));
}
