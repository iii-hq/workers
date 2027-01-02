use std::fs;

use super::super::testing::*;
use super::*;

#[tokio::test]
async fn a_worktree_nothing_gets_lost_with_goes_with_its_branch_and_mark() {
    let r = repos();
    ignore(&r, "target/\nnode_modules/\n.env\nlatest\n");
    let folder = made(&r, "feat/a").await;
    // Ignored, and nothing that is only here: what Cargo and a package manager
    // make again, a link, and a copy of what the main checkout has.
    let outside = r.repo.with_file_name("outside.txt");
    write(&outside, "behind a link");
    write(&r.repo.join(".env"), "KEY=1");
    write(&folder.join(".env"), "KEY=1");
    write(&folder.join("target/CACHEDIR.TAG"), CACHE_TAG);
    write(&folder.join("target/debug/big"), "a build");
    write(&folder.join("old/node_modules/x/index.js"), "x");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, folder.join("latest")).unwrap();
    let admin = admin(&folder);
    let common = r.repo.join(".git");
    let marked = mark::of(&common, &folder).unwrap();
    let start = Some(sh(&folder, &["rev-parse", "HEAD"]));
    assert_eq!(
        (marked.mark.branch.as_str(), marked.mark.start),
        ("feat/a", start)
    );

    let removed = goes(&folder).await;
    assert_eq!(removed.path, folder.to_string_lossy());
    assert_eq!(removed.branch.as_deref(), Some("feat/a"));
    assert_eq!(branches(&r.repo), "main");
    assert!(!admin.exists());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "behind a link");
    // The name is free again.
    assert_eq!(made(&r, "feat/a").await, folder);
}

#[tokio::test]
async fn a_repository_in_a_tracked_folder_keeps_the_worktree() {
    let r = repos();
    fs::create_dir_all(r.remote.join("lib/src")).unwrap();
    commit(&r.remote, "lib/src/a", "tracked by both");
    let folder = made(&r, "a").await;
    for dir in ["lib", "lib/src"] {
        let inner = folder.join(dir);
        sh(&inner, &["init", "-q"]);
        sh(&inner, &["add", "."]);
        sh(&inner, &["commit", "-qm", "only here"]);
        let tip = sh(&inner, &["rev-parse", "HEAD"]);
        assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
        stays(&folder, &format!("another git repository inside it, {dir}")).await;
        assert_eq!(sh(&inner, &["rev-parse", "HEAD"]), tip);
        fs::remove_dir_all(inner.join(".git")).unwrap();
    }
    goes(&folder).await;
}

// Prevents: commits deleted for good that are only in a clone inside `node_modules`.
#[tokio::test]
async fn a_clone_in_a_folder_that_can_be_made_again_keeps_it() {
    let r = repos();
    ignore(&r, "target/\nnode_modules/\n");
    let folder = made(&r, "a").await;
    write(&folder.join("target/CACHEDIR.TAG"), CACHE_TAG);
    write(&folder.join("web/node_modules/x/index.js"), "x");
    for at in ["web/node_modules/@acme/ui", "target/clone"] {
        let clone = folder.join(at);
        fs::create_dir_all(&clone).unwrap();
        sh(&clone, &["init", "-q"]);
        let why = format!("it has ignored files that are nowhere else, such as {at}");
        stays(&folder, &why).await;
        fs::remove_dir_all(&clone).unwrap();
    }
    goes(&folder).await;
}

// Prevents: a program the repository's settings name that starts because a
// clean-up looks whether a worktree can go.
#[cfg(unix)]
#[tokio::test]
async fn looking_starts_nothing_the_settings_name() {
    let programs = crate::quiet_git::testing::Programs::new();
    let r = repos();
    let folder = made(&r, "a").await;
    write(
        &r.repo.join(".git/info/attributes"),
        "base.txt filter=own\n",
    );
    for (setting, name, then) in [
        ("filter.own.clean", "clean", "cat"),
        ("core.fsmonitor", "watcher", "exit 1"),
    ] {
        sh(&r.repo, &["config", setting, &programs.add(name, then)]);
    }
    // The same content with another time: git has to read it.
    write(&folder.join("base.txt"), "base");
    remove(take(&folder, true), cfg(), None).await.unwrap();
    assert_eq!(programs.ran(), Vec::<String>::new());
    // A plain git starts both.
    sh(&folder, &["--no-optional-locks", "status"]);
    assert_eq!(programs.ran(), ["clean", "watcher"]);
    goes(&folder).await;
    assert_eq!(programs.ran(), Vec::<String>::new());
}

