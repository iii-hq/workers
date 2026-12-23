//! `project::use` on a machine whose git has no identity. Its own binary and ONE test: the worker's git
//! calls inherit the process environment, so the identity is removed once, before any git runs.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use iii_cloud::project::use_project;
use iii_cloud::types::*;
use support::repo::*;
use wiremock::MockServer;

fn use_req(path: &Path) -> UseRequest {
    UseRequest {
        cloud_project_id: None,
        path: path.to_string_lossy().into(),
        environment_id: Some(ENV.into()),
        mode: WorkspaceMode::Worktree,
        from: None,
        source: None,
    }
}

/// A `gh` that answers `pr list` with `merged` and everything else with nothing.
fn fake_gh(dir: &Path, merged: &str) -> String {
    let gh = dir.join("fakegh");
    std::fs::write(
        &gh,
        format!("#!/bin/sh\nif [ \"$1 $2\" = \"pr list\" ]; then echo '{merged}'; fi\nexit 0\n"),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    gh.to_string_lossy().into_owned()
}

/// The worker's context on a repository whose own identity is removed, with `merged` as the merged pull requests.
async fn setup(server: &MockServer, merged: &str) -> (Repo, support::Harness) {
    let r = repo();
    for key in ["user.name", "user.email"] {
        git(&r.checkout, &["config", "--unset", key]);
    }
    let h = connected(server, "worker-compose.yaml").await;
    let mut cfg = (*h.ctx.config().await).clone();
    cfg.gh_bin = fake_gh(r.root.path(), merged);
    *h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    (r, h)
}

/// `iii-cloud/ready-production-0a1b2` with one commit, pushed to origin only. Returns its head.
fn branch_on_origin(r: &Repo) -> String {
    let t = r.root.path().join("agent");
    git(
        r.root.path(),
        &["clone", "-q", r.origin.to_str().unwrap(), "agent"],
    );
    git(
        &t,
        &["checkout", "-q", "-b", "iii-cloud/ready-production-0a1b2"],
    );
    std::fs::write(t.join("one.txt"), "one").unwrap();
    git(&t, &["add", "."]);
    git(&t, &["commit", "-q", "-m", "Add one"]);
    git(
        &t,
        &["push", "-q", "origin", "iii-cloud/ready-production-0a1b2"],
    );
    git(&t, &["rev-parse", "HEAD"])
}

/// A commit on origin's main, made as the agent's clone: `file` with `text`.
fn main_moves(r: &Repo, file: &str, text: &str) {
    let t = r.root.path().join("agent");
    git(&t, &["checkout", "-q", "main"]);
    std::fs::write(t.join(file), text).unwrap();
    git(&t, &["add", "."]);
    git(&t, &["commit", "-q", "-m", "main moves"]);
    git(&t, &["push", "-q", "origin", "main"]);
}

#[tokio::test]
async fn without_a_git_identity_a_merged_branch_starts_again_and_real_work_says_why() {
    // SAFETY: first thing in the only test of this binary, before any git runs or thread reads the environment.
    unsafe {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var("GIT_CONFIG_KEY_0", "user.useConfigOnly");
        std::env::set_var("GIT_CONFIG_VALUE_0", "true");
        for k in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
            "EMAIL",
        ] {
            std::env::remove_var(k);
        }
    }

    // 1. The branch is only on origin and its pull request was squash-merged: main holds the change under
    //    another commit, so the head is not an ancestor. It starts again from main, with no merge commit.
    let server = MockServer::start().await;
    let (r, h) = setup(&server, "[]").await;
    let head = branch_on_origin(&r);
    main_moves(&r, "one.txt", "one");
    let merged = format!("[{{\"number\": 9, \"headRefOid\": \"{head}\"}}]");
    let mut cfg = (*h.ctx.config().await).clone();
    cfg.gh_bin = fake_gh(r.root.path(), &merged);
    *h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    let w = use_project(&h.ctx, use_req(&r.checkout))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let wt = Path::new(&w.path);
    assert_eq!(w.branch, "iii-cloud/ready-production-0a1b2");
    assert_eq!(
        git(wt, &["rev-parse", "HEAD"]),
        git(&r.origin, &["rev-parse", "main"]),
        "a fresh start at the base"
    );
    assert_eq!(
        git(wt, &["rev-list", "--merges", "--count", "HEAD"]),
        "0",
        "no merge commit"
    );
    // The leftover origin branch stays: the hand-off's push replaces it once its pull request was merged.
    assert_eq!(
        git(
            &r.origin,
            &["rev-parse", "iii-cloud/ready-production-0a1b2"]
        ),
        head
    );

    // 2. Real unmerged work and a base that moved: a merge commit is needed, and there is no identity to make it.
    let server = MockServer::start().await;
    let (r, h) = setup(&server, "[]").await;
    branch_on_origin(&r);
    main_moves(&r, "later.txt", "later");
    let err = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap_err();
    assert_eq!(err.code, "GIT_IDENTITY_MISSING", "{}", err.message);
    assert!(err.message.contains("git config --global user.email"));
}
