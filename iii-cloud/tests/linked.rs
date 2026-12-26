//! `iii-cloud::project::status` with real git repositories and a mock iii cloud: which projects a
//! folder belongs to, how its work compares with what is live, and that it only reads.

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_cloud::cloud::{FunctionsAt, Req};
use iii_cloud::ctx::Ctx;
use iii_cloud::linked::status;
use iii_cloud::types::*;
use iii_sdk::{Error, RegisterFunction};
use serde_json::{Value, json};
use support::real_engine::RealEngine;
use support::repo::{Repo, git, lock_mark, out_of_date, repo};
use support::{Fake, Harness, harness};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACME: &str = "11111111-1111-4111-8111-111111111111";
const SHOP: &str = "a0000000-0000-4000-8000-000000000001";
const BLOG: &str = "a0000000-0000-4000-8000-000000000002";
const ELSE: &str = "a0000000-0000-4000-8000-000000000003";
const BY_CI: &str = "a0000000-0000-4000-8000-000000000004";

fn deployment(n: u32, sha: Option<&str>, status: &str) -> Value {
    json!({
        "id": format!("d{n}"), "number": n, "status": status, "current": status == "ready",
        "commit": sha.map(|sha| json!({"sha": sha, "branch": "main", "message": "m"})),
        "stages": [{"name": "validation", "status": "succeeded"}, {"name": "build", "status": "in_progress"}],
        "error": if status == "failed" { json!({"stage": "release", "code": "RELEASE_FAILED"}) } else { Value::Null },
        "finished_at": "2026-12-22T10:00:00Z",
    })
}

fn environment(id: &str, production: bool, branch: Option<&str>, current: Value) -> Value {
    json!({
        "id": id, "name": id, "production": production, "branch": branch, "status": "active",
        "url": format!("https://{id}.example"), "current": current, "latest": null,
        "health": {"status": "healthy", "checked_at": "2026-12-22T10:00:00Z", "crashlooping": []},
        "needs": [],
    })
}

fn project(id: &str, name: &str, repository: Option<&str>, environments: Vec<Value>) -> Value {
    json!({
        "id": id, "name": name, "endpoint_slug": name.to_lowercase(), "environments": environments,
        "repository": repository.map(|r| json!({"id": 1, "full_name": r, "default_branch": "main"})),
    })
}

/// An iii cloud with one team and this board.
async fn cloud(projects: Vec<Value>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id": "u1", "teams": [{"id": ACME, "name": "Acme", "slug": "acme", "role": "owner"}]}),
        ))
        .mount(&server)
        .await;
    board(&server, projects).await;
    server
}

async fn board(server: &MockServer, projects: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{ACME}/projects/summary")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "projects": projects })))
        .mount(server)
        .await;
}

fn team(id: &str, name: &str, role: &str) -> TeamRole {
    TeamRole {
        id: id.into(),
        name: name.into(),
        slug: name.to_lowercase(),
        role: role.into(),
    }
}

/// The worker, signed in as a person.
fn signed_in(server: &MockServer) -> Harness {
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_test"),
    );
    h.ctx.store.update(|s| {
        s.connection = Some(Connection {
            status: ConnStatus::Connected,
            method: Some(Method::Browser),
            user: Some(User {
                id: "u1".into(),
                name: Some("Ada".into()),
                email: "ada@example.test".into(),
            }),
            teams: vec![team(ACME, "Acme", "owner")],
            ..Connection::signed_out(&server.uri())
        });
    });
    *h.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::Browser,
        token: "iiia_test".into(),
    });
    h
}

async fn ask(ctx: &Arc<Ctx>, folders: &[&Path], chosen: &[&str]) -> ProjectStatus {
    status(
        ctx,
        ProjectStatusRequest {
            folders: folders
                .iter()
                .map(|f| f.to_string_lossy().into_owned())
                .collect(),
            chosen: chosen.iter().map(|c| c.to_string()).collect(),
            removed: vec![],
        },
    )
    .await
    .unwrap()
}

fn ids(folder: &FolderStatus) -> Vec<(&str, LinkedHow)> {
    folder
        .projects
        .iter()
        .map(|p| (p.id.as_str(), p.how))
        .collect()
}

