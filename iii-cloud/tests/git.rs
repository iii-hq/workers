//! `project::resolve` and `project::use` on real temp repositories.

mod support;

use iii_cloud::check::pushed;
use iii_cloud::project::{resolve, use_project};
use iii_cloud::types::*;
use support::repo::*;
use wiremock::MockServer;

fn use_req(path: &std::path::Path) -> UseRequest {
    UseRequest {
        cloud_project_id: None,
        path: path.to_string_lossy().into(),
        environment_id: Some(ENV.into()),
        mode: WorkspaceMode::Worktree,
        from: None,
        source: None,
    }
}

#[tokio::test]
async fn resolve_reads_the_raw_remote_and_the_checkout() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    std::fs::write(r.checkout.join("new.txt"), "x").unwrap();
    let p = resolve(
        &h.ctx,
        ResolveRequest {
            path: r.checkout.to_string_lossy().into(),
            team_id: None,
            cloud_project_id: None,
        },
    )
    .await
    .unwrap();
    // The insteadOf rule does not hide the GitHub name.
    assert_eq!(p.repository, "ada/hello-iii");
    assert_eq!(p.checkout.branch.as_deref(), Some("main"));
    assert_eq!(p.checkout.changed_files, vec!["new.txt"]);
    assert_eq!(p.checkout.ahead, 0);
    assert_eq!(p.environment.as_ref().unwrap().id, ENV);
    assert!(
        p.cloud_project.is_none() && p.github_access.is_none(),
        "a key can't match the repository"
    );

    let err = resolve(
        &h.ctx,
        ResolveRequest {
            path: r.root.path().to_string_lossy().into(),
            team_id: None,
            cloud_project_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "NOT_A_GIT_REPO");
    // What to do next, not only what is wrong.
    assert!(err.message.contains("git init"), "{}", err.message);
    let err = resolve(
        &h.ctx,
        ResolveRequest {
            path: "/nonexistent/x".into(),
            team_id: None,
            cloud_project_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "NOT_A_GIT_REPO");
    git(
        &r.checkout,
        &["remote", "set-url", "origin", "https://gitlab.com/a/b.git"],
    );
    let err = resolve(
        &h.ctx,
        ResolveRequest {
            path: r.checkout.to_string_lossy().into(),
            team_id: None,
            cloud_project_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "NO_GITHUB_REMOTE");
    // An origin that is not GitHub is named, and iii cloud's need for GitHub is said.
    assert!(
        err.message.contains("https://gitlab.com/a/b.git") && err.message.contains("GitHub"),
        "{}",
        err.message
    );
    // No origin at all: what to do next, in the person's words.
    git(&r.checkout, &["remote", "remove", "origin"]);
    let err = resolve(
        &h.ctx,
        ResolveRequest {
            path: r.checkout.to_string_lossy().into(),
            team_id: None,
            cloud_project_id: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "NO_GITHUB_REMOTE");
    assert!(
        err.message.contains("git remote add origin"),
        "{}",
        err.message
    );
}

#[tokio::test]
async fn a_repository_without_commits_says_so_in_the_persons_words() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let err = iii_cloud::project::checkout_facts(dir.path())
        .await
        .unwrap_err();
    assert_eq!(err.code, "NO_COMMITS");
    assert!(!err.message.contains("fatal"));
}

#[tokio::test]
async fn use_makes_a_worktree_from_origin_and_leaves_the_checkout_alone() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    // A local-only commit and a dirty file: neither may reach the worktree or change.
    std::fs::write(r.checkout.join("dirty.txt"), "x").unwrap();
    let (head, status) = (
        git(&r.checkout, &["rev-parse", "HEAD"]),
        git(&r.checkout, &["status", "--porcelain"]),
    );
    let p = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let ws = p.workspace.clone().unwrap();
    assert_eq!(ws.mode, WorkspaceMode::Worktree);
    assert_eq!(ws.branch, "iii-cloud/ready-production-0a1b2");
    assert_eq!(
        std::path::PathBuf::from(&ws.path),
        r.checkout.parent().unwrap().join("hello-iii-iii-cloud")
    );
    assert_eq!(
        git(std::path::Path::new(&ws.path), &["rev-parse", "HEAD"]),
        git(&r.origin, &["rev-parse", "main"])
    );
    assert!(!std::path::Path::new(&ws.path).join("dirty.txt").exists());
    assert_eq!(
        (
            git(&r.checkout, &["rev-parse", "HEAD"]),
            git(&r.checkout, &["status", "--porcelain"])
        ),
        (head, status)
    );
    assert_eq!(p.environment.unwrap().branch, "main");
    // The run's own files are hidden in the shared exclude.
    let exclude = std::fs::read_to_string(r.checkout.join(".git/info/exclude")).unwrap();
    for pattern in [
        ".iii/",
        "*.iii-cloud-run.yaml",
        "*.iii-cloud-run.lock",
        ".env",
    ] {
        assert!(exclude.lines().any(|l| l == pattern), "{pattern}");
    }
    assert!(!exclude.contains("/.iii/"));
    // The store knows the workspace, and the project event was sent.
    assert_eq!(
        h.ctx
            .store
            .read(|s| s.project.as_ref().unwrap().workspace.clone()),
        Some(ws.clone())
    );
    assert!(h.fake.kinds().iter().any(|k| k == "project:true"));
    // A fresh worktree records when it began; a reused one keeps it.
    let started = h
        .ctx
        .store
        .read(|s| s.worktree_started.get(&key_of(&ws)).cloned())
        .expect("recorded for a fresh worktree");
    // A key connects one environment and has no cloud project to switch to.
    assert!(h.ctx.store.read(|s| s.recent_projects.is_empty()));
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    // Again: the same worktree is reused.
    let again = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    assert_eq!(again.workspace.unwrap(), ws);
    assert_eq!(
        h.ctx
            .store
            .read(|s| s.worktree_started.get(&key_of(&ws)).cloned()),
        Some(started),
        "a reused worktree keeps its start"
    );
    // Excludes are not duplicated.
    let exclude = std::fs::read_to_string(r.checkout.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.lines().filter(|l| *l == ".iii/").count(), 1);
}

/// The agent's copy holds commits only: a modified, a staged and an untracked file stay in the
/// person's folder, with or without `from: checkout`, and an older page's `bring_changes` is ignored.
#[tokio::test]
async fn use_never_copies_what_is_not_committed() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let mine = old_commit(&r.checkout, "one.txt", "mine");
    std::fs::write(r.checkout.join("README.md"), "changed\n").unwrap();
    std::fs::write(r.checkout.join("staged.txt"), "staged").unwrap();
    git(&r.checkout, &["add", "staged.txt"]);
    std::fs::write(r.checkout.join("loose.txt"), "loose").unwrap();
    let status = git(&r.checkout, &["status", "--porcelain"]);
    let main = git(&r.origin, &["rev-parse", "main"]);
    let old_page = |env: &str, from: Option<&str>| -> UseRequest {
        iii_cloud::functions::parse_request(serde_json::json!({
            "path": r.checkout,
            "environment_id": env,
            "mode": "worktree",
            "from": from,
            "bring_changes": true,
        }))
        .unwrap()
    };
    let requests = [
        (use_req(&r.checkout), main.as_str()),
        (old_page(ENV, None), main.as_str()),
        (from_checkout(&r.checkout, ENV2), mine.as_str()),
        (old_page(ENV2, Some("checkout")), mine.as_str()),
    ];
    for (req, head) in requests {
        let w = use_project(&h.ctx, req).await.unwrap().workspace.unwrap();
        let ws = std::path::PathBuf::from(&w.path);
        assert_eq!(git(&ws, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&ws, &["status", "--porcelain"]), "");
        for f in ["staged.txt", "loose.txt"] {
            assert!(!ws.join(f).exists(), "{f}");
        }
        assert_eq!(
            std::fs::read_to_string(ws.join("README.md")).unwrap(),
            "hello\n"
        );
    }
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), status);
}

#[tokio::test]
async fn a_path_taken_by_something_else_is_refused() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    std::fs::create_dir_all(r.checkout.parent().unwrap().join("hello-iii-iii-cloud")).unwrap();
    let err = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap_err();
    assert_eq!(err.code, "WORKTREE_PATH_TAKEN");
}

/// The words are the person's; git's first line is the `fix`, for the agent.
#[tokio::test]
async fn a_failed_worktree_keeps_gits_first_line_as_the_fix() {
    use std::os::unix::fs::PermissionsExt;
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let parent = r.checkout.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).unwrap();
    let err = use_project(&h.ctx, use_req(&r.checkout)).await;
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = err.unwrap_err();
    assert_eq!(err.code, "WORKTREE_FAILED");
    assert!(err.message.starts_with("Couldn't make your agent's copy"));
    let fix = err.fix.expect("git's reason");
    // Not the "Preparing worktree" progress line: the reason is git's `fatal:` line.
    assert!(fix.starts_with("fatal:") && !fix.contains('\n'), "{fix}");
}

/// `iii-cloud/ready-production-0a1b2` pushed with the agent's `commits` on top of
/// main (from a clone, so the checkout knows it only from origin).
fn pushed_fix(r: &Repo, files: &[&str]) -> String {
    let t = r.root.path().join("agent");
    git(
        r.root.path(),
        &["clone", "-q", r.origin.to_str().unwrap(), "agent"],
    );
    git(
        &t,
        &["checkout", "-q", "-b", "iii-cloud/ready-production-0a1b2"],
    );
    for f in files {
        std::fs::write(t.join(f), f).unwrap();
        git(&t, &["add", "."]);
        git(&t, &["commit", "-q", "-m", &format!("Add {f}")]);
    }
    git(
        &t,
        &["push", "-q", "origin", "iii-cloud/ready-production-0a1b2"],
    );
    git(&t, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn an_earlier_fix_branch_is_resumed_with_its_commits_and_the_base_brought_in() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    // The agent's two commits on origin; the local branch has only the first.
    let pushed = pushed_fix(&r, &["one.txt", "two.txt"]);
    git(&r.checkout, &["fetch", "-q", "origin"]);
    git(
        &r.checkout,
        &[
            "branch",
            "iii-cloud/ready-production-0a1b2",
            &format!("{pushed}~1"),
        ],
    );
    // main moved since.
    let moved = move_main(&r, "m.txt", "m");
    let p = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let w = p.workspace.unwrap();
    assert_eq!(
        w.branch, "iii-cloud/ready-production-0a1b2",
        "the same name, not -2"
    );
    let ws = std::path::PathBuf::from(&w.path);
    for f in ["one.txt", "two.txt", "m.txt"] {
        assert!(ws.join(f).exists(), "{f}");
    }
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%P"]),
        format!("{pushed} {moved}"),
        "origin's commits, then the base merged in"
    );
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%s"]),
        "Merge main into iii-cloud/ready-production-0a1b2"
    );
    assert_eq!(
        git(
            &r.origin,
            &["rev-parse", "iii-cloud/ready-production-0a1b2"]
        ),
        pushed,
        "nothing pushed"
    );
    // The agent's commits are not an earlier try's.
    assert!(
        h.ctx
            .store
            .read(|s| s.worktree_started.keys().all(|k| !k.starts_with(&w.path)))
    );
}

