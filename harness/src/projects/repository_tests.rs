use super::*;

fn project(name: &str, color: &str) -> Project {
    serde_json::from_value(json!({
        "id": format!("prj_{name}"), "name": name, "color": color, "folders": [format!("/w/{name}")],
        "created_at_ms": 5, "updated_at_ms": 5,
    }))
    .unwrap()
}

fn adding(folder: &str, repository: Repository) -> Adding {
    Adding {
        names: vec!["web".into()],
        color: None,
        folder: folder.into(),
        repository,
    }
}

fn waiting(key: &str, clone_id: &str) -> Repository {
    Repository {
        url: Some("https://github.com/acme/web".into()),
        key: Some(key.into()),
        clone_id: Some(clone_id.into()),
        path: Some("/w/web".into()),
        older_files_later: true,
        ..Repository::default()
    }
}

struct Store {
    projects: ProjectsStore,
    file: String,
    _dir: tempfile::TempDir,
}

impl Store {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            projects: ProjectsStore::default(),
            file: dir.path().join("projects.json").to_string_lossy().into(),
            _dir: dir,
        }
    }

    async fn added(&self, folder: &str, repository: Repository) -> Project {
        match self
            .projects
            .add(&self.file, adding(folder, repository))
            .await
        {
            Ok(Added::New(written)) => written.project,
            _ => panic!("{folder} was not added"),
        }
    }

    fn raw(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.file).unwrap()).unwrap()
    }
}

#[test]
fn a_name_that_is_taken_becomes_owner_and_name_then_a_number() {
    let names = ["web".to_string(), "acme/web".to_string()];
    assert_eq!(free_name(&names, &[]), "web");
    let one = [project("Web", "blue")];
    assert_eq!(free_name(&names, &one), "acme/web");
    let two = [project("web", "blue"), project("ACME/web", "blue")];
    assert_eq!(free_name(&names, &two), "acme/web-2");
    let three = [&two[..], &[project("acme/web-2", "blue")]].concat();
    assert_eq!(free_name(&names, &three), "acme/web-3");
}

#[test]
fn a_long_name_is_shortened_to_what_a_project_can_have() {
    let long = "é".repeat(60);
    let name = free_name(std::slice::from_ref(&long), &[]);
    assert_eq!(name.chars().count(), MAX_NAME_CHARS);
    let second = free_name(&[long], &[project(&name, "blue")]);
    assert_eq!(second.chars().count(), MAX_NAME_CHARS);
    assert!(second.ends_with("-2"), "{second}");
    for name in [name, second] {
        crate::projects::normalize_name(&name).unwrap();
    }
}

#[test]
fn a_new_project_takes_a_colour_few_have() {
    assert_eq!(free_color(&[]), COLORS[0]);
    assert_eq!(free_color(&[project("a", COLORS[0])]), COLORS[1]);
    let all: Vec<Project> = COLORS.iter().map(|color| project(color, color)).collect();
    let more = [&all[..], &[project("b", COLORS[0])]].concat();
    assert_eq!(free_color(&more), COLORS[1]);
}

#[tokio::test]
async fn one_project_for_a_key_and_one_for_a_folder() {
    let store = Store::new();
    let first = store.added("/w/web", waiting("k1", "clone-1")).await;
    let same_key = adding("/w/elsewhere", waiting("k1", "clone-1"));
    let again = store.projects.add(&store.file, same_key).await.unwrap();
    assert!(matches!(again, Added::SameKey(project) if project.id == first.id));
    let same_folder = adding("/w/web", waiting("k2", "clone-2"));
    let again = store.projects.add(&store.file, same_folder).await.unwrap();
    assert!(matches!(again, Added::SameFolder(project) if project.id == first.id));
    assert_eq!(store.raw()["projects"].as_array().unwrap().len(), 1);
}

/// What has to outlive a restart, and nothing of how far it was.
#[tokio::test]
async fn a_finished_clone_leaves_what_the_person_has_to_know() {
    let store = Store::new();
    let project = store.added("/w/web", waiting("k1", "clone-1")).await;
    let kept = json!({
        "url": "https://github.com/acme/web", "key": "k1", "clone_id": "clone-1",
        "path": "/w/web", "older_files_later": true,
    });
    assert_eq!(store.raw()["projects"][0]["repository"], kept);
    assert_eq!(store.raw()["projects"][0].get("clone"), None);

    let found = json!({
        "branch": "main", "empty": false, "files": 9, "submodules": ["lib/a", "lib/b"],
        "submodule_count": 2, "placeholders": 3, "renamed_to": "https://github.com/acme/site",
    });
    let (file, projects) = (&store.file, &store.projects);
    let said = Map::from_iter([("found".to_string(), found)]);
    let other = projects.finish_clone(file, "clone-9", Some(&said)).await;
    assert_eq!(other.unwrap(), None);
    let done = projects.finish_clone(file, "clone-1", Some(&said)).await;
    assert_eq!(done.unwrap(), Some((2, project.id.clone())));
    let stored = &store.raw()["projects"][0];
    let left = json!({
        "url": "https://github.com/acme/web", "key": "k1", "submodules": ["lib/a", "lib/b"],
        "submodule_count": 2, "placeholders": 3, "renamed_to": "https://github.com/acme/site",
    });
    assert_eq!(stored["repository"], left);
    // It comes twice.
    let again = projects.finish_clone(file, "clone-1", Some(&said)).await;
    assert_eq!(again.unwrap(), None);
    let stored: Project = serde_json::from_value(stored.clone()).unwrap();
    let shown = Repository::of(&stored).unwrap().shown();
    assert_eq!(shown.get("key"), None);
    assert_eq!(shown["submodule_count"], 2);
}