fn head(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

fn commit(dir: &Path, file: &str, message: &str) -> String {
    std::fs::write(dir.join(file), message).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", message]);
    head(dir)
}

fn used(ctx: &Ctx, folder: &Path, project: &str) {
    ctx.store.update(|s| {
        s.recent_projects.push(RecentProject {
            path: folder.to_string_lossy().into_owned(),
            repository: "ada/hello-iii".into(),
            cloud_project_id: project.into(),
            cloud_project_name: "x".into(),
            team_id: Some(ACME.into()),
            team_name: None,
            environment_id: None,
            environment_name: None,
            mode: WorkspaceMode::Checkout,
            used_at: "2026-12-22T10:00:00Z".into(),
            missing: false,
        });
    });
}

/// A `gh` that answers what pull request brought a commit, and counts how often it is asked.
fn gh(h: &Harness, script: &str) -> PathBuf {
    let asked = h.dir.path().join("gh.asked");
    std::fs::write(
        h.dir.path().join("gh"),
        format!("#!/bin/sh\necho \"$@\" >> {}\n{script}\n", asked.display()),
    )
    .unwrap();
    asked
}

/// iii cloud says `down` of what it has not looked at yet, as of before it went live (D-205).
#[tokio::test]
async fn an_environment_is_down_only_once_iii_cloud_looked_at_what_is_live() {
    let at = |checked: &str| {
        let mut env = environment("e1", true, Some("main"), deployment(2, None, "ready"));
        env["health"] = json!({"status": "down", "checked_at": checked, "crashlooping": []});
        env
    };
    let (new, down) = (at("2026-12-22T09:58:00.5Z"), at("2026-12-22T10:00:09Z"));
    let server = cloud(vec![
        project(SHOP, "Shop", None, vec![new]),
        project(BLOG, "Blog", None, vec![down]),
    ])
    .await;
    let h = signed_in(&server);
    let folder = tempfile::tempdir().unwrap();
    let got = ask(&h.ctx, &[folder.path()], &[SHOP, BLOG]).await;
    let health = |at: usize| {
        got.folders[0].projects[at].environments[0]
            .health
            .as_deref()
    };
    assert_eq!((health(0), health(1)), (None, Some("down")));
}

fn two_on_one_repository(sha: &str) -> Vec<Value> {
    let live = |n| deployment(n, Some(sha), "ready");
    vec![
        project(
            SHOP,
            "Shop",
            Some("Ada/Hello-iii"),
            vec![environment("shop-prod", true, Some("main"), live(41))],
        ),
        project(
            BLOG,
            "Blog",
            Some("ada/hello-iii"),
            vec![environment("blog-prod", true, Some("main"), live(7))],
        ),
        project(ELSE, "Else", Some("ada/else"), vec![]),
        project(BY_CI, "Byci", None, vec![]),
    ]
}

#[tokio::test]
async fn every_project_of_the_repository_is_linked_and_the_work_is_compared_with_what_is_live() {
    let Repo {
        checkout,
        root: _root,
        ..
    } = &repo();
    let served = head(checkout);
    let server = cloud(two_on_one_repository(&served)).await;
    let h = signed_in(&server);
    commit(checkout, "a", "One");
    let pushed = commit(checkout, "b", "Two");
    git(checkout, &["push", "origin", "main"]);
    let tip = commit(checkout, "c", "Three");
    std::fs::write(checkout.join("d"), "not in a commit").unwrap();

    let asked_at = chrono::Utc::now().timestamp_millis();
    let got = ask(&h.ctx, &[checkout], &[]).await;
    assert_eq!(got.account, AccountState::Connected);
    assert!(got.read_at.is_some());
    assert_eq!(got.iii_version.as_deref(), Some("0.27.0"));
    let folder = &got.folders[0];
    let counted = folder.checkout.as_ref().unwrap().counted_at;
    assert!(counted.is_some_and(|at| at >= asked_at), "{counted:?}");
    assert_eq!(
        ids(folder),
        [(SHOP, LinkedHow::Repository), (BLOG, LinkedHow::Repository)]
    );
    assert_eq!(folder.why, None);
    assert_eq!(folder.repository.as_deref(), Some("ada/hello-iii"));
    assert_eq!(
        folder.checkout,
        Some(CheckoutBrief {
            branch: Some("main".into()),
            head: tip.clone(),
            changed: 1,
            unpushed: 1,
            counted_at: counted,
        })
    );
    let (shop, env) = (&folder.projects[0], &folder.projects[0].environments[0]);
    assert_eq!(
        (
            shop.team_id.as_str(),
            shop.team_slug.as_str(),
            shop.slug.as_str()
        ),
        (ACME, "acme", "shop")
    );
    assert_eq!(env.health.as_deref(), Some("healthy"));
    let not_live = env.not_live.as_ref().unwrap();
    assert_eq!((not_live.count, not_live.on_github), (3, 2));
    assert_eq!(not_live.served, served);
    let subjects: Vec<&str> = not_live
        .commits
        .iter()
        .map(|c| c.message.as_str())
        .collect();
    assert_eq!(subjects, ["Three", "Two", "One"]);
    let live = env.current.as_ref().unwrap();
    assert_eq!((live.number, live.sha.as_deref()), (41, Some(&*served)));
    assert!(!live.rollback);
    assert_eq!(live.commits.len(), 1);
    // What was made here, newest first. The clone's own first commit arrived: it is not in it.
    let made: Vec<&str> = folder.commits.iter().map(|c| c.sha.as_str()).collect();
    assert_eq!(made.len(), 3, "{made:?}");
    assert!(made.contains(&&*tip) && made.contains(&&*pushed) && !made.contains(&&*served));

    // Once the last one is live there is nothing left, and what is on its way is told.
    server.reset().await;
    let mut shop = environment(
        "shop-prod",
        true,
        Some("main"),
        deployment(43, Some(&tip), "ready"),
    );
    shop["current"]["rollback_of"] = json!("d41");
    shop["latest"] = deployment(44, Some(&tip), "failed");
    shop["needs"] = json!([{"kind": "deployment_failed", "count": 1}]);
    let server = cloud(vec![project(
        SHOP,
        "Shop",
        Some("ada/hello-iii"),
        vec![shop],
    )])
    .await;
    let h = signed_in(&server);
    let got = ask(&h.ctx, &[checkout], &[]).await;
    let env = &got.folders[0].projects[0].environments[0];
    assert_eq!(env.not_live.as_ref().unwrap().count, 0);
    assert!(env.current.as_ref().unwrap().rollback);
    let latest = env.latest.as_ref().unwrap();
    assert_eq!(
        (latest.number, &*latest.status, latest.stage.as_deref()),
        (44, "failed", Some("release"))
    );
    assert_eq!(env.needs[0].kind, "deployment_failed");
}

#[tokio::test]
async fn what_the_person_chose_comes_first_and_then_what_they_used_here() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    used(&h.ctx, &r.checkout, BLOG);
    // A project that is gone, and one of a team the person is not in: neither is told.
    used(&h.ctx, &r.checkout, "gone");
    let got = ask(&h.ctx, &[&r.checkout], &[ELSE, BY_CI, "someone-elses"]).await;
    assert_eq!(
        ids(&got.folders[0]),
        [
            (ELSE, LinkedHow::Chosen),
            (BY_CI, LinkedHow::Chosen),
            (BLOG, LinkedHow::Used),
            (SHOP, LinkedHow::Repository),
        ]
    );
}

#[tokio::test]
async fn a_folder_inside_a_repository_has_the_projects_whose_manifest_is_there() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    for (project, manifest) in [
        (SHOP, "apps/shop/worker-compose.yaml"),
        (BLOG, "apps/blog/worker-compose.yaml"),
    ] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/api/v1/teams/{ACME}/projects/{project}/environments"
            )))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"environments": [{
                    "id": "e", "name": "production", "production": true, "branch": "main",
                    "manifest": manifest, "url": null, "status": "active",
                }]})),
            )
            .mount(&server)
            .await;
    }
    for dir in ["apps/shop/src", "apps/blog", "docs"] {
        std::fs::create_dir_all(r.checkout.join(dir)).unwrap();
    }
    let h = signed_in(&server);
    let at = |dir: &str| r.checkout.join(dir);
    let (inside, below, above, none) =
        (at("apps/shop"), at("apps/shop/src"), at("apps"), at("docs"));
    let got = ask(&h.ctx, &[&inside, &below, &above, &none, &r.checkout], &[]).await;
    let of = |i: usize| -> Vec<&str> { ids(&got.folders[i]).iter().map(|(id, _)| *id).collect() };
    assert_eq!(of(0), [SHOP], "the manifest is in the folder");
    assert_eq!(of(1), [SHOP], "the manifest is above the folder");
    assert_eq!(of(2), [SHOP, BLOG], "both are below");
    assert_eq!(of(3), [SHOP, BLOG], "none is near: all of them");
    assert_eq!(of(4), [SHOP, BLOG], "the top has all of them");
    assert!(got.folders.iter().all(|f| f.root == got.folders[0].root));
}