/// The name of before: every machine's, so a push to it could meet a colleague's.
const OLD: &str = "iii-cloud/ready-production";
const OWN: &str = "iii-cloud/ready-production-0a1b2";

/// What a worker of an earlier version left here: its worktree on `ready-production`, with a commit.
fn old_worktree(r: &Repo) -> std::path::PathBuf {
    let ws = r.root.path().join("work/hello-iii-iii-cloud");
    let path = ws.to_str().unwrap();
    git(&r.checkout, &["worktree", "add", "-q", "-b", OLD, path]);
    add(&ws, "mine");
    ws
}

fn add(dir: &std::path::Path, file: &str) -> String {
    std::fs::write(dir.join(file), file).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", &format!("Add {file}")]);
    git(dir, &["rev-parse", "HEAD"])
}

/// A colleague's clone pushes a commit to `ready-production`, on top of what is there.
fn colleague_pushes(r: &Repo) -> String {
    let theirs = r.elsewhere();
    let on_origin = format!("refs/remotes/origin/{OLD}");
    let there = git(&theirs.checkout, &["for-each-ref", &on_origin]);
    let base = if there.is_empty() {
        "origin/main"
    } else {
        &on_origin
    };
    git(&theirs.checkout, &["checkout", "-q", "-B", OLD, base]);
    let commit = add(&theirs.checkout, "theirs");
    git(&theirs.checkout, &["push", "-q", "origin", OLD]);
    commit
}

#[tokio::test]
async fn an_old_name_that_is_only_on_github_is_a_colleagues_and_is_left_alone() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let theirs = colleague_pushes(&r);
    // The person looked at it: a local branch this worker never worked on.
    git(&r.checkout, &["fetch", "-q", "origin"]);
    git(
        &r.checkout,
        &["branch", "-q", OLD, &format!("origin/{OLD}")],
    );
    let w = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let w = w.workspace.unwrap();
    assert_eq!(w.branch, OWN);
    assert!(!std::path::Path::new(&w.path).join("theirs").exists());
    for repository in [&r.origin, &r.checkout] {
        assert_eq!(git(repository, &["rev-parse", OLD]), theirs);
    }
}

#[tokio::test]
async fn an_old_worktree_goes_on_with_its_work_under_this_machines_name() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let ws = old_worktree(&r);
    git(&ws, &["push", "-q", "-u", "origin", OLD]);
    let use_it = || async {
        let p = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
        p.workspace.unwrap()
    };
    // Its work is on GitHub, maybe in a pull request: the name stays while that is not finished.
    let w = use_it().await;
    assert_eq!(
        (w.branch.as_str(), std::path::Path::new(&w.path)),
        (OLD, ws.as_path())
    );

    // A colleague pushed on top of it: from here on the two are apart, and nobody loses a commit.
    let mine = git(&ws, &["rev-parse", "HEAD"]);
    let theirs = colleague_pushes(&r);
    let w = use_it().await;
    assert_eq!(
        (w.branch.as_str(), std::path::Path::new(&w.path)),
        (OWN, ws.as_path())
    );
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), mine);
    git(
        &ws,
        &["push", "-q", "--force-with-lease", "-u", "origin", "HEAD"],
    );
    assert_eq!(git(&r.origin, &["rev-parse", OLD]), theirs);
    assert_eq!(git(&r.origin, &["rev-parse", OWN]), mine);
    assert_eq!(use_it().await.branch, OWN, "the same one from then on");
}

#[tokio::test]
async fn an_agent_at_work_in_an_old_worktree_follows_its_new_name() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let ws = old_worktree(&r);
    git(&ws, &["push", "-q", "-u", "origin", OLD]);
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let check = a_check(ENV, &git(&ws, &["rev-parse", "HEAD"]));
    let request = HandoffRequest {
        kind: HandoffKind::Ready,
        check_id: Some(check.id.clone()),
        ..Default::default()
    };
    h.ctx.store.update(|s| s.put_check_for(check, true));
    iii_cloud::handoff::create(&h.ctx, request).await.unwrap();
    let on = || h.ctx.store.read(|s| s.handoffs[0].branch.clone());
    assert_eq!(on(), OLD);
    colleague_pushes(&r);
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    assert_eq!(on(), OWN);
}

#[tokio::test]
async fn an_old_branch_whose_worktree_is_gone_is_resumed_when_this_worker_made_it() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let ws = old_worktree(&r);
    let mine = git(&ws, &["rev-parse", "HEAD"]);
    let key = format!("{}\n{OLD}", ws.display());
    h.ctx.store.update(|s| {
        s.worktree_started
            .insert(key, "2026-01-01T00:00:00Z".into());
    });
    git(&ws, &["push", "-q", "-u", "origin", OLD]);
    std::fs::remove_dir_all(&ws).unwrap();
    // What a colleague put on top of it on GitHub does not come along.
    colleague_pushes(&r);
    let w = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let w = w.workspace.unwrap();
    assert_eq!(w.branch, OWN);
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), mine);
}

#[test]
fn the_part_of_this_machine_is_drawn_once_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let part = |dir: &std::path::Path| {
        iii_cloud::store::Store::open(dir).update(iii_cloud::store::State::branch_part)
    };
    let mine = part(dir.path());
    assert!(
        mine.len() == 5 && mine.bytes().all(|b| b.is_ascii_hexdigit()),
        "{mine}"
    );
    assert_eq!(part(dir.path()), mine, "a restart keeps it");
    assert_ne!(part(tempfile::tempdir().unwrap().path()), mine);
}

#[tokio::test]
async fn a_resumed_fix_branch_that_conflicts_with_the_base_is_left_as_it_was() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let pushed = pushed_fix(&r, &["README.md"]);
    move_main(&r, "README.md", "theirs");
    let err = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap_err();
    assert_eq!(err.code, "MERGE_CONFLICT");
    assert!(err.message.contains("README.md"), "{}", err.message);
    let ws = r.root.path().join("work/hello-iii-iii-cloud");
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), pushed);
    assert_eq!(
        git(&ws, &["status", "--porcelain"]),
        "",
        "no merge left behind"
    );
}

#[tokio::test]
async fn a_merged_fix_branch_is_resumed_at_the_base() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let pushed = pushed_fix(&r, &["one.txt"]);
    // Merged into main on origin, then main moved on.
    let t = r.root.path().join("agent");
    git(&t, &["checkout", "-q", "main"]);
    git(&t, &["merge", "-q", "--no-ff", "-m", "merge", &pushed]);
    std::fs::write(t.join("later.txt"), "later").unwrap();
    git(&t, &["add", "."]);
    git(&t, &["commit", "-q", "-m", "later"]);
    git(&t, &["push", "-q", "origin", "main"]);
    let main = git(&t, &["rev-parse", "HEAD"]);
    let w = use_project(&h.ctx, use_req(&r.checkout))
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(w.branch, "iii-cloud/ready-production-0a1b2");
    assert_eq!(
        git(std::path::Path::new(&w.path), &["rev-parse", "HEAD"]),
        main
    );
}

const ENV2: &str = "55555555-5555-4555-8555-555555555555";

fn a_check(env: &str, commit: &str) -> Check {
    let (plan, _) =
        iii_cloud::check::plan_part(&serde_json::json!({"can_deploy": true, "plan": {}}));
    Check {
        id: format!("c-{env}"),
        environment_id: env.into(),
        commit: commit.into(),
        base: String::new(),
        checked_at: "t".into(),
        duration_ms: 0,
        plan,
        here: HerePart {
            problems: 0,
            iii_version: None,
            accepts_cloud_block: true,
        },
        problems: vec![],
        run: None,
        ready: false,
        deployable: false,
        report: String::new(),
        manifest: None,
        handoff_id: None,
        commits: vec![],
        unsent: vec![],
        went_up: false,
    }
}

async fn staging(server: &MockServer) {
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, ResponseTemplate};
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV2}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": ENV2, "project_id": "p", "name": "staging", "production": false, "branch": "main", "manifest": "worker-compose.yaml", "url": null, "settings": {}})))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/support-matrix"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"engine": "0.27.0", "minimum_sdk": "0.26"})),
        )
        .mount(server)
        .await;
    Mock::given(method("GET")).and(path_regex(r"/plan$")).respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"can_deploy": true, "fingerprint": "fp", "plan": {"settings": {}, "resources": [], "issues": [], "deploy_issues": []}}))).mount(server).await;
}

#[tokio::test]
async fn switching_to_another_environment_of_the_same_folder_replaces_the_project_and_checks_again()
{
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    let first = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let first_ws = first.workspace.unwrap();
    h.ctx
        .store
        .update(|s| s.put_check_for(a_check(ENV, "abc"), true));
    let env2 = || UseRequest {
        path: r.checkout.to_string_lossy().into(),
        environment_id: Some(ENV2.into()),
        mode: WorkspaceMode::Worktree,
        cloud_project_id: None,
        from: None,
        source: None,
    };
    let second = use_project(&h.ctx, env2()).await.unwrap();
    // A worktree of its own, named after the environment: the first one is not in the way.
    let ws = second.workspace.clone().unwrap();
    assert_eq!(ws.branch, "iii-cloud/ready-staging-0a1b2");
    assert_eq!(
        std::path::PathBuf::from(&ws.path),
        r.checkout
            .parent()
            .unwrap()
            .join("hello-iii-iii-cloud-staging")
    );
    assert_ne!(ws.path, first_ws.path);
    assert!(
        std::path::Path::new(&first_ws.path).exists(),
        "the first worktree is left alone"
    );
    assert_eq!(second.environment.as_ref().unwrap().id, ENV2);
    // The old environment's check is not the selected one's; the status shows none.
    assert!(h.ctx.store.read(|s| s.check.is_none()));
    let status = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    assert!(status.check.is_none() && status.project.unwrap().environment.unwrap().id == ENV2);
    // It checks again, for the new environment.
    let c = iii_cloud::check::check(&h.ctx, CheckRequest::default())
        .await
        .unwrap();
    assert_eq!(c.environment_id, ENV2);
    assert_eq!(h.ctx.store.read(|s| s.check.clone()).unwrap().id, c.id);
    // Back to the first: its own worktree is reused.
    let back = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    assert_eq!(back.workspace.unwrap().path, first_ws.path);
}

