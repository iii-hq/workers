use std::path::PathBuf;

use super::super::create::create;
use super::super::testing::*;
use super::*;

async fn titled(path: &Path, title: &str) -> NameResponse {
    let req = NameRequest {
        path: path.to_string_lossy().into_owned(),
        title: title.into(),
    };
    name(req, cfg()).await.unwrap()
}

/// As for a chat: nobody says what the branch is called.
async fn unnamed(r: &Repos) -> (PathBuf, String) {
    let made = create(ask(&r.repo, None), cfg(), None, None).await.unwrap();
    (made.path.into(), made.branch)
}

#[test]
fn a_name_ends_at_a_word() {
    let short = |name: &str| short(name.into());
    assert_eq!(short("fix-the-login-button"), "fix-the-login-button");
    let long = "why-the-webhook-retries-never-stop-after-an-hour";
    assert_eq!(short(long), "why-the-webhook-retries-never-stop-after");
    assert_eq!(short(&"x".repeat(60)), "x".repeat(40));
}

#[tokio::test]
async fn a_chats_branch_gets_its_title_and_still_goes_with_the_worktree() {
    let r = repos();
    let (folder, before) = unnamed(&r).await;
    std::fs::create_dir(folder.join("web")).unwrap();
    // From a folder in it, as a chat can work in one.
    let now = titled(&folder.join("web"), "Fix the log-in button's colour").await;
    assert_eq!(now.branch, "fix-the-log-in-buttons-colour");
    assert!(now.renamed && folder.exists());
    assert_eq!(sh(&folder, &["branch", "--show-current"]), now.branch);
    assert_eq!(sh(&r.repo, &["branch", "--list", &before]), "");
    // Once: a later title leaves it.
    assert!(!titled(&folder, "Something else").await.renamed);

    let (other, _) = unnamed(&r).await;
    let second = titled(&other, "Fix the log-in button's colour").await;
    assert_eq!(second.branch, "fix-the-log-in-buttons-colour-2");
    std::fs::remove_dir(folder.join("web")).unwrap();
    assert_eq!(goes(&folder).await.branch, Some(now.branch));
}

// Prevents: a branch renamed that somebody named, pushed, or left.
#[tokio::test]
async fn every_other_branch_keeps_its_name() {
    let r = repos();
    let named = made(&r, "mine").await;
    assert!(!titled(&named, "Something").await.renamed);

    let (pushed, branch) = unnamed(&r).await;
    sh(&pushed, &["push", "-q", "origin", &branch]);
    let kept = titled(&pushed, "Something").await;
    assert_eq!((kept.branch, kept.renamed), (branch, false));

    let (left, _) = unnamed(&r).await;
    sh(&left, &["switch", "-q", "-c", "elsewhere"]);
    assert_eq!(titled(&left, "Something").await.branch, "elsewhere");
    sh(&left, &["switch", "-q", "--detach"]);
    assert!(!titled(&left, "Something").await.renamed);

    // A title in other letters says nothing a branch could be called.
    let (folder, _) = unnamed(&r).await;
    assert!(!titled(&folder, "登录按钮").await.renamed);

    // Not the main checkout, nor one somebody made by hand.
    let req = NameRequest {
        path: r.repo.to_string_lossy().into_owned(),
        title: "Something".into(),
    };
    assert_eq!(name(req, cfg()).await.unwrap_err().code, "S210");
}