#[tokio::test]
async fn a_folder_without_a_project_says_why() {
    let r = repo();
    let server = cloud(vec![project(ELSE, "Else", Some("ada/else"), vec![])]).await;
    let h = signed_in(&server);
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let (plain, empty, elsewhere, fork) = (at("plain"), at("empty"), at("elsewhere"), at("fork"));
    git(&empty, &["init", "-b", "main"]);
    git(
        &empty,
        &["remote", "add", "origin", "https://github.com/ada/else.git"],
    );
    for (path, origin) in [
        (&elsewhere, "https://gitlab.com/ada/else.git"),
        (&fork, "git@github.com:bob/else.git"),
    ] {
        git(path, &["init", "-b", "main"]);
        git(path, &["remote", "add", "origin", origin]);
        commit(path, "a", "One");
    }
    let missing = dir.path().join("missing");
    let folders = [&missing, &plain, &empty, &elsewhere, &fork, &r.checkout].map(PathBuf::as_path);
    let got = ask(&h.ctx, &folders, &[]).await;
    let why: Vec<Option<NoProject>> = got.folders.iter().map(|f| f.why).collect();
    use NoProject::*;
    assert_eq!(
        why,
        [
            Some(NoFolder),
            Some(NoGit),
            Some(NoCommits),
            Some(NoGithub),
            Some(NotInIiiCloud),
            Some(NotInIiiCloud)
        ]
    );
    assert!(got.folders.iter().all(|f| f.projects.is_empty()));
    // The person's choice holds where nothing else says a project.
    let got = ask(&h.ctx, &folders, &[ELSE]).await;
    for folder in &got.folders {
        assert_eq!(
            ids(folder),
            [(ELSE, LinkedHow::Chosen)],
            "{}",
            folder.folder
        );
        assert_eq!(folder.why, None, "{}", folder.folder);
    }
}

#[tokio::test]
async fn code_a_ci_sent_is_compared_only_when_its_commit_is_in_the_folder() {
    let r = repo();
    let sha = head(&r.checkout);
    let env =
        |id: &str, sha: Option<&str>| environment(id, true, None, deployment(3, sha, "ready"));
    let server = cloud(vec![project(
        BY_CI,
        "Byci",
        None,
        vec![
            env("known", Some(&sha)),
            env("unknown", Some(&"f".repeat(40))),
            env("unsaid", None),
        ],
    )])
    .await;
    let h = signed_in(&server);
    commit(&r.checkout, "a", "One");
    let asked = gh(&h, "exit 1");
    let got = ask(&h.ctx, &[&r.checkout], &[BY_CI]).await;
    let envs = &got.folders[0].projects[0].environments;
    let known = envs[0].not_live.as_ref().unwrap();
    assert_eq!((known.count, known.on_github), (1, 0));
    assert_eq!(envs[1].not_live, None);
    assert_eq!(envs[2].not_live, None);
    assert_eq!(envs[2].current.as_ref().unwrap().sha, None);
    assert!(
        !asked.exists(),
        "GitHub is not asked about a project without a repository"
    );
}

