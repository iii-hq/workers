//! What a project keeps about the repository it was made with, and the writes
//! to the store that a clone needs.
//!
//! How far a clone is, is never written down: that is the `ide` worker's to
//! say. The store knows which clone a project waits for (`clone_id`), what
//! starting it again takes, and, once it is done, what the person has to know.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::ide::{CloneStatus, Failure};
use super::{
    COLORS, MAX_NAME_CHARS, Project, ProjectsDocument, ProjectsStore, Written, default_account,
    default_autocompact, load, new_id, storage_path, store_error,
};
use crate::error::HarnessError;
use crate::json_file;
use crate::types::message::AgentMessage;

/// Where a project's repository came from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Repository {
    /// Its address, without any login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The address had a login when it was given. It was not used.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub login_removed: bool,
    /// The folders of other repositories inside it, up to 100. They were not
    /// fetched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub submodules: Vec<String>,
    /// How many there are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submodule_count: Option<u64>,
    /// How many files are placeholders, as Git LFS downloaded nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholders: Option<u64>,
    /// The repository has a new name: the address the server led to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,

    // Kept in the store only, from here on.
    /// The caller's text: a second call with it gets the same project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub key: Option<String>,
    /// The clone of the `ide` worker this project waits for, until it is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub clone_id: Option<String>,
    /// Where that clone goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[schemars(skip)]
    pub older_files_later: bool,
    /// With whose account it was cloned and which repository that was, as the
    /// `ide` worker gave it (`account` in the clone's status). `None`: with
    /// the login git has on this computer. A note of what was meant, and no
    /// permission: whatever can write files here can change it. Whoever uses
    /// it checks the worker, the host and, by its number, the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub account: Option<Value>,
    /// Why a new repository has no first commit, for that second call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub commit_failure: Option<Failure>,
    /// Fields a later harness wrote.
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Map<String, Value>,
}

impl Repository {
    /// `None` for a project that has none, and for what a later harness wrote
    /// in a way this one can't read.
    pub fn of(project: &Project) -> Option<Self> {
        serde_json::from_value(project.repository.clone()).ok()
    }

    /// As it is stored: nothing at all when there is nothing to say.
    pub fn stored(&self) -> Value {
        if *self == Self::default() {
            return Value::Null;
        }
        json!(self)
    }

    /// As clients get it.
    pub fn shown(self) -> Value {
        Self {
            key: None,
            clone_id: None,
            path: None,
            older_files_later: false,
            account: None,
            commit_failure: None,
            ..self
        }
        .stored()
    }

    /// The clone is done: it is not waited for any more, and what came with
    /// it stays. `said`: the end of the clone's status, when it was heard.
    fn done(&mut self, said: Option<&Map<String, Value>>) {
        self.clone_id = None;
        self.path = None;
        self.older_files_later = false;
        if let Some(account) = said.and_then(|said| said.get("account")) {
            self.account = Some(account.clone());
        }
        let Some(found) = said.and_then(|said| said.get("found")) else {
            return;
        };
        let count = |name: &str| found.get(name)?.as_u64().filter(|count| *count > 0);
        self.submodules = found
            .get("submodules")
            .and_then(|names| serde_json::from_value(names.clone()).ok())
            .unwrap_or_default();
        self.submodule_count = count("submodule_count");
        self.placeholders = count("placeholders");
        self.renamed_to = found
            .get("renamed_to")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
}

/// A clone a project waits for.
#[derive(Debug, Clone, PartialEq)]
pub struct Unfinished {
    pub project_id: String,
    pub clone_id: String,
    pub repository: Repository,
    /// When the project was made.
    pub since_ms: i64,
}

impl Unfinished {
    pub fn of(project: &Project) -> Option<Self> {
        let repository = Repository::of(project)?;
        Some(Self {
            project_id: project.id.clone(),
            clone_id: repository.clone_id.clone()?,
            since_ms: project.created_at_ms,
            repository,
        })
    }

