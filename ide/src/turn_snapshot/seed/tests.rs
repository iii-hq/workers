use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::{SnapshotRepo, copy_index};
use crate::quiet_git::testing::{git, plain, repository};

async fn open(root: &Path) -> SnapshotRepo {
    let store = root.parent().unwrap().join("store");
    SnapshotRepo::open_with(&store.join("repos"), root, &store, None)
        .await
        .unwrap()
}

async fn compare(root: &Path, fast: bool) {
    let repo = open(root).await;
    let prefix = git(root, &["rev-parse", "--show-prefix"]);
    let tree = git(
        root,
        &[
            "rev-parse",
            &format!("HEAD:{}", prefix.trim_end_matches('/')),
        ],
    );
    let original = root.join(git(root, &["rev-parse", "--git-path", "index"]));
    let saved = fs::read(&original).ok();
    let (cold, copied) = (repo.index_path("cold"), repo.index_path("copy"));
    repo.seed(&cold, &tree, false).await;
    assert_eq!(
        repo.seed_from_checkout(&copied, &tree).await.is_some(),
        fast
    );
    assert_eq!(copied.exists(), fast);
    if fast {
        let list = ["ls-files", "--stage", "-z"];
        assert_eq!(
            repo.git(Some(&cold), &list).await.unwrap(),
            repo.git(Some(&copied), &list).await.unwrap()
        );
    }
    // On a refusal "copy" still has no index. Exercise the normal fallback.
    let expected = repo.snapshot("cold", u64::MAX, 0).await.unwrap();
    assert_eq!(repo.snapshot("copy", u64::MAX, 0).await.unwrap(), expected);
    assert_eq!(fs::read(original).ok(), saved);
}

#[tokio::test]
async fn a_clean_seed_keeps_stats_before_the_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("file", "body")]);
    compare(&root, true).await;
    let repo = open(&root).await;
    let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    let temp = repo.checkout_seed(&tree).await.unwrap();
    let cold = repo.index_path("bare");
    repo.git(Some(&cold), &["read-tree", &tree]).await.unwrap();
    let stats = ["ls-files", "--debug"];
    let bare = repo.git(Some(&cold), &stats).await.unwrap();
    assert!(String::from_utf8(bare).unwrap().contains("mtime: 0:0"));
    let copied = repo.git(Some(&temp), &stats).await.unwrap();
    assert!(!String::from_utf8(copied).unwrap().contains("mtime: 0:0"));
    // An explicit refresh writes the stats even with GIT_OPTIONAL_LOCKS=0.
    repo.git(Some(&cold), super::REFRESH).await.unwrap();
    assert_eq!(
        repo.git(Some(&cold), &stats).await.unwrap(),
        repo.git(Some(&temp), &stats).await.unwrap()
    );
}

#[tokio::test]
async fn only_head_decides_what_stays_tracked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(
        &root,
        &[
            (".gitignore", "ignored*\n"),
            ("file", "one"),
            ("gone", "two"),
            ("staged", "three"),
            ("mode", "four"),
            ("empty", ""),
        ],
    );
    symlink("file", root.join("link")).unwrap();
    fs::write(root.join("ignored-tracked"), "kept").unwrap();
    git(&root, &["add", "-f", "link", "ignored-tracked"]);
    git(&root, &["commit", "-qm", "tracked"]);
    fs::remove_file(root.join("gone")).unwrap();
    fs::set_permissions(root.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("file"), "other").unwrap();
    fs::write(root.join("new"), "new").unwrap();
    fs::write(root.join("staged"), "index").unwrap();
    fs::write(root.join("ignored-new"), "excluded").unwrap();
    fs::write(root.join("intent"), "new").unwrap();
    git(&root, &["add", "-f", "staged", "ignored-new"]);
    git(&root, &["rm", "--cached", "empty"]);
    git(&root, &["add", "-N", "intent", "empty"]);
    git(&root, &["rm", "--cached", "ignored-tracked"]);
    fs::write(root.join("staged"), "disk").unwrap();
    let repo = open(&root).await;
    let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    let seed = repo.checkout_seed(&tree).await.unwrap();
    let debug = repo
        .git(Some(&seed), &["ls-files", "--debug", "empty"])
        .await
        .unwrap();
    assert!(String::from_utf8(debug).unwrap().contains("flags: 0"));
    compare(&root, true).await;
}

#[tokio::test]
async fn a_linked_checkout_has_its_own_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    let linked = dir.path().join("linked");
    repository(&root, &[("a", "old")]);
    git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
            "HEAD",
        ],
    );
    git(&root, &["update-index", "--assume-unchanged", "a"]);
    fs::write(linked.join("a"), "changed").unwrap();
    compare(&linked, true).await;
}