// Prevents: a worktree with Git LFS files that never goes, because with their
// filter off they look changed.
#[cfg(unix)]
#[tokio::test]
async fn a_file_with_a_filter_keeps_it_only_when_somebody_wrote_it() {
    let r = repos();
    sh(
        &r.repo,
        &["config", "filter.f.clean", "sed s/shown/stored/"],
    );
    sh(
        &r.repo,
        &["config", "filter.f.smudge", "sed s/stored/shown/"],
    );
    write(&r.repo.join(".git/info/attributes"), "*.f filter=f\n");
    commit(&r.remote, "a.f", "stored 1\n");
    let folder = made(&r, "a").await;
    let file = folder.join("a.f");
    assert_eq!(fs::read_to_string(&file).unwrap(), "shown 1\n");
    write(&file, "shown 2\n");
    stays(&folder, "it has uncommitted changes").await;
    // Written in the same second as git's index.
    fs::remove_file(&file).unwrap();
    sh(&folder, &["checkout", "-q", "--", "a.f"]);
    goes(&folder).await;
}

#[tokio::test]
async fn files_git_does_not_have_keep_it() {
    let r = repos();
    sh(&r.repo, &["config", "status.showUntrackedFiles", "no"]);
    let folder = made(&r, "a").await;
    fs::write(folder.join("new.txt"), "new").unwrap();
    stays(&folder, "it has untracked files").await;
    sh(&folder, &["add", "new.txt"]);
    stays(&folder, "it has uncommitted changes").await;
    sh(&folder, &["reset", "-q", "--hard"]);
    fs::write(folder.join("base.txt"), "edited").unwrap();
    fs::write(folder.join("new.txt"), "new").unwrap();
    stays(
        &folder,
        "it has uncommitted changes and has untracked files",
    )
    .await;
    assert_eq!(
        fs::read_to_string(folder.join("base.txt")).unwrap(),
        "edited"
    );
}

/// Git's status is empty then, and `git worktree remove` deletes the edits.
#[tokio::test]
async fn changes_git_was_told_not_to_show_keep_it() {
    let r = repos();
    for (branch, flag) in [("a", "--assume-unchanged"), ("b", "--skip-worktree")] {
        let folder = made(&r, branch).await;
        sh(&folder, &["update-index", flag, "base.txt"]);
        fs::write(folder.join("base.txt"), "edited").unwrap();
        assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
        stays(&folder, "such as base.txt").await;
    }
}

#[tokio::test]
async fn commits_that_are_only_here_keep_it_until_they_are_pushed() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "one.txt", "one");
    stays(&folder, "it has a commit that is neither on a remote").await;
    commit(&folder, "two.txt", "two");
    stays(&folder, "it has 2 commits that are neither on a remote").await;
    assert_eq!(branches(&r.repo), "a\nmain");
    sh(&folder, &["push", "-q", "origin", "a"]);
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("a"));

    // No branch has these, and the worktree's own log of them goes with it.
    let folder = made(&r, "b").await;
    sh(&folder, &["switch", "-q", "--detach"]);
    commit(&folder, "lone.txt", "lone");
    stays(&folder, "a commit that is neither").await;
}

/// The pull request's branch is gone from the remote, whose `main` has its
/// changes in one commit. The local `main` does not know yet.
#[tokio::test]
async fn a_squash_merged_branch_goes() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "first try");
    commit(&folder, "a.txt", "second try");
    sh(&folder, &["push", "-q", "origin", "a"]);
    sh(&r.remote, &["merge", "-q", "--squash", "a"]);
    sh(&r.remote, &["commit", "-q", "-m", "a, squashed"]);
    sh(&r.remote, &["branch", "-q", "-D", "a"]);
    commit(&r.remote, "later.txt", "later");
    sh(&r.repo, &["fetch", "-q", "--prune"]);
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("a"));
    assert_eq!(branches(&r.repo), "main");
}

