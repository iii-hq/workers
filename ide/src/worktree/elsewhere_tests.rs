use std::fs;

use super::super::testing::*;

/// Here `origin/a` still has the commit, until somebody prunes.
#[tokio::test]
async fn a_branch_deleted_on_the_remote_holds_nothing_any_more() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "never merged");
    sh(&folder, &["push", "-q", "origin", "a"]);
    sh(&r.remote, &["branch", "-q", "-D", "a"]);
    sh(&r.repo, &["rev-parse", "--verify", "origin/a"]);
    stays(&folder, "it has a commit that is neither on a remote").await;
    assert_eq!(branches(&r.repo), "a\nmain");
}

#[tokio::test]
async fn a_remote_that_cannot_be_asked_holds_nothing_either() {
    let r = repos();
    let (new, pushed) = (made(&r, "new").await, made(&r, "pushed").await);
    commit(&pushed, "a.txt", "pushed");
    sh(&pushed, &["push", "-q", "origin", "pushed"]);
    let url = r.remote.to_string_lossy();
    sh(&r.repo, &["remote", "set-url", "origin", "/nowhere/at/all"]);
    stays(&pushed, "it has a commit that is neither on a remote").await;
    // What the default branch has, it has without a network as well.
    goes(&new).await;

    // Asked again, but told to look at one branch only: the others here can
    // be as old as they like.
    sh(&r.repo, &["remote", "set-url", "origin", &url]);
    let one = "+refs/heads/main:refs/remotes/origin/main";
    sh(&r.repo, &["config", "remote.origin.fetch", one]);
    stays(&pushed, "it has a commit that is neither on a remote").await;
    let every = "+refs/heads/*:refs/remotes/origin/*";
    sh(&r.repo, &["config", "remote.origin.fetch", every]);
    goes(&pushed).await;
}

#[tokio::test]
async fn a_commit_left_without_a_branch_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    sh(&folder, &["switch", "-q", "--detach"]);
    let lone = commit(&folder, "lone.txt", "lone");
    sh(&folder, &["switch", "-q", "a"]);
    stays(&folder, "it has a commit in its log that is on no branch").await;
    // Any branch will do, also one that is only here.
    sh(&r.repo, &["branch", "rescued", &lone]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_commit_that_was_amended_does_not_keep_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "first try");
    sh(&folder, &["commit", "-q", "--amend", "-m", "second try"]);
    // Looked at another branch meanwhile, and at a commit `main` has.
    sh(&folder, &["switch", "-q", "--detach", "origin/main"]);
    sh(&folder, &["switch", "-q", "a"]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_branch_two_worktrees_have_keeps_both() {
    let r = repos();
    let folder = made(&r, "a").await;
    let twin = r.repo.with_file_name("twin");
    let to = twin.to_string_lossy();
    sh(&r.repo, &["worktree", "add", "-q", "--force", &to, "a"]);
    stays(
        &folder,
        "it has its branch checked out in another worktree too",
    )
    .await;
    sh(&r.repo, &["worktree", "remove", &to]);
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("a"));
}

/// Its branches are files in the very folder git runs in.
#[tokio::test]
async fn a_bare_repository_is_judged_the_same() {
    let mut r = repos();
    let bare = r.repo.with_file_name("proj.git");
    let to = bare.to_string_lossy().into_owned();
    sh(&r.remote, &["clone", "-q", "--bare", ".", &to]);
    r.repo = bare;
    // No longer packed away in one file.
    let main = sh(&r.repo, &["rev-parse", "main"]);
    fs::write(r.repo.join("refs/heads/main"), format!("{main}\n")).unwrap();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "a");
    stays(&folder, "it has a commit that is neither on a remote").await;
    let tip = sh(&folder, &["rev-parse", "HEAD"]);
    sh(&r.repo, &["update-ref", "refs/heads/main", &tip]);
    assert_eq!(goes(&folder).await.branch.as_deref(), Some("a"));
}