#[tokio::test]
async fn switching_to_another_folder_keeps_the_checks_and_coming_back_restores_its_check() {
    let server = MockServer::start().await;
    let (r1, r2) = (repo(), repo());
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    use_project(&h.ctx, use_req(&r1.checkout)).await.unwrap();
    h.ctx
        .store
        .update(|s| s.put_check_for(a_check(ENV, "abc"), true));
    let p = use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r2.checkout)
        },
    )
    .await
    .unwrap();
    assert_eq!(
        std::path::PathBuf::from(&p.path),
        r2.checkout.canonicalize().unwrap()
    );
    let ws = std::path::PathBuf::from(p.workspace.unwrap().path);
    assert_eq!(
        ws,
        r2.checkout.parent().unwrap().join("hello-iii-iii-cloud")
    );
    assert!(
        h.ctx
            .store
            .read(|s| s.check.is_none() && s.checks.len() == 1),
        "staging has no check; the first folder's stays in the history"
    );
    let c = iii_cloud::check::check(&h.ctx, CheckRequest::default())
        .await
        .unwrap();
    assert_eq!(
        c.commit,
        git(&ws, &["rev-parse", "HEAD"]),
        "the check is of the new folder's worktree"
    );
    // Back to the first folder: its environment's check is the check again.
    use_project(&h.ctx, use_req(&r1.checkout)).await.unwrap();
    assert_eq!(h.ctx.store.read(|s| s.check.clone()).unwrap().commit, "abc");
    assert_eq!(h.ctx.store.read(|s| s.checks.len()), 2);
}

#[tokio::test]
async fn resolving_another_folder_keeps_the_selection_and_reads_it_as_the_candidate() {
    let server = MockServer::start().await;
    let (r1, r2) = (repo(), repo());
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    let first = use_project(&h.ctx, use_req(&r1.checkout)).await.unwrap();
    let selected = || h.ctx.store.read(|s| s.project.clone().unwrap());
    let candidate = || h.ctx.store.read(|s| s.candidate.clone());
    let other = resolve(
        &h.ctx,
        ResolveRequest {
            path: r2.checkout.to_string_lossy().into(),
            team_id: None,
            cloud_project_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(selected(), first, "the selection is untouched");
    assert_eq!(candidate().unwrap().path, other.path);
    let status = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    assert_eq!(status.candidate.unwrap().path, other.path);
    assert_eq!(status.project.unwrap().path, first.path);
    // A `use` that fails (the cloud answers 404 for the environment) changes nothing.
    let err = use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some("99999999-9999-4999-8999-999999999999".into()),
            ..use_req(&r2.checkout)
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "CLOUD_ERROR");
    assert_eq!(selected(), first);
    assert_eq!(candidate().unwrap().path, other.path);
    // A `use` that works selects the folder and clears the candidate.
    let p = use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r2.checkout)
        },
    )
    .await
    .unwrap();
    assert_eq!(selected().path, p.path);
    assert_eq!(p.path, other.path);
    assert_eq!(candidate(), None);
}

fn key_of(w: &Workspace) -> String {
    format!("{}\n{}", w.path, w.branch)
}

#[tokio::test]
async fn use_returns_the_branch_it_really_made_and_status_exposes_it() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    // A folder the worker did not make holds the name: the new one gets `-2`.
    let theirs = r.root.path().join("theirs");
    git(
        &r.checkout,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "iii-cloud/ready-production-0a1b2",
            theirs.to_str().unwrap(),
            "main",
        ],
    );
    let p = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let w = p.workspace.unwrap();
    assert_eq!(w.branch, "iii-cloud/ready-production-0a1b2-2");
    assert_eq!(
        git(
            std::path::Path::new(&w.path),
            &["rev-parse", "--abbrev-ref", "HEAD"]
        ),
        w.branch
    );
    let status = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    assert_eq!(status.project.unwrap().workspace.unwrap().branch, w.branch);
}

/// `project::use` of staging from the person's own branch.
fn from_checkout(path: &std::path::Path, env: &str) -> UseRequest {
    UseRequest {
        environment_id: Some(env.into()),
        from: Some(UseFrom::Checkout),
        ..use_req(path)
    }
}

/// A commit in `dir` made long ago, so only `from_head` keeps it from looking
/// like an earlier try's.
fn old_commit(dir: &std::path::Path, file: &str, message: &str) -> String {
    std::fs::write(dir.join(file), message).unwrap();
    git(dir, &["add", "."]);
    let out = std::process::Command::new("git")
        .args(["commit", "-q", "-m", message])
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.test")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.test")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    git(dir, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn from_checkout_starts_at_the_persons_head_takes_new_commits_and_never_serves_production() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    for (k, v) in [("user.name", "Ada"), ("user.email", "ada@example.test")] {
        git(&r.checkout, &["config", k, v]);
    }
    git(&r.checkout, &["checkout", "-q", "-b", "feature"]);
    old_commit(&r.checkout, "one.txt", "mine 1");
    let mine = old_commit(&r.checkout, "two.txt", "mine 2");
    // Production goes through a pull request: never from the checkout.
    let err = use_project(&h.ctx, from_checkout(&r.checkout, ENV))
        .await
        .unwrap_err();
    assert_eq!(err.code, "INVALID_REQUEST");
    assert!(err.message.contains("pull request"), "{}", err.message);
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    assert_eq!(w.branch, "iii-cloud/ready-staging-0a1b2");
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), mine);
    assert_eq!(w.from_head.as_deref(), Some(mine.as_str()));
    // The person's commits are the base, not an earlier try.
    let c = iii_cloud::check::check(&h.ctx, CheckRequest::default())
        .await
        .unwrap();
    assert!(
        !c.problems.iter().any(|p| p.code == "OLD_ATTEMPT_COMMITS"),
        "{:?}",
        c.problems.iter().map(|p| &p.code).collect::<Vec<_>>()
    );
    // A new commit of the person's comes in by fast-forward.
    let three = old_commit(&r.checkout, "three.txt", "mine 3");
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), three);
    assert_eq!(w.from_head.as_deref(), Some(three.as_str()));
    // A plain `use` keeps what the worktree took from the checkout.
    let plain = use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r.checkout)
        },
    )
    .await
    .unwrap()
    .workspace
    .unwrap();
    assert_eq!(plain.from_head.as_deref(), Some(three.as_str()));
    // The agent committed and so did the person: the person's new commits
    // come in as a merge in the worktree.
    std::fs::write(ws.join("agent.txt"), "a").unwrap();
    git(&ws, &["add", "."]);
    git(&ws, &["commit", "-m", "agent"]);
    let agent = git(&ws, &["rev-parse", "HEAD"]);
    let four = old_commit(&r.checkout, "four.txt", "mine 4");
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%P%n%s"]),
        format!("{agent} {four}\nMerge feature into main for the check")
    );
    assert_eq!(
        w.from_head.as_deref(),
        Some(git(&ws, &["rev-parse", "HEAD"]).as_str())
    );
    assert_eq!(git(&r.checkout, &["rev-parse", "HEAD"]), four);
}

/// The registry's first-contact test: the folder was put on iii cloud (no `from`), then the person committed and
/// pressed Deploy. The page's check must be of that commit, not of what the copy held.
#[tokio::test]
async fn a_check_from_the_page_takes_the_persons_new_commits_first_and_an_agents_does_not() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    let w = use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r.checkout)
        },
    )
    .await
    .unwrap()
    .workspace
    .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    let page = || CheckRequest {
        expected_environment_id: Some(ENV2.into()),
        from_page: true,
        ..CheckRequest::default()
    };
    let mine = old_commit(&r.checkout, "mine.txt", "mine");
    let c = iii_cloud::check::check(&h.ctx, page()).await.unwrap();
    assert_eq!(c.commit, mine);
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), mine);
    // An agent's check is of the copy as it is: the person's next commit waits for the person's check.
    let next = old_commit(&r.checkout, "next.txt", "next");
    let c = iii_cloud::check::check(&h.ctx, CheckRequest::default())
        .await
        .unwrap();
    assert_eq!(c.commit, mine);
    let c = iii_cloud::check::check(&h.ctx, page()).await.unwrap();
    assert_eq!(c.commit, next);
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
}

/// The first call of an agent in its own copy asked the person for the folder, and each one after it asked again.
#[tokio::test]
async fn the_copy_of_the_chats_own_project_is_open_to_that_chat_and_no_other_is() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    let given = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let gives = given.clone();
    h.fake.on("harness::filesystem::grant", move |req| {
        gives.lock().unwrap().push(req);
        Ok(serde_json::json!({}))
    });
    let of = |root: &std::path::Path| {
        let root = root.to_owned();
        h.fake.on("session::get", move |_| {
            let metadata = serde_json::json!({ "fs_scope": { "root": root } });
            Ok(serde_json::json!({ "meta": { "metadata": metadata } }))
        });
    };
    let uses = || {
        let req = UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r.checkout)
        };
        iii_cloud::project::use_from_a_chat(&h.ctx, req)
    };
    let elsewhere = tempfile::tempdir().unwrap();
    of(elsewhere.path());
    support::live::as_agent("chat-1", uses()).await.unwrap();
    of(&r.checkout);
    uses().await.unwrap();
    assert!(
        given.lock().unwrap().is_empty(),
        "another folder, or a person"
    );
    let p = support::live::as_agent("chat-1", uses()).await.unwrap();
    let copy = serde_json::json!({ "session_id": "chat-1", "root": p.workspace.unwrap().path });
    assert_eq!(*given.lock().unwrap(), [copy]);
}

/// The page said "1 commit on main isn't on test" beside "Do it for me". The agent worked on what its copy held, put
/// that up again, and the person's commit stayed out with nobody saying so.
#[tokio::test]
async fn do_it_for_me_takes_the_commit_the_person_made_since_the_last_check() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    let req = UseRequest {
        environment_id: Some(ENV2.into()),
        ..use_req(&r.checkout)
    };
    let w = use_project(&h.ctx, req).await.unwrap().workspace.unwrap();
    let c = iii_cloud::check::check(&h.ctx, CheckRequest::default())
        .await
        .unwrap();
    h.ctx.store.update(|s| {
        let imported = serde_json::json!({"id": "p", "name": "p", "slug": "p"});
        s.project.as_mut().unwrap().cloud_project = serde_json::from_value(imported).unwrap();
    });
    let mine = old_commit(&r.checkout, "mine.txt", "mine");
    let auto = iii_cloud::types::HandoffRequest {
        check_id: Some(c.id),
        kind: iii_cloud::types::HandoffKind::Auto,
        mode: Some(iii_cloud::types::AutoMode::Test),
        ..Default::default()
    };
    let auto = iii_cloud::handoff::create(&h.ctx, auto).await.unwrap();
    let of = |s: &iii_cloud::store::State| s.handoffs.iter().find(|h| h.id == auto.id).cloned();
    let its = h.ctx.store.read(of).unwrap().workspace_path;
    assert_eq!(its, w.path);
    let its = std::path::Path::new(&its);
    assert_eq!(git(its, &["rev-parse", "HEAD"]), mine);
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
}