#[tokio::test]
async fn commits_that_only_look_merged_keep_it() {
    let r = repos();
    // A driver that drops the branch's side.
    sh(&r.repo, &["config", "merge.ours.driver", "true"]);
    fs::write(r.repo.join(".gitattributes"), "* merge=ours\n").unwrap();
    let folder = made(&r, "a").await;
    commit(&folder, "base.txt", "theirs");
    commit(&r.repo, "base.txt", "mine");
    stays(&folder, "a commit that is neither").await;

    // Two commits that undo each other leave nothing to merge.
    let folder = made(&r, "b").await;
    commit(&folder, "base.txt", "a try");
    commit(&folder, "base.txt", "base");
    stays(&folder, "2 commits that are neither").await;
}

#[tokio::test]
async fn a_lock_or_a_git_at_work_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    let path = folder.to_string_lossy();
    sh(&r.repo, &["worktree", "lock", "--reason", "mine", &path]);
    stays(&folder, "it is locked").await;
    sh(&r.repo, &["worktree", "unlock", &path]);
    let lock = admin(&folder).join("index.lock");
    fs::write(&lock, "").unwrap();
    stays(&folder, "it is being changed by another git").await;
    fs::remove_file(&lock).unwrap();
    goes(&folder).await;
}

/// Git's status is empty in each of these, and git itself would delete them.
#[tokio::test]
async fn an_unfinished_operation_keeps_it() {
    let r = repos();
    commit(&r.remote, "second.txt", "second");
    sh(&r.remote, &["switch", "-q", "-c", "other"]);
    commit(&r.remote, "other.txt", "other");
    sh(&r.remote, &["switch", "-q", "main"]);
    sh(&r.repo, &["fetch", "-q"]);

    let merging = made(&r, "merging").await;
    let merge = ["merge", "-q", "--no-commit", "--no-ff", "-s", "ours"];
    sh(&merging, &[&merge[..], &["origin/other"]].concat());
    let bisecting = made(&r, "bisecting").await;
    sh(&bisecting, &["bisect", "start"]);
    let rebasing = made(&r, "rebasing").await;
    let stopped = git_in(&rebasing)
        .args(["rebase", "--exec", "false", "HEAD~1"])
        .output()
        .unwrap();
    assert!(!stopped.status.success());

    for (folder, what) in [
        (&merging, "it has a merge in progress"),
        (&bisecting, "it has a bisect in progress"),
        (&rebasing, "it has a rebase in progress"),
    ] {
        assert_eq!(sh(folder, &["status", "--porcelain"]), "");
        stays(folder, what).await;
    }
}

// Prevents: a branch going with a name that only leads to it.
#[tokio::test]
async fn a_branch_that_another_name_leads_to_stays() {
    let r = repos();
    sh(&r.repo, &["branch", "keep"]);
    sh(
        &r.repo,
        &["symbolic-ref", "refs/heads/a", "refs/heads/keep"],
    );
    let tip = sh(&r.repo, &["rev-parse", "keep"]);
    let config = cfg();
    let repo = At {
        dir: &r.repo,
        cfg: &config,
    };
    assert!(drop_branch(repo, "a", &tip).await.unwrap());
    assert_eq!(sh(&r.repo, &["branch", "--list", "a"]), "");
    assert_eq!(sh(&r.repo, &["rev-parse", "keep"]), tip);
}