#[tokio::test]
async fn only_production_and_the_environment_of_the_branch_are_compared() {
    let r = repo();
    let sha = head(&r.checkout);
    let live = || deployment(1, Some(&sha), "ready");
    let server = cloud(vec![project(
        SHOP,
        "Shop",
        Some("ada/hello-iii"),
        vec![
            environment("prod", true, Some("main"), live()),
            environment("mine", false, Some("feature/x"), live()),
            environment("other", false, Some("staging"), live()),
            environment("empty", false, Some("feature/x"), Value::Null),
        ],
    )])
    .await;
    let h = signed_in(&server);
    git(&r.checkout, &["switch", "-c", "feature/x"]);
    commit(&r.checkout, "a", "One");
    let counts = async || {
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        let all = got.folders[0].projects[0].environments.iter();
        all.map(|e| e.not_live.as_ref().map(|n| n.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(counts().await, [Some(1), Some(1), None, None]);

    // One that this folder deployed to is told of what stayed behind too; not what another folder did.
    for (from, expected) in [
        ("/elsewhere", None),
        (r.checkout.to_str().unwrap(), Some(1)),
    ] {
        h.ctx.store.update(|s| {
            let origin = DeployOrigin {
                cloud_project_id: Some(SHOP.into()),
                environment_name: "other".into(),
                path: from.into(),
                ..Default::default()
            };
            s.worker_deploys = vec!["made-here".into()];
            s.deploy_origins.insert("made-here".into(), origin);
        });
        assert_eq!(counts().await, [Some(1), Some(1), expected, None]);
    }
}

/// The commit that is live was made elsewhere: it is fetched. A squash is asked of GitHub once.
#[tokio::test]
async fn a_squash_made_by_github_is_told_with_the_head_of_its_pull_request() {
    let r = repo();
    let mine = commit(&r.checkout, "a", "One");
    let seed = r.root.path().join("seed");
    let squash = commit(&seed, "a", "One (#42)");
    git(&seed, &["tag", "v1"]);
    git(&seed, &["push", r.origin.to_str().unwrap(), "main", "v1"]);
    let refs = git(&r.checkout, &["show-ref"]);
    let server = cloud(vec![project(
        SHOP,
        "Shop",
        Some("ada/hello-iii"),
        vec![environment(
            "prod",
            true,
            Some("main"),
            deployment(5, Some(&squash), "ready"),
        )],
    )])
    .await;
    let h = signed_in(&server);
    let asked = gh(
        &h,
        &format!(
            "echo '[{{\"merge_commit_sha\":\"other\",\"head\":{{\"sha\":\"no\"}}}},{{\"merge_commit_sha\":\"{squash}\",\"head\":{{\"sha\":\"{mine}\"}}}}]'"
        ),
    );
    for _ in 0..2 {
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        let env = &got.folders[0].projects[0].environments[0];
        let live = env.current.as_ref().unwrap();
        assert_eq!(live.pull_head.as_deref(), Some(&*mine));
        assert_eq!(live.commits[0].message, "One (#42)");
        // The commit that was squashed is live, though the folder is still in its branch.
        assert_eq!(env.not_live.as_ref().unwrap().count, 0);
        let made = live.made.as_ref().unwrap();
        assert_eq!((&made.live, made.not_live.len()), (&vec![mine.clone()], 0));
        h.ctx.linked.forget();
    }
    let asked = std::fs::read_to_string(asked).unwrap();
    assert_eq!(
        asked.trim(),
        format!("api repos/ada/hello-iii/commits/{squash}/pulls")
    );
    // The fetch brought the commit and nothing that a `git pull` of the person reads.
    assert!(!r.checkout.join(".git/FETCH_HEAD").exists());
    assert_eq!(git(&r.checkout, &["show-ref"]), refs);

    // What came after the pull request is not live, in the folder or in the worktree of an agent;
    // one that was amended says nothing.
    let after = commit(&r.checkout, "b", "Two");
    let tree = r.root.path().join("agent");
    git(
        &r.checkout,
        &[
            "worktree",
            "add",
            "-b",
            "agent",
            tree.to_str().unwrap(),
            &mine,
        ],
    );
    let amended = commit(&tree, "c", "Draft");
    git(&tree, &["commit", "--amend", "-m", "Three"]);
    let theirs = head(&tree);
    h.ctx.linked.forget();
    let got = ask(&h.ctx, &[&r.checkout], &[]).await;
    let env = &got.folders[0].projects[0].environments[0];
    let behind = env.not_live.as_ref().unwrap();
    assert_eq!((behind.count, behind.commits.len()), (1, 1));
    assert_eq!((&behind.commits[0].sha, &behind.served), (&after, &squash));
    assert!(got.folders[0].commits.iter().any(|c| c.sha == amended));
    let made = env.current.as_ref().unwrap().made.clone().unwrap();
    let mut not_live = made.not_live;
    not_live.sort();
    let mut expected = vec![after, theirs];
    expected.sort();
    assert_eq!((made.live, not_live), (vec![mine], expected));
}

/// What the folder is told that deployment `number` of `sha` put live, when iii cloud answers `listed` of the others.
async fn brought(r: &Repo, number: u32, sha: &str, listed: Value) -> Option<Vec<String>> {
    let env = environment(
        "prod",
        true,
        Some("main"),
        deployment(number, Some(sha), "ready"),
    );
    let server = cloud(vec![project(
        SHOP,
        "Shop",
        Some("ada/hello-iii"),
        vec![env],
    )])
    .await;
    let route = format!("/api/v1/teams/{ACME}/environments/prod/deployments");
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_json(listed))
        .expect(0..=1)
        .mount(&server)
        .await;
    let h = signed_in(&server);
    gh(&h, "echo '[]'");
    let mut told = vec![];
    // The answer of a deployment stays: iii cloud is asked once.
    for _ in 0..2 {
        h.ctx.linked.forget();
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        let env = got.folders[0].projects[0].environments[0].clone();
        let all = env.current.unwrap().brought;
        told.push(all.map(|all| all.into_iter().map(|c| c.message).collect::<Vec<_>>()));
    }
    assert_eq!(told[0], told[1]);
    told.pop().unwrap()
}

/// D-320: "what went live with the last deployment?" was answered with the last ten commits that it runs: what was live
/// for days, and what that deployment had just taken out.
#[tokio::test]
async fn a_deployment_says_what_it_put_live_and_nothing_that_was_there() {
    let r = repo();
    let dir = &r.checkout;
    let list = |all: &[(u32, &str, &str)]| {
        let one = |(n, sha, status): &(u32, &str, &str)| deployment(*n, Some(sha), status);
        json!({ "deployments": all.iter().map(one).collect::<Vec<_>>(), "next_cursor": null })
    };
    let some = |all: &[&str]| Some(all.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>());
    let first = head(dir);
    commit(dir, "cart", "Add the cart");
    let gifts = commit(dir, "gifts", "Add gifts");
    git(dir, &["rm", "-q", "gifts"]);
    git(dir, &["commit", "-m", "Remove gifts"]);
    let without = head(dir);

    // One by one. A deployment that never served is not what was live before.
    let all = [
        (9, &*without, "ready"),
        (8, &*without, "failed"),
        (7, &*gifts, "ready"),
        (6, &*first, "ready"),
    ];
    assert_eq!(
        brought(&r, 9, &without, list(&all)).await,
        some(&["Remove gifts"])
    );
    assert_eq!(
        brought(&r, 7, &gifts, list(&all)).await,
        some(&["Add gifts", "Add the cart"]),
        "not what came after it"
    );
    // Together: what took the other out comes first.
    let all = [(9, &*without, "ready"), (6, &*first, "ready")];
    let three = ["Remove gifts", "Add gifts", "Add the cart"];
    assert_eq!(brought(&r, 9, &without, list(&all)).await, some(&three));
    // The first of all put everything there; an earlier one put back, nothing.
    let all = [(1, &*gifts, "ready")];
    let whole = ["Add gifts", "Add the cart", "first"];
    assert_eq!(brought(&r, 1, &gifts, list(&all)).await, some(&whole));
    let all = [(10, &*gifts, "ready"), (9, &*without, "ready")];
    assert_eq!(brought(&r, 10, &gifts, list(&all)).await, some(&[]));

    // What can't be proved is not known.
    let mut more = list(&[(9, &without, "ready")]);
    more["next_cursor"] = json!("older");
    let mut by_ci = list(&[(9, &without, "ready"), (8, &gifts, "ready")]);
    by_ci["deployments"][1]["commit"] = Value::Null;
    let elsewhere = list(&[(9, &without, "ready"), (8, &"e".repeat(40), "ready")]);
    for listed in [more, by_ci, elsewhere, json!({})] {
        assert_eq!(
            brought(&r, 9, &without, listed.clone()).await,
            None,
            "{listed}"
        );
    }
}

/// D-320, with pull requests: a merge says the commits it brought and not itself; a squash is one commit, and the ones it
/// was made of are not news when the branch that has them is merged later.
#[tokio::test]
async fn what_a_pull_request_put_live_is_said_once_merged_or_squashed() {
    let r = repo();
    let dir = &r.checkout;
    let of = |before: &str, live: &str| json!({ "deployments": [deployment(5, Some(live), "ready"), deployment(4, Some(before), "ready")] });
    let some = |all: &[&str]| Some(all.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>());
    let first = head(dir);
    git(dir, &["checkout", "-q", "-b", "work"]);
    commit(dir, "price", "Say the price");
    commit(dir, "price", "Say the price better");
    let begun = head(dir);

    git(dir, &["checkout", "-q", "main"]);
    git(
        dir,
        &[
            "merge",
            "--no-ff",
            "-m",
            "Merge pull request #2 from ada/work",
            "work",
        ],
    );
    let merged = head(dir);
    let two = ["Say the price better", "Say the price"];
    assert_eq!(
        brought(&r, 5, &merged, of(&first, &merged)).await,
        some(&two)
    );

    git(dir, &["reset", "-q", "--hard", &first]);
    git(dir, &["merge", "--squash", "work"]);
    git(dir, &["commit", "-m", "Say the price (#2)"]);
    let squashed = head(dir);
    let one = ["Say the price (#2)"];
    assert_eq!(
        brought(&r, 5, &squashed, of(&first, &squashed)).await,
        some(&one)
    );

    // The branch goes on: one that stays, and one that is there and is taken out.
    git(dir, &["checkout", "-q", "work"]);
    commit(dir, "hours", "Say the hours");
    commit(dir, "gifts", "Add gifts");
    git(dir, &["rm", "-q", "gifts"]);
    git(dir, &["commit", "-m", "Remove gifts"]);
    git(dir, &["checkout", "-q", "main"]);
    git(
        dir,
        &[
            "merge",
            "--no-ff",
            "-m",
            "Merge pull request #3 from ada/work",
            "work",
        ],
    );
    let again = head(dir);
    let three = ["Remove gifts", "Add gifts", "Say the hours"];
    assert_eq!(
        brought(&r, 5, &again, of(&squashed, &again)).await,
        some(&three)
    );

    // Nothing is left of what this one brought: it is said all the same, for it is no proof that it was live.
    git(dir, &["checkout", "-q", "-b", "gone", &begun]);
    commit(dir, "gifts", "Try gifts");
    git(dir, &["rm", "-q", "gifts"]);
    git(dir, &["commit", "-m", "No gifts"]);
    git(dir, &["checkout", "-q", "main"]);
    git(
        dir,
        &[
            "merge",
            "--no-ff",
            "-m",
            "Merge pull request #4 from ada/gone",
            "gone",
        ],
    );
    let nothing = head(dir);
    let two = ["No gifts", "Try gifts"];
    assert_eq!(
        brought(&r, 5, &nothing, of(&again, &nothing)).await,
        some(&two)
    );
}

/// D-237: the person's commits went live as one of GitHub's, and another deployment came after it. They are not news.
#[tokio::test]
async fn commits_that_went_live_before_the_last_squash_are_not_counted() {
    let r = repo();
    for text in ["one day", "two days"] {
        commit(&r.checkout, "lead", text);
    }
    let seed = r.root.path().join("seed");
    commit(&seed, "lead", "two days");
    let live = commit(&seed, "other", "Somebody else's (#43)");
    git(&seed, &["push", r.origin.to_str().unwrap(), "main"]);
    let current = deployment(6, Some(&live), "ready");
    let env = environment("prod", true, Some("main"), current);
    let shop = project(SHOP, "Shop", Some("ada/hello-iii"), vec![env]);
    // Dropped, it would go to another test, which answers for it.
    let server = cloud(vec![shop]).await;
    let h = signed_in(&server);
    gh(&h, "echo '[]'");
    let not_live = async || {
        h.ctx.linked.forget();
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        let env = &got.folders[0].projects[0].environments[0];
        let told = env.not_live.clone().unwrap();
        let names = told.commits.into_iter().map(|c| c.message);
        (told.count, names.collect::<Vec<_>>())
    };
    assert_eq!(not_live().await, (0, vec![]));
    commit(&r.checkout, "zones", "Zones");
    assert_eq!(not_live().await, (1, vec!["Zones".to_owned()]));
}

/// D-272: a squash took the person's commit to `main`, and the deployment of it failed: it is not live, and it is on
/// GitHub, as another commit. One that came after it is only here.
#[tokio::test]
async fn a_commit_that_a_squash_took_to_github_is_there() {
    let r = repo();
    let live = head(&r.checkout);
    commit(&r.checkout, "warranty", "Write the warranty");
    let seed = r.root.path().join("seed");
    commit(&seed, "warranty", "Write the warranty");
    git(
        &seed,
        &["commit", "--amend", "-m", "Write the warranty (#3)"],
    );
    git(&seed, &["push", r.origin.to_str().unwrap(), "main"]);
    git(&r.checkout, &["fetch", "origin"]);
    let env = environment(
        "prod",
        true,
        Some("main"),
        deployment(6, Some(&live), "ready"),
    );
    let shop = project(SHOP, "Shop", Some("ada/hello-iii"), vec![env]);
    let server = cloud(vec![shop]).await;
    let h = signed_in(&server);
    gh(&h, "echo '[]'");
    let not_live = async || {
        h.ctx.linked.forget();
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        let env = &got.folders[0].projects[0].environments[0];
        let told = env.not_live.clone().unwrap();
        (told.count, told.on_github)
    };
    assert_eq!(
        not_live().await,
        (1, 1),
        "nothing to take to GitHub is left"
    );
    commit(&r.checkout, "exchange", "Explain the exchange");
    assert_eq!(not_live().await, (2, 1));
}

/// D-258: whoever reads the count for the person has the names, with no secret in them.
#[tokio::test]
async fn the_commits_that_are_not_live_are_named_with_no_secret() {
    let r = repo();
    let served = head(&r.checkout);
    let server = cloud(two_on_one_repository(&served)).await;
    let h = signed_in(&server);
    std::fs::write(r.checkout.join(".env"), "TOKEN=hunter2-and-more\n").unwrap();
    commit(&r.checkout, "a", "Take hunter2-and-more out");
    let got = ask(&h.ctx, &[&r.checkout], &[]).await;
    let projects = &got.folders[0].projects;
    assert_eq!(projects.len(), 2);
    for project in projects {
        let away = project.environments[0].not_live.as_ref().unwrap();
        assert_eq!((away.count, away.on_github), (1, 0));
        let name = &away.commits[0].message;
        assert!(
            name.starts_with("Take") && !name.contains("hunter2"),
            "{name}"
        );
    }
    // What is live is said to others too.
    let live = commit(&r.checkout, "b", "Put hunter2-and-more back");
    let listed = json!({ "deployments": [deployment(4, Some(&served), "ready")] });
    let all = brought(&r, 5, &live, listed).await.unwrap();
    assert_eq!(all.len(), 2);
    for name in all {
        assert!(!name.contains("hunter2"), "{name}");
    }
}

/// The page's selection, its candidate and its recent projects, byte by byte; and no event.
#[tokio::test]
async fn it_only_reads() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    used(&h.ctx, &r.checkout, BLOG);
    // The first folder of a project says once that this machine has some (`State::has_projects`).
    ask(&h.ctx, &[&r.checkout], &[]).await;
    let file = h.dir.path().join("data/state.json");
    let (before, events) = (
        std::fs::read(&file).unwrap(),
        h.fake.events.lock().unwrap().len(),
    );
    let tree = git(&r.checkout, &["status", "--porcelain", "--branch"]);
    ask(&h.ctx, &[&r.checkout], &[ELSE]).await;
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(h.fake.events.lock().unwrap().len(), events);
    assert_eq!(
        git(&r.checkout, &["status", "--porcelain", "--branch"]),
        tree
    );
}

/// The folder is read every minute, with the person and the agents at work in it: a lock of ours
/// there would fail their `git commit`.
#[tokio::test]
async fn it_takes_no_lock_of_the_folders_git() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    let (dot_git, file) = (
        r.checkout.join(".git"),
        r.checkout.join("worker-compose.yaml"),
    );
    let mark = || (lock_mark(&dot_git), lock_mark(&dot_git.join("index")));
    out_of_date(&file);
    let before = mark();
    let got = ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(got.folders[0].checkout.as_ref().unwrap().changed, 0);
    assert_eq!(iii_cloud::handoff::compose_files(&r.checkout).len(), 1);
    assert!(mark() == before, "a read of ours wrote in .git");
    // The same reading by git as a person runs it does write: the test would see it.
    git(&r.checkout, &["status", "--porcelain"]);
    assert!(mark() != before);
}

