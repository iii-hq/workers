//! Calls that name an environment which isn't in use (worker.md §8): they act there, and what is in
//! use stays as it was.

mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iii_cloud::error::CloudError;
use iii_cloud::secret::provide;
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::repo::{ENV, TEAM, git};
use support::{Fake, Harness, harness};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// The project in use is `support`, on `ENV`. `courier` is another one, of another team.
const OTHER_TEAM: &str = "99999999-9999-4999-8999-999999999999";
const PROD: &str = "33333333-3333-4333-8333-333333333333";
const TEST: &str = "44444444-4444-4444-8444-444444444444";
const COMPOSE: &str = "containers:
  courier:
    worker: path://./courier
    environment:
      STRIPE_KEY: ${STRIPE_KEY}
      CITY: ${CITY:-Natal}
";

#[derive(Default)]
struct Cloud {
    /// What a write answers in place of 200.
    refuses: Option<(u16, Value)>,
    /// Names and values written, in order.
    writes: Vec<(String, String)>,
}

struct Writes(Arc<Mutex<Cloud>>);

impl Respond for Writes {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut cloud = self.0.lock().unwrap();
        if let Some((status, body)) = &cloud.refuses {
            return ResponseTemplate::new(*status).set_body_json(body);
        }
        let name = request.url.path().rsplit('/').next().unwrap().to_string();
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let value = body["value"].as_str().unwrap().to_string();
        cloud.writes.push((name, value));
        ResponseTemplate::new(200).set_body_json(json!({}))
    }
}

struct World {
    h: Harness,
    server: MockServer,
    cloud: Arc<Mutex<Cloud>>,
    /// `courier`'s folder, a repository with its compose file and the person's `.env`.
    folder: PathBuf,
    root: tempfile::TempDir,
}

async fn get(server: &MockServer, route: &str, status: u16, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v1{route}")))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

fn env_route(env: &str) -> String {
    format!("/teams/{OTHER_TEAM}/environments/{env}")
}

fn role(id: &str, name: &str, role: &str) -> TeamRole {
    TeamRole {
        id: id.into(),
        name: name.into(),
        slug: name.to_lowercase(),
        role: role.into(),
    }
}

async fn world() -> World {
    let server = MockServer::start().await;
    let root = tempfile::tempdir().unwrap();
    let support = root.path().join("support");
    let folder = root.path().join("courier");
    for dir in [&support, &folder] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("worker-compose.yaml"), COMPOSE).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
    }
    std::fs::write(folder.join(".env"), "STRIPE_KEY=the-persons-own\n").unwrap();
    let envs = [
        ("production", PROD, true, Value::Null),
        ("test", TEST, false, json!("test")),
    ];
    let rows: Vec<Value> = envs
        .iter()
        .map(|(name, id, production, branch)| {
            json!({"id": id, "project_id": "courier-id", "name": name, "production": production, "branch": branch, "manifest": "worker-compose.yaml", "url": "https://courier.example.app", "status": "ready", "delete_after": null})
        })
        .collect();
    for row in &rows {
        get(
            &server,
            &env_route(row["id"].as_str().unwrap()),
            200,
            row.clone(),
        )
        .await;
    }
    let list = format!("/teams/{OTHER_TEAM}/projects/courier-id/environments");
    get(&server, &list, 200, json!({"environments": rows})).await;
    let cloud = Arc::new(Mutex::new(Cloud::default()));
    Mock::given(method("PUT"))
        .and(path_regex(
            "^/api/v1/teams/[0-9a-f-]+/environments/[0-9a-f-]+/variables/[A-Z_]+$",
        ))
        .respond_with(Writes(cloud.clone()))
        .mount(&server)
        .await;
    let h = harness(
        &server.uri(),
        Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_tok"),
    );
    let mut conn = Connection::signed_out(&server.uri());
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    conn.teams = vec![
        role(TEAM, "Acme", "developer"),
        role(OTHER_TEAM, "Studio", "owner"),
    ];
    h.ctx.set_connection(conn);
    let project: Project = serde_json::from_value(json!({
        "path": support, "repository": "acme/support",
        "checkout": {"branch": "main", "head": "h", "changed_files": [], "ahead": 0},
        "team": {"id": TEAM, "name": "Acme", "slug": "acme"}, "teams": [],
        "cloud_project": {"id": "support-id", "name": "support", "slug": "support"},
        "environment": {"id": ENV, "name": "dev", "production": false, "branch": "main", "manifest": "worker-compose.yaml", "url": null},
        "environments": [{"id": ENV, "name": "dev", "production": false, "branch": "main"}],
        "importable": null, "github_access": true,
        "workspace": {"mode": "checkout", "path": support, "branch": "main"}
    }))
    .unwrap();
    h.ctx.store.update(|s| s.project = Some(project));
    World {
        h,
        server,
        cloud,
        folder,
        root,
    }
}