// Prevents: a new file that goes because git was told to look elsewhere.
#[tokio::test]
async fn one_whose_files_git_does_not_look_at_stays() {
    let r = repos();
    let folder = made(&r, "a").await;
    sh(&r.repo, &["config", "extensions.worktreeConfig", "true"]);
    let main = r.repo.to_string_lossy();
    sh(&folder, &["config", "--worktree", "core.worktree", &main]);
    write(&folder.join("new.txt"), "new");
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
    stays(&folder, "it has a core.worktree setting").await;
    assert!(folder.join("new.txt").exists());
    sh(
        &folder,
        &["config", "--worktree", "--unset", "core.worktree"],
    );
    stays(&folder, "it has untracked files").await;
    fs::remove_file(folder.join("new.txt")).unwrap();
    goes(&folder).await;
}

#[tokio::test]
async fn a_worktree_inside_keeps_it() {
    let r = repos();
    // Ignored, so that git's status says nothing of it.
    ignore(&r, "deep/\n");
    let folder = made(&r, "a").await;
    sh(
        &folder,
        &["worktree", "add", "-q", "-b", "inner", "deep/inner"],
    );
    stays(&folder, "it has another worktree inside it").await;
    sh(&folder, &["worktree", "remove", "deep/inner"]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_submodule_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    let remote = r.remote.to_string_lossy();
    let add = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
    sh(&folder, &[&add[..], &[&*remote, "mod"]].concat());
    sh(&folder, &["commit", "-q", "-m", "a submodule"]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    stays(&folder, "it has a submodule checked out, mod").await;
    // Its repository, and with it its commits, outlives its files.
    sh(&folder, &["submodule", "--quiet", "deinit", "-f", "mod"]);
    stays(&folder, "it has the repository of a submodule").await;
    // Git's status says nothing of this file.
    fs::write(folder.join("mod/stray.txt"), "stray").unwrap();
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
    stays(&folder, "it has a submodule checked out, mod").await;
}

#[tokio::test]
async fn a_branch_that_is_not_the_worktrees_own_stays() {
    let r = repos();
    // There before the worktree was.
    sh(&r.repo, &["branch", "theirs"]);
    let folder = made(&r, "theirs").await;
    assert_eq!(goes(&folder).await.branch, None);

    // Another one is checked out by now.
    let folder = made(&r, "a").await;
    sh(&folder, &["switch", "-q", "-c", "next"]);
    assert_eq!(goes(&folder).await.branch, None);

    // It became the default branch.
    let folder = made(&r, "trunk").await;
    sh(&folder, &["push", "-q", "origin", "trunk"]);
    sh(&r.repo, &["fetch", "-q"]);
    sh(&r.repo, &["remote", "set-head", "origin", "trunk"]);
    assert_eq!(goes(&folder).await.branch, None);
    assert_eq!(branches(&r.repo), "a\nmain\nnext\ntheirs\ntrunk");
}

/// The commit is on no list yet when the worktree goes.
#[tokio::test]
async fn a_branch_that_moved_in_the_meantime_stays() {
    let r = repos();
    let old = sh(&r.repo, &["rev-parse", "main"]);
    sh(&r.repo, &["switch", "-q", "-c", "a"]);
    commit(&r.repo, "late.txt", "late");
    sh(&r.repo, &["switch", "-q", "main"]);
    let cfg = cfg();
    let repo = At {
        dir: &r.repo,
        cfg: &cfg,
    };
    assert!(!drop_branch(repo, "a", &old).await.unwrap());
    // Nor one that is checked out.
    assert!(!drop_branch(repo, "main", &old).await.unwrap());
    assert_eq!(branches(&r.repo), "a\nmain");
}

#[tokio::test]
async fn only_a_marked_worktree_is_removed() {
    let r = repos();
    let folder = r.repo.with_file_name("by-hand");
    let path = folder.to_string_lossy();
    sh(&r.repo, &["worktree", "add", "-q", "-b", "a", &path]);
    let web = made(&r, "b").await.join("web");
    fs::create_dir(&web).unwrap();
    for (path, why) in [
        (&folder, "not made by this worker's"),
        (&r.repo, "main checkout"),
        (&web, "not a worktree's own folder"),
    ] {
        let err = remove(take(path, false), cfg(), None).await.unwrap_err();
        assert_eq!(err.code, "S210", "{}", err.message);
        assert!(err.message.contains(why), "{}", err.message);
        assert!(path.exists());
    }
}

#[tokio::test]
async fn a_dry_run_gives_the_same_answer_and_changes_nothing() {
    let r = repos();
    let folder = made(&r, "a").await;
    let list = ["worktree", "list", "--porcelain"];
    let before = (sh(&r.repo, &list), branches(&r.repo));
    let said = remove(take(&folder, true), cfg(), None).await.unwrap();
    assert!(folder.join("base.txt").exists());
    assert_eq!((sh(&r.repo, &list), branches(&r.repo)), before);
    assert_eq!(goes(&folder).await, said);
}

#[tokio::test]
async fn two_calls_at_once_remove_it_once() {
    let r = repos();
    let folder = made(&r, "a").await;
    let (a, b) = tokio::join!(
        remove(take(&folder, false), cfg(), None),
        remove(take(&folder, false), cfg(), None)
    );
    let (won, lost) = if a.is_ok() { (a, b) } else { (b, a) };
    assert_eq!(won.unwrap().branch.as_deref(), Some("a"));
    assert_eq!(lost.unwrap_err().code, "S211");
    assert_eq!(branches(&r.repo), "main");
}

#[tokio::test]
async fn a_worktree_whose_folder_is_gone_goes_too() {
    let r = repos();
    let folder = made(&r, "v1.2").await;
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("v1.2"));
    assert_eq!(branches(&r.repo), "main");

    // Git still has what was staged there.
    let folder = made(&r, "b").await;
    fs::write(folder.join("staged.txt"), "staged").unwrap();
    sh(&folder, &["add", "staged.txt"]);
    fs::remove_dir_all(&folder).unwrap();
    let err = remove(take(&folder, false), cfg(), None).await.unwrap_err();
    assert_eq!(err.code, "S224", "{}", err.message);
    assert!(err.message.contains("staged changes"), "{}", err.message);
    assert_eq!(branches(&r.repo), "b\nmain");

    // And a submodule's repository, with the commits in it.
    let folder = made(&r, "c").await;
    fs::create_dir(admin(&folder).join("modules")).unwrap();
    fs::remove_dir_all(&folder).unwrap();
    let err = remove(take(&folder, false), cfg(), None).await.unwrap_err();
    let why = "the repository of a submodule";
    assert!(err.message.contains(why), "{}", err.message);
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_behind_a_link_keeps_its_files() {
    let r = repos();
    let folder = made(&r, "a").await;
    let elsewhere = r.repo.with_file_name("elsewhere");
    fs::rename(&folder, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    stays(&folder, "it is no longer the folder git made for it").await;
    assert!(elsewhere.join("base.txt").exists());
}

/// The folder that is named and the main checkout count as well.
#[tokio::test]
async fn one_of_a_repository_outside_the_host_roots_stays() {
    let r = repos();
    let folder = made(&r, "a").await;
    let before = state(&r);
    // The worktree is inside, its repository is not; or nothing of it is.
    for roots in [&folder, &r.remote] {
        for dry_run in [false, true] {
            let error = remove(take(&folder, dry_run), inside(&[roots]), None).await;
            assert_eq!(error.unwrap_err().code, "S215");
        }
    }
    // Its folder is gone, and the repository beside it is outside.
    fs::rename(&folder, r.repo.with_file_name("moved")).unwrap();
    let gone = remove(take(&folder, false), inside(&[&r.remote]), None).await;
    assert!(gone.is_err());
    fs::rename(r.repo.with_file_name("moved"), &folder).unwrap();
    assert_eq!(state(&r), before);
    goes(&folder).await;
}

#[tokio::test]
async fn a_folder_outside_the_host_roots_is_left_alone() {
    let r = repos();
    let folder = made(&r, "a").await;
    let mut cfg = ShellConfig::default();
    cfg.worktrees.packages = false;
    cfg.fs.host_roots = vec![r.repo.clone()];
    let err = remove(take(&folder, false), Arc::new(cfg), None)
        .await
        .unwrap_err();
    assert_eq!(err.code, "S215", "{}", err.message);
    assert!(folder.join("base.txt").exists());
}
