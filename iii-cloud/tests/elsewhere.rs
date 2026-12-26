//! Calls that name an environment which isn't in use (worker.md §8): they act there, and what is in
//! use stays as it was.

mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_cloud::error::CloudError;
use iii_cloud::follow::{follow_logs, follow_stream};
use iii_cloud::generate::{SecretGenerate, generate};
use iii_cloud::place::chosen;
use iii_cloud::secret::provide;
use iii_cloud::types::*;
use iii_cloud::values::{save, skip, values};
use serde_json::{Value, json};
use support::repo::{ENV, TEAM, git};
use support::{Fake, Harness, harness, not_the_person, the_person};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// The project in use is `support`, on `ENV`. `courier` is another one, of another team.
const OTHER_TEAM: &str = "99999999-9999-4999-8999-999999999999";
const PROD: &str = "33333333-3333-4333-8333-333333333333";
const TEST: &str = "44444444-4444-4444-8444-444444444444";
const WEB: &str = "55555555-5555-4555-8555-555555555555";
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
    /// How long a write takes, and when each came.
    takes: Duration,
    came: Vec<Instant>,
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
        cloud.came.push(Instant::now());
        ResponseTemplate::new(200)
            .set_body_json(json!({}))
            .set_delay(cloud.takes)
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

/// Each way to set a value in `env`, by who calls: its names are the request's, the save's and the new one's.
async fn each_way(w: &World, env: &str, call: Option<iii_sdk::InvocationCtx>) -> Vec<String> {
    let by = |call: &Option<iii_sdk::InvocationCtx>| call.clone();
    let told = |told: Result<(), CloudError>| told.map_or_else(|e| e.code, |()| "ok".into());
    let ask = waiting(w);
    w.h.ctx.store.update(|s| {
        s.secrets[0].environment_id = env.into();
        s.secrets[0].target.as_mut().unwrap().env.id = env.into();
    });
    let answer = |environment_id: Option<&str>| ProvideRequest {
        request_id: ask.clone(),
        value: Some(VALUE.into()),
        environment_id: environment_id.map(str::to_owned),
        ..Default::default()
    };
    let items = json!([{"name": "SAVED", "from": "typed", "type": "secret", "value": VALUE}]);
    let items = serde_json::from_value(json!({"environment_id": env, "items": items})).unwrap();
    let mut out = vec![];
    let provides = "iii-cloud::secret::provide";
    let named =
        w.h.as_called(by(&call), provides, provide(&w.h.ctx, answer(Some(env))));
    let named = named.await;
    out.push(told(named.map(|_| ())));
    // By its id alone.
    w.h.ctx
        .store
        .update(|s| s.secrets[0].state = SecretState::Waiting);
    let alone =
        w.h.as_called(by(&call), provides, provide(&w.h.ctx, answer(None)));
    let alone = alone.await;
    out.push(told(alone.map(|_| ())));
    // As it is kept when nothing here ran its environment.
    w.h.ctx.store.update(|s| {
        s.secrets[0].state = SecretState::Waiting;
        s.secrets[0].target.as_mut().unwrap().workspace = PathBuf::new();
    });
    let unnamed =
        w.h.as_called(by(&call), provides, provide(&w.h.ctx, answer(None)));
    let unnamed = unnamed.await;
    out.push(told(unnamed.map(|_| ())));
    let new =
        w.h.as_called(by(&call), provides, w.give(env, "ADDED", VALUE));
    let new = new.await;
    out.push(told(new.map(|_| ())));
    let saved =
        w.h.as_called(call, "iii-cloud::values::save", save(&w.h.ctx, items));
    let saved = saved.await;
    out.push(told(saved.map(|_| ())));
    out
}

/// In any environment, in use here or not.
#[tokio::test]
async fn only_the_person_sets_a_value() {
    for env in [PROD, ENV] {
        let w = world().await;
        for call in not_the_person() {
            let who = format!("{:?}", call.caller);
            let told = each_way(&w, env, Some(call)).await;
            assert_eq!(told, ["PERSON_ONLY"; 5], "{who}");
        }
        assert_eq!((w.writes(), w.requests().len()), (vec![], 1));
        assert_eq!(w.asked("/variables").await, 0);
        for call in the_person() {
            let who = format!("{call:?}");
            assert_eq!(each_way(&w, env, call).await, ["ok"; 5], "{who}");
        }
        assert_eq!(w.writes().len(), 5 * the_person().len());
    }
}