#[test]
fn nothing_special_is_nothing_to_say() {
    let mut repository = waiting("k", "clone-1");
    let found = json!({
        "empty": false, "files": 1, "submodules": [], "submodule_count": 0, "placeholders": 0,
    });
    repository.done(Some(&Map::from_iter([("found".to_string(), found)])));
    assert_eq!(
        repository.shown(),
        json!({ "url": "https://github.com/acme/web" })
    );
    let from_nothing = Repository {
        key: Some("k".into()),
        ..Repository::default()
    };
    assert_eq!(from_nothing.shown(), Value::Null);
}

#[tokio::test]
async fn deleting_a_project_notes_the_clone_it_waited_for() {
    let store = Store::new();
    let waits = store.added("/w/web", waiting("k1", "clone-1")).await;
    let plain = store.added("/w/api", Repository::default()).await;
    store.projects.delete(&store.file, &plain.id).await.unwrap();
    assert_eq!(store.raw().get("dropped_clones"), None);
    store.projects.delete(&store.file, &waits.id).await.unwrap();
    assert_eq!(store.raw()["dropped_clones"], json!(["clone-1"]));
    let gone = ["clone-1".to_string()];
    store
        .projects
        .clones_dropped(&store.file, &gone)
        .await
        .unwrap();
    assert_eq!(store.raw().get("dropped_clones"), None);
}

#[tokio::test]
async fn the_folder_a_clone_goes_to_stays_in_its_project() {
    let store = Store::new();
    let project = store.added("/w/web", waiting("k1", "clone-1")).await;
    let folders = |folders: &[&str]| crate::projects::ProjectPatch {
        folders: Some(folders.iter().map(|folder| folder.to_string()).collect()),
        ..Default::default()
    };
    let (file, id) = (&store.file, &project.id);
    let away = store
        .projects
        .update(file, id, folders(&["/w/api"]), None)
        .await;
    let code = away.unwrap_err().rejected_code();
    assert_eq!(code.as_deref(), Some("clone_unfinished"));
    let more = folders(&["/w/api", "/w/web"]);
    store.projects.update(file, id, more, None).await.unwrap();
    store
        .projects
        .finish_clone(file, "clone-1", None)
        .await
        .unwrap();
    let away = store
        .projects
        .update(file, id, folders(&["/w/api"]), None)
        .await;
    assert_eq!(away.unwrap().project.folders, ["/w/api"]);
}

/// A harness from before reads the store, changes something, and writes it
/// back: the clone is still waited for.
#[tokio::test]
async fn a_harness_from_before_keeps_what_it_does_not_know() {
    #[derive(Serialize, Deserialize)]
    struct OldProject {
        id: String,
        name: String,
        color: String,
        folders: Vec<String>,
        created_at_ms: i64,
        updated_at_ms: i64,
        #[serde(flatten)]
        extra: Map<String, Value>,
    }
    #[derive(Serialize, Deserialize)]
    struct OldDocument {
        version: u32,
        revision: u64,
        projects: Vec<OldProject>,
        #[serde(flatten)]
        extra: Map<String, Value>,
    }
    let store = Store::new();
    let gone = store.added("/w/api", waiting("k0", "clone-0")).await;
    store.projects.delete(&store.file, &gone.id).await.unwrap();
    let project = store.added("/w/web", waiting("k1", "clone-1")).await;

    let mut old: OldDocument = serde_json::from_value(store.raw()).unwrap();
    old.projects[0].name = "site".into();
    std::fs::write(&store.file, serde_json::to_vec(&old).unwrap()).unwrap();

    let document = store.projects.list(&store.file).await.unwrap();
    assert_eq!(document.dropped_clones, ["clone-0"]);
    assert_eq!(document.projects[0].name, "site");
    let now = Unfinished::of(&document.projects[0]).unwrap();
    assert_eq!(now.repository, waiting("k1", "clone-1"));
    assert_eq!(now.project_id, project.id);
}

/// One field a later harness writes in another way costs that field, not all
/// projects.
#[tokio::test]
async fn a_repository_that_cannot_be_read_is_none() {
    let store = Store::new();
    store.added("/w/web", waiting("k1", "clone-1")).await;
    let mut raw = store.raw();
    raw["projects"][0]["repository"] = json!(["later"]);
    std::fs::write(&store.file, serde_json::to_vec(&raw).unwrap()).unwrap();
    let document = store.projects.list(&store.file).await.unwrap();
    assert_eq!(Unfinished::of(&document.projects[0]), None);
    assert_eq!(document.projects[0].repository, json!(["later"]));
    assert_eq!(Repository::of(&project("plain", "blue")), None);
}

/// On its own store, a project with `folder` that waits for `clone-1`, and
/// its id. The store goes with the first of them.
pub(crate) async fn waits_for_a_clone(
    deps: &crate::deps::Deps,
    folder: &str,
) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = (*deps.cfg().await).clone();
    cfg.projects_file_path = dir.path().join("projects.json").to_string_lossy().into();
    let file = cfg.projects_file_path.clone();
    *deps.config.write().await = std::sync::Arc::new(cfg);
    let repository = Repository {
        clone_id: Some("clone-1".into()),
        path: Some(folder.into()),
        ..Repository::default()
    };
    match deps.projects.add(&file, adding(folder, repository)).await {
        Ok(Added::New(written)) => (dir, written.project.id),
        _ => panic!("{folder} was not added"),
    }
}

/// That clone is done.
pub(crate) async fn is_cloned(deps: &crate::deps::Deps) {
    let file = deps.cfg().await.projects_file_path.clone();
    let done = deps.projects.finish_clone(&file, "clone-1", None).await;
    assert!(done.unwrap().is_some());
}