impl World {
    /// `courier` was used on this machine, for `env`.
    fn used(&self, env: &str, mode: WorkspaceMode) {
        let recent = RecentProject {
            path: self.folder.to_string_lossy().into_owned(),
            repository: "acme/courier".into(),
            cloud_project_id: "courier-id".into(),
            cloud_project_name: "courier".into(),
            team_id: Some(OTHER_TEAM.into()),
            team_name: None,
            environment_id: Some(env.into()),
            environment_name: None,
            mode,
            used_at: "2026-12-23T00:00:00Z".into(),
            missing: false,
        };
        self.h
            .ctx
            .store
            .update(|s| s.recent_projects = vec![recent]);
    }

    async fn give(&self, env: &str, name: &str, value: &str) -> Result<SecretRequest, CloudError> {
        let request = ProvideRequest {
            name: Some(name.into()),
            value: Some(value.into()),
            environment_id: Some(env.into()),
            ..Default::default()
        };
        provide(&self.h.ctx, request).await
    }

    fn writes(&self) -> Vec<(String, String)> {
        self.cloud.lock().unwrap().writes.clone()
    }

    fn refuses(&self, status: u16, code: &str, message: &str) {
        self.cloud.lock().unwrap().refuses =
            Some((status, json!({"code": code, "message": message})));
    }

    fn requests(&self) -> Vec<SecretRequest> {
        self.h.ctx.store.read(|s| s.secrets.clone())
    }

    /// The project in use, whole.
    fn in_use(&self) -> Value {
        let project = self.h.ctx.store.read(|s| s.project.clone());
        serde_json::to_value(project).unwrap()
    }

    async fn asked(&self, part: &str) -> usize {
        let all = self.server.received_requests().await.unwrap();
        all.iter().filter(|r| r.url.path().contains(part)).count()
    }

    /// Everything kept or told: the worker's records and files, and its events.
    fn kept(&self) -> String {
        let mut out = self.h.ctx.store.read(|s| serde_json::to_string(s).unwrap());
        out.push_str(&serde_json::to_string(&*self.h.fake.events.lock().unwrap()).unwrap());
        out.push_str(&format!("{:?}", self.h.fake.pushed.lock().unwrap()));
        let mut folders = vec![
            self.h.dir.path().to_path_buf(),
            self.root.path().to_path_buf(),
        ];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                match entry.path().is_dir() {
                    true => folders.push(entry.path()),
                    false => out.push_str(&String::from_utf8_lossy(
                        &std::fs::read(entry.path()).unwrap(),
                    )),
                }
            }
        }
        out
    }
}

fn read(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".env")).unwrap_or_default()
}

const VALUE: &str = "sk-a-value-nobody-repeats";

// ── A value for an environment that isn't in use ────────────────────────────────────────────────

#[tokio::test]
async fn a_value_goes_to_the_environment_it_names_and_the_one_in_use_stays() {
    let w = world().await;
    let before = w.in_use();
    // The project has no folder here.
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(
        (told.environment_id.as_str(), told.state),
        (PROD, SecretState::Set)
    );
    assert_eq!(serde_json::to_value(&told).unwrap()["local"], "no_folder");
    assert_eq!(
        (told.cloud, told.local_skipped, told.error),
        (Some(CloudOutcome::Set), None, None)
    );
    assert_eq!(w.writes(), [("STRIPE_KEY".to_string(), VALUE.to_string())]);
    let route = format!("/api/v1{}/variables/STRIPE_KEY", env_route(PROD));
    assert_eq!(w.asked(&route).await, 1);
    assert_eq!(w.in_use(), before);
    // Checks of that environment made before it are old, and nobody else's.
    let saved =
        w.h.ctx
            .store
            .read(|s| s.values_saved_at.keys().cloned().collect::<Vec<_>>());
    assert_eq!(saved, [PROD]);
    assert!(!w.kept().contains(VALUE));
    assert!(
        w.h.ctx
            .known_secrets
            .lock()
            .unwrap()
            .contains(&VALUE.to_string())
    );
}