/// D-222: the agent merged the person's commit in its copy, to resolve a conflict. The check of it has the commit,
/// and the page still said that the branch moved after it.
#[tokio::test]
async fn a_commit_the_agent_brought_in_has_not_moved_the_branch() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let first = old_commit(&r.checkout, "mine.txt", "mine");
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    let took = || {
        let p = h.ctx.store.read(|s| s.project.clone().unwrap());
        p.workspace.unwrap().source_sha.unwrap()
    };
    let checks = async || {
        iii_cloud::check::check(&h.ctx, CheckRequest::default())
            .await
            .unwrap()
    };
    let stale = || {
        h.ctx
            .store
            .read(|s| !s.source_unchanged(&s.check.as_ref().unwrap().id))
    };
    // The commit is in the folder alone: the branch did move.
    let second = old_commit(&r.checkout, "more.txt", "more");
    checks().await;
    assert_eq!((took(), stale()), (first, false));
    git(
        &ws,
        &["merge", "-q", "--no-ff", "-m", "Bring it in", &second],
    );
    let checked = checks().await;
    assert!(checked.commits.iter().any(|c| c.sha == second));
    assert_eq!((took(), stale()), (second.clone(), false));
    // The next one is not in what was checked.
    old_commit(&r.checkout, "last.txt", "last");
    checks().await;
    assert_eq!((took(), stale()), (second, false));
}

/// A commit on origin's `main` the checkout does not have.
fn move_main(r: &Repo, file: &str, text: &str) -> String {
    let t = r.root.path().join("other");
    git(
        r.root.path(),
        &["clone", "-q", r.origin.to_str().unwrap(), "other"],
    );
    std::fs::write(t.join(file), text).unwrap();
    git(&t, &["add", "."]);
    git(&t, &["commit", "-m", "moved"]);
    git(&t, &["push", "-q", "origin", "main"]);
    git(&t, &["rev-parse", "HEAD"])
}

/// The person's branch `feature`, nothing of its own yet; Ada's identity for the worker's commits.
fn feature(r: &Repo) {
    for (k, v) in [("user.name", "Ada"), ("user.email", "ada@example.test")] {
        git(&r.checkout, &["config", k, v]);
    }
    git(&r.checkout, &["checkout", "-q", "-b", "feature"]);
}

#[tokio::test]
async fn from_checkout_with_nothing_of_its_own_starts_at_the_environment_ahead_of_it() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let mine = git(&r.checkout, &["rev-parse", "HEAD"]);
    let moved = move_main(&r, "x.txt", "x");
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), moved);
    assert_eq!(
        w.from_head.as_deref(),
        Some(git(&ws, &["rev-parse", "HEAD"]).as_str())
    );
    assert_eq!(git(&r.checkout, &["rev-parse", "HEAD"]), mine);
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn from_checkout_diverged_merges_in_the_worktree_and_never_in_the_checkout() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let mine = old_commit(&r.checkout, "one.txt", "mine");
    let moved = move_main(&r, "x.txt", "x");
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%P%n%s"]),
        format!("{moved} {mine}\nMerge feature into main for the check")
    );
    assert_eq!(
        w.from_head.as_deref(),
        Some(git(&ws, &["rev-parse", "HEAD"]).as_str())
    );
    assert_eq!(git(&ws, &["status", "--porcelain"]), "");
    // The checkout: same branch, same commit, nothing changed, no merge of origin's main.
    assert_eq!(git(&r.checkout, &["rev-parse", "HEAD"]), mine);
    assert_eq!(
        git(&r.checkout, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feature"
    );
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
    assert!(!r.checkout.join("x.txt").exists());
    // A diverging commit of the person's later is merged into the worktree that is there.
    let merged = git(&ws, &["rev-parse", "HEAD"]);
    let two = old_commit(&r.checkout, "two.txt", "mine 2");
    use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap();
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%P"]),
        format!("{merged} {two}")
    );
    assert_eq!(git(&r.checkout, &["rev-parse", "HEAD"]), two);
}

#[tokio::test]
async fn from_checkout_conflict_leaves_the_worktree_clean_at_the_environment() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let mine = old_commit(&r.checkout, "README.md", "mine");
    let moved = move_main(&r, "README.md", "theirs");
    let err = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap_err();
    assert_eq!(err.code, "MERGE_CONFLICT");
    assert!(
        err.message.contains("conflict with main")
            && err.message.ends_with("Conflicting files: README.md."),
        "{}",
        err.message
    );
    let ws = r.root.path().join("work/hello-iii-iii-cloud");
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), moved);
    assert_eq!(git(&ws, &["status", "--porcelain"]), "");
    assert!(
        !std::path::Path::new(&git(&ws, &["rev-parse", "--absolute-git-dir"]))
            .join("MERGE_HEAD")
            .exists()
    );
    assert_eq!(git(&r.checkout, &["rev-parse", "HEAD"]), mine);
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
}

#[tokio::test]
async fn refresh_lists_the_checkouts_commits_the_environment_does_not_serve() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let served = git(&r.origin, &["rev-parse", "main"]);
    let a = old_commit(&r.checkout, "a.txt", "local a");
    let b = old_commit(&r.checkout, "b.txt", "local b");
    let refresh = || async {
        iii_cloud::status::status(
            &h.ctx,
            StatusRequest {
                refresh: Some(true),
            },
        )
        .await
        .unwrap()
        .project
        .unwrap()
        .checkout
        .not_served
    };
    assert_eq!(refresh().await, None, "nothing is served yet");
    let serve = |sha: &str| {
        let d = iii_cloud::watch::to_deploy(
            "http://x",
            (None, None, "production"),
            &serde_json::json!({"id": "d1", "number": 1, "environment_id": ENV, "type": "push", "status": "ready",
                "commit": {"sha": sha}, "stages": [], "error": null, "created_at": "2026-11-25T10:00:00Z"}),
            None,
            false,
        )
        .unwrap();
        h.ctx.store.update(|s| s.put_deploy(d));
    };
    serve(&served);
    let lines = |v: Option<Vec<CommitLine>>| {
        v.map(|v| {
            v.into_iter()
                .map(|l| (l.sha, l.message))
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        lines(refresh().await),
        Some(vec![
            (b.clone(), "local b".into()),
            (a.clone(), "local a".into())
        ])
    );
    // A `use` reads the checkout again: the list comes with it, never "nothing to deploy" until the next refresh.
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let read = iii_cloud::status::status(&h.ctx, StatusRequest { refresh: None })
        .await
        .unwrap();
    assert_eq!(
        lines(read.project.unwrap().checkout.not_served),
        Some(vec![(b, "local b".into()), (a, "local a".into())])
    );
    // The page looks at the folder alone (D-203): a commit made since is there, and every later read has it.
    let c = old_commit(&r.checkout, "c.txt", "local c");
    let asked = server.received_requests().await.unwrap().len();
    let look = || iii_cloud::status::checkout(&h.ctx, CheckoutRequest {});
    let now = look().await.unwrap();
    assert_eq!(now.path, r.checkout.to_string_lossy());
    assert_eq!(now.environment_id.as_deref(), Some(ENV));
    assert_eq!(now.checkout.head, c);
    assert_eq!(lines(now.checkout.not_served.clone()).unwrap()[0].0, c);
    assert_eq!(now.checkout.unsent.as_ref().unwrap()[0].sha, c);
    let kept = h.ctx.store.read(|s| s.project.clone().unwrap().checkout);
    assert_eq!(kept, now.checkout);
    // No network: iii cloud is not asked, and a commit only origin has is left for the whole read.
    assert_eq!(server.received_requests().await.unwrap().len(), asked);
    let main = move_main(&r, "d.txt", "theirs");
    serve(&main);
    assert_eq!(look().await.unwrap().checkout.not_served.unwrap().len(), 3);
    let has_it = std::process::Command::new("git")
        .args(["cat-file", "-e", &main])
        .current_dir(&r.checkout)
        .output()
        .unwrap();
    assert!(!has_it.status.success(), "it was fetched");
    assert_eq!(refresh().await.unwrap().len(), 3);
    // A served commit origin does not have: unknown, not "everything".
    serve("0123456789abcdef0123456789abcdef01234567");
    assert_eq!(refresh().await, None);
}

/// D-194: what only the folder has is said beside a deploy that leaves it out, also when nothing is served
/// yet. What GitHub has, in the same commit or in another, is not that.
#[tokio::test]
async fn the_page_knows_which_commits_only_the_folder_has() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let only_here = || async {
        let request = StatusRequest {
            refresh: Some(true),
        };
        let read = iii_cloud::status::status(&h.ctx, request).await.unwrap();
        let unsent = read.project.unwrap().checkout.unsent?;
        Some(unsent.into_iter().map(|c| c.message).collect::<Vec<_>>())
    };
    assert_eq!(only_here().await, Some(vec![]));
    old_commit(&r.checkout, "sent.txt", "sent");
    git(
        &r.checkout,
        &["push", "-q", "origin", "HEAD:refs/heads/other"],
    );
    let squashed = old_commit(&r.checkout, "squashed.txt", "squashed");
    // This worker's own branch there is not the person's word that it was sent.
    git(
        &r.checkout,
        &[
            "push",
            "-q",
            "origin",
            "HEAD:refs/heads/iii-cloud/fix-production",
        ],
    );
    old_commit(&r.checkout, "mine.txt", "mine");
    git(&r.checkout, &["fetch", "-q", "origin"]);
    assert_eq!(
        only_here().await,
        Some(vec!["mine".into(), "squashed".into()])
    );
    // GitHub has one of them now, in a commit of its own.
    let main = git(&r.checkout, &["rev-parse", "origin/main"]);
    let there = r.root.path().join("there");
    let at = there.to_string_lossy().into_owned();
    git(
        &r.checkout,
        &["worktree", "add", "-q", "--detach", &at, &main],
    );
    git(&there, &["cherry-pick", &squashed]);
    git(
        &there,
        &["commit", "-q", "--amend", "-m", "squashed on GitHub"],
    );
    git(&there, &["push", "-q", "origin", "HEAD:main"]);
    git(&r.checkout, &["fetch", "-q", "origin"]);
    assert_eq!(only_here().await, Some(vec!["mine".into()]));
}