    /// Its status when the `ide` worker has none for it.
    pub fn status(&self, state: &str, reason: &str, message: &str) -> CloneStatus {
        let since = self.since_ms.max(0) as u64;
        CloneStatus {
            id: self.clone_id.clone(),
            url: self.repository.url.clone().unwrap_or_default(),
            path: self.repository.path.clone().unwrap_or_default(),
            login_removed: self.repository.login_removed,
            older_files_later: self.repository.older_files_later,
            state: state.to_string(),
            heard_at: since,
            started_at: since,
            failure: Some(Failure {
                reason: reason.to_string(),
                message: message.to_string(),
            }),
            // Trying again is another thing with an account.
            extra: (self.repository.account.iter())
                .map(|account| ("account".to_string(), account.clone()))
                .collect(),
            ..CloneStatus::default()
        }
    }
}

/// An update may add folders to a project that waits for its clone, but not
/// take away the one it goes to.
pub(super) fn check_clone_kept(project: &Project, patch: &[String]) -> Result<(), HarnessError> {
    let path = Unfinished::of(project).and_then(|unfinished| unfinished.repository.path);
    if path.is_some_and(|path| !patch.contains(&path)) {
        return Err(HarnessError::rejected(
            "clone_unfinished",
            format!(
                "The repository of “{}” still goes to this folder. Wait for it, or delete the \
                 project.",
                project.name
            ),
            json!({ "project_id": project.id, "project_name": project.name }),
        ));
    }
    Ok(())
}

// ── names and colours ──

fn is_taken(name: &str, projects: &[Project]) -> bool {
    let name = name.to_lowercase();
    projects
        .iter()
        .any(|project| project.name.to_lowercase() == name)
}

fn shortened(name: &str, max: usize) -> String {
    let short: String = name.trim().chars().take(max).collect();
    short.trim_end().to_string()
}

/// The first of `names` that no project has, shortened to what fits; else the
/// last of them with a number. Never fails: the repository is there, or on
/// its way.
pub fn free_name(names: &[String], projects: &[Project]) -> String {
    let mut last = String::from("project");
    for name in names {
        let name = shortened(name, MAX_NAME_CHARS);
        if name.is_empty() {
            continue;
        }
        if !is_taken(&name, projects) {
            return name;
        }
        last = name;
    }
    (2..)
        .map(|number| {
            let end = format!("-{number}");
            let room = MAX_NAME_CHARS - end.len();
            format!("{}{end}", shortened(&last, room))
        })
        .find(|name| !is_taken(name, projects))
        .unwrap_or(last)
}

/// The first colour no project has, else the one the fewest have.
pub fn free_color(projects: &[Project]) -> &'static str {
    let used = |color: &str| projects.iter().filter(|p| p.color == color).count();
    COLORS
        .into_iter()
        .min_by_key(|color| used(color))
        .unwrap_or(COLORS[0])
}

// ── the store ──

/// A project to make for a folder with a repository.
pub struct Adding {
    /// What it can be called, the best first.
    pub names: Vec<String>,
    pub color: Option<String>,
    pub folder: String,
    pub repository: Repository,
}

/// What became of an [`Adding`].
pub enum Added {
    New(Written),
    /// A call with the same key made this one before.
    SameKey(Project),
    /// This project has the folder.
    SameFolder(Project),
}

pub fn with_key<'a>(projects: &'a [Project], key: &str) -> Option<&'a Project> {
    projects.iter().find(|project| {
        Repository::of(project).is_some_and(|repository| repository.key.as_deref() == Some(key))
    })
}

/// Whether a project waits for the clone.
pub fn is_waited_for(projects: &[Project], clone_id: &str) -> bool {
    let mut waiting = projects.iter().filter_map(Unfinished::of);
    waiting.any(|unfinished| unfinished.clone_id == clone_id)
}

fn waiting_for<'a>(projects: &'a mut [Project], clone_id: &str) -> Option<&'a mut Project> {
    projects.iter_mut().find(|project| {
        Unfinished::of(project).is_some_and(|unfinished| unfinished.clone_id == clone_id)
    })
}