#[tokio::test]
async fn a_submodule_can_move() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    let nested = root.join("nested");
    repository(&root, &[("a", "one")]);
    repository(&nested, &[("a", "two")]);
    fs::write(
        root.join(".gitmodules"),
        "[submodule \"nested\"]\n path = nested\n url = ./nested\n",
    )
    .unwrap();
    git(&root, &["add", ".gitmodules", "nested"]);
    git(&root, &["commit", "-qm", "gitlink"]);
    git(&root, &["submodule", "absorbgitdirs"]);
    git(&nested, &["commit", "--allow-empty", "-qm", "next"]);
    compare(&root, true).await;
}

#[tokio::test]
async fn a_same_size_edit_at_the_index_time_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "hello")]);
    let path = root.join("a");
    let index = root.join(".git/index");
    let then = SystemTime::UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_789);
    File::open(&path).unwrap().set_modified(then).unwrap();
    git(&root, &["update-index", "-q", "--refresh"]);
    File::open(&index).unwrap().set_modified(then).unwrap();
    fs::write(&path, "world").unwrap();
    File::open(&path).unwrap().set_modified(then).unwrap();
    let temp = copy_index(&index, dir.path()).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), then);
    assert_eq!(
        fs::metadata(&temp).unwrap().modified().unwrap(),
        fs::metadata(&index).unwrap().modified().unwrap()
    );
    compare(&root, true).await;
}

#[tokio::test]
async fn line_endings_follow_the_snapshot_settings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "hello\n")]);
    git(&root, &["config", "core.autocrlf", "true"]);
    fs::write(root.join("a"), "hello\r\n").unwrap();
    git(&root, &["add", "--renormalize", "a"]);
    compare(&root, false).await;
}

#[tokio::test]
async fn attributes_can_change_the_blob_without_touching_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "hello\r\n")]);
    fs::write(root.join(".gitattributes"), "a text\n").unwrap();
    compare(&root, true).await;
}

#[tokio::test]
async fn a_subdirectory_cannot_borrow_the_whole_index() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "one")]);
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("sub/a"), "two").unwrap();
    git(&root, &["add", "sub"]);
    git(&root, &["commit", "-qm", "sub"]);
    compare(&root.join("sub"), false).await;
}

async fn refuses(flag: &str, files: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "one")]);
    git(&root, &[&["update-index", flag][..], files].concat());
    fs::write(root.join("a"), "different").unwrap();
    compare(&root, false).await;
}

#[tokio::test]
async fn a_split_index_is_left_alone() {
    refuses("--split-index", &[]).await;
}

#[tokio::test]
async fn skip_worktree_cannot_hide_an_edit() {
    refuses("--skip-worktree", &["a"]).await;
}

#[tokio::test]
async fn assume_unchanged_cannot_hide_an_edit() {
    refuses("--assume-unchanged", &["a"]).await;
}

#[tokio::test]
async fn a_sparse_index_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "one")]);
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("other/b"), "two").unwrap();
    git(&root, &["add", "other"]);
    git(&root, &["commit", "-qm", "other"]);
    git(
        &root,
        &["sparse-checkout", "init", "--cone", "--sparse-index"],
    );
    git(&root, &["sparse-checkout", "set", "--cone"]);
    assert!(!root.join("other").exists());
    compare(&root, false).await;
}

#[tokio::test]
async fn an_unfinished_merge_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    repository(&root, &[("a", "one")]);
    git(&root, &["checkout", "-qb", "side"]);
    fs::write(root.join("a"), "two").unwrap();
    git(&root, &["commit", "-qam", "two"]);
    git(&root, &["checkout", "-q", "main"]);
    fs::write(root.join("a"), "three").unwrap();
    git(&root, &["commit", "-qam", "three"]);
    assert!(!plain(&root, &["merge", "side"], "").status.success());
    assert!(!git(&root, &["ls-files", "-u"]).is_empty());
    compare(&root, false).await;
}

#[tokio::test]
async fn missing_or_damaged_indexes_are_left_alone() {
    for damaged in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        repository(&root, &[("a", "one")]);
        let index = root.join(".git/index");
        fs::remove_file(&index).unwrap();
        if damaged {
            fs::write(&index, "not an index").unwrap();
        }
        compare(&root, false).await;
    }
}

#[tokio::test]
async fn cached_directories_are_not_copied() {
    refuses("--untracked-cache", &[]).await;
}

#[tokio::test]
async fn fsmonitor_data_is_not_copied() {
    refuses("--fsmonitor", &[]).await;
}

#[test]
fn different_comparison_rules_need_a_cold_seed() {
    for setting in [
        "core.filemode\nfalse",
        "core.trustctime\nfalse",
        "core.symlinks\nfalse",
        "core.checkstat\nminimal",
        "core.autocrlf\ninput",
        "extensions.objectformat\nsha256",
    ] {
        assert!(super::shared_rules(setting).is_none(), "{setting}");
    }
    for setting in ["filter.a.clean\ncat", "core.ignorecase\ntrue"] {
        let shared = super::shared_rules(setting);
        assert!(shared.is_some(), "{setting}");
        assert_ne!(shared, super::shared_rules(""), "{setting}");
    }
    assert_eq!(
        super::shared_rules("core.ignorecase\nfalse"),
        super::shared_rules("")
    );
}