/// D-237: the person's commits went live through a pull request, which GitHub made one commit of: they are not news,
/// and the folder is told that it lacks that one. A new commit over them is the only one that counts, also as one
/// that GitHub does not have (D-245).
#[tokio::test]
async fn commits_that_are_live_in_another_one_are_not_told_as_missing() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    feature(&r);
    git(&r.checkout, &["checkout", "-q", "main"]);
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let before = git(&r.origin, &["rev-parse", "main"]);
    let serve = |number: u64, sha: &str, check: Option<&str>| {
        let d = serde_json::json!({"id": format!("d{number}"), "number": number, "environment_id": ENV, "type": "push",
            "status": "ready", "commit": {"sha": sha}, "stages": [], "error": null,
            "created_at": format!("2026-11-25T10:00:{number}Z")});
        let mut d =
            iii_cloud::watch::to_deploy("http://x", (None, None, "production"), &d, None, false)
                .unwrap();
        d.check_id = check.map(str::to_owned);
        h.ctx.store.update(|s| s.put_deploy(d));
    };
    // (what production lacks, what is live in a commit the folder does not have, what GitHub lacks)
    let refresh = || async {
        let request = StatusRequest {
            refresh: Some(true),
        };
        let read = iii_cloud::status::status(&h.ctx, request).await.unwrap();
        let now = read.project.unwrap().checkout;
        let look = iii_cloud::status::checkout(&h.ctx, CheckoutRequest {}).await;
        assert_eq!(
            look.unwrap().checkout,
            now,
            "the folder alone says the same"
        );
        let names = |all: Vec<CommitLine>| all.into_iter().map(|c| c.message).collect::<Vec<_>>();
        (
            names(now.not_served.unwrap()),
            names(now.live_as_another),
            names(now.unsent.unwrap()),
        )
    };
    let none: Vec<String> = vec![];
    // The files of a commit of the folder's, as one commit on GitHub's main.
    let squash = |tip: &str, name: &str| {
        let (tree, main) = (
            format!("{tip}^{{tree}}"),
            git(&r.origin, &["rev-parse", "main"]),
        );
        let made = git(
            &r.checkout,
            &["commit-tree", &tree, "-p", &main, "-m", name],
        );
        git(
            &r.checkout,
            &["push", "-q", "origin", &format!("{made}:refs/heads/main")],
        );
        made
    };

    // Three commits of the same line: none of them alone is what GitHub has.
    for text in ["one day", "two days", "five days"] {
        old_commit(&r.checkout, "lead.txt", text);
    }
    serve(18, &before, None);
    let all = ["five days", "two days", "one day"].map(str::to_owned);
    assert_eq!(refresh().await, (all.to_vec(), none.clone(), all.to_vec()));
    let mine = git(&r.checkout, &["rev-parse", "HEAD"]);
    let live = squash(&mine, "Lead time (#8)");
    serve(19, &live, None);
    // The folder has not heard of GitHub's main since: what is live says it.
    git(
        &r.checkout,
        &["update-ref", "refs/remotes/origin/main", &before],
    );
    assert_eq!(refresh().await, (none.clone(), all.to_vec(), none.clone()));

    old_commit(&r.checkout, "zone.txt", "zones");
    let zones = vec!["zones".to_owned()];
    assert_eq!(
        refresh().await,
        (zones.clone(), all.to_vec(), zones.clone())
    );

    // Rolled back, they are not live any more, and GitHub has them.
    git(&r.checkout, &["fetch", "-q", "origin"]);
    serve(20, &before, None);
    let four = [&["zones".to_owned()][..], &all].concat();
    assert_eq!(refresh().await, (four.clone(), none.clone(), zones.clone()));

    // A later commit of somebody else's changed the same line: the deployment that took them knows it did.
    let moved = move_main(&r, "lead.txt", "nine days");
    git(&r.checkout, &["fetch", "-q", "origin"]);
    serve(21, &moved, None);
    let unknown = (four.clone(), none.clone(), four.clone());
    assert_eq!(refresh().await, unknown, "git alone can't say");
    let (plan, _) = iii_cloud::check::plan_part(&serde_json::json!({"can_deploy": true}));
    let check = serde_json::json!({
        "id": "c8", "environment_id": ENV, "commit": mine, "base": before, "checked_at": "2026-11-25T10:00:00Z",
        "duration_ms": 1, "plan": plan, "problems": [], "run": null, "ready": true, "report": "",
        "here": {"problems": 0, "iii_version": null, "accepts_cloud_block": true},
    });
    let check: Check = serde_json::from_value(check).unwrap();
    h.ctx.store.update(|s| s.checks.push(check));
    serve(19, &live, Some("c8"));
    serve(21, &moved, None);
    assert_eq!(
        refresh().await,
        (zones.clone(), all.to_vec(), zones.clone())
    );

    // Not once that deployment is rolled back.
    serve(22, &before, None);
    assert_eq!(refresh().await, (four, none.clone(), zones));

    // The folder takes in what is live, as the page says: nothing is left, and nothing to bring.
    git(&r.checkout, &["reset", "-q", "--hard", &mine]);
    serve(23, &live, None);
    git(&r.checkout, &["fetch", "-q", "origin", &live]);
    git(&r.checkout, &["merge", "-q", "--no-edit", &live]);
    assert_eq!(refresh().await, (none.clone(), none.clone(), none.clone()));
    // One with no file, right over what is live, is asked for on purpose.
    git(&r.checkout, &["reset", "-q", "--hard", &live]);
    git(
        &r.checkout,
        &["commit", "-q", "--allow-empty", "-m", "Again"],
    );
    // On GitHub's main, which went on, it changes nothing.
    assert_eq!(refresh().await, (vec!["Again".into()], none.clone(), none));
}

/// D-319: "Your 7 commits are live in #7" was said of one: the folder that never takes GitHub's commits keeps the ones that
/// went up before too, and the merges it made of them.
#[tokio::test]
async fn the_commits_that_are_live_in_another_one_are_of_the_last_deployment() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    feature(&r);
    git(&r.checkout, &["checkout", "-q", "main"]);
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    // Deployment `number` of what GitHub makes of the folder: one commit over its main.
    let serve = |number: u64, status: &str, sha: &str| {
        let d = serde_json::json!({"id": format!("d{number}"), "number": number, "environment_id": ENV, "type": "push",
            "status": status, "commit": {"sha": sha}, "stages": [], "error": null,
            "created_at": format!("2026-11-25T10:00:{number}Z")});
        let place = (None, None, "production");
        let d = iii_cloud::watch::to_deploy("http://x", place, &d, None, false).unwrap();
        h.ctx.store.update(|s| s.put_deploy(d));
    };
    let squash = |name: &str| {
        let main = git(&r.origin, &["rev-parse", "main"]);
        let made = ["commit-tree", "HEAD^{tree}", "-p", &main, "-m", name];
        let made = git(&r.checkout, &made);
        let to = format!("{made}:refs/heads/main");
        git(&r.checkout, &["push", "-q", "origin", &to]);
        made
    };
    let live = || async {
        let look = iii_cloud::status::checkout(&h.ctx, CheckoutRequest {}).await;
        let now = look.unwrap().checkout;
        assert_eq!(now.not_served.unwrap(), [], "all of it is live");
        let names = now.live_as_another.into_iter().map(|c| c.message);
        names.collect::<Vec<_>>()
    };

    for text in ["Say the hours", "Say the price"] {
        old_commit(&r.checkout, text, text);
    }
    let first = squash("Hours and price (#1)");
    serve(16, "ready", &first);
    let two = ["Say the price", "Say the hours"];
    assert_eq!(live().await, two, "nobody knows of one before");

    // The folder takes in what was live, and goes on.
    git(&r.checkout, &["merge", "-q", "--no-edit", &first]);
    old_commit(&r.checkout, "cart", "Add the cart");
    let second = squash("Add the cart (#2)");
    serve(17, "failed", &second);
    serve(18, "ready", &second);
    assert_eq!(live().await, ["Add the cart"]);
    // The same commit again, as after a Retry or another value: it is the one that is live.
    serve(19, "ready", &second);
    assert_eq!(live().await, ["Add the cart"]);
    // Or goes on, and then takes it in.
    old_commit(&r.checkout, "gifts", "Add gifts");
    git(&r.checkout, &["merge", "-q", "--no-edit", &second]);
    let third = squash("Add gifts (#3)");
    serve(20, "ready", &third);
    assert_eq!(live().await, ["Add gifts"]);

    // Somebody else's went live after: none of these did with it.
    let other = move_main(&r, "other", "Somebody else's");
    git(&r.checkout, &["fetch", "-q", "origin"]);
    serve(21, "ready", &other);
    assert_eq!(live().await, [""; 0]);
}