impl ProjectsStore {
    pub async fn add(&self, file_path: &str, adding: Adding) -> Result<Added, HarnessError> {
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        let mut document = load(&path).await?;
        let key = adding.repository.key.as_deref();
        if let Some(project) = key.and_then(|key| with_key(&document.projects, key)) {
            return Ok(Added::SameKey(project.clone()));
        }
        let has_it = |project: &&Project| project.folders.contains(&adding.folder);
        if let Some(project) = document.projects.iter().find(has_it) {
            return Ok(Added::SameFolder(project.clone()));
        }
        // Waited for again, so it is not to be stopped any more.
        let wanted = adding.repository.clone_id.as_ref();
        document.dropped_clones.retain(|id| Some(id) != wanted);
        let now = AgentMessage::now_ms();
        let project = Project {
            id: new_id(),
            name: free_name(&adding.names, &document.projects),
            color: adding
                .color
                .unwrap_or_else(|| free_color(&document.projects).to_string()),
            folders: vec![adding.folder.clone()],
            account: default_account(),
            accounts: Value::Null,
            autocompact: default_autocompact(),
            skip_permissions: crate::skip_permissions::default_project_setting(),
            repository: adding.repository.stored(),
            clone: Value::Null,
            created_at_ms: now,
            updated_at_ms: now,
            extra: Map::new(),
        };
        document.projects.push(project.clone());
        keep(&path, &mut document).await?;
        Ok(Added::New(Written {
            revision: document.revision,
            project,
            projects: document.projects,
            added_folders: vec![adding.folder],
        }))
    }

    /// The clone is done. `None` when no project waits for it (any more).
    pub async fn finish_clone(
        &self,
        file_path: &str,
        clone_id: &str,
        said: Option<&Map<String, Value>>,
    ) -> Result<Option<(u64, String)>, HarnessError> {
        self.change_clone(file_path, clone_id, |repository| repository.done(said))
            .await
    }

    /// The project waits for the clone `new` from now on.
    pub async fn replace_clone(
        &self,
        file_path: &str,
        clone_id: &str,
        new: &str,
    ) -> Result<Option<(u64, String)>, HarnessError> {
        self.change_clone(file_path, clone_id, |repository| {
            repository.clone_id = Some(new.to_string());
        })
        .await
    }

    /// The revision and the project's id, once it is written.
    async fn change_clone(
        &self,
        file_path: &str,
        clone_id: &str,
        change: impl FnOnce(&mut Repository),
    ) -> Result<Option<(u64, String)>, HarnessError> {
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        let mut document = load(&path).await?;
        let Some(project) = waiting_for(&mut document.projects, clone_id) else {
            return Ok(None);
        };
        let mut repository = Repository::of(project).unwrap_or_default();
        change(&mut repository);
        project.repository = repository.stored();
        project.updated_at_ms = AgentMessage::now_ms().max(project.updated_at_ms);
        let id = project.id.clone();
        keep(&path, &mut document).await?;
        Ok(Some((document.revision, id)))
    }

    /// These clones are stopped, and their leftovers gone.
    pub async fn clones_dropped(
        &self,
        file_path: &str,
        ids: &[String],
    ) -> Result<(), HarnessError> {
        let path = storage_path(file_path)?;
        let _guard = self.gate.lock().await;
        let mut document = load(&path).await?;
        document.dropped_clones.retain(|id| !ids.contains(id));
        // Not a change of the projects: the revision stays.
        json_file::persist(&path, &document)
            .await
            .map_err(store_error)
    }
}

/// Writes `document` as its next revision.
async fn keep(path: &std::path::Path, document: &mut ProjectsDocument) -> Result<(), HarnessError> {
    document.revision += 1;
    json_file::persist(path, &*document)
        .await
        .map_err(store_error)
}

#[cfg(test)]
#[path = "repository_tests.rs"]
pub(crate) mod tests;
