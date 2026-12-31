//! The functions over an isolated SDK transport: an engine with an `ide`
//! worker that has the clones in memory and does what the test says. No live
//! engine, no network.

use super::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message as Frame;

use crate::functions::projects::{
    ProjectDeleteRequest, ProjectsListRequest, ProjectsListResponse, ProjectsListV2, create,
    delete, list, update,
};
use crate::projects::clones::{member_of, refuse_turn, settle};
use crate::projects::repository::tests::waits_for_a_clone;

const ACME: &str = "https://github.com/acme/web";

#[derive(Default)]
struct Ide {
    /// The clones, by id.
    clones: BTreeMap<String, Value>,
    keys: BTreeMap<String, String>,
    /// Folders that are a clone of any repository asked for.
    here: BTreeSet<String>,
    /// Folders with something else in them.
    full: BTreeSet<String>,
    /// The only folders that are there, when it matters.
    parents: Option<BTreeSet<String>>,
    /// It never answers.
    silent: bool,
    /// So many questions are answered with how the clones stood then.
    late: Option<(usize, Vec<Value>)>,
    /// A clone is done before its first answer.
    quick: bool,
    /// So many answers to `retry` go out together.
    together: usize,
    /// What `create` says of the first commit.
    commit_failure: Value,
    calls: Vec<(String, Value)>,
    clock: u64,
}