/// With nothing pending the folder is told all the same, with the commit that is live and when it
/// was counted; and each new file counts, but one that git ignores.
#[tokio::test]
async fn a_folder_with_nothing_pending_says_so_and_when() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    let read = async || {
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        let env = &got.folders[0].projects[0].environments[0];
        let not_live = env.not_live.clone().map(|n| (n.served, n.count));
        (got.folders[0].checkout.clone().unwrap(), not_live)
    };
    let (checkout, not_live) = read().await;
    assert_eq!((checkout.changed, checkout.unpushed), (0, 0));
    assert!(checkout.counted_at.is_some());
    assert_eq!(not_live, Some((sha.clone(), 0)));

    std::fs::write(r.checkout.join(".git/info/exclude"), "*.log\n").unwrap();
    std::fs::create_dir_all(r.checkout.join("new/deep")).unwrap();
    for file in ["new/a", "new/deep/b", "new/c.log", "d.log"] {
        std::fs::write(r.checkout.join(file), "x").unwrap();
    }
    assert_eq!(read().await.0.changed, 2);
    // Hidden by the person's own configuration, they are there all the same.
    git(&r.checkout, &["config", "status.showUntrackedFiles", "no"]);
    assert_eq!(read().await.0.changed, 2);

    // A branch that was never sent has its commits only here.
    git(&r.checkout, &["checkout", "-b", "mine"]);
    commit(&r.checkout, "e", "One");
    let (checkout, not_live) = read().await;
    assert_eq!((checkout.changed, checkout.unpushed), (0, 1));
    assert_eq!(not_live, Some((sha, 1)));
}