/// Production's key must not take the place of the one the person develops with.
#[tokio::test]
async fn a_folder_that_runs_another_environment_keeps_its_own_values() {
    let w = world().await;
    w.used(TEST, WorkspaceMode::Checkout);
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(
        (told.local, told.local_skipped),
        (Some(LocalOutcome::Skipped), Some(LocalSkip::NoRunHere))
    );
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // Nor when iii cloud refuses it, which is when a run's own copy is written all the same.
    w.refuses(503, "UNAVAILABLE", "no");
    w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    w.cloud.lock().unwrap().refuses = None;
    // The one it does run is written, as when it was in use.
    let told = w.give(TEST, "STRIPE_KEY", "for-the-test").await.unwrap();
    assert_eq!(told.local, Some(LocalOutcome::Set));
    assert_eq!(read(&w.folder), "STRIPE_KEY=for-the-test\n");
}

#[tokio::test]
async fn an_agents_worktree_for_that_environment_gets_the_value() {
    let w = world().await;
    w.used(TEST, WorkspaceMode::Worktree);
    let tree = w.root.path().join("courier-iii-cloud");
    std::fs::create_dir(&tree).unwrap();
    std::fs::write(tree.join("worker-compose.yaml"), COMPOSE).unwrap();
    git(&tree, &["init", "-q", "-b", "iii-cloud/ready-production"]);
    git(&tree, &["commit", "-q", "--allow-empty", "-m", "a"]);
    let handoff = |branch: &str| {
        serde_json::from_value(json!({
            "id": "h1", "marker": "m", "environment_id": PROD, "team_id": OTHER_TEAM, "kind": "ready",
            "check_id": null, "deployment_id": null, "asked_at_ms": 0,
            "agent": {"handoff_id": "h1", "session_id": null, "state": "done", "started_at": "t", "last_activity_at": null, "steps": 0, "current": null, "question": null},
            "workspace_path": tree, "branch": branch,
            "env": {"id": PROD, "name": "production", "production": true, "branch": "main", "manifest": null, "url": null}
        }))
        .unwrap()
    };
    w.h.ctx
        .store
        .update(|s| s.handoffs = vec![handoff("iii-cloud/ready-production")]);
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.local, Some(LocalOutcome::Set));
    assert_eq!(read(&tree), format!("STRIPE_KEY={VALUE}\n"));
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // The worktree is on another branch by now: it is not that environment's.
    w.h.ctx
        .store
        .update(|s| s.handoffs = vec![handoff("iii-cloud/ready-other")]);
    let told = w.give(PROD, "STRIPE_KEY", "another").await.unwrap();
    assert_eq!(told.local_skipped, Some(LocalSkip::NoRunHere));
    assert_eq!(read(&tree), format!("STRIPE_KEY={VALUE}\n"));
}

#[tokio::test]
async fn an_environment_of_a_team_the_person_left_takes_nothing() {
    let w = world().await;
    // This machine still remembers it, and its team.
    w.used(PROD, WorkspaceMode::Checkout);
    w.server.reset().await;
    for (status, body) in [
        (403, json!({"code": "FORBIDDEN", "message": "no"})),
        (404, json!({"code": "NOT_FOUND", "message": "no"})),
        (
            200,
            json!({"id": PROD, "project_id": "courier-id", "name": "production", "production": true, "branch": "main", "delete_after": "2026-12-30T00:00:00Z"}),
        ),
    ] {
        w.server.reset().await;
        get(&w.server, &env_route(PROD), status, body).await;
        let e = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("NO_ENVIRONMENT", "None of your teams has that environment.")
        );
    }
    assert_eq!(w.asked("/variables").await, 0);
    assert_eq!(w.requests(), []);
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
}

