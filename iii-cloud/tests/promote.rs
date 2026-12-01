//! `iii-cloud::promote`: the pull request from dev's branch into production's, with a fake `gh` on PATH and a real
//! temp repository whose origin holds both branches.

mod support;

use std::path::PathBuf;
use std::sync::Once;

use iii_cloud::project::use_project;
use iii_cloud::promote::promote;
use iii_cloud::types::*;
use support::repo::*;
use wiremock::MockServer;

static PATH_ONCE: Once = Once::new();

fn fake_gh_on_path() {
    PATH_ONCE.call_once(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/bin");
        let path = format!("{dir}:{}", std::env::var("PATH").unwrap());
        // SAFETY: set once, before any test thread reads PATH concurrently with a write.
        unsafe { std::env::set_var("PATH", path) };
    });
}

const DEV: &str = "55555555-5555-4555-8555-555555555555";
const BRANCH: &str = "iii-cloud/dev-line";

struct Setup {
    h: support::Harness,
    repo: Repo,
    fakegh: PathBuf,
    _server: MockServer,
}

/// A project of two environments, production on `main` and dev on `iii-cloud/dev-line`, which has two
/// commits `main` doesn't; the fake gh keeps its state in `<root>/fakegh`.
async fn setup() -> Setup {
    fake_gh_on_path();
    let server = MockServer::start().await;
    let repo = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    // The worker runs the `gh` named in its config: the fake on PATH.
    let mut cfg = (*h.ctx.config().await).clone();
    cfg.gh_bin = "gh".into();
    *h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    use_project(
        &h.ctx,
        UseRequest {
            path: repo.checkout.to_string_lossy().into(),
            environment_id: Some(ENV.into()),
            mode: WorkspaceMode::Worktree,
            cloud_project_id: None,
            from: None,
            source: None,
        },
    )
    .await
    .unwrap();
    let c = &repo.checkout;
    git(c, &["checkout", "-q", "-b", BRANCH]);
    for n in ["one", "two"] {
        std::fs::write(c.join(format!("{n}.txt")), n).unwrap();
        git(c, &["add", "."]);
        git(c, &["commit", "-m", &format!("Add {n}")]);
    }
    git(c, &["push", "-q", "origin", BRANCH]);
    git(c, &["checkout", "-q", "main"]);
    h.ctx.store.update(|s| {
        let p = s.project.as_mut().unwrap();
        p.environments = vec![
            EnvironmentBrief {
                id: ENV.into(),
                name: "production".into(),
                production: true,
                branch: "main".into(),
            },
            EnvironmentBrief {
                id: DEV.into(),
                name: "dev".into(),
                production: false,
                branch: BRANCH.into(),
            },
        ];
    });
    let fakegh = repo.root.path().join("fakegh");
    std::fs::create_dir_all(&fakegh).unwrap();
    Setup {
        h,
        repo,
        fakegh,
        _server: server,
    }
}

fn request(from: &str, to: &str) -> PromoteRequest {
    PromoteRequest {
        from_environment_id: from.into(),
        to_environment_id: to.into(),
    }
}

fn argv(s: &Setup) -> String {
    std::fs::read_to_string(s.fakegh.join("argv.log")).unwrap_or_default()
}

#[tokio::test]
async fn opens_the_pull_request_from_dev_into_production_listing_the_commits() {
    let s = setup().await;
    std::fs::write(
        s.fakegh.join("create.out"),
        "Creating pull request\nhttps://github.com/ada/hello-iii/pull/42\n",
    )
    .unwrap();
    let out = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap();
    assert_eq!(
        out,
        Promoted {
            number: 42,
            url: "https://github.com/ada/hello-iii/pull/42".into(),
            title: "Promote dev to production: 2 commits".into(),
            head: BRANCH.into(),
            base: "main".into(),
            created: true,
        }
    );
    let log = argv(&s);
    assert!(log.contains(&format!("pr create --repo ada/hello-iii --head {BRANCH} --base main --title Promote dev to production: 2 commits --body")), "{log}");
    assert!(
        log.contains("Add one") && log.contains("Add two"),
        "the body lists the commits: {log}"
    );
    assert!(s.repo.checkout.exists());
}

#[tokio::test]
async fn a_pull_request_already_open_for_that_head_and_base_is_returned_not_made_again() {
    let s = setup().await;
    std::fs::write(
        s.fakegh.join("list.json"),
        r#"[{"number":7,"url":"https://github.com/ada/hello-iii/pull/7","title":"Promote"}]"#,
    )
    .unwrap();
    let out = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap();
    assert_eq!((out.number, out.created), (7, false));
    let log = argv(&s);
    assert!(
        log.contains(&format!(
            "pr list --repo ada/hello-iii --head {BRANCH} --base main --state open"
        )),
        "{log}"
    );
    assert!(!log.contains("pr create"), "{log}");
}

#[tokio::test]
async fn a_refusal_of_gh_is_gh_failed_and_a_bad_request_is_invalid() {
    let s = setup().await;
    let err = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap_err();
    assert_eq!(err.code, "GH_FAILED");
    assert!(
        err.message.contains("could not create the pull request"),
        "{}",
        err.message
    );
    for (from, to) in [(DEV, DEV), (DEV, "nope"), ("nope", ENV)] {
        let err = promote(&s.h.ctx, request(from, to)).await.unwrap_err();
        assert_eq!(err.code, "INVALID_REQUEST", "{from} {to}");
    }
}