/// Git says where the folder is and cannot say what is pending: that is not zero.
#[tokio::test]
async fn what_git_does_not_count_is_not_zero() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    std::fs::write(r.checkout.join("d"), "not in a commit").unwrap();
    std::fs::write(r.checkout.join(".git/index"), "not an index").unwrap();
    let got = ask(&h.ctx, &[&r.checkout], &[]).await;
    let checkout = got.folders[0].checkout.clone().unwrap();
    assert_eq!((checkout.head, checkout.counted_at), (sha.clone(), None));
    let said = json!(got.folders[0].checkout);
    assert_eq!(said.get("counted_at"), None, "{said}");
    // The commits are compared all the same, and the folder has its projects.
    let env = &got.folders[0].projects[0].environments[0];
    let not_live = env.not_live.as_ref().unwrap();
    assert_eq!((&not_live.served, not_live.count), (&sha, 0));
}

/// `git status` asks a file watcher that never answers: the folder comes without its count, and
/// the others do not wait for it.
#[tokio::test]
async fn a_folder_that_hangs_does_not_hold_the_others() {
    let (slow, fine) = (repo(), repo());
    let sha = head(&fine.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    let hook = slow.root.path().join("hang");
    std::fs::write(&hook, "#!/bin/sh\nexec sleep 60\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(
        &slow.checkout,
        &["config", "core.fsmonitor", hook.to_str().unwrap()],
    );
    used(&h.ctx, &slow.checkout, BLOG);
    let began = Instant::now();
    let got = ask(&h.ctx, &[&slow.checkout, &fine.checkout], &[]).await;
    assert!(
        began.elapsed() < Duration::from_secs(9),
        "{:?}",
        began.elapsed()
    );
    let counted = |at: usize| got.folders[at].checkout.as_ref().unwrap().counted_at;
    assert_eq!((counted(0), got.folders[0].why), (None, None));
    assert_eq!(
        ids(&got.folders[0]),
        [(BLOG, LinkedHow::Used), (SHOP, LinkedHow::Repository)]
    );
    assert!(counted(1).is_some());
    assert_eq!(got.folders[1].projects.len(), 2);
}

/// A team joined, a role changed or a team left after the sign-in: the page, the choice of a link
/// and who may save production's values go by today's.
#[tokio::test]
async fn the_teams_of_the_account_are_the_ones_it_has_now() {
    const DATA: &str = "22222222-2222-4222-8222-222222222222";
    let r = repo();
    let server = MockServer::start().await;
    let teams = json!([
        {"id": ACME, "name": "Acme", "slug": "acme", "role": "admin"},
        {"id": DATA, "name": "Data", "slug": "data", "role": "owner"},
    ]);
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "u1", "teams": teams})))
        .mount(&server)
        .await;
    board(&server, vec![]).await;
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{DATA}/projects/summary")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "projects": [] })))
        .mount(&server)
        .await;
    let h = signed_in(&server);
    let told = || {
        let events = h.fake.events.lock().unwrap();
        events
            .iter()
            .filter(|e| e.kind == EventKind::Connection)
            .count()
    };
    ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(
        h.ctx.conn().await.teams,
        [team(ACME, "Acme", "admin"), team(DATA, "Data", "owner")]
    );
    assert_eq!(told(), 1, "an open page reads them");
    h.ctx.linked.forget();
    ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(told(), 1, "the same teams are no news");
}