#[tokio::test]
async fn a_value_given_twice_leaves_one_answer() {
    let w = world().await;
    let (a, b) = tokio::join!(
        w.give(PROD, "STRIPE_KEY", VALUE),
        w.give(PROD, "STRIPE_KEY", VALUE)
    );
    assert_eq!(
        (a.unwrap().state, b.unwrap().state),
        (SecretState::Set, SecretState::Set)
    );
    assert!(
        w.requests().iter().all(|r| r.state == SecretState::Set),
        "none is left waiting"
    );
    // Answering one request twice: the second is told, and nothing more is written.
    let w = world().await;
    let ask = waiting(&w);
    let answer = || ProvideRequest {
        request_id: ask.clone(),
        value: Some(VALUE.into()),
        environment_id: Some(PROD.into()),
        ..Default::default()
    };
    let (a, b) = tokio::join!(provide(&w.h.ctx, answer()), provide(&w.h.ctx, answer()));
    let refused = [a, b].into_iter().find_map(Result::err).unwrap();
    assert_eq!(refused.code, "INVALID_REQUEST");
    assert_eq!(w.writes().len(), 1);
}

/// An agent asked for it in `courier`'s production, before another project came in use.
fn waiting(w: &World) -> String {
    let ask: SecretRequest = serde_json::from_value(json!({
        "id": "ask-1", "environment_id": PROD, "name": "STRIPE_KEY", "description": "Takes payments",
        "mode": "ask", "state": "waiting", "cloud": null, "local": null,
        "asked_at": "2026-12-23T00:00:00Z", "resolved_at": null, "error": null,
        "target": {"workspace": "/nowhere/courier-iii-cloud", "team_id": OTHER_TEAM, "env": {"id": PROD, "name": "production", "production": true, "branch": "main", "manifest": "worker-compose.yaml", "url": null}}
    }))
    .unwrap();
    w.h.ctx.store.update(|s| s.secrets = vec![ask]);
    "ask-1".into()
}

/// The deployment that waited for it was canceled or replaced meanwhile: the value is still wanted.
#[tokio::test]
async fn a_value_is_kept_when_the_deployment_that_waited_is_gone() {
    let w = world().await;
    let ask = waiting(&w);
    let mut answer = ProvideRequest {
        request_id: ask,
        value: Some(VALUE.into()),
        environment_id: Some(TEST.into()),
        ..Default::default()
    };
    let e = provide(&w.h.ctx, answer).await.unwrap_err();
    assert_eq!(
        e.code, "INVALID_REQUEST",
        "the request is of another environment"
    );
    assert!(w.writes().is_empty());
    answer = ProvideRequest {
        request_id: "ask-1".into(),
        value: Some(VALUE.into()),
        environment_id: Some(PROD.into()),
        ..Default::default()
    };
    let told = provide(&w.h.ctx, answer).await.unwrap();
    assert_eq!(
        (told.state, told.local),
        (SecretState::Set, Some(LocalOutcome::NoFolder))
    );
    assert_eq!(w.writes().len(), 1);
    assert_eq!(
        w.asked("/deployments").await,
        0,
        "no deployment is read or started"
    );
}

#[tokio::test]
async fn what_iii_cloud_refuses_is_said_without_the_value_or_the_account() {
    let w = world().await;
    let said = |r: &SecretRequest| r.error.clone().map(|e| (e.code, e.message)).unwrap();
    w.refuses(422, "BAD_VALUE", &format!("{VALUE} can't be stored."));
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.state, SecretState::Failed);
    assert_eq!(said(&told).1, "[redacted] can't be stored.");
    w.refuses(402, "PLAN_LIMIT_REACHED", "Upgrade your plan.");
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(
        said(&told),
        ("ASK_AN_OWNER".into(), "Ask an owner of the team.".into())
    );
    w.refuses(403, "FORBIDDEN", "no");
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(
        (told.state, said(&told).0.as_str()),
        (SecretState::Waiting, "ROLE_REQUIRED")
    );
    w.refuses(503, "UNAVAILABLE", VALUE);
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(said(&told).1, "iii cloud didn't answer. Try again.");
    // One request all along, and the value nowhere.
    assert_eq!(w.requests().len(), 1);
    assert!(!w.kept().contains(VALUE));
}
