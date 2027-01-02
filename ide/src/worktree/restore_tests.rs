use std::fs;

use super::super::create::create;
use super::super::testing::*;
use super::*;

fn back(path: &Path, dry_run: bool) -> RestoreRequest {
    RestoreRequest {
        path: path.to_string_lossy().into_owned(),
        dry_run,
    }
}

async fn comes_back(path: &Path) -> CreateResponse {
    restore(back(path, false), cfg(), None).await.unwrap()
}

async fn refused(path: &Path, code: &str, why: &str) {
    let err = restore(back(path, false), cfg(), None).await.unwrap_err();
    assert_eq!(err.code, code, "{}", err.message);
    assert!(err.message.contains(why), "{why}: {}", err.message);
}

/// `create`, then a commit in a subfolder that is pushed, then `remove`.
async fn worked_in(r: &Repos, branch: &str) -> (PathBuf, String) {
    let folder = made(r, branch).await;
    fs::create_dir(folder.join("web")).unwrap();
    let tip = commit(&folder, "web/app.txt", "work");
    sh(&folder, &["push", "-q", "origin", branch]);
    (folder, tip)
}

#[tokio::test]
async fn a_removed_worktree_comes_back_with_its_branch_at_its_last_commit() {
    let r = repos();
    let (folder, tip) = worked_in(&r, "feat/a").await;
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("feat/a"));
    // Merged and deleted there, and git has cleaned up since.
    sh(&r.remote, &["branch", "-D", "feat/a"]);
    sh(&r.repo, &["fetch", "-q", "--prune"]);
    sh(&r.repo, &["gc", "-q", "--prune=now"]);
    assert_eq!(branches(&r.repo), "main");

    // Only a look: nothing is there afterwards.
    let asked = folder.join("web");
    let look = restore(back(&asked, true), cfg(), None).await.unwrap();
    assert_eq!((look.branch.as_str(), look.created), ("feat/a", true));
    assert!(!folder.exists());
    assert_eq!(branches(&r.repo), "main");
    let kept = "refs/iii/worktrees/repo%2Efeat-a/feat%2Fa";
    assert_eq!(sh(&r.repo, &["rev-parse", kept]), tip);

    let made = comes_back(&asked).await;
    assert_eq!(made.path, folder.to_string_lossy());
    assert_eq!(made.folder, asked.to_string_lossy());
    assert_eq!((made.branch.as_str(), made.created), ("feat/a", true));
    assert_eq!(made.commit.as_ref(), Some(&tip));
    assert_eq!(sh(&folder, &["rev-parse", "HEAD"]), tip);
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
    assert_eq!(sh(&r.repo, &["for-each-ref", "refs/iii"]), "");

    // It is this worker's again: with its commit on a remote it may go.
    sh(&folder, &["push", "-q", "origin", "feat/a"]);
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("feat/a"));
}

#[tokio::test]
async fn create_brings_a_removed_branch_back_unless_given_a_base() {
    let r = repos();
    let (folder, tip) = worked_in(&r, "feat/a").await;
    goes(&folder).await;
    sh(&r.remote, &["branch", "-D", "feat/a"]);
    sh(&r.repo, &["fetch", "-q", "--prune"]);
    let made = create(ask(&r.repo, Some("feat/a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(made.commit.as_ref(), Some(&tip));
    assert_eq!(sh(&folder, &["rev-parse", "HEAD"]), tip);
    assert!(made.note.unwrap().contains("last commit"));
    assert_eq!(sh(&r.repo, &["for-each-ref", "refs/iii"]), "");

    sh(&folder, &["push", "-q", "origin", "feat/a"]);
    goes(&folder).await;
    let mut req = ask(&r.repo, Some("feat/a"));
    req.base = Some("main".into());
    let made = create(req, cfg(), None, None).await.unwrap();
    assert_eq!(
        sh(&folder, &["rev-parse", "HEAD"]),
        sh(&r.repo, &["rev-parse", "main"])
    );
    assert!(made.note.unwrap().contains(&tip));
    assert_eq!(
        sh(
            &r.repo,
            &["rev-parse", "refs/iii/worktrees/repo%2Efeat-a/feat%2Fa"]
        ),
        tip
    );
}

/// The agent took another branch in there, so the folder's name says nothing.
#[tokio::test]
async fn it_comes_back_on_the_branch_it_was_on_and_not_the_one_in_its_name() {
    let r = repos();
    let folder = made(&r, "chat-1").await;
    sh(&folder, &["switch", "-q", "-c", "fix/login"]);
    let tip = commit(&folder, "fix.txt", "fix");
    sh(&folder, &["push", "-q", "origin", "fix/login"]);
    assert_eq!(goes(&folder).await.branch, None);
    // The branch stayed, and went on.
    sh(&r.repo, &["switch", "-q", "fix/login"]);
    refused(&folder, "S210", "fix/login is checked out at").await;
    let newer = commit(&r.repo, "more.txt", "more");
    assert_ne!(tip, newer);
    sh(&r.repo, &["switch", "-q", "main"]);

    let made = comes_back(&folder).await;
    assert_eq!((made.branch.as_str(), made.commit), ("fix/login", None));
    assert_eq!(sh(&folder, &["rev-parse", "HEAD"]), newer);
    // That branch is the person's: it stays when the worktree goes again.
    sh(&folder, &["push", "-q", "origin", "fix/login"]);
    assert_eq!(goes(&folder).await.branch, None);
}

#[tokio::test]
async fn a_folder_deleted_by_hand_comes_back_with_what_was_staged() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "own.txt", "only here");
    fs::write(folder.join("base.txt"), "staged").unwrap();
    sh(&folder, &["add", "base.txt"]);
    let admin = admin(&folder);
    fs::remove_dir_all(&folder).unwrap();

    let made = comes_back(&folder).await;
    assert_eq!((made.branch.as_str(), made.created), ("a", true));
    assert_eq!(self::admin(&folder), admin);
    assert_eq!(
        fs::read_to_string(folder.join("own.txt")).unwrap(),
        "only here"
    );
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "M  base.txt");
    // The mark is still there, so what would be lost still keeps it.
    stays(&folder, "it has uncommitted changes").await;
}