#[tokio::test]
async fn iii_cloud_is_read_once_a_minute_and_again_after_an_event() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    let boards = || async {
        let asked = server.received_requests().await.unwrap();
        asked
            .iter()
            .filter(|r| r.url.path().ends_with("/projects/summary"))
            .count()
    };
    let here = [r.checkout.as_path()];
    let together = tokio::join!(ask(&h.ctx, &here, &[]), ask(&h.ctx, &here, &[]));
    assert_eq!(together.0.read_at, together.1.read_at);
    ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(boards().await, 1);
    h.ctx
        .emit(EventKind::Deploy, "d1", true, "ready".into(), &json!({}));
    ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(boards().await, 2);
    // iii cloud stops answering: what it said stays, with its hour.
    let before = ask(&h.ctx, &[&r.checkout], &[]).await;
    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    h.ctx.linked.forget();
    let after = ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(after.account, AccountState::Unreachable);
    assert_eq!(after.read_at, before.read_at);
    assert_eq!(ids(&after.folders[0]), ids(&before.folders[0]));
}

/// D-203: a deployment that fails in a project the page does not have open is known when it fails, and not at
/// the next minute's read.
#[tokio::test]
async fn what_fails_in_a_linked_project_is_told_as_it_fails() {
    let repo = repo();
    let head = git(&repo.checkout, &["rev-parse", "HEAD"]);
    let place = environment(
        "prod",
        true,
        Some("main"),
        deployment(40, Some(&head), "ready"),
    );
    let server = cloud(vec![project(
        SHOP,
        "Shop",
        Some("ada/hello-iii"),
        vec![place],
    )])
    .await;
    let of = format!("/api/v1/teams/{ACME}/environments/prod");
    let failed = json!({ "type": "deployment", "deployment_id": "d41", "status": "failed" });
    let stream = ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(format!("id: 7\nevent: deployment\ndata: {failed}\n\n"));
    let answers = [
        (format!("{of}/events"), stream),
        (
            format!("{of}/deployments/d41"),
            ResponseTemplate::new(200).set_body_json(deployment(41, Some(&head), "failed")),
        ),
    ];
    for (at, answer) in answers {
        let get = Mock::given(method("GET")).and(path(at));
        get.respond_with(answer).mount(&server).await;
    }
    let h = signed_in(&server);
    assert_eq!(iii_cloud::alerts::watching(&h.ctx).len(), 0);
    ask(&h.ctx, &[&repo.checkout], &[]).await;
    assert_eq!(iii_cloud::alerts::watching(&h.ctx), ["prod"]);
    let told = || {
        let events = h.fake.events.lock().unwrap();
        let mut all = events.iter();
        all.any(|e| {
            e.kind == EventKind::Deploy
                && e.record["number"] == 41
                && e.record["outcome"] == "failed"
        })
    };
    for _ in 0..300 {
        if told() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("nobody was told that #41 failed");
}

/// A project linked to a folder is one of this machine's, though the page was never on it: `status`
/// says it, and selects nothing. One the person unlinked is not, nor one of a team they left.
#[tokio::test]
async fn a_linked_project_is_one_of_this_machine_s() {
    let r = repo();
    let server = cloud(two_on_one_repository(&head(&r.checkout))).await;
    let h = signed_in(&server);
    let here = || async {
        let got = iii_cloud::status::status(&h.ctx, StatusRequest::default()).await;
        let got = got.unwrap();
        assert!(got.project.is_none() && got.recent_projects.is_empty());
        got.linked_projects
    };
    assert_eq!(here().await, []);
    let root = r.checkout.to_string_lossy().into_owned();
    let of = |folder: &str, chosen: &[&str], removed: &[&str]| {
        let owned = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
        status(
            &h.ctx,
            ProjectStatusRequest {
                folders: vec![folder.to_owned()],
                chosen: owned(chosen),
                removed: owned(removed),
            },
        )
    };
    of(&root, &[ELSE], &[BLOG]).await.unwrap();
    let link = |id: &str, name: &str, slug: &str, path: Option<&str>| LinkedHere {
        path: path.map(str::to_owned),
        repository: path.map(|_| "ada/hello-iii".to_owned()),
        cloud_project_id: id.into(),
        cloud_project_name: name.into(),
        cloud_project_slug: slug.into(),
        team_id: ACME.into(),
        team_name: "Acme".into(),
        other_repository: id == ELSE,
    };
    let mut all = vec![
        link(SHOP, "Shop", "shop", Some(&root)),
        link(ELSE, "Else", "else", Some(&root)),
    ];
    all.sort_by(|a, b| a.cloud_project_id.cmp(&b.cloud_project_id));
    assert_eq!(here().await, all);
    // Work of the machine without a folder: the project is known, with no folder to open.
    of(&root, &[], &[BLOG, SHOP]).await.unwrap();
    of("/", &[ELSE], &[]).await.unwrap();
    assert_eq!(here().await, [link(ELSE, "Else", "else", None)]);
    let mut left = h.ctx.store.read(|s| s.connection.clone()).unwrap();
    left.teams.clear();
    h.ctx.set_connection(left);
    assert_eq!(here().await, []);
}

/// "iii cloud didn't answer" is for silence: an answer that is an error, and nobody signed in, are
/// told as what they are, here and to who asks for one project.
#[tokio::test]
async fn an_error_of_iii_cloud_is_not_told_as_silence() {
    let r = repo();
    let server = MockServer::start().await;
    let h = signed_in(&server);
    let find = || async {
        let found = iii_cloud::linked::find(&h.ctx, SHOP).await;
        found.err().expect("no project is read").code
    };
    let page = ResponseTemplate::new(200).set_body_string("<html>");
    for (answer, account, code) in [
        (
            ResponseTemplate::new(503),
            "unreachable",
            "CLOUD_UNREACHABLE",
        ),
        (ResponseTemplate::new(404), "error", "CLOUD_ERROR"),
        (ResponseTemplate::new(422), "error", "CLOUD_ERROR"),
        (page, "error", "CLOUD_ERROR"),
    ] {
        server.reset().await;
        Mock::given(method("GET"))
            .respond_with(answer)
            .mount(&server)
            .await;
        let got = ask(&h.ctx, &[&r.checkout], &[]).await;
        assert_eq!(json!(got.account), account);
        assert_eq!(got.folders[0].why, None, "no reason is made up");
        assert_eq!(find().await, code);
    }
    for (status, method, code) in [
        (
            ConnStatus::Connected,
            Some(Method::ApiKey),
            "NEEDS_BROWSER_SIGN_IN",
        ),
        (ConnStatus::SignedOut, None, "NOT_CONNECTED"),
    ] {
        h.ctx.set_connection(Connection {
            status,
            method,
            ..Connection::signed_out(&server.uri())
        });
        assert_eq!(find().await, code);
    }
}

#[tokio::test]
async fn signed_out_or_with_an_api_key_there_is_no_project_and_no_reason_is_made_up() {
    let r = repo();
    let sha = head(&r.checkout);
    let server = cloud(two_on_one_repository(&sha)).await;
    let h = signed_in(&server);
    ask(&h.ctx, &[&r.checkout], &[]).await;
    for (status, method, account) in [
        (ConnStatus::SignedOut, None, AccountState::SignedOut),
        (
            ConnStatus::Expired,
            Some(Method::Browser),
            AccountState::SignedOut,
        ),
        (
            ConnStatus::Connected,
            Some(Method::ApiKey),
            AccountState::ApiKey,
        ),
    ] {
        h.ctx.set_connection(Connection {
            status,
            method,
            ..Connection::signed_out(&server.uri())
        });
        let got = ask(&h.ctx, &[&r.checkout], &[SHOP]).await;
        assert_eq!((got.account, &got.read_at), (account, &None));
        let folder = &got.folders[0];
        assert_eq!((folder.projects.len(), folder.why), (0, None));
        assert!(folder.checkout.is_some(), "the folder is still read");
    }
}

/// A commit in a linked worktree is made in that worktree's folder.
#[tokio::test]
async fn a_commit_says_the_worktree_it_was_made_in() {
    let r = repo();
    let server = cloud(vec![]).await;
    let h = signed_in(&server);
    let other = r.root.path().join("other");
    git(
        &r.checkout,
        &["worktree", "add", "-b", "x", other.to_str().unwrap()],
    );
    let (here, there) = (commit(&r.checkout, "a", "One"), commit(&other, "b", "Two"));
    let got = ask(&h.ctx, &[&r.checkout, &other], &[]).await;
    let key = |sha: &str, i: usize| {
        let made = &got.folders[i].commits;
        made.iter()
            .find(|c| c.sha == sha)
            .unwrap()
            .folder_key
            .clone()
    };
    assert_ne!(key(&here, 0), key(&there, 0));
    assert_eq!(key(&there, 0), key(&there, 1), "from any worktree of it");
    assert_eq!(got.folders[0].commits.len(), 2);
}

/// Through a real engine (`III_ENGINE_BIN`; skipped when unset): the first read goes over HTTP and the
/// next ones, a minute later, through the functions of iii cloud.
#[tokio::test(flavor = "multi_thread")]
async fn iii_cloud_is_still_read_once_its_functions_answer() {
    let Some(engine) = RealEngine::start().await else {
        return;
    };
    let cloud_side = engine.client("iii-cloud-control-plane").await;
    let function = |id: &'static str, path: &str, fields: &[&str], answer: Result<Value, Value>| {
        let api = json!({ "api": { "method": "GET", "path": format!("/api/v1{path}"), "fields": fields } });
        let said = RegisterFunction::new_async(move |_: Value| {
            let answer = answer.clone();
            async move {
                answer.map_err(|body| Error::Remote {
                    code: "NOT_FOUND".into(),
                    message: "No such project.".into(),
                    stacktrace: Some(json!({ "status": 404, "body": body }).to_string()),
                })
            }
        });
        cloud_side.register_function(id, said.metadata(api));
    };
    let r = repo();
    let projects = two_on_one_repository(&head(&r.checkout));
    let me = json!({ "over": "function", "id": "u1", "teams": [{ "id": ACME, "name": "Acme", "slug": "acme", "role": "owner" }] });
    function("cloud::identity::me", "/me", &[], Ok(me));
    function(
        "cloud::projects::summary",
        "/teams/{team_id}/projects/summary",
        &["team_id", "period"],
        Ok(json!({ "projects": projects })),
    );
    function(
        "cloud::projects::get",
        "/teams/{team_id}/projects/{project_id}",
        &["team_id", "project_id"],
        Err(json!({ "code": "PROJECT_NOT_FOUND", "message": "No such project." })),
    );
    engine.function(&cloud_side, "cloud::projects::get").await;

    let server = cloud(projects.clone()).await;
    let h = signed_in(&server);
    *h.ctx.functions_at.lock().unwrap() = FunctionsAt::Engine(engine.url.clone());
    let first = ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(first.account, AccountState::Connected);
    let mut over = Value::Null;
    for _ in 0..150 {
        over = h.ctx.call(&Req::get("/me")).await.unwrap()["over"].clone();
        if over == "function" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(over, "function");

    // The deployments have no function here: whoever asks for them goes on by HTTP, in its own time.
    let by_http = async || {
        let all = server.received_requests().await.unwrap();
        let boards = all
            .iter()
            .filter(|r| !r.url.path().ends_with("/deployments"));
        boards.count()
    };
    let boards = by_http().await;
    h.ctx.linked.forget();
    let next = ask(&h.ctx, &[&r.checkout], &[]).await;
    assert_eq!(next.account, AccountState::Connected);
    assert_eq!(ids(&next.folders[0]), ids(&first.folders[0]));
    assert_eq!(by_http().await, boards, "the functions answered");
}