/// Another environment is taken into use while a value is given: it goes to the folder of the environment it names, or
/// that one is no longer in use.
#[tokio::test]
async fn an_environment_taken_into_use_meanwhile_gets_no_value_of_another() {
    let w = world().await;
    let used = w.h.ctx.store.read(|s| s.project.clone()).unwrap();
    let mut other = used.clone();
    other.environment.as_mut().unwrap().id = PROD.into();
    other.path = "/of/another".into();
    // While it is the one in use, nothing here says whose ENV is, and iii cloud isn't asked.
    other.environments = vec![];
    w.h.ctx.store.update(|s| {
        s.recent_projects = vec![];
        let connection = s.connection.as_mut().unwrap();
        (connection.teams, connection.api_key) = (vec![], None);
    });
    let folder = Some(PathBuf::from(&used.path));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let changing = std::thread::spawn({
        let (ctx, done) = (w.h.ctx.clone(), done.clone());
        move || {
            for now in [&other, &used].into_iter().cycle() {
                ctx.store.update(|s| s.project = Some(now.clone()));
                // The records are free meanwhile: the next change may come at any moment of a call.
                std::thread::sleep(Duration::from_micros(20));
                if done.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
            }
        }
    });
    // It goes on until the calls have seen enough of both.
    let (mut here, mut elsewhere, mut wrong) = (0, 0, None);
    while wrong.is_none() && (here < 200 || elsewhere < 200) {
        match chosen(&w.h.ctx, Some(ENV)).await {
            Ok(to) if to.sel.env.id == ENV && (!to.in_use || to.folder == folder) => here += 1,
            Err(e) if e.code == "NO_ENVIRONMENT" => elsewhere += 1,
            Ok(to) => wrong = Some(format!("{} {:?}", to.sel.env.id, to.folder)),
            Err(e) => wrong = Some(e.code),
        }
    }
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    changing.join().unwrap();
    assert_eq!(wrong, None);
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

/// An environment of another project, whose compose file is `manifest`: what the folder was used for last.
async fn web(w: &World, manifest: &str) {
    let body = json!({"id": WEB, "project_id": "courier-web-id", "name": "web", "production": false, "branch": "main", "manifest": manifest, "url": null, "status": "ready", "delete_after": null});
    get(&w.server, &env_route(WEB), 200, body).await;
    used_too(w);
}

fn used_too(w: &World) {
    let mut other = w.h.ctx.store.read(|s| s.recent_projects[0].clone());
    other.cloud_project_id = "courier-web-id".into();
    other.environment_id = Some(WEB.into());
    w.h.ctx.store.update(|s| s.remember_project(other));
}

/// One repository, two projects of iii cloud, each with its compose file and its `.env`: a value reaches its own,
/// whichever was used last.
#[tokio::test]
async fn two_projects_of_one_repository_each_keep_their_own_values() {
    let w = world().await;
    let own = w.folder.join("web");
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("worker-compose.yaml"), COMPOSE).unwrap();
    std::fs::write(own.join(".env"), "STRIPE_KEY=webs-own\n").unwrap();
    w.used(TEST, WorkspaceMode::Checkout);
    web(&w, "web/worker-compose.yaml").await;
    let told = w.give(TEST, "STRIPE_KEY", "for-the-test").await.unwrap();
    assert_eq!(told.local, Some(LocalOutcome::Set));
    let item = json!({"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE});
    let request = json!({"environment_id": TEST, "items": [item]});
    let out = save(&w.h.ctx, serde_json::from_value(request).unwrap());
    let result = out.await.unwrap().results.remove(0);
    assert_eq!((result.ok, result.error), (true, None));
    assert_eq!(read(&w.folder), format!("STRIPE_KEY={VALUE}\n"));
    assert_eq!(read(&own), "STRIPE_KEY=webs-own\n");
    let told = w.give(WEB, "STRIPE_KEY", "for-the-web").await.unwrap();
    assert_eq!(told.local, Some(LocalOutcome::Set));
    assert_eq!(read(&own), "STRIPE_KEY=for-the-web\n");
    assert_eq!(read(&w.folder), format!("STRIPE_KEY={VALUE}\n"));
    // One file for the two after all, through a link: it is the last one's.
    std::fs::remove_file(own.join(".env")).unwrap();
    std::os::unix::fs::symlink("../.env", own.join(".env")).unwrap();
    let told = w.give(TEST, "STRIPE_KEY", "another").await.unwrap();
    assert_eq!(told.local_skipped, Some(LocalSkip::NoRunHere));
    assert_eq!(read(&own), format!("STRIPE_KEY={VALUE}\n"));
}

/// iii cloud moved the other one's compose file next to this one's: from then on the file is the other's.
#[tokio::test]
async fn a_compose_file_that_moved_moves_its_values_with_it() {
    for answers in [true, false] {
        let w = world().await;
        w.used(TEST, WorkspaceMode::Checkout);
        if answers {
            web(&w, "worker-compose.yaml").await;
        } else {
            used_too(&w);
        }
        let before = |s: &mut iii_cloud::store::State| s.note_compose_file(WEB, Some("web/a.yaml"));
        w.h.ctx.store.update(before);
        let told = w.give(TEST, "STRIPE_KEY", VALUE).await.unwrap();
        // iii cloud is asked where it is now; when it doesn't answer, what was known counts.
        let (skipped, kept) = match answers {
            true => (Some(LocalSkip::NoRunHere), "the-persons-own"),
            false => (None, VALUE),
        };
        assert_eq!(told.local_skipped, skipped, "{answers}");
        assert_eq!(read(&w.folder), format!("STRIPE_KEY={kept}\n"), "{answers}");
    }
}

/// `env`'s last check was of `file`, another one than the environment's: its runs and its values are beside that one.
fn checked(w: &World, env: &str, file: &str) {
    let plan = json!({"can_deploy": true, "plan": {}});
    let check = Check {
        id: format!("check-{env}"),
        environment_id: env.into(),
        commit: "c".into(),
        base: String::new(),
        checked_at: "2026-12-23T00:00:00Z".into(),
        duration_ms: 0,
        plan: iii_cloud::check::plan_part(&plan).0,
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
        manifest: Some(file.into()),
        handoff_id: None,
        commits: vec![],
        unsent: vec![],
        went_up: false,
    };
    w.h.ctx.store.update(|s| s.checks.insert(0, check));
}

/// Whose a `.env` is goes by the file a value would be written to: one value goes beside the environment's compose file,
/// those that are saved together beside the one its last check named.
#[tokio::test]
async fn a_folder_of_two_projects_goes_by_the_files_each_writes_its_values_beside() {
    let (root, inner) = ("worker-compose.yaml", "web/worker-compose.yaml");
    // The compose file of the project used last, the one its check named, and the one this one's did (its own is the
    // root's); then where one value goes, and where one goes that is saved.
    for (other, others_check, own_check, given, saved) in [
        (inner, None, None, Some(""), Some("")),
        (inner, Some(root), None, None, None),
        (root, Some(inner), None, None, None),
        (root, None, Some(inner), None, Some("web")),
        (inner, None, Some(inner), Some(""), None),
        (root, Some(inner), Some(inner), None, None),
    ] {
        let what = format!("{other} {others_check:?} {own_check:?}");
        let w = world().await;
        let web_folder = w.folder.join("web");
        std::fs::create_dir(&web_folder).unwrap();
        std::fs::write(web_folder.join("worker-compose.yaml"), COMPOSE).unwrap();
        std::fs::write(web_folder.join(".env"), "STRIPE_KEY=webs-own\n").unwrap();
        w.used(TEST, WorkspaceMode::Checkout);
        web(&w, other).await;
        for (env, file) in [(WEB, others_check), (TEST, own_check)] {
            if let Some(file) = file {
                checked(&w, env, file);
            }
        }
        let has = |value: &str| {
            let line = format!("STRIPE_KEY={value}\n");
            let all = [("", read(&w.folder)), ("web", read(&web_folder))];
            let mut has = all.into_iter().filter(|(_, text)| *text == line);
            has.next().map(|(at, _)| at)
        };
        w.give(TEST, "STRIPE_KEY", "one-value").await.unwrap();
        assert_eq!(has("one-value"), given, "{what}");
        let item = json!({"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE});
        let request = json!({"environment_id": TEST, "items": [item]});
        let out = save(&w.h.ctx, serde_json::from_value(request).unwrap());
        assert!(out.await.unwrap().results[0].ok, "{what}");
        assert_eq!(has(VALUE), saved, "{what}");
    }
}

/// One folder, two projects of iii cloud with one compose file: it runs the one the person used last.
#[tokio::test]
async fn a_folder_of_two_projects_runs_the_one_used_last() {
    let w = world().await;
    w.used(PROD, WorkspaceMode::Checkout);
    web(&w, "worker-compose.yaml").await;
    let mut other = w.h.ctx.store.read(|s| s.recent_projects[0].clone());
    // Opened through a link to it: the same folder.
    let link = w.root.path().join("web");
    std::os::unix::fs::symlink(&w.folder, &link).unwrap();
    other.path = link.to_string_lossy().into();
    w.h.ctx.store.update(|s| {
        s.recent_projects.remove(0);
        s.remember_project(other);
    });
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.local_skipped, Some(LocalSkip::NoRunHere));
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // Nobody says where the other's compose file is: it may be the same one.
    let unknown = "66666666-6666-4666-8666-666666666666";
    w.h.ctx
        .store
        .update(|s| s.recent_projects[0].environment_id = Some(unknown.into()));
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.local_skipped, Some(LocalSkip::NoRunHere));
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // The same with a hand-off that worked in the folder itself, when it was that environment's.
    git(&w.folder, &["commit", "-q", "--allow-empty", "-m", "a"]);
    let handoff = serde_json::from_value(json!({
        "id": "h1", "marker": "m", "environment_id": PROD, "team_id": OTHER_TEAM, "kind": "ready",
        "check_id": null, "deployment_id": null, "asked_at_ms": 0,
        "agent": {"handoff_id": "h1", "session_id": null, "state": "done", "started_at": "t", "last_activity_at": null, "steps": 0, "current": null, "question": null},
        "workspace_path": w.folder, "branch": "main",
        "env": {"id": PROD, "name": "production", "production": true, "branch": "main", "manifest": null, "url": null}
    }))
    .unwrap();
    w.h.ctx.store.update(|s| s.handoffs = vec![handoff]);
    w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // And with a project in use there that isn't kept among the last ones: a key's.
    w.used(PROD, WorkspaceMode::Checkout);
    w.h.ctx.store.update(|s| {
        s.handoffs = vec![];
        let project = s.project.as_mut().unwrap();
        project.workspace.as_mut().unwrap().path = w.folder.to_string_lossy().into();
    });
    let told = w.give(PROD, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.local_skipped, Some(LocalSkip::NoRunHere));
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
}

/// The person puts the folder to another environment while iii cloud takes the value: by then its `.env` is that one's.
#[tokio::test]
async fn a_folder_put_to_another_environment_meanwhile_keeps_its_values() {
    let w = world().await;
    w.used(TEST, WorkspaceMode::Checkout);
    w.cloud.lock().unwrap().takes = Duration::from_secs(3);
    let (told, ()) = tokio::join!(w.give(TEST, "STRIPE_KEY", VALUE), async {
        while w.writes().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        w.used(PROD, WorkspaceMode::Checkout);
    });
    let told = told.unwrap();
    assert_eq!(
        (told.state, told.local, told.local_skipped),
        (
            SecretState::Set,
            Some(LocalOutcome::Skipped),
            Some(LocalSkip::NoRunHere)
        )
    );
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // The same for the one in use.
    let workspace = w.root.path().join("support");
    let (told, ()) = tokio::join!(w.give(ENV, "STRIPE_KEY", VALUE), async {
        while w.writes().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        w.h.ctx.store.update(|s| {
            let project = s.project.as_mut().unwrap();
            project.environment.as_mut().unwrap().id = "another".into();
        });
    });
    assert_eq!(told.unwrap().local_skipped, Some(LocalSkip::NoRunHere));
    assert_eq!(read(&workspace), "");
    // And for what the screen saves, which says it.
    w.used(TEST, WorkspaceMode::Checkout);
    let item = json!({"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE});
    let request = json!({"environment_id": TEST, "items": [item]});
    let saved = save(&w.h.ctx, serde_json::from_value(request).unwrap());
    let (out, ()) = tokio::join!(saved, async {
        while w.writes().len() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        w.used(PROD, WorkspaceMode::Checkout);
    });
    let result = out.unwrap().results.remove(0);
    let error = result.error.unwrap();
    assert_eq!((result.ok, error.code.as_str()), (true, "LOCAL_NOT_SAVED"));
    assert!(
        error.message.contains("another environment now"),
        "{error:?}"
    );
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
}

/// A compose file over the limits: whether the run needs the name isn't known, so the value goes to iii cloud alone, and
/// each answer says so. Nor is one kept here that iii cloud refused: it may be the vault's.
#[tokio::test]
async fn a_value_that_is_not_written_for_the_compose_file_is_told() {
    let w = world().await;
    w.used(TEST, WorkspaceMode::Checkout);
    std::fs::write(w.folder.join(".env"), "STRIPE_KEY=before\n").unwrap();
    let many: String = (0..301).map(|n| format!("  c{n}: {{}}\n")).collect();
    std::fs::write(
        w.folder.join("worker-compose.yaml"),
        format!("{COMPOSE}{many}"),
    )
    .unwrap();
    let says = |e: Option<iii_cloud::error::WorkerError>| {
        let e = e.expect("it is told");
        assert_eq!(e.code, "LOCAL_NOT_SAVED");
        assert!(e.message.contains("too many containers"), "{e:?}");
        assert!(e.message.contains("STRIPE_KEY isn't written"), "{e:?}");
    };
    let item = json!({"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE});
    let request = json!({"environment_id": TEST, "items": [item]});
    let saved = save(&w.h.ctx, serde_json::from_value(request).unwrap());
    let result = saved.await.unwrap().results.remove(0);
    assert!(result.ok);
    says(result.error);
    let told = w.give(TEST, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.cloud, Some(CloudOutcome::Set));
    assert_eq!(told.local_skipped, Some(LocalSkip::WriteFailed));
    says(told.error);
    assert_eq!(w.writes().len(), 2);
    w.refuses(500, "INTERNAL", "Something broke.");
    let told = w.give(TEST, "STRIPE_KEY", VALUE).await.unwrap();
    assert_eq!(told.local_skipped, Some(LocalSkip::CloudFailed));
    assert_eq!(read(&w.folder), "STRIPE_KEY=before\n");
}

/// A `.env` that is no plain file is neither waited for nor read, and everything else here goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_pipe_in_place_of_the_env_file_holds_nothing_up() {
    let w = Arc::new(world().await);
    w.used(TEST, WorkspaceMode::Checkout);
    let file = w.folder.join(".env");
    std::fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status();
    assert!(made.unwrap().success());
    let (done, wait) = std::sync::mpsc::channel();
    let giving = tokio::spawn({
        let w = w.clone();
        async move {
            let told = w.give(TEST, "STRIPE_KEY", VALUE).await;
            w.used(PROD, WorkspaceMode::Checkout);
            done.send(told).unwrap();
        }
    });
    let told = tokio::task::spawn_blocking(move || wait.recv_timeout(Duration::from_secs(20)));
    let Ok(told) = told.await.unwrap() else {
        // Lets go of what waits for it, or the test never ends.
        drop(std::fs::OpenOptions::new().write(true).open(&file));
        panic!("it waits for the pipe");
    };
    giving.await.unwrap();
    let told = told.unwrap();
    assert_eq!(
        (told.cloud, told.local, told.local_skipped),
        (
            Some(CloudOutcome::Set),
            Some(LocalOutcome::Skipped),
            Some(LocalSkip::WriteFailed)
        )
    );
    let why = told.error.unwrap().message;
    assert!(why.contains("not a plain file"), "{why}");
    assert!(!w.folder.join(".env.tmp").exists());
    assert!(support::pipe::is_pipe(&w.folder.join(".env")));
}

/// An agent asked for it when nothing here ran the environment; by now the person works in it.
#[tokio::test]
async fn a_value_asked_for_before_there_was_a_run_here_reaches_the_one_there_is() {
    for by_name in [false, true] {
        let w = world().await;
        waiting(&w);
        w.h.ctx.store.update(|s| {
            let ask = &mut s.secrets[0];
            ask.environment_id = ENV.into();
            let target = ask.target.as_mut().unwrap();
            target.env.id = ENV.into();
            target.team_id = TEAM.into();
            target.workspace = PathBuf::new();
        });
        let told = match by_name {
            true => w.give(ENV, "STRIPE_KEY", VALUE).await,
            false => {
                let request_id = "ask-1".into();
                let value = Some(VALUE.into());
                let answer = ProvideRequest {
                    request_id,
                    value,
                    ..Default::default()
                };
                provide(&w.h.ctx, answer).await
            }
        };
        let told = told.unwrap();
        assert_eq!(
            (told.id.as_str(), told.state, told.local),
            ("ask-1", SecretState::Set, Some(LocalOutcome::Set))
        );
        let run = w.root.path().join("support");
        assert_eq!(read(&run), format!("STRIPE_KEY={VALUE}\n"));
    }
}

/// iii cloud's variables of `PROD`, from what was written in it: slow, and as they were when it was asked.
struct Listed(Arc<Mutex<Cloud>>, Arc<Mutex<usize>>);

impl Respond for Listed {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        *self.1.lock().unwrap() += 1;
        let cloud = self.0.lock().unwrap();
        let rows: Vec<Value> = (cloud.writes.iter().enumerate())
            .map(|(i, (name, _))| {
                let at = format!("2026-12-23T00:00:{i:02}Z");
                row(name, "secret", "set", &["courier"], Some(&at))
            })
            .collect();
        ResponseTemplate::new(200)
            .set_body_json(json!({"variables": rows}))
            .set_delay(Duration::from_millis(200))
    }
}

fn random(env: &str, name: &str) -> SecretGenerate {
    SecretGenerate {
        environment_id: env.into(),
        name: name.into(),
        bytes: None,
        replace: None,
    }
}

/// A random value is for a name nobody gave one: not one that is being given, however it is.
#[tokio::test]
async fn a_value_given_while_one_is_made_up_is_the_one_that_stays() {
    for how in ["typed", "copy"] {
        let w = world().await;
        let asked = Arc::new(Mutex::new(0));
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{}/variables", env_route(PROD))))
            .respond_with(Listed(w.cloud.clone(), asked.clone()))
            .mount(&w.server)
            .await;
        let cloud = w.cloud.clone();
        Mock::given(method("POST"))
            .and(path(format!("/api/v1{}/variables/copy", env_route(PROD))))
            .respond_with(move |_: &Request| {
                // iii cloud never copies over a value.
                let mut cloud = cloud.lock().unwrap();
                let set = cloud.writes.iter().any(|(n, _)| n == "SIGNING_KEY");
                if !set {
                    let copied = ("SIGNING_KEY".to_string(), VALUE.to_string());
                    cloud.writes.push(copied);
                }
                let names = ["SIGNING_KEY"];
                let none: [&str; 0] = [];
                let (copied, skipped) = match set {
                    true => (&none[..], &names[..]),
                    false => (&names[..], &none[..]),
                };
                ResponseTemplate::new(200)
                    .set_body_json(json!({"copied": copied, "skipped": skipped}))
            })
            .mount(&w.server)
            .await;
        let item = match how {
            "typed" => {
                json!({"name": "SIGNING_KEY", "from": "typed", "type": "secret", "value": VALUE})
            }
            _ => json!({"name": "SIGNING_KEY", "from": "copy", "environment_id": TEST}),
        };
        let request = json!({"environment_id": PROD, "items": [item]});
        let given = async {
            while *asked.lock().unwrap() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            save(&w.h.ctx, serde_json::from_value(request).unwrap()).await
        };
        let (made, given) = tokio::join!(generate(&w.h.ctx, random(PROD, "SIGNING_KEY")), given);
        let (made, given) = (made.unwrap(), given.unwrap());
        assert_eq!(made.name, "SIGNING_KEY");
        let writes = w.writes();
        match how {
            "typed" => {
                assert!(given.results[0].ok);
                assert_eq!(writes.last().unwrap().1, VALUE, "the person's own");
            }
            // It was made up first: the copy is told that the name is set.
            _ => {
                let e = given.results[0].error.as_ref();
                assert_eq!(e.map(|e| e.code.as_str()), Some("ALREADY_SET"));
                assert_eq!(writes.len(), 1);
            }
        }
        // And one that was given first is not written over.
        let e = generate(&w.h.ctx, random(PROD, "SIGNING_KEY")).await;
        assert_eq!(e.unwrap_err().code, "ALREADY_SET");
    }
}

/// An agent asks again while it is looked up whose the folder is that the first request was for: nobody looked whether
/// what runs where the new one was asked has the value, so it waits on.
#[tokio::test]
async fn a_request_made_while_a_random_value_is_told_is_not_answered_by_it() {
    let w = world().await;
    variables(&w, TEST, vec![]).await;
    w.used(TEST, WorkspaceMode::Checkout);
    used_too(&w);
    // Asked first where the environment runs, and then for the request.
    let asked = Arc::new(Mutex::new(0));
    let seen = asked.clone();
    Mock::given(method("GET"))
        .and(path(format!("/api/v1{}", env_route(WEB))))
        .respond_with(move |_: &Request| {
            let mut seen = seen.lock().unwrap();
            *seen += 1;
            // Long enough for another request to come before the second answer.
            ResponseTemplate::new(503).set_delay(Duration::from_secs(if *seen == 2 {
                3
            } else {
                0
            }))
        })
        .mount(&w.server)
        .await;
    waiting(&w);
    w.h.ctx.store.update(|s| {
        let ask = &mut s.secrets[0];
        (ask.environment_id, ask.name) = (TEST.into(), "SIGNING_KEY".into());
        ask.state = SecretState::Failed;
        let target = ask.target.as_mut().unwrap();
        target.env.id = TEST.into();
        target.workspace = w.folder.clone();
    });
    let again = async {
        while *asked.lock().unwrap() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        w.h.ctx.store.update(|s| {
            let ask = &mut s.secrets[0];
            (ask.id, ask.state) = ("ask-2".into(), SecretState::Waiting);
        });
    };
    let (made, ()) = tokio::join!(generate(&w.h.ctx, random(TEST, "SIGNING_KEY")), again);
    made.unwrap();
    let ask = w.requests().remove(0);
    assert_eq!(
        (ask.id.as_str(), ask.state, ask.cloud),
        ("ask-2", SecretState::Waiting, None)
    );
}

/// Two calls with the same names in another order end, both.
#[tokio::test]
async fn two_saves_of_the_same_names_never_wait_for_each_other() {
    let w = world().await;
    w.cloud.lock().unwrap().takes = Duration::from_millis(40);
    let request = |names: &[&str]| {
        let items: Vec<Value> = names
            .iter()
            .map(|n| json!({"name": n, "from": "typed", "type": "secret", "value": VALUE}))
            .collect();
        serde_json::from_value(json!({"environment_id": TEST, "items": items})).unwrap()
    };
    let both = async {
        for _ in 0..5 {
            // Both begin while a third holds the first name: each then has one that the other wants.
            let (one, a, b) = tokio::join!(
                save(&w.h.ctx, request(&["A_KEY"])),
                save(&w.h.ctx, request(&["A_KEY", "B_KEY", "C_KEY"])),
                save(&w.h.ctx, request(&["C_KEY", "B_KEY", "A_KEY"]))
            );
            assert!(one.unwrap().results[0].ok);
            assert!(a.unwrap().results.iter().all(|r| r.ok));
            assert_eq!(b.unwrap().results[0].name, "C_KEY", "in the order asked");
        }
    };
    tokio::time::timeout(Duration::from_secs(20), both)
        .await
        .expect("one waits for the other");
}

/// A random value goes to iii cloud alone. A request the run here still needs a value from stays open for it.
#[tokio::test]
async fn a_random_value_leaves_what_the_run_here_needs_to_be_given() {
    let compose = COMPOSE.replace("STRIPE_KEY", "SIGNING_KEY");
    let ask = |w: &World| {
        let id = waiting(w);
        w.h.ctx.store.update(|s| {
            let ask = &mut s.secrets[0];
            ask.environment_id = TEST.into();
            ask.name = "SIGNING_KEY".into();
            let target = ask.target.as_mut().unwrap();
            target.env.id = TEST.into();
            target.workspace = w.folder.clone();
        });
        id
    };
    for (own, open) in [
        ("", true),
        ("SIGNING_KEY=\n", true),
        ("SIGNING_KEY=mine\n", false),
    ] {
        let w = world().await;
        variables(&w, TEST, vec![]).await;
        std::fs::write(w.folder.join("worker-compose.yaml"), &compose).unwrap();
        std::fs::write(w.folder.join(".env"), own).unwrap();
        w.used(TEST, WorkspaceMode::Checkout);
        let id = ask(&w);
        generate(&w.h.ctx, random(TEST, "SIGNING_KEY"))
            .await
            .unwrap();
        let now = w.requests().remove(0);
        let state = if open {
            SecretState::Waiting
        } else {
            SecretState::Set
        };
        assert_eq!(
            (now.state, now.cloud),
            (state, Some(CloudOutcome::Set)),
            "{own:?}"
        );
        assert_eq!(now.resolved_at.is_none(), open);
        assert_eq!(
            read(&w.folder),
            own,
            "the run here never gets the random value"
        );
        let answer = |value: Option<&str>| ProvideRequest {
            request_id: id.clone(),
            value: value.map(str::to_owned),
            leave_empty: value.is_none().then_some(true),
            environment_id: Some(TEST.into()),
            ..Default::default()
        };
        if !open {
            assert!(provide(&w.h.ctx, answer(Some("typed"))).await.is_err());
            continue;
        }
        if own.is_empty() {
            let told = provide(&w.h.ctx, answer(Some("typed"))).await.unwrap();
            assert_eq!(
                (told.state, told.local),
                (SecretState::Set, Some(LocalOutcome::Set))
            );
            assert_eq!(read(&w.folder), "SIGNING_KEY=typed\n");
        } else {
            // Without one here: iii cloud keeps what it has.
            let told = provide(&w.h.ctx, answer(None)).await.unwrap();
            assert_eq!(
                (told.state, told.cloud),
                (SecretState::LeftEmpty, Some(CloudOutcome::Set))
            );
        }
    }
    // Asked for in an agent's worktree: what the person's folder has says nothing of it.
    let w = world().await;
    variables(&w, TEST, vec![]).await;
    std::fs::write(w.folder.join("worker-compose.yaml"), &compose).unwrap();
    std::fs::write(w.folder.join(".env"), "SIGNING_KEY=mine\n").unwrap();
    w.used(TEST, WorkspaceMode::Checkout);
    let id = ask(&w);
    let tree = w.root.path().join("courier-iii-cloud");
    std::fs::create_dir(&tree).unwrap();
    std::fs::write(tree.join("worker-compose.yaml"), &compose).unwrap();
    git(&tree, &["init", "-q", "-b", "iii-cloud/ready-test"]);
    w.h.ctx.store.update(|s| {
        s.secrets[0].target.as_mut().unwrap().workspace = tree.clone();
    });
    generate(&w.h.ctx, random(TEST, "SIGNING_KEY"))
        .await
        .unwrap();
    assert_eq!(w.requests()[0].state, SecretState::Waiting);
    let answer = ProvideRequest {
        request_id: id,
        value: Some("typed".into()),
        ..Default::default()
    };
    provide(&w.h.ctx, answer).await.unwrap();
    assert_eq!(read(&tree), "SIGNING_KEY=typed\n");
    assert_eq!(read(&w.folder), "SIGNING_KEY=mine\n");
    // That worktree is gone: what is here counts.
    for (own, state) in [
        ("SIGNING_KEY=mine\n", SecretState::Set),
        ("", SecretState::Waiting),
    ] {
        let w = world().await;
        variables(&w, TEST, vec![]).await;
        std::fs::write(w.folder.join("worker-compose.yaml"), &compose).unwrap();
        std::fs::write(w.folder.join(".env"), own).unwrap();
        w.used(TEST, WorkspaceMode::Checkout);
        ask(&w);
        w.h.ctx.store.update(|s| {
            s.secrets[0].target.as_mut().unwrap().workspace = "/nowhere/courier-iii-cloud".into();
        });
        generate(&w.h.ctx, random(TEST, "SIGNING_KEY"))
            .await
            .unwrap();
        assert_eq!(w.requests()[0].state, state, "{own:?}");
    }
    // Nothing runs it here: it is answered.
    let w = world().await;
    variables(&w, TEST, vec![]).await;
    std::fs::write(w.folder.join("worker-compose.yaml"), &compose).unwrap();
    std::fs::write(w.folder.join(".env"), "").unwrap();
    w.used(PROD, WorkspaceMode::Checkout);
    ask(&w);
    generate(&w.h.ctx, random(TEST, "SIGNING_KEY"))
        .await
        .unwrap();
    assert_eq!(w.requests()[0].state, SecretState::Set);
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

/// Two pages at once, with different values: one after the other, so that iii cloud and the run here
/// end with the same one.
#[tokio::test]
async fn two_values_at_once_for_a_name_never_cross() {
    let w = world().await;
    w.used(TEST, WorkspaceMode::Checkout);
    let takes = Duration::from_millis(80);
    w.cloud.lock().unwrap().takes = takes;
    let (a, b) = tokio::join!(
        w.give(TEST, "STRIPE_KEY", "the-first"),
        w.give(TEST, "STRIPE_KEY", "the-other")
    );
    assert_eq!(
        (a.unwrap().state, b.unwrap().state),
        (SecretState::Set, SecretState::Set)
    );
    let came = w.cloud.lock().unwrap().came.clone();
    assert!(
        came[1] - came[0] >= takes,
        "the second waited for the first"
    );
    assert_eq!(read(&w.folder), format!("STRIPE_KEY={}\n", w.writes()[1].1));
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
    w.refuses(402, "PLAN_LIMIT_REACHED", "No.");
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

/// The environment named, the one in use, or a request answered by its id alone, as the page does.
#[tokio::test]
async fn a_refusal_about_the_account_is_for_an_owner_however_the_value_is_given() {
    for env in [None, Some(ENV.to_string()), Some(PROD.to_string())] {
        let w = world().await;
        w.refuses(402, "PLAN_LIMIT_REACHED", "No.");
        let mut ask = ProvideRequest {
            name: Some("STRIPE_KEY".into()),
            value: Some(VALUE.into()),
            environment_id: env.clone(),
            ..Default::default()
        };
        for _ in 0..2 {
            let told = provide(&w.h.ctx, ask).await.unwrap().error.unwrap();
            assert_eq!(
                (told.code.as_str(), told.message.as_str()),
                ("ASK_AN_OWNER", "Ask an owner of the team."),
                "{env:?}"
            );
            ask = ProvideRequest {
                request_id: w.requests()[0].id.clone(),
                value: Some(VALUE.into()),
                ..Default::default()
            };
        }
        assert!(!w.kept().contains("No."), "{env:?}");
    }
}

/// iii cloud sets a name that the compose file binds: known for every environment of the project,
/// not only for the one its folder was last used for.
#[tokio::test]
async fn a_name_iii_cloud_sets_is_never_made_up_in_any_environment() {
    for last in [PROD, TEST] {
        let w = world().await;
        let compose = "containers:\n  state: {worker: 'package://state'}\n";
        std::fs::write(w.folder.join("worker-compose.yaml"), compose).unwrap();
        w.used(last, WorkspaceMode::Checkout);
        variables(&w, PROD, vec![]).await;
        let request = iii_cloud::generate::SecretGenerate {
            environment_id: PROD.into(),
            name: "STATE_URL".into(),
            bytes: None,
            replace: None,
        };
        let told = iii_cloud::generate::generate(&w.h.ctx, request).await;
        assert_eq!(told.unwrap_err().code, "BOUND_BY_CLOUD", "{last}");
        assert!(w.writes().is_empty());
    }
}

// ── The values of an environment that isn't in use ──────────────────────────────────────────────

fn row(name: &str, kind: &str, status: &str, by: &[&str], updated_at: Option<&str>) -> Value {
    json!({"name": name, "type": kind, "status": status, "value": null, "required_by": by, "updated_at": updated_at})
}

async fn variables(w: &World, env: &str, rows: Vec<Value>) {
    let route = format!("{}/variables", env_route(env));
    get(&w.server, &route, 200, json!({"variables": rows})).await;
}

fn of(env: &str) -> ValuesRequest {
    ValuesRequest {
        environment_id: Some(env.into()),
        ..Default::default()
    }
}

fn told(v: &Values) -> Vec<(&str, Need, InCloud)> {
    v.items
        .iter()
        .map(|i| (i.name.as_str(), i.need, i.in_cloud))
        .collect()
}

/// `courier`'s variables, in production and in test.
async fn courier(w: &World) {
    let at = Some("2026-12-20T00:00:00Z");
    variables(
        w,
        PROD,
        vec![
            row("STRIPE_KEY", "secret", "missing", &["courier"], None),
            row("NEW_KEY", "secret", "missing", &["courier"], None),
            row("CITY", "variable", "set", &["courier"], None),
            row("NOTE", "variable", "empty_default", &["courier"], None),
            row("UNREAD", "secret", "set", &[], at),
            row("PUBLIC_URL", "builtin", "set", &["courier"], None),
            row("IIICLOUD_URL", "variable", "set", &["courier"], None),
        ],
    )
    .await;
    variables(
        w,
        TEST,
        vec![row("STRIPE_KEY", "secret", "set", &["courier"], at)],
    )
    .await;
}

#[tokio::test]
async fn the_values_of_a_project_with_no_folder_here_are_the_ones_iii_cloud_names() {
    let w = world().await;
    courier(&w).await;
    let before = w.in_use();
    let v = values(&w.h.ctx, of(PROD)).await.unwrap();
    assert_eq!(
        (
            v.environment_id.as_str(),
            v.environment.as_str(),
            v.names_from_cloud
        ),
        (PROD, "production", true)
    );
    assert_eq!((v.cloud, v.save), (CloudRead::Read, SaveAllowed::Ok));
    assert_eq!(
        told(&v),
        [
            ("CITY", Need::HasDefault, InCloud::Set),
            ("NEW_KEY", Need::Required, InCloud::Unset),
            ("NOTE", Need::Optional, InCloud::Unset),
            ("STRIPE_KEY", Need::Required, InCloud::Unset),
        ]
    );
    assert_eq!(v.items[3].containers, ["courier"]);
    // The other environment of its project has it, and iii cloud can copy it.
    let copy = Suggestion::Copy {
        environment_id: TEST.into(),
        environment: "test".into(),
        preselect: false,
    };
    assert_eq!(v.items[3].suggestions, [copy]);
    assert!(v.items.iter().all(|i| i.here == Here::NotNeeded));
    assert_eq!(w.in_use(), before);
}

/// The same values as `iii-cloud::api` gives of `/variables`: an agent reads them without their secrets here too.
#[tokio::test]
async fn an_agent_reads_the_values_without_the_secrets_somebody_saved_as_variables() {
    let w = world().await;
    let set = |name: &str, value: &str| {
        let mut row = row(name, "variable", "set", &["courier"], None);
        row["value"] = json!(value);
        row
    };
    let relay = "smtp://ana:natal@mail.example.test";
    variables(&w, PROD, vec![set("CITY", "Lisbon"), set("RELAY", relay)]).await;
    let read =
        |v: &Values| -> Vec<Option<String>> { v.items.iter().map(|i| i.value.clone()).collect() };
    let told = || iii_cloud::values::told(&w.h.ctx, of(PROD));
    let agents = support::live::as_agent("a-chat", told()).await.unwrap();
    let hidden = "smtp://ana:[redacted]@mail.example.test";
    assert_eq!(
        read(&agents),
        [Some("Lisbon".to_string()), Some(hidden.to_string())]
    );
    assert_eq!(agents.hidden, Some(1));
    // The page saves what it reads.
    let whole = support::live::as_person(told()).await.unwrap();
    assert_eq!(
        read(&whole),
        [Some("Lisbon".to_string()), Some(relay.to_string())]
    );
    assert_eq!(whole.hidden, None);
}

#[tokio::test]
async fn with_a_folder_the_file_names_them_and_iii_cloud_adds_what_another_branch_reads() {
    let w = world().await;
    courier(&w).await;
    w.used(TEST, WorkspaceMode::Worktree);
    let v = values(&w.h.ctx, of(PROD)).await.unwrap();
    assert_eq!(
        (v.names_from_cloud, v.read_from),
        (false, ValuesFrom::Checkout)
    );
    let names: Vec<&str> = v.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["STRIPE_KEY", "CITY", "NEW_KEY", "NOTE"]);
    assert!(v.items[0].line.is_some());
    assert!(
        !serde_json::to_string(&v)
            .unwrap()
            .contains("the-persons-own")
    );
    // The folder is on a branch without the file.
    std::fs::remove_file(w.folder.join("worker-compose.yaml")).unwrap();
    let v = values(&w.h.ctx, of(PROD)).await.unwrap();
    assert_eq!((v.names_from_cloud, v.items.len()), (true, 4));
    // A hand-off and an environment that aren't of each other.
    let both = ValuesRequest {
        handoff_id: Some("h1".into()),
        ..of(PROD)
    };
    assert_eq!(
        values(&w.h.ctx, both).await.unwrap_err().code,
        "INVALID_REQUEST"
    );
}

#[tokio::test]
async fn values_are_saved_in_the_environment_they_name() {
    let w = world().await;
    let before = w.in_use();
    let copy = format!("/api/v1{}/variables/copy", env_route(PROD));
    Mock::given(method("POST"))
        .and(path(copy))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"copied": ["COPIED"], "skipped": []})),
        )
        .mount(&w.server)
        .await;
    let items = json!([
        {"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE},
        {"name": "COPIED", "from": "copy", "environment_id": TEST},
        {"name": "FROM_FILE", "from": "env_file", "type": "secret", "file": ".env"},
        {"name": "ADDRESS", "from": "env_url"}
    ]);
    let request = |items: &Value| {
        serde_json::from_value(json!({"environment_id": PROD, "items": items})).unwrap()
    };
    let out = save(&w.h.ctx, request(&items)).await.unwrap();
    let codes: Vec<_> = out
        .results
        .iter()
        .map(|r| (r.name.as_str(), r.error.as_ref().map(|e| e.code.as_str())))
        .collect();
    assert_eq!(
        codes,
        [
            ("STRIPE_KEY", None),
            ("COPIED", None),
            ("FROM_FILE", Some("NO_FOLDER")),
            ("ADDRESS", None)
        ]
    );
    let mut written = w.writes();
    written.sort();
    assert_eq!(
        written,
        [
            ("ADDRESS".into(), "https://courier.example.app".into()),
            ("STRIPE_KEY".to_string(), VALUE.to_string())
        ]
    );
    assert_eq!(w.in_use(), before);
    // Only from an environment of that project: the one in use is of another.
    let foreign = json!([{"name": "COPIED", "from": "copy", "environment_id": ENV}]);
    assert_eq!(
        save(&w.h.ctx, request(&foreign)).await.unwrap_err().code,
        "INVALID_REQUEST"
    );
    // With a folder, its file is read; what the person develops with isn't written over.
    w.used(TEST, WorkspaceMode::Checkout);
    let items = json!([
        {"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE},
        {"name": "OTHER", "from": "env_file", "type": "secret", "file": ".env"},
        {"name": "NOT_READ", "from": "typed", "type": "secret", "value": VALUE}
    ]);
    let out = save(&w.h.ctx, request(&items)).await.unwrap();
    assert!(out.results[0].ok);
    let e = out.results[0].error.as_ref().unwrap();
    assert_eq!(e.code, "LOCAL_NOT_SAVED", "and it says so");
    assert!(e.message.contains("keeps what it has"), "{e:?}");
    assert_eq!(out.results[2].error, None, "no run takes that one");
    assert_eq!(
        out.results[1].error.as_ref().unwrap().code,
        "FILE_CHANGED",
        "`.env` was read, and hasn't got it"
    );
    assert_eq!(read(&w.folder), "STRIPE_KEY=the-persons-own\n");
    // With no file there, nothing keeps another value.
    std::fs::remove_file(w.folder.join(".env")).unwrap();
    let out = save(&w.h.ctx, request(&items)).await.unwrap();
    assert_eq!((out.results[0].ok, &out.results[0].error), (true, &None));
    // And nothing about the account.
    w.refuses(402, "PLAN_LIMIT_REACHED", "No.");
    let out = save(&w.h.ctx, request(&items)).await.unwrap();
    assert_eq!(
        out.results[0].error.as_ref().unwrap().message,
        "Ask an owner of the team."
    );
    assert!(!w.kept().contains(VALUE));
}

/// Its role is read in its own team, and what it is now from iii cloud.
#[tokio::test]
async fn an_environment_that_became_production_takes_an_owner() {
    let w = world().await;
    let mut conn = w.h.ctx.store.read(|s| s.connection.clone()).unwrap();
    conn.teams = vec![
        role(TEAM, "Acme", "owner"),
        role(OTHER_TEAM, "Studio", "developer"),
    ];
    w.h.ctx.set_connection(conn);
    courier(&w).await;
    assert_eq!(
        values(&w.h.ctx, of(PROD)).await.unwrap().save,
        SaveAllowed::Role
    );
    assert_eq!(
        values(&w.h.ctx, of(TEST)).await.unwrap().save,
        SaveAllowed::Ok
    );
    let items = json!([{"name": "STRIPE_KEY", "from": "typed", "type": "secret", "value": VALUE}]);
    let request = serde_json::from_value(json!({"environment_id": PROD, "items": items})).unwrap();
    assert_eq!(
        save(&w.h.ctx, request).await.unwrap_err().code,
        "ROLE_REQUIRED"
    );
    assert!(w.writes().is_empty());
}

#[tokio::test]
async fn a_name_is_skipped_in_the_environment_it_names() {
    let w = world().await;
    courier(&w).await;
    let before = w.in_use();
    let request = |on: bool| ValuesSkip {
        environment_id: PROD.into(),
        names: vec!["NOTE".into()],
        skip: on,
    };
    let out = skip(&w.h.ctx, request(true)).await.unwrap();
    assert_eq!(
        (out.environment_id.as_str(), out.names),
        (PROD, vec!["NOTE".to_string()])
    );
    let skipped = |v: &Values| {
        v.items
            .iter()
            .filter(|i| i.skipped)
            .map(|i| i.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        skipped(&values(&w.h.ctx, of(PROD)).await.unwrap()),
        ["NOTE"]
    );
    assert_eq!(
        skipped(&values(&w.h.ctx, of(TEST)).await.unwrap()),
        Vec::<String>::new()
    );
    assert_eq!(
        skip(&w.h.ctx, request(false)).await.unwrap().names,
        Vec::<String>::new()
    );
    assert_eq!(w.in_use(), before);
}

// ── Streams, and what the screens may use ───────────────────────────────────────────────────────

#[tokio::test]
async fn a_stream_is_followed_in_the_team_the_environment_is_of() {
    let w = world().await;
    let stream = |body: &str| {
        ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string(body)
    };
    for (rest, body) in [
        (
            "logs/tail",
            "id: 1\nevent: line\ndata: {\"type\":\"line\",\"line\":{\"message\":\"hi\"}}\n\nid: 2\nevent: end\ndata: {\"type\":\"end\"}\n\n",
        ),
        (
            "events",
            "id: 1\nevent: deployment\ndata: {\"type\":\"deployment\",\"number\":57}\n\nid: 2\nevent: ping\ndata: {\"type\":\"ping\"}\n\n",
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{}/{rest}", env_route(PROD))))
            .respond_with(stream(body))
            .up_to_n_times(1)
            .mount(&w.server)
            .await;
    }
    let before = w.in_use();
    let logs = LogsFollowRequest {
        environment_id: PROD.into(),
        worker: None,
        follow_id: Some("logs".into()),
    };
    follow_logs(&w.h.ctx, logs).await.unwrap();
    let events = StreamFollowRequest {
        kind: serde_json::from_value(json!("environment")).unwrap(),
        environment_id: PROD.into(),
        deployment_id: None,
        follow_id: Some("events".into()),
    };
    follow_stream(&w.h.ctx, events).await.unwrap();
    let of = |id: &str| {
        let pushed = w.h.fake.pushed.lock().unwrap();
        let mine = pushed.iter().filter(|(_, p)| p["follow_id"] == id);
        mine.map(|(_, p)| p.clone()).collect::<Vec<_>>()
    };
    let ended = |id: &str| of(id).iter().any(|p| p["type"] == "end");
    for _ in 0..300 {
        if ended("logs") && ended("events") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (logs, events) = (of("logs"), of("events"));
    assert_eq!(
        (logs[0]["line"]["message"].as_str(), logs.len()),
        (Some("hi"), 2)
    );
    assert_eq!(
        (
            events[0]["kind"].as_str(),
            events[0]["event"]["number"].as_u64()
        ),
        (Some("environment"), Some(57))
    );
    assert_eq!(events.len(), 2, "a ping is not passed on: {events:?}");
    // The second connection of the events found the route gone.
    assert_eq!(events[1]["reason"], "not_found");
    assert_eq!(w.in_use(), before);
    // An environment nobody of the person's teams has: the stream says so, as before.
    let gone = "88888888-8888-4888-8888-888888888888";
    let request = StreamFollowRequest {
        kind: StreamKind::Environment,
        environment_id: gone.into(),
        deployment_id: None,
        follow_id: Some("gone".into()),
    };
    follow_stream(&w.h.ctx, request).await.unwrap();
    for _ in 0..300 {
        if ended("gone") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(of("gone")[0]["reason"], "not_found");
}

#[tokio::test]
async fn status_says_which_functions_a_screen_may_use() {
    let w = world().await;
    let status = iii_cloud::status::status(&w.h.ctx, StatusRequest::default())
        .await
        .unwrap();
    for id in [
        "secret::provide",
        "logs::said",
        "stream::follow",
        "promote",
        "clone",
        "status",
    ] {
        assert!(status.can.contains(&format!("iii-cloud::{id}")), "{id}");
    }
    assert!(
        !status.can.iter().any(|id| id.contains("::on-")),
        "{:?}",
        status.can
    );
    let ids = iii_cloud::functions::catalog().len();
    assert_eq!(status.can.len(), ids - 3);
}