/// `git worktree remove` by hand leaves nothing but the branch.
#[tokio::test]
async fn without_a_note_the_folders_name_tells_the_branch_while_only_one_fits() {
    let r = repos();
    let folder = made(&r, "feat/a").await;
    sh(&r.repo, &["worktree", "remove", &folder.to_string_lossy()]);
    sh(&r.repo, &["branch", "feat-a"]);
    refused(&folder, "S223", "can be made again").await;
    sh(&r.repo, &["branch", "-D", "feat-a"]);
    assert_eq!(comes_back(&folder).await.branch, "feat/a");
}

#[tokio::test]
async fn nothing_is_made_where_nobody_knows_a_worktree() {
    let r = repos();
    for name in ["repo.never", "other", ".hidden", "missing/repo.a"] {
        let folder = r.repo.with_file_name(name);
        refused(&folder, "S223", "can be made again").await;
        assert!(!folder.exists(), "{name}");
    }
    let folder = made(&r, "a").await;
    refused(&folder, "S210", "is there").await;
    // On no branch: nobody can tell where its next commit should go.
    sh(&folder, &["switch", "-q", "--detach"]);
    fs::remove_dir_all(&folder).unwrap();
    refused(&folder, "S210", "was on no branch").await;
}

/// Two tabs send at once: one makes it, the other gets the same.
#[tokio::test]
async fn asked_for_twice_at_once_it_is_made_once() {
    let r = repos();
    let (folder, _) = worked_in(&r, "a").await;
    goes(&folder).await;
    let (one, two) = tokio::join!(comes_back(&folder), comes_back(&folder));
    assert_eq!((&one.path, &one.branch), (&two.path, &two.branch));
    assert!(one.created != two.created);
}

/// Another engine's worker is at it, or a person locked it: its files can be
/// somewhere else right now.
#[tokio::test]
async fn one_that_is_locked_is_left_alone() {
    let r = repos();
    let folder = made(&r, "a").await;
    let place = r.repo.with_file_name("elsewhere");
    fs::rename(&folder, &place).unwrap();
    let path = folder.to_string_lossy().into_owned();
    sh(&r.repo, &["worktree", "lock", &path]);
    refused(&folder, "S210", "is locked").await;
    assert!(!folder.exists());
    sh(&r.repo, &["worktree", "unlock", &path]);
    comes_back(&folder).await;
    let locked = sh(&r.repo, &["worktree", "list", "--porcelain"]);
    assert!(!locked.contains("locked"), "{locked}");
}

/// `feat/a` was made anew from main: the old commit is nowhere else.
#[tokio::test]
async fn what_a_new_branch_of_that_name_does_not_have_stays_noted() {
    let r = repos();
    let (folder, tip) = worked_in(&r, "feat/a").await;
    goes(&folder).await;
    sh(&r.repo, &["branch", "feat/a", "main"]);
    let made = comes_back(&folder).await;
    assert_eq!(made.branch, "feat/a");
    let kept = sh(
        &r.repo,
        &["for-each-ref", "--format=%(objectname)", "refs/iii"],
    );
    assert_eq!(kept, tip);
}

#[tokio::test]
async fn a_newer_worktree_in_that_place_replaces_the_note() {
    let r = repos();
    let (folder, tip) = worked_in(&r, "feat/a").await;
    goes(&folder).await;
    let made = create(ask(&r.repo, Some("feat-a")), cfg(), None, None)
        .await
        .unwrap();
    assert_eq!(PathBuf::from(made.path), folder);
    let note = made.note.unwrap();
    assert!(note.contains("feat/a") && note.contains(&tip), "{note}");
    let path = folder.to_string_lossy().into_owned();
    sh(&r.repo, &["worktree", "remove", &path]);
    assert_eq!(comes_back(&folder).await.branch, "feat-a");
}