#[tokio::test]
async fn forget_names_its_row_by_folder_and_cloud_project() {
    let server = MockServer::start().await;
    let h = connected(&server, "worker-compose.yaml").await;
    let entry = |path: &str, cloud: &str| RecentProject {
        path: path.into(),
        repository: "ada/hello-iii".into(),
        cloud_project_id: cloud.into(),
        cloud_project_name: "registry".into(),
        team_name: None,
        environment_id: None,
        environment_name: None,
        mode: WorkspaceMode::Worktree,
        used_at: "t".into(),
        missing: false,
        team_id: None,
    };
    h.ctx.store.update(|s| {
        s.recent_projects = vec![entry("/a", "p"), entry("/a", "q"), entry("/b", "p")];
    });
    let forget = |path: &str, cloud: &str| {
        let request = ProjectForget {
            path: path.into(),
            cloud_project_id: cloud.into(),
            confirm: Some(true),
        };
        let ctx = h.ctx.clone();
        async move {
            iii_cloud::project::forget(&ctx, request)
                .await
                .unwrap()
                .removed
        }
    };
    // Its folder and cloud project together name the row: the folder's other project stays.
    assert!(forget("/a", "p").await);
    let keys = h.ctx.store.read(|s| {
        s.recent_projects
            .iter()
            .map(|r| (r.path.clone(), r.cloud_project_id.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        keys,
        vec![("/a".into(), "q".into()), ("/b".into(), "p".into())]
    );
    // Gone already: nothing to take off.
    assert!(!forget("/a", "p").await);
}

/// A fix that waits for the agent of `environment`.
fn waits_in(environment: &str) -> QueuedFix {
    QueuedFix {
        id: format!("fix-{environment}"),
        environment_id: environment.into(),
        request: HandoffRequest::default(),
        deployment_number: None,
        why: None,
        leave: Leave::default(),
        left_at_ms: None,
        chat: None,
    }
}

#[tokio::test]
async fn forget_says_what_only_this_machine_has_then_deletes_it_and_keeps_the_checkout() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let ws = use_project(&h.ctx, use_req(&r.checkout))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let wt = std::path::PathBuf::from(&ws.path);
    let row = RecentProject {
        path: r.checkout.to_string_lossy().into(),
        repository: "ada/hello-iii".into(),
        cloud_project_id: "p".into(),
        cloud_project_name: "registry".into(),
        team_id: None,
        team_name: None,
        environment_id: Some(ENV.into()),
        environment_name: None,
        mode: WorkspaceMode::Worktree,
        used_at: "t".into(),
        missing: false,
    };
    h.ctx.store.update(|s| {
        s.recent_projects = vec![row.clone()];
        s.project.as_mut().unwrap().cloud_project = Some(CloudProject {
            id: "p".into(),
            name: "registry".into(),
            slug: "registry".into(),
            created_at: None,
            last_deployment_at: None,
        });
    });
    let forget = |confirm: Option<bool>| {
        let request = ProjectForget {
            path: row.path.clone(),
            cloud_project_id: row.cloud_project_id.clone(),
            confirm,
        };
        let ctx = h.ctx.clone();
        async move { iii_cloud::project::forget(&ctx, request).await }
    };
    // The agent's work no remote has: a commit, and a file not committed.
    std::fs::write(wt.join("fix.txt"), "x").unwrap();
    git(&wt, &["add", "fix.txt"]);
    git(&wt, &["commit", "-qm", "fix"]);
    std::fs::write(wt.join("more.txt"), "y").unwrap();
    // It is the project in use (the only one here); its records sit beside another environment's.
    h.ctx.store.update(|s| {
        s.check = Some(a_check(ENV, "a"));
        s.checks = vec![a_check(ENV, "a"), a_check("other-env", "b")];
        s.skipped_values
            .insert(ENV.into(), ["A".to_string()].into());
        s.skipped_values
            .insert("other-env".into(), ["B".to_string()].into());
        s.fix_queue = [ENV, "other-env"].map(waits_in).into();
    });
    // Asked first: nothing goes, and the answer names what would be lost.
    let asked = forget(None).await.unwrap();
    assert!(!asked.removed);
    assert_eq!(asked.worktrees, vec![ws.path.clone()]);
    assert_eq!(
        asked.branches,
        vec!["iii-cloud/ready-production-0a1b2".to_string()]
    );
    assert_eq!(asked.unsaved.len(), 1);
    assert_eq!((asked.unsaved[0].files, asked.unsaved[0].commits), (1, 1));
    assert!(wt.join("more.txt").exists());
    assert_eq!(h.ctx.store.read(|s| s.recent_projects.len()), 1);

    // A local run going in its worktree (here of another environment): its folder names it, and it is stopped
    // before the worktree goes.
    let (cancel, mut cancelled) = tokio::sync::watch::channel(false);
    let (ended, done) = tokio::sync::watch::channel(false);
    h.ctx.runs.lock().unwrap().insert(
        ws.path.clone(),
        iii_cloud::ctx::ActiveRun {
            id: "run".into(),
            env_id: "other-env".into(),
            key: None,
            followers: Default::default(),
            cancel,
            done,
        },
    );
    let run = tokio::spawn(async move {
        let _ = cancelled.wait_for(|c| *c).await;
        let _ = ended.send(true);
    });

    assert!(forget(Some(true)).await.unwrap().removed);
    tokio::time::timeout(std::time::Duration::from_secs(1), run)
        .await
        .expect("the run was stopped")
        .unwrap();
    assert!(!wt.exists());
    assert_eq!(git(&r.checkout, &["branch", "--list", "iii-cloud/*"]), "");
    // The checkout stays; only the patterns iii-cloud alone uses leave its exclude.
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
    let exclude = std::fs::read_to_string(r.checkout.join(".git/info/exclude")).unwrap();
    assert!(!exclude.contains("iii-cloud-run"));
    assert!(exclude.lines().any(|l| l == ".env"));
    h.ctx.store.read(|s| {
        assert!(s.recent_projects.is_empty());
        // No fix that waited there begins in a folder that was forgotten.
        assert_eq!(s.fix_queue, [waits_in("other-env")]);
        let envs: Vec<&str> = s.checks.iter().map(|c| c.environment_id.as_str()).collect();
        assert_eq!(envs, vec!["other-env"]);
        assert_eq!(
            s.skipped_values.keys().collect::<Vec<_>>(),
            vec!["other-env"]
        );
        assert!(s.worktree_started.is_empty() && s.worktree_base.is_empty());
        // Nothing is selected any more: Home starts over.
        assert!(s.project.is_none() && s.check.is_none());
    });
}

#[test]
fn recent_projects_keep_one_entry_per_folder_and_project_and_at_most_thirty() {
    let entry = |path: &str, cloud: &str| RecentProject {
        path: path.into(),
        repository: "ada/hello-iii".into(),
        cloud_project_id: cloud.into(),
        cloud_project_name: "registry".into(),
        team_name: None,
        environment_id: None,
        environment_name: None,
        mode: WorkspaceMode::Worktree,
        used_at: "t".into(),
        missing: false,
        team_id: None,
    };
    let mut s = iii_cloud::store::State::default();
    for i in 0..32 {
        s.remember_project(entry(&format!("/r{i}"), "p"));
    }
    let paths: Vec<String> = s.recent_projects.iter().map(|r| r.path.clone()).collect();
    let newest: Vec<String> = (2..32).rev().map(|i| format!("/r{i}")).collect();
    assert_eq!(paths, newest, "the newest thirty, newest first");
    // Used again: moved to the front, not listed twice. Another cloud project
    // of the same folder is its own entry.
    s.remember_project(entry("/r5", "p"));
    s.remember_project(entry("/r9", "other"));
    let keys: Vec<(&str, &str)> = s
        .recent_projects
        .iter()
        .map(|r| (r.path.as_str(), r.cloud_project_id.as_str()))
        .collect();
    assert_eq!(&keys[..3], &[("/r9", "other"), ("/r5", "p"), ("/r31", "p")]);
    assert_eq!(keys.len(), 30);
    assert_eq!(keys.iter().filter(|k| k.0 == "/r5").count(), 1);
}

/// A branch `name` on origin only, one commit `file` past origin's main.
fn origin_branch(r: &Repo, name: &str, file: &str) -> String {
    let t = r.root.path().join(format!("clone-{name}"));
    git(
        r.root.path(),
        &[
            "clone",
            "-q",
            r.origin.to_str().unwrap(),
            t.file_name().unwrap().to_str().unwrap(),
        ],
    );
    git(&t, &["checkout", "-q", "-b", name]);
    std::fs::write(t.join(file), name).unwrap();
    git(&t, &["add", "."]);
    git(&t, &["commit", "-m", name]);
    git(&t, &["push", "-q", "origin", name]);
    git(&t, &["rev-parse", "HEAD"])
}

#[tokio::test]
async fn refresh_lists_the_branches_newest_first_with_what_the_environment_lacks() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    feature(&r);
    // 36 old branches: only the newest 30 branches are listed.
    git(&r.checkout, &["checkout", "-q", "-b", "old"]);
    old_commit(&r.checkout, "old.txt", "old");
    for i in 0..35 {
        git(&r.checkout, &["branch", &format!("b{i}")]);
    }
    git(&r.checkout, &["checkout", "-q", "feature"]);
    for f in ["one.txt", "two.txt"] {
        std::fs::write(r.checkout.join(f), f).unwrap();
        git(&r.checkout, &["add", "."]);
        git(&r.checkout, &["commit", "-q", "-m", f]);
    }
    origin_branch(&r, "feature-x", "x.txt");
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let branches = iii_cloud::status::status(
        &h.ctx,
        StatusRequest {
            refresh: Some(true),
        },
    )
    .await
    .unwrap()
    .project
    .unwrap()
    .checkout
    .branches;
    assert_eq!(branches.len(), 30);
    let find = |n: &str| branches.iter().find(|b| b.name == n);
    let f = find("feature").unwrap();
    assert_eq!(
        (f.remote, f.ahead, f.is_env_branch),
        (false, Some(2), false)
    );
    let main = find("main").unwrap();
    assert_eq!((main.ahead, main.is_env_branch), (Some(0), true));
    assert!(
        find("origin/main").is_none(),
        "the local main stands for it"
    );
    let x = find("origin/feature-x").unwrap();
    assert_eq!((x.remote, x.ahead), (true, Some(1)));
    assert!(
        branches
            .windows(2)
            .all(|w| w[0].committed_at >= w[1].committed_at),
        "newest first"
    );
    assert_eq!(f.sha, git(&r.checkout, &["rev-parse", "feature"]));
}

#[tokio::test]
async fn from_checkout_takes_the_branch_named_as_source_instead_of_head() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let mine = old_commit(&r.checkout, "one.txt", "mine");
    let with = |source: &str| UseRequest {
        source: Some(source.into()),
        ..from_checkout(&r.checkout, ENV2)
    };
    // The environment's own branch: nothing of the person's comes in.
    let w = use_project(&h.ctx, with("main"))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    let main = git(&r.origin, &["rev-parse", "main"]);
    assert_eq!(git(&ws, &["rev-parse", "HEAD"]), main);
    assert!(!ws.join("one.txt").exists());
    assert_eq!(
        (w.source.as_deref(), w.from_head.as_deref()),
        (Some("main"), Some(main.as_str()))
    );
    // `source_sha` is what the source pointed at when it was taken.
    assert_eq!(w.source_sha.as_deref(), Some(main.as_str()));
    // Another branch, on origin only, diverged from main: merged in the
    // worktree.
    let x = origin_branch(&r, "feature-x", "x.txt");
    let moved = move_main(&r, "m.txt", "m");
    let w = use_project(&h.ctx, with("origin/feature-x"))
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%s", "HEAD"]),
        "Merge origin/feature-x into main for the check"
    );
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%P", "HEAD"]),
        format!("{moved} {x}")
    );
    assert_eq!(w.source.as_deref(), Some("origin/feature-x"));
    assert_eq!(w.source_sha.as_deref(), Some(x.as_str()));
    assert_eq!(
        w.from_head.as_deref(),
        Some(git(&ws, &["rev-parse", "HEAD"]).as_str())
    );
    // A plain `use` keeps the source with what the worktree took.
    let plain = use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r.checkout)
        },
    )
    .await
    .unwrap()
    .workspace
    .unwrap();
    assert_eq!(plain.source.as_deref(), Some("origin/feature-x"));
    // Never the worktree's own head (the merge): the page's "moved since" compares the source's tip.
    assert_eq!(plain.source_sha.as_deref(), Some(x.as_str()));
    // The checkout is never touched.
    assert_eq!(git(&r.checkout, &["rev-parse", "HEAD"]), mine);
    assert_eq!(
        git(&r.checkout, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "feature"
    );
    assert_eq!(git(&r.checkout, &["status", "--porcelain"]), "");
    // A branch that is not here, or a source without `from: checkout`, is refused.
    for req in [
        with("nope"),
        with("origin/nope"),
        UseRequest {
            source: Some("main".into()),
            environment_id: Some(ENV2.into()),
            ..use_req(&r.checkout)
        },
    ] {
        let err = use_project(&h.ctx, req).await.unwrap_err();
        assert_eq!(err.code, "INVALID_REQUEST", "{}", err.message);
    }
    // Without a source it is the checkout's HEAD.
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(w.source_sha.as_deref(), Some(mine.as_str()));
}

