use std::fs;

use super::super::remove::remove;
use super::super::testing::*;

/// Here `origin/a` still has the commit, until somebody prunes. That is the
/// person's to do: nothing of theirs changes, and none of their hooks runs.
#[cfg(unix)]
#[tokio::test]
async fn a_branch_deleted_on_the_remote_holds_nothing_any_more() {
    use std::os::unix::fs::PermissionsExt;
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "never merged");
    sh(&folder, &["push", "-q", "origin", "a"]);
    sh(&r.remote, &["branch", "-q", "-D", "a"]);
    commit(&r.remote, "new.txt", "new on the remote");
    let hook = r.repo.join(".git/hooks/reference-transaction");
    let ran = r.repo.with_file_name("ran");
    write(&hook, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let refs = ["for-each-ref"];
    let before = sh(&r.repo, &refs);
    assert!(before.contains("refs/remotes/origin/a"), "{before}");

    let dry = remove(take(&folder, true), cfg(), None).await;
    assert_eq!(dry.unwrap_err().code, "S224");
    stays(&folder, "it has a commit that is neither on a remote").await;
    assert_eq!(sh(&r.repo, &refs), before);
    assert!(!ran.exists());
}

/// The remote has the commit all the same, but not where it was.
#[tokio::test]
async fn a_branch_that_moved_on_there_counts_after_the_next_fetch() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "a");
    sh(&folder, &["push", "-q", "origin", "a"]);
    sh(&r.remote, &["switch", "-q", "a"]);
    commit(&r.remote, "b.txt", "somebody else's");
    stays(&folder, "it has a commit that is neither on a remote").await;
    sh(&r.repo, &["fetch", "-q"]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_remote_that_does_not_answer_holds_nothing_either() {
    let r = repos();
    let (new, pushed) = (made(&r, "new").await, made(&r, "pushed").await);
    commit(&pushed, "a.txt", "pushed");
    sh(&pushed, &["push", "-q", "origin", "pushed"]);
    // Its address stays the same.
    let gone = r.remote.with_file_name("unplugged");
    fs::rename(&r.remote, &gone).unwrap();
    stays(&pushed, "neither on a remote (did not answer: origin)").await;
    // What the default branch has, it has without a network as well.
    goes(&new).await;
    fs::rename(&gone, &r.remote).unwrap();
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
    sh(&folder, &["commit", "-q", "--amend", "-m", "third try"]);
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
// Prevents: a local branch that is called like a remote's, taken for that one.
#[tokio::test]
async fn a_default_branch_called_like_a_remotes_counts() {
    let r = repos();
    sh(&r.repo, &["remote", "remove", "origin"]);
    sh(&r.repo, &["branch", "-m", "origin/main"]);
    sh(&r.repo, &["config", "init.defaultBranch", "origin/main"]);
    let folder = made(&r, "a").await;
    let tip = commit(&folder, "new.txt", "new");
    sh(&r.repo, &["merge", "-q", "--ff-only", &tip]);
    goes(&folder).await;
}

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

#[tokio::test]
async fn only_the_remotes_it_was_made_with_are_asked() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "a.txt", "a");
    let other = r.repo.with_file_name("other");
    let to = other.to_string_lossy().into_owned();
    sh(&r.remote, &["clone", "-q", "--bare", ".", &to]);
    let own = sh(&r.repo, &["config", "remote.origin.url"]);
    // The same name at another address, in the settings or by a rule there.
    sh(&r.repo, &["remote", "set-url", "origin", &to]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    stays(&folder, "or with another address: origin").await;
    sh(&r.repo, &["remote", "set-url", "origin", &own]);
    let rule = format!("url.{to}.insteadOf");
    sh(&r.repo, &["config", &rule, &own]);
    stays(&folder, "or with another address: origin").await;
    sh(&r.repo, &["config", "--unset", &rule]);
    // One that was added since.
    sh(&r.repo, &["remote", "add", "new", &to]);
    sh(&r.repo, &["fetch", "-q", "new"]);
    stays(&folder, "or with another address: new").await;
    sh(&folder, &["push", "-q", "origin", "a"]);
    goes(&folder).await;
}

/// Not even for a look: it could change files.
#[cfg(unix)]
#[tokio::test]
async fn a_merge_driver_is_not_started() {
    use std::os::unix::fs::PermissionsExt;
    let lines = |second: &str, last: &str| format!("1\n{second}\n3\n4\n5\n6\n7\n8\n{last}\n");
    // Named in the branch's own files, or only in this repository; the third
    // for the name the file has got on main. Then one that is called like git's own.
    for (name, at, attributes) in [
        ("own", ".gitattributes", "list.txt merge=own\n"),
        ("own", ".git/info/attributes", "list.txt merge=own\n"),
        ("own", ".git/info/attributes", "renamed.txt merge=own\n"),
        ("text", ".git/info/attributes", ""),
        ("text", ".git/info/attributes", "list.txt merge=text\n"),
        // As git calls an attribute without a value, and one that is not there.
        ("set", ".git/info/attributes", "list.txt merge=set\n"),
        (
            "unspecified",
            ".git/info/attributes",
            "list.txt merge=unspecified\n",
        ),
    ] {
        let r = repos();
        let ran = r.repo.with_file_name("ran");
        let driver = r.repo.with_file_name("driver");
        write(&driver, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
        fs::set_permissions(&driver, fs::Permissions::from_mode(0o755)).unwrap();
        let program = driver.to_string_lossy();
        let key = format!("merge.{name}.driver");
        sh(&r.repo, &["config", &key, &program]);
        commit(&r.remote, "list.txt", &lines("2", "9"));
        let folder = made(&r, "a").await;
        commit(&folder, "list.txt", &lines("two", "9"));
        sh(&r.repo, &["pull", "-q"]);
        write(&r.repo.join(at), attributes);
        if attributes.starts_with("renamed") {
            sh(&r.repo, &["mv", "list.txt", "renamed.txt"]);
            commit(&r.repo, "renamed.txt", &lines("2", "nine"));
        } else {
            commit(&r.repo, "list.txt", &lines("2", "nine"));
        }
        stays(&folder, "neither on a remote").await;
        assert!(!ran.exists(), "{name}, {at}: {attributes}");
    }
}

#[tokio::test]
async fn rebasing_a_branch_does_not_take_the_detached_commit_with_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "one", "one");
    commit(&folder, "two", "two");
    commit(&r.repo, "new", "new base");
    sh(&folder, &["switch", "-q", "--detach", "main"]);
    let lone = commit(&folder, "mine", "mine");
    sh(&folder, &["rebase", "main", "a"]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    stays(&folder, &lone[..10]).await;
    // Both old commits of a were rewritten. Neither keeps the worktree.
    sh(&r.repo, &["branch", "saved", &lone]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_cherry_pick_on_no_branch_left_by_switch_or_reset_keeps_it() {
    for reset in [true, false] {
        let r = repos();
        let folder = made(&r, "a").await;
        let original = commit(&folder, "one", "one");
        sh(&folder, &["push", "-q", "origin", "a"]);
        sh(&folder, &["switch", "-q", "--detach", "main"]);
        sh(&folder, &["cherry-pick", "-x", &original]);
        let picked = sh(&folder, &["rev-parse", "HEAD"]);
        if reset {
            sh(&folder, &["reset", "-q", "--hard", "main"]);
        }
        sh(&folder, &["switch", "-q", "a"]);
        stays(&folder, &picked[..10]).await;
        sh(&folder, &["tag", "saved", &picked]);
        goes(&folder).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn the_steps_of_a_fixup_do_not_keep_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "one", "one");
    commit(&folder, "two", "two");
    commit(&r.repo, "new", "new base");
    let out = git_in(&folder)
        .env(
            "GIT_SEQUENCE_EDITOR",
            r#"sed '2s/^pick /fixup /' "$1" > "$1.new" && mv "$1.new" "$1" #"#,
        )
        .args(["rebase", "-i", "main"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(sh(&folder, &["rev-list", "--count", "main..HEAD"]), "1");
    sh(&folder, &["push", "-q", "origin", "a"]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_pull_with_rebase_does_not_keep_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "own", "own");
    commit(&r.remote, "new", "new base");
    sh(&folder, &["pull", "--rebase", "origin", "main"]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_branch_squashed_with_reset_does_not_keep_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    commit(&folder, "one", "one");
    commit(&folder, "two", "two");
    sh(&folder, &["reset", "--soft", "main"]);
    sh(&folder, &["commit", "-qm", "both"]);
    sh(&folder, &["push", "-q", "origin", "a"]);
    goes(&folder).await;
}

#[tokio::test]
async fn only_the_new_version_of_an_amend_on_no_branch_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    sh(&folder, &["switch", "-q", "--detach"]);
    commit(&folder, "one", "one");
    sh(&folder, &["commit", "--amend", "-qm", "two"]);
    let new = sh(&folder, &["rev-parse", "HEAD"]);
    sh(&folder, &["switch", "-q", "a"]);
    stays(&folder, &new[..10]).await;
    sh(&folder, &["branch", "saved", &new]);
    goes(&folder).await;
}

#[tokio::test]
async fn a_deleted_branch_leaves_its_commit_until_git_drops_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    sh(&folder, &["switch", "-qc", "other"]);
    let tip = commit(&folder, "one", "one");
    sh(&folder, &["switch", "-q", "a"]);
    sh(&folder, &["branch", "-D", "other"]);
    stays(&folder, &tip[..10]).await;
    let object = r.repo.join(".git/objects").join(&tip[..2]).join(&tip[2..]);
    fs::remove_file(object).unwrap();
    goes(&folder).await;
}