/// `repo` and `repo.a` are both there, and both could have had `repo.a.b`.
#[tokio::test]
async fn a_note_in_one_repository_counts_more_than_a_name_in_another() {
    let r = repos();
    let top = r.repo.parent().unwrap().to_path_buf();
    sh(&r.repo, &["branch", "a.b"]);
    sh(&top, &["clone", "-q", "remote", "repo.a"]);
    let other = top.join("repo.a");
    let made = create(ask(&other, Some("b")), cfg(), None, None)
        .await
        .unwrap();
    let folder = PathBuf::from(made.path);
    assert_eq!(folder, top.join("repo.a.b"));
    goes(&folder).await;
    assert_eq!(comes_back(&folder).await.branch, "b");
}

#[tokio::test]
async fn an_unfinished_merge_is_named() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "base.txt", "one side");
    commit(&r.repo, "base.txt", "the other");
    let merge = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["merge", "main"])
        .current_dir(&folder)
        .output()
        .unwrap();
    assert!(!merge.status.success());
    fs::remove_dir_all(&folder).unwrap();
    let note = comes_back(&folder).await.note.unwrap();
    assert!(note.contains("A merge was not finished there"), "{note}");
    sh(&folder, &["checkout", "-m", "--", "base.txt"]);
    let text = fs::read_to_string(folder.join("base.txt")).unwrap();
    assert!(text.contains("one side") && text.contains("the other"));
}

/// The repository beside the folder counts too, wherever a link leads.
#[cfg(unix)]
#[tokio::test]
async fn nothing_comes_back_from_a_repository_outside_the_host_roots() {
    let r = repos();
    sh(&r.repo, &["branch", "a"]);
    let open = r.repo.with_file_name("open");
    fs::create_dir(&open).unwrap();
    std::os::unix::fs::symlink(&r.repo, open.join("repo")).unwrap();
    let before = state(&r);
    for dry_run in [true, false] {
        let request = back(&open.join("repo.a"), dry_run);
        assert!(restore(request, inside(&[&open]), None).await.is_err());
        let request = back(&r.repo.with_file_name("repo.a"), dry_run);
        let error = restore(request, inside(&[&r.repo]), None).await;
        assert_eq!(error.unwrap_err().code, "S215");
    }
    assert!(!open.join("repo.a").exists());
    assert_eq!(state(&r), before);
}

#[tokio::test]
async fn a_folder_outside_the_allowed_ones_is_refused() {
    let r = repos();
    let (folder, _) = worked_in(&r, "a").await;
    goes(&folder).await;
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.host_roots = vec![r.repo.to_string_lossy().into_owned().into()];
    let err = restore(back(&folder, false), Arc::new(cfg), None)
        .await
        .unwrap_err();
    assert_eq!(err.code, "S215", "{}", err.message);
    assert!(!folder.exists());
}

/// A worker of another engine fills it again. When it dies, the lock goes.
#[tokio::test]
async fn one_that_is_being_filled_is_left_alone_and_a_dead_lock_goes() {
    let r = repos();
    let folder = made(&r, "a").await;
    let admin = admin(&folder);
    fs::remove_dir_all(&folder).unwrap();
    let filling = Filling::begin(&folder, &admin).unwrap();
    refused(&folder, "S210", "is locked").await;
    // Its removal by another worker ends here too, with all that is new.
    fs::create_dir(&folder).unwrap();
    let path = folder.to_string_lossy().into_owned();
    let removed = std::process::Command::new("git")
        .args(["worktree", "remove", "--", &path])
        .current_dir(&r.repo)
        .output()
        .unwrap();
    assert!(!removed.status.success() && admin.exists());
    fs::remove_dir(&folder).unwrap();
    // As after a crash: git's lock is there, and nobody holds it.
    let left = fs::read(admin.join("locked")).unwrap();
    drop(filling);
    fs::write(admin.join("locked"), left).unwrap();
    comes_back(&folder).await;
    assert!(!admin.join("locked").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_branch_that_could_not_be_noted_stays() {
    let r = repos();
    let (folder, _) = worked_in(&r, "a").await;
    // A ref of this name leaves no room for any below it.
    sh(&r.repo, &["update-ref", "refs/iii/worktrees", "main"]);
    assert_eq!(goes(&folder).await.branch, None);
    assert_eq!(branches(&r.repo), "a\nmain");
    assert_eq!(comes_back(&folder).await.branch, "a");
}

#[tokio::test]
async fn one_that_was_on_no_branch_leaves_no_note() {
    let r = repos();
    let (folder, _) = worked_in(&r, "a").await;
    goes(&folder).await;
    comes_back(&folder).await;
    sh(&folder, &["push", "-q", "origin", "a"]);
    sh(&folder, &["switch", "-q", "--detach"]);
    goes(&folder).await;
    assert_eq!(sh(&r.repo, &["for-each-ref", "refs/iii"]), "");
}