#[tokio::test]
async fn a_merge_the_agent_has_not_committed_is_never_touched() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    old_commit(&r.checkout, "README.md", "mine");
    move_main(&r, "README.md", "theirs");
    let err = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap_err();
    assert_eq!(err.code, "MERGE_CONFLICT");
    // The agent merges by hand, resolves and stages, and has not committed yet.
    let ws = r.root.path().join("work/hello-iii-iii-cloud");
    let merge = std::process::Command::new("git")
        .args(["merge", "feature"])
        .current_dir(&ws)
        .output()
        .unwrap();
    assert!(!merge.status.success(), "a conflict");
    std::fs::write(ws.join("README.md"), "both").unwrap();
    git(&ws, &["add", "README.md"]);
    let err = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap_err();
    assert_eq!(err.code, "MERGE_IN_PROGRESS");
    assert!(
        err.message
            .starts_with("Your agent started merging feature in "),
        "{}",
        err.message
    );
    git(&ws, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]);
    assert_eq!(git(&ws, &["diff", "--cached", "--name-only"]), "README.md");
    assert_eq!(
        std::fs::read_to_string(ws.join("README.md")).unwrap(),
        "both"
    );
}

#[tokio::test]
async fn the_fix_branch_out_in_the_persons_checkout_gets_a_new_name_and_the_checkout_untouched() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    git(
        &r.checkout,
        &["checkout", "-q", "-b", "iii-cloud/ready-staging-0a1b2"],
    );
    old_commit(&r.checkout, "one.txt", "mine");
    std::fs::write(r.checkout.join("README.md"), "changed\n").unwrap();
    std::fs::write(r.checkout.join("new.txt"), "new").unwrap();
    let before = (
        git(&r.checkout, &["rev-parse", "HEAD"]),
        git(&r.checkout, &["status", "--porcelain"]),
    );
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    assert_eq!(w.branch, "iii-cloud/ready-staging-0a1b2-2");
    let ws = std::path::Path::new(&w.path);
    assert!(!iii_cloud::project::same_path(ws, &r.checkout));
    assert!(
        !ws.join("new.txt").exists(),
        "an uncommitted file is not copied"
    );
    assert_eq!(
        (
            git(&r.checkout, &["rev-parse", "HEAD"]),
            git(&r.checkout, &["status", "--porcelain"]),
        ),
        before
    );
    assert_eq!(
        std::fs::read_to_string(r.checkout.join("README.md")).unwrap(),
        "changed\n"
    );
    assert_eq!(
        std::fs::read_to_string(r.checkout.join("new.txt")).unwrap(),
        "new"
    );
}

/// A commit pushed to another branch, from another clone, is pushed: the check
/// fetches only the environment branch, so `pushed` looks once more at every branch.
#[tokio::test]
async fn a_commit_on_another_branch_pushed_from_another_clone_is_pushed() {
    let r = repo();
    let other = r.root.path().join("other-clone");
    git(
        r.root.path(),
        &["clone", r.origin.to_str().unwrap(), other.to_str().unwrap()],
    );
    git(&other, &["checkout", "-b", "feature"]);
    git(&other, &["commit", "--allow-empty", "-m", "elsewhere"]);
    git(&other, &["push", "origin", "feature"]);
    let sha = git(&other, &["rev-parse", "HEAD"]);
    // The checkout has the commit (fetched by id, as the check does) and no ref for it.
    git(&r.checkout, &["fetch", "origin", &sha]);
    assert!(
        git(&r.checkout, &["branch", "-r", "--contains", &sha]).is_empty(),
        "no tracking ref has it yet"
    );
    assert!(pushed(&r.checkout, &sha).await);
    // And one that is on no branch of the remote is still not pushed.
    git(
        &r.checkout,
        &["commit", "--allow-empty", "-m", "local only"],
    );
    let local = git(&r.checkout, &["rev-parse", "HEAD"]);
    assert!(!pushed(&r.checkout, &local).await);
    // Pushed to origin's main, the tracking ref has it.
    git(&r.checkout, &["push", "origin", "main"]);
    assert!(pushed(&r.checkout, &local).await);
}

/// The workspace's source commit is part of what a check was made for, so a branch
/// switched in the checkout is seen with no name given; the ordinary flows are not refused.
#[tokio::test]
async fn a_check_is_for_the_source_commit_and_ordinary_flows_keep_it() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    staging(&server).await;
    feature(&r);
    let w = use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap()
        .workspace
        .unwrap();
    let ws = std::path::PathBuf::from(&w.path);
    let mut c = a_check(ENV2, &git(&ws, &["rev-parse", "HEAD"]));
    c.id = "c1".into();
    h.ctx.store.update(|s| s.put_check_for(c, true));
    let fine = |h: &support::Harness| h.ctx.store.read(|s| s.source_unchanged("c1"));
    assert!(fine(&h));
    // The agent commits on the fix branch: the source's commit does not move.
    old_commit(&ws, "agent.txt", "agent work");
    assert!(fine(&h));
    // A plain `use` again keeps what the worktree took.
    use_project(
        &h.ctx,
        UseRequest {
            environment_id: Some(ENV2.into()),
            ..use_req(&r.checkout)
        },
    )
    .await
    .unwrap();
    assert!(fine(&h));
    // The same branch taken again with the same tip: unchanged.
    use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap();
    assert!(fine(&h));
    // The person switches the checkout to another branch and `use`s it: refused.
    git(&r.checkout, &["checkout", "-q", "-b", "feat-b"]);
    old_commit(&r.checkout, "b.txt", "b");
    use_project(&h.ctx, from_checkout(&r.checkout, ENV2))
        .await
        .unwrap();
    assert!(!fine(&h));
}

#[tokio::test]
async fn use_is_refused_while_a_local_run_of_the_environment_goes() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let (cancel, _) = tokio::sync::watch::channel(false);
    let (_done_tx, done) = tokio::sync::watch::channel(false);
    h.ctx.runs.lock().unwrap().insert(
        "/some/worktree".into(),
        iii_cloud::ctx::ActiveRun {
            id: "run-going".into(),
            env_id: ENV.into(),
            key: None,
            followers: Default::default(),
            cancel,
            done,
        },
    );
    // The worktree the use would take is the run's: refused, and the message names no run id.
    let err = use_project(&h.ctx, use_req(&r.checkout)).await.unwrap_err();
    assert_eq!(err.code, "RUN_BUSY", "{}", err.message);
    assert!(!err.message.contains("run-going"), "{}", err.message);
    // Once it ended, the use goes on.
    h.ctx.runs.lock().unwrap().clear();
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
}

#[tokio::test]
async fn folders_lists_a_home_folder_with_each_repository_read() {
    use iii_cloud::project::folders_under;
    let h = support::harness(
        "http://cloud.test",
        std::sync::Arc::new(support::Fake::default()),
    );
    let home = tempfile::tempdir().unwrap();
    let ws = home.path().join("workspaces");
    for (name, remote) in [
        ("b-repo", Some("git@github.com:acme/b-repo.git")),
        ("A-lab", Some("https://gitlab.com/acme/lab.git")),
        ("scratch", None),
    ] {
        let dir = ws.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        if let Some(url) = remote {
            git(&dir, &["remote", "add", "origin", url]);
        }
    }
    std::fs::create_dir_all(ws.join("notes")).unwrap();
    std::fs::create_dir_all(ws.join(".cache")).unwrap();
    // A linked worktree of b-repo: a copy, marked so.
    git(
        &ws.join("b-repo"),
        &["commit", "-q", "--allow-empty", "-m", "x"],
    );
    git(&ws.join("b-repo"), &["worktree", "add", "-q", "../b-copy"]);
    let req = |path: Option<&str>| FoldersRequest {
        path: path.map(str::to_string),
    };
    // No project in use: ~/workspaces.
    let list = folders_under(&h.ctx, home.path(), req(None)).await.unwrap();
    let home_path = home.path().canonicalize().unwrap();
    assert_eq!(list.path, home_path.join("workspaces").to_string_lossy());
    assert_eq!(list.parent.as_deref(), Some(&*home_path.to_string_lossy()));
    let rows: Vec<_> = list
        .folders
        .iter()
        .map(|f| (f.name.as_str(), f.git, f.worktree, f.repository.as_deref()))
        .collect();
    // By name, hidden ones out; only a GitHub origin names a repository.
    assert_eq!(
        rows,
        vec![
            ("A-lab", true, false, None),
            ("b-copy", true, true, Some("acme/b-repo")),
            ("b-repo", true, false, Some("acme/b-repo")),
            ("notes", false, false, None),
            ("scratch", true, false, None),
        ]
    );
    assert_eq!(list.folders[2].branch.as_deref(), Some("main"));
    assert!(!list.folders[2].worktree);
    // Up from home goes on: any folder the person can read is listed.
    let top = folders_under(&h.ctx, home.path(), req(Some("~")))
        .await
        .unwrap();
    assert_eq!(
        top.parent.as_deref(),
        home_path.parent().map(|p| p.to_string_lossy()).as_deref()
    );
    assert_eq!(top.folders.len(), 1);
    // A folder outside home (an external disk), and a link in home to it, both list it.
    let disk = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(disk.path().join("projetos").join("app")).unwrap();
    let disk_path = disk.path().canonicalize().unwrap().join("projetos");
    let outside = folders_under(
        &h.ctx,
        home.path(),
        req(Some(&disk.path().join("projetos").to_string_lossy())),
    )
    .await
    .unwrap();
    assert_eq!(outside.path, disk_path.to_string_lossy());
    assert_eq!(outside.folders[0].name, "app");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(disk.path().join("projetos"), home.path().join("projetos"))
            .unwrap();
        let linked = folders_under(&h.ctx, home.path(), req(Some("~/projetos")))
            .await
            .unwrap();
        assert_eq!(linked.path, disk_path.to_string_lossy());
        assert_eq!(linked.folders[0].name, "app");
    }
    // A path that is no folder is refused in the words the page shows as "There is no folder at …".
    for missing in ["/nowhere/at/all", "~/notes-not-here"] {
        let err = folders_under(&h.ctx, home.path(), req(Some(missing)))
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_REQUEST", "{missing}");
        assert!(
            err.message.contains("no such file"),
            "{missing}: {}",
            err.message
        );
    }
}