type Refusal = (&'static str, String);

impl Ide {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn known(&mut self, id: &str) -> Result<&mut Value, Refusal> {
        let unknown = ("S211", format!("there is no clone {id}"));
        self.clones.get_mut(id).ok_or(unknown)
    }

    /// `None`: no answer.
    fn answer(&mut self, function: &str, p: &Value) -> Option<Result<Value, Refusal>> {
        self.calls.push((function.into(), p.clone()));
        if self.silent && function.starts_with("shell::") {
            return None;
        }
        let id = p["id"].as_str().unwrap_or_default();
        Some(match function {
            ide::CLONE_FN => self.clone(p),
            ide::STATUS_FN => {
                let now = self.clones.values().cloned().collect();
                let clones = match &mut self.late {
                    Some((left, then)) if *left > 0 => {
                        *left -= 1;
                        then.clone()
                    }
                    _ => now,
                };
                Ok(json!({ "clones": clones }))
            }
            ide::STOP_FN => self.known(id).map(|clone| {
                if ["waiting", "running"].contains(&clone["state"].as_str().unwrap()) {
                    clone["state"] = json!("stopped");
                    clone["failure"] = json!({ "reason": "stopped", "message": "It was stopped." });
                }
                clone.clone()
            }),
            ide::RETRY_FN => {
                let now = self.tick();
                self.known(id).and_then(|clone| {
                    if ["waiting", "running"].contains(&clone["state"].as_str().unwrap()) {
                        let only = "only a clone that failed or was stopped starts again";
                        return Err(("S210", only.to_string()));
                    }
                    clone["state"] = json!("waiting");
                    clone["started_at"] = json!(now);
                    clone.as_object_mut().unwrap().remove("failure");
                    Ok(clone.clone())
                })
            }
            ide::FORGET_FN => Ok(json!({ "forgotten": self.clones.remove(id).is_some() })),
            ide::CREATE_FN => {
                let parent = p["parent"].as_str().unwrap();
                let mut made = json!({ "path": format!("{parent}/my-app"), "branch": "main" });
                if self.commit_failure.is_null() {
                    made["commit"] = json!("abc");
                } else {
                    made["commit_failure"] = self.commit_failure.clone();
                }
                Ok(made)
            }
            "shell::fs::mkdir" => {
                let path = p["path"].as_str().unwrap().to_string();
                self.parents.get_or_insert_default().insert(path);
                Ok(json!({ "created": true }))
            }
            "session::list" => Ok(json!({ "sessions": [] })),
            "engine::workers::register" => Ok(json!({ "success": true })),
            _ => Ok(Value::Null),
        })
    }

    fn clone(&mut self, p: &Value) -> Result<Value, Refusal> {
        let (path, key) = (p["path"].as_str().unwrap(), p["key"].as_str().unwrap());
        if let Some(id) = self.keys.get(key) {
            return Ok(json!({ "clone": self.clones[id], "created": false }));
        }
        let parent = Path::new(path).parent().unwrap().to_string_lossy();
        if self
            .parents
            .as_ref()
            .is_some_and(|there| !there.contains(&*parent))
        {
            return Err(("S211", format!("{parent}: not found")));
        }
        if self.here.contains(path) {
            return Err(("S228", format!("{path} is this repository already")));
        }
        if self.full.contains(path) {
            return Err((
                "S213",
                format!("{path} is there already, and not an empty folder"),
            ));
        }
        let now = self.tick();
        let id = format!("clone-{now}");
        let mut clone = json!({
            "id": id, "url": ACME, "login_removed": false, "path": path,
            "older_files_later": p["older_files_later"], "state": "running", "revision": 1,
            "stage": "receiving", "percent": 7, "heard_at": now, "started_at": now,
        });
        if self.quick {
            clone["state"] = json!("done");
            clone["found"] = json!({ "empty": false, "submodules": [], "submodule_count": 0 });
        }
        self.keys.insert(key.into(), id.clone());
        self.clones.insert(id, clone.clone());
        Ok(json!({ "clone": clone, "created": true }))
    }
}

struct Fake {
    deps: Deps,
    ide: Arc<Mutex<Ide>>,
    server: tokio::task::JoinHandle<()>,
    dir: tempfile::TempDir,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Fake {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let ide = Arc::new(Mutex::new(Ide::default()));
        let shared = ide.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = json!({ "type": "workerregistered", "worker_id": "clones-offline",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"] });
            let hello = Frame::Text(hello.to_string().into());
            socket.send(hello).await.unwrap();
            let _ = ready.send(());
            let mut revision = 0_u64;
            let mut held: Vec<Value> = Vec::new();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                let reply = if request["type"] == "registerfunction" {
                    revision += 1;
                    // Somebody observes the event, so its calls come here.
                    let seen = request["id"] == crate::functions::projects::ON_CHANGED_FN;
                    let observers = if seen {
                        json!([{ "id": "o_1", "target": "test::window" }])
                    } else {
                        json!([])
                    };
                    json!({ "type": "functionregistered", "id": request["id"],
                        "namespace": "default", "revision": revision,
                        "local_dispatch": !seen, "observers": observers })
                } else if request["type"] == "invokefunction" {
                    let function = request["function_id"].as_str().unwrap_or_default();
                    let answer = shared.lock().unwrap().answer(function, &request["data"]);
                    let Some(answer) = answer.filter(|_| !request["invocation_id"].is_null())
                    else {
                        continue;
                    };
                    let mut reply = json!({ "type": "invocationresult",
                        "invocation_id": request["invocation_id"], "function_id": function });
                    match answer {
                        Ok(value) => reply["result"] = value,
                        Err((code, message)) => {
                            reply["error"] = json!({ "code": code, "message": message });
                        }
                    }
                    reply
                } else {
                    continue;
                };
                let mut replies = vec![reply];
                if replies[0]["function_id"] == ide::RETRY_FN {
                    held.append(&mut replies);
                    if held.len() < shared.lock().unwrap().together {
                        continue;
                    }
                    replies = std::mem::take(&mut held);
                }
                for reply in replies {
                    let reply = Frame::Text(reply.to_string().into());
                    if socket.send(reply).await.is_err() {
                        return;
                    }
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        wait.await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::WorkerConfig {
            session_timeout_ms: 2_000,
            projects_file_path: dir.path().join("projects.json").to_string_lossy().into(),
            projects_folder: Some("/w".into()),
            ..crate::config::WorkerConfig::default()
        };
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(cfg))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        Self {
            deps,
            ide,
            server,
            dir,
        }
    }

    fn ide(&self) -> std::sync::MutexGuard<'_, Ide> {
        self.ide.lock().unwrap()
    }

    fn calls(&self, function: &str) -> Vec<Value> {
        let ide = self.ide();
        let calls = ide.calls.iter().filter(|(called, _)| called == function);
        calls.map(|(_, payload)| payload.clone()).collect()
    }

    /// The events of `project`, in order.
    fn told(&self, project: &str) -> Vec<Value> {
        let mut told = self.calls(crate::functions::projects::ON_CHANGED_FN);
        told.retain(|event| event["project_id"] == project);
        told
    }

    async fn clone(&self, key: &str) -> Project {
        self.ask(json!({ "url": "acme/web", "key": key }))
            .await
            .unwrap()
    }

    async fn ask(&self, request: Value) -> Result<Project, HarnessError> {
        let request = serde_json::from_value(request).unwrap();
        super::clone(&self.deps, request)
            .await
            .map(|answer| answer.project)
    }

    async fn plain(&self, name: &str, folder: &str) -> Project {
        let adding = Adding {
            names: vec![name.into()],
            color: None,
            folder: folder.into(),
            repository: Repository::default(),
        };
        match add(&self.deps, adding).await.unwrap() {
            Added::New(written) => written.project,
            _ => panic!("{name} is there already"),
        }
    }

    async fn listed(&self) -> ProjectsListV2 {
        let request = ProjectsListRequest { version: Some(2) };
        match list(&self.deps, request).await.unwrap() {
            ProjectsListResponse::Projects(list) => list,
            ProjectsListResponse::Folders(_) => panic!("version 2 answers the projects"),
        }
    }

    fn stored(&self) -> Value {
        let file = self.dir.path().join("projects.json");
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }

    /// Changes the only clone, and gives its status as the event has it.
    fn moves_on(&self, change: Value) -> ide::CloneStatus {
        let mut ide = self.ide();
        let clone = ide.clones.values_mut().next().unwrap();
        clone["revision"] = json!(clone["revision"].as_u64().unwrap() + 1);
        let change = change.as_object().unwrap().clone();
        clone.as_object_mut().unwrap().extend(change);
        serde_json::from_value(clone.clone()).unwrap()
    }

    fn done(&self) -> ide::CloneStatus {
        self.moves_on(json!({ "state": "done", "found": {
            "branch": "main", "empty": false, "files": 3, "submodules": ["lib/a"],
            "submodule_count": 1, "placeholders": 2 } }))
    }

    async fn hears(&self, status: ide::CloneStatus) {
        clones::on_event(&self.deps, status).await;
    }

    async fn stop(&self, id: &str) -> Result<Project, HarnessError> {
        let request = ProjectCloneIdRequest { id: id.into() };
        stop_clone(&self.deps, request)
            .await
            .map(|answer| answer.project)
    }

    async fn retry(&self, id: &str) -> Result<Project, HarnessError> {
        self.retry_as(id, None).await
    }

    async fn retry_as(&self, id: &str, clone_id: Option<&str>) -> Result<Project, HarnessError> {
        let request = ProjectRetryCloneRequest {
            id: id.into(),
            clone_id: clone_id.map(str::to_string),
        };
        retry_clone(&self.deps, request)
            .await
            .map(|answer| answer.project)
    }

    async fn delete(&self, id: &str) {
        let request = ProjectDeleteRequest {
            id: Some(id.into()),
            path: None,
        };
        delete(&self.deps, request).await.unwrap();
    }
}

fn code(error: &HarnessError) -> String {
    error.rejected_code().unwrap_or_else(|| error.to_string())
}

/// Until `ready`, for what happens on its own.
async fn until(what: &str, ready: impl Fn() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    waited.await.unwrap_or_else(|_| panic!("{what}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_project_is_there_while_it_is_being_cloned() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    assert_eq!(project.name, "web");
    assert_eq!(project.folders, ["/w/web"]);
    assert_eq!(project.clone["state"], "running");
    assert_eq!(project.clone["percent"], 7);
    assert_eq!(project.repository, json!({ "url": ACME }));
    let sent = &fake.calls(ide::CLONE_FN)[0];
    assert_eq!(sent["path"], "/w/web");
    assert_eq!(sent["key"], "k1");
    assert_eq!(sent["older_files_later"], false);
    // How far it is never gets to the disk.
    let stored = fake.stored().to_string();
    assert!(stored.contains("clone_id"), "{stored}");
    for word in ["running", "percent", "receiving", "heard_at"] {
        assert!(!stored.contains(word), "{word} in {stored}");
    }
    let listed = fake.listed().await;
    assert_eq!(listed.projects[0].clone["state"], "running");
    until("created is told", || {
        fake.told(&project.id)
            .iter()
            .any(|event| event["change"] == "created")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_key_is_the_same_project() {
    let fake = Fake::new().await;
    let (one, two) = tokio::join!(fake.clone("k1"), fake.clone("k1"));
    assert_eq!(one.id, two.id);
    assert_eq!(fake.ide().clones.len(), 1);
    // Also once it is done, and with a worker that is gone.
    let done = fake.done();
    fake.hears(done).await;
    fake.ide().silent = true;
    let again = fake.clone("k1").await;
    assert_eq!(again.id, one.id);
    assert_eq!(again.clone, Value::Null);
    let other = fake.ask(json!({ "url": "acme/api", "key": "k1" })).await;
    assert_eq!(code(&other.unwrap_err()), "key_used");
    assert_eq!(
        code(
            &fake
                .ask(json!({ "url": "a/b", "key": " " }))
                .await
                .unwrap_err()
        ),
        "bad_request"
    );
}

/// The harness ended after the clone began and before the project was stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clone_that_has_no_project_yet_gets_it_with_the_same_key() {
    let fake = Fake::new().await;
    let begun = json!({
        "url": "acme/web", "path": "/elsewhere/web", "key": "k1", "older_files_later": false,
    });
    fake.ide().clone(&begun).unwrap();
    let project = fake.clone("k1").await;
    assert_eq!(project.folders, ["/elsewhere/web"], "where that clone goes");
    assert_eq!(fake.ide().clones.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_taken_name_is_no_reason_not_to_clone_unless_it_was_chosen() {
    let fake = Fake::new().await;
    fake.plain("Web", "/w/other").await;
    let chosen = fake
        .ask(json!({ "url": "acme/web", "key": "k0", "name": "web" }))
        .await;
    assert_eq!(code(&chosen.unwrap_err()), "name_taken");
    let color = fake
        .ask(json!({ "url": "acme/web", "key": "k0", "color": "violet" }))
        .await;
    assert_eq!(code(&color.unwrap_err()), "bad_color");
    assert!(fake.calls(ide::CLONE_FN).is_empty(), "nothing had begun");
    assert_eq!(fake.clone("k1").await.name, "acme/web");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repository_that_is_a_project_already_is_named() {
    let fake = Fake::new().await;
    let first = fake
        .ask(json!({ "url": "acme/web", "key": "k1", "path": "/x/site" }))
        .await;
    let first = first.unwrap();
    let again = json!({ "url": "git@github.com:Acme/web.git", "key": "k2" });
    let refused = fake.ask(again.clone()).await.unwrap_err();
    let wire: Value = serde_json::from_str(&refused.to_string()).unwrap();
    assert_eq!(wire["code"], "repository_exists");
    assert_eq!(wire["project_id"], first.id);
    assert_eq!(wire["project_name"], "web");
    assert_eq!(fake.ide().clones.len(), 1);
    // Asked for, with its own folder there too.
    fake.ide().full.insert("/w/web".into());
    let mut second = again;
    second["second_copy"] = json!(true);
    let second = fake.ask(second).await.unwrap();
    assert_eq!(second.folders, ["/w/web-2"]);
    assert_ne!(second.id, first.id);
}

/// One added as a folder has no address in the store: its own settings say it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_with_that_repository_counts_as_well() {
    let fake = Fake::new().await;
    let folder = fake.dir.path().join("site");
    std::fs::create_dir(&folder).unwrap();
    for args in [&["init", "-q"][..], &["remote", "add", "origin", ACME]] {
        let git = std::process::Command::new("git")
            .current_dir(&folder)
            .args(args)
            .output();
        assert!(git.unwrap().status.success());
    }
    let site = fake.plain("site", &folder.to_string_lossy()).await;
    let refused = fake
        .ask(json!({ "url": "acme/web", "key": "k" }))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), "repository_exists");
    assert!(refused.to_string().contains(&site.id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_that_is_this_repository_becomes_its_project() {
    let fake = Fake::new().await;
    let folder = fake.dir.path().join("web");
    let path = folder.to_string_lossy().into_owned();
    std::fs::create_dir_all(folder.join(".git")).unwrap();
    let config = format!("[remote \"origin\"]\n\turl = {ACME}\n");
    std::fs::write(folder.join(".git/config"), config).unwrap();
    fake.ide().here.insert(path.clone());
    let ask = |key: &str| fake.ask(json!({ "url": "acme/web", "key": key, "path": path }));
    let project = ask("k1").await.unwrap();
    assert_eq!(project.folders, [path.as_str()]);
    assert_eq!(project.clone, Value::Null);
    let again = ask("k2").await.unwrap();
    assert_eq!(again.id, project.id, "and not another one");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_of_the_ide_worker_leaves_no_project() {
    let fake = Fake::new().await;
    fake.ide().full.insert("/w/web".into());
    let refused = fake
        .ask(json!({ "url": "acme/web", "key": "k1" }))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), "folder_not_free");
    fake.plain("api", "/w/api").await;
    let taken = json!({ "url": "acme/web", "key": "k1", "path": "/w/api" });
    assert_eq!(code(&fake.ask(taken).await.unwrap_err()), "folder_taken");
    assert_eq!(fake.listed().await.projects.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_folder_for_projects_is_made_when_it_is_missing() {
    let fake = Fake::new().await;
    fake.ide().parents = Some(BTreeSet::new());
    let other = json!({ "url": "acme/web", "key": "k0", "path": "/x/web" });
    assert_eq!(code(&fake.ask(other).await.unwrap_err()), "ide_refused");
    assert!(
        fake.calls("shell::fs::mkdir").is_empty(),
        "only the person's own"
    );
    assert_eq!(fake.clone("k1").await.folders, ["/w/web"]);
    let made = json!([{ "path": "/w", "parents": true }]);
    assert_eq!(json!(fake.calls("shell::fs::mkdir")), made);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_an_ide_worker_that_can_it_says_what_is_needed() {
    let fake = Fake::new().await;
    let old = crate::clients::FunctionDescriptor {
        function_id: "shell::exec".into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    crate::discovery::apply(&fake.deps.functions, vec![old]).await;
    let refused = fake
        .ask(json!({ "url": "acme/web", "key": "k1" }))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), "ide_needed");
    let request = serde_json::from_value(json!({ "name": "My App" })).unwrap();
    let refused = create_new(&fake.deps, request).await.unwrap_err();
    assert_eq!(code(&refused), "ide_needed");
    assert!(fake.calls(ide::CLONE_FN).is_empty() && fake.calls(ide::CREATE_FN).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn events_move_it_on_and_its_end_stays_known() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let half = fake.moves_on(json!({ "percent": 50 }));
    fake.hears(half.clone()).await;
    assert_eq!(fake.listed().await.projects[0].clone["percent"], 50);
    let done = fake.done();
    fake.hears(done.clone()).await;
    let revision = fake.listed().await.revision;
    // Twice, and one that comes late.
    fake.hears(done).await;
    fake.hears(half).await;
    let listed = fake.listed().await;
    assert_eq!(listed.revision, revision);
    assert_eq!(listed.projects[0].clone, Value::Null);
    let known = json!({ "url": ACME, "submodules": ["lib/a"], "submodule_count": 1,
        "placeholders": 2 });
    assert_eq!(listed.projects[0].repository, known);
    until("the end is told", || {
        fake.told(&project.id)
            .iter()
            .any(|event| event["revision"] == revision && event["change"] == "updated")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moving_clone_is_told_at_most_twice_a_second_with_the_newest_last() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let begun = Instant::now();
    for percent in 10..60 {
        let status = fake.moves_on(json!({ "percent": percent }));
        fake.hears(status).await;
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let moved = || {
        let mut told = fake.told(&project.id);
        told.retain(|event| event["clone"].is_object());
        told
    };
    until("the newest is told", || {
        moved()
            .last()
            .is_some_and(|event| event["clone"]["percent"] == 59)
    })
    .await;
    let most = 2 + begun.elapsed().as_millis() / 500;
    assert!(moved().len() as u128 <= most, "{} in {most}", moved().len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_event_is_made_up_for() {
    let fake = Fake::new().await;
    fake.clone("k1").await;
    fake.done();
    // As after a restart of the harness: nothing is known.
    let deps = Deps {
        clones: Default::default(),
        ..fake.deps.clone()
    };
    let open = settle(&deps).await;
    assert!(!open.moving && !open.silent, "{open:?}");
    assert!(!fake.stored().to_string().contains("clone_id"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_calls_it_running_when_the_ide_worker_is_silent() {
    let fake = Fake::new().await;
    fake.clone("k1").await;
    fake.plain("api", "/w/api").await;
    fake.ide().silent = true;
    let deps = Deps {
        clones: Default::default(),
        ..fake.deps.clone()
    };
    let asked = Instant::now();
    let request = ProjectsListRequest { version: Some(2) };
    let ProjectsListResponse::Projects(listed) = list(&deps, request).await.unwrap() else {
        panic!("version 2 answers the projects");
    };
    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(listed.projects.len(), 2);
    assert_eq!(listed.projects[0].clone["state"], "unknown");
    assert_eq!(
        listed.projects[0].clone["failure"]["reason"],
        "ide_unavailable"
    );
    assert_eq!(listed.projects[1].clone, Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clone_the_ide_worker_lost_is_interrupted_and_starts_anew() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    fake.ide().clones.clear();
    settle(&fake.deps).await;
    let listed = fake.listed().await;
    assert_eq!(listed.projects[0].clone["state"], "interrupted");
    assert_eq!(listed.projects[0].clone["url"], ACME);

    let again = fake.retry(&project.id).await.unwrap();
    assert_eq!(again.id, project.id);
    assert_eq!(again.clone["state"], "running");
    let sent = fake.calls(ide::CLONE_FN).pop().unwrap();
    assert_eq!(
        (&sent["url"], &sent["path"]),
        (&json!(ACME), &json!("/w/web"))
    );
    // The new one is the one it waits for.
    let done = fake.done();
    fake.hears(done).await;
    assert_eq!(fake.listed().await.projects[0].clone, Value::Null);
}

/// As `shell::repository::clone-with-account` leaves one, which only a screen
/// can start. Its id.
fn begun_with_account(fake: &Fake, key: &str, path: &str, account: Value) -> String {
    let mut ide = fake.ide();
    let asked = json!({ "path": path, "key": key, "older_files_later": false });
    let begun = ide.clone(&asked).unwrap();
    let id = begun["clone"]["id"].as_str().unwrap().to_string();
    ide.clones.get_mut(&id).unwrap()["account"] = account;
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_whose_account_it_was_cloned_stays_in_the_store_alone() {
    let fake = Fake::new().await;
    begun_with_account(&fake, "k1", "/w/web", json!({ "worker": "github" }));
    let project = fake.clone("k1").await;
    let of = |store: Value| store["projects"][0]["repository"]["account"].clone();
    assert_eq!(of(fake.stored()), json!({ "worker": "github" }));
    // What GitHub said it is comes later.
    let account = json!({ "worker": "github", "login": "ada", "repository_id": 7,
        "full_name": "acme/web", "address": ACME, "of_a_later_ide": true });
    fake.moves_on(json!({ "account": account }));
    let done = fake.done();
    fake.hears(done).await;
    assert_eq!(of(fake.stored()), account);
    let listed = fake.listed().await;
    assert_eq!(listed.projects[0].id, project.id);
    assert_eq!(listed.projects[0].clone, Value::Null);
    assert_eq!(listed.projects[0].repository.get("account"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_clone_with_an_account_never_starts_without_it() {
    let fake = Fake::new().await;
    let account = json!({ "worker": "github", "repository_id": 7 });
    begun_with_account(&fake, "k1", "/w/web", account.clone());
    let project = fake.clone("k1").await;
    fake.ide().clones.clear();
    settle(&fake.deps).await;
    // Whoever starts it again has to know which repository it was.
    let lost = fake.listed().await.projects[0].clone.clone();
    assert_eq!(lost["state"], "interrupted");
    assert_eq!(lost["account"], account);
    let before = fake.calls(ide::CLONE_FN).len();
    let refused = fake.retry(&project.id).await.unwrap_err();
    assert_eq!(code(&refused), "account_needed");
    assert_eq!(fake.calls(ide::CLONE_FN).len(), before);

    // The person starts it, and the project waits for that one.
    let elsewhere = begun_with_account(&fake, "k2", "/w/other", account.clone());
    let bare = begun_with_account(&fake, "k3", "/w/web", Value::Null);
    if let Some(Value::Object(clone)) = fake.ide().clones.get_mut(&bare) {
        clone.remove("account");
    }
    for other in ["clone-99", &elsewhere, &bare] {
        let refused = fake.retry_as(&project.id, Some(other)).await.unwrap_err();
        assert_eq!(code(&refused), "another_clone", "{other}");
    }
    let new = begun_with_account(&fake, "k4", "/w/web", account);
    for _ in 0..2 {
        let again = fake.retry_as(&project.id, Some(&new)).await.unwrap();
        assert_eq!(again.id, project.id);
        assert_eq!(again.clone["id"], json!(new));
        assert_eq!(again.clone["state"], "running");
    }
    assert_eq!(fake.calls(ide::CLONE_FN).len(), before);
}

/// It got done while the harness was away, and was forgotten since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_clone_whose_files_are_there_is_done() {
    let fake = Fake::new().await;
    let folder = fake.dir.path().join("web");
    let path = folder.to_string_lossy().into_owned();
    begun_with_account(&fake, "k1", &path, json!({ "worker": "github" }));
    let ask = json!({ "url": "acme/web", "key": "k1", "path": path });
    let project = fake.ask(ask).await.unwrap();
    fake.ide().clones.clear();
    std::fs::create_dir_all(folder.join(".git")).unwrap();
    let config = format!("[remote \"origin\"]\n\turl = {ACME}\n");
    std::fs::write(folder.join(".git/config"), config).unwrap();
    let there = fake.retry(&project.id).await.unwrap();
    assert_eq!(there.clone, Value::Null);
    let kept = &fake.stored()["projects"][0]["repository"];
    assert_eq!(kept["account"], json!({ "worker": "github" }));
    assert_eq!(kept.get("clone_id"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whose_account_it_is_stays_out_of_every_answer_and_event() {
    let fake = Fake::new().await;
    let account = json!({ "worker": "github", "login": "ada-lovelace", "repository_id": 7,
        "full_name": "acme/web", "address": ACME });
    begun_with_account(&fake, "k1", "/w/web", account.clone());
    let project = fake.clone("k1").await;
    let shown = json!({ "worker": "github", "repository_id": 7 });
    assert_eq!(project.clone["account"], shown);
    let mut said = vec![json!(project)];

    let moved = fake.moves_on(json!({ "percent": 50 }));
    fake.hears(moved).await;
    said.push(json!(fake.listed().await.projects));
    let turn = refuse_turn(&fake.deps, Some(&project.id), None).await;
    said.push(json!(format!("{:?}", turn.unwrap_err())));
    said.push(json!(fake.stop(&project.id).await.unwrap()));

    fake.ide().clones.clear();
    settle(&fake.deps).await;
    let lost = json!(fake.listed().await.projects);
    assert_eq!(lost[0]["clone"]["account"], shown);
    said.push(lost);
    let refused = fake.retry(&project.id).await.unwrap_err();
    said.push(json!(format!("{refused:?}")));
    until("the loss is told", || {
        fake.told(&project.id)
            .iter()
            .any(|event| event["clone"]["state"] == "interrupted")
    })
    .await;
    said.extend(fake.told(&project.id));
    for said in said {
        assert!(!said.to_string().contains("ada-lovelace"), "{said}");
    }
    // The store keeps the whole.
    let kept = &fake.stored()["projects"][0]["repository"]["account"];
    assert_eq!(kept, &account);
}

/// It says which clone is waited for, and with whose account that was: the
/// harness alone writes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_sets_a_repository_from_outside() {
    let fake = Fake::new().await;
    begun_with_account(&fake, "k1", "/w/web", json!({ "worker": "github" }));
    let cloned = fake.clone("k1").await;
    let before = fake.stored()["projects"][0]["repository"].clone();
    let theirs = |mut more: Value| {
        more["repository"] = json!({ "url": "https://github.com/other/one", "path": "/w/api",
            "clone_id": "clone-9", "account": { "worker": "github", "repository_id": 9 } });
        more["clone"] = json!({ "id": "clone-9", "state": "running" });
        more
    };

    let made = theirs(json!({ "name": "api", "color": "blue", "folders": ["/w/api"] }));
    let made = create(&fake.deps, serde_json::from_value(made).unwrap()).await;
    let made = made.unwrap().project;
    assert_eq!(
        (&made.repository, &made.clone),
        (&Value::Null, &Value::Null)
    );
    for (id, name) in [(&cloned.id, "site"), (&made.id, "server")] {
        let change = theirs(json!({ "id": id, "name": name }));
        let change = serde_json::from_value(change).unwrap();
        let changed = update(&fake.deps, change).await.unwrap().project;
        assert_eq!(changed.name, name);
    }
    let stored = fake.stored();
    assert_eq!(stored["projects"][0]["repository"], before);
    assert_eq!(stored["projects"][1].get("repository"), None);
    assert_eq!(stored["projects"][1].get("clone"), None);
}

/// The harness starts those itself: nobody hands it another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clone_without_an_account_is_not_taken_over() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    fake.ide().clones.clear();
    settle(&fake.deps).await;
    let other = begun_with_account(&fake, "k2", "/w/web", json!({ "worker": "github" }));
    let refused = fake.retry_as(&project.id, Some(&other)).await.unwrap_err();
    assert_eq!(code(&refused), "another_clone");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_and_once_more() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let stopped = fake.stop(&project.id).await.unwrap();
    assert_eq!(stopped.clone["state"], "stopped");
    assert_eq!(stopped.clone["failure"]["reason"], "stopped");
    let again = fake.retry(&project.id).await.unwrap();
    assert_eq!(again.clone["state"], "waiting");
    // Clicked twice.
    assert_eq!(
        fake.retry(&project.id).await.unwrap().clone["state"],
        "waiting"
    );
    assert_eq!(fake.calls(ide::RETRY_FN).len(), 1);
    let done = fake.done();
    fake.hears(done).await;
    assert_eq!(
        code(&fake.stop(&project.id).await.unwrap_err()),
        "not_cloning"
    );
    assert_eq!(
        code(&fake.retry(&project.id).await.unwrap_err()),
        "not_cloning"
    );
    assert_eq!(code(&fake.stop("prj_none").await.unwrap_err()), "not_found");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_the_project_stops_the_clone_now_or_later() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    fake.delete(&project.id).await;
    assert_eq!(fake.calls(ide::STOP_FN).len(), 1);
    assert!(fake.ide().clones.is_empty());
    assert_eq!(fake.stored().get("dropped_clones"), None);

    // The worker is away: it is made up for when it is back.
    let project = fake.clone("k2").await;
    fake.ide().silent = true;
    fake.delete(&project.id).await;
    assert!(fake.listed().await.projects.is_empty());
    let noted = fake.stored()["dropped_clones"].as_array().unwrap().len();
    assert_eq!((noted, fake.ide().clones.len()), (1, 1));
    fake.ide().silent = false;
    let open = settle(&fake.deps).await;
    assert!(!open.silent);
    assert!(fake.ide().clones.is_empty());
    assert_eq!(fake.stored().get("dropped_clones"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_clone_is_nothing_to_stop() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let done = fake.done();
    fake.hears(done).await;
    fake.delete(&project.id).await;
    assert!(fake.calls(ide::STOP_FN).is_empty() && fake.calls(ide::FORGET_FN).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_turn_starts_before_the_repository_is_there() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let api = fake.plain("api", "/w/api").await;
    let deps = &fake.deps;
    let member = json!({ "project_id": project.id });
    let member = member_of(member.as_object());
    for (project_id, root) in [
        (None, Some("/w/web")),
        (None, Some("/w/web/src")),
        (member, None),
        (member, Some("/w/api")),
        (Some("none"), Some("/w/web")),
    ] {
        let refused = refuse_turn(deps, project_id, root).await.unwrap_err();
        let wire: Value = serde_json::from_str(&refused.to_string()).unwrap();
        assert_eq!(wire["code"], "clone_unfinished", "{project_id:?} {root:?}");
        assert_eq!(wire["project_id"], project.id);
        assert_eq!(wire["clone"]["state"], "running");
        let message = wire["message"].as_str().unwrap();
        assert!(message.contains("still being cloned"), "{message}");
    }
    // Elsewhere nobody asks the ide worker, or waits for it.
    let asked = fake.calls(ide::STATUS_FN).len();
    fake.ide().silent = true;
    for (project_id, root) in [
        (Some(api.id.as_str()), Some("/w/api")),
        (None, Some("/w/website")),
        (None, None),
    ] {
        refuse_turn(deps, project_id, root).await.unwrap();
    }
    assert_eq!(fake.calls(ide::STATUS_FN).len(), asked);
    let refused = refuse_turn(deps, member, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("does not answer"), "{refused}");
    // Its end was not heard of, and still no message is refused for it.
    fake.ide().silent = false;
    fake.done();
    refuse_turn(deps, member, Some("/w/web")).await.unwrap();
    // It is there now, whether the ide worker answers or not.
    fake.ide().silent = true;
    refuse_turn(deps, member, Some("/w/web")).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_way_to_write_the_folder_waits() {
    // The project's folder is written with a link in it or without, right
    // above it or further up, and is there or not: a clone's gets its name
    // last.
    let written: &[&str] = match cfg!(unix) {
        true => &[
            "code/web",
            "link/web",
            "code/new",
            "link/new",
            "code/api/new",
            "link/api/new",
            "link/api/gone/new",
        ],
        false => &["code/web", "code/new", "code/api/new"],
    };
    for project in written {
        let fake = Fake::new().await;
        let top = fake.dir.path().canonicalize().unwrap();
        let at = |name: &str| top.join(name).to_string_lossy().into_owned();
        std::fs::create_dir_all(at("code/web")).unwrap();
        std::fs::create_dir_all(at("code/api")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(at("code"), at("link")).unwrap();
        let _kept = waits_for_a_clone(&fake.deps, &at(project)).await;
        let (_, name) = project.split_once('/').unwrap();
        let mut ways = vec![
            format!("code/{name}"),
            format!("code/{name}/"),
            format!("code/{name}/src"),
            format!("code/api/../{name}"),
            format!("code/gone/../{name}/src"),
        ];
        if cfg!(unix) {
            ways.extend([
                format!("link/{name}"),
                format!("link/{name}/src"),
                format!("link/api/../{name}"),
            ]);
        }
        for way in ways {
            let refused = refuse_turn(&fake.deps, None, Some(&at(&way))).await;
            let refused = refused.expect_err(&format!("{project}: {way}"));
            assert_eq!(code(&refused), "clone_unfinished", "{project}: {way}");
        }
        for elsewhere in [
            "code/api".to_string(),
            "code".to_string(),
            format!("code/{name}/../api"),
            format!("code/{name}site"),
        ] {
            let turn = refuse_turn(&fake.deps, None, Some(&at(&elsewhere))).await;
            assert!(turn.is_ok(), "{project}: {elsewhere}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_projects_a_turn_starts_only_where_files_are() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let file = fake.deps.cfg().await.projects_file_path.clone();
    std::fs::write(&file, b"{ not json").unwrap();
    let at = |name: &str| fake.dir.path().join(name).to_string_lossy().into_owned();
    std::fs::create_dir_all(at("full/src")).unwrap();
    std::fs::create_dir_all(at("empty")).unwrap();
    for member in [None, Some(project.id.as_str())] {
        for root in [at("empty"), at("gone"), at("gone/src")] {
            let refused = refuse_turn(&fake.deps, member, Some(&root)).await;
            let refused = refused.unwrap_err();
            assert_eq!(code(&refused), "projects_unreadable", "{root}");
            let message = refused.to_string();
            assert!(
                message.contains(&root) && message.contains(&file),
                "{message}"
            );
        }
        for root in [Some(at("full")), None] {
            let root = root.as_deref();
            refuse_turn(&fake.deps, member, root).await.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_from_nothing() {
    let fake = Fake::new().await;
    fake.ide().commit_failure = json!({ "reason": "no_identity", "message": "Git knows no name." });
    let new = |request: Value| {
        let request = serde_json::from_value(request).unwrap();
        create_new(&fake.deps, request)
    };
    let made = new(json!({ "name": " Mein Übungs-App 🚀 ", "key": "k1" }))
        .await
        .unwrap();
    assert_eq!(made.project.name, "Mein Übungs-App 🚀");
    assert_eq!(made.project.folders, ["/w/my-app"]);
    assert_eq!(made.project.clone, Value::Null);
    let failure = made.commit_failure.clone().unwrap();
    assert_eq!(failure.reason, "no_identity");
    let sent = json!([{ "name": "Mein Übungs-App 🚀", "parent": "/w", "key": "k1" }]);
    assert_eq!(json!(fake.calls(ide::CREATE_FN)), sent);
    refuse_turn(&fake.deps, Some(&made.project.id), None)
        .await
        .unwrap();

    // The answer was lost.
    let again = new(json!({ "name": "Mein Übungs-App 🚀", "key": "k1" }))
        .await
        .unwrap();
    assert_eq!(again.project.id, made.project.id);
    assert_eq!(again.commit_failure, made.commit_failure);
    let taken = new(json!({ "name": "mein übungs-app 🚀" }))
        .await
        .unwrap_err();
    assert_eq!(code(&taken), "name_taken");
    assert_eq!(fake.calls(ide::CREATE_FN).len(), 1, "nothing more was made");

    fake.ide().commit_failure = Value::Null;
    let other = new(json!({ "name": "Other", "folder": "/x/" }))
        .await
        .unwrap();
    assert_eq!(other.project.folders, ["/x/my-app"]);
    assert_eq!(other.commit_failure, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_at_once_who_try_again_both_get_the_clone() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    fake.stop(&project.id).await.unwrap();
    // Both see it stopped, whoever asks first, and neither has an answer before
    // the other one has tried.
    let stopped = fake.ide().clones.values().cloned().collect();
    fake.ide().late = Some((2, stopped));
    fake.ide().together = 2;
    let both = async { tokio::join!(fake.retry(&project.id), fake.retry(&project.id)) };
    let both = tokio::time::timeout(Duration::from_secs(20), both).await;
    let (one, two) = both.expect("both try");
    assert_eq!(
        (one.unwrap().id, two.unwrap().id),
        (project.id.clone(), project.id)
    );
    assert_eq!(fake.calls(ide::RETRY_FN).len(), 2, "both got that far");
    assert_eq!(fake.listed().await.projects[0].clone["state"], "waiting");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clone_that_a_project_waits_for_is_never_stopped() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    let id = fake.ide().clones.keys().next().unwrap().clone();
    clones::drop_unwanted(&fake.deps, &id).await.unwrap();
    assert!(fake.calls(ide::STOP_FN).is_empty());

    // Deleted while the worker is away, and wanted again before it was stopped.
    fake.ide().silent = true;
    fake.delete(&project.id).await;
    assert_eq!(fake.stored()["dropped_clones"], json!([id]));
    fake.ide().silent = false;
    let stops = fake.calls(ide::STOP_FN).len();
    fake.clone("k1").await;
    assert_eq!(fake.stored().get("dropped_clones"), None);
    settle(&fake.deps).await;
    assert_eq!(fake.calls(ide::STOP_FN).len(), stops);
    assert_eq!(fake.listed().await.projects[0].clone["state"], "running");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_project_is_told_before_its_clone_is_waited_for() {
    let fake = Fake::new().await;
    let project = fake.clone("k1").await;
    fake.ide().silent = true;
    let (deps, id) = (fake.deps.clone(), project.id.clone());
    let deleting = tokio::spawn(async move {
        let request = ProjectDeleteRequest {
            id: Some(id),
            path: None,
        };
        delete(&deps, request).await.map(|_| ())
    });
    until("it is told", || {
        fake.told(&project.id)
            .iter()
            .any(|event| event["change"] == "deleted")
    })
    .await;
    assert!(!deleting.is_finished(), "it waits for the clone's end");
    let at = |wanted: &str| {
        let ide = fake.ide();
        ide.calls.iter().rposition(|(called, _)| called == wanted)
    };
    until("the stop is asked for", || at(ide::STOP_FN).is_some()).await;
    let order = [
        at("session::list").expect("its chats are released"),
        at(crate::functions::projects::ON_CHANGED_FN).unwrap(),
        at(ide::STOP_FN).unwrap(),
    ];
    assert!(order.is_sorted(), "{order:?}");
    deleting.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_ide_worker_slows_one_list_and_not_each() {
    let fake = Fake::new().await;
    fake.clone("k1").await;
    fake.ide().silent = true;
    let deps = Deps {
        clones: Default::default(),
        ..fake.deps.clone()
    };
    let look = || async {
        let begun = Instant::now();
        let request = ProjectsListRequest { version: Some(2) };
        let ProjectsListResponse::Projects(listed) = list(&deps, request).await.unwrap() else {
            panic!("version 2 answers the projects");
        };
        assert_eq!(listed.projects[0].clone["state"], "unknown");
        begun.elapsed()
    };
    let first = look().await;
    assert!(first >= Duration::from_millis(900), "{first:?}");
    for _ in 0..3 {
        let next = look().await;
        assert!(next < Duration::from_millis(500), "{next:?}");
    }
    assert_eq!(fake.calls(ide::STATUS_FN).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_silence_the_watch_asks_soon_and_once() {
    let fake = Fake::new().await;
    fake.clone("k1").await;
    let deps = Deps {
        clones: Default::default(),
        kicks: Default::default(),
        ..fake.deps.clone()
    };
    let projects = stored(&fake.deps).await.unwrap();
    let kicked = || async {
        let kick = deps.kicks.clones.notified();
        tokio::time::timeout(Duration::from_millis(50), kick)
            .await
            .is_ok()
    };
    fake.ide().silent = true;
    assert!(clones::look(&deps, &projects).await);
    assert!(kicked().await);
    // Nobody asked, so nothing is new; nor does the watch call itself.
    assert!(!clones::look(&deps, &projects).await);
    assert!(settle(&deps).await.silent);
    assert!(!kicked().await);
}

/// Its end is heard of while the question for it gets no answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_shows_what_was_heard_while_it_waited() {
    let fake = Fake::new().await;
    fake.clone("k1").await;
    fake.ide().silent = true;
    let deps = Deps {
        clones: Default::default(),
        ..fake.deps.clone()
    };
    let done = fake.done();
    let ends = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        clones::on_event(&deps, done).await;
    };
    let request = ProjectsListRequest { version: Some(2) };
    let (listed, ()) = tokio::join!(list(&deps, request), ends);
    let ProjectsListResponse::Projects(listed) = listed.unwrap() else {
        panic!("version 2 answers the projects");
    };
    assert_eq!(listed.projects[0].clone, Value::Null);
    assert_eq!(listed.projects[0].repository["placeholders"], 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_login_in_the_address_is_nowhere_but_that_there_was_one() {
    let fake = Fake::new().await;
    let url = "https://octocat:hunter2@github.com/acme/web?token=hunter2#hunter2";
    let first = fake.ask(json!({ "url": url, "key": "k1" })).await.unwrap();
    assert_eq!(first.name, "web");
    assert_eq!(first.clone["login_removed"], true);
    assert_eq!(first.repository["login_removed"], true);
    let half = fake.moves_on(json!({ "percent": 50 }));
    fake.hears(half).await;
    let stopped = fake.stop(&first.id).await.unwrap();
    let again = fake.retry(&first.id).await.unwrap();
    // One that is done before the first answer has no status to say it.
    fake.ide().quick = true;
    let ssh = "ssh://git:hunter2@example.com/acme/api?token=hunter2";
    let second = fake.ask(json!({ "url": ssh, "key": "k2" })).await.unwrap();
    assert_eq!((second.name.as_str(), &second.clone), ("api", &Value::Null));
    assert_eq!(second.repository["login_removed"], true);
    assert_eq!(second.folders, ["/w/api"]);
    let refused = fake
        .ask(json!({ "url": url, "key": "k3", "path": "/x/web" }))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), "repository_exists");
    until("both are told", || {
        !fake.told(&first.id).is_empty() && !fake.told(&second.id).is_empty()
    })
    .await;
    let events = fake.calls(crate::functions::projects::ON_CHANGED_FN);
    let listed = fake.listed().await;
    let everything = json!([
        first,
        stopped,
        again,
        second,
        refused.to_string(),
        events,
        listed,
        fake.stored(),
        fake.calls(ide::CLONE_FN),
    ])
    .to_string();
    assert_eq!(fake.calls(ide::CLONE_FN)[0]["url"], ACME);
    for word in ["hunter2", "octocat"] {
        assert!(!everything.contains(word), "{word} in {everything}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_setting_projects_go_to_the_home_folder() {
    let fake = Fake::new().await;
    let mut cfg = (*fake.deps.cfg().await).clone();
    cfg.projects_folder = None;
    *fake.deps.config.write().await = Arc::new(cfg);
    let home = projects::normalize_folder("~", projects::home_dir().as_deref()).unwrap();
    assert_eq!(fake.clone("k1").await.folders, [format!("{home}/web")]);
    let request = serde_json::from_value(json!({ "name": "New" })).unwrap();
    create_new(&fake.deps, request).await.unwrap();
    assert_eq!(fake.calls(ide::CREATE_FN)[0]["parent"], home);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_project_of_the_target_folder_comes_first() {
    let fake = Fake::new().await;
    let elsewhere = json!({ "url": "acme/web", "key": "k1", "path": "/x/web" });
    let elsewhere = fake.ask(elsewhere).await.unwrap();
    let folder = fake.dir.path().join("web");
    std::fs::create_dir_all(folder.join(".git")).unwrap();
    let config = format!("[remote \"origin\"]\n\turl = {ACME}\n");
    std::fs::write(folder.join(".git/config"), config).unwrap();
    let path = folder.to_string_lossy().into_owned();
    // The other one has the repository in its record, this one in its folder.
    let there = fake.plain("there", &path).await;
    let ask = json!({ "url": "acme/web", "key": "k2", "path": path });
    assert_eq!(fake.ask(ask).await.unwrap().id, there.id);
    let refused = fake.ask(json!({ "url": "acme/web", "key": "k3" })).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains(&elsewhere.id), "{refused}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_can_be_a_login_goes_nowhere() {
    let fake = Fake::new().await;
    for url in [
        "https://octocat:123/hunter2@github.com/acme/web",
        "ssh://octocat:123/hunter2@github.com/acme/web",
        "octocat:hunter2@github.com/acme/web",
        "octocat:hunter2",
        "http://github.com/acme/web?token=hunter2",
    ] {
        let refused = fake
            .ask(json!({ "url": url, "key": "k" }))
            .await
            .unwrap_err();
        let wire: Value = serde_json::from_str(&refused.to_string()).unwrap();
        assert_eq!(
            (&wire["code"], &wire["ide_code"]),
            (&json!("ide_refused"), &json!("S210"))
        );
        assert!(!refused.to_string().contains("hunter2"), "{refused}");
    }
    assert!(fake.calls(ide::CLONE_FN).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_nobody_named_is_one_that_people_see() {
    let fake = Fake::new().await;
    for (url, name, folder) in [
        ("acme/.github", ".github", "/w/github"),
        ("https://example.com/acme/%2Essh", ".ssh", "/w/ssh"),
        ("https://example.com/acme/..x", "..x", "/w/x"),
        ("https://example.com/acme/...", "...", "/w/repository"),
    ] {
        let project = fake.ask(json!({ "url": url, "key": url })).await.unwrap();
        assert_eq!(
            (project.name.as_str(), &project.folders[..]),
            (name, &[folder.to_string()][..])
        );
        // Of another repository, for the next one.
        fake.delete(&project.id).await;
    }
    fake.ide().full.insert("/w/github".into());
    let second = json!({ "url": "acme/.github", "key": "k", "second_copy": true });
    assert_eq!(fake.ask(second).await.unwrap().folders, ["/w/github-2"]);
    let named = json!({ "url": "acme/.vim", "key": "k2", "path": "/w/.vim" });
    assert_eq!(fake.ask(named).await.unwrap().folders, ["/w/.vim"]);
}