#[tokio::test]
async fn a_refresh_iii_cloud_did_not_answer_keeps_refreshed_at_and_says_why() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let refresh = || async {
        iii_cloud::status::status(
            &h.ctx,
            StatusRequest {
                refresh: Some(true),
            },
        )
        .await
        .unwrap()
    };
    let ok = refresh().await;
    assert!(ok.refresh_error.is_none());
    assert_ne!(ok.refreshed_at.as_deref(), Some("2020-01-01T00:00:00Z"));
    h.ctx
        .store
        .update(|s| s.refreshed_at = Some("2020-01-01T00:00:00Z".into()));
    // A 404 is an answer: the stamp moves and nothing is held.
    server.reset().await;
    let answered = refresh().await;
    assert!(answered.refresh_error.is_none());
    assert_ne!(
        answered.refreshed_at.as_deref(),
        Some("2020-01-01T00:00:00Z")
    );
    // A 5xx is no answer: the stamp is held and the error says why.
    h.ctx
        .store
        .update(|s| s.refreshed_at = Some("2020-01-01T00:00:00Z".into()));
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}")))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let failed = refresh().await;
    assert_eq!(failed.refreshed_at.as_deref(), Some("2020-01-01T00:00:00Z"));
    assert!(failed.refresh_error.is_some());
    // The error is stored: a plain read (the page polls) still carries it.
    let read = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    assert!(read.refresh_error.is_some());
    // A connection change clears it.
    let conn = h.ctx.store.read(|s| s.connection.clone()).unwrap();
    h.ctx.set_connection(conn);
    let read = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    assert!(read.refresh_error.is_none());
}

/// A silent iii cloud costs one wait, not one per read: the refresh stamps the error at the first failed call.
/// (The client's own timeouts are fixed constants: this tests the skip with a server that drops every connection.)
#[tokio::test]
async fn a_refresh_stops_at_the_first_call_iii_cloud_never_answers() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = accepted.clone();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            // A background poll may connect and hang up unsent: only a connection that asked something counts.
            use tokio::io::AsyncReadExt;
            let mut conn = conn;
            if conn.read(&mut [0u8; 16]).await.unwrap_or(0) > 0 {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
    });
    let mut cfg = (*h.ctx.config().await).clone();
    cfg.cloud_url = url;
    *h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    let status = iii_cloud::status::status(
        &h.ctx,
        StatusRequest {
            refresh: Some(true),
        },
    )
    .await
    .unwrap();
    assert_eq!(status.refresh_error.unwrap().code, "CLOUD_UNREACHABLE");
    assert_eq!(accepted.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A refresh with iii cloud unreachable still reads the local checkout.
#[tokio::test]
async fn an_unreachable_refresh_still_picks_up_local_changes() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            drop(conn);
        }
    });
    let mut cfg = (*h.ctx.config().await).clone();
    cfg.cloud_url = url;
    *h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    std::fs::write(r.checkout.join("later.txt"), "x").unwrap();
    let status = iii_cloud::status::status(
        &h.ctx,
        StatusRequest {
            refresh: Some(true),
        },
    )
    .await
    .unwrap();
    assert_eq!(status.refresh_error.unwrap().code, "CLOUD_UNREACHABLE");
    let files = status.project.unwrap().checkout.changed_files;
    assert!(files.contains(&"later.txt".to_string()), "{files:?}");
}

/// A held refresh error does not outlive a call iii cloud answered with a 2xx.
#[tokio::test]
async fn a_successful_cloud_call_clears_a_held_refresh_error() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    h.ctx.store.update(|s| {
        s.refresh_error =
            Some(iii_cloud::error::CloudError::new("CLOUD_UNREACHABLE", "held").to_worker_error())
    });
    h.ctx
        .call(&iii_cloud::cloud::Req::get("/keys/self"))
        .await
        .unwrap();
    assert!(h.ctx.store.read(|s| s.refresh_error.is_none()));
}

#[tokio::test]
async fn a_recent_project_whose_folder_is_gone_stays_missing_and_opening_it_says_so() {
    let server = MockServer::start().await;
    let h = connected(&server, "worker-compose.yaml").await;
    let gone = "/nonexistent/home-eval/hello-iii";
    h.ctx.store.update(|s| {
        s.recent_projects = vec![RecentProject {
            path: gone.into(),
            repository: "ada/hello-iii".into(),
            cloud_project_id: "p".into(),
            cloud_project_name: "registry".into(),
            team_id: None,
            team_name: None,
            environment_id: Some(ENV.into()),
            environment_name: None,
            mode: WorkspaceMode::Worktree,
            used_at: "t".into(),
            missing: false,
        }];
    });
    let status = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    assert_eq!(status.recent_projects.len(), 1);
    assert!(status.recent_projects[0].missing);
    let err = use_project(&h.ctx, use_req(std::path::Path::new(gone)))
        .await
        .unwrap_err();
    assert_eq!(err.code, "FOLDER_MISSING");
    assert!(err.message.contains(gone));
}

#[tokio::test]
async fn the_project_in_use_says_when_its_folder_is_gone() {
    let server = MockServer::start().await;
    let r = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    use_project(&h.ctx, use_req(&r.checkout)).await.unwrap();
    let read = || async {
        iii_cloud::status::status(&h.ctx, StatusRequest::default())
            .await
            .unwrap()
    };
    assert!(!read().await.project_missing);
    h.ctx
        .store
        .update(|s| s.project.as_mut().unwrap().path = "/nonexistent/home-eval/hello-iii".into());
    assert!(read().await.project_missing);
}

#[tokio::test]
async fn a_held_deployment_with_no_origin_takes_its_folder_from_the_project_that_owns_the_environment()
 {
    let server = MockServer::start().await;
    let h = connected(&server, "worker-compose.yaml").await;
    h.ctx.store.update(|s| {
        s.recent_projects = vec![RecentProject {
            path: "/work/hello-iii".into(),
            repository: "ada/hello-iii".into(),
            cloud_project_id: "p".into(),
            cloud_project_name: "registry".into(),
            team_id: None,
            team_name: None,
            environment_id: Some(ENV.into()),
            environment_name: None,
            mode: WorkspaceMode::Worktree,
            used_at: "t".into(),
            missing: false,
        }];
        let d = iii_cloud::watch::to_deploy(
            "http://x",
            (None, None, "production"),
            &serde_json::json!({"id": "d9", "number": 9, "environment_id": ENV, "type": "push",
                "status": "needs_action", "commit": {"sha": "abc"}, "stages": [], "error": null,
                "created_at": "2026-11-25T10:00:00Z"}),
            None,
            false,
        )
        .unwrap();
        s.put_deploy(d);
    });
    let status = iii_cloud::status::status(&h.ctx, StatusRequest::default())
        .await
        .unwrap();
    let held = &status.running_deploys[0];
    assert_eq!(held.path.as_deref(), Some("/work/hello-iii"));
    assert_eq!(held.cloud_project_id.as_deref(), Some("p"));
    assert_eq!(held.project_name.as_deref(), Some("registry"));
}

#[tokio::test]
async fn signing_in_again_drops_the_signed_out_problem_from_the_kept_checks() {
    let server = MockServer::start().await;
    let h = connected(&server, "worker-compose.yaml").await;
    let signed_out = |n: &str| {
        let mut c = a_check(n, "abc");
        c.here.problems = 2;
        c.problems = vec![
            iii_cloud::local::here(
                "SIGN_IN_REQUIRED",
                "Not signed in".into(),
                None,
                Owner::Person,
                None,
            ),
            iii_cloud::local::here("OTHER", "Other".into(), None, Owner::Agent, None),
        ];
        c
    };
    h.ctx.store.update(|s| {
        s.check = Some(signed_out("e1"));
        s.checks = vec![signed_out("e2")];
    });
    let mut conn = h.ctx.store.read(|s| s.connection.clone()).unwrap();
    conn.status = ConnStatus::Connected;
    h.ctx.set_connection(conn);
    h.ctx.store.read(|s| {
        for c in s.check.iter().chain(s.checks.iter()) {
            assert_eq!(c.problems.len(), 1);
            assert_eq!(c.problems[0].code, "OTHER");
            assert_eq!(c.here.problems, 1);
        }
    });
}

#[tokio::test]
async fn dropping_the_signed_out_problem_tells_an_open_page_with_a_check_event() {
    let server = MockServer::start().await;
    let h = connected(&server, "worker-compose.yaml").await;
    let mut c = a_check("e1", "abc");
    c.here.problems = 1;
    c.problems = vec![iii_cloud::local::here(
        "SIGN_IN_REQUIRED",
        "Not signed in".into(),
        None,
        Owner::Person,
        None,
    )];
    h.ctx.store.update(|s| s.check = Some(c));
    let before = h.fake.events.lock().unwrap().len();
    let conn = h.ctx.store.read(|s| s.connection.clone()).unwrap();
    h.ctx.set_connection(conn.clone());
    let events = h.fake.events.lock().unwrap().clone();
    let seen: Vec<_> = events[before..]
        .iter()
        .filter(|e| e.kind == EventKind::Check)
        .collect();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].record["problems"].as_array().unwrap().len(), 0);
    // Nothing dropped the second time: no event.
    let before = h.fake.events.lock().unwrap().len();
    h.ctx.set_connection(conn);
    assert!(
        h.fake.events.lock().unwrap()[before..]
            .iter()
            .all(|e| e.kind != EventKind::Check)
    );
}

#[tokio::test]
async fn clone_refuses_a_bad_repository_a_path_outside_home_and_a_folder_with_files() {
    use iii_cloud::project::clone_under;
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("workspaces/taken")).unwrap();
    std::fs::write(home.path().join("workspaces/taken/a"), "x").unwrap();
    let req = |repository: &str, path: &str| CloneRequest {
        repository: repository.into(),
        path: path.into(),
        cloud_project_id: None,
    };
    for (repository, path) in [
        ("acme", "~/workspaces/x"),
        ("acme/x y", "~/workspaces/x"),
        ("acme/x", "/x"),
        ("acme/x", "~/../x"),
        ("acme/x", "~/nowhere/x"),
        ("acme/x", "~/workspaces/.."),
    ] {
        let err = clone_under(home.path(), req(repository, path))
            .await
            .unwrap_err();
        assert_eq!(err.code, "INVALID_REQUEST", "{repository} {path}");
    }
    // git refuses a folder with files before it reaches GitHub.
    let err = clone_under(home.path(), req("acme/x", "~/workspaces/taken/"))
        .await
        .unwrap_err();
    assert_eq!(err.code, "CLONE_FAILED");
    assert!(
        err.message.starts_with("There is already a folder at "),
        "{}",
        err.message
    );
}
